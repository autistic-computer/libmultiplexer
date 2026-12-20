use std::mem::{MaybeUninit, offset_of};

use multiplexer_engine::{
    ACCOUNT_NAME_BYTES_MAX, ACTIVE_EDITORS_MAX, ACTIVE_TREE_REBUILDS_MAX, AccountIdQuery,
    AccountKind, AlertFlags, AlternateScreen, BACKGROUND_JOBS_MAX, CAPTURE_BYTES_MAX,
    CLIPBOARD_SELECTION_BYTES_MAX, COMMAND_ARGUMENTS_MAX, COMMAND_BYTES_MAX,
    CONTROL_SUBSCRIPTIONS_MAX, CURSOR_CHARACTER_BYTES_MAX, CaptureContent, CaptureEmptyCells,
    CaptureEscape, CaptureLineBound, CaptureLineFlags, CaptureLineNumbers, CaptureLineTime,
    CaptureScreen, CaptureSequences, CaptureTrailingSpaces, CaptureWrappedLines, ClearHyperlinks,
    ClientBytesKind, ClientExitReason, ClientKind, ClientTheme, Colour, CursorShape, DEADLINES_MAX,
    Difference, EDITOR_FILE_BYTES_MAX, ExecutableCheck, FORMAT_FACT_ROUNDS_MAX,
    FORMAT_JOB_COMMAND_BYTES_MAX, FORMAT_JOB_LINE_BYTES_MAX, FORMAT_JOB_OUTPUT_BYTES_MAX,
    FORMAT_JOBS_MAX, FORMAT_JOBS_TOTAL_BYTES_MAX, FORMAT_LOOP_LIMIT, FORMAT_MAX_REPEAT,
    FORMAT_MAX_WIDTH, FORMAT_OUTPUT_BYTES_MAX, FORMAT_STEP_LIMIT, FormatTarget, HOOK_DEPTH_MAX,
    HOST_REPORT_BYTES_MAX, JOB_OUTPUT_BYTES_MAX, JOB_OUTPUT_LINES_MAX, JobOutputMode, JobStderr,
    KeyCode, MouseButton, MouseEncoding, MouseEventKind, MouseFactScreen, MouseModifiers,
    OPTION_VALUE_BYTES_MAX, OUTPUT_DIFFERENCES_MAX, OUTPUT_REPLIES_MAX, OUTPUT_REQUESTS_MAX,
    OUTPUT_REQUESTS_TOTAL_MAX, PANE_FACT_CACHE_MAX, PANE_FACT_QUERIES_MAX,
    PANE_FACTS_TOTAL_BYTES_MAX, PANE_MODES_MAX, PANE_SEARCH_PATTERN_BYTES_MAX, PANE_TABS_MAX,
    POPUP_TITLE_BYTES_MAX, PaneCaptureSource, PaneColours, PaneCursor, PaneExitStatus,
    PaneFactQuery, PaneFactQueryKind, PaneHistory, PaneMouseModes, PaneOutput, PaneProgressBar,
    PaneScrollRegion, PaneSearchCase, PaneSearchMatch, PaneShellMark, PaneStartMode,
    PaneTerminalModes, PipeDirection, ProgressBarState, PromptFreeze, REPLY_BYTES_MAX,
    REPLY_LINES_MAX, RawMouseEvent, RedrawScope, Reply, ReplyKind, Request, RequestId, RequestKind,
    SERVER_ACL_ENTRIES_MAX, SOURCE_DEPTH_MAX, STATUS_INPUT_BYTES_MAX, STATUS_LINKS_BYTES_MAX,
    STATUS_LINKS_MAX, STATUS_RANGES_MAX, STATUS_SPANS_MAX, STATUS_WIDTH_MAX, STYLE_LINK_BYTES_MAX,
    STYLE_TOKEN_BYTES_MAX, TEMP_FILE_PATH_BYTES_MAX, TerminalFeatures, VIEW_RUNS_MAX,
    WAIT_CHANNELS_MAX,
};
use multiplexer_layout::{
    LAYOUT_DEPTH_MAX, PANE_SIZE_MIN, WINDOW_FLOATING_PANES_MAX, WINDOW_SIZE_MAX,
};
use multiplexer_modes::{prompt, tree};
use multiplexer_state::{
    CLIENTS_MAX, ClientId, LINKS_MAX, Limits, LinkAlertFlags, NAME_BYTES_MAX, PANE_BASE_INDEX_MAX,
    PANES_MAX, PaneDetail, PaneFlags, PaneId, QUEUE_DEPTH_MAX, SESSIONS_MAX, SessionId, State,
    WINDOW_INDEX_MAX, WINDOW_PANES_MAX, WINDOWS_MAX, WindowId, buffers, environment,
    keys::{
        self, BracketedPasteMode, CursorKeyMode, ExtendedKeysFormat, ExtendedKeysMode, KeypadMode,
        PaneKeyModes,
    },
};

use crate::{
    copy_abi::{MuxCopyModeRequest, encode_copy_mode},
    status::Failure,
    view_abi::MuxViewRun,
};

const fn max_usize(a: usize, b: usize) -> usize {
    if a > b { a } else { b }
}

pub(crate) const CALLER_PATH_BYTES_MAX: usize = 65_536;
pub(crate) const OPTION_VALUE_MAX: usize = OPTION_VALUE_BYTES_MAX as usize;
pub(crate) const PANE_FACT_BYTES_MAX: usize = 65_536;
pub(crate) const REASON_SIZE_BYTES_MAX: usize = 65_536;
pub(crate) const COMPLETION_BYTES_MAX: usize = buffers::BUFFER_BYTES_MAX as usize;
pub(crate) const CLIPBOARD_BYTES_MAX: usize = buffers::BUFFER_BYTES_MAX as usize;
pub(crate) const GLOB_PATHS_MAX: usize = 4_096;
pub(crate) const FORMAT_BYTES_MAX: usize = 1_048_576;
const WRITE_FILE_PAYLOAD_MAX: usize =
    (buffers::BUFFER_BYTES_MAX as usize) + COMMAND_BYTES_MAX + 2 * RECORD_HEADER_SIZE_BYTES;
const START_PANE_PAYLOAD_MAX: usize = COMMAND_BYTES_MAX
    + COMMAND_ARGUMENTS_MAX * RECORD_HEADER_SIZE_BYTES
    + OPTION_VALUE_MAX
    + RECORD_HEADER_SIZE_BYTES
    + COMMAND_BYTES_MAX
    + RECORD_HEADER_SIZE_BYTES
    + (environment::TOTAL_BYTES_MAX as usize)
    + (environment::VARIABLES_MAX as usize) * 2 * RECORD_HEADER_SIZE_BYTES;
const RUN_JOB_PAYLOAD_MAX: usize = COMMAND_BYTES_MAX
    + RECORD_HEADER_SIZE_BYTES
    + COMMAND_BYTES_MAX
    + RECORD_HEADER_SIZE_BYTES
    + (environment::TOTAL_BYTES_MAX as usize)
    + (environment::VARIABLES_MAX as usize) * 2 * RECORD_HEADER_SIZE_BYTES;
const COPY_MODE_PAYLOAD_MAX: usize = 6 * (COMMAND_BYTES_MAX + RECORD_HEADER_SIZE_BYTES);
const PASTE_PAYLOAD_MAX: usize = buffers::PASTE_OUTPUT_BYTES_MAX as usize;
const VIEW_RUNS_BYTES_MAX: usize = (VIEW_RUNS_MAX as usize) * size_of::<MuxViewRun>();
pub(crate) const OUTPUT_BYTES_MAX: usize = max_usize(
    PASTE_PAYLOAD_MAX,
    max_usize(
        WRITE_FILE_PAYLOAD_MAX,
        max_usize(
            START_PANE_PAYLOAD_MAX,
            max_usize(
                RUN_JOB_PAYLOAD_MAX,
                max_usize(COPY_MODE_PAYLOAD_MAX, VIEW_RUNS_BYTES_MAX),
            ),
        ),
    ),
);
pub(crate) const PENDING_REPLIES_MAX: usize = QUEUE_DEPTH_MAX as usize;
pub(crate) const PENDING_REQUEST_BURST_MAX: usize =
    (PANES_MAX as usize) + (WINDOW_PANES_MAX as usize) + 1;
pub(crate) const PENDING_REQUESTS_MAX: usize = PENDING_REQUEST_BURST_MAX * 2;
pub(crate) const PENDING_REQUESTS_QUEUE_MAX: usize =
    (PENDING_REQUESTS_MAX - PENDING_REQUEST_BURST_MAX) + OUTPUT_REQUESTS_TOTAL_MAX;
pub(crate) const PENDING_FIXES_MAX: usize = 65_536;
pub(crate) const IN_FLIGHT_MAX: usize = BACKGROUND_JOBS_MAX
    + FORMAT_JOBS_MAX
    + (CLIENTS_MAX as usize)
    + ACTIVE_EDITORS_MAX
    + ACTIVE_TREE_REBUILDS_MAX
    + 1;

pub(crate) const CLIENT_TERMINAL: u32 = 1;
pub(crate) const CLIENT_CONTROL: u32 = 2;

pub(crate) const CLIENT_PEER_SERVER_OWNER: u32 = 1;
pub(crate) const CLIENT_PEER_CREDENTIALS: u32 = 2;
pub(crate) const CLIENT_PEER_UNKNOWN: u32 = 3;

pub(crate) const TERM_FEATURES_MASK: u32 = 0x7f;

pub(crate) const PANE_EXIT_EXITED: u32 = 1;
pub(crate) const PANE_EXIT_SIGNALED: u32 = 2;

pub(crate) const ALT_SCREEN_NORMAL: u32 = 0;
pub(crate) const ALT_SCREEN_ALTERNATE: u32 = 1;

pub(crate) const PANE_FACT_TITLE: u32 = 1;
pub(crate) const PANE_FACT_WORKING_DIRECTORY: u32 = 2;
pub(crate) const PANE_FACT_CURRENT_COMMAND: u32 = 3;
pub(crate) const PANE_FACT_CURRENT_PID: u32 = 4;
pub(crate) const PANE_FACT_ALTERNATE_SCREEN: u32 = 5;
pub(crate) const PANE_FACT_KEY_MODES: u32 = 6;
pub(crate) const PANE_FACT_MOUSE_MODES: u32 = 7;
pub(crate) const PANE_FACT_CURSOR: u32 = 8;
pub(crate) const PANE_FACT_HISTORY: u32 = 9;
pub(crate) const PANE_FACT_TERMINAL_MODES: u32 = 10;
pub(crate) const PANE_FACT_PATH: u32 = 11;
pub(crate) const PANE_FACT_PROGRESS_BAR: u32 = 12;
pub(crate) const PANE_FACT_TTY: u32 = 13;
pub(crate) const PANE_FACT_CURSOR_CHARACTER: u32 = 14;
pub(crate) const PANE_FACT_COLOURS: u32 = 15;
pub(crate) const PANE_FACT_SCROLL_REGION: u32 = 16;
pub(crate) const PANE_FACT_OUTPUT: u32 = 17;
pub(crate) const PANE_FACT_SEARCH_STRING: u32 = 18;
pub(crate) const PANE_FACT_TABS: u32 = 19;

pub(crate) const CURSOR_SHAPE_DEFAULT: u32 = 0;
pub(crate) const CURSOR_SHAPE_BLOCK: u32 = 1;
pub(crate) const CURSOR_SHAPE_UNDERLINE: u32 = 2;
pub(crate) const CURSOR_SHAPE_BAR: u32 = 3;

pub(crate) const POPUP_FACT_KEY_MODES: u32 = 1;
pub(crate) const POPUP_FACT_MOUSE_MODES: u32 = 2;

pub(crate) const ACCOUNT_USER: u32 = 1;
pub(crate) const ACCOUNT_GROUP: u32 = 2;

pub(crate) const EXECUTABLE_YES: u32 = 1;
pub(crate) const EXECUTABLE_NO: u32 = 2;

pub(crate) const PROGRESS_BAR_HIDDEN: u32 = 0;
pub(crate) const PROGRESS_BAR_NORMAL: u32 = 1;
pub(crate) const PROGRESS_BAR_ERROR: u32 = 2;
pub(crate) const PROGRESS_BAR_INDETERMINATE: u32 = 3;
pub(crate) const PROGRESS_BAR_PAUSED: u32 = 4;

pub(crate) const CAPTURE_SOURCE_GRID: u32 = 1;
pub(crate) const CAPTURE_SOURCE_PENDING: u32 = 2;
pub(crate) const CAPTURE_SOURCE_HISTORY: u32 = 3;

pub(crate) const CAPTURE_SCREEN_MAIN: u32 = 1;
pub(crate) const CAPTURE_SCREEN_ALTERNATE: u32 = 2;
pub(crate) const CAPTURE_SCREEN_MODE: u32 = 3;

pub(crate) const CAPTURE_CONTENT_TEXT: u32 = 1;
pub(crate) const CAPTURE_CONTENT_HYPERLINKS: u32 = 2;

pub(crate) const CAPTURE_BOUND_VISIBLE_TOP: u32 = 1;
pub(crate) const CAPTURE_BOUND_VISIBLE_BOTTOM: u32 = 2;
pub(crate) const CAPTURE_BOUND_HISTORY_TOP: u32 = 3;
pub(crate) const CAPTURE_BOUND_LINE: u32 = 4;

pub(crate) const CAPTURE_SEQUENCES_PLAIN: u32 = 1;
pub(crate) const CAPTURE_SEQUENCES_INCLUDE: u32 = 2;

pub(crate) const CAPTURE_ESCAPE_RAW: u32 = 1;
pub(crate) const CAPTURE_ESCAPE_OCTAL: u32 = 2;

pub(crate) const CAPTURE_LINE_NUMBERS_OMIT: u32 = 1;
pub(crate) const CAPTURE_LINE_NUMBERS_INCLUDE: u32 = 2;

pub(crate) const CAPTURE_LINE_FLAGS_OMIT: u32 = 1;
pub(crate) const CAPTURE_LINE_FLAGS_INCLUDE: u32 = 2;

pub(crate) const CAPTURE_LINE_TIME_OMIT: u32 = 1;
pub(crate) const CAPTURE_LINE_TIME_INCLUDE: u32 = 2;

pub(crate) const CAPTURE_WRAPPED_BREAK: u32 = 1;
pub(crate) const CAPTURE_WRAPPED_JOIN: u32 = 2;

pub(crate) const CAPTURE_EMPTY_CELLS_INCLUDE: u32 = 1;
pub(crate) const CAPTURE_EMPTY_CELLS_OMIT: u32 = 2;

pub(crate) const CAPTURE_TRAILING_SPACES_TRIM: u32 = 1;
pub(crate) const CAPTURE_TRAILING_SPACES_PRESERVE: u32 = 2;

pub(crate) const CAPTURE_RESULT_BYTES: u32 = 1;
pub(crate) const CAPTURE_RESULT_NO_ALTERNATE_SCREEN: u32 = 2;

pub(crate) const CLEAR_HYPERLINKS_KEEP: u32 = 1;
pub(crate) const CLEAR_HYPERLINKS_CLEAR: u32 = 2;

pub(crate) const PIPE_DIR_OUTPUT: u32 = 1;
pub(crate) const PIPE_DIR_INPUT: u32 = 2;
pub(crate) const PIPE_DIR_INPUT_OUTPUT: u32 = 3;

pub(crate) const SEARCH_MATCH_GLOB: u32 = 1;
pub(crate) const SEARCH_MATCH_REGEX: u32 = 2;

pub(crate) const SEARCH_CASE_SENSITIVE: u32 = 1;
pub(crate) const SEARCH_CASE_INSENSITIVE: u32 = 2;

pub(crate) const MOUSE_FACT_SCREEN_MAIN: u32 = 1;
pub(crate) const MOUSE_FACT_SCREEN_MODE: u32 = 2;

pub(crate) const FACT_QUERY_HISTORY_ALL_BYTES: u32 = 1;
pub(crate) const FACT_QUERY_MOUSE_WORD: u32 = 2;
pub(crate) const FACT_QUERY_MOUSE_LINE: u32 = 3;
pub(crate) const FACT_QUERY_MOUSE_HYPERLINK: u32 = 4;
pub(crate) const FACT_QUERY_PANE_SEARCH: u32 = 5;

pub(crate) const FACT_ANSWER_MISSING: u32 = 1;
pub(crate) const FACT_ANSWER_BYTES: u32 = 2;
pub(crate) const FACT_ANSWER_SEARCH: u32 = 3;

pub(crate) const TERM_MODE_FOCUS_EVENTS: u32 = 1 << 0;
pub(crate) const TERM_MODE_THEME_UPDATES: u32 = 1 << 1;
pub(crate) const TERM_MODE_INSERT: u32 = 1 << 2;
pub(crate) const TERM_MODE_ORIGIN: u32 = 1 << 3;
pub(crate) const TERM_MODE_WRAP: u32 = 1 << 4;
pub(crate) const TERM_MODE_SYNCHRONIZED_OUTPUT: u32 = 1 << 5;
pub(crate) const TERM_MODE_MASK: u32 = TERM_MODE_FOCUS_EVENTS
    | TERM_MODE_THEME_UPDATES
    | TERM_MODE_INSERT
    | TERM_MODE_ORIGIN
    | TERM_MODE_WRAP
    | TERM_MODE_SYNCHRONIZED_OUTPUT;

pub(crate) const MOUSE_MODE_STANDARD: u32 = 0x0020;
pub(crate) const MOUSE_MODE_BUTTON: u32 = 0x0040;
pub(crate) const MOUSE_MODE_UTF8: u32 = 0x0100;
pub(crate) const MOUSE_MODE_SGR: u32 = 0x0200;
pub(crate) const MOUSE_MODE_ALL: u32 = 0x1000;
pub(crate) const MOUSE_MODE_MASK: u32 =
    MOUSE_MODE_STANDARD | MOUSE_MODE_BUTTON | MOUSE_MODE_UTF8 | MOUSE_MODE_SGR | MOUSE_MODE_ALL;

pub(crate) const MOUSE_EVENT_DOWN: u32 = 1;
pub(crate) const MOUSE_EVENT_UP: u32 = 2;
pub(crate) const MOUSE_EVENT_DRAG: u32 = 3;
pub(crate) const MOUSE_EVENT_MOVE: u32 = 4;
pub(crate) const MOUSE_EVENT_WHEEL_UP: u32 = 5;
pub(crate) const MOUSE_EVENT_WHEEL_DOWN: u32 = 6;

pub(crate) const MOUSE_BUTTON_1: u32 = 1;
pub(crate) const MOUSE_BUTTON_2: u32 = 2;
pub(crate) const MOUSE_BUTTON_3: u32 = 3;
pub(crate) const MOUSE_BUTTON_6: u32 = 6;
pub(crate) const MOUSE_BUTTON_7: u32 = 7;
pub(crate) const MOUSE_BUTTON_8: u32 = 8;
pub(crate) const MOUSE_BUTTON_9: u32 = 9;
pub(crate) const MOUSE_BUTTON_10: u32 = 10;
pub(crate) const MOUSE_BUTTON_11: u32 = 11;

pub(crate) const MOUSE_MOD_SHIFT: u32 = 4;
pub(crate) const MOUSE_MOD_META: u32 = 8;
pub(crate) const MOUSE_MOD_CTRL: u32 = 16;
pub(crate) const MOUSE_MOD_MASK: u32 = MOUSE_MOD_SHIFT | MOUSE_MOD_META | MOUSE_MOD_CTRL;

pub(crate) const MOUSE_ENCODING_SGR: u32 = 1;
pub(crate) const MOUSE_ENCODING_LEGACY: u32 = 2;

pub(crate) const CLIENT_THEME_LIGHT: u32 = 1;
pub(crate) const CLIENT_THEME_DARK: u32 = 2;

pub(crate) const SHELL_MARK_PROMPT: u32 = 1;
pub(crate) const SHELL_MARK_COMMAND_STARTED: u32 = 2;
pub(crate) const SHELL_MARK_COMMAND_FINISHED: u32 = 3;

pub(crate) const CURSOR_KEYS_NORMAL: u32 = 0;
pub(crate) const CURSOR_KEYS_APPLICATION: u32 = 1;

pub(crate) const KEYPAD_NORMAL: u32 = 0;
pub(crate) const KEYPAD_APPLICATION: u32 = 1;

pub(crate) const BRACKETED_PASTE_DISABLED: u32 = 0;
pub(crate) const BRACKETED_PASTE_ENABLED: u32 = 1;

pub(crate) const EXTENDED_KEYS_STANDARD: u32 = 0;
pub(crate) const EXTENDED_KEYS_MODE1: u32 = 1;
pub(crate) const EXTENDED_KEYS_MODE2: u32 = 2;

pub(crate) const EXTENDED_KEYS_FORMAT_CSI_U: u32 = 1;
pub(crate) const EXTENDED_KEYS_FORMAT_XTERM: u32 = 2;

pub(crate) const PANE_START_LOGIN_SHELL: u32 = 1;
pub(crate) const PANE_START_SHELL_COMMAND: u32 = 2;
pub(crate) const PANE_START_DIRECT: u32 = 3;

pub(crate) const JOB_STDERR_DISCARD: u32 = 1;
pub(crate) const JOB_STDERR_CAPTURE: u32 = 2;

pub(crate) const JOB_OUTPUT_ON_EXIT: u32 = 1;
pub(crate) const JOB_OUTPUT_STREAM: u32 = 2;

pub(crate) const FILE_WRITE_TRUNCATE: u32 = 1;
pub(crate) const FILE_WRITE_APPEND: u32 = 2;

pub(crate) const CLIENT_BYTES_CONTROL: u32 = 1;
pub(crate) const CLIENT_BYTES_REPLY: u32 = 2;

pub(crate) const REDRAW_ALL: u32 = 1;
pub(crate) const REDRAW_STATUS: u32 = 2;

pub(crate) const PROMPT_FREEZE: u32 = 1;
pub(crate) const PROMPT_NO_FREEZE: u32 = 2;

pub(crate) const CLIENT_EXIT_NONE: u32 = 0;
pub(crate) const CLIENT_EXIT_DETACHED: u32 = 1;
pub(crate) const CLIENT_EXIT_DETACHED_HUP: u32 = 2;
pub(crate) const CLIENT_EXIT_LOST_TTY: u32 = 3;
pub(crate) const CLIENT_EXIT_TERMINATED: u32 = 4;
pub(crate) const CLIENT_EXIT_LOST_SERVER: u32 = 5;
pub(crate) const CLIENT_EXIT_EXITED: u32 = 6;
pub(crate) const CLIENT_EXIT_SERVER_EXITED: u32 = 7;
pub(crate) const CLIENT_EXIT_MESSAGE_PROVIDED: u32 = 8;

pub(crate) const REQ_FLAG_HAS_DIRECTORY: u32 = 1 << 0;
pub(crate) const REQ_FLAG_HAS_CLIENT: u32 = 1 << 1;
pub(crate) const REQ_FLAG_HAS_SESSION: u32 = 1 << 2;
pub(crate) const REQ_FLAG_HAS_MESSAGE: u32 = 1 << 3;
pub(crate) const REQ_FLAG_HAS_PANE: u32 = 1 << 4;
pub(crate) const REQ_FLAG_IGNORE_KEYS: u32 = 1 << 5;
pub(crate) const REQ_FLAG_IGNORE_STYLES: u32 = 1 << 6;
pub(crate) const REQ_FLAG_HAS_SELECTION: u32 = 1 << 7;

