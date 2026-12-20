use std::fmt;

pub use multiplexer_input::{
    MouseButton, MouseEncoding, MouseEventKind, MouseModifiers, PaneMouseModes, RawMouseEvent,
};
pub use multiplexer_modes::copy::{Action as CopyAction, Settings as CopySettings};
use multiplexer_state::{ClientId, PaneId, SessionId, keys::PaneKeyModes};
pub use multiplexer_text::{
    colour::Colour,
    key::{KeyCode, KeyParse},
};

/// Identifier assigned to each submitted command, formatted as `cmd#N`.
///
/// Command ids come from a 32-bit counter starting at `0` and are never
/// reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct CommandId(pub(crate) u32);

impl CommandId {
    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cmd#{}", self.0)
    }
}

/// Identifier assigned to each [`Request`] emitted by the engine, formatted as
/// `req#N`.
///
/// Request ids come from a 64-bit counter starting at `0` and are never
/// reused, so a late [`Input::Completion`] cannot match a newer request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct RequestId(pub(crate) u64);

impl RequestId {
    pub const fn raw(self) -> u64 {
        self.0
    }
}

pub(crate) fn allocate_request_id(next_request_id: &mut u64) -> RequestId {
    let id = *next_request_id;
    assert!(
        id < u64::MAX,
        "request id counter reached limit: next={id}, max={}",
        u64::MAX
    );
    *next_request_id = id + 1;
    RequestId(id)
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "req#{}", self.0)
    }
}

/// Recorded deliberate difference from tmux, identified by a static id.
///
/// Appears in [`Output::differences`] and [`Engine::expand_format_into`] when
/// the engine enforces an explicit limit or applies a fixed tmux quirk.
///
/// [`Engine::expand_format_into`]: crate::Engine::expand_format_into
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Difference(&'static str);

impl Difference {
    pub const fn new(quirk_id: &'static str) -> Self {
        Self(quirk_id)
    }

    pub const fn quirk_id(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Working directory, home directory, and environment of a command caller.
///
/// Passed on [`Input::Command`] and [`Input::CommandText`]. Every slice is raw
/// bytes with no assumption of UTF-8.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caller<'a> {
    pub directory: Option<&'a [u8]>,
    pub home: Option<&'a [u8]>,
    /// Caller environment variables as `(name, value)` byte-slice pairs.
    ///
    /// For a command line sent with no client, a `TMUX_PANE` naming a pane
    /// stands for the pane the command was run in: targets that leave out the
    /// session use the best session holding that pane's window, and the
    /// current client is picked from that session.
    pub environment: &'a [(&'a [u8], &'a [u8])],
}

impl Caller<'_> {
    pub const fn empty() -> Self {
        Self {
            directory: None,
            home: None,
            environment: &[],
        }
    }
}

/// OS peer identity supplied when a client connects via
/// [`Input::ClientConnected`].
///
/// Checked against `server-access` rules and the owner uid configured in
/// [`HostInfo`].
///
/// [`HostInfo`]: crate::HostInfo
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientPeer<'a> {
    /// The host vouches that this connection belongs to the server owner.
    ServerOwner,
    /// OS credentials read from the peer socket; `user` is capped at
    /// [`ACCOUNT_NAME_BYTES_MAX`] bytes.
    Credentials {
        uid: u32,
        gid: Option<u32>,
        user: Option<&'a [u8]>,
    },
    /// Credentials could not be read; refused with `access not allowed`.
    Unknown,
}

/// Terminal mode update pushed from a popup's terminal via
/// [`Input::PopupFact`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PopupFact {
    KeyModes(PaneKeyModes),
    MouseModes(PaneMouseModes),
}

/// Whether an OS account lookup asks for a user or a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AccountKind {
    User,
    Group,
}

/// One OS user or group id to resolve in [`RequestKind::LookupAccountNames`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountIdQuery {
    pub kind: AccountKind,
    pub id: u32,
}

/// Numeric id and name returned for [`RequestKind::LookupAccount`].
///
/// `name` is capped at [`ACCOUNT_NAME_BYTES_MAX`] bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResolvedAccount<'a> {
    pub id: u32,
    pub name: &'a [u8],
}

/// Result of checking whether a path is executable for
/// [`RequestKind::CheckExecutable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExecutableCheck {
    Executable,
    NotExecutable,
}

/// Protocol spoken by a connected client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientKind {
    /// Interactive terminal client that draws from [`ClientViewBuffer`].
    ///
    /// [`ClientViewBuffer`]: crate::ClientViewBuffer
    Terminal,
    /// Control-mode client (`tmux -C`) driven by guard lines and
    /// notifications.
    Control,
}

/// Bitmask of terminal capabilities reported by a connecting client.
///
/// Drives `#{client_termfeatures}`, UTF-8 sanitization, RGB colour output, and
/// OSC 52 clipboard emission.
///
/// ```
/// use multiplexer_engine::TerminalFeatures;
///
/// let features = TerminalFeatures::UTF8.union(TerminalFeatures::RGB);
/// assert_eq!(features.bits(), 0x11);
/// assert!(features.contains(TerminalFeatures::UTF8));
/// assert!(!features.contains(TerminalFeatures::CLIPBOARD));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct TerminalFeatures(u32);

impl TerminalFeatures {
    pub const NONE: Self = Self(0);
    /// Terminal accepts UTF-8; when unset, output for this client is
    /// sanitized.
    pub const UTF8: Self = Self(1 << 0);
    /// Terminal supports OSC 52 clipboard writes (`clipboard`).
    pub const CLIPBOARD: Self = Self(1 << 1);
    /// Terminal supports extended keys (`extkeys`).
    pub const EXTENDED_KEYS: Self = Self(1 << 2);
    /// Terminal reports focus in and focus out events (`focus`).
    pub const FOCUS_EVENTS: Self = Self(1 << 3);
    /// Terminal supports 24-bit true colour (`RGB`).
    pub const RGB: Self = Self(1 << 4);
    /// Terminal supports OSC 8 hyperlinks (`hyperlinks`).
    pub const HYPERLINKS: Self = Self(1 << 5);
    /// Terminal supports mode 2026 synchronized output (`sync`).
    pub const SYNC_OUTPUT: Self = Self(1 << 6);

    /// Builds a feature set from raw bits, masking off unknown flags.
    pub const fn from_bits_truncate(bits: u32) -> Self {
        Self(bits & 0x7f)
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// How a pane or popup child process terminated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneExitStatus {
    /// Process exited normally with this exit code.
    Exited(i32),
    /// Process was terminated by this signal number.
    Signaled(i32),
}

/// Whether a pane terminal is showing its normal or alternate screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlternateScreen {
    Normal,
    Alternate,
}

/// Light or dark colour theme reported by a client terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientTheme {
    Light,
    Dark,
}

/// Shell integration mark (OSC 133) emitted by a program inside a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneShellMark {
    /// Shell prompt started; fires `pane-shell-prompt` hooks.
    Prompt,
    /// Command started; fires `pane-command-started` hooks.
    CommandStarted,
    /// Command finished; fires `pane-command-finished` hooks (`None` defaults
    /// to status `0`).
    CommandFinished { exit_status: Option<i32> },
}

/// Cursor shape of a pane terminal (`#{cursor_shape}`).
///
/// Renders as `default`, `block`, `underline`, or `bar`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorShape {
    #[default]
    Default,
    Block,
    Underline,
    Bar,
}

impl CursorShape {
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Default => b"default",
            Self::Block => b"block",
            Self::Underline => b"underline",
            Self::Bar => b"bar",
        }
    }
}

/// Cursor position, visibility, shape, and saved alternate-screen coordinates
/// for a pane.
///
/// Defaults to `(0, 0)`, visible, and `saved_x` / `saved_y` set to `u32::MAX`
/// (unset). New empty panes start with `visible = false`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneCursor {
    pub x: u32,
    pub y: u32,
    pub visible: bool,
    /// Saved column for `#{alternate_saved_x}`, or `u32::MAX` when unset.
    pub saved_x: u32,
    /// Saved row for `#{alternate_saved_y}`, or `u32::MAX` when unset.
    pub saved_y: u32,
    pub blinking: bool,
    /// Whether the terminal explicitly set blinking, shown in
    /// `#{pane_private_modes}`.
    pub blinking_set: bool,
    /// Very-visible cursor flag (`#{cursor_very_visible}`).
    pub very_visible: bool,
    pub shape: CursorShape,
    pub colour: Option<Colour>,
}

impl Default for PaneCursor {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            visible: true,
            saved_x: u32::MAX,
            saved_y: u32::MAX,
            blinking: false,
            blinking_set: false,
            very_visible: false,
            shape: CursorShape::Default,
            colour: None,
        }
    }
}

/// Scrollback counters and copy-mode scroll position pushed for a pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PaneHistory {
    /// Lines currently in scrollback (`#{history_size}`).
    pub size: u32,
    /// Lines scrolled up from the bottom in copy mode (`#{scroll_position}`).
    pub copy_offset: u32,
    /// Scrollback line count of the active copy-mode snapshot.
    pub copy_size: u32,
    /// Whether the host renderer is currently scrolled in copy mode.
    pub in_copy: bool,
    /// Estimated scrollback memory in bytes (`#{history_bytes}`).
    pub bytes: u64,
    /// Cumulative lines added to history (`#{history_added}`).
    pub added: u32,
    /// Cumulative lines evicted from history (`#{history_collected}`).
    pub collected: u32,
    /// Monotonic history generation counter (`#{history_generation}`).
    pub generation: u32,
}

