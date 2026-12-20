use multiplexer_text::key::KeyCode;

use crate::tree::sort::{SortDirection, SortKeys, SortOrder};

/// Default command template for `choose-tree`: `switch-client -Zt '%%'`.
pub const WINDOW_TREE_DEFAULT_COMMAND: &[u8] = b"switch-client -Zt '%%'";

/// Default command template for `choose-buffer`: `paste-buffer -p -b '%%'`.
pub const WINDOW_BUFFER_DEFAULT_COMMAND: &[u8] = b"paste-buffer -p -b '%%'";

/// Default command template for `choose-client`: `detach-client -t '%%'`.
pub const WINDOW_CLIENT_DEFAULT_COMMAND: &[u8] = b"detach-client -t '%%'";

/// Default item format string for `choose-tree` in tmux.
pub const WINDOW_TREE_DEFAULT_FORMAT: &[u8] = concat!(
    "#{?pane_format,",
    "#{?pane_marked,#[fg=thememagenta],}#{?pane_floating_flag,#[underscore],}",
    "#{pane_current_command}#[fg=themelightgrey]#{pane_flags}",
    "#{?#{&&:#{pane_title},#{!=:#{pane_title},#{host_short}}},: \"#{pane_title}\",}",
    ",window_format,",
    "#{?window_marked_flag,#[fg=thememagenta],}",
    "#{window_name}#[fg=themelightgrey]#{window_flags}",
    "#{?#{&&:#{==:#{window_panes},1},#{&&:#{pane_title},#{!=:#{pane_title},#{host_short}}}},: \"#{pane_title}\",}",
    ",",
    "#[fg=themelightgrey]#{session_windows} windows",
    "#{?session_grouped, (group #{session_group}: #{session_group_list}),}",
    "#{?session_attached, (attached),}",
    "}"
)
.as_bytes();

/// Default item format string for `choose-buffer` in tmux.
pub const WINDOW_BUFFER_DEFAULT_FORMAT: &[u8] = b"#{t/p:buffer_created}: #{buffer_sample}";

/// Default item format string for `choose-client` in tmux.
pub const WINDOW_CLIENT_DEFAULT_FORMAT: &[u8] =
    b"#[fg=themelightgrey]#{t/p:client_activity}: session #[default]#{session_name}";

/// Default item format string for `customize-mode` in tmux.
pub const WINDOW_CUSTOMIZE_DEFAULT_FORMAT: &[u8] = concat!(
    "#{?is_option,",
    "#{?option_is_global,,#[reverse](#{option_scope})#[default] }",
    "#[fg=themelightgrey]#[ignore]#{option_value}",
    "#{?option_unit, #{option_unit},}",
    ",",
    "#{?is_environment,",
    "#[fg=themelightgrey]#[ignore]#{environment_value}",
    ",",
    "#{key}",
    "}",
    "}"
)
.as_bytes();

/// Default shortcut key format for `choose-tree`, `choose-buffer`, and
/// `choose-client`: `0` through `9` for lines `0..10`, `M-a` through `M-z`
/// for `10..36`.
pub const DEFAULT_KEY_FORMAT: &[u8] = concat!(
    "#{?#{e|<:#{line},10},",
    "#{line}",
    ",#{e|<:#{line},36},",
    "M-#{a:#{e|+:97,#{e|-:#{line},10}}}",
    "}"
)
.as_bytes();

/// Sort orders stepped by `O` in `choose-tree`: index, name, activity, z.
pub const WINDOW_TREE_SORT_CYCLE: &[SortOrder] = &[
    SortOrder::Index,
    SortOrder::Name,
    SortOrder::Activity,
    SortOrder::Z,
];

/// Sort orders stepped by `O` in `choose-buffer`: creation, name, size.
pub const WINDOW_BUFFER_SORT_CYCLE: &[SortOrder] =
    &[SortOrder::Creation, SortOrder::Name, SortOrder::Size];

/// Sort orders stepped by `O` in `choose-client`: name, size, creation,
/// activity.
pub const WINDOW_CLIENT_SORT_CYCLE: &[SortOrder] = &[
    SortOrder::Name,
    SortOrder::Size,
    SortOrder::Creation,
    SortOrder::Activity,
];

/// Fixed height of the `customize-mode` preview box, in rows (`12`).
pub const WINDOW_CUSTOMIZE_PREVIEW_HEIGHT: u32 = 12;