pub(crate) const REQUEST_START_PANE: u32 = 1;
pub(crate) const REQUEST_RESIZE_PANE: u32 = 2;
pub(crate) const REQUEST_WRITE_PANE: u32 = 3;
pub(crate) const REQUEST_RESET_PANE: u32 = 4;
pub(crate) const REQUEST_CLOSE_PANE: u32 = 5;
pub(crate) const REQUEST_RUN_JOB: u32 = 6;
pub(crate) const REQUEST_READ_FILE: u32 = 7;
pub(crate) const REQUEST_WRITE_FILE: u32 = 8;
pub(crate) const REQUEST_GLOB_PATHS: u32 = 9;
pub(crate) const REQUEST_PANE_VIEW_LINE: u32 = 10;
pub(crate) const REQUEST_CLIENT_BYTES: u32 = 11;
pub(crate) const REQUEST_DETACH_CLIENT: u32 = 12;
pub(crate) const REQUEST_SUSPEND_CLIENT: u32 = 13;
pub(crate) const REQUEST_LOCK_CLIENT: u32 = 14;
pub(crate) const REQUEST_END_CLIENT: u32 = 15;
pub(crate) const REQUEST_SET_CLIPBOARD: u32 = 16;
pub(crate) const REQUEST_COPY_MODE_ACTION: u32 = 17;
pub(crate) const REQUEST_STOP_SERVER: u32 = 18;
pub(crate) const REQUEST_EXEC_CLIENT: u32 = 19;
pub(crate) const REQUEST_REDRAW_CLIENT: u32 = 20;
pub(crate) const REQUEST_QUERY_CLIPBOARD: u32 = 21;
pub(crate) const REQUEST_REPORT_PANE_COLOURS: u32 = 22;
pub(crate) const REQUEST_CLIENT_MESSAGE: u32 = 23;
pub(crate) const REQUEST_PROMPT_OPENED: u32 = 24;
pub(crate) const REQUEST_QUERY_TERMINAL_COLOURS: u32 = 25;
pub(crate) const REQUEST_CAPTURE_PANE: u32 = 26;
pub(crate) const REQUEST_CLEAR_PANE_HISTORY: u32 = 27;
pub(crate) const REQUEST_OPEN_PANE_PIPE: u32 = 28;
pub(crate) const REQUEST_CLOSE_PANE_PIPE: u32 = 29;
pub(crate) const REQUEST_TRIM_PANE_HISTORY: u32 = 30;
pub(crate) const REQUEST_FEED_PANE_INPUT: u32 = 31;
pub(crate) const REQUEST_QUERY_PANE_FACTS: u32 = 32;
pub(crate) const REQUEST_OPEN_POPUP: u32 = 33;
pub(crate) const REQUEST_RESIZE_POPUP: u32 = 34;
pub(crate) const REQUEST_WRITE_POPUP: u32 = 35;
pub(crate) const REQUEST_CLOSE_POPUP: u32 = 36;
pub(crate) const REQUEST_CREATE_TEMP_FILE: u32 = 37;
pub(crate) const REQUEST_REMOVE_FILE: u32 = 38;
pub(crate) const REQUEST_LOOKUP_ACCOUNT: u32 = 39;
pub(crate) const REQUEST_QUERY_TERMINALS: u32 = 40;
pub(crate) const REQUEST_QUERY_JOBS: u32 = 41;
pub(crate) const REQUEST_CHECK_EXECUTABLE: u32 = 42;
pub(crate) const REQUEST_CANCEL_JOB: u32 = 43;
pub(crate) const REQUEST_CANCEL_PANE_INPUT: u32 = 44;
pub(crate) const REQUEST_LOOKUP_ACCOUNT_NAMES: u32 = 45;

pub(crate) const REPLY_OK: u32 = 1;
pub(crate) const REPLY_OK_RAW: u32 = 2;
pub(crate) const REPLY_ERROR: u32 = 3;
pub(crate) const REPLY_NOT_BUILT: u32 = 4;
pub(crate) const REPLY_CLIENT_CONNECTED: u32 = 5;
pub(crate) const REPLY_EXIT_STATUS: u32 = 6;

pub(crate) const PANE_FLAG_HAS_PTY: u32 = 1 << 0;
pub(crate) const PANE_FLAG_VISIBLE: u32 = 1 << 1;
pub(crate) const PANE_FLAG_FLOATING: u32 = 1 << 2;
pub(crate) const PANE_FLAG_BORDERLESS: u32 = 1 << 3;
pub(crate) const PANE_FLAG_EMPTY: u32 = 1 << 4;
pub(crate) const PANE_FLAG_ACTIVE: u32 = 1 << 5;
pub(crate) const PANE_FLAG_OVER_ZOOM: u32 = 1 << 6;
pub(crate) const PANE_FLAG_SAVED_FLOATING_GEOM: u32 = 1 << 7;

pub(crate) const LINK_FLAG_ACTIVITY: u32 = 1 << 0;
pub(crate) const LINK_FLAG_BELL: u32 = 1 << 1;
pub(crate) const LINK_FLAG_SILENCE: u32 = 1 << 2;

const RECORD_HEADER_SIZE_BYTES: usize = 4;

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());
const _: () = assert!(align_of::<u64>() >= align_of::<usize>());
const _: () = assert!(SESSIONS_MAX == 1_024);
const _: () = assert!(WINDOWS_MAX == 8_192);
const _: () = assert!(LINKS_MAX == 16_384);
const _: () = assert!(PANES_MAX == 16_384);
const _: () = assert!(WINDOW_PANES_MAX == 1_024);
const _: () = assert!(CLIENTS_MAX == 256);
const _: () = assert!(QUEUE_DEPTH_MAX == 65_536);
const _: () = assert!(COMMAND_ARGUMENTS_MAX == 1_024);
const _: () = assert!(COMMAND_BYTES_MAX == 1_048_576);
const _: () = assert!(CALLER_PATH_BYTES_MAX == 65_536);
const _: () = assert!(environment::VARIABLES_MAX == 4_096);
const _: () = assert!(environment::NAME_BYTES_MAX == 4_096);
const _: () = assert!(environment::VALUE_BYTES_MAX == 131_072);
const _: () = assert!(environment::TOTAL_BYTES_MAX == 2_097_152);
const _: () = assert!(NAME_BYTES_MAX == 1_024);
const _: () = assert!(PANE_FACT_BYTES_MAX == 65_536);
const _: () = assert!(REASON_SIZE_BYTES_MAX == 65_536);
const _: () = assert!(COMPLETION_BYTES_MAX == 16_777_216);
const _: () = assert!(GLOB_PATHS_MAX == 4_096);
const _: () = assert!(FORMAT_BYTES_MAX == 1_048_576);
const _: () = assert!(OUTPUT_BYTES_MAX == 67_108_864);
const _: () = assert!(OUTPUT_BYTES_MAX >= WRITE_FILE_PAYLOAD_MAX);
const _: () = assert!(OUTPUT_BYTES_MAX >= START_PANE_PAYLOAD_MAX);
const _: () = assert!(OUTPUT_BYTES_MAX >= RUN_JOB_PAYLOAD_MAX);
const _: () = assert!(OUTPUT_BYTES_MAX >= COPY_MODE_PAYLOAD_MAX);
const _: () = assert!(OUTPUT_BYTES_MAX >= PASTE_PAYLOAD_MAX);
const _: () = assert!(OUTPUT_BYTES_MAX >= VIEW_RUNS_BYTES_MAX);
const _: () = assert!(OUTPUT_BYTES_MAX >= (buffers::BUFFER_BYTES_MAX as usize));
const _: () =
    assert!(OUTPUT_BYTES_MAX >= REPLY_BYTES_MAX + REPLY_LINES_MAX * RECORD_HEADER_SIZE_BYTES);
const _: () = assert!(OPTION_VALUE_MAX == 65_536);
const _: () = assert!(PENDING_REPLIES_MAX == 65_536);
const _: () = assert!(PENDING_REQUEST_BURST_MAX == 17_409);
const _: () = assert!(PENDING_REQUESTS_MAX == 34_818);
const _: () = assert!(PENDING_REQUESTS_QUEUE_MAX == 83_969);
const _: () = assert!(PENDING_FIXES_MAX == 65_536);
const _: () = assert!(IN_FLIGHT_MAX == 2_817);
const _: () = assert!(ACCOUNT_NAME_BYTES_MAX == 1_024);
const _: () = assert!(HOST_REPORT_BYTES_MAX == 1_048_576);
const _: () = assert!(TEMP_FILE_PATH_BYTES_MAX == 4_096);
const _: () = assert!(EDITOR_FILE_BYTES_MAX == 16_777_216);
const _: () = assert!(ACTIVE_EDITORS_MAX == 256);
const _: () = assert!(ACTIVE_TREE_REBUILDS_MAX == 256);
const _: () = assert!(POPUP_TITLE_BYTES_MAX == 65_536);
const _: () = assert!(SERVER_ACL_ENTRIES_MAX == 1_024);
const _: () = assert!(OUTPUT_BYTES_MAX >= EDITOR_FILE_BYTES_MAX);
const _: () = assert!(CAPTURE_BYTES_MAX == 16_777_216);
const _: () = assert!(FORMAT_FACT_ROUNDS_MAX == 16);
const _: () = assert!(PANE_FACT_QUERIES_MAX == 256);
const _: () = assert!(PANE_FACT_CACHE_MAX == 1_024);
const _: () = assert!(PANE_FACTS_TOTAL_BYTES_MAX == 1_048_576);
const _: () = assert!(PANE_SEARCH_PATTERN_BYTES_MAX == 4_096);
const _: () = assert!(FORMAT_JOBS_MAX == 1_024);
const _: () = assert!(FORMAT_JOB_COMMAND_BYTES_MAX == 65_536);
const _: () = assert!(FORMAT_JOB_LINE_BYTES_MAX == 65_536);
const _: () = assert!(FORMAT_JOB_OUTPUT_BYTES_MAX == 65_536);
const _: () = assert!(FORMAT_JOBS_TOTAL_BYTES_MAX == 4_194_304);
const _: () = assert!(CURSOR_CHARACTER_BYTES_MAX == 64);
const _: () = assert!(PANE_TABS_MAX == 10_000);
const _: () = assert!(BACKGROUND_JOBS_MAX == 1_024);
const _: () = assert!(DEADLINES_MAX == 4_096);
const _: () = assert!(PANE_MODES_MAX == 16);
const _: () = assert!(PANE_BASE_INDEX_MAX == 65_535);
const _: () = assert!(WINDOW_INDEX_MAX == 2_147_483_647);
const _: () = assert!(WINDOW_SIZE_MAX == 10_000);
const _: () = assert!(PANE_SIZE_MIN == 1);
const _: () = assert!(WINDOW_FLOATING_PANES_MAX == 256);
const _: () = assert!(LAYOUT_DEPTH_MAX == 256);
const _: () = assert!(SOURCE_DEPTH_MAX == 50);
const _: () = assert!(prompt::PROMPT_BYTES_MAX == 65_536);
const _: () = assert!(prompt::LABEL_BYTES_MAX == 65_536);
const _: () = assert!(prompt::HISTORY_ENTRIES_MAX == 4_096);
const _: () = assert!(prompt::COMPLETION_CANDIDATES_MAX == 4_096);
const _: () = assert!(prompt::PROMPT_STEPS_MAX == 64);
const _: () = assert!(tree::ITEMS_MAX == 65_536);
const _: () = assert!(tree::DEPTH_MAX == 64);
const _: () = assert!(tree::FILTER_BYTES_MAX == 16_384);
const _: () = assert!(tree::SEARCH_BYTES_MAX == 16_384);
const _: () = assert!(tree::ITEM_NAME_BYTES_MAX == 4_096);
const _: () = assert!(tree::ITEM_TEXT_BYTES_MAX == 65_536);
const _: () = assert!(STATUS_WIDTH_MAX == 10_000);
const _: () = assert!(STATUS_INPUT_BYTES_MAX == 262_144);
const _: () = assert!(STATUS_SPANS_MAX == 10_000);
const _: () = assert!(STATUS_RANGES_MAX == 1_024);
const _: () = assert!(STATUS_LINKS_MAX == 4_096);
const _: () = assert!(STATUS_LINKS_BYTES_MAX == 65_536);
const _: () = assert!(STYLE_TOKEN_BYTES_MAX == 255);
const _: () = assert!(STYLE_LINK_BYTES_MAX == 250);
const _: () = assert!(FORMAT_LOOP_LIMIT == 100);
const _: () = assert!(FORMAT_MAX_WIDTH == 10_000);
const _: () = assert!(FORMAT_MAX_REPEAT == 10_000);
const _: () = assert!(FORMAT_STEP_LIMIT == 1_000_000);
const _: () = assert!(FORMAT_OUTPUT_BYTES_MAX == 16_777_216);
const _: () = assert!(buffers::BUFFERS_MAX == 4_096);
const _: () = assert!(buffers::BUFFER_BYTES_MAX == 16_777_216);
const _: () = assert!(buffers::TOTAL_BYTES_MAX == 67_108_864);
const _: () = assert!(buffers::NAME_BYTES_MAX == 4_096);
const _: () = assert!(keys::TABLES_MAX == 256);
const _: () = assert!(keys::BINDINGS_PER_TABLE_MAX == 4_096);
const _: () = assert!(keys::TABLE_NAME_BYTES_MAX == 1_024);
const _: () = assert!(CLIPBOARD_SELECTION_BYTES_MAX == 1_024);
const _: () = assert!(OUTPUT_REQUESTS_MAX == 65_536);
const _: () = assert!(OUTPUT_REQUESTS_TOTAL_MAX == 66_560);
const _: () = assert!(OUTPUT_REPLIES_MAX == 65_536);
const _: () = assert!(OUTPUT_DIFFERENCES_MAX == 4_096);
const _: () = assert!(JOB_OUTPUT_LINES_MAX == 4_096);
const _: () = assert!(JOB_OUTPUT_BYTES_MAX == 1_048_576);
const _: () = assert!(WAIT_CHANNELS_MAX == 1_024);
const _: () = assert!(HOOK_DEPTH_MAX == 64);
const _: () = assert!(CONTROL_SUBSCRIPTIONS_MAX == 64);
const _: () = assert!(PaneMouseModes::STANDARD.bits() as u32 == MOUSE_MODE_STANDARD);
const _: () = assert!(PaneMouseModes::BUTTON.bits() as u32 == MOUSE_MODE_BUTTON);
const _: () = assert!(PaneMouseModes::UTF8.bits() as u32 == MOUSE_MODE_UTF8);
const _: () = assert!(PaneMouseModes::SGR.bits() as u32 == MOUSE_MODE_SGR);
const _: () = assert!(PaneMouseModes::ALL.bits() as u32 == MOUSE_MODE_ALL);
const _: () = assert!(MouseModifiers::SHIFT.bits() as u32 == MOUSE_MOD_SHIFT);
const _: () = assert!(MouseModifiers::META.bits() as u32 == MOUSE_MOD_META);
const _: () = assert!(MouseModifiers::CTRL.bits() as u32 == MOUSE_MOD_CTRL);
const _: () = assert!(TerminalFeatures::UTF8.bits() == 1 << 0);
const _: () = assert!(TerminalFeatures::CLIPBOARD.bits() == 1 << 1);
const _: () = assert!(TerminalFeatures::EXTENDED_KEYS.bits() == 1 << 2);
const _: () = assert!(TerminalFeatures::FOCUS_EVENTS.bits() == 1 << 3);
const _: () = assert!(TerminalFeatures::RGB.bits() == 1 << 4);
const _: () = assert!(TerminalFeatures::HYPERLINKS.bits() == 1 << 5);
const _: () = assert!(TerminalFeatures::SYNC_OUTPUT.bits() == 1 << 6);

pub(crate) trait SameType<Other> {}
impl<T> SameType<T> for T {}

pub(crate) const fn assert_field_type<T, F, Expected>(_accessor: fn(&T) -> *const F)
where
    F: SameType<Expected>,
{
}

/// Capacity limits for creating a [`MuxEngine`].
///
/// Every field must be at least `1` and at most its hard ceiling defined by
/// `MUX_*_MAX` in `multiplexer.h`; out-of-range values fail creation with
/// `-3` (`MUX_INVALID_LIMIT`).
///
/// [`MuxEngine`]: crate::MuxEngine
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLimits {
    /// Maximum live sessions (`1..=1024`).
    pub sessions: u32,
    /// Maximum live windows (`1..=8192`).
    pub windows: u32,
    /// Maximum session-window links (`1..=16384`).
    pub links: u32,
    /// Maximum live panes (`1..=16384`).
    pub panes: u32,
    /// Maximum panes in one window (`1..=1024`).
    pub panes_per_window: u32,
    /// Maximum queued commands (`1..=65536`).
    pub queue_depth: u32,
}

const _: () = {
    assert!(size_of::<MuxLimits>() == 24);
    assert!(size_of::<MuxLimits>() == size_of::<u32>() * 6);
    assert!(align_of::<MuxLimits>() == 4);
    assert!(offset_of!(MuxLimits, sessions) == 0);
    assert!(offset_of!(MuxLimits, windows) == 4);
    assert!(offset_of!(MuxLimits, links) == 8);
    assert!(offset_of!(MuxLimits, panes) == 12);
    assert!(offset_of!(MuxLimits, panes_per_window) == 16);
    assert!(offset_of!(MuxLimits, queue_depth) == 20);
    assert_field_type::<MuxLimits, _, u32>(|s| &raw const s.sessions);
    assert_field_type::<MuxLimits, _, u32>(|s| &raw const s.windows);
    assert_field_type::<MuxLimits, _, u32>(|s| &raw const s.links);
    assert_field_type::<MuxLimits, _, u32>(|s| &raw const s.panes);
    assert_field_type::<MuxLimits, _, u32>(|s| &raw const s.panes_per_window);
    assert_field_type::<MuxLimits, _, u32>(|s| &raw const s.queue_depth);
};

impl From<&MuxLimits> for Limits {
    fn from(limits: &MuxLimits) -> Self {
        Self {
            sessions: limits.sessions,
            windows: limits.windows,
            links: limits.links,
            panes: limits.panes,
            panes_per_window: limits.panes_per_window,
            queue_depth: limits.queue_depth,
        }
    }
}

/// Borrowed byte slice passed into the library for the duration of one call.
///
/// Bytes are not NUL-terminated and need not be UTF-8. The library copies what
/// it needs before returning and never retains `data`.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxBytes {
    /// Caller-owned buffer; may be null only when `len == 0`.
    pub data: *const u8,
    /// Length in bytes.
    pub len: usize,
}

const _: () = {
    assert!(size_of::<*const u8>() == size_of::<usize>());
    assert!(align_of::<*const u8>() == align_of::<usize>());
    assert!(size_of::<MuxBytes>() == 2 * size_of::<usize>());
    assert!(size_of::<MuxBytes>() == size_of::<*const u8>() + size_of::<usize>());
    assert!(align_of::<MuxBytes>() == align_of::<usize>());
    assert!(offset_of!(MuxBytes, data) == 0);
    assert!(offset_of!(MuxBytes, len) == size_of::<usize>());
    assert_field_type::<MuxBytes, _, *const u8>(|s| &raw const s.data);
    assert_field_type::<MuxBytes, _, usize>(|s| &raw const s.len);
};

/// Borrowed environment variable name and value pair.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxEnvPair {
    /// Variable name bytes; must not contain `=`.
    pub name: MuxBytes,
    pub value: MuxBytes,
}

const _: () = {
    assert!(size_of::<MuxEnvPair>() == 4 * size_of::<usize>());
    assert!(size_of::<MuxEnvPair>() == size_of::<MuxBytes>() * 2);
    assert!(align_of::<MuxEnvPair>() == align_of::<usize>());
    assert!(offset_of!(MuxEnvPair, name) == 0);
    assert!(offset_of!(MuxEnvPair, value) == 2 * size_of::<usize>());
    assert_field_type::<MuxEnvPair, _, MuxBytes>(|s| &raw const s.name);
    assert_field_type::<MuxEnvPair, _, MuxBytes>(|s| &raw const s.value);
};

/// Caller context passed with command submissions.
///
/// Each `has_*` flag must be `0` or `1`; when `0`, its paired ID or slice
/// (`{NULL, 0}`) must be zero. All nested slices are borrowed for the call.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxCaller {
    pub directory: MuxBytes,
    pub home: MuxBytes,
    /// Caller-owned array of `environment_count` entries; may be null when
    /// `environment_count == 0`.
    pub environment: *const MuxEnvPair,
    pub environment_count: usize,
    /// Zero when `has_client == 0`.
    pub client_id: u32,
    /// `0` or `1`.
    pub has_client: u32,
    /// `0` or `1`.
    pub has_directory: u32,
    /// `0` or `1`.
    pub has_home: u32,
}

const _: () = {
    assert!(size_of::<MuxCaller>() == 6 * size_of::<usize>() + 16);
    assert!(
        size_of::<MuxCaller>()
            == size_of::<MuxBytes>() * 2
                + size_of::<*const MuxEnvPair>()
                + size_of::<usize>()
                + size_of::<u32>() * 4
    );
    assert!(align_of::<MuxCaller>() == align_of::<usize>());
    assert!(offset_of!(MuxCaller, directory) == 0);
    assert!(offset_of!(MuxCaller, home) == 2 * size_of::<usize>());
    assert!(offset_of!(MuxCaller, environment) == 4 * size_of::<usize>());
    assert!(offset_of!(MuxCaller, environment_count) == 5 * size_of::<usize>());
    assert!(offset_of!(MuxCaller, client_id) == 6 * size_of::<usize>());
    assert!(offset_of!(MuxCaller, has_client) == 6 * size_of::<usize>() + 4);
    assert!(offset_of!(MuxCaller, has_directory) == 6 * size_of::<usize>() + 8);
    assert!(offset_of!(MuxCaller, has_home) == 6 * size_of::<usize>() + 12);
    assert_field_type::<MuxCaller, _, MuxBytes>(|s| &raw const s.directory);
    assert_field_type::<MuxCaller, _, MuxBytes>(|s| &raw const s.home);
    assert_field_type::<MuxCaller, _, *const MuxEnvPair>(|s| &raw const s.environment);
    assert_field_type::<MuxCaller, _, usize>(|s| &raw const s.environment_count);
    assert_field_type::<MuxCaller, _, u32>(|s| &raw const s.client_id);
    assert_field_type::<MuxCaller, _, u32>(|s| &raw const s.has_client);
    assert_field_type::<MuxCaller, _, u32>(|s| &raw const s.has_directory);
    assert_field_type::<MuxCaller, _, u32>(|s| &raw const s.has_home);
};

/// Client connection parameters for [`mux_submit_client_connect`].
///
/// Unused optional fields must be zero (`{NULL, 0}` for slices). When
/// `peer_kind` is `MUX_CLIENT_PEER_SERVER_OWNER` or `MUX_CLIENT_PEER_UNKNOWN`,
/// all `peer_*` credential fields must be zero.
///
/// [`mux_submit_client_connect`]: crate::mux_submit_client_connect
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxClientConnect {
    pub name: MuxBytes,
    pub tty: MuxBytes,
    /// Up to `1024` bytes when `has_peer_user == 1`; `{NULL, 0}` otherwise.
    pub peer_user: MuxBytes,
    /// `MUX_CLIENT_TERMINAL` (`1`) or `MUX_CLIENT_CONTROL` (`2`).
    pub kind: u32,
    /// `0` or `1`; when `0`, `session_id` must be `0`.
    pub has_session: u32,
    pub session_id: u32,
    /// Client width in cells.
    pub width: u32,
    /// Client height in cells.
    pub height: u32,
    /// Bitmask of `MUX_TERM_FEATURE_*` flags.
    pub features: u32,
    /// `MUX_CLIENT_PEER_*` constant.
    pub peer_kind: u32,
    pub peer_uid: u32,
    /// `0` or `1`; when `0`, `peer_gid` must be `0`.
    pub has_peer_gid: u32,
    pub peer_gid: u32,
    /// `0` or `1`; when `0`, `peer_user` must be `{NULL, 0}`.
    pub has_peer_user: u32,
    /// Padding; must be `0`.
    pub pad: u32,
}

