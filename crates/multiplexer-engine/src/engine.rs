mod choosers;
mod client_events;
mod completions;
mod drain;
mod editors;
mod facts;
mod hook_stage;
mod jobs;
mod key_input;
mod pane_events;
mod popups;
mod queue;
mod reads;
mod run;
mod settle;
mod setup;
mod submit;
mod timers;
mod waits;

#[cfg(test)]
mod tests;

use std::{
    collections::VecDeque,
    iter, mem,
    sync::{Arc, Mutex},
};

use multiplexer_control::CommandSource;
use multiplexer_input::{LastMouseState, PendingDoubleClick};
use multiplexer_lang::{ARGUMENTS_MAX, Command, CommandKind};
use multiplexer_layout::FloatingPaneSpec;
use multiplexer_state::{
    ClientId, PaneId, QUEUE_DEPTH_MAX, SavedStateEvents, SessionId, State, WindowId, buffers,
    find::FindState,
};
use multiplexer_text::key::KeyCode;

use crate::{
    clients::ControlGuard,
    context::{
        CommandContext, CommandResult, CompletionCallback, ContextEffects, DelayedJobCallback,
        ExpectedCompletion, InstalledPopup, OwnedCaller, QueueCallback, QueueClient, QueueKey,
        Scratch, SourceDepthOwner,
    },
    deadline::{DeadlineEntry, DeadlineId},
    hooks::{self, QueueHookContext},
    io::{
        CommandId, CompletionOutcome, OUTPUT_GUARD_END_RESERVE_MAX, OUTPUT_GUARD_ENDS_PER_CLIENT,
        OUTPUT_REQUESTS_MAX, PaneFactQuery, RawMouseEvent, RequestId, ResolvedFactValue,
    },
    modes::{
        EditorKind, KeyDelivery, KeyStepResult, MouseEventData, PendingCustomizeShellCheck,
        PromptOwner, TreeModeId,
    },
    stores::Stores,
    view::MouseViewScratch,
};

pub use facts::PaneFactLimitError;

#[cfg(doc)]
use crate::io::{Input, Output};

/// Maximum number of arguments in one [`Input::Command`] (`1_024`).
pub const COMMAND_ARGUMENTS_MAX: usize = ARGUMENTS_MAX;
/// Maximum total bytes in one [`Input::Command`] or [`Input::CommandText`]
/// (`1_048_576`).
pub const COMMAND_BYTES_MAX: usize = 1_048_576;
/// Maximum concurrent background shell jobs tracked by one [`Engine`]
/// (`1_024`).
pub const BACKGROUND_JOBS_MAX: usize = 1_024;
/// Maximum deliberate-difference records from one key or mouse step (`64`).
pub const KEY_STEP_DIFFERENCES_MAX: usize = 64;
/// Maximum command batches staged by one key or mouse step (`1_024`).
pub const KEY_STEP_BATCHES_MAX: usize = 1_024;

const DIFF_HOOK_QUEUE_FULL: &str = "limit.engine.hook-queue-full";
const DIFF_SILENCE_DEADLINES: &str = "limit.engine.silence-deadlines";
const DIFF_KEY_STEP_LIMIT: &str = "limit.engine.key-step";
const QUIRK_CLI_PRINT_BEFORE_SHOW_BUFFER: &str = "server.cli-print-before-show-buffer";
const QUIRK_CLI_SHOW_BUFFER_CONSUMES_STDOUT: &str = "server.cli-show-buffer-consumes-stdout";
const QUIRK_CLI_SAVE_BUFFER_CONSUMES_STDOUT: &str = "server.cli-save-buffer-consumes-stdout";
const QUIRK_GROUP_SYNC_BREAKS_MARK: &str = "server.group-sync-breaks-mark";
const QUIRK_CLIENT_LAST_SESSION_DANGLING: &str = "server.client-last-session-dangling-pointer";

const QUEUE_DRAIN_STEPS_MAX: usize = (QUEUE_DEPTH_MAX as usize) * 2;
const CLIENT_QUEUE_INITIAL_CAPACITY: usize = 8;
const OPEN_GUARDS_PER_CLIENT_MAX: usize = 1;
const OPEN_GUARDS_MAX: usize =
    (multiplexer_state::CLIENTS_MAX as usize) * OPEN_GUARDS_PER_CLIENT_MAX;

const _: () = assert!(COMMAND_ARGUMENTS_MAX == 1_024);
const _: () = assert!(CLIENT_QUEUE_INITIAL_CAPACITY > 0);
const _: () = assert!(
    (multiplexer_state::CLIENTS_MAX as usize)
        * CLIENT_QUEUE_INITIAL_CAPACITY
        * size_of::<QueueItem>()
        <= 131_072
);
const _: () = assert!((multiplexer_state::CLIENTS_MAX as usize) <= OUTPUT_REQUESTS_MAX);
const _: () = assert!(OUTPUT_GUARD_ENDS_PER_CLIENT >= OPEN_GUARDS_PER_CLIENT_MAX);
const _: () = assert!(OUTPUT_GUARD_END_RESERVE_MAX >= OPEN_GUARDS_MAX);
const _: () = assert!(KEY_STEP_DIFFERENCES_MAX > 0);
const _: () = assert!(KEY_STEP_BATCHES_MAX > 0);
const _: () = assert!(size_of::<usize>() >= size_of::<u32>());
const _: () = assert!(size_of::<QueueItem>() <= 64);
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<Engine>();
};

