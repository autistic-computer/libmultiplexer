use std::mem::offset_of;

use multiplexer_engine::{
    AlternateScreen, CellStyle, ClientDetails, ClientFlags, ClientKind, ClientTheme,
    ClockModeStyle, ControlPaneOutput, CursorShape, PaneClockSettings, PaneColours,
    PaneCopySettingsView, PaneCursor, PaneExitStatus, PaneHistory, PaneMeta, PaneModeInfo,
    PaneOutput, PaneProgressBar, PaneScrollRegion, PaneTerminalModes, ProgressBarState,
    PromptViewBuffer, SessionDetails, StatusDrawBuffer, SwitchViewBuffer, SwitchViewRow,
    TreePreviewKind, TreePreviewSlot, TreeViewBuffer, TreeViewRow,
};
use multiplexer_modes::{
    prompt::{PromptFlags, PromptMode, PromptType},
    tree::{PreviewMode, PreviewView, SortOrder},
};
use multiplexer_state::keys::{
    BracketedPasteMode, CursorKeyMode, ExtendedKeysFormat, ExtendedKeysMode, KeypadMode,
    PaneKeyModes,
};

use crate::{
    abi::{
        ALT_SCREEN_ALTERNATE, ALT_SCREEN_NORMAL, BRACKETED_PASTE_DISABLED, BRACKETED_PASTE_ENABLED,
        CLIENT_CONTROL, CLIENT_TERMINAL, CLIENT_THEME_DARK, CLIENT_THEME_LIGHT,
        CURSOR_KEYS_APPLICATION, CURSOR_KEYS_NORMAL, CURSOR_SHAPE_BAR, CURSOR_SHAPE_BLOCK,
        CURSOR_SHAPE_DEFAULT, CURSOR_SHAPE_UNDERLINE, EXTENDED_KEYS_FORMAT_CSI_U,
        EXTENDED_KEYS_FORMAT_XTERM, EXTENDED_KEYS_MODE1, EXTENDED_KEYS_MODE2,
        EXTENDED_KEYS_STANDARD, KEYPAD_APPLICATION, KEYPAD_NORMAL, MuxPaneColours, MuxPaneCursor,
        MuxPaneHistory, MuxPaneKeyModes, MuxPaneOutput, MuxPaneProgressBar, MuxPaneScrollRegion,
        PANE_EXIT_EXITED, PANE_EXIT_SIGNALED, PROGRESS_BAR_ERROR, PROGRESS_BAR_HIDDEN,
        PROGRESS_BAR_INDETERMINATE, PROGRESS_BAR_NORMAL, PROGRESS_BAR_PAUSED, SliceOut,
        TERM_MODE_FOCUS_EVENTS, TERM_MODE_INSERT, TERM_MODE_ORIGIN, TERM_MODE_SYNCHRONIZED_OUTPUT,
        TERM_MODE_THEME_UPDATES, TERM_MODE_WRAP, assert_field_type,
    },
    copy_abi::encode_copy_settings,
    status::Failure,
    view_abi::{
        MuxCellStyle, MuxViewStatusLine, count_u32, encode_cell_style, encode_pane_mode,
        encode_status_line_info, opt_u32,
    },
};

pub(crate) const CLIENT_FLAG_ATTACHED: u32 = 1 << 0;
pub(crate) const CLIENT_FLAG_FOCUSED: u32 = 1 << 1;
pub(crate) const CLIENT_FLAG_CONTROL: u32 = 1 << 2;
pub(crate) const CLIENT_FLAG_IGNORESIZE: u32 = 1 << 3;
pub(crate) const CLIENT_FLAG_NO_DETACH_ON_DESTROY: u32 = 1 << 4;
pub(crate) const CLIENT_FLAG_CONTROL_NOOUTPUT: u32 = 1 << 5;
pub(crate) const CLIENT_FLAG_CONTROL_WAITEXIT: u32 = 1 << 6;
pub(crate) const CLIENT_FLAG_CONTROL_NEWLAYOUTS: u32 = 1 << 7;
pub(crate) const CLIENT_FLAG_CONTROL_PAUSEAFTER: u32 = 1 << 8;
pub(crate) const CLIENT_FLAG_READONLY: u32 = 1 << 9;
pub(crate) const CLIENT_FLAG_SUSPENDED: u32 = 1 << 10;
pub(crate) const CLIENT_FLAG_UTF8: u32 = 1 << 11;
pub(crate) const CLIENT_FLAG_STATUSOFF: u32 = 1 << 12;
pub(crate) const CLIENT_FLAG_STATUSFORCE: u32 = 1 << 13;
pub(crate) const CLIENT_FLAG_SIZECHANGED: u32 = 1 << 14;
pub(crate) const CLIENT_FLAG_WINDOWSIZECHANGED: u32 = 1 << 15;
pub(crate) const CLIENT_FLAG_DETACHING: u32 = 1 << 16;
pub(crate) const CLIENT_FLAG_DEAD: u32 = 1 << 17;
pub(crate) const CLIENT_FLAG_FROZEN: u32 = 1 << 18;

const _: () = {
    assert!(ClientFlags::ATTACHED.bits() == CLIENT_FLAG_ATTACHED);
    assert!(ClientFlags::FOCUSED.bits() == CLIENT_FLAG_FOCUSED);
    assert!(ClientFlags::CONTROL.bits() == CLIENT_FLAG_CONTROL);
    assert!(ClientFlags::IGNORESIZE.bits() == CLIENT_FLAG_IGNORESIZE);
    assert!(ClientFlags::NO_DETACH_ON_DESTROY.bits() == CLIENT_FLAG_NO_DETACH_ON_DESTROY);
    assert!(ClientFlags::CONTROL_NOOUTPUT.bits() == CLIENT_FLAG_CONTROL_NOOUTPUT);
    assert!(ClientFlags::CONTROL_WAITEXIT.bits() == CLIENT_FLAG_CONTROL_WAITEXIT);
    assert!(ClientFlags::CONTROL_NEWLAYOUTS.bits() == CLIENT_FLAG_CONTROL_NEWLAYOUTS);
    assert!(ClientFlags::CONTROL_PAUSEAFTER.bits() == CLIENT_FLAG_CONTROL_PAUSEAFTER);
    assert!(ClientFlags::READONLY.bits() == CLIENT_FLAG_READONLY);
    assert!(ClientFlags::SUSPENDED.bits() == CLIENT_FLAG_SUSPENDED);
    assert!(ClientFlags::UTF8.bits() == CLIENT_FLAG_UTF8);
    assert!(ClientFlags::STATUSOFF.bits() == CLIENT_FLAG_STATUSOFF);
    assert!(ClientFlags::STATUSFORCE.bits() == CLIENT_FLAG_STATUSFORCE);
    assert!(ClientFlags::SIZECHANGED.bits() == CLIENT_FLAG_SIZECHANGED);
    assert!(ClientFlags::WINDOWSIZECHANGED.bits() == CLIENT_FLAG_WINDOWSIZECHANGED);
    assert!(ClientFlags::DETACHING.bits() == CLIENT_FLAG_DETACHING);
    assert!(ClientFlags::DEAD.bits() == CLIENT_FLAG_DEAD);
    assert!(ClientFlags::FROZEN.bits() == CLIENT_FLAG_FROZEN);
};

pub(crate) const CLIENT_OVERLAY_MENU: u32 = 1 << 0;
pub(crate) const CLIENT_OVERLAY_POPUP: u32 = 1 << 1;
pub(crate) const CLIENT_OVERLAY_PROMPT: u32 = 1 << 2;
pub(crate) const CLIENT_OVERLAY_MESSAGE: u32 = 1 << 3;

pub(crate) const CONTROL_PANE_SHOULD_WRITE: u32 = 1 << 0;
pub(crate) const CONTROL_PANE_IN_SESSION: u32 = 1 << 1;
pub(crate) const CONTROL_PANE_CLIENT_SUPPRESSED: u32 = 1 << 2;
pub(crate) const CONTROL_PANE_OFF: u32 = 1 << 3;
pub(crate) const CONTROL_PANE_PAUSED: u32 = 1 << 4;
pub(crate) const CONTROL_PANE_HAS_PAUSE_AFTER: u32 = 1 << 5;

pub(crate) const PANE_FACT_FLAG_HAS_CURSOR_CHAR: u32 = 1 << 0;
pub(crate) const PANE_FACT_FLAG_HAS_SCROLL_REGION: u32 = 1 << 1;
pub(crate) const PANE_FACT_FLAG_HAS_TABS: u32 = 1 << 2;
pub(crate) const PANE_FACT_FLAG_PIPE_OPEN: u32 = 1 << 3;
pub(crate) const PANE_FACT_FLAG_HAS_PIPE_PID: u32 = 1 << 4;
pub(crate) const PANE_FACT_FLAG_HAS_DEAD_TIME: u32 = 1 << 5;
pub(crate) const PANE_FACT_FLAG_HAS_LAST_THEME: u32 = 1 << 6;
pub(crate) const PANE_FACT_FLAG_FOCUSED: u32 = 1 << 7;
pub(crate) const PANE_FACT_FLAG_CMD_RUNNING: u32 = 1 << 8;
pub(crate) const PANE_FACT_FLAG_HAS_CMD_STATUS: u32 = 1 << 9;
pub(crate) const PANE_FACT_FLAG_HAS_DEAD_STATUS: u32 = 1 << 10;
pub(crate) const PANE_FACT_FLAG_INPUT_OFF: u32 = 1 << 11;
pub(crate) const PANE_FACT_FLAG_EMPTY: u32 = 1 << 12;
pub(crate) const PANE_FACT_FLAG_HAS_LAST_PROMPT: u32 = 1 << 13;
pub(crate) const PANE_FACT_FLAG_HAS_CMD_START: u32 = 1 << 14;
pub(crate) const PANE_FACT_FLAG_HAS_CMD_END: u32 = 1 << 15;
pub(crate) const PANE_FACT_FLAG_SB_AUTO_VISIBLE: u32 = 1 << 16;
pub(crate) const PANE_FACT_FLAG_SB_AUTO_HOVER: u32 = 1 << 17;

pub(crate) const PANE_BYTES_TITLE: u32 = 1;
pub(crate) const PANE_BYTES_WORKING_DIRECTORY: u32 = 2;
pub(crate) const PANE_BYTES_CURRENT_COMMAND: u32 = 3;
pub(crate) const PANE_BYTES_CURSOR_CHARACTER: u32 = 4;
pub(crate) const PANE_BYTES_SEARCH_STRING: u32 = 5;
pub(crate) const PANE_BYTES_PATH: u32 = 6;
pub(crate) const PANE_BYTES_TTY: u32 = 7;
pub(crate) const PANE_BYTES_START_PATH: u32 = 8;
pub(crate) const PANE_BYTES_SHELL: u32 = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneFactBytesField {
    Title,
    WorkingDirectory,
    CurrentCommand,
    CursorCharacter,
    SearchString,
    Path,
    Tty,
    StartPath,
    Shell,
}