/// State reported by OSC 9;4 progress-bar sequences (`#{pane_pb_state}`).
///
/// Renders as `hidden`, `normal`, `error`, `indeterminate`, or `paused`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProgressBarState {
    #[default]
    Hidden,
    Normal,
    Error,
    Indeterminate,
    Paused,
}

impl ProgressBarState {
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Hidden => b"hidden",
            Self::Normal => b"normal",
            Self::Error => b"error",
            Self::Indeterminate => b"indeterminate",
            Self::Paused => b"paused",
        }
    }
}

/// OSC 9;4 progress-bar state and percentage pushed for a pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PaneProgressBar {
    pub state: ProgressBarState,
    pub progress: u32,
}

/// Terminal mode flags pushed for a pane.
///
/// Defaults to all flags `false` except `wrap: true`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneTerminalModes {
    pub focus_events: bool,
    pub theme_updates: bool,
    pub insert: bool,
    pub origin: bool,
    pub wrap: bool,
    pub synchronized_output: bool,
}

impl Default for PaneTerminalModes {
    fn default() -> Self {
        Self {
            focus_events: false,
            theme_updates: false,
            insert: false,
            origin: false,
            wrap: true,
            synchronized_output: false,
        }
    }
}

/// Default foreground and background colours pushed for a pane (`#{pane_fg}`,
/// `#{pane_bg}`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneColours {
    pub fg: Colour,
    pub bg: Colour,
}

impl Default for PaneColours {
    fn default() -> Self {
        Self {
            fg: Colour::DEFAULT,
            bg: Colour::DEFAULT,
        }
    }
}

/// Top and bottom rows of a pane's scroll region (`#{scroll_region_upper}`,
/// `#{scroll_region_lower}`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PaneScrollRegion {
    pub upper: u32,
    pub lower: u32,
}

/// Output generation counter and unseen-changes flag pushed for a pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PaneOutput {
    /// Monotonic output generation (`#{pane_output_generation}`).
    pub generation: u64,
    /// Whether output arrived while the pane was in a mode
    /// (`#{pane_unseen_changes}`).
    pub unseen_changes: bool,
}

/// Slowly changing terminal state pushed by the host via [`Input::PaneFact`].
///
/// Byte-slice variants (`Title`, `WorkingDirectory`, `CurrentCommand`,
/// `SearchString`, `Path`, `Tty`) are capped at [`PANE_FACT_BYTES_MAX`] bytes;
/// `CursorCharacter` is capped at [`CURSOR_CHARACTER_BYTES_MAX`] bytes; `Tabs`
/// is capped at [`PANE_TABS_MAX`] stops and stored sorted and deduplicated.
/// Resizing a pane resets custom `ScrollRegion` and `Tabs` to defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneFact<'a> {
    /// Pane title (`#{pane_title}`); fires `pane-title-changed` hooks.
    Title(&'a [u8]),
    /// Current working directory (`#{pane_current_path}`).
    WorkingDirectory(&'a [u8]),
    /// Foreground command name (`#{pane_current_command}`).
    CurrentCommand(&'a [u8]),
    /// Foreground process id (`#{pane_pid}`).
    CurrentPid(u32),
    AlternateScreen(AlternateScreen),
    KeyModes(PaneKeyModes),
    MouseModes(PaneMouseModes),
    Cursor(PaneCursor),
    /// Grapheme under the cursor (`#{cursor_character}`), up to
    /// [`CURSOR_CHARACTER_BYTES_MAX`] bytes.
    CursorCharacter(Option<&'a [u8]>),
    History(PaneHistory),
    TerminalModes(PaneTerminalModes),
    Colours(PaneColours),
    ScrollRegion(PaneScrollRegion),
    Output(PaneOutput),
    /// Last copy-mode search string (`#{pane_search_string}`).
    SearchString(&'a [u8]),
    /// Tab-stop columns (`#{pane_tabs}`), up to [`PANE_TABS_MAX`] stops.
    Tabs(&'a [u32]),
    /// OSC 7 path (`#{pane_path}`).
    Path(&'a [u8]),
    ProgressBar(PaneProgressBar),
    /// PTY device path (`#{pane_tty}`).
    Tty(&'a [u8]),
}

/// Which screen buffer [`RequestKind::CapturePane`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureScreen {
    Main,
    /// Alternate screen (`capture-pane -a`).
    Alternate,
    /// Active copy-mode or view-mode screen (`capture-pane -M`).
    Mode,
}

/// Whether [`RequestKind::CapturePane`] captures cell text or OSC 8 hyperlinks
/// (`-H`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureContent {
    Text,
    Hyperlinks,
}

/// Whether [`RequestKind::CapturePane`] includes ANSI escape sequences (`-e`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureSequences {
    Plain,
    Include,
}

/// Whether [`RequestKind::CapturePane`] octal-escapes non-printable bytes
/// (`-C`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureEscape {
    Raw,
    Octal,
}

/// Whether [`RequestKind::CapturePane`] prefixes lines with line numbers
/// (`-L`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureLineNumbers {
    Omit,
    Include,
}

/// Whether [`RequestKind::CapturePane`] prefixes lines with grid line flags
/// (`-F`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureLineFlags {
    Omit,
    Include,
}

/// Whether [`RequestKind::CapturePane`] prefixes lines with timestamps (`-I`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureLineTime {
    Omit,
    Include,
}

/// Whether [`RequestKind::CapturePane`] joins wrapped lines (`-J`) or breaks
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureWrappedLines {
    Break,
    Join,
}

/// Whether [`RequestKind::CapturePane`] includes trailing empty cells or omits
/// them (`-T`, `-J`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureEmptyCells {
    Include,
    Omit,
}

/// Whether [`RequestKind::CapturePane`] trims or preserves trailing spaces
/// (`-N`, `-J`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureTrailingSpaces {
    Trim,
    Preserve,
}

/// Start or end line bound for [`PaneCaptureSource::History`] (`-S`, `-E`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureLineBound {
    /// First visible line (`0`), default for `-S`.
    VisibleTop,
    /// Last visible line, default for `-E` and `-E -`.
    VisibleBottom,
    /// Earliest line in scrollback (`-S -`).
    HistoryTop,
    /// Explicit line index; negative values count into scrollback above `0`.
    Line(i32),
}

/// What [`RequestKind::CapturePane`] asks the host to capture from a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneCaptureSource {
    /// Raw screen grid dump (`capture-pane -R`).
    Grid,
    /// Unprocessed bytes waiting for a sequence (`capture-pane -P`).
    Pending { escape: CaptureEscape },
    /// Lines from the screen and scrollback with decoded `capture-pane` flags.
    History {
        screen: CaptureScreen,
        content: CaptureContent,
        start: CaptureLineBound,
        end: CaptureLineBound,
        sequences: CaptureSequences,
        escape: CaptureEscape,
        line_numbers: CaptureLineNumbers,
        line_flags: CaptureLineFlags,
        line_time: CaptureLineTime,
        wrapped_lines: CaptureWrappedLines,
        empty_cells: CaptureEmptyCells,
        trailing_spaces: CaptureTrailingSpaces,
    },
}

/// Result returned in [`CompletionOutcome::PaneCaptured`].
///
/// `Bytes` is capped at [`CAPTURE_BYTES_MAX`] bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneCaptureResult<'a> {
    Bytes(&'a [u8]),
    /// The pane had no alternate screen for a `capture-pane -a` request.
    NoAlternateScreen,
}

/// Whether [`RequestKind::ClearPaneHistory`] also clears stored hyperlinks
/// (`-H`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClearHyperlinks {
    Keep,
    Clear,
}

/// Which pane I/O streams [`RequestKind::OpenPanePipe`] connects to the pipe
/// command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PipeDirection {
    /// Pane output to the pipe command (`pipe-pane -O`, the default).
    Output,
    /// Pipe command output to the pane's input (`pipe-pane -I`).
    Input,
    /// Both directions (`pipe-pane -I -O`).
    InputOutput,
}

/// Pattern syntax for a [`PaneFactQueryKind::PaneSearch`] query.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaneSearchMatch {
    Glob,
    Regex,
}

/// Case sensitivity for a [`PaneFactQueryKind::PaneSearch`] query.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaneSearchCase {
    Sensitive,
    Insensitive,
}

/// Which pane screen a mouse-position fact query reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MouseFactScreen {
    /// The pane's normal or alternate terminal screen.
    Main,
    /// The pane's active copy-mode or view-mode screen.
    Mode,
}

/// One of the five on-demand pane facts queried via
/// [`RequestKind::QueryPaneFacts`].
///
/// Coordinates `x` and `y` are 0-based pane-relative cell positions.
/// `PaneSearch::pattern` is capped at [`PANE_SEARCH_PATTERN_BYTES_MAX`] bytes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaneFactQueryKind {
    /// Total bytes in scrollback and visible screen (`#{history_all_bytes}`).
    HistoryAllBytes,
    /// Word under `(x, y)` (`#{mouse_word}`).
    MouseWord {
        x: u32,
        y: u32,
        screen: MouseFactScreen,
    },
    /// Full text of row `y` (`#{mouse_line}`).
    MouseLine { y: u32, screen: MouseFactScreen },
    /// OSC 8 hyperlink URI at `(x, y)` (`#{mouse_hyperlink}`).
    MouseHyperlink {
        x: u32,
        y: u32,
        screen: MouseFactScreen,
    },
    /// Search pane contents for `pattern` (`#{C:...}`, `find-window -C`).
    PaneSearch {
        pattern: Vec<u8>,
        matching: PaneSearchMatch,
        case: PaneSearchCase,
    },
}

