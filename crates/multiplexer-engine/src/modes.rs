mod copy;
mod customize;
mod customize_items;
mod display_panes;
mod drag;
mod editor;
mod exit;
mod keys;
mod menu;
mod mouse;
mod options;
mod popup;
mod prompt;
mod store;
mod switch;
mod templates;
mod tree;
mod tree_items;
mod tree_mouse;

use std::sync::Arc;

use multiplexer_input::{
    MouseFormatVars, MouseLocation, PaneMouseModes, RoutingState, TableActivity,
};
use multiplexer_lang::Command;
use multiplexer_modes::copy::Settings as CopySettings;
use multiplexer_modes::prompt::{
    CommandPromptSequence, ConfirmPrompt, DisplayPanes, Prompt, PromptHistory, PromptType,
};
use multiplexer_modes::tree::{
    ChooserKind, CustomizeEditorTarget, CustomizeItem, CustomizeScope, ItemId, Tree, TreeItem,
};
use multiplexer_options::{Node as OptNode, OptionStore, Target as OptTarget};
use multiplexer_state::{
    ClientId, PaneId, SessionId, WindowId,
    buffers::BUFFER_BYTES_MAX,
    find::{FindState, MouseTarget},
    keys::{ExtendedKeysMode, PaneKeyModes},
};
use multiplexer_text::key::{self, KeyCode};

use crate::{
    engine::KEY_STEP_DIFFERENCES_MAX,
    io::{ClientExitReason, PaneFactQuery, RequestKind, StagedRequests},
    view::MenuBorderLines,
};

pub(crate) use copy::{
    dispatch_copy_action, enter_pane_view_mode, exec_copy_mode_mouse, finish_copy_action,
    maybe_show_modal_scrollbar_on_copy_entry, new_copy_settings, status_redraw_clients_for_window,
};
pub(crate) use drag::{
    exec_move_pane_mouse, exec_resize_pane_mouse, exec_send_keys_mouse, start_new_pane_mouse_resize,
};
pub(crate) use editor::{apply_chooser_editor_result, apply_customize_prompt_shell_result};
pub(crate) use exit::{
    emit_status_redraw_for_window, finish_popped_mode, kill_pane_for_mode_exit, restore_mode_zoom,
};
pub(crate) use keys::{
    ArrivalDispatch, ArrivalQueueRoom, KeyDelivery, PendingMessageClear, capture_client_mouse_last,
    clear_pending_client_message, deliver_pane_mode_key, expire_display_panes, expire_key_routing,
    handle_key_arrival, handle_queued_key_callback, key_meets_arrival_handler,
};
pub(crate) use menu::{build_and_place_menu, format_menu_item_display};
pub(crate) use mouse::{
    QueuedMouse, check_queued_mouse, handle_double_click_arrival, handle_mouse_arrival,
    handle_queued_double_click_callback, handle_queued_mouse_callback,
};
use options::read_choice_option;
pub(crate) use options::{
    pane_copy_mode_table, session_key_mode, session_word_separators, window_display_panes_time,
};
pub(crate) use popup::{
    apply_popup_fact, compute_popup_position, on_popup_exited, resize_client_popup,
};
pub(crate) use prompt::format_history_lines;
pub(crate) use switch::{SwitchInitError, make_switch_mode_state};
pub(crate) use templates::{parse_command_bytes, substitute_command_template};
pub(crate) use tree::{finish_tree_client_detach, make_tree_mode_state};
pub(crate) use tree_items::{
    RebuildError, UpdatePaneMode, rebuild_pane_tree_if_active, rebuild_pane_tree_with_facts,
    update_pane_mode,
};

/// Maximum number of stacked modes allowed on one pane.
///
/// Pushing a mode onto a full stack fails unless that mode is already on the
/// stack (and moves to the top) or replaces a non-stacking mode such as
/// [`PaneModeKind::DisplayPanes`].
pub const PANE_MODES_MAX: u32 = 16;
pub const QUIRK_PANE_MODES_LIMIT: &str = "limit.engine.pane-modes";
pub const WINDOW_SWITCH_DEFAULT_COMMAND: &[u8] = b"switch-client -Zt '%%'";
pub const WINDOW_SWITCH_DEFAULT_FORMAT: &[u8] = concat!(
    "#{?window_format,",
    "#{window_name} ",
    "#[dim]#{session_name}:#{window_index}#{window_flags}#[default] ",
    "#[dim]#{pane_current_command}#[default] ",
    "#[dim]#{?#{!=:#{pane_title},#{host_short}},#{pane_title},}#[default]",
    ",",
    "#{session_name} ",
    "#[dim]#{session_windows} windows#[default] ",
    "#{?session_attached,attached,#[dim]detached#[default]} ",
    "#[dim]#{window_name}#[default]",
    "}"
)
.as_bytes();
pub const DISPLAY_PANES_DEFAULT_TEMPLATE: &[u8] = b"select-pane -t \"%%%\"";