/// Caller-assigned identifier for an item in a [`Tree`].
///
/// Ids must be unique within one [`Tree::rebuild`]. Reusing the same id across
/// rebuilds preserves selection, expand state, and tag state.
///
/// [`Tree`]: crate::tree::Tree
/// [`Tree::rebuild`]: crate::tree::Tree::rebuild
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemId(u64);

impl ItemId {
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Initial expansion level and starting target for `choose-tree`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TreeScope {
    /// Collapse sessions and windows; start on the current session (`-s`).
    Sessions,
    /// Expand sessions, collapse windows; start on the current window (`-w`).
    Windows,
    /// Expand sessions and windows; start on the current pane (or its window
    /// when the window has one pane).
    Panes,
}

/// Which tmux tree mode a [`Tree`] implements.
///
/// [`Tree`]: crate::tree::Tree
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChooserKind {
    /// `choose-tree` for sessions, windows, and panes.
    Tree(TreeScope),
    /// `choose-buffer` for paste buffers.
    Buffer,
    /// `choose-client` for attached clients.
    Client,
    /// `customize-mode` for options, hooks, environment, and key bindings.
    Customize,
}

impl ChooserKind {
    /// Returns tmux's `pane_mode` name: `"tree-mode"`, `"buffer-mode"`,
    /// `"client-mode"`, or `"options-mode"` for `customize-mode`.
    pub const fn mode_name(self) -> &'static [u8] {
        match self {
            Self::Tree(_) => b"tree-mode",
            Self::Buffer => b"buffer-mode",
            Self::Client => b"client-mode",
            Self::Customize => b"options-mode",
        }
    }

    /// Returns tmux's default item format string for this mode.
    pub const fn default_format(self) -> &'static [u8] {
        match self {
            Self::Tree(_) => WINDOW_TREE_DEFAULT_FORMAT,
            Self::Buffer => WINDOW_BUFFER_DEFAULT_FORMAT,
            Self::Client => WINDOW_CLIENT_DEFAULT_FORMAT,
            Self::Customize => WINDOW_CUSTOMIZE_DEFAULT_FORMAT,
        }
    }

    /// Returns [`DEFAULT_KEY_FORMAT`] for choosers, or `None` for
    /// `customize-mode`.
    pub const fn default_key_format(self) -> Option<&'static [u8]> {
        match self {
            Self::Tree(_) | Self::Buffer | Self::Client => Some(DEFAULT_KEY_FORMAT),
            Self::Customize => None,
        }
    }

    /// Returns tmux's default command template, or `None` for
    /// `customize-mode`.
    pub const fn default_command(self) -> Option<&'static [u8]> {
        match self {
            Self::Tree(_) => Some(WINDOW_TREE_DEFAULT_COMMAND),
            Self::Buffer => Some(WINDOW_BUFFER_DEFAULT_COMMAND),
            Self::Client => Some(WINDOW_CLIENT_DEFAULT_COMMAND),
            Self::Customize => None,
        }
    }

    /// Returns the default [`SortOrder`], or `None` for `customize-mode`.
    pub const fn default_sort_order(self) -> Option<SortOrder> {
        match self {
            Self::Tree(_) => Some(SortOrder::Index),
            Self::Buffer => Some(SortOrder::Creation),
            Self::Client => Some(SortOrder::Name),
            Self::Customize => None,
        }
    }

    /// Returns the [`SortOrder`] cycle stepped by `O` (empty for
    /// `customize-mode`).
    pub const fn sort_cycle(self) -> &'static [SortOrder] {
        match self {
            Self::Tree(_) => WINDOW_TREE_SORT_CYCLE,
            Self::Buffer => WINDOW_BUFFER_SORT_CYCLE,
            Self::Client => WINDOW_CLIENT_SORT_CYCLE,
            Self::Customize => &[],
        }
    }

    /// Returns [`WINDOW_CUSTOMIZE_PREVIEW_HEIGHT`] for `customize-mode`, else
    /// `None`.
    pub const fn fixed_preview_height(self) -> Option<u32> {
        match self {
            Self::Customize => Some(WINDOW_CUSTOMIZE_PREVIEW_HEIGHT),
            Self::Tree(_) | Self::Buffer | Self::Client => None,
        }
    }

    /// Returns `true` if the preview box title includes `(view: ...)`.
    pub const fn has_view_name(self) -> bool {
        match self {
            Self::Tree(_) | Self::Client => true,
            Self::Buffer | Self::Customize => false,
        }
    }
}