const _: () = {
    assert!(size_of::<MuxClientConnect>() == 6 * size_of::<usize>() + 48);
    assert!(size_of::<MuxClientConnect>() == size_of::<MuxBytes>() * 3 + size_of::<u32>() * 12);
    assert!(align_of::<MuxClientConnect>() == align_of::<usize>());
    assert!(offset_of!(MuxClientConnect, name) == 0);
    assert!(offset_of!(MuxClientConnect, tty) == 2 * size_of::<usize>());
    assert!(offset_of!(MuxClientConnect, peer_user) == 4 * size_of::<usize>());
    assert!(offset_of!(MuxClientConnect, kind) == 6 * size_of::<usize>());
    assert!(offset_of!(MuxClientConnect, has_session) == 6 * size_of::<usize>() + 4);
    assert!(offset_of!(MuxClientConnect, session_id) == 6 * size_of::<usize>() + 8);
    assert!(offset_of!(MuxClientConnect, width) == 6 * size_of::<usize>() + 12);
    assert!(offset_of!(MuxClientConnect, height) == 6 * size_of::<usize>() + 16);
    assert!(offset_of!(MuxClientConnect, features) == 6 * size_of::<usize>() + 20);
    assert!(offset_of!(MuxClientConnect, peer_kind) == 6 * size_of::<usize>() + 24);
    assert!(offset_of!(MuxClientConnect, peer_uid) == 6 * size_of::<usize>() + 28);
    assert!(offset_of!(MuxClientConnect, has_peer_gid) == 6 * size_of::<usize>() + 32);
    assert!(offset_of!(MuxClientConnect, peer_gid) == 6 * size_of::<usize>() + 36);
    assert!(offset_of!(MuxClientConnect, has_peer_user) == 6 * size_of::<usize>() + 40);
    assert!(offset_of!(MuxClientConnect, pad) == 6 * size_of::<usize>() + 44);
    assert_field_type::<MuxClientConnect, _, MuxBytes>(|s| &raw const s.name);
    assert_field_type::<MuxClientConnect, _, MuxBytes>(|s| &raw const s.tty);
    assert_field_type::<MuxClientConnect, _, MuxBytes>(|s| &raw const s.peer_user);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.has_session);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.session_id);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.features);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.peer_kind);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.peer_uid);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.has_peer_gid);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.peer_gid);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.has_peer_user);
    assert_field_type::<MuxClientConnect, _, u32>(|s| &raw const s.pad);
};

/// One resolved account name entry for [`mux_complete_account_names_resolved`].
///
/// [`mux_complete_account_names_resolved`]:
///     crate::mux_complete_account_names_resolved
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxAccountNameAnswer {
    /// Up to `1024` bytes when `found == 1`; must be `{NULL, 0}` when `0`.
    pub name: MuxBytes,
    /// `0` if not found, `1` if resolved.
    pub found: u32,
    /// Padding; must be `0`.
    pub pad: u32,
}

const _: () = {
    assert!(size_of::<MuxAccountNameAnswer>() == 2 * size_of::<usize>() + 8);
    assert!(size_of::<MuxAccountNameAnswer>() == size_of::<MuxBytes>() + size_of::<u32>() * 2);
    assert!(align_of::<MuxAccountNameAnswer>() == align_of::<usize>());
    assert!(offset_of!(MuxAccountNameAnswer, name) == 0);
    assert!(offset_of!(MuxAccountNameAnswer, found) == 2 * size_of::<usize>());
    assert!(offset_of!(MuxAccountNameAnswer, pad) == 2 * size_of::<usize>() + 4);
    assert_field_type::<MuxAccountNameAnswer, _, MuxBytes>(|s| &raw const s.name);
    assert_field_type::<MuxAccountNameAnswer, _, u32>(|s| &raw const s.found);
    assert_field_type::<MuxAccountNameAnswer, _, u32>(|s| &raw const s.pad);
};

/// Terminal key-encoding modes reported for a pane or popup.
///
/// Mode fields take `MUX_CURSOR_KEYS_*`, `MUX_KEYPAD_*`,
/// `MUX_BRACKETED_PASTE_*`, `MUX_EXTENDED_KEYS_*` and
/// `MUX_EXTENDED_KEYS_FORMAT_*` constants from `multiplexer.h`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneKeyModes {
    pub cursor_keys: u32,
    pub keypad: u32,
    pub bracketed_paste: u32,
    pub extended_keys: u32,
    pub extended_keys_format: u32,
    /// Padding; must be `0`.
    pub pad: u32,
    /// Raw tmux key code for backspace (for example `0x7f` or from
    /// [`mux_parse_key`]).
    ///
    /// [`mux_parse_key`]: crate::mux_parse_key
    pub backspace: u64,
}

const _: () = {
    assert!(size_of::<MuxPaneKeyModes>() == 32);
    assert!(size_of::<MuxPaneKeyModes>() == size_of::<u32>() * 6 + size_of::<u64>());
    assert!(align_of::<MuxPaneKeyModes>() == align_of::<u64>());
    assert!(offset_of!(MuxPaneKeyModes, cursor_keys) == 0);
    assert!(offset_of!(MuxPaneKeyModes, keypad) == 4);
    assert!(offset_of!(MuxPaneKeyModes, bracketed_paste) == 8);
    assert!(offset_of!(MuxPaneKeyModes, extended_keys) == 12);
    assert!(offset_of!(MuxPaneKeyModes, extended_keys_format) == 16);
    assert!(offset_of!(MuxPaneKeyModes, pad) == 20);
    assert!(offset_of!(MuxPaneKeyModes, backspace) == 24);
    assert_field_type::<MuxPaneKeyModes, _, u32>(|s| &raw const s.cursor_keys);
    assert_field_type::<MuxPaneKeyModes, _, u32>(|s| &raw const s.keypad);
    assert_field_type::<MuxPaneKeyModes, _, u32>(|s| &raw const s.bracketed_paste);
    assert_field_type::<MuxPaneKeyModes, _, u32>(|s| &raw const s.extended_keys);
    assert_field_type::<MuxPaneKeyModes, _, u32>(|s| &raw const s.extended_keys_format);
    assert_field_type::<MuxPaneKeyModes, _, u32>(|s| &raw const s.pad);
    assert_field_type::<MuxPaneKeyModes, _, u64>(|s| &raw const s.backspace);
};

/// Cursor state fact for `MUX_PANE_FACT_CURSOR`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneCursor {
    /// 0-based cursor column in cells.
    pub x: u32,
    /// 0-based cursor row in cells.
    pub y: u32,
    /// `0` or `1`.
    pub visible: u32,
    /// Saved 0-based column, or `u32::MAX` (`UINT32_MAX`) when unset.
    pub saved_x: u32,
    /// Saved 0-based row, or `u32::MAX` (`UINT32_MAX`) when unset.
    pub saved_y: u32,
    /// `0` or `1`.
    pub blinking: u32,
    /// `0` or `1`.
    pub blinking_set: u32,
    /// `0` or `1`.
    pub very_visible: u32,
    /// `MUX_CURSOR_SHAPE_*` constant.
    pub shape: u32,
    /// `0` or `1`; when `0`, `colour` must be `0`.
    pub has_colour: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `has_colour == 1`; `0` otherwise.
    pub colour: i32,
    /// Padding; must be `0`.
    pub pad: u32,
}

const _: () = {
    assert!(size_of::<MuxPaneCursor>() == 48);
    assert!(size_of::<MuxPaneCursor>() == size_of::<u32>() * 11 + size_of::<i32>());
    assert!(align_of::<MuxPaneCursor>() == 4);
    assert!(offset_of!(MuxPaneCursor, x) == 0);
    assert!(offset_of!(MuxPaneCursor, y) == 4);
    assert!(offset_of!(MuxPaneCursor, visible) == 8);
    assert!(offset_of!(MuxPaneCursor, saved_x) == 12);
    assert!(offset_of!(MuxPaneCursor, saved_y) == 16);
    assert!(offset_of!(MuxPaneCursor, blinking) == 20);
    assert!(offset_of!(MuxPaneCursor, blinking_set) == 24);
    assert!(offset_of!(MuxPaneCursor, very_visible) == 28);
    assert!(offset_of!(MuxPaneCursor, shape) == 32);
    assert!(offset_of!(MuxPaneCursor, has_colour) == 36);
    assert!(offset_of!(MuxPaneCursor, colour) == 40);
    assert!(offset_of!(MuxPaneCursor, pad) == 44);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.x);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.y);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.visible);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.saved_x);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.saved_y);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.blinking);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.blinking_set);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.very_visible);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.shape);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.has_colour);
    assert_field_type::<MuxPaneCursor, _, i32>(|s| &raw const s.colour);
    assert_field_type::<MuxPaneCursor, _, u32>(|s| &raw const s.pad);
};

/// History and copy-mode scroll state for `MUX_PANE_FACT_HISTORY`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneHistory {
    /// Number of lines in scrollback history.
    pub size: u32,
    /// Lines scrolled back in copy mode.
    pub copy_offset: u32,
    /// History line count frozen for copy mode.
    pub copy_size: u32,
    /// `0` or `1`.
    pub in_copy: u32,
    /// Memory used by scrollback history in bytes.
    pub bytes: u64,
    pub added: u32,
    pub collected: u32,
    pub generation: u32,
    /// Padding; must be `0`.
    pub pad: u32,
}

const _: () = {
    assert!(size_of::<MuxPaneHistory>() == 40);
    assert!(align_of::<MuxPaneHistory>() == align_of::<u64>());
    assert!(offset_of!(MuxPaneHistory, size) == 0);
    assert!(offset_of!(MuxPaneHistory, copy_offset) == 4);
    assert!(offset_of!(MuxPaneHistory, copy_size) == 8);
    assert!(offset_of!(MuxPaneHistory, in_copy) == 12);
    assert!(offset_of!(MuxPaneHistory, bytes) == 16);
    assert!(offset_of!(MuxPaneHistory, added) == 24);
    assert!(offset_of!(MuxPaneHistory, collected) == 28);
    assert!(offset_of!(MuxPaneHistory, generation) == 32);
    assert!(offset_of!(MuxPaneHistory, pad) == 36);
    assert_field_type::<MuxPaneHistory, _, u32>(|s| &raw const s.size);
    assert_field_type::<MuxPaneHistory, _, u32>(|s| &raw const s.copy_offset);
    assert_field_type::<MuxPaneHistory, _, u32>(|s| &raw const s.copy_size);
    assert_field_type::<MuxPaneHistory, _, u32>(|s| &raw const s.in_copy);
    assert_field_type::<MuxPaneHistory, _, u64>(|s| &raw const s.bytes);
    assert_field_type::<MuxPaneHistory, _, u32>(|s| &raw const s.added);
    assert_field_type::<MuxPaneHistory, _, u32>(|s| &raw const s.collected);
    assert_field_type::<MuxPaneHistory, _, u32>(|s| &raw const s.generation);
    assert_field_type::<MuxPaneHistory, _, u32>(|s| &raw const s.pad);
};

/// Terminal progress bar state for `MUX_PANE_FACT_PROGRESS_BAR`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneProgressBar {
    /// `MUX_PROGRESS_BAR_*` state constant.
    pub state: u32,
    pub progress: u32,
}

const _: () = {
    assert!(size_of::<MuxPaneProgressBar>() == 8);
    assert!(size_of::<MuxPaneProgressBar>() == size_of::<u32>() * 2);
    assert!(align_of::<MuxPaneProgressBar>() == 4);
    assert!(offset_of!(MuxPaneProgressBar, state) == 0);
    assert!(offset_of!(MuxPaneProgressBar, progress) == 4);
    assert_field_type::<MuxPaneProgressBar, _, u32>(|s| &raw const s.state);
    assert_field_type::<MuxPaneProgressBar, _, u32>(|s| &raw const s.progress);
};

/// Pane foreground and background colours for `MUX_PANE_FACT_COLOURS`.
///
/// Both fields hold raw tmux colour values (`MUX_COLOUR_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneColours {
    pub fg: i32,
    pub bg: i32,
}

const _: () = {
    assert!(size_of::<MuxPaneColours>() == 8);
    assert!(size_of::<MuxPaneColours>() == size_of::<i32>() * 2);
    assert!(align_of::<MuxPaneColours>() == 4);
    assert!(offset_of!(MuxPaneColours, fg) == 0);
    assert!(offset_of!(MuxPaneColours, bg) == 4);
    assert_field_type::<MuxPaneColours, _, i32>(|s| &raw const s.fg);
    assert_field_type::<MuxPaneColours, _, i32>(|s| &raw const s.bg);
};

/// Scroll region bounds for `MUX_PANE_FACT_SCROLL_REGION`.
///
/// Both fields are 0-based row indices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneScrollRegion {
    pub upper: u32,
    pub lower: u32,
}

const _: () = {
    assert!(size_of::<MuxPaneScrollRegion>() == 8);
    assert!(size_of::<MuxPaneScrollRegion>() == size_of::<u32>() * 2);
    assert!(align_of::<MuxPaneScrollRegion>() == 4);
    assert!(offset_of!(MuxPaneScrollRegion, upper) == 0);
    assert!(offset_of!(MuxPaneScrollRegion, lower) == 4);
    assert_field_type::<MuxPaneScrollRegion, _, u32>(|s| &raw const s.upper);
    assert_field_type::<MuxPaneScrollRegion, _, u32>(|s| &raw const s.lower);
};

/// Pane output counters for `MUX_PANE_FACT_OUTPUT`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneOutput {
    pub generation: u64,
    /// `0` or `1`.
    pub unseen_changes: u32,
    /// Padding; must be `0`.
    pub pad: u32,
}

const _: () = {
    assert!(size_of::<MuxPaneOutput>() == 16);
    assert!(size_of::<MuxPaneOutput>() == size_of::<u64>() + size_of::<u32>() * 2);
    assert!(align_of::<MuxPaneOutput>() == align_of::<u64>());
    assert!(offset_of!(MuxPaneOutput, generation) == 0);
    assert!(offset_of!(MuxPaneOutput, unseen_changes) == 8);
    assert!(offset_of!(MuxPaneOutput, pad) == 12);
    assert_field_type::<MuxPaneOutput, _, u64>(|s| &raw const s.generation);
    assert_field_type::<MuxPaneOutput, _, u32>(|s| &raw const s.unseen_changes);
    assert_field_type::<MuxPaneOutput, _, u32>(|s| &raw const s.pad);
};

/// Tagged pane terminal fact for [`mux_submit_pane_fact`].
///
/// `kind` (`MUX_PANE_FACT_*`) selects which payload field is active; every
/// unused field (including `bytes == {NULL, 0}`, `tabs == NULL` and
/// `tabs_count == 0`) must be zero.
///
/// [`mux_submit_pane_fact`]: crate::mux_submit_pane_fact
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxPaneFact {
    /// `MUX_PANE_FACT_*` tag selecting the active payload field.
    pub kind: u32,
    /// PID, presence flag (`0`/`1`), `MUX_ALT_SCREEN_*`, `MUX_MOUSE_MODE_*` or
    /// `MUX_TERM_MODE_*` bitmask depending on `kind`.
    pub value: u32,
    /// Borrowed string or character bytes for byte-valued fact kinds.
    pub bytes: MuxBytes,
    /// Borrowed array of 0-based tab-stop columns for `MUX_PANE_FACT_TABS`;
    /// may be null when `tabs_count == 0`.
    pub tabs: *const u32,
    /// Number of entries in `tabs` (at most `10000`).
    pub tabs_count: usize,
    pub key_modes: MuxPaneKeyModes,
    pub cursor: MuxPaneCursor,
    pub history: MuxPaneHistory,
    pub progress_bar: MuxPaneProgressBar,
    pub colours: MuxPaneColours,
    pub scroll_region: MuxPaneScrollRegion,
    pub output: MuxPaneOutput,
}

const _: () = {
    assert!(size_of::<MuxPaneFact>() == 168 + 4 * size_of::<usize>());
    assert!(
        size_of::<MuxPaneFact>()
            == size_of::<u32>() * 2
                + size_of::<MuxBytes>()
                + size_of::<*const u32>()
                + size_of::<usize>()
                + size_of::<MuxPaneKeyModes>()
                + size_of::<MuxPaneCursor>()
                + size_of::<MuxPaneHistory>()
                + size_of::<MuxPaneProgressBar>()
                + size_of::<MuxPaneColours>()
                + size_of::<MuxPaneScrollRegion>()
                + size_of::<MuxPaneOutput>()
    );
    assert!(align_of::<MuxPaneFact>() == align_of::<u64>());
    assert!(offset_of!(MuxPaneFact, kind) == 0);
    assert!(offset_of!(MuxPaneFact, value) == 4);
    assert!(offset_of!(MuxPaneFact, bytes) == 8);
    assert!(offset_of!(MuxPaneFact, tabs) == 8 + 2 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFact, tabs_count) == 8 + 3 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFact, key_modes) == 8 + 4 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFact, cursor) == 40 + 4 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFact, history) == 88 + 4 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFact, progress_bar) == 128 + 4 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFact, colours) == 136 + 4 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFact, scroll_region) == 144 + 4 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFact, output) == 152 + 4 * size_of::<usize>());
    assert_field_type::<MuxPaneFact, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxPaneFact, _, u32>(|s| &raw const s.value);
    assert_field_type::<MuxPaneFact, _, MuxBytes>(|s| &raw const s.bytes);
    assert_field_type::<MuxPaneFact, _, *const u32>(|s| &raw const s.tabs);
    assert_field_type::<MuxPaneFact, _, usize>(|s| &raw const s.tabs_count);
    assert_field_type::<MuxPaneFact, _, MuxPaneKeyModes>(|s| &raw const s.key_modes);
    assert_field_type::<MuxPaneFact, _, MuxPaneCursor>(|s| &raw const s.cursor);
    assert_field_type::<MuxPaneFact, _, MuxPaneHistory>(|s| &raw const s.history);
    assert_field_type::<MuxPaneFact, _, MuxPaneProgressBar>(|s| &raw const s.progress_bar);
    assert_field_type::<MuxPaneFact, _, MuxPaneColours>(|s| &raw const s.colours);
    assert_field_type::<MuxPaneFact, _, MuxPaneScrollRegion>(|s| &raw const s.scroll_region);
    assert_field_type::<MuxPaneFact, _, MuxPaneOutput>(|s| &raw const s.output);
};

/// Tagged popup terminal fact for [`mux_submit_popup_fact`].
///
/// `kind` is `MUX_POPUP_FACT_KEY_MODES` (`mouse_modes` must be `0`) or
/// `MUX_POPUP_FACT_MOUSE_MODES` (`key_modes` must be all zeros).
///
/// [`mux_submit_popup_fact`]: crate::mux_submit_popup_fact
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPopupFact {
    /// `MUX_POPUP_FACT_*` tag.
    pub kind: u32,
    /// Bitmask of `MUX_MOUSE_MODE_*` flags when `kind` is mouse modes.
    pub mouse_modes: u32,
    pub key_modes: MuxPaneKeyModes,
}

const _: () = {
    assert!(size_of::<MuxPopupFact>() == 40);
    assert!(size_of::<MuxPopupFact>() == size_of::<u32>() * 2 + size_of::<MuxPaneKeyModes>());
    assert!(align_of::<MuxPopupFact>() == align_of::<u64>());
    assert!(offset_of!(MuxPopupFact, kind) == 0);
    assert!(offset_of!(MuxPopupFact, mouse_modes) == 4);
    assert!(offset_of!(MuxPopupFact, key_modes) == 8);
    assert_field_type::<MuxPopupFact, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxPopupFact, _, u32>(|s| &raw const s.mouse_modes);
    assert_field_type::<MuxPopupFact, _, MuxPaneKeyModes>(|s| &raw const s.key_modes);
};

/// Parameters for `MUX_REQUEST_CAPTURE_PANE`.
///
/// `source_kind` (`MUX_CAPTURE_SOURCE_*`) controls which fields are populated:
/// all other fields are `0` for `GRID`; only `escape` is set for `PENDING`;
/// all fields hold `MUX_CAPTURE_*` values for `HISTORY`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxCapturePaneRequest {
    pub source_kind: u32,
    pub screen: u32,
    pub content: u32,
    pub start_kind: u32,
    /// Signed line offset; meaningful only when `start_kind` is
    /// `MUX_CAPTURE_BOUND_LINE`.
    pub start_line: i32,
    pub end_kind: u32,
    /// Signed line offset; meaningful only when `end_kind` is
    /// `MUX_CAPTURE_BOUND_LINE`.
    pub end_line: i32,
    pub sequences: u32,
    pub escape: u32,
    pub line_numbers: u32,
    pub line_flags: u32,
    pub line_time: u32,
    pub wrapped_lines: u32,
    pub empty_cells: u32,
    pub trailing_spaces: u32,
}

const _: () = {
    assert!(size_of::<MuxCapturePaneRequest>() == 60);
    assert!(size_of::<MuxCapturePaneRequest>() == size_of::<u32>() * 13 + size_of::<i32>() * 2);
    assert!(align_of::<MuxCapturePaneRequest>() == 4);
    assert!(offset_of!(MuxCapturePaneRequest, source_kind) == 0);
    assert!(offset_of!(MuxCapturePaneRequest, screen) == 4);
    assert!(offset_of!(MuxCapturePaneRequest, content) == 8);
    assert!(offset_of!(MuxCapturePaneRequest, start_kind) == 12);
    assert!(offset_of!(MuxCapturePaneRequest, start_line) == 16);
    assert!(offset_of!(MuxCapturePaneRequest, end_kind) == 20);
    assert!(offset_of!(MuxCapturePaneRequest, end_line) == 24);
    assert!(offset_of!(MuxCapturePaneRequest, sequences) == 28);
    assert!(offset_of!(MuxCapturePaneRequest, escape) == 32);
    assert!(offset_of!(MuxCapturePaneRequest, line_numbers) == 36);
    assert!(offset_of!(MuxCapturePaneRequest, line_flags) == 40);
    assert!(offset_of!(MuxCapturePaneRequest, line_time) == 44);
    assert!(offset_of!(MuxCapturePaneRequest, wrapped_lines) == 48);
    assert!(offset_of!(MuxCapturePaneRequest, empty_cells) == 52);
    assert!(offset_of!(MuxCapturePaneRequest, trailing_spaces) == 56);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.source_kind);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.screen);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.content);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.start_kind);
    assert_field_type::<MuxCapturePaneRequest, _, i32>(|s| &raw const s.start_line);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.end_kind);
    assert_field_type::<MuxCapturePaneRequest, _, i32>(|s| &raw const s.end_line);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.sequences);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.escape);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.line_numbers);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.line_flags);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.line_time);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.wrapped_lines);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.empty_cells);
    assert_field_type::<MuxCapturePaneRequest, _, u32>(|s| &raw const s.trailing_spaces);
};

