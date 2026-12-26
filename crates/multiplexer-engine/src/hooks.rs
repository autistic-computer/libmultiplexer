use std::{cmp::Ordering, collections::VecDeque};

use multiplexer_control::CommandSource;
use multiplexer_lang::{
    Command, CommandKind, CommandValue, ParseContext, ParseEnv, parse_arguments, parse_string,
    print_command, print_list,
};
use multiplexer_options::{
    ArrayKey, CommandResult as OptCommandResult, Node, NotCoveredReason, OPTION_TABLE, OptionEntry,
    OptionStore, OptionTree, OptionValue, OptionsHost, PaneId as OptPaneId, RowId, ScalarValue,
    SessionId as OptSessionId, Target as OptTarget, WindowId as OptWindowId,
    execute as execute_option_cmd, is_user_name, search_builtin,
};
use multiplexer_state::{
    ClientId, EventBytes, LinkRef, MarkedPaneChange, PaneId, SessionId, State, StateEvent,
    WindowId,
    find::{self, FindFlags, FindState},
};
use multiplexer_text::{key::KeyCode, vis};

use crate::{
    alerts,
    clients::{ClientFlags, c_string_prefix},
    commands::{cmd_has_flag, prefixed},
    context::{OwnedCaller, QueueClient, QueueKey},
    deadline::{DeadlineEntry, DeadlineQueue, DeadlineTag},
    engine::{QueueBody, QueueItem, QueueItemBody, SettledCommand, SharedCurrent},
    expand,
    io::{
        ClientTheme, CommandId, Difference, Output, PaneExitStatus, Reply, ReplyKind, Request,
        RequestKind, allocate_request_id,
    },
    modes::{ModeEvent, WindowMenuFocusState},
    stores::Stores,
    table::command_row,
    variables::FormatTarget,
};

/// The most named `wait-for` channels tracked at once.
pub const WAIT_CHANNELS_MAX: usize = 1_024;
/// The most waiters or lockers parked on one `wait-for` channel.
pub const WAITERS_PER_CHANNEL_MAX: usize = 1_024;
/// The most `wait-for -E` event waiters active at once.
pub const EVENT_WAITERS_MAX: usize = 1_024;
/// The most trace lines buffered for one `wait-for -E -v` waiter.
pub const WAIT_VERBOSE_LINES_MAX: usize = 4_096;
/// The most commands parked on `wait-for` or pane exits across the engine.
pub const PARKED_WAITS_MAX: usize = 1_024;
/// The most `set-hook -M` format monitors active at once.
pub const HOOK_MONITORS_MAX: usize = 1_024;
/// Maximum nested `set-hook -R` recursion depth before failing.
pub const HOOK_DEPTH_MAX: usize = 64;
/// The longest `wait-for` channel name accepted, in bytes.
pub const WAIT_CHANNEL_NAME_BYTES_MAX: usize = 1_024;
/// The most non-global hook fire records kept in [`HookState`].
pub const HOOK_FIRE_RECORDS_MAX: usize = 16_384;
/// The most targets evaluated per poll for one hook monitor.
pub const HOOK_MONITOR_TARGETS_MAX: usize = 4_096;
/// Poll period for `set-hook -M` monitors, in milliseconds.
pub const HOOK_MONITOR_INTERVAL_MS: u64 = 1_000;
/// Difference id recorded when `set-hook -R` stops a recursive hook cycle.
pub const QUIRK_SET_HOOK_R_CYCLE: &str = "server.set-hook-R-cycle-hangs";
/// Difference id recorded when a verbose event waiter exceeds
/// [`WAIT_VERBOSE_LINES_MAX`].
pub const DIFF_WAIT_VERBOSE_LINES_MAX: &str = "limit.hooks.wait-verbose-lines";
/// Difference id recorded when parking a wait hits [`PARKED_WAITS_MAX`].
pub const DIFF_PARKED_WAITS_MAX: &str = "limit.hooks.parked-waits";

const AFTER_HOOK_NAME_BUF_MAX: usize = 64;

const _: () = assert!(WAIT_CHANNELS_MAX > 0);
const _: () = assert!(WAITERS_PER_CHANNEL_MAX > 0);
const _: () = assert!(EVENT_WAITERS_MAX > 0);
const _: () = assert!(WAIT_VERBOSE_LINES_MAX > 0);
const _: () = assert!(PARKED_WAITS_MAX > 0);
const _: () = assert!(HOOK_MONITORS_MAX > 0);
const _: () = assert!(HOOK_DEPTH_MAX > 0);

/// Hook suppression, recursion and extra-format state for a queued command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueHookContext {
    /// Suppresses `after-*` hooks for commands already running inside a hook.
    pub no_hooks: bool,
    /// Marks a hook running without a connected client, suppressing
    /// state-event hooks.
    pub global_hook: bool,
    /// Marks a detached state-event hook queued on the global queue.
    pub detached_event: bool,
    /// Extra `(name, value)` format variables supplied by the triggering hook.
    pub formats: Vec<(Vec<u8>, Vec<u8>)>,
    /// Active `set-hook -R` hook names on the call stack, for cycle checks.
    pub active_hooks: Vec<Vec<u8>>,
}

/// Option scope where a hook or hook monitor is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HookScope {
    GlobalSession,
    GlobalWindow,
    Session(SessionId),
    Window(WindowId),
    Pane(PaneId),
}

impl HookScope {
    pub(crate) const fn to_node(self) -> Node {
        match self {
            Self::GlobalSession => Node::GlobalSession,
            Self::GlobalWindow => Node::GlobalWindow,
            Self::Session(id) => Node::Session(OptSessionId(id.raw())),
            Self::Window(id) => Node::Window(OptWindowId(id.raw())),
            Self::Pane(id) => Node::Pane(OptPaneId(id.raw())),
        }
    }
}

/// Fire count and last timestamp for one hook or monitor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HookFireRecord {
    pub fires: u64,
    /// Monotonic timestamp of the last firing, in milliseconds.
    pub last_time_ms: u64,
}

/// Targets polled by a [`HookMonitorSpec`].
///
/// Corresponds to the middle field of `name:target:format` in
/// [`parse_monitor_subscription`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MonitorSubject {
    /// The session itself (empty target field).
    Session,
    /// One pane by raw id (`%N`).
    Pane(u32),
    /// Every pane in scope (`%*`).
    AllPanes,
    /// One window by raw id (`@N`).
    Window(u32),
    /// Every window in scope (`@*`).
    AllWindows,
}

impl MonitorSubject {
    /// Formats the target token (`""`, `%N`, `%*`, `@N` or `@*`).
    pub fn format_target(self) -> Vec<u8> {
        match self {
            Self::Session => Vec::new(),
            Self::Pane(id) => format!("%{id}").into_bytes(),
            Self::AllPanes => b"%*".to_vec(),
            Self::Window(id) => format!("@{id}").into_bytes(),
            Self::AllWindows => b"@*".to_vec(),
        }
    }
}

/// Parsed `name:target:format` specification for a periodic hook monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookMonitorSpec {
    pub name: Vec<u8>,
    pub subject: MonitorSubject,
    /// Format template evaluated on each poll.
    pub template: Vec<u8>,
}

