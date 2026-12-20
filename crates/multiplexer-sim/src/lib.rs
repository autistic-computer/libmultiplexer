//! A fake host for testing [`Engine`] without real PTYs, processes, files or a
//! wall clock.
//!
//! [`Sim`] wraps a tmux [`Engine`], drives its synchronous input loop until
//! waiting requests settle, records the effects the engine asked for and checks
//! invariants after every step. It fakes pane spawns (with simulated PIDs
//! starting at `1000`), an in-memory file map with globbing, scripted shell
//! jobs, pane captures, on-demand pane facts, copy-mode results, popups,
//! temporary files, account lookups, host reports and executable checks.
//!
//! It opens no PTYs, spawns no processes, touches no real files and never reads
//! the system clock. You advance time with [`Sim::advance_ms`] and inspect what
//! the engine emitted in the returned [`StepOutcome`] or in the cumulative logs
//! on [`Sim`]. When a test needs custom handling for some requests, pass a
//! [`RequestHost`] to [`Sim::submit_input_with`] and return `None` to fall back
//! to [`Sim`]'s scripted defaults.
//!
//! # Running commands
//!
//! Create a [`Sim`] with explicit [`Limits`], run commands with
//! [`Sim::run_strs`], and inspect both the replies and the recorded pane
//! lifecycle:
//!
//! ```
//! use multiplexer_engine::ReplyKind;
//! use multiplexer_sim::Sim;
//! use multiplexer_state::{Limits, PaneId};
//!
//! let limits = Limits {
//!     sessions: 16,
//!     windows: 32,
//!     links: 64,
//!     panes: 64,
//!     panes_per_window: 16,
//!     queue_depth: 64,
//! };
//! let mut sim = Sim::try_new(limits)?;
//!
//! let created = sim.run_strs(&[
//!     "new-session", "-d", "-s", "work", "-x", "80", "-y", "24",
//! ]);
//! assert_eq!(created.reply.kind, ReplyKind::Ok { lines: Vec::new() });
//!
//! let split = sim.run_strs(&["split-window", "-d", "-t", "work:0"]);
//! assert_eq!(split.reply.kind, ReplyKind::Ok { lines: Vec::new() });
//!
//! let listed = sim.run_strs(&[
//!     "list-panes",
//!     "-t",
//!     "work:0",
//!     "-F",
//!     "#{pane_id} #{pane_width}x#{pane_height} #{pane_left},#{pane_top}",
//! ]);
//! assert_eq!(
//!     listed.reply.kind,
//!     ReplyKind::Ok {
//!         lines: vec![
//!             b"%0 80x12 0,0".to_vec(),
//!             b"%1 80x11 0,13".to_vec(),
//!         ],
//!     }
//! );
//! assert_eq!(sim.started_panes().len(), 2);
//! assert_eq!(sim.started_panes()[0].pane, PaneId::new(0));
//! assert_eq!(sim.started_panes()[0].pid, 1000);
//! # Ok::<(), multiplexer_state::LimitsError>(())
//! ```
//!
//! # Scripting files, jobs and failures
//!
//! Seed virtual files with [`Sim::set_file`], script shell output with
//! [`Sim::set_job`], or inject one-shot failures with methods such as
//! [`Sim::fail_next_start`]:
//!
//! ```
//! use multiplexer_engine::ReplyKind;
//! use multiplexer_sim::Sim;
//! use multiplexer_state::Limits;
//!
//! # let limits = Limits {
//! #     sessions: 16,
//! #     windows: 32,
//! #     links: 64,
//! #     panes: 64,
//! #     panes_per_window: 16,
//! #     queue_depth: 64,
//! # };
//! let mut sim = Sim::try_new(limits)?;
//! sim.run_strs(&["new-session", "-d", "-s", "work"]);
//!
//! sim.set_job(b"echo hi".to_vec(), 0, b"hi\n".to_vec());
//! let job = sim.run_strs(&["run-shell", "echo hi"]);
//! assert_eq!(
//!     job.reply.kind,
//!     ReplyKind::Ok {
//!         lines: vec![b"hi".to_vec()],
//!     }
//! );
//!
//! sim.fail_next_start(b"fork failed");
//! let failed = sim.run_strs(&["new-window", "-d", "-t", "work:1"]);
//! assert_eq!(
//!     failed.reply.kind,
//!     ReplyKind::Error {
//!         message: b"create window failed: fork failed".to_vec(),
//!     }
//! );
//! # Ok::<(), multiplexer_state::LimitsError>(())
//! ```
//!
//! # Supplying a custom host
//!
//! Implement [`RequestHost`] and call [`Sim::submit_input_with`] to handle
//! chosen requests yourself while leaving the rest to [`Sim`]:
//!
//! ```
//! use multiplexer_engine::{
//!     Caller, Engine, Input, ReplyKind, Request, RequestKind,
//! };
//! use multiplexer_sim::{HostReply, HostedStep, RequestHost, Sim};
//! use multiplexer_state::Limits;
//!
//! struct JobHost;
//!
//! impl RequestHost for JobHost {
//!     fn answer(
//!         &mut self,
//!         _engine: &Engine,
//!         request: &Request,
//!     ) -> Option<HostReply> {
//!         match &request.kind {
//!             RequestKind::RunJob { command, .. } => {
//!                 let mut output = b"ran: ".to_vec();
//!                 output.extend_from_slice(command);
//!                 Some(HostReply::JobFinished { status: 0, output })
//!             }
//!             _ => None,
//!         }
//!     }
//! }
//!
//! # let limits = Limits {
//! #     sessions: 16,
//! #     windows: 32,
//! #     links: 64,
//! #     panes: 64,
//! #     panes_per_window: 16,
//! #     queue_depth: 64,
//! # };
//! let mut sim = Sim::try_new(limits)?;
//! sim.run_strs(&["new-session", "-d", "-s", "work"]);
//!
//! let mut host = JobHost;
//! let step = sim.submit_input_with(
//!     Input::Command {
//!         client: None,
//!         caller: Caller::empty(),
//!         arguments: &[b"run-shell", b"date"],
//!     },
//!     &mut host,
//! );
//! let HostedStep::Completed(outcome) = step else {
//!     panic!("expected completed step");
//! };
//! assert_eq!(
//!     outcome.replies[0].kind,
//!     ReplyKind::Ok {
//!         lines: vec![b"ran: date".to_vec()],
//!     }
//! );
//! # Ok::<(), multiplexer_state::LimitsError>(())
//! ```
//!
//! # Invariants, limits and threads
//!
//! Every submission to the underlying [`Engine`] advances the simulated clock
//! by `1` ms (saturating) and runs [`Engine::check_invariants`], panicking if
//! any state invariant fails. Whenever a step settles, [`Sim`] also checks that
//! every control-mode client's `%begin` guards are closed by a matching `%end`
//! or `%error` line, panicking on mismatch or an unclosed guard.
//!
//! A step panics if waiting requests do not settle within `4096` rounds.
//! [`glob_virtual_files`] rejects patterns deeper than `256` path components,
//! traversals past `65_536` steps or matches past `4096` paths.
//!
//! tmux names, paths, commands and replies are raw byte slices (`&[u8]` and
//! `Vec<u8>`) with no assumption of UTF-8. [`Sim`] allocates freely to keep
//! owned logs of every recorded request and effect. [`Sim`] is `Send` but not
//! `Sync` because it holds an [`Engine`]; every record, outcome and reply type
//! in this crate is `Send` and `Sync`.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

use std::collections::{BTreeMap, VecDeque};

use multiplexer_engine::{
    AccountIdQuery, AccountKind, Caller, ClearHyperlinks, ClientBytesKind, ClientExitReason,
    ClientTheme, ClientViewBuffer, ClientViewError, CompletionOutcome, CopyAction, CopySettings,
    Difference, Engine, EngineStartup, ExecutableCheck, FileWriteMode, HostInfo, Input,
    JobOutputMode, JobStderr, KeyCode, Output, PaneCaptureResult, PaneCaptureSource, PaneCursor,
    PaneExitStatus, PaneFact, PaneFactAnswer, PaneFactAnswerValue, PaneFactQuery, PaneHistory,
    PaneMouseModes, PaneProgressBar, PaneShellMark, PaneStartMode, PaneTerminalModes,
    PipeDirection, PopupFact, PromptFreeze, RawMouseEvent, RedrawScope, Reply, Request, RequestId,
    RequestKind, ResolvedAccount,
};
use multiplexer_state::{ClientId, Limits, LimitsError, PaneId};

const FIRST_PID: u32 = 1_000;
const SIM_STEPS_MAX: u32 = 4_096;
const GLOB_RESULTS_MAX: usize = 4_096;
const GLOB_DEPTH_MAX: usize = 256;
const GLOB_WORK_MAX: usize = 65_536;

/// A [`RequestKind::StartPane`] request completed by [`Sim`].
///
/// `pid` is the simulated process id returned in
/// [`CompletionOutcome::Started`]; the other fields copy the request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartedPane {
    pub pane: PaneId,
    pub pid: u32,
    pub arguments: Vec<Vec<u8>>,
    pub shell: Vec<u8>,
    pub mode: PaneStartMode,
    pub directory: Option<Vec<u8>>,
    pub environment: Vec<(Vec<u8>, Vec<u8>)>,
    pub width: u32,
    pub height: u32,
}

/// A recorded [`RequestKind::ResizePane`] effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResizedPane {
    pub pane: PaneId,
    pub width: u32,
    pub height: u32,
}

/// Bytes written to a pane by a [`RequestKind::WritePane`] effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneWrite {
    pub pane: PaneId,
    pub data: Vec<u8>,
}

/// One line emitted for a pane in view mode by [`RequestKind::PaneViewLine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneViewLine {
    pub pane: PaneId,
    pub line: Vec<u8>,
}

/// A recorded [`RequestKind::RunJob`] request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartedJob {
    pub command: Vec<u8>,
    pub directory: Option<Vec<u8>>,
    pub environment: Vec<(Vec<u8>, Vec<u8>)>,
    pub stderr: JobStderr,
    pub output_mode: JobOutputMode,
}

/// Bytes emitted for a client by a [`RequestKind::ClientBytes`] effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientMessage {
    pub client: ClientId,
    pub kind: ClientBytesKind,
    pub data: Vec<u8>,
}

/// A recorded fire-and-forget client request other than [`ClientMessage`].
///
/// Each variant copies the matching [`RequestKind`] (`DetachClient`,
/// `SuspendClient`, `LockClient`, `ExecClient`, `RedrawClient`,
/// `QueryClipboard`, `QueryTerminalColours`, `ReportPaneColours`,
/// `ClientMessage`, `PromptOpened` or `EndClient`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientAction {
    Detached {
        client: ClientId,
        reason: ClientExitReason,
        session: Option<Vec<u8>>,
    },
    Suspended {
        client: ClientId,
    },
    Locked {
        client: ClientId,
        command: Vec<u8>,
    },
    Exec {
        client: ClientId,
        command: Vec<u8>,
        shell: Vec<u8>,
    },
    Redraw {
        client: ClientId,
        scope: RedrawScope,
    },
    QueryClipboard {
        client: ClientId,
    },
    QueryTerminalColours {
        client: ClientId,
    },
    ReportPaneColours {
        client: ClientId,
        pane: PaneId,
        report: Vec<u8>,
    },
    /// A [`RequestKind::ClientMessage`] status-bar message.
    StatusMessage {
        client: ClientId,
        message: Vec<u8>,
        delay_ms: u32,
        ignore_keys: bool,
        ignore_styles: bool,
    },
    PromptOpened {
        client: Option<ClientId>,
        pane: Option<PaneId>,
        freeze: PromptFreeze,
    },
    Ended {
        client: ClientId,
        reason: ClientExitReason,
        message: Option<Vec<u8>>,
    },
}

/// A recorded [`RequestKind::SetClipboard`] effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardWrite {
    pub client: Option<ClientId>,
    pub selection: Vec<u8>,
    pub data: Vec<u8>,
}

/// Exit status and output bytes returned for a scripted
/// [`RequestKind::RunJob`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptedJob {
    pub status: i32,
    pub output: Vec<u8>,
}

/// A recorded [`RequestKind::CopyModeAction`] request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyActionRequest {
    pub pane: PaneId,
    pub source_pane: PaneId,
    pub action: CopyAction,
    pub settings: CopySettings,
    pub repeat_count: u32,
}

/// A recorded [`RequestKind::CapturePane`] request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapturePaneRequest {
    pub pane: PaneId,
    pub source: PaneCaptureSource,
}

/// A recorded [`RequestKind::ClearPaneHistory`] request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClearedPaneHistory {
    pub pane: PaneId,
    pub hyperlinks: ClearHyperlinks,
}

/// A [`RequestKind::OpenPanePipe`] request completed by [`Sim`] or a
/// [`RequestHost`].
///
/// `pid` is the process id returned in [`CompletionOutcome::PipeOpened`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedPanePipe {
    pub pane: PaneId,
    pub command: Vec<u8>,
    pub direction: PipeDirection,
    pub pid: u32,
}

/// A recorded [`RequestKind::FeedPaneInput`] request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FedPaneInput {
    pub pane: PaneId,
    pub client: Option<ClientId>,
}

/// Owned counterpart of [`PaneCaptureResult`] for scripting [`Sim`] and
/// [`HostReply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedPaneCaptureResult {
    Bytes(Vec<u8>),
    NoAlternateScreen,
}