/// On-demand pane fact query embedded in [`MuxPaneFactAnswer`].
///
/// `kind` (`MUX_FACT_QUERY_*`) defines how `param0`..`param2` and `pattern`
/// are used; unused parameters must be `0` and unused `pattern` must be
/// `{NULL, 0}`.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxPaneFactQuery {
    /// `MUX_FACT_QUERY_*` constant.
    pub kind: u32,
    pub pane_id: u32,
    /// Screen (`MUX_MOUSE_FACT_SCREEN_*`) for mouse queries, match mode
    /// (`MUX_SEARCH_MATCH_*`) for search, or `0`.
    pub param0: u32,
    /// 0-based cell column for word/hyperlink queries, case mode
    /// (`MUX_SEARCH_CASE_*`) for search, or `0`.
    pub param1: u32,
    /// 0-based cell row for mouse queries, or `0`.
    pub param2: u32,
    /// Padding; must be `0`.
    pub pad: u32,
    /// Search pattern bytes for `MUX_FACT_QUERY_PANE_SEARCH`; `{NULL, 0}`
    /// otherwise.
    pub pattern: MuxBytes,
}

const _: () = {
    assert!(size_of::<MuxPaneFactQuery>() == 24 + 2 * size_of::<usize>());
    assert!(size_of::<MuxPaneFactQuery>() == size_of::<u32>() * 6 + size_of::<MuxBytes>());
    assert!(align_of::<MuxPaneFactQuery>() == align_of::<usize>());
    assert!(offset_of!(MuxPaneFactQuery, kind) == 0);
    assert!(offset_of!(MuxPaneFactQuery, pane_id) == 4);
    assert!(offset_of!(MuxPaneFactQuery, param0) == 8);
    assert!(offset_of!(MuxPaneFactQuery, param1) == 12);
    assert!(offset_of!(MuxPaneFactQuery, param2) == 16);
    assert!(offset_of!(MuxPaneFactQuery, pad) == 20);
    assert!(offset_of!(MuxPaneFactQuery, pattern) == 24);
    assert_field_type::<MuxPaneFactQuery, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxPaneFactQuery, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxPaneFactQuery, _, u32>(|s| &raw const s.param0);
    assert_field_type::<MuxPaneFactQuery, _, u32>(|s| &raw const s.param1);
    assert_field_type::<MuxPaneFactQuery, _, u32>(|s| &raw const s.param2);
    assert_field_type::<MuxPaneFactQuery, _, u32>(|s| &raw const s.pad);
    assert_field_type::<MuxPaneFactQuery, _, MuxBytes>(|s| &raw const s.pattern);
};

/// Answer to one on-demand pane fact query.
///
/// Passed to [`mux_complete_pane_facts`], [`mux_expand_format`],
/// [`mux_build_client_view_with_facts`] and
/// [`mux_build_pane_tree_view_with_facts`]. Unused fields for `value_kind`
/// must be zero (`{NULL, 0}` for `bytes`).
///
/// [`mux_complete_pane_facts`]: crate::mux_complete_pane_facts
/// [`mux_expand_format`]: crate::mux_expand_format
/// [`mux_build_client_view_with_facts`]:
///     crate::mux_build_client_view_with_facts
/// [`mux_build_pane_tree_view_with_facts`]:
///     crate::mux_build_pane_tree_view_with_facts
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxPaneFactAnswer {
    pub query: MuxPaneFactQuery,
    /// `MUX_FACT_ANSWER_*` tag (`MISSING`, `BYTES` or `SEARCH`).
    pub value_kind: u32,
    /// `0` or `1` for `MUX_FACT_ANSWER_SEARCH`; must be `0` otherwise.
    pub has_matched_row: u32,
    /// 0-based visible row when `has_matched_row == 1`; `0` otherwise.
    pub matched_row: u32,
    /// Padding; must be `0`.
    pub pad: u32,
    /// Fact bytes for `MUX_FACT_ANSWER_BYTES`; `{NULL, 0}` otherwise.
    pub bytes: MuxBytes,
}

const _: () = {
    assert!(size_of::<MuxPaneFactAnswer>() == 40 + 4 * size_of::<usize>());
    assert!(
        size_of::<MuxPaneFactAnswer>()
            == size_of::<MuxPaneFactQuery>() + size_of::<u32>() * 4 + size_of::<MuxBytes>()
    );
    assert!(align_of::<MuxPaneFactAnswer>() == align_of::<usize>());
    assert!(offset_of!(MuxPaneFactAnswer, query) == 0);
    assert!(offset_of!(MuxPaneFactAnswer, value_kind) == 24 + 2 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFactAnswer, has_matched_row) == 28 + 2 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFactAnswer, matched_row) == 32 + 2 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFactAnswer, pad) == 36 + 2 * size_of::<usize>());
    assert!(offset_of!(MuxPaneFactAnswer, bytes) == 40 + 2 * size_of::<usize>());
    assert_field_type::<MuxPaneFactAnswer, _, MuxPaneFactQuery>(|s| &raw const s.query);
    assert_field_type::<MuxPaneFactAnswer, _, u32>(|s| &raw const s.value_kind);
    assert_field_type::<MuxPaneFactAnswer, _, u32>(|s| &raw const s.has_matched_row);
    assert_field_type::<MuxPaneFactAnswer, _, u32>(|s| &raw const s.matched_row);
    assert_field_type::<MuxPaneFactAnswer, _, u32>(|s| &raw const s.pad);
    assert_field_type::<MuxPaneFactAnswer, _, MuxBytes>(|s| &raw const s.bytes);
};

/// Result of a host copy-mode action for [`mux_complete_copy_mode`].
///
/// [`mux_complete_copy_mode`]: crate::mux_complete_copy_mode
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxCopyDone {
    /// Copied bytes when `has_copied == 1`; must be `{NULL, 0}` when `0`.
    pub copied: MuxBytes,
    /// Pipe command bytes when `has_pipe_command == 1`; `{NULL, 0}` when `0`.
    pub pipe_command: MuxBytes,
    /// `1` if copy mode exited, `0` otherwise.
    pub exited: u32,
    /// `0` or `1`.
    pub has_copied: u32,
    /// `0` or `1`.
    pub has_pipe_command: u32,
    /// Padding; must be `0`.
    pub pad: u32,
}

const _: () = {
    assert!(size_of::<MuxCopyDone>() == 4 * size_of::<usize>() + 16);
    assert!(size_of::<MuxCopyDone>() == size_of::<MuxBytes>() * 2 + size_of::<u32>() * 4);
    assert!(align_of::<MuxCopyDone>() == align_of::<usize>());
    assert!(offset_of!(MuxCopyDone, copied) == 0);
    assert!(offset_of!(MuxCopyDone, pipe_command) == 2 * size_of::<usize>());
    assert!(offset_of!(MuxCopyDone, exited) == 4 * size_of::<usize>());
    assert!(offset_of!(MuxCopyDone, has_copied) == 4 * size_of::<usize>() + 4);
    assert!(offset_of!(MuxCopyDone, has_pipe_command) == 4 * size_of::<usize>() + 8);
    assert!(offset_of!(MuxCopyDone, pad) == 4 * size_of::<usize>() + 12);
    assert_field_type::<MuxCopyDone, _, MuxBytes>(|s| &raw const s.copied);
    assert_field_type::<MuxCopyDone, _, MuxBytes>(|s| &raw const s.pipe_command);
    assert_field_type::<MuxCopyDone, _, u32>(|s| &raw const s.exited);
    assert_field_type::<MuxCopyDone, _, u32>(|s| &raw const s.has_copied);
    assert_field_type::<MuxCopyDone, _, u32>(|s| &raw const s.has_pipe_command);
    assert_field_type::<MuxCopyDone, _, u32>(|s| &raw const s.pad);
};

/// Host request metadata popped by [`mux_next_request`].
///
/// `kind` (`MUX_REQUEST_*`) determines which fields and variable-sized payload
/// bytes in the caller's `data` buffer are populated; unused fields are `0`.
///
/// [`mux_next_request`]: crate::mux_next_request
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxRequest {
    /// Unique request ID to echo back in the matching `mux_complete_*` call.
    pub id: u64,
    /// Earlier request ID targeted by cancellation or streaming requests.
    pub target_request_id: u64,
    /// `MUX_REQUEST_*` constant.
    pub kind: u32,
    /// `1` if the host must answer with a `mux_complete_*` call, `0` if
    /// fire-and-forget.
    pub needs_completion: u32,
    /// Request-specific `MUX_*` flags bitmask.
    pub flags: u32,
    pub pane_id: u32,
    pub source_pane_id: u32,
    pub client_id: u32,
    /// Width in cells when applicable.
    pub width: u32,
    /// Height in cells when applicable.
    pub height: u32,
    /// Request-specific mode constant (`0` when unused).
    pub mode: u32,
    /// Delay in milliseconds when applicable.
    pub delay_ms: u32,
    pub argument_count: u32,
    pub env_count: u32,
    /// `MUX_JOB_OUTPUT_*` constant for job requests (`0` otherwise).
    pub job_output_mode: u32,
    pub copy_mode: MuxCopyModeRequest,
    pub capture: MuxCapturePaneRequest,
}

const _: () = {
    assert!(size_of::<MuxRequest>() == 208);
    assert!(
        size_of::<MuxRequest>()
            == size_of::<u64>() * 2
                + size_of::<u32>() * 13
                + size_of::<MuxCopyModeRequest>()
                + size_of::<MuxCapturePaneRequest>()
    );
    assert!(align_of::<MuxRequest>() == align_of::<u64>());
    assert!(offset_of!(MuxRequest, id) == 0);
    assert!(offset_of!(MuxRequest, target_request_id) == 8);
    assert!(offset_of!(MuxRequest, kind) == 16);
    assert!(offset_of!(MuxRequest, needs_completion) == 20);
    assert!(offset_of!(MuxRequest, flags) == 24);
    assert!(offset_of!(MuxRequest, pane_id) == 28);
    assert!(offset_of!(MuxRequest, source_pane_id) == 32);
    assert!(offset_of!(MuxRequest, client_id) == 36);
    assert!(offset_of!(MuxRequest, width) == 40);
    assert!(offset_of!(MuxRequest, height) == 44);
    assert!(offset_of!(MuxRequest, mode) == 48);
    assert!(offset_of!(MuxRequest, delay_ms) == 52);
    assert!(offset_of!(MuxRequest, argument_count) == 56);
    assert!(offset_of!(MuxRequest, env_count) == 60);
    assert!(offset_of!(MuxRequest, job_output_mode) == 64);
    assert!(offset_of!(MuxRequest, copy_mode) == 68);
    assert!(offset_of!(MuxRequest, capture) == 148);
    assert_field_type::<MuxRequest, _, u64>(|s| &raw const s.id);
    assert_field_type::<MuxRequest, _, u64>(|s| &raw const s.target_request_id);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.needs_completion);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.source_pane_id);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.client_id);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.mode);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.delay_ms);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.argument_count);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.env_count);
    assert_field_type::<MuxRequest, _, u32>(|s| &raw const s.job_output_mode);
    assert_field_type::<MuxRequest, _, MuxCopyModeRequest>(|s| &raw const s.copy_mode);
    assert_field_type::<MuxRequest, _, MuxCapturePaneRequest>(|s| &raw const s.capture);
};

/// Command reply metadata popped by [`mux_next_reply`].
///
/// [`mux_next_reply`]: crate::mux_next_reply
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxReply {
    /// Submitted command ID when `has_command_id == 1`; `0` otherwise.
    pub command_id: u32,
    /// `0` or `1`.
    pub has_command_id: u32,
    /// `MUX_REPLY_*` constant.
    pub kind: u32,
    /// Number of length-prefixed lines for `MUX_REPLY_OK` and
    /// `MUX_REPLY_EXIT_STATUS`; `0` otherwise.
    pub line_count: u32,
    /// Connected client ID for `MUX_REPLY_CLIENT_CONNECTED`; `0` otherwise.
    pub client_id: u32,
    /// Exit status for `MUX_REPLY_EXIT_STATUS`; `0` otherwise.
    pub exit_status: u32,
}

const _: () = {
    assert!(size_of::<MuxReply>() == 24);
    assert!(size_of::<MuxReply>() == size_of::<u32>() * 6);
    assert!(align_of::<MuxReply>() == 4);
    assert!(offset_of!(MuxReply, command_id) == 0);
    assert!(offset_of!(MuxReply, has_command_id) == 4);
    assert!(offset_of!(MuxReply, kind) == 8);
    assert!(offset_of!(MuxReply, line_count) == 12);
    assert!(offset_of!(MuxReply, client_id) == 16);
    assert!(offset_of!(MuxReply, exit_status) == 20);
    assert_field_type::<MuxReply, _, u32>(|s| &raw const s.command_id);
    assert_field_type::<MuxReply, _, u32>(|s| &raw const s.has_command_id);
    assert_field_type::<MuxReply, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxReply, _, u32>(|s| &raw const s.line_count);
    assert_field_type::<MuxReply, _, u32>(|s| &raw const s.client_id);
    assert_field_type::<MuxReply, _, u32>(|s| &raw const s.exit_status);
};

/// Batch summary of recorded tmux quirk fixes written by [`mux_take_fixes`].
///
/// [`mux_take_fixes`]: crate::mux_take_fixes
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxFixes {
    /// Number of length-prefixed fix ID records written to `data`.
    pub count: u32,
    /// Fixes dropped past `MUX_PENDING_FIXES_MAX` since the previous take.
    pub dropped: u32,
}

const _: () = {
    assert!(size_of::<MuxFixes>() == 8);
    assert!(size_of::<MuxFixes>() == size_of::<u32>() * 2);
    assert!(align_of::<MuxFixes>() == 4);
    assert!(offset_of!(MuxFixes, count) == 0);
    assert!(offset_of!(MuxFixes, dropped) == 4);
    assert_field_type::<MuxFixes, _, u32>(|s| &raw const s.count);
    assert_field_type::<MuxFixes, _, u32>(|s| &raw const s.dropped);
};

/// Cumulative output drop counters read by [`mux_read_output_counters`].
///
/// [`mux_read_output_counters`]: crate::mux_read_output_counters
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxOutputCounters {
    pub dropped_requests: u64,
    pub dropped_replies: u64,
    pub dropped_differences: u64,
}

const _: () = {
    assert!(size_of::<MuxOutputCounters>() == 24);
    assert!(size_of::<MuxOutputCounters>() == size_of::<u64>() * 3);
    assert!(align_of::<MuxOutputCounters>() == 8);
    assert!(offset_of!(MuxOutputCounters, dropped_requests) == 0);
    assert!(offset_of!(MuxOutputCounters, dropped_replies) == 8);
    assert!(offset_of!(MuxOutputCounters, dropped_differences) == 16);
    assert_field_type::<MuxOutputCounters, _, u64>(|s| &raw const s.dropped_requests);
    assert_field_type::<MuxOutputCounters, _, u64>(|s| &raw const s.dropped_replies);
    assert_field_type::<MuxOutputCounters, _, u64>(|s| &raw const s.dropped_differences);
};

/// Request-queue headroom read by [`mux_read_request_headroom`].
///
/// Submitting an input, completion, startup finish or client view requires
/// `free_room >= needed_room`; otherwise the call fails with `-5`
/// (`MUX_TOO_LARGE`) until you drain requests with [`mux_next_request`].
///
/// [`mux_read_request_headroom`]: crate::mux_read_request_headroom
/// [`mux_next_request`]: crate::mux_next_request
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxRequestHeadroom {
    /// Slots below `limit` (`0` once `pending >= limit`).
    pub free_room: u32,
    /// Burst reservation required before accepting a call.
    pub needed_room: u32,
    /// Admission threshold tested before a call.
    pub limit: u32,
    /// Requests currently queued.
    pub pending: u32,
}

const _: () = {
    assert!(size_of::<MuxRequestHeadroom>() == 16);
    assert!(size_of::<MuxRequestHeadroom>() == size_of::<u32>() * 4);
    assert!(align_of::<MuxRequestHeadroom>() == 4);
    assert!(offset_of!(MuxRequestHeadroom, free_room) == 0);
    assert!(offset_of!(MuxRequestHeadroom, needed_room) == 4);
    assert!(offset_of!(MuxRequestHeadroom, limit) == 8);
    assert!(offset_of!(MuxRequestHeadroom, pending) == 12);
    assert_field_type::<MuxRequestHeadroom, _, u32>(|s| &raw const s.free_room);
    assert_field_type::<MuxRequestHeadroom, _, u32>(|s| &raw const s.needed_room);
    assert_field_type::<MuxRequestHeadroom, _, u32>(|s| &raw const s.limit);
    assert_field_type::<MuxRequestHeadroom, _, u32>(|s| &raw const s.pending);
};

/// Window link entry within a session, read by [`mux_read_session_links`].
///
/// [`mux_read_session_links`]: crate::mux_read_session_links
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxSessionLink {
    pub index: u32,
    pub window_id: u32,
    /// Bitmask of `MUX_LINK_FLAG_*` alert and state flags.
    pub flags: u32,
}

const _: () = {
    assert!(size_of::<MuxSessionLink>() == 12);
    assert!(size_of::<MuxSessionLink>() == size_of::<u32>() * 3);
    assert!(align_of::<MuxSessionLink>() == 4);
    assert!(offset_of!(MuxSessionLink, index) == 0);
    assert!(offset_of!(MuxSessionLink, window_id) == 4);
    assert!(offset_of!(MuxSessionLink, flags) == 8);
    assert_field_type::<MuxSessionLink, _, u32>(|s| &raw const s.index);
    assert_field_type::<MuxSessionLink, _, u32>(|s| &raw const s.window_id);
    assert_field_type::<MuxSessionLink, _, u32>(|s| &raw const s.flags);
};

/// Window summary read by [`mux_read_window_info`].
///
/// Dimensions are in cells.
///
/// [`mux_read_window_info`]: crate::mux_read_window_info
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxWindowInfo {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub active_pane_id: u32,
    pub pane_count: u32,
}

const _: () = {
    assert!(size_of::<MuxWindowInfo>() == 20);
    assert!(size_of::<MuxWindowInfo>() == size_of::<u32>() * 5);
    assert!(align_of::<MuxWindowInfo>() == 4);
    assert!(offset_of!(MuxWindowInfo, id) == 0);
    assert!(offset_of!(MuxWindowInfo, width) == 4);
    assert!(offset_of!(MuxWindowInfo, height) == 8);
    assert!(offset_of!(MuxWindowInfo, active_pane_id) == 12);
    assert!(offset_of!(MuxWindowInfo, pane_count) == 16);
    assert_field_type::<MuxWindowInfo, _, u32>(|s| &raw const s.id);
    assert_field_type::<MuxWindowInfo, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxWindowInfo, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxWindowInfo, _, u32>(|s| &raw const s.active_pane_id);
    assert_field_type::<MuxWindowInfo, _, u32>(|s| &raw const s.pane_count);
};

/// Pane geometry and flags read by [`mux_read_panes`] and
/// [`mux_read_window_panes`].
///
/// Coordinates and sizes are in cells with a 0-based origin; `x`, `y`,
/// `full_x` and `full_y` may be negative for floating panes.
///
/// [`mux_read_panes`]: crate::mux_read_panes
/// [`mux_read_window_panes`]: crate::mux_read_window_panes
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneRect {
    pub id: u32,
    pub window_id: u32,
    pub index: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Host process ID (`0` when unset).
    pub pid: u32,
    /// Bitmask of `MUX_PANE_FLAG_*` flags.
    pub flags: u32,
    /// Unzoomed horizontal cell coordinate.
    pub full_x: i32,
    /// Unzoomed vertical cell coordinate.
    pub full_y: i32,
    /// Unzoomed width in cells.
    pub full_width: u32,
    /// Unzoomed height in cells.
    pub full_height: u32,
    /// Per-window activation recency counter (higher is more recent; `0` if
    /// never activated).
    pub active_point: u32,
}

const _: () = {
    assert!(size_of::<MuxPaneRect>() == 56);
    assert!(size_of::<MuxPaneRect>() == size_of::<u32>() * 10 + size_of::<i32>() * 4);
    assert!(align_of::<MuxPaneRect>() == 4);
    assert!(offset_of!(MuxPaneRect, id) == 0);
    assert!(offset_of!(MuxPaneRect, window_id) == 4);
    assert!(offset_of!(MuxPaneRect, index) == 8);
    assert!(offset_of!(MuxPaneRect, x) == 12);
    assert!(offset_of!(MuxPaneRect, y) == 16);
    assert!(offset_of!(MuxPaneRect, width) == 20);
    assert!(offset_of!(MuxPaneRect, height) == 24);
    assert!(offset_of!(MuxPaneRect, pid) == 28);
    assert!(offset_of!(MuxPaneRect, flags) == 32);
    assert!(offset_of!(MuxPaneRect, full_x) == 36);
    assert!(offset_of!(MuxPaneRect, full_y) == 40);
    assert!(offset_of!(MuxPaneRect, full_width) == 44);
    assert!(offset_of!(MuxPaneRect, full_height) == 48);
    assert!(offset_of!(MuxPaneRect, active_point) == 52);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.id);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.window_id);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.index);
    assert_field_type::<MuxPaneRect, _, i32>(|s| &raw const s.x);
    assert_field_type::<MuxPaneRect, _, i32>(|s| &raw const s.y);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.pid);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxPaneRect, _, i32>(|s| &raw const s.full_x);
    assert_field_type::<MuxPaneRect, _, i32>(|s| &raw const s.full_y);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.full_width);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.full_height);
    assert_field_type::<MuxPaneRect, _, u32>(|s| &raw const s.active_point);
};

/// Client attachment summary read by [`mux_read_client_info`].
///
/// [`mux_read_client_info`]: crate::mux_read_client_info
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxClientInfo {
    pub id: u32,
    /// `0` or `1`; when `0`, `session_id` is `0`.
    pub has_session: u32,
    pub session_id: u32,
    /// `0` or `1`; when `0`, `current_window_id` and `current_window_index`
    /// are `0`.
    pub has_window: u32,
    pub current_window_id: u32,
    pub current_window_index: u32,
}

const _: () = {
    assert!(size_of::<MuxClientInfo>() == 24);
    assert!(size_of::<MuxClientInfo>() == size_of::<u32>() * 6);
    assert!(align_of::<MuxClientInfo>() == 4);
    assert!(offset_of!(MuxClientInfo, id) == 0);
    assert!(offset_of!(MuxClientInfo, has_session) == 4);
    assert!(offset_of!(MuxClientInfo, session_id) == 8);
    assert!(offset_of!(MuxClientInfo, has_window) == 12);
    assert!(offset_of!(MuxClientInfo, current_window_id) == 16);
    assert!(offset_of!(MuxClientInfo, current_window_index) == 20);
    assert_field_type::<MuxClientInfo, _, u32>(|s| &raw const s.id);
    assert_field_type::<MuxClientInfo, _, u32>(|s| &raw const s.has_session);
    assert_field_type::<MuxClientInfo, _, u32>(|s| &raw const s.session_id);
    assert_field_type::<MuxClientInfo, _, u32>(|s| &raw const s.has_window);
    assert_field_type::<MuxClientInfo, _, u32>(|s| &raw const s.current_window_id);
    assert_field_type::<MuxClientInfo, _, u32>(|s| &raw const s.current_window_index);
};

/// Target scope for [`mux_expand_format`].
///
/// Each `has_*` flag must be `0` or `1`; when `0`, its paired field must be
/// `0` (or `{NULL, 0}` for `buffer` and `key_table`). Missing window, pane and
/// key-table fields default from the supplied session, window or key IDs.
///
/// [`mux_expand_format`]: crate::mux_expand_format
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxFormatTarget {
    pub buffer: MuxBytes,
    /// Defaults to `"prefix"` when `has_key == 1` and `has_key_table == 0`.
    pub key_table: MuxBytes,
    /// Raw tmux key code when `has_key == 1`.
    pub key: u64,
    /// `0` or `1`.
    pub has_session: u32,
    pub session_id: u32,
    /// `0` or `1`.
    pub has_window_index: u32,
    pub window_index: u32,
    /// `0` or `1`.
    pub has_window: u32,
    pub window_id: u32,
    /// `0` or `1`.
    pub has_pane: u32,
    pub pane_id: u32,
    /// `0` or `1`.
    pub has_client: u32,
    pub client_id: u32,
    /// `0` or `1`.
    pub has_buffer: u32,
    /// `0` or `1`.
    pub has_key_table: u32,
    /// `0` or `1`.
    pub has_key: u32,
    /// `0` or `1`.
    pub has_line: u32,
    pub line: u32,
    /// Padding; must be `0`.
    pub pad: u32,
}