impl HookMonitorSpec {
    /// Serializes back to `name:target:format` bytes.
    pub fn to_option_value(&self) -> Vec<u8> {
        let target = self.subject.format_target();
        let mut out = Vec::with_capacity(self.name.len() + target.len() + self.template.len() + 2);
        out.extend_from_slice(&self.name);
        out.push(b':');
        out.extend_from_slice(&target);
        out.push(b':');
        out.extend_from_slice(&self.template);
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneExitStatusMode {
    Report,
    Ignore,
}

/// Condition a command parked on via [`CommandResult::Park`].
///
/// [`CommandResult::Park`]: crate::CommandResult::Park
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaitRequest {
    /// Parked by `wait-for <channel>` until signalled (`wait-for -S`).
    ChannelWait { name: Vec<u8> },
    /// Parked by `wait-for -L <channel>` until the lock is free.
    ChannelLock { name: Vec<u8> },
    /// Parked by `wait-for -E` until the named event fires and matches
    /// `filter`.
    Event {
        name: Vec<u8>,
        filter: Option<Vec<u8>>,
        verbose: bool,
    },
    /// Parked until `pane` exits.
    PaneExit {
        pane: PaneId,
        status_mode: PaneExitStatusMode,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WakeOrder {
    ClientList,
    Fifo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MonitorTargetKey {
    window: Option<WindowId>,
    pane: Option<PaneId>,
    link_index: Option<u32>,
}

#[derive(Clone, Debug)]
struct HookMonitorEntry {
    id: u32,
    owner: Node,
    spec: HookMonitorSpec,
    fallback_target: FindState,
    session: Option<SessionId>,
    truth_only: bool,
    previous: Vec<(MonitorTargetKey, Vec<u8>)>,
    count: HookFireRecord,
    due_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HookFireEntry {
    owner: Node,
    name: Vec<u8>,
    record: HookFireRecord,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct WaitChannel {
    name: Vec<u8>,
    locked: bool,
    woken: bool,
    waiters: Vec<u64>,
    lockers: Vec<u64>,
}

impl WaitChannel {
    const fn is_removable(&self) -> bool {
        !self.locked && self.waiters.is_empty() && self.woken
    }

    const fn is_empty(&self) -> bool {
        !self.locked && !self.woken && self.waiters.is_empty() && self.lockers.is_empty()
    }
}

#[derive(Clone, Debug)]
struct EventWaiter {
    wait_id: u64,
    name: Vec<u8>,
    filter: Option<Vec<u8>>,
    verbose: bool,
}

struct PaneExitWaiter {
    wait_id: u64,
    pane: PaneId,
    status_mode: PaneExitStatusMode,
}

pub(crate) struct WokenWait {
    pub(crate) wait_id: u64,
    pub(crate) id: Option<CommandId>,
    pub(crate) client: Option<ClientId>,
    pub(crate) queue: QueueKey,
    pub(crate) lines: Vec<Vec<u8>>,
    pub(crate) error: Option<Vec<u8>>,
    pub(crate) difference: Option<&'static str>,
    pub(crate) exit_status: Option<u32>,
}

struct ParkedWait {
    wait_id: u64,
    id: Option<CommandId>,
    client: Option<ClientId>,
    holder: QueueClient,
    environment: Vec<(Vec<u8>, Vec<u8>)>,
    hook_ctx: QueueHookContext,
    pending_lines: Vec<Vec<u8>>,
    overflow_error: Option<Vec<u8>>,
    overflow_difference: Option<&'static str>,
    exit_status: Option<u32>,
    woken: Option<WakeOrder>,
}

#[derive(Clone, Debug)]
enum EventField {
    Raw {
        key: Vec<u8>,
        value: Vec<u8>,
    },
    Session {
        key: Vec<u8>,
        id: SessionId,
        name: Vec<u8>,
    },
    Window {
        key: Vec<u8>,
        id: WindowId,
        name: Vec<u8>,
    },
    Pane {
        key: Vec<u8>,
        id: PaneId,
    },
    Client {
        key: Vec<u8>,
        name: Vec<u8>,
    },
}

#[derive(Clone, Debug)]
struct EventPayload {
    name: Vec<u8>,
    target: FindState,
    preserve_target: bool,
    fields: Vec<EventField>,
}

impl EventPayload {
    fn new(name: &[u8], target: FindState) -> Self {
        Self {
            name: name.to_vec(),
            target,
            preserve_target: false,
            fields: Vec::new(),
        }
    }

    fn push_raw(&mut self, key: &[u8], value: Vec<u8>) {
        self.fields.push(EventField::Raw {
            key: key.to_vec(),
            value,
        });
    }

    fn push_session(&mut self, key: &[u8], id: SessionId, name: &[u8]) {
        self.fields.push(EventField::Session {
            key: key.to_vec(),
            id,
            name: name.to_vec(),
        });
    }

    fn push_window(&mut self, key: &[u8], id: WindowId, name: &[u8]) {
        self.fields.push(EventField::Window {
            key: key.to_vec(),
            id,
            name: name.to_vec(),
        });
    }

    fn push_pane(&mut self, key: &[u8], id: PaneId) {
        self.fields.push(EventField::Pane {
            key: key.to_vec(),
            id,
        });
    }

    fn push_client(&mut self, key: &[u8], name: &[u8]) {
        self.fields.push(EventField::Client {
            key: key.to_vec(),
            name: name.to_vec(),
        });
    }

    fn hook_formats(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut out = Vec::with_capacity(self.fields.len() * 2 + 2);
        out.push((b"hook".to_vec(), self.name.clone()));
        out.push((b"hook_event".to_vec(), self.name.clone()));
        for field in &self.fields {
            push_prefixed_field(field, b"hook_", &mut out);
        }
        out
    }

    fn event_formats(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut out = Vec::with_capacity(self.fields.len() * 2 + 1);
        out.push((b"event".to_vec(), self.name.clone()));
        for field in &self.fields {
            push_prefixed_field(field, b"", &mut out);
        }
        out
    }

    fn verbose_lines(&self) -> Vec<Vec<u8>> {
        let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = Vec::with_capacity(self.fields.len() + 1);
        pairs.push((b"event".to_vec(), self.name.clone()));
        for field in &self.fields {
            let (key, value) = match field {
                EventField::Raw { key, value } => (key.clone(), value.clone()),
                EventField::Session { key, id, .. } => (key.clone(), format!("{id}").into_bytes()),
                EventField::Window { key, id, .. } => (key.clone(), format!("{id}").into_bytes()),
                EventField::Pane { key, id } => (key.clone(), format!("{id}").into_bytes()),
                EventField::Client { key, name } => (key.clone(), name.clone()),
            };
            if key.first() != Some(&b'_') {
                pairs.push((key, value));
            }
        }
        crate::small_sort::sort_stable_by(&mut pairs, |left, right| left.0.cmp(&right.0));
        pairs
            .into_iter()
            .map(|(key, value)| {
                let mut line = Vec::with_capacity(key.len() + value.len() + 1);
                line.extend_from_slice(&key);
                line.push(b'=');
                line.extend_from_slice(&value);
                line
            })
            .collect()
    }
}

/// Tracks hook fire counts, periodic monitors, `wait-for` channels and parked
/// waits.
///
/// Accessed through [`Engine::hooks`].
///
/// [`Engine::hooks`]: crate::Engine::hooks
pub struct HookState {
    global_session_fires: Box<[HookFireRecord]>,
    global_window_fires: Box<[HookFireRecord]>,
    fire_records: Vec<HookFireEntry>,
    monitors: Vec<HookMonitorEntry>,
    wait_channels: Vec<WaitChannel>,
    event_waiters: Vec<EventWaiter>,
    pane_exit_waiters: Vec<PaneExitWaiter>,
    parked: Vec<ParkedWait>,
    next_wait_id: u64,
    next_monitor_id: u32,
    pane_activity_row: usize,
    dropped_hooks: u32,
    next_stage_batch: u32,
    next_stage_group: u32,
}

impl HookState {
    pub(crate) fn new() -> Self {
        let pane_activity_row = search_builtin(b"pane-activity")
            .expect("pane-activity exists in option table")
            .index();
        Self {
            global_session_fires: vec![HookFireRecord::default(); OPTION_TABLE.len()]
                .into_boxed_slice(),
            global_window_fires: vec![HookFireRecord::default(); OPTION_TABLE.len()]
                .into_boxed_slice(),
            fire_records: Vec::new(),
            monitors: Vec::new(),
            wait_channels: Vec::new(),
            event_waiters: Vec::new(),
            pane_exit_waiters: Vec::new(),
            parked: Vec::new(),
            next_wait_id: 1,
            next_monitor_id: 1,
            pane_activity_row,
            dropped_hooks: 0,
            next_stage_batch: 1,
            next_stage_group: 1,
        }
    }

    pub(crate) const fn has_dropped_hooks(&self) -> bool {
        self.dropped_hooks > 0
    }

    pub(crate) fn take_dropped_hooks(&mut self) -> u32 {
        let count = self.dropped_hooks;
        self.dropped_hooks = 0;
        count
    }

    pub(crate) fn has_woken_waits(&self) -> bool {
        self.parked.iter().any(|entry| entry.woken.is_some())
    }

    fn allocate_stage_batch(&mut self) -> u32 {
        let id = self.next_stage_batch;
        self.next_stage_batch = if id == u32::MAX { 1 } else { id + 1 };
        id
    }

    fn allocate_stage_group(&mut self) -> u32 {
        let id = self.next_stage_group;
        self.next_stage_group = if id == u32::MAX { 1 } else { id + 1 };
        id
    }

    /// Returns the [`HookFireRecord`] for `name` in `scope`, or zeroed if
    /// never fired.
    pub fn fire_record_in(&self, scope: HookScope, name: &[u8]) -> HookFireRecord {
        self.fire_record(scope.to_node(), name)
    }

    /// Returns the [`HookFireRecord`] for monitor `name` in `scope`, if
    /// installed.
    pub fn monitor_record_in(&self, scope: HookScope, name: &[u8]) -> Option<HookFireRecord> {
        self.monitor_record(scope.to_node(), name)
    }

    /// Returns the [`HookMonitorSpec`] for monitor `name` in `scope`, if
    /// installed.
    pub fn monitor_spec_in(&self, scope: HookScope, name: &[u8]) -> Option<&HookMonitorSpec> {
        self.monitor_spec(scope.to_node(), name)
    }

    /// Same as [`Self::fire_record_in`], taking an option [`Node`] directly.
    pub fn fire_record(&self, owner: Node, name: &[u8]) -> HookFireRecord {
        if let Some(row) = search_builtin(name) {
            if owner == Node::GlobalSession {
                return self.global_session_fires[row.index()];
            }
            if owner == Node::GlobalWindow {
                return self.global_window_fires[row.index()];
            }
        }
        self.fire_records
            .binary_search_by(|entry| cmp_node_name(entry.owner, &entry.name, owner, name))
            .ok()
            .map_or(HookFireRecord::default(), |idx| {
                self.fire_records[idx].record
            })
    }

    /// Clears the recorded fire count and timestamp for `name` on `owner`.
    pub fn reset_fire_record(&mut self, owner: Node, name: &[u8]) {
        if let Some(row) = search_builtin(name) {
            if owner == Node::GlobalSession {
                self.global_session_fires[row.index()] = HookFireRecord::default();
                return;
            }
            if owner == Node::GlobalWindow {
                self.global_window_fires[row.index()] = HookFireRecord::default();
                return;
            }
        }
        if let Ok(idx) = self
            .fire_records
            .binary_search_by(|entry| cmp_node_name(entry.owner, &entry.name, owner, name))
        {
            self.fire_records.remove(idx);
        }
    }

    /// Same as [`Self::monitor_record_in`], taking an option [`Node`]
    /// directly.
    pub fn monitor_record(&self, owner: Node, name: &[u8]) -> Option<HookFireRecord> {
        self.monitors
            .iter()
            .find(|entry| entry.owner == owner && entry.spec.name.as_slice() == name)
            .map(|entry| entry.count)
    }

    /// Same as [`Self::monitor_spec_in`], taking an option [`Node`] directly.
    pub fn monitor_spec(&self, owner: Node, name: &[u8]) -> Option<&HookMonitorSpec> {
        self.monitors
            .iter()
            .find(|entry| entry.owner == owner && entry.spec.name.as_slice() == name)
            .map(|entry| &entry.spec)
    }

    /// Returns `true` if `client` has an unwoken parked wait.
    pub fn is_client_parked(&self, client: ClientId) -> bool {
        self.parked
            .iter()
            .any(|entry| entry.client == Some(client) && entry.woken.is_none())
    }

    /// Returns the names of all live `wait-for` channels.
    pub fn wait_channel_names(&self) -> Vec<&[u8]> {
        self.wait_channels
            .iter()
            .map(|ch| ch.name.as_slice())
            .collect()
    }

    /// Returns the number of currently parked waits.
    pub fn parked_count(&self) -> usize {
        self.parked.len()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "registers a hook monitor with scope, target, flags, and clock"
    )]
    pub(crate) fn set_monitor(
        &mut self,
        owner: Node,
        spec: HookMonitorSpec,
        fallback_target: FindState,
        session: Option<SessionId>,
        truth_only: bool,
        now_ms: u64,
        deadlines: &mut DeadlineQueue,
    ) -> Result<(), Vec<u8>> {
        let _ = self.remove_monitor(owner, &spec.name, deadlines);
        if self.monitors.len() >= HOOK_MONITORS_MAX {
            return Err(format!("too many hook monitors (max {HOOK_MONITORS_MAX})").into_bytes());
        }
        let id = self.next_monitor_id;
        let Some(next_id) = id.checked_add(1) else {
            return Err(b"hook monitor ids exhausted".to_vec());
        };
        self.next_monitor_id = next_id;
        let due_ms = now_ms.saturating_add(HOOK_MONITOR_INTERVAL_MS);
        if let Err(error) = deadlines.arm(due_ms, DeadlineTag::HookMonitor, id) {
            return Err(error.to_string().into_bytes());
        }
        self.monitors.push(HookMonitorEntry {
            id,
            owner,
            spec,
            fallback_target,
            session,
            truth_only,
            previous: Vec::new(),
            count: HookFireRecord::default(),
            due_ms,
        });
        Ok(())
    }

    pub(crate) fn remove_monitor(
        &mut self,
        owner: Node,
        name: &[u8],
        deadlines: &mut DeadlineQueue,
    ) -> bool {
        let Some(pos) = self
            .monitors
            .iter()
            .position(|entry| entry.owner == owner && entry.spec.name.as_slice() == name)
        else {
            return false;
        };
        let removed = self.monitors.remove(pos);
        deadlines.cancel_matching(DeadlineTag::HookMonitor, removed.id);
        true
    }

    pub(crate) fn on_session_closed(&mut self, session: SessionId, deadlines: &mut DeadlineQueue) {
        self.remove_owner_entries(Node::Session(OptSessionId(session.raw())), deadlines);
    }

    pub(crate) fn on_window_closed(&mut self, window: WindowId, deadlines: &mut DeadlineQueue) {
        self.remove_owner_entries(Node::Window(OptWindowId(window.raw())), deadlines);
    }

    pub(crate) fn on_pane_closed(&mut self, pane: PaneId, deadlines: &mut DeadlineQueue) {
        self.remove_owner_entries(Node::Pane(OptPaneId(pane.raw())), deadlines);
    }

    pub(crate) fn prune_unset_options(
        &mut self,
        options: &OptionStore,
        deadlines: &mut DeadlineQueue,
    ) {
        if !self.fire_records.is_empty() {
            self.fire_records
                .retain(|entry| options.get_only(entry.owner, &entry.name).is_some());
        }
        if !self.monitors.is_empty() {
            let mut index = 0_usize;
            while index < self.monitors.len() {
                if options
                    .get_only(self.monitors[index].owner, &self.monitors[index].spec.name)
                    .is_some()
                {
                    index += 1;
                } else {
                    let removed = self.monitors.remove(index);
                    deadlines.cancel_matching(DeadlineTag::HookMonitor, removed.id);
                }
            }
        }
    }

    fn remove_owner_entries(&mut self, owner: Node, deadlines: &mut DeadlineQueue) {
        if !self.fire_records.is_empty() {
            self.fire_records.retain(|entry| entry.owner != owner);
        }
        if !self.monitors.is_empty() {
            let mut index = 0_usize;
            while index < self.monitors.len() {
                if self.monitors[index].owner == owner {
                    let removed = self.monitors.remove(index);
                    deadlines.cancel_matching(DeadlineTag::HookMonitor, removed.id);
                } else {
                    index += 1;
                }
            }
        }
    }

    fn record_fire(&mut self, owner: Node, entry: &OptionEntry, name: &[u8], now_ms: u64) {
        let row = match entry.name.row() {
            Some(row) if entry.name.as_bytes() == name => Some(row),
            _ => search_builtin(name),
        };
        if let Some(row) = row {
            if owner == Node::GlobalSession {
                let slot = &mut self.global_session_fires[row.index()];
                slot.fires = slot.fires.saturating_add(1);
                slot.last_time_ms = now_ms;
                return;
            }
            if owner == Node::GlobalWindow {
                let slot = &mut self.global_window_fires[row.index()];
                slot.fires = slot.fires.saturating_add(1);
                slot.last_time_ms = now_ms;
                return;
            }
        }
        match self
            .fire_records
            .binary_search_by(|entry| cmp_node_name(entry.owner, &entry.name, owner, name))
        {
            Ok(idx) => {
                let slot = &mut self.fire_records[idx].record;
                slot.fires = slot.fires.saturating_add(1);
                slot.last_time_ms = now_ms;
            }
            Err(insert_at) => {
                if self.fire_records.len() < HOOK_FIRE_RECORDS_MAX {
                    self.fire_records.insert(
                        insert_at,
                        HookFireEntry {
                            owner,
                            name: name.to_vec(),
                            record: HookFireRecord {
                                fires: 1,
                                last_time_ms: now_ms,
                            },
                        },
                    );
                }
            }
        }
    }

    fn allocate_wait_id(&mut self) -> u64 {
        let id = self.next_wait_id;
        self.next_wait_id = self.next_wait_id.saturating_add(1);
        id
    }

    fn find_channel(&self, name: &[u8]) -> Result<usize, usize> {
        self.wait_channels
            .binary_search_by(|ch| ch.name.as_slice().cmp(name))
    }

    fn ensure_channel(&mut self, name: &[u8]) -> Result<usize, Vec<u8>> {
        if name.len() > WAIT_CHANNEL_NAME_BYTES_MAX {
            return Err(format!(
                "wait channel name too long ({} bytes, max {WAIT_CHANNEL_NAME_BYTES_MAX})",
                name.len()
            )
            .into_bytes());
        }
        match self.find_channel(name) {
            Ok(idx) => Ok(idx),
            Err(insert_at) => {
                if self.wait_channels.len() >= WAIT_CHANNELS_MAX {
                    return Err(
                        format!("too many wait channels (max {WAIT_CHANNELS_MAX})").into_bytes()
                    );
                }
                self.wait_channels.insert(
                    insert_at,
                    WaitChannel {
                        name: name.to_vec(),
                        locked: false,
                        woken: false,
                        waiters: Vec::new(),
                        lockers: Vec::new(),
                    },
                );
                Ok(insert_at)
            }
        }
    }

    fn mark_woken(&mut self, wait_id: u64, order: WakeOrder) {
        if let Some(parked) = self
            .parked
            .iter_mut()
            .find(|entry| entry.wait_id == wait_id)
        {
            parked.woken = Some(order);
        }
    }

    fn waiter_client_name<'a>(&self, state: &'a State, wait_id: u64) -> Option<&'a [u8]> {
        let Some(parked) = self.parked.iter().find(|entry| entry.wait_id == wait_id) else {
            return Some(b"");
        };
        match parked.holder {
            QueueClient::Connected(client_id) | QueueClient::Lent(client_id) => {
                Some(state.client(client_id).map_or(b"", |client| client.name))
            }
            QueueClient::Cli(_) => None,
            QueueClient::None => Some(b""),
        }
    }

    fn waiter_names(
        &self,
        state: &State,
        wait_ids: impl Iterator<Item = u64>,
    ) -> Result<Vec<Vec<u8>>, &'static str> {
        wait_ids
            .map(|wait_id| {
                self.waiter_client_name(state, wait_id)
                    .map(<[u8]>::to_vec)
                    .ok_or(WAITER_NAME_UNAVAILABLE)
            })
            .collect()
    }

    fn first_waiter_named(
        &self,
        state: &State,
        wait_ids: impl Iterator<Item = u64>,
        client_name: &[u8],
    ) -> Result<Option<usize>, &'static str> {
        for (index, wait_id) in wait_ids.enumerate() {
            match self.waiter_client_name(state, wait_id) {
                Some(found) if found == client_name => return Ok(Some(index)),
                Some(_) => {}
                None if client_name.is_empty() => {}
                None => return Err(WAITER_NAME_UNAVAILABLE),
            }
        }
        Ok(None)
    }
}

pub(crate) const WAITER_NAME_UNAVAILABLE: &str = "command-line waiter name unavailable";

pub(crate) enum WakeError {
    NotFound(Vec<u8>),
    NameUnavailable(&'static str),
}

/// Parse a `name:target:format` monitor subscription into a
/// [`HookMonitorSpec`].
///
/// `target` is empty for the session, `%N` or `%*` for panes, or `@N` or `@*`
/// for windows. Returns `None` if a `:` separator is missing or `target` is
/// invalid.
///
/// ```
/// use multiplexer_engine::{
///     HookMonitorSpec, MonitorSubject, parse_monitor_subscription,
/// };
///
/// let expected = HookMonitorSpec {
///     name: b"watch".to_vec(),
///     subject: MonitorSubject::Pane(3),
///     template: b"#{pane_title}".to_vec(),
/// };
/// assert_eq!(
///     parse_monitor_subscription(b"watch:%3:#{pane_title}"),
///     Some(expected.clone()),
/// );
/// assert_eq!(expected.to_option_value(), b"watch:%3:#{pane_title}");
/// assert_eq!(parse_monitor_subscription(b"bad"), None);
/// ```
pub fn parse_monitor_subscription(raw: &[u8]) -> Option<HookMonitorSpec> {
    let first_colon = raw.iter().position(|&byte| byte == b':')?;
    let name = &raw[..first_colon];
    let after_first = &raw[first_colon + 1..];
    let second_colon = after_first.iter().position(|&byte| byte == b':')?;
    let target = &after_first[..second_colon];
    let template = &after_first[second_colon + 1..];
    let subject = parse_monitor_subject(target)?;
    Some(HookMonitorSpec {
        name: name.to_vec(),
        subject,
        template: template.to_vec(),
    })
}

fn parse_monitor_subject(target: &[u8]) -> Option<MonitorSubject> {
    if target.is_empty() {
        return Some(MonitorSubject::Session);
    }
    if target == b"%*" {
        return Some(MonitorSubject::AllPanes);
    }
    if target == b"@*" {
        return Some(MonitorSubject::AllWindows);
    }
    if let Some(rest) = target.strip_prefix(b"%") {
        return parse_decimal_prefix(rest).map(MonitorSubject::Pane);
    }
    if let Some(rest) = target.strip_prefix(b"@") {
        return parse_decimal_prefix(rest).map(MonitorSubject::Window);
    }
    None
}

fn parse_decimal_prefix(mut bytes: &[u8]) -> Option<u32> {
    while let Some(&first) = bytes.first() {
        if matches!(first, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
            bytes = &bytes[1..];
        } else {
            break;
        }
    }
    let negative = bytes.first() == Some(&b'-');
    if negative || bytes.first() == Some(&b'+') {
        bytes = &bytes[1..];
    }
    let mut digits = 0_usize;
    let mut value: u64 = 0;
    let limit = u64::try_from(i32::MAX).expect("i32::MAX fits in u64");
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            break;
        }
        digits += 1;
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'));
        if value > limit {
            return None;
        }
    }
    if digits == 0 || (negative && value != 0) {
        return None;
    }
    u32::try_from(value).ok()
}

struct SetupOptionsHost<'a> {
    parse_env: &'a mut ParseEnv,
}

impl OptionsHost for SetupOptionsHost<'_> {
    fn shell_valid(&self, _path: &[u8]) -> bool {
        true
    }

    fn parse_env_mut(&mut self) -> &mut ParseEnv {
        self.parse_env
    }
}

pub(crate) fn apply_option_setup(
    stores: &mut Stores,
    now_ms: u64,
    session: Option<SessionId>,
    window: Option<WindowId>,
    pane: Option<PaneId>,
    arguments: &[&[u8]],
) -> Result<(), Vec<u8>> {
    let outcome = parse_arguments(&ParseContext::empty(), &mut stores.parse_env, arguments);
    let commands = outcome.result.map_err(|diag| diag.message)?;
    let target = OptTarget {
        session: session.map(|id| OptSessionId(id.raw())),
        window: window.map(|id| OptWindowId(id.raw())),
        pane: pane.map(|id| OptPaneId(id.raw())),
    };
    let mut reset_silence = false;
    for command in &commands {
        let mut host = SetupOptionsHost {
            parse_env: &mut stores.parse_env,
        };
        let res = execute_option_cmd(&mut stores.options, command, target, &mut host);
        match res.result {
            OptCommandResult::Ok { .. }
            | OptCommandResult::NotCovered(NotCoveredReason::ArmedHook) => {
                if matches!(
                    command.positionals.first(),
                    Some(CommandValue::Text(name)) if alerts::is_monitor_silence_option_name(name)
                ) {
                    reset_silence = true;
                }
                stores
                    .hooks
                    .prune_unset_options(&stores.options, &mut stores.deadlines);
            }
            OptCommandResult::Error { message } => return Err(message),
            OptCommandResult::NotCovered(reason) => {
                return Err(reason.label().as_bytes().to_vec());
            }
        }
    }
    if reset_silence {
        alerts::reset_all_timers(stores, now_ms);
    }
    Ok(())
}

/// Return `true` if `name` is a built-in hook or a `@`-prefixed user event.
///
/// ```
/// use multiplexer_engine::is_valid_event_name;
///
/// assert!(is_valid_event_name(b"after-new-window"));
/// assert!(is_valid_event_name(b"@custom"));
/// assert!(!is_valid_event_name(b"not-a-hook"));
/// ```
pub fn is_valid_event_name(name: &[u8]) -> bool {
    if is_user_name(name) {
        return true;
    }
    search_builtin(name).is_some_and(|row| row.spec().flags.is_hook())
}

pub(crate) fn try_fast_pane_activity_trees(
    hooks: &mut HookState,
    pane_tree: Option<&OptionTree>,
    win_tree: Option<&OptionTree>,
    global_win: Option<&OptionTree>,
    row: RowId,
    hint: &mut usize,
    now_ms: u64,
) -> bool {
    if !hooks.event_waiters.is_empty() {
        return false;
    }
    if let Some(tree) = pane_tree {
        let entries = tree.entries();
        if !entries.is_empty() && entries.iter().any(|entry| entry.name.row() == Some(row)) {
            return false;
        }
    }
    if let Some(tree) = win_tree {
        let entries = tree.entries();
        if !entries.is_empty() && entries.iter().any(|entry| entry.name.row() == Some(row)) {
            return false;
        }
    }
    let Some(entries) = global_win.map(OptionTree::entries) else {
        return true;
    };
    let entry = if let Some(entry) = entries.get(*hint)
        && entry.name.row() == Some(row)
    {
        entry
    } else if let Ok(idx) = entries.binary_search_by(|e| e.name.as_bytes().cmp(b"pane-activity")) {
        *hint = idx;
        &entries[idx]
    } else {
        return true;
    };
    if !entry.array_items().is_empty() {
        return false;
    }
    let slot = &mut hooks.global_window_fires[hooks.pane_activity_row];
    slot.fires = slot.fires.saturating_add(1);
    slot.last_time_ms = now_ms;
    true
}