/// Owned counterpart of [`PaneFactAnswerValue`] for scripting on-demand pane
/// facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedPaneFactValue {
    Missing,
    Bytes(Vec<u8>),
    Search { matched_row: Option<u32> },
}

/// Owned counterpart of [`PaneFactAnswer`] pairing a query with its scripted
/// value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedPaneFactAnswer {
    pub query: PaneFactQuery,
    pub value: OwnedPaneFactValue,
}

/// A recorded [`RequestKind::OpenPopup`] request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedPopup {
    pub client: ClientId,
    pub arguments: Vec<Vec<u8>>,
    pub shell: Vec<u8>,
    pub mode: PaneStartMode,
    pub directory: Option<Vec<u8>>,
    pub environment: Vec<(Vec<u8>, Vec<u8>)>,
    pub width: u32,
    pub height: u32,
}

/// A recorded [`RequestKind::ResizePopup`] effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResizedPopup {
    pub client: ClientId,
    pub width: u32,
    pub height: u32,
}

/// Bytes written to a popup terminal by a [`RequestKind::WritePopup`] effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PopupWrite {
    pub client: ClientId,
    pub data: Vec<u8>,
}

/// A temporary file created for a [`RequestKind::CreateTempFile`] request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedTempFile {
    pub path: Vec<u8>,
    pub contents: Vec<u8>,
}

/// A recorded [`RequestKind::LookupAccount`] request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountLookupRequest {
    pub kind: AccountKind,
    pub name: Vec<u8>,
}

/// A recorded [`RequestKind::QueryTerminals`] request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalsQueryRequest {
    pub client: Option<ClientId>,
}

/// Owned counterpart of [`ResolvedAccount`] for scripting user and group
/// lookups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedResolvedAccount {
    pub id: u32,
    pub name: Vec<u8>,
}

/// Owned values returned for the next [`RequestKind::CopyModeAction`] request.
///
/// Sent back to the engine as [`CompletionOutcome::CopyModeDone`]. Its
/// [`Default`] leaves copy mode open with no copied text and no pipe command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScriptedCopyResult {
    pub exited: bool,
    pub copied: Option<Vec<u8>>,
    pub pipe_command: Option<Vec<u8>>,
}

/// The single reply and any differences from [`Sim::run`] or [`Sim::run_strs`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome {
    pub reply: Reply,
    pub differences: Vec<Difference>,
}

/// Everything the engine emitted while settling one input in [`Sim`].
///
/// Covers only the current call; cumulative logs across calls live on [`Sim`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepOutcome {
    pub replies: Vec<Reply>,
    pub differences: Vec<Difference>,
    pub pane_writes: Vec<PaneWrite>,
    pub client_bytes: Vec<ClientMessage>,
    pub client_actions: Vec<ClientAction>,
    pub clipboard: Vec<ClipboardWrite>,
    pub server_stopped: bool,
}

/// An owned answer a [`RequestHost`] returns for a waiting [`Request`].
///
/// Every variant except [`HostReply::Outside`] maps to the matching
/// [`CompletionOutcome`] and is fed back to the engine as
/// [`Input::Completion`].
///
/// Unlike [`CompletionOutcome`], `HostReply` has no `Started` or `CopyModeDone`
/// variant: return `None` from [`RequestHost::answer`] to let [`Sim`] handle
/// those requests with its scripted defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostReply {
    JobFinished {
        status: i32,
        output: Vec<u8>,
    },
    FileRead {
        contents: Vec<u8>,
    },
    FileWritten,
    GlobMatched {
        paths: Vec<Vec<u8>>,
    },
    PaneCaptured {
        result: OwnedPaneCaptureResult,
    },
    PaneHistoryCleared,
    PaneHistoryTrimmed,
    PipeOpened {
        pid: u32,
    },
    PaneInputFinished,
    PaneFacts {
        answers: Vec<OwnedPaneFactAnswer>,
    },
    PopupOpened,
    TempFileCreated {
        path: Vec<u8>,
    },
    AccountResolved {
        account: Option<OwnedResolvedAccount>,
    },
    AccountNamesResolved {
        names: Vec<Option<Vec<u8>>>,
    },
    TerminalsReport {
        text: Vec<u8>,
    },
    JobsReport {
        text: Vec<u8>,
    },
    ExecutableChecked {
        executable: ExecutableCheck,
    },
    /// Completes any waiting request with [`CompletionOutcome::Failed`].
    Failed {
        reason: Vec<u8>,
    },
    /// Stops settling immediately and yields [`HostedStep::Outside`] without
    /// completing the request.
    Outside(String),
}

/// Result of [`Sim::submit_input_with`]: either settled or stopped by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostedStep {
    /// Every waiting request settled within the step limit.
    Completed(StepOutcome),
    /// The [`RequestHost`] returned [`HostReply::Outside`] for a request.
    Outside(String),
}

/// Custom handler for waiting requests during [`Sim::submit_input_with`].
///
/// Return `Some(reply)` to answer `request` yourself, or `None` to fall back to
/// [`Sim`]'s scripted defaults and hold switches. Returning
/// [`HostReply::Outside`] stops settling immediately without completing the
/// request.
///
/// # Example
///
/// ```
/// use multiplexer_engine::{Caller, Engine, Input, Request, RequestKind};
/// use multiplexer_sim::{HostReply, HostedStep, RequestHost, Sim};
/// use multiplexer_state::Limits;
///
/// struct RejectJobs;
///
/// impl RequestHost for RejectJobs {
///     fn answer(
///         &mut self,
///         _engine: &Engine,
///         request: &Request,
///     ) -> Option<HostReply> {
///         match request.kind {
///             RequestKind::RunJob { .. } => {
///                 Some(HostReply::Outside("jobs disabled".to_owned()))
///             }
///             _ => None,
///         }
///     }
/// }
///
/// # let limits = Limits {
/// #     sessions: 16,
/// #     windows: 32,
/// #     links: 64,
/// #     panes: 64,
/// #     panes_per_window: 16,
/// #     queue_depth: 64,
/// # };
/// let mut sim = Sim::try_new(limits)?;
/// sim.run_strs(&["new-session", "-d", "-s", "work"]);
///
/// let mut host = RejectJobs;
/// let step = sim.submit_input_with(
///     Input::Command {
///         client: None,
///         caller: Caller::empty(),
///         arguments: &[b"run-shell", b"true"],
///     },
///     &mut host,
/// );
/// assert_eq!(step, HostedStep::Outside("jobs disabled".to_owned()));
/// # Ok::<(), multiplexer_state::LimitsError>(())
/// ```
pub trait RequestHost {
    /// Returns a reply for `request`, or `None` to let [`Sim`] answer it.
    fn answer(&mut self, engine: &Engine, request: &Request) -> Option<HostReply>;
}

struct ScriptedHost;

impl RequestHost for ScriptedHost {
    fn answer(&mut self, _engine: &Engine, _request: &Request) -> Option<HostReply> {
        None
    }
}

/// In-memory fake host that drives an [`Engine`] through complete test steps.
///
/// Submit commands or events with [`Sim::run_strs`], [`Sim::run`],
/// [`Sim::run_list`], [`Sim::run_text`] or [`Sim::submit_input`]. Each step
/// loops until every waiting [`Request`] settles (unless parked by a `hold_*`
/// switch), checks [`Engine::check_invariants`] after every submission, and
/// checks that all control-mode `%begin`/`%end`/`%error` guards are balanced
/// once settled.
///
/// Slice accessors (`started_panes`, `resized_panes`, `pane_writes`,
/// `client_actions` and the rest) return cumulative logs across all steps and
/// are never cleared between calls. Per-step outputs come back in
/// [`StepOutcome`].
pub struct Sim {
    engine: Engine,
    output: Output,
    now_ms: u64,
    next_pid: u32,
    next_start_pid: Option<u32>,
    next_start_failure: Option<Vec<u8>>,
    next_file_write_failure: Option<Vec<u8>>,
    next_job_failure: Option<Vec<u8>>,
    next_capture_failure: Option<Vec<u8>>,
    next_pipe_failure: Option<Vec<u8>>,
    next_feed_input_failure: Option<Vec<u8>>,
    next_fact_failure: Option<Vec<u8>>,
    next_open_popup_failure: Option<Vec<u8>>,
    next_create_temp_file_failure: Option<Vec<u8>>,
    next_lookup_account_failure: Option<Vec<u8>>,
    next_lookup_account_names_failure: Option<Vec<u8>>,
    next_query_terminals_failure: Option<Vec<u8>>,
    next_query_jobs_failure: Option<Vec<u8>>,
    next_check_executable_failure: Option<Vec<u8>>,
    hold_jobs: bool,
    hold_feed_input: bool,
    hold_clear_history: bool,
    hold_trim_history: bool,
    hold_popups: bool,
    hold_temp_files: bool,
    hold_account_name_lookups: bool,
    held_requests: Vec<Request>,
    files: BTreeMap<Vec<u8>, Vec<u8>>,
    jobs: BTreeMap<Vec<u8>, ScriptedJob>,
    accounts: BTreeMap<(AccountKind, Vec<u8>), OwnedResolvedAccount>,
    account_names_by_id: BTreeMap<(AccountKind, u32), Vec<u8>>,
    executables: BTreeMap<Vec<u8>, ExecutableCheck>,
    terminals_report: Vec<u8>,
    jobs_report: Vec<u8>,
    next_temp_file_id: u32,
    next_temp_file_path_override: Option<Vec<u8>>,
    ran_jobs: Vec<Vec<u8>>,
    copy_results: VecDeque<ScriptedCopyResult>,
    copy_actions: Vec<CopyActionRequest>,
    pane_captures: BTreeMap<PaneId, OwnedPaneCaptureResult>,
    next_capture_results: VecDeque<OwnedPaneCaptureResult>,
    pane_facts: Vec<(PaneFactQuery, OwnedPaneFactValue)>,
    next_fact_answers: VecDeque<Vec<OwnedPaneFactAnswer>>,
    capture_requests: Vec<CapturePaneRequest>,
    cleared_pane_histories: Vec<ClearedPaneHistory>,
    opened_pane_pipes: Vec<OpenedPanePipe>,
    closed_pane_pipes: Vec<PaneId>,
    trimmed_pane_histories: Vec<PaneId>,
    fed_pane_inputs: Vec<FedPaneInput>,
    fact_queries: Vec<Vec<PaneFactQuery>>,
    opened_popups: Vec<OpenedPopup>,
    resized_popups: Vec<ResizedPopup>,
    popup_writes: Vec<PopupWrite>,
    closed_popups: Vec<ClientId>,
    created_temp_files: Vec<CreatedTempFile>,
    removed_files: Vec<Vec<u8>>,
    account_lookups: Vec<AccountLookupRequest>,
    account_name_lookups: Vec<Vec<AccountIdQuery>>,
    terminals_queries: Vec<TerminalsQueryRequest>,
    jobs_queries_count: u32,
    checked_executables: Vec<Vec<u8>>,
    started_panes: Vec<StartedPane>,
    started_jobs: Vec<StartedJob>,
    cancelled_jobs: Vec<RequestId>,
    cancelled_pane_inputs: Vec<RequestId>,
    resized_panes: Vec<ResizedPane>,
    closed_panes: Vec<PaneId>,
    pane_writes: Vec<PaneWrite>,
    reset_panes: Vec<PaneId>,
    pane_view_lines: Vec<PaneViewLine>,
    client_bytes: BTreeMap<ClientId, Vec<ClientMessage>>,
    client_actions: Vec<ClientAction>,
    clipboard: Vec<ClipboardWrite>,
    server_stopped: bool,
}