const MODE_EVENTS_MAX: usize = 1_024;
const SWITCH_ITEMS_MAX: u32 = 65_536;
const COMPLETION_LIMIT: usize = 4_096;
const KEY_STEP_COMMANDS_MAX: usize = 1_024;
const COPY_APPEND_BYTES_MAX: usize = BUFFER_BYTES_MAX as usize;
pub(crate) const MENU_ITEMS_MAX: usize = 1_024;
pub(crate) const WINDOW_MENUS_MAX: usize = multiplexer_state::WINDOWS_MAX as usize;
pub(crate) const DIFF_POPUP_TITLE_BYTES_MAX: &str = "limit.modes.popup-title-bytes";
pub(crate) const DIFF_POPUP_NARROW_TITLE_UNDERFLOW: &str = "modes.popup-narrow-title-underflow";
pub(crate) const DIFF_POPUP_MODIFY_EXITED_BORDER_CRASH: &str =
    "modes.popup-modify-exited-border-crash";
pub(crate) const DIFF_POPUP_MODIFY_BORDER_ZERO_SIZE: &str = "modes.popup-modify-border-zero-size";
pub(crate) const DIFF_POPUP_PANE_LEFT_UNDERFLOW: &str = "modes.popup-pane-left-underflow";
pub(crate) const DIFF_POPUP_MOUSE_BOTTOM_UNDERFLOW: &str = "modes.popup-mouse-bottom-underflow";
pub(crate) const DIFF_POPUP_MOUSE_BORDER_UNDERFLOW: &str = "modes.popup-mouse-border-underflow";
pub(crate) const DIFF_POPUP_DRAG_START_OUTSIDE_UNDERFLOW: &str =
    "modes.popup-drag-start-outside-underflow";
pub(crate) const DIFF_POPUP_FOCUS_DOES_NOT_CLOSE_ANY_KEY: &str =
    "modes.popup-focus-does-not-close-any-key";
const POPUP_DEFAULT_STATUS: u32 = 128 + 1;
const KEY_CTRL_C: u64 = (b'c' as u64) | key::CTRL;
const FUZZY_BONUS_EXACT: i32 = 1_000;
const FUZZY_BONUS_PREFIX: i32 = 200;
const FUZZY_BONUS_SUFFIX: i32 = 100;
const FUZZY_BONUS_START: i32 = 12;
const FUZZY_BONUS_BOUNDARY: i32 = 8;
const FUZZY_BONUS_CONSECUTIVE: i32 = 6;
const FUZZY_PENALTY_LEADING: i32 = 1;
const FUZZY_PENALTY_LEADING_MAX: i32 = 10;
const FUZZY_PENALTY_GAP: i32 = 1;

const _: () = assert!(PANE_MODES_MAX > 0);
const _: () = assert!(SWITCH_ITEMS_MAX > 0);
const _: () = assert!(KEY_STEP_COMMANDS_MAX > 0);
const _: () = assert!(COPY_APPEND_BYTES_MAX > 0);
const _: () = assert!(MENU_ITEMS_MAX > 0);
const _: () = assert!(WINDOW_MENUS_MAX > 0);

/// Which interactive mode is active on a pane's mode stack.
///
/// Check [`ViewPane::mode`] or [`Engine::pane_mode_info`] to choose how to
/// draw a pane:
///
/// - [`Copy`][Self::Copy] and [`View`][Self::View]: draw your scrollback or
///   view buffer using [`Engine::pane_copy_view`].
/// - [`Tree`][Self::Tree], [`Buffer`][Self::Buffer],
///   [`Client`][Self::Client] and [`Customize`][Self::Customize]: build a
///   [`TreeViewBuffer`] with
///   [`Engine::build_pane_tree_view_with_output`][build_tree].
/// - [`Switch`][Self::Switch]: build a [`SwitchViewBuffer`] with
///   [`Engine::build_pane_switch_view`][build_switch] and its filter prompt
///   with [`Engine::build_pane_prompt_view`][build_prompt].
/// - [`DisplayPanes`][Self::DisplayPanes]: paint
///   [`ClientViewBuffer::display_panes`][display_panes].
/// - [`Clock`][Self::Clock]: paint a clock using
///   [`Engine::pane_clock_settings`][clock_settings].
///
/// [`ViewPane::mode`]: crate::ViewPane::mode
/// [`Engine::pane_mode_info`]: crate::Engine::pane_mode_info
/// [`Engine::pane_copy_view`]: crate::Engine::pane_copy_view
/// [`TreeViewBuffer`]: crate::TreeViewBuffer
/// [build_tree]: crate::Engine::build_pane_tree_view_with_output
/// [`SwitchViewBuffer`]: crate::SwitchViewBuffer
/// [build_switch]: crate::Engine::build_pane_switch_view
/// [build_prompt]: crate::Engine::build_pane_prompt_view
/// [display_panes]: crate::ClientViewBuffer::display_panes
/// [clock_settings]: crate::Engine::pane_clock_settings
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneModeKind {
    /// Copy mode (`copy-mode`): scrollback navigation, search and copy.
    Copy,
    /// View mode (`view-mode`): read-only scrollback of command output.
    View,
    /// Tree chooser (`tree-mode`), entered by `choose-tree` or `find-window`.
    Tree,
    /// Paste-buffer chooser (`buffer-mode`), entered by `choose-buffer`.
    Buffer,
    /// Client chooser (`client-mode`), entered by `choose-client`.
    Client,
    /// Option and key-binding editor (`options-mode`), from `customize-mode`.
    Customize,
    /// Fuzzy session and window switcher (`switch-mode`), from `switch-mode`.
    Switch,
    /// Pane-number overlay (`panes-mode`), entered by `display-panes`.
    DisplayPanes,
    /// Full-pane digital clock (`clock-mode`), entered by `clock-mode`.
    Clock,
}