pub(crate) fn decode_pane_fact_bytes_field(field: u32) -> Result<PaneFactBytesField, Failure> {
    match field {
        PANE_BYTES_TITLE => Ok(PaneFactBytesField::Title),
        PANE_BYTES_WORKING_DIRECTORY => Ok(PaneFactBytesField::WorkingDirectory),
        PANE_BYTES_CURRENT_COMMAND => Ok(PaneFactBytesField::CurrentCommand),
        PANE_BYTES_CURSOR_CHARACTER => Ok(PaneFactBytesField::CursorCharacter),
        PANE_BYTES_SEARCH_STRING => Ok(PaneFactBytesField::SearchString),
        PANE_BYTES_PATH => Ok(PaneFactBytesField::Path),
        PANE_BYTES_TTY => Ok(PaneFactBytesField::Tty),
        PANE_BYTES_START_PATH => Ok(PaneFactBytesField::StartPath),
        PANE_BYTES_SHELL => Ok(PaneFactBytesField::Shell),
        other => Err(Failure::argument(format!(
            "invalid pane bytes field {other}"
        ))),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneCopyBytesField {
    SearchText,
    JumpChar,
    WordSeparators,
    PositionFormat,
}

pub(crate) fn decode_pane_copy_bytes_field(field: u32) -> Result<PaneCopyBytesField, Failure> {
    match field {
        PANE_COPY_BYTES_SEARCH_TEXT => Ok(PaneCopyBytesField::SearchText),
        PANE_COPY_BYTES_JUMP_CHAR => Ok(PaneCopyBytesField::JumpChar),
        PANE_COPY_BYTES_WORD_SEPARATORS => Ok(PaneCopyBytesField::WordSeparators),
        PANE_COPY_BYTES_POSITION_FORMAT => Ok(PaneCopyBytesField::PositionFormat),
        other => Err(Failure::argument(format!(
            "invalid pane copy bytes field {other}"
        ))),
    }
}

pub(crate) const CLOCK_STYLE_12: u32 = 0;
pub(crate) const CLOCK_STYLE_24: u32 = 1;
pub(crate) const CLOCK_STYLE_12_SECONDS: u32 = 2;
pub(crate) const CLOCK_STYLE_24_SECONDS: u32 = 3;

pub(crate) const PANE_COPY_BYTES_SEARCH_TEXT: u32 = 1;
pub(crate) const PANE_COPY_BYTES_JUMP_CHAR: u32 = 2;
pub(crate) const PANE_COPY_BYTES_WORD_SEPARATORS: u32 = 3;
pub(crate) const PANE_COPY_BYTES_POSITION_FORMAT: u32 = 4;

pub(crate) const PROMPT_MODE_EMACS: u32 = 1;
pub(crate) const PROMPT_MODE_VI_INSERT: u32 = 2;
pub(crate) const PROMPT_MODE_VI_COMMAND: u32 = 3;

pub(crate) const PROMPT_TYPE_COMMAND: u32 = 1;
pub(crate) const PROMPT_TYPE_SEARCH: u32 = 2;

pub(crate) const PROMPT_FLAG_SINGLE: u32 = 0x0001;
pub(crate) const PROMPT_FLAG_NUMERIC: u32 = 0x0002;
pub(crate) const PROMPT_FLAG_INCREMENTAL: u32 = 0x0004;
pub(crate) const PROMPT_FLAG_NOFORMAT: u32 = 0x0008;
pub(crate) const PROMPT_FLAG_KEY: u32 = 0x0010;
pub(crate) const PROMPT_FLAG_ACCEPT: u32 = 0x0020;
pub(crate) const PROMPT_FLAG_QUOTENEXT: u32 = 0x0040;
pub(crate) const PROMPT_FLAG_BSPACE_EXIT: u32 = 0x0080;
pub(crate) const PROMPT_FLAG_NOFREEZE: u32 = 0x0100;
pub(crate) const PROMPT_FLAG_COMMAND_MODE: u32 = 0x0200;
pub(crate) const PROMPT_FLAG_IS_PANE: u32 = 0x0400;
pub(crate) const PROMPT_FLAG_IS_MODE: u32 = 0x0800;
pub(crate) const PROMPT_FLAG_EDIT_ARROWS: u32 = 0x1000;

const _: () = {
    assert!(PromptFlags::SINGLE.bits() == PROMPT_FLAG_SINGLE);
    assert!(PromptFlags::NUMERIC.bits() == PROMPT_FLAG_NUMERIC);
    assert!(PromptFlags::INCREMENTAL.bits() == PROMPT_FLAG_INCREMENTAL);
    assert!(PromptFlags::NOFORMAT.bits() == PROMPT_FLAG_NOFORMAT);
    assert!(PromptFlags::KEY.bits() == PROMPT_FLAG_KEY);
    assert!(PromptFlags::ACCEPT.bits() == PROMPT_FLAG_ACCEPT);
    assert!(PromptFlags::QUOTENEXT.bits() == PROMPT_FLAG_QUOTENEXT);
    assert!(PromptFlags::BSPACE_EXIT.bits() == PROMPT_FLAG_BSPACE_EXIT);
    assert!(PromptFlags::NOFREEZE.bits() == PROMPT_FLAG_NOFREEZE);
    assert!(PromptFlags::COMMAND_MODE.bits() == PROMPT_FLAG_COMMAND_MODE);
    assert!(PromptFlags::IS_PANE.bits() == PROMPT_FLAG_IS_PANE);
    assert!(PromptFlags::IS_MODE.bits() == PROMPT_FLAG_IS_MODE);
    assert!(PromptFlags::EDIT_ARROWS.bits() == PROMPT_FLAG_EDIT_ARROWS);
};

pub(crate) const TREE_SORT_NONE: u32 = 0;
pub(crate) const TREE_SORT_ACTIVITY: u32 = 1;
pub(crate) const TREE_SORT_CREATION: u32 = 2;
pub(crate) const TREE_SORT_INDEX: u32 = 3;
pub(crate) const TREE_SORT_MODIFIER: u32 = 4;
pub(crate) const TREE_SORT_NAME: u32 = 5;
pub(crate) const TREE_SORT_ORDER: u32 = 6;
pub(crate) const TREE_SORT_SIZE: u32 = 7;
pub(crate) const TREE_SORT_Z: u32 = 8;

pub(crate) const TREE_PREVIEW_OFF: u32 = 0;
pub(crate) const TREE_PREVIEW_NORMAL: u32 = 1;
pub(crate) const TREE_PREVIEW_BIG: u32 = 2;

pub(crate) const TREE_PREVIEW_VIEW_PREVIEW: u32 = 0;
pub(crate) const TREE_PREVIEW_VIEW_INFO: u32 = 1;

pub(crate) const TREE_PREVIEW_KIND_NONE: u32 = 0;
pub(crate) const TREE_PREVIEW_KIND_PANE_SLOTS: u32 = 1;
pub(crate) const TREE_PREVIEW_KIND_LINES: u32 = 2;

pub(crate) const TREE_FLAG_SORT_REVERSED: u32 = 1 << 0;
pub(crate) const TREE_FLAG_PREVIEW_VISIBLE: u32 = 1 << 1;
pub(crate) const TREE_FLAG_PREVIEW_SCROLL_LEFT: u32 = 1 << 2;
pub(crate) const TREE_FLAG_PREVIEW_SCROLL_RIGHT: u32 = 1 << 3;
pub(crate) const TREE_FLAG_FILTER_ACTIVE: u32 = 1 << 4;
pub(crate) const TREE_FLAG_FILTER_NO_MATCHES: u32 = 1 << 5;
pub(crate) const TREE_FLAG_SEARCH_ACTIVE: u32 = 1 << 6;
pub(crate) const TREE_FLAG_SEARCH_BACKWARD: u32 = 1 << 7;
pub(crate) const TREE_FLAG_SEARCH_ICASE: u32 = 1 << 8;
pub(crate) const TREE_FLAG_HAS_PROMPT: u32 = 1 << 9;
pub(crate) const TREE_FLAG_PROMPT_TOP: u32 = 1 << 10;
pub(crate) const TREE_FLAG_HELP_VISIBLE: u32 = 1 << 11;
pub(crate) const TREE_FLAG_HIDE_PREVIEW_THIS_PANE: u32 = 1 << 12;
pub(crate) const TREE_FLAG_PREVIEW_STATUS_TOP: u32 = 1 << 13;
pub(crate) const TREE_FLAG_WAITING_VISIBLE: u32 = 1 << 14;

pub(crate) const TREE_ROW_SELECTED: u32 = 1 << 0;
pub(crate) const TREE_ROW_TAGGED: u32 = 1 << 1;
pub(crate) const TREE_ROW_EXPANDED: u32 = 1 << 2;
pub(crate) const TREE_ROW_HAS_CHILDREN: u32 = 1 << 3;

pub(crate) const TREE_SLOT_ACTIVE: u32 = 1 << 0;
pub(crate) const TREE_SLOT_HIDE_CONTENT: u32 = 1 << 1;
pub(crate) const TREE_SLOT_HAS_LABEL: u32 = 1 << 2;
pub(crate) const TREE_SLOT_HAS_PANE: u32 = 1 << 3;
pub(crate) const TREE_SLOT_HAS_WINDOW: u32 = 1 << 4;
pub(crate) const TREE_SLOT_HAS_WINDOW_INDEX: u32 = 1 << 5;
pub(crate) const TREE_SLOT_HAS_SESSION: u32 = 1 << 6;
pub(crate) const TREE_SLOT_HAS_CLIENT: u32 = 1 << 7;

/// Session metadata read by [`mux_read_session_info`].
///
/// Timestamps are in seconds since the Unix epoch; dimensions are in cells;
/// `*_len` fields give byte lengths for [`mux_read_session_name`] and
/// [`mux_read_session_group`].
///
/// [`mux_read_session_info`]: crate::mux_read_session_info
/// [`mux_read_session_name`]: crate::mux_read_session_name
/// [`mux_read_session_group`]: crate::mux_read_session_group
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxSessionInfo {
    pub id: u32,
    pub window_count: u32,
    pub current_window_index: u32,
    /// `0` or `1`; when `0`, `last_window_index` is `0`.
    pub has_last_window_index: u32,
    pub last_window_index: u32,
    pub attached_count: u32,
    pub default_width: u32,
    pub default_height: u32,
    pub name_len: u32,
    /// `0` or `1`; when `0`, `group_len` is `0`.
    pub has_group: u32,
    pub group_len: u32,
    /// Padding; always `0`.
    pub pad: u32,
    pub created_sec: i64,
    pub activity_sec: i64,
}

const _: () = {
    assert!(size_of::<MuxSessionInfo>() == 64);
    assert!(size_of::<MuxSessionInfo>() == size_of::<u32>() * 12 + size_of::<i64>() * 2);
    assert!(align_of::<MuxSessionInfo>() == 8);
    assert!(offset_of!(MuxSessionInfo, id) == 0);
    assert!(offset_of!(MuxSessionInfo, window_count) == 4);
    assert!(offset_of!(MuxSessionInfo, current_window_index) == 8);
    assert!(offset_of!(MuxSessionInfo, has_last_window_index) == 12);
    assert!(offset_of!(MuxSessionInfo, last_window_index) == 16);
    assert!(offset_of!(MuxSessionInfo, attached_count) == 20);
    assert!(offset_of!(MuxSessionInfo, default_width) == 24);
    assert!(offset_of!(MuxSessionInfo, default_height) == 28);
    assert!(offset_of!(MuxSessionInfo, name_len) == 32);
    assert!(offset_of!(MuxSessionInfo, has_group) == 36);
    assert!(offset_of!(MuxSessionInfo, group_len) == 40);
    assert!(offset_of!(MuxSessionInfo, pad) == 44);
    assert!(offset_of!(MuxSessionInfo, created_sec) == 48);
    assert!(offset_of!(MuxSessionInfo, activity_sec) == 56);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.id);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.window_count);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.current_window_index);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.has_last_window_index);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.last_window_index);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.attached_count);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.default_width);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.default_height);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.name_len);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.has_group);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.group_len);
    assert_field_type::<MuxSessionInfo, _, u32>(|s| &raw const s.pad);
    assert_field_type::<MuxSessionInfo, _, i64>(|s| &raw const s.created_sec);
    assert_field_type::<MuxSessionInfo, _, i64>(|s| &raw const s.activity_sec);
};

/// Detailed client state read by [`mux_read_client_details`].
///
/// `width` and `height` are in cells; `cell_width` and `cell_height` are in
/// pixels (`0` if unknown). Each `has_*` flag is `0` or `1` with its paired
/// field set to `0` when `0`. `*_len` fields give byte lengths for the paired
/// `mux_read_client_*` readers. Timestamps are Unix epoch seconds (with
/// `activity_usec` microseconds).
///
/// [`mux_read_client_details`]: crate::mux_read_client_details
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxClientDetails {
    pub id: u32,
    /// `MUX_CLIENT_TERMINAL` (`1`) or `MUX_CLIENT_CONTROL` (`2`).
    pub kind: u32,
    pub has_session: u32,
    pub session_id: u32,
    pub has_last_session: u32,
    pub last_session_id: u32,
    pub width: u32,
    pub height: u32,
    pub cell_width: u32,
    pub cell_height: u32,
    /// Bitmask of `MUX_CLIENT_FLAG_*` flags.
    pub flags: u32,
    /// Bitmask of `MUX_TERM_FEATURE_*` flags.
    pub features: u32,
    pub has_theme: u32,
    /// `MUX_CLIENT_THEME_*` constant when `has_theme == 1`; `0` otherwise.
    pub theme: u32,
    pub has_pan_window: u32,
    pub pan_window_id: u32,
    pub pan_ox: u32,
    pub pan_oy: u32,
    pub pan_oox: u32,
    pub pan_ooy: u32,
    pub pan_osx: u32,
    pub pan_osy: u32,
    /// `1` if viewport panning is active, `0` otherwise.
    pub pan_oflag: u32,
    /// Bitmask of `MUX_CLIENT_OVERLAY_*` active overlay flags.
    pub overlay_flags: u32,
    pub name_len: u32,
    pub tty_len: u32,
    pub key_table_len: u32,
    pub message_len: u32,
    pub created_sec: i64,
    pub activity_sec: i64,
    pub activity_usec: i64,
}