#[derive(Clone, Debug)]
pub(crate) struct SharedCurrent(Arc<Mutex<FindState>>);

impl SharedCurrent {
    pub(crate) fn new(state: FindState) -> Self {
        Self(Arc::new(Mutex::new(state)))
    }

    pub(crate) fn get(&self) -> FindState {
        match self.0.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }

    pub(crate) fn set(&self, state: FindState) {
        match self.0.lock() {
            Ok(mut guard) => *guard = state,
            Err(poisoned) => *poisoned.into_inner() = state,
        }
    }
}

pub(crate) enum QueueBody {
    Command {
        command: Command,
        caller: OwnedCaller,
        current: SharedCurrent,
        event_key: KeyCode,
        mouse_event: Option<MouseEventData>,
        hook_ctx: Box<QueueHookContext>,
        source_file: Option<Vec<u8>>,
        parse_verbose: bool,
        front_insert: bool,
        stage_batch: u32,
    },
    Callback {
        command: Command,
        caller: OwnedCaller,
        current: SharedCurrent,
        source_file: Option<Vec<u8>>,
        parse_verbose: bool,
        source_depth: Option<SourceDepthOwner>,
        callback: QueueCallback,
    },
    ParseError {
        message: Vec<u8>,
    },
    ResumedWait {
        lines: Vec<Vec<u8>>,
        error: Option<Vec<u8>>,
        difference: Option<&'static str>,
        exit_status: Option<u32>,
    },
    DoubleClick {
        pending: PendingDoubleClick,
        delivery: KeyDelivery,
    },
    RebuildTree {
        pane: PaneId,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyEventOrigin {
    Arrived,
    Deferred,
}

#[derive(Clone, Copy)]
enum QueuedInputKind {
    Key {
        key: KeyCode,
        origin: KeyEventOrigin,
    },
    Mouse {
        event: RawMouseEvent,
        last: LastMouseState,
    },
    DoubleClick(PendingDoubleClick),
}

#[derive(Clone, Copy)]
struct QueuedInput {
    queue_client: QueueClient,
    target_client: ClientId,
    kind: QueuedInputKind,
    delivery: KeyDelivery,
}

enum KeyOffer {
    Nothing,
    Offered,
    Exhausted,
}

pub(crate) enum QueueItemBody {
    Boxed(Box<QueueBody>),
    Empty,
    CommandLineDone,
    KeyEvent {
        target_client: ClientId,
        key: KeyCode,
        origin: KeyEventOrigin,
        delivery: KeyDelivery,
    },
    MouseEvent {
        event: RawMouseEvent,
        last: LastMouseState,
        delivery: KeyDelivery,
    },
}

pub(crate) struct QueueItem {
    pub(crate) id: Option<CommandId>,
    pub(crate) group: u32,
    pub(crate) queue_client: QueueClient,
    pub(crate) source: CommandSource,
    pub(crate) body: QueueItemBody,
}

impl QueueItem {
    pub(crate) const fn client(&self) -> Option<ClientId> {
        self.queue_client.connected()
    }

    fn queued_input(&self) -> Option<QueuedInput> {
        let (target_client, kind, delivery) = match &self.body {
            QueueItemBody::KeyEvent {
                target_client,
                key,
                origin,
                delivery,
            } => (
                Some(*target_client),
                QueuedInputKind::Key {
                    key: *key,
                    origin: *origin,
                },
                *delivery,
            ),
            QueueItemBody::MouseEvent {
                event,
                last,
                delivery,
            } => (
                self.queue_client.connected(),
                QueuedInputKind::Mouse {
                    event: *event,
                    last: *last,
                },
                *delivery,
            ),
            QueueItemBody::Boxed(body) => match body.as_ref() {
                QueueBody::DoubleClick { pending, delivery } => (
                    self.queue_client.connected(),
                    QueuedInputKind::DoubleClick(*pending),
                    *delivery,
                ),
                _ => return None,
            },
            QueueItemBody::Empty | QueueItemBody::CommandLineDone => return None,
        };
        Some(QueuedInput {
            queue_client: self.queue_client,
            target_client: target_client?,
            kind,
            delivery,
        })
    }

    fn mark_input_not_consumed(&mut self) {
        match &mut self.body {
            QueueItemBody::KeyEvent { delivery, .. }
            | QueueItemBody::MouseEvent { delivery, .. } => *delivery = KeyDelivery::NotConsumed,
            QueueItemBody::Boxed(body) => {
                if let QueueBody::DoubleClick { delivery, .. } = body.as_mut() {
                    *delivery = KeyDelivery::NotConsumed;
                }
            }
            QueueItemBody::Empty | QueueItemBody::CommandLineDone => {}
        }
    }
}

pub(crate) struct SettledCommand {
    pub(crate) id: Option<CommandId>,
    pub(crate) group: u32,
    pub(crate) client: Option<ClientId>,
    pub(crate) queue_client: QueueClient,
    pub(crate) exec_client: QueueClient,
    pub(crate) target_client: Option<ClientId>,
    pub(crate) command_source: CommandSource,
    pub(crate) guard: Option<ControlGuard>,
    pub(crate) caller: OwnedCaller,
    pub(crate) command: Command,
    pub(crate) current: FindState,
    pub(crate) shared_current: SharedCurrent,
    pub(crate) source: FindState,
    pub(crate) target: FindState,
    pub(crate) event_key: KeyCode,
    pub(crate) mouse_event: Option<MouseEventData>,
    pub(crate) hook_ctx: QueueHookContext,
    pub(crate) source_file: Option<Vec<u8>>,
    pub(crate) parse_verbose: bool,
    pub(crate) after_hook_fired: bool,
    pub(crate) resolved_facts: Vec<(PaneFactQuery, ResolvedFactValue)>,
    pub(crate) resolved_facts_bytes: usize,
    pub(crate) fact_rounds: u32,
    pub(crate) saved_trace: Vec<Vec<u8>>,
    pub(crate) deferred_state_events: SavedStateEvents,
    pub(crate) deferred_effects: Option<ContextEffects>,
    pub(crate) deferred_last_pane_meta_mut: Option<PaneId>,
    pub(crate) deferred_buffer_events: Vec<buffers::Event>,
    pub(crate) installed_popup: Option<InstalledPopup>,
}

impl SettledCommand {
    pub(crate) const fn queue_key(&self) -> QueueKey {
        self.queue_client.queue_key()
    }

    pub(crate) const fn insert_client(&self) -> QueueClient {
        match (self.queue_client, self.exec_client) {
            (QueueClient::None, QueueClient::Connected(client)) => QueueClient::Lent(client),
            (queue_client, _) => queue_client,
        }
    }

    fn wait_holder(&self) -> hooks::WaitHolder {
        let environment = match self.queue_client {
            QueueClient::Cli(_) => self.caller.environment.clone(),
            QueueClient::Connected(_) | QueueClient::Lent(_) | QueueClient::None => Vec::new(),
        };
        hooks::WaitHolder {
            queue_client: self.queue_client,
            environment,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "initializes one settled command frame"
    )]
    const fn new_fresh(
        id: Option<CommandId>,
        group: u32,
        queue_client: QueueClient,
        exec_client: QueueClient,
        resolved: &ResolvedExecution,
        command_source: CommandSource,
        guard: Option<ControlGuard>,
        caller: OwnedCaller,
        command: Command,
        current: FindState,
        shared_current: SharedCurrent,
        event_key: KeyCode,
        mouse_event: Option<MouseEventData>,
        hook_ctx: QueueHookContext,
        source_file: Option<Vec<u8>>,
        parse_verbose: bool,
    ) -> Self {
        Self {
            id,
            group,
            client: queue_client.connected(),
            queue_client,
            exec_client,
            target_client: resolved.target_client,
            command_source,
            guard,
            caller,
            command,
            current,
            shared_current,
            source: resolved.source,
            target: resolved.target,
            event_key,
            mouse_event,
            hook_ctx,
            source_file,
            parse_verbose,
            after_hook_fired: false,
            resolved_facts: Vec::new(),
            resolved_facts_bytes: 0,
            fact_rounds: 0,
            saved_trace: Vec::new(),
            deferred_state_events: SavedStateEvents::empty(),
            deferred_effects: None,
            deferred_last_pane_meta_mut: None,
            deferred_buffer_events: Vec::new(),
            installed_popup: None,
        }
    }
}

struct WaitingFacts {
    frame: SettledCommand,
    request: RequestId,
    sent_queries: Vec<PaneFactQuery>,
    resume: Option<DelayedJobCallback>,
}

struct WaitingItem {
    frame: SettledCommand,
    request: RequestId,
    expected: ExpectedCompletion,
    on_complete: CompletionCallback,
}

struct BackgroundJob {
    frame: SettledCommand,
    request: RequestId,
    expected: ExpectedCompletion,
    on_complete: CompletionCallback,
}

struct DelayedJob {
    frame: SettledCommand,
    deadline_id: DeadlineId,
    on_fire: DelayedJobCallback,
}

struct DeferredCallback {
    frame: SettledCommand,
    client: Option<ClientId>,
    callback: QueueCallback,
}

struct ResolvedExecution {
    target_client: Option<ClientId>,
    source: FindState,
    target: FindState,
}

enum ExecutionResolve {
    Ready(ResolvedExecution),
    Error(Vec<u8>),
    NotBuilt(&'static str),
}

struct WaitingPrompt {
    owner: PromptOwner,
    id: Option<CommandId>,
    client: Option<ClientId>,
    queue_client: QueueClient,
    caller: OwnedCaller,
    event_key: KeyCode,
    shared_current: SharedCurrent,
}

struct WaitingPopup {
    popup_client: ClientId,
    id: Option<CommandId>,
    client: Option<ClientId>,
    exec_client: QueueClient,
}

enum EditorPhase {
    CreatingTempFile {
        request: RequestId,
    },
    CheckingShell {
        request: RequestId,
        path: Vec<u8>,
        candidate: Vec<u8>,
    },
    StartingPane {
        request: RequestId,
        editor_pane: PaneId,
        spec: FloatingPaneSpec,
        path: Vec<u8>,
        command: Vec<u8>,
        shell: Vec<u8>,
    },
    Running {
        editor_pane: PaneId,
        path: Vec<u8>,
    },
    ReadingFile {
        request: RequestId,
        path: Vec<u8>,
    },
    CheckingOptionShell {
        request: RequestId,
        contents: Vec<u8>,
        candidate: Vec<u8>,
    },
}

impl EditorPhase {
    const fn expected_completion(&self) -> Option<ExpectedCompletion> {
        match self {
            Self::CreatingTempFile { .. } => Some(ExpectedCompletion::CreateTempFile),
            Self::CheckingShell { .. } | Self::CheckingOptionShell { .. } => {
                Some(ExpectedCompletion::CheckExecutable)
            }
            Self::StartingPane { editor_pane, .. } => {
                Some(ExpectedCompletion::StartPane(*editor_pane))
            }
            Self::ReadingFile { .. } => Some(ExpectedCompletion::ReadFile),
            Self::Running { .. } => None,
        }
    }
}

struct ActiveEditor {
    client: Option<ClientId>,
    chooser_pane: PaneId,
    session: SessionId,
    window: WindowId,
    kind: EditorKind,
    cancelled: bool,
    phase: EditorPhase,
}

struct ActiveCustomizeShellCheck {
    request: RequestId,
    pending: PendingCustomizeShellCheck,
}

enum QueueWait {
    Idle,
    Request(WaitingItem),
    Facts(WaitingFacts),
    Deadline(DelayedJob),
    Prompt(WaitingPrompt),
    Popup(WaitingPopup),
    Parked(u64),
}

struct ClientQueue {
    items: VecDeque<QueueItem>,
    wait: QueueWait,
    wait_began_during_exit: bool,
}

impl ClientQueue {
    fn new(capacity: usize) -> Self {
        Self {
            items: VecDeque::with_capacity(capacity),
            wait: QueueWait::Idle,
            wait_began_during_exit: false,
        }
    }

    const fn holds_client_exits(&self) -> bool {
        self.wait_began_during_exit && self.is_sync_host_wait()
    }

    const fn is_blocked(&self) -> bool {
        !matches!(self.wait, QueueWait::Idle)
    }

    fn is_runnable(&self) -> bool {
        (!self.is_blocked() && !self.items.is_empty()) || self.key_to_offer().is_some()
    }

    fn key_to_offer(&self) -> Option<(usize, QueuedInput)> {
        if !matches!(self.wait, QueueWait::Prompt(_)) {
            return None;
        }
        self.items.iter().enumerate().find_map(|(index, item)| {
            item.queued_input()
                .filter(|input| input.delivery == KeyDelivery::NotOffered)
                .map(|input| (index, input))
        })
    }

    const fn is_sync_host_wait(&self) -> bool {
        matches!(
            self.wait,
            QueueWait::Request(WaitingItem {
                expected: ExpectedCompletion::StartPane(_)
                    | ExpectedCompletion::GlobPaths
                    | ExpectedCompletion::CopyModeAction
                    | ExpectedCompletion::CapturePane
                    | ExpectedCompletion::OpenPanePipe
                    | ExpectedCompletion::OpenPopup
                    | ExpectedCompletion::LookupAccount
                    | ExpectedCompletion::LookupAccountNames
                    | ExpectedCompletion::QueryTerminals
                    | ExpectedCompletion::QueryJobs
                    | ExpectedCompletion::CheckExecutable,
                ..
            }) | QueueWait::Facts(_)
        )
    }

    const fn holds_later_command_lines(&self) -> bool {
        !matches!(self.wait, QueueWait::Idle | QueueWait::Parked(_))
    }

    const fn parked_count(&self) -> usize {
        if matches!(self.wait, QueueWait::Parked(_)) {
            1
        } else {
            0
        }
    }
}

struct RemovedClientQueue {
    delayed_job: Option<DelayedJob>,
    background_job: Option<WaitingItem>,
    waiting_facts: Option<WaitingFacts>,
    dropped_guard: Option<ControlGuard>,
    dropped_popup: Option<InstalledPopup>,
    dropped_source_depths: Vec<SourceDepthOwner>,
}

impl RemovedClientQueue {
    const fn empty() -> Self {
        Self {
            delayed_job: None,
            background_job: None,
            waiting_facts: None,
            dropped_guard: None,
            dropped_popup: None,
            dropped_source_depths: Vec::new(),
        }
    }
}

enum StepPop<T> {
    Empty,
    Exhausted,
    Item(T),
}

fn pop_deque_step<T>(deque: &mut VecDeque<T>, steps: &mut usize) -> StepPop<T> {
    if deque.is_empty() {
        return StepPop::Empty;
    }
    if *steps >= QUEUE_DRAIN_STEPS_MAX {
        return StepPop::Exhausted;
    }
    let item = deque.pop_front().expect("checked deque is non-empty");
    *steps = steps.saturating_add(1);
    StepPop::Item(item)
}

fn collect_dropped_source_depths<'a>(
    items: impl IntoIterator<Item = &'a QueueItem>,
    out: &mut Vec<SourceDepthOwner>,
) {
    for item in items {
        if let QueueItemBody::Boxed(body) = &item.body
            && let QueueBody::Callback {
                source_depth: Some(owner),
                ..
            } = body.as_ref()
        {
            out.push(*owner);
        }
    }
}

struct CommandQueues {
    global: ClientQueue,
    clients: Vec<(ClientId, ClientQueue)>,
    cli: Vec<(u64, ClientQueue)>,
    total_len: usize,
}

impl CommandQueues {
    fn new(initial_global_cap: usize) -> Self {
        Self {
            global: ClientQueue::new(initial_global_cap),
            clients: Vec::new(),
            cli: Vec::new(),
            total_len: 0,
        }
    }

    const fn total_len(&self) -> usize {
        self.total_len
    }

    #[cfg(test)]
    const fn is_empty(&self) -> bool {
        self.total_len == 0
    }

    fn each(&self) -> impl Iterator<Item = (QueueKey, &ClientQueue)> {
        iter::once((QueueKey::Global, &self.global))
            .chain(
                self.clients
                    .iter()
                    .map(|(id, queue)| (QueueKey::Client(*id), queue)),
            )
            .chain(
                self.cli
                    .iter()
                    .map(|(id, queue)| (QueueKey::Cli(*id), queue)),
            )
    }

    fn each_mut(&mut self) -> impl Iterator<Item = (QueueKey, &mut ClientQueue)> {
        iter::once((QueueKey::Global, &mut self.global))
            .chain(
                self.clients
                    .iter_mut()
                    .map(|(id, queue)| (QueueKey::Client(*id), queue)),
            )
            .chain(
                self.cli
                    .iter_mut()
                    .map(|(id, queue)| (QueueKey::Cli(*id), queue)),
            )
    }

    fn has_runnable(&self) -> bool {
        if self.global.is_runnable() || self.clients.iter().any(|(_, queue)| queue.is_runnable()) {
            return true;
        }
        for (_, queue) in &self.cli {
            if queue.is_runnable() {
                return true;
            }
            if queue.holds_later_command_lines() {
                return false;
            }
        }
        false
    }

    fn has_sync_host_wait(&self) -> bool {
        self.each().any(|(_, queue)| queue.is_sync_host_wait())
    }

    fn init_client(&mut self, cid: ClientId) {
        if let Err(pos) = self.clients.binary_search_by_key(&cid, |&(id, _)| id) {
            self.clients
                .insert(pos, (cid, ClientQueue::new(CLIENT_QUEUE_INITIAL_CAPACITY)));
        }
    }

    fn existing(&self, key: QueueKey) -> Option<&ClientQueue> {
        match key {
            QueueKey::Global => Some(&self.global),
            QueueKey::Client(cid) => self
                .clients
                .binary_search_by_key(&cid, |&(id, _)| id)
                .ok()
                .map(|pos| &self.clients[pos].1),
            QueueKey::Cli(caller) => self
                .cli
                .binary_search_by_key(&caller, |&(id, _)| id)
                .ok()
                .map(|pos| &self.cli[pos].1),
        }
    }

    fn existing_mut(&mut self, key: QueueKey) -> Option<&mut ClientQueue> {
        match key {
            QueueKey::Global => Some(&mut self.global),
            QueueKey::Client(cid) => self
                .clients
                .binary_search_by_key(&cid, |&(id, _)| id)
                .ok()
                .map(|pos| &mut self.clients[pos].1),
            QueueKey::Cli(caller) => self
                .cli
                .binary_search_by_key(&caller, |&(id, _)| id)
                .ok()
                .map(|pos| &mut self.cli[pos].1),
        }
    }

    fn queue_mut(&mut self, key: QueueKey) -> &mut ClientQueue {
        match key {
            QueueKey::Global => &mut self.global,
            QueueKey::Client(cid) => match self.clients.binary_search_by_key(&cid, |&(id, _)| id) {
                Ok(pos) => &mut self.clients[pos].1,
                Err(pos) => {
                    self.clients
                        .insert(pos, (cid, ClientQueue::new(CLIENT_QUEUE_INITIAL_CAPACITY)));
                    &mut self.clients[pos].1
                }
            },
            QueueKey::Cli(caller) => match self.cli.binary_search_by_key(&caller, |&(id, _)| id) {
                Ok(pos) => &mut self.cli[pos].1,
                Err(pos) => {
                    self.cli.insert(
                        pos,
                        (caller, ClientQueue::new(CLIENT_QUEUE_INITIAL_CAPACITY)),
                    );
                    &mut self.cli[pos].1
                }
            },
        }
    }

    fn key_to_offer(&self, key: QueueKey) -> Option<(usize, QueuedInput)> {
        self.existing(key).and_then(ClientQueue::key_to_offer)
    }

    fn settle_offered_key(&mut self, key: QueueKey, index: usize, consumed: bool) {
        let queue = self.queue_mut(key);
        if consumed {
            let removed = queue.items.remove(index);
            assert!(removed.is_some(), "offered key left its queue");
            self.total_len = self.total_len.saturating_sub(1);
        } else if let Some(item) = queue.items.get_mut(index) {
            item.mark_input_not_consumed();
        }
    }

    fn is_blocked(&self, key: QueueKey) -> bool {
        self.existing(key).is_some_and(ClientQueue::is_blocked)
    }

    fn is_queue_idle_and_empty(&self, key: QueueKey) -> bool {
        self.existing(key)
            .is_none_or(|queue| !queue.is_blocked() && queue.items.is_empty())
    }

    fn command_lines_settled(&self) -> bool {
        self.is_queue_idle_and_empty(QueueKey::Global)
            && self
                .cli
                .iter()
                .all(|(_, queue)| queue.items.is_empty() && !queue.holds_later_command_lines())
    }

    fn holds_later_command_lines(&self, caller: u64) -> bool {
        self.existing(QueueKey::Cli(caller))
            .is_some_and(ClientQueue::holds_later_command_lines)
    }

    fn drop_finished_cli(&mut self) {
        self.cli
            .retain(|(_, queue)| queue.is_blocked() || !queue.items.is_empty());
    }

    fn push_back(&mut self, key: QueueKey, item: QueueItem) {
        self.queue_mut(key).items.push_back(item);
        self.total_len = self.total_len.saturating_add(1);
    }

    fn push_front(&mut self, key: QueueKey, item: QueueItem) {
        self.queue_mut(key).items.push_front(item);
        self.total_len = self.total_len.saturating_add(1);
    }

    fn pop_front_step(&mut self, key: QueueKey, steps: &mut usize) -> StepPop<QueueItem> {
        let Some(queue) = self.existing_mut(key) else {
            return StepPop::Empty;
        };
        let popped = pop_deque_step(&mut queue.items, steps);
        if matches!(popped, StepPop::Item(_)) {
            self.total_len = self.total_len.saturating_sub(1);
        }
        popped
    }

    fn set_wait(&mut self, key: QueueKey, wait: QueueWait) {
        let queue = self.queue_mut(key);
        let before = queue.parked_count();
        let after = usize::from(matches!(wait, QueueWait::Parked(_)));
        queue.wait = wait;
        queue.wait_began_during_exit = false;
        self.total_len = self.total_len.saturating_sub(before).saturating_add(after);
    }

    fn set_host_wait(&mut self, key: QueueKey, during_exit: bool, wait: QueueWait) {
        self.set_wait(key, wait);
        self.queue_mut(key).wait_began_during_exit = during_exit;
    }

    fn holds_client_exits(&self) -> bool {
        self.each().any(|(_, queue)| queue.holds_client_exits())
    }

    fn unpark(&mut self, key: QueueKey, wait_id: u64, resumed: QueueItem) -> bool {
        let Some(queue) = self.existing_mut(key) else {
            return false;
        };
        if !matches!(queue.wait, QueueWait::Parked(id) if id == wait_id) {
            return false;
        }
        queue.wait = QueueWait::Idle;
        queue.items.push_front(resumed);
        true
    }

    fn remove_group(&mut self, key: QueueKey, group: u32) {
        if group == 0 {
            return;
        }
        let Some(queue) = self.existing_mut(key) else {
            return;
        };
        let before = queue.items.len();
        queue.items.retain(|item| item.group != group);
        let removed = before.saturating_sub(queue.items.len());
        self.total_len = self.total_len.saturating_sub(removed);
    }

    fn has_client(&self, client: ClientId) -> bool {
        self.clients
            .binary_search_by_key(&client, |&(id, _)| id)
            .is_ok()
    }

    fn take_wait_guard(wait: QueueWait) -> Option<ControlGuard> {
        match wait {
            QueueWait::Request(waiting) => waiting.frame.guard,
            QueueWait::Facts(waiting) => waiting.frame.guard,
            QueueWait::Deadline(job) => job.frame.guard,
            QueueWait::Idle | QueueWait::Parked(_) | QueueWait::Prompt(_) | QueueWait::Popup(_) => {
                None
            }
        }
    }

    fn remove_client(&mut self, client: ClientId) -> RemovedClientQueue {
        let Ok(pos) = self.clients.binary_search_by_key(&client, |&(id, _)| id) else {
            return RemovedClientQueue::empty();
        };
        let (_, queue) = self.clients.remove(pos);
        let dropped = queue.items.len().saturating_add(queue.parked_count());
        self.total_len = self.total_len.saturating_sub(dropped);
        let mut removed = RemovedClientQueue::empty();
        collect_dropped_source_depths(queue.items.iter(), &mut removed.dropped_source_depths);
        match queue.wait {
            QueueWait::Deadline(job) => removed.delayed_job = Some(job),
            QueueWait::Request(waiting) if waiting.expected == ExpectedCompletion::RunJob => {
                removed.background_job = Some(waiting);
            }
            QueueWait::Request(mut waiting) => {
                removed.dropped_guard = waiting.frame.guard.take();
                removed.dropped_popup = waiting.frame.installed_popup.take();
                if let ExpectedCompletion::StartPane(pane) = waiting.expected {
                    waiting.on_complete =
                        Box::new(move |ctx, outcome| close_abandoned_start(ctx, pane, outcome));
                    removed.background_job = Some(waiting);
                }
            }
            QueueWait::Facts(waiting) => removed.waiting_facts = Some(waiting),
            QueueWait::Idle | QueueWait::Parked(_) | QueueWait::Prompt(_) | QueueWait::Popup(_) => {
            }
        }
        removed
    }

    fn clear_queued_items(&mut self) -> Vec<SourceDepthOwner> {
        let mut dropped_depths = Vec::new();
        let mut cleared = 0usize;
        for (_, queue) in self.each_mut() {
            collect_dropped_source_depths(queue.items.iter(), &mut dropped_depths);
            cleared = cleared.saturating_add(queue.items.len());
            queue.items.clear();
        }
        self.total_len = self.total_len.saturating_sub(cleared);
        dropped_depths
    }

    fn clear_all(&mut self) -> (Vec<ControlGuard>, Vec<SourceDepthOwner>) {
        let mut guards = Vec::new();
        let mut dropped_depths = Vec::new();
        collect_dropped_source_depths(self.global.items.iter(), &mut dropped_depths);
        self.global.items.clear();
        if let Some(guard) =
            Self::take_wait_guard(mem::replace(&mut self.global.wait, QueueWait::Idle))
        {
            guards.push(guard);
        }
        let clients = self.clients.drain(..).map(|(_, queue)| queue);
        for queue in clients.chain(self.cli.drain(..).map(|(_, queue)| queue)) {
            collect_dropped_source_depths(queue.items.iter(), &mut dropped_depths);
            if let Some(guard) = Self::take_wait_guard(queue.wait) {
                guards.push(guard);
            }
        }
        self.total_len = 0;
        (guards, dropped_depths)
    }

    fn waiting_facts(&self, request: RequestId) -> Option<&WaitingFacts> {
        self.each().find_map(|(_, queue)| match &queue.wait {
            QueueWait::Facts(waiting) if waiting.request == request => Some(waiting),
            _ => None,
        })
    }

    fn find_waiting_request(&self, request: RequestId) -> Option<(QueueKey, ExpectedCompletion)> {
        self.each().find_map(|(key, queue)| match &queue.wait {
            QueueWait::Request(waiting) if waiting.request == request => {
                Some((key, waiting.expected))
            }
            QueueWait::Facts(waiting) if waiting.request == request => {
                Some((key, ExpectedCompletion::QueryPaneFacts))
            }
            _ => None,
        })
    }

    fn find_closed_pane_input(
        &self,
        state: &State,
    ) -> Option<(QueueKey, RequestId, ExpectedCompletion)> {
        self.each().find_map(|(key, queue)| match &queue.wait {
            QueueWait::Request(waiting)
                if matches!(
                    waiting.expected,
                    ExpectedCompletion::FeedPaneInput(pane) if state.pane(pane).is_none()
                ) =>
            {
                Some((key, waiting.request, waiting.expected))
            }
            _ => None,
        })
    }

    fn take_waiting_facts(&mut self, key: QueueKey) -> Option<WaitingFacts> {
        let queue = self.existing_mut(key)?;
        match mem::replace(&mut queue.wait, QueueWait::Idle) {
            QueueWait::Facts(waiting) => Some(waiting),
            other => {
                queue.wait = other;
                None
            }
        }
    }

    fn take_waiting_request(&mut self, key: QueueKey) -> Option<WaitingItem> {
        let queue = self.existing_mut(key)?;
        match mem::replace(&mut queue.wait, QueueWait::Idle) {
            QueueWait::Request(waiting) => Some(waiting),
            other => {
                queue.wait = other;
                None
            }
        }
    }

    fn take_waiting_deadline(&mut self, deadline_id: DeadlineId) -> Option<DelayedJob> {
        for (_, queue) in self.each_mut() {
            if let QueueWait::Deadline(job) = &queue.wait
                && job.deadline_id == deadline_id
            {
                return match mem::replace(&mut queue.wait, QueueWait::Idle) {
                    QueueWait::Deadline(job) => Some(job),
                    _ => None,
                };
            }
        }
        None
    }

    fn take_waiting_prompt(&mut self, owner: PromptOwner) -> Option<WaitingPrompt> {
        for (_, queue) in self.each_mut() {
            if let QueueWait::Prompt(wp) = &queue.wait
                && wp.owner == owner
            {
                return match mem::replace(&mut queue.wait, QueueWait::Idle) {
                    QueueWait::Prompt(wp) => Some(wp),
                    _ => None,
                };
            }
        }
        None
    }

    fn take_prompts_matching(
        &mut self,
        mut predicate: impl FnMut(&WaitingPrompt) -> bool,
    ) -> Vec<WaitingPrompt> {
        let mut released = Vec::new();
        for (_, queue) in self.each_mut() {
            if let QueueWait::Prompt(wp) = &queue.wait
                && predicate(wp)
                && let QueueWait::Prompt(taken) = mem::replace(&mut queue.wait, QueueWait::Idle)
            {
                released.push(taken);
            }
        }
        released
    }

    fn take_popups_matching(
        &mut self,
        mut predicate: impl FnMut(&WaitingPopup) -> bool,
    ) -> Vec<WaitingPopup> {
        let mut released = Vec::new();
        for (_, queue) in self.each_mut() {
            if let QueueWait::Popup(wp) = &queue.wait
                && predicate(wp)
                && let QueueWait::Popup(taken) = mem::replace(&mut queue.wait, QueueWait::Idle)
            {
                released.push(taken);
            }
        }
        released
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AsyncEvalTarget {
    ChooserRebuild(PaneId),
    AutomaticRename(WindowId),
    HookMonitor(u32),
    ControlSubscription(ClientId),
}

struct PendingAsyncEval {
    request: RequestId,
    target: AsyncEvalTarget,
    sent_queries: Vec<PaneFactQuery>,
    resolved_facts: Vec<(PaneFactQuery, ResolvedFactValue)>,
    resolved_facts_bytes: usize,
    rounds: u32,
    report_error: bool,
}

struct DeferredChooserRebuild {
    pane: PaneId,
    chooser_id: TreeModeId,
    rebuild_gen: u64,
    resolved_facts: Vec<(PaneFactQuery, ResolvedFactValue)>,
    resolved_facts_bytes: usize,
    rounds: u32,
    report_error: bool,
}

/// The no-I/O state machine for one multiplexer server.
///
/// An `Engine` holds sessions, windows, panes, clients, options, environments,
/// paste buffers, key tables, hooks, alerts, modes, timers, and per-client
/// command queues. Create one with [`Engine::try_new`] or
/// [`Engine::try_new_with_startup`], feed host events and commands into
/// [`Engine::submit`], carry out the requests in [`Output`], build views when
/// asked to redraw, and wake the engine with [`Input::Deadline`] at
/// [`Engine::deadline`].
///
/// `Engine` is `Send` and not `Sync`: calls on one instance must not overlap,
/// and separate engines share no state.
///
/// # Example
///
/// ```
/// use multiplexer_engine::{
///     Caller, CompletionOutcome, Engine, Input, Output, RequestKind,
/// };
/// use multiplexer_state::{Limits, SessionId};
///
/// let limits = Limits {
///     sessions: 4,
///     windows: 8,
///     links: 8,
///     panes: 16,
///     panes_per_window: 8,
///     queue_depth: 32,
/// };
/// let mut engine = Engine::try_new(limits)?;
/// let mut output = Output::new();
/// engine.submit(
///     1_000,
///     Input::Command {
///         client: None,
///         caller: Caller::empty(),
///         arguments: &[b"new-session", b"-d", b"-s", b"dev", b"sh"],
///     },
///     &mut output,
/// );
/// let start = output
///     .requests()
///     .iter()
///     .find(|req| matches!(req.kind, RequestKind::StartPane { .. }))
///     .expect("StartPane request")
///     .id;
/// output.clear();
/// engine.submit(
///     1_001,
///     Input::Completion {
///         request: start,
///         outcome: CompletionOutcome::Started { pid: 42 },
///     },
///     &mut output,
/// );
/// assert_eq!(
///     engine.state().session_by_name(b"dev"),
///     Some(SessionId::new(0)),
/// );
/// # Ok::<(), multiplexer_state::LimitsError>(())
/// ```
pub struct Engine {
    stores: Stores,
    queues: CommandQueues,
    hook_stage: VecDeque<QueueItem>,
    deferred_callbacks: VecDeque<DeferredCallback>,
    background_jobs: Vec<BackgroundJob>,
    delayed_jobs: Vec<DelayedJob>,
    active_editors: Vec<ActiveEditor>,
    pending_customize_shells: Vec<ActiveCustomizeShellCheck>,
    pending_async_evals: Vec<PendingAsyncEval>,
    deferred_chooser_rebuilds: Vec<DeferredChooserRebuild>,
    next_command_id: u32,
    next_request_id: u64,
    next_group_id: u32,
    latest_time_ms: u64,
    dropped_hooks: u64,
    dropped_silence_timers: u64,
    scratch: Scratch,
    due_scratch: Vec<DeadlineEntry>,
    status_redraw_clients_scratch: Vec<ClientId>,
    check_modes_panes_scratch: Vec<PaneId>,
    async_chooser_redraw_only: bool,
    mouse_view_scratch: Box<MouseViewScratch>,
    key_step_scratch: KeyStepResult,
    server_stopped: bool,
    cli_raw_buffer_source: Option<CommandKind>,
    cli_client_exited: bool,
    next_cli_caller: u64,
}

fn close_abandoned_start(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    outcome: &CompletionOutcome<'_>,
) -> CommandResult {
    if matches!(outcome, CompletionOutcome::Started { .. }) {
        ctx.emit_closed_panes(&[pane]);
    }
    CommandResult::Done
}
