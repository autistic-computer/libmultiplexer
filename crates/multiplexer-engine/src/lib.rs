//! A no-I/O state machine implementing the multiplexer core and command
//! surface of tmux.
//!
//! This crate owns multiplexer state and policy: sessions, session groups,
//! windows, linked windows, panes, clients, layout trees, options,
//! environments, paste buffers, key tables, hooks, alerts, server access
//! control, all 92 tmux commands, `#{...}` format expansion, interactive modes
//! (choosers, prompts, menus, popups, switch mode, `display-panes`, and the
//! copy-mode backbone), control-mode framing, and draw data.
//!
//! It does no I/O. It never touches PTYs, terminal grids, drawing, sockets,
//! child processes, files, or the clock. You (the host) own all of those: you
//! pass commands, events, terminal facts, and the current time into
//! [`Engine::submit`], and carry out the [`Request`] and [`Reply`] values that
//! come back in [`Output`].
//!
//! # The host loop
//!
//! Every call into [`Engine`] is synchronous and driven by your event loop:
//!
//! 1. Create an [`Engine`] with explicit [`Limits`] via [`Engine::try_new`] or
//!    [`Engine::try_new_with_startup`], then supply host identity with
//!    [`Engine::set_host_info`]. Set [`EngineStartup::time_zone`] (or `TZ` in
//!    [`EngineStartup::global_environment`]) if you use tmux's default
//!    `status-format`.
//! 2. Call [`Engine::submit`] with the current millisecond timestamp, an
//!    [`Input`], and a reusable [`Output`].
//! 3. Drain [`Output::replies`] to return command results and new client ids,
//!    and execute [`Output::requests`] in order. Requests where
//!    [`RequestKind::needs_completion`] is `true` wait for a matching
//!    [`Input::Completion`]; the rest are fire-and-forget. Call
//!    [`Output::clear`] before the next step.
//! 4. After any step, at most once per frame, build draw data with
//!    [`Engine::build_client_view_with_output`] and paint it. A command that
//!    changes the view sends no request; [`RequestKind::RedrawClient`] covers
//!    what the engine changes by itself, such as a timer.
//! 5. Arm one timer for [`Engine::deadline`] (also mirrored in
//!    [`Output::deadline`]), and submit [`Input::Deadline`] when it arrives.
//!
//! [`Limits`]: multiplexer_state::Limits
//!
//! ```
//! use multiplexer_engine::{
//!     Caller, CompletionOutcome, Engine, EngineStartup, Input, Output,
//!     ReplyKind, RequestKind,
//! };
//! use multiplexer_state::Limits;
//!
//! let limits = Limits {
//!     sessions: 8,
//!     windows: 16,
//!     links: 16,
//!     panes: 32,
//!     panes_per_window: 16,
//!     queue_depth: 64,
//! };
//! let startup = EngineStartup {
//!     time_zone: Some(b"UTC".to_vec()),
//!     ..EngineStartup::default()
//! };
//! let mut engine = Engine::try_new_with_startup(limits, &startup)?;
//! let mut output = Output::new();
//! let mut now_ms = 1_700_000_000_000;
//!
//! engine.submit(
//!     now_ms,
//!     Input::Command {
//!         client: None,
//!         caller: Caller::empty(),
//!         arguments: &[b"new-session", b"-d", b"-s", b"work", b"-n", b"sh"],
//!     },
//!     &mut output,
//! );
//! let start_id = output
//!     .requests()
//!     .iter()
//!     .find(|req| matches!(req.kind, RequestKind::StartPane { .. }))
//!     .expect("StartPane request")
//!     .id;
//!
//! output.clear();
//! now_ms += 1;
//! engine.submit(
//!     now_ms,
//!     Input::Completion {
//!         request: start_id,
//!         outcome: CompletionOutcome::Started { pid: 1000 },
//!     },
//!     &mut output,
//! );
//! assert_eq!(
//!     output.replies()[0].kind,
//!     ReplyKind::Ok { lines: Vec::new() },
//! );
//!
//! output.clear();
//! now_ms += 1;
//! engine.submit(
//!     now_ms,
//!     Input::Command {
//!         client: None,
//!         caller: Caller::empty(),
//!         arguments: &[
//!             b"list-sessions",
//!             b"-F",
//!             b"#{session_name}:#{window_name}",
//!         ],
//!     },
//!     &mut output,
//! );
//! assert_eq!(
//!     output.replies()[0].kind,
//!     ReplyKind::Ok {
//!         lines: vec![b"work:sh".to_vec()],
//!     },
//! );
//! assert_eq!(engine.deadline(), Some(1_700_003_600_000));
//! # Ok::<(), multiplexer_state::LimitsError>(())
//! ```
//!
//! # Clients, views and deadlines
//!
//! Connect each client with [`Input::ClientConnected`] and a required
//! [`ClientPeer`]. Push slowly changing terminal state with [`Input::PaneFact`]
//! so formats and commands read it without pausing; the five cell-dependent
//! queries stay on demand via [`RequestKind::QueryPaneFacts`] (during commands)
//! or [`ExpandError::NeedFacts`] (during view builds and format reads).
//!
//! For copy mode, the engine owns the mode stack, key tables, and settings,
//! and emits typed [`RequestKind::CopyModeAction`] requests for grid work.
//! Control-mode pane output never passes through [`Engine`]: encode raw PTY
//! bytes directly in your PTY output path with `multiplexer-control`.
//!
//! ```
//! use multiplexer_engine::{
//!     ClientKind, ClientPeer, ClientViewBuffer, Engine, Input, Output,
//!     PaneFact, RedrawScope, ReplyKind, RequestKind, TerminalFeatures,
//! };
//! # use multiplexer_engine::{Caller, CompletionOutcome, EngineStartup};
//! # use multiplexer_state::{Limits, PaneId};
//! # let limits = Limits {
//! #     sessions: 8,
//! #     windows: 16,
//! #     links: 16,
//! #     panes: 32,
//! #     panes_per_window: 16,
//! #     queue_depth: 64,
//! # };
//! # let startup = EngineStartup {
//! #     time_zone: Some(b"UTC".to_vec()),
//! #     ..EngineStartup::default()
//! # };
//! # let mut engine = Engine::try_new_with_startup(limits, &startup)?;
//! # let mut output = Output::new();
//! # let mut now_ms = 1_700_000_000_000;
//! # engine.submit(
//! #     now_ms,
//! #     Input::Command {
//! #         client: None,
//! #         caller: Caller::empty(),
//! #         arguments: &[b"new-session", b"-d", b"-s", b"work", b"sh"],
//! #     },
//! #     &mut output,
//! # );
//! # let start_id = output
//! #     .requests()
//! #     .iter()
//! #     .find(|req| matches!(req.kind, RequestKind::StartPane { .. }))
//! #     .expect("StartPane request")
//! #     .id;
//! # output.clear();
//! # now_ms += 1;
//! # engine.submit(
//! #     now_ms,
//! #     Input::Completion {
//! #         request: start_id,
//! #         outcome: CompletionOutcome::Started { pid: 1000 },
//! #     },
//! #     &mut output,
//! # );
//!
//! let session = engine.state().session_by_name(b"work");
//! output.clear();
//! now_ms += 1;
//! engine.submit(
//!     now_ms,
//!     Input::ClientConnected {
//!         name: b"/dev/pts/0",
//!         tty: b"/dev/pts/0",
//!         kind: ClientKind::Terminal,
//!         session,
//!         width: 80,
//!         height: 24,
//!         features: TerminalFeatures::UTF8,
//!         peer: ClientPeer::ServerOwner,
//!     },
//!     &mut output,
//! );
//! let ReplyKind::ClientConnected { client } = output.replies()[0].kind else {
//!     panic!("expected ClientConnected reply");
//! };
//!
//! output.clear();
//! now_ms += 1;
//! engine.submit(
//!     now_ms,
//!     Input::PaneFact {
//!         pane: PaneId::new(0),
//!         fact: PaneFact::Title(b"editor"),
//!     },
//!     &mut output,
//! );
//!
//! output.clear();
//! let mut view = ClientViewBuffer::new();
//! engine.build_client_view_with_output(
//!     client,
//!     now_ms,
//!     &mut view,
//!     &mut output,
//! )?;
//! assert_eq!(view.client(), client);
//! assert_eq!(view.panes().len(), 1);
//! assert_eq!(view.status_lines().len(), 1);
//!
//! let at_ms = engine.deadline().expect("status timer armed");
//! assert_eq!(at_ms, 1_700_000_015_002);
//! output.clear();
//! engine.submit(at_ms, Input::Deadline, &mut output);
//! assert_eq!(
//!     output.requests()[0].kind,
//!     RequestKind::RedrawClient {
//!         client,
//!         scope: RedrawScope::Status,
//!     },
//! );
//! # fn assert_send_sync<T: Send + Sync>() {}
//! # assert_send_sync::<Input<'_>>();
//! # assert_send_sync::<Output>();
//! # assert_send_sync::<multiplexer_engine::Request>();
//! # assert_send_sync::<multiplexer_engine::Reply>();
//! # assert_send_sync::<CompletionOutcome<'_>>();
//! # assert_send_sync::<multiplexer_engine::ControlPaneOutput>();
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Text is bytes
//!
//! tmux names, paths, commands, option values, environment entries, and
//! replies are raw byte slices (`&[u8]` or `Vec<u8>`) with no assumption of
//! UTF-8.
//!
//! # Limits, allocation and threads
//!
//! Every collection has an explicit cap: core capacities are chosen up front
//! in [`Limits`], and every other bound is exported as a named `*_MAX`
//! constant (including [`OUTPUT_REQUESTS_MAX`], [`COMMAND_BYTES_MAX`], and
//! [`CAPTURE_BYTES_MAX`]). Commands checked before mutating state refuse with
//! an error when a cap would be crossed; fire-and-forget emissions that
//! overflow [`Output`] are dropped, counted in [`Output::dropped_requests`],
//! and recorded as a [`Difference`].
//!
//! [`Limits`]: multiplexer_state::Limits
//!
//! The engine keeps no global state and never reads the system clock,
//! environment, or filesystem: the same inputs and timestamps always produce
//! the same outputs in the same order.
//!
//! Commands, view builds, and mode views allocate, while steady-state hot
//! paths reuse buffers and allocate nothing once warm: [`Input::PaneActivity`]
//! and [`Input::PaneBell`] with monitors off or already flagged, key and mouse
//! delivery to a pane on an idle queue, cached format expansion into a reused
//! `Vec`, and warm redraws into a reused [`ClientViewBuffer`].
//!
//! [`Engine`] is `Send` and not `Sync`: calls on one engine must not overlap,
//! while separate engines are independent. [`Input`], [`Output`], [`Request`],
//! [`Reply`], and [`CompletionOutcome`] are `Send` and `Sync`.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