pub(crate) fn try_fast_session_hook_trees(
    hooks: &mut HookState,
    session_tree: Option<&OptionTree>,
    global_session: Option<&OptionTree>,
    row: RowId,
    hint: &mut usize,
    now_ms: u64,
) -> bool {
    if !hooks.event_waiters.is_empty() {
        return false;
    }
    if let Some(tree) = session_tree {
        let entries = tree.entries();
        if !entries.is_empty() && entries.iter().any(|entry| entry.name.row() == Some(row)) {
            return false;
        }
    }
    let Some(entries) = global_session.map(OptionTree::entries) else {
        return true;
    };
    let name = row.spec().name;
    let entry = if let Some(entry) = entries.get(*hint)
        && entry.name.row() == Some(row)
    {
        entry
    } else if let Ok(idx) = entries.binary_search_by(|e| e.name.as_bytes().cmp(name)) {
        *hint = idx;
        &entries[idx]
    } else {
        return true;
    };
    if !entry.array_items().is_empty() {
        return false;
    }
    let slot = &mut hooks.global_session_fires[row.index()];
    slot.fires = slot.fires.saturating_add(1);
    slot.last_time_ms = now_ms;
    true
}

pub(crate) fn queue_after_hook_on_wait(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    settled: &SettledCommand,
) -> bool {
    if settled.hook_ctx.no_hooks {
        return false;
    }
    let row = command_row(settled.command.kind);
    if !row.flags.after_hook() {
        return false;
    }
    let insert_client = settled.insert_client();
    let Some(fs) = resolve_command_hook_target(
        &stores.state,
        insert_client.carried(),
        insert_client.caller_pane(&settled.caller),
        &settled.current,
        &settled.target,
    ) else {
        return false;
    };
    let hook_name = prefixed(b"after-", settled.command.name());
    let payload = command_hook_payload(&hook_name, &settled.command, fs);
    enqueue_command_hook(
        stores,
        queue,
        now_ms,
        insert_client,
        &settled.caller,
        settled.event_key,
        &settled.command,
        &payload,
    );
    true
}

pub(crate) fn after_command_ok(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    settled: &SettledCommand,
    output: &mut Output,
) {
    stores.reconcile_events_phase1(now_ms);
    alerts::after_command_events(stores, now_ms);
    let created_session = stores
        .state
        .events()
        .iter()
        .any(|ev| matches!(ev, StateEvent::SessionCreated { .. }));
    if !settled.hook_ctx.no_hooks && !settled.after_hook_fired {
        fire_after_command_hook(
            stores,
            queue,
            now_ms,
            settled.insert_client(),
            &settled.caller,
            settled.event_key,
            &settled.command,
            &settled.current,
            &settled.target,
        );
    }
    let suppress_hooks = settled.hook_ctx.no_hooks && settled.hook_ctx.global_hook;
    let allow_client_attached = settled.command.kind == CommandKind::AttachSession
        || (settled.command.kind == CommandKind::NewSession && !created_session);
    dispatch_pending_state_events(
        stores,
        queue,
        next_request_id,
        now_ms,
        Some(&settled.command),
        suppress_hooks,
        allow_client_attached,
        output,
    );
    if !settled.after_hook_fired {
        fire_command_title_changed_if_needed(stores, queue, now_ms, settled, suppress_hooks);
    }
    flush_auxiliary_events(stores, queue, now_ms, suppress_hooks);
    if matches!(
        settled.command.kind,
        CommandKind::SetOption | CommandKind::SetWindowOption | CommandKind::SetHook
    ) {
        stores
            .hooks
            .prune_unset_options(&stores.options, &mut stores.deadlines);
    }
    stores.reconcile_events_phase3();
}

pub(crate) fn settle_non_command_events(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    allow_client_attached: bool,
    output: &mut Output,
) {
    crate::clients::flush_control_notifications(stores, output, next_request_id);
    if stores.state.has_pending_events() {
        stores.reconcile_events_phase1(now_ms);
        dispatch_pending_state_events(
            stores,
            queue,
            next_request_id,
            now_ms,
            None,
            false,
            allow_client_attached,
            output,
        );
        flush_auxiliary_events(stores, queue, now_ms, false);
        stores.reconcile_events_phase3();
    } else {
        flush_auxiliary_events(stores, queue, now_ms, false);
    }
}

pub(crate) fn flush_auxiliary_events(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    suppress_hooks: bool,
) {
    if stores.modes.has_events() {
        let mut mode_events = Vec::new();
        stores.modes.drain_events(&mut mode_events);
        for event in mode_events {
            dispatch_mode_event(stores, queue, now_ms, event, suppress_hooks);
        }
    }
    if stores.client_store.has_active_events() {
        let mut active_clients = Vec::new();
        stores.client_store.drain_active_events(&mut active_clients);
        for client in active_clients {
            if stores.state.client(client).is_some() {
                dispatch_client_active(stores, queue, now_ms, client, suppress_hooks);
            }
        }
    }
}

pub(crate) fn after_command_error(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    settled: &SettledCommand,
) {
    after_command_error_parts(
        stores,
        queue,
        now_ms,
        settled.queue_client,
        &settled.caller,
        settled.event_key,
        &settled.command,
        &settled.current,
        &settled.target,
        &settled.hook_ctx,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatches command-error hook with caller, key event, and target"
)]
pub(crate) fn after_command_error_parts(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    queue_client: QueueClient,
    caller: &OwnedCaller,
    event_key: KeyCode,
    command: &Command,
    current: &FindState,
    target: &FindState,
    hook_ctx: &QueueHookContext,
) {
    if !hook_ctx.no_hooks {
        let hook_target = resolve_command_hook_target(
            &stores.state,
            queue_client.carried(),
            queue_client.caller_pane(caller),
            current,
            target,
        )
        .unwrap_or_else(FindState::empty);
        if !try_fast_hook_target(stores, b"command-error", &hook_target, false, false, now_ms) {
            let payload = command_hook_payload(b"command-error", command, hook_target);
            enqueue_command_hook(
                stores,
                queue,
                now_ms,
                queue_client,
                caller,
                event_key,
                command,
                &payload,
            );
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "executes a hook directly with cycle detection"
)]
pub(crate) fn run_hook_now(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    queue_client: QueueClient,
    caller: &OwnedCaller,
    event_key: KeyCode,
    target: &FindState,
    parent_ctx: &QueueHookContext,
    name: &[u8],
    output: &mut Output,
) -> Result<(), Vec<u8>> {
    if parent_ctx
        .active_hooks
        .iter()
        .any(|active| active.as_slice() == name)
        || parent_ctx.active_hooks.len() >= HOOK_DEPTH_MAX
    {
        output.push_difference(Difference::new(QUIRK_SET_HOOK_R_CYCLE));
        return Err(prefixed(b"recursive hook: ", name));
    }
    let mut active_hooks = parent_ctx.active_hooks.clone();
    active_hooks.push(name.to_vec());
    let formats = vec![(b"hook".to_vec(), name.to_vec())];
    let child_ctx = QueueHookContext {
        no_hooks: true,
        global_hook: queue_client.connected().is_none(),
        detached_event: false,
        formats,
        active_hooks,
    };
    enqueue_hook(
        stores,
        queue,
        now_ms,
        name,
        target,
        false,
        queue_client,
        caller,
        event_key,
        &child_ctx,
        None,
        false,
        true,
    );
    Ok(())
}

pub(crate) fn fire_pane_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    name: &[u8],
    window: WindowId,
    pane: PaneId,
) {
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(stores, name, &target, false, false, now_ms) {
        return;
    }
    let payload = build_pane_payload(&stores.state, name, window, pane);
    dispatch_event(stores, queue, now_ms, &payload, false, None, false);
}

pub(crate) fn fire_winlink_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    name: &[u8],
    session: SessionId,
    link_index: u32,
    window: WindowId,
) {
    let payload = build_winlink_payload(&stores.state, name, session, link_index, window);
    dispatch_event(stores, queue, now_ms, &payload, false, None, false);
}

pub(crate) fn on_external_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    name: &[u8],
) {
    let target = from_nothing(&stores.state);
    let payload = EventPayload::new(name, target);
    dispatch_event(stores, queue, now_ms, &payload, false, None, false);
}

pub(crate) fn on_user_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    exec_client: QueueClient,
    target: &FindState,
    hook_ctx: &QueueHookContext,
    name: &[u8],
) {
    let mut payload = EventPayload::new(name, *target);
    match exec_client {
        QueueClient::Connected(client_id) | QueueClient::Lent(client_id) => {
            if let Some(c) = stores.state.client(client_id) {
                payload.push_client(b"client", c.name);
            }
        }
        QueueClient::Cli(_) => {
            payload.push_client(b"client", b"client-0");
        }
        QueueClient::None => {}
    }
    push_target_fields(&stores.state, target, &mut payload);
    let suppress_hooks = hook_ctx.no_hooks && hook_ctx.global_hook;
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds client-resized payload with old and new dimensions"
)]
pub(crate) fn on_client_resized(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    client: ClientId,
    old_width: u32,
    old_height: u32,
    width: u32,
    height: u32,
) {
    let mut payload = build_client_payload(&stores.state, b"client-resized", client);
    push_size_fields(&mut payload, old_width, old_height, width, height);
    dispatch_event(stores, queue, now_ms, &payload, false, None, false);
    flush_auxiliary_events(stores, queue, now_ms, false);
}

pub(crate) fn on_pane_title_changed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    pane: PaneId,
    title: &[u8],
) {
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let mut payload =
        build_pane_payload(&stores.state, b"pane-title-changed", pane_snap.window, pane);
    payload.push_raw(b"new_title", title.to_vec());
    dispatch_event(stores, queue, now_ms, &payload, false, None, false);
}

pub(crate) fn on_pane_exited(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    pane: PaneId,
    status: PaneExitStatus,
    output: &mut Output,
) {
    let Some(pane_snap) = stores.state.pane(pane) else {
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Error {
                message: format!("can't find pane: {pane}").into_bytes(),
            },
        });
        return;
    };
    let window = pane_snap.window;
    let mut close_pipe = false;
    if let Some(meta) = stores.pane_meta_mut(pane) {
        meta.dead_status = Some(status);
        if meta.pipe_open {
            meta.pipe_open = false;
            meta.pipe_pid = None;
            close_pipe = true;
        }
    }
    if close_pipe {
        let id = allocate_request_id(next_request_id);
        output.push_request(Request {
            id,
            kind: RequestKind::ClosePanePipe { pane },
        });
    }
    wake_pane_exit_waiters(&mut stores.hooks, pane, Some(status));
    stores.clear_last_pane_meta_mut();
    finish_pane_destroy(
        stores,
        queue,
        next_request_id,
        now_ms,
        window,
        pane,
        status,
        output,
    );
}

pub(crate) fn on_pane_pipe_closed(
    stores: &mut Stores,
    _queue: &mut VecDeque<QueueItem>,
    _next_request_id: &mut u64,
    _now_ms: u64,
    pane: PaneId,
    output: &mut Output,
) {
    if stores.state.pane(pane).is_none() {
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Error {
                message: format!("can't find pane: {pane}").into_bytes(),
            },
        });
        return;
    }
    if let Some(meta) = stores.pane_meta_mut(pane) {
        meta.pipe_open = false;
        meta.pipe_pid = None;
    }
    stores.clear_last_pane_meta_mut();
}

#[expect(
    clippy::too_many_arguments,
    reason = "runs remain-on-exit, pane-died/pane-exited hooks, and pane removal"
)]
fn finish_pane_destroy(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    window: WindowId,
    pane: PaneId,
    status: PaneExitStatus,
    output: &mut Output,
) {
    let retained = should_retain_pane(&stores.options, pane, status);
    if retained && let Some(meta) = stores.pane_meta_mut(pane) {
        meta.dead_time_sec = i64::try_from(now_ms / 1_000).ok();
        meta.cursor.visible = false;
    }
    stores.clear_last_pane_meta_mut();
    let event_name: &[u8] = if retained {
        b"pane-died"
    } else {
        b"pane-exited"
    };
    let exit_payload = build_pane_exit_payload(&stores.state, event_name, window, pane, status);
    dispatch_event(stores, queue, now_ms, &exit_payload, false, None, false);
    if !retained {
        stores.set_defer_pruning(true);
        let mut closed = Vec::new();
        if stores.state.kill_pane(window, pane, &mut closed).is_ok() {
            emit_pane_resize_requests_from_events(&stores.state, next_request_id, output);
            settle_non_command_events(stores, queue, next_request_id, now_ms, false, output);
        }
        stores.set_defer_pruning(false);
    }
}

pub(crate) fn on_deadlines_due(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    due: &[DeadlineEntry],
) -> Vec<(u32, Vec<crate::io::PaneFactQuery>)> {
    let monitor_ids: Vec<u32> = due
        .iter()
        .filter(|entry| entry.tag == DeadlineTag::HookMonitor)
        .map(|entry| entry.target_id)
        .collect();
    let mut needed = Vec::new();
    for monitor_id in monitor_ids {
        if let Err(queries) =
            sample_monitor_by_id_with_facts(stores, queue, now_ms, monitor_id, &[])
        {
            needed.push((monitor_id, queries));
        }
    }
    needed
}

pub(crate) fn wait_channel_list(
    hooks: &HookState,
    state: &State,
    name: &[u8],
) -> Result<Vec<Vec<u8>>, &'static str> {
    let Ok(idx) = hooks.find_channel(name) else {
        return Ok(Vec::new());
    };
    let channel = &hooks.wait_channels[idx];
    hooks.waiter_names(
        state,
        channel.waiters.iter().chain(&channel.lockers).copied(),
    )
}

pub(crate) fn wait_channel_wake(
    hooks: &mut HookState,
    state: &State,
    name: &[u8],
    client_name: &[u8],
) -> Result<(), &'static str> {
    let Ok(idx) = hooks.find_channel(name) else {
        return Ok(());
    };
    let waiters = hooks.wait_channels[idx].waiters.iter().copied();
    let waiter_pos = hooks.first_waiter_named(state, waiters, client_name)?;
    if let Some(pos) = waiter_pos {
        let wait_id = hooks.wait_channels[idx].waiters.remove(pos);
        if hooks.wait_channels[idx].is_empty() {
            hooks.wait_channels.remove(idx);
        }
        hooks.mark_woken(wait_id, WakeOrder::Fifo);
        return Ok(());
    }
    let lockers = hooks.wait_channels[idx].lockers.iter().copied();
    let locker_pos = hooks.first_waiter_named(state, lockers, client_name)?;
    if let Some(pos) = locker_pos {
        let wait_id = hooks.wait_channels[idx].lockers.remove(pos);
        if hooks.wait_channels[idx].is_empty() {
            hooks.wait_channels.remove(idx);
        }
        hooks.mark_woken(wait_id, WakeOrder::Fifo);
    }
    Ok(())
}

pub(crate) fn wait_channel_signal(hooks: &mut HookState, name: &[u8]) -> Result<(), Vec<u8>> {
    let idx = hooks.ensure_channel(name)?;
    if hooks.wait_channels[idx].waiters.is_empty() && !hooks.wait_channels[idx].woken {
        hooks.wait_channels[idx].woken = true;
        return Ok(());
    }
    let waiters = std::mem::take(&mut hooks.wait_channels[idx].waiters);
    if hooks.wait_channels[idx].is_removable() || hooks.wait_channels[idx].is_empty() {
        hooks.wait_channels.remove(idx);
    }
    for wait_id in waiters {
        hooks.mark_woken(wait_id, WakeOrder::ClientList);
    }
    Ok(())
}

pub(crate) fn wait_channel_try_wait(hooks: &mut HookState, name: &[u8]) -> Result<bool, Vec<u8>> {
    let idx = hooks.ensure_channel(name)?;
    if hooks.wait_channels[idx].woken {
        if hooks.wait_channels[idx].is_removable() {
            hooks.wait_channels.remove(idx);
        }
        return Ok(true);
    }
    if hooks.wait_channels[idx].waiters.len() >= WAITERS_PER_CHANNEL_MAX {
        return Err(
            format!("too many waiters on channel (max {WAITERS_PER_CHANNEL_MAX})").into_bytes(),
        );
    }
    Ok(false)
}

pub(crate) fn wait_channel_try_lock(hooks: &mut HookState, name: &[u8]) -> Result<bool, Vec<u8>> {
    let idx = hooks.ensure_channel(name)?;
    if !hooks.wait_channels[idx].locked {
        hooks.wait_channels[idx].locked = true;
        return Ok(true);
    }
    if hooks.wait_channels[idx].lockers.len() >= WAITERS_PER_CHANNEL_MAX {
        return Err(
            format!("too many waiters on channel (max {WAITERS_PER_CHANNEL_MAX})").into_bytes(),
        );
    }
    Ok(false)
}