const _: () = {
    assert!(size_of::<MuxClientDetails>() == 136);
    assert!(size_of::<MuxClientDetails>() == size_of::<u32>() * 28 + size_of::<i64>() * 3);
    assert!(align_of::<MuxClientDetails>() == 8);
    assert!(offset_of!(MuxClientDetails, id) == 0);
    assert!(offset_of!(MuxClientDetails, kind) == 4);
    assert!(offset_of!(MuxClientDetails, has_session) == 8);
    assert!(offset_of!(MuxClientDetails, session_id) == 12);
    assert!(offset_of!(MuxClientDetails, has_last_session) == 16);
    assert!(offset_of!(MuxClientDetails, last_session_id) == 20);
    assert!(offset_of!(MuxClientDetails, width) == 24);
    assert!(offset_of!(MuxClientDetails, height) == 28);
    assert!(offset_of!(MuxClientDetails, cell_width) == 32);
    assert!(offset_of!(MuxClientDetails, cell_height) == 36);
    assert!(offset_of!(MuxClientDetails, flags) == 40);
    assert!(offset_of!(MuxClientDetails, features) == 44);
    assert!(offset_of!(MuxClientDetails, has_theme) == 48);
    assert!(offset_of!(MuxClientDetails, theme) == 52);
    assert!(offset_of!(MuxClientDetails, has_pan_window) == 56);
    assert!(offset_of!(MuxClientDetails, pan_window_id) == 60);
    assert!(offset_of!(MuxClientDetails, pan_ox) == 64);
    assert!(offset_of!(MuxClientDetails, pan_oy) == 68);
    assert!(offset_of!(MuxClientDetails, pan_oox) == 72);
    assert!(offset_of!(MuxClientDetails, pan_ooy) == 76);
    assert!(offset_of!(MuxClientDetails, pan_osx) == 80);
    assert!(offset_of!(MuxClientDetails, pan_osy) == 84);
    assert!(offset_of!(MuxClientDetails, pan_oflag) == 88);
    assert!(offset_of!(MuxClientDetails, overlay_flags) == 92);
    assert!(offset_of!(MuxClientDetails, name_len) == 96);
    assert!(offset_of!(MuxClientDetails, tty_len) == 100);
    assert!(offset_of!(MuxClientDetails, key_table_len) == 104);
    assert!(offset_of!(MuxClientDetails, message_len) == 108);
    assert!(offset_of!(MuxClientDetails, created_sec) == 112);
    assert!(offset_of!(MuxClientDetails, activity_sec) == 120);
    assert!(offset_of!(MuxClientDetails, activity_usec) == 128);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.id);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.has_session);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.session_id);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.has_last_session);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.last_session_id);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.cell_width);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.cell_height);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.features);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.has_theme);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.theme);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.has_pan_window);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.pan_window_id);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.pan_ox);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.pan_oy);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.pan_oox);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.pan_ooy);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.pan_osx);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.pan_osy);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.pan_oflag);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.overlay_flags);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.name_len);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.tty_len);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.key_table_len);
    assert_field_type::<MuxClientDetails, _, u32>(|s| &raw const s.message_len);
    assert_field_type::<MuxClientDetails, _, i64>(|s| &raw const s.created_sec);
    assert_field_type::<MuxClientDetails, _, i64>(|s| &raw const s.activity_sec);
    assert_field_type::<MuxClientDetails, _, i64>(|s| &raw const s.activity_usec);
};

/// Control-mode `%output` state for one client and one pane, read by
/// [`mux_read_control_pane_output`].
///
/// `flags` is a bitmask of `MUX_CONTROL_PANE_*` bits. `pause_after_ms` holds
/// the client's `pause-after` threshold in milliseconds when
/// `MUX_CONTROL_PANE_HAS_PAUSE_AFTER` is set, or `0` otherwise.
///
/// [`mux_read_control_pane_output`]: crate::mux_read_control_pane_output
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxControlPaneOutput {
    /// Bitmask of `MUX_CONTROL_PANE_*` flags.
    pub flags: u32,
    /// `pause-after` threshold in milliseconds when
    /// `MUX_CONTROL_PANE_HAS_PAUSE_AFTER` is set; `0` otherwise.
    pub pause_after_ms: u32,
}

const _: () = {
    assert!(size_of::<MuxControlPaneOutput>() == 8);
    assert!(size_of::<MuxControlPaneOutput>() == size_of::<u32>() * 2);
    assert!(align_of::<MuxControlPaneOutput>() == 4);
    assert!(offset_of!(MuxControlPaneOutput, flags) == 0);
    assert!(offset_of!(MuxControlPaneOutput, pause_after_ms) == 4);
    assert_field_type::<MuxControlPaneOutput, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxControlPaneOutput, _, u32>(|s| &raw const s.pause_after_ms);
};

/// Stored pane metadata and terminal facts read by [`mux_read_pane_facts`].
///
/// Presence of optional fields is indicated by `MUX_PANE_FACT_FLAG_*` bits in
/// `flags`; absent fields hold `0`. `*_len` fields give byte lengths for
/// [`mux_read_pane_fact_bytes`], `tabs_count` for [`mux_read_pane_tabs`], and
/// `start_command_count` for [`mux_read_pane_start_command`]. `*_sec` fields
/// are Unix epoch seconds; `*_ms` fields are engine clock milliseconds.
///
/// [`mux_read_pane_facts`]: crate::mux_read_pane_facts
/// [`mux_read_pane_fact_bytes`]: crate::mux_read_pane_fact_bytes
/// [`mux_read_pane_tabs`]: crate::mux_read_pane_tabs
/// [`mux_read_pane_start_command`]: crate::mux_read_pane_start_command
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneFacts {
    pub pane_id: u32,
    pub current_pid: u32,
    /// `MUX_ALT_SCREEN_NORMAL` (`0`) or `MUX_ALT_SCREEN_ALTERNATE` (`1`).
    pub alternate_screen: u32,
    /// Bitmask of `MUX_MOUSE_MODE_*` flags.
    pub mouse_modes: u32,
    /// Bitmask of `MUX_TERM_MODE_*` flags.
    pub terminal_modes: u32,
    /// Bitmask of `MUX_PANE_FACT_FLAG_*` presence and status flags.
    pub flags: u32,
    pub pipe_pid: u32,
    /// `MUX_CLIENT_THEME_*` when `MUX_PANE_FACT_FLAG_HAS_LAST_THEME` is set.
    pub last_theme: u32,
    pub cmd_status: i32,
    /// `MUX_PANE_EXIT_*` when `MUX_PANE_FACT_FLAG_HAS_DEAD_STATUS` is set.
    pub dead_exit_kind: u32,
    pub dead_exit_code: i32,
    pub tabs_count: u32,
    pub title_len: u32,
    pub working_directory_len: u32,
    pub current_command_len: u32,
    pub cursor_character_len: u32,
    pub search_string_len: u32,
    pub path_len: u32,
    pub tty_len: u32,
    pub start_path_len: u32,
    pub shell_len: u32,
    pub sb_slider_y: u32,
    pub sb_slider_h: u32,
    pub start_command_count: u32,
    pub dead_time_sec: i64,
    pub last_prompt_sec: i64,
    pub cmd_start_sec: i64,
    pub cmd_end_sec: i64,
    pub last_activity_ms: u64,
    pub last_bell_ms: u64,
    pub key_modes: MuxPaneKeyModes,
    pub history: MuxPaneHistory,
    pub output: MuxPaneOutput,
    pub cursor: MuxPaneCursor,
    pub progress_bar: MuxPaneProgressBar,
    pub colours: MuxPaneColours,
    pub scroll_region: MuxPaneScrollRegion,
}

const _: () = {
    assert!(size_of::<MuxPaneFacts>() == 304);
    assert!(
        size_of::<MuxPaneFacts>()
            == size_of::<u32>() * 22
                + size_of::<i32>() * 2
                + size_of::<i64>() * 4
                + size_of::<u64>() * 2
                + size_of::<MuxPaneKeyModes>()
                + size_of::<MuxPaneHistory>()
                + size_of::<MuxPaneOutput>()
                + size_of::<MuxPaneCursor>()
                + size_of::<MuxPaneProgressBar>()
                + size_of::<MuxPaneColours>()
                + size_of::<MuxPaneScrollRegion>()
    );
    assert!(align_of::<MuxPaneFacts>() == 8);
    assert!(offset_of!(MuxPaneFacts, pane_id) == 0);
    assert!(offset_of!(MuxPaneFacts, current_pid) == 4);
    assert!(offset_of!(MuxPaneFacts, alternate_screen) == 8);
    assert!(offset_of!(MuxPaneFacts, mouse_modes) == 12);
    assert!(offset_of!(MuxPaneFacts, terminal_modes) == 16);
    assert!(offset_of!(MuxPaneFacts, flags) == 20);
    assert!(offset_of!(MuxPaneFacts, pipe_pid) == 24);
    assert!(offset_of!(MuxPaneFacts, last_theme) == 28);
    assert!(offset_of!(MuxPaneFacts, cmd_status) == 32);
    assert!(offset_of!(MuxPaneFacts, dead_exit_kind) == 36);
    assert!(offset_of!(MuxPaneFacts, dead_exit_code) == 40);
    assert!(offset_of!(MuxPaneFacts, tabs_count) == 44);
    assert!(offset_of!(MuxPaneFacts, title_len) == 48);
    assert!(offset_of!(MuxPaneFacts, working_directory_len) == 52);
    assert!(offset_of!(MuxPaneFacts, current_command_len) == 56);
    assert!(offset_of!(MuxPaneFacts, cursor_character_len) == 60);
    assert!(offset_of!(MuxPaneFacts, search_string_len) == 64);
    assert!(offset_of!(MuxPaneFacts, path_len) == 68);
    assert!(offset_of!(MuxPaneFacts, tty_len) == 72);
    assert!(offset_of!(MuxPaneFacts, start_path_len) == 76);
    assert!(offset_of!(MuxPaneFacts, shell_len) == 80);
    assert!(offset_of!(MuxPaneFacts, sb_slider_y) == 84);
    assert!(offset_of!(MuxPaneFacts, sb_slider_h) == 88);
    assert!(offset_of!(MuxPaneFacts, start_command_count) == 92);
    assert!(offset_of!(MuxPaneFacts, dead_time_sec) == 96);
    assert!(offset_of!(MuxPaneFacts, last_prompt_sec) == 104);
    assert!(offset_of!(MuxPaneFacts, cmd_start_sec) == 112);
    assert!(offset_of!(MuxPaneFacts, cmd_end_sec) == 120);
    assert!(offset_of!(MuxPaneFacts, last_activity_ms) == 128);
    assert!(offset_of!(MuxPaneFacts, last_bell_ms) == 136);
    assert!(offset_of!(MuxPaneFacts, key_modes) == 144);
    assert!(offset_of!(MuxPaneFacts, history) == 176);
    assert!(offset_of!(MuxPaneFacts, output) == 216);
    assert!(offset_of!(MuxPaneFacts, cursor) == 232);
    assert!(offset_of!(MuxPaneFacts, progress_bar) == 280);
    assert!(offset_of!(MuxPaneFacts, colours) == 288);
    assert!(offset_of!(MuxPaneFacts, scroll_region) == 296);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.current_pid);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.alternate_screen);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.mouse_modes);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.terminal_modes);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.pipe_pid);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.last_theme);
    assert_field_type::<MuxPaneFacts, _, i32>(|s| &raw const s.cmd_status);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.dead_exit_kind);
    assert_field_type::<MuxPaneFacts, _, i32>(|s| &raw const s.dead_exit_code);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.tabs_count);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.title_len);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.working_directory_len);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.current_command_len);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.cursor_character_len);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.search_string_len);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.path_len);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.tty_len);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.start_path_len);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.shell_len);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.sb_slider_y);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.sb_slider_h);
    assert_field_type::<MuxPaneFacts, _, u32>(|s| &raw const s.start_command_count);
    assert_field_type::<MuxPaneFacts, _, i64>(|s| &raw const s.dead_time_sec);
    assert_field_type::<MuxPaneFacts, _, i64>(|s| &raw const s.last_prompt_sec);
    assert_field_type::<MuxPaneFacts, _, i64>(|s| &raw const s.cmd_start_sec);
    assert_field_type::<MuxPaneFacts, _, i64>(|s| &raw const s.cmd_end_sec);
    assert_field_type::<MuxPaneFacts, _, u64>(|s| &raw const s.last_activity_ms);
    assert_field_type::<MuxPaneFacts, _, u64>(|s| &raw const s.last_bell_ms);
    assert_field_type::<MuxPaneFacts, _, MuxPaneKeyModes>(|s| &raw const s.key_modes);
    assert_field_type::<MuxPaneFacts, _, MuxPaneHistory>(|s| &raw const s.history);
    assert_field_type::<MuxPaneFacts, _, MuxPaneOutput>(|s| &raw const s.output);
    assert_field_type::<MuxPaneFacts, _, MuxPaneCursor>(|s| &raw const s.cursor);
    assert_field_type::<MuxPaneFacts, _, MuxPaneProgressBar>(|s| &raw const s.progress_bar);
    assert_field_type::<MuxPaneFacts, _, MuxPaneColours>(|s| &raw const s.colours);
    assert_field_type::<MuxPaneFacts, _, MuxPaneScrollRegion>(|s| &raw const s.scroll_region);
};