impl Sim {
    /// Creates a simulator with [`EngineStartup::default`] and the clock at
    /// `0` ms.
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] when `limits` exceeds the engine's maximums.
    pub fn try_new(limits: Limits) -> Result<Self, LimitsError> {
        Self::try_new_with_startup(limits, &EngineStartup::default())
    }

    /// Creates a simulator with explicit `startup` settings and the clock at
    /// `0` ms.
    ///
    /// Simulated PIDs for panes and pipes start at `1000`. `/bin/sh` and
    /// `startup.shell` (when it starts with `/`) start marked as
    /// [`ExecutableCheck::Executable`]; other paths default to
    /// [`ExecutableCheck::NotExecutable`].
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] when `limits` exceeds the engine's maximums.
    #[expect(
        clippy::too_many_lines,
        reason = "struct literal initializes every Sim field"
    )]
    pub fn try_new_with_startup(
        limits: Limits,
        startup: &EngineStartup,
    ) -> Result<Self, LimitsError> {
        let engine = Engine::try_new_with_startup(limits, startup)?;
        Ok(Self {
            engine,
            output: Output::new(),
            now_ms: 0,
            next_pid: FIRST_PID,
            next_start_pid: None,
            next_start_failure: None,
            next_file_write_failure: None,
            next_job_failure: None,
            next_capture_failure: None,
            next_pipe_failure: None,
            next_feed_input_failure: None,
            next_fact_failure: None,
            next_open_popup_failure: None,
            next_create_temp_file_failure: None,
            next_lookup_account_failure: None,
            next_lookup_account_names_failure: None,
            next_query_terminals_failure: None,
            next_query_jobs_failure: None,
            next_check_executable_failure: None,
            hold_jobs: false,
            hold_feed_input: false,
            hold_clear_history: false,
            hold_trim_history: false,
            hold_popups: false,
            hold_temp_files: false,
            hold_account_name_lookups: false,
            held_requests: Vec::new(),
            files: BTreeMap::new(),
            jobs: BTreeMap::new(),
            accounts: BTreeMap::new(),
            account_names_by_id: BTreeMap::new(),
            executables: default_executables(startup),
            terminals_report: Vec::new(),
            jobs_report: Vec::new(),
            next_temp_file_id: 0,
            next_temp_file_path_override: None,
            ran_jobs: Vec::new(),
            copy_results: VecDeque::new(),
            copy_actions: Vec::new(),
            pane_captures: BTreeMap::new(),
            next_capture_results: VecDeque::new(),
            pane_facts: Vec::new(),
            next_fact_answers: VecDeque::new(),
            capture_requests: Vec::new(),
            cleared_pane_histories: Vec::new(),
            opened_pane_pipes: Vec::new(),
            closed_pane_pipes: Vec::new(),
            trimmed_pane_histories: Vec::new(),
            fed_pane_inputs: Vec::new(),
            fact_queries: Vec::new(),
            opened_popups: Vec::new(),
            resized_popups: Vec::new(),
            popup_writes: Vec::new(),
            closed_popups: Vec::new(),
            created_temp_files: Vec::new(),
            removed_files: Vec::new(),
            account_lookups: Vec::new(),
            account_name_lookups: Vec::new(),
            terminals_queries: Vec::new(),
            jobs_queries_count: 0,
            checked_executables: Vec::new(),
            started_panes: Vec::new(),
            started_jobs: Vec::new(),
            cancelled_jobs: Vec::new(),
            cancelled_pane_inputs: Vec::new(),
            resized_panes: Vec::new(),
            closed_panes: Vec::new(),
            pane_writes: Vec::new(),
            reset_panes: Vec::new(),
            pane_view_lines: Vec::new(),
            client_bytes: BTreeMap::new(),
            client_actions: Vec::new(),
            clipboard: Vec::new(),
            server_stopped: false,
        })
    }

    pub const fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Forwards `info` to the engine and seeds its user-id lookup table.
    ///
    /// When `info.uid` is `Some(uid)` and `info.user` is non-empty,
    /// `(AccountKind::User, uid)` is also registered for
    /// [`RequestKind::LookupAccountNames`] requests.
    pub fn set_host_info(&mut self, info: HostInfo) {
        if let Some(uid) = info.uid
            && !info.user.is_empty()
        {
            self.account_names_by_id
                .insert((AccountKind::User, uid), info.user.clone());
        }
        self.engine.set_host_info(info);
    }

    /// Returns mutable access to the underlying [`Engine`].
    ///
    /// Changes made directly through this reference bypass [`Sim`]'s clock
    /// ticks, effect logs, invariant checks and control-guard checks.
    pub const fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }

    /// Marks the start of startup config loading on the engine.
    ///
    /// Pair with [`Sim::finish_startup_config`] to flush accumulated startup
    /// config errors.
    pub const fn begin_startup_config(&mut self) {
        self.engine.begin_startup_config();
    }

    /// Finishes startup config loading and returns any flushed config errors.
    ///
    /// Unlike [`Sim::submit_input`], this does not advance [`Sim::now_ms`] and
    /// only records non-waiting effects (such as `%config-error` control
    /// lines).
    ///
    /// # Panics
    ///
    /// Panics if [`Engine::check_invariants`] fails or a control client has a
    /// mismatched or unclosed guard.
    pub fn finish_startup_config(&mut self) -> StepOutcome {
        let mut step = StepOutcome::default();
        self.output.clear();
        self.engine.finish_startup_config(&mut self.output);
        if let Err(error) = self.engine.check_invariants() {
            panic!("state invariant failed: {error:?}");
        }
        step.differences
            .extend_from_slice(self.output.differences());
        step.replies.extend_from_slice(self.output.replies());
        let requests: Vec<Request> = self.output.requests().to_vec();
        self.output.clear();
        for request in requests {
            if !request.kind.needs_completion() {
                self.record_effect(request, &mut step);
            }
        }
        self.check_control_guards();
        step
    }

    /// Returns the simulated clock in milliseconds.
    ///
    /// Starts at `0` and advances by `1` ms (saturating) on every engine
    /// submission, in addition to calls to [`Sim::advance_ms`].
    pub const fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// Advances the simulated clock by `delta_ms` milliseconds without firing
    /// deadlines.
    ///
    /// Saturates at `u64::MAX`. Submit [`Input::Deadline`] afterward if you
    /// want due timers to run.
    pub fn advance_ms(&mut self, delta_ms: u64) {
        self.now_ms = self.now_ms.saturating_add(delta_ms);
    }

    /// Returns panes whose [`RequestKind::StartPane`] succeeded.
    ///
    /// Spawns rejected by [`Sim::fail_next_start`] or a [`RequestHost`] are not
    /// included.
    pub fn started_panes(&self) -> &[StartedPane] {
        &self.started_panes
    }

    /// Returns every [`RequestKind::RunJob`] request seen, including held or
    /// failed ones.
    pub fn started_jobs(&self) -> &[StartedJob] {
        &self.started_jobs
    }

    pub fn resized_panes(&self) -> &[ResizedPane] {
        &self.resized_panes
    }

    pub fn closed_panes(&self) -> &[PaneId] {
        &self.closed_panes
    }

    pub fn pane_writes(&self) -> &[PaneWrite] {
        &self.pane_writes
    }

    pub fn reset_panes(&self) -> &[PaneId] {
        &self.reset_panes
    }

    pub fn pane_view_lines(&self) -> &[PaneViewLine] {
        &self.pane_view_lines
    }

    /// Returns all bytes recorded for `client`, or an empty slice if none.
    pub fn client_bytes(&self, client: ClientId) -> &[ClientMessage] {
        self.client_bytes.get(&client).map_or(&[], Vec::as_slice)
    }

    pub fn client_actions(&self) -> &[ClientAction] {
        &self.client_actions
    }

    pub fn clipboard(&self) -> &[ClipboardWrite] {
        &self.clipboard
    }

    pub fn copy_actions(&self) -> &[CopyActionRequest] {
        &self.copy_actions
    }

    /// Returns the command bytes of every [`RequestKind::RunJob`] request seen,
    /// including held or failed ones.
    pub fn ran_jobs(&self) -> &[Vec<u8>] {
        &self.ran_jobs
    }

    pub fn capture_requests(&self) -> &[CapturePaneRequest] {
        &self.capture_requests
    }

    pub fn cleared_pane_histories(&self) -> &[ClearedPaneHistory] {
        &self.cleared_pane_histories
    }

    /// Returns pane pipes whose [`RequestKind::OpenPanePipe`] succeeded.
    pub fn opened_pane_pipes(&self) -> &[OpenedPanePipe] {
        &self.opened_pane_pipes
    }

    pub fn closed_pane_pipes(&self) -> &[PaneId] {
        &self.closed_pane_pipes
    }

    pub fn trimmed_pane_histories(&self) -> &[PaneId] {
        &self.trimmed_pane_histories
    }

    pub fn fed_pane_inputs(&self) -> &[FedPaneInput] {
        &self.fed_pane_inputs
    }

    pub fn cancelled_jobs(&self) -> &[RequestId] {
        &self.cancelled_jobs
    }

    pub fn cancelled_pane_inputs(&self) -> &[RequestId] {
        &self.cancelled_pane_inputs
    }

    /// Parks [`RequestKind::ClearPaneHistory`] requests in
    /// [`Sim::held_requests`] instead of completing them when `hold` is `true`.
    pub fn hold_clear_history(&mut self, hold: bool) {
        self.hold_clear_history = hold;
    }

    /// Parks [`RequestKind::TrimPaneHistory`] requests in
    /// [`Sim::held_requests`] instead of completing them when `hold` is `true`.
    pub fn hold_trim_history(&mut self, hold: bool) {
        self.hold_trim_history = hold;
    }

    /// Submits [`Input::JobOutput`] to stream bytes for a running format job.
    pub fn send_job_output(&mut self, request: RequestId, data: &[u8]) -> StepOutcome {
        self.submit_input(Input::JobOutput { request, data })
    }

    /// Submits [`Input::PaneFact`] to push terminal metadata for `pane`.
    pub fn set_pane_fact(&mut self, pane: PaneId, fact: PaneFact<'_>) -> StepOutcome {
        self.submit_input(Input::PaneFact { pane, fact })
    }

    pub fn fact_queries(&self) -> &[Vec<PaneFactQuery>] {
        &self.fact_queries
    }

    /// Returns every [`RequestKind::OpenPopup`] request seen, including held or
    /// failed ones.
    pub fn opened_popups(&self) -> &[OpenedPopup] {
        &self.opened_popups
    }

    pub fn resized_popups(&self) -> &[ResizedPopup] {
        &self.resized_popups
    }

    pub fn popup_writes(&self) -> &[PopupWrite] {
        &self.popup_writes
    }

    pub fn closed_popups(&self) -> &[ClientId] {
        &self.closed_popups
    }

    /// Returns temporary files created by completed
    /// [`RequestKind::CreateTempFile`] requests.
    pub fn created_temp_files(&self) -> &[CreatedTempFile] {
        &self.created_temp_files
    }

    /// Returns paths seen in [`RequestKind::RemoveFile`] effects.
    ///
    /// [`Sim`] also removes each exact path from its virtual file map when the
    /// effect runs.
    pub fn removed_files(&self) -> &[Vec<u8>] {
        &self.removed_files
    }

    pub fn account_lookups(&self) -> &[AccountLookupRequest] {
        &self.account_lookups
    }

    pub fn account_name_lookups(&self) -> &[Vec<AccountIdQuery>] {
        &self.account_name_lookups
    }

    pub fn terminals_queries(&self) -> &[TerminalsQueryRequest] {
        &self.terminals_queries
    }

    pub const fn jobs_queries_count(&self) -> u32 {
        self.jobs_queries_count
    }

    pub fn checked_executables(&self) -> &[Vec<u8>] {
        &self.checked_executables
    }

    /// Returns waiting requests parked by `hold_*` switches until completed
    /// with [`Sim::complete_held`].
    pub fn held_requests(&self) -> &[Request] {
        &self.held_requests
    }

    /// Sets a one-shot PID for the next successful [`RequestKind::StartPane`].
    ///
    /// Does not advance the auto-incrementing PID counter and does not affect
    /// [`RequestKind::OpenPanePipe`].
    pub const fn set_next_start_pid(&mut self, pid: u32) {
        self.next_start_pid = Some(pid);
    }

    /// Parks [`RequestKind::RunJob`] requests in [`Sim::held_requests`] when
    /// `hold` is `true`, taking precedence over [`Sim::fail_next_job`].
    pub fn hold_jobs(&mut self, hold: bool) {
        self.hold_jobs = hold;
    }

    /// Parks [`RequestKind::FeedPaneInput`] requests in [`Sim::held_requests`]
    /// when `hold` is `true`, taking precedence over
    /// [`Sim::fail_next_feed_input`].
    pub fn hold_feed_input(&mut self, hold: bool) {
        self.hold_feed_input = hold;
    }

    /// Parks [`RequestKind::OpenPopup`] requests in [`Sim::held_requests`] when
    /// `hold` is `true`, taking precedence over [`Sim::fail_next_open_popup`].
    pub fn hold_popups(&mut self, hold: bool) {
        self.hold_popups = hold;
    }

    /// Parks [`RequestKind::CreateTempFile`] requests in [`Sim::held_requests`]
    /// when `hold` is `true`, without writing to the virtual file map or
    /// [`Sim::created_temp_files`].
    pub fn hold_temp_files(&mut self, hold: bool) {
        self.hold_temp_files = hold;
    }

    /// Parks [`RequestKind::LookupAccountNames`] requests in
    /// [`Sim::held_requests`] when `hold` is `true`, taking precedence over
    /// [`Sim::fail_next_lookup_account_names`].
    pub fn hold_account_name_lookups(&mut self, hold: bool) {
        self.hold_account_name_lookups = hold;
    }

    /// Scripts an account lookup for `(kind, query_name)` and also maps
    /// `(kind, id)` to `resolved_name` for batch id lookups.
    pub fn set_account(
        &mut self,
        kind: AccountKind,
        query_name: &[u8],
        id: u32,
        resolved_name: &[u8],
    ) {
        self.accounts.insert(
            (kind, query_name.to_vec()),
            OwnedResolvedAccount {
                id,
                name: resolved_name.to_vec(),
            },
        );
        self.account_names_by_id
            .insert((kind, id), resolved_name.to_vec());
    }

    /// Scripts the name returned for `(kind, id)` in
    /// [`RequestKind::LookupAccountNames`] requests.
    pub fn set_account_name_by_id(&mut self, kind: AccountKind, id: u32, name: &[u8]) {
        self.account_names_by_id.insert((kind, id), name.to_vec());
    }

    /// Removes the scripted id-to-name entry for `(kind, id)` so batch lookups
    /// answer `None`.
    pub fn remove_account_name_by_id(&mut self, kind: AccountKind, id: u32) {
        let _ = self.account_names_by_id.remove(&(kind, id));
    }

    /// Scripts the [`RequestKind::CheckExecutable`] answer for `path`.
    ///
    /// Unregistered paths report [`ExecutableCheck::NotExecutable`], except
    /// `/bin/sh` and an absolute startup shell which start as
    /// [`ExecutableCheck::Executable`].
    pub fn set_executable(&mut self, path: &[u8], executable: ExecutableCheck) {
        self.executables.insert(path.to_vec(), executable);
    }

    /// Sets the report bytes returned for [`RequestKind::QueryTerminals`].
    pub fn set_terminals_report(&mut self, text: Vec<u8>) {
        self.terminals_report = text;
    }

    /// Sets the report bytes returned for [`RequestKind::QueryJobs`].
    pub fn set_jobs_report(&mut self, text: Vec<u8>) {
        self.jobs_report = text;
    }

    /// Overrides the generated `/tmp/tmux.sim.<n>` path for the next completed
    /// [`RequestKind::CreateTempFile`] request.
    pub fn set_next_temp_file_path(&mut self, path: Vec<u8>) {
        self.next_temp_file_path_override = Some(path);
    }

    /// Fails the next non-held [`RequestKind::OpenPopup`] with `reason`.
    pub fn fail_next_open_popup(&mut self, reason: &[u8]) {
        self.next_open_popup_failure = Some(reason.to_vec());
    }

    /// Fails the next non-held [`RequestKind::CreateTempFile`] with `reason`,
    /// without adding a virtual file or recording it in
    /// [`Sim::created_temp_files`].
    pub fn fail_next_create_temp_file(&mut self, reason: &[u8]) {
        self.next_create_temp_file_failure = Some(reason.to_vec());
    }

    /// Fails the next [`RequestKind::LookupAccount`] with `reason`.
    pub fn fail_next_lookup_account(&mut self, reason: &[u8]) {
        self.next_lookup_account_failure = Some(reason.to_vec());
    }

    /// Fails the next non-held [`RequestKind::LookupAccountNames`] with
    /// `reason`.
    pub fn fail_next_lookup_account_names(&mut self, reason: &[u8]) {
        self.next_lookup_account_names_failure = Some(reason.to_vec());
    }

    /// Fails the next [`RequestKind::QueryTerminals`] with `reason`.
    pub fn fail_next_query_terminals(&mut self, reason: &[u8]) {
        self.next_query_terminals_failure = Some(reason.to_vec());
    }

    /// Fails the next [`RequestKind::QueryJobs`] with `reason`.
    pub fn fail_next_query_jobs(&mut self, reason: &[u8]) {
        self.next_query_jobs_failure = Some(reason.to_vec());
    }

    /// Fails the next [`RequestKind::CheckExecutable`] with `reason`.
    pub fn fail_next_check_executable(&mut self, reason: &[u8]) {
        self.next_check_executable_failure = Some(reason.to_vec());
    }

    /// Submits [`Input::PopupExited`] for `client`'s open popup.
    pub fn send_popup_exited(&mut self, client: ClientId, status: PaneExitStatus) -> StepOutcome {
        self.submit_input(Input::PopupExited { client, status })
    }

    /// Submits [`Input::PopupFact`] for `client`'s open popup.
    pub fn send_popup_fact(&mut self, client: ClientId, fact: PopupFact) -> StepOutcome {
        self.submit_input(Input::PopupFact { client, fact })
    }

    /// Sets the reusable [`RequestKind::CapturePane`] answer for `pane`.
    ///
    /// One-shot answers queued with [`Sim::push_capture_result`] take
    /// precedence; unscripted panes return empty bytes.
    pub fn set_pane_capture(&mut self, pane: PaneId, result: OwnedPaneCaptureResult) {
        self.pane_captures.insert(pane, result);
    }

    /// Queues a one-shot [`RequestKind::CapturePane`] answer (FIFO), taking
    /// precedence over [`Sim::set_pane_capture`] for any pane.
    pub fn push_capture_result(&mut self, result: OwnedPaneCaptureResult) {
        self.next_capture_results.push_back(result);
    }

    /// Fails the next [`RequestKind::CapturePane`] with `reason`.
    pub fn fail_next_capture(&mut self, reason: &[u8]) {
        self.next_capture_failure = Some(reason.to_vec());
    }

    /// Fails the next [`RequestKind::OpenPanePipe`] with `reason`, without
    /// consuming a PID or recording it in [`Sim::opened_pane_pipes`].
    pub fn fail_next_pipe(&mut self, reason: &[u8]) {
        self.next_pipe_failure = Some(reason.to_vec());
    }

    /// Fails the next non-held [`RequestKind::FeedPaneInput`] with `reason`.
    pub fn fail_next_feed_input(&mut self, reason: &[u8]) {
        self.next_feed_input_failure = Some(reason.to_vec());
    }

    /// Fails the next [`RequestKind::QueryPaneFacts`] with `reason`.
    pub fn fail_next_facts(&mut self, reason: &[u8]) {
        self.next_fact_failure = Some(reason.to_vec());
    }

    /// Sets or replaces the reusable answer for `query` in
    /// [`RequestKind::QueryPaneFacts`] requests.
    ///
    /// Unmatched queries answer [`OwnedPaneFactValue::Missing`]. Queued batches
    /// from [`Sim::push_fact_answers`] take precedence.
    pub fn set_pane_fact_answer(&mut self, query: PaneFactQuery, value: OwnedPaneFactValue) {
        if let Some((_, slot)) = self.pane_facts.iter_mut().find(|(q, _)| q == &query) {
            *slot = value;
        } else {
            self.pane_facts.push((query, value));
        }
    }

    /// Queues a one-shot answer batch (FIFO) returned verbatim for the next
    /// [`RequestKind::QueryPaneFacts`] request.
    pub fn push_fact_answers(&mut self, answers: Vec<OwnedPaneFactAnswer>) {
        self.next_fact_answers.push_back(answers);
    }

    /// Submits [`PaneFact::Path`] (OSC 7) for `pane`.
    pub fn set_pane_path(&mut self, pane: PaneId, path: &[u8]) -> StepOutcome {
        self.submit_input(Input::PaneFact {
            pane,
            fact: PaneFact::Path(path),
        })
    }

    /// Submits [`PaneFact::ProgressBar`] (OSC 9;4) for `pane`.
    pub fn set_pane_progress_bar(
        &mut self,
        pane: PaneId,
        progress_bar: PaneProgressBar,
    ) -> StepOutcome {
        self.submit_input(Input::PaneFact {
            pane,
            fact: PaneFact::ProgressBar(progress_bar),
        })
    }

    /// Submits [`PaneFact::Tty`] for `pane`.
    pub fn set_pane_tty(&mut self, pane: PaneId, tty: &[u8]) -> StepOutcome {
        self.submit_input(Input::PaneFact {
            pane,
            fact: PaneFact::Tty(tty),
        })
    }

    /// Submits [`Input::PanePipeClosed`] for `pane`.
    pub fn send_pane_pipe_closed(&mut self, pane: PaneId) -> StepOutcome {
        self.submit_input(Input::PanePipeClosed { pane })
    }

    /// Removes `request` from [`Sim::held_requests`], submits its completion
    /// and settles any follow-up requests.
    ///
    /// ```
    /// use multiplexer_engine::{CompletionOutcome, ReplyKind};
    /// use multiplexer_sim::Sim;
    /// use multiplexer_state::Limits;
    ///
    /// # let limits = Limits {
    /// #     sessions: 16,
    /// #     windows: 32,
    /// #     links: 64,
    /// #     panes: 64,
    /// #     panes_per_window: 16,
    /// #     queue_depth: 64,
    /// # };
    /// let mut sim = Sim::try_new(limits)?;
    /// sim.run_strs(&["new-session", "-d", "-s", "work"]);
    /// sim.hold_jobs(true);
    ///
    /// let waiting = sim.run_list(&[b"run-shell", b"echo later"]);
    /// assert!(waiting.replies.is_empty());
    /// assert_eq!(sim.held_requests().len(), 1);
    ///
    /// let req_id = sim.held_requests()[0].id;
    /// let done = sim.complete_held(
    ///     req_id,
    ///     CompletionOutcome::JobFinished {
    ///         status: 0,
    ///         output: b"later\n",
    ///     },
    /// );
    /// assert!(sim.held_requests().is_empty());
    /// assert_eq!(
    ///     done.replies[0].kind,
    ///     ReplyKind::Ok {
    ///         lines: vec![b"later".to_vec()],
    ///     }
    /// );
    /// # Ok::<(), multiplexer_state::LimitsError>(())
    /// ```
    pub fn complete_held(
        &mut self,
        request: RequestId,
        outcome: CompletionOutcome<'_>,
    ) -> StepOutcome {
        self.held_requests.retain(|req| req.id != request);
        self.submit_input(Input::Completion { request, outcome })
    }

    /// Builds `client`'s draw view at [`Sim::now_ms`] and settles any requests
    /// emitted during the build (such as `#(...)` format jobs).
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] and clears `out` if `client` is missing or a
    /// format needs on-demand pane facts, settling no requests.
    ///
    /// # Panics
    ///
    /// Panics on state invariant failure, control-guard mismatch or exceeding
    /// the 4,096-round settle limit.
    pub fn build_client_view_with_requests(
        &mut self,
        client: ClientId,
        out: &mut ClientViewBuffer,
    ) -> Result<StepOutcome, ClientViewError> {
        self.build_client_view_with_requests_and_facts(client, &[], out)
    }

    /// Same as [`Sim::build_client_view_with_requests`], supplying on-demand
    /// `facts` for this build.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] and clears `out` if `client` is missing or
    /// any needed on-demand pane fact is absent from `facts`.
    ///
    /// # Panics
    ///
    /// Panics on state invariant failure, control-guard mismatch or exceeding
    /// the 4,096-round settle limit.
    pub fn build_client_view_with_requests_and_facts(
        &mut self,
        client: ClientId,
        facts: &[PaneFactAnswer<'_>],
        out: &mut ClientViewBuffer,
    ) -> Result<StepOutcome, ClientViewError> {
        let mut step = StepOutcome::default();
        self.output.clear();
        self.engine.build_client_view_with_output_and_facts(
            client,
            self.now_ms,
            facts,
            out,
            &mut self.output,
        )?;
        if let Err(error) = self.engine.check_invariants() {
            panic!("state invariant failed: {error:?}");
        }
        self.settle_output(&mut ScriptedHost, &mut step);
        Ok(step)
    }

    /// Queues a one-shot answer (FIFO) for the next
    /// [`RequestKind::CopyModeAction`] request.
    ///
    /// When the queue is empty, [`ScriptedCopyResult::default`] is sent.
    pub fn push_copy_result(&mut self, result: ScriptedCopyResult) {
        self.copy_results.push_back(result);
    }

    /// Submits [`Input::KeyInput`] for `client`.
    pub fn send_key(&mut self, client: ClientId, key: KeyCode) -> StepOutcome {
        self.submit_input(Input::KeyInput { client, key })
    }

    /// Submits [`Input::Mouse`] for `client`.
    pub fn send_mouse(&mut self, client: ClientId, event: RawMouseEvent) -> StepOutcome {
        self.submit_input(Input::Mouse { client, event })
    }

    /// Submits [`Input::ClientFocus`] for `client`.
    pub fn send_client_focus(&mut self, client: ClientId, focused: bool) -> StepOutcome {
        self.submit_input(Input::ClientFocus { client, focused })
    }

    /// Submits [`Input::ClientThemeChanged`] for `client`.
    pub fn send_client_theme(&mut self, client: ClientId, theme: ClientTheme) -> StepOutcome {
        self.submit_input(Input::ClientThemeChanged { client, theme })
    }

    /// Submits [`Input::PaneSetClipboard`] with an empty OSC 52 selection
    /// parameter.
    pub fn send_pane_set_clipboard(&mut self, pane: PaneId, data: &[u8]) -> StepOutcome {
        self.send_pane_set_clipboard_selection(pane, b"", data)
    }

    /// Submits [`Input::PaneSetClipboard`] with an explicit OSC 52 selection
    /// parameter.
    pub fn send_pane_set_clipboard_selection(
        &mut self,
        pane: PaneId,
        selection: &[u8],
        data: &[u8],
    ) -> StepOutcome {
        self.submit_input(Input::PaneSetClipboard {
            pane,
            selection,
            data,
        })
    }

    /// Submits [`Input::PaneShellMark`] (OSC 133) for `pane`.
    pub fn send_pane_shell_mark(&mut self, pane: PaneId, mark: PaneShellMark) -> StepOutcome {
        self.submit_input(Input::PaneShellMark { pane, mark })
    }

    /// Submits [`PaneFact::MouseModes`] for `pane`.
    pub fn set_pane_mouse_modes(&mut self, pane: PaneId, modes: PaneMouseModes) -> StepOutcome {
        self.submit_input(Input::PaneFact {
            pane,
            fact: PaneFact::MouseModes(modes),
        })
    }

    /// Submits [`PaneFact::Cursor`] for `pane`.
    pub fn set_pane_cursor(&mut self, pane: PaneId, cursor: PaneCursor) -> StepOutcome {
        self.submit_input(Input::PaneFact {
            pane,
            fact: PaneFact::Cursor(cursor),
        })
    }

    /// Submits [`PaneFact::History`] for `pane`.
    pub fn set_pane_history(&mut self, pane: PaneId, history: PaneHistory) -> StepOutcome {
        self.submit_input(Input::PaneFact {
            pane,
            fact: PaneFact::History(history),
        })
    }

    /// Submits [`PaneFact::TerminalModes`] for `pane`.
    pub fn set_pane_terminal_modes(
        &mut self,
        pane: PaneId,
        modes: PaneTerminalModes,
    ) -> StepOutcome {
        self.submit_input(Input::PaneFact {
            pane,
            fact: PaneFact::TerminalModes(modes),
        })
    }

    /// Builds `client`'s draw view at [`Sim::now_ms`] without launching
    /// `#(...)` format jobs or arming animation timers.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] and clears `out` if `client` is missing or a
    /// format needs on-demand pane facts.
    pub fn build_client_view(
        &self,
        client: ClientId,
        out: &mut ClientViewBuffer,
    ) -> Result<(), ClientViewError> {
        self.engine.build_client_view(client, self.now_ms, out)
    }

    /// Same as [`Sim::build_client_view`], supplying on-demand `facts` for this
    /// build.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] and clears `out` if `client` is missing or
    /// any needed on-demand pane fact is absent from `facts`.
    pub fn build_client_view_with_facts(
        &self,
        client: ClientId,
        facts: &[PaneFactAnswer<'_>],
        out: &mut ClientViewBuffer,
    ) -> Result<(), ClientViewError> {
        self.engine
            .build_client_view_with_facts(client, self.now_ms, facts, out)
    }

    pub const fn server_stopped(&self) -> bool {
        self.server_stopped
    }

    /// Fails the next [`RequestKind::StartPane`] with `reason`, without
    /// consuming a PID or recording it in [`Sim::started_panes`].
    pub fn fail_next_start(&mut self, reason: &[u8]) {
        self.next_start_failure = Some(reason.to_vec());
    }

    /// Fails the next [`RequestKind::WriteFile`] with `reason`, leaving the
    /// virtual file map unchanged.
    pub fn fail_next_file_write(&mut self, reason: &[u8]) {
        self.next_file_write_failure = Some(reason.to_vec());
    }

    /// Fails the next non-held [`RequestKind::RunJob`] with `reason`.
    pub fn fail_next_job(&mut self, reason: &[u8]) {
        self.next_job_failure = Some(reason.to_vec());
    }

    /// Inserts or replaces a virtual file at `path` for
    /// [`RequestKind::ReadFile`] and [`RequestKind::GlobPaths`].
    ///
    /// Use `b"-"` to script standard-input reads (such as `source-file -`).
    pub fn set_file(&mut self, path: Vec<u8>, contents: Vec<u8>) {
        self.files.insert(path, contents);
    }

    /// Removes the exact key `path` from the virtual file map without
    /// normalizing separators.
    pub fn remove_file(&mut self, path: &[u8]) {
        let _ = self.files.remove(path);
    }

    /// Looks up the exact key `path` in the virtual file map without
    /// normalizing `.`, `..` or slashes.
    ///
    /// Use [`read_virtual_file`] if you need normalized lookups.
    pub fn file(&self, path: &[u8]) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    /// Scripts the exit `status` and `output` bytes returned when
    /// [`RequestKind::RunJob`] matches `command` exactly.
    ///
    /// Unregistered commands fail with `b"shell command unavailable"`.
    pub fn set_job(&mut self, command: Vec<u8>, status: i32, output: Vec<u8>) {
        self.jobs.insert(command, ScriptedJob { status, output });
    }

    /// Runs one command with no client and [`Caller::empty`], returning its
    /// single [`Reply`].
    ///
    /// Use [`Sim::run_list`] when a command list can produce zero or multiple
    /// replies (such as `;`-separated commands or a held request).
    ///
    /// # Panics
    ///
    /// Panics if the settled step does not produce exactly one reply, or on any
    /// panic from [`Sim::submit_input`].
    pub fn run(&mut self, arguments: &[&[u8]]) -> CommandOutcome {
        let mut step = self.run_list(arguments);
        assert_eq!(
            step.replies.len(),
            1,
            "expected one reply, got {:?}",
            step.replies
        );
        CommandOutcome {
            reply: step.replies.remove(0),
            differences: step.differences,
        }
    }

    /// Same as [`Sim::run`], taking UTF-8 string slices instead of byte slices.
    ///
    /// ```
    /// use multiplexer_engine::ReplyKind;
    /// use multiplexer_sim::Sim;
    /// use multiplexer_state::Limits;
    ///
    /// # let limits = Limits {
    /// #     sessions: 16,
    /// #     windows: 32,
    /// #     links: 64,
    /// #     panes: 64,
    /// #     panes_per_window: 16,
    /// #     queue_depth: 64,
    /// # };
    /// let mut sim = Sim::try_new(limits)?;
    /// sim.run_strs(&["new-session", "-d", "-s", "demo"]);
    /// let out = sim.run_strs(&["display-message", "-p", "#{session_name}"]);
    /// assert_eq!(
    ///     out.reply.kind,
    ///     ReplyKind::Ok {
    ///         lines: vec![b"demo".to_vec()],
    ///     }
    /// );
    /// # Ok::<(), multiplexer_state::LimitsError>(())
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if the settled step does not produce exactly one reply, or on any
    /// panic from [`Sim::submit_input`].
    pub fn run_strs(&mut self, arguments: &[&str]) -> CommandOutcome {
        let bytes: Vec<&[u8]> = arguments.iter().map(|arg| arg.as_bytes()).collect();
        self.run(&bytes)
    }

    /// Runs an argument vector (including `;`-separated lists) with no client
    /// and [`Caller::empty`].
    pub fn run_list(&mut self, arguments: &[&[u8]]) -> StepOutcome {
        self.run_list_as(None, Caller::empty(), arguments)
    }

    /// Submits [`Input::Command`] for `client` and `caller` and settles all
    /// waiting requests.
    pub fn run_list_as(
        &mut self,
        client: Option<ClientId>,
        caller: Caller<'_>,
        arguments: &[&[u8]],
    ) -> StepOutcome {
        self.submit_input(Input::Command {
            client,
            caller,
            arguments,
        })
    }

    /// Parses and runs command `text` with no client and [`Caller::empty`].
    pub fn run_text(&mut self, text: &[u8]) -> StepOutcome {
        self.run_text_as(None, Caller::empty(), text)
    }

    /// Submits [`Input::CommandText`] for `client` and `caller` and settles all
    /// waiting requests.
    pub fn run_text_as(
        &mut self,
        client: Option<ClientId>,
        caller: Caller<'_>,
        text: &[u8],
    ) -> StepOutcome {
        self.submit_input(Input::CommandText {
            client,
            caller,
            text,
        })
    }

    /// Submits `input` and settles every waiting request with [`Sim`]'s
    /// scripted defaults and hold switches.
    ///
    /// Each engine submission ticks [`Sim::now_ms`] by `1` ms and runs
    /// [`Engine::check_invariants`]. Non-waiting effects are appended to both
    /// the returned [`StepOutcome`] and [`Sim`]'s cumulative logs. Once no
    /// unheld waiting requests remain, [`Sim`] checks that every control
    /// client's `%begin`/`%end`/`%error` guards are balanced.
    ///
    /// # Panics
    ///
    /// Panics if [`Engine::check_invariants`] fails, a control guard is
    /// mismatched or left open, the simulated PID counter overflows `u32::MAX`,
    /// or waiting requests do not settle within `4096` rounds.
    pub fn submit_input(&mut self, input: Input<'_>) -> StepOutcome {
        match self.submit_input_with(input, &mut ScriptedHost) {
            HostedStep::Completed(step) => step,
            HostedStep::Outside(_) => unreachable!("scripted host never returns outside"),
        }
    }

    /// Same as [`Sim::submit_input`], letting `host` answer waiting requests
    /// before falling back to [`Sim`].
    ///
    /// For each waiting request, `Sim` calls [`RequestHost::answer`]. A `Some`
    /// reply other than [`HostReply::Outside`] is recorded in [`Sim`]'s logs
    /// and fed back as [`Input::Completion`]; `None` falls back to [`Sim`]'s
    /// scripted state and `hold_*` switches. Returning [`HostReply::Outside`]
    /// stops the loop immediately and returns [`HostedStep::Outside`] without
    /// completing the request.
    ///
    /// # Panics
    ///
    /// Panics on state invariant failure, simulated PID overflow, exceeding
    /// `4096` settle rounds or (when settling completes) a mismatched or
    /// unclosed control guard.
    pub fn submit_input_with(
        &mut self,
        input: Input<'_>,
        host: &mut impl RequestHost,
    ) -> HostedStep {
        let mut step = StepOutcome::default();
        self.output.clear();
        self.submit_and_check(input);
        match self.settle_output(host, &mut step) {
            Some(reason) => HostedStep::Outside(reason),
            None => HostedStep::Completed(step),
        }
    }

    fn settle_output(
        &mut self,
        host: &mut impl RequestHost,
        step: &mut StepOutcome,
    ) -> Option<String> {
        for _ in 0..SIM_STEPS_MAX {
            step.differences
                .extend_from_slice(self.output.differences());
            step.replies.extend_from_slice(self.output.replies());
            let mut waiting = Vec::new();
            let requests: Vec<Request> = self.output.requests().to_vec();
            self.output.clear();
            for request in requests {
                if request.kind.needs_completion() {
                    waiting.push(request);
                } else {
                    self.record_effect(request, step);
                }
            }
            if waiting.is_empty() {
                self.check_control_guards();
                return None;
            }
            for request in waiting {
                if let Some(reply) = host.answer(&self.engine, &request) {
                    if let Some(reason) = self.apply_host_reply(&request, reply) {
                        return Some(reason);
                    }
                } else {
                    self.answer_request(request);
                }
            }
        }
        panic!("input did not settle within {SIM_STEPS_MAX} steps");
    }

    fn apply_host_reply(&mut self, request: &Request, reply: HostReply) -> Option<String> {
        if let HostReply::Outside(reason) = reply {
            return Some(reason);
        }
        self.record_host_request(&request.kind, &reply);
        self.submit_host_reply(request.id, reply);
        None
    }

    fn record_host_request(&mut self, kind: &RequestKind, reply: &HostReply) {
        match kind {
            RequestKind::RunJob {
                command,
                directory,
                environment,
                stderr,
                output_mode,
            } => {
                self.started_jobs.push(StartedJob {
                    command: command.clone(),
                    directory: directory.clone(),
                    environment: environment.clone(),
                    stderr: *stderr,
                    output_mode: *output_mode,
                });
                self.ran_jobs.push(command.clone());
            }
            RequestKind::CapturePane { pane, source } => {
                self.capture_requests.push(CapturePaneRequest {
                    pane: *pane,
                    source: *source,
                });
            }
            RequestKind::ClearPaneHistory { pane, hyperlinks } => {
                self.cleared_pane_histories.push(ClearedPaneHistory {
                    pane: *pane,
                    hyperlinks: *hyperlinks,
                });
            }
            RequestKind::TrimPaneHistory { pane } => {
                self.trimmed_pane_histories.push(*pane);
            }
            RequestKind::OpenPanePipe {
                pane,
                command,
                direction,
            } => {
                if let HostReply::PipeOpened { pid } = *reply {
                    self.opened_pane_pipes.push(OpenedPanePipe {
                        pane: *pane,
                        command: command.clone(),
                        direction: *direction,
                        pid,
                    });
                }
            }
            RequestKind::FeedPaneInput { pane, client } => {
                self.fed_pane_inputs.push(FedPaneInput {
                    pane: *pane,
                    client: *client,
                });
            }
            RequestKind::QueryPaneFacts { queries } => {
                self.fact_queries.push(queries.clone());
            }
            _ => self.record_client_host_request(kind, reply),
        }
    }

    fn record_client_host_request(&mut self, kind: &RequestKind, reply: &HostReply) {
        match kind {
            RequestKind::OpenPopup {
                client,
                arguments,
                shell,
                mode,
                directory,
                environment,
                width,
                height,
            } => {
                self.opened_popups.push(OpenedPopup {
                    client: *client,
                    arguments: arguments.clone(),
                    shell: shell.clone(),
                    mode: *mode,
                    directory: directory.clone(),
                    environment: environment.clone(),
                    width: *width,
                    height: *height,
                });
            }
            RequestKind::CreateTempFile { contents } => {
                if let HostReply::TempFileCreated { path } = reply {
                    self.created_temp_files.push(CreatedTempFile {
                        path: path.clone(),
                        contents: contents.clone(),
                    });
                }
            }
            RequestKind::LookupAccount { kind, name } => {
                self.account_lookups.push(AccountLookupRequest {
                    kind: *kind,
                    name: name.clone(),
                });
            }
            RequestKind::LookupAccountNames { queries } => {
                self.account_name_lookups.push(queries.clone());
            }
            RequestKind::QueryTerminals { client } => {
                self.terminals_queries
                    .push(TerminalsQueryRequest { client: *client });
            }
            RequestKind::QueryJobs => {
                self.jobs_queries_count = self.jobs_queries_count.saturating_add(1);
            }
            RequestKind::CheckExecutable { path } => {
                self.checked_executables.push(path.clone());
            }
            _ => {}
        }
    }

    fn submit_host_reply(&mut self, request_id: RequestId, reply: HostReply) {
        match reply {
            HostReply::JobFinished { status, output } => {
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::JobFinished {
                        status,
                        output: &output,
                    },
                });
            }
            HostReply::FileRead { contents } => {
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::FileRead {
                        contents: &contents,
                    },
                });
            }
            HostReply::FileWritten => {
                self.submit_simple_completion(request_id, CompletionOutcome::FileWritten);
            }
            HostReply::GlobMatched { paths } => {
                let refs: Vec<&[u8]> = paths.iter().map(Vec::as_slice).collect();
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::GlobMatched { paths: &refs },
                });
            }
            HostReply::PaneCaptured { result } => {
                let borrowed = match &result {
                    OwnedPaneCaptureResult::Bytes(bytes) => PaneCaptureResult::Bytes(bytes),
                    OwnedPaneCaptureResult::NoAlternateScreen => {
                        PaneCaptureResult::NoAlternateScreen
                    }
                };
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::PaneCaptured { result: borrowed },
                });
            }
            HostReply::PaneHistoryCleared => {
                self.submit_simple_completion(request_id, CompletionOutcome::PaneHistoryCleared);
            }
            HostReply::PaneHistoryTrimmed => {
                self.submit_simple_completion(request_id, CompletionOutcome::PaneHistoryTrimmed);
            }
            HostReply::PipeOpened { pid } => {
                self.submit_simple_completion(request_id, CompletionOutcome::PipeOpened { pid });
            }
            HostReply::PaneInputFinished => {
                self.submit_simple_completion(request_id, CompletionOutcome::PaneInputFinished);
            }
            HostReply::PaneFacts { answers } => {
                let borrowed = borrow_pane_fact_answers(&answers);
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::PaneFacts { answers: &borrowed },
                });
            }
            other => self.submit_client_host_reply(request_id, other),
        }
    }

    fn submit_simple_completion(&mut self, request_id: RequestId, outcome: CompletionOutcome<'_>) {
        self.submit_and_check(Input::Completion {
            request: request_id,
            outcome,
        });
    }

    fn submit_client_host_reply(&mut self, request_id: RequestId, reply: HostReply) {
        match reply {
            HostReply::PopupOpened => {
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::PopupOpened,
                });
            }
            HostReply::TempFileCreated { path } => {
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::TempFileCreated { path: &path },
                });
            }
            HostReply::AccountResolved { account } => {
                let borrowed = account.as_ref().map(|acc| ResolvedAccount {
                    id: acc.id,
                    name: acc.name.as_slice(),
                });
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::AccountResolved { account: borrowed },
                });
            }
            HostReply::AccountNamesResolved { names } => {
                let borrowed: Vec<Option<&[u8]>> = names.iter().map(|opt| opt.as_deref()).collect();
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::AccountNamesResolved { names: &borrowed },
                });
            }
            HostReply::TerminalsReport { text } => {
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::TerminalsReport { text: &text },
                });
            }
            HostReply::JobsReport { text } => {
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::JobsReport { text: &text },
                });
            }
            HostReply::ExecutableChecked { executable } => {
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::ExecutableChecked { executable },
                });
            }
            HostReply::Failed { reason } => {
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::Failed { reason: &reason },
                });
            }
            HostReply::Outside(_) => unreachable!("outside returned above"),
            _ => unreachable!("handled by submit_host_reply"),
        }
    }

    fn answer_request(&mut self, request: Request) {
        match request.kind {
            RequestKind::StartPane { .. }
            | RequestKind::RunJob { .. }
            | RequestKind::ReadFile { .. }
            | RequestKind::GlobPaths { .. }
            | RequestKind::WriteFile { .. }
            | RequestKind::CopyModeAction { .. } => self.answer_core_request(request),
            RequestKind::CapturePane { .. }
            | RequestKind::ClearPaneHistory { .. }
            | RequestKind::OpenPanePipe { .. }
            | RequestKind::TrimPaneHistory { .. }
            | RequestKind::FeedPaneInput { .. }
            | RequestKind::QueryPaneFacts { .. } => self.answer_content_request(request),
            RequestKind::OpenPopup { .. }
            | RequestKind::CreateTempFile { .. }
            | RequestKind::LookupAccount { .. }
            | RequestKind::LookupAccountNames { .. }
            | RequestKind::QueryTerminals { .. }
            | RequestKind::QueryJobs
            | RequestKind::CheckExecutable { .. } => self.answer_client_host_request(request),
            RequestKind::ResizePane { .. }
            | RequestKind::WritePane { .. }
            | RequestKind::ResetPane { .. }
            | RequestKind::PaneViewLine { .. }
            | RequestKind::ClosePane { .. }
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
            | RequestKind::CancelJob { .. }
            | RequestKind::ClosePanePipe { .. }
            | RequestKind::CancelPaneInput { .. }
            | RequestKind::ResizePopup { .. }
            | RequestKind::WritePopup { .. }
            | RequestKind::ClosePopup { .. }
            | RequestKind::RemoveFile { .. }
            | RequestKind::StopServer => {
                unreachable!("non-waiting request reached answer_request");
            }
        }
    }

    fn answer_core_request(&mut self, request: Request) {
        let id = request.id;
        match request.kind {
            RequestKind::StartPane {
                pane,
                arguments,
                shell,
                mode,
                directory,
                environment,
                width,
                height,
            } => self.answer_start_pane(
                id,
                pane,
                arguments,
                shell,
                mode,
                directory,
                environment,
                width,
                height,
            ),
            RequestKind::RunJob {
                command,
                directory,
                environment,
                stderr,
                output_mode,
            } => self.answer_run_job(id, &command, directory, environment, stderr, output_mode),
            RequestKind::ReadFile { path } => self.answer_read_file(id, &path),
            RequestKind::GlobPaths { pattern } => self.answer_glob_paths(id, &pattern),
            RequestKind::WriteFile { path, data, mode } => {
                self.answer_write_file(id, path, data, mode);
            }
            RequestKind::CopyModeAction {
                pane,
                source_pane,
                action,
                settings,
                repeat_count,
            } => self.answer_copy_action(id, pane, source_pane, action, settings, repeat_count),
            _ => unreachable!("non-core request reached answer_core_request"),
        }
    }

    fn answer_content_request(&mut self, request: Request) {
        let id = request.id;
        match request.kind {
            RequestKind::CapturePane { pane, source } => {
                self.answer_capture_pane(id, pane, source);
            }
            RequestKind::ClearPaneHistory { pane, hyperlinks } => {
                self.cleared_pane_histories
                    .push(ClearedPaneHistory { pane, hyperlinks });
                if self.hold_clear_history {
                    self.held_requests.push(Request {
                        id,
                        kind: RequestKind::ClearPaneHistory { pane, hyperlinks },
                    });
                } else {
                    self.submit_and_check(Input::Completion {
                        request: id,
                        outcome: CompletionOutcome::PaneHistoryCleared,
                    });
                }
            }
            RequestKind::OpenPanePipe {
                pane,
                command,
                direction,
            } => self.answer_open_pane_pipe(id, pane, command, direction),
            RequestKind::TrimPaneHistory { pane } => {
                self.trimmed_pane_histories.push(pane);
                if self.hold_trim_history {
                    self.held_requests.push(Request {
                        id,
                        kind: RequestKind::TrimPaneHistory { pane },
                    });
                } else {
                    self.submit_and_check(Input::Completion {
                        request: id,
                        outcome: CompletionOutcome::PaneHistoryTrimmed,
                    });
                }
            }
            RequestKind::FeedPaneInput { pane, client } => {
                self.answer_feed_pane_input(request, pane, client);
            }
            RequestKind::QueryPaneFacts { queries } => {
                self.answer_query_pane_facts(id, queries);
            }
            _ => unreachable!("non-content request reached answer_content_request"),
        }
    }

    fn answer_client_host_request(&mut self, request: Request) {
        let id = request.id;
        match request.kind {
            RequestKind::OpenPopup { .. } => self.answer_open_popup(request),
            RequestKind::CreateTempFile { contents } => self.answer_create_temp_file(id, contents),
            RequestKind::LookupAccount { kind, name } => {
                self.answer_lookup_account(id, kind, name);
            }
            RequestKind::LookupAccountNames { queries } => {
                self.answer_lookup_account_names(id, queries);
            }
            RequestKind::QueryTerminals { client } => self.answer_query_terminals(id, client),
            RequestKind::QueryJobs => self.answer_query_jobs(id),
            RequestKind::CheckExecutable { path } => self.answer_check_executable(id, path),
            _ => unreachable!("non-client-host request reached answer_client_host_request"),
        }
    }

    fn answer_open_popup(&mut self, request: Request) {
        let id = request.id;
        let RequestKind::OpenPopup {
            client,
            arguments,
            shell,
            mode,
            directory,
            environment,
            width,
            height,
        } = request.kind
        else {
            unreachable!("non-popup request reached answer_open_popup");
        };
        self.opened_popups.push(OpenedPopup {
            client,
            arguments: arguments.clone(),
            shell: shell.clone(),
            mode,
            directory: directory.clone(),
            environment: environment.clone(),
            width,
            height,
        });
        if self.hold_popups {
            self.held_requests.push(Request {
                id,
                kind: RequestKind::OpenPopup {
                    client,
                    arguments,
                    shell,
                    mode,
                    directory,
                    environment,
                    width,
                    height,
                },
            });
            return;
        }
        if let Some(reason) = self.next_open_popup_failure.take() {
            self.submit_and_check(Input::Completion {
                request: id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        self.submit_and_check(Input::Completion {
            request: id,
            outcome: CompletionOutcome::PopupOpened,
        });
    }

    fn answer_create_temp_file(&mut self, id: RequestId, contents: Vec<u8>) {
        if self.hold_temp_files {
            self.held_requests.push(Request {
                id,
                kind: RequestKind::CreateTempFile { contents },
            });
            return;
        }
        if let Some(reason) = self.next_create_temp_file_failure.take() {
            self.submit_and_check(Input::Completion {
                request: id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        let path = self.next_temp_file_path_override.take().unwrap_or_else(|| {
            let seq = self.next_temp_file_id;
            self.next_temp_file_id = self.next_temp_file_id.saturating_add(1);
            format!("/tmp/tmux.sim.{seq}").into_bytes()
        });
        self.files.insert(path.clone(), contents.clone());
        self.created_temp_files.push(CreatedTempFile {
            path: path.clone(),
            contents,
        });
        self.submit_and_check(Input::Completion {
            request: id,
            outcome: CompletionOutcome::TempFileCreated { path: &path },
        });
    }

    fn answer_lookup_account(&mut self, id: RequestId, kind: AccountKind, name: Vec<u8>) {
        self.account_lookups.push(AccountLookupRequest {
            kind,
            name: name.clone(),
        });
        if let Some(reason) = self.next_lookup_account_failure.take() {
            self.submit_and_check(Input::Completion {
                request: id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        let resolved = self.accounts.get(&(kind, name)).cloned();
        let borrowed = resolved.as_ref().map(|acc| ResolvedAccount {
            id: acc.id,
            name: acc.name.as_slice(),
        });
        self.submit_and_check(Input::Completion {
            request: id,
            outcome: CompletionOutcome::AccountResolved { account: borrowed },
        });
    }

    fn answer_lookup_account_names(&mut self, id: RequestId, queries: Vec<AccountIdQuery>) {
        self.account_name_lookups.push(queries.clone());
        if self.hold_account_name_lookups {
            self.held_requests.push(Request {
                id,
                kind: RequestKind::LookupAccountNames { queries },
            });
            return;
        }
        if let Some(reason) = self.next_lookup_account_names_failure.take() {
            self.submit_and_check(Input::Completion {
                request: id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        let owned: Vec<Option<Vec<u8>>> = queries
            .iter()
            .map(|q| self.account_names_by_id.get(&(q.kind, q.id)).cloned())
            .collect();
        let borrowed: Vec<Option<&[u8]>> = owned.iter().map(|opt| opt.as_deref()).collect();
        self.submit_and_check(Input::Completion {
            request: id,
            outcome: CompletionOutcome::AccountNamesResolved { names: &borrowed },
        });
    }

    fn answer_query_terminals(&mut self, id: RequestId, client: Option<ClientId>) {
        self.terminals_queries
            .push(TerminalsQueryRequest { client });
        if let Some(reason) = self.next_query_terminals_failure.take() {
            self.submit_and_check(Input::Completion {
                request: id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        let report = self.terminals_report.clone();
        self.submit_and_check(Input::Completion {
            request: id,
            outcome: CompletionOutcome::TerminalsReport { text: &report },
        });
    }

    fn answer_query_jobs(&mut self, id: RequestId) {
        self.jobs_queries_count = self.jobs_queries_count.saturating_add(1);
        if let Some(reason) = self.next_query_jobs_failure.take() {
            self.submit_and_check(Input::Completion {
                request: id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        let report = self.jobs_report.clone();
        self.submit_and_check(Input::Completion {
            request: id,
            outcome: CompletionOutcome::JobsReport { text: &report },
        });
    }

    fn answer_check_executable(&mut self, id: RequestId, path: Vec<u8>) {
        let executable = self
            .executables
            .get(&path)
            .copied()
            .unwrap_or(ExecutableCheck::NotExecutable);
        self.checked_executables.push(path);
        if let Some(reason) = self.next_check_executable_failure.take() {
            self.submit_and_check(Input::Completion {
                request: id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        self.submit_and_check(Input::Completion {
            request: id,
            outcome: CompletionOutcome::ExecutableChecked { executable },
        });
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "forwards StartPane request fields to fake host storage"
    )]
    fn answer_start_pane(
        &mut self,
        request_id: multiplexer_engine::RequestId,
        pane: PaneId,
        arguments: Vec<Vec<u8>>,
        shell: Vec<u8>,
        mode: PaneStartMode,
        directory: Option<Vec<u8>>,
        environment: Vec<(Vec<u8>, Vec<u8>)>,
        width: u32,
        height: u32,
    ) {
        if let Some(reason) = self.next_start_failure.take() {
            self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        let pid = if let Some(pid) = self.next_start_pid.take() {
            pid
        } else {
            let pid = self.next_pid;
            self.next_pid = self
                .next_pid
                .checked_add(1)
                .expect("simulated pid counter overflowed");
            pid
        };
        self.started_panes.push(StartedPane {
            pane,
            pid,
            arguments,
            shell,
            mode,
            directory,
            environment,
            width,
            height,
        });
        self.submit_and_check(Input::Completion {
            request: request_id,
            outcome: CompletionOutcome::Started { pid },
        });
    }

    fn answer_run_job(
        &mut self,
        request_id: RequestId,
        command: &[u8],
        directory: Option<Vec<u8>>,
        environment: Vec<(Vec<u8>, Vec<u8>)>,
        stderr: JobStderr,
        output_mode: JobOutputMode,
    ) {
        self.started_jobs.push(StartedJob {
            command: command.to_vec(),
            directory: directory.clone(),
            environment: environment.clone(),
            stderr,
            output_mode,
        });
        self.ran_jobs.push(command.to_vec());
        if self.hold_jobs {
            self.held_requests.push(Request {
                id: request_id,
                kind: RequestKind::RunJob {
                    command: command.to_vec(),
                    directory,
                    environment,
                    stderr,
                    output_mode,
                },
            });
            return;
        }
        if let Some(reason) = self.next_job_failure.take() {
            self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        if let Some(scripted) = self.jobs.get(command).cloned() {
            self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::JobFinished {
                    status: scripted.status,
                    output: &scripted.output,
                },
            });
        } else {
            self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::Failed {
                    reason: b"shell command unavailable",
                },
            });
        }
    }

    fn answer_glob_paths(&mut self, request_id: multiplexer_engine::RequestId, pattern: &[u8]) {
        match glob_virtual_files(&self.files, pattern) {
            Ok(paths) => {
                let refs: Vec<&[u8]> = paths.iter().map(Vec::as_slice).collect();
                self.submit_and_check(Input::Completion {
                    request: request_id,
                    outcome: CompletionOutcome::GlobMatched { paths: &refs },
                });
            }
            Err(reason) => self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::Failed { reason },
            }),
        }
    }

    fn answer_read_file(&mut self, request_id: multiplexer_engine::RequestId, path: &[u8]) {
        match read_virtual_file(&self.files, path) {
            Ok(contents) => self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::FileRead {
                    contents: &contents,
                },
            }),
            Err(reason) => self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::Failed { reason },
            }),
        }
    }

    fn answer_write_file(
        &mut self,
        request_id: multiplexer_engine::RequestId,
        path: Vec<u8>,
        data: Vec<u8>,
        mode: FileWriteMode,
    ) {
        if let Some(reason) = self.next_file_write_failure.take() {
            self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        match mode {
            FileWriteMode::Truncate => {
                self.files.insert(path, data);
            }
            FileWriteMode::Append => {
                self.files.entry(path).or_default().extend_from_slice(&data);
            }
        }
        self.submit_and_check(Input::Completion {
            request: request_id,
            outcome: CompletionOutcome::FileWritten,
        });
    }

    fn answer_copy_action(
        &mut self,
        request_id: multiplexer_engine::RequestId,
        pane: PaneId,
        source_pane: PaneId,
        action: CopyAction,
        settings: CopySettings,
        repeat_count: u32,
    ) {
        self.copy_actions.push(CopyActionRequest {
            pane,
            source_pane,
            action,
            settings,
            repeat_count,
        });
        let result = self.copy_results.pop_front().unwrap_or_default();
        self.submit_and_check(Input::Completion {
            request: request_id,
            outcome: CompletionOutcome::CopyModeDone {
                exited: result.exited,
                copied: result.copied.as_deref(),
                pipe_command: result.pipe_command.as_deref(),
            },
        });
    }

    fn answer_capture_pane(
        &mut self,
        request_id: RequestId,
        pane: PaneId,
        source: PaneCaptureSource,
    ) {
        self.capture_requests
            .push(CapturePaneRequest { pane, source });
        if let Some(reason) = self.next_capture_failure.take() {
            self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        let result = self
            .next_capture_results
            .pop_front()
            .or_else(|| self.pane_captures.get(&pane).cloned())
            .unwrap_or_else(|| OwnedPaneCaptureResult::Bytes(Vec::new()));
        let borrowed = match &result {
            OwnedPaneCaptureResult::Bytes(bytes) => PaneCaptureResult::Bytes(bytes),
            OwnedPaneCaptureResult::NoAlternateScreen => PaneCaptureResult::NoAlternateScreen,
        };
        self.submit_and_check(Input::Completion {
            request: request_id,
            outcome: CompletionOutcome::PaneCaptured { result: borrowed },
        });
    }

    fn answer_open_pane_pipe(
        &mut self,
        request_id: RequestId,
        pane: PaneId,
        command: Vec<u8>,
        direction: PipeDirection,
    ) {
        if let Some(reason) = self.next_pipe_failure.take() {
            self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        let pid = self.next_pid;
        self.next_pid = self
            .next_pid
            .checked_add(1)
            .expect("simulated pid counter overflowed");
        self.opened_pane_pipes.push(OpenedPanePipe {
            pane,
            command,
            direction,
            pid,
        });
        self.submit_and_check(Input::Completion {
            request: request_id,
            outcome: CompletionOutcome::PipeOpened { pid },
        });
    }

    fn answer_feed_pane_input(&mut self, request: Request, pane: PaneId, client: Option<ClientId>) {
        self.fed_pane_inputs.push(FedPaneInput { pane, client });
        if self.hold_feed_input {
            self.held_requests.push(request);
            return;
        }
        if let Some(reason) = self.next_feed_input_failure.take() {
            self.submit_and_check(Input::Completion {
                request: request.id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        self.submit_and_check(Input::Completion {
            request: request.id,
            outcome: CompletionOutcome::PaneInputFinished,
        });
    }

    fn answer_query_pane_facts(&mut self, request_id: RequestId, queries: Vec<PaneFactQuery>) {
        self.fact_queries.push(queries.clone());
        if let Some(reason) = self.next_fact_failure.take() {
            self.submit_and_check(Input::Completion {
                request: request_id,
                outcome: CompletionOutcome::Failed { reason: &reason },
            });
            return;
        }
        let owned_answers: Vec<OwnedPaneFactAnswer> =
            if let Some(scripted) = self.next_fact_answers.pop_front() {
                scripted
            } else {
                queries
                    .into_iter()
                    .map(|query| {
                        let value = self
                            .pane_facts
                            .iter()
                            .find(|(q, _)| q == &query)
                            .map_or(OwnedPaneFactValue::Missing, |(_, val)| val.clone());
                        OwnedPaneFactAnswer { query, value }
                    })
                    .collect()
            };
        let borrowed: Vec<PaneFactAnswer<'_>> = owned_answers
            .iter()
            .map(|answer| PaneFactAnswer {
                query: answer.query.as_ref(),
                value: match &answer.value {
                    OwnedPaneFactValue::Missing => PaneFactAnswerValue::Missing,
                    OwnedPaneFactValue::Bytes(bytes) => PaneFactAnswerValue::Bytes(bytes),
                    OwnedPaneFactValue::Search { matched_row } => PaneFactAnswerValue::Search {
                        matched_row: *matched_row,
                    },
                },
            })
            .collect();
        self.submit_and_check(Input::Completion {
            request: request_id,
            outcome: CompletionOutcome::PaneFacts { answers: &borrowed },
        });
    }

    fn record_effect(&mut self, request: Request, step: &mut StepOutcome) {
        match request.kind {
            RequestKind::ResizePane { .. }
            | RequestKind::WritePane { .. }
            | RequestKind::ResetPane { .. }
            | RequestKind::PaneViewLine { .. }
            | RequestKind::ClosePane { .. }
            | RequestKind::ClosePanePipe { .. } => self.record_pane_effect(request.kind, step),
            RequestKind::CancelJob { request } => {
                self.cancelled_jobs.push(request);
            }
            RequestKind::CancelPaneInput { request } => {
                self.cancelled_pane_inputs.push(request);
            }
            RequestKind::ClientBytes { .. }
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
            | RequestKind::EndClient { .. } => self.record_client_effect(request.kind, step),
            RequestKind::SetClipboard {
                client,
                selection,
                data,
            } => {
                let write = ClipboardWrite {
                    client,
                    selection,
                    data,
                };
                self.clipboard.push(write.clone());
                step.clipboard.push(write);
            }
            RequestKind::ResizePopup { .. }
            | RequestKind::WritePopup { .. }
            | RequestKind::ClosePopup { .. }
            | RequestKind::RemoveFile { .. } => self.record_popup_or_file_effect(request.kind),
            RequestKind::StopServer => {
                self.server_stopped = true;
                step.server_stopped = true;
            }
            RequestKind::StartPane { .. }
            | RequestKind::RunJob { .. }
            | RequestKind::ReadFile { .. }
            | RequestKind::GlobPaths { .. }
            | RequestKind::WriteFile { .. }
            | RequestKind::CopyModeAction { .. }
            | RequestKind::CapturePane { .. }
            | RequestKind::ClearPaneHistory { .. }
            | RequestKind::OpenPanePipe { .. }
            | RequestKind::TrimPaneHistory { .. }
            | RequestKind::FeedPaneInput { .. }
            | RequestKind::QueryPaneFacts { .. }
            | RequestKind::OpenPopup { .. }
            | RequestKind::CreateTempFile { .. }
            | RequestKind::LookupAccount { .. }
            | RequestKind::LookupAccountNames { .. }
            | RequestKind::QueryTerminals { .. }
            | RequestKind::QueryJobs
            | RequestKind::CheckExecutable { .. } => {
                unreachable!("waiting request reached record_effect");
            }
        }
    }

    fn record_popup_or_file_effect(&mut self, kind: RequestKind) {
        match kind {
            RequestKind::ResizePopup {
                client,
                width,
                height,
            } => {
                self.resized_popups.push(ResizedPopup {
                    client,
                    width,
                    height,
                });
            }
            RequestKind::WritePopup { client, data } => {
                self.popup_writes.push(PopupWrite { client, data });
            }
            RequestKind::ClosePopup { client } => {
                self.closed_popups.push(client);
            }
            RequestKind::RemoveFile { path } => {
                let _ = self.files.remove(&path);
                self.removed_files.push(path);
            }
            _ => unreachable!("non-popup/file effect reached record_popup_or_file_effect"),
        }
    }

    fn record_pane_effect(&mut self, kind: RequestKind, step: &mut StepOutcome) {
        match kind {
            RequestKind::ResizePane {
                pane,
                width,
                height,
            } => self.resized_panes.push(ResizedPane {
                pane,
                width,
                height,
            }),
            RequestKind::WritePane { pane, data } => {
                let write = PaneWrite { pane, data };
                self.pane_writes.push(write.clone());
                step.pane_writes.push(write);
            }
            RequestKind::ResetPane { pane } => self.reset_panes.push(pane),
            RequestKind::PaneViewLine { pane, line } => {
                self.pane_view_lines.push(PaneViewLine { pane, line });
            }
            RequestKind::ClosePane { pane } => self.closed_panes.push(pane),
            RequestKind::ClosePanePipe { pane } => self.closed_pane_pipes.push(pane),
            _ => unreachable!("non-pane effect reached record_pane_effect"),
        }
    }

    fn record_client_effect(&mut self, kind: RequestKind, step: &mut StepOutcome) {
        if let RequestKind::ClientBytes { client, kind, data } = kind {
            let msg = ClientMessage { client, kind, data };
            self.client_bytes
                .entry(client)
                .or_default()
                .push(msg.clone());
            step.client_bytes.push(msg);
            return;
        }
        let action = map_client_action(kind);
        self.push_client_action(action, step);
    }

    fn push_client_action(&mut self, action: ClientAction, step: &mut StepOutcome) {
        self.client_actions.push(action.clone());
        step.client_actions.push(action);
    }

    fn check_control_guards(&self) {
        for (&client, messages) in &self.client_bytes {
            let mut open: Vec<&[u8]> = Vec::new();
            for msg in messages {
                if msg.kind != ClientBytesKind::Control {
                    continue;
                }
                if let Some(rest) = msg.data.strip_prefix(b"%begin ") {
                    open.push(rest);
                } else if let Some(rest) = msg
                    .data
                    .strip_prefix(b"%end ")
                    .or_else(|| msg.data.strip_prefix(b"%error "))
                {
                    let Some(expected) = open.pop() else {
                        panic!(
                            "control client {client} closed guard without matching %begin: {}",
                            String::from_utf8_lossy(&msg.data)
                        );
                    };
                    assert_eq!(
                        rest,
                        expected,
                        "control client {client} guard mismatch: opened {}, closed {}",
                        String::from_utf8_lossy(expected),
                        String::from_utf8_lossy(rest)
                    );
                }
            }
            assert!(
                open.is_empty(),
                "control client {client} left {} unclosed %begin guard(s)",
                open.len()
            );
        }
    }

    fn submit_and_check(&mut self, input: Input<'_>) {
        self.engine.submit(self.now_ms, input, &mut self.output);
        self.now_ms = self.now_ms.saturating_add(1);
        if let Err(error) = self.engine.check_invariants() {
            panic!("state invariant failed: {error:?}");
        }
    }
}

fn borrow_pane_fact_answers(answers: &[OwnedPaneFactAnswer]) -> Vec<PaneFactAnswer<'_>> {
    answers
        .iter()
        .map(|answer| PaneFactAnswer {
            query: answer.query.as_ref(),
            value: match &answer.value {
                OwnedPaneFactValue::Missing => PaneFactAnswerValue::Missing,
                OwnedPaneFactValue::Bytes(bytes) => PaneFactAnswerValue::Bytes(bytes),
                OwnedPaneFactValue::Search { matched_row } => PaneFactAnswerValue::Search {
                    matched_row: *matched_row,
                },
            },
        })
        .collect()
}

/// Read `path` from an in-memory file map, normalizing `.`, `..` and slashes.
///
/// The special key `b"-"` represents standard input and is matched verbatim
/// rather than as a path. Any prefix of a stored path (as well as an empty
/// normalized path such as `/` or `.`) is treated as a virtual directory.
///
/// ```
/// use std::collections::BTreeMap;
///
/// use multiplexer_sim::read_virtual_file;
///
/// let mut files = BTreeMap::new();
/// files.insert(b"/etc/tmux.conf".to_vec(), b"set -g mouse on\n".to_vec());
///
/// assert_eq!(
///     read_virtual_file(&files, b"/etc/./a/../tmux.conf"),
///     Ok(b"set -g mouse on\n".to_vec())
/// );
/// assert_eq!(
///     read_virtual_file(&files, b"/etc"),
///     Err(b"Is a directory".as_slice())
/// );
/// assert_eq!(
///     read_virtual_file(&files, b"/etc/missing"),
///     Err(b"No such file or directory".as_slice())
/// );
/// assert_eq!(
///     read_virtual_file(&files, b"-"),
///     Err(b"Bad file descriptor".as_slice())
/// );
/// ```
///
/// # Errors
///
/// Returns `b"Bad file descriptor"` when `path` is `b"-"` and absent,
/// `b"Is a directory"` when `path` names a virtual directory, or
/// `b"No such file or directory"` when no entry matches.
pub fn read_virtual_file(
    files: &BTreeMap<Vec<u8>, Vec<u8>>,
    path: &[u8],
) -> Result<Vec<u8>, &'static [u8]> {
    if path == b"-" {
        return files
            .get(path)
            .cloned()
            .ok_or(b"Bad file descriptor".as_slice());
    }
    let target = path_key(path);
    for (stored_path, contents) in files {
        if stored_path != b"-" && path_key(stored_path) == target {
            return Ok(contents.clone());
        }
    }
    if is_virtual_directory(files, &target) {
        Err(b"Is a directory")
    } else {
        Err(b"No such file or directory")
    }
}

fn path_key(path: &[u8]) -> Vec<&[u8]> {
    let mut parts = Vec::new();
    for segment in path.split(|&byte| byte == b'/') {
        if segment.is_empty() || segment == b"." {
            continue;
        }
        if segment == b".." {
            parts.pop();
        } else {
            parts.push(segment);
        }
    }
    parts
}

fn is_virtual_directory(files: &BTreeMap<Vec<u8>, Vec<u8>>, key: &[&[u8]]) -> bool {
    if key.is_empty() {
        return true;
    }
    for stored_path in files.keys() {
        if stored_path == b"-" {
            continue;
        }
        let stored_key = path_key(stored_path);
        if stored_key.len() > key.len() && stored_key[..key.len()] == *key {
            return true;
        }
    }
    false
}

struct GlobFrame {
    part_index: usize,
    actual: Vec<Vec<u8>>,
    printed: Vec<u8>,
}

/// Match `pattern` against paths in an in-memory file map, sorted by bytes.
///
/// Virtual directories are inferred from prefixes of entries in `files` (other
/// than the `b"-"` standard-input key). A name starting with `.` matches only
/// when that pattern component starts with `.` or `\.`, in which case `.` and
/// `..` are also visited. A trailing `/` limits a wildcard final component to
/// directories and appends `/` to matched directories.
///
/// ```
/// use std::collections::BTreeMap;
///
/// use multiplexer_sim::glob_virtual_files;
///
/// let mut files = BTreeMap::new();
/// files.insert(b"/work/b.conf".to_vec(), Vec::new());
/// files.insert(b"/work/a.conf".to_vec(), Vec::new());
/// files.insert(b"/work/.hidden.conf".to_vec(), Vec::new());
///
/// assert_eq!(
///     glob_virtual_files(&files, b"/work/*.conf"),
///     Ok(vec![b"/work/a.conf".to_vec(), b"/work/b.conf".to_vec()])
/// );
/// assert_eq!(
///     glob_virtual_files(&files, b"/work/.*.conf"),
///     Ok(vec![b"/work/.hidden.conf".to_vec()])
/// );
/// ```
///
/// # Errors
///
/// Returns a static error slice when:
///
/// - `pattern` has more than `256` components (`b"glob pattern too deep"`),
/// - traversal exceeds `65_536` steps (`b"glob work limit exceeded"`),
/// - more than `4096` paths match (`b"too many glob matches"`),
/// - a POSIX `[:...:]` character class meets a non-ASCII byte
///   (`b"source-file glob character class locale unavailable"`), or
/// - per-component glob matching exhausts its step budget
///   (`b"glob match step limit exceeded"`).
pub fn glob_virtual_files(
    files: &BTreeMap<Vec<u8>, Vec<u8>>,
    pattern: &[u8],
) -> Result<Vec<Vec<u8>>, &'static [u8]> {
    if pattern.is_empty() {
        return Ok(Vec::new());
    }
    let parts = split_glob_parts(pattern);
    if parts.len() > GLOB_DEPTH_MAX {
        return Err(b"glob pattern too deep");
    }
    if parts.is_empty() {
        return Ok(vec![b"/".to_vec()]);
    }
    let trailing_slash = pattern.last() == Some(&b'/');
    let directory_only =
        trailing_slash && parts.last().is_some_and(|(_, part)| has_path_magic(part));
    let mut results = Vec::new();
    let mut stack = vec![GlobFrame {
        part_index: 0,
        actual: Vec::new(),
        printed: Vec::new(),
    }];
    let mut steps = 0usize;
    while let Some(frame) = stack.pop() {
        steps = steps.saturating_add(1);
        if steps > GLOB_WORK_MAX {
            return Err(b"glob work limit exceeded");
        }
        if frame.part_index == parts.len() {
            let is_dir = is_virtual_directory_owned(files, &frame.actual);
            if !directory_only || is_dir {
                if results.len() >= GLOB_RESULTS_MAX {
                    return Err(b"too many glob matches");
                }
                let mut path = frame.printed;
                if trailing_slash && is_dir {
                    path.push(b'/');
                }
                results.push(path);
            }
            continue;
        }
        if !is_virtual_directory_owned(files, &frame.actual) {
            continue;
        }
        let (separators, part_pattern) = &parts[frame.part_index];
        let children = virtual_children(files, &frame.actual, starts_dot(part_pattern));
        for child in children {
            if !match_glob_part(part_pattern, &child)? {
                continue;
            }
            let next_actual = push_owned_segment(&frame.actual, &child);
            let mut next_printed =
                Vec::with_capacity(frame.printed.len() + separators.len() + child.len());
            next_printed.extend_from_slice(&frame.printed);
            next_printed.extend_from_slice(separators);
            next_printed.extend_from_slice(&child);
            stack.push(GlobFrame {
                part_index: frame.part_index + 1,
                actual: next_actual,
                printed: next_printed,
            });
        }
    }
    results.sort();
    Ok(results)
}

fn split_glob_parts(pattern: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let raw: Vec<&[u8]> = pattern.split(|&byte| byte == b'/').collect();
    let mut out = Vec::new();
    let mut separators = Vec::new();
    for (index, &segment) in raw.iter().enumerate() {
        if segment.is_empty() {
            separators.push(b'/');
            continue;
        }
        let has_rest = index + 1 < raw.len();
        let trailing_slashes = segment.iter().rev().take_while(|&&b| b == b'\\').count();
        let part = if has_rest && trailing_slashes % 2 == 1 {
            segment[..segment.len() - 1].to_vec()
        } else {
            segment.to_vec()
        };
        out.push((std::mem::replace(&mut separators, vec![b'/']), part));
    }
    out
}

fn starts_dot(pattern: &[u8]) -> bool {
    matches!(pattern, [b'.', ..] | [b'\\', b'.', ..])
}

fn has_character_class(pattern: &[u8]) -> bool {
    let mut index = 0usize;
    while index < pattern.len() {
        if pattern[index] == b'\\' && index + 1 < pattern.len() {
            index += 2;
            continue;
        }
        if pattern[index] == b'[' && pattern.get(index + 1) == Some(&b':') {
            return true;
        }
        index += 1;
    }
    false
}

fn has_path_magic(pattern: &[u8]) -> bool {
    let mut index = 0usize;
    while index < pattern.len() {
        if pattern[index] == b'\\' && index + 1 < pattern.len() {
            index += 2;
            continue;
        }
        if matches!(pattern[index], b'*' | b'?') {
            return true;
        }
        if pattern[index] == b'[' && pattern[index + 1..].contains(&b']') {
            return true;
        }
        index += 1;
    }
    false
}

fn match_glob_part(pattern: &[u8], name: &[u8]) -> Result<bool, &'static [u8]> {
    if name.first() == Some(&b'.') && !starts_dot(pattern) {
        return Ok(false);
    }
    if has_character_class(pattern) && name.iter().any(|&byte| byte >= 0x80) {
        return Err(b"source-file glob character class locale unavailable");
    }
    multiplexer_engine::path_glob::matches(pattern, name)
        .map_err(|_| b"glob match step limit exceeded".as_slice())
}

fn is_virtual_directory_owned(files: &BTreeMap<Vec<u8>, Vec<u8>>, key: &[Vec<u8>]) -> bool {
    let refs: Vec<&[u8]> = key.iter().map(Vec::as_slice).collect();
    is_virtual_directory(files, &refs)
}

fn virtual_children(
    files: &BTreeMap<Vec<u8>, Vec<u8>>,
    dir: &[Vec<u8>],
    include_dots: bool,
) -> Vec<Vec<u8>> {
    let mut children = std::collections::BTreeSet::new();
    for stored_path in files.keys() {
        if stored_path == b"-" {
            continue;
        }
        let stored_key = path_key(stored_path);
        if stored_key.len() > dir.len()
            && stored_key[..dir.len()]
                .iter()
                .zip(dir.iter())
                .all(|(a, b)| *a == b.as_slice())
        {
            children.insert(stored_key[dir.len()].to_vec());
        }
    }
    let mut out = Vec::with_capacity(children.len() + if include_dots { 2 } else { 0 });
    if include_dots {
        out.push(b".".to_vec());
        out.push(b"..".to_vec());
    }
    out.extend(children);
    out
}

fn push_owned_segment(base: &[Vec<u8>], name: &[u8]) -> Vec<Vec<u8>> {
    let mut next = base.to_vec();
    if name == b"." {
        return next;
    }
    if name == b".." {
        next.pop();
        return next;
    }
    next.push(name.to_vec());
    next
}

fn default_executables(startup: &EngineStartup) -> BTreeMap<Vec<u8>, ExecutableCheck> {
    let mut executables = BTreeMap::new();
    executables.insert(b"/bin/sh".to_vec(), ExecutableCheck::Executable);
    if startup.shell.starts_with(b"/") {
        executables.insert(startup.shell.clone(), ExecutableCheck::Executable);
    }
    executables
}

fn map_client_action(kind: RequestKind) -> ClientAction {
    match kind {
        RequestKind::DetachClient { .. }
        | RequestKind::SuspendClient { .. }
        | RequestKind::LockClient { .. }
        | RequestKind::ExecClient { .. }
        | RequestKind::EndClient { .. } => map_client_lifecycle_action(kind),
        RequestKind::RedrawClient { client, scope } => ClientAction::Redraw { client, scope },
        RequestKind::QueryClipboard { client } => ClientAction::QueryClipboard { client },
        RequestKind::QueryTerminalColours { client } => {
            ClientAction::QueryTerminalColours { client }
        }
        RequestKind::ReportPaneColours {
            client,
            pane,
            report,
        } => ClientAction::ReportPaneColours {
            client,
            pane,
            report,
        },
        RequestKind::ClientMessage {
            client,
            message,
            delay_ms,
            ignore_keys,
            ignore_styles,
        } => ClientAction::StatusMessage {
            client,
            message,
            delay_ms,
            ignore_keys,
            ignore_styles,
        },
        RequestKind::PromptOpened {
            client,
            pane,
            freeze,
        } => ClientAction::PromptOpened {
            client,
            pane,
            freeze,
        },
        _ => unreachable!("non-client request reached map_client_action"),
    }
}

fn map_client_lifecycle_action(kind: RequestKind) -> ClientAction {
    match kind {
        RequestKind::DetachClient {
            client,
            reason,
            session,
        } => ClientAction::Detached {
            client,
            reason,
            session,
        },
        RequestKind::SuspendClient { client } => ClientAction::Suspended { client },
        RequestKind::LockClient { client, command } => ClientAction::Locked { client, command },
        RequestKind::ExecClient {
            client,
            command,
            shell,
        } => ClientAction::Exec {
            client,
            command,
            shell,
        },
        RequestKind::EndClient {
            client,
            reason,
            message,
        } => ClientAction::Ended {
            client,
            reason,
            message,
        },
        _ => unreachable!("non-lifecycle request reached map_client_lifecycle_action"),
    }
}