impl PaneFactQueryKind {
    pub fn as_ref(&self) -> PaneFactQueryKindRef<'_> {
        match self {
            Self::HistoryAllBytes => PaneFactQueryKindRef::HistoryAllBytes,
            Self::MouseWord { x, y, screen } => PaneFactQueryKindRef::MouseWord {
                x: *x,
                y: *y,
                screen: *screen,
            },
            Self::MouseLine { y, screen } => PaneFactQueryKindRef::MouseLine {
                y: *y,
                screen: *screen,
            },
            Self::MouseHyperlink { x, y, screen } => PaneFactQueryKindRef::MouseHyperlink {
                x: *x,
                y: *y,
                screen: *screen,
            },
            Self::PaneSearch {
                pattern,
                matching,
                case,
            } => PaneFactQueryKindRef::PaneSearch {
                pattern: pattern.as_slice(),
                matching: *matching,
                case: *case,
            },
        }
    }
}

/// Owned on-demand fact query for a specific pane.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneFactQuery {
    pub pane: PaneId,
    pub kind: PaneFactQueryKind,
}

impl PaneFactQuery {
    pub fn as_ref(&self) -> PaneFactQueryRef<'_> {
        PaneFactQueryRef {
            pane: self.pane,
            kind: self.kind.as_ref(),
        }
    }
}

/// Borrowed form of [`PaneFactQueryKind`], used in [`PaneFactAnswer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaneFactQueryKindRef<'a> {
    HistoryAllBytes,
    MouseWord {
        x: u32,
        y: u32,
        screen: MouseFactScreen,
    },
    MouseLine {
        y: u32,
        screen: MouseFactScreen,
    },
    MouseHyperlink {
        x: u32,
        y: u32,
        screen: MouseFactScreen,
    },
    PaneSearch {
        pattern: &'a [u8],
        matching: PaneSearchMatch,
        case: PaneSearchCase,
    },
}

impl PaneFactQueryKindRef<'_> {
    pub fn to_owned(self) -> PaneFactQueryKind {
        match self {
            Self::HistoryAllBytes => PaneFactQueryKind::HistoryAllBytes,
            Self::MouseWord { x, y, screen } => PaneFactQueryKind::MouseWord { x, y, screen },
            Self::MouseLine { y, screen } => PaneFactQueryKind::MouseLine { y, screen },
            Self::MouseHyperlink { x, y, screen } => {
                PaneFactQueryKind::MouseHyperlink { x, y, screen }
            }
            Self::PaneSearch {
                pattern,
                matching,
                case,
            } => PaneFactQueryKind::PaneSearch {
                pattern: pattern.to_vec(),
                matching,
                case,
            },
        }
    }
}

/// Borrowed form of [`PaneFactQuery`], paired with a value in
/// [`PaneFactAnswer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneFactQueryRef<'a> {
    pub pane: PaneId,
    pub kind: PaneFactQueryKindRef<'a>,
}

impl PaneFactQueryRef<'_> {
    pub fn to_owned(self) -> PaneFactQuery {
        PaneFactQuery {
            pane: self.pane,
            kind: self.kind.to_owned(),
        }
    }
}

/// Value supplied by the host for one [`PaneFactQueryRef`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneFactAnswerValue<'a> {
    /// The fact is unavailable or empty.
    Missing,
    /// Byte answer for `HistoryAllBytes`, `MouseWord`, `MouseLine`, or
    /// `MouseHyperlink`.
    Bytes(&'a [u8]),
    /// Result of `PaneSearch`: 0-based matched row, or `None` if no match.
    Search { matched_row: Option<u32> },
}

/// One host answer to an on-demand pane fact query.
///
/// Passed in [`CompletionOutcome::PaneFacts`] and the `*_with_facts` methods
/// on [`Engine`]. Total pattern and answer bytes per batch are capped at
/// [`PANE_FACTS_TOTAL_BYTES_MAX`].
///
/// [`Engine`]: crate::Engine
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneFactAnswer<'a> {
    pub query: PaneFactQueryRef<'a>,
    pub value: PaneFactAnswerValue<'a>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ResolvedFactValue {
    Missing,
    Bytes(Vec<u8>),
    Search { matched_row: Option<u32> },
}

impl ResolvedFactValue {
    pub(crate) fn from_answer(value: PaneFactAnswerValue<'_>) -> Self {
        match value {
            PaneFactAnswerValue::Missing => Self::Missing,
            PaneFactAnswerValue::Bytes(bytes) => Self::Bytes(bytes.to_vec()),
            PaneFactAnswerValue::Search { matched_row } => Self::Search { matched_row },
        }
    }

    pub(crate) fn as_answer(&self) -> PaneFactAnswerValue<'_> {
        match self {
            Self::Missing => PaneFactAnswerValue::Missing,
            Self::Bytes(bytes) => PaneFactAnswerValue::Bytes(bytes.as_slice()),
            Self::Search { matched_row } => PaneFactAnswerValue::Search {
                matched_row: *matched_row,
            },
        }
    }
}