impl PaneModeKind {
    /// Returns tmux's `pane_mode` name bytes for this mode.
    ///
    /// ```
    /// use multiplexer_engine::PaneModeKind;
    ///
    /// assert_eq!(PaneModeKind::Copy.name(), b"copy-mode");
    /// assert_eq!(PaneModeKind::Customize.name(), b"options-mode");
    /// assert_eq!(PaneModeKind::DisplayPanes.name(), b"panes-mode");
    /// ```
    pub const fn name(self) -> &'static [u8] {
        match self {
            Self::Copy => b"copy-mode",
            Self::View => b"view-mode",
            Self::Tree => b"tree-mode",
            Self::Buffer => b"buffer-mode",
            Self::Client => b"client-mode",
            Self::Customize => b"options-mode",
            Self::Switch => b"switch-mode",
            Self::DisplayPanes => b"panes-mode",
            Self::Clock => b"clock-mode",
        }
    }

    /// Returns `true` for [`Self::Copy`] and [`Self::View`].
    pub const fn is_copy_or_view(self) -> bool {
        matches!(self, Self::Copy | Self::View)
    }

    /// Returns `true` when entering another mode replaces this one instead of
    /// stacking on top of it.
    ///
    /// Matches tmux's `WINDOW_MODE_NO_STACK` flag, set only on
    /// [`Self::DisplayPanes`].
    pub const fn no_stack(self) -> bool {
        matches!(self, Self::DisplayPanes)
    }

    /// Maps a [`ChooserKind`] to its [`PaneModeKind`].
    pub const fn from_chooser(kind: ChooserKind) -> Self {
        match kind {
            ChooserKind::Tree(_) => Self::Tree,
            ChooserKind::Buffer => Self::Buffer,
            ChooserKind::Client => Self::Client,
            ChooserKind::Customize => Self::Customize,
        }
    }
}

/// Plain-text snapshot of an active client or pane prompt.
///
/// Returned by [`Engine::client_prompt_snapshot`][client_snap] and
/// [`Engine::pane_prompt_snapshot`][pane_snap]. To paint styled cells, build
/// a [`PromptViewBuffer`] with
/// [`Engine::build_client_prompt_view`][client_view] or
/// [`Engine::build_pane_prompt_view`][pane_view] instead.
///
/// [client_snap]: crate::Engine::client_prompt_snapshot
/// [pane_snap]: crate::Engine::pane_prompt_snapshot
/// [`PromptViewBuffer`]: crate::PromptViewBuffer
/// [client_view]: crate::Engine::build_client_prompt_view
/// [pane_view]: crate::Engine::build_pane_prompt_view
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptSnapshot {
    /// Raw, unexpanded prompt label bytes.
    pub label: Vec<u8>,
    pub text: Vec<u8>,
    /// 0-based character cell index of the cursor inside the prompt buffer.
    pub cursor: u32,
    /// Unstyled label and scrolled input fitted to the prompt width.
    pub rendered: Vec<u8>,
    /// 0-based display column of the cursor inside `rendered`.
    pub cursor_column: u32,
}

/// Plain-text snapshot of an active switch mode.
///
/// Returned by [`Engine::pane_switch_snapshot`][switch_snap]. To paint styled
/// match rows, build a [`SwitchViewBuffer`] with
/// [`Engine::build_pane_switch_view`][switch_view].
///
/// [switch_snap]: crate::Engine::pane_switch_snapshot
/// [`SwitchViewBuffer`]: crate::SwitchViewBuffer
/// [switch_view]: crate::Engine::build_pane_switch_view
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitchSnapshot {
    pub filter: Vec<u8>,
    /// Formatted text of every matching entry, in rank order.
    pub matches: Vec<Vec<u8>>,
    /// 0-based index of the selected entry in `matches`.
    pub current: u32,
}