/// Size state of the chooser preview pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewMode {
    /// No preview box (`-N`).
    Off,
    /// Standard split preview (default).
    Normal,
    /// Enlarged preview with a smaller list (`-N -N`).
    Big,
}

impl PreviewMode {
    /// Maps how many `-N` flags were passed: `0` normal, `1` off, `2+` big.
    ///
    /// ```
    /// use multiplexer_modes::tree::PreviewMode;
    ///
    /// assert_eq!(PreviewMode::from_n_flag_count(0), PreviewMode::Normal);
    /// assert_eq!(PreviewMode::from_n_flag_count(1), PreviewMode::Off);
    /// assert_eq!(PreviewMode::from_n_flag_count(2), PreviewMode::Big);
    /// ```
    pub const fn from_n_flag_count(count: u32) -> Self {
        match count {
            0 => Self::Normal,
            1 => Self::Off,
            _ => Self::Big,
        }
    }

    /// Steps to the next preview mode as `v` does: `Normal` -> `Off` -> `Big`
    /// -> `Normal`.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Big,
            Self::Normal => Self::Off,
            Self::Big => Self::Normal,
        }
    }
}

/// Whether the preview box shows live preview content or item metadata (`i`
/// key).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewView {
    Preview,
    Info,
}

/// Direction to shift the horizontal `choose-tree` preview strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewScrollDirection {
    Left,
    Right,
}

impl PreviewView {
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Preview => Self::Info,
            Self::Info => Self::Preview,
        }
    }

    /// Returns `"preview"` or `"info"`, as shown in the preview title.
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Preview => b"preview",
            Self::Info => b"info",
        }
    }
}

/// Whether automatic row shortcut keys (`0` through `9`, `M-a` through `M-z`)
/// are assigned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutKeys {
    /// Assign `0` through `9` to lines `0..10` and `M-a` through `M-z` to
    /// lines `10..36` unless overridden by [`ItemInput::shortcut`].
    Default,
    /// Assign no automatic shortcuts (like `-K ""`); explicit item shortcuts
    /// still apply.
    None,
}

/// Whether confirmation prompts wait for `y`/`n` or auto-accept (`-y` flag).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptAccept {
    Ask,
    AutoAccept,
}

/// Horizontal alignment of an item's name against its widest aligned sibling
/// at the same depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    None,
    Right,
}

/// Whether an item may be tagged with `t` or `C-t`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TagPolicy {
    Allowed,
    Disabled,
}

/// Explicit initial expand state for an [`ItemInput`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExpandState {
    Collapsed,
    Expanded,
}

/// Whether selecting a row previews the item itself or its parent.
///
/// Used in `customize-mode` so selecting a key-binding sub-field previews the
/// parent binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DrawAsParent {
    SelfItem,
    Parent,
}

/// Direction for repeating a tree search (`n` forward, `N` backward).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchDirection {
    Forward,
    Backward,
}

/// Payload of a `choose-tree` item: a session, window, or pane.
///
/// `window_count` / `active_window` on `Session` and `pane_count` /
/// `active_pane` on `Window` drive horizontal preview scrolling
/// ([`PreviewScroll`]). `active_window` and `active_pane` are 0-based
/// positions within `0..window_count` and `0..pane_count`.
///
/// [`PreviewScroll`]: crate::tree::PreviewScroll
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeItem {
    Session {
        session_id: u32,
        name: Vec<u8>,
        window_count: u32,
        active_window: u32,
    },
    Window {
        session_id: u32,
        session_name: Vec<u8>,
        window_index: u32,
        pane_count: u32,
        active_pane: u32,
    },
    Pane {
        session_id: u32,
        session_name: Vec<u8>,
        window_index: u32,
        pane_id: u32,
        pane_index: u32,
    },
}

