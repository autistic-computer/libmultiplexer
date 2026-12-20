use std::{
    cell::{Cell, RefCell},
    error::Error,
    fmt,
};

use multiplexer_input::PaneMouseModes;
use multiplexer_lang::{CommandAlias, ParseEnv, parse_strtonum};
use multiplexer_layout::Preset;
use multiplexer_options::{
    Node, OptionStore, PaneId as OptPaneId, ScalarValue, SessionId as OptSessionId,
    Startup as OptionStartup, WindowId as OptWindowId,
};
use multiplexer_state::{
    ClientId, InvariantError, Limits, LimitsError, PaneId, SessionId, State, StateEvent, WindowId,
    buffers,
    environment::{self, SessionKey, Visibility},
    keys::{self, PaneKeyModes},
};
use multiplexer_text::{key::KeyCode, width};

use crate::{
    alerts::{AlertFlags, AlertsState, SyncSourceFlags},
    deadline::{DeadlineQueue, DeadlineTag},
    expand::FormatRuntime,
    format_jobs::FormatJobStore,
    format_lookup::StoreRefs,
    hooks::HookState,
    io::{
        AlternateScreen, ClientKind, ClientTheme, PANE_FACT_BYTES_MAX, PaneColours, PaneCursor,
        PaneExitStatus, PaneHistory, PaneOutput, PaneProgressBar, PaneScrollRegion,
        PaneTerminalModes, TerminalFeatures,
    },
    modes::{ModeExitAction, ModeStore, PaneMode, PaneModeKind, PoppedMode, PushResult},
    variables::{FormatTarget, VariableView},
};

