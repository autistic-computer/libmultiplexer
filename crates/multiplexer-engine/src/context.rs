use std::{borrow::Cow, error::Error, fmt};

use multiplexer_lang::{Command, CommandAlias, CommandKind, CommandValue, ParseEnv, print_list};
use multiplexer_layout::Preset;
use multiplexer_options::OptionStore;
use multiplexer_state::{
    ClientId, Limits, LimitsError, NAME_BYTES_MAX, PaneId, State, WindowId, WindowLinkSnapshot,
    buffers, environment,
    find::{self, FindContext, FindFlags, FindOutcome, FindState, FindType},
    keys,
};
use multiplexer_text::key::KeyCode;

use crate::{
    alerts::AlertsState,
    clients::ClientFlags,
    deadline::{DeadlineQueue, DeadlineTag},
    expand::ExpandError,
    format_jobs::FORMAT_TAG_NONE,
    format_lookup::{
        LOOKUP_EXTRA_FORMATS_MAX, LOOKUP_EXTRA_LOCALS_MAX, StoreRefs, query_from_view,
    },
    hooks::{self, HookState, QueueHookContext, WaitRequest},
    io::{
        Caller, CompletionOutcome, Difference, OUTPUT_REQUEST_LIMIT_MESSAGE,
        OUTPUT_REQUEST_LIMIT_TEXT, Output, PaneFactQuery, PromptFreeze, REPLY_BYTES_MAX,
        REPLY_LINES_MAX, Request, RequestId, RequestKind, ResolvedFactValue, StagedRequests,
        allocate_request_id,
    },
    modes::{ModeStore, MouseEventData, PromptOwner},
    stores::{ClientMeta, EngineStartup, HostInfo, PaneMeta, Stores},
    variables::{FormatTarget, VariableFn},
    view,
};

const CALLER_PATH_BYTES_MAX: usize = 65_536;
/// The most output lines one command can buffer via
/// [`CommandContext::print_line`].
pub const CONTEXT_LINES_MAX: usize = 65_536;
/// The most bytes of output lines one command can buffer via
/// [`CommandContext::print_line`].
pub const CONTEXT_LINES_BYTES_MAX: usize = 16 * 1024 * 1024;
/// The largest raw reply accepted by [`CommandContext::print_raw`], in bytes.
pub const CONTEXT_RAW_BYTES_MAX: usize = 16 * 1024 * 1024;
/// The most non-fatal errors one command can buffer via
/// [`CommandContext::print_error`].
pub const ASYNC_ERRORS_MAX: usize = 4_096;
/// The most queued commands, callbacks or delayed jobs one command can stage.
pub const CONTEXT_EFFECTS_MAX: usize = 4_096;
pub(crate) const DIFF_CONTEXT_EFFECTS_LIMIT: &str = "limit.engine.context-effects";

const _: () = assert!(CONTEXT_LINES_MAX > 0);
const _: () = assert!(CONTEXT_LINES_MAX <= REPLY_LINES_MAX);
const _: () = assert!(CONTEXT_LINES_BYTES_MAX <= REPLY_BYTES_MAX);
const _: () = assert!(CONTEXT_RAW_BYTES_MAX <= REPLY_BYTES_MAX);
const _: () = assert!(CONTEXT_RAW_BYTES_MAX > 0);
const _: () = assert!(ASYNC_ERRORS_MAX > 0);
const _: () = assert!(CONTEXT_EFFECTS_MAX > 0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExpectedCompletion {
    StartPane(PaneId),
    RunJob,
    ReadFile,
    WriteFile,
    GlobPaths,
    CopyModeAction,
    CapturePane,
    ClearPaneHistory,
    OpenPanePipe,
    TrimPaneHistory,
    FeedPaneInput(PaneId),
    QueryPaneFacts,
    OpenPopup,
    CreateTempFile,
    LookupAccount,
    LookupAccountNames,
    QueryTerminals,
    QueryJobs,
    CheckExecutable,
}

impl ExpectedCompletion {
    pub(crate) const fn from_request(kind: &RequestKind) -> Option<Self> {
        match kind {
            RequestKind::StartPane { pane, .. } => Some(Self::StartPane(*pane)),
            RequestKind::RunJob { .. } => Some(Self::RunJob),
            RequestKind::ReadFile { .. } => Some(Self::ReadFile),
            RequestKind::WriteFile { .. } => Some(Self::WriteFile),
            RequestKind::GlobPaths { .. } => Some(Self::GlobPaths),
            RequestKind::CopyModeAction { .. } => Some(Self::CopyModeAction),
            RequestKind::CapturePane { .. } => Some(Self::CapturePane),
            RequestKind::ClearPaneHistory { .. } => Some(Self::ClearPaneHistory),
            RequestKind::OpenPanePipe { .. } => Some(Self::OpenPanePipe),
            RequestKind::TrimPaneHistory { .. } => Some(Self::TrimPaneHistory),
            RequestKind::FeedPaneInput { pane, .. } => Some(Self::FeedPaneInput(*pane)),
            RequestKind::QueryPaneFacts { .. } => Some(Self::QueryPaneFacts),
            RequestKind::OpenPopup { .. } => Some(Self::OpenPopup),
            RequestKind::CreateTempFile { .. } => Some(Self::CreateTempFile),
            RequestKind::LookupAccount { .. } => Some(Self::LookupAccount),
            RequestKind::LookupAccountNames { .. } => Some(Self::LookupAccountNames),
            RequestKind::QueryTerminals { .. } => Some(Self::QueryTerminals),
            RequestKind::QueryJobs => Some(Self::QueryJobs),
            RequestKind::CheckExecutable { .. } => Some(Self::CheckExecutable),
            RequestKind::ResizePane { .. }
            | RequestKind::WritePane { .. }
            | RequestKind::ResetPane { .. }
            | RequestKind::ClosePane { .. }
            | RequestKind::CancelJob { .. }
            | RequestKind::PaneViewLine { .. }
            | RequestKind::ClientBytes { .. }
            | RequestKind::DetachClient { .. }
            | RequestKind::SuspendClient { .. }
            | RequestKind::LockClient { .. }
            | RequestKind::ExecClient { .. }
            | RequestKind::RedrawClient { .. }
            | RequestKind::QueryClipboard { .. }
            | RequestKind::QueryTerminalColours { .. }
            | RequestKind::ReportPaneColours { .. }
            | RequestKind::ClientMessage { .. }
            | RequestKind::PromptOpened { .. }
            | RequestKind::EndClient { .. }
            | RequestKind::SetClipboard { .. }
            | RequestKind::ClosePanePipe { .. }
            | RequestKind::CancelPaneInput { .. }
            | RequestKind::ResizePopup { .. }
            | RequestKind::WritePopup { .. }
            | RequestKind::ClosePopup { .. }
            | RequestKind::RemoveFile { .. }
            | RequestKind::StopServer => None,
        }
    }

    pub(crate) const fn matches(self, outcome: &CompletionOutcome<'_>) -> bool {
        match outcome {
            CompletionOutcome::Failed { .. } => true,
            CompletionOutcome::Started { .. } => matches!(self, Self::StartPane(_)),
            CompletionOutcome::JobFinished { .. } => matches!(self, Self::RunJob),
            CompletionOutcome::FileRead { .. } => matches!(self, Self::ReadFile),
            CompletionOutcome::FileWritten => matches!(self, Self::WriteFile),
            CompletionOutcome::GlobMatched { .. } => matches!(self, Self::GlobPaths),
            CompletionOutcome::CopyModeDone { .. } => matches!(self, Self::CopyModeAction),
            CompletionOutcome::PaneCaptured { .. } => matches!(self, Self::CapturePane),
            CompletionOutcome::PaneHistoryCleared => matches!(self, Self::ClearPaneHistory),
            CompletionOutcome::PaneHistoryTrimmed => matches!(self, Self::TrimPaneHistory),
            CompletionOutcome::PipeOpened { .. } => matches!(self, Self::OpenPanePipe),
            CompletionOutcome::PaneInputFinished => matches!(self, Self::FeedPaneInput(_)),
            CompletionOutcome::PaneFacts { .. } => matches!(self, Self::QueryPaneFacts),
            CompletionOutcome::PopupOpened => matches!(self, Self::OpenPopup),
            CompletionOutcome::TempFileCreated { .. } => matches!(self, Self::CreateTempFile),
            CompletionOutcome::AccountResolved { .. } => matches!(self, Self::LookupAccount),
            CompletionOutcome::AccountNamesResolved { .. } => {
                matches!(self, Self::LookupAccountNames)
            }
            CompletionOutcome::TerminalsReport { .. } => matches!(self, Self::QueryTerminals),
            CompletionOutcome::JobsReport { .. } => matches!(self, Self::QueryJobs),
            CompletionOutcome::ExecutableChecked { .. } => matches!(self, Self::CheckExecutable),
        }
    }
}

/// Owned copy of a [`Caller`]'s working directory, home and environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnedCaller {
    pub directory: Option<Vec<u8>>,
    pub home: Option<Vec<u8>>,
    pub environment: Vec<(Vec<u8>, Vec<u8>)>,
}

impl OwnedCaller {
    pub(crate) fn from_caller(caller: Caller<'_>) -> Result<Self, Vec<u8>> {
        if let Some(dir) = caller.directory
            && dir.len() > CALLER_PATH_BYTES_MAX
        {
            return Err(
                format!("caller directory too long (max {CALLER_PATH_BYTES_MAX} bytes)")
                    .into_bytes(),
            );
        }
        if let Some(home) = caller.home
            && home.len() > CALLER_PATH_BYTES_MAX
        {
            return Err(
                format!("caller home too long (max {CALLER_PATH_BYTES_MAX} bytes)").into_bytes(),
            );
        }
        if caller.environment.len() > environment::VARIABLES_MAX as usize {
            return Err(format!(
                "too many caller environment variables (max {})",
                environment::VARIABLES_MAX
            )
            .into_bytes());
        }
        let mut total_bytes: usize = 0;
        let mut env_pairs = Vec::with_capacity(caller.environment.len());
        for &(name, value) in caller.environment {
            if name.len() > environment::NAME_BYTES_MAX as usize {
                return Err(format!(
                    "caller environment name too long (max {} bytes)",
                    environment::NAME_BYTES_MAX
                )
                .into_bytes());
            }
            if value.len() > environment::VALUE_BYTES_MAX as usize {
                return Err(format!(
                    "caller environment value too long (max {} bytes)",
                    environment::VALUE_BYTES_MAX
                )
                .into_bytes());
            }
            total_bytes = total_bytes
                .saturating_add(name.len())
                .saturating_add(value.len());
            if total_bytes > environment::TOTAL_BYTES_MAX as usize {
                return Err(format!(
                    "caller environment too large (max {} bytes)",
                    environment::TOTAL_BYTES_MAX
                )
                .into_bytes());
            }
            env_pairs.push((name.to_vec(), value.to_vec()));
        }
        Ok(Self {
            directory: caller.directory.map(<[u8]>::to_vec),
            home: caller.home.map(<[u8]>::to_vec),
            environment: env_pairs,
        })
    }