/// One command, event, pushed fact, completion, or timer wake-up passed to
/// [`Engine::submit`].
///
/// Client input events (`KeyInput`, `Mouse`, `ClientFocus`, and
/// `ClientThemeChanged`) always produce at least one unindexed [`Reply`] in
/// the same `submit` call.
///
/// [`Engine::submit`]: crate::Engine::submit
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input<'a> {
    /// Run a command given as an argument vector.
    ///
    /// Capped at [`COMMAND_ARGUMENTS_MAX`] arguments and [`COMMAND_BYTES_MAX`]
    /// total bytes. Pass `client: None` for CLI commands or startup config
    /// (between [`Engine::begin_startup_config`] and
    /// [`Engine::finish_startup_config`]).
    ///
    /// [`COMMAND_ARGUMENTS_MAX`]: crate::COMMAND_ARGUMENTS_MAX
    /// [`COMMAND_BYTES_MAX`]: crate::COMMAND_BYTES_MAX
    /// [`Engine::begin_startup_config`]: crate::Engine::begin_startup_config
    /// [`Engine::finish_startup_config`]: crate::Engine::finish_startup_config
    Command {
        client: Option<ClientId>,
        caller: Caller<'a>,
        arguments: &'a [&'a [u8]],
    },
    /// Parse and run tmux command text, capped at [`COMMAND_BYTES_MAX`] bytes.
    ///
    /// [`COMMAND_BYTES_MAX`]: crate::COMMAND_BYTES_MAX
    CommandText {
        client: Option<ClientId>,
        caller: Caller<'a>,
        text: &'a [u8],
    },
    /// Deliver the host's result for a waiting [`Request`] whose
    /// [`RequestKind::needs_completion`] is `true`.
    ///
    /// `outcome` must match the waiting request's kind (or be
    /// [`CompletionOutcome::Failed`]); a mismatched kind returns an error
    /// reply and leaves the request waiting.
    Completion {
        request: RequestId,
        outcome: CompletionOutcome<'a>,
    },
    /// Register a new client connection.
    ///
    /// Replies with [`ReplyKind::ClientConnected`] on success or
    /// [`ReplyKind::Error`] if refused (for example `access not allowed` or
    /// client limit reached). A refused connection never becomes a client.
    ClientConnected {
        name: &'a [u8],
        tty: &'a [u8],
        kind: ClientKind,
        session: Option<SessionId>,
        width: u32,
        height: u32,
        features: TerminalFeatures,
        peer: ClientPeer<'a>,
    },
    /// Attach a connected client to `session`.
    ClientAttached {
        client: ClientId,
        session: SessionId,
    },
    /// Report a new terminal size in cells for `client`.
    ClientResized {
        client: ClientId,
        width: u32,
        height: u32,
    },
    /// Resume a terminal client after the host handles a suspension or lock.
    /// Resuming an active client succeeds without requesting another redraw.
    ClientResumed { client: ClientId },
    /// Report that a client's transport closed on its own.
    ///
    /// Do not send this after the engine emits [`RequestKind::DetachClient`]
    /// or [`RequestKind::EndClient`]; the engine has already removed the
    /// client in those cases.
    ClientDisconnected { client: ClientId },
    /// Deliver one decoded key press from `client`.
    KeyInput { client: ClientId, key: KeyCode },
    /// Deliver one mouse event from `client`.
    Mouse {
        client: ClientId,
        event: RawMouseEvent,
    },
    /// Report that `client` gained or lost terminal focus.
    ClientFocus { client: ClientId, focused: bool },
    /// Report that `client` switched between light and dark colour themes.
    ClientThemeChanged {
        client: ClientId,
        theme: ClientTheme,
    },
    /// Report that `pane`'s process exited, after draining any active pipe
    /// output.
    PaneExited {
        pane: PaneId,
        status: PaneExitStatus,
    },
    /// Report output on `pane` at `last_output_ms`.
    ///
    /// Throttle to at most once per pane per host tick; this path allocates
    /// nothing with monitors off or already flagged.
    PaneActivity { pane: PaneId, last_output_ms: u64 },
    /// Report a bell byte (`0x07`) on `pane` at `last_output_ms`.
    ///
    /// Throttle like [`Input::PaneActivity`].
    PaneBell { pane: PaneId, last_output_ms: u64 },
    /// Push updated terminal emulator state for `pane`.
    PaneFact { pane: PaneId, fact: PaneFact<'a> },
    /// Deliver an OSC 52 clipboard write emitted by a program inside `pane`.
    ///
    /// `selection` is capped at [`CLIPBOARD_SELECTION_BYTES_MAX`] bytes.
    PaneSetClipboard {
        pane: PaneId,
        selection: &'a [u8],
        data: &'a [u8],
    },
    /// Deliver an OSC 133 shell integration mark from `pane`.
    PaneShellMark { pane: PaneId, mark: PaneShellMark },
    /// Report that an open `pipe-pane` child closed on its own.
    PanePipeClosed { pane: PaneId },
    /// Report that the process inside `client`'s open popup exited.
    PopupExited {
        client: ClientId,
        status: PaneExitStatus,
    },
    /// Push updated key or mouse modes from `client`'s open popup terminal.
    PopupFact { client: ClientId, fact: PopupFact },
    /// Fire a named external event hook.
    Event { name: &'a [u8] },
    /// Deliver a chunk of output from a streaming `#(...)`
    /// [`RequestKind::RunJob`].
    ///
    /// Each chunk is capped at [`FORMAT_JOB_OUTPUT_BYTES_MAX`] bytes.
    JobOutput { request: RequestId, data: &'a [u8] },
    /// Wake the engine when the host clock reaches [`Engine::deadline`].
    ///
    /// [`Engine::deadline`]: crate::Engine::deadline
    Deadline,
}

/// Host result for a [`Request`] that requires completion.
///
/// Pass inside [`Input::Completion`] with the original [`Request::id`]. Each
/// waiting [`RequestKind`] expects its paired variant below, or
/// [`CompletionOutcome::Failed`]. Sending a mismatched variant returns an
/// error reply and leaves the request waiting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompletionOutcome<'a> {
    /// Completes [`RequestKind::StartPane`] with the spawned child pid.
    ///
    /// If the engine does not install the pane (its window closed or its
    /// client left while the host was spawning), the same step emits
    /// [`RequestKind::ClosePane`] for it.
    Started { pid: u32 },
    /// Completes [`RequestKind::RunJob`] with exit status and buffered output
    /// (or final tail for [`JobOutputMode::Stream`]).
    JobFinished { status: i32, output: &'a [u8] },
    /// Completes [`RequestKind::ReadFile`].
    FileRead { contents: &'a [u8] },
    /// Completes [`RequestKind::WriteFile`].
    FileWritten,
    /// Completes [`RequestKind::GlobPaths`] with matching paths.
    GlobMatched { paths: &'a [&'a [u8]] },
    /// Completes [`RequestKind::CopyModeAction`].
    CopyModeDone {
        /// Whether the action exited copy mode in the host.
        exited: bool,
        /// Selected bytes to store in a paste buffer and optionally copy via
        /// OSC 52.
        copied: Option<&'a [u8]>,
        /// Shell command to launch for a copy-pipe action.
        pipe_command: Option<&'a [u8]>,
    },
    /// Completes [`RequestKind::CapturePane`].
    PaneCaptured { result: PaneCaptureResult<'a> },
    /// Completes [`RequestKind::ClearPaneHistory`]; push updated
    /// [`PaneFact::History`] before completing.
    PaneHistoryCleared,
    /// Completes [`RequestKind::TrimPaneHistory`]; push updated
    /// [`PaneFact::History`] before completing.
    PaneHistoryTrimmed,
    /// Completes [`RequestKind::OpenPanePipe`] with the pipe child pid.
    PipeOpened { pid: u32 },
    /// Completes [`RequestKind::FeedPaneInput`] once client stdin reaches EOF.
    PaneInputFinished,
    /// Completes [`RequestKind::QueryPaneFacts`]; bounded by
    /// [`PANE_FACT_CACHE_MAX`] and [`PANE_FACTS_TOTAL_BYTES_MAX`].
    PaneFacts { answers: &'a [PaneFactAnswer<'a>] },
    /// Completes [`RequestKind::OpenPopup`].
    PopupOpened,
    /// Completes [`RequestKind::CreateTempFile`]; `path` is capped at
    /// [`TEMP_FILE_PATH_BYTES_MAX`] bytes.
    TempFileCreated { path: &'a [u8] },
    /// Completes [`RequestKind::LookupAccount`], or `None` if not found.
    AccountResolved {
        account: Option<ResolvedAccount<'a>>,
    },
    /// Completes [`RequestKind::LookupAccountNames`], one entry per query in
    /// order (`None` prints `unknown`).
    AccountNamesResolved { names: &'a [Option<&'a [u8]>] },
    /// Completes [`RequestKind::QueryTerminals`], capped at
    /// [`HOST_REPORT_BYTES_MAX`] bytes.
    TerminalsReport { text: &'a [u8] },
    /// Completes [`RequestKind::QueryJobs`], capped at
    /// [`HOST_REPORT_BYTES_MAX`] bytes.
    JobsReport { text: &'a [u8] },
    /// Completes [`RequestKind::CheckExecutable`].
    ExecutableChecked { executable: ExecutableCheck },
    /// Fails any waiting request with a host error message.
    Failed { reason: &'a [u8] },
}

/// Whether [`RequestKind::WriteFile`] truncates or appends to the target file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileWriteMode {
    Truncate,
    Append,
}

/// Whether [`RequestKind::RunJob`] discards stderr or merges it into captured
/// output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum JobStderr {
    #[default]
    Discard,
    Capture,
}

/// How the host delivers output from [`RequestKind::RunJob`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum JobOutputMode {
    /// Buffer all output and send it once in
    /// [`CompletionOutcome::JobFinished`].
    #[default]
    OnExit,
    /// Stream chunks via [`Input::JobOutput`] as they arrive, then send any
    /// remaining tail in [`CompletionOutcome::JobFinished`].
    Stream,
}

/// Framing class for bytes sent by [`RequestKind::ClientBytes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientBytesKind {
    /// One control-mode line without its trailing `\n`; append `\n` when
    /// writing to the client transport.
    Control,
    /// Raw bytes written directly to a terminal client (such as a `0x07`
    /// bell).
    Reply,
}

/// How much of a client's screen needs redrawing on
/// [`RequestKind::RedrawClient`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RedrawScope {
    /// Redraw panes, borders, overlays, and status lines.
    All,
    /// Redraw status lines only.
    Status,
}

/// Whether [`RequestKind::PromptOpened`] freezes status-line updates while the
/// prompt is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptFreeze {
    /// Freeze status updates (default for `command-prompt` and
    /// `confirm-before`).
    Freeze,
    /// Keep updating status lines (`command-prompt -C` or `-i`).
    NoFreeze,
}

/// Reason reported when a client detaches or exits.
///
/// Matches tmux's `client_exitreason` enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientExitReason {
    None,
    /// Client detached (`detached`).
    Detached,
    /// Client detached with SIGHUP (`detached and SIGHUP`).
    DetachedHup,
    /// Client lost its TTY (`lost tty`).
    LostTty,
    /// Client was terminated (`terminated`).
    Terminated,
    /// Server connection was lost (`server exited unexpectedly`).
    LostServer,
    /// Client exited normally (`exited`).
    Exited,
    /// Server shut down (`server exited`).
    ServerExited,
    /// Custom message supplied in [`RequestKind::EndClient`].
    MessageProvided,
}

/// One host-side action requested by the engine.
///
/// Execute requests in the order they appear in [`Output::requests`]. If
/// `kind.needs_completion()` is `true`, send [`Input::Completion`] with
/// `request: id`; otherwise perform the side effect without completing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: RequestId,
    pub kind: RequestKind,
}

/// How the host executes the command in [`RequestKind::StartPane`] or
/// [`RequestKind::OpenPopup`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneStartMode {
    /// Start `shell` as a login shell (`argv[0]` prefixed with `-`).
    LoginShell,
    /// Run `shell -c <arguments[0]>`.
    ShellCommand,
    /// Execute `arguments` directly without a shell wrapper (`execvp`).
    Direct,
}