/// Pane mode stack summary read by [`mux_read_pane_mode`].
///
/// [`mux_read_pane_mode`]: crate::mux_read_pane_mode
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneMode {
    /// `MUX_PANE_MODE_*` constant (`0` when the stack is empty).
    pub top_mode: u32,
    /// Number of modes on the pane's mode stack.
    pub depth: u32,
    /// `1` if a pane-owned prompt is active, `0` otherwise.
    pub has_prompt: u32,
}

const _: () = {
    assert!(size_of::<MuxPaneMode>() == 12);
    assert!(size_of::<MuxPaneMode>() == size_of::<u32>() * 3);
    assert!(align_of::<MuxPaneMode>() == 4);
    assert!(offset_of!(MuxPaneMode, top_mode) == 0);
    assert!(offset_of!(MuxPaneMode, depth) == 4);
    assert!(offset_of!(MuxPaneMode, has_prompt) == 8);
    assert_field_type::<MuxPaneMode, _, u32>(|s| &raw const s.top_mode);
    assert_field_type::<MuxPaneMode, _, u32>(|s| &raw const s.depth);
    assert_field_type::<MuxPaneMode, _, u32>(|s| &raw const s.has_prompt);
};

/// Clock-mode colour and format settings read by
/// [`mux_read_pane_clock_settings`].
///
/// [`mux_read_pane_clock_settings`]: crate::mux_read_pane_clock_settings
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneClockSettings {
    /// Raw tmux colour (`MUX_COLOUR_*`).
    pub colour: i32,
    /// `MUX_CLOCK_STYLE_*` constant (`12`, `24`, with or without seconds).
    pub style: u32,
}

const _: () = {
    assert!(size_of::<MuxPaneClockSettings>() == 8);
    assert!(size_of::<MuxPaneClockSettings>() == size_of::<i32>() + size_of::<u32>());
    assert!(align_of::<MuxPaneClockSettings>() == 4);
    assert!(offset_of!(MuxPaneClockSettings, colour) == 0);
    assert!(offset_of!(MuxPaneClockSettings, style) == 4);
    assert_field_type::<MuxPaneClockSettings, _, i32>(|s| &raw const s.colour);
    assert_field_type::<MuxPaneClockSettings, _, u32>(|s| &raw const s.style);
};

/// Copy-mode state and style settings read by [`mux_read_pane_copy_settings`].
///
/// Enum fields use `MUX_COPY_*` constants from `multiplexer.h`, and `*_len`
/// fields give byte lengths for [`mux_read_pane_copy_bytes`].
///
/// [`mux_read_pane_copy_settings`]: crate::mux_read_pane_copy_settings
/// [`mux_read_pane_copy_bytes`]: crate::mux_read_pane_copy_bytes
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneCopySettings {
    pub source_pane_id: u32,
    /// Pending numeric repeat prefix (`0` when none).
    pub repeat_prefix: u32,
    pub source: u32,
    pub mode_keys: u32,
    pub cursor_drag: u32,
    pub line_selection: u32,
    pub selection_mode: u32,
    /// Bitmask of `MUX_COPY_SETTINGS_*` flags.
    pub flags: u32,
    /// `1` if search wraps around, `0` otherwise.
    pub wrap_search: u32,
    pub line_numbers: u32,
    pub line_numbers_option: u32,
    pub recentre_state: u32,
    /// `0` unless `MUX_COPY_SETTINGS_HAS_SEARCH` is set in `flags`.
    pub search_direction: u32,
    /// `0` unless `MUX_COPY_SETTINGS_HAS_SEARCH` is set in `flags`.
    pub search_last_direction: u32,
    /// `0` unless `MUX_COPY_SETTINGS_HAS_SEARCH` is set in `flags`.
    pub search_kind: u32,
    /// `0` unless `MUX_COPY_SETTINGS_HAS_JUMP` is set in `flags`.
    pub jump_kind: u32,
    pub search_text_len: u32,
    pub jump_char_len: u32,
    pub word_separators_len: u32,
    pub position_format_len: u32,
    pub mode_style: MuxCellStyle,
    pub selection_style: MuxCellStyle,
    pub match_style: MuxCellStyle,
    pub current_match_style: MuxCellStyle,
    pub mark_style: MuxCellStyle,
    pub position_style: MuxCellStyle,
    pub line_number_style: MuxCellStyle,
    pub current_line_number_style: MuxCellStyle,
    pub current_line_style: MuxCellStyle,
}

const _: () = {
    assert!(size_of::<MuxPaneCopySettings>() == 224);
    assert!(
        size_of::<MuxPaneCopySettings>() == size_of::<u32>() * 20 + size_of::<MuxCellStyle>() * 9
    );
    assert!(align_of::<MuxPaneCopySettings>() == 4);
    assert!(offset_of!(MuxPaneCopySettings, source_pane_id) == 0);
    assert!(offset_of!(MuxPaneCopySettings, repeat_prefix) == 4);
    assert!(offset_of!(MuxPaneCopySettings, source) == 8);
    assert!(offset_of!(MuxPaneCopySettings, mode_keys) == 12);
    assert!(offset_of!(MuxPaneCopySettings, cursor_drag) == 16);
    assert!(offset_of!(MuxPaneCopySettings, line_selection) == 20);
    assert!(offset_of!(MuxPaneCopySettings, selection_mode) == 24);
    assert!(offset_of!(MuxPaneCopySettings, flags) == 28);
    assert!(offset_of!(MuxPaneCopySettings, wrap_search) == 32);
    assert!(offset_of!(MuxPaneCopySettings, line_numbers) == 36);
    assert!(offset_of!(MuxPaneCopySettings, line_numbers_option) == 40);
    assert!(offset_of!(MuxPaneCopySettings, recentre_state) == 44);
    assert!(offset_of!(MuxPaneCopySettings, search_direction) == 48);
    assert!(offset_of!(MuxPaneCopySettings, search_last_direction) == 52);
    assert!(offset_of!(MuxPaneCopySettings, search_kind) == 56);
    assert!(offset_of!(MuxPaneCopySettings, jump_kind) == 60);
    assert!(offset_of!(MuxPaneCopySettings, search_text_len) == 64);
    assert!(offset_of!(MuxPaneCopySettings, jump_char_len) == 68);
    assert!(offset_of!(MuxPaneCopySettings, word_separators_len) == 72);
    assert!(offset_of!(MuxPaneCopySettings, position_format_len) == 76);
    assert!(offset_of!(MuxPaneCopySettings, mode_style) == 80);
    assert!(offset_of!(MuxPaneCopySettings, selection_style) == 96);
    assert!(offset_of!(MuxPaneCopySettings, match_style) == 112);
    assert!(offset_of!(MuxPaneCopySettings, current_match_style) == 128);
    assert!(offset_of!(MuxPaneCopySettings, mark_style) == 144);
    assert!(offset_of!(MuxPaneCopySettings, position_style) == 160);
    assert!(offset_of!(MuxPaneCopySettings, line_number_style) == 176);
    assert!(offset_of!(MuxPaneCopySettings, current_line_number_style) == 192);
    assert!(offset_of!(MuxPaneCopySettings, current_line_style) == 208);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.source_pane_id);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.repeat_prefix);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.source);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.mode_keys);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.cursor_drag);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.line_selection);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.selection_mode);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.wrap_search);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.line_numbers);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.line_numbers_option);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.recentre_state);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.search_direction);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.search_last_direction);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.search_kind);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.jump_kind);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.search_text_len);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.jump_char_len);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.word_separators_len);
    assert_field_type::<MuxPaneCopySettings, _, u32>(|s| &raw const s.position_format_len);
    assert_field_type::<MuxPaneCopySettings, _, MuxCellStyle>(|s| &raw const s.mode_style);
    assert_field_type::<MuxPaneCopySettings, _, MuxCellStyle>(|s| &raw const s.selection_style);
    assert_field_type::<MuxPaneCopySettings, _, MuxCellStyle>(|s| &raw const s.match_style);
    assert_field_type::<MuxPaneCopySettings, _, MuxCellStyle>(|s| &raw const s.current_match_style);
    assert_field_type::<MuxPaneCopySettings, _, MuxCellStyle>(|s| &raw const s.mark_style);
    assert_field_type::<MuxPaneCopySettings, _, MuxCellStyle>(|s| &raw const s.position_style);
    assert_field_type::<MuxPaneCopySettings, _, MuxCellStyle>(|s| &raw const s.line_number_style);
    assert_field_type::<MuxPaneCopySettings, _, MuxCellStyle>(|s| {
        &raw const s.current_line_number_style
    });
    assert_field_type::<MuxPaneCopySettings, _, MuxCellStyle>(|s| &raw const s.current_line_style);
};

/// Built prompt view header returned by [`mux_build_client_prompt_view`] and
/// [`mux_build_pane_prompt_view`].
///
/// `row`, `area_x`, `area_width` and `cursor_column` are in cells (0-based).
/// `*_len` fields give byte lengths for the paired `mux_prompt_view_*` readers.
///
/// [`mux_build_client_prompt_view`]: crate::mux_build_client_prompt_view
/// [`mux_build_pane_prompt_view`]: crate::mux_build_pane_prompt_view
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPromptView {
    /// `1` if `owner_id` is a pane ID, `0` if it is a client ID.
    pub owner_is_pane: u32,
    pub owner_id: u32,
    pub row: u32,
    pub area_x: u32,
    pub area_width: u32,
    /// Cursor byte offset inside the prompt input text.
    pub cursor: u32,
    /// 0-based cursor display column in cells.
    pub cursor_column: u32,
    /// `MUX_PROMPT_MODE_*` editing mode constant.
    pub mode: u32,
    /// `MUX_PROMPT_TYPE_*` history type constant.
    pub prompt_type: u32,
    /// Bitmask of `MUX_PROMPT_FLAG_*` flags.
    pub flags: u32,
    pub style: MuxCellStyle,
    pub label_len: u32,
    pub text_len: u32,
    pub rendered_len: u32,
    pub span_count: u32,
    pub span_text_len: u32,
    pub span_link_len: u32,
    pub range_count: u32,
    /// `0` or `1`; when `0`, `fill_colour` is `0`.
    pub has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `has_fill == 1`.
    pub fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxPromptView>() == 92);
    assert!(
        size_of::<MuxPromptView>()
            == size_of::<u32>() * 18 + size_of::<i32>() + size_of::<MuxCellStyle>()
    );
    assert!(align_of::<MuxPromptView>() == 4);
    assert!(offset_of!(MuxPromptView, owner_is_pane) == 0);
    assert!(offset_of!(MuxPromptView, owner_id) == 4);
    assert!(offset_of!(MuxPromptView, row) == 8);
    assert!(offset_of!(MuxPromptView, area_x) == 12);
    assert!(offset_of!(MuxPromptView, area_width) == 16);
    assert!(offset_of!(MuxPromptView, cursor) == 20);
    assert!(offset_of!(MuxPromptView, cursor_column) == 24);
    assert!(offset_of!(MuxPromptView, mode) == 28);
    assert!(offset_of!(MuxPromptView, prompt_type) == 32);
    assert!(offset_of!(MuxPromptView, flags) == 36);
    assert!(offset_of!(MuxPromptView, style) == 40);
    assert!(offset_of!(MuxPromptView, label_len) == 56);
    assert!(offset_of!(MuxPromptView, text_len) == 60);
    assert!(offset_of!(MuxPromptView, rendered_len) == 64);
    assert!(offset_of!(MuxPromptView, span_count) == 68);
    assert!(offset_of!(MuxPromptView, span_text_len) == 72);
    assert!(offset_of!(MuxPromptView, span_link_len) == 76);
    assert!(offset_of!(MuxPromptView, range_count) == 80);
    assert!(offset_of!(MuxPromptView, has_fill) == 84);
    assert!(offset_of!(MuxPromptView, fill_colour) == 88);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.owner_is_pane);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.owner_id);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.row);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.area_x);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.area_width);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.cursor);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.cursor_column);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.mode);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.prompt_type);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxPromptView, _, MuxCellStyle>(|s| &raw const s.style);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.label_len);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.text_len);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.rendered_len);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.span_count);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.span_text_len);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.span_link_len);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.range_count);
    assert_field_type::<MuxPromptView, _, u32>(|s| &raw const s.has_fill);
    assert_field_type::<MuxPromptView, _, i32>(|s| &raw const s.fill_colour);
};