pub(crate) fn wait_channel_unlock(hooks: &mut HookState, name: &[u8]) -> Result<(), Vec<u8>> {
    let Ok(idx) = hooks.find_channel(name) else {
        return Err(channel_not_locked_error(name));
    };
    if !hooks.wait_channels[idx].locked {
        return Err(channel_not_locked_error(name));
    }
    if hooks.wait_channels[idx].lockers.is_empty() {
        hooks.wait_channels[idx].locked = false;
        if hooks.wait_channels[idx].is_removable() || hooks.wait_channels[idx].is_empty() {
            hooks.wait_channels.remove(idx);
        }
    } else {
        let wait_id = hooks.wait_channels[idx].lockers.remove(0);
        hooks.mark_woken(wait_id, WakeOrder::Fifo);
    }
    Ok(())
}

pub(crate) fn wait_event_list(
    hooks: &HookState,
    state: &State,
    name: &[u8],
) -> Result<Vec<Vec<u8>>, &'static str> {
    let waiting = hooks
        .event_waiters
        .iter()
        .filter(|waiter| waiter.name.as_slice() == name)
        .map(|waiter| waiter.wait_id);
    hooks.waiter_names(state, waiting)
}

pub(crate) fn wait_event_wake(
    hooks: &mut HookState,
    state: &State,
    name: &[u8],
    client_name: &[u8],
) -> Result<(), WakeError> {
    let waiting = hooks
        .event_waiters
        .iter()
        .filter(|waiter| waiter.name.as_slice() == name)
        .map(|waiter| waiter.wait_id);
    let found = hooks
        .first_waiter_named(state, waiting, client_name)
        .map_err(WakeError::NameUnavailable)?;
    let Some(nth) = found else {
        let mut msg = Vec::with_capacity(b"waiter  not found".len() + client_name.len());
        msg.extend_from_slice(b"waiter ");
        msg.extend_from_slice(client_name);
        msg.extend_from_slice(b" not found");
        return Err(WakeError::NotFound(msg));
    };
    let index = hooks
        .event_waiters
        .iter()
        .enumerate()
        .filter(|(_, waiter)| waiter.name.as_slice() == name)
        .map(|(index, _)| index)
        .nth(nth)
        .expect("the matching waiter was counted among the waiters of this event");
    let removed = hooks.event_waiters.remove(index);
    hooks.mark_woken(removed.wait_id, WakeOrder::Fifo);
    Ok(())
}

pub(crate) fn check_event_waiter_capacity(hooks: &HookState) -> Result<(), Vec<u8>> {
    if hooks.event_waiters.len() >= EVENT_WAITERS_MAX {
        return Err(format!("too many event waiters (max {EVENT_WAITERS_MAX})").into_bytes());
    }
    Ok(())
}

pub(crate) struct WaitHolder {
    pub(crate) queue_client: QueueClient,
    pub(crate) environment: Vec<(Vec<u8>, Vec<u8>)>,
}

pub(crate) fn park_command(
    stores: &mut Stores,
    id: Option<CommandId>,
    client: Option<ClientId>,
    holder: WaitHolder,
    hook_ctx: QueueHookContext,
    pending_lines: Vec<Vec<u8>>,
    request: WaitRequest,
    output: &mut Output,
) -> Option<u64> {
    if stores.hooks.parked.len() >= PARKED_WAITS_MAX {
        output.push_difference(Difference::new(DIFF_PARKED_WAITS_MAX));
        output.push_reply(Reply {
            command: id,
            kind: ReplyKind::Error {
                message: format!("too many parked waits (max {PARKED_WAITS_MAX})").into_bytes(),
            },
        });
        return None;
    }
    let wait_id = stores.hooks.allocate_wait_id();
    let register = register_wait_request(&mut stores.hooks, wait_id, request);
    if let Err(message) = register {
        output.push_reply(Reply {
            command: id,
            kind: ReplyKind::Error { message },
        });
        return None;
    }
    stores.hooks.parked.push(ParkedWait {
        wait_id,
        id,
        client,
        holder: holder.queue_client,
        environment: holder.environment,
        hook_ctx,
        pending_lines,
        overflow_error: None,
        overflow_difference: None,
        exit_status: None,
        woken: None,
    });
    Some(wait_id)
}

fn register_wait_request(
    hooks: &mut HookState,
    wait_id: u64,
    request: WaitRequest,
) -> Result<(), Vec<u8>> {
    match request {
        WaitRequest::ChannelWait { name } => hooks.ensure_channel(&name).and_then(|idx| {
            if hooks.wait_channels[idx].waiters.len() >= WAITERS_PER_CHANNEL_MAX {
                return Err(
                    format!("too many waiters on channel (max {WAITERS_PER_CHANNEL_MAX})")
                        .into_bytes(),
                );
            }
            hooks.wait_channels[idx].waiters.push(wait_id);
            Ok(())
        }),
        WaitRequest::ChannelLock { name } => hooks.ensure_channel(&name).and_then(|idx| {
            if hooks.wait_channels[idx].lockers.len() >= WAITERS_PER_CHANNEL_MAX {
                return Err(
                    format!("too many waiters on channel (max {WAITERS_PER_CHANNEL_MAX})")
                        .into_bytes(),
                );
            }
            hooks.wait_channels[idx].lockers.push(wait_id);
            Ok(())
        }),
        WaitRequest::Event {
            name,
            filter,
            verbose,
        } => {
            if hooks.event_waiters.len() >= EVENT_WAITERS_MAX {
                Err(format!("too many event waiters (max {EVENT_WAITERS_MAX})").into_bytes())
            } else {
                hooks.event_waiters.push(EventWaiter {
                    wait_id,
                    name,
                    filter,
                    verbose,
                });
                Ok(())
            }
        }
        WaitRequest::PaneExit { pane, status_mode } => {
            hooks.pane_exit_waiters.push(PaneExitWaiter {
                wait_id,
                pane,
                status_mode,
            });
            Ok(())
        }
    }
}

fn pane_exit_status_code(status: Option<PaneExitStatus>) -> u32 {
    match status {
        Some(PaneExitStatus::Exited(code)) => code.unsigned_abs() & 0xff,
        Some(PaneExitStatus::Signaled(sig)) => 128_u32.saturating_add(sig.unsigned_abs()),
        None => 129,
    }
}

fn wake_pane_exit_waiters(hooks: &mut HookState, pane: PaneId, status: Option<PaneExitStatus>) {
    if !hooks.pane_exit_waiters.iter().any(|w| w.pane == pane) {
        return;
    }
    let waiters = std::mem::take(&mut hooks.pane_exit_waiters);
    let mut kept = Vec::with_capacity(waiters.len());
    let code = pane_exit_status_code(status);
    for waiter in waiters {
        if waiter.pane != pane {
            kept.push(waiter);
            continue;
        }
        if let Some(parked) = hooks
            .parked
            .iter_mut()
            .find(|entry| entry.wait_id == waiter.wait_id)
        {
            if waiter.status_mode == PaneExitStatusMode::Report {
                parked.exit_status = Some(code);
            }
            parked.woken = Some(WakeOrder::Fifo);
        }
    }
    hooks.pane_exit_waiters = kept;
}

pub(crate) fn take_woken_waits(stores: &mut Stores) -> Vec<WokenWait> {
    if !stores.hooks.has_woken_waits() {
        return Vec::new();
    }
    let mut woken_fifo = Vec::new();
    let mut woken_client = Vec::new();
    let mut remaining = Vec::with_capacity(stores.hooks.parked.len());
    for entry in stores.hooks.parked.drain(..) {
        match entry.woken {
            None => remaining.push(entry),
            Some(WakeOrder::Fifo) => woken_fifo.push(entry),
            Some(WakeOrder::ClientList) => woken_client.push(entry),
        }
    }
    stores.hooks.parked = remaining;
    if !woken_client.is_empty() {
        let mut client_order = Vec::new();
        stores.state.collect_clients(&mut client_order);
        crate::small_sort::sort_stable_by_key(&mut woken_client, |entry| {
            entry
                .client
                .and_then(|cid| client_order.iter().position(|&id| id == cid))
                .map_or((0_u8, 0_usize), |pos| (1_u8, pos))
        });
    }
    woken_fifo
        .into_iter()
        .chain(woken_client)
        .map(|entry| WokenWait {
            wait_id: entry.wait_id,
            id: entry.id,
            client: entry.client,
            queue: entry.holder.queue_key(),
            lines: entry.pending_lines,
            error: entry.overflow_error,
            difference: entry.overflow_difference,
            exit_status: entry.exit_status,
        })
        .collect()
}

pub(crate) fn cancel_client_waits(hooks: &mut HookState, client: ClientId) {
    let mut dropped_ids: Vec<u64> = Vec::new();
    let mut kept = Vec::with_capacity(hooks.parked.len());
    for entry in hooks.parked.drain(..) {
        if entry.client == Some(client) {
            dropped_ids.push(entry.wait_id);
        } else {
            kept.push(entry);
        }
    }
    hooks.parked = kept;
    if dropped_ids.is_empty() {
        return;
    }
    hooks
        .event_waiters
        .retain(|waiter| !dropped_ids.contains(&waiter.wait_id));
    hooks
        .pane_exit_waiters
        .retain(|waiter| !dropped_ids.contains(&waiter.wait_id));
    hooks.wait_channels.retain_mut(|ch| {
        ch.waiters.retain(|id| !dropped_ids.contains(id));
        ch.lockers.retain(|id| !dropped_ids.contains(id));
        !ch.is_empty()
    });
}

pub(crate) fn sample_monitor_by_id_with_facts(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    monitor_id: u32,
    resolved_facts: &[(crate::io::PaneFactQuery, crate::io::ResolvedFactValue)],
) -> Result<(), Vec<crate::io::PaneFactQuery>> {
    let Some(pos) = stores
        .hooks
        .monitors
        .iter()
        .position(|entry| entry.id == monitor_id)
    else {
        return Ok(());
    };
    if !monitor_is_live(&stores.state, &stores.options, &stores.hooks.monitors[pos]) {
        let removed = stores.hooks.monitors.remove(pos);
        stores
            .deadlines
            .cancel_matching(DeadlineTag::HookMonitor, removed.id);
        return Ok(());
    }
    let owner = stores.hooks.monitors[pos].owner;
    let spec = stores.hooks.monitors[pos].spec.clone();
    let truth_only = stores.hooks.monitors[pos].truth_only;
    let session = stores.hooks.monitors[pos].session;
    let fallback = stores.hooks.monitors[pos].fallback_target;
    let old_map = std::mem::take(&mut stores.hooks.monitors[pos].previous);
    let (next_map, fired_payloads, fires, missing_queries) = evaluate_monitor_targets(
        stores,
        &spec,
        truth_only,
        session,
        &fallback,
        &old_map,
        resolved_facts,
    );
    if !missing_queries.is_empty() {
        if let Some(entry) = stores
            .hooks
            .monitors
            .iter_mut()
            .find(|entry| entry.id == monitor_id)
        {
            entry.previous = old_map;
        }
        return Err(missing_queries);
    }
    if let Some(entry) = stores
        .hooks
        .monitors
        .iter_mut()
        .find(|entry| entry.id == monitor_id)
    {
        entry.previous = next_map;
        if fires > 0 {
            entry.count.fires = entry.count.fires.saturating_add(fires);
            entry.count.last_time_ms = now_ms;
        }
        entry.due_ms = now_ms.saturating_add(HOOK_MONITOR_INTERVAL_MS);
        let _rearmed = stores
            .deadlines
            .arm(entry.due_ms, DeadlineTag::HookMonitor, entry.id)
            .is_ok();
    }
    for payload in fired_payloads {
        dispatch_event(stores, queue, now_ms, &payload, false, Some(owner), true);
    }
    Ok(())
}

pub(crate) fn rearm_monitor_after_eval_failure(stores: &mut Stores, now_ms: u64, monitor_id: u32) {
    let Some(pos) = stores
        .hooks
        .monitors
        .iter()
        .position(|entry| entry.id == monitor_id)
    else {
        return;
    };
    if !monitor_is_live(&stores.state, &stores.options, &stores.hooks.monitors[pos]) {
        let removed = stores.hooks.monitors.remove(pos);
        stores
            .deadlines
            .cancel_matching(DeadlineTag::HookMonitor, removed.id);
        return;
    }
    let entry = &mut stores.hooks.monitors[pos];
    entry.due_ms = now_ms.saturating_add(HOOK_MONITOR_INTERVAL_MS);
    let _rearmed = stores
        .deadlines
        .arm(entry.due_ms, DeadlineTag::HookMonitor, entry.id)
        .is_ok();
}

pub(crate) fn monitor_exists(stores: &Stores, monitor_id: u32) -> bool {
    stores
        .hooks
        .monitors
        .iter()
        .any(|entry| entry.id == monitor_id)
}

#[expect(
    clippy::type_complexity,
    reason = "returns monitor evaluation state, fired payloads, count, and missing pane facts"
)]
fn evaluate_monitor_targets(
    stores: &Stores,
    spec: &HookMonitorSpec,
    truth_only: bool,
    session: Option<SessionId>,
    fallback: &FindState,
    old_map: &[(MonitorTargetKey, Vec<u8>)],
    resolved_facts: &[(crate::io::PaneFactQuery, crate::io::ResolvedFactValue)],
) -> (
    Vec<(MonitorTargetKey, Vec<u8>)>,
    Vec<EventPayload>,
    u64,
    Vec<crate::io::PaneFactQuery>,
) {
    let targets = monitor_targets(&stores.state, &stores.panes, spec, session, fallback);
    let mut next_map = match spec.subject {
        MonitorSubject::AllPanes | MonitorSubject::AllWindows => Vec::new(),
        MonitorSubject::Session | MonitorSubject::Pane(_) | MonitorSubject::Window(_) => {
            old_map.to_vec()
        }
    };
    let mut fired_payloads = Vec::new();
    let mut fires = 0_u64;
    let mut missing_queries = Vec::new();
    for target in targets {
        let key = monitor_target_key(spec.subject, &target);
        let value = match expand_template_with_facts(
            stores,
            &target,
            &[],
            &spec.template,
            resolved_facts,
        ) {
            Ok(val) => val,
            Err(expand::ExpandError::NeedFacts(queries)) => {
                crate::commands::merge_needed_queries(&mut missing_queries, queries);
                continue;
            }
            Err(_) => continue,
        };
        if !missing_queries.is_empty() {
            continue;
        }
        let old = old_map
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, val)| val.as_slice());
        upsert_monitor_value(&mut next_map, key, value.clone());
        if monitor_changed(truth_only, old, &value) {
            fires += 1;
            fired_payloads.push(build_monitor_payload(
                &stores.state,
                spec,
                target,
                &value,
                old.unwrap_or(&[]),
            ));
        }
    }
    (next_map, fired_payloads, fires, missing_queries)
}

fn try_fast_hook_target(
    stores: &mut Stores,
    name: &[u8],
    target: &FindState,
    preserve_target: bool,
    suppress_hooks: bool,
    now_ms: u64,
) -> bool {
    if !stores.hooks.event_waiters.is_empty() {
        return false;
    }
    if suppress_hooks {
        return true;
    }
    if is_user_name(name) {
        return false;
    }
    let current = if preserve_target {
        *target
    } else {
        recover_target(&stores.state, target)
    };
    let Some((owner, entry)) = lookup_hook_option(&stores.options, &current, name, None) else {
        return true;
    };
    if !entry.array_items().is_empty() {
        return false;
    }
    stores.hooks.record_fire(owner, entry, name, now_ms);
    true
}

fn dispatch_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    payload: &EventPayload,
    suppress_hooks: bool,
    only_owner: Option<Node>,
    expand_text: bool,
) {
    let hook_registered = only_owner.is_some()
        || !payload.name.starts_with(b"@")
        || stores.options.is_user_hook_registered(&payload.name);
    if !suppress_hooks && hook_registered {
        let child_ctx = QueueHookContext {
            no_hooks: true,
            global_hook: true,
            detached_event: true,
            formats: payload.hook_formats(),
            active_hooks: Vec::new(),
        };
        enqueue_hook(
            stores,
            queue,
            now_ms,
            &payload.name,
            &payload.target,
            payload.preserve_target,
            QueueClient::None,
            &OwnedCaller::default(),
            KeyCode::NONE,
            &child_ctx,
            only_owner,
            expand_text,
            false,
        );
    }
    notify_event_waiters(stores, payload);
}

#[expect(
    clippy::too_many_arguments,
    reason = "resolves and enqueues hook commands into the command queue"
)]
fn enqueue_hook(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    name: &[u8],
    target: &FindState,
    preserve_target: bool,
    anchor_client: QueueClient,
    caller: &OwnedCaller,
    event_key: KeyCode,
    child_ctx: &QueueHookContext,
    only_owner: Option<Node>,
    expand_text: bool,
    insert_front: bool,
) {
    let current = if preserve_target {
        *target
    } else {
        recover_target(&stores.state, target)
    };
    let Some((owner, entry)) = lookup_hook_option(&stores.options, &current, name, only_owner)
    else {
        return;
    };
    let extracted = extract_hook_commands(
        stores,
        &current,
        &child_ctx.formats,
        name,
        entry,
        expand_text,
    );
    stores.hooks.record_fire(owner, entry, name, now_ms);
    let total_commands: usize = extracted.iter().map(Vec::len).sum();
    if total_commands == 0 {
        return;
    }
    let queue_limit = stores.state.limits().queue_depth as usize;
    if queue.len().saturating_add(total_commands) > queue_limit {
        stores.hooks.dropped_hooks = stores.hooks.dropped_hooks.saturating_add(1);
        return;
    }
    let batch_id = stores.hooks.allocate_stage_batch();
    let item_client = if insert_front {
        anchor_client
    } else {
        QueueClient::None
    };
    let item_caller = if insert_front {
        caller.clone()
    } else {
        OwnedCaller::default()
    };
    let item_event_key = if insert_front {
        event_key
    } else {
        KeyCode::NONE
    };
    for commands in extracted {
        let shared_current = SharedCurrent::new(current);
        let mut group_map: Vec<(u32, u32)> = Vec::new();
        for command in commands {
            let group = map_stage_group(&mut stores.hooks, &mut group_map, command.group);
            queue.push_back(QueueItem {
                id: None,
                group,
                queue_client: item_client,
                source: CommandSource::Other,
                body: QueueItemBody::Boxed(Box::new(QueueBody::Command {
                    command,
                    caller: item_caller.clone(),
                    current: shared_current.clone(),
                    event_key: item_event_key,
                    mouse_event: None,
                    hook_ctx: Box::new(child_ctx.clone()),
                    source_file: None,
                    parse_verbose: false,
                    front_insert: insert_front,
                    stage_batch: batch_id,
                })),
            });
        }
    }
}