impl TreeItem {
    /// Formats tmux's exact target string for this item, used as the `%%`
    /// command template replacement.
    ///
    /// Sessions become `=<name>:`, windows become `=<session>:<index>.`, and
    /// panes become `=<session>:<index>.%<pane_id>`.
    ///
    /// ```
    /// use multiplexer_modes::tree::TreeItem;
    ///
    /// let pane = TreeItem::Pane {
    ///     session_id: 0,
    ///     session_name: b"work".to_vec(),
    ///     window_index: 2,
    ///     pane_id: 7,
    ///     pane_index: 1,
    /// };
    /// assert_eq!(pane.target_bytes(), b"=work:2.%7");
    /// ```
    pub fn target_bytes(&self) -> Vec<u8> {
        match self {
            Self::Session { name, .. } => {
                let mut out = Vec::with_capacity(name.len() + 2);
                out.push(b'=');
                out.extend_from_slice(name);
                out.push(b':');
                out
            }
            Self::Window {
                session_name,
                window_index,
                ..
            } => {
                let idx = window_index.to_string();
                let mut out = Vec::with_capacity(session_name.len() + idx.len() + 3);
                out.push(b'=');
                out.extend_from_slice(session_name);
                out.push(b':');
                out.extend_from_slice(idx.as_bytes());
                out.push(b'.');
                out
            }
            Self::Pane {
                session_name,
                window_index,
                pane_id,
                ..
            } => {
                let widx = window_index.to_string();
                let pid = pane_id.to_string();
                let mut out = Vec::with_capacity(session_name.len() + widx.len() + pid.len() + 4);
                out.push(b'=');
                out.extend_from_slice(session_name);
                out.push(b':');
                out.extend_from_slice(widx.as_bytes());
                out.extend_from_slice(b".%");
                out.extend_from_slice(pid.as_bytes());
                out
            }
        }
    }
}

/// Scope of an option, hook, or environment entry in `customize-mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CustomizeScope {
    Server,
    GlobalSession,
    Session,
    GlobalWindow,
    Window,
    Pane,
    GlobalEnvironment,
    SessionEnvironment,
}

/// How activating an option edits it in `customize-mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CustomizeOptionKind {
    /// Boolean flag toggled immediately via
    /// [`CustomizeRequest::ToggleOptionFlag`].
    Flag,
    /// Choice option stepped immediately via
    /// [`CustomizeRequest::CycleOptionChoice`].
    Choice,
    /// Value edited through a [`PromptKind::CustomizeEdit`] prompt or an
    /// external editor (`e`).
    Editable,
}

/// Top-level section row in `customize-mode`.
///
/// Activating a section with `Enter` or `s` opens a prompt to add a user
/// option (`@name value`), user hook, environment variable (`NAME=value` or
/// `-NAME`), or key binding (`key command`) in that section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CustomizeSection {
    ServerOptions,
    SessionOptions,
    WindowPaneOptions,
    SessionHooks,
    WindowPaneHooks,
    GlobalEnvironment,
    SessionEnvironment,
    KeyTable { table: Vec<u8> },
}

/// Target session, window, and pane named in `customize-mode` prompt labels.
///
/// `session_name` is limited to [`ITEM_NAME_BYTES_MAX`] bytes.
///
/// [`ITEM_NAME_BYTES_MAX`]: crate::tree::ITEM_NAME_BYTES_MAX
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomizeTarget {
    pub session_name: Vec<u8>,
    pub window_index: u32,
    pub pane_index: u32,
}

/// Option or hook metadata carried by a [`CustomizeItem::Option`] row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomizeOption {
    pub name: Vec<u8>,
    /// Array element index or key when this row is one element of an array
    /// option.
    pub array_key: Option<Vec<u8>>,
    pub scope: CustomizeScope,
    pub kind: CustomizeOptionKind,
    /// Whether the option is an array (keeps `scope` fixed on edit and formats
    /// `[+]` or `[key]` in prompt labels).
    pub is_array: bool,
    pub is_hook: bool,
    /// Whether `Enter` and `s` target [`CustomizeScope::Pane`] rather than
    /// [`CustomizeScope::Window`].
    pub has_pane_scope: bool,
    pub value: Vec<u8>,
}

/// Environment entry metadata carried by a [`CustomizeItem::Environment`] row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomizeEnvironment {
    pub name: Vec<u8>,
    pub scope: CustomizeScope,
    /// Current value, or `None` for a removal entry (`-NAME`), which cannot be
    /// opened in an external editor.
    pub value: Option<Vec<u8>>,
}

/// Editable sub-field row under a [`CustomizeItem::KeyBinding`].
///
/// Activating `Repeat` toggles immediately; `Command` and `Note` open a prompt
/// or an external editor (`e`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CustomizeKeyField {
    Command(Vec<u8>),
    Note(Option<Vec<u8>>),
    Repeat,
}