/// Built tree, buffer, client or customize chooser view header returned by
/// [`mux_build_pane_tree_view`] and [`mux_build_pane_tree_view_with_facts`].
///
/// Coordinates and dimensions are in cells (0-based pane origin), and `*_len`
/// fields give byte lengths for the paired `mux_tree_view_*` readers. When
/// `MUX_TREE_FLAG_WAITING_VISIBLE` is clear in `flags`, all `waiting_box_*`
/// and `waiting_text_*` fields are `0` and [`mux_tree_view_waiting_text`]
/// returns `1` (`MUX_ABSENT`).
///
/// [`mux_build_pane_tree_view`]: crate::mux_build_pane_tree_view
/// [`mux_build_pane_tree_view_with_facts`]:
///     crate::mux_build_pane_tree_view_with_facts
/// [`mux_tree_view_waiting_text`]: crate::mux_tree_view_waiting_text
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxTreeView {
    pub pane_id: u32,
    /// `MUX_PANE_MODE_*` chooser mode constant.
    pub mode_kind: u32,
    pub width: u32,
    pub height: u32,
    pub list_height: u32,
    pub total_lines: u32,
    pub offset: u32,
    /// `0` or `1`; when `0`, `current` is `0`.
    pub has_current: u32,
    pub current: u32,
    pub tagged_count: u32,
    /// `MUX_TREE_SORT_*` constant.
    pub sort_order: u32,
    /// `MUX_TREE_PREVIEW_*` mode constant.
    pub preview_mode: u32,
    /// `MUX_TREE_PREVIEW_VIEW_*` sub-view constant.
    pub preview_view: u32,
    /// `MUX_TREE_PREVIEW_KIND_*` payload kind constant.
    pub preview_kind: u32,
    /// Bitmask of `MUX_TREE_FLAG_*` flags.
    pub flags: u32,
    pub preview_box_x: u32,
    pub preview_box_y: u32,
    pub preview_box_width: u32,
    pub preview_box_height: u32,
    pub preview_inner_x: u32,
    pub preview_inner_y: u32,
    pub preview_inner_width: u32,
    pub preview_inner_height: u32,
    pub help_box_x: u32,
    pub help_box_y: u32,
    pub help_box_width: u32,
    pub help_box_height: u32,
    pub row_count: u32,
    pub filter_len: u32,
    pub search_len: u32,
    pub preview_title_len: u32,
    pub preview_slot_count: u32,
    pub preview_line_count: u32,
    pub help_line_count: u32,
    pub selection_style: MuxCellStyle,
    pub border_style: MuxCellStyle,
    pub waiting_box_x: u32,
    pub waiting_box_y: u32,
    pub waiting_box_width: u32,
    pub waiting_box_height: u32,
    pub waiting_text_x: u32,
    pub waiting_text_y: u32,
    pub waiting_text_len: u32,
    pub waiting_style: MuxCellStyle,
}

const _: () = {
    assert!(size_of::<MuxTreeView>() == 212);
    assert!(size_of::<MuxTreeView>() == size_of::<u32>() * 41 + size_of::<MuxCellStyle>() * 3);
    assert!(align_of::<MuxTreeView>() == 4);
    assert!(offset_of!(MuxTreeView, pane_id) == 0);
    assert!(offset_of!(MuxTreeView, mode_kind) == 4);
    assert!(offset_of!(MuxTreeView, width) == 8);
    assert!(offset_of!(MuxTreeView, height) == 12);
    assert!(offset_of!(MuxTreeView, list_height) == 16);
    assert!(offset_of!(MuxTreeView, total_lines) == 20);
    assert!(offset_of!(MuxTreeView, offset) == 24);
    assert!(offset_of!(MuxTreeView, has_current) == 28);
    assert!(offset_of!(MuxTreeView, current) == 32);
    assert!(offset_of!(MuxTreeView, tagged_count) == 36);
    assert!(offset_of!(MuxTreeView, sort_order) == 40);
    assert!(offset_of!(MuxTreeView, preview_mode) == 44);
    assert!(offset_of!(MuxTreeView, preview_view) == 48);
    assert!(offset_of!(MuxTreeView, preview_kind) == 52);
    assert!(offset_of!(MuxTreeView, flags) == 56);
    assert!(offset_of!(MuxTreeView, preview_box_x) == 60);
    assert!(offset_of!(MuxTreeView, preview_box_y) == 64);
    assert!(offset_of!(MuxTreeView, preview_box_width) == 68);
    assert!(offset_of!(MuxTreeView, preview_box_height) == 72);
    assert!(offset_of!(MuxTreeView, preview_inner_x) == 76);
    assert!(offset_of!(MuxTreeView, preview_inner_y) == 80);
    assert!(offset_of!(MuxTreeView, preview_inner_width) == 84);
    assert!(offset_of!(MuxTreeView, preview_inner_height) == 88);
    assert!(offset_of!(MuxTreeView, help_box_x) == 92);
    assert!(offset_of!(MuxTreeView, help_box_y) == 96);
    assert!(offset_of!(MuxTreeView, help_box_width) == 100);
    assert!(offset_of!(MuxTreeView, help_box_height) == 104);
    assert!(offset_of!(MuxTreeView, row_count) == 108);
    assert!(offset_of!(MuxTreeView, filter_len) == 112);
    assert!(offset_of!(MuxTreeView, search_len) == 116);
    assert!(offset_of!(MuxTreeView, preview_title_len) == 120);
    assert!(offset_of!(MuxTreeView, preview_slot_count) == 124);
    assert!(offset_of!(MuxTreeView, preview_line_count) == 128);
    assert!(offset_of!(MuxTreeView, help_line_count) == 132);
    assert!(offset_of!(MuxTreeView, selection_style) == 136);
    assert!(offset_of!(MuxTreeView, border_style) == 152);
    assert!(offset_of!(MuxTreeView, waiting_box_x) == 168);
    assert!(offset_of!(MuxTreeView, waiting_box_y) == 172);
    assert!(offset_of!(MuxTreeView, waiting_box_width) == 176);
    assert!(offset_of!(MuxTreeView, waiting_box_height) == 180);
    assert!(offset_of!(MuxTreeView, waiting_text_x) == 184);
    assert!(offset_of!(MuxTreeView, waiting_text_y) == 188);
    assert!(offset_of!(MuxTreeView, waiting_text_len) == 192);
    assert!(offset_of!(MuxTreeView, waiting_style) == 196);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.mode_kind);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.list_height);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.total_lines);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.offset);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.has_current);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.current);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.tagged_count);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.sort_order);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_mode);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_view);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_kind);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_box_x);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_box_y);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_box_width);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_box_height);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_inner_x);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_inner_y);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_inner_width);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_inner_height);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.help_box_x);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.help_box_y);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.help_box_width);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.help_box_height);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.row_count);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.filter_len);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.search_len);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_title_len);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_slot_count);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.preview_line_count);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.help_line_count);
    assert_field_type::<MuxTreeView, _, MuxCellStyle>(|s| &raw const s.selection_style);
    assert_field_type::<MuxTreeView, _, MuxCellStyle>(|s| &raw const s.border_style);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.waiting_box_x);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.waiting_box_y);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.waiting_box_width);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.waiting_box_height);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.waiting_text_x);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.waiting_text_y);
    assert_field_type::<MuxTreeView, _, u32>(|s| &raw const s.waiting_text_len);
    assert_field_type::<MuxTreeView, _, MuxCellStyle>(|s| &raw const s.waiting_style);
};

/// One visible row in a built tree chooser view read by [`mux_tree_view_rows`].
///
/// [`mux_tree_view_rows`]: crate::mux_tree_view_rows
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxTreeViewRow {
    pub line_index: u32,
    pub depth: u32,
    /// Bitmask of `MUX_TREE_ROW_*` flags.
    pub flags: u32,
    pub span_count: u32,
    /// Byte length for [`mux_tree_view_row_text`].
    ///
    /// [`mux_tree_view_row_text`]: crate::mux_tree_view_row_text
    pub text_len: u32,
    /// Byte length for [`mux_tree_view_row_links`].
    ///
    /// [`mux_tree_view_row_links`]: crate::mux_tree_view_row_links
    pub link_len: u32,
    pub range_count: u32,
    /// `0` or `1`; when `0`, `fill_colour` is `0`.
    pub has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `has_fill == 1`.
    pub fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxTreeViewRow>() == 36);
    assert!(
        size_of::<MuxTreeViewRow>() == size_of::<u32>() * 7 + size_of::<u32>() + size_of::<i32>()
    );
    assert!(align_of::<MuxTreeViewRow>() == 4);
    assert!(offset_of!(MuxTreeViewRow, line_index) == 0);
    assert!(offset_of!(MuxTreeViewRow, depth) == 4);
    assert!(offset_of!(MuxTreeViewRow, flags) == 8);
    assert!(offset_of!(MuxTreeViewRow, span_count) == 12);
    assert!(offset_of!(MuxTreeViewRow, text_len) == 16);
    assert!(offset_of!(MuxTreeViewRow, link_len) == 20);
    assert!(offset_of!(MuxTreeViewRow, range_count) == 24);
    assert!(offset_of!(MuxTreeViewRow, has_fill) == 28);
    assert!(offset_of!(MuxTreeViewRow, fill_colour) == 32);
    assert_field_type::<MuxTreeViewRow, _, u32>(|s| &raw const s.line_index);
    assert_field_type::<MuxTreeViewRow, _, u32>(|s| &raw const s.depth);
    assert_field_type::<MuxTreeViewRow, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxTreeViewRow, _, u32>(|s| &raw const s.span_count);
    assert_field_type::<MuxTreeViewRow, _, u32>(|s| &raw const s.text_len);
    assert_field_type::<MuxTreeViewRow, _, u32>(|s| &raw const s.link_len);
    assert_field_type::<MuxTreeViewRow, _, u32>(|s| &raw const s.range_count);
    assert_field_type::<MuxTreeViewRow, _, u32>(|s| &raw const s.has_fill);
    assert_field_type::<MuxTreeViewRow, _, i32>(|s| &raw const s.fill_colour);
};

/// One preview pane slot in a built tree chooser view read by
/// [`mux_tree_view_preview_slots`].
///
/// Coordinates and dimensions are in cells (0-based). Each ID field is `0`
/// unless its matching `MUX_TREE_SLOT_HAS_*` bit is set in `flags`.
///
/// [`mux_tree_view_preview_slots`]: crate::mux_tree_view_preview_slots
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxTreePreviewSlot {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// Bitmask of `MUX_TREE_SLOT_*` flags.
    pub flags: u32,
    pub pane_id: u32,
    pub window_id: u32,
    pub window_index: u32,
    pub session_id: u32,
    pub client_id: u32,
    pub border_style: MuxCellStyle,
    pub label_style: MuxCellStyle,
    pub label_span_count: u32,
    /// Byte length for [`mux_tree_view_preview_slot_label_text`].
    ///
    /// [`mux_tree_view_preview_slot_label_text`]:
    ///     crate::mux_tree_view_preview_slot_label_text
    pub label_text_len: u32,
    /// Byte length for [`mux_tree_view_preview_slot_label_links`].
    ///
    /// [`mux_tree_view_preview_slot_label_links`]:
    ///     crate::mux_tree_view_preview_slot_label_links
    pub label_link_len: u32,
    pub label_range_count: u32,
    /// `0` or `1`; when `0`, `label_fill_colour` is `0`.
    pub label_has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `label_has_fill == 1`.
    pub label_fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxTreePreviewSlot>() == 96);
    assert!(
        size_of::<MuxTreePreviewSlot>()
            == size_of::<u32>() * 15 + size_of::<i32>() + size_of::<MuxCellStyle>() * 2
    );
    assert!(align_of::<MuxTreePreviewSlot>() == 4);
    assert!(offset_of!(MuxTreePreviewSlot, x) == 0);
    assert!(offset_of!(MuxTreePreviewSlot, y) == 4);
    assert!(offset_of!(MuxTreePreviewSlot, width) == 8);
    assert!(offset_of!(MuxTreePreviewSlot, height) == 12);
    assert!(offset_of!(MuxTreePreviewSlot, flags) == 16);
    assert!(offset_of!(MuxTreePreviewSlot, pane_id) == 20);
    assert!(offset_of!(MuxTreePreviewSlot, window_id) == 24);
    assert!(offset_of!(MuxTreePreviewSlot, window_index) == 28);
    assert!(offset_of!(MuxTreePreviewSlot, session_id) == 32);
    assert!(offset_of!(MuxTreePreviewSlot, client_id) == 36);
    assert!(offset_of!(MuxTreePreviewSlot, border_style) == 40);
    assert!(offset_of!(MuxTreePreviewSlot, label_style) == 56);
    assert!(offset_of!(MuxTreePreviewSlot, label_span_count) == 72);
    assert!(offset_of!(MuxTreePreviewSlot, label_text_len) == 76);
    assert!(offset_of!(MuxTreePreviewSlot, label_link_len) == 80);
    assert!(offset_of!(MuxTreePreviewSlot, label_range_count) == 84);
    assert!(offset_of!(MuxTreePreviewSlot, label_has_fill) == 88);
    assert!(offset_of!(MuxTreePreviewSlot, label_fill_colour) == 92);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.x);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.y);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.window_id);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.window_index);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.session_id);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.client_id);
    assert_field_type::<MuxTreePreviewSlot, _, MuxCellStyle>(|s| &raw const s.border_style);
    assert_field_type::<MuxTreePreviewSlot, _, MuxCellStyle>(|s| &raw const s.label_style);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.label_span_count);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.label_text_len);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.label_link_len);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.label_range_count);
    assert_field_type::<MuxTreePreviewSlot, _, u32>(|s| &raw const s.label_has_fill);
    assert_field_type::<MuxTreePreviewSlot, _, i32>(|s| &raw const s.label_fill_colour);
};