const DEFAULT_SHELL: &[u8] = b"/bin/sh";
/// The most startup configuration errors buffered before reporting.
pub const CFG_CAUSES_MAX: usize = 4_096;
/// Maximum nesting depth for `source-file`, matching tmux.
pub const SOURCE_DEPTH_MAX: u32 = 50;
const CODEPOINT_WIDTH_RULES_MAX: usize = 1_024;
const BOUND_KEY_WIDTHS_MAX: usize = 4_096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CodepointWidthRule {
    start: u32,
    end: u32,
    width: u8,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CodepointWidthTable {
    rules: Vec<CodepointWidthRule>,
}

impl CodepointWidthTable {
    pub(crate) fn rebuild(&mut self, options: &OptionStore) {
        self.rules.clear();
        let Some((_, entry)) = options.get(Node::Server, b"codepoint-widths") else {
            return;
        };
        for item in entry.array_items() {
            if self.rules.len() >= CODEPOINT_WIDTH_RULES_MAX {
                break;
            }
            if let ScalarValue::String(bytes) = &item.value
                && let Some(rule) = parse_codepoint_width_rule(bytes)
            {
                self.rules.push(rule);
            }
        }
    }

    pub(crate) fn override_for(&self, point: u32) -> Option<u32> {
        if self.rules.is_empty() {
            return None;
        }
        for rule in self.rules.iter().rev() {
            if point >= rule.start && point <= rule.end {
                return Some(u32::from(rule.width));
            }
        }
        None
    }

    pub(crate) fn effective_non_ascii_width(&self, point: u32) -> u8 {
        if let Some(width) = self.override_for(point) {
            return u8::try_from(width.min(2)).unwrap_or(1);
        }
        if (0x80..=0x9f).contains(&point) {
            return 0;
        }
        if (0x1_f1e6..=0x1_f1ff).contains(&point) {
            return 1;
        }
        u8::try_from(width::code_point(point).min(2)).unwrap_or(1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BoundKeyWidth {
    table: Vec<u8>,
    key: KeyCode,
    bound_width: u8,
}

/// Host identity passed to [`Engine::set_host_info`].
///
/// [`Engine::set_host_info`]: crate::Engine::set_host_info
///
/// Feeds server format variables (`#{host}`, `#{host_short}`, `#{socket_path}`,
/// `#{pid}`, `#{start_time}`, `#{uid}`, `#{user}`), the default title of new
/// panes, the `TMUX` environment variable on spawned panes (when both
/// `socket_path` and `pid` are set), and owner checks in `server-access`.
///
/// # Example
///
/// ```
/// use multiplexer_engine::{Engine, FormatTarget, HostInfo};
/// use multiplexer_state::Limits;
///
/// # let limits = Limits {
/// #     sessions: 4,
/// #     windows: 8,
/// #     links: 8,
/// #     panes: 16,
/// #     panes_per_window: 8,
/// #     queue_depth: 16,
/// # };
/// let mut engine = Engine::try_new(limits)?;
/// engine.set_host_info(HostInfo {
///     host: b"dev.local".to_vec(),
///     socket_path: b"/tmp/tmux-1000/default".to_vec(),
///     pid: Some(4242),
///     start_time_sec: Some(1_700_000_000),
///     uid: Some(1000),
///     user: b"alice".to_vec(),
/// });
/// let mut out = Vec::new();
/// engine.expand_format_into(
///     0,
///     b"#{host_short}:#{pid}:#{user}",
///     FormatTarget::empty(),
///     &mut out,
/// )?;
/// assert_eq!(out, b"dev:4242:alice");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostInfo {
    /// Hostname for `#{host}`, `#{host_short}` and new pane titles.
    pub host: Vec<u8>,
    /// Server socket path for `#{socket_path}` and the `TMUX` variable.
    pub socket_path: Vec<u8>,
    /// Server process id for `#{pid}` and the `TMUX` variable.
    pub pid: Option<u32>,
    /// Server start time in Unix seconds for `#{start_time}`.
    pub start_time_sec: Option<i64>,
    /// Server owner's user id for `#{uid}` and `server-access` owner checks.
    pub uid: Option<u32>,
    /// Server owner's username for `#{user}` and owner client attribution.
    pub user: Vec<u8>,
}

/// Initial settings passed to [`Engine::try_new_with_startup`].
///
/// [`Engine::try_new_with_startup`]: crate::Engine::try_new_with_startup
///
/// Because the engine does no I/O, the host supplies the process defaults tmux
/// would normally read from its environment. Provide `time_zone` (or `TZ=...`
/// in `global_environment`) if you use tmux's default `status-format`, which
/// relies on `strftime`.
///
/// # Example
///
/// ```
/// use multiplexer_engine::{Engine, EngineStartup, FormatTarget};
/// use multiplexer_state::Limits;
///
/// # let limits = Limits {
/// #     sessions: 4,
/// #     windows: 8,
/// #     links: 8,
/// #     panes: 16,
/// #     panes_per_window: 8,
/// #     queue_depth: 16,
/// # };
/// let startup = EngineStartup {
///     shell: b"/bin/zsh".to_vec(),
///     editor: Some(b"vim".to_vec()),
///     global_environment: vec![b"LANG=C".to_vec()],
///     time_zone: Some(b"UTC".to_vec()),
/// };
/// let engine = Engine::try_new_with_startup(limits, &startup)?;
/// let mut out = Vec::new();
/// engine.expand_format_into(
///     0,
///     b"#{default-shell} #{mode-keys} #{LANG}",
///     FormatTarget::empty(),
///     &mut out,
/// )?;
/// assert_eq!(out, b"/bin/zsh vi C");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineStartup {
    /// Seeds `default-shell`; defaults to `/bin/sh` and clamps to
    /// [`OPTION_VALUE_BYTES_MAX`].
    ///
    /// [`OPTION_VALUE_BYTES_MAX`]: crate::OPTION_VALUE_BYTES_MAX
    pub shell: Vec<u8>,
    /// Seeds the `editor` option and picks `vi` for `status-keys` and
    /// `mode-keys` when the basename contains `vi` (otherwise `emacs`).
    pub editor: Option<Vec<u8>>,
    /// `NAME=VALUE` entries loaded into the global environment (entries
    /// without `=` are ignored).
    pub global_environment: Vec<Vec<u8>>,
    /// Fallback zone for `strftime` formats when `TZ` is unset in the
    /// environment, clamped to [`PANE_FACT_BYTES_MAX`]: `UTC`, `GMT` or a
    /// fixed POSIX offset such as `<-03>3` or `EST5`. Zone names and daylight
    /// rules are not read.
    pub time_zone: Option<Vec<u8>>,
}

impl Default for EngineStartup {
    fn default() -> Self {
        Self {
            shell: DEFAULT_SHELL.to_vec(),
            editor: None,
            global_environment: Vec::new(),
            time_zone: None,
        }
    }
}

/// Per-client metadata kept beside the multiplexer state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientMeta {
    pub id: ClientId,
    pub kind: ClientKind,
    /// Client viewport width, in cells.
    pub width: u32,
    /// Client viewport height, in cells.
    pub height: u32,
    pub features: TerminalFeatures,
    pub last_session: Option<SessionId>,
    /// Active key table name for this client.
    pub key_table: Vec<u8>,
    /// Whether the client is currently in a repeatable key-binding window.
    pub repeating: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScrollbarSize {
    pub(crate) width: u32,
    pub(crate) pad: u32,
}

impl ScrollbarSize {
    pub(crate) const DEFAULT: Self = Self { width: 1, pad: 0 };
}

/// Terminal facts and engine-tracked metadata for one pane.
///
/// Returned by [`Engine::pane_meta`]. Host-owned terminal properties are
/// updated via [`Input::PaneFact`], [`Input::PaneShellMark`] and
/// [`Input::PaneExited`].
///
/// [`Engine::pane_meta`]: crate::Engine::pane_meta
/// [`Input::PaneFact`]: crate::Input::PaneFact
/// [`Input::PaneShellMark`]: crate::Input::PaneShellMark
/// [`Input::PaneExited`]: crate::Input::PaneExited
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneMeta {
    pub id: PaneId,
    /// Pane title from OSC 0/2 or `select-pane -T`, defaulting to the host
    /// name.
    pub title: Vec<u8>,
    pub working_directory: Vec<u8>,
    pub current_command: Vec<u8>,
    /// Foreground process id inside the pane, or `0` when unknown.
    pub current_pid: u32,
    pub alternate_screen: AlternateScreen,
    pub key_modes: PaneKeyModes,
    pub mouse_modes: PaneMouseModes,
    pub cursor: PaneCursor,
    /// Grapheme bytes under the cursor, initially `Some(b" ")`.
    pub cursor_character: Option<Vec<u8>>,
    pub history: PaneHistory,
    pub terminal_modes: PaneTerminalModes,
    pub colours: PaneColours,
    pub scroll_region: Option<PaneScrollRegion>,
    pub output: PaneOutput,
    pub search_string: Vec<u8>,
    /// Column indices of terminal tab stops, when reported.
    pub tabs: Option<Vec<u32>>,
    /// Working directory URI reported via OSC 7.
    pub path: Vec<u8>,
    /// Progress indicator reported via OSC 9;4.
    pub progress_bar: PaneProgressBar,
    pub tty: Vec<u8>,
    /// Whether `pipe-pane` currently has an open pipe on this pane.
    pub pipe_open: bool,
    pub pipe_pid: Option<u32>,
    /// Unix seconds when the pane process exited, if dead.
    pub dead_time_sec: Option<i64>,
    /// Last client colour theme reported to this pane.
    pub last_theme: Option<ClientTheme>,
    /// Whether the auto-hiding scrollbar is currently shown.
    pub sb_auto_visible: bool,
    /// Whether the pointer is hovering over the auto-hiding scrollbar.
    pub sb_auto_hover: bool,
    /// Scrollbar slider top row within the pane.
    pub sb_slider_y: u32,
    /// Scrollbar slider height, in rows.
    pub sb_slider_h: u32,
    pub focused: bool,
    /// Unix seconds of the last OSC 133 prompt mark.
    pub last_prompt_sec: Option<i64>,
    /// Unix seconds when the last OSC 133 command started.
    pub cmd_start_sec: Option<i64>,
    /// Unix seconds when the last OSC 133 command finished.
    pub cmd_end_sec: Option<i64>,
    /// Whether an OSC 133 command is currently running.
    pub cmd_running: bool,
    /// Exit status from the last OSC 133 command-finished mark.
    pub cmd_status: Option<i32>,
    /// Exit status once the pane process has exited and remained open.
    pub dead_status: Option<PaneExitStatus>,
    /// Monotonic timestamp of the last pane output, in milliseconds.
    pub last_activity_ms: u64,
    /// Monotonic timestamp of the last pane bell, in milliseconds.
    pub last_bell_ms: u64,
    /// Whether keyboard input to the pane is disabled (`select-pane -d`).
    pub input_off: bool,
    /// Whether the pane has no child process (created empty, e.g. with `-I`).
    pub empty: bool,
    pub(crate) close_on_click: bool,
    pub(crate) close_on_cancel: bool,
    pub(crate) capture_all_keys: bool,
    pub(crate) scrollbar: ScrollbarSize,
    /// Command arguments the pane was started with.
    pub start_command: Vec<Vec<u8>>,
    /// Initial working directory the pane was started in.
    pub start_path: Vec<u8>,
    /// Shell path used to start the pane.
    pub shell: Vec<u8>,
}

impl PaneMeta {
    fn new(id: PaneId) -> Self {
        Self {
            id,
            title: Vec::new(),
            working_directory: Vec::new(),
            current_command: Vec::new(),
            current_pid: 0,
            alternate_screen: AlternateScreen::Normal,
            key_modes: PaneKeyModes::standard(),
            mouse_modes: PaneMouseModes::NONE,
            cursor: PaneCursor::default(),
            cursor_character: Some(vec![b' ']),
            history: PaneHistory::default(),
            terminal_modes: PaneTerminalModes::default(),
            colours: PaneColours::default(),
            scroll_region: None,
            output: PaneOutput::default(),
            search_string: Vec::new(),
            tabs: None,
            path: Vec::new(),
            progress_bar: PaneProgressBar::default(),
            tty: Vec::new(),
            pipe_open: false,
            pipe_pid: None,
            dead_time_sec: None,
            last_theme: None,
            sb_auto_visible: false,
            sb_auto_hover: false,
            sb_slider_y: 0,
            sb_slider_h: 0,
            focused: false,
            last_prompt_sec: None,
            cmd_start_sec: None,
            cmd_end_sec: None,
            cmd_running: false,
            cmd_status: None,
            dead_status: None,
            last_activity_ms: 0,
            last_bell_ms: 0,
            input_off: false,
            empty: false,
            close_on_click: false,
            close_on_cancel: false,
            capture_all_keys: false,
            scrollbar: ScrollbarSize::DEFAULT,
            start_command: Vec::new(),
            start_path: Vec::new(),
            shell: Vec::new(),
        }
    }

    pub(crate) fn set_bounded(slot: &mut Vec<u8>, value: &[u8]) -> Result<(), Vec<u8>> {
        if value.len() > PANE_FACT_BYTES_MAX {
            return Err(format!(
                "pane fact too long ({} bytes, max {PANE_FACT_BYTES_MAX})",
                value.len()
            )
            .into_bytes());
        }
        slot.clear();
        slot.extend_from_slice(value);
        Ok(())
    }
}

/// Structural mismatch detected by [`Engine::check_invariants`].
///
/// [`Engine::check_invariants`]: crate::Engine::check_invariants
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineInvariantError {
    /// Core multiplexer state failed its own invariant check.
    State(InvariantError),
    /// A live session has no option tree.
    MissingSessionOptions { session: SessionId },
    /// A live session has no environment table.
    MissingSessionEnvironment { session: SessionId },
    /// A live window has no option tree.
    MissingWindowOptions { window: WindowId },
    /// A live pane has no option tree.
    MissingPaneOptions { pane: PaneId },
    /// A pane's option tree does not inherit from its owning window.
    PaneOptionParentMismatch { pane: PaneId, expected: WindowId },
    /// Client metadata count does not match the live client count.
    ClientMetaMismatch { expected: usize, actual: usize },
    /// Pane metadata count does not match the live pane count.
    PaneMetaMismatch { expected: usize, actual: usize },
    /// A menu is still stored for a window that no longer exists.
    OrphanWindowMenu { window: WindowId },
}

impl fmt::Display for EngineInvariantError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl Error for EngineInvariantError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::State(error) => Some(error),
            Self::MissingSessionOptions { .. }
            | Self::MissingSessionEnvironment { .. }
            | Self::MissingWindowOptions { .. }
            | Self::MissingPaneOptions { .. }
            | Self::PaneOptionParentMismatch { .. }
            | Self::ClientMetaMismatch { .. }
            | Self::PaneMetaMismatch { .. }
            | Self::OrphanWindowMenu { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NameCheck {
    pub(crate) window: WindowId,
    pub(crate) pane: PaneId,
    pub(crate) active_point: u32,
    pub(crate) checked_ms: u64,
}

pub(crate) struct Stores {
    pub(crate) paths: Paths,
    pub(crate) state: State,
    pub(crate) options: OptionStore,
    pub(crate) environment: environment::Store,
    pub(crate) buffers: buffers::Store,
    pub(crate) keys: keys::Store,
    pub(crate) parse_env: ParseEnv,
    pub(crate) clients: Vec<ClientMeta>,
    pub(crate) client_store: crate::clients::ClientStore,
    pub(crate) panes: Vec<PaneMeta>,
    pub(crate) deadlines: DeadlineQueue,
    window_old_layouts: Vec<(WindowId, Vec<u8>)>,
    window_last_presets: Vec<(WindowId, Preset)>,
    pub(crate) hooks: HookState,
    pub(crate) alerts: AlertsState,
    pub(crate) format: RefCell<FormatRuntime>,
    pub(crate) format_jobs: RefCell<FormatJobStore>,
    pub(crate) cli_stdin_consumed_group: Option<u32>,
    server_source_depth: u32,
    client_source_depths: Vec<(ClientId, u32)>,
    cfg_causes: Vec<Vec<u8>>,
    cfg_finished: bool,
    startup_source_count: u32,
    pub(crate) modes: ModeStore,
    pub(crate) host_info: HostInfo,
    pub(crate) grid_limit: Option<(u32, u32, u32)>,
    pub(crate) startup_time_zone: Option<Vec<u8>>,
    pub(crate) pending_pane_writes: Vec<(PaneId, Vec<u8>)>,
    pub(crate) pending_window_redraws: Vec<WindowId>,
    pub(crate) window_menu_last_pos: Vec<(WindowId, u32, u32)>,
    synced_sessions: Vec<SessionId>,
    synced_windows: Vec<WindowId>,
    synced_panes: Vec<(PaneId, WindowId)>,
    job_output_dropped_lines: u64,
    job_output_dropped_bytes: u64,
    defer_pruning: bool,
    last_pane_meta_mut: Option<PaneId>,
    removed_client_kinds: Vec<(ClientId, ClientKind)>,
    buffer_events: Vec<buffers::Event>,
    pub(crate) pending_automatic_rename: bool,
    pub(crate) name_checks: Vec<NameCheck>,
    pub(crate) now_ms: u64,
    pub(crate) codepoint_widths: CodepointWidthTable,
    non_ascii_key_widths: Vec<BoundKeyWidth>,
    status_redraw_clients: Vec<ClientId>,
    just_built_tree_pane: Option<PaneId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Paths {
    Unix,
    Windows,
}

impl Paths {
    pub(crate) fn is_absolute(self, path: &[u8]) -> bool {
        path.starts_with(b"/")
            || self == Self::Windows
                && (path.starts_with(br"\\")
                    || matches!(path, [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic()))
    }
}

fn startup_options(startup: &EngineStartup) -> OptionStore {
    let opt_startup = OptionStartup {
        shell: clamp_option_bytes(&startup.shell),
        editor: startup.editor.as_deref().map(clamp_option_bytes),
    };
    OptionStore::try_new(&opt_startup)
        .expect("startup option values are clamped to the option limits")
}

pub(crate) const fn status_row(
    border: multiplexer_state::BorderStatus,
) -> multiplexer_layout::StatusRow {
    match border {
        multiplexer_state::BorderStatus::Off => multiplexer_layout::StatusRow::Off,
        multiplexer_state::BorderStatus::Top => multiplexer_layout::StatusRow::Top,
        multiplexer_state::BorderStatus::Bottom => multiplexer_layout::StatusRow::Bottom,
    }
}

impl Stores {
    pub(crate) fn fits_grid(&self, width: u32, height: u32) -> bool {
        self.grid_limit.is_none_or(|(cols, rows, cells)| {
            width <= cols && height <= rows && width.checked_mul(height).is_some_and(|n| n <= cells)
        })
    }

    pub(crate) fn fits_layout(
        &self,
        window: WindowId,
        change: impl FnOnce(&mut multiplexer_layout::Layout),
    ) -> bool {
        if self.grid_limit.is_none() {
            return true;
        }
        let Some(mut layout) = self.state.layout(window).cloned() else {
            return true;
        };
        change(&mut layout);
        self.fits_grid(layout.width(), layout.height())
            && layout.pane_order().iter().all(|&p| {
                layout
                    .pane_unzoomed_size(p)
                    .is_none_or(|(x, y)| self.fits_grid(x, y))
            })
    }

    pub(crate) fn fits_resize(&self, window: WindowId, width: u32, height: u32) -> bool {
        self.fits_grid(width, height)
            && self.fits_layout(window, |layout| {
                layout.fit_window(width, height).unwrap_or_default();
            })
    }

    pub(crate) fn try_new(limits: Limits, startup: &EngineStartup) -> Result<Self, LimitsError> {
        let state = State::try_new(limits)?;
        let options = startup_options(startup);
        let environment = build_environment(limits.sessions, &startup.global_environment);
        let buf_limits = buffers::Limits {
            buffers: buffers::BUFFERS_MAX,
            buffer_bytes: buffers::BUFFER_BYTES_MAX,
            total_bytes: buffers::TOTAL_BYTES_MAX,
            name_bytes: buffers::NAME_BYTES_MAX,
            paste_output_bytes: buffers::PASTE_OUTPUT_BYTES_MAX,
        };
        let buffers = buffers::Store::try_new(buf_limits).expect("buffer limits fit maximums");
        let key_limits = keys::Limits {
            tables: keys::TABLES_MAX,
            bindings_per_table: keys::BINDINGS_PER_TABLE_MAX,
            table_name_bytes: keys::TABLE_NAME_BYTES_MAX,
            note_bytes: keys::NOTE_BYTES_MAX,
            command_bytes: keys::COMMAND_BYTES_MAX,
            total_bytes: keys::TOTAL_BYTES_MAX,
        };
        let keys = keys::Store::try_with_defaults(key_limits).expect("default key store fits");
        Ok(Self {
            state,
            options,
            environment,
            buffers,
            keys,
            parse_env: ParseEnv::new(),
            clients: Vec::new(),
            client_store: crate::clients::ClientStore::new(),
            panes: Vec::with_capacity(limits.panes as usize),
            deadlines: DeadlineQueue::new(),
            window_old_layouts: Vec::new(),
            window_last_presets: Vec::new(),
            hooks: HookState::new(),
            alerts: AlertsState::new(limits),
            format: RefCell::new(FormatRuntime::new()),
            format_jobs: RefCell::new(FormatJobStore::new()),
            cli_stdin_consumed_group: None,
            server_source_depth: 0,
            client_source_depths: Vec::new(),
            cfg_causes: Vec::new(),
            cfg_finished: true,
            startup_source_count: 0,
            modes: ModeStore::new(),
            host_info: HostInfo::default(),
            paths: Paths::Unix,
            grid_limit: None,
            startup_time_zone: clamp_time_zone(startup.time_zone.as_deref()),
            pending_pane_writes: Vec::new(),
            pending_window_redraws: Vec::new(),
            window_menu_last_pos: Vec::new(),
            synced_sessions: Vec::with_capacity(limits.sessions as usize),
            synced_windows: Vec::with_capacity(limits.windows as usize),
            synced_panes: Vec::with_capacity(limits.panes as usize),
            job_output_dropped_lines: 0,
            job_output_dropped_bytes: 0,
            defer_pruning: false,
            last_pane_meta_mut: None,
            removed_client_kinds: Vec::new(),
            buffer_events: Vec::new(),
            pending_automatic_rename: false,
            name_checks: Vec::new(),
            now_ms: 0,
            codepoint_widths: CodepointWidthTable::default(),
            non_ascii_key_widths: Vec::new(),
            status_redraw_clients: Vec::with_capacity(multiplexer_state::CLIENTS_MAX as usize),
            just_built_tree_pane: None,
        })
    }

    pub(crate) fn store_refs(&self) -> StoreRefs<'_> {
        StoreRefs {
            state: &self.state,
            options: &self.options,
            environment: &self.environment,
            buffers: &self.buffers,
            keys: &self.keys,
            clients: &self.clients,
            client_store: &self.client_store,
            modes: &self.modes,
            alerts: &self.alerts,
            panes: &self.panes,
            host_info: &self.host_info,
            paths: self.paths,
            startup_time_zone: self.startup_time_zone.as_deref(),
            mouse_event: None,
            codepoint_widths: &self.codepoint_widths,
            format_jobs: Some(&self.format_jobs),
            resolved_facts: &[],
            resolved_answers: &[],
            job_client: None,
            job_directory: None,
            job_tag: crate::format_jobs::FORMAT_TAG_NONE,
            job_read_only: false,
            caller_environment: &[],
        }
    }

    pub(crate) fn rebuild_codepoint_widths(&mut self) {
        self.codepoint_widths.rebuild(&self.options);
    }

    pub(crate) fn record_bound_key_width(&mut self, table: &[u8], key: KeyCode) -> bool {
        let Some(point) = non_ascii_key_point(key) else {
            return false;
        };
        let norm = key.normalize();
        let current = self.codepoint_widths.effective_non_ascii_width(point);
        if let Some(existing) = self
            .non_ascii_key_widths
            .iter_mut()
            .find(|entry| entry.table == table && entry.key == norm)
        {
            let drifted = existing.bound_width != current;
            existing.bound_width = current;
            return drifted;
        }
        if self.non_ascii_key_widths.len() < BOUND_KEY_WIDTHS_MAX {
            self.non_ascii_key_widths.push(BoundKeyWidth {
                table: table.to_vec(),
                key: norm,
                bound_width: current,
            });
        }
        false
    }

    pub(crate) fn take_bound_key_width_drifted(&mut self, table: &[u8], key: KeyCode) -> bool {
        let Some(point) = non_ascii_key_point(key) else {
            return false;
        };
        let norm = key.normalize();
        let current = self.codepoint_widths.effective_non_ascii_width(point);
        let Some(pos) = self
            .non_ascii_key_widths
            .iter()
            .position(|entry| entry.table == table && entry.key == norm)
        else {
            return false;
        };
        let removed = self.non_ascii_key_widths.swap_remove(pos);
        removed.bound_width != current
    }

    pub(crate) fn clear_bound_key_widths_for_table(&mut self, table: &[u8]) {
        self.non_ascii_key_widths
            .retain(|entry| entry.table != table);
    }

    pub(crate) fn has_drifted_bound_key(&self, table: Option<&[u8]>, key: KeyCode) -> bool {
        let Some(point) = non_ascii_key_point(key) else {
            return false;
        };
        let norm = key.normalize();
        let current = self.codepoint_widths.effective_non_ascii_width(point);
        self.non_ascii_key_widths.iter().any(|entry| {
            entry.key == norm
                && table.is_none_or(|name| entry.table == name)
                && entry.bound_width != current
        })
    }

    pub(crate) fn variable_view<'a>(
        &'a self,
        target: FormatTarget<'a>,
        now_ms: u64,
        resolved_facts: &'a [(crate::io::PaneFactQuery, crate::io::ResolvedFactValue)],
        mouse_event: Option<crate::modes::MouseEventData>,
    ) -> VariableView<'a> {
        VariableView {
            state: &self.state,
            options: &self.options,
            environment: &self.environment,
            buffers: &self.buffers,
            keys: &self.keys,
            clients: &self.clients,
            client_store: &self.client_store,
            modes: &self.modes,
            alerts: &self.alerts,
            panes: &self.panes,
            host_info: &self.host_info,
            paths: self.paths,
            now_ms,
            mouse_event,
            target,
            resolved_facts,
            resolved_answers: &[],
            needed_fact: Cell::new(None),
            needed_mouse: Cell::new(None),
            present: Cell::new(false),
        }
    }

    pub(crate) fn command_aliases(&self) -> Vec<CommandAlias> {
        self.options
            .command_aliases()
            .into_iter()
            .filter_map(CommandAlias::from_definition)
            .collect()
    }

    pub(crate) fn sync_prompt_history_limit(&mut self) -> Result<(), (&'static str, Vec<u8>)> {
        self.modes.sync_history_limit(&self.options)
    }

    pub(crate) fn client_meta(&self, id: ClientId) -> Option<&ClientMeta> {
        let index = self.clients.binary_search_by_key(&id, |c| c.id).ok()?;
        Some(&self.clients[index])
    }

    pub(crate) fn client_meta_mut(&mut self, id: ClientId) -> Option<&mut ClientMeta> {
        let index = self.clients.binary_search_by_key(&id, |c| c.id).ok()?;
        Some(&mut self.clients[index])
    }

    pub(crate) fn insert_client_meta(&mut self, meta: ClientMeta) {
        match self.clients.binary_search_by_key(&meta.id, |c| c.id) {
            Ok(index) => self.clients[index] = meta,
            Err(index) => self.clients.insert(index, meta),
        }
    }

    pub(crate) fn push_buffer_events(&mut self, events: Vec<buffers::Event>) {
        if events.is_empty() {
            return;
        }
        self.clear_just_built_tree_pane();
        if !self.client_store.has_control_clients() {
            return;
        }
        const BUFFER_EVENTS_MAX: usize = (buffers::BUFFERS_MAX as usize) * 3 + 64;
        for event in events {
            if self.buffer_events.len() >= BUFFER_EVENTS_MAX {
                break;
            }
            self.buffer_events.push(event);
        }
    }

    pub(crate) const fn has_buffer_events(&self) -> bool {
        !self.buffer_events.is_empty()
    }

    pub(crate) fn drain_buffer_events(&mut self, out: &mut Vec<buffers::Event>) {
        out.clear();
        out.append(&mut self.buffer_events);
    }

    pub(crate) fn clear_buffer_events(&mut self) {
        self.buffer_events.clear();
    }

    pub(crate) fn prepend_buffer_events(&mut self, mut earlier: Vec<buffers::Event>) {
        if earlier.is_empty() {
            return;
        }
        earlier.append(&mut self.buffer_events);
        self.buffer_events = earlier;
    }

    pub(crate) fn remove_client_meta(&mut self, id: ClientId) -> Option<ClientMeta> {
        self.cancel_status_timer(id);
        self.cancel_format_cycle_timer(id);
        if let Some(pos) = self.status_redraw_clients.iter().position(|&cid| cid == id) {
            self.status_redraw_clients.swap_remove(pos);
        }
        let index = self.clients.binary_search_by_key(&id, |c| c.id).ok()?;
        let removed = self.clients.remove(index);
        if self.defer_pruning {
            self.removed_client_kinds.push((removed.id, removed.kind));
        }
        Some(removed)
    }

    pub(crate) const fn note_tree_just_built(&mut self, pane: PaneId) {
        self.just_built_tree_pane = Some(pane);
    }

    pub(crate) const fn just_built_tree_pane(&self) -> Option<PaneId> {
        self.just_built_tree_pane
    }

    pub(crate) const fn clear_just_built_tree_pane(&mut self) {
        self.just_built_tree_pane = None;
    }

    pub(crate) const fn has_status_redraw(&self) -> bool {
        !self.status_redraw_clients.is_empty()
    }

    fn set_client_redraw_status_bit(&mut self, client: ClientId) {
        if let Some(cs) = self.client_store.get_mut(client)
            && !cs.flags.contains(crate::clients::ClientFlags::REDRAWSTATUS)
        {
            cs.flags.insert(crate::clients::ClientFlags::REDRAWSTATUS);
            assert!(
                self.status_redraw_clients.len() < multiplexer_state::CLIENTS_MAX as usize,
                "status redraw client list exceeded CLIENTS_MAX ({})",
                multiplexer_state::CLIENTS_MAX
            );
            self.status_redraw_clients.push(client);
        }
    }

    pub(crate) fn mark_status_client_preserving_just_built(&mut self, client: ClientId) {
        self.set_client_redraw_status_bit(client);
    }

    pub(crate) fn mark_status_client(&mut self, client: ClientId) {
        self.just_built_tree_pane = None;
        self.set_client_redraw_status_bit(client);
    }

    pub(crate) fn mark_status_session(&mut self, session: SessionId) {
        self.just_built_tree_pane = None;
        if self.clients.is_empty() {
            return;
        }
        let count = self.clients.len();
        for idx in 0..count {
            let cid = self.clients[idx].id;
            if self.state.client(cid).and_then(|c| c.session) == Some(session) {
                self.set_client_redraw_status_bit(cid);
            }
        }
    }

    pub(crate) fn mark_status_session_group(&mut self, session: SessionId) {
        self.just_built_tree_pane = None;
        if self.clients.is_empty() {
            return;
        }
        let count = self.clients.len();
        for idx in 0..count {
            let cid = self.clients[idx].id;
            if let Some(csid) = self.state.client(cid).and_then(|c| c.session)
                && (csid == session || self.state.sessions_in_same_group(csid, session))
            {
                self.set_client_redraw_status_bit(cid);
            }
        }
    }

    pub(crate) fn mark_status_window(&mut self, window: WindowId) {
        self.just_built_tree_pane = None;
        if self.clients.is_empty() {
            return;
        }
        let count = self.clients.len();
        for idx in 0..count {
            let cid = self.clients[idx].id;
            if let Some(sid) = self.state.client(cid).and_then(|c| c.session)
                && self.state.session_has_window(sid, window)
            {
                self.set_client_redraw_status_bit(cid);
            }
        }
    }

    pub(crate) fn mark_redraw_window(&mut self, window: WindowId) {
        self.just_built_tree_pane = None;
        if self.clients.is_empty() {
            return;
        }
        let count = self.clients.len();
        for idx in 0..count {
            let cid = self.clients[idx].id;
            if self.client_current_window(cid) == Some(window) {
                self.set_client_redraw_status_bit(cid);
            }
        }
    }

    pub(crate) fn mark_status_all_attached(&mut self) {
        self.just_built_tree_pane = None;
        if self.clients.is_empty() {
            return;
        }
        let count = self.clients.len();
        for idx in 0..count {
            let cid = self.clients[idx].id;
            if self.state.client(cid).and_then(|c| c.session).is_some() {
                self.set_client_redraw_status_bit(cid);
            }
        }
    }

    pub(crate) fn clear_status_redraw_marks(&mut self) {
        for cid in self.status_redraw_clients.drain(..) {
            if let Some(cs) = self.client_store.get_mut(cid) {
                cs.flags.remove(crate::clients::ClientFlags::REDRAWSTATUS);
            }
        }
    }

    pub(crate) fn collect_and_clear_status_redraw_clients(&mut self, out: &mut Vec<ClientId>) {
        out.clear();
        for cid in self.status_redraw_clients.drain(..) {
            let Some(cs) = self.client_store.get_mut(cid) else {
                continue;
            };
            cs.flags.remove(crate::clients::ClientFlags::REDRAWSTATUS);
            if cs
                .flags
                .intersects(crate::clients::ClientFlags::CHECK_MODES_SKIP_FLAGS)
            {
                continue;
            }
            out.push(cid);
        }
        if out.len() > 1 {
            out.sort_unstable();
        }
    }

    pub(crate) fn client_has_message_or_prompt(&self, client: ClientId) -> bool {
        self.modes.client_message(client).is_some()
            || self.alerts.client_message(client).is_some()
            || self.modes.has_client_prompt(client)
    }

    pub(crate) fn client_is_control_or_suspended(&self, client: ClientId) -> bool {
        self.client_store.get(client).is_some_and(|cs| {
            cs.flags
                .intersects(crate::clients::ClientFlags::CHECK_MODES_SKIP_FLAGS)
        })
    }

    pub(crate) fn status_interval_ms(&self, session: SessionId) -> Option<u64> {
        let secs = crate::clients::option_number(
            self,
            Node::Session(OptSessionId(session.raw())),
            b"status-interval",
            15,
        );
        let secs = u64::try_from(secs).ok()?;
        (secs > 0).then(|| secs.saturating_mul(1_000))
    }

    pub(crate) fn cancel_status_timer(&mut self, client: ClientId) {
        self.deadlines
            .cancel_matching(DeadlineTag::StatusInterval, client.raw());
    }

    pub(crate) fn cancel_format_cycle_timer(&mut self, client: ClientId) {
        self.deadlines
            .cancel_matching(DeadlineTag::FormatCycle, client.raw());
    }

    pub(crate) fn start_status_timer(&mut self, client: ClientId, now_ms: u64) {
        self.cancel_status_timer(client);
        let Some(session) = self.state.client(client).and_then(|c| c.session) else {
            return;
        };
        if crate::clients::session_status_lines(self, session) == 0 {
            return;
        }
        if !self.client_has_message_or_prompt(client) {
            self.mark_status_client(client);
        }
        if let Some(interval_ms) = self.status_interval_ms(session) {
            self.deadlines
                .arm_status_interval(client.raw(), now_ms.saturating_add(interval_ms));
        }
    }

    pub(crate) fn start_all_status_timers(&mut self, now_ms: u64) {
        let count = self.clients.len();
        for idx in 0..count {
            let cid = self.clients[idx].id;
            self.start_status_timer(cid, now_ms);
        }
    }

    pub(crate) fn was_terminal_or_control_client(&self, id: ClientId) -> bool {
        self.client_meta(id).is_some()
            || self.removed_client_kinds.iter().any(|&(cid, _)| cid == id)
    }

    pub(crate) fn record_job_output_drop(&mut self, lines: u64, bytes: u64) {
        self.job_output_dropped_lines = self.job_output_dropped_lines.saturating_add(lines);
        self.job_output_dropped_bytes = self.job_output_dropped_bytes.saturating_add(bytes);
    }

    pub(crate) const fn job_output_dropped(&self) -> (u64, u64) {
        (self.job_output_dropped_lines, self.job_output_dropped_bytes)
    }

    pub(crate) const fn set_defer_pruning(&mut self, defer: bool) {
        self.defer_pruning = defer;
    }

    pub(crate) const fn clear_last_pane_meta_mut(&mut self) {
        self.last_pane_meta_mut = None;
    }

    pub(crate) const fn take_last_pane_meta_mut(&mut self) -> Option<PaneId> {
        self.last_pane_meta_mut.take()
    }

    pub(crate) const fn restore_last_pane_meta_mut(&mut self, pane: Option<PaneId>) {
        if self.last_pane_meta_mut.is_none() {
            self.last_pane_meta_mut = pane;
        }
    }

    pub(crate) fn push_pane_mode_with_exit(
        &mut self,
        pane: PaneId,
        kind: PaneModeKind,
        mode: PaneMode,
        exit_action: ModeExitAction,
    ) -> Result<PushResult, Vec<u8>> {
        let result = self.modes.push_pane_mode_with_exit(
            pane,
            kind,
            mode,
            exit_action,
            &mut self.deadlines,
        )?;
        if let Some(window) = self.state.pane(pane).map(|p| p.window) {
            self.mark_status_window(window);
        }
        Ok(result)
    }

    pub(crate) fn pop_pane_mode(&mut self, pane: PaneId) -> Option<PoppedMode> {
        let was_copy = self
            .modes
            .pane_top_mode(pane)
            .is_some_and(PaneModeKind::is_copy_or_view);
        let result = self.modes.pop_pane_mode(pane, &mut self.deadlines);
        if was_copy
            && !self
                .modes
                .pane_top_mode(pane)
                .is_some_and(PaneModeKind::is_copy_or_view)
        {
            self.hide_pane_auto_scrollbar(pane);
        }
        if self.modes.pane_mode_depth(pane) == 0
            && let Ok(index) = self.panes.binary_search_by_key(&pane, |p| p.id)
        {
            self.panes[index].output.unseen_changes = false;
        }
        if result.is_some()
            && let Some(window) = self.state.pane(pane).map(|p| p.window)
        {
            self.mark_status_window(window);
        }
        result
    }

    pub(crate) fn pop_all_pane_modes(&mut self, pane: PaneId) -> Vec<PoppedMode> {
        let result = self.modes.pop_all_pane_modes(pane, &mut self.deadlines);
        self.hide_pane_auto_scrollbar(pane);
        if let Ok(index) = self.panes.binary_search_by_key(&pane, |p| p.id) {
            self.panes[index].output.unseen_changes = false;
        }
        if !result.is_empty()
            && let Some(window) = self.state.pane(pane).map(|p| p.window)
        {
            self.mark_status_window(window);
        }
        result
    }

    fn hide_pane_auto_scrollbar(&mut self, pane: PaneId) {
        self.deadlines
            .cancel_matching(DeadlineTag::ScrollbarAutoHide, pane.raw());
        if let Some(meta) = self.pane_meta_mut(pane) {
            meta.sb_auto_visible = false;
            meta.sb_auto_hover = false;
        }
    }

    pub(crate) fn show_pane_scrollbar_auto_hide(
        &mut self,
        pane: PaneId,
        now_ms: u64,
    ) -> Option<(WindowId, bool)> {
        let win = self.state.pane(pane)?.window;
        let win_node = Node::Window(OptWindowId(win.raw()));
        let sb_mode = self
            .options
            .get(win_node, b"pane-scrollbars")
            .and_then(|(_, entry)| match entry.value {
                multiplexer_options::OptionValue::Scalar(
                    multiplexer_options::ScalarValue::Choice(choice),
                ) => Some(choice),
                _ => None,
            })
            .unwrap_or(0);
        if sb_mode != 1 && sb_mode != 3 {
            return None;
        }
        let timeout_ms = self
            .options
            .get(win_node, b"pane-scrollbars-timeout")
            .and_then(|(_, entry)| match entry.value {
                multiplexer_options::OptionValue::Scalar(
                    multiplexer_options::ScalarValue::Number(n),
                ) => u64::try_from(n).ok(),
                _ => None,
            })
            .unwrap_or(500);
        let changed = self.pane_meta_mut(pane).is_some_and(|meta| {
            let was = meta.sb_auto_visible;
            meta.sb_auto_visible = true;
            !was
        });
        self.deadlines
            .cancel_matching(DeadlineTag::ScrollbarAutoHide, pane.raw());
        let _ = self
            .deadlines
            .arm(
                now_ms.saturating_add(timeout_ms),
                DeadlineTag::ScrollbarAutoHide,
                pane.raw(),
            )
            .ok();
        Some((win, changed))
    }

    pub(crate) fn apply_client_status_message(
        &mut self,
        client: ClientId,
        now_ms: u64,
        message: Vec<u8>,
        delay_ms: u32,
        ignore_keys: bool,
    ) {
        crate::view::snapshot_client_status(self, client, now_ms);
        if let Some(cs) = self.client_store.get_mut(client) {
            cs.flags.insert(crate::clients::ClientFlags::FROZEN);
        }
        self.modes
            .set_client_message_with_flags(client, message, delay_ms > 0 && ignore_keys);
        self.deadlines
            .cancel_matching(DeadlineTag::MessageTimeout, client.raw());
        if delay_ms > 0 {
            let _ = self
                .deadlines
                .arm(
                    now_ms.saturating_add(u64::from(delay_ms)),
                    DeadlineTag::MessageTimeout,
                    client.raw(),
                )
                .ok();
        }
        self.mark_status_client(client);
    }

    pub(crate) fn clear_client_message_and_maybe_unfreeze(&mut self, client: ClientId) {
        let had_message = self.modes.client_message(client).is_some()
            || self.alerts.client_message(client).is_some();
        self.modes.clear_client_message(client);
        self.alerts.clear_client_message(client);
        self.deadlines
            .cancel_matching(DeadlineTag::MessageTimeout, client.raw());
        if !self.modes.has_client_prompt(client)
            && let Some(cs) = self.client_store.get_mut(client)
        {
            cs.flags.remove(crate::clients::ClientFlags::FROZEN);
            cs.saved_status = None;
        }
        if had_message {
            self.mark_status_client(client);
        }
    }

    pub(crate) fn release_stdin_reader(
        &mut self,
        exec_client: crate::context::QueueClient,
        group: u32,
    ) {
        match exec_client {
            crate::context::QueueClient::Cli(_) => {
                if group != 0 && self.cli_stdin_consumed_group == Some(group) {
                    self.cli_stdin_consumed_group = None;
                }
            }
            crate::context::QueueClient::Connected(cid)
            | crate::context::QueueClient::Lent(cid) => {
                if let Some(cs) = self.client_store.get_mut(cid) {
                    cs.stdin_consumed = false;
                }
            }
            crate::context::QueueClient::None => {}
        }
    }

    pub(crate) fn source_depth(&self, client: Option<ClientId>) -> u32 {
        match client {
            None => self.server_source_depth,
            Some(id) => self
                .client_source_depths
                .binary_search_by_key(&id, |&(c, _)| c)
                .ok()
                .map_or(0, |index| self.client_source_depths[index].1),
        }
    }

    pub(crate) fn increment_source_depth(&mut self, client: Option<ClientId>) {
        match client {
            None => self.server_source_depth = self.server_source_depth.saturating_add(1),
            Some(id) => match self
                .client_source_depths
                .binary_search_by_key(&id, |&(c, _)| c)
            {
                Ok(index) => {
                    self.client_source_depths[index].1 =
                        self.client_source_depths[index].1.saturating_add(1);
                }
                Err(index) => self.client_source_depths.insert(index, (id, 1)),
            },
        }
    }

    pub(crate) fn decrement_source_depth(&mut self, client: Option<ClientId>) {
        match client {
            None => self.server_source_depth = self.server_source_depth.saturating_sub(1),
            Some(id) => {
                if let Ok(index) = self
                    .client_source_depths
                    .binary_search_by_key(&id, |&(c, _)| c)
                {
                    let next = self.client_source_depths[index].1.saturating_sub(1);
                    if next == 0 {
                        self.client_source_depths.remove(index);
                    } else {
                        self.client_source_depths[index].1 = next;
                    }
                }
            }
        }
    }

    pub(crate) const fn cfg_finished(&self) -> bool {
        self.cfg_finished
    }

    pub(crate) const fn set_cfg_finished(&mut self, finished: bool) {
        self.cfg_finished = finished;
        if !finished {
            self.startup_source_count = 0;
        }
    }

    pub(crate) const fn startup_source_count(&self) -> u32 {
        self.startup_source_count
    }

    pub(crate) const fn increment_startup_source_count(&mut self) {
        self.startup_source_count = self.startup_source_count.saturating_add(1);
    }

    pub(crate) const fn cfg_causes_len(&self) -> usize {
        self.cfg_causes.len()
    }

    pub(crate) fn push_cfg_cause(&mut self, cause: Vec<u8>) -> Result<(), Vec<u8>> {
        if self.cfg_causes.len() >= CFG_CAUSES_MAX {
            return Err(format!("too many config errors (max {CFG_CAUSES_MAX})").into_bytes());
        }
        self.cfg_causes.push(cause);
        Ok(())
    }

    pub(crate) fn drain_cfg_causes(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.cfg_causes)
    }

    pub(crate) fn pane_meta(&self, id: PaneId) -> Option<&PaneMeta> {
        let index = self.panes.binary_search_by_key(&id, |p| p.id).ok()?;
        Some(&self.panes[index])
    }

    pub(crate) fn pane_meta_mut(&mut self, id: PaneId) -> Option<&mut PaneMeta> {
        let index = self.panes.binary_search_by_key(&id, |p| p.id).ok()?;
        self.last_pane_meta_mut = Some(id);
        Some(&mut self.panes[index])
    }

    pub(crate) fn window_old_layout(&self, id: WindowId) -> Option<&[u8]> {
        let index = self
            .window_old_layouts
            .binary_search_by_key(&id, |&(wid, _)| wid)
            .ok()?;
        Some(self.window_old_layouts[index].1.as_slice())
    }

    pub(crate) fn set_window_old_layout(&mut self, id: WindowId, layout: Option<Vec<u8>>) {
        match (
            self.window_old_layouts
                .binary_search_by_key(&id, |&(wid, _)| wid),
            layout,
        ) {
            (Ok(index), Some(bytes)) => self.window_old_layouts[index].1 = bytes,
            (Err(index), Some(bytes)) => self.window_old_layouts.insert(index, (id, bytes)),
            (Ok(index), None) => {
                self.window_old_layouts.remove(index);
            }
            (Err(_), None) => {}
        }
    }

    pub(crate) fn window_last_preset(&self, id: WindowId) -> Option<Preset> {
        let index = self
            .window_last_presets
            .binary_search_by_key(&id, |&(wid, _)| wid)
            .ok()?;
        Some(self.window_last_presets[index].1)
    }

    pub(crate) fn set_window_last_preset(&mut self, id: WindowId, preset: Preset) {
        match self
            .window_last_presets
            .binary_search_by_key(&id, |&(wid, _)| wid)
        {
            Ok(index) => self.window_last_presets[index].1 = preset,
            Err(index) => self.window_last_presets.insert(index, (id, preset)),
        }
    }

    pub(crate) fn window_menu_last_pos(&self, id: WindowId) -> (u32, u32) {
        let Ok(index) = self
            .window_menu_last_pos
            .binary_search_by_key(&id, |&(wid, _, _)| wid)
        else {
            return (0, 0);
        };
        let (_, x, y) = self.window_menu_last_pos[index];
        (x, y)
    }

    pub(crate) fn set_window_menu_last_pos(&mut self, id: WindowId, x: u32, y: u32) {
        match self
            .window_menu_last_pos
            .binary_search_by_key(&id, |&(wid, _, _)| wid)
        {
            Ok(index) => self.window_menu_last_pos[index] = (id, x, y),
            Err(index) => self.window_menu_last_pos.insert(index, (id, x, y)),
        }
    }

    pub(crate) fn client_current_window(&self, client: ClientId) -> Option<WindowId> {
        let sid = self.state.client(client)?.session?;
        let sess = self.state.session(sid)?;
        Some(
            self.state
                .window_link(sid, sess.current_window_index)?
                .window,
        )
    }

    pub(crate) fn window_redraw_clients(&self, window: WindowId) -> Vec<ClientId> {
        let mut out = Vec::new();
        for meta in &self.clients {
            if meta.kind == crate::io::ClientKind::Terminal
                && self.client_current_window(meta.id) == Some(window)
            {
                out.push(meta.id);
            }
        }
        out
    }

    pub(crate) fn reconcile(&mut self) {
        self.reconcile_at(0);
    }

    pub(crate) fn reconcile_at(&mut self, now_ms: u64) {
        if self.defer_pruning {
            self.reconcile_events_phase1(now_ms);
            return;
        }
        if self.state.has_pending_events() {
            self.reconcile_events_phase1(now_ms);
            self.reconcile_events_phase3();
        }
    }

    pub(crate) fn reconcile_events_phase1(&mut self, now_ms: u64) {
        if !self.state.has_unapplied_events() {
            return;
        }
        let total = self.state.events().len();
        let unapplied = self.state.unapplied_events().len();
        let start = total - unapplied;
        for idx in start..total {
            let event = self.state.events()[idx];
            match event {
                StateEvent::SessionCreated { session } => self.on_session_created(session, now_ms),
                StateEvent::WindowCreated { window, .. } => self.on_window_created(window),
                _ => {}
            }
        }
        let mut link_membership_changed = false;
        let mut sync_flags = SyncSourceFlags::default();
        for idx in start..total {
            let event = self.state.events()[idx];
            if matches!(
                event,
                StateEvent::WindowLinked { .. }
                    | StateEvent::WindowUnlinked { .. }
                    | StateEvent::SessionClosed { .. }
            ) {
                link_membership_changed = true;
            }
            if let StateEvent::WindowLinked {
                session,
                index,
                window,
                sync_source: Some(source),
                ..
            } = event
                && session != source
            {
                let flags = sync_flags.lookup(&self.alerts, source, index);
                self.alerts
                    .set_window_linked_flags(session, index, window, flags);
                self.mark_status_for_state_event(event);
                continue;
            }
            sync_flags.clear();
            self.apply_phase1_event(event, now_ms);
        }
        if link_membership_changed {
            self.alerts.prune_stale_links(&self.state);
        }
        self.state.mark_events_applied();
    }

    pub(crate) fn reconcile_events_phase3(&mut self) {
        let total = self.state.events().len();
        for idx in 0..total {
            let event = self.state.events()[idx];
            self.apply_phase3_event(event);
        }
        self.removed_client_kinds.clear();
        self.state.clear_events();
    }

    pub(crate) fn prune_closed_for_facts_pause(&mut self) {
        let total = self.state.events().len();
        for idx in 0..total {
            match self.state.events()[idx] {
                StateEvent::WindowClosed { window, .. } => {
                    self.modes.remove_window(window);
                }
                StateEvent::PaneClosed { pane, .. } => {
                    if let Ok(index) = self.panes.binary_search_by_key(&pane, |p| p.id) {
                        self.panes.remove(index);
                    }
                    self.deadlines
                        .cancel_matching(DeadlineTag::ScrollbarAutoHide, pane.raw());
                    self.modes.remove_pane(pane, &mut self.deadlines);
                }
                StateEvent::ClientDisconnected { client, .. } => {
                    if let Ok(pos) = self.clients.binary_search_by_key(&client, |c| c.id) {
                        self.clients.remove(pos);
                    }
                    self.deadlines
                        .cancel_matching(DeadlineTag::MessageTimeout, client.raw());
                    self.cancel_status_timer(client);
                    self.cancel_format_cycle_timer(client);
                    self.modes.remove_client(client, &mut self.deadlines);
                }
                _ => {}
            }
        }
    }

    fn on_session_created(&mut self, session: SessionId, now_ms: u64) {
        if let Err(pos) = self.synced_sessions.binary_search(&session) {
            self.synced_sessions.insert(pos, session);
            self.options
                .add_session(OptSessionId(session.raw()))
                .expect("session count bounded by state limits");
            self.environment
                .add_session(SessionKey::new(session.raw()))
                .expect("environment session count bounded by state limits");
        }
        self.client_store.on_session_created(session, now_ms);
    }

    fn on_window_created(&mut self, window: WindowId) {
        if let Err(pos) = self.synced_windows.binary_search(&window) {
            self.synced_windows.insert(pos, window);
            self.options
                .add_window(OptWindowId(window.raw()))
                .expect("window count bounded by state limits");
        }
        self.sync_window_layout_options(window);
        self.alerts.on_window_created(window);
    }

    fn on_pane_created(&mut self, window: WindowId, pane: PaneId, now_ms: u64) {
        match self
            .synced_panes
            .binary_search_by_key(&pane, |&(pid, _)| pid)
        {
            Ok(pos) => {
                if self.synced_panes[pos].1 != window {
                    self.synced_panes[pos].1 = window;
                    self.options
                        .reparent_pane(OptPaneId(pane.raw()), OptWindowId(window.raw()));
                }
            }
            Err(pos) => {
                self.synced_panes.insert(pos, (pane, window));
                self.options
                    .add_pane(OptPaneId(pane.raw()), OptWindowId(window.raw()))
                    .expect("pane count bounded by state limits");
                if let Err(meta_pos) = self.panes.binary_search_by_key(&pane, |p| p.id) {
                    let mut meta = PaneMeta::new(pane);
                    if !self.host_info.host.is_empty() {
                        meta.title = crate::names::clean_name(&self.host_info.host);
                    }
                    self.panes.insert(meta_pos, meta);
                    self.refresh_pane_scrollbar_size(now_ms, pane);
                }
            }
        }
        self.sync_pane_layout_border(window, pane);
        self.sync_pane_layout_scrollbar(window, pane);
        self.alerts.on_pane_created(pane, window);
    }

    pub(crate) fn refresh_pane_scrollbar_size(&mut self, now_ms: u64, pane: PaneId) {
        let size = crate::view::expand_pane_scrollbar_size(self, now_ms, pane);
        if let Some(meta) = self.pane_meta_mut(pane) {
            meta.scrollbar = size;
        }
        if let Some(window) = self.state.pane(pane).map(|snapshot| snapshot.window) {
            self.sync_pane_layout_scrollbar(window, pane);
        }
    }

    fn sync_pane_layout_scrollbar(&mut self, window: WindowId, pane: PaneId) {
        let size = self
            .pane_meta(pane)
            .map_or(ScrollbarSize::DEFAULT, |meta| meta.scrollbar);
        drop(self.state.set_pane_layout_scrollbar(
            window,
            pane,
            size.width.saturating_add(size.pad),
        ));
    }

    fn on_pane_moved(&mut self, pane: PaneId, new_window: WindowId) {
        if let Ok(pos) = self
            .synced_panes
            .binary_search_by_key(&pane, |&(pid, _)| pid)
            && self.synced_panes[pos].1 != new_window
        {
            self.synced_panes[pos].1 = new_window;
            self.options
                .reparent_pane(OptPaneId(pane.raw()), OptWindowId(new_window.raw()));
        }
        self.sync_pane_layout_border(new_window, pane);
        self.sync_pane_layout_scrollbar(new_window, pane);
        self.alerts.on_pane_moved(pane, new_window);
    }

    pub(crate) fn sync_window_layout_options(&mut self, window: WindowId) {
        let node = Node::Window(OptWindowId(window.raw()));
        let base = self
            .options
            .get(node, b"pane-base-index")
            .and_then(|(_, entry)| match entry.value {
                multiplexer_options::OptionValue::Scalar(
                    multiplexer_options::ScalarValue::Number(n),
                ) => u32::try_from(n).ok(),
                _ => None,
            })
            .unwrap_or(0);
        drop(self.state.set_window_pane_base_index(window, base));
        let border_status = self
            .options
            .get(node, b"pane-border-status")
            .and_then(|(_, entry)| match entry.value {
                multiplexer_options::OptionValue::Scalar(
                    multiplexer_options::ScalarValue::Choice(c),
                ) => Some(match c {
                    1 => multiplexer_state::BorderStatus::Top,
                    2 => multiplexer_state::BorderStatus::Bottom,
                    _ => multiplexer_state::BorderStatus::Off,
                }),
                _ => None,
            })
            .unwrap_or(multiplexer_state::BorderStatus::Off);
        drop(self.state.set_window_border_status(window, border_status));
        let always = crate::view::read_choice(
            &self.options,
            node,
            b"pane-scrollbars",
            crate::view::PANE_SCROLLBARS_OFF,
        ) == crate::view::PANE_SCROLLBARS_ALWAYS;
        let on_left = crate::view::read_choice(&self.options, node, b"pane-scrollbars-position", 0)
            == crate::view::PANE_SCROLLBARS_LEFT;
        let scrollbars = match (always, on_left) {
            (false, _) => multiplexer_layout::ScrollbarReserve::Off,
            (true, true) => multiplexer_layout::ScrollbarReserve::Left,
            (true, false) => multiplexer_layout::ScrollbarReserve::Right,
        };
        drop(self.state.set_window_pane_reserve(
            window,
            multiplexer_layout::PaneReserve {
                scrollbars,
                status_row: status_row(border_status),
            },
        ));
    }

    pub(crate) fn sync_all_window_layout_options(&mut self) {
        let mut windows = Vec::new();
        self.state.collect_windows(&mut windows);
        for wid in windows {
            self.sync_window_layout_options(wid);
        }
    }

    pub(crate) fn sync_pane_layout_border(&mut self, window: WindowId, pane: PaneId) {
        let border = self
            .options
            .get(Node::Pane(OptPaneId(pane.raw())), b"pane-border-lines")
            .and_then(|(_, entry)| match entry.value {
                multiplexer_options::OptionValue::Scalar(
                    multiplexer_options::ScalarValue::Choice(c),
                ) => Some(if c == 6 {
                    multiplexer_layout::FloatingBorder::None
                } else {
                    multiplexer_layout::FloatingBorder::Bordered
                }),
                _ => None,
            })
            .unwrap_or(multiplexer_layout::FloatingBorder::Bordered);
        drop(self.state.set_pane_layout_border(window, pane, border));
    }

    pub(crate) fn sync_all_pane_layout_borders(&mut self) {
        let mut panes = Vec::new();
        self.state.collect_pane_windows(&mut panes);
        for (pid, wid) in panes {
            self.sync_pane_layout_border(wid, pid);
        }
    }

    fn on_pane_resized(
        &mut self,
        pane: PaneId,
        old_width: u32,
        old_height: u32,
        width: u32,
        height: u32,
    ) {
        if let Ok(index) = self.panes.binary_search_by_key(&pane, |p| p.id) {
            if width != old_width {
                self.panes[index].tabs = None;
            }
            if height != old_height {
                self.panes[index].scroll_region = None;
            }
        }
    }

    fn on_window_resized(&mut self, window: WindowId, width: u32, height: u32) {
        if self.modes.resize_window_menu(window, width, height)
            && !self.pending_window_redraws.contains(&window)
        {
            self.pending_window_redraws.push(window);
        }
    }

    fn apply_phase1_event(&mut self, event: StateEvent, now_ms: u64) {
        match event {
            StateEvent::PaneCreated {
                window,
                pane,
                respawn: false,
            } => self.on_pane_created(window, pane, now_ms),
            StateEvent::PaneResized {
                pane,
                old_width,
                old_height,
                width,
                height,
                ..
            } => self.on_pane_resized(pane, old_width, old_height, width, height),
            StateEvent::WindowResized {
                window,
                width,
                height,
                ..
            } => self.on_window_resized(window, width, height),
            StateEvent::PaneMoved {
                pane, new_window, ..
            } => self.on_pane_moved(pane, new_window),
            other => self.apply_phase1_alert_event(other),
        }
        self.mark_status_for_state_event(event);
    }

    fn mark_status_for_state_event(&mut self, event: StateEvent) {
        match event {
            StateEvent::PaneCreated { window, .. }
            | StateEvent::WindowRenamed { window, .. }
            | StateEvent::WindowPaneChanged { window, .. }
            | StateEvent::WindowAlertsCleared { window } => self.mark_status_window(window),
            StateEvent::PaneClosed { window, .. }
            | StateEvent::WindowResized { window, .. }
            | StateEvent::WindowLayoutChanged { window }
            | StateEvent::WindowZoomed { window }
            | StateEvent::WindowUnzoomed { window } => self.mark_redraw_window(window),
            StateEvent::PaneMoved {
                old_window,
                new_window,
                ..
            } => {
                self.mark_redraw_window(old_window);
                self.mark_status_window(new_window);
            }
            StateEvent::WindowLinked { session, .. }
            | StateEvent::WindowUnlinked { session, .. } => {
                self.mark_status_session_group(session);
            }
            StateEvent::LinksSwapped {
                src_session,
                dst_session,
                ..
            } => {
                self.mark_status_session_group(src_session);
                if dst_session != src_session {
                    self.mark_status_session_group(dst_session);
                }
            }
            StateEvent::LinkReindexed { session, .. }
            | StateEvent::SessionRenamed { session, .. }
            | StateEvent::SessionWindowChanged { session, .. }
            | StateEvent::SessionAlertsCleared { session } => self.mark_status_session(session),
            StateEvent::MarkedPaneChanged { change } => {
                if let Some(old_pane) = change.old_pane
                    && let Some(old_win) = self.state.pane(old_pane).map(|p| p.window)
                    && old_win != change.active_window
                {
                    self.mark_status_window(old_win);
                }
                self.mark_status_window(change.active_window);
            }
            StateEvent::ClientSessionChanged { client, .. } => self.mark_status_client(client),
            StateEvent::PaneResized { .. }
            | StateEvent::WindowCreated { .. }
            | StateEvent::WindowClosed { .. }
            | StateEvent::GroupDuplicateLinkDropped { .. }
            | StateEvent::SessionCreated { .. }
            | StateEvent::SessionClosed { .. }
            | StateEvent::SessionAddedToGroup { .. }
            | StateEvent::SessionRemovedFromGroup { .. }
            | StateEvent::ClientConnected { .. }
            | StateEvent::ClientSessionCleared { .. }
            | StateEvent::ClientDisconnected { .. } => {}
        }
    }

    fn apply_phase1_alert_event(&mut self, event: StateEvent) {
        match event {
            StateEvent::WindowLinked {
                session,
                index,
                window,
                sync_source,
                ..
            } => self.on_window_linked_alerts(session, index, window, sync_source),
            StateEvent::WindowUnlinked {
                session,
                index,
                window,
                ..
            } => self.alerts.on_window_unlinked(session, index, window),
            StateEvent::LinkReindexed {
                session,
                old_index,
                new_index,
                window,
            } => self
                .alerts
                .on_link_reindexed(session, old_index, new_index, window),
            StateEvent::LinksSwapped {
                src_session,
                src_index,
                src_window,
                dst_session,
                dst_index,
                dst_window,
            } => self.alerts.on_links_swapped(
                src_session,
                src_index,
                src_window,
                dst_session,
                dst_index,
                dst_window,
            ),
            StateEvent::SessionAlertsCleared { session } => {
                self.alerts.clear_session_flags(session);
            }
            StateEvent::WindowAlertsCleared { window } => self.alerts.clear_window_flags(window),
            StateEvent::PaneClosed { pane, .. } => self.alerts.on_pane_closed(pane),
            StateEvent::WindowClosed { window, .. } => {
                self.alerts.on_window_closed(window, &mut self.deadlines);
            }
            StateEvent::ClientDisconnected { client, .. } => {
                self.alerts.on_client_disconnected(client);
            }
            _ => {}
        }
    }

    fn on_window_linked_alerts(
        &mut self,
        session: SessionId,
        index: u32,
        window: WindowId,
        sync_source: Option<SessionId>,
    ) {
        if let Some(src) = sync_source {
            let flags = self.alerts.window_alert_flags(src, index);
            self.alerts
                .set_window_linked_flags(session, index, window, flags);
        } else {
            self.alerts
                .on_window_linked_with_flags(session, index, window, AlertFlags::NONE);
        }
    }

    fn apply_phase3_event(&mut self, event: StateEvent) {
        match event {
            StateEvent::SessionClosed { session, .. } => self.prune_closed_session(session),
            StateEvent::WindowClosed { window, .. } => self.prune_closed_window(window),
            StateEvent::PaneClosed { pane, .. } => self.prune_closed_pane(pane),
            StateEvent::ClientDisconnected { client, .. } => self.prune_disconnected_client(client),
            _ => {}
        }
    }

    fn prune_closed_session(&mut self, session: SessionId) {
        if let Ok(pos) = self.synced_sessions.binary_search(&session) {
            self.synced_sessions.remove(pos);
        }
        self.options.remove_session(OptSessionId(session.raw()));
        let _ = self
            .environment
            .remove_session(SessionKey::new(session.raw()));
        self.hooks.on_session_closed(session, &mut self.deadlines);
        self.client_store
            .on_session_closed(session, &self.state, &mut self.clients);
    }

    fn prune_closed_window(&mut self, window: WindowId) {
        if let Ok(pos) = self.synced_windows.binary_search(&window) {
            self.synced_windows.remove(pos);
        }
        self.options.remove_window(OptWindowId(window.raw()));
        if let Ok(idx) = self
            .window_old_layouts
            .binary_search_by_key(&window, |&(wid, _)| wid)
        {
            self.window_old_layouts.remove(idx);
        }
        if let Ok(idx) = self
            .window_last_presets
            .binary_search_by_key(&window, |&(wid, _)| wid)
        {
            self.window_last_presets.remove(idx);
        }
        if let Ok(idx) = self
            .window_menu_last_pos
            .binary_search_by_key(&window, |&(wid, _, _)| wid)
        {
            self.window_menu_last_pos.remove(idx);
        }
        self.modes.remove_window(window);
        self.hooks.on_window_closed(window, &mut self.deadlines);
        self.client_store.on_window_closed(window);
    }

    fn prune_closed_pane(&mut self, pane: PaneId) {
        if let Ok(pos) = self
            .synced_panes
            .binary_search_by_key(&pane, |&(pid, _)| pid)
        {
            self.synced_panes.remove(pos);
        }
        self.options.remove_pane(OptPaneId(pane.raw()));
        if let Ok(index) = self.panes.binary_search_by_key(&pane, |p| p.id) {
            self.panes.remove(index);
        }
        self.deadlines
            .cancel_matching(DeadlineTag::ScrollbarAutoHide, pane.raw());
        self.modes.remove_pane(pane, &mut self.deadlines);
        self.hooks.on_pane_closed(pane, &mut self.deadlines);
        self.client_store.on_pane_closed(pane);
    }

    fn prune_disconnected_client(&mut self, client: ClientId) {
        if let Ok(pos) = self.clients.binary_search_by_key(&client, |c| c.id) {
            self.clients.remove(pos);
        }
        if let Ok(pos) = self
            .client_source_depths
            .binary_search_by_key(&client, |&(c, _)| c)
        {
            self.client_source_depths.remove(pos);
        }
        self.deadlines
            .cancel_matching(DeadlineTag::MessageTimeout, client.raw());
        self.cancel_status_timer(client);
        self.cancel_format_cycle_timer(client);
        self.modes.remove_client(client, &mut self.deadlines);
        self.client_store.on_client_disconnected(client);
    }

    pub(crate) fn check_invariants(&self) -> Result<(), EngineInvariantError> {
        self.state
            .check_invariants()
            .map_err(EngineInvariantError::State)?;
        let mut sessions = Vec::new();
        self.state.collect_sessions(&mut sessions);
        for &sid in &sessions {
            if self
                .options
                .tree(Node::Session(OptSessionId(sid.raw())))
                .is_none()
            {
                return Err(EngineInvariantError::MissingSessionOptions { session: sid });
            }
            if !self.environment.has_session(SessionKey::new(sid.raw())) {
                return Err(EngineInvariantError::MissingSessionEnvironment { session: sid });
            }
        }
        let mut windows = Vec::new();
        self.state.collect_windows(&mut windows);
        for &wid in &windows {
            if self
                .options
                .tree(Node::Window(OptWindowId(wid.raw())))
                .is_none()
            {
                return Err(EngineInvariantError::MissingWindowOptions { window: wid });
            }
        }
        let mut panes = Vec::new();
        self.state.collect_pane_windows(&mut panes);
        for &(pid, wid) in &panes {
            let opt_pid = OptPaneId(pid.raw());
            if self.options.tree(Node::Pane(opt_pid)).is_none() {
                return Err(EngineInvariantError::MissingPaneOptions { pane: pid });
            }
            if self.options.parent(Node::Pane(opt_pid))
                != Some(Node::Window(OptWindowId(wid.raw())))
            {
                return Err(EngineInvariantError::PaneOptionParentMismatch {
                    pane: pid,
                    expected: wid,
                });
            }
        }
        if self.panes.len() != panes.len() {
            return Err(EngineInvariantError::PaneMetaMismatch {
                expected: panes.len(),
                actual: self.panes.len(),
            });
        }
        let client_count = self.state.client_count() as usize;
        if self.clients.len() != client_count {
            return Err(EngineInvariantError::ClientMetaMismatch {
                expected: client_count,
                actual: self.clients.len(),
            });
        }
        for wid in self.modes.window_menu_ids() {
            if self.state.window(wid).is_none() {
                return Err(EngineInvariantError::OrphanWindowMenu { window: wid });
            }
        }
        self.modes.check_updatable_mode_count();
        self.check_client_timer_invariants();
        Ok(())
    }

    fn check_client_timer_invariants(&self) {
        for cid in self.deadlines.status_timer_targets() {
            assert!(
                self.state.client(ClientId::new(cid)).is_some(),
                "orphan status timer for missing client {cid}"
            );
        }
        for cid in self.deadlines.cycle_timer_targets() {
            assert!(
                self.state.client(ClientId::new(cid)).is_some(),
                "orphan format cycle timer for missing client {cid}"
            );
        }
    }
}

fn build_environment(sessions: u32, global_entries: &[Vec<u8>]) -> environment::Store {
    let env_limits = environment::Limits {
        sessions,
        variables: environment::VARIABLES_MAX,
        name_bytes: environment::NAME_BYTES_MAX,
        value_bytes: environment::VALUE_BYTES_MAX,
        total_bytes: environment::TOTAL_BYTES_MAX,
    };
    let mut store =
        environment::Store::try_new(env_limits).expect("environment limits fit maximums");
    for entry in global_entries {
        if store.global_mut().put(entry, Visibility::Visible).is_err() {
            break;
        }
    }
    store
}

fn clamp_time_zone(time_zone: Option<&[u8]>) -> Option<Vec<u8>> {
    time_zone.map(|tz| tz[..tz.len().min(PANE_FACT_BYTES_MAX)].to_vec())
}

fn clamp_option_bytes(bytes: &[u8]) -> Vec<u8> {
    let limit = multiplexer_options::VALUE_BYTES_MAX as usize;
    bytes[..bytes.len().min(limit)].to_vec()
}

fn non_ascii_key_point(key: KeyCode) -> Option<u32> {
    let ch = key.unicode_char()?;
    let point = u32::from(ch);
    (point >= 128).then_some(point)
}

fn parse_codepoint_width_rule(raw: &[u8]) -> Option<CodepointWidthRule> {
    let bytes = match raw.iter().position(|&b| b == 0) {
        Some(pos) => &raw[..pos],
        None => raw,
    };
    let eq = bytes.iter().position(|&b| b == b'=')?;
    let lhs = &bytes[..eq];
    let rhs = &bytes[eq + 1..];
    let width_val = parse_strtonum(rhs, 0, 2).ok()?;
    let width = u8::try_from(width_val).ok()?;
    if let Some(rest) = lhs.strip_prefix(b"U+") {
        let (start, rem) = parse_hex_codepoint_prefix(rest)?;
        let end = if let Some(after_dash) = rem.strip_prefix(b"-") {
            let end_rest = after_dash.strip_prefix(b"U+")?;
            let (end_cp, end_rem) = parse_hex_codepoint_prefix(end_rest)?;
            if !end_rem.is_empty() || end_cp < start {
                return None;
            }
            end_cp
        } else {
            if !rem.is_empty() {
                return None;
            }
            start
        };
        return Some(CodepointWidthRule { start, end, width });
    }
    let text = std::str::from_utf8(lhs).ok()?;
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let point = u32::from(ch);
    if point == 0 {
        return None;
    }
    Some(CodepointWidthRule {
        start: point,
        end: point,
        width,
    })
}

fn parse_hex_codepoint_prefix(mut input: &[u8]) -> Option<(u32, &[u8])> {
    if input.is_empty() {
        return None;
    }
    while let Some(&first) = input.first() {
        if matches!(first, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
            input = &input[1..];
        } else {
            break;
        }
    }
    if let Some(rest) = input.strip_prefix(b"+") {
        input = rest;
    }
    if let Some(rest) = input
        .strip_prefix(b"0x")
        .or_else(|| input.strip_prefix(b"0X"))
    {
        if rest.first().is_some_and(u8::is_ascii_hexdigit) {
            input = rest;
        } else {
            return None;
        }
    }
    let mut value: u64 = 0;
    let mut digits = 0usize;
    let mut overflow = false;
    while let Some(&byte) = input.first() {
        let digit = match byte {
            b'0'..=b'9' => u64::from(byte - b'0'),
            b'a'..=b'f' => u64::from(byte - b'a' + 10),
            b'A'..=b'F' => u64::from(byte - b'A' + 10),
            _ => break,
        };
        digits += 1;
        if let Some(next) = value.checked_mul(16).and_then(|v| v.checked_add(digit)) {
            value = next;
        } else {
            overflow = true;
        }
        input = &input[1..];
    }
    if digits == 0 || overflow || value == 0 || value > 0x7fff_ffff {
        return None;
    }
    let point = u32::try_from(value).ok()?;
    Some((point, input))
}