impl Default for MuxFormatTarget {
    fn default() -> Self {
        Self {
            buffer: MuxBytes {
                data: std::ptr::null(),
                len: 0,
            },
            key_table: MuxBytes {
                data: std::ptr::null(),
                len: 0,
            },
            key: 0,
            has_session: 0,
            session_id: 0,
            has_window_index: 0,
            window_index: 0,
            has_window: 0,
            window_id: 0,
            has_pane: 0,
            pane_id: 0,
            has_client: 0,
            client_id: 0,
            has_buffer: 0,
            has_key_table: 0,
            has_key: 0,
            has_line: 0,
            line: 0,
            pad: 0,
        }
    }
}

const _: () = {
    const U32_START: usize = size_of::<MuxBytes>() * 2 + size_of::<u64>();
    assert!(size_of::<MuxFormatTarget>() == U32_START + 64);
    assert!(size_of::<MuxFormatTarget>() == U32_START + size_of::<u32>() * 16);
    assert!(align_of::<MuxFormatTarget>() == align_of::<u64>());
    assert!(offset_of!(MuxFormatTarget, buffer) == 0);
    assert!(offset_of!(MuxFormatTarget, key_table) == size_of::<MuxBytes>());
    assert!(offset_of!(MuxFormatTarget, key) == size_of::<MuxBytes>() * 2);
    assert!(offset_of!(MuxFormatTarget, has_session) == U32_START);
    assert!(offset_of!(MuxFormatTarget, session_id) == U32_START + 4);
    assert!(offset_of!(MuxFormatTarget, has_window_index) == U32_START + 8);
    assert!(offset_of!(MuxFormatTarget, window_index) == U32_START + 12);
    assert!(offset_of!(MuxFormatTarget, has_window) == U32_START + 16);
    assert!(offset_of!(MuxFormatTarget, window_id) == U32_START + 20);
    assert!(offset_of!(MuxFormatTarget, has_pane) == U32_START + 24);
    assert!(offset_of!(MuxFormatTarget, pane_id) == U32_START + 28);
    assert!(offset_of!(MuxFormatTarget, has_client) == U32_START + 32);
    assert!(offset_of!(MuxFormatTarget, client_id) == U32_START + 36);
    assert!(offset_of!(MuxFormatTarget, has_buffer) == U32_START + 40);
    assert!(offset_of!(MuxFormatTarget, has_key_table) == U32_START + 44);
    assert!(offset_of!(MuxFormatTarget, has_key) == U32_START + 48);
    assert!(offset_of!(MuxFormatTarget, has_line) == U32_START + 52);
    assert!(offset_of!(MuxFormatTarget, line) == U32_START + 56);
    assert!(offset_of!(MuxFormatTarget, pad) == U32_START + 60);
    assert_field_type::<MuxFormatTarget, _, MuxBytes>(|s| &raw const s.buffer);
    assert_field_type::<MuxFormatTarget, _, MuxBytes>(|s| &raw const s.key_table);
    assert_field_type::<MuxFormatTarget, _, u64>(|s| &raw const s.key);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.has_session);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.session_id);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.has_window_index);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.window_index);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.has_window);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.window_id);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.has_pane);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.has_client);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.client_id);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.has_buffer);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.has_key_table);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.has_key);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.has_line);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.line);
    assert_field_type::<MuxFormatTarget, _, u32>(|s| &raw const s.pad);
};

/// Startup configuration for [`mux_engine_create_with_startup`].
///
/// Each `has_*` flag must be `0` or `1`; when `0`, its paired slice must be
/// `{NULL, 0}`. All pointers are borrowed for the call.
///
/// [`mux_engine_create_with_startup`]: crate::mux_engine_create_with_startup
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxStartup {
    /// Default shell path (defaults to `"/bin/sh"` when `has_shell == 0`).
    pub shell: MuxBytes,
    pub editor: MuxBytes,
    /// Host fallback timezone used when `TZ` is unset in the environment:
    /// `UTC`, `GMT` or a fixed POSIX offset such as `<-03>3` or `EST5`. Zone
    /// names and daylight rules are not read.
    pub time_zone: MuxBytes,
    /// Caller-owned array of `global_environment_count` entries; may be null
    /// when `global_environment_count == 0`.
    pub global_environment: *const MuxEnvPair,
    pub global_environment_count: usize,
    /// `0` or `1`.
    pub has_shell: u32,
    /// `0` or `1`.
    pub has_editor: u32,
    /// `0` or `1`.
    pub has_time_zone: u32,
    /// Padding; must be `0`.
    pub pad: u32,
}

const _: () = {
    const PTR_WORDS_END: usize =
        size_of::<MuxBytes>() * 3 + size_of::<*const MuxEnvPair>() + size_of::<usize>();
    assert!(size_of::<MuxStartup>() == PTR_WORDS_END + 16);
    assert!(size_of::<MuxStartup>() == PTR_WORDS_END + size_of::<u32>() * 4);
    assert!(align_of::<MuxStartup>() == align_of::<usize>());
    assert!(offset_of!(MuxStartup, shell) == 0);
    assert!(offset_of!(MuxStartup, editor) == size_of::<MuxBytes>());
    assert!(offset_of!(MuxStartup, time_zone) == size_of::<MuxBytes>() * 2);
    assert!(offset_of!(MuxStartup, global_environment) == size_of::<MuxBytes>() * 3);
    assert!(
        offset_of!(MuxStartup, global_environment_count)
            == size_of::<MuxBytes>() * 3 + size_of::<*const MuxEnvPair>()
    );
    assert!(offset_of!(MuxStartup, has_shell) == PTR_WORDS_END);
    assert!(offset_of!(MuxStartup, has_editor) == PTR_WORDS_END + 4);
    assert!(offset_of!(MuxStartup, has_time_zone) == PTR_WORDS_END + 8);
    assert!(offset_of!(MuxStartup, pad) == PTR_WORDS_END + 12);
    assert_field_type::<MuxStartup, _, MuxBytes>(|s| &raw const s.shell);
    assert_field_type::<MuxStartup, _, MuxBytes>(|s| &raw const s.editor);
    assert_field_type::<MuxStartup, _, MuxBytes>(|s| &raw const s.time_zone);
    assert_field_type::<MuxStartup, _, *const MuxEnvPair>(|s| &raw const s.global_environment);
    assert_field_type::<MuxStartup, _, usize>(|s| &raw const s.global_environment_count);
    assert_field_type::<MuxStartup, _, u32>(|s| &raw const s.has_shell);
    assert_field_type::<MuxStartup, _, u32>(|s| &raw const s.has_editor);
    assert_field_type::<MuxStartup, _, u32>(|s| &raw const s.has_time_zone);
    assert_field_type::<MuxStartup, _, u32>(|s| &raw const s.pad);
};

/// Static host identity facts for [`mux_engine_create_with_startup`] and
/// [`mux_set_host_info`].
///
/// Each `has_*` flag must be `0` or `1`; when `0`, its paired numeric field
/// must be `0`.
///
/// [`mux_engine_create_with_startup`]: crate::mux_engine_create_with_startup
/// [`mux_set_host_info`]: crate::mux_set_host_info
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MuxHostInfo {
    pub host: MuxBytes,
    pub socket_path: MuxBytes,
    pub user: MuxBytes,
    /// Server start time in whole seconds since the Unix epoch.
    pub start_time_sec: i64,
    pub pid: u32,
    /// `0` or `1`.
    pub has_pid: u32,
    pub uid: u32,
    /// `0` or `1`.
    pub has_uid: u32,
    /// `0` or `1`.
    pub has_start_time: u32,
    /// Padding; must be `0`.
    pub pad: u32,
}

const _: () = {
    assert!(size_of::<MuxHostInfo>() == 6 * size_of::<usize>() + 32);
    assert!(
        size_of::<MuxHostInfo>()
            == size_of::<MuxBytes>() * 3 + size_of::<i64>() + size_of::<u32>() * 6
    );
    assert!(align_of::<MuxHostInfo>() == align_of::<u64>());
    assert!(offset_of!(MuxHostInfo, host) == 0);
    assert!(offset_of!(MuxHostInfo, socket_path) == 2 * size_of::<usize>());
    assert!(offset_of!(MuxHostInfo, user) == 4 * size_of::<usize>());
    assert!(offset_of!(MuxHostInfo, start_time_sec) == 6 * size_of::<usize>());
    assert!(offset_of!(MuxHostInfo, pid) == 6 * size_of::<usize>() + 8);
    assert!(offset_of!(MuxHostInfo, has_pid) == 6 * size_of::<usize>() + 12);
    assert!(offset_of!(MuxHostInfo, uid) == 6 * size_of::<usize>() + 16);
    assert!(offset_of!(MuxHostInfo, has_uid) == 6 * size_of::<usize>() + 20);
    assert!(offset_of!(MuxHostInfo, has_start_time) == 6 * size_of::<usize>() + 24);
    assert!(offset_of!(MuxHostInfo, pad) == 6 * size_of::<usize>() + 28);
    assert_field_type::<MuxHostInfo, _, MuxBytes>(|s| &raw const s.host);
    assert_field_type::<MuxHostInfo, _, MuxBytes>(|s| &raw const s.socket_path);
    assert_field_type::<MuxHostInfo, _, MuxBytes>(|s| &raw const s.user);
    assert_field_type::<MuxHostInfo, _, i64>(|s| &raw const s.start_time_sec);
    assert_field_type::<MuxHostInfo, _, u32>(|s| &raw const s.pid);
    assert_field_type::<MuxHostInfo, _, u32>(|s| &raw const s.has_pid);
    assert_field_type::<MuxHostInfo, _, u32>(|s| &raw const s.uid);
    assert_field_type::<MuxHostInfo, _, u32>(|s| &raw const s.has_uid);
    assert_field_type::<MuxHostInfo, _, u32>(|s| &raw const s.has_start_time);
    assert_field_type::<MuxHostInfo, _, u32>(|s| &raw const s.pad);
};

/// Mouse event input for [`mux_submit_mouse`].
///
/// For `DOWN` and `DRAG`, `has_button` must be `1` and `button` a
/// `MUX_MOUSE_BUTTON_*` constant. For `UP`, `has_button` is `0` (`button == 0`)
/// or `1`. For `MOVE`, `WHEEL_UP` and `WHEEL_DOWN`, both must be `0`.
///
/// [`mux_submit_mouse`]: crate::mux_submit_mouse
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxMouseEvent {
    /// 0-based client column in cells.
    pub x: u32,
    /// 0-based client row in cells.
    pub y: u32,
    /// `MUX_MOUSE_EVENT_*` constant.
    pub kind: u32,
    /// `0` or `1`.
    pub has_button: u32,
    /// `MUX_MOUSE_BUTTON_*` constant when `has_button == 1`; `0` otherwise.
    pub button: u32,
    /// Bitmask of `MUX_MOUSE_MOD_*` modifier flags.
    pub modifiers: u32,
    /// `MUX_MOUSE_ENCODING_SGR` or `MUX_MOUSE_ENCODING_LEGACY`.
    pub encoding: u32,
}

const _: () = {
    assert!(size_of::<MuxMouseEvent>() == 28);
    assert!(size_of::<MuxMouseEvent>() == size_of::<u32>() * 7);
    assert!(align_of::<MuxMouseEvent>() == 4);
    assert!(offset_of!(MuxMouseEvent, x) == 0);
    assert!(offset_of!(MuxMouseEvent, y) == 4);
    assert!(offset_of!(MuxMouseEvent, kind) == 8);
    assert!(offset_of!(MuxMouseEvent, has_button) == 12);
    assert!(offset_of!(MuxMouseEvent, button) == 16);
    assert!(offset_of!(MuxMouseEvent, modifiers) == 20);
    assert!(offset_of!(MuxMouseEvent, encoding) == 24);
    assert_field_type::<MuxMouseEvent, _, u32>(|s| &raw const s.x);
    assert_field_type::<MuxMouseEvent, _, u32>(|s| &raw const s.y);
    assert_field_type::<MuxMouseEvent, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxMouseEvent, _, u32>(|s| &raw const s.has_button);
    assert_field_type::<MuxMouseEvent, _, u32>(|s| &raw const s.button);
    assert_field_type::<MuxMouseEvent, _, u32>(|s| &raw const s.modifiers);
    assert_field_type::<MuxMouseEvent, _, u32>(|s| &raw const s.encoding);
};

/// Shell integration mark for [`mux_submit_pane_shell_mark`].
///
/// For `PROMPT` and `COMMAND_STARTED`, `has_exit_status` and `exit_status`
/// must be `0`.
///
/// [`mux_submit_pane_shell_mark`]: crate::mux_submit_pane_shell_mark
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxPaneShellMark {
    /// `MUX_SHELL_MARK_*` constant.
    pub kind: u32,
    /// `0` or `1`; when `0`, `exit_status` must be `0`.
    pub has_exit_status: u32,
    pub exit_status: i32,
}

const _: () = {
    assert!(size_of::<MuxPaneShellMark>() == 12);
    assert!(size_of::<MuxPaneShellMark>() == size_of::<u32>() * 2 + size_of::<i32>());
    assert!(align_of::<MuxPaneShellMark>() == 4);
    assert!(offset_of!(MuxPaneShellMark, kind) == 0);
    assert!(offset_of!(MuxPaneShellMark, has_exit_status) == 4);
    assert!(offset_of!(MuxPaneShellMark, exit_status) == 8);
    assert_field_type::<MuxPaneShellMark, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxPaneShellMark, _, u32>(|s| &raw const s.has_exit_status);
    assert_field_type::<MuxPaneShellMark, _, i32>(|s| &raw const s.exit_status);
};

pub(crate) fn decode_optional_i64(
    present: u32,
    value: i64,
    present_name: &str,
    value_name: &str,
) -> Result<Option<i64>, Failure> {
    if decode_bool_u32(present, present_name)? {
        Ok(Some(value))
    } else {
        if value != 0 {
            return Err(Failure::argument(format!(
                "{value_name} must be 0 when {present_name} is 0"
            )));
        }
        Ok(None)
    }
}

pub(crate) fn decode_pane_mouse_modes(raw: u32) -> Result<PaneMouseModes, Failure> {
    if (raw & !MOUSE_MODE_MASK) != 0 {
        return Err(Failure::argument(format!(
            "unknown mouse mode bits in 0x{raw:x}"
        )));
    }
    let mut modes = PaneMouseModes::NONE;
    if (raw & MOUSE_MODE_STANDARD) != 0 {
        modes = modes.union(PaneMouseModes::STANDARD);
    }
    if (raw & MOUSE_MODE_BUTTON) != 0 {
        modes = modes.union(PaneMouseModes::BUTTON);
    }
    if (raw & MOUSE_MODE_UTF8) != 0 {
        modes = modes.union(PaneMouseModes::UTF8);
    }
    if (raw & MOUSE_MODE_SGR) != 0 {
        modes = modes.union(PaneMouseModes::SGR);
    }
    if (raw & MOUSE_MODE_ALL) != 0 {
        modes = modes.union(PaneMouseModes::ALL);
    }
    Ok(modes)
}

pub(crate) fn decode_client_theme(raw: u32) -> Result<ClientTheme, Failure> {
    match raw {
        CLIENT_THEME_LIGHT => Ok(ClientTheme::Light),
        CLIENT_THEME_DARK => Ok(ClientTheme::Dark),
        other => Err(Failure::argument(format!("invalid client theme {other}"))),
    }
}

fn decode_mouse_button(raw: u32) -> Result<MouseButton, Failure> {
    match raw {
        MOUSE_BUTTON_1 => Ok(MouseButton::Button1),
        MOUSE_BUTTON_2 => Ok(MouseButton::Button2),
        MOUSE_BUTTON_3 => Ok(MouseButton::Button3),
        MOUSE_BUTTON_6 => Ok(MouseButton::Button6),
        MOUSE_BUTTON_7 => Ok(MouseButton::Button7),
        MOUSE_BUTTON_8 => Ok(MouseButton::Button8),
        MOUSE_BUTTON_9 => Ok(MouseButton::Button9),
        MOUSE_BUTTON_10 => Ok(MouseButton::Button10),
        MOUSE_BUTTON_11 => Ok(MouseButton::Button11),
        other => Err(Failure::argument(format!("invalid mouse button {other}"))),
    }
}

fn decode_mouse_modifiers(raw: u32) -> Result<MouseModifiers, Failure> {
    if (raw & !MOUSE_MOD_MASK) != 0 {
        return Err(Failure::argument(format!(
            "unknown mouse modifier bits in 0x{raw:x}"
        )));
    }
    let mut mods = MouseModifiers::NONE;
    if (raw & MOUSE_MOD_SHIFT) != 0 {
        mods = mods.union(MouseModifiers::SHIFT);
    }
    if (raw & MOUSE_MOD_META) != 0 {
        mods = mods.union(MouseModifiers::META);
    }
    if (raw & MOUSE_MOD_CTRL) != 0 {
        mods = mods.union(MouseModifiers::CTRL);
    }
    Ok(mods)
}

pub(crate) fn decode_mouse_event(raw: &MuxMouseEvent) -> Result<RawMouseEvent, Failure> {
    let modifiers = decode_mouse_modifiers(raw.modifiers)?;
    let encoding = match raw.encoding {
        MOUSE_ENCODING_SGR => MouseEncoding::Sgr,
        MOUSE_ENCODING_LEGACY => MouseEncoding::Legacy,
        other => {
            return Err(Failure::argument(format!("invalid mouse encoding {other}")));
        }
    };
    let kind = match raw.kind {
        MOUSE_EVENT_DOWN => {
            if !decode_bool_u32(raw.has_button, "has_button")? {
                return Err(Failure::argument(
                    "has_button must be 1 for mouse down event".to_owned(),
                ));
            }
            MouseEventKind::Down(decode_mouse_button(raw.button)?)
        }
        MOUSE_EVENT_DRAG => {
            if !decode_bool_u32(raw.has_button, "has_button")? {
                return Err(Failure::argument(
                    "has_button must be 1 for mouse drag event".to_owned(),
                ));
            }
            MouseEventKind::Drag(decode_mouse_button(raw.button)?)
        }
        MOUSE_EVENT_UP => {
            let button =
                match decode_optional_u32(raw.has_button, raw.button, "has_button", "button")? {
                    Some(b) => Some(decode_mouse_button(b)?),
                    None => None,
                };
            MouseEventKind::Up(button)
        }
        MOUSE_EVENT_MOVE | MOUSE_EVENT_WHEEL_UP | MOUSE_EVENT_WHEEL_DOWN => {
            if raw.has_button != 0 || raw.button != 0 {
                return Err(Failure::argument(
                    "has_button and button must be 0 for move and wheel mouse events".to_owned(),
                ));
            }
            match raw.kind {
                MOUSE_EVENT_MOVE => MouseEventKind::Move,
                MOUSE_EVENT_WHEEL_UP => MouseEventKind::WheelUp,
                MOUSE_EVENT_WHEEL_DOWN => MouseEventKind::WheelDown,
                _ => unreachable!("matched buttonless mouse event kind"),
            }
        }
        other => {
            return Err(Failure::argument(format!(
                "invalid mouse event kind {other}"
            )));
        }
    };
    Ok(RawMouseEvent {
        x: raw.x,
        y: raw.y,
        kind,
        modifiers,
        encoding,
    })
}

pub(crate) fn decode_pane_shell_mark(raw: &MuxPaneShellMark) -> Result<PaneShellMark, Failure> {
    match raw.kind {
        SHELL_MARK_PROMPT | SHELL_MARK_COMMAND_STARTED => {
            if raw.has_exit_status != 0 || raw.exit_status != 0 {
                return Err(Failure::argument(
                    "has_exit_status and exit_status must be 0 for prompt and start shell marks"
                        .to_owned(),
                ));
            }
            match raw.kind {
                SHELL_MARK_PROMPT => Ok(PaneShellMark::Prompt),
                SHELL_MARK_COMMAND_STARTED => Ok(PaneShellMark::CommandStarted),
                _ => unreachable!("matched shell mark without status"),
            }
        }
        SHELL_MARK_COMMAND_FINISHED => {
            let exit_status = if decode_bool_u32(raw.has_exit_status, "has_exit_status")? {
                Some(raw.exit_status)
            } else {
                if raw.exit_status != 0 {
                    return Err(Failure::argument(
                        "exit_status must be 0 when has_exit_status is 0".to_owned(),
                    ));
                }
                None
            };
            Ok(PaneShellMark::CommandFinished { exit_status })
        }
        other => Err(Failure::argument(format!(
            "invalid pane shell mark kind {other}"
        ))),
    }
}

pub(crate) fn decode_bool_u32(value: u32, name: &str) -> Result<bool, Failure> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(Failure::argument(format!(
            "{name} must be 0 or 1, got {other}"
        ))),
    }
}

pub(crate) fn decode_optional_u32(
    present: u32,
    value: u32,
    present_name: &str,
    value_name: &str,
) -> Result<Option<u32>, Failure> {
    if decode_bool_u32(present, present_name)? {
        Ok(Some(value))
    } else {
        if value != 0 {
            return Err(Failure::argument(format!(
                "{value_name} must be 0 when {present_name} is 0"
            )));
        }
        Ok(None)
    }
}

pub(crate) fn decode_client_kind(raw: u32) -> Result<ClientKind, Failure> {
    match raw {
        CLIENT_TERMINAL => Ok(ClientKind::Terminal),
        CLIENT_CONTROL => Ok(ClientKind::Control),
        other => Err(Failure::argument(format!("invalid client kind {other}"))),
    }
}

pub(crate) fn decode_terminal_features(raw: u32) -> Result<TerminalFeatures, Failure> {
    if (raw & !TERM_FEATURES_MASK) != 0 {
        return Err(Failure::argument(format!(
            "unknown terminal feature bits in 0x{raw:x}"
        )));
    }
    Ok(TerminalFeatures::from_bits_truncate(raw))
}

pub(crate) fn decode_pane_exit_status(kind: u32, code: i32) -> Result<PaneExitStatus, Failure> {
    match kind {
        PANE_EXIT_EXITED => Ok(PaneExitStatus::Exited(code)),
        PANE_EXIT_SIGNALED => Ok(PaneExitStatus::Signaled(code)),
        other => Err(Failure::argument(format!("invalid pane exit kind {other}"))),
    }
}

pub(crate) fn decode_executable_check(raw: u32) -> Result<ExecutableCheck, Failure> {
    match raw {
        EXECUTABLE_YES => Ok(ExecutableCheck::Executable),
        EXECUTABLE_NO => Ok(ExecutableCheck::NotExecutable),
        other => Err(Failure::argument(format!(
            "invalid executable check value {other}"
        ))),
    }
}

pub(crate) fn decode_alternate_screen(raw: u32) -> Result<AlternateScreen, Failure> {
    match raw {
        ALT_SCREEN_NORMAL => Ok(AlternateScreen::Normal),
        ALT_SCREEN_ALTERNATE => Ok(AlternateScreen::Alternate),
        other => Err(Failure::argument(format!(
            "invalid alternate screen value {other}"
        ))),
    }
}