/// Payload of an item in `customize-mode`: a section, option, environment
/// entry, key binding, or key-binding field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CustomizeItem {
    Section(CustomizeSection),
    Option(CustomizeOption),
    Environment(CustomizeEnvironment),
    KeyBinding {
        table: Vec<u8>,
        key: KeyCode,
        key_name: Vec<u8>,
        /// Whether tmux has a built-in default binding for this key; if
        /// `false`, resetting steps selection up one row.
        has_default: bool,
    },
    KeyField {
        table: Vec<u8>,
        key: KeyCode,
        key_name: Vec<u8>,
        field: CustomizeKeyField,
    },
}

/// Mode-specific payload attached to an [`ItemInput`], matching the tree's
/// [`ChooserKind`].
///
/// For `Buffer` and `Client`, `name` and `tty_name` serve as the `%%`
/// replacement target when an item is chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemPayload {
    Tree(TreeItem),
    Buffer { name: Vec<u8> },
    Client { tty_name: Vec<u8> },
    Customize(CustomizeItem),
}

/// Input item passed to [`Tree::rebuild`] and [`Tree::rebuild_unfiltered`].
///
/// [`Tree::rebuild`]: crate::tree::Tree::rebuild
/// [`Tree::rebuild_unfiltered`]: crate::tree::Tree::rebuild_unfiltered
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemInput {
    /// Unique id within the rebuild; reused across rebuilds to preserve state.
    pub id: ItemId,
    /// Parent item's [`ItemId`], or `None` for a root item.
    pub parent: Option<ItemId>,
    /// Row name bytes (at most [`ITEM_NAME_BYTES_MAX`] bytes).
    ///
    /// [`ITEM_NAME_BYTES_MAX`]: crate::tree::ITEM_NAME_BYTES_MAX
    pub name: Vec<u8>,
    /// Pre-formatted text shown after `name: ` (at most
    /// [`ITEM_TEXT_BYTES_MAX`] bytes).
    ///
    /// [`ITEM_TEXT_BYTES_MAX`]: crate::tree::ITEM_TEXT_BYTES_MAX
    pub text: Option<Vec<u8>>,
    /// Extra byte strings searched by `/` and `?`; when empty, search checks
    /// `name`.
    pub search_text: Vec<Vec<u8>>,
    pub tag_policy: TagPolicy,
    /// Explicit expand state on first insert; `None` uses the mode default.
    pub initial_expanded: Option<ExpandState>,
    /// Explicit name alignment; `None` right-aligns windows and panes and
    /// leaves other items unaligned.
    pub align: Option<Align>,
    pub draw_as_parent: DrawAsParent,
    /// Custom row shortcut key overriding [`ShortcutKeys::Default`];
    /// `KeyCode::NONE` or `KeyCode::UNKNOWN` disables the shortcut for this
    /// row.
    pub shortcut: Option<KeyCode>,
    pub sort_keys: SortKeys,
    pub payload: ItemPayload,
}

/// Item to select on the first [`Tree::rebuild`].
///
/// [`Tree::rebuild`]: crate::tree::Tree::rebuild
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitialMark {
    /// Select the first visible line.
    First,
    /// Select the item with this [`ItemId`] if visible.
    Item(ItemId),
    /// Select the `choose-tree` start target for the active [`TreeScope`], and
    /// remember these ids for jumping back with `H`.
    ///
    /// Under [`TreeScope::Panes`], selects `window` when `window_pane_count`
    /// is `1`, otherwise `pane`.
    TreeStart {
        session: ItemId,
        window: ItemId,
        pane: ItemId,
        window_pane_count: u32,
    },
}