/// Built switch-mode view header returned by [`mux_build_pane_switch_view`].
///
/// `width` and `height` are in cells; `filter_len` is the byte length for
/// [`mux_switch_view_filter`].
///
/// [`mux_build_pane_switch_view`]: crate::mux_build_pane_switch_view
/// [`mux_switch_view_filter`]: crate::mux_switch_view_filter
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxSwitchView {
    pub pane_id: u32,
    pub width: u32,
    pub height: u32,
    pub total_matches: u32,
    pub offset: u32,
    pub current: u32,
    pub row_count: u32,
    pub filter_len: u32,
    pub mode_style: MuxCellStyle,
    pub match_style: MuxCellStyle,
}

const _: () = {
    assert!(size_of::<MuxSwitchView>() == 64);
    assert!(size_of::<MuxSwitchView>() == size_of::<[u32; 8]>() + size_of::<MuxCellStyle>() * 2);
    assert!(align_of::<MuxSwitchView>() == 4);
    assert!(offset_of!(MuxSwitchView, pane_id) == 0);
    assert!(offset_of!(MuxSwitchView, width) == 4);
    assert!(offset_of!(MuxSwitchView, height) == 8);
    assert!(offset_of!(MuxSwitchView, total_matches) == 12);
    assert!(offset_of!(MuxSwitchView, offset) == 16);
    assert!(offset_of!(MuxSwitchView, current) == 20);
    assert!(offset_of!(MuxSwitchView, row_count) == 24);
    assert!(offset_of!(MuxSwitchView, filter_len) == 28);
    assert!(offset_of!(MuxSwitchView, mode_style) == 32);
    assert!(offset_of!(MuxSwitchView, match_style) == 48);
    assert_field_type::<MuxSwitchView, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxSwitchView, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxSwitchView, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxSwitchView, _, u32>(|s| &raw const s.total_matches);
    assert_field_type::<MuxSwitchView, _, u32>(|s| &raw const s.offset);
    assert_field_type::<MuxSwitchView, _, u32>(|s| &raw const s.current);
    assert_field_type::<MuxSwitchView, _, u32>(|s| &raw const s.row_count);
    assert_field_type::<MuxSwitchView, _, u32>(|s| &raw const s.filter_len);
    assert_field_type::<MuxSwitchView, _, MuxCellStyle>(|s| &raw const s.mode_style);
    assert_field_type::<MuxSwitchView, _, MuxCellStyle>(|s| &raw const s.match_style);
};

/// One visible match row in a built switch view read by
/// [`mux_switch_view_rows`].
///
/// [`mux_switch_view_rows`]: crate::mux_switch_view_rows
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxSwitchViewRow {
    pub match_index: u32,
    pub session_id: u32,
    /// `0` or `1`; when `0`, `window_index` is `0`.
    pub has_window_index: u32,
    pub window_index: u32,
    /// `1` if this row is selected, `0` otherwise.
    pub is_selected: u32,
    pub span_count: u32,
    /// Byte length for [`mux_switch_view_row_text`].
    ///
    /// [`mux_switch_view_row_text`]: crate::mux_switch_view_row_text
    pub text_len: u32,
    /// Byte length for [`mux_switch_view_row_links`].
    ///
    /// [`mux_switch_view_row_links`]: crate::mux_switch_view_row_links
    pub link_len: u32,
    pub range_count: u32,
    /// `0` or `1`; when `0`, `fill_colour` is `0`.
    pub has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `has_fill == 1`.
    pub fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxSwitchViewRow>() == 44);
    assert!(size_of::<MuxSwitchViewRow>() == size_of::<u32>() * 10 + size_of::<i32>());
    assert!(align_of::<MuxSwitchViewRow>() == 4);
    assert!(offset_of!(MuxSwitchViewRow, match_index) == 0);
    assert!(offset_of!(MuxSwitchViewRow, session_id) == 4);
    assert!(offset_of!(MuxSwitchViewRow, has_window_index) == 8);
    assert!(offset_of!(MuxSwitchViewRow, window_index) == 12);
    assert!(offset_of!(MuxSwitchViewRow, is_selected) == 16);
    assert!(offset_of!(MuxSwitchViewRow, span_count) == 20);
    assert!(offset_of!(MuxSwitchViewRow, text_len) == 24);
    assert!(offset_of!(MuxSwitchViewRow, link_len) == 28);
    assert!(offset_of!(MuxSwitchViewRow, range_count) == 32);
    assert!(offset_of!(MuxSwitchViewRow, has_fill) == 36);
    assert!(offset_of!(MuxSwitchViewRow, fill_colour) == 40);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.match_index);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.session_id);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.has_window_index);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.window_index);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.is_selected);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.span_count);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.text_len);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.link_len);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.range_count);
    assert_field_type::<MuxSwitchViewRow, _, u32>(|s| &raw const s.has_fill);
    assert_field_type::<MuxSwitchViewRow, _, i32>(|s| &raw const s.fill_colour);
};

pub(crate) fn encode_session_info(details: &SessionDetails<'_>) -> Result<MuxSessionInfo, Failure> {
    let (has_last_window_index, last_window_index) = opt_u32(details.last_window_index);
    let name_len = count_u32(details.name.len(), "session name length")?;
    let (has_group, group_len) = match details.group {
        Some(group) => (1, count_u32(group.len(), "session group length")?),
        None => (0, 0),
    };
    Ok(MuxSessionInfo {
        id: details.id.raw(),
        window_count: details.window_count,
        current_window_index: details.current_window_index,
        has_last_window_index,
        last_window_index,
        attached_count: details.attached_count,
        default_width: details.default_width,
        default_height: details.default_height,
        name_len,
        has_group,
        group_len,
        pad: 0,
        created_sec: details.created_sec,
        activity_sec: details.activity_sec,
    })
}

const fn encode_client_kind(kind: ClientKind) -> u32 {
    match kind {
        ClientKind::Terminal => CLIENT_TERMINAL,
        ClientKind::Control => CLIENT_CONTROL,
    }
}

const fn encode_client_theme(theme: ClientTheme) -> u32 {
    match theme {
        ClientTheme::Light => CLIENT_THEME_LIGHT,
        ClientTheme::Dark => CLIENT_THEME_DARK,
    }
}

pub(crate) fn encode_client_details(
    details: &ClientDetails<'_>,
    key_table: Option<&[u8]>,
    message: Option<&[u8]>,
) -> Result<MuxClientDetails, Failure> {
    let (has_session, session_id) = opt_u32(details.session.map(multiplexer_state::SessionId::raw));
    let (has_last_session, last_session_id) =
        opt_u32(details.last_session.map(multiplexer_state::SessionId::raw));
    let (has_theme, theme) = match details.theme {
        Some(t) => (1, encode_client_theme(t)),
        None => (0, 0),
    };
    let (has_pan_window, pan_window_id) =
        opt_u32(details.pan.pan_window.map(multiplexer_state::WindowId::raw));
    let mut overlay_flags = 0_u32;
    if details.has_menu {
        overlay_flags |= CLIENT_OVERLAY_MENU;
    }
    if details.has_popup {
        overlay_flags |= CLIENT_OVERLAY_POPUP;
    }
    if details.has_prompt {
        overlay_flags |= CLIENT_OVERLAY_PROMPT;
    }
    if details.has_message {
        overlay_flags |= CLIENT_OVERLAY_MESSAGE;
    }
    Ok(MuxClientDetails {
        id: details.id.raw(),
        kind: encode_client_kind(details.kind),
        has_session,
        session_id,
        has_last_session,
        last_session_id,
        width: details.width,
        height: details.height,
        cell_width: details.cell_width,
        cell_height: details.cell_height,
        flags: details.flags.bits(),
        features: details.features.bits(),
        has_theme,
        theme,
        has_pan_window,
        pan_window_id,
        pan_ox: details.pan.pan_ox,
        pan_oy: details.pan.pan_oy,
        pan_oox: details.pan.oox,
        pan_ooy: details.pan.ooy,
        pan_osx: details.pan.osx,
        pan_osy: details.pan.osy,
        pan_oflag: u32::from(details.pan.oflag),
        overlay_flags,
        name_len: count_u32(details.name.len(), "client name length")?,
        tty_len: count_u32(details.tty.len(), "client tty length")?,
        key_table_len: count_u32(key_table.map_or(0, <[u8]>::len), "client key table length")?,
        message_len: count_u32(message.map_or(0, <[u8]>::len), "client message length")?,
        created_sec: details.created_sec,
        activity_sec: details.activity_sec,
        activity_usec: details.activity_usec,
    })
}

pub(crate) const fn encode_control_pane_output(state: ControlPaneOutput) -> MuxControlPaneOutput {
    let mut flags = 0_u32;
    if state.should_write() {
        flags |= CONTROL_PANE_SHOULD_WRITE;
    }
    if state.in_session {
        flags |= CONTROL_PANE_IN_SESSION;
    }
    if state.client_suppressed {
        flags |= CONTROL_PANE_CLIENT_SUPPRESSED;
    }
    if state.off {
        flags |= CONTROL_PANE_OFF;
    }
    if state.paused {
        flags |= CONTROL_PANE_PAUSED;
    }
    let pause_after_ms = match state.pause_after_ms {
        Some(ms) => {
            flags |= CONTROL_PANE_HAS_PAUSE_AFTER;
            ms
        }
        None => 0,
    };
    MuxControlPaneOutput {
        flags,
        pause_after_ms,
    }
}

const fn encode_pane_key_modes(modes: PaneKeyModes) -> MuxPaneKeyModes {
    MuxPaneKeyModes {
        cursor_keys: match modes.cursor_keys {
            CursorKeyMode::Normal => CURSOR_KEYS_NORMAL,
            CursorKeyMode::Application => CURSOR_KEYS_APPLICATION,
        },
        keypad: match modes.keypad {
            KeypadMode::Normal => KEYPAD_NORMAL,
            KeypadMode::Application => KEYPAD_APPLICATION,
        },
        bracketed_paste: match modes.bracketed_paste {
            BracketedPasteMode::Disabled => BRACKETED_PASTE_DISABLED,
            BracketedPasteMode::Enabled => BRACKETED_PASTE_ENABLED,
        },
        extended_keys: match modes.extended_keys {
            ExtendedKeysMode::Standard => EXTENDED_KEYS_STANDARD,
            ExtendedKeysMode::Mode1 => EXTENDED_KEYS_MODE1,
            ExtendedKeysMode::Mode2 => EXTENDED_KEYS_MODE2,
        },
        extended_keys_format: match modes.extended_keys_format {
            ExtendedKeysFormat::CsiU => EXTENDED_KEYS_FORMAT_CSI_U,
            ExtendedKeysFormat::Xterm => EXTENDED_KEYS_FORMAT_XTERM,
        },
        pad: 0,
        backspace: modes.backspace.raw(),
    }
}

const fn bool_u32(value: bool) -> u32 {
    if value { 1 } else { 0 }
}

const fn encode_pane_cursor(cursor: PaneCursor) -> MuxPaneCursor {
    let (has_colour, colour) = match cursor.colour {
        Some(c) => (1, c.raw()),
        None => (0, 0),
    };
    MuxPaneCursor {
        x: cursor.x,
        y: cursor.y,
        visible: bool_u32(cursor.visible),
        saved_x: cursor.saved_x,
        saved_y: cursor.saved_y,
        blinking: bool_u32(cursor.blinking),
        blinking_set: bool_u32(cursor.blinking_set),
        very_visible: bool_u32(cursor.very_visible),
        shape: match cursor.shape {
            CursorShape::Default => CURSOR_SHAPE_DEFAULT,
            CursorShape::Block => CURSOR_SHAPE_BLOCK,
            CursorShape::Underline => CURSOR_SHAPE_UNDERLINE,
            CursorShape::Bar => CURSOR_SHAPE_BAR,
        },
        has_colour,
        colour,
        pad: 0,
    }
}