/// What the engine asks the host to do.
///
/// 19 variants wait for a matching [`Input::Completion`] (see
/// [`RequestKind::needs_completion`]); the remaining 26 are fire-and-forget.
/// For `StartPane`, `RunJob`, and `OpenPopup`, if `directory` is `Some`,
/// change into it and set `PWD` in the child environment to that directory,
/// overriding any inherited or `-e` `PWD`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestKind {
    /// Spawn a pane PTY and process; completes with
    /// [`CompletionOutcome::Started`] or [`CompletionOutcome::Failed`].
    ///
    /// Complete it even after the client that asked has left.
    StartPane {
        pane: PaneId,
        arguments: Vec<Vec<u8>>,
        shell: Vec<u8>,
        mode: PaneStartMode,
        directory: Option<Vec<u8>>,
        environment: Vec<(Vec<u8>, Vec<u8>)>,
        width: u32,
        height: u32,
    },
    /// Resize a pane's PTY (`TIOCSWINSZ`) and terminal grid.
    ResizePane {
        pane: PaneId,
        width: u32,
        height: u32,
    },
    /// Write raw bytes to a pane's PTY master.
    WritePane { pane: PaneId, data: Vec<u8> },
    /// Reset a pane's terminal emulator state.
    ResetPane { pane: PaneId },
    /// Close a pane's PTY and tear down its process.
    ClosePane { pane: PaneId },
    /// Run `/bin/sh -c <command>`; completes with
    /// [`CompletionOutcome::JobFinished`] (after any [`Input::JobOutput`]
    /// chunks in [`JobOutputMode::Stream`]) or [`CompletionOutcome::Failed`].
    RunJob {
        command: Vec<u8>,
        directory: Option<Vec<u8>>,
        environment: Vec<(Vec<u8>, Vec<u8>)>,
        stderr: JobStderr,
        output_mode: JobOutputMode,
    },
    /// Stop a running [`RequestKind::RunJob`]; send no further
    /// [`Input::JobOutput`] or completion for it.
    CancelJob { request: RequestId },
    /// Read file bytes from `path`; completes with
    /// [`CompletionOutcome::FileRead`] or [`CompletionOutcome::Failed`].
    ReadFile { path: Vec<u8> },
    /// Write `data` to `path` using `mode`; completes with
    /// [`CompletionOutcome::FileWritten`] or [`CompletionOutcome::Failed`].
    WriteFile {
        path: Vec<u8>,
        data: Vec<u8>,
        mode: FileWriteMode,
    },
    /// Expand glob `pattern` on the filesystem; completes with
    /// [`CompletionOutcome::GlobMatched`] or [`CompletionOutcome::Failed`].
    GlobPaths { pattern: Vec<u8> },
    /// Append one line of text to a pane's view-mode buffer.
    PaneViewLine { pane: PaneId, line: Vec<u8> },
    /// Deliver control-mode or reply bytes to `client`.
    ///
    /// For [`ClientBytesKind::Control`], `data` holds one line without its
    /// trailing `\n`; append `\n` when writing to the transport.
    ClientBytes {
        client: ClientId,
        kind: ClientBytesKind,
        data: Vec<u8>,
    },
    /// Detach and close `client`'s transport after delivering preceding
    /// `ClientBytes`.
    ///
    /// The engine has already removed `client`; do not send
    /// [`Input::ClientDisconnected`] afterward.
    DetachClient {
        client: ClientId,
        reason: ClientExitReason,
        session: Option<Vec<u8>>,
    },
    /// Suspend `client`'s TTY (`SIGTSTP`).
    SuspendClient { client: ClientId },
    /// Run the lock `command` on `client`.
    LockClient { client: ClientId, command: Vec<u8> },
    /// Replace `client` by executing `command` with `shell`; followed by
    /// [`RequestKind::DetachClient`].
    ExecClient {
        client: ClientId,
        command: Vec<u8>,
        shell: Vec<u8>,
    },
    /// Rebuild and repaint `client`'s view for `scope` via
    /// [`Engine::build_client_view_with_output`][view].
    ///
    /// Sent for what the engine changes by itself: a timer, a mode's rows, a
    /// job's output. A command that changes the view (`split-window`,
    /// `select-pane`) sends none, so rebuild views after every
    /// [`Engine::submit`](crate::Engine::submit).
    ///
    /// [view]: crate::Engine::build_client_view_with_output
    RedrawClient {
        client: ClientId,
        scope: RedrawScope,
    },
    /// Request clipboard contents from `client`'s terminal
    /// (`refresh-client -l`).
    QueryClipboard { client: ClientId },
    /// Re-query `client`'s terminal colour palette.
    QueryTerminalColours { client: ClientId },
    /// Deliver a pane colour report from `refresh-client -r` to `client`.
    ReportPaneColours {
        client: ClientId,
        pane: PaneId,
        report: Vec<u8>,
    },
    /// Display a status-bar message on `client` for `delay_ms` milliseconds
    /// (`0` keeps it until dismissed).
    ClientMessage {
        client: ClientId,
        message: Vec<u8>,
        delay_ms: u32,
        ignore_keys: bool,
        ignore_styles: bool,
    },
    /// Notify the host that a client or pane prompt opened.
    PromptOpened {
        client: Option<ClientId>,
        pane: Option<PaneId>,
        freeze: PromptFreeze,
    },
    /// Terminate and close `client`'s transport after delivering preceding
    /// `ClientBytes`.
    ///
    /// The engine has already removed `client`; do not send
    /// [`Input::ClientDisconnected`] afterward.
    EndClient {
        client: ClientId,
        reason: ClientExitReason,
        message: Option<Vec<u8>>,
    },
    /// Write `data` to the OSC 52 clipboard for `client` (or all capable
    /// clients when `None`), preserving `selection`.
    SetClipboard {
        client: Option<ClientId>,
        selection: Vec<u8>,
        data: Vec<u8>,
    },
    /// Apply a decoded copy-mode `action` to `pane`'s screen and scrollback
    /// (reading from `source_pane`); completes with
    /// [`CompletionOutcome::CopyModeDone`] or [`CompletionOutcome::Failed`].
    CopyModeAction {
        pane: PaneId,
        source_pane: PaneId,
        action: CopyAction,
        settings: CopySettings,
        repeat_count: u32,
    },
    /// Capture `pane`'s screen, pending bytes, or history; completes with
    /// [`CompletionOutcome::PaneCaptured`] or [`CompletionOutcome::Failed`].
    CapturePane {
        pane: PaneId,
        source: PaneCaptureSource,
    },
    /// Clear `pane`'s scrollback (and hyperlinks if requested); completes with
    /// [`CompletionOutcome::PaneHistoryCleared`] or
    /// [`CompletionOutcome::Failed`].
    ClearPaneHistory {
        pane: PaneId,
        hyperlinks: ClearHyperlinks,
    },
    /// Start a `pipe-pane` command wired in `direction`; completes with
    /// [`CompletionOutcome::PipeOpened`] or [`CompletionOutcome::Failed`].
    OpenPanePipe {
        pane: PaneId,
        command: Vec<u8>,
        direction: PipeDirection,
    },
    /// Close `pane`'s active pipe.
    ClosePanePipe { pane: PaneId },
    /// Trim `pane`'s scrollback to the current `history-limit`; completes with
    /// [`CompletionOutcome::PaneHistoryTrimmed`] or
    /// [`CompletionOutcome::Failed`].
    TrimPaneHistory { pane: PaneId },
    /// Stream `client`'s (or the CLI caller's) stdin into an empty pane;
    /// completes with [`CompletionOutcome::PaneInputFinished`] or
    /// [`CompletionOutcome::Failed`].
    FeedPaneInput {
        pane: PaneId,
        client: Option<ClientId>,
    },
    /// Stop an active [`RequestKind::FeedPaneInput`] after its target pane
    /// closed.
    CancelPaneInput { request: RequestId },
    /// Compute a batch of on-demand pane facts; completes with
    /// [`CompletionOutcome::PaneFacts`] or [`CompletionOutcome::Failed`].
    QueryPaneFacts { queries: Vec<PaneFactQuery> },
    /// Spawn a popup terminal and process for `client`; completes with
    /// [`CompletionOutcome::PopupOpened`] or [`CompletionOutcome::Failed`].
    OpenPopup {
        client: ClientId,
        arguments: Vec<Vec<u8>>,
        shell: Vec<u8>,
        mode: PaneStartMode,
        directory: Option<Vec<u8>>,
        environment: Vec<(Vec<u8>, Vec<u8>)>,
        width: u32,
        height: u32,
    },
    /// Resize `client`'s popup PTY and terminal grid.
    ResizePopup {
        client: ClientId,
        width: u32,
        height: u32,
    },
    /// Write raw bytes to `client`'s popup PTY master.
    WritePopup { client: ClientId, data: Vec<u8> },
    /// Close `client`'s popup PTY and tear down its process.
    ClosePopup { client: ClientId },
    /// Create a temporary file initialized with `contents`; completes with
    /// [`CompletionOutcome::TempFileCreated`] or
    /// [`CompletionOutcome::Failed`].
    CreateTempFile { contents: Vec<u8> },
    /// Delete the file at `path`.
    RemoveFile { path: Vec<u8> },
    /// Resolve an OS user or group `name`; completes with
    /// [`CompletionOutcome::AccountResolved`] or
    /// [`CompletionOutcome::Failed`].
    LookupAccount { kind: AccountKind, name: Vec<u8> },
    /// Resolve a batch of OS user or group ids (`server-access -l`); completes
    /// with [`CompletionOutcome::AccountNamesResolved`] or
    /// [`CompletionOutcome::Failed`].
    LookupAccountNames { queries: Vec<AccountIdQuery> },
    /// Produce host terminal summary text (`show-messages -T`); completes with
    /// [`CompletionOutcome::TerminalsReport`] or
    /// [`CompletionOutcome::Failed`].
    QueryTerminals { client: Option<ClientId> },
    /// Produce host job summary text (`show-messages -J`); completes with
    /// [`CompletionOutcome::JobsReport`] or [`CompletionOutcome::Failed`].
    QueryJobs,
    /// Check whether `path` is executable (`access(path, X_OK)`); completes
    /// with [`CompletionOutcome::ExecutableChecked`] or
    /// [`CompletionOutcome::Failed`].
    CheckExecutable { path: Vec<u8> },
    /// Shut down the host server loop (`kill-server`).
    StopServer,
}