/// Initial configuration passed to [`Tree::try_new`].
///
/// `width` and `height` are initial pane dimensions in cells (at most
/// [`WINDOW_SIZE_MAX`]).
///
/// [`Tree::try_new`]: crate::tree::Tree::try_new
/// [`WINDOW_SIZE_MAX`]: crate::tree::WINDOW_SIZE_MAX
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeConfig {
    pub kind: ChooserKind,
    /// Custom command template (at most [`COMMAND_BYTES_MAX`] bytes), or
    /// `None` for the mode default.
    ///
    /// [`COMMAND_BYTES_MAX`]: crate::tree::COMMAND_BYTES_MAX
    pub command: Option<Vec<u8>>,
    /// Initial sort order, or `None` for [`ChooserKind::default_sort_order`].
    pub sort_order: Option<SortOrder>,
    pub sort_direction: SortDirection,
    /// Initial filter expression (at most [`FILTER_BYTES_MAX`] bytes).
    ///
    /// [`FILTER_BYTES_MAX`]: crate::tree::FILTER_BYTES_MAX
    pub filter: Option<Vec<u8>>,
    pub preview: PreviewMode,
    pub preview_view: PreviewView,
    pub shortcut_keys: ShortcutKeys,
    pub auto_accept_prompts: PromptAccept,
    /// Target labels for `customize-mode` prompts (`session_name` at most
    /// [`ITEM_NAME_BYTES_MAX`] bytes).
    ///
    /// [`ITEM_NAME_BYTES_MAX`]: crate::tree::ITEM_NAME_BYTES_MAX
    pub customize_target: Option<CustomizeTarget>,
    pub width: u32,
    pub height: u32,
}

/// Category of interactive prompt requested via [`PromptRequest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptKind {
    Search,
    Filter,
    Command,
    CustomizeEdit,
}

/// Interactive prompt to open and answer with [`Tree::answer_prompt`].
///
/// [`Tree::answer_prompt`]: crate::tree::Tree::answer_prompt
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptRequest {
    pub kind: PromptKind,
    pub label: Vec<u8>,
    /// Pre-filled prompt text.
    pub initial: Vec<u8>,
}

/// Confirmation prompt to answer with `Some(b"y")` or `None` via
/// [`Tree::answer_prompt`].
///
/// [`Tree::answer_prompt`]: crate::tree::Tree::answer_prompt
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmRequest {
    pub label: Vec<u8>,
    /// When [`PromptAccept::AutoAccept`], answer `Some(b"y")` without asking
    /// the user.
    pub auto_accept: PromptAccept,
}

/// What to do after executing [`KeyOutcome::RunCommands`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AfterCommands {
    /// Exit the chooser mode (`P` in `choose-buffer`).
    Close,
    /// Stay open and rebuild the tree (`:` in `choose-tree`).
    Rebuild,
}

/// Detach action requested for clients in `choose-client`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientDetachMode {
    /// Detach without hanging up (`d` / `D`).
    Detach,
    /// Detach and send `SIGHUP` (`x` / `X`).
    DetachKill,
    /// Suspend the client (`z` / `Z`).
    Suspend,
}

/// Value to open in an external editor for [`CustomizeRequest::OpenEditor`]
/// (`e` key).
///
/// Each variant names the target and carries its current raw `value` bytes to
/// seed the temporary file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CustomizeEditorTarget {
    Option {
        name: Vec<u8>,
        array_key: Option<Vec<u8>>,
        scope: CustomizeScope,
        value: Vec<u8>,
    },
    KeyCommand {
        table: Vec<u8>,
        key: KeyCode,
        value: Vec<u8>,
    },
    KeyNote {
        table: Vec<u8>,
        key: KeyCode,
        value: Vec<u8>,
    },
    Environment {
        name: Vec<u8>,
        scope: CustomizeScope,
        value: Vec<u8>,
    },
}

/// State mutation requested by `customize-mode`, delivered in
/// [`CallerRequest::Customize`].
///
/// Each variant describes one option, hook, environment, key-binding, bulk
/// reset/unset, or editor action to apply before rebuilding the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CustomizeRequest {
    ToggleOptionFlag {
        name: Vec<u8>,
        scope: CustomizeScope,
    },
    CycleOptionChoice {
        name: Vec<u8>,
        scope: CustomizeScope,
    },
    SetOption {
        name: Vec<u8>,
        array_key: Option<Vec<u8>>,
        scope: CustomizeScope,
        is_hook: bool,
        value: Vec<u8>,
    },
    RenameArrayKey {
        name: Vec<u8>,
        old_key: Vec<u8>,
        new_key: Vec<u8>,
        scope: CustomizeScope,
    },
    AddUserOption {
        name: Vec<u8>,
        value: Vec<u8>,
        scope: CustomizeScope,
        is_hook: bool,
    },
    SetEnvironment {
        name: Vec<u8>,
        scope: CustomizeScope,
        value: Vec<u8>,
    },
    /// Add an environment variable (`Some(value)`) or a removal entry
    /// (`None`, from `-NAME`).
    AddEnvironment {
        name: Vec<u8>,
        scope: CustomizeScope,
        value: Option<Vec<u8>>,
    },
    ToggleKeyRepeat {
        table: Vec<u8>,
        key: KeyCode,
    },
    SetKeyCommand {
        table: Vec<u8>,
        key: KeyCode,
        command: Vec<u8>,
    },
    SetKeyNote {
        table: Vec<u8>,
        key: KeyCode,
        note: Vec<u8>,
    },
    AddKeyBinding {
        table: Vec<u8>,
        key: KeyCode,
        command: Vec<u8>,
    },
    /// Reset options or key bindings to tmux defaults (`d` / `D`, or `u` / `U`
    /// on global built-in options).
    ResetItems(Vec<ItemId>),
    /// Unset options, environment entries, or key bindings (`u` / `U`).
    UnsetItems(Vec<ItemId>),
    /// Mixed bulk `U` on tagged items where some reset to default and others
    /// unset.
    ChangeItems {
        reset: Vec<ItemId>,
        unset: Vec<ItemId>,
    },
    /// Open an option, environment value, key command, or key note in an
    /// external editor (`e`).
    OpenEditor(CustomizeEditorTarget),
}