const fn encode_pane_history(history: PaneHistory) -> MuxPaneHistory {
    MuxPaneHistory {
        size: history.size,
        bytes: history.bytes,
        copy_offset: history.copy_offset,
        copy_size: history.copy_size,
        in_copy: bool_u32(history.in_copy),
        added: history.added,
        collected: history.collected,
        generation: history.generation,
        pad: 0,
    }
}

const fn encode_pane_terminal_modes(modes: PaneTerminalModes) -> u32 {
    let mut bits = 0_u32;
    if modes.focus_events {
        bits |= TERM_MODE_FOCUS_EVENTS;
    }
    if modes.theme_updates {
        bits |= TERM_MODE_THEME_UPDATES;
    }
    if modes.insert {
        bits |= TERM_MODE_INSERT;
    }
    if modes.origin {
        bits |= TERM_MODE_ORIGIN;
    }
    if modes.wrap {
        bits |= TERM_MODE_WRAP;
    }
    if modes.synchronized_output {
        bits |= TERM_MODE_SYNCHRONIZED_OUTPUT;
    }
    bits
}

const fn encode_pane_progress_bar(pb: PaneProgressBar) -> MuxPaneProgressBar {
    MuxPaneProgressBar {
        state: match pb.state {
            ProgressBarState::Hidden => PROGRESS_BAR_HIDDEN,
            ProgressBarState::Normal => PROGRESS_BAR_NORMAL,
            ProgressBarState::Error => PROGRESS_BAR_ERROR,
            ProgressBarState::Indeterminate => PROGRESS_BAR_INDETERMINATE,
            ProgressBarState::Paused => PROGRESS_BAR_PAUSED,
        },
        progress: pb.progress,
    }
}

const fn encode_pane_colours(colours: PaneColours) -> MuxPaneColours {
    MuxPaneColours {
        fg: colours.fg.raw(),
        bg: colours.bg.raw(),
    }
}

const fn encode_pane_scroll_region(region: Option<PaneScrollRegion>) -> MuxPaneScrollRegion {
    match region {
        Some(r) => MuxPaneScrollRegion {
            upper: r.upper,
            lower: r.lower,
        },
        None => MuxPaneScrollRegion { upper: 0, lower: 0 },
    }
}

const fn encode_pane_output(output: PaneOutput) -> MuxPaneOutput {
    MuxPaneOutput {
        generation: output.generation,
        unseen_changes: bool_u32(output.unseen_changes),
        pad: 0,
    }
}

fn encode_pane_fact_flags(meta: &PaneMeta) -> u32 {
    let mut flags = 0_u32;
    if meta.cursor_character.is_some() {
        flags |= PANE_FACT_FLAG_HAS_CURSOR_CHAR;
    }
    if meta.scroll_region.is_some() {
        flags |= PANE_FACT_FLAG_HAS_SCROLL_REGION;
    }
    if meta.tabs.is_some() {
        flags |= PANE_FACT_FLAG_HAS_TABS;
    }
    if meta.pipe_open {
        flags |= PANE_FACT_FLAG_PIPE_OPEN;
    }
    if meta.pipe_pid.is_some() {
        flags |= PANE_FACT_FLAG_HAS_PIPE_PID;
    }
    if meta.dead_time_sec.is_some() {
        flags |= PANE_FACT_FLAG_HAS_DEAD_TIME;
    }
    if meta.last_theme.is_some() {
        flags |= PANE_FACT_FLAG_HAS_LAST_THEME;
    }
    if meta.focused {
        flags |= PANE_FACT_FLAG_FOCUSED;
    }
    if meta.cmd_running {
        flags |= PANE_FACT_FLAG_CMD_RUNNING;
    }
    if meta.cmd_status.is_some() {
        flags |= PANE_FACT_FLAG_HAS_CMD_STATUS;
    }
    if meta.dead_status.is_some() {
        flags |= PANE_FACT_FLAG_HAS_DEAD_STATUS;
    }
    if meta.input_off {
        flags |= PANE_FACT_FLAG_INPUT_OFF;
    }
    if meta.empty {
        flags |= PANE_FACT_FLAG_EMPTY;
    }
    if meta.last_prompt_sec.is_some() {
        flags |= PANE_FACT_FLAG_HAS_LAST_PROMPT;
    }
    if meta.cmd_start_sec.is_some() {
        flags |= PANE_FACT_FLAG_HAS_CMD_START;
    }
    if meta.cmd_end_sec.is_some() {
        flags |= PANE_FACT_FLAG_HAS_CMD_END;
    }
    if meta.sb_auto_visible {
        flags |= PANE_FACT_FLAG_SB_AUTO_VISIBLE;
    }
    if meta.sb_auto_hover {
        flags |= PANE_FACT_FLAG_SB_AUTO_HOVER;
    }
    flags
}

pub(crate) fn encode_pane_facts(meta: &PaneMeta) -> Result<MuxPaneFacts, Failure> {
    let (dead_exit_kind, dead_exit_code) = match meta.dead_status {
        Some(PaneExitStatus::Exited(code)) => (PANE_EXIT_EXITED, code),
        Some(PaneExitStatus::Signaled(sig)) => (PANE_EXIT_SIGNALED, sig),
        None => (0, 0),
    };
    let alternate_screen = match meta.alternate_screen {
        AlternateScreen::Normal => ALT_SCREEN_NORMAL,
        AlternateScreen::Alternate => ALT_SCREEN_ALTERNATE,
    };
    let cursor_character_len = count_u32(
        meta.cursor_character.as_deref().map_or(0, <[u8]>::len),
        "pane cursor character length",
    )?;
    let tabs_count = count_u32(
        meta.tabs.as_deref().map_or(0, <[u32]>::len),
        "pane tabs count",
    )?;
    Ok(MuxPaneFacts {
        pane_id: meta.id.raw(),
        current_pid: meta.current_pid,
        alternate_screen,
        mouse_modes: u32::from(meta.mouse_modes.bits()),
        terminal_modes: encode_pane_terminal_modes(meta.terminal_modes),
        flags: encode_pane_fact_flags(meta),
        pipe_pid: meta.pipe_pid.unwrap_or(0),
        last_theme: meta.last_theme.map_or(0, encode_client_theme),
        cmd_status: meta.cmd_status.unwrap_or(0),
        dead_exit_kind,
        dead_exit_code,
        tabs_count,
        title_len: count_u32(meta.title.len(), "pane title length")?,
        working_directory_len: count_u32(
            meta.working_directory.len(),
            "pane working directory length",
        )?,
        current_command_len: count_u32(meta.current_command.len(), "pane current command length")?,
        cursor_character_len,
        search_string_len: count_u32(meta.search_string.len(), "pane search string length")?,
        path_len: count_u32(meta.path.len(), "pane path length")?,
        tty_len: count_u32(meta.tty.len(), "pane tty length")?,
        start_path_len: count_u32(meta.start_path.len(), "pane start path length")?,
        shell_len: count_u32(meta.shell.len(), "pane shell length")?,
        sb_slider_y: meta.sb_slider_y,
        sb_slider_h: meta.sb_slider_h,
        start_command_count: count_u32(meta.start_command.len(), "pane start command count")?,
        dead_time_sec: meta.dead_time_sec.unwrap_or(0),
        last_prompt_sec: meta.last_prompt_sec.unwrap_or(0),
        cmd_start_sec: meta.cmd_start_sec.unwrap_or(0),
        cmd_end_sec: meta.cmd_end_sec.unwrap_or(0),
        last_activity_ms: meta.last_activity_ms,
        last_bell_ms: meta.last_bell_ms,
        key_modes: encode_pane_key_modes(meta.key_modes),
        history: encode_pane_history(meta.history),
        output: encode_pane_output(meta.output),
        cursor: encode_pane_cursor(meta.cursor),
        progress_bar: encode_pane_progress_bar(meta.progress_bar),
        colours: encode_pane_colours(meta.colours),
        scroll_region: encode_pane_scroll_region(meta.scroll_region),
    })
}

pub(crate) fn select_pane_fact_bytes(meta: &PaneMeta, field: PaneFactBytesField) -> Option<&[u8]> {
    match field {
        PaneFactBytesField::Title => Some(&meta.title),
        PaneFactBytesField::WorkingDirectory => Some(&meta.working_directory),
        PaneFactBytesField::CurrentCommand => Some(&meta.current_command),
        PaneFactBytesField::CursorCharacter => meta.cursor_character.as_deref(),
        PaneFactBytesField::SearchString => Some(&meta.search_string),
        PaneFactBytesField::Path => Some(&meta.path),
        PaneFactBytesField::Tty => Some(&meta.tty),
        PaneFactBytesField::StartPath => Some(&meta.start_path),
        PaneFactBytesField::Shell => Some(&meta.shell),
    }
}

pub(crate) const fn encode_pane_mode_info(info: PaneModeInfo) -> MuxPaneMode {
    MuxPaneMode {
        top_mode: encode_pane_mode(info.top),
        depth: info.depth,
        has_prompt: bool_u32(info.has_prompt),
    }
}

pub(crate) const fn encode_pane_clock_settings(
    settings: PaneClockSettings,
) -> MuxPaneClockSettings {
    MuxPaneClockSettings {
        colour: settings.colour.raw(),
        style: match settings.style {
            ClockModeStyle::Hour12 => CLOCK_STYLE_12,
            ClockModeStyle::Hour24 => CLOCK_STYLE_24,
            ClockModeStyle::Hour12WithSeconds => CLOCK_STYLE_12_SECONDS,
            ClockModeStyle::Hour24WithSeconds => CLOCK_STYLE_24_SECONDS,
        },
    }
}

pub(crate) fn encode_pane_copy_settings(
    view: &PaneCopySettingsView<'_>,
) -> Result<MuxPaneCopySettings, Failure> {
    let enc = encode_copy_settings(view.settings);
    let search_text_len = match &view.settings.search {
        Some(search) => count_u32(search.text.len(), "copy search text length")?,
        None => 0,
    };
    let jump_char_len = match &view.settings.jump {
        Some(jump) => count_u32(jump.character.as_bytes().len(), "copy jump char length")?,
        None => 0,
    };
    Ok(MuxPaneCopySettings {
        source_pane_id: view.source_pane.raw(),
        repeat_prefix: view.repeat_prefix,
        source: enc.source,
        mode_keys: enc.mode_keys,
        cursor_drag: enc.cursor_drag,
        line_selection: enc.line_selection,
        selection_mode: enc.selection_mode,
        flags: enc.flags,
        wrap_search: u32::from(view.wrap_search),
        line_numbers: enc.line_numbers,
        line_numbers_option: enc.line_numbers_option,
        recentre_state: enc.recentre_state,
        search_direction: enc.search_direction,
        search_last_direction: enc.search_last_direction,
        search_kind: enc.search_kind,
        jump_kind: enc.jump_kind,
        search_text_len,
        jump_char_len,
        word_separators_len: count_u32(view.word_separators.len(), "word-separators length")?,
        position_format_len: count_u32(
            view.position_format.len(),
            "copy-mode-position-format length",
        )?,
        mode_style: encode_cell_style(view.mode_style),
        selection_style: encode_cell_style(view.selection_style),
        match_style: encode_cell_style(view.match_style),
        current_match_style: encode_cell_style(view.current_match_style),
        mark_style: encode_cell_style(view.mark_style),
        position_style: encode_cell_style(view.position_style),
        line_number_style: encode_cell_style(view.line_number_style),
        current_line_number_style: encode_cell_style(view.current_line_number_style),
        current_line_style: encode_cell_style(view.current_line_style),
    })
}

pub(crate) fn encode_prompt_view(view: &PromptViewBuffer) -> Result<MuxPromptView, Failure> {
    let info = encode_status_line_info(view.draw())?;
    let mode = match view.mode() {
        PromptMode::Emacs => PROMPT_MODE_EMACS,
        PromptMode::ViInsert => PROMPT_MODE_VI_INSERT,
        PromptMode::ViCommand => PROMPT_MODE_VI_COMMAND,
    };
    let prompt_type = match view.prompt_type() {
        PromptType::Command => PROMPT_TYPE_COMMAND,
        PromptType::Search => PROMPT_TYPE_SEARCH,
    };
    Ok(MuxPromptView {
        owner_is_pane: u32::from(view.owner_is_pane()),
        owner_id: view.owner_id(),
        row: view.row(),
        area_x: view.area_x(),
        area_width: view.area_width(),
        cursor: view.cursor(),
        cursor_column: view.cursor_column(),
        mode,
        prompt_type,
        flags: view.flags().bits(),
        style: encode_cell_style(view.style()),
        label_len: count_u32(view.label().len(), "prompt label length")?,
        text_len: count_u32(view.text().len(), "prompt text length")?,
        rendered_len: count_u32(view.rendered().len(), "prompt rendered length")?,
        span_count: info.span_count,
        span_text_len: info.text_len,
        span_link_len: info.link_len,
        range_count: info.range_count,
        has_fill: info.has_fill,
        fill_colour: info.fill_colour,
    })
}