fn map_stage_group(hooks: &mut HookState, group_map: &mut Vec<(u32, u32)>, raw: u32) -> u32 {
    if let Some(&(_, mapped)) = group_map.iter().find(|&&(r, _)| r == raw) {
        return mapped;
    }
    let fresh = hooks.allocate_stage_group();
    group_map.push((raw, fresh));
    fresh
}

fn extract_hook_commands(
    stores: &Stores,
    current: &FindState,
    formats: &[(Vec<u8>, Vec<u8>)],
    name: &[u8],
    entry: &OptionEntry,
    expand_text: bool,
) -> Vec<Vec<Command>> {
    if is_user_name(name) {
        let OptionValue::Scalar(ScalarValue::String(raw)) = &entry.value else {
            return Vec::new();
        };
        let text = if expand_text {
            match expand_template(stores, current, formats, raw) {
                Ok(expanded) => expanded,
                Err(_) => return Vec::new(),
            }
        } else {
            raw.clone()
        };
        let mut parse_env = stores.parse_env.clone();
        let parsed = parse_string(&ParseContext::empty(), &mut parse_env, &text)
            .result
            .unwrap_or_default();
        return if parsed.is_empty() {
            Vec::new()
        } else {
            vec![parsed]
        };
    }
    let mut items: Vec<(&ArrayKey, &ScalarValue)> = entry
        .array_items()
        .iter()
        .map(|item| (&item.key, &item.value))
        .collect();
    crate::small_sort::sort_stable_by_key(&mut items, |&(left, _)| left);
    let mut out = Vec::new();
    let mut parse_env = stores.parse_env.clone();
    for (_, value) in items {
        match value {
            ScalarValue::Command(commands) if !expand_text => {
                if !commands.is_empty() {
                    out.push(commands.clone());
                }
            }
            ScalarValue::Command(commands) => {
                let raw = print_list(commands);
                if let Ok(expanded) = expand_template(stores, current, formats, &raw)
                    && let Ok(parsed) =
                        parse_string(&ParseContext::empty(), &mut parse_env, &expanded).result
                    && !parsed.is_empty()
                {
                    out.push(parsed);
                }
            }
            ScalarValue::String(raw) => {
                let text = if expand_text {
                    match expand_template(stores, current, formats, raw) {
                        Ok(expanded) => expanded,
                        Err(_) => continue,
                    }
                } else {
                    raw.clone()
                };
                if let Ok(parsed) =
                    parse_string(&ParseContext::empty(), &mut parse_env, &text).result
                    && !parsed.is_empty()
                {
                    out.push(parsed);
                }
            }
            _ => {}
        }
    }
    out
}

fn notify_event_waiters(stores: &mut Stores, payload: &EventPayload) {
    if !stores
        .hooks
        .event_waiters
        .iter()
        .any(|waiter| waiter.name.as_slice() == payload.name.as_slice())
    {
        return;
    }
    let waiters = std::mem::take(&mut stores.hooks.event_waiters);
    let mut kept = Vec::with_capacity(waiters.len());
    let verbose_lines = payload.verbose_lines();
    let event_formats = payload.event_formats();
    for waiter in waiters {
        if waiter.name.as_slice() != payload.name.as_slice() {
            kept.push(waiter);
            continue;
        }
        let mut overflowed = false;
        if waiter.verbose
            && let Some(parked) = stores
                .hooks
                .parked
                .iter_mut()
                .find(|entry| entry.wait_id == waiter.wait_id)
        {
            if parked
                .pending_lines
                .len()
                .saturating_add(verbose_lines.len())
                > WAIT_VERBOSE_LINES_MAX
            {
                parked.overflow_error = Some(
                    format!("too many verbose wait lines (max {WAIT_VERBOSE_LINES_MAX})")
                        .into_bytes(),
                );
                parked.overflow_difference = Some(DIFF_WAIT_VERBOSE_LINES_MAX);
                parked.woken = Some(WakeOrder::Fifo);
                overflowed = true;
            } else {
                parked.pending_lines.extend(verbose_lines.iter().cloned());
            }
        }
        if overflowed {
            continue;
        }
        let matched = match &waiter.filter {
            None => true,
            Some(template) => {
                eval_event_filter(stores, waiter.wait_id, payload, &event_formats, template)
            }
        };
        if matched {
            stores.hooks.mark_woken(waiter.wait_id, WakeOrder::Fifo);
        } else {
            kept.push(waiter);
        }
    }
    stores.hooks.event_waiters = kept;
}

fn eval_event_filter(
    stores: &Stores,
    wait_id: u64,
    payload: &EventPayload,
    event_formats: &[(Vec<u8>, Vec<u8>)],
    template: &[u8],
) -> bool {
    let mut locals = vec![(b"command".to_vec(), b"wait-for".to_vec())];
    let mut client = None;
    let mut refs = stores.store_refs();
    if let Some(parked) = stores
        .hooks
        .parked
        .iter()
        .find(|entry| entry.wait_id == wait_id)
    {
        client = parked.client;
        refs.caller_environment = &parked.environment;
        locals.extend(parked.hook_ctx.formats.iter().cloned());
    }
    locals.extend(event_formats.iter().cloned());
    let format_target = FormatTarget::from_find_state(&stores.state, &payload.target, client)
        .with_extra_formats(&locals);
    let mut out = Vec::new();
    let flags = multiplexer_format::Flags {
        no_jobs: true,
        ..multiplexer_format::Flags::PLAIN
    };
    match stores.format.borrow_mut().expand_into_with_flags(
        template,
        refs,
        format_target,
        &[],
        &[],
        flags,
        stores.now_ms,
        &mut out,
    ) {
        Ok(_) => format_is_true(&out),
        Err(_) => false,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatches automatic and manual after-* command hooks"
)]
fn fire_after_command_hook(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    queue_client: QueueClient,
    caller: &OwnedCaller,
    event_key: KeyCode,
    command: &Command,
    current: &FindState,
    target: &FindState,
) {
    let mut name_buf = [0_u8; AFTER_HOOK_NAME_BUF_MAX];
    let (hook_name, hook_target): (&[u8], FindState) =
        if let Some((name, fs)) = manual_after_hook(&stores.state, command, current, target) {
            (name, fs)
        } else if command_row(command.kind).flags.after_hook() {
            let Some(fs) = resolve_command_hook_target(
                &stores.state,
                queue_client.carried(),
                queue_client.caller_pane(caller),
                current,
                target,
            ) else {
                return;
            };
            let Some(name) = format_after_hook_name(command.name(), &mut name_buf) else {
                return;
            };
            (name, fs)
        } else {
            return;
        };
    if try_fast_hook_target(stores, hook_name, &hook_target, false, false, now_ms) {
        return;
    }
    let payload = command_hook_payload(hook_name, command, hook_target);
    enqueue_command_hook(
        stores,
        queue,
        now_ms,
        queue_client,
        caller,
        event_key,
        command,
        &payload,
    );
}

fn format_after_hook_name<'a>(
    cmd_name: &[u8],
    buf: &'a mut [u8; AFTER_HOOK_NAME_BUF_MAX],
) -> Option<&'a [u8]> {
    let prefix = b"after-";
    let total = prefix.len().checked_add(cmd_name.len())?;
    if total > buf.len() {
        return None;
    }
    buf[..prefix.len()].copy_from_slice(prefix);
    buf[prefix.len()..total].copy_from_slice(cmd_name);
    Some(&buf[..total])
}

#[expect(
    clippy::too_many_arguments,
    reason = "enqueues a command hook with caller, key event, and payload"
)]
fn enqueue_command_hook(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    queue_client: QueueClient,
    caller: &OwnedCaller,
    event_key: KeyCode,
    command: &Command,
    payload: &EventPayload,
) {
    let mut formats = vec![(b"command".to_vec(), command.name().to_vec())];
    formats.extend(payload.hook_formats());
    let child_ctx = QueueHookContext {
        no_hooks: true,
        global_hook: queue_client.connected().is_none(),
        detached_event: false,
        formats,
        active_hooks: Vec::new(),
    };
    enqueue_hook(
        stores,
        queue,
        now_ms,
        &payload.name,
        &payload.target,
        false,
        queue_client,
        caller,
        event_key,
        &child_ctx,
        None,
        false,
        true,
    );
    notify_event_waiters(stores, payload);
}

fn manual_after_hook(
    state: &State,
    command: &Command,
    current: &FindState,
    target: &FindState,
) -> Option<(&'static [u8], FindState)> {
    let events = state.events();
    match command.kind {
        CommandKind::NewSession => {
            let created = events.iter().find_map(|ev| match *ev {
                StateEvent::SessionCreated { session } => Some(session),
                _ => None,
            })?;
            Some((b"after-new-session", from_session(state, created)))
        }
        CommandKind::NewWindow => {
            let created = events.iter().find_map(|ev| match *ev {
                StateEvent::WindowCreated { window, .. } => Some(window),
                _ => None,
            })?;
            let sid = target.session?;
            let index = events.iter().find_map(|ev| match *ev {
                StateEvent::WindowLinked {
                    session,
                    index,
                    window,
                    ..
                } if session == sid && window == created => Some(index),
                _ => None,
            })?;
            Some((b"after-new-window", from_link(state, sid, index, created)))
        }
        CommandKind::SplitWindow | CommandKind::NewPane => {
            let (win, created) = events.iter().find_map(|ev| match *ev {
                StateEvent::PaneCreated {
                    window,
                    pane,
                    respawn: false,
                } => Some((window, pane)),
                _ => None,
            })?;
            let fs = if target.window == Some(win) {
                let mut next = *target;
                next.pane = Some(created);
                next
            } else {
                from_pane(state, created)
            };
            Some((b"after-split-window", fs))
        }
        CommandKind::SelectPane => {
            manual_after_select_pane(state, command, current, target, events)
        }
        CommandKind::SelectWindow
        | CommandKind::NextWindow
        | CommandKind::PreviousWindow
        | CommandKind::LastWindow => {
            target.session?;
            let fs = if !current.is_empty() && find::valid_state(state, current) {
                *current
            } else {
                from_nothing(state)
            };
            Some((b"after-select-window", fs))
        }
        _ => None,
    }
}

fn manual_after_select_pane(
    state: &State,
    command: &Command,
    current: &FindState,
    target: &FindState,
    events: &[StateEvent],
) -> Option<(&'static [u8], FindState)> {
    if cmd_has_flag(command, b'l')
        || cmd_has_flag(command, b'm')
        || cmd_has_flag(command, b'M')
        || cmd_has_flag(command, b'g')
        || cmd_has_flag(command, b'e')
        || cmd_has_flag(command, b'd')
        || cmd_has_flag(command, b'T')
    {
        return None;
    }
    let (win, new_pane) = events.iter().find_map(|ev| match *ev {
        StateEvent::WindowPaneChanged {
            window, new_pane, ..
        } => Some((window, new_pane)),
        _ => None,
    })?;
    let fs = if !current.is_empty() && find::valid_state(state, current) {
        *current
    } else if target.window == Some(win) {
        let mut next = *target;
        next.pane = Some(new_pane);
        next
    } else {
        from_pane(state, new_pane)
    };
    Some((b"after-select-pane", fs))
}

fn command_hook_payload(name: &[u8], command: &Command, target: FindState) -> EventPayload {
    let mut payload = EventPayload::new(name, target);
    let printed = print_command(command);
    let arguments = printed
        .strip_prefix(command.name())
        .and_then(|rest| rest.strip_prefix(b" "))
        .unwrap_or(&[])
        .to_vec();
    payload.push_raw(b"arguments", arguments);
    for (index, arg) in command.positionals.iter().enumerate() {
        let key = format!("argument_{index}").into_bytes();
        let value = match arg {
            CommandValue::Text(bytes) => bytes.clone(),
            CommandValue::Block(commands) => print_list(commands),
        };
        payload.push_raw(&key, value);
    }
    for entry in &command.flags {
        let flag_char = char::from(entry.flag);
        let key = format!("flag_{flag_char}").into_bytes();
        let value = entry
            .values
            .last()
            .cloned()
            .unwrap_or_else(|| b"1".to_vec());
        payload.push_raw(&key, value);
        for (idx, item) in entry.values.iter().enumerate() {
            let indexed_key = format!("flag_{flag_char}_{idx}").into_bytes();
            payload.push_raw(&indexed_key, item.clone());
        }
    }
    payload
}

#[expect(
    clippy::too_many_arguments,
    reason = "drains recorded state events in order into hooks and alert checks"
)]
fn dispatch_pending_state_events(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    command: Option<&Command>,
    suppress_hooks: bool,
    allow_client_attached: bool,
    output: &mut Output,
) {
    let total = stores.state.events().len();
    for idx in 0..total {
        let event = stores.state.events()[idx];
        dispatch_state_event(
            stores,
            queue,
            next_request_id,
            now_ms,
            event,
            command,
            suppress_hooks,
            allow_client_attached,
            output,
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatches one recorded state event into hooks, alerts, or wait cleanup"
)]
fn dispatch_state_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    event: StateEvent,
    command: Option<&Command>,
    suppress_hooks: bool,
    allow_client_attached: bool,
    output: &mut Output,
) {
    match event {
        StateEvent::PaneCreated { .. }
        | StateEvent::PaneResized { .. }
        | StateEvent::PaneMoved { .. }
        | StateEvent::MarkedPaneChanged { .. } => {
            dispatch_pane_state_event(stores, queue, now_ms, event, command, suppress_hooks);
        }
        StateEvent::WindowCreated { .. }
        | StateEvent::WindowClosed { .. }
        | StateEvent::WindowRenamed { .. }
        | StateEvent::WindowResized { .. }
        | StateEvent::WindowLayoutChanged { .. }
        | StateEvent::WindowPaneChanged { .. }
        | StateEvent::WindowZoomed { .. }
        | StateEvent::WindowUnzoomed { .. }
        | StateEvent::WindowLinked { .. }
        | StateEvent::WindowUnlinked { .. } => {
            dispatch_window_state_event(stores, queue, now_ms, event, suppress_hooks);
        }
        StateEvent::SessionCreated { .. }
        | StateEvent::SessionClosed { .. }
        | StateEvent::SessionRenamed { .. }
        | StateEvent::SessionAddedToGroup { .. }
        | StateEvent::SessionRemovedFromGroup { .. }
        | StateEvent::SessionWindowChanged { .. } => {
            dispatch_session_state_event(stores, queue, now_ms, event, suppress_hooks);
        }
        StateEvent::ClientConnected { .. }
        | StateEvent::ClientSessionChanged { .. }
        | StateEvent::ClientDisconnected { .. } => {
            dispatch_client_state_event(
                stores,
                queue,
                next_request_id,
                now_ms,
                event,
                suppress_hooks,
                allow_client_attached,
                output,
            );
        }
        StateEvent::PaneClosed { pane, .. } => {
            wake_pane_exit_waiters(&mut stores.hooks, pane, None);
        }
        StateEvent::LinkReindexed { .. }
        | StateEvent::LinksSwapped { .. }
        | StateEvent::ClientSessionCleared { .. }
        | StateEvent::SessionAlertsCleared { .. }
        | StateEvent::WindowAlertsCleared { .. }
        | StateEvent::GroupDuplicateLinkDropped { .. } => {}
    }
}

fn dispatch_pane_state_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    event: StateEvent,
    command: Option<&Command>,
    suppress_hooks: bool,
) {
    match event {
        StateEvent::PaneCreated {
            window,
            pane,
            respawn,
        } => dispatch_pane_created(
            stores,
            queue,
            now_ms,
            window,
            pane,
            respawn,
            command,
            suppress_hooks,
        ),
        StateEvent::PaneResized {
            window,
            pane,
            old_width,
            old_height,
            width,
            height,
        } => {
            let Some(((old_width, old_height), (width, height))) = crate::view::shown_resize(
                stores,
                window,
                pane,
                (old_width, old_height),
                (width, height),
            ) else {
                return;
            };
            let target = from_pane(&stores.state, pane);
            if !try_fast_hook_target(
                stores,
                b"pane-resized",
                &target,
                false,
                suppress_hooks,
                now_ms,
            ) {
                let mut payload = build_pane_payload(&stores.state, b"pane-resized", window, pane);
                push_size_fields(&mut payload, old_width, old_height, width, height);
                dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
            }
        }
        StateEvent::PaneMoved {
            pane,
            old_window,
            old_window_name,
            old_window_index,
            new_window,
            new_window_index,
        } => dispatch_pane_moved(
            stores,
            queue,
            now_ms,
            pane,
            old_window,
            old_window_name,
            old_window_index,
            new_window,
            new_window_index,
            suppress_hooks,
        ),
        StateEvent::MarkedPaneChanged { change } => {
            dispatch_marked_pane_changed(stores, queue, now_ms, change, suppress_hooks);
        }
        _ => {}
    }
}