/// Plain-text snapshot of an active chooser mode.
///
/// Returned by [`Engine::pane_tree_snapshot`][tree_snap] for `choose-tree`,
/// `choose-buffer`, `choose-client`, `find-window` and `customize-mode`. To
/// paint styled rows, previews and overlays, build a [`TreeViewBuffer`] with
/// [`Engine::build_pane_tree_view_with_output`][tree_view].
///
/// [tree_snap]: crate::Engine::pane_tree_snapshot
/// [`TreeViewBuffer`]: crate::TreeViewBuffer
/// [tree_view]: crate::Engine::build_pane_tree_view_with_output
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeSnapshot {
    /// Visible chooser rows rendered as plain bytes for the requested size.
    pub rows: Vec<Vec<u8>>,
    /// 0-based visible line index of the cursor, or `None` when empty.
    pub current: Option<u32>,
    pub tagged_count: u32,
    /// Active sort order name, or `None` when unsorted.
    pub sort_order: Option<Vec<u8>>,
    /// Whether the active sort order is reversed.
    pub reversed: bool,
    pub filter: Option<Vec<u8>>,
    pub filter_no_matches: bool,
    /// Active preview tab name (`b"preview"` or `b"info"`).
    pub preview_view: Vec<u8>,
    /// Whether `-h` hides the chooser's own pane from previews.
    pub hide_preview_this_pane: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PromptOwner {
    Client(ClientId),
    Pane(PaneId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CommandTemplate {
    Text(Vec<u8>),
    Block(Vec<Command>),
}

impl CommandTemplate {
    pub(crate) fn first_command_word(&self) -> Vec<u8> {
        match self {
            Self::Text(bytes) => {
                let end = bytes
                    .iter()
                    .position(|&b| b == b' ' || b == b',')
                    .unwrap_or(bytes.len());
                bytes[..end].to_vec()
            }
            Self::Block(cmds) => cmds
                .first()
                .map_or_else(Vec::new, |cmd| cmd.name().to_vec()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitchScope {
    Session,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PushOutcome {
    Entered,
    AlreadyTop,
    MovedToTop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PushResult {
    pub(crate) outcome: PushOutcome,
    pub(crate) killed_no_stack: Option<PoppedMode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModeExitAction {
    Keep,
    KillPane,
}

#[derive(Clone, Debug)]
pub(crate) struct CopyModeState {
    pub(crate) source_pane: PaneId,
    pub(crate) settings: CopySettings,
    pub(crate) repeat_prefix: u32,
}

#[derive(Clone, Debug)]
pub(crate) enum TreeMeta {
    Tree(TreeItem),
    Buffer(Vec<u8>),
    Client { id: ClientId },
    Customize(CustomizeItem),
}

pub(crate) const DIFF_CUSTOMIZE_KEY_NOTE_LEAK: &str = "modes.tree-customize-format-key-note-leaks";
pub(crate) const DIFF_CUSTOMIZE_OPTION_VALUE_LEAK: &str =
    "modes.tree-customize-format-option-value-leaks";
pub(crate) const DIFF_CUSTOMIZE_OPTIONS_LEAK_TO_ENV: &str =
    "modes.tree-customize-format-options-leak-to-env";
pub(crate) const DIFF_TREE_PREVIEW_MOUSE_PAST_END: &str = "modes.tree-preview-mouse-past-end";
pub(crate) const DIFF_TREE_PREVIEW_MOUSE_STALE_SLOTS: &str = "modes.tree-preview-mouse-stale-slots";
pub(crate) const DIFF_TREE_PREVIEW_MOUSE_HIDDEN_PANE: &str = "modes.tree-preview-mouse-hidden-pane";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TreeModeId(u64);

impl TreeModeId {
    pub(crate) const UNASSIGNED: Self = Self(0);
}

#[derive(Clone, Debug)]
pub(crate) struct TreeModeState {
    pub(crate) id: TreeModeId,
    pub(crate) rebuild_gen: u64,
    pub(crate) tree: Tree,
    pub(crate) format: Vec<u8>,
    pub(crate) key_format: Option<Vec<u8>>,
    pub(crate) squash_groups: bool,
    pub(crate) hide_preview_this_pane: bool,
    pub(crate) source_fs: FindState,
    pub(crate) meta: Vec<(ItemId, TreeMeta)>,
    pub(crate) customize_fixes: Vec<&'static str>,
}

#[derive(Clone, Debug)]
pub(crate) struct SwitchItem {
    pub(crate) session: SessionId,
    pub(crate) window_index: Option<u32>,
    pub(crate) text: Vec<u8>,
    pub(crate) matched_cols: Vec<u32>,
    pub(crate) score: u32,
    pub(crate) order: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct SwitchModeState {
    pub(crate) scope: SwitchScope,
    pub(crate) format: Vec<u8>,
    pub(crate) command: CommandTemplate,
    pub(crate) filter: Vec<u8>,
    pub(crate) prompt: Prompt,
    pub(crate) items: Vec<SwitchItem>,
    pub(crate) matches: Vec<usize>,
    pub(crate) current: u32,
    pub(crate) offset: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct DisplayPanesState {
    pub(crate) source_window: WindowId,
    pub(crate) panes: DisplayPanes,
    pub(crate) template: CommandTemplate,
}

#[derive(Clone, Debug)]
pub(crate) enum PaneMode {
    Copy(CopyModeState),
    Tree(Box<TreeModeState>),
    Switch(Box<SwitchModeState>),
    DisplayPanes(DisplayPanesState),
    Clock,
}

/// One row in a [`MenuSnapshot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuRowSnapshot {
    /// Raw item name bytes, empty for separators; leading `b'-'` disables it.
    pub name: Vec<u8>,
    /// Formatted shortcut key name for selectable items, if bound.
    pub key: Option<Vec<u8>>,
    pub separator: bool,
    pub selected: bool,
}

/// Plain-text snapshot of a window's open menu.
///
/// Returned by [`Engine::window_menu_snapshot`][menu_snap]. To paint styled
/// cells and borders, read [`ClientViewBuffer::menu`][menu_view]
/// ([`MenuOverlay`]).
///
/// [menu_snap]: crate::Engine::window_menu_snapshot
/// [menu_view]: crate::ClientViewBuffer::menu
/// [`MenuOverlay`]: crate::MenuOverlay
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuSnapshot {
    pub title: Vec<u8>,
    pub rows: Vec<MenuRowSnapshot>,
    /// 0-based index of the highlighted row in `rows`, if any.
    pub choice: Option<u32>,
    /// Whether `display-menu -O` keeps the menu open on mouse release.
    pub stay_open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModeZoom {
    None,
    RestoreUnzoom { window: WindowId },
}

pub(crate) type PoppedModeZoom = ModeZoom;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PoppedMode {
    pub(crate) zoom: PoppedModeZoom,
    pub(crate) exit_action: ModeExitAction,
}

#[derive(Clone, Debug)]
pub(crate) struct MenuItemState {
    pub(crate) name: Option<Vec<u8>>,
    pub(crate) display_name: Option<Vec<u8>>,
    pub(crate) key: KeyCode,
    pub(crate) command: Option<Vec<u8>>,
}

impl MenuItemState {
    pub(crate) fn is_selectable(&self) -> bool {
        self.name
            .as_deref()
            .is_some_and(|bytes| !bytes.is_empty() && bytes[0] != b'-')
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum PopupCloseOnExit {
    #[default]
    Never,
    Always,
    Zero,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum PopupCloseAnyKey {
    #[default]
    Disabled,
    Enabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PopupProgramState {
    Running,
    Exited { status: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PopupHostState {
    CheckingShell,
    Opening,
    Open,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PopupDrag {
    #[default]
    Off,
    Move,
    Size,
}

#[derive(Clone, Debug)]
pub(crate) struct PopupState {
    pub(crate) open_id: u64,
    pub(crate) host_state: PopupHostState,
    pub(crate) close_on_exit: PopupCloseOnExit,
    pub(crate) close_any_key: PopupCloseAnyKey,
    pub(crate) title: Vec<u8>,
    pub(crate) style_override: Option<Vec<u8>>,
    pub(crate) border_style_override: Option<Vec<u8>>,
    pub(crate) border_lines: MenuBorderLines,
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) preferred_x: u32,
    pub(crate) preferred_y: u32,
    pub(crate) preferred_width: u32,
    pub(crate) preferred_height: u32,
    pub(crate) program: PopupProgramState,
    pub(crate) key_modes: PaneKeyModes,
    pub(crate) mouse_modes: PaneMouseModes,
    pub(crate) dragging: PopupDrag,
    pub(crate) drag_dx: u32,
    pub(crate) drag_dy: u32,
    pub(crate) last_x: u32,
    pub(crate) last_y: u32,
    pub(crate) last_b: u32,
}

impl PopupState {
    #[expect(
        clippy::too_many_arguments,
        reason = "constructs popup overlay state from validated geometry, appearance, and modes"
    )]
    pub(crate) fn new(
        open_id: u64,
        host_state: PopupHostState,
        close_on_exit: PopupCloseOnExit,
        close_any_key: PopupCloseAnyKey,
        title: Vec<u8>,
        style_override: Option<Vec<u8>>,
        border_style_override: Option<Vec<u8>>,
        border_lines: MenuBorderLines,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        key_modes: PaneKeyModes,
    ) -> Self {
        Self {
            open_id,
            host_state,
            close_on_exit,
            close_any_key,
            title,
            style_override,
            border_style_override,
            border_lines,
            x,
            y,
            width,
            height,
            preferred_x: x,
            preferred_y: y,
            preferred_width: width,
            preferred_height: height,
            program: PopupProgramState::Running,
            key_modes,
            mouse_modes: PaneMouseModes::NONE,
            dragging: PopupDrag::Off,
            drag_dx: 0,
            drag_dy: 0,
            last_x: 0,
            last_y: 0,
            last_b: 0,
        }
    }

    pub(crate) const fn is_running(&self) -> bool {
        matches!(self.program, PopupProgramState::Running)
    }

    pub(crate) const fn exit_status(&self) -> u32 {
        match self.program {
            PopupProgramState::Running => POPUP_DEFAULT_STATUS,
            PopupProgramState::Exited { status } => status,
        }
    }

    pub(crate) const fn needs_host_close(&self) -> bool {
        matches!(
            self.host_state,
            PopupHostState::Opening | PopupHostState::Open
        )
    }

    pub(crate) const fn inner_size(&self) -> (u32, u32) {
        if matches!(self.border_lines, MenuBorderLines::None) {
            (self.width, self.height)
        } else {
            (self.width.saturating_sub(2), self.height.saturating_sub(2))
        }
    }
}

pub(crate) fn initial_popup_key_modes(options: &OptionStore) -> PaneKeyModes {
    let mut modes = PaneKeyModes::standard();
    if read_choice_option(options, OptNode::Server, b"extended-keys").unwrap_or(0) == 2 {
        modes.extended_keys = ExtendedKeysMode::Mode1;
    }
    modes
}

#[derive(Clone, Debug)]
pub(crate) enum EditorKind {
    Buffer {
        name: Vec<u8>,
        order: u32,
    },
    Customize {
        target: CustomizeEditorTarget,
        source_fs: FindState,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct PendingEditorStart {
    pub(crate) client: Option<ClientId>,
    pub(crate) chooser_pane: PaneId,
    pub(crate) session: SessionId,
    pub(crate) window: WindowId,
    pub(crate) kind: EditorKind,
    pub(crate) contents: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Command,
    ModeTree {
        opener: ClientId,
        pane: PaneId,
        chooser_id: TreeModeId,
        line: u32,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct MenuState {
    pub(crate) title: Vec<u8>,
    pub(crate) items: Vec<MenuItemState>,
    pub(crate) content_width: u32,
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) border_lines: MenuBorderLines,
    pub(crate) style_override: Option<Vec<u8>>,
    pub(crate) selected_style_override: Option<Vec<u8>>,
    pub(crate) border_style_override: Option<Vec<u8>>,
    pub(crate) choice: Option<u32>,
    pub(crate) stay_open: bool,
    pub(crate) no_mouse: bool,
    pub(crate) target_fs: FindState,
    pub(crate) event_key: KeyCode,
    pub(crate) mouse_event: Option<MouseEventData>,
    pub(crate) action: MenuAction,
}

impl MenuState {
    fn snapshot(&self) -> MenuSnapshot {
        let mut rows = Vec::with_capacity(self.items.len());
        for (idx, item) in self.items.iter().enumerate() {
            let idx_u32 = u32::try_from(idx).unwrap_or(u32::MAX);
            let key_bytes = if item.is_selectable()
                && item.key != KeyCode::NONE
                && item.key != KeyCode::UNKNOWN
            {
                let mut buf = Vec::new();
                let _ = item.key.format_into(&mut buf);
                (!buf.is_empty()).then_some(buf)
            } else {
                None
            };
            rows.push(MenuRowSnapshot {
                name: item.name.clone().unwrap_or_default(),
                key: key_bytes,
                separator: item.name.is_none(),
                selected: self.choice == Some(idx_u32),
            });
        }
        MenuSnapshot {
            title: self.title.clone(),
            rows,
            choice: self.choice,
            stay_open: self.stay_open,
        }
    }
}

#[derive(Clone, Debug)]
struct PaneModeEntry {
    id: u64,
    kind: PaneModeKind,
    mode: PaneMode,
    zoom: ModeZoom,
    exit_action: ModeExitAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TreePromptEdge {
    Top,
    Bottom,
}

#[derive(Clone, Debug)]
pub(crate) enum ActivePrompt {
    CommandPrompt {
        sequence: CommandPromptSequence,
        template: CommandTemplate,
        owner: PromptOwner,
        target_fs: FindState,
        wait_queue: bool,
    },
    Confirm {
        prompt: ConfirmPrompt,
        commands: Vec<Command>,
        owner: PromptOwner,
        target_fs: FindState,
        wait_queue: bool,
    },
    TreePrompt {
        prompt: Prompt,
        pane: PaneId,
        edge: TreePromptEdge,
    },
    TreeConfirm {
        prompt: ConfirmPrompt,
        pane: PaneId,
        edge: TreePromptEdge,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowMenuFocusState {
    Closed,
    Opened,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModeEvent {
    ModeEntered {
        pane: PaneId,
        previous: Option<PaneModeKind>,
        current: PaneModeKind,
    },
    ModeExited {
        pane: PaneId,
        previous: PaneModeKind,
        current: Option<PaneModeKind>,
    },
    PromptOpened {
        pane: PaneId,
        prompt_type: PromptType,
    },
    PromptClosed {
        pane: PaneId,
        prompt_type: PromptType,
    },
    SetClipboard {
        pane: PaneId,
    },
    ClientPopupFocus {
        client: ClientId,
    },
    WindowMenuFocus {
        window: WindowId,
        state: WindowMenuFocusState,
    },
}

impl ActivePrompt {
    pub(crate) fn prompt(&self) -> &Prompt {
        match self {
            Self::CommandPrompt { sequence, .. } => sequence.prompt(),
            Self::Confirm { prompt, .. } | Self::TreeConfirm { prompt, .. } => prompt.prompt(),
            Self::TreePrompt { prompt, .. } => prompt,
        }
    }

    pub(crate) fn prompt_mut(&mut self) -> &mut Prompt {
        match self {
            Self::CommandPrompt { sequence, .. } => sequence.prompt_mut(),
            Self::Confirm { prompt, .. } | Self::TreeConfirm { prompt, .. } => prompt.prompt_mut(),
            Self::TreePrompt { prompt, .. } => prompt,
        }
    }

    pub(crate) const fn tree_prompt_edge(&self) -> Option<TreePromptEdge> {
        match self {
            Self::TreePrompt { edge, .. } | Self::TreeConfirm { edge, .. } => Some(*edge),
            Self::CommandPrompt { .. } | Self::Confirm { .. } => None,
        }
    }

    fn prompt_type(&self) -> PromptType {
        match self {
            Self::CommandPrompt { sequence, .. } => sequence.prompt().prompt_type(),
            Self::Confirm { prompt, .. } | Self::TreeConfirm { prompt, .. } => {
                prompt.prompt().prompt_type()
            }
            Self::TreePrompt { prompt, .. } => prompt.prompt_type(),
        }
    }

    fn snapshot(&self, width: u32) -> PromptSnapshot {
        let prompt = match self {
            Self::CommandPrompt { sequence, .. } => sequence.prompt(),
            Self::Confirm { prompt, .. } | Self::TreeConfirm { prompt, .. } => prompt.prompt(),
            Self::TreePrompt { prompt, .. } => prompt,
        };
        let rendered = prompt.render(width);
        PromptSnapshot {
            label: prompt.label().to_vec(),
            text: prompt.text_bytes(),
            cursor: prompt.cursor(),
            rendered: rendered.bytes,
            cursor_column: rendered.cursor_column,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MouseEventData {
    pub(crate) key: KeyCode,
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) lx: u32,
    pub(crate) ly: u32,
    pub(crate) b: u32,
    pub(crate) lb: u32,
    pub(crate) sgr_b: u32,
    pub(crate) sgr_type: u8,
    pub(crate) ox: u32,
    pub(crate) oy: u32,
    pub(crate) status_row: Option<u32>,
    pub(crate) status_lines: u32,
    pub(crate) target: MouseTarget,
    pub(crate) location: MouseLocation,
    pub(crate) vars: MouseFormatVars,
    pub(crate) ignore_for_pane: bool,
    pub(crate) slider_mpos: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MouseDragKind {
    ResizeTiled { window: WindowId },
    ResizeMoveFloating { window: WindowId, pane: PaneId },
    MoveFloating { window: WindowId, pane: PaneId },
    NewFloatingPane { window: WindowId, pane: PaneId },
    CopyDrag { pane: PaneId },
}

#[derive(Clone, Debug)]
struct ClientModeState {
    id: ClientId,
    routing: RoutingState,
    prompt: Option<ActivePrompt>,
    popup: Option<PopupState>,
    last_message: Option<Vec<u8>>,
    message_ignore_keys: bool,
    last_mouse_x: u32,
    last_mouse_y: u32,
    last_mouse_b: u32,
    drag_start_x: u32,
    drag_start_y: u32,
    mouse_drag: Option<MouseDragKind>,
}

#[derive(Clone, Debug)]
struct PaneModeState {
    id: PaneId,
    stack: Vec<PaneModeEntry>,
    prompt: Option<ActivePrompt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModeCommandOrder {
    Front,
    FollowKey,
    Back,
}

pub(crate) struct QueuedModeCommand {
    pub(crate) client: Option<ClientId>,
    pub(crate) commands: Arc<[Command]>,
    pub(crate) current: FindState,
    pub(crate) event_key: KeyCode,
    pub(crate) mouse_event: Option<MouseEventData>,
    pub(crate) order: ModeCommandOrder,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingCustomizeShellCheck {
    pub(crate) client: ClientId,
    pub(crate) chooser_pane: PaneId,
    pub(crate) opt_target: OptTarget,
    pub(crate) scope: CustomizeScope,
    pub(crate) value: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TreeClientAction {
    Detach(ClientExitReason),
    Suspend,
}

pub(crate) struct TreeClientDetach {
    pub(crate) pane: PaneId,
    pub(crate) clients: Vec<ClientId>,
    pub(crate) action: TreeClientAction,
}

#[derive(Default)]
pub(crate) struct KeyStepResult {
    pub(crate) commands: Vec<QueuedModeCommand>,
    pub(crate) requests: StagedRequests,
    pub(crate) differences: Vec<&'static str>,
    pub(crate) error: Option<Vec<u8>>,
    pub(crate) client_error_message: Option<(ClientId, Vec<u8>)>,
    pub(crate) readonly_binding_error: bool,
    pub(crate) not_built: Option<&'static str>,
    pub(crate) completed_wait_prompt: Option<PromptOwner>,
    pub(crate) closed_popup: Option<(ClientId, u32)>,
    pub(crate) rebuild_tree_pane: Option<PaneId>,
    pub(crate) needed_rebuild_facts: Option<(PaneId, Vec<PaneFactQuery>)>,
    pub(crate) pending_customize_shell: Option<PendingCustomizeShellCheck>,
    pub(crate) tree_client_detach: Option<TreeClientDetach>,
}

impl KeyStepResult {
    pub(crate) fn clear(&mut self) {
        self.commands.clear();
        self.requests.clear();
        self.differences.clear();
        self.error = None;
        self.client_error_message = None;
        self.readonly_binding_error = false;
        self.not_built = None;
        self.completed_wait_prompt = None;
        self.closed_popup = None;
        self.rebuild_tree_pane = None;
        self.needed_rebuild_facts = None;
        self.pending_customize_shell = None;
        self.tree_client_detach = None;
    }

    pub(crate) fn push_command(&mut self, batch: QueuedModeCommand) {
        if self.commands.len() >= KEY_STEP_COMMANDS_MAX {
            self.error = Some(
                format!("key step command batch limit exceeded (max {KEY_STEP_COMMANDS_MAX})")
                    .into_bytes(),
            );
            return;
        }
        self.commands.push(batch);
    }

    pub(crate) fn push_request(&mut self, req: RequestKind) {
        self.requests.push_ordinary(req);
    }

    pub(crate) fn push_difference(&mut self, quirk: &'static str) {
        if !self.differences.contains(&quirk) && self.differences.len() < KEY_STEP_DIFFERENCES_MAX {
            self.differences.push(quirk);
        }
    }

    pub(crate) fn extend_differences(&mut self, quirks: impl IntoIterator<Item = &'static str>) {
        for quirk in quirks {
            self.push_difference(quirk);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneEditorPid {
    Pending,
    Running(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EditingPane {
    pane: PaneId,
    pid: PaneEditorPid,
}

const fn mode_updates_on_status(kind: Option<PaneModeKind>) -> bool {
    matches!(
        kind,
        Some(PaneModeKind::Tree | PaneModeKind::Buffer | PaneModeKind::Client)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProvisionalPaneMode {
    pane: PaneId,
    kind: PaneModeKind,
    depth: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModePushPlan {
    AlreadyTop,
    KillNoStackTop,
    MoveExistingToTop,
    StackFull,
    PushNew { depth: u32 },
}

pub(crate) struct ModeStore {
    prompt_history: PromptHistory,
    clients: Vec<ClientModeState>,
    panes: Vec<PaneModeState>,
    provisional_top: Option<ProvisionalPaneMode>,
    updatable_mode_panes: u32,
    window_menus: Vec<(WindowId, MenuState)>,
    table_activity: TableActivity,
    events: Vec<ModeEvent>,
    notified_events: usize,
    editing_panes: Vec<EditingPane>,
    pending_editor_starts: Vec<PendingEditorStart>,
    cancelled_editor_panes: Vec<PaneId>,
    next_popup_open_id: u64,
    next_tree_mode_id: u64,
    next_mode_id: u64,
    closed_popups: Vec<(ClientId, u32)>,
}