pub(crate) fn decode_pane_key_modes(raw: &MuxPaneKeyModes) -> Result<PaneKeyModes, Failure> {
    if raw.pad != 0 {
        return Err(Failure::argument("pane key modes pad must be 0".to_owned()));
    }
    let cursor_keys = match raw.cursor_keys {
        CURSOR_KEYS_NORMAL => CursorKeyMode::Normal,
        CURSOR_KEYS_APPLICATION => CursorKeyMode::Application,
        other => return Err(Failure::argument(format!("invalid cursor_keys {other}"))),
    };
    let keypad = match raw.keypad {
        KEYPAD_NORMAL => KeypadMode::Normal,
        KEYPAD_APPLICATION => KeypadMode::Application,
        other => return Err(Failure::argument(format!("invalid keypad {other}"))),
    };
    let bracketed_paste = match raw.bracketed_paste {
        BRACKETED_PASTE_DISABLED => BracketedPasteMode::Disabled,
        BRACKETED_PASTE_ENABLED => BracketedPasteMode::Enabled,
        other => {
            return Err(Failure::argument(format!(
                "invalid bracketed_paste {other}"
            )));
        }
    };
    let extended_keys = match raw.extended_keys {
        EXTENDED_KEYS_STANDARD => ExtendedKeysMode::Standard,
        EXTENDED_KEYS_MODE1 => ExtendedKeysMode::Mode1,
        EXTENDED_KEYS_MODE2 => ExtendedKeysMode::Mode2,
        other => return Err(Failure::argument(format!("invalid extended_keys {other}"))),
    };
    let extended_keys_format = match raw.extended_keys_format {
        EXTENDED_KEYS_FORMAT_CSI_U => ExtendedKeysFormat::CsiU,
        EXTENDED_KEYS_FORMAT_XTERM => ExtendedKeysFormat::Xterm,
        other => {
            return Err(Failure::argument(format!(
                "invalid extended_keys_format {other}"
            )));
        }
    };
    Ok(PaneKeyModes {
        cursor_keys,
        keypad,
        bracketed_paste,
        extended_keys,
        extended_keys_format,
        backspace: KeyCode::from_raw(raw.backspace),
    })
}