fn dispatch_window_state_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    event: StateEvent,
    suppress_hooks: bool,
) {
    if let Some((name, window)) = simple_window_event(event) {
        dispatch_simple_window_event(stores, queue, now_ms, name, window, suppress_hooks);
        return;
    }
    match event {
        StateEvent::WindowCreated { window, name } => {
            dispatch_window_created(stores, queue, now_ms, window, name, suppress_hooks);
        }
        StateEvent::WindowClosed { window, name } => {
            dispatch_window_closed(stores, queue, now_ms, window, name, suppress_hooks);
        }
        StateEvent::WindowRenamed { window, old_name } => {
            dispatch_window_renamed(stores, queue, now_ms, window, old_name, suppress_hooks);
        }
        StateEvent::WindowResized {
            window,
            old_width,
            old_height,
            width,
            height,
        } => dispatch_window_resized(
            stores,
            queue,
            now_ms,
            window,
            old_width,
            old_height,
            width,
            height,
            suppress_hooks,
        ),
        StateEvent::WindowPaneChanged {
            window,
            old_pane,
            new_pane,
        } => {
            if focus_events_enabled(&stores.options) {
                update_pane_focus(stores, queue, now_ms, old_pane, suppress_hooks);
                update_pane_focus(stores, queue, now_ms, new_pane, suppress_hooks);
            }
            dispatch_window_pane_changed(
                stores,
                queue,
                now_ms,
                window,
                old_pane,
                new_pane,
                suppress_hooks,
            );
        }
        StateEvent::WindowLinked { .. } | StateEvent::WindowUnlinked { .. } => {
            dispatch_window_link_event(stores, queue, now_ms, event, suppress_hooks);
        }
        _ => {}
    }
}

fn dispatch_window_link_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    event: StateEvent,
    suppress_hooks: bool,
) {
    match event {
        StateEvent::WindowLinked {
            session,
            index,
            window,
            ..
        } => dispatch_window_linked(
            stores,
            queue,
            now_ms,
            session,
            index,
            window,
            suppress_hooks,
        ),
        StateEvent::WindowUnlinked {
            session,
            session_name,
            index,
            window,
            window_name,
            active_pane,
            session_closing,
            ..
        } => dispatch_window_unlinked(
            stores,
            queue,
            now_ms,
            session,
            session_name,
            index,
            window,
            window_name,
            active_pane,
            session_closing,
            suppress_hooks,
        ),
        _ => {}
    }
}

const fn simple_window_event(event: StateEvent) -> Option<(&'static [u8], WindowId)> {
    match event {
        StateEvent::WindowLayoutChanged { window } => Some((b"window-layout-changed", window)),
        StateEvent::WindowZoomed { window } => Some((b"window-zoomed", window)),
        StateEvent::WindowUnzoomed { window } => Some((b"window-unzoomed", window)),
        _ => None,
    }
}