const fn encode_sort_order(order: Option<SortOrder>) -> u32 {
    match order {
        None => TREE_SORT_NONE,
        Some(SortOrder::Activity) => TREE_SORT_ACTIVITY,
        Some(SortOrder::Creation) => TREE_SORT_CREATION,
        Some(SortOrder::Index) => TREE_SORT_INDEX,
        Some(SortOrder::Modifier) => TREE_SORT_MODIFIER,
        Some(SortOrder::Name) => TREE_SORT_NAME,
        Some(SortOrder::Order) => TREE_SORT_ORDER,
        Some(SortOrder::Size) => TREE_SORT_SIZE,
        Some(SortOrder::Z) => TREE_SORT_Z,
    }
}

const fn encode_preview_mode(mode: PreviewMode) -> u32 {
    match mode {
        PreviewMode::Off => TREE_PREVIEW_OFF,
        PreviewMode::Normal => TREE_PREVIEW_NORMAL,
        PreviewMode::Big => TREE_PREVIEW_BIG,
    }
}

const fn encode_preview_view(view: PreviewView) -> u32 {
    match view {
        PreviewView::Preview => TREE_PREVIEW_VIEW_PREVIEW,
        PreviewView::Info => TREE_PREVIEW_VIEW_INFO,
    }
}

const fn encode_preview_kind(kind: TreePreviewKind) -> u32 {
    match kind {
        TreePreviewKind::None => TREE_PREVIEW_KIND_NONE,
        TreePreviewKind::PaneSlots => TREE_PREVIEW_KIND_PANE_SLOTS,
        TreePreviewKind::Lines => TREE_PREVIEW_KIND_LINES,
    }
}

const fn encode_tree_flags(view: &TreeViewBuffer) -> u32 {
    let mut flags = 0_u32;
    if view.sort_reversed() {
        flags |= TREE_FLAG_SORT_REVERSED;
    }
    if view.preview_visible() {
        flags |= TREE_FLAG_PREVIEW_VISIBLE;
    }
    if view.preview_scroll_left() {
        flags |= TREE_FLAG_PREVIEW_SCROLL_LEFT;
    }
    if view.preview_scroll_right() {
        flags |= TREE_FLAG_PREVIEW_SCROLL_RIGHT;
    }
    if view.filter_active() {
        flags |= TREE_FLAG_FILTER_ACTIVE;
    }
    if view.filter_no_matches() {
        flags |= TREE_FLAG_FILTER_NO_MATCHES;
    }
    if view.search_active() {
        flags |= TREE_FLAG_SEARCH_ACTIVE;
    }
    if view.search_backward() {
        flags |= TREE_FLAG_SEARCH_BACKWARD;
    }
    if view.search_icase() {
        flags |= TREE_FLAG_SEARCH_ICASE;
    }
    if view.has_prompt() {
        flags |= TREE_FLAG_HAS_PROMPT;
    }
    if view.prompt_top() {
        flags |= TREE_FLAG_PROMPT_TOP;
    }
    if view.help_visible() {
        flags |= TREE_FLAG_HELP_VISIBLE;
    }
    if view.hide_preview_this_pane() {
        flags |= TREE_FLAG_HIDE_PREVIEW_THIS_PANE;
    }
    if view.preview_client_status_at_top() {
        flags |= TREE_FLAG_PREVIEW_STATUS_TOP;
    }
    if view.waiting_box().is_some() {
        flags |= TREE_FLAG_WAITING_VISIBLE;
    }
    flags
}

fn fill_tree_waiting_box(view: &TreeViewBuffer, out: &mut MuxTreeView) -> Result<(), Failure> {
    match view.waiting_box() {
        Some(wb) => {
            out.waiting_box_x = wb.rect.x;
            out.waiting_box_y = wb.rect.y;
            out.waiting_box_width = wb.rect.width;
            out.waiting_box_height = wb.rect.height;
            out.waiting_text_x = wb.text_x;
            out.waiting_text_y = wb.text_y;
            out.waiting_text_len =
                count_u32(view.waiting_text().len(), "tree waiting text length")?;
            out.waiting_style = encode_cell_style(wb.style);
        }
        None => {
            out.waiting_style = encode_cell_style(CellStyle::DEFAULT);
        }
    }
    Ok(())
}

pub(crate) fn encode_tree_view(view: &TreeViewBuffer) -> Result<MuxTreeView, Failure> {
    let (has_current, current) = opt_u32(view.current());
    let pb = view.preview_box();
    let pi = view.preview_inner();
    let hb = view.help_box();
    let mut out = MuxTreeView {
        pane_id: view.pane().raw(),
        mode_kind: encode_pane_mode(Some(view.mode())),
        width: view.width(),
        height: view.height(),
        list_height: view.list_height(),
        total_lines: view.total_lines(),
        offset: view.offset(),
        has_current,
        current,
        tagged_count: view.tagged_count(),
        sort_order: encode_sort_order(view.sort_order()),
        preview_mode: encode_preview_mode(view.preview_mode()),
        preview_view: encode_preview_view(view.preview_view()),
        preview_kind: encode_preview_kind(view.preview_kind()),
        flags: encode_tree_flags(view),
        preview_box_x: pb.x,
        preview_box_y: pb.y,
        preview_box_width: pb.width,
        preview_box_height: pb.height,
        preview_inner_x: pi.x,
        preview_inner_y: pi.y,
        preview_inner_width: pi.width,
        preview_inner_height: pi.height,
        help_box_x: hb.x,
        help_box_y: hb.y,
        help_box_width: hb.width,
        help_box_height: hb.height,
        row_count: count_u32(view.rows().len(), "tree row count")?,
        filter_len: count_u32(view.filter().len(), "tree filter length")?,
        search_len: count_u32(view.search().len(), "tree search length")?,
        preview_title_len: count_u32(view.preview_title().len(), "tree preview title length")?,
        preview_slot_count: count_u32(view.preview_slots().len(), "tree preview slot count")?,
        preview_line_count: count_u32(view.preview_lines().len(), "tree preview line count")?,
        help_line_count: count_u32(view.help_lines().len(), "tree help line count")?,
        selection_style: encode_cell_style(view.selection_style()),
        border_style: encode_cell_style(view.border_style()),
        ..MuxTreeView::default()
    };
    fill_tree_waiting_box(view, &mut out)?;
    Ok(out)
}

pub(crate) fn encode_tree_row(row: &TreeViewRow) -> Result<MuxTreeViewRow, Failure> {
    let info = encode_status_line_info(row.draw())?;
    let mut flags = 0_u32;
    if row.selected {
        flags |= TREE_ROW_SELECTED;
    }
    if row.tagged {
        flags |= TREE_ROW_TAGGED;
    }
    if row.expanded {
        flags |= TREE_ROW_EXPANDED;
    }
    if row.has_children {
        flags |= TREE_ROW_HAS_CHILDREN;
    }
    Ok(MuxTreeViewRow {
        line_index: row.line_index,
        depth: row.depth,
        flags,
        span_count: info.span_count,
        text_len: info.text_len,
        link_len: info.link_len,
        range_count: info.range_count,
        has_fill: info.has_fill,
        fill_colour: info.fill_colour,
    })
}

pub(crate) fn fill_tree_rows(
    rows: &[TreeViewRow],
    mut into: SliceOut<'_, MuxTreeViewRow>,
) -> Result<(), Failure> {
    for row in rows {
        let _ = encode_tree_row(row)?;
    }
    into.check_fit(rows.len())?;
    for (slot, row) in into.room[..rows.len()].iter_mut().zip(rows.iter()) {
        slot.write(encode_tree_row(row)?);
    }
    into.len.write(rows.len());
    Ok(())
}

pub(crate) fn encode_tree_preview_slot(
    slot: &TreePreviewSlot,
) -> Result<MuxTreePreviewSlot, Failure> {
    let mut flags = 0_u32;
    if slot.active {
        flags |= TREE_SLOT_ACTIVE;
    }
    if slot.hide_content {
        flags |= TREE_SLOT_HIDE_CONTENT;
    }
    let pane_id = match slot.pane {
        Some(p) => {
            flags |= TREE_SLOT_HAS_PANE;
            p.raw()
        }
        None => 0,
    };
    let window_id = match slot.window {
        Some(w) => {
            flags |= TREE_SLOT_HAS_WINDOW;
            w.raw()
        }
        None => 0,
    };
    let window_index = match slot.window_index {
        Some(idx) => {
            flags |= TREE_SLOT_HAS_WINDOW_INDEX;
            idx
        }
        None => 0,
    };
    let session_id = match slot.session {
        Some(s) => {
            flags |= TREE_SLOT_HAS_SESSION;
            s.raw()
        }
        None => 0,
    };
    let client_id = match slot.client {
        Some(c) => {
            flags |= TREE_SLOT_HAS_CLIENT;
            c.raw()
        }
        None => 0,
    };
    let label = if slot.has_label() {
        flags |= TREE_SLOT_HAS_LABEL;
        encode_status_line_info(slot.label_draw())?
    } else {
        MuxViewStatusLine::default()
    };
    Ok(MuxTreePreviewSlot {
        x: slot.rect.x,
        y: slot.rect.y,
        width: slot.rect.width,
        height: slot.rect.height,
        flags,
        pane_id,
        window_id,
        window_index,
        session_id,
        client_id,
        border_style: encode_cell_style(slot.border_style),
        label_style: encode_cell_style(slot.label_style),
        label_span_count: label.span_count,
        label_text_len: label.text_len,
        label_link_len: label.link_len,
        label_range_count: label.range_count,
        label_has_fill: label.has_fill,
        label_fill_colour: label.fill_colour,
    })
}

pub(crate) fn fill_tree_preview_slots(
    slots: &[TreePreviewSlot],
    mut into: SliceOut<'_, MuxTreePreviewSlot>,
) -> Result<(), Failure> {
    for slot in slots {
        let _ = encode_tree_preview_slot(slot)?;
    }
    into.check_fit(slots.len())?;
    for (dst, slot) in into.room[..slots.len()].iter_mut().zip(slots.iter()) {
        dst.write(encode_tree_preview_slot(slot)?);
    }
    into.len.write(slots.len());
    Ok(())
}

pub(crate) fn fill_status_draw_lines(
    lines: &[StatusDrawBuffer],
    mut into: SliceOut<'_, MuxViewStatusLine>,
) -> Result<(), Failure> {
    for line in lines {
        let _ = encode_status_line_info(line)?;
    }
    into.check_fit(lines.len())?;
    for (dst, line) in into.room[..lines.len()].iter_mut().zip(lines.iter()) {
        dst.write(encode_status_line_info(line)?);
    }
    into.len.write(lines.len());
    Ok(())
}

pub(crate) fn encode_switch_view(view: &SwitchViewBuffer) -> Result<MuxSwitchView, Failure> {
    Ok(MuxSwitchView {
        pane_id: view.pane().raw(),
        width: view.width(),
        height: view.height(),
        total_matches: view.total_matches(),
        offset: view.offset(),
        current: view.current(),
        row_count: count_u32(view.rows().len(), "switch row count")?,
        filter_len: count_u32(view.filter().len(), "switch filter length")?,
        mode_style: encode_cell_style(view.mode_style()),
        match_style: encode_cell_style(view.match_style()),
    })
}

pub(crate) fn encode_switch_row(row: &SwitchViewRow) -> Result<MuxSwitchViewRow, Failure> {
    let info = encode_status_line_info(row.draw())?;
    let (has_window_index, window_index) = opt_u32(row.window_index);
    Ok(MuxSwitchViewRow {
        match_index: row.match_index,
        session_id: row.session.raw(),
        has_window_index,
        window_index,
        is_selected: u32::from(row.selected),
        span_count: info.span_count,
        text_len: info.text_len,
        link_len: info.link_len,
        range_count: info.range_count,
        has_fill: info.has_fill,
        fill_colour: info.fill_colour,
    })
}

pub(crate) fn fill_switch_rows(
    rows: &[SwitchViewRow],
    mut into: SliceOut<'_, MuxSwitchViewRow>,
) -> Result<(), Failure> {
    for row in rows {
        let _ = encode_switch_row(row)?;
    }
    into.check_fit(rows.len())?;
    for (dst, row) in into.room[..rows.len()].iter_mut().zip(rows.iter()) {
        dst.write(encode_switch_row(row)?);
    }
    into.len.write(rows.len());
    Ok(())
}