pub(crate) fn assert_zero_key_modes(raw: &MuxPaneKeyModes) -> Result<(), Failure> {
    if *raw != MuxPaneKeyModes::default() {
        return Err(Failure::argument(
            "pane fact key_modes must be zero for non-key-modes fact".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn assert_zero_cursor(raw: &MuxPaneCursor) -> Result<(), Failure> {
    if *raw != MuxPaneCursor::default() {
        return Err(Failure::argument(
            "pane fact cursor must be zero for non-cursor fact".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn assert_zero_history(raw: &MuxPaneHistory) -> Result<(), Failure> {
    if *raw != MuxPaneHistory::default() {
        return Err(Failure::argument(
            "pane fact history must be zero for non-history fact".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn assert_zero_progress_bar(raw: MuxPaneProgressBar) -> Result<(), Failure> {
    if raw != MuxPaneProgressBar::default() {
        return Err(Failure::argument(
            "pane fact progress_bar must be zero for non-progress-bar fact".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn assert_zero_colours(raw: MuxPaneColours) -> Result<(), Failure> {
    if raw != MuxPaneColours::default() {
        return Err(Failure::argument(
            "pane fact colours must be zero for non-colours fact".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn assert_zero_scroll_region(raw: MuxPaneScrollRegion) -> Result<(), Failure> {
    if raw != MuxPaneScrollRegion::default() {
        return Err(Failure::argument(
            "pane fact scroll_region must be zero for non-scroll-region fact".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn assert_zero_output(raw: MuxPaneOutput) -> Result<(), Failure> {
    if raw != MuxPaneOutput::default() {
        return Err(Failure::argument(
            "pane fact output must be zero for non-output fact".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn decode_pane_progress_bar(
    raw: MuxPaneProgressBar,
) -> Result<PaneProgressBar, Failure> {
    let state = match raw.state {
        PROGRESS_BAR_HIDDEN => ProgressBarState::Hidden,
        PROGRESS_BAR_NORMAL => ProgressBarState::Normal,
        PROGRESS_BAR_ERROR => ProgressBarState::Error,
        PROGRESS_BAR_INDETERMINATE => ProgressBarState::Indeterminate,
        PROGRESS_BAR_PAUSED => ProgressBarState::Paused,
        other => {
            return Err(Failure::argument(format!(
                "invalid progress bar state {other}"
            )));
        }
    };
    Ok(PaneProgressBar {
        state,
        progress: raw.progress,
    })
}

pub(crate) fn decode_optional_i32(
    present: u32,
    value: i32,
    present_name: &str,
    value_name: &str,
) -> Result<Option<i32>, Failure> {
    if decode_bool_u32(present, present_name)? {
        Ok(Some(value))
    } else {
        if value != 0 {
            return Err(Failure::argument(format!(
                "{value_name} must be 0 when {present_name} is 0"
            )));
        }
        Ok(None)
    }
}

pub(crate) fn decode_pane_cursor(raw: &MuxPaneCursor) -> Result<PaneCursor, Failure> {
    if raw.pad != 0 {
        return Err(Failure::argument("pane cursor pad must be 0".to_owned()));
    }
    let visible = decode_bool_u32(raw.visible, "cursor.visible")?;
    let blinking = decode_bool_u32(raw.blinking, "cursor.blinking")?;
    let blinking_set = decode_bool_u32(raw.blinking_set, "cursor.blinking_set")?;
    let very_visible = decode_bool_u32(raw.very_visible, "cursor.very_visible")?;
    let shape = match raw.shape {
        CURSOR_SHAPE_DEFAULT => CursorShape::Default,
        CURSOR_SHAPE_BLOCK => CursorShape::Block,
        CURSOR_SHAPE_UNDERLINE => CursorShape::Underline,
        CURSOR_SHAPE_BAR => CursorShape::Bar,
        other => {
            return Err(Failure::argument(format!("invalid cursor shape {other}")));
        }
    };
    let colour = decode_optional_i32(
        raw.has_colour,
        raw.colour,
        "cursor.has_colour",
        "cursor.colour",
    )?
    .map(Colour::from_raw);
    Ok(PaneCursor {
        x: raw.x,
        y: raw.y,
        visible,
        saved_x: raw.saved_x,
        saved_y: raw.saved_y,
        blinking,
        blinking_set,
        very_visible,
        shape,
        colour,
    })
}

pub(crate) fn decode_pane_history(raw: &MuxPaneHistory) -> Result<PaneHistory, Failure> {
    if raw.pad != 0 {
        return Err(Failure::argument("pane history pad must be 0".to_owned()));
    }
    let in_copy = decode_bool_u32(raw.in_copy, "history.in_copy")?;
    Ok(PaneHistory {
        size: raw.size,
        bytes: raw.bytes,
        copy_offset: raw.copy_offset,
        copy_size: raw.copy_size,
        in_copy,
        added: raw.added,
        collected: raw.collected,
        generation: raw.generation,
    })
}

pub(crate) fn decode_pane_terminal_modes(raw: u32) -> Result<PaneTerminalModes, Failure> {
    if (raw & !TERM_MODE_MASK) != 0 {
        return Err(Failure::argument(format!(
            "unknown terminal mode bits in 0x{raw:x}"
        )));
    }
    Ok(PaneTerminalModes {
        focus_events: (raw & TERM_MODE_FOCUS_EVENTS) != 0,
        theme_updates: (raw & TERM_MODE_THEME_UPDATES) != 0,
        insert: (raw & TERM_MODE_INSERT) != 0,
        origin: (raw & TERM_MODE_ORIGIN) != 0,
        wrap: (raw & TERM_MODE_WRAP) != 0,
        synchronized_output: (raw & TERM_MODE_SYNCHRONIZED_OUTPUT) != 0,
    })
}

pub(crate) fn decode_pane_colours(raw: MuxPaneColours) -> PaneColours {
    PaneColours {
        fg: Colour::from_raw(raw.fg),
        bg: Colour::from_raw(raw.bg),
    }
}

pub(crate) fn decode_pane_scroll_region(raw: MuxPaneScrollRegion) -> PaneScrollRegion {
    PaneScrollRegion {
        upper: raw.upper,
        lower: raw.lower,
    }
}

pub(crate) fn decode_pane_output(raw: MuxPaneOutput) -> Result<PaneOutput, Failure> {
    if raw.pad != 0 {
        return Err(Failure::argument("pane output pad must be 0".to_owned()));
    }
    let unseen_changes = decode_bool_u32(raw.unseen_changes, "output.unseen_changes")?;
    Ok(PaneOutput {
        generation: raw.generation,
        unseen_changes,
    })
}

pub(crate) struct DecodedFormatTarget<'call> {
    pub(crate) session: Option<SessionId>,
    pub(crate) window_index: Option<u32>,
    pub(crate) window: Option<WindowId>,
    pub(crate) pane: Option<PaneId>,
    pub(crate) client: Option<ClientId>,
    pub(crate) buffer: Option<&'call [u8]>,
    pub(crate) key_table: Option<&'call [u8]>,
    pub(crate) key: Option<KeyCode>,
    pub(crate) line: Option<u32>,
}

pub(crate) fn build_format_target<'call>(
    state: &State,
    decoded: Option<&DecodedFormatTarget<'call>>,
) -> FormatTarget<'call> {
    let Some(decoded) = decoded else {
        return FormatTarget::empty();
    };
    let mut target =
        if decoded.session.is_some() || decoded.window_index.is_some() || decoded.pane.is_some() {
            FormatTarget::from_defaults(state, decoded.session, decoded.window_index, decoded.pane)
        } else {
            FormatTarget::empty()
        };
    if let Some(wid) = decoded.window {
        target.window = Some(wid);
        if target.pane.is_none() {
            target.pane = state.window(wid).map(|snap| snap.active_pane);
        }
    }
    target
        .with_client(decoded.client)
        .with_buffer(decoded.buffer)
        .with_key_table(decoded.key_table)
        .with_line(decoded.line)
}

pub(crate) const fn encode_link_flags(state_flags: LinkAlertFlags, alert_flags: AlertFlags) -> u32 {
    let mut flags = 0_u32;
    if state_flags.contains(LinkAlertFlags::ACTIVITY) || alert_flags.contains(AlertFlags::ACTIVITY)
    {
        flags |= LINK_FLAG_ACTIVITY;
    }
    if state_flags.contains(LinkAlertFlags::BELL) || alert_flags.contains(AlertFlags::BELL) {
        flags |= LINK_FLAG_BELL;
    }
    if state_flags.contains(LinkAlertFlags::SILENCE) || alert_flags.contains(AlertFlags::SILENCE) {
        flags |= LINK_FLAG_SILENCE;
    }
    flags
}

pub(crate) const fn encode_pane_start_mode(mode: PaneStartMode) -> u32 {
    match mode {
        PaneStartMode::LoginShell => PANE_START_LOGIN_SHELL,
        PaneStartMode::ShellCommand => PANE_START_SHELL_COMMAND,
        PaneStartMode::Direct => PANE_START_DIRECT,
    }
}

pub(crate) const fn encode_file_write_mode(mode: multiplexer_engine::FileWriteMode) -> u32 {
    match mode {
        multiplexer_engine::FileWriteMode::Truncate => FILE_WRITE_TRUNCATE,
        multiplexer_engine::FileWriteMode::Append => FILE_WRITE_APPEND,
    }
}

pub(crate) const fn encode_client_bytes_kind(kind: ClientBytesKind) -> u32 {
    match kind {
        ClientBytesKind::Control => CLIENT_BYTES_CONTROL,
        ClientBytesKind::Reply => CLIENT_BYTES_REPLY,
    }
}

pub(crate) const fn encode_redraw_scope(scope: RedrawScope) -> u32 {
    match scope {
        RedrawScope::All => REDRAW_ALL,
        RedrawScope::Status => REDRAW_STATUS,
    }
}

pub(crate) const fn encode_prompt_freeze(freeze: PromptFreeze) -> u32 {
    match freeze {
        PromptFreeze::Freeze => PROMPT_FREEZE,
        PromptFreeze::NoFreeze => PROMPT_NO_FREEZE,
    }
}

pub(crate) const fn encode_client_exit_reason(reason: ClientExitReason) -> u32 {
    match reason {
        ClientExitReason::None => CLIENT_EXIT_NONE,
        ClientExitReason::Detached => CLIENT_EXIT_DETACHED,
        ClientExitReason::DetachedHup => CLIENT_EXIT_DETACHED_HUP,
        ClientExitReason::LostTty => CLIENT_EXIT_LOST_TTY,
        ClientExitReason::Terminated => CLIENT_EXIT_TERMINATED,
        ClientExitReason::LostServer => CLIENT_EXIT_LOST_SERVER,
        ClientExitReason::Exited => CLIENT_EXIT_EXITED,
        ClientExitReason::ServerExited => CLIENT_EXIT_SERVER_EXITED,
        ClientExitReason::MessageProvided => CLIENT_EXIT_MESSAGE_PROVIDED,
    }
}

pub(crate) fn encode_pane_rect(detail: PaneDetail<'_>, active_pane: PaneId) -> MuxPaneRect {
    let mut flags = 0_u32;
    if detail.flags.contains(PaneFlags::HAS_PTY) {
        flags |= PANE_FLAG_HAS_PTY;
    }
    if detail.flags.contains(PaneFlags::VISIBLE) {
        flags |= PANE_FLAG_VISIBLE;
    }
    if detail.flags.contains(PaneFlags::FLOATING) {
        flags |= PANE_FLAG_FLOATING;
    }
    if detail.flags.contains(PaneFlags::BORDERLESS) {
        flags |= PANE_FLAG_BORDERLESS;
    }
    if detail.flags.contains(PaneFlags::EMPTY) {
        flags |= PANE_FLAG_EMPTY;
    }
    if detail.id == active_pane {
        flags |= PANE_FLAG_ACTIVE;
    }
    if detail.flags.contains(PaneFlags::OVER_ZOOM) {
        flags |= PANE_FLAG_OVER_ZOOM;
    }
    if detail.flags.contains(PaneFlags::SAVED_FLOATING_GEOM) {
        flags |= PANE_FLAG_SAVED_FLOATING_GEOM;
    }
    MuxPaneRect {
        id: detail.id.raw(),
        window_id: detail.window.raw(),
        index: detail.index,
        x: detail.raw.x,
        y: detail.raw.y,
        width: detail.raw.width,
        height: detail.raw.height,
        pid: detail.pid,
        flags,
        full_x: detail.full.x,
        full_y: detail.full.y,
        full_width: detail.full.width,
        full_height: detail.full.height,
        active_point: detail.active_point,
    }
}

pub(crate) fn encode_reply(reply: &Reply, into: ByteOut<'_>) -> Result<MuxReply, Failure> {
    let (command_id, has_command_id) = match reply.command {
        Some(id) => (id.raw(), 1),
        None => (0, 0),
    };
    let (kind, line_count, client_id, exit_status) = match &reply.kind {
        ReplyKind::Ok { lines } => {
            let count = u32::try_from(lines.len())
                .map_err(|_| Failure::too_large("reply line count exceeds u32".to_owned()))?;
            let slices: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
            into.fill_records(&slices)?;
            (REPLY_OK, count, 0, 0)
        }
        ReplyKind::OkRaw { data } => {
            into.fill_bytes(data)?;
            (REPLY_OK_RAW, 0, 0, 0)
        }
        ReplyKind::Error { message } => {
            into.fill_bytes(message)?;
            (REPLY_ERROR, 0, 0, 0)
        }
        ReplyKind::ExitStatus { lines, status } => {
            let count = u32::try_from(lines.len())
                .map_err(|_| Failure::too_large("reply line count exceeds u32".to_owned()))?;
            let slices: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
            into.fill_records(&slices)?;
            (REPLY_EXIT_STATUS, count, 0, *status)
        }
        ReplyKind::NotBuilt { reason } => {
            into.fill_bytes(reason.as_bytes())?;
            (REPLY_NOT_BUILT, 0, 0, 0)
        }
        ReplyKind::ClientConnected { client } => {
            into.fill_bytes(&[])?;
            (REPLY_CLIENT_CONNECTED, 0, client.raw(), 0)
        }
    };
    Ok(MuxReply {
        command_id,
        has_command_id,
        kind,
        line_count,
        client_id,
        exit_status,
    })
}

fn base_request(request: &Request, kind: u32) -> MuxRequest {
    MuxRequest {
        id: request.id.raw(),
        kind,
        needs_completion: u32::from(request.kind.needs_completion()),
        ..MuxRequest::default()
    }
}

pub(crate) fn encode_request(request: &Request, into: ByteOut<'_>) -> Result<MuxRequest, Failure> {
    match &request.kind {
        RequestKind::StartPane { .. }
        | RequestKind::ResizePane { .. }
        | RequestKind::WritePane { .. }
        | RequestKind::ResetPane { .. }
        | RequestKind::ClosePane { .. }
        | RequestKind::PaneViewLine { .. } => encode_pane_request(request, into),
        RequestKind::CapturePane { .. }
        | RequestKind::ClearPaneHistory { .. }
        | RequestKind::OpenPanePipe { .. }
        | RequestKind::ClosePanePipe { .. }
        | RequestKind::TrimPaneHistory { .. }
        | RequestKind::FeedPaneInput { .. }
        | RequestKind::CancelPaneInput { .. } => encode_pane_content_request(request, into),
        RequestKind::RunJob { .. }
        | RequestKind::CancelJob { .. }
        | RequestKind::ReadFile { .. }
        | RequestKind::WriteFile { .. }
        | RequestKind::GlobPaths { .. }
        | RequestKind::CreateTempFile { .. }
        | RequestKind::RemoveFile { .. }
        | RequestKind::LookupAccount { .. }
        | RequestKind::LookupAccountNames { .. }
        | RequestKind::QueryTerminals { .. }
        | RequestKind::QueryJobs
        | RequestKind::CheckExecutable { .. }
        | RequestKind::SetClipboard { .. }
        | RequestKind::CopyModeAction { .. }
        | RequestKind::QueryPaneFacts { .. }
        | RequestKind::StopServer => encode_io_or_misc_request(request, into),
        RequestKind::ClientBytes { .. }
        | RequestKind::DetachClient { .. }
        | RequestKind::SuspendClient { .. }
        | RequestKind::LockClient { .. }
        | RequestKind::EndClient { .. } => encode_client_lifecycle_request(request, into),
        RequestKind::ExecClient { .. }
        | RequestKind::RedrawClient { .. }
        | RequestKind::QueryClipboard { .. }
        | RequestKind::QueryTerminalColours { .. }
        | RequestKind::ReportPaneColours { .. }
        | RequestKind::ClientMessage { .. }
        | RequestKind::PromptOpened { .. }
        | RequestKind::OpenPopup { .. }
        | RequestKind::ResizePopup { .. }
        | RequestKind::WritePopup { .. }
        | RequestKind::ClosePopup { .. } => encode_client_action_request(request, into),
    }
}

fn encode_pane_request(request: &Request, into: ByteOut<'_>) -> Result<MuxRequest, Failure> {
    match &request.kind {
        RequestKind::StartPane {
            pane,
            arguments,
            shell,
            mode,
            directory,
            environment,
            width,
            height,
        } => encode_start_pane(
            request,
            &StartPaneData {
                pane: *pane,
                arguments,
                shell,
                mode: *mode,
                directory: directory.as_deref(),
                environment,
                width: *width,
                height: *height,
            },
            into,
        ),
        RequestKind::ResizePane {
            pane,
            width,
            height,
        } => encode_resize_pane(request, *pane, *width, *height, into),
        RequestKind::WritePane { pane, data } => {
            encode_pane_bytes(request, REQUEST_WRITE_PANE, *pane, data, into)
        }
        RequestKind::ResetPane { pane } => {
            encode_pane_empty(request, REQUEST_RESET_PANE, *pane, into)
        }
        RequestKind::ClosePane { pane } => {
            encode_pane_empty(request, REQUEST_CLOSE_PANE, *pane, into)
        }
        RequestKind::PaneViewLine { pane, line } => {
            encode_pane_bytes(request, REQUEST_PANE_VIEW_LINE, *pane, line, into)
        }
        _ => unreachable!("handled by another request encoder"),
    }
}

fn encode_pane_content_request(
    request: &Request,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    match &request.kind {
        RequestKind::CapturePane { pane, source } => {
            encode_capture_pane(request, *pane, *source, into)
        }
        RequestKind::ClearPaneHistory { pane, hyperlinks } => {
            encode_clear_pane_history(request, *pane, *hyperlinks, into)
        }
        RequestKind::OpenPanePipe {
            pane,
            command,
            direction,
        } => encode_open_pane_pipe(request, *pane, command, *direction, into),
        RequestKind::ClosePanePipe { pane } => {
            encode_pane_empty(request, REQUEST_CLOSE_PANE_PIPE, *pane, into)
        }
        RequestKind::TrimPaneHistory { pane } => {
            encode_pane_empty(request, REQUEST_TRIM_PANE_HISTORY, *pane, into)
        }
        RequestKind::FeedPaneInput { pane, client } => {
            encode_feed_pane_input(request, *pane, *client, into)
        }
        RequestKind::CancelPaneInput { request: target } => {
            encode_cancel_request(request, REQUEST_CANCEL_PANE_INPUT, *target, into)
        }
        _ => unreachable!("handled by another request encoder"),
    }
}

fn encode_io_or_misc_request(request: &Request, into: ByteOut<'_>) -> Result<MuxRequest, Failure> {
    match &request.kind {
        RequestKind::RunJob {
            command,
            directory,
            environment,
            stderr,
            output_mode,
        } => encode_run_job(
            request,
            command,
            directory.as_deref(),
            environment,
            *stderr,
            *output_mode,
            into,
        ),
        RequestKind::CancelJob { request: target } => {
            encode_cancel_request(request, REQUEST_CANCEL_JOB, *target, into)
        }
        RequestKind::ReadFile { path } => {
            encode_raw_request(request, REQUEST_READ_FILE, path, into)
        }
        RequestKind::WriteFile { path, data, mode } => {
            encode_write_file(request, path, data, *mode, into)
        }
        RequestKind::GlobPaths { pattern } => {
            encode_raw_request(request, REQUEST_GLOB_PATHS, pattern, into)
        }
        RequestKind::CreateTempFile { contents } => {
            encode_raw_request(request, REQUEST_CREATE_TEMP_FILE, contents, into)
        }
        RequestKind::RemoveFile { path } => {
            encode_raw_request(request, REQUEST_REMOVE_FILE, path, into)
        }
        RequestKind::LookupAccount { kind, name } => {
            encode_lookup_account(request, *kind, name, into)
        }
        RequestKind::LookupAccountNames { queries } => {
            encode_lookup_account_names(request, queries, into)
        }
        RequestKind::QueryTerminals { client } => encode_query_terminals(request, *client, into),
        RequestKind::QueryJobs => encode_raw_request(request, REQUEST_QUERY_JOBS, &[], into),
        RequestKind::CheckExecutable { path } => {
            encode_raw_request(request, REQUEST_CHECK_EXECUTABLE, path, into)
        }
        RequestKind::SetClipboard {
            client,
            selection,
            data,
        } => encode_clipboard(request, *client, selection, data, into),
        RequestKind::CopyModeAction {
            pane,
            source_pane,
            action,
            settings,
            repeat_count,
        } => encode_copy_mode_request(
            request,
            *pane,
            *source_pane,
            action,
            settings,
            *repeat_count,
            into,
        ),
        RequestKind::QueryPaneFacts { queries } => encode_query_pane_facts(request, queries, into),
        RequestKind::StopServer => encode_raw_request(request, REQUEST_STOP_SERVER, &[], into),
        _ => unreachable!("handled by another request encoder"),
    }
}

fn encode_client_lifecycle_request(
    request: &Request,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    match &request.kind {
        RequestKind::ClientBytes { client, kind, data } => {
            encode_client_bytes(request, *client, *kind, data, into)
        }
        RequestKind::DetachClient {
            client,
            reason,
            session,
        } => encode_client_exit(
            request,
            REQUEST_DETACH_CLIENT,
            *client,
            *reason,
            REQ_FLAG_HAS_SESSION,
            session.as_deref(),
            into,
        ),
        RequestKind::SuspendClient { client } => {
            encode_client_empty(request, REQUEST_SUSPEND_CLIENT, *client, into)
        }
        RequestKind::LockClient { client, command } => {
            encode_client_raw(request, REQUEST_LOCK_CLIENT, *client, command, into)
        }
        RequestKind::EndClient {
            client,
            reason,
            message,
        } => encode_client_exit(
            request,
            REQUEST_END_CLIENT,
            *client,
            *reason,
            REQ_FLAG_HAS_MESSAGE,
            message.as_deref(),
            into,
        ),
        _ => unreachable!("handled by another request encoder"),
    }
}

fn encode_client_action_request(
    request: &Request,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    match &request.kind {
        RequestKind::ExecClient {
            client,
            command,
            shell,
        } => encode_exec_client(request, *client, command, shell, into),
        RequestKind::RedrawClient { client, scope } => {
            encode_redraw_client(request, *client, *scope, into)
        }
        RequestKind::QueryClipboard { client } => {
            encode_client_empty(request, REQUEST_QUERY_CLIPBOARD, *client, into)
        }
        RequestKind::QueryTerminalColours { client } => {
            encode_client_empty(request, REQUEST_QUERY_TERMINAL_COLOURS, *client, into)
        }
        RequestKind::ReportPaneColours {
            client,
            pane,
            report,
        } => encode_report_pane_colours(request, *client, *pane, report, into),
        RequestKind::ClientMessage {
            client,
            message,
            delay_ms,
            ignore_keys,
            ignore_styles,
        } => encode_client_message(
            request,
            *client,
            message,
            *delay_ms,
            *ignore_keys,
            *ignore_styles,
            into,
        ),
        RequestKind::PromptOpened {
            client,
            pane,
            freeze,
        } => encode_prompt_opened(request, *client, *pane, *freeze, into),
        RequestKind::OpenPopup { .. }
        | RequestKind::ResizePopup { .. }
        | RequestKind::WritePopup { .. }
        | RequestKind::ClosePopup { .. } => encode_popup_request(request, into),
        _ => unreachable!("handled by another request encoder"),
    }
}

fn encode_popup_request(request: &Request, into: ByteOut<'_>) -> Result<MuxRequest, Failure> {
    match &request.kind {
        RequestKind::OpenPopup {
            client,
            arguments,
            shell,
            mode,
            directory,
            environment,
            width,
            height,
        } => encode_open_popup(
            request,
            &OpenPopupData {
                client: *client,
                arguments,
                shell,
                mode: *mode,
                directory: directory.as_deref(),
                environment,
                width: *width,
                height: *height,
            },
            into,
        ),
        RequestKind::ResizePopup {
            client,
            width,
            height,
        } => encode_resize_popup(request, *client, *width, *height, into),
        RequestKind::WritePopup { client, data } => {
            encode_client_raw(request, REQUEST_WRITE_POPUP, *client, data, into)
        }
        RequestKind::ClosePopup { client } => {
            encode_client_empty(request, REQUEST_CLOSE_POPUP, *client, into)
        }
        _ => unreachable!("handled by another request encoder"),
    }
}

fn encode_capture_bound(bound: CaptureLineBound) -> (u32, i32) {
    match bound {
        CaptureLineBound::VisibleTop => (CAPTURE_BOUND_VISIBLE_TOP, 0),
        CaptureLineBound::VisibleBottom => (CAPTURE_BOUND_VISIBLE_BOTTOM, 0),
        CaptureLineBound::HistoryTop => (CAPTURE_BOUND_HISTORY_TOP, 0),
        CaptureLineBound::Line(line) => (CAPTURE_BOUND_LINE, line),
    }
}

fn encode_capture_escape(escape: CaptureEscape) -> u32 {
    match escape {
        CaptureEscape::Raw => CAPTURE_ESCAPE_RAW,
        CaptureEscape::Octal => CAPTURE_ESCAPE_OCTAL,
    }
}

fn encode_capture_pane(
    request: &Request,
    pane: PaneId,
    source: PaneCaptureSource,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    let capture = match source {
        PaneCaptureSource::Grid => MuxCapturePaneRequest {
            source_kind: CAPTURE_SOURCE_GRID,
            ..MuxCapturePaneRequest::default()
        },
        PaneCaptureSource::Pending { escape } => MuxCapturePaneRequest {
            source_kind: CAPTURE_SOURCE_PENDING,
            escape: encode_capture_escape(escape),
            ..MuxCapturePaneRequest::default()
        },
        PaneCaptureSource::History { .. } => encode_capture_history(source),
    };
    Ok(MuxRequest {
        pane_id: pane.raw(),
        capture,
        ..base_request(request, REQUEST_CAPTURE_PANE)
    })
}

fn encode_capture_history(source: PaneCaptureSource) -> MuxCapturePaneRequest {
    let PaneCaptureSource::History {
        screen,
        content,
        start,
        end,
        sequences,
        escape,
        line_numbers,
        line_flags,
        line_time,
        wrapped_lines,
        empty_cells,
        trailing_spaces,
    } = source
    else {
        unreachable!("only History source reaches encode_capture_history");
    };
    let (start_kind, start_line) = encode_capture_bound(start);
    let (end_kind, end_line) = encode_capture_bound(end);
    MuxCapturePaneRequest {
        source_kind: CAPTURE_SOURCE_HISTORY,
        screen: match screen {
            CaptureScreen::Main => CAPTURE_SCREEN_MAIN,
            CaptureScreen::Alternate => CAPTURE_SCREEN_ALTERNATE,
            CaptureScreen::Mode => CAPTURE_SCREEN_MODE,
        },
        content: match content {
            CaptureContent::Text => CAPTURE_CONTENT_TEXT,
            CaptureContent::Hyperlinks => CAPTURE_CONTENT_HYPERLINKS,
        },
        start_kind,
        start_line,
        end_kind,
        end_line,
        sequences: match sequences {
            CaptureSequences::Plain => CAPTURE_SEQUENCES_PLAIN,
            CaptureSequences::Include => CAPTURE_SEQUENCES_INCLUDE,
        },
        escape: encode_capture_escape(escape),
        line_numbers: match line_numbers {
            CaptureLineNumbers::Omit => CAPTURE_LINE_NUMBERS_OMIT,
            CaptureLineNumbers::Include => CAPTURE_LINE_NUMBERS_INCLUDE,
        },
        line_flags: match line_flags {
            CaptureLineFlags::Omit => CAPTURE_LINE_FLAGS_OMIT,
            CaptureLineFlags::Include => CAPTURE_LINE_FLAGS_INCLUDE,
        },
        line_time: match line_time {
            CaptureLineTime::Omit => CAPTURE_LINE_TIME_OMIT,
            CaptureLineTime::Include => CAPTURE_LINE_TIME_INCLUDE,
        },
        wrapped_lines: match wrapped_lines {
            CaptureWrappedLines::Break => CAPTURE_WRAPPED_BREAK,
            CaptureWrappedLines::Join => CAPTURE_WRAPPED_JOIN,
        },
        empty_cells: match empty_cells {
            CaptureEmptyCells::Include => CAPTURE_EMPTY_CELLS_INCLUDE,
            CaptureEmptyCells::Omit => CAPTURE_EMPTY_CELLS_OMIT,
        },
        trailing_spaces: match trailing_spaces {
            CaptureTrailingSpaces::Trim => CAPTURE_TRAILING_SPACES_TRIM,
            CaptureTrailingSpaces::Preserve => CAPTURE_TRAILING_SPACES_PRESERVE,
        },
    }
}

fn encode_clear_pane_history(
    request: &Request,
    pane: PaneId,
    hyperlinks: ClearHyperlinks,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    let mode = match hyperlinks {
        ClearHyperlinks::Keep => CLEAR_HYPERLINKS_KEEP,
        ClearHyperlinks::Clear => CLEAR_HYPERLINKS_CLEAR,
    };
    Ok(MuxRequest {
        pane_id: pane.raw(),
        mode,
        ..base_request(request, REQUEST_CLEAR_PANE_HISTORY)
    })
}

fn encode_open_pane_pipe(
    request: &Request,
    pane: PaneId,
    command: &[u8],
    direction: PipeDirection,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(command)?;
    let mode = match direction {
        PipeDirection::Output => PIPE_DIR_OUTPUT,
        PipeDirection::Input => PIPE_DIR_INPUT,
        PipeDirection::InputOutput => PIPE_DIR_INPUT_OUTPUT,
    };
    Ok(MuxRequest {
        pane_id: pane.raw(),
        mode,
        ..base_request(request, REQUEST_OPEN_PANE_PIPE)
    })
}

fn encode_feed_pane_input(
    request: &Request,
    pane: PaneId,
    client: Option<ClientId>,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    let (flags, client_id) = match client {
        Some(id) => (REQ_FLAG_HAS_CLIENT, id.raw()),
        None => (0, 0),
    };
    Ok(MuxRequest {
        flags,
        pane_id: pane.raw(),
        client_id,
        ..base_request(request, REQUEST_FEED_PANE_INPUT)
    })
}

fn pane_fact_query_fields(query: &PaneFactQuery) -> (u32, u32, u32, u32, u32, &[u8]) {
    let pane_id = query.pane.raw();
    match &query.kind {
        PaneFactQueryKind::HistoryAllBytes => (FACT_QUERY_HISTORY_ALL_BYTES, pane_id, 0, 0, 0, &[]),
        PaneFactQueryKind::MouseWord { x, y, screen } => (
            FACT_QUERY_MOUSE_WORD,
            pane_id,
            encode_mouse_fact_screen(*screen),
            *x,
            *y,
            &[],
        ),
        PaneFactQueryKind::MouseLine { y, screen } => (
            FACT_QUERY_MOUSE_LINE,
            pane_id,
            encode_mouse_fact_screen(*screen),
            0,
            *y,
            &[],
        ),
        PaneFactQueryKind::MouseHyperlink { x, y, screen } => (
            FACT_QUERY_MOUSE_HYPERLINK,
            pane_id,
            encode_mouse_fact_screen(*screen),
            *x,
            *y,
            &[],
        ),
        PaneFactQueryKind::PaneSearch {
            pattern,
            matching,
            case,
        } => (
            FACT_QUERY_PANE_SEARCH,
            pane_id,
            match matching {
                PaneSearchMatch::Glob => SEARCH_MATCH_GLOB,
                PaneSearchMatch::Regex => SEARCH_MATCH_REGEX,
            },
            match case {
                PaneSearchCase::Sensitive => SEARCH_CASE_SENSITIVE,
                PaneSearchCase::Insensitive => SEARCH_CASE_INSENSITIVE,
            },
            0,
            pattern.as_slice(),
        ),
    }
}

const fn encode_mouse_fact_screen(screen: MouseFactScreen) -> u32 {
    match screen {
        MouseFactScreen::Main => MOUSE_FACT_SCREEN_MAIN,
        MouseFactScreen::Mode => MOUSE_FACT_SCREEN_MODE,
    }
}

pub(crate) fn encode_fact_queries_bytes(
    queries: &[PaneFactQuery],
    include_count_prefix: bool,
) -> Result<Vec<u8>, Failure> {
    let count = u32::try_from(queries.len())
        .map_err(|_| Failure::too_large("pane fact query count exceeds u32".to_owned()))?;
    let mut out = Vec::with_capacity(
        usize::from(include_count_prefix) * 4 + queries.len().saturating_mul(24),
    );
    if include_count_prefix {
        out.extend_from_slice(&count.to_le_bytes());
    }
    for query in queries {
        let (kind, pane_id, param0, param1, param2, pattern) = pane_fact_query_fields(query);
        let pattern_len = u32::try_from(pattern.len())
            .map_err(|_| Failure::too_large("pane search pattern exceeds u32".to_owned()))?;
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&pane_id.to_le_bytes());
        out.extend_from_slice(&param0.to_le_bytes());
        out.extend_from_slice(&param1.to_le_bytes());
        out.extend_from_slice(&param2.to_le_bytes());
        out.extend_from_slice(&pattern_len.to_le_bytes());
        out.extend_from_slice(pattern);
    }
    Ok(out)
}

fn encode_query_pane_facts(
    request: &Request,
    queries: &[PaneFactQuery],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    let argument_count = u32::try_from(queries.len())
        .map_err(|_| Failure::too_large("pane fact query count exceeds u32".to_owned()))?;
    let payload = encode_fact_queries_bytes(queries, false)?;
    into.fill_bytes(&payload)?;
    Ok(MuxRequest {
        argument_count,
        ..base_request(request, REQUEST_QUERY_PANE_FACTS)
    })
}

fn encode_copy_mode_request(
    request: &Request,
    pane: PaneId,
    source_pane: PaneId,
    action: &multiplexer_engine::CopyAction,
    settings: &multiplexer_engine::CopySettings,
    repeat_count: u32,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    let (copy_mode, records) = encode_copy_mode(action, settings, repeat_count);
    into.fill_records(&records)?;
    Ok(MuxRequest {
        pane_id: pane.raw(),
        source_pane_id: source_pane.raw(),
        copy_mode,
        ..base_request(request, REQUEST_COPY_MODE_ACTION)
    })
}

fn encode_resize_pane(
    request: &Request,
    pane: PaneId,
    width: u32,
    height: u32,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    Ok(MuxRequest {
        pane_id: pane.raw(),
        width,
        height,
        ..base_request(request, REQUEST_RESIZE_PANE)
    })
}

fn encode_pane_empty(
    request: &Request,
    kind: u32,
    pane: PaneId,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    Ok(MuxRequest {
        pane_id: pane.raw(),
        ..base_request(request, kind)
    })
}

fn encode_pane_bytes(
    request: &Request,
    kind: u32,
    pane: PaneId,
    data: &[u8],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(data)?;
    Ok(MuxRequest {
        pane_id: pane.raw(),
        ..base_request(request, kind)
    })
}

fn encode_raw_request(
    request: &Request,
    kind: u32,
    data: &[u8],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(data)?;
    Ok(base_request(request, kind))
}

fn encode_write_file(
    request: &Request,
    path: &[u8],
    data: &[u8],
    mode: multiplexer_engine::FileWriteMode,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_records(&[path, data])?;
    Ok(MuxRequest {
        mode: encode_file_write_mode(mode),
        ..base_request(request, REQUEST_WRITE_FILE)
    })
}

fn encode_client_bytes(
    request: &Request,
    client: ClientId,
    kind: ClientBytesKind,
    data: &[u8],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(data)?;
    Ok(MuxRequest {
        client_id: client.raw(),
        mode: encode_client_bytes_kind(kind),
        ..base_request(request, REQUEST_CLIENT_BYTES)
    })
}

fn encode_client_empty(
    request: &Request,
    kind: u32,
    client: ClientId,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    Ok(MuxRequest {
        client_id: client.raw(),
        ..base_request(request, kind)
    })
}

fn encode_client_raw(
    request: &Request,
    kind: u32,
    client: ClientId,
    data: &[u8],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(data)?;
    Ok(MuxRequest {
        client_id: client.raw(),
        ..base_request(request, kind)
    })
}

fn encode_exec_client(
    request: &Request,
    client: ClientId,
    command: &[u8],
    shell: &[u8],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_records(&[command, shell])?;
    Ok(MuxRequest {
        client_id: client.raw(),
        ..base_request(request, REQUEST_EXEC_CLIENT)
    })
}

fn encode_redraw_client(
    request: &Request,
    client: ClientId,
    scope: RedrawScope,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    Ok(MuxRequest {
        client_id: client.raw(),
        mode: encode_redraw_scope(scope),
        ..base_request(request, REQUEST_REDRAW_CLIENT)
    })
}

fn encode_report_pane_colours(
    request: &Request,
    client: ClientId,
    pane: PaneId,
    report: &[u8],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(report)?;
    Ok(MuxRequest {
        client_id: client.raw(),
        pane_id: pane.raw(),
        ..base_request(request, REQUEST_REPORT_PANE_COLOURS)
    })
}

fn encode_client_message(
    request: &Request,
    client: ClientId,
    message: &[u8],
    delay_ms: u32,
    ignore_keys: bool,
    ignore_styles: bool,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(message)?;
    let mut flags = 0_u32;
    if ignore_keys {
        flags |= REQ_FLAG_IGNORE_KEYS;
    }
    if ignore_styles {
        flags |= REQ_FLAG_IGNORE_STYLES;
    }
    Ok(MuxRequest {
        flags,
        client_id: client.raw(),
        delay_ms,
        ..base_request(request, REQUEST_CLIENT_MESSAGE)
    })
}

fn encode_prompt_opened(
    request: &Request,
    client: Option<ClientId>,
    pane: Option<PaneId>,
    freeze: PromptFreeze,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    let mut flags = 0_u32;
    let client_id = match client {
        Some(id) => {
            flags |= REQ_FLAG_HAS_CLIENT;
            id.raw()
        }
        None => 0,
    };
    let pane_id = match pane {
        Some(id) => {
            flags |= REQ_FLAG_HAS_PANE;
            id.raw()
        }
        None => 0,
    };
    Ok(MuxRequest {
        flags,
        pane_id,
        client_id,
        mode: encode_prompt_freeze(freeze),
        ..base_request(request, REQUEST_PROMPT_OPENED)
    })
}

fn encode_client_exit(
    request: &Request,
    kind: u32,
    client: ClientId,
    reason: ClientExitReason,
    present_flag: u32,
    payload: Option<&[u8]>,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    let (flags, bytes) = match payload {
        Some(slice) => (present_flag, slice),
        None => (0, &[][..]),
    };
    into.fill_bytes(bytes)?;
    Ok(MuxRequest {
        flags,
        client_id: client.raw(),
        mode: encode_client_exit_reason(reason),
        ..base_request(request, kind)
    })
}

fn encode_clipboard(
    request: &Request,
    client: Option<ClientId>,
    selection: &[u8],
    data: &[u8],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    let (mut flags, client_id) = match client {
        Some(id) => (REQ_FLAG_HAS_CLIENT, id.raw()),
        None => (0, 0),
    };
    if selection.is_empty() {
        into.fill_bytes(data)?;
    } else {
        flags |= REQ_FLAG_HAS_SELECTION;
        into.fill_records(&[selection, data])?;
    }
    Ok(MuxRequest {
        flags,
        client_id,
        ..base_request(request, REQUEST_SET_CLIPBOARD)
    })
}

struct StartPaneData<'a> {
    pane: PaneId,
    arguments: &'a [Vec<u8>],
    shell: &'a [u8],
    mode: PaneStartMode,
    directory: Option<&'a [u8]>,
    environment: &'a [(Vec<u8>, Vec<u8>)],
    width: u32,
    height: u32,
}

fn encode_start_pane(
    request: &Request,
    data: &StartPaneData<'_>,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    let argument_count = u32::try_from(data.arguments.len())
        .map_err(|_| Failure::too_large("argument count exceeds u32".to_owned()))?;
    let env_count = u32::try_from(data.environment.len())
        .map_err(|_| Failure::too_large("environment count exceeds u32".to_owned()))?;
    let mut records: Vec<&[u8]> = Vec::with_capacity(
        data.arguments.len()
            + 1
            + usize::from(data.directory.is_some())
            + data.environment.len() * 2,
    );
    for arg in data.arguments {
        records.push(arg.as_slice());
    }
    records.push(data.shell);
    let flags = if let Some(dir) = data.directory {
        records.push(dir);
        REQ_FLAG_HAS_DIRECTORY
    } else {
        0
    };
    for (name, value) in data.environment {
        records.push(name.as_slice());
        records.push(value.as_slice());
    }
    into.fill_records(&records)?;
    Ok(MuxRequest {
        flags,
        pane_id: data.pane.raw(),
        width: data.width,
        height: data.height,
        mode: encode_pane_start_mode(data.mode),
        argument_count,
        env_count,
        ..base_request(request, REQUEST_START_PANE)
    })
}

struct OpenPopupData<'a> {
    client: ClientId,
    arguments: &'a [Vec<u8>],
    shell: &'a [u8],
    mode: PaneStartMode,
    directory: Option<&'a [u8]>,
    environment: &'a [(Vec<u8>, Vec<u8>)],
    width: u32,
    height: u32,
}

fn encode_open_popup(
    request: &Request,
    data: &OpenPopupData<'_>,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    let argument_count = u32::try_from(data.arguments.len())
        .map_err(|_| Failure::too_large("argument count exceeds u32".to_owned()))?;
    let env_count = u32::try_from(data.environment.len())
        .map_err(|_| Failure::too_large("environment count exceeds u32".to_owned()))?;
    let mut records: Vec<&[u8]> = Vec::with_capacity(
        data.arguments.len()
            + 1
            + usize::from(data.directory.is_some())
            + data.environment.len() * 2,
    );
    for arg in data.arguments {
        records.push(arg.as_slice());
    }
    records.push(data.shell);
    let flags = if let Some(dir) = data.directory {
        records.push(dir);
        REQ_FLAG_HAS_DIRECTORY
    } else {
        0
    };
    for (name, value) in data.environment {
        records.push(name.as_slice());
        records.push(value.as_slice());
    }
    into.fill_records(&records)?;
    Ok(MuxRequest {
        flags,
        client_id: data.client.raw(),
        width: data.width,
        height: data.height,
        mode: encode_pane_start_mode(data.mode),
        argument_count,
        env_count,
        ..base_request(request, REQUEST_OPEN_POPUP)
    })
}

fn encode_resize_popup(
    request: &Request,
    client: ClientId,
    width: u32,
    height: u32,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    Ok(MuxRequest {
        client_id: client.raw(),
        width,
        height,
        ..base_request(request, REQUEST_RESIZE_POPUP)
    })
}

fn encode_lookup_account(
    request: &Request,
    kind: AccountKind,
    name: &[u8],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(name)?;
    let mode = match kind {
        AccountKind::User => ACCOUNT_USER,
        AccountKind::Group => ACCOUNT_GROUP,
    };
    Ok(MuxRequest {
        mode,
        ..base_request(request, REQUEST_LOOKUP_ACCOUNT)
    })
}

fn encode_lookup_account_names(
    request: &Request,
    queries: &[AccountIdQuery],
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    let argument_count = u32::try_from(queries.len())
        .map_err(|_| Failure::too_large("account name query count exceeds u32".to_owned()))?;
    let mut payload = Vec::with_capacity(queries.len().saturating_mul(8));
    for query in queries {
        let kind = match query.kind {
            AccountKind::User => ACCOUNT_USER,
            AccountKind::Group => ACCOUNT_GROUP,
        };
        payload.extend_from_slice(&kind.to_le_bytes());
        payload.extend_from_slice(&query.id.to_le_bytes());
    }
    into.fill_bytes(&payload)?;
    Ok(MuxRequest {
        argument_count,
        ..base_request(request, REQUEST_LOOKUP_ACCOUNT_NAMES)
    })
}

fn encode_query_terminals(
    request: &Request,
    client: Option<ClientId>,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    let (flags, client_id) = match client {
        Some(id) => (REQ_FLAG_HAS_CLIENT, id.raw()),
        None => (0, 0),
    };
    Ok(MuxRequest {
        flags,
        client_id,
        ..base_request(request, REQUEST_QUERY_TERMINALS)
    })
}

fn encode_cancel_request(
    request: &Request,
    kind: u32,
    target: RequestId,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    into.fill_bytes(&[])?;
    Ok(MuxRequest {
        target_request_id: target.raw(),
        ..base_request(request, kind)
    })
}

fn encode_run_job(
    request: &Request,
    command: &[u8],
    directory: Option<&[u8]>,
    environment: &[(Vec<u8>, Vec<u8>)],
    stderr: JobStderr,
    output_mode: JobOutputMode,
    into: ByteOut<'_>,
) -> Result<MuxRequest, Failure> {
    let env_count = u32::try_from(environment.len())
        .map_err(|_| Failure::too_large("environment count exceeds u32".to_owned()))?;
    let mut records: Vec<&[u8]> =
        Vec::with_capacity(1 + usize::from(directory.is_some()) + environment.len() * 2);
    records.push(command);
    let flags = if let Some(dir) = directory {
        records.push(dir);
        REQ_FLAG_HAS_DIRECTORY
    } else {
        0
    };
    let mode = match stderr {
        JobStderr::Discard => JOB_STDERR_DISCARD,
        JobStderr::Capture => JOB_STDERR_CAPTURE,
    };
    let job_output_mode = match output_mode {
        JobOutputMode::OnExit => JOB_OUTPUT_ON_EXIT,
        JobOutputMode::Stream => JOB_OUTPUT_STREAM,
    };
    for (name, value) in environment {
        records.push(name.as_slice());
        records.push(value.as_slice());
    }
    into.fill_records(&records)?;
    Ok(MuxRequest {
        flags,
        mode,
        env_count,
        job_output_mode,
        ..base_request(request, REQUEST_RUN_JOB)
    })
}

pub(crate) struct ByteOut<'call> {
    pub(crate) room: &'call mut [MaybeUninit<u8>],
    pub(crate) len: &'call mut MaybeUninit<usize>,
}

impl ByteOut<'_> {
    pub(crate) fn check_fit(&mut self, needed: usize) -> Result<(), Failure> {
        if needed > OUTPUT_BYTES_MAX {
            return Err(Failure::too_large(format!(
                "output of {needed} bytes exceeds {OUTPUT_BYTES_MAX} byte limit"
            )));
        }
        let size_bytes = self.room.len();
        if size_bytes < needed {
            self.len.write(needed);
            return Err(Failure::too_small());
        }
        Ok(())
    }

    pub(crate) fn write_checked(self, bytes: &[u8]) {
        let room = &mut self.room[..bytes.len()];
        room.write_copy_of_slice(bytes);
        self.len.write(bytes.len());
    }

    pub(crate) fn fill_bytes(mut self, bytes: &[u8]) -> Result<(), Failure> {
        self.check_fit(bytes.len())?;
        self.write_checked(bytes);
        Ok(())
    }

    pub(crate) fn fill_draw_text(
        mut self,
        draw: &multiplexer_engine::StatusDrawBuffer,
    ) -> Result<(), Failure> {
        let mut needed = 0_usize;
        for span in draw.span_views() {
            needed = needed
                .checked_add(span.text.len())
                .ok_or_else(|| Failure::too_large("status line text overflows usize".to_owned()))?;
        }
        self.check_fit(needed)?;
        let room = &mut self.room[..needed];
        let mut cursor = 0_usize;
        for span in draw.span_views() {
            let n = span.text.len();
            room[cursor..cursor + n].write_copy_of_slice(span.text);
            cursor += n;
        }
        assert_eq!(cursor, needed);
        self.len.write(needed);
        Ok(())
    }

    pub(crate) fn fill_draw_links(
        mut self,
        draw: &multiplexer_engine::StatusDrawBuffer,
    ) -> Result<(), Failure> {
        let mut needed = 0_usize;
        for span in draw.span_views() {
            if let Some(link) = span.link {
                needed = needed.checked_add(link.len()).ok_or_else(|| {
                    Failure::too_large("status line links overflow usize".to_owned())
                })?;
            }
        }
        self.check_fit(needed)?;
        let room = &mut self.room[..needed];
        let mut cursor = 0_usize;
        for span in draw.span_views() {
            if let Some(link) = span.link {
                let n = link.len();
                room[cursor..cursor + n].write_copy_of_slice(link);
                cursor += n;
            }
        }
        assert_eq!(cursor, needed);
        self.len.write(needed);
        Ok(())
    }

    pub(crate) fn fill_records(self, records: &[&[u8]]) -> Result<(), Failure> {
        let needed = encoded_records_size(records)?;
        let Some(room) = self.room.get_mut(..needed) else {
            self.len.write(needed);
            return Err(Failure::too_small());
        };
        let mut cursor = 0_usize;
        for record in records {
            let record_len = u32::try_from(record.len())
                .expect("record length validated by encoded_records_size");
            room[cursor..cursor + RECORD_HEADER_SIZE_BYTES]
                .write_copy_of_slice(&record_len.to_le_bytes());
            cursor += RECORD_HEADER_SIZE_BYTES;
            room[cursor..cursor + record.len()].write_copy_of_slice(record);
            cursor += record.len();
        }
        assert_eq!(cursor, needed);
        self.len.write(needed);
        Ok(())
    }

    pub(crate) fn fill_vec_records(self, records: &[Vec<u8>]) -> Result<(), Failure> {
        let mut needed = 0_usize;
        for record in records {
            if u32::try_from(record.len()).is_err() {
                return Err(Failure::too_large(format!(
                    "record of {} bytes exceeds u32 length prefix",
                    record.len()
                )));
            }
            needed = needed
                .checked_add(RECORD_HEADER_SIZE_BYTES)
                .and_then(|sum| sum.checked_add(record.len()))
                .ok_or_else(|| Failure::too_large("encoded records exceed usize".to_owned()))?;
        }
        if needed > OUTPUT_BYTES_MAX {
            return Err(Failure::too_large(format!(
                "encoded records of {needed} bytes exceed {OUTPUT_BYTES_MAX} byte limit"
            )));
        }
        let Some(room) = self.room.get_mut(..needed) else {
            self.len.write(needed);
            return Err(Failure::too_small());
        };
        let mut cursor = 0_usize;
        for record in records {
            let record_len = u32::try_from(record.len()).expect("record length validated above");
            room[cursor..cursor + RECORD_HEADER_SIZE_BYTES]
                .write_copy_of_slice(&record_len.to_le_bytes());
            cursor += RECORD_HEADER_SIZE_BYTES;
            room[cursor..cursor + record.len()].write_copy_of_slice(record);
            cursor += record.len();
        }
        assert_eq!(cursor, needed);
        self.len.write(needed);
        Ok(())
    }

    pub(crate) fn fill_differences(self, fixes: &[Difference]) -> Result<u32, Failure> {
        let slices: Vec<&[u8]> = fixes.iter().map(|fix| fix.quirk_id().as_bytes()).collect();
        self.fill_records(&slices)?;
        u32::try_from(fixes.len())
            .map_err(|_| Failure::too_large("fix count exceeds u32".to_owned()))
    }
}

fn encoded_records_size(records: &[&[u8]]) -> Result<usize, Failure> {
    let mut total = 0_usize;
    for record in records {
        if u32::try_from(record.len()).is_err() {
            return Err(Failure::too_large(format!(
                "record of {} bytes exceeds u32 length prefix",
                record.len()
            )));
        }
        total = total
            .checked_add(RECORD_HEADER_SIZE_BYTES)
            .and_then(|sum| sum.checked_add(record.len()))
            .ok_or_else(|| Failure::too_large("encoded records exceed usize".to_owned()))?;
    }
    if total > OUTPUT_BYTES_MAX {
        return Err(Failure::too_large(format!(
            "encoded records of {total} bytes exceed {OUTPUT_BYTES_MAX} byte limit"
        )));
    }
    Ok(total)
}

pub(crate) struct SliceOut<'call, T: Copy> {
    pub(crate) room: &'call mut [MaybeUninit<T>],
    pub(crate) len: &'call mut MaybeUninit<usize>,
}

impl<T: Copy> SliceOut<'_, T> {
    pub(crate) fn check_fit(&mut self, needed: usize) -> Result<(), Failure> {
        if self.room.len() < needed {
            self.len.write(needed);
            return Err(Failure::too_small());
        }
        Ok(())
    }

    pub(crate) fn fill_slice(mut self, items: &[T]) -> Result<(), Failure> {
        self.check_fit(items.len())?;
        self.room[..items.len()].write_copy_of_slice(items);
        self.len.write(items.len());
        Ok(())
    }

    pub(crate) fn fill_from_iter<I>(mut self, iter: I) -> Result<(), Failure>
    where
        I: ExactSizeIterator<Item = T>,
    {
        let needed = iter.len();
        self.check_fit(needed)?;
        let mut cursor = 0_usize;
        for item in iter {
            self.room[cursor].write(item);
            cursor += 1;
        }
        assert_eq!(cursor, needed);
        self.len.write(needed);
        Ok(())
    }
}

#[cfg(test)]
mod header_limits_tests {
    use std::collections::BTreeMap;

    use multiplexer_engine::{
        CELL_BYTES_MAX, STYLE_RANGE_USER_BYTES_MAX, TMUX_COMMIT, TMUX_VERSION,
        VIEW_MESSAGE_BYTES_MAX, VIEW_PANES_MAX, VIEW_STATUS_LINES_MAX,
    };

    use super::*;

    const EXPECTED_HEADER_LIMITS: &[(&str, u64)] = &[
        ("MUX_SESSIONS_MAX", SESSIONS_MAX as u64),
        ("MUX_WINDOWS_MAX", WINDOWS_MAX as u64),
        ("MUX_LINKS_MAX", LINKS_MAX as u64),
        ("MUX_PANES_MAX", PANES_MAX as u64),
        ("MUX_WINDOW_PANES_MAX", WINDOW_PANES_MAX as u64),
        ("MUX_CLIENTS_MAX", CLIENTS_MAX as u64),
        ("MUX_QUEUE_DEPTH_MAX", QUEUE_DEPTH_MAX as u64),
        ("MUX_ARGUMENTS_MAX", COMMAND_ARGUMENTS_MAX as u64),
        ("MUX_COMMAND_SIZE_BYTES_MAX", COMMAND_BYTES_MAX as u64),
        ("MUX_CALLER_PATH_BYTES_MAX", CALLER_PATH_BYTES_MAX as u64),
        ("MUX_OPTION_VALUE_BYTES_MAX", OPTION_VALUE_BYTES_MAX as u64),
        ("MUX_ENV_VARS_MAX", environment::VARIABLES_MAX as u64),
        ("MUX_ENV_NAME_BYTES_MAX", environment::NAME_BYTES_MAX as u64),
        (
            "MUX_ENV_VALUE_BYTES_MAX",
            environment::VALUE_BYTES_MAX as u64,
        ),
        (
            "MUX_ENV_TOTAL_BYTES_MAX",
            environment::TOTAL_BYTES_MAX as u64,
        ),
        ("MUX_NAME_BYTES_MAX", NAME_BYTES_MAX as u64),
        ("MUX_PANE_FACT_BYTES_MAX", PANE_FACT_BYTES_MAX as u64),
        ("MUX_REASON_SIZE_BYTES_MAX", REASON_SIZE_BYTES_MAX as u64),
        ("MUX_COMPLETION_BYTES_MAX", COMPLETION_BYTES_MAX as u64),
        ("MUX_CLIPBOARD_BYTES_MAX", COMPLETION_BYTES_MAX as u64),
        (
            "MUX_CLIPBOARD_SELECTION_BYTES_MAX",
            CLIPBOARD_SELECTION_BYTES_MAX as u64,
        ),
        ("MUX_GLOB_PATHS_MAX", GLOB_PATHS_MAX as u64),
        ("MUX_FORMAT_BYTES_MAX", FORMAT_BYTES_MAX as u64),
        ("MUX_OUTPUT_BYTES_MAX", OUTPUT_BYTES_MAX as u64),
        ("MUX_OUTPUT_REQUESTS_MAX", OUTPUT_REQUESTS_MAX as u64),
        (
            "MUX_OUTPUT_REQUESTS_TOTAL_MAX",
            OUTPUT_REQUESTS_TOTAL_MAX as u64,
        ),
        ("MUX_OUTPUT_REPLIES_MAX", OUTPUT_REPLIES_MAX as u64),
        ("MUX_OUTPUT_DIFFERENCES_MAX", OUTPUT_DIFFERENCES_MAX as u64),
        ("MUX_PENDING_REPLIES_MAX", PENDING_REPLIES_MAX as u64),
        ("MUX_PENDING_REQUESTS_MAX", PENDING_REQUESTS_MAX as u64),
        (
            "MUX_PENDING_REQUESTS_QUEUE_MAX",
            PENDING_REQUESTS_QUEUE_MAX as u64,
        ),
        ("MUX_PENDING_FIXES_MAX", PENDING_FIXES_MAX as u64),
        ("MUX_IN_FLIGHT_MAX", IN_FLIGHT_MAX as u64),
        ("MUX_BACKGROUND_JOBS_MAX", BACKGROUND_JOBS_MAX as u64),
        ("MUX_DEADLINES_MAX", DEADLINES_MAX as u64),
        ("MUX_PANE_MODES_MAX", PANE_MODES_MAX as u64),
        ("MUX_PANE_BASE_INDEX_MAX", PANE_BASE_INDEX_MAX as u64),
        ("MUX_WINDOW_INDEX_MAX", WINDOW_INDEX_MAX as u64),
        ("MUX_WINDOW_SIZE_MAX", WINDOW_SIZE_MAX as u64),
        ("MUX_PANE_SIZE_MIN", PANE_SIZE_MIN as u64),
        (
            "MUX_WINDOW_FLOATING_PANES_MAX",
            WINDOW_FLOATING_PANES_MAX as u64,
        ),
        ("MUX_LAYOUT_DEPTH_MAX", LAYOUT_DEPTH_MAX as u64),
        ("MUX_SOURCE_DEPTH_MAX", SOURCE_DEPTH_MAX as u64),
        ("MUX_PROMPT_BYTES_MAX", prompt::PROMPT_BYTES_MAX as u64),
        ("MUX_PROMPT_LABEL_BYTES_MAX", prompt::LABEL_BYTES_MAX as u64),
        (
            "MUX_PROMPT_HISTORY_ENTRIES_MAX",
            prompt::HISTORY_ENTRIES_MAX as u64,
        ),
        (
            "MUX_PROMPT_COMPLETION_CANDIDATES_MAX",
            prompt::COMPLETION_CANDIDATES_MAX as u64,
        ),
        ("MUX_PROMPT_STEPS_MAX", prompt::PROMPT_STEPS_MAX as u64),
        ("MUX_TREE_ITEMS_MAX", tree::ITEMS_MAX as u64),
        ("MUX_TREE_DEPTH_MAX", tree::DEPTH_MAX as u64),
        ("MUX_TREE_FILTER_BYTES_MAX", tree::FILTER_BYTES_MAX as u64),
        ("MUX_TREE_SEARCH_BYTES_MAX", tree::SEARCH_BYTES_MAX as u64),
        (
            "MUX_TREE_ITEM_NAME_BYTES_MAX",
            tree::ITEM_NAME_BYTES_MAX as u64,
        ),
        (
            "MUX_TREE_ITEM_TEXT_BYTES_MAX",
            tree::ITEM_TEXT_BYTES_MAX as u64,
        ),
        ("MUX_STATUS_WIDTH_MAX", STATUS_WIDTH_MAX as u64),
        ("MUX_STATUS_INPUT_BYTES_MAX", STATUS_INPUT_BYTES_MAX as u64),
        ("MUX_STATUS_SPANS_MAX", STATUS_SPANS_MAX as u64),
        ("MUX_STATUS_RANGES_MAX", STATUS_RANGES_MAX as u64),
        ("MUX_STATUS_LINKS_MAX", STATUS_LINKS_MAX as u64),
        ("MUX_STATUS_LINKS_BYTES_MAX", STATUS_LINKS_BYTES_MAX as u64),
        ("MUX_STYLE_TOKEN_BYTES_MAX", STYLE_TOKEN_BYTES_MAX as u64),
        ("MUX_STYLE_LINK_BYTES_MAX", STYLE_LINK_BYTES_MAX as u64),
        ("MUX_FORMAT_LOOP_LIMIT", FORMAT_LOOP_LIMIT as u64),
        ("MUX_FORMAT_MAX_WIDTH", FORMAT_MAX_WIDTH as u64),
        ("MUX_FORMAT_MAX_REPEAT", FORMAT_MAX_REPEAT as u64),
        ("MUX_FORMAT_STEP_LIMIT", FORMAT_STEP_LIMIT as u64),
        (
            "MUX_FORMAT_OUTPUT_BYTES_MAX",
            FORMAT_OUTPUT_BYTES_MAX as u64,
        ),
        ("MUX_BUFFERS_MAX", buffers::BUFFERS_MAX as u64),
        ("MUX_BUFFER_BYTES_MAX", buffers::BUFFER_BYTES_MAX as u64),
        (
            "MUX_BUFFERS_TOTAL_BYTES_MAX",
            buffers::TOTAL_BYTES_MAX as u64,
        ),
        ("MUX_BUFFER_NAME_BYTES_MAX", buffers::NAME_BYTES_MAX as u64),
        ("MUX_KEY_TABLES_MAX", keys::TABLES_MAX as u64),
        (
            "MUX_KEY_BINDINGS_PER_TABLE_MAX",
            keys::BINDINGS_PER_TABLE_MAX as u64,
        ),
        (
            "MUX_KEY_TABLE_NAME_BYTES_MAX",
            keys::TABLE_NAME_BYTES_MAX as u64,
        ),
        ("MUX_JOB_OUTPUT_LINES_MAX", JOB_OUTPUT_LINES_MAX as u64),
        ("MUX_JOB_OUTPUT_BYTES_MAX", JOB_OUTPUT_BYTES_MAX as u64),
        ("MUX_WAIT_CHANNELS_MAX", WAIT_CHANNELS_MAX as u64),
        ("MUX_HOOK_DEPTH_MAX", HOOK_DEPTH_MAX as u64),
        (
            "MUX_CONTROL_SUBSCRIPTIONS_MAX",
            CONTROL_SUBSCRIPTIONS_MAX as u64,
        ),
        ("MUX_CAPTURE_BYTES_MAX", CAPTURE_BYTES_MAX as u64),
        ("MUX_FORMAT_FACT_ROUNDS_MAX", FORMAT_FACT_ROUNDS_MAX as u64),
        ("MUX_PANE_FACT_QUERIES_MAX", PANE_FACT_QUERIES_MAX as u64),
        ("MUX_PANE_FACT_CACHE_MAX", PANE_FACT_CACHE_MAX as u64),
        (
            "MUX_PANE_FACTS_TOTAL_BYTES_MAX",
            PANE_FACTS_TOTAL_BYTES_MAX as u64,
        ),
        (
            "MUX_PANE_SEARCH_PATTERN_BYTES_MAX",
            PANE_SEARCH_PATTERN_BYTES_MAX as u64,
        ),
        ("MUX_ACCOUNT_NAME_BYTES_MAX", ACCOUNT_NAME_BYTES_MAX as u64),
        ("MUX_HOST_REPORT_BYTES_MAX", HOST_REPORT_BYTES_MAX as u64),
        (
            "MUX_TEMP_FILE_PATH_BYTES_MAX",
            TEMP_FILE_PATH_BYTES_MAX as u64,
        ),
        ("MUX_EDITOR_FILE_BYTES_MAX", EDITOR_FILE_BYTES_MAX as u64),
        ("MUX_ACTIVE_EDITORS_MAX", ACTIVE_EDITORS_MAX as u64),
        (
            "MUX_ACTIVE_TREE_REBUILDS_MAX",
            ACTIVE_TREE_REBUILDS_MAX as u64,
        ),
        ("MUX_POPUP_TITLE_BYTES_MAX", POPUP_TITLE_BYTES_MAX as u64),
        ("MUX_SERVER_ACL_ENTRIES_MAX", SERVER_ACL_ENTRIES_MAX as u64),
        ("MUX_FORMAT_JOBS_MAX", FORMAT_JOBS_MAX as u64),
        (
            "MUX_FORMAT_JOB_COMMAND_BYTES_MAX",
            FORMAT_JOB_COMMAND_BYTES_MAX as u64,
        ),
        (
            "MUX_FORMAT_JOB_LINE_BYTES_MAX",
            FORMAT_JOB_LINE_BYTES_MAX as u64,
        ),
        (
            "MUX_FORMAT_JOB_OUTPUT_BYTES_MAX",
            FORMAT_JOB_OUTPUT_BYTES_MAX as u64,
        ),
        (
            "MUX_FORMAT_JOBS_TOTAL_BYTES_MAX",
            FORMAT_JOBS_TOTAL_BYTES_MAX as u64,
        ),
        (
            "MUX_CURSOR_CHARACTER_BYTES_MAX",
            CURSOR_CHARACTER_BYTES_MAX as u64,
        ),
        ("MUX_PANE_TABS_MAX", PANE_TABS_MAX as u64),
        ("MUX_VIEW_STATUS_LINES_MAX", VIEW_STATUS_LINES_MAX as u64),
        ("MUX_VIEW_PANES_MAX", VIEW_PANES_MAX as u64),
        ("MUX_VIEW_RUNS_MAX", VIEW_RUNS_MAX as u64),
        ("MUX_VIEW_MESSAGE_BYTES_MAX", VIEW_MESSAGE_BYTES_MAX as u64),
        (
            "MUX_RANGE_USER_BYTES_MAX",
            STYLE_RANGE_USER_BYTES_MAX as u64,
        ),
        ("MUX_CELL_BYTES_MAX", CELL_BYTES_MAX as u64),
    ];

    #[test]
    fn header_limit_macros_match_rust_constants() {
        let header = include_str!("../include/multiplexer.h");
        let mut parsed = BTreeMap::new();
        for line in header.lines() {
            let trimmed = line.trim();
            let Some(rest) = trimmed.strip_prefix("#define ") else {
                continue;
            };
            let mut parts = rest.split_whitespace();
            let Some(name) = parts.next() else {
                continue;
            };
            let Some(raw_val) = parts.next() else {
                continue;
            };
            if !name.starts_with("MUX_") || name.contains('(') || parts.next().is_some() {
                continue;
            }
            let Some(digits) = raw_val.strip_suffix('u') else {
                continue;
            };
            let Ok(value) = digits.parse::<u64>() else {
                continue;
            };
            assert!(
                parsed.insert(name, value).is_none(),
                "duplicate header limit macro {name}"
            );
        }
        assert_eq!(parsed.len(), EXPECTED_HEADER_LIMITS.len());
        for &(name, expected) in EXPECTED_HEADER_LIMITS {
            let actual = parsed
                .remove(name)
                .unwrap_or_else(|| panic!("missing header limit macro {name}"));
            assert_eq!(actual, expected, "header limit mismatch for {name}");
        }
        assert!(
            parsed.is_empty(),
            "unchecked header limit macros: {parsed:?}"
        );
    }

    #[test]
    fn header_upstream_macros_match_rust_constants() {
        let header = include_str!("../include/multiplexer.h");
        let defined: Vec<&str> = header
            .lines()
            .filter(|line| line.starts_with("#define MUX_TMUX_"))
            .collect();
        assert_eq!(
            defined,
            [
                format!("#define MUX_TMUX_VERSION \"{TMUX_VERSION}\""),
                format!("#define MUX_TMUX_COMMIT \"{TMUX_COMMIT}\""),
            ]
        );
    }
}