impl RequestKind {
    /// Returns `true` if the engine expects an [`Input::Completion`] for this
    /// request.
    ///
    /// The 19 waited request kinds return `true`; the other 26 are
    /// fire-and-forget and must not be completed.
    pub const fn needs_completion(&self) -> bool {
        match self {
            Self::StartPane { .. }
            | Self::RunJob { .. }
            | Self::ReadFile { .. }
            | Self::WriteFile { .. }
            | Self::GlobPaths { .. }
            | Self::CopyModeAction { .. }
            | Self::CapturePane { .. }
            | Self::ClearPaneHistory { .. }
            | Self::OpenPanePipe { .. }
            | Self::TrimPaneHistory { .. }
            | Self::FeedPaneInput { .. }
            | Self::QueryPaneFacts { .. }
            | Self::OpenPopup { .. }
            | Self::CreateTempFile { .. }
            | Self::LookupAccount { .. }
            | Self::LookupAccountNames { .. }
            | Self::QueryTerminals { .. }
            | Self::QueryJobs
            | Self::CheckExecutable { .. } => true,
            Self::ResizePane { .. }
            | Self::WritePane { .. }
            | Self::ResetPane { .. }
            | Self::ClosePane { .. }
            | Self::PaneViewLine { .. }
            | Self::ClientBytes { .. }
            | Self::DetachClient { .. }
            | Self::SuspendClient { .. }
            | Self::LockClient { .. }
            | Self::ExecClient { .. }
            | Self::RedrawClient { .. }
            | Self::QueryClipboard { .. }
            | Self::QueryTerminalColours { .. }
            | Self::ReportPaneColours { .. }
            | Self::ClientMessage { .. }
            | Self::PromptOpened { .. }
            | Self::EndClient { .. }
            | Self::SetClipboard { .. }
            | Self::CancelJob { .. }
            | Self::ClosePanePipe { .. }
            | Self::CancelPaneInput { .. }
            | Self::ResizePopup { .. }
            | Self::WritePopup { .. }
            | Self::ClosePopup { .. }
            | Self::RemoveFile { .. }
            | Self::StopServer => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum RequestPush {
    Placed,
    Dropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestRoom {
    Ordinary,
    ClientEnd,
}

#[derive(Clone, Debug)]
pub(crate) struct StagedRequest {
    pub(crate) room: RequestRoom,
    pub(crate) kind: RequestKind,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct StagedRequests {
    entries: Vec<StagedRequest>,
    ordinary_count: usize,
    client_end_count: usize,
    dropped: u32,
}

impl StagedRequests {
    pub(crate) const fn new() -> Self {
        Self {
            entries: Vec::new(),
            ordinary_count: 0,
            client_end_count: 0,
            dropped: 0,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.ordinary_count = 0;
        self.client_end_count = 0;
        self.dropped = 0;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.dropped == 0
    }

    pub(crate) fn push_ordinary(&mut self, kind: RequestKind) {
        if self.ordinary_count >= OUTPUT_REQUESTS_MAX {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        self.ordinary_count += 1;
        self.entries.push(StagedRequest {
            room: RequestRoom::Ordinary,
            kind,
        });
    }

    pub(crate) fn push_client_end(&mut self, kind: RequestKind) {
        if self.client_end_count >= OUTPUT_CLIENT_END_RESERVE_MAX {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        self.client_end_count += 1;
        self.entries.push(StagedRequest {
            room: RequestRoom::ClientEnd,
            kind,
        });
    }

    pub(crate) const fn take_dropped(&mut self) -> u32 {
        let dropped = self.dropped;
        self.dropped = 0;
        dropped
    }

    pub(crate) fn drain(&mut self) -> std::vec::Drain<'_, StagedRequest> {
        self.ordinary_count = 0;
        self.client_end_count = 0;
        self.entries.drain(..)
    }
}

/// One reply produced by [`Engine::submit`] or
/// [`Engine::finish_startup_config`].
///
/// `command` is `Some` for replies tied to an [`Input::Command`] or
/// [`Input::CommandText`], and `None` for unindexed replies from client
/// connect, input events, async completions, or startup config errors.
///
/// [`Engine::submit`]: crate::Engine::submit
/// [`Engine::finish_startup_config`]: crate::Engine::finish_startup_config
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub command: Option<CommandId>,
    pub kind: ReplyKind,
}

/// Payload of a [`Reply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplyKind {
    /// Command or event succeeded with zero or more output lines (without
    /// trailing `\n`).
    Ok { lines: Vec<Vec<u8>> },
    /// Command succeeded with raw unsplit bytes (such as `show-buffer`,
    /// `save-buffer -`, or `capture-pane -p`).
    OkRaw { data: Vec<u8> },
    /// Command or input failed with a tmux error message.
    Error { message: Vec<u8> },
    /// Command finished with output lines and a non-zero exit status.
    ExitStatus { lines: Vec<Vec<u8>>, status: u32 },
    /// Command or flag form is not built yet.
    NotBuilt { reason: &'static str },
    /// [`Input::ClientConnected`] succeeded and assigned this [`ClientId`].
    ClientConnected { client: ClientId },
}

impl ReplyKind {
    fn limit_error(&self) -> Option<Vec<u8>> {
        let (lines, payload_bytes) = match self {
            Self::Ok { lines } | Self::ExitStatus { lines, .. } => {
                (lines.len(), lines.iter().map(Vec::len).sum())
            }
            Self::OkRaw { data } => (0, data.len()),
            Self::Error { message } => (0, message.len()),
            Self::NotBuilt { .. } | Self::ClientConnected { .. } => (0, 0),
        };
        if lines > REPLY_LINES_MAX {
            return Some(format!("reply has too many lines (max {REPLY_LINES_MAX})").into_bytes());
        }
        if payload_bytes > REPLY_BYTES_MAX {
            return Some(format!("reply too large (max {REPLY_BYTES_MAX} bytes)").into_bytes());
        }
        None
    }
}

/// Maximum [`Reply`] entries one [`Output`] batch holds (`65_536`).
pub const OUTPUT_REPLIES_MAX: usize = 65_536;
/// Maximum lines one [`Reply`] carries (`65_536`).
pub const REPLY_LINES_MAX: usize = 65_536;
/// Maximum payload bytes one [`Reply`] carries, summed over its lines
/// (`16 MiB`).
///
/// A reply past this or [`REPLY_LINES_MAX`] is replaced by a
/// [`ReplyKind::Error`] for the same command.
pub const REPLY_BYTES_MAX: usize = 16 * 1024 * 1024;
/// Maximum ordinary [`Request`] entries one [`Output`] batch holds (`65_536`).
pub const OUTPUT_REQUESTS_MAX: usize = 65_536;
/// Reserved control-guard closing lines per client in one [`Output`] (`1`).
pub const OUTPUT_GUARD_ENDS_PER_CLIENT: usize = 1;
/// Reserved [`Output`] slots for closing open control guards (`256`).
pub const OUTPUT_GUARD_END_RESERVE_MAX: usize =
    (multiplexer_state::CLIENTS_MAX as usize) * OUTPUT_GUARD_ENDS_PER_CLIENT;
/// Reserved teardown requests per client in one [`Output`] (`3`).
pub const OUTPUT_CLIENT_END_REQUESTS_PER_CLIENT: usize = 3;
/// Reserved [`Output`] slots for client teardown requests (`768`).
pub const OUTPUT_CLIENT_END_RESERVE_MAX: usize =
    (multiplexer_state::CLIENTS_MAX as usize) * OUTPUT_CLIENT_END_REQUESTS_PER_CLIENT;
/// Maximum total [`Request`] entries in one [`Output`], reserves included
/// (`66_560`).
pub const OUTPUT_REQUESTS_TOTAL_MAX: usize =
    OUTPUT_REQUESTS_MAX + OUTPUT_GUARD_END_RESERVE_MAX + OUTPUT_CLIENT_END_RESERVE_MAX;
/// Maximum [`Difference`] records one [`Output`] batch holds (`4_096`).
pub const OUTPUT_DIFFERENCES_MAX: usize = 4_096;
/// Maximum bytes accepted in [`PaneCaptureResult::Bytes`] (`16 MiB`).
pub const CAPTURE_BYTES_MAX: usize = 16_777_216;
/// Maximum on-demand [`RequestKind::QueryPaneFacts`] rounds per command
/// (`16`).
pub const FORMAT_FACT_ROUNDS_MAX: u32 = 16;
/// Maximum queries in one [`RequestKind::QueryPaneFacts`] batch (`256`).
pub const PANE_FACT_QUERIES_MAX: usize = multiplexer_format::NEEDED_FACTS_MAX as usize;
/// Maximum cached on-demand pane facts per command or view call (`1_024`).
pub const PANE_FACT_CACHE_MAX: usize = 1_024;
/// Maximum combined pattern and answer bytes per pane-fact batch or cache
/// (`1 MiB`).
pub const PANE_FACTS_TOTAL_BYTES_MAX: usize = 1_048_576;
/// Maximum bytes in one pushed byte-slice [`PaneFact`] (`65_536`).
pub const PANE_FACT_BYTES_MAX: usize = 65_536;
/// Maximum bytes in [`PaneFact::CursorCharacter`] (`64`).
pub const CURSOR_CHARACTER_BYTES_MAX: usize = 64;
/// Maximum tab stops in [`PaneFact::Tabs`] (`10_000`).
pub const PANE_TABS_MAX: usize = 10_000;
/// Maximum bytes in one [`PaneFactQueryKind::PaneSearch`] pattern (`4_096`).
pub const PANE_SEARCH_PATTERN_BYTES_MAX: usize = 4_096;
/// Maximum bytes in a peer or resolved OS account name (`1_024`).
pub const ACCOUNT_NAME_BYTES_MAX: usize = 1_024;
/// Maximum bytes in [`CompletionOutcome::TerminalsReport`] or
/// [`CompletionOutcome::JobsReport`] (`1 MiB`).
pub const HOST_REPORT_BYTES_MAX: usize = 1_048_576;
/// Maximum bytes in [`CompletionOutcome::TempFileCreated`] (`4_096`).
pub const TEMP_FILE_PATH_BYTES_MAX: usize = 4_096;
/// Maximum bytes read back from a chooser external editor file (`16 MiB`).
pub const EDITOR_FILE_BYTES_MAX: usize = 16_777_216;
/// Maximum concurrent chooser external editor sessions (`256`).
pub const ACTIVE_EDITORS_MAX: usize = 256;
/// Maximum concurrent async fact evaluations and deferred chooser rebuilds
/// (`256`).
pub const ACTIVE_TREE_REBUILDS_MAX: usize = 256;
/// Maximum bytes in a popup title (`65_536`).
pub const POPUP_TITLE_BYTES_MAX: usize = 65_536;
/// Maximum `server-access` ACL entries and [`RequestKind::LookupAccountNames`]
/// queries (`1_024`).
pub const SERVER_ACL_ENTRIES_MAX: usize = 1_024;
/// Maximum bytes in one streaming [`Input::JobOutput`] chunk or completion
/// tail (`65_536`).
pub const FORMAT_JOB_OUTPUT_BYTES_MAX: usize = 65_536;
/// Maximum bytes in an OSC 52 selection parameter (`1_024`).
pub const CLIPBOARD_SELECTION_BYTES_MAX: usize = 1_024;
pub(crate) const DIFF_OUTPUT_LIMIT: &str = "limit.engine.output";
pub(crate) const OUTPUT_REQUEST_LIMIT_TEXT: &str = "output request limit reached";
pub(crate) const OUTPUT_REQUEST_LIMIT_MESSAGE: &[u8] = OUTPUT_REQUEST_LIMIT_TEXT.as_bytes();

const _: () = assert!(OUTPUT_REPLIES_MAX > 0);
const _: () = assert!(OUTPUT_REQUESTS_MAX > 0);
const _: () = assert!(OUTPUT_GUARD_ENDS_PER_CLIENT == 1);
const _: () = assert!(OUTPUT_GUARD_END_RESERVE_MAX > 0);
const _: () = assert!(
    OUTPUT_GUARD_END_RESERVE_MAX
        == (multiplexer_state::CLIENTS_MAX as usize) * OUTPUT_GUARD_ENDS_PER_CLIENT
);
const _: () = assert!(OUTPUT_CLIENT_END_RESERVE_MAX > 0);
const _: () = assert!(
    OUTPUT_CLIENT_END_RESERVE_MAX
        == (multiplexer_state::CLIENTS_MAX as usize) * OUTPUT_CLIENT_END_REQUESTS_PER_CLIENT
);
const _: () = assert!(OUTPUT_REQUESTS_TOTAL_MAX > OUTPUT_REQUESTS_MAX);
const _: () = assert!(
    OUTPUT_REQUESTS_TOTAL_MAX
        == OUTPUT_REQUESTS_MAX + OUTPUT_GUARD_END_RESERVE_MAX + OUTPUT_CLIENT_END_RESERVE_MAX
);
const _: () = assert!(OUTPUT_DIFFERENCES_MAX > 0);
const _: () = assert!(CAPTURE_BYTES_MAX > 0);
const _: () = assert!(FORMAT_FACT_ROUNDS_MAX > 0);
const _: () = assert!(PANE_FACT_QUERIES_MAX > 0);
const _: () = assert!(PANE_FACT_CACHE_MAX >= PANE_FACT_QUERIES_MAX);
const _: () = assert!(PANE_FACTS_TOTAL_BYTES_MAX > 0);
const _: () = assert!(PANE_FACT_BYTES_MAX > 0);
const _: () = assert!(CURSOR_CHARACTER_BYTES_MAX > 0);
const _: () = assert!(PANE_TABS_MAX > 0);
const _: () = assert!(PANE_SEARCH_PATTERN_BYTES_MAX > 0);
const _: () = assert!(ACCOUNT_NAME_BYTES_MAX > 0);
const _: () = assert!(HOST_REPORT_BYTES_MAX > 0);
const _: () = assert!(FORMAT_JOB_OUTPUT_BYTES_MAX > 0);
const _: () = assert!(CLIPBOARD_SELECTION_BYTES_MAX > 0);
const _: () = assert!(TEMP_FILE_PATH_BYTES_MAX > 0);
const _: () = assert!(EDITOR_FILE_BYTES_MAX > 0);
const _: () = assert!(ACTIVE_EDITORS_MAX > 0);
const _: () = assert!(ACTIVE_TREE_REBUILDS_MAX > 0);
const _: () = assert!(POPUP_TITLE_BYTES_MAX > 0);
const _: () = assert!(SERVER_ACL_ENTRIES_MAX > 0);

/// Reusable batch collecting replies, host requests, differences, and the next
/// deadline.
///
/// Pass `&mut Output` into [`Engine::submit`],
/// [`Engine::finish_startup_config`], and the `*_with_output*` view builders.
/// Each call appends replies, requests, and differences, and overwrites
/// [`Output::deadline`]. Drain the slices and call [`Output::clear`] before
/// the next call so previous batches do not consume room.
///
/// One batch holds up to [`OUTPUT_REQUESTS_MAX`] ordinary requests plus
/// separate reserved rooms of [`OUTPUT_GUARD_END_RESERVE_MAX`] for closing
/// open control-mode guards and [`OUTPUT_CLIENT_END_RESERVE_MAX`] for client
/// teardown (`ExecClient`, control `%exit`, `DetachClient`, and `EndClient`),
/// up to [`OUTPUT_REQUESTS_TOTAL_MAX`] total. Replies are capped at
/// [`OUTPUT_REPLIES_MAX`] and differences at [`OUTPUT_DIFFERENCES_MAX`].
/// Overflowing any room drops the excess, increments the matching `dropped_*`
/// counter, and records one [`Difference`].
///
/// [`Engine::submit`]: crate::Engine::submit
/// [`Engine::finish_startup_config`]: crate::Engine::finish_startup_config
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    replies: Vec<Reply>,
    requests: Vec<Request>,
    differences: Vec<Difference>,
    deadline: Option<u64>,
    dropped_replies: u32,
    dropped_requests: u32,
    dropped_differences: u32,
    ordinary_count: usize,
    guard_end_count: usize,
    client_end_count: usize,
    reserved_guard_ends: usize,
    unindexed_reply_count: u64,
}

impl Output {
    pub const fn new() -> Self {
        Self {
            replies: Vec::new(),
            requests: Vec::new(),
            differences: Vec::new(),
            deadline: None,
            dropped_replies: 0,
            dropped_requests: 0,
            dropped_differences: 0,
            ordinary_count: 0,
            guard_end_count: 0,
            client_end_count: 0,
            reserved_guard_ends: 0,
            unindexed_reply_count: 0,
        }
    }

    /// Empties all slices, resets drop counters, and clears the deadline while
    /// keeping allocated capacity.
    pub fn clear(&mut self) {
        self.replies.clear();
        self.requests.clear();
        self.differences.clear();
        self.deadline = None;
        self.dropped_replies = 0;
        self.dropped_requests = 0;
        self.dropped_differences = 0;
        self.ordinary_count = 0;
        self.guard_end_count = 0;
        self.client_end_count = 0;
        self.reserved_guard_ends = 0;
        self.unindexed_reply_count = 0;
    }

    /// Returns `true` if no replies, requests, differences, or deadline are
    /// recorded.
    pub fn is_empty(&self) -> bool {
        self.replies.is_empty()
            && self.requests.is_empty()
            && self.differences.is_empty()
            && self.deadline.is_none()
    }

    /// Returns replies appended since the last [`Output::clear`].
    pub fn replies(&self) -> &[Reply] {
        &self.replies
    }

    /// Returns host requests appended since the last [`Output::clear`], in
    /// execution order.
    pub fn requests(&self) -> &[Request] {
        &self.requests
    }

    /// Returns deliberate differences recorded since the last
    /// [`Output::clear`].
    pub fn differences(&self) -> &[Difference] {
        &self.differences
    }

    /// Returns the engine's next timer deadline in milliseconds as of the last
    /// call, or `None`.
    pub const fn deadline(&self) -> Option<u64> {
        self.deadline
    }

    /// Returns how many replies were dropped past [`OUTPUT_REPLIES_MAX`] since
    /// the last [`Output::clear`].
    pub const fn dropped_replies(&self) -> u32 {
        self.dropped_replies
    }

    /// Returns how many requests were dropped past room limits since the last
    /// [`Output::clear`].
    pub const fn dropped_requests(&self) -> u32 {
        self.dropped_requests
    }

    /// Returns how many differences were dropped past
    /// [`OUTPUT_DIFFERENCES_MAX`] since the last [`Output::clear`].
    pub const fn dropped_differences(&self) -> u32 {
        self.dropped_differences
    }

    pub(crate) const fn unindexed_reply_count(&self) -> u64 {
        self.unindexed_reply_count
    }

    pub(crate) fn push_reply(&mut self, reply: Reply) {
        let reply = match reply.kind.limit_error() {
            Some(message) => {
                self.push_difference(Difference::new(DIFF_OUTPUT_LIMIT));
                Reply {
                    command: reply.command,
                    kind: ReplyKind::Error { message },
                }
            }
            None => reply,
        };
        if reply.command.is_none() {
            self.unindexed_reply_count = self.unindexed_reply_count.saturating_add(1);
        }
        if self.replies.len() >= OUTPUT_REPLIES_MAX {
            self.dropped_replies = self.dropped_replies.saturating_add(1);
            if self.dropped_replies == 1 {
                self.push_difference(Difference::new(DIFF_OUTPUT_LIMIT));
            }
            return;
        }
        self.replies.push(reply);
    }

    pub(crate) const fn remaining_request_capacity(&self) -> usize {
        OUTPUT_REQUESTS_MAX
            .saturating_sub(self.ordinary_count.saturating_add(self.reserved_guard_ends))
    }

    pub(crate) const fn remaining_client_end_capacity(&self) -> usize {
        OUTPUT_CLIENT_END_RESERVE_MAX.saturating_sub(self.client_end_count)
    }

    pub(crate) fn try_push_request(&mut self, request: Request) -> RequestPush {
        if self.ordinary_count.saturating_add(self.reserved_guard_ends) >= OUTPUT_REQUESTS_MAX {
            self.record_dropped_requests(1);
            return RequestPush::Dropped;
        }
        self.ordinary_count += 1;
        self.requests.push(request);
        RequestPush::Placed
    }

    pub(crate) fn push_request(&mut self, request: Request) {
        match self.try_push_request(request) {
            RequestPush::Placed | RequestPush::Dropped => {}
        }
    }

    pub(crate) fn push_guard_begin(&mut self, request: Request) -> bool {
        if self
            .ordinary_count
            .saturating_add(self.reserved_guard_ends)
            .saturating_add(2)
            > OUTPUT_REQUESTS_MAX
        {
            self.record_dropped_requests(2);
            return false;
        }
        self.ordinary_count += 1;
        self.reserved_guard_ends = self.reserved_guard_ends.saturating_add(1);
        self.requests.push(request);
        true
    }

    pub(crate) fn reserve_guard_end(&mut self) {
        if self.ordinary_count.saturating_add(self.reserved_guard_ends) < OUTPUT_REQUESTS_MAX {
            self.reserved_guard_ends = self.reserved_guard_ends.saturating_add(1);
        }
    }

    pub(crate) fn push_guard_end(&mut self, request: Request) {
        if self.reserved_guard_ends > 0 {
            self.reserved_guard_ends -= 1;
            assert!(
                self.ordinary_count < OUTPUT_REQUESTS_MAX,
                "reserved guard end exceeds ordinary room: {} >= {}",
                self.ordinary_count,
                OUTPUT_REQUESTS_MAX
            );
            self.ordinary_count += 1;
            self.requests.push(request);
            return;
        }
        if self.guard_end_count >= OUTPUT_GUARD_END_RESERVE_MAX {
            self.record_dropped_requests(1);
            return;
        }
        self.guard_end_count += 1;
        self.requests.push(request);
    }

    pub(crate) fn push_client_end(&mut self, request: Request) {
        if self.client_end_count >= OUTPUT_CLIENT_END_RESERVE_MAX {
            self.record_dropped_requests(1);
            return;
        }
        self.client_end_count += 1;
        self.requests.push(request);
    }

    pub(crate) fn record_dropped_requests(&mut self, count: u32) {
        if count == 0 {
            return;
        }
        let was_zero = self.dropped_requests == 0;
        self.dropped_requests = self.dropped_requests.saturating_add(count);
        if was_zero {
            self.push_difference(Difference::new(DIFF_OUTPUT_LIMIT));
        }
    }

    pub(crate) fn push_difference(&mut self, difference: Difference) {
        if self.differences.len() >= OUTPUT_DIFFERENCES_MAX {
            self.dropped_differences = self.dropped_differences.saturating_add(1);
            return;
        }
        self.differences.push(difference);
    }

    pub(crate) const fn set_deadline(&mut self, deadline: Option<u64>) {
        self.deadline = deadline;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_request(id: u64) -> Request {
        Request {
            id: RequestId(id),
            kind: RequestKind::StopServer,
        }
    }

    #[test]
    fn output_reserves_guard_and_client_end_room_up_to_total_max() {
        let mut out = Output::new();
        for idx in 0..OUTPUT_REQUESTS_MAX {
            out.push_request(dummy_request(u64::try_from(idx).unwrap()));
        }
        out.push_request(dummy_request(u64::try_from(OUTPUT_REQUESTS_MAX).unwrap()));
        assert_eq!(out.requests().len(), OUTPUT_REQUESTS_MAX);
        assert_eq!(out.dropped_requests(), 1);
        assert_eq!(out.differences(), &[Difference::new(DIFF_OUTPUT_LIMIT)]);

        for idx in 0..OUTPUT_GUARD_END_RESERVE_MAX {
            out.push_guard_end(dummy_request(u64::try_from(idx).unwrap()));
        }
        for idx in 0..OUTPUT_CLIENT_END_RESERVE_MAX {
            out.push_client_end(dummy_request(u64::try_from(idx).unwrap()));
        }
        assert_eq!(out.requests().len(), OUTPUT_REQUESTS_TOTAL_MAX);
        assert_eq!(out.dropped_requests(), 1);

        out.push_client_end(dummy_request(0));
        out.push_guard_end(dummy_request(1));
        assert_eq!(out.requests().len(), OUTPUT_REQUESTS_TOTAL_MAX);
        assert_eq!(out.dropped_requests(), 3);
        assert_eq!(out.differences(), &[Difference::new(DIFF_OUTPUT_LIMIT)]);
    }

    #[test]
    fn output_rooms_are_counted_independently() {
        let mut guard_first = Output::new();
        for idx in 0..OUTPUT_GUARD_END_RESERVE_MAX {
            guard_first.push_guard_end(dummy_request(u64::try_from(idx).unwrap()));
        }
        guard_first.push_guard_end(dummy_request(0));
        assert_eq!(guard_first.requests().len(), OUTPUT_GUARD_END_RESERVE_MAX);
        assert_eq!(guard_first.dropped_requests(), 1);
        for idx in 0..OUTPUT_CLIENT_END_RESERVE_MAX {
            guard_first.push_client_end(dummy_request(u64::try_from(idx).unwrap()));
        }
        assert_eq!(
            guard_first.requests().len(),
            OUTPUT_GUARD_END_RESERVE_MAX + OUTPUT_CLIENT_END_RESERVE_MAX
        );
        assert_eq!(guard_first.dropped_requests(), 1);
        guard_first.push_client_end(dummy_request(1));
        assert_eq!(guard_first.dropped_requests(), 2);
        for idx in 0..OUTPUT_REQUESTS_MAX {
            guard_first.push_request(dummy_request(u64::try_from(idx).unwrap()));
        }
        assert_eq!(guard_first.requests().len(), OUTPUT_REQUESTS_TOTAL_MAX);
        assert_eq!(guard_first.dropped_requests(), 2);

        let mut client_first = Output::new();
        for idx in 0..OUTPUT_CLIENT_END_RESERVE_MAX {
            client_first.push_client_end(dummy_request(u64::try_from(idx).unwrap()));
        }
        client_first.push_client_end(dummy_request(0));
        assert_eq!(client_first.requests().len(), OUTPUT_CLIENT_END_RESERVE_MAX);
        assert_eq!(client_first.dropped_requests(), 1);
        for idx in 0..OUTPUT_GUARD_END_RESERVE_MAX {
            client_first.push_guard_end(dummy_request(u64::try_from(idx).unwrap()));
        }
        assert_eq!(
            client_first.requests().len(),
            OUTPUT_CLIENT_END_RESERVE_MAX + OUTPUT_GUARD_END_RESERVE_MAX
        );
        assert_eq!(client_first.dropped_requests(), 1);
        client_first.push_guard_end(dummy_request(1));
        assert_eq!(client_first.dropped_requests(), 2);
        for idx in 0..OUTPUT_REQUESTS_MAX {
            client_first.push_request(dummy_request(u64::try_from(idx).unwrap()));
        }
        assert_eq!(client_first.requests().len(), OUTPUT_REQUESTS_TOTAL_MAX);
        assert_eq!(client_first.dropped_requests(), 2);
    }

    #[test]
    fn staged_requests_drop_ordinary_with_count_and_keep_client_end() {
        let mut staged = StagedRequests::new();
        for _ in 0..OUTPUT_REQUESTS_MAX + 5 {
            staged.push_ordinary(RequestKind::StopServer);
        }
        for _ in 0..OUTPUT_CLIENT_END_RESERVE_MAX + 2 {
            staged.push_client_end(RequestKind::StopServer);
        }
        assert_eq!(staged.take_dropped(), 7);
        assert_eq!(staged.take_dropped(), 0);
        let entries: Vec<StagedRequest> = staged.drain().collect();
        assert_eq!(
            entries.len(),
            OUTPUT_REQUESTS_MAX + OUTPUT_CLIENT_END_RESERVE_MAX
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.room == RequestRoom::Ordinary)
                .count(),
            OUTPUT_REQUESTS_MAX
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.room == RequestRoom::ClientEnd)
                .count(),
            OUTPUT_CLIENT_END_RESERVE_MAX
        );
    }
}