fn dispatch_window_created(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    window: WindowId,
    name: EventBytes,
    suppress_hooks: bool,
) {
    let target = from_window(&stores.state, window);
    if try_fast_hook_target(
        stores,
        b"window-created",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = EventPayload::new(b"window-created", target);
    let window_name = stores
        .state
        .window(window)
        .map_or_else(|| stores.state.event_bytes(name), |w| w.name);
    payload.push_window(b"window", window, window_name);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_window_closed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    window: WindowId,
    name: EventBytes,
    suppress_hooks: bool,
) {
    let target = FindState::empty();
    if try_fast_hook_target(
        stores,
        b"window-closed",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = EventPayload::new(b"window-closed", target);
    payload.push_window(b"window", window, stores.state.event_bytes(name));
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds window-resized payload from old and new dimensions"
)]
fn dispatch_window_resized(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    window: WindowId,
    old_width: u32,
    old_height: u32,
    width: u32,
    height: u32,
    suppress_hooks: bool,
) {
    let target = from_window(&stores.state, window);
    if try_fast_hook_target(
        stores,
        b"window-resized",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = build_window_payload(&stores.state, b"window-resized", window);
    push_size_fields(&mut payload, old_width, old_height, width, height);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_window_linked(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    session: SessionId,
    index: u32,
    window: WindowId,
    suppress_hooks: bool,
) {
    let target = from_link(&stores.state, session, index, window);
    if try_fast_hook_target(
        stores,
        b"window-linked",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let payload = build_winlink_payload(&stores.state, b"window-linked", session, index, window);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_window_renamed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    window: WindowId,
    old_name: EventBytes,
    suppress_hooks: bool,
) {
    let target = from_window(&stores.state, window);
    if try_fast_hook_target(
        stores,
        b"window-renamed",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = build_window_payload(&stores.state, b"window-renamed", window);
    payload.push_raw(b"old_name", stores.state.event_bytes(old_name).to_vec());
    if let Some(new_w) = stores.state.window(window) {
        payload.push_raw(b"new_name", new_w.name.to_vec());
    }
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_window_pane_changed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    window: WindowId,
    old_pane: PaneId,
    new_pane: PaneId,
    suppress_hooks: bool,
) {
    let target = from_pane(&stores.state, new_pane);
    if try_fast_hook_target(
        stores,
        b"window-pane-changed",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = build_pane_payload(&stores.state, b"window-pane-changed", window, new_pane);
    payload.push_pane(b"new_pane", new_pane);
    payload.push_pane(b"old_pane", old_pane);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_session_state_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    event: StateEvent,
    suppress_hooks: bool,
) {
    match event {
        StateEvent::SessionCreated { session } => {
            dispatch_session_created(stores, queue, now_ms, session, suppress_hooks);
        }
        StateEvent::SessionClosed { session, name } => {
            dispatch_session_closed(stores, queue, now_ms, session, name, suppress_hooks);
        }
        StateEvent::SessionRenamed { session, old_name } => {
            dispatch_session_renamed(stores, queue, now_ms, session, old_name, suppress_hooks);
        }
        StateEvent::SessionAddedToGroup {
            session,
            group,
            group_size,
        } => dispatch_session_added_to_group(
            stores,
            queue,
            now_ms,
            session,
            group,
            group_size,
            suppress_hooks,
        ),
        StateEvent::SessionRemovedFromGroup {
            session,
            group,
            group_size,
            session_closing,
        } => dispatch_session_removed_from_group(
            stores,
            queue,
            now_ms,
            session,
            group,
            group_size,
            session_closing,
            suppress_hooks,
        ),
        StateEvent::SessionWindowChanged {
            session,
            old_index,
            old_window,
            old_window_name,
            new_index,
            new_window,
            ..
        } => {
            if focus_events_enabled(&stores.options) {
                update_window_focus(stores, queue, now_ms, old_window, suppress_hooks);
                update_window_focus(stores, queue, now_ms, new_window, suppress_hooks);
            }
            dispatch_session_window_changed(
                stores,
                queue,
                now_ms,
                session,
                old_index,
                old_window,
                old_window_name,
                new_index,
                new_window,
                suppress_hooks,
            );
        }
        _ => {}
    }
}

fn dispatch_session_created(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    session: SessionId,
    suppress_hooks: bool,
) {
    let target = from_session(&stores.state, session);
    if try_fast_hook_target(
        stores,
        b"session-created",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let payload = build_session_payload(&stores.state, b"session-created", session);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_session_closed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    session: SessionId,
    name: EventBytes,
    suppress_hooks: bool,
) {
    let target = FindState::empty();
    if try_fast_hook_target(
        stores,
        b"session-closed",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = EventPayload::new(b"session-closed", target);
    payload.push_session(b"session", session, stores.state.event_bytes(name));
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_session_renamed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    session: SessionId,
    old_name: EventBytes,
    suppress_hooks: bool,
) {
    let target = from_session(&stores.state, session);
    if try_fast_hook_target(
        stores,
        b"session-renamed",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = build_session_payload(&stores.state, b"session-renamed", session);
    payload.push_raw(b"old_name", stores.state.event_bytes(old_name).to_vec());
    if let Some(s) = stores.state.session(session) {
        payload.push_raw(b"new_name", s.name.to_vec());
    }
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_session_added_to_group(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    session: SessionId,
    group: EventBytes,
    group_size: u32,
    suppress_hooks: bool,
) {
    let target = from_session(&stores.state, session);
    if try_fast_hook_target(
        stores,
        b"session-added-to-group",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = build_session_payload(&stores.state, b"session-added-to-group", session);
    payload.push_raw(b"group", stores.state.event_bytes(group).to_vec());
    payload.push_raw(b"group_size", format!("{group_size}").into_bytes());
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatches client lifecycle state events"
)]
fn dispatch_client_state_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    event: StateEvent,
    suppress_hooks: bool,
    allow_client_attached: bool,
    output: &mut Output,
) {
    match event {
        StateEvent::ClientConnected { client } => {
            if let Some(sid) = stores.state.client(client).and_then(|c| c.session) {
                update_session_current_focus(stores, queue, now_ms, sid, suppress_hooks);
            }
            if stores.was_terminal_or_control_client(client) {
                let target = find::from_client(&stores.state, Some(client), FindFlags::NONE)
                    .unwrap_or_else(FindState::empty);
                if !try_fast_hook_target(
                    stores,
                    b"client-created",
                    &target,
                    false,
                    suppress_hooks,
                    now_ms,
                ) {
                    let payload = build_client_payload(&stores.state, b"client-created", client);
                    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
                }
            }
        }
        StateEvent::ClientSessionChanged {
            client,
            old_session,
            new_session,
        } => {
            if let Some(old_sid) = old_session {
                update_session_current_focus(stores, queue, now_ms, old_sid, suppress_hooks);
            }
            update_session_current_focus(stores, queue, now_ms, new_session, suppress_hooks);
            dispatch_client_session_changed(
                stores,
                queue,
                next_request_id,
                now_ms,
                client,
                old_session,
                new_session,
                suppress_hooks,
                allow_client_attached,
                output,
            );
        }
        StateEvent::ClientDisconnected {
            client,
            name,
            prior,
        } => {
            crate::clients::close_client_popup_on_exit(stores, output, next_request_id, client);
            if let Some(wid) = prior.to_find_state().window {
                update_window_focus(stores, queue, now_ms, wid, suppress_hooks);
            }
            dispatch_client_disconnected(
                stores,
                queue,
                now_ms,
                client,
                name,
                prior,
                suppress_hooks,
            );
        }
        _ => {}
    }
}

fn dispatch_simple_window_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    name: &[u8],
    window: WindowId,
    suppress_hooks: bool,
) {
    let target = from_window(&stores.state, window);
    if try_fast_hook_target(stores, name, &target, false, suppress_hooks, now_ms) {
        return;
    }
    let payload = build_window_payload(&stores.state, name, window);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds and dispatches pane-created payload with command and respawn flags"
)]
fn dispatch_pane_created(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    window: WindowId,
    pane: PaneId,
    respawn: bool,
    command: Option<&Command>,
    suppress_hooks: bool,
) {
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(
        stores,
        b"pane-created",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let payload = build_pane_created_payload(stores, window, pane, respawn, command);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds and dispatches pane-moved event payload"
)]
fn dispatch_pane_moved(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    pane: PaneId,
    old_window: WindowId,
    old_window_name: EventBytes,
    old_window_index: Option<u32>,
    new_window: WindowId,
    new_window_index: Option<u32>,
    suppress_hooks: bool,
) {
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(
        stores,
        b"pane-moved",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = EventPayload::new(b"pane-moved", target);
    payload.push_pane(b"pane", pane);
    if let Some(w) = stores.state.window(new_window) {
        payload.push_window(b"window", new_window, w.name);
        payload.push_window(b"new_window", new_window, w.name);
    }
    payload.push_window(
        b"old_window",
        old_window,
        stores.state.event_bytes(old_window_name),
    );
    if let Some(old_idx) = old_window_index {
        payload.push_raw(b"old_window_index", format!("{old_idx}").into_bytes());
    }
    if let Some(new_idx) = new_window_index {
        payload.push_raw(b"window_index", format!("{new_idx}").into_bytes());
        payload.push_raw(b"new_window_index", format!("{new_idx}").into_bytes());
    }
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds window-unlinked payload preserving pre-removal target for live sessions"
)]
fn dispatch_window_unlinked(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    session: SessionId,
    session_name: EventBytes,
    index: u32,
    window: WindowId,
    window_name: EventBytes,
    active_pane: PaneId,
    session_closing: bool,
    suppress_hooks: bool,
) {
    let (target, preserve_target) = if session_closing {
        (FindState::empty(), false)
    } else {
        (
            FindState {
                session: Some(session),
                link: Some(LinkRef { session, index }),
                window: Some(window),
                pane: Some(active_pane),
                index: i32::try_from(index).unwrap_or(-1),
            },
            true,
        )
    };
    if try_fast_hook_target(
        stores,
        b"window-unlinked",
        &target,
        preserve_target,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = EventPayload::new(b"window-unlinked", target);
    payload.preserve_target = preserve_target;
    payload.push_session(b"session", session, stores.state.event_bytes(session_name));
    payload.push_window(b"window", window, stores.state.event_bytes(window_name));
    payload.push_raw(b"window_index", format!("{index}").into_bytes());
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds session-removed-from-group payload for live or closing sessions"
)]
fn dispatch_session_removed_from_group(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    session: SessionId,
    group: EventBytes,
    group_size: u32,
    session_closing: bool,
    suppress_hooks: bool,
) {
    let target = if session_closing {
        FindState::empty()
    } else {
        from_session(&stores.state, session)
    };
    if try_fast_hook_target(
        stores,
        b"session-removed-from-group",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = EventPayload::new(b"session-removed-from-group", target);
    let session_name = session_name_from_state_or_events(&stores.state, session);
    payload.push_session(b"session", session, session_name);
    payload.push_raw(b"group", stores.state.event_bytes(group).to_vec());
    payload.push_raw(b"group_size", format!("{group_size}").into_bytes());
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn session_name_from_state_or_events(state: &State, session: SessionId) -> &[u8] {
    if let Some(snap) = state.session(session) {
        return snap.name;
    }
    for event in state.events().iter().rev() {
        if let StateEvent::SessionClosed {
            session: closed_id,
            name,
        } = *event
            && closed_id == session
        {
            return state.event_bytes(name);
        }
    }
    b""
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds session-window-changed payload with old and new links"
)]
fn dispatch_session_window_changed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    session: SessionId,
    old_index: u32,
    old_window: WindowId,
    old_window_name: EventBytes,
    new_index: u32,
    new_window: WindowId,
    suppress_hooks: bool,
) {
    let target = from_link(&stores.state, session, new_index, new_window);
    if try_fast_hook_target(
        stores,
        b"session-window-changed",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = build_winlink_payload(
        &stores.state,
        b"session-window-changed",
        session,
        new_index,
        new_window,
    );
    if let Some(w) = stores.state.window(new_window) {
        payload.push_window(b"new_window", new_window, w.name);
    }
    payload.push_raw(b"new_window_index", format!("{new_index}").into_bytes());
    payload.push_window(
        b"old_window",
        old_window,
        stores.state.event_bytes(old_window_name),
    );
    payload.push_raw(b"old_window_index", format!("{old_index}").into_bytes());
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_marked_pane_changed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    change: MarkedPaneChange,
    suppress_hooks: bool,
) {
    let target = from_pane(&stores.state, change.active_pane);
    if try_fast_hook_target(
        stores,
        b"marked-pane-changed",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let mut payload = build_pane_payload(
        &stores.state,
        b"marked-pane-changed",
        change.active_window,
        change.active_pane,
    );
    if let Some(old_pane) = change.old_pane {
        payload.push_pane(b"old_pane", old_pane);
    }
    if let Some(new_pane) = change.new_pane {
        payload.push_pane(b"new_pane", new_pane);
    }
    payload.push_raw(
        b"marked",
        if change.new_pane.is_some() {
            b"1".to_vec()
        } else {
            b"0".to_vec()
        },
    );
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "handles alert attach and client-session-changed / client-attached hooks"
)]
fn dispatch_client_session_changed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    client: ClientId,
    old_session: Option<SessionId>,
    new_session: SessionId,
    suppress_hooks: bool,
    allow_client_attached: bool,
    output: &mut Output,
) {
    alerts::on_client_attached(stores, queue, next_request_id, now_ms, new_session, output);
    let target = find::from_client(&stores.state, Some(client), FindFlags::NONE)
        .unwrap_or_else(FindState::empty);
    if !try_fast_hook_target(
        stores,
        b"client-session-changed",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        let mut changed = build_client_payload(&stores.state, b"client-session-changed", client);
        if let Some(new_s) = stores.state.session(new_session) {
            changed.push_session(b"new_session", new_session, new_s.name);
        }
        if let Some(old_id) = old_session
            && let Some(old_s) = stores.state.session(old_id)
        {
            changed.push_session(b"old_session", old_id, old_s.name);
        }
        dispatch_event(stores, queue, now_ms, &changed, suppress_hooks, None, false);
    }
    if old_session.is_none()
        && allow_client_attached
        && stores.was_terminal_or_control_client(client)
        && !try_fast_hook_target(
            stores,
            b"client-attached",
            &target,
            false,
            suppress_hooks,
            now_ms,
        )
    {
        let attached = build_client_payload(&stores.state, b"client-attached", client);
        dispatch_event(
            stores,
            queue,
            now_ms,
            &attached,
            suppress_hooks,
            None,
            false,
        );
    }
}

fn dispatch_client_disconnected(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    client: ClientId,
    name: EventBytes,
    prior: multiplexer_state::PriorClientTarget,
    suppress_hooks: bool,
) {
    cancel_client_waits(&mut stores.hooks, client);
    let left_without_session = stores.client_store.take_left_without_session(client);
    if !stores.was_terminal_or_control_client(client) {
        return;
    }
    let prior_target = if left_without_session {
        from_nothing(&stores.state)
    } else {
        prior.to_find_state()
    };
    if prior.had_session()
        && !try_fast_hook_target(
            stores,
            b"client-detached",
            &prior_target,
            false,
            suppress_hooks,
            now_ms,
        )
    {
        let detached = build_detached_client_payload(
            &stores.state,
            b"client-detached",
            stores.state.event_bytes(name),
            &prior_target,
        );
        dispatch_event(
            stores,
            queue,
            now_ms,
            &detached,
            suppress_hooks,
            None,
            false,
        );
    }
    if !name.is_empty()
        && !try_fast_hook_target(
            stores,
            b"client-closed",
            &prior_target,
            false,
            suppress_hooks,
            now_ms,
        )
    {
        let closed = build_detached_client_payload(
            &stores.state,
            b"client-closed",
            stores.state.event_bytes(name),
            &prior_target,
        );
        dispatch_event(stores, queue, now_ms, &closed, suppress_hooks, None, false);
    }
}

fn fire_command_title_changed_if_needed(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    settled: &SettledCommand,
    suppress_hooks: bool,
) {
    if !matches!(
        settled.command.kind,
        CommandKind::SelectPane | CommandKind::SplitWindow | CommandKind::NewPane
    ) || !cmd_has_flag(&settled.command, b'T')
    {
        return;
    }
    let Some(pane) = stores.take_last_pane_meta_mut().or(settled.target.pane) else {
        return;
    };
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(
        stores,
        b"pane-title-changed",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let title = stores
        .pane_meta(pane)
        .map(|meta| meta.title.clone())
        .unwrap_or_default();
    let mut payload =
        build_pane_payload(&stores.state, b"pane-title-changed", pane_snap.window, pane);
    payload.push_raw(b"new_title", title);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_mode_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    event: ModeEvent,
    suppress_hooks: bool,
) {
    match event {
        ModeEvent::ModeEntered {
            pane,
            previous,
            current,
        } => dispatch_pane_mode_transition(
            stores,
            queue,
            now_ms,
            b"pane-mode-entered",
            pane,
            previous.map(crate::modes::PaneModeKind::name),
            Some(current.name()),
            true,
            suppress_hooks,
        ),
        ModeEvent::ModeExited {
            pane,
            previous,
            current,
        } => dispatch_pane_mode_transition(
            stores,
            queue,
            now_ms,
            b"pane-mode-exited",
            pane,
            Some(previous.name()),
            current.map(crate::modes::PaneModeKind::name),
            false,
            suppress_hooks,
        ),
        ModeEvent::PromptOpened { pane, prompt_type } => dispatch_pane_prompt_event(
            stores,
            queue,
            now_ms,
            b"pane-prompt-opened",
            pane,
            prompt_type.as_str().as_bytes(),
            suppress_hooks,
        ),
        ModeEvent::PromptClosed { pane, prompt_type } => dispatch_pane_prompt_event(
            stores,
            queue,
            now_ms,
            b"pane-prompt-closed",
            pane,
            prompt_type.as_str().as_bytes(),
            suppress_hooks,
        ),
        ModeEvent::SetClipboard { pane } => {
            dispatch_pane_set_clipboard(stores, queue, now_ms, pane, suppress_hooks);
        }
        ModeEvent::ClientPopupFocus { client } => {
            if let Some(sid) = stores.state.client(client).and_then(|c| c.session) {
                update_session_current_focus(stores, queue, now_ms, sid, suppress_hooks);
            }
        }
        ModeEvent::WindowMenuFocus { window, state } => {
            let hooks = if suppress_hooks {
                FocusHookPolicy::Suppress
            } else {
                FocusHookPolicy::Fire
            };
            update_window_focus_for_menu(stores, queue, now_ms, window, state, hooks);
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "emits paired mode-entered/exited and mode-changed hooks"
)]
fn dispatch_pane_mode_transition(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    edge_name: &[u8],
    pane: PaneId,
    previous: Option<&[u8]>,
    current: Option<&[u8]>,
    entered: bool,
    suppress_hooks: bool,
) {
    dispatch_pane_mode_event(
        stores,
        queue,
        now_ms,
        edge_name,
        pane,
        previous,
        current,
        entered,
        suppress_hooks,
    );
    dispatch_pane_mode_event(
        stores,
        queue,
        now_ms,
        b"pane-mode-changed",
        pane,
        previous,
        current,
        entered,
        suppress_hooks,
    );
}

fn dispatch_pane_set_clipboard(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    pane: PaneId,
    suppress_hooks: bool,
) {
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(
        stores,
        b"pane-set-clipboard",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let payload = build_pane_payload(&stores.state, b"pane-set-clipboard", pane_snap.window, pane);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatches pane-mode-entered/exited/changed with previous and current mode names"
)]
fn dispatch_pane_mode_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    name: &[u8],
    pane: PaneId,
    previous: Option<&[u8]>,
    current: Option<&[u8]>,
    entered: bool,
    suppress_hooks: bool,
) {
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(stores, name, &target, false, suppress_hooks, now_ms) {
        return;
    }
    let mut payload = build_pane_payload(&stores.state, name, pane_snap.window, pane);
    if let Some(curr) = current {
        payload.push_raw(b"current_mode", curr.to_vec());
    }
    if let Some(prev) = previous {
        payload.push_raw(b"previous_mode", prev.to_vec());
    }
    payload.push_raw(
        b"mode_entered",
        if entered {
            b"1".to_vec()
        } else {
            b"0".to_vec()
        },
    );
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_pane_prompt_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    name: &[u8],
    pane: PaneId,
    prompt_type: &[u8],
    suppress_hooks: bool,
) {
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(stores, name, &target, false, suppress_hooks, now_ms) {
        return;
    }
    let mut payload = build_pane_payload(&stores.state, name, pane_snap.window, pane);
    payload.push_raw(b"prompt_type", prompt_type.to_vec());
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn dispatch_client_active(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    client: ClientId,
    suppress_hooks: bool,
) {
    let target = find::from_client(&stores.state, Some(client), FindFlags::NONE)
        .unwrap_or_else(FindState::empty);
    if try_fast_hook_target(
        stores,
        b"client-active",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let payload = build_client_payload(&stores.state, b"client-active", client);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn focus_events_enabled(options: &OptionStore) -> bool {
    options
        .get_only(Node::Server, b"focus-events")
        .is_some_and(|entry| matches!(entry.value, OptionValue::Scalar(ScalarValue::Flag(true))))
}

fn is_pane_currently_focused(
    stores: &Stores,
    window: WindowId,
    pane: PaneId,
    menu_override: Option<WindowMenuFocusState>,
) -> bool {
    let Some(win) = stores.state.window(window) else {
        return false;
    };
    if win.active_pane != pane {
        return false;
    }
    let has_menu = match menu_override {
        Some(WindowMenuFocusState::Opened) => true,
        Some(WindowMenuFocusState::Closed) => false,
        None => stores.modes.has_window_menu(window),
    };
    if has_menu {
        return false;
    }
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for cid in clients {
        let Some(client_snap) = stores.state.client(cid) else {
            continue;
        };
        let Some(sid) = client_snap.session else {
            continue;
        };
        let Some(cs) = stores.client_store.get(cid) else {
            continue;
        };
        if !cs.flags.contains(ClientFlags::FOCUSED) {
            continue;
        }
        if stores.modes.has_client_popup(cid) {
            continue;
        }
        let Some(session) = stores.state.session(sid) else {
            continue;
        };
        if stores.state.session_attached_count(sid).unwrap_or(0) == 0 {
            continue;
        }
        if stores
            .state
            .window_link(sid, session.current_window_index)
            .is_some_and(|link| link.window == window)
        {
            return true;
        }
    }
    false
}

fn update_session_current_focus(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    session: SessionId,
    suppress_hooks: bool,
) {
    if let Some(sess) = stores.state.session(session)
        && let Some(link) = stores.state.window_link(session, sess.current_window_index)
    {
        update_window_focus(stores, queue, now_ms, link.window, suppress_hooks);
    }
}

pub(crate) fn update_window_focus(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    window: WindowId,
    suppress_hooks: bool,
) {
    if let Some(win) = stores.state.window(window) {
        update_pane_focus(stores, queue, now_ms, win.active_pane, suppress_hooks);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusHookPolicy {
    Fire,
    Suppress,
}

fn update_window_focus_for_menu(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    window: WindowId,
    menu_state: WindowMenuFocusState,
    hooks: FocusHookPolicy,
) {
    if let Some(win) = stores.state.window(window) {
        update_pane_focus_with_menu(
            stores,
            queue,
            now_ms,
            win.active_pane,
            Some(menu_state),
            hooks,
        );
    }
}

pub(crate) fn update_pane_focus(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    pane: PaneId,
    suppress_hooks: bool,
) {
    let hooks = if suppress_hooks {
        FocusHookPolicy::Suppress
    } else {
        FocusHookPolicy::Fire
    };
    update_pane_focus_with_menu(stores, queue, now_ms, pane, None, hooks);
}

fn update_pane_focus_with_menu(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    pane: PaneId,
    menu_override: Option<WindowMenuFocusState>,
    hooks: FocusHookPolicy,
) {
    let suppress_hooks = matches!(hooks, FocusHookPolicy::Suppress);
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let Some(meta) = stores.pane_meta(pane) else {
        return;
    };
    if meta.dead_status.is_some() {
        return;
    }
    let was_focused = meta.focused;
    let send_focus_seq = meta.terminal_modes.focus_events;
    let now_focused = is_pane_currently_focused(stores, pane_snap.window, pane, menu_override);
    if was_focused == now_focused {
        return;
    }
    if let Some(meta_mut) = stores.pane_meta_mut(pane) {
        meta_mut.focused = now_focused;
    }
    if send_focus_seq {
        let seq = if now_focused {
            b"\x1b[I".to_vec()
        } else {
            b"\x1b[O".to_vec()
        };
        stores.pending_pane_writes.push((pane, seq));
    }
    let name: &[u8] = if now_focused {
        b"pane-focus-in"
    } else {
        b"pane-focus-out"
    };
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(stores, name, &target, false, suppress_hooks, now_ms) {
        return;
    }
    let payload = build_pane_payload(&stores.state, name, pane_snap.window, pane);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

pub(crate) fn fire_client_focus(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    client: ClientId,
    focused: bool,
    suppress_hooks: bool,
) {
    let name: &[u8] = if focused {
        b"client-focus-in"
    } else {
        b"client-focus-out"
    };
    let target = find::from_client(&stores.state, Some(client), FindFlags::NONE)
        .unwrap_or_else(FindState::empty);
    if try_fast_hook_target(stores, name, &target, false, suppress_hooks, now_ms) {
        return;
    }
    let payload = build_client_payload(&stores.state, name, client);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

pub(crate) fn fire_client_theme(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    client: ClientId,
    theme: ClientTheme,
    suppress_hooks: bool,
) {
    let name: &[u8] = match theme {
        ClientTheme::Light => b"client-light-theme",
        ClientTheme::Dark => b"client-dark-theme",
    };
    let target = find::from_client(&stores.state, Some(client), FindFlags::NONE)
        .unwrap_or_else(FindState::empty);
    if try_fast_hook_target(stores, name, &target, false, suppress_hooks, now_ms) {
        return;
    }
    let payload = build_client_payload(&stores.state, name, client);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

pub(crate) fn fire_pane_set_clipboard(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    pane: PaneId,
    suppress_hooks: bool,
) {
    dispatch_pane_set_clipboard(stores, queue, now_ms, pane, suppress_hooks);
}

pub(crate) fn fire_pane_shell_prompt(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    pane: PaneId,
    suppress_hooks: bool,
) {
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(
        stores,
        b"pane-shell-prompt",
        &target,
        false,
        suppress_hooks,
        now_ms,
    ) {
        return;
    }
    let payload = build_pane_payload(&stores.state, b"pane-shell-prompt", pane_snap.window, pane);
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

pub(crate) fn fire_pane_command_event(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    pane: PaneId,
    name: &[u8],
    suppress_hooks: bool,
) {
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let target = from_pane(&stores.state, pane);
    if try_fast_hook_target(stores, name, &target, false, suppress_hooks, now_ms) {
        return;
    }
    let mut payload = EventPayload::new(name, target);
    if let Some(sid) = target.session
        && let Some(s) = stores.state.session(sid)
    {
        payload.push_session(b"session", sid, s.name);
    }
    if let Some(link) = target.link {
        payload.push_raw(b"window_index", format!("{}", link.index).into_bytes());
    }
    if let Some(w) = stores.state.window(pane_snap.window) {
        payload.push_window(b"window", pane_snap.window, w.name);
    }
    payload.push_pane(b"pane", pane);
    if let Some(meta) = stores.pane_meta(pane) {
        if let Some(status) = meta.cmd_status
            && status >= 0
        {
            payload.push_raw(b"command_status", format!("{status}").into_bytes());
        }
        if let Some(tstart) = meta.cmd_start_sec
            && tstart != 0
        {
            payload.push_raw(b"command_start_time", format!("{tstart}").into_bytes());
            let now_sec = i64::try_from(now_ms / 1_000).unwrap_or(i64::MAX);
            let end = if meta.cmd_running {
                now_sec
            } else {
                meta.cmd_end_sec.unwrap_or(0)
            };
            let duration = end.saturating_sub(tstart).max(0);
            payload.push_raw(b"command_duration", format!("{duration}").into_bytes());
        }
        if let Some(tend) = meta.cmd_end_sec
            && tend != 0
        {
            payload.push_raw(b"command_end_time", format!("{tend}").into_bytes());
        }
    }
    dispatch_event(stores, queue, now_ms, &payload, suppress_hooks, None, false);
}

fn emit_pane_resize_requests_from_events(
    state: &State,
    next_request_id: &mut u64,
    output: &mut Output,
) {
    for &event in state.events() {
        if let StateEvent::PaneResized {
            pane,
            width,
            height,
            ..
        } = event
        {
            let req_id = allocate_request_id(next_request_id);
            output.push_request(Request {
                id: req_id,
                kind: RequestKind::ResizePane {
                    pane,
                    width,
                    height,
                },
            });
        }
    }
}

fn build_pane_exit_payload(
    state: &State,
    event_name: &[u8],
    window: WindowId,
    pane: PaneId,
    status: PaneExitStatus,
) -> EventPayload {
    let mut exit_payload = build_pane_payload(state, event_name, window, pane);
    match status {
        PaneExitStatus::Exited(code) => {
            exit_payload.push_raw(b"exit_status", format!("{code}").into_bytes());
            exit_payload.push_raw(
                b"exit_success",
                if code == 0 {
                    b"1".to_vec()
                } else {
                    b"0".to_vec()
                },
            );
        }
        PaneExitStatus::Signaled(signal) => {
            exit_payload.push_raw(b"exit_signal", signal_name(signal));
            exit_payload.push_raw(b"exit_success", b"0".to_vec());
        }
    }
    exit_payload
}

fn build_pane_created_payload(
    stores: &Stores,
    window: WindowId,
    pane: PaneId,
    respawn: bool,
    command: Option<&Command>,
) -> EventPayload {
    let state = &stores.state;
    let target = from_pane(state, pane);
    let mut payload = EventPayload::new(b"pane-created", target);
    if let Some(sid) = target.session
        && let Some(s) = state.session(sid)
    {
        payload.push_session(b"session", sid, s.name);
    }
    if let Some(w) = state.window(window) {
        payload.push_window(b"window", window, w.name);
    }
    if let Some(link) = target.link {
        payload.push_raw(b"window_index", format!("{}", link.index).into_bytes());
    }
    payload.push_pane(b"pane", pane);
    let cmd_text = pane_created_command_text(stores, pane, command);
    if !cmd_text.is_empty() {
        payload.push_raw(b"pane_command", cmd_text);
    }
    if let Some(meta) = stores.pane_meta(pane) {
        let cwd = c_string_prefix(&meta.start_path);
        if !cwd.is_empty() {
            payload.push_raw(b"pane_current_path", cwd.to_vec());
        }
    }
    let created_empty = stores.pane_meta(pane).is_some_and(|meta| meta.empty);
    payload.push_raw(
        b"created_empty",
        if created_empty {
            b"1".to_vec()
        } else {
            b"0".to_vec()
        },
    );
    payload.push_raw(
        b"created_respawn",
        if respawn {
            b"1".to_vec()
        } else {
            b"0".to_vec()
        },
    );
    payload
}

fn pane_created_command_text(stores: &Stores, pane: PaneId, _command: Option<&Command>) -> Vec<u8> {
    let Some(meta) = stores.pane_meta(pane) else {
        return Vec::new();
    };
    if !meta.start_command.is_empty() {
        let mut out = Vec::new();
        for (idx, part) in meta.start_command.iter().enumerate() {
            if idx > 0 {
                out.push(b' ');
            }
            vis::escape_into(c_string_prefix(part), &mut out);
        }
        if !out.is_empty() {
            return out;
        }
    }
    let shell = c_string_prefix(&meta.shell);
    if !shell.is_empty() {
        return shell.to_vec();
    }
    Vec::new()
}

fn build_session_payload(state: &State, name: &[u8], session: SessionId) -> EventPayload {
    let target = from_session(state, session);
    let mut payload = EventPayload::new(name, target);
    if let Some(s) = state.session(session) {
        payload.push_session(b"session", session, s.name);
    }
    payload
}

fn build_window_payload(state: &State, name: &[u8], window: WindowId) -> EventPayload {
    let target = from_window(state, window);
    let mut payload = EventPayload::new(name, target);
    if let Some(w) = state.window(window) {
        payload.push_window(b"window", window, w.name);
    }
    payload
}

fn build_pane_payload(state: &State, name: &[u8], window: WindowId, pane: PaneId) -> EventPayload {
    let target = from_pane(state, pane);
    let mut payload = EventPayload::new(name, target);
    if let Some(w) = state.window(window) {
        payload.push_window(b"window", window, w.name);
    }
    payload.push_pane(b"pane", pane);
    payload
}

fn build_winlink_payload(
    state: &State,
    name: &[u8],
    session: SessionId,
    link_index: u32,
    window: WindowId,
) -> EventPayload {
    let target = from_link(state, session, link_index, window);
    let mut payload = EventPayload::new(name, target);
    if let Some(s) = state.session(session) {
        payload.push_session(b"session", session, s.name);
    }
    if let Some(w) = state.window(window) {
        payload.push_window(b"window", window, w.name);
    }
    payload.push_raw(b"window_index", format!("{link_index}").into_bytes());
    payload
}

fn build_client_payload(state: &State, name: &[u8], client: ClientId) -> EventPayload {
    let target =
        find::from_client(state, Some(client), FindFlags::NONE).unwrap_or_else(FindState::empty);
    let mut payload = EventPayload::new(name, target);
    if let Some(c) = state.client(client) {
        payload.push_client(b"client", c.name);
    }
    push_target_fields(state, &target, &mut payload);
    payload
}

fn build_detached_client_payload(
    state: &State,
    name: &[u8],
    client_name: &[u8],
    prior_target: &FindState,
) -> EventPayload {
    let mut payload = EventPayload::new(name, *prior_target);
    payload.push_client(b"client", client_name);
    push_target_fields(state, prior_target, &mut payload);
    payload
}

fn build_monitor_payload(
    state: &State,
    spec: &HookMonitorSpec,
    target: FindState,
    value: &[u8],
    last: &[u8],
) -> EventPayload {
    let mut payload = EventPayload::new(&spec.name, target);
    payload.push_raw(b"value", value.to_vec());
    payload.push_raw(b"last", last.to_vec());
    match spec.subject {
        MonitorSubject::Session => {
            if let Some(sid) = target.session
                && let Some(s) = state.session(sid)
            {
                payload.push_session(b"session", sid, s.name);
            }
        }
        MonitorSubject::Window(_) | MonitorSubject::AllWindows => {
            let mut win_target = target;
            win_target.pane = None;
            push_target_fields(state, &win_target, &mut payload);
        }
        MonitorSubject::Pane(_) | MonitorSubject::AllPanes => {
            push_target_fields(state, &target, &mut payload);
        }
    }
    payload
}

fn push_target_fields(state: &State, target: &FindState, payload: &mut EventPayload) {
    if let Some(sid) = target.session
        && let Some(s) = state.session(sid)
    {
        payload.push_session(b"session", sid, s.name);
    }
    if let Some(wid) = target.window
        && let Some(w) = state.window(wid)
    {
        payload.push_window(b"window", wid, w.name);
    }
    if let Some(link) = target.link {
        payload.push_raw(b"window_index", format!("{}", link.index).into_bytes());
    } else if target.index >= 0 {
        payload.push_raw(b"window_index", format!("{}", target.index).into_bytes());
    }
    if let Some(pid) = target.pane {
        payload.push_pane(b"pane", pid);
    }
}

fn push_size_fields(
    payload: &mut EventPayload,
    old_width: u32,
    old_height: u32,
    width: u32,
    height: u32,
) {
    payload.push_raw(b"width", format!("{width}").into_bytes());
    payload.push_raw(b"height", format!("{height}").into_bytes());
    payload.push_raw(b"old_width", format!("{old_width}").into_bytes());
    payload.push_raw(b"old_height", format!("{old_height}").into_bytes());
}

fn push_prefixed_field(field: &EventField, prefix: &[u8], out: &mut Vec<(Vec<u8>, Vec<u8>)>) {
    match field {
        EventField::Raw { key, value } => {
            if key.first() != Some(&b'_') {
                out.push((prefixed(prefix, key), value.clone()));
            }
        }
        EventField::Session { key, id, name } => {
            out.push((prefixed(prefix, key), format!("{id}").into_bytes()));
            let mut name_key = prefixed(prefix, key);
            name_key.extend_from_slice(b"_name");
            out.push((name_key, name.clone()));
        }
        EventField::Window { key, id, name } => {
            out.push((prefixed(prefix, key), format!("{id}").into_bytes()));
            let mut name_key = prefixed(prefix, key);
            name_key.extend_from_slice(b"_name");
            out.push((name_key, name.clone()));
        }
        EventField::Pane { key, id } => {
            out.push((prefixed(prefix, key), format!("{id}").into_bytes()));
        }
        EventField::Client { key, name } => {
            out.push((prefixed(prefix, key), name.clone()));
        }
    }
}

fn lookup_hook_option<'a>(
    options: &'a OptionStore,
    target: &FindState,
    name: &[u8],
    only_owner: Option<Node>,
) -> Option<(Node, &'a OptionEntry)> {
    if let Some(owner) = only_owner {
        return options.get_only(owner, name).map(|entry| (owner, entry));
    }
    let session_node = target.session.map_or(Node::GlobalSession, |sid| {
        Node::Session(OptSessionId(sid.raw()))
    });
    if let Some(found) = options.get(session_node, name) {
        return Some(found);
    }
    if let Some(pid) = target.pane
        && let Some(found) = options.get(Node::Pane(OptPaneId(pid.raw())), name)
    {
        return Some(found);
    }
    if let Some(wid) = target.window
        && let Some(found) = options.get(Node::Window(OptWindowId(wid.raw())), name)
    {
        return Some(found);
    }
    None
}

fn resolve_command_hook_target(
    state: &State,
    client: Option<ClientId>,
    caller_pane: Option<PaneId>,
    current: &FindState,
    target: &FindState,
) -> Option<FindState> {
    if !target.is_empty() && find::valid_state(state, target) {
        return Some(*target);
    }
    if !current.is_empty() && find::valid_state(state, current) {
        return Some(*current);
    }
    find::from_caller(state, client, caller_pane, FindFlags::NONE)
}

fn recover_target(state: &State, target: &FindState) -> FindState {
    if !target.is_empty() && find::valid_state(state, target) {
        return *target;
    }
    let held_link = target.link.and_then(|link| {
        let actual = state.window_link(link.session, link.index)?;
        if Some(actual.window) == target.window {
            Some(from_link(state, link.session, link.index, actual.window))
        } else {
            None
        }
    });
    if let Some(mut link_fs) = held_link
        && let Some(pid) = target.pane
    {
        link_fs.pane = Some(pid);
        if find::valid_state(state, &link_fs) {
            return link_fs;
        }
    }
    if let Some(pid) = target.pane {
        let pane_fs = from_pane(state, pid);
        if !pane_fs.is_empty() && find::valid_state(state, &pane_fs) {
            return pane_fs;
        }
    }
    if let Some(link_fs) = held_link
        && find::valid_state(state, &link_fs)
    {
        return link_fs;
    }
    if let (Some(sid), Some(wid)) = (target.session, target.window) {
        let mut links = Vec::new();
        state.collect_session_links(sid, &mut links);
        if let Some(link) = links.into_iter().find(|l| l.window == wid) {
            return from_link(state, sid, link.index, wid);
        }
    }
    if let Some(sid) = target.session {
        let sess_fs = from_session(state, sid);
        if !sess_fs.is_empty() {
            return sess_fs;
        }
    }
    from_nothing(state)
}

fn from_nothing(state: &State) -> FindState {
    let Some(sid) = state.best_session() else {
        return FindState::empty();
    };
    from_session(state, sid)
}

fn from_session(state: &State, session: SessionId) -> FindState {
    let Some(s) = state.session(session) else {
        return FindState::empty();
    };
    let Some(link) = state.window_link(session, s.current_window_index) else {
        return FindState::empty();
    };
    from_link(state, session, link.index, link.window)
}

fn from_link(state: &State, session: SessionId, index: u32, window: WindowId) -> FindState {
    let Some(link) = state.window_link(session, index) else {
        return FindState::empty();
    };
    let active_pane = state.window(window).map(|w| w.active_pane);
    FindState {
        session: Some(session),
        link: Some(LinkRef {
            session,
            index: link.index,
        }),
        window: Some(window),
        pane: active_pane,
        index: i32::try_from(link.index).unwrap_or(-1),
    }
}

fn from_window(state: &State, window: WindowId) -> FindState {
    let Some(link) = state.first_window_link(window) else {
        return FindState::empty();
    };
    from_link(state, link.session, link.index, window)
}

fn from_pane(state: &State, pane: PaneId) -> FindState {
    let Some(p) = state.pane(pane) else {
        return FindState::empty();
    };
    let mut fs = from_window(state, p.window);
    if !fs.is_empty() {
        fs.pane = Some(pane);
    }
    fs
}

fn monitor_is_live(state: &State, options: &OptionStore, monitor: &HookMonitorEntry) -> bool {
    if options
        .get_only(monitor.owner, &monitor.spec.name)
        .is_none()
    {
        return false;
    }
    match monitor.owner {
        Node::Server | Node::GlobalSession | Node::GlobalWindow => true,
        Node::Session(sid) => state.session(SessionId::new(sid.0)).is_some(),
        Node::Window(wid) => state.window(WindowId::new(wid.0)).is_some(),
        Node::Pane(pid) => state.pane(PaneId::new(pid.0)).is_some(),
    }
}

fn monitor_targets(
    state: &State,
    panes_meta: &[crate::stores::PaneMeta],
    spec: &HookMonitorSpec,
    session_override: Option<SessionId>,
    fallback: &FindState,
) -> Vec<FindState> {
    let mut all_sessions = Vec::new();
    state.collect_sessions(&mut all_sessions);
    let chosen_session = match session_override {
        Some(sid) => state.session(sid).map(|_| sid),
        None => all_sessions.first().copied(),
    };
    let mut out = Vec::new();
    match spec.subject {
        MonitorSubject::Session => {
            if let Some(sid) = chosen_session {
                out.push(from_session(state, sid));
            } else if !fallback.is_empty() {
                out.push(*fallback);
            }
        }
        MonitorSubject::Window(target_wid) => {
            let Some(sid) = chosen_session else {
                return out;
            };
            let mut links = Vec::new();
            state.collect_session_links(sid, &mut links);
            for link in links {
                if link.window.raw() == target_wid && out.len() < HOOK_MONITOR_TARGETS_MAX {
                    out.push(from_link(state, sid, link.index, link.window));
                }
            }
        }
        MonitorSubject::AllWindows => {
            let Some(sid) = chosen_session else {
                return out;
            };
            let mut links = Vec::new();
            state.collect_session_links(sid, &mut links);
            for link in links {
                if out.len() < HOOK_MONITOR_TARGETS_MAX {
                    out.push(from_link(state, sid, link.index, link.window));
                }
            }
        }
        MonitorSubject::Pane(target_pid) => {
            collect_monitor_panes(
                state,
                panes_meta,
                chosen_session,
                Some(target_pid),
                &mut out,
            );
        }
        MonitorSubject::AllPanes => {
            collect_monitor_panes(state, panes_meta, chosen_session, None, &mut out);
        }
    }
    out
}

fn collect_monitor_panes(
    state: &State,
    panes_meta: &[crate::stores::PaneMeta],
    session: Option<SessionId>,
    only_pane: Option<u32>,
    out: &mut Vec<FindState>,
) {
    let Some(sid) = session else {
        return;
    };
    let mut links = Vec::new();
    state.collect_session_links(sid, &mut links);
    let mut panes = Vec::new();
    for link in links {
        state.collect_window_panes(link.window, &mut panes);
        for &pid in &panes {
            if only_pane.is_some_and(|want| want != pid.raw()) {
                continue;
            }
            let dead = panes_meta
                .binary_search_by_key(&pid, |meta| meta.id)
                .is_ok_and(|idx| panes_meta[idx].dead_status.is_some());
            if dead {
                continue;
            }
            if out.len() < HOOK_MONITOR_TARGETS_MAX {
                let mut fs = from_link(state, sid, link.index, link.window);
                fs.pane = Some(pid);
                out.push(fs);
            }
        }
    }
}

fn monitor_target_key(subject: MonitorSubject, target: &FindState) -> MonitorTargetKey {
    let link_index = target.link.map(|link| link.index);
    match subject {
        MonitorSubject::Session => MonitorTargetKey {
            window: None,
            pane: None,
            link_index: None,
        },
        MonitorSubject::Window(_) | MonitorSubject::AllWindows => MonitorTargetKey {
            window: target.window,
            pane: None,
            link_index,
        },
        MonitorSubject::Pane(_) | MonitorSubject::AllPanes => MonitorTargetKey {
            window: None,
            pane: target.pane,
            link_index,
        },
    }
}

fn upsert_monitor_value(
    values: &mut Vec<(MonitorTargetKey, Vec<u8>)>,
    key: MonitorTargetKey,
    value: Vec<u8>,
) {
    if let Some((_, existing)) = values.iter_mut().find(|(k, _)| *k == key) {
        *existing = value;
    } else if values.len() < HOOK_MONITOR_TARGETS_MAX {
        values.push((key, value));
    }
}

fn monitor_changed(truth_only: bool, old: Option<&[u8]>, value: &[u8]) -> bool {
    let Some(prev) = old else {
        return false;
    };
    prev != value && (!truth_only || format_is_true(value))
}

fn format_is_true(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes != b"0"
}

fn expand_template(
    stores: &Stores,
    target: &FindState,
    extra: &[(Vec<u8>, Vec<u8>)],
    template: &[u8],
) -> Result<Vec<u8>, expand::ExpandError> {
    expand_template_with_facts(stores, target, extra, template, &[])
}

fn expand_template_with_facts(
    stores: &Stores,
    target: &FindState,
    extra: &[(Vec<u8>, Vec<u8>)],
    template: &[u8],
    resolved_facts: &[(crate::io::PaneFactQuery, crate::io::ResolvedFactValue)],
) -> Result<Vec<u8>, expand::ExpandError> {
    let format_target =
        FormatTarget::from_find_state(&stores.state, target, None).with_extra_formats(extra);
    let mut out = Vec::new();
    let flags = multiplexer_format::Flags {
        no_jobs: true,
        ..multiplexer_format::Flags::PLAIN
    };
    let mut refs = stores.store_refs();
    refs.resolved_facts = resolved_facts;
    let _ = stores.format.borrow_mut().expand_into_with_flags(
        template,
        refs,
        format_target,
        &[],
        &[],
        flags,
        0,
        &mut out,
    )?;
    Ok(out)
}

fn should_retain_pane(options: &OptionStore, pane: PaneId, status: PaneExitStatus) -> bool {
    let choice = options
        .get(Node::Pane(OptPaneId(pane.raw())), b"remain-on-exit")
        .map_or(0, |(_, entry)| match entry.value {
            OptionValue::Scalar(ScalarValue::Choice(choice)) => choice,
            OptionValue::Scalar(ScalarValue::Flag(flag)) => u32::from(flag),
            _ => 0,
        });
    match choice {
        1 | 3 => true,
        2 | 4 => status != PaneExitStatus::Exited(0),
        _ => false,
    }
}

fn signal_name(signal: i32) -> Vec<u8> {
    match signal {
        1 => b"HUP".to_vec(),
        2 => b"INT".to_vec(),
        3 => b"QUIT".to_vec(),
        9 => b"KILL".to_vec(),
        13 => b"PIPE".to_vec(),
        14 => b"ALRM".to_vec(),
        15 => b"TERM".to_vec(),
        other => format!("{other}").into_bytes(),
    }
}

fn channel_not_locked_error(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b"channel  not locked".len() + name.len());
    out.extend_from_slice(b"channel ");
    out.extend_from_slice(name);
    out.extend_from_slice(b" not locked");
    out
}

fn cmp_node_name(
    left_node: Node,
    left_name: &[u8],
    right_node: Node,
    right_name: &[u8],
) -> Ordering {
    node_sort_key(left_node)
        .cmp(&node_sort_key(right_node))
        .then_with(|| left_name.cmp(right_name))
}

const fn node_sort_key(node: Node) -> (u8, u32) {
    match node {
        Node::Server => (0, 0),
        Node::GlobalSession => (1, 0),
        Node::GlobalWindow => (2, 0),
        Node::Session(id) => (3, id.0),
        Node::Window(id) => (4, id.0),
        Node::Pane(id) => (5, id.0),
    }
}