/// Host state action requested by a [`Tree`], delivered in
/// [`KeyOutcome::Request`].
///
/// [`Tree`]: crate::tree::Tree
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallerRequest {
    /// Set the marked pane from this item (`m` in `choose-tree`).
    SetMarked(ItemId),
    /// Clear the marked pane (`M` in `choose-tree`).
    ClearMarked,
    /// Swap two sibling windows in the same session (`J`, `K`, `S-Up`,
    /// `S-Down`).
    SwapWindows { current: ItemId, other: ItemId },
    /// Kill the confirmed session, window, or pane items (`x` / `X`).
    KillTreeItems(Vec<ItemId>),
    /// Delete the selected or tagged paste buffers (`d` / `D`).
    DeleteBuffers(Vec<ItemId>),
    /// Open the selected paste buffer in an external editor (`e`).
    EditBuffer(ItemId),
    /// Detach or suspend the selected or tagged clients (`d`/`x`/`z`,
    /// `D`/`X`/`Z`).
    DetachClients {
        ids: Vec<ItemId>,
        mode: ClientDetachMode,
    },
    /// Apply a `customize-mode` edit or editor request.
    Customize(CustomizeRequest),
}

/// Result of driving a [`Tree`] with input or a prompt answer.
///
/// [`Tree`]: crate::tree::Tree
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    /// Input had no effect; no redraw is needed.
    Unchanged,
    /// Internal tree state changed; redraw the chooser.
    Changed,
    /// Filter or visibility flags changed; rebuild items with
    /// [`Tree::rebuild`].
    ///
    /// [`Tree::rebuild`]: crate::tree::Tree::rebuild
    NeedsRebuild,
    /// Exit the chooser without running a command.
    Closed,
    /// Item was chosen (`Enter`, shortcut key, or `p`); run `command` (already
    /// expanded through [`replace_template`]) and close.
    ///
    /// [`replace_template`]: crate::tree::replace_template
    Chosen {
        id: ItemId,
        target: Vec<u8>,
        command: Vec<u8>,
    },
    /// Run each expanded command in order, then follow `after`.
    RunCommands {
        commands: Vec<Vec<u8>>,
        after: AfterCommands,
    },
    /// Open an interactive prompt and send the reply to
    /// [`Tree::answer_prompt`].
    ///
    /// [`Tree::answer_prompt`]: crate::tree::Tree::answer_prompt
    Prompt(PromptRequest),
    /// Ask for confirmation (or auto-accept) and send `Some(b"y")` or `None`
    /// to [`Tree::answer_prompt`].
    ///
    /// [`Tree::answer_prompt`]: crate::tree::Tree::answer_prompt
    Confirm(ConfirmRequest),
    /// Execute a host state mutation, then rebuild the chooser as appropriate.
    Request(CallerRequest),
    /// Display an error or status message to the client.
    Message(Vec<u8>),
}

/// Result of [`Tree::rebuild`].
///
/// [`Tree::rebuild`]: crate::tree::Tree::rebuild
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RebuildOutcome {
    /// New items were installed and sorted.
    Ready,
    /// Filtered input was empty; call [`Tree::rebuild_unfiltered`] with the
    /// unfiltered items.
    ///
    /// [`Tree::rebuild_unfiltered`]: crate::tree::Tree::rebuild_unfiltered
    FilterNoMatches,
}