mod alerts;
mod clients;
mod commands;
mod context;
mod deadline;
mod engine;
mod expand;
mod format_jobs;
mod format_lookup;
mod hooks;
mod io;
mod mode_views;
mod modes;
mod names;
mod small_sort;
mod stores;
mod table;
mod upstream;
mod variables;
mod view;

pub use alerts::{
    ALERT_PRESENTATIONS_MAX, AlertFlags, AlertPresentation, AlertsState, ClientAlertMessage,
};
pub use clients::{
    CONTROL_SUBSCRIPTIONS_MAX, ClientFlags, ClientPanState, ControlPaneOutput, MESSAGE_LOG_MAX,
    MessageLogEntry,
};
pub use commands::queue_commands::{
    DIFF_JOB_OUTPUT_TRUNCATED, JOB_OUTPUT_BYTES_MAX, JOB_OUTPUT_LINES_MAX,
};
pub use context::{
    ASYNC_ERRORS_MAX, CONTEXT_EFFECTS_MAX, CONTEXT_LINES_BYTES_MAX, CONTEXT_LINES_MAX,
    CONTEXT_RAW_BYTES_MAX, CommandContext, CommandResult, CompletionCallback, DelayedJobCallback,
    OutputBatchFull, OwnedCaller, QueueCallback, TargetResolveError,
};
pub use deadline::{
    DEADLINES_MAX, DeadlineEntry, DeadlineError, DeadlineId, DeadlineQueue, DeadlineTag,
    FORMAT_CYCLE_PERIOD_MS, FORMAT_CYCLE_TIMERS_MAX, STATUS_INTERVAL_TIMERS_MAX,
};
pub use engine::{
    BACKGROUND_JOBS_MAX, COMMAND_ARGUMENTS_MAX, COMMAND_BYTES_MAX, Engine, KEY_STEP_BATCHES_MAX,
    KEY_STEP_DIFFERENCES_MAX, PaneFactLimitError,
};
pub use expand::ExpandError;
pub use format_jobs::{
    FORMAT_JOB_COMMAND_BYTES_MAX, FORMAT_JOB_LINE_BYTES_MAX, FORMAT_JOB_TIDY_INTERVAL_MS,
    FORMAT_JOBS_MAX, FORMAT_JOBS_TOTAL_BYTES_MAX,
};
pub use format_lookup::{
    LOOKUP_EXTRA_FORMATS_MAX, LOOKUP_EXTRA_LOCALS_MAX, LOOKUP_SCRATCH_BYTES_MAX,
};
pub use hooks::{
    DIFF_PARKED_WAITS_MAX, DIFF_WAIT_VERBOSE_LINES_MAX, EVENT_WAITERS_MAX, HOOK_DEPTH_MAX,
    HOOK_FIRE_RECORDS_MAX, HOOK_MONITOR_INTERVAL_MS, HOOK_MONITOR_TARGETS_MAX, HOOK_MONITORS_MAX,
    HookFireRecord, HookMonitorSpec, HookScope, HookState, MonitorSubject, PARKED_WAITS_MAX,
    QUIRK_SET_HOOK_R_CYCLE, QueueHookContext, WAIT_CHANNEL_NAME_BYTES_MAX, WAIT_CHANNELS_MAX,
    WAIT_VERBOSE_LINES_MAX, WAITERS_PER_CHANNEL_MAX, WaitRequest, is_valid_event_name,
    parse_monitor_subscription,
};
pub use io::{
    ACCOUNT_NAME_BYTES_MAX, ACTIVE_EDITORS_MAX, ACTIVE_TREE_REBUILDS_MAX, AccountIdQuery,
    AccountKind, AlternateScreen, CAPTURE_BYTES_MAX, CLIPBOARD_SELECTION_BYTES_MAX,
    CURSOR_CHARACTER_BYTES_MAX, Caller, CaptureContent, CaptureEmptyCells, CaptureEscape,
    CaptureLineBound, CaptureLineFlags, CaptureLineNumbers, CaptureLineTime, CaptureScreen,
    CaptureSequences, CaptureTrailingSpaces, CaptureWrappedLines, ClearHyperlinks, ClientBytesKind,
    ClientExitReason, ClientKind, ClientPeer, ClientTheme, CommandId, CompletionOutcome,
    CopyAction, CopySettings, CursorShape, Difference, EDITOR_FILE_BYTES_MAX, ExecutableCheck,
    FORMAT_FACT_ROUNDS_MAX, FORMAT_JOB_OUTPUT_BYTES_MAX, FileWriteMode, HOST_REPORT_BYTES_MAX,
    Input, JobOutputMode, JobStderr, KeyCode, KeyParse, MouseButton, MouseEncoding, MouseEventKind,
    MouseFactScreen, MouseModifiers, OUTPUT_CLIENT_END_REQUESTS_PER_CLIENT,
    OUTPUT_CLIENT_END_RESERVE_MAX, OUTPUT_DIFFERENCES_MAX, OUTPUT_GUARD_END_RESERVE_MAX,
    OUTPUT_GUARD_ENDS_PER_CLIENT, OUTPUT_REPLIES_MAX, OUTPUT_REQUESTS_MAX,
    OUTPUT_REQUESTS_TOTAL_MAX, Output, PANE_FACT_BYTES_MAX, PANE_FACT_CACHE_MAX,
    PANE_FACT_QUERIES_MAX, PANE_FACTS_TOTAL_BYTES_MAX, PANE_SEARCH_PATTERN_BYTES_MAX,
    PANE_TABS_MAX, POPUP_TITLE_BYTES_MAX, PaneCaptureResult, PaneCaptureSource, PaneColours,
    PaneCursor, PaneExitStatus, PaneFact, PaneFactAnswer, PaneFactAnswerValue, PaneFactQuery,
    PaneFactQueryKind, PaneFactQueryKindRef, PaneFactQueryRef, PaneHistory, PaneMouseModes,
    PaneOutput, PaneProgressBar, PaneScrollRegion, PaneSearchCase, PaneSearchMatch, PaneShellMark,
    PaneStartMode, PaneTerminalModes, PipeDirection, PopupFact, ProgressBarState, PromptFreeze,
    REPLY_BYTES_MAX, REPLY_LINES_MAX, RawMouseEvent, RedrawScope, Reply, ReplyKind, Request,
    RequestId, RequestKind, ResolvedAccount, SERVER_ACL_ENTRIES_MAX, TEMP_FILE_PATH_BYTES_MAX,
    TerminalFeatures,
};
pub use mode_views::{
    ClientDetails, ClockModeStyle, PaneClockSettings, PaneCopySettingsView, PaneModeInfo,
    PromptViewBuffer, SessionDetails, StyleScratch, SwitchViewBuffer, SwitchViewRow,
    TreePreviewKind, TreePreviewSlot, TreeViewBuffer, TreeViewRow, TreeWaitingBox,
};
pub use modes::{
    MenuRowSnapshot, MenuSnapshot, PANE_MODES_MAX, PaneModeKind, PromptSnapshot, SwitchSnapshot,
    TreeSnapshot,
};
#[doc(inline)]
pub use multiplexer_format::{
    FORMAT_LOOP_LIMIT, FORMAT_MAX_REPEAT, FORMAT_MAX_WIDTH, FORMAT_STEP_LIMIT,
    OUTPUT_BYTES_MAX as FORMAT_OUTPUT_BYTES_MAX,
};
#[doc(inline)]
pub use multiplexer_options::VALUE_BYTES_MAX as OPTION_VALUE_BYTES_MAX;
#[doc(inline)]
pub use multiplexer_text::colour::{
    Colour, FLAG_256 as COLOUR_FLAG_256, FLAG_RGB as COLOUR_FLAG_RGB,
    FLAG_THEME as COLOUR_FLAG_THEME,
};
#[doc(inline)]
pub use multiplexer_text::glob as path_glob;
#[doc(inline)]
pub use multiplexer_view::{
    ArrowDirection, Attributes, BorderCell, BorderCellType, CELL_BYTES_MAX, CellRun, CellStyle,
    ClickableRange, PaneBorderIndicators, PaneBorderLines, PaneBorderStatus, PaneStatusLine,
    RangeTarget, RunKind, STATUS_INPUT_BYTES_MAX, STATUS_LINKS_BYTES_MAX, STATUS_LINKS_MAX,
    STATUS_RANGES_MAX, STATUS_SPANS_MAX, STATUS_WIDTH_MAX, STYLE_LINK_BYTES_MAX,
    STYLE_RANGE_USER_BYTES_MAX, STYLE_TOKEN_BYTES_MAX, ScrollbarPartKind, SpanKind,
    StatusBarLayout, StatusDrawBuffer, StatusPosition, StatusSpan, StatusSpanView, VIEW_RUNS_MAX,
    WindowViewBuffer,
};
pub use stores::{
    CFG_CAUSES_MAX, ClientMeta, EngineInvariantError, EngineStartup, HostInfo, PaneMeta,
    SOURCE_DEPTH_MAX,
};
pub use table::{
    COMMAND_COUNT, COMMAND_TABLE, CommandFlags, CommandHandler, CommandRegistration, CommandRow,
    SupportCheck, TargetSpec, command_row, is_command_built,
};
pub use upstream::{TMUX_COMMIT, TMUX_VERSION};
pub use variables::{FormatTarget, FormatVariable, KeyFormatContext, VariableFn, VariableView};
pub use view::{
    ClientViewBuffer, ClientViewError, DisplayPaneEntry, DisplayPanesOverlay, DisplayPanesView,
    FillCell, MenuBorderLines, MenuOverlay, MenuOverlayRow, PaneStatusView, PopupOverlay,
    StatusBarOverride, VIEW_MESSAGE_BYTES_MAX, VIEW_PANES_MAX, VIEW_STATUS_LINES_MAX, ViewOverlays,
    ViewPane,
};