    fn tmux_pane(&self) -> Option<PaneId> {
        let (_, value) = self
            .environment
            .iter()
            .rev()
            .find(|(name, _)| name.as_slice() == b"TMUX_PANE")?;
        find::pane_id_from_text(value)
    }
}

/// Error returned by [`CommandContext::emit_request`] when the [`Output`]
/// batch has no ordinary request slots left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputBatchFull;

impl fmt::Display for OutputBatchFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(OUTPUT_REQUEST_LIMIT_TEXT)
    }
}

impl Error for OutputBatchFull {}

/// Why [`CommandContext::resolve_target`] failed to resolve a target string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetResolveError {
    /// Resolution failed with tmux's error message bytes.
    Tmux(Vec<u8>),
    /// The target syntax or lookup form is not built, with the reason.
    NotBuilt(&'static str),
}

/// Continuation run when a waited host request completes.
pub type CompletionCallback =
    Box<dyn FnOnce(&mut CommandContext<'_>, &CompletionOutcome<'_>) -> CommandResult + Send>;
/// Deferred callback queued directly on a command queue.
pub type QueueCallback = Box<dyn FnOnce(&mut CommandContext<'_>) + Send>;
/// Continuation run when a delayed timer fires or on-demand facts arrive.
pub type DelayedJobCallback = Box<dyn FnOnce(&mut CommandContext<'_>) -> CommandResult + Send>;

/// Outcome returned by a [`CommandHandler`] to drive the command queue.
///
/// [`CommandHandler`]: crate::CommandHandler
pub enum CommandResult {
    /// Command succeeded; delivers buffered output and continues its `;`
    /// group.
    Done,
    /// Command failed silently and drops the rest of its `;` group.
    QuietError,
    /// Command failed with error bytes and drops the rest of its `;` group.
    Error(Vec<u8>),
    /// Emits an error message without dropping later commands in its `;`
    /// group.
    ContinueError(Vec<u8>),
    /// Command or flag form is not built; emits `NotBuilt` and drops its
    /// group.
    NotBuilt(&'static str),
    /// Suspends the queue until the host completes `request`, then calls
    /// `on_complete`.
    Wait {
        request: RequestKind,
        on_complete: CompletionCallback,
    },
    /// Parks the queue on a `wait-for` channel, lock, event or pane exit.
    Park(WaitRequest),
    /// Suspends the queue until `at_ms` (in milliseconds), then calls
    /// `on_fire`.
    WaitDeadline {
        at_ms: u64,
        on_fire: DelayedJobCallback,
    },
    /// Suspends the queue to fetch host pane facts for format expansion.
    ///
    /// When `resume` is `None`, the handler is re-run from the top once facts
    /// arrive; otherwise `resume` is called. `trace` carries `display-message
    /// -v` lines already collected before stopping.
    NeedFacts {
        queries: Vec<PaneFactQuery>,
        resume: Option<DelayedJobCallback>,
        trace: Vec<Vec<u8>>,
    },
}

pub(crate) enum InsertGroup {
    Inherit,
    Ungrouped,
    Fresh,
}

pub(crate) enum InsertClient {
    Inherit,
    Override(Option<ClientId>),
}

pub(crate) struct InsertedCommands {
    pub(crate) group: InsertGroup,
    pub(crate) commands: Vec<Command>,
    pub(crate) client: InsertClient,
    pub(crate) current: FindState,
    pub(crate) event_key: KeyCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SourceDepthOwner(pub(crate) Option<ClientId>);

pub(crate) enum FrontInsert {
    Commands {
        commands: Vec<Command>,
        current: FindState,
        source_file: Option<Vec<u8>>,
        parse_verbose: bool,
    },
    Callback {
        source_depth: Option<SourceDepthOwner>,
        cfg_causes: Vec<Vec<u8>>,
        callback: QueueCallback,
    },
    KeyEvents {
        client: ClientId,
        keys: Vec<KeyCode>,
    },
    ParseError {
        message: Vec<u8>,
    },
}

pub(crate) enum BackAppend {
    Commands {
        client: Option<ClientId>,
        commands: Vec<Command>,
    },
    Callback {
        client: Option<ClientId>,
        callback: QueueCallback,
    },
}

pub(crate) struct PendingBackgroundJob {
    pub(crate) request: RequestId,
    pub(crate) expected: ExpectedCompletion,
    pub(crate) on_complete: CompletionCallback,
}

pub(crate) struct PendingDelayedJob {
    pub(crate) deadline_id: crate::deadline::DeadlineId,
    pub(crate) on_fire: DelayedJobCallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineSanitize {
    Normal,
    PreserveRaw,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PrintedLine {
    pub(crate) bytes: Vec<u8>,
    pub(crate) sanitize: LineSanitize,
}

impl PrintedLine {
    pub(crate) const fn normal(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            sanitize: LineSanitize::Normal,
        }
    }

    pub(crate) const fn raw(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            sanitize: LineSanitize::PreserveRaw,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InstalledPopup {
    pub(crate) client: ClientId,
    pub(crate) open_id: u64,
}

pub(crate) struct ContextEffects {
    pub(crate) lines: Vec<PrintedLine>,
    pub(crate) raw_output: Option<Vec<u8>>,
    pub(crate) async_errors: Vec<Vec<u8>>,
    pub(crate) exit_status: Option<u32>,
    pub(crate) run_hook_now: Option<Vec<u8>>,
    pub(crate) fire_event: Option<Vec<u8>>,
    pub(crate) inserted: Vec<InsertedCommands>,
    pub(crate) queue_front: Vec<FrontInsert>,
    pub(crate) queue_back: Vec<BackAppend>,
    pub(crate) background_jobs: Vec<PendingBackgroundJob>,
    pub(crate) delayed_jobs: Vec<PendingDelayedJob>,
    pub(crate) wait_prompt: Option<PromptOwner>,
    pub(crate) wait_popup: Option<ClientId>,
    pub(crate) installed_popup: Option<InstalledPopup>,
    pub(crate) closed_popup: Option<(ClientId, u32)>,
    pub(crate) updated_current: Option<FindState>,
    pub(crate) limit_error: Option<(&'static str, Vec<u8>)>,
    pub(crate) stop_server: bool,
}

impl ContextEffects {
    pub(crate) fn prepend(&mut self, mut earlier: Self) {
        if !earlier.lines.is_empty() {
            earlier.lines.append(&mut self.lines);
            self.lines = earlier.lines;
        }
        if self.raw_output.is_none() {
            self.raw_output = earlier.raw_output;
        }
        if !earlier.async_errors.is_empty() {
            earlier.async_errors.append(&mut self.async_errors);
            self.async_errors = earlier.async_errors;
        }
        if self.exit_status.is_none() {
            self.exit_status = earlier.exit_status;
        }
        if self.run_hook_now.is_none() {
            self.run_hook_now = earlier.run_hook_now;
        }
        if self.fire_event.is_none() {
            self.fire_event = earlier.fire_event;
        }
        if !earlier.inserted.is_empty() {
            earlier.inserted.append(&mut self.inserted);
            self.inserted = earlier.inserted;
        }
        if !earlier.queue_front.is_empty() {
            earlier.queue_front.append(&mut self.queue_front);
            self.queue_front = earlier.queue_front;
        }
        if !earlier.queue_back.is_empty() {
            earlier.queue_back.append(&mut self.queue_back);
            self.queue_back = earlier.queue_back;
        }
        if !earlier.background_jobs.is_empty() {
            earlier.background_jobs.append(&mut self.background_jobs);
            self.background_jobs = earlier.background_jobs;
        }
        if !earlier.delayed_jobs.is_empty() {
            earlier.delayed_jobs.append(&mut self.delayed_jobs);
            self.delayed_jobs = earlier.delayed_jobs;
        }
        if self.wait_prompt.is_none() {
            self.wait_prompt = earlier.wait_prompt;
        }
        if self.wait_popup.is_none() {
            self.wait_popup = earlier.wait_popup;
        }
        if self.installed_popup.is_none() {
            self.installed_popup = earlier.installed_popup;
        }
        if self.closed_popup.is_none() {
            self.closed_popup = earlier.closed_popup;
        }
        if self.updated_current.is_none() {
            self.updated_current = earlier.updated_current;
        }
        if earlier.limit_error.is_some() {
            self.limit_error = earlier.limit_error;
        }
        self.stop_server |= earlier.stop_server;
    }
}

pub(crate) struct Scratch {
    pub(crate) format: Vec<u8>,
    pub(crate) sessions: Vec<multiplexer_state::SessionId>,
    pub(crate) links: Vec<WindowLinkSnapshot>,
    pub(crate) panes: Vec<PaneId>,
    pub(crate) pane_sizes: Vec<(PaneId, u32, u32)>,
}

impl Scratch {
    pub(crate) fn with_session_capacity(sessions: usize) -> Self {
        Self {
            format: Vec::with_capacity(128),
            sessions: Vec::with_capacity(sessions),
            links: Vec::new(),
            panes: Vec::new(),
            pane_sizes: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QueueClient {
    Connected(ClientId),
    Lent(ClientId),
    Cli(u64),
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QueueKey {
    Global,
    Client(ClientId),
    Cli(u64),
}

impl QueueClient {
    pub(crate) const fn connected(self) -> Option<ClientId> {
        match self {
            Self::Connected(id) => Some(id),
            Self::Lent(_) | Self::Cli(_) | Self::None => None,
        }
    }

    pub(crate) const fn carried(self) -> Option<ClientId> {
        match self {
            Self::Connected(id) | Self::Lent(id) => Some(id),
            Self::Cli(_) | Self::None => None,
        }
    }

    pub(crate) const fn queue_key(self) -> QueueKey {
        match self {
            Self::Connected(id) => QueueKey::Client(id),
            Self::Cli(caller) => QueueKey::Cli(caller),
            Self::Lent(_) | Self::None => QueueKey::Global,
        }
    }

    pub(crate) const fn has_client(self) -> bool {
        !matches!(self, Self::None)
    }

    pub(crate) fn caller_pane(self, caller: &OwnedCaller) -> Option<PaneId> {
        match self {
            Self::Cli(_) => caller.tmux_pane(),
            Self::Connected(_) | Self::Lent(_) | Self::None => None,
        }
    }

    pub(crate) const fn is_none(self) -> bool {
        matches!(self, Self::None)
    }

    pub(crate) const fn from_connected(client: Option<ClientId>) -> Self {
        match client {
            Some(id) => Self::Connected(id),
            None => Self::None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ContextInit<'a> {
    pub(crate) command: &'a Command,
    pub(crate) exec_client: QueueClient,
    pub(crate) guard_client: Option<ClientId>,
    pub(crate) target_client: Option<ClientId>,
    pub(crate) caller: &'a OwnedCaller,
    pub(crate) current: FindState,
    pub(crate) source: FindState,
    pub(crate) target: FindState,
    pub(crate) event_key: KeyCode,
    pub(crate) hook_ctx: &'a QueueHookContext,
    pub(crate) source_file: Option<&'a [u8]>,
    pub(crate) parse_verbose: bool,
    pub(crate) active_background_jobs: usize,
    pub(crate) now_ms: u64,
    pub(crate) resolved_facts: &'a [(PaneFactQuery, ResolvedFactValue)],
    pub(crate) group: u32,
}

/// Execution environment passed to a [`CommandHandler`].
///
/// Gives a handler access to the parsed command, pre-resolved `-s` and `-t`
/// targets, engine stores, format expansion, output buffering, host requests
/// and queue scheduling.
///
/// [`CommandHandler`]: crate::CommandHandler
pub struct CommandContext<'a> {
    stores: &'a mut Stores,
    output: &'a mut Output,
    next_request_id: &'a mut u64,
    scratch: &'a mut Scratch,
    command: &'a Command,
    exec_client: QueueClient,
    guard_client: Option<ClientId>,
    target_client: Option<ClientId>,
    caller: &'a OwnedCaller,
    current: FindState,
    source: FindState,
    target: FindState,
    event_key: KeyCode,
    mouse_event: Option<MouseEventData>,
    hook_ctx: &'a QueueHookContext,
    source_file: Option<&'a [u8]>,
    parse_verbose: bool,
    active_background_jobs: usize,
    now_ms: u64,
    resolved_facts: &'a [(PaneFactQuery, ResolvedFactValue)],
    group: u32,
    lines: Vec<PrintedLine>,
    lines_bytes: usize,
    raw_output: Option<Vec<u8>>,
    async_errors: Vec<Vec<u8>>,
    exit_status: Option<u32>,
    run_hook_now: Option<Vec<u8>>,
    fire_event: Option<Vec<u8>>,
    inserted: Vec<InsertedCommands>,
    queue_front: Vec<FrontInsert>,
    queue_back: Vec<BackAppend>,
    background_jobs: Vec<PendingBackgroundJob>,
    delayed_jobs: Vec<PendingDelayedJob>,
    wait_prompt: Option<PromptOwner>,
    wait_popup: Option<ClientId>,
    installed_popup: Option<InstalledPopup>,
    closed_popup: Option<(ClientId, u32)>,
    updated_current: Option<FindState>,
    limit_error: Option<(&'static str, Vec<u8>)>,
    stop_server: bool,
}

impl<'a> CommandContext<'a> {
    pub(crate) fn new(
        stores: &'a mut Stores,
        output: &'a mut Output,
        next_request_id: &'a mut u64,
        scratch: &'a mut Scratch,
        init: ContextInit<'a>,
    ) -> Self {
        stores.clear_just_built_tree_pane();
        Self {
            stores,
            output,
            next_request_id,
            scratch,
            command: init.command,
            exec_client: init.exec_client,
            guard_client: init.guard_client,
            target_client: init.target_client,
            caller: init.caller,
            current: init.current,
            source: init.source,
            target: init.target,
            event_key: init.event_key,
            mouse_event: None,
            hook_ctx: init.hook_ctx,
            source_file: init.source_file,
            parse_verbose: init.parse_verbose,
            active_background_jobs: init.active_background_jobs,
            now_ms: init.now_ms,
            resolved_facts: init.resolved_facts,
            group: init.group,
            lines: Vec::new(),
            lines_bytes: 0,
            raw_output: None,
            async_errors: Vec::new(),
            exit_status: None,
            run_hook_now: None,
            fire_event: None,
            inserted: Vec::new(),
            queue_front: Vec::new(),
            queue_back: Vec::new(),
            background_jobs: Vec::new(),
            delayed_jobs: Vec::new(),
            wait_prompt: None,
            wait_popup: None,
            installed_popup: None,
            closed_popup: None,
            updated_current: None,
            limit_error: None,
            stop_server: false,
        }
    }

    pub const fn command(&self) -> &Command {
        self.command
    }

    pub(crate) const fn with_mouse_event(mut self, mouse: Option<MouseEventData>) -> Self {
        self.mouse_event = mouse;
        self
    }

    pub(crate) const fn mouse_event(&self) -> Option<MouseEventData> {
        self.mouse_event
    }

    /// Returns `true` if ASCII flag `flag` appeared at least once.
    pub fn has_flag(&self, flag: u8) -> bool {
        self.flag_count(flag) > 0
    }

    /// Returns how many times ASCII flag `flag` appeared on the command.
    pub fn flag_count(&self, flag: u8) -> u32 {
        self.command
            .flags
            .iter()
            .find(|entry| entry.flag == flag)
            .map_or(0, |entry| entry.count)
    }

    /// Returns the last value given to ASCII flag `flag`, if any.
    pub fn flag_value(&self, flag: u8) -> Option<&[u8]> {
        self.command
            .flags
            .iter()
            .find(|entry| entry.flag == flag)
            .and_then(|entry| entry.values.last().map(Vec::as_slice))
    }

    /// Returns all values given to ASCII flag `flag`, in order.
    pub fn flag_values(&self, flag: u8) -> &[Vec<u8>] {
        self.command
            .flags
            .iter()
            .find(|entry| entry.flag == flag)
            .map_or(&[], |entry| entry.values.as_slice())
    }

    pub fn positionals(&self) -> &[CommandValue] {
        &self.command.positionals
    }

    /// Returns positional argument `index` as bytes, formatting `{ ... }`
    /// blocks.
    pub fn positional_text(&self, index: usize) -> Option<Cow<'_, [u8]>> {
        match self.command.positionals.get(index)? {
            CommandValue::Text(bytes) => Some(Cow::Borrowed(bytes.as_slice())),
            CommandValue::Block(commands) => Some(Cow::Owned(print_list(commands))),
        }
    }

    /// Returns all positional arguments as byte strings, formatting `{ ... }`
    /// blocks.
    pub fn positional_texts(&self) -> Vec<Vec<u8>> {
        let mut out = Vec::with_capacity(self.command.positionals.len());
        for value in &self.command.positionals {
            match value {
                CommandValue::Text(bytes) => out.push(bytes.clone()),
                CommandValue::Block(commands) => out.push(print_list(commands)),
            }
        }
        out
    }

    /// Returns the executing connected client, or `None` for CLI or internal
    /// commands.
    pub const fn client(&self) -> Option<ClientId> {
        self.exec_client.connected()
    }

    pub(crate) const fn exec_client(&self) -> QueueClient {
        self.exec_client
    }

    pub(crate) fn is_control_client(&self) -> bool {
        match self.exec_client {
            QueueClient::Connected(cid) | QueueClient::Lent(cid) => self
                .stores
                .client_meta(cid)
                .is_some_and(|meta| meta.kind == crate::io::ClientKind::Control),
            QueueClient::Cli(_) | QueueClient::None => false,
        }
    }

    pub(crate) fn stdin_reader_claimed(&self) -> bool {
        match self.exec_client {
            QueueClient::Cli(_) => {
                self.group != 0 && self.stores.cli_stdin_consumed_group == Some(self.group)
            }
            QueueClient::Connected(cid) | QueueClient::Lent(cid) => self
                .stores
                .client_store
                .get(cid)
                .is_none_or(|cs| cs.stdin_consumed),
            QueueClient::None => true,
        }
    }

    pub(crate) fn claim_stdin_reader(&mut self) -> bool {
        match self.exec_client {
            QueueClient::Cli(_) => {
                if self.group != 0 && self.stores.cli_stdin_consumed_group == Some(self.group) {
                    return false;
                }
                self.stores.cli_stdin_consumed_group = Some(self.group);
                true
            }
            QueueClient::Connected(cid) | QueueClient::Lent(cid) => {
                let Some(cs) = self.stores.client_store.get_mut(cid) else {
                    return false;
                };
                if cs.stdin_consumed {
                    return false;
                }
                cs.stdin_consumed = true;
                true
            }
            QueueClient::None => false,
        }
    }

    pub(crate) const fn has_client(&self) -> bool {
        self.exec_client.has_client()
    }

    pub(crate) fn is_unattached_client(&self) -> bool {
        match self.exec_client {
            QueueClient::None => false,
            QueueClient::Cli(_) => true,
            QueueClient::Connected(cid) | QueueClient::Lent(cid) => self
                .stores
                .state
                .client(cid)
                .is_none_or(|c| c.session.is_none()),
        }
    }

    pub(crate) fn is_unattached_non_control_client(&self) -> bool {
        match self.exec_client {
            QueueClient::None => false,
            QueueClient::Cli(_) => true,
            QueueClient::Connected(cid) | QueueClient::Lent(cid) => {
                let is_unattached = self
                    .stores
                    .state
                    .client(cid)
                    .is_some_and(|c| c.session.is_none());
                let is_non_control = self
                    .stores
                    .client_meta(cid)
                    .is_some_and(|m| m.kind != crate::io::ClientKind::Control);
                is_unattached && is_non_control
            }
        }
    }

    /// Returns the client resolved from `-c` or `-t`, if any.
    pub const fn target_client(&self) -> Option<ClientId> {
        self.target_client
    }

    pub const fn caller(&self) -> &OwnedCaller {
        self.caller
    }

    /// Returns the current monotonic timestamp, in milliseconds.
    pub const fn now_ms(&self) -> u64 {
        self.now_ms
    }

    pub(crate) const fn resolved_facts(&self) -> &[(PaneFactQuery, ResolvedFactValue)] {
        self.resolved_facts
    }

    /// Returns the key that triggered this command, or [`KeyCode::NONE`].
    pub const fn event_key(&self) -> KeyCode {
        self.event_key
    }

    /// Returns the pre-resolved `-s` source target.
    pub const fn source(&self) -> &FindState {
        &self.source
    }

    /// Returns the pre-resolved `-t` target.
    pub const fn target(&self) -> &FindState {
        &self.target
    }

    /// Returns the current target carried across commands in this `;` group.
    pub const fn current(&self) -> &FindState {
        &self.current
    }

    /// Replaces the current target for subsequent commands in this `;` group.
    pub const fn set_current(&mut self, current: FindState) {
        self.current = current;
        self.updated_current = Some(current);
    }

    /// Returns the config file path currently being sourced, if any.
    pub const fn source_file(&self) -> Option<&[u8]> {
        self.source_file
    }

    /// Returns `true` when `source-file -v` verbose parsing is active.
    pub const fn parse_verbose(&self) -> bool {
        self.parse_verbose
    }

    /// Returns active command aliases read from the `command-alias` option.
    pub fn command_aliases(&self) -> Vec<CommandAlias> {
        self.stores.command_aliases()
    }

    /// Returns `true` once startup configuration loading has finished.
    pub const fn cfg_finished(&self) -> bool {
        self.stores.cfg_finished()
    }

    /// Returns the current `source-file` nesting depth for `client`, or for
    /// the server when `client` is `None`.
    pub fn source_depth(&self, client: Option<ClientId>) -> u32 {
        self.stores.source_depth(client)
    }

    pub fn increment_source_depth(&mut self, client: Option<ClientId>) {
        self.stores.increment_source_depth(client);
    }

    pub fn decrement_source_depth(&mut self, client: Option<ClientId>) {
        self.stores.decrement_source_depth(client);
    }

    /// Returns how many `source-file` runs started during startup config.
    pub const fn startup_source_count(&self) -> u32 {
        self.stores.startup_source_count()
    }

    pub const fn increment_startup_source_count(&mut self) {
        self.stores.increment_startup_source_count();
    }

    /// Returns the number of buffered startup config error messages.
    pub const fn cfg_causes_len(&self) -> usize {
        self.stores.cfg_causes_len()
    }

    /// Buffers a startup config error message for later reporting.
    ///
    /// # Errors
    ///
    /// Returns an error message once [`CFG_CAUSES_MAX`] entries are buffered.
    ///
    /// [`CFG_CAUSES_MAX`]: crate::CFG_CAUSES_MAX
    pub fn push_cfg_cause(&mut self, cause: Vec<u8>) -> Result<(), Vec<u8>> {
        self.stores.push_cfg_cause(cause)
    }

    /// Removes and returns all buffered startup config error messages.
    pub fn drain_cfg_causes(&mut self) -> Vec<Vec<u8>> {
        self.stores.drain_cfg_causes()
    }

    /// Resolves `raw` against the current state and any active mouse target.
    ///
    /// When [`FindFlags::CANFAIL`] is set and failure is unreported, returns
    /// the partial [`FindState`] instead of an error.
    ///
    /// # Errors
    ///
    /// Returns [`TargetResolveError::Tmux`] with tmux's error bytes, or
    /// [`TargetResolveError::NotBuilt`] for an unbuilt target form.
    pub fn resolve_target(
        &mut self,
        raw: Option<&[u8]>,
        find_type: FindType,
        flags: FindFlags,
    ) -> Result<FindState, TargetResolveError> {
        let context = FindContext {
            client: self.client(),
            current: self.current,
            caller_pane: self.exec_client.caller_pane(self.caller),
        };
        let resolution = find::resolve_with_mouse(
            &self.stores.state,
            &context,
            self.mouse_event.map(|m| m.target),
            raw,
            find_type,
            flags,
        )
        .map_err(|error| TargetResolveError::Tmux(error.to_string().into_bytes()))?;
        for &fix in resolution.fixes.as_slice() {
            self.output.push_difference(Difference::new(fix.quirk_id()));
        }
        match resolution.outcome {
            FindOutcome::Found(fs) => Ok(fs),
            FindOutcome::Failed {
                message,
                reported,
                state: partial,
            } => {
                if flags.contains(FindFlags::CANFAIL) && !reported {
                    Ok(partial)
                } else {
                    Err(TargetResolveError::Tmux(message))
                }
            }
            FindOutcome::NotCovered(reason) => Err(TargetResolveError::NotBuilt(reason.message())),
            FindOutcome::Fatal => Err(TargetResolveError::Tmux(
                b"invalid current find state".to_vec(),
            )),
        }
    }

    pub const fn state(&self) -> &State {
        &self.stores.state
    }

    pub const fn state_mut(&mut self) -> &mut State {
        &mut self.stores.state
    }

    pub const fn options(&self) -> &OptionStore {
        &self.stores.options
    }

    pub const fn options_mut(&mut self) -> &mut OptionStore {
        &mut self.stores.options
    }

    pub const fn environment(&self) -> &environment::Store {
        &self.stores.environment
    }

    pub const fn environment_mut(&mut self) -> &mut environment::Store {
        &mut self.stores.environment
    }

    pub const fn buffers(&self) -> &buffers::Store {
        &self.stores.buffers
    }

    pub const fn buffers_mut(&mut self) -> &mut buffers::Store {
        &mut self.stores.buffers
    }

    /// Records paste-buffer change events so control notifications are
    /// emitted.
    pub fn push_buffer_events(&mut self, events: Vec<buffers::Event>) {
        self.stores.push_buffer_events(events);
    }

    pub const fn keys(&self) -> &keys::Store {
        &self.stores.keys
    }

    pub const fn keys_mut(&mut self) -> &mut keys::Store {
        &mut self.stores.keys
    }

    pub const fn parse_env(&self) -> &ParseEnv {
        &self.stores.parse_env
    }

    pub const fn parse_env_mut(&mut self) -> &mut ParseEnv {
        &mut self.stores.parse_env
    }

    pub fn client_meta(&self, id: ClientId) -> Option<&ClientMeta> {
        self.stores.client_meta(id)
    }

    pub fn client_meta_mut(&mut self, id: ClientId) -> Option<&mut ClientMeta> {
        self.stores.client_meta_mut(id)
    }

    pub fn pane_meta(&self, id: PaneId) -> Option<&PaneMeta> {
        self.stores.pane_meta(id)
    }

    pub fn pane_meta_mut(&mut self, id: PaneId) -> Option<&mut PaneMeta> {
        self.stores.pane_meta_mut(id)
    }

    pub fn clients_meta(&self) -> &[ClientMeta] {
        &self.stores.clients
    }

    /// Returns the previous layout string saved for `select-layout -o`.
    pub fn window_old_layout(&self, window: WindowId) -> Option<&[u8]> {
        self.stores.window_old_layout(window)
    }

    /// Saves or clears the previous layout string for `select-layout -o`.
    pub fn set_window_old_layout(&mut self, window: WindowId, layout: Option<Vec<u8>>) {
        self.stores.set_window_old_layout(window, layout);
    }

    /// Returns the last layout preset applied to `window`.
    pub fn window_last_preset(&self, window: WindowId) -> Option<Preset> {
        self.stores.window_last_preset(window)
    }

    /// Records the last layout preset applied to `window`.
    pub fn set_window_last_preset(&mut self, window: WindowId, preset: Preset) {
        self.stores.set_window_last_preset(window, preset);
    }

    pub const fn deadlines_mut(&mut self) -> &mut DeadlineQueue {
        &mut self.stores.deadlines
    }

    pub const fn hook_ctx(&self) -> &QueueHookContext {
        self.hook_ctx
    }

    pub const fn hooks(&self) -> &HookState {
        &self.stores.hooks
    }

    pub const fn hooks_mut(&mut self) -> &mut HookState {
        &mut self.stores.hooks
    }

    pub const fn alerts(&self) -> &AlertsState {
        &self.stores.alerts
    }

    pub const fn alerts_mut(&mut self) -> &mut AlertsState {
        &mut self.stores.alerts
    }

    pub(crate) fn wake_channel_waiter(
        &mut self,
        name: &[u8],
        client_name: &[u8],
    ) -> Result<(), &'static str> {
        hooks::wait_channel_wake(
            &mut self.stores.hooks,
            &self.stores.state,
            name,
            client_name,
        )
    }

    pub(crate) fn wake_event_waiter(
        &mut self,
        name: &[u8],
        client_name: &[u8],
    ) -> Result<(), hooks::WakeError> {
        hooks::wait_event_wake(
            &mut self.stores.hooks,
            &self.stores.state,
            name,
            client_name,
        )
    }

    pub(crate) const fn modes(&self) -> &ModeStore {
        &self.stores.modes
    }

    pub(crate) const fn modes_mut(&mut self) -> &mut ModeStore {
        &mut self.stores.modes
    }

    pub(crate) const fn stores(&self) -> &Stores {
        self.stores
    }

    pub(crate) const fn stores_mut(&mut self) -> &mut Stores {
        self.stores
    }

    pub(crate) const fn set_wait_prompt(&mut self, owner: PromptOwner) {
        self.wait_prompt = Some(owner);
    }

    pub(crate) const fn set_wait_popup(&mut self, client: ClientId) {
        self.wait_popup = Some(client);
    }

    pub(crate) const fn set_installed_popup(&mut self, client: ClientId, open_id: u64) {
        self.installed_popup = Some(InstalledPopup { client, open_id });
    }

    pub(crate) const fn set_closed_popup(&mut self, client: ClientId, status: u32) {
        self.closed_popup = Some((client, status));
    }

    pub(crate) const fn client_parts(&mut self) -> (&mut Stores, &mut Output, &mut u64) {
        (self.stores, self.output, self.next_request_id)
    }

    /// Reconciles side stores (options, environment, metadata) with state
    /// events.
    pub fn sync_stores(&mut self) {
        self.stores.reconcile();
    }

    /// Compiles `template` to check its syntax and compile limits.
    ///
    /// # Errors
    ///
    /// Returns [`ExpandError`] if `template` hits a compile or work limit.
    pub fn validate_format(&self, template: &[u8]) -> Result<(), ExpandError> {
        self.stores.format.borrow_mut().validate(template)
    }

    /// Expands `template` against `target` and returns the resulting bytes.
    ///
    /// # Errors
    ///
    /// Returns the same [`ExpandError`] variants as
    /// [`Self::expand_format_with_locals`].
    pub fn expand_format(
        &mut self,
        template: &[u8],
        target: FormatTarget<'_>,
    ) -> Result<Vec<u8>, ExpandError> {
        self.expand_format_with_locals(template, target, &[])
    }

    /// Expands `template` against `target` with per-call `extra_locals`.
    ///
    /// Falls back to hook formats when `target.extra_formats` is empty,
    /// supplies `#{command}` and `#{current_file}`, and records any format
    /// differences on the output batch.
    ///
    /// # Errors
    ///
    /// Returns [`ExpandError::BufferOverflow`] if `extra_locals` exceeds
    /// [`LOOKUP_EXTRA_LOCALS_MAX`] or `target.extra_formats` exceeds
    /// [`LOOKUP_EXTRA_FORMATS_MAX`], [`ExpandError::NeedFacts`] when host pane
    /// facts are missing, or another [`ExpandError`] on a compile or expansion
    /// limit.
    pub fn expand_format_with_locals(
        &mut self,
        template: &[u8],
        target: FormatTarget<'_>,
        extra_locals: &[(&[u8], &[u8])],
    ) -> Result<Vec<u8>, ExpandError> {
        self.scratch.format.clear();
        let target = if target.extra_formats.is_empty() && !self.hook_ctx.formats.is_empty() {
            target.with_extra_formats(&self.hook_ctx.formats)
        } else {
            target
        };
        if extra_locals.len() > LOOKUP_EXTRA_LOCALS_MAX
            || target.extra_formats.len() > LOOKUP_EXTRA_FORMATS_MAX
        {
            self.record_difference("limit.engine.lookup");
            return Err(ExpandError::BufferOverflow);
        }
        let context_locals: [(&[u8], &[u8]); 2] = [
            (b"command", self.command.name()),
            (b"current_file", self.source_file.unwrap_or(b"")),
        ];
        let job_client = self.client();
        let job_dir = self.client_base_directory().to_vec();
        let refs = StoreRefs {
            state: &self.stores.state,
            options: &self.stores.options,
            environment: &self.stores.environment,
            buffers: &self.stores.buffers,
            keys: &self.stores.keys,
            clients: &self.stores.clients,
            client_store: &self.stores.client_store,
            modes: &self.stores.modes,
            alerts: &self.stores.alerts,
            panes: &self.stores.panes,
            host_info: &self.stores.host_info,
            paths: self.stores.paths,
            startup_time_zone: self.stores.startup_time_zone.as_deref(),
            mouse_event: self.mouse_event.as_ref(),
            codepoint_widths: &self.stores.codepoint_widths,
            format_jobs: Some(&self.stores.format_jobs),
            resolved_facts: self.resolved_facts,
            resolved_answers: &[],
            job_client,
            job_directory: Some(job_dir.as_slice()),
            job_tag: FORMAT_TAG_NONE,
            job_read_only: false,
            caller_environment: &[],
        };
        let fixes = self.stores.format.get_mut().expand_into_with_locals(
            template,
            refs,
            target,
            extra_locals,
            &context_locals,
            self.now_ms,
            &mut self.scratch.format,
        )?;
        for fix in fixes.iter() {
            self.record_difference(fix.id());
        }
        Ok(self.scratch.format.clone())
    }

    /// Same as [`Self::expand_format`], appending into `out` without recording
    /// differences.
    ///
    /// # Errors
    ///
    /// Returns the same [`ExpandError`] variants as
    /// [`Self::expand_format_with_locals`].
    pub fn expand_format_into(
        &self,
        template: &[u8],
        target: FormatTarget<'_>,
        out: &mut Vec<u8>,
    ) -> Result<(), ExpandError> {
        self.expand_format_into_with_locals(template, target, &[], out)
    }

    /// Same as [`Self::expand_format_with_locals`], appending into `out`
    /// without recording differences.
    ///
    /// # Errors
    ///
    /// Returns the same [`ExpandError`] variants as
    /// [`Self::expand_format_with_locals`].
    pub fn expand_format_into_with_locals(
        &self,
        template: &[u8],
        target: FormatTarget<'_>,
        extra_locals: &[(&[u8], &[u8])],
        out: &mut Vec<u8>,
    ) -> Result<(), ExpandError> {
        let target = if target.extra_formats.is_empty() && !self.hook_ctx.formats.is_empty() {
            target.with_extra_formats(&self.hook_ctx.formats)
        } else {
            target
        };
        if extra_locals.len() > LOOKUP_EXTRA_LOCALS_MAX
            || target.extra_formats.len() > LOOKUP_EXTRA_FORMATS_MAX
        {
            return Err(ExpandError::BufferOverflow);
        }
        let context_locals: [(&[u8], &[u8]); 2] = [
            (b"command", self.command.name()),
            (b"current_file", self.source_file.unwrap_or(b"")),
        ];
        let mut refs = self.stores.store_refs();
        refs.mouse_event = self.mouse_event.as_ref();
        refs.resolved_facts = self.resolved_facts;
        refs.job_client = self.client();
        refs.job_directory = Some(self.client_base_directory());
        refs.job_tag = FORMAT_TAG_NONE;
        let _ = self.stores.format.borrow_mut().expand_into_with_locals(
            template,
            refs,
            target,
            extra_locals,
            &context_locals,
            self.now_ms,
            out,
        )?;
        Ok(())
    }

    /// Runs `f` inside a fresh standalone [`CommandContext`].
    ///
    /// Useful for testing format expansion or store helpers without driving
    /// the full engine loop.
    ///
    /// ```
    /// use multiplexer_engine::{CommandContext, EngineStartup, FormatTarget};
    /// use multiplexer_state::Limits;
    ///
    /// # let limits = Limits {
    /// #     sessions: 4,
    /// #     windows: 4,
    /// #     links: 4,
    /// #     panes: 4,
    /// #     panes_per_window: 4,
    /// #     queue_depth: 8,
    /// # };
    /// let out = CommandContext::with_standalone(
    ///     limits,
    ///     &EngineStartup::default(),
    ///     1_000,
    ///     |ctx| ctx.expand_format(b"#{command}", FormatTarget::empty()),
    /// )??;
    /// assert_eq!(out, b"display-message");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] if `limits` exceeds the engine maximums.
    pub fn with_standalone<R>(
        limits: Limits,
        startup: &EngineStartup,
        now_ms: u64,
        f: impl FnOnce(&mut CommandContext<'_>) -> R,
    ) -> Result<R, LimitsError> {
        let mut stores = Stores::try_new(limits, startup)?;
        let mut output = Output::new();
        let mut next_request_id = 0u64;
        let mut scratch = Scratch::with_session_capacity(limits.sessions as usize);
        let command = Command {
            kind: CommandKind::DisplayMessage,
            file: None,
            line: 0,
            group: 0,
            flags: Vec::new(),
            positionals: Vec::new(),
        };
        let caller = OwnedCaller::default();
        let hook_ctx = QueueHookContext::default();
        let mut ctx = CommandContext::new(
            &mut stores,
            &mut output,
            &mut next_request_id,
            &mut scratch,
            ContextInit {
                command: &command,
                exec_client: QueueClient::None,
                guard_client: None,
                target_client: None,
                caller: &caller,
                current: FindState::empty(),
                source: FindState::empty(),
                target: FindState::empty(),
                event_key: KeyCode::NONE,
                hook_ctx: &hook_ctx,
                source_file: None,
                parse_verbose: false,
                active_background_jobs: 0,
                now_ms,
                resolved_facts: &[],
                group: 0,
            },
        );
        Ok(f(&mut ctx))
    }

    pub(crate) fn eval_variable(
        &self,
        eval: VariableFn,
        target: FormatTarget<'_>,
        out: &mut Vec<u8>,
    ) -> (bool, Option<PaneFactQuery>) {
        let view =
            self.stores
                .variable_view(target, self.now_ms, self.resolved_facts, self.mouse_event);
        eval(&view, out);
        let query = query_from_view(&view);
        let present = !out.is_empty() || view.is_present();
        (present, query)
    }

    fn set_limit_error(&mut self, quirk_id: &'static str, message: Vec<u8>) {
        if self.limit_error.is_none() {
            self.limit_error = Some((quirk_id, message));
        }
    }

    fn staged_effect_count(&self) -> usize {
        self.inserted
            .len()
            .saturating_add(self.queue_front.len())
            .saturating_add(self.queue_back.len())
            .saturating_add(self.delayed_jobs.len())
    }

    fn check_staged_effect_capacity(&mut self) -> bool {
        if self.staged_effect_count() >= CONTEXT_EFFECTS_MAX {
            self.set_limit_error(
                DIFF_CONTEXT_EFFECTS_LIMIT,
                format!("too many staged effects (max {CONTEXT_EFFECTS_MAX})").into_bytes(),
            );
            return false;
        }
        true
    }

    /// Buffers one output line to deliver when the command finishes.
    ///
    /// Past [`CONTEXT_LINES_MAX`] lines or [`CONTEXT_LINES_BYTES_MAX`] bytes,
    /// records a limit error instead of adding more lines.
    pub fn print_line(&mut self, line: Vec<u8>) {
        if self.print_line_reserve(line.len()) {
            self.lines.push(PrintedLine::normal(line));
        }
    }

    pub(crate) fn print_line_unsanitized(&mut self, line: Vec<u8>) {
        if self.print_line_reserve(line.len()) {
            self.lines.push(PrintedLine::raw(line));
        }
    }

    fn print_line_reserve(&mut self, added_bytes: usize) -> bool {
        if self.lines.len() >= CONTEXT_LINES_MAX {
            self.set_limit_error(
                DIFF_CONTEXT_EFFECTS_LIMIT,
                format!("too many output lines (max {CONTEXT_LINES_MAX})").into_bytes(),
            );
            return false;
        }
        let total_bytes = self.lines_bytes.saturating_add(added_bytes);
        if total_bytes > CONTEXT_LINES_BYTES_MAX {
            self.set_limit_error(
                DIFF_CONTEXT_EFFECTS_LIMIT,
                format!("too much output (max {CONTEXT_LINES_BYTES_MAX} bytes)").into_bytes(),
            );
            return false;
        }
        self.lines_bytes = total_bytes;
        true
    }

    /// Sets raw reply bytes (such as `show-buffer` output), replacing any
    /// prior value.
    ///
    /// Past [`CONTEXT_RAW_BYTES_MAX`], records a limit error and leaves any
    /// existing raw reply unchanged.
    pub fn print_raw(&mut self, data: Vec<u8>) {
        if data.len() > CONTEXT_RAW_BYTES_MAX {
            self.set_limit_error(
                DIFF_CONTEXT_EFFECTS_LIMIT,
                format!("raw output too large (max {CONTEXT_RAW_BYTES_MAX} bytes)").into_bytes(),
            );
            return;
        }
        self.raw_output = Some(data);
    }

    pub(crate) fn deliver_pane_view_lines(
        &mut self,
        pane: PaneId,
        lines: Vec<Vec<u8>>,
    ) -> Result<(), Vec<u8>> {
        crate::clients::emit_pane_view_lines(
            self.stores,
            self.output,
            self.next_request_id,
            self.now_ms,
            pane,
            lines,
        )
    }

    /// Buffers a non-fatal error message to deliver without aborting the
    /// command.
    ///
    /// Past [`ASYNC_ERRORS_MAX`], records a limit error instead of adding more
    /// errors.
    pub fn print_error(&mut self, message: Vec<u8>) {
        if self.async_errors.len() >= ASYNC_ERRORS_MAX {
            self.set_limit_error(
                DIFF_CONTEXT_EFFECTS_LIMIT,
                format!("too many async errors (max {ASYNC_ERRORS_MAX})").into_bytes(),
            );
            return;
        }
        self.async_errors.push(message);
    }

    /// Sets the numeric exit status reported to an unattached caller.
    pub const fn set_exit_status(&mut self, status: u32) {
        self.exit_status = Some(status);
    }

    pub(crate) fn schedule_run_hook_now(&mut self, name: Vec<u8>) {
        self.run_hook_now = Some(name);
    }

    pub(crate) fn schedule_fire_event(&mut self, name: Vec<u8>) {
        self.fire_event = Some(name);
    }

    pub(crate) fn record_job_output_drop(&mut self, lines: u64, bytes: u64) {
        self.stores.record_job_output_drop(lines, bytes);
    }

    pub(crate) const fn guard_client(&self) -> Option<ClientId> {
        self.guard_client
    }

    /// Returns `true` if `needed` ordinary requests plus any held control
    /// notifications fit in the current [`Output`] batch.
    pub fn has_output_room(&self, needed: u32) -> bool {
        let held = self
            .guard_client
            .and_then(|cid| self.stores.client_store.get(cid))
            .filter(|cs| cs.guard_depth == 1)
            .map_or(0, |cs| cs.deferred_notifications.len());
        usize::try_from(needed)
            .ok()
            .and_then(|count| count.checked_add(held))
            .is_some_and(|total| total <= self.output.remaining_request_capacity())
    }

    pub(crate) fn has_client_end_room(&self, needed: u32) -> bool {
        usize::try_from(needed)
            .is_ok_and(|count| count <= self.output.remaining_client_end_capacity())
    }

    /// Allocates a [`RequestId`] and appends `kind` to the [`Output`] batch.
    ///
    /// For `ClientMessage`, `PromptOpened` and `RedrawClient`, also updates
    /// the matching client status and redraw state before pushing.
    ///
    /// # Errors
    ///
    /// Returns [`OutputBatchFull`] and leaves the batch untouched when no
    /// ordinary request slots remain.
    pub fn emit_request(&mut self, kind: RequestKind) -> Result<RequestId, OutputBatchFull> {
        if self.output.remaining_request_capacity() == 0 {
            self.output
                .push_difference(Difference::new(crate::io::DIFF_OUTPUT_LIMIT));
            return Err(OutputBatchFull);
        }
        let request_id = allocate_request_id(self.next_request_id);
        match &kind {
            RequestKind::ClientMessage {
                client,
                message,
                delay_ms,
                ignore_keys,
                ..
            } => {
                self.stores.apply_client_status_message(
                    *client,
                    self.now_ms,
                    message.clone(),
                    *delay_ms,
                    *ignore_keys,
                );
            }
            RequestKind::PromptOpened {
                client: Some(client),
                freeze,
                ..
            } => {
                self.stores.modes.clear_client_message(*client);
                self.stores.alerts.clear_client_message(*client);
                self.stores
                    .deadlines
                    .cancel_matching(DeadlineTag::MessageTimeout, client.raw());
                view::snapshot_client_status(self.stores, *client, self.now_ms);
                if *freeze == PromptFreeze::Freeze
                    && let Some(cs) = self.stores.client_store.get_mut(*client)
                {
                    cs.flags.insert(ClientFlags::FROZEN);
                }
                self.stores.mark_status_client(*client);
            }
            RequestKind::RedrawClient { client, .. } => {
                self.stores.mark_status_client(*client);
            }
            _ => {}
        }
        self.output.push_request(Request {
            id: request_id,
            kind,
        });
        Ok(request_id)
    }

    pub(crate) fn emit_staged_requests(&mut self, staged: &mut StagedRequests) {
        crate::clients::emit_staged_requests(self.output, self.next_request_id, staged);
    }

    /// Records a [`Difference`] id on the current [`Output`] batch.
    pub fn record_difference(&mut self, quirk_id: &'static str) {
        self.output.push_difference(Difference::new(quirk_id));
    }

    /// Inserts `commands` at the front of this queue in the same `;` group.
    ///
    /// Counts against [`CONTEXT_EFFECTS_MAX`] and records a limit error when
    /// full.
    pub fn insert_after(&mut self, commands: Vec<Command>) {
        if !commands.is_empty() && self.check_staged_effect_capacity() {
            self.inserted.push(InsertedCommands {
                group: InsertGroup::Inherit,
                commands,
                client: InsertClient::Inherit,
                current: FindState::empty(),
                event_key: self.event_key,
            });
        }
    }

    /// Same as [`Self::insert_after`], but inserts ungrouped (group `0`).
    pub fn insert_after_ungrouped(&mut self, commands: Vec<Command>) {
        if !commands.is_empty() && self.check_staged_effect_capacity() {
            self.inserted.push(InsertedCommands {
                group: InsertGroup::Ungrouped,
                commands,
                client: InsertClient::Inherit,
                current: FindState::empty(),
                event_key: self.event_key,
            });
        }
    }

    /// Inserts key-binding `commands` at the front of `client`'s queue with
    /// fresh groups, overriding the current target and triggering key.
    pub fn insert_after_key_dispatch(
        &mut self,
        commands: Vec<Command>,
        client: Option<ClientId>,
        current: FindState,
        event_key: KeyCode,
    ) {
        if !commands.is_empty() && self.check_staged_effect_capacity() {
            self.inserted.push(InsertedCommands {
                group: InsertGroup::Fresh,
                commands,
                client: InsertClient::Override(client),
                current,
                event_key,
            });
        }
    }

    /// Inserts `commands` at the front of this queue with fresh groups,
    /// `current`, `source_file` and `parse_verbose`.
    pub fn insert_after_with_state(
        &mut self,
        commands: Vec<Command>,
        current: FindState,
        source_file: Option<Vec<u8>>,
        parse_verbose: bool,
    ) {
        if !commands.is_empty() && self.check_staged_effect_capacity() {
            self.queue_front.push(FrontInsert::Commands {
                commands,
                current,
                source_file,
                parse_verbose,
            });
        }
    }

    /// Inserts a [`QueueCallback`] at the front of the current queue.
    pub fn insert_callback_after(&mut self, callback: QueueCallback) {
        if self.check_staged_effect_capacity() {
            self.queue_front.push(FrontInsert::Callback {
                source_depth: None,
                cfg_causes: Vec::new(),
                callback,
            });
        }
    }

    pub(crate) fn insert_source_complete_callback(
        &mut self,
        owner: Option<ClientId>,
        cfg_causes: Vec<Vec<u8>>,
        callback: QueueCallback,
    ) {
        if self.check_staged_effect_capacity() {
            self.queue_front.push(FrontInsert::Callback {
                source_depth: Some(SourceDepthOwner(owner)),
                cfg_causes,
                callback,
            });
        } else {
            self.stores.decrement_source_depth(owner);
        }
    }

    /// Appends `commands` with fresh groups to the back of `client`'s queue.
    pub fn append_to_queue(&mut self, client: Option<ClientId>, commands: Vec<Command>) {
        if !commands.is_empty() && self.check_staged_effect_capacity() {
            self.queue_back
                .push(BackAppend::Commands { client, commands });
        }
    }

    /// Appends a [`QueueCallback`] to the back of `client`'s queue.
    pub fn append_callback(&mut self, client: Option<ClientId>, callback: QueueCallback) {
        if self.check_staged_effect_capacity() {
            self.queue_back
                .push(BackAppend::Callback { client, callback });
        }
    }

    /// Emits a waited host `request` and runs `on_complete` without blocking
    /// this queue.
    ///
    /// # Errors
    ///
    /// Returns an error message if `request` does not take a completion,
    /// active background jobs reach [`BACKGROUND_JOBS_MAX`], or the output
    /// batch has no room.
    ///
    /// [`BACKGROUND_JOBS_MAX`]: crate::BACKGROUND_JOBS_MAX
    pub fn spawn_background_job(
        &mut self,
        request: RequestKind,
        on_complete: CompletionCallback,
    ) -> Result<RequestId, Vec<u8>> {
        let Some(expected) = ExpectedCompletion::from_request(&request) else {
            return Err(b"background job request does not wait for completion".to_vec());
        };
        let total = self
            .active_background_jobs
            .saturating_add(self.background_jobs.len());
        if total >= crate::engine::BACKGROUND_JOBS_MAX {
            self.record_difference("limit.engine.background-jobs");
            return Err(format!(
                "too many background jobs (max {})",
                crate::engine::BACKGROUND_JOBS_MAX
            )
            .into_bytes());
        }
        if self.output.remaining_request_capacity() == 0 {
            self.output.record_dropped_requests(1);
            return Err(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
        }
        let id = self
            .emit_request(request)
            .map_err(|_| OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec())?;
        self.background_jobs.push(PendingBackgroundJob {
            request: id,
            expected,
            on_complete,
        });
        Ok(id)
    }

    /// Arms a [`DeadlineTag::DelayedJob`] at `at_ms` to run `on_fire` without
    /// blocking this queue.
    ///
    /// # Errors
    ///
    /// Returns an error message if staged effects reach
    /// [`CONTEXT_EFFECTS_MAX`] or the deadline queue rejects the timer.
    pub fn schedule_delayed_job(
        &mut self,
        at_ms: u64,
        on_fire: DelayedJobCallback,
    ) -> Result<(), Vec<u8>> {
        if self.staged_effect_count() >= CONTEXT_EFFECTS_MAX {
            self.record_difference(DIFF_CONTEXT_EFFECTS_LIMIT);
            return Err(
                format!("too many staged effects (max {CONTEXT_EFFECTS_MAX})").into_bytes(),
            );
        }
        let deadline_id = self
            .stores
            .deadlines
            .arm(at_ms, crate::deadline::DeadlineTag::DelayedJob, 0)
            .map_err(|error| error.to_string().into_bytes())?;
        self.delayed_jobs.push(PendingDelayedJob {
            deadline_id,
            on_fire,
        });
        Ok(())
    }

    pub(crate) fn collect_sessions_scratch(&mut self) -> Vec<multiplexer_state::SessionId> {
        self.stores
            .state
            .collect_sessions(&mut self.scratch.sessions);
        self.scratch.sessions.clone()
    }

    pub(crate) fn collect_session_links_scratch(
        &mut self,
        session: multiplexer_state::SessionId,
    ) -> Vec<WindowLinkSnapshot> {
        self.stores
            .state
            .collect_session_links(session, &mut self.scratch.links);
        self.scratch.links.clone()
    }

    pub(crate) fn collect_window_panes_scratch(
        &mut self,
        window: multiplexer_state::WindowId,
    ) -> Vec<PaneId> {
        self.stores
            .state
            .collect_window_panes(window, &mut self.scratch.panes);
        self.scratch.panes.clone()
    }

    pub(crate) fn snapshot_window_pane_sizes(
        &mut self,
        window: multiplexer_state::WindowId,
    ) -> u32 {
        self.stores
            .state
            .collect_window_panes(window, &mut self.scratch.panes);
        self.scratch.pane_sizes.clear();
        for &pane_id in &self.scratch.panes {
            let pane = self
                .stores
                .state
                .pane(pane_id)
                .expect("collected pane exists");
            self.scratch
                .pane_sizes
                .push((pane_id, pane.rect.width, pane.rect.height));
        }
        u32::try_from(self.scratch.pane_sizes.len()).expect("window pane count fits in u32")
    }

    pub(crate) fn emit_resized_panes(&mut self) {
        for index in 0..self.scratch.pane_sizes.len() {
            let (pane_id, old_width, old_height) = self.scratch.pane_sizes[index];
            let pane = self
                .stores
                .state
                .pane(pane_id)
                .expect("existing pane exists after split");
            if pane.rect.width != old_width || pane.rect.height != old_height {
                crate::clients::emit_request(
                    self.output,
                    self.next_request_id,
                    RequestKind::ResizePane {
                        pane: pane_id,
                        width: pane.rect.width,
                        height: pane.rect.height,
                    },
                );
            }
        }
    }

    pub(crate) fn emit_resized_panes_live(&mut self) {
        for index in 0..self.scratch.pane_sizes.len() {
            let (pane_id, old_width, old_height) = self.scratch.pane_sizes[index];
            let Some(pane) = self.stores.state.pane(pane_id) else {
                continue;
            };
            if pane.rect.width != old_width || pane.rect.height != old_height {
                crate::clients::emit_request(
                    self.output,
                    self.next_request_id,
                    RequestKind::ResizePane {
                        pane: pane_id,
                        width: pane.rect.width,
                        height: pane.rect.height,
                    },
                );
            }
        }
    }

    pub(crate) fn emit_closed_panes(&mut self, panes: &[PaneId]) {
        for &pane in panes {
            crate::clients::emit_request(
                self.output,
                self.next_request_id,
                RequestKind::ClosePane { pane },
            );
        }
    }

    pub(crate) fn insert_key_events_after(&mut self, client: ClientId, keys: &[KeyCode]) {
        if !keys.is_empty() && self.check_staged_effect_capacity() {
            self.queue_front.push(FrontInsert::KeyEvents {
                client,
                keys: keys.to_vec(),
            });
        }
    }

    pub(crate) fn insert_parse_error_after(&mut self, message: Vec<u8>) {
        if self.check_staged_effect_capacity() {
            self.queue_front.push(FrontInsert::ParseError { message });
        }
    }

    pub(crate) const fn mark_stop_server(&mut self) {
        self.stop_server = true;
    }

    pub(crate) fn finish(self) -> ContextEffects {
        ContextEffects {
            lines: self.lines,
            raw_output: self.raw_output,
            async_errors: self.async_errors,
            exit_status: self.exit_status,
            run_hook_now: self.run_hook_now,
            fire_event: self.fire_event,
            inserted: self.inserted,
            queue_front: self.queue_front,
            queue_back: self.queue_back,
            background_jobs: self.background_jobs,
            delayed_jobs: self.delayed_jobs,
            wait_prompt: self.wait_prompt,
            wait_popup: self.wait_popup,
            installed_popup: self.installed_popup,
            closed_popup: self.closed_popup,
            updated_current: self.updated_current,
            limit_error: self.limit_error,
            stop_server: self.stop_server,
        }
    }
    pub(crate) const fn host_info(&self) -> &HostInfo {
        &self.stores.host_info
    }

    pub(crate) fn expand_format_time(
        &self,
        template: &[u8],
        target: FormatTarget<'_>,
    ) -> Result<Vec<u8>, ExpandError> {
        let mut out = Vec::new();
        let target = if target.extra_formats.is_empty() && !self.hook_ctx.formats.is_empty() {
            target.with_extra_formats(&self.hook_ctx.formats)
        } else {
            target
        };
        let context_locals: [(&[u8], &[u8]); 2] = [
            (b"command", self.command.name()),
            (b"current_file", self.source_file.unwrap_or(b"")),
        ];
        let mut refs = self.stores.store_refs();
        refs.mouse_event = self.mouse_event.as_ref();
        refs.resolved_facts = self.resolved_facts;
        refs.job_client = self.client();
        refs.job_directory = Some(self.client_base_directory());
        refs.job_tag = FORMAT_TAG_NONE;
        let flags = multiplexer_format::Flags {
            time: true,
            ..multiplexer_format::Flags::PLAIN
        };
        let _ = self.stores.format.borrow_mut().expand_into_with_flags(
            template,
            refs,
            target,
            &[],
            &context_locals,
            flags,
            self.now_ms,
            &mut out,
        )?;
        Ok(out)
    }

    pub(crate) fn expand_format_into_no_jobs(
        &self,
        template: &[u8],
        target: FormatTarget<'_>,
        out: &mut Vec<u8>,
    ) -> Result<(), ExpandError> {
        let target = if target.extra_formats.is_empty() && !self.hook_ctx.formats.is_empty() {
            target.with_extra_formats(&self.hook_ctx.formats)
        } else {
            target
        };
        let context_locals: [(&[u8], &[u8]); 2] = [
            (b"command", self.command.name()),
            (b"current_file", self.source_file.unwrap_or(b"")),
        ];
        let mut refs = self.stores.store_refs();
        refs.mouse_event = self.mouse_event.as_ref();
        refs.resolved_facts = self.resolved_facts;
        refs.job_client = self.client();
        refs.job_directory = Some(self.client_base_directory());
        refs.job_tag = FORMAT_TAG_NONE;
        let flags = multiplexer_format::Flags {
            no_jobs: true,
            ..multiplexer_format::Flags::PLAIN
        };
        let _ = self.stores.format.borrow_mut().expand_into_with_flags(
            template,
            refs,
            target,
            &[],
            &context_locals,
            flags,
            self.now_ms,
            out,
        )?;
        Ok(())
    }

    pub(crate) fn expand_format_time_verbose(
        &mut self,
        template: &[u8],
        target: FormatTarget<'_>,
    ) -> Result<(Vec<u8>, Vec<Vec<u8>>), (ExpandError, Vec<Vec<u8>>)> {
        let mut out = Vec::new();
        let mut trace = Vec::new();
        let target = if target.extra_formats.is_empty() && !self.hook_ctx.formats.is_empty() {
            target.with_extra_formats(&self.hook_ctx.formats)
        } else {
            target
        };
        let context_locals: [(&[u8], &[u8]); 2] = [
            (b"command", self.command.name()),
            (b"current_file", self.source_file.unwrap_or(b"")),
        ];
        let job_client = self.client();
        let job_dir = self.client_base_directory().to_vec();
        let refs = StoreRefs {
            state: &self.stores.state,
            options: &self.stores.options,
            environment: &self.stores.environment,
            buffers: &self.stores.buffers,
            keys: &self.stores.keys,
            clients: &self.stores.clients,
            client_store: &self.stores.client_store,
            modes: &self.stores.modes,
            alerts: &self.stores.alerts,
            panes: &self.stores.panes,
            host_info: &self.stores.host_info,
            paths: self.stores.paths,
            startup_time_zone: self.stores.startup_time_zone.as_deref(),
            mouse_event: self.mouse_event.as_ref(),
            codepoint_widths: &self.stores.codepoint_widths,
            format_jobs: Some(&self.stores.format_jobs),
            resolved_facts: self.resolved_facts,
            resolved_answers: &[],
            job_client,
            job_directory: Some(job_dir.as_slice()),
            job_tag: FORMAT_TAG_NONE,
            job_read_only: false,
            caller_environment: &[],
        };
        let flags = multiplexer_format::Flags {
            time: true,
            ..multiplexer_format::Flags::PLAIN
        };
        let fixes = match self.stores.format.get_mut().expand_verbose_into_with_flags(
            template,
            refs,
            target,
            &[],
            &context_locals,
            flags,
            self.now_ms,
            &mut out,
            &mut trace,
        ) {
            Ok(fixes) => fixes,
            Err(error) => return Err((error, trace)),
        };
        for fix in fixes.iter() {
            self.record_difference(fix.id());
        }
        Ok((out, trace))
    }

    pub(crate) fn client_base_directory(&self) -> &[u8] {
        if let Some(client_id) = self.client()
            && let Some(session_id) = self
                .stores
                .state
                .client(client_id)
                .and_then(|client| client.session)
            && let Some(cwd) = self.stores.state.session_cwd(session_id)
            && !cwd.is_empty()
        {
            return cwd;
        }
        if let Some(dir) = self.caller.directory.as_deref()
            && !dir.is_empty()
        {
            return dir;
        }
        if let Some(home) = self.caller.home.as_deref()
            && !home.is_empty()
        {
            return home;
        }
        if let Some(home) = self
            .stores
            .environment
            .global()
            .find(b"HOME")
            .and_then(|entry| entry.value)
            && !home.is_empty()
        {
            return home;
        }
        b"/"
    }
}

pub(crate) fn check_name_limit(kind: &'static str, len: usize) -> Result<(), Vec<u8>> {
    if len > NAME_BYTES_MAX {
        return Err(
            format!("{kind} name too long ({len} bytes, max {NAME_BYTES_MAX})").into_bytes(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use multiplexer_lang::{Command, CommandKind};
    use multiplexer_state::{Limits, NewSessionSpec, find::FindState};
    use multiplexer_text::key::KeyCode;

    use super::{
        CONTEXT_LINES_BYTES_MAX, CONTEXT_LINES_MAX, CommandContext, ContextInit,
        DIFF_CONTEXT_EFFECTS_LIMIT, LOOKUP_EXTRA_LOCALS_MAX, OwnedCaller, Scratch,
    };
    use crate::{
        hooks::QueueHookContext,
        io::{DIFF_OUTPUT_LIMIT, OUTPUT_REPLIES_MAX, Output, REPLY_BYTES_MAX, Reply, ReplyKind},
        stores::{EngineStartup, Stores},
        variables::FormatTarget,
    };

    fn dummy_command() -> Command {
        Command {
            kind: CommandKind::DisplayMessage,
            group: 0,
            flags: Vec::new(),
            positionals: Vec::new(),
            file: None,
            line: 0,
        }
    }

    fn init_for<'a>(
        command: &'a Command,
        client: Option<multiplexer_state::ClientId>,
        caller: &'a OwnedCaller,
        hook_ctx: &'a QueueHookContext,
    ) -> ContextInit<'a> {
        let qc = super::QueueClient::from_connected(client);
        ContextInit {
            command,
            exec_client: qc,
            guard_client: None,
            target_client: None,
            caller,
            current: FindState::empty(),
            source: FindState::empty(),
            target: FindState::empty(),
            event_key: KeyCode::NONE,
            hook_ctx,
            source_file: None,
            parse_verbose: false,
            active_background_jobs: 0,
            now_ms: 0,
            resolved_facts: &[],
            group: 0,
        }
    }

    fn make_stores() -> (Stores, multiplexer_state::ClientId) {
        let limits = Limits {
            sessions: 4,
            windows: 8,
            links: 8,
            panes: 8,
            panes_per_window: 4,
            queue_depth: 16,
        };
        let startup = EngineStartup {
            global_environment: vec![b"HOME=/env-home".to_vec()],
            ..EngineStartup::default()
        };
        let mut stores = Stores::try_new(limits, &startup).unwrap();
        let sid = stores.state.allocate_session_id().unwrap();
        let wid = stores.state.allocate_window_id().unwrap();
        let pid = stores.state.allocate_pane_id().unwrap();
        stores
            .state
            .commit_new_session(NewSessionSpec {
                id: sid,
                name: b"s0".to_vec(),
                window_id: wid,
                window_name: b"sh".to_vec(),
                pane_id: pid,
                pid: 1000,
                width: 80,
                height: 24,
                now_ms: 0,
            })
            .unwrap();
        stores
            .state
            .set_session_cwd(sid, b"/sess-cwd".to_vec())
            .unwrap();
        let cid = stores.state.allocate_client_id().unwrap();
        stores
            .state
            .connect_client(cid, b"c0".to_vec(), b"tty0".to_vec(), Some(sid), 0)
            .unwrap();
        (stores, cid)
    }

    #[test]
    fn client_base_directory_follows_tmux_fallback_order() {
        let (mut stores, cid) = make_stores();
        let cmd = dummy_command();
        let hook_ctx = QueueHookContext::default();
        let mut output = Output::new();
        let mut next_req = 0u64;
        let mut scratch = Scratch::with_session_capacity(4);
        let caller = OwnedCaller {
            directory: Some(b"/caller-dir".to_vec()),
            home: Some(b"/caller-home".to_vec()),
            environment: Vec::new(),
        };

        let init_sess = init_for(&cmd, Some(cid), &caller, &hook_ctx);
        let ctx_sess = CommandContext::new(
            &mut stores,
            &mut output,
            &mut next_req,
            &mut scratch,
            init_sess,
        );
        assert_eq!(ctx_sess.client_base_directory(), b"/sess-cwd");

        let init_dir = init_for(&cmd, None, &caller, &hook_ctx);
        let ctx_dir = CommandContext::new(
            &mut stores,
            &mut output,
            &mut next_req,
            &mut scratch,
            init_dir,
        );
        assert_eq!(ctx_dir.client_base_directory(), b"/caller-dir");

        let empty_caller = OwnedCaller::default();
        let init_env = init_for(&cmd, None, &empty_caller, &hook_ctx);
        let ctx_env = CommandContext::new(
            &mut stores,
            &mut output,
            &mut next_req,
            &mut scratch,
            init_env,
        );
        assert_eq!(ctx_env.client_base_directory(), b"/env-home");
    }

    #[test]
    fn context_lookup_and_output_limits_bound_growth() {
        let (mut stores, _cid) = make_stores();
        let cmd = dummy_command();
        let hook_ctx = QueueHookContext::default();
        let mut output = Output::new();
        let mut next_req = 0u64;
        let mut scratch = Scratch::with_session_capacity(4);
        let caller = OwnedCaller::default();
        let init = init_for(&cmd, None, &caller, &hook_ctx);
        let mut ctx =
            CommandContext::new(&mut stores, &mut output, &mut next_req, &mut scratch, init);

        let too_many_locals = vec![(b"k".as_slice(), b"v".as_slice()); LOOKUP_EXTRA_LOCALS_MAX + 1];
        assert!(
            ctx.expand_format_with_locals(b"#{k}", FormatTarget::empty(), &too_many_locals)
                .is_err()
        );
        for _ in 0..=CONTEXT_LINES_MAX {
            ctx.print_line(Vec::new());
        }
        let effects = ctx.finish();
        assert_eq!(effects.lines.len(), CONTEXT_LINES_MAX);
        assert_eq!(
            effects.limit_error.as_ref().map(|(id, _)| *id),
            Some(DIFF_CONTEXT_EFFECTS_LIMIT)
        );

        let mut capped = Output::new();
        for _ in 0..=OUTPUT_REPLIES_MAX {
            capped.push_reply(Reply {
                command: None,
                kind: ReplyKind::Ok { lines: Vec::new() },
            });
        }
        assert_eq!(capped.replies().len(), OUTPUT_REPLIES_MAX);
        assert_eq!(capped.dropped_replies(), 1);
        assert_eq!(
            capped.differences(),
            &[crate::io::Difference::new(DIFF_OUTPUT_LIMIT)]
        );
    }

    #[test]
    fn output_lines_and_replies_stop_at_the_byte_cap() {
        let (mut stores, _cid) = make_stores();
        let cmd = dummy_command();
        let hook_ctx = QueueHookContext::default();
        let mut output = Output::new();
        let mut next_req = 0u64;
        let mut scratch = Scratch::with_session_capacity(4);
        let caller = OwnedCaller::default();
        let init = init_for(&cmd, None, &caller, &hook_ctx);
        let mut ctx =
            CommandContext::new(&mut stores, &mut output, &mut next_req, &mut scratch, init);

        ctx.print_line(vec![b'x'; CONTEXT_LINES_BYTES_MAX]);
        ctx.print_line(vec![b'y']);
        let effects = ctx.finish();
        assert_eq!(effects.lines.len(), 1);
        assert_eq!(
            effects.limit_error,
            Some((
                DIFF_CONTEXT_EFFECTS_LIMIT,
                b"too much output (max 16777216 bytes)".to_vec()
            ))
        );

        let mut capped = Output::new();
        capped.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok {
                lines: vec![vec![b'x'; REPLY_BYTES_MAX], vec![b'y']],
            },
        });
        assert_eq!(
            capped.replies(),
            &[Reply {
                command: None,
                kind: ReplyKind::Error {
                    message: b"reply too large (max 16777216 bytes)".to_vec(),
                },
            }]
        );
        assert_eq!(
            capped.differences(),
            &[crate::io::Difference::new(DIFF_OUTPUT_LIMIT)]
        );
    }
}
