use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, VecDeque},
    mem,
};

use multiplexer_control::{
    CommandNumber, CommandSource, ControlText, GUARD_LINE_LEN_MAX, Guard, GuardKind, GuardTime,
    LayoutRecipient, Notification, PaneId as CtrlPaneId, SessionId as CtrlSessionId,
    SessionRecipient, SubscriptionTarget, WindowId as CtrlWindowId, WindowLink, write_guard,
    write_notification,
};
use multiplexer_options::{
    Node, OptionTree, OptionValue, ScalarValue, SessionId as OptSessionId, WindowId as OptWindowId,
};
use multiplexer_state::{
    ClientId, PaneId, PriorClientTarget, SessionId, State, StateError, StateEvent, WindowId,
    WindowLinkSnapshot, buffers, environment,
};
use multiplexer_text::{glob, push_display};

use crate::{
    alerts::{AlertFlags, AlertsState},
    context::{OwnedCaller, QueueClient},
    deadline::DeadlineTag,
    io::{
        AccountIdQuery, AccountKind, ClientBytesKind, ClientExitReason, ClientKind, Difference,
        KeyCode, Output, Request, RequestId, RequestKind, RequestRoom, SERVER_ACL_ENTRIES_MAX,
        StagedRequests, TerminalFeatures, allocate_request_id,
    },
    modes::{ModeEvent, QUIRK_PANE_MODES_LIMIT},
    stores::{ClientMeta, Stores},
    variables::FormatTarget,
};

/// The most `refresh-client -B` format subscriptions one control client can
/// hold.
pub const CONTROL_SUBSCRIPTIONS_MAX: usize = 64;
pub(crate) const CONTROL_SUBSCRIPTION_BYTES_MAX: usize = 4_096;
pub(crate) const CONTROL_WINDOW_SIZES_MAX: usize = 1_024;
pub(crate) const CONTROL_PANE_STATES_MAX: usize = 4_096;
pub(crate) const DEFERRED_NOTIFICATIONS_MAX: usize = 1_024;
/// Hard cap on entries kept in the server message log (`show-messages`).
///
/// Clamps the `message-limit` option; older entries are dropped from the front
/// once the cap is reached.
pub const MESSAGE_LOG_MAX: usize = 1_024;
pub(crate) const WINDOW_SIZE_MIN: u32 = 1;
pub(crate) const WINDOW_SIZE_MAX: u32 = 10_000;
pub(crate) const LOCK_COMMAND_BYTES_MAX: usize = 16_384 - 16;
pub(crate) const SUBSCRIPTION_INTERVAL_MS: u64 = 1_000;

pub(crate) const DIFF_CONTROL_SUBSCRIPTIONS_MAX: &str = "limit.clients.control-subscriptions";
pub(crate) const DIFF_CONTROL_SUBSCRIPTION_BYTES_MAX: &str =
    "limit.clients.control-subscription-bytes";
pub(crate) const DIFF_CONTROL_WINDOW_SIZES_MAX: &str = "limit.clients.control-window-sizes";
pub(crate) const DIFF_CONTROL_PANE_STATES_MAX: &str = "limit.clients.control-pane-states";
pub(crate) const DIFF_DEFERRED_NOTIFICATIONS_MAX: &str = "limit.clients.deferred-notifications";
pub(crate) const DIFF_MESSAGE_LOG_MAX: &str = "limit.clients.message-log";
pub(crate) const DIFF_SERVER_ACL_LIMIT: &str = "limit.clients.acl-entries";
pub(crate) const DIFF_MESSAGE_LOG_USER_AT_CONNECT: &str = "clients.message-log-user-at-connect";
pub(crate) const QUIRK_UNATTACHED_WALK_SKIPS_SESSION: &str =
    "server.destroy-unattached-walk-skips-session";

const WINDOW_SIZE_LARGEST: i64 = 0;
const WINDOW_SIZE_MANUAL: i64 = 2;
const WINDOW_SIZE_LATEST: i64 = 3;

const DEFAULT_WIDTH: u32 = 80;
const DEFAULT_HEIGHT: u32 = 24;
const DEFAULT_KEY_TABLE: &[u8] = b"root";
const DEFAULT_TERMNAME: &[u8] = b"unknown";

/// Bitset of state and control-mode flags on a connected client.
///
/// Read from [`ClientDetails::flags`]. The flags shown by `#{client_flags}`
/// mirror tmux's `CLIENT_*` bits.
///
/// [`ClientDetails::flags`]: crate::ClientDetails::flags
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct ClientFlags(u32);

impl ClientFlags {
    pub const NONE: Self = Self(0);
    /// Client is attached to a session (`attached`).
    pub const ATTACHED: Self = Self(1 << 0);
    /// Client terminal currently has focus (`focused`).
    pub const FOCUSED: Self = Self(1 << 1);
    /// Client is in control mode (`control-mode`).
    pub const CONTROL: Self = Self(1 << 2);
    /// Client size is ignored when sizing windows (`ignore-size`).
    pub const IGNORESIZE: Self = Self(1 << 3);
    /// Client switches sessions instead of detaching on destroy
    /// (`no-detach-on-destroy`).
    pub const NO_DETACH_ON_DESTROY: Self = Self(1 << 4);
    /// Control client suppresses `%output` lines (`no-output`).
    pub const CONTROL_NOOUTPUT: Self = Self(1 << 5);
    /// Control client waits after `%exit` before closing (`wait-exit`).
    pub const CONTROL_WAITEXIT: Self = Self(1 << 6);
    /// Control client receives JSON layout strings (`new-layouts`).
    pub const CONTROL_NEWLAYOUTS: Self = Self(1 << 7);
    /// Control client pauses slow pane output (`pause-after`).
    pub const CONTROL_PAUSEAFTER: Self = Self(1 << 8);
    /// Client cannot send input or mutate state (`read-only`).
    pub const READONLY: Self = Self(1 << 9);
    /// Client is suspended via `suspend-client` (`suspended`).
    pub const SUSPENDED: Self = Self(1 << 10);
    /// Client terminal supports UTF-8 (`UTF-8`).
    pub const UTF8: Self = Self(1 << 11);
    /// Status line is hidden because the client is too short or in control
    /// mode.
    pub const STATUSOFF: Self = Self(1 << 12);
    /// Forces a status-line redraw on the next view build (`refresh-client
    /// -S`).
    pub const STATUSFORCE: Self = Self(1 << 13);
    /// Control client set an explicit client size (`refresh-client -C`).
    pub const SIZECHANGED: Self = Self(1 << 14);
    /// Control client set a per-window size (`refresh-client -C @id:WxH`).
    pub const WINDOWSIZECHANGED: Self = Self(1 << 15);
    /// Client is in the process of detaching.
    pub const DETACHING: Self = Self(1 << 16);
    /// Client transport has closed and is awaiting teardown.
    pub const DEAD: Self = Self(1 << 17);
    /// Status bar is frozen over a message or prompt.
    pub const FROZEN: Self = Self(1 << 18);
    pub(crate) const REDRAWSTATUS: Self = Self(1 << 19);

    pub(crate) const CHECK_MODES_SKIP_FLAGS: Self = Self(Self::CONTROL.0 | Self::SUSPENDED.0);
    pub(crate) const UNATTACHED_FLAGS: Self =
        Self(Self::DEAD.0 | Self::SUSPENDED.0 | Self::DETACHING.0);
    pub(crate) const NOSIZE_FLAGS: Self =
        Self(Self::DEAD.0 | Self::SUSPENDED.0 | Self::DETACHING.0);
    pub(crate) const CONTROL_IGNORE_FLAGS: Self =
        Self(Self::CONTROL_NOOUTPUT.0 | Self::UNATTACHED_FLAGS.0);

    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Returns `true` if every flag bit in `other` is set in `self`.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns `true` if `self` and `other` share at least one flag bit.
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    pub(crate) fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub(crate) fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ControlGuard {
    pub(crate) client: ClientId,
    pub(crate) time: i64,
    pub(crate) number: u32,
    pub(crate) source: CommandSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClientPaneState {
    pub(crate) pane: PaneId,
    pub(crate) off: bool,
    pub(crate) paused: bool,
}

/// Control-mode `%output` state for one control client and one pane.
///
/// Returned by [`Engine::control_pane_output`]. Mirrors tmux's
/// `control_write_output` checks so a host encoding PTY bytes with
/// `multiplexer-control` knows whether to emit `%output` or `%extended-output`
/// lines for a pane.
///
/// [`Engine::control_pane_output`]: crate::Engine::control_pane_output
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ControlPaneOutput {
    /// Whether the pane's window is linked in the client's attached session.
    pub in_session: bool,
    /// Whether client-wide output is suppressed (`no-output`, suspended,
    /// detaching, dead, or exiting).
    pub client_suppressed: bool,
    /// Whether per-pane output was turned off by `refresh-client -A %N:off`.
    pub off: bool,
    /// Whether per-pane output is paused by `refresh-client -A %N:pause`.
    pub paused: bool,
    /// Configured `pause-after` threshold in milliseconds when the client has
    /// the `pause-after` flag set (`%extended-output`), or `None` for plain
    /// `%output` lines.
    pub pause_after_ms: Option<u32>,
}

impl ControlPaneOutput {
    /// Returns `true` when the host should encode and write `%output` (or
    /// `%extended-output` when [`Self::pause_after_ms`] is `Some`) for this
    /// client and pane.
    pub const fn should_write(self) -> bool {
        self.in_session && !self.client_suppressed && !self.off && !self.paused
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubscriptionTargetKind {
    Session,
    Pane(PaneId),
    AllPanes,
    Window(WindowId),
    AllWindows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SubscriptionCacheKey {
    Session(SessionId),
    Window(SessionId, WindowId, u32),
    Pane(SessionId, WindowId, u32, PaneId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ControlSubscription {
    pub(crate) name: Vec<u8>,
    pub(crate) kind: SubscriptionTargetKind,
    pub(crate) format: Vec<u8>,
    pub(crate) last_values: Vec<(SubscriptionCacheKey, Vec<u8>)>,
}

/// Viewport offset and manual pan state for a client viewing a larger window.
///
/// Returned by [`Engine::client_pan_state`]. When the current window exceeds
/// the client viewport, tmux offsets the visible slice (`oox`, `ooy`, `osx`,
/// `osy`) to follow the active pane, or holds the manual pan coordinates
/// (`pan_ox`, `pan_oy`) set by `refresh-client -L/-R/-U/-D`.
///
/// [`Engine::client_pan_state`]: crate::Engine::client_pan_state
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClientPanState {
    /// Window currently pinned by manual panning, if any.
    pub pan_window: Option<WindowId>,
    /// Manual horizontal pan offset, in cells.
    pub pan_ox: u32,
    /// Manual vertical pan offset, in cells.
    pub pan_oy: u32,
    /// Active viewport left offset, in cells.
    pub oox: u32,
    /// Active viewport top offset, in cells.
    pub ooy: u32,
    /// Visible window width, in cells.
    pub osx: u32,
    /// Visible window height, in cells.
    pub osy: u32,
    /// Whether the viewport is smaller than the window on either axis.
    pub oflag: bool,
}

pub(crate) use crate::io::ClientTheme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanDirection {
    Center,
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Debug)]
pub(crate) struct SavedStatusSnapshot {
    pub(crate) status_style: multiplexer_view::CellStyle,
    pub(crate) lines: Vec<multiplexer_view::StatusDrawBuffer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClientPeerKind {
    ServerOwner,
    Credentials,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmittedPeer<'a> {
    ServerOwner,
    Credentials {
        uid: u32,
        gid: Option<u32>,
        user: Option<&'a [u8]>,
        access: AclAccess,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct ClientState {
    pub(crate) id: ClientId,
    pub(crate) flags: ClientFlags,
    pub(crate) pause_age_ms: u32,
    pub(crate) created_ms: u64,
    pub(crate) uid: Option<u32>,
    pub(crate) gid: Option<u32>,
    pub(crate) peer_kind: ClientPeerKind,
    pub(crate) user: Vec<u8>,
    pub(crate) termname: Vec<u8>,
    pub(crate) termtype: Vec<u8>,
    pub(crate) theme: Option<ClientTheme>,
    pub(crate) pid: u32,
    pub(crate) cell_width: u32,
    pub(crate) cell_height: u32,
    pub(crate) discarded: u64,
    pub(crate) written: u64,
    pub(crate) tty_started: bool,
    pub(crate) pan: ClientPanState,
    pub(crate) saved_status: Option<SavedStatusSnapshot>,
    pub(crate) environment: Vec<(Vec<u8>, Vec<u8>)>,
    pub(crate) window_sizes: Vec<(WindowId, u32, u32)>,
    pub(crate) pane_states: Vec<ClientPaneState>,
    pub(crate) subscriptions: Vec<ControlSubscription>,
    pub(crate) subscription_timer_armed: bool,
    pub(crate) guard_depth: u32,
    pub(crate) deferred_notifications: Vec<Vec<u8>>,
    pub(crate) stdin_consumed: bool,
    pub(crate) exit: Option<PendingExit>,
    command_line_pending: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingExit {
    reason: ClientExitReason,
    message: Option<Vec<u8>>,
    exec: Option<RequestKind>,
    request: Option<RequestKind>,
    prior: Option<PriorClientTarget>,
    owed_before_wait: bool,
}

impl ClientState {
    fn new(
        id: ClientId,
        kind: ClientKind,
        attached: bool,
        features: TerminalFeatures,
        created_ms: u64,
    ) -> Self {
        let mut flags = ClientFlags::FOCUSED;
        if kind == ClientKind::Control {
            flags.insert(ClientFlags::CONTROL);
            flags.insert(ClientFlags::STATUSOFF);
        }
        if features.contains(TerminalFeatures::UTF8) {
            flags.insert(ClientFlags::UTF8);
        }
        if attached {
            flags.insert(ClientFlags::ATTACHED);
        }
        Self {
            id,
            flags,
            pause_age_ms: 0,
            created_ms,
            uid: None,
            gid: None,
            peer_kind: ClientPeerKind::ServerOwner,
            user: Vec::new(),
            termname: DEFAULT_TERMNAME.to_vec(),
            termtype: Vec::new(),
            theme: None,
            pid: 0,
            cell_width: 0,
            cell_height: 0,
            discarded: 0,
            written: 0,
            tty_started: kind == ClientKind::Terminal && attached,
            pan: ClientPanState::default(),
            saved_status: None,
            environment: Vec::new(),
            window_sizes: Vec::new(),
            pane_states: Vec::new(),
            subscriptions: Vec::new(),
            subscription_timer_armed: false,
            guard_depth: 0,
            deferred_notifications: Vec::new(),
            stdin_consumed: false,
            exit: None,
            command_line_pending: !attached,
        }
    }

    pub(crate) const fn take_command_line_pending(&mut self) -> bool {
        mem::replace(&mut self.command_line_pending, false)
    }

    pub(crate) fn window_size(&self, window: WindowId) -> Option<(u32, u32)> {
        self.window_sizes
            .iter()
            .find(|&&(wid, _, _)| wid == window)
            .map(|&(_, sx, sy)| (sx, sy))
    }

    pub(crate) fn set_window_size(
        &mut self,
        window: WindowId,
        sx: u32,
        sy: u32,
    ) -> Result<(), &'static str> {
        if let Some(entry) = self
            .window_sizes
            .iter_mut()
            .find(|(wid, _, _)| *wid == window)
        {
            entry.1 = sx;
            entry.2 = sy;
            return Ok(());
        }
        if self.window_sizes.len() >= CONTROL_WINDOW_SIZES_MAX {
            return Err(DIFF_CONTROL_WINDOW_SIZES_MAX);
        }
        self.window_sizes.push((window, sx, sy));
        Ok(())
    }

    pub(crate) fn clear_window_size(&mut self, window: WindowId) {
        self.window_sizes.retain(|&(wid, _, _)| wid != window);
    }

    pub(crate) fn pane_state(&self, pane: PaneId) -> Option<&ClientPaneState> {
        self.pane_states.iter().find(|entry| entry.pane == pane)
    }

    pub(crate) fn pane_state_mut(&mut self, pane: PaneId) -> Option<&mut ClientPaneState> {
        self.pane_states.iter_mut().find(|entry| entry.pane == pane)
    }

    pub(crate) fn remove_pane_state(&mut self, pane: PaneId) {
        self.pane_states.retain(|entry| entry.pane != pane);
    }

    pub(crate) fn ensure_pane_state(
        &mut self,
        pane: PaneId,
    ) -> Result<&mut ClientPaneState, &'static str> {
        if let Some(index) = self.pane_states.iter().position(|entry| entry.pane == pane) {
            return Ok(&mut self.pane_states[index]);
        }
        if self.pane_states.len() >= CONTROL_PANE_STATES_MAX {
            return Err(DIFF_CONTROL_PANE_STATES_MAX);
        }
        self.pane_states.push(ClientPaneState {
            pane,
            off: false,
            paused: false,
        });
        let last = self.pane_states.len() - 1;
        Ok(&mut self.pane_states[last])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AclAccess {
    Write,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ServerAclEntry {
    kind: AccountKind,
    id: u32,
    access: AclAccess,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ServerAcl {
    entries: Vec<ServerAclEntry>,
    owner_uid: Option<u32>,
}

impl ServerAcl {
    pub(crate) const fn new() -> Self {
        Self {
            entries: Vec::new(),
            owner_uid: None,
        }
    }

    pub(crate) fn sync_owner(&mut self, uid: Option<u32>) {
        if self.owner_uid == uid {
            return;
        }
        if let Some(old_uid) = self.owner_uid
            && old_uid != 0
            && let Ok(pos) = self
                .entries
                .binary_search_by_key(&(AccountKind::User, old_uid), |e| (e.kind, e.id))
        {
            self.entries.remove(pos);
        }
        self.owner_uid = uid;
        if let Some(new_uid) = uid
            && new_uid != 0
        {
            match self
                .entries
                .binary_search_by_key(&(AccountKind::User, new_uid), |e| (e.kind, e.id))
            {
                Ok(pos) => {
                    self.entries[pos].access = AclAccess::Write;
                }
                Err(pos) => {
                    if self.entries.len() < SERVER_ACL_ENTRIES_MAX {
                        self.entries.insert(
                            pos,
                            ServerAclEntry {
                                kind: AccountKind::User,
                                id: new_uid,
                                access: AclAccess::Write,
                            },
                        );
                    }
                }
            }
        }
    }

    pub(crate) fn contains(&self, kind: AccountKind, id: u32) -> bool {
        if kind == AccountKind::User && (id == 0 || Some(id) == self.owner_uid) {
            return true;
        }
        self.entries
            .binary_search_by_key(&(kind, id), |e| (e.kind, e.id))
            .is_ok()
    }

    pub(crate) fn allow(&mut self, kind: AccountKind, id: u32) -> Result<(), &'static str> {
        if kind == AccountKind::User && id == 0 {
            return Ok(());
        }
        match self
            .entries
            .binary_search_by_key(&(kind, id), |e| (e.kind, e.id))
        {
            Ok(_) => Ok(()),
            Err(pos) => {
                if self.entries.len() >= SERVER_ACL_ENTRIES_MAX {
                    return Err(DIFF_SERVER_ACL_LIMIT);
                }
                self.entries.insert(
                    pos,
                    ServerAclEntry {
                        kind,
                        id,
                        access: AclAccess::Write,
                    },
                );
                Ok(())
            }
        }
    }

    pub(crate) fn deny(&mut self, kind: AccountKind, id: u32) -> bool {
        let Ok(pos) = self
            .entries
            .binary_search_by_key(&(kind, id), |e| (e.kind, e.id))
        else {
            return false;
        };
        self.entries.remove(pos);
        true
    }

    pub(crate) fn set_access(&mut self, kind: AccountKind, id: u32, access: AclAccess) -> bool {
        let Ok(pos) = self
            .entries
            .binary_search_by_key(&(kind, id), |e| (e.kind, e.id))
        else {
            return false;
        };
        self.entries[pos].access = access;
        true
    }

    pub(crate) fn check(&self, uid: u32, gid: Option<u32>) -> Option<AclAccess> {
        if uid == 0 || Some(uid) == self.owner_uid {
            return Some(AclAccess::Write);
        }
        if let Ok(pos) = self
            .entries
            .binary_search_by_key(&(AccountKind::User, uid), |e| (e.kind, e.id))
        {
            return Some(self.entries[pos].access);
        }
        if let Some(group_id) = gid
            && let Ok(pos) = self
                .entries
                .binary_search_by_key(&(AccountKind::Group, group_id), |e| (e.kind, e.id))
        {
            return Some(self.entries[pos].access);
        }
        None
    }

    pub(crate) fn listed_entries(&self) -> Vec<(AccountIdQuery, AclAccess)> {
        let mut out = Vec::with_capacity(self.entries.len());
        for entry in &self.entries {
            if entry.kind == AccountKind::User && entry.id == 0 {
                continue;
            }
            out.push((
                AccountIdQuery {
                    kind: entry.kind,
                    id: entry.id,
                },
                entry.access,
            ));
        }
        out
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ExitingClient {
    pub(crate) client: ClientId,
    remaining_guards: u32,
    pub(crate) deferred_notifications: Vec<Vec<u8>>,
    pub(crate) exit_line: Option<Vec<u8>>,
    pub(crate) end_request: Option<RequestKind>,
}

#[derive(Clone, Debug)]
pub(crate) struct ExitingClientFlush {
    pub(crate) deferred_notifications: Vec<Vec<u8>>,
    pub(crate) exit_line: Option<Vec<u8>>,
    pub(crate) end_request: Option<RequestKind>,
}

/// One entry from the server message log returned by [`Engine::message_log`].
///
/// [`Engine::message_log`]: crate::Engine::message_log
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageLogEntry<'a> {
    /// Monotonic sequence number assigned when the message was logged.
    pub number: u32,
    /// Timestamp when the message was logged, in milliseconds.
    pub time_ms: u64,
    pub text: &'a [u8],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MessageEntry {
    pub(crate) number: u32,
    pub(crate) time_ms: u64,
    pub(crate) text: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ClientStore {
    clients: Vec<ClientState>,
    window_latest: Vec<(WindowId, ClientId)>,
    pending_window_resizes: Vec<(WindowId, u32, u32)>,
    session_created_ms: Vec<(SessionId, u64)>,
    next_guard_number: u32,
    exiting_clients: Vec<ExitingClient>,
    messages: VecDeque<MessageEntry>,
    next_message_num: u32,
    active_events: Vec<ClientId>,
    cleared_other_last_session: bool,
    swept_session_upstream_skips: bool,
    left_without_session: Vec<ClientId>,
    dropped_deferred_notifications: u32,
    pub(crate) acl: ServerAcl,
}

impl ClientStore {
    pub(crate) const fn new() -> Self {
        Self {
            clients: Vec::new(),
            window_latest: Vec::new(),
            pending_window_resizes: Vec::new(),
            session_created_ms: Vec::new(),
            next_guard_number: 0,
            exiting_clients: Vec::new(),
            messages: VecDeque::new(),
            next_message_num: 0,
            active_events: Vec::new(),
            cleared_other_last_session: false,
            swept_session_upstream_skips: false,
            left_without_session: Vec::new(),
            dropped_deferred_notifications: 0,
            acl: ServerAcl::new(),
        }
    }

    pub(crate) const fn note_cleared_other_last_session(&mut self) {
        self.cleared_other_last_session = true;
    }

    pub(crate) const fn take_cleared_other_last_session(&mut self) -> bool {
        let was = self.cleared_other_last_session;
        self.cleared_other_last_session = false;
        was
    }

    fn note_left_without_session(&mut self, client: ClientId) {
        if !self.left_without_session.contains(&client) {
            self.left_without_session.push(client);
        }
    }

    pub(crate) fn take_left_without_session(&mut self, client: ClientId) -> bool {
        let before = self.left_without_session.len();
        self.left_without_session.retain(|&other| other != client);
        self.left_without_session.len() != before
    }

    const fn note_swept_session_upstream_skips(&mut self) {
        self.swept_session_upstream_skips = true;
    }

    pub(crate) const fn take_swept_session_upstream_skips(&mut self) -> bool {
        let was = self.swept_session_upstream_skips;
        self.swept_session_upstream_skips = false;
        was
    }

    pub(crate) const fn note_dropped_deferred_notifications(&mut self, count: u32) {
        self.dropped_deferred_notifications =
            self.dropped_deferred_notifications.saturating_add(count);
    }

    pub(crate) const fn take_dropped_deferred_notifications(&mut self) -> u32 {
        let count = self.dropped_deferred_notifications;
        self.dropped_deferred_notifications = 0;
        count
    }

    pub(crate) fn has_active_events(&self) -> bool {
        !self.active_events.is_empty()
    }

    pub(crate) fn drain_active_events(&mut self, out: &mut Vec<ClientId>) {
        out.clear();
        out.append(&mut self.active_events);
    }

    fn record_active_event(&mut self, client: ClientId) {
        if self.active_events.len() < multiplexer_state::CLIENTS_MAX as usize {
            self.active_events.push(client);
        }
    }

    pub(crate) fn get(&self, id: ClientId) -> Option<&ClientState> {
        let index = self.clients.binary_search_by_key(&id, |c| c.id).ok()?;
        Some(&self.clients[index])
    }

    pub(crate) fn get_mut(&mut self, id: ClientId) -> Option<&mut ClientState> {
        let index = self.clients.binary_search_by_key(&id, |c| c.id).ok()?;
        Some(&mut self.clients[index])
    }

    pub(crate) fn insert(&mut self, state: ClientState) {
        match self.clients.binary_search_by_key(&state.id, |c| c.id) {
            Ok(index) => self.clients[index] = state,
            Err(index) => self.clients.insert(index, state),
        }
    }

    pub(crate) fn remove(&mut self, id: ClientId) -> Option<ClientState> {
        let index = self.clients.binary_search_by_key(&id, |c| c.id).ok()?;
        Some(self.clients.remove(index))
    }

    pub(crate) fn pan_state(&self, id: ClientId) -> Option<ClientPanState> {
        self.get(id).map(|c| c.pan)
    }

    pub(crate) fn has_control_clients(&self) -> bool {
        self.clients
            .iter()
            .any(|c| c.flags.contains(ClientFlags::CONTROL))
    }

    pub(crate) fn set_window_latest(&mut self, window: WindowId, client: ClientId) -> bool {
        if let Some(entry) = self
            .window_latest
            .iter_mut()
            .find(|(wid, _)| *wid == window)
        {
            if entry.1 == client {
                return false;
            }
            entry.1 = client;
            return true;
        }
        self.window_latest.push((window, client));
        true
    }

    pub(crate) fn on_session_created(&mut self, session: SessionId, now_ms: u64) {
        if let Err(pos) = self
            .session_created_ms
            .binary_search_by_key(&session, |&(sid, _)| sid)
        {
            self.session_created_ms.insert(pos, (session, now_ms));
        }
    }

    pub(crate) fn on_session_closed(
        &mut self,
        session: SessionId,
        state: &State,
        metas: &mut [ClientMeta],
    ) {
        if let Ok(pos) = self
            .session_created_ms
            .binary_search_by_key(&session, |&(sid, _)| sid)
        {
            self.session_created_ms.remove(pos);
        }
        for meta in metas.iter_mut() {
            if meta.last_session == Some(session) {
                if state
                    .client(meta.id)
                    .and_then(|c| c.session)
                    .is_some_and(|s| s != session)
                {
                    self.cleared_other_last_session = true;
                }
                meta.last_session = None;
            }
        }
    }

    pub(crate) fn on_window_closed(&mut self, window: WindowId) {
        self.window_latest.retain(|&(wid, _)| wid != window);
        self.pending_window_resizes
            .retain(|&(wid, _, _)| wid != window);
        for client in &mut self.clients {
            client.window_sizes.retain(|&(wid, _, _)| wid != window);
            if client.pan.pan_window == Some(window) {
                client.pan.pan_window = None;
                client.pan.pan_ox = 0;
                client.pan.pan_oy = 0;
            }
        }
    }

    pub(crate) fn on_pane_closed(&mut self, pane: PaneId) {
        for client in &mut self.clients {
            client.pane_states.retain(|entry| entry.pane != pane);
        }
    }

    pub(crate) fn on_client_disconnected(&mut self, client: ClientId) {
        let _ = self.remove(client);
        self.window_latest.retain(|&(_, cid)| cid != client);
    }

    pub(crate) fn window_latest(&self, window: WindowId) -> Option<ClientId> {
        self.window_latest
            .iter()
            .find(|&&(wid, _)| wid == window)
            .map(|&(_, cid)| cid)
    }

    pub(crate) fn session_created_ms(&self, session: SessionId) -> u64 {
        self.session_created_ms
            .binary_search_by_key(&session, |&(sid, _)| sid)
            .ok()
            .map_or(0, |pos| self.session_created_ms[pos].1)
    }

    pub(crate) fn next_guard_number(&mut self) -> u32 {
        self.next_guard_number = self.next_guard_number.wrapping_add(1);
        self.next_guard_number
    }

    pub(crate) fn add_message(&mut self, time_ms: u64, text: Vec<u8>, limit: usize) -> bool {
        let capped = limit > MESSAGE_LOG_MAX && self.messages.len() >= MESSAGE_LOG_MAX;
        let cap = limit.min(MESSAGE_LOG_MAX);
        if cap == 0 {
            self.messages.clear();
            return false;
        }
        while self.messages.len() >= cap {
            let _ = self.messages.pop_front();
        }
        let number = self.next_message_num;
        self.next_message_num = self.next_message_num.wrapping_add(1);
        self.messages.push_back(MessageEntry {
            number,
            time_ms,
            text,
        });
        capped
    }

    pub(crate) fn messages(&self) -> impl Iterator<Item = MessageLogEntry<'_>> {
        self.messages.iter().map(|entry| MessageLogEntry {
            number: entry.number,
            time_ms: entry.time_ms,
            text: entry.text.as_slice(),
        })
    }

    pub(crate) fn messages_rev(&self) -> impl Iterator<Item = &MessageEntry> {
        self.messages.iter().rev()
    }

    pub(crate) fn stash_exiting_client(
        &mut self,
        client: ClientId,
        remaining_guards: u32,
        lines: Vec<Vec<u8>>,
        exit_line: Option<Vec<u8>>,
        end_request: Option<RequestKind>,
    ) {
        if lines.is_empty() && exit_line.is_none() && end_request.is_none() {
            return;
        }
        if let Some(entry) = self
            .exiting_clients
            .iter_mut()
            .find(|entry| entry.client == client)
        {
            entry.remaining_guards = entry.remaining_guards.max(remaining_guards);
            entry.deferred_notifications.extend(lines);
            if exit_line.is_some() {
                entry.exit_line = exit_line;
            }
            if end_request.is_some() {
                entry.end_request = end_request;
            }
        } else {
            self.exiting_clients.push(ExitingClient {
                client,
                remaining_guards,
                deferred_notifications: lines,
                exit_line,
                end_request,
            });
        }
    }

    pub(crate) fn finish_exiting_guard(&mut self, client: ClientId) -> Option<ExitingClientFlush> {
        let pos = self
            .exiting_clients
            .iter()
            .position(|entry| entry.client == client)?;
        let entry = &mut self.exiting_clients[pos];
        entry.remaining_guards = entry.remaining_guards.saturating_sub(1);
        if entry.remaining_guards > 0 {
            return None;
        }
        let finished = self.exiting_clients.remove(pos);
        Some(ExitingClientFlush {
            deferred_notifications: finished.deferred_notifications,
            exit_line: finished.exit_line,
            end_request: finished.end_request,
        })
    }

    pub(crate) const fn has_exiting_clients(&self) -> bool {
        !self.exiting_clients.is_empty()
    }

    pub(crate) fn has_exiting_client(&self, client: ClientId) -> bool {
        self.exiting_clients
            .iter()
            .any(|entry| entry.client == client)
    }

    pub(crate) fn take_orphaned_exiting_clients(
        &mut self,
        mut is_orphaned: impl FnMut(ClientId) -> bool,
    ) -> Vec<ExitingClient> {
        let mut orphaned = Vec::new();
        let mut idx = 0usize;
        while idx < self.exiting_clients.len() {
            if is_orphaned(self.exiting_clients[idx].client) {
                orphaned.push(self.exiting_clients.remove(idx));
            } else {
                idx += 1;
            }
        }
        orphaned
    }

    pub(crate) fn clear_exiting_client(&mut self, client: ClientId) {
        self.exiting_clients.retain(|entry| entry.client != client);
    }

    pub(crate) fn store_exiting_request(
        &mut self,
        client: ClientId,
        request: RequestKind,
    ) -> Option<RequestKind> {
        if let Some(entry) = self
            .exiting_clients
            .iter_mut()
            .find(|entry| entry.client == client)
        {
            entry.end_request = Some(request);
            None
        } else {
            Some(request)
        }
    }

    pub(crate) fn has_pending_deferred_resize(&self, window: WindowId) -> Option<(u32, u32)> {
        self.pending_window_resizes
            .iter()
            .find(|&&(wid, _, _)| wid == window)
            .map(|&(_, sx, sy)| (sx, sy))
    }

    pub(crate) fn set_pending_deferred_resize(&mut self, window: WindowId, sx: u32, sy: u32) {
        if let Some(entry) = self
            .pending_window_resizes
            .iter_mut()
            .find(|(wid, _, _)| *wid == window)
        {
            entry.1 = sx;
            entry.2 = sy;
        } else {
            self.pending_window_resizes.push((window, sx, sy));
        }
    }

    pub(crate) fn has_pending_deferred_resizes(&self) -> bool {
        !self.pending_window_resizes.is_empty()
    }

    pub(crate) fn clear_pending_deferred_resize(&mut self, window: WindowId) {
        self.pending_window_resizes
            .retain(|&(wid, _, _)| wid != window);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortOrder {
    Activity,
    Creation,
    Index,
    Modifier,
    Name,
    Order,
    Size,
    Z,
    End,
}

impl SortOrder {
    pub(crate) fn parse(raw: Option<&[u8]>) -> Self {
        let Some(value) = raw else {
            return Self::End;
        };
        if value.eq_ignore_ascii_case(b"activity") {
            Self::Activity
        } else if value.eq_ignore_ascii_case(b"creation") {
            Self::Creation
        } else if value.eq_ignore_ascii_case(b"index") || value.eq_ignore_ascii_case(b"key") {
            Self::Index
        } else if value.eq_ignore_ascii_case(b"modifier") {
            Self::Modifier
        } else if value.eq_ignore_ascii_case(b"name") || value.eq_ignore_ascii_case(b"title") {
            Self::Name
        } else if value.eq_ignore_ascii_case(b"order") {
            Self::Order
        } else if value.eq_ignore_ascii_case(b"size") {
            Self::Size
        } else if value.eq_ignore_ascii_case(b"z") {
            Self::Z
        } else {
            Self::End
        }
    }
}

pub(crate) fn sort_clients(
    stores: &Stores,
    clients: &mut [ClientId],
    order: SortOrder,
    reversed: bool,
) {
    if clients.len() < 2 || order == SortOrder::End {
        return;
    }
    if order == SortOrder::Order {
        if reversed {
            clients.reverse();
        }
        return;
    }
    crate::small_sort::sort_stable_by(clients, |&a, &b| {
        let ord = cmp_clients(stores, a, b, order);
        if reversed { ord.reverse() } else { ord }
    });
}

fn cmp_clients(stores: &Stores, a: ClientId, b: ClientId, order: SortOrder) -> Ordering {
    let Some(ca) = stores.state.client(a) else {
        return Ordering::Equal;
    };
    let Some(cb) = stores.state.client(b) else {
        return Ordering::Equal;
    };
    let mut ord = match order {
        SortOrder::Name => ca.name.cmp(cb.name),
        SortOrder::Size => {
            let ma = stores
                .client_meta(a)
                .map_or((0, 0), |m| (m.width, m.height));
            let mb = stores
                .client_meta(b)
                .map_or((0, 0), |m| (m.width, m.height));
            ma.0.cmp(&mb.0).then_with(|| ma.1.cmp(&mb.1))
        }
        SortOrder::Creation => {
            let ta = stores.client_store.get(a).map_or(0, |c| c.created_ms);
            let tb = stores.client_store.get(b).map_or(0, |c| c.created_ms);
            ta.cmp(&tb)
        }
        SortOrder::Activity => cb.activity.cmp(&ca.activity),
        SortOrder::Index
        | SortOrder::Modifier
        | SortOrder::Order
        | SortOrder::Z
        | SortOrder::End => Ordering::Equal,
    };
    if ord == Ordering::Equal {
        ord = ca.name.cmp(cb.name);
    }
    ord
}

pub(crate) fn sort_sessions(
    stores: &Stores,
    sessions: &mut [SessionId],
    order: SortOrder,
    reversed: bool,
) {
    if sessions.len() < 2 || order == SortOrder::End {
        return;
    }
    if order == SortOrder::Order {
        if reversed {
            sessions.reverse();
        }
        return;
    }
    crate::small_sort::sort_stable_by(sessions, |&a, &b| {
        let ord = cmp_sessions(stores, a, b, order);
        if reversed { ord.reverse() } else { ord }
    });
}

fn cmp_sessions(stores: &Stores, a: SessionId, b: SessionId, order: SortOrder) -> Ordering {
    let Some(sa) = stores.state.session(a) else {
        return Ordering::Equal;
    };
    let Some(sb) = stores.state.session(b) else {
        return Ordering::Equal;
    };
    let mut ord = match order {
        SortOrder::Index => a.raw().cmp(&b.raw()),
        SortOrder::Creation => stores
            .client_store
            .session_created_ms(a)
            .cmp(&stores.client_store.session_created_ms(b)),
        SortOrder::Activity => {
            let aa = stores.state.session_activity(a);
            let ab = stores.state.session_activity(b);
            ab.cmp(&aa)
        }
        SortOrder::Name => sa.name.cmp(sb.name),
        SortOrder::Modifier
        | SortOrder::Order
        | SortOrder::Size
        | SortOrder::Z
        | SortOrder::End => Ordering::Equal,
    };
    if ord == Ordering::Equal {
        ord = sa.name.cmp(sb.name);
    }
    ord
}

pub(crate) fn format_client_flags(flags: ClientFlags, pause_age_ms: u32, out: &mut Vec<u8>) {
    let start = out.len();
    let pairs: &[(ClientFlags, &[u8])] = &[
        (ClientFlags::ATTACHED, b"attached,"),
        (ClientFlags::FOCUSED, b"focused,"),
        (ClientFlags::CONTROL, b"control-mode,"),
        (ClientFlags::IGNORESIZE, b"ignore-size,"),
        (ClientFlags::NO_DETACH_ON_DESTROY, b"no-detach-on-destroy,"),
        (ClientFlags::CONTROL_NOOUTPUT, b"no-output,"),
        (ClientFlags::CONTROL_WAITEXIT, b"wait-exit,"),
        (ClientFlags::CONTROL_NEWLAYOUTS, b"new-layouts,"),
    ];
    for &(bit, text) in pairs {
        if flags.contains(bit) {
            out.extend_from_slice(text);
        }
    }
    if flags.contains(ClientFlags::CONTROL_PAUSEAFTER) {
        push_display(out, format_args!("pause-after={},", pause_age_ms / 1_000));
    }
    let tail: &[(ClientFlags, &[u8])] = &[
        (ClientFlags::READONLY, b"read-only,"),
        (ClientFlags::SUSPENDED, b"suspended,"),
        (ClientFlags::UTF8, b"UTF-8,"),
    ];
    for &(bit, text) in tail {
        if flags.contains(bit) {
            out.extend_from_slice(text);
        }
    }
    if out.len() > start {
        let _ = out.pop();
    }
}

pub(crate) fn apply_client_flags(client: &mut ClientState, raw: &[u8]) {
    let slice = c_string_prefix(raw);
    for token in slice.split(|&byte| byte == b',') {
        let (negated, name) = match token.strip_prefix(b"!") {
            Some(rest) => (true, rest),
            None => (false, token),
        };
        let mut flag = if client.flags.contains(ClientFlags::CONTROL) {
            parse_control_flag(client, name)
        } else {
            ClientFlags::NONE
        };
        if name == b"read-only" {
            flag = ClientFlags::READONLY;
        } else if name == b"ignore-size" {
            flag = ClientFlags::IGNORESIZE;
        } else if name == b"no-detach-on-destroy" {
            flag = ClientFlags::NO_DETACH_ON_DESTROY;
        }
        if flag == ClientFlags::NONE {
            continue;
        }
        if negated {
            if client.flags.contains(ClientFlags::READONLY) {
                flag.remove(ClientFlags::READONLY);
            }
            client.flags.remove(flag);
        } else {
            client.flags.insert(flag);
        }
        if flag == ClientFlags::CONTROL_NOOUTPUT {
            client.pane_states.clear();
        }
    }
}

fn parse_control_flag(client: &mut ClientState, name: &[u8]) -> ClientFlags {
    if name == b"pause-after" {
        client.pause_age_ms = 0;
        return ClientFlags::CONTROL_PAUSEAFTER;
    }
    if let Some(rest) = name.strip_prefix(b"pause-after=")
        && let Some(secs) = parse_leading_u32(rest)
    {
        client.pause_age_ms = secs.saturating_mul(1_000);
        return ClientFlags::CONTROL_PAUSEAFTER;
    }
    if name == b"no-output" {
        return ClientFlags::CONTROL_NOOUTPUT;
    }
    if name == b"wait-exit" {
        return ClientFlags::CONTROL_WAITEXIT;
    }
    if name == b"new-layouts" {
        return ClientFlags::CONTROL_NEWLAYOUTS;
    }
    ClientFlags::NONE
}

pub(crate) fn parse_leading_u32(bytes: &[u8]) -> Option<u32> {
    parse_leading_u32_with_rest(bytes).map(|(val, _)| val)
}

pub(crate) fn parse_leading_u32_with_rest(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let trimmed = trim_ascii_whitespace_start(bytes);
    let end = trimmed
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(trimmed.len());
    if end == 0 {
        return None;
    }
    let text = std::str::from_utf8(&trimmed[..end]).ok()?;
    let val = text.parse::<u32>().ok()?;
    Some((val, &trimmed[end..]))
}

pub(crate) fn parse_wxh_prefix(raw: &[u8], sep: u8) -> Option<(u32, u32)> {
    let slice = c_string_prefix(raw);
    let (left, rest) = parse_leading_u32_with_rest(slice)?;
    let after_sep = rest.strip_prefix(&[sep])?;
    let (right, _) = parse_leading_u32_with_rest(after_sep)?;
    Some((left, right))
}

pub(crate) fn parse_control_window_size_prefix(
    raw: &[u8],
) -> Option<(WindowId, Option<(u32, u32)>)> {
    let slice = c_string_prefix(raw);
    let after_at = slice.strip_prefix(b"@")?;
    let (wid_num, rest) = parse_leading_u32_with_rest(after_at)?;
    let after_colon = rest.strip_prefix(b":")?;
    let size = parse_wxh_prefix(after_colon, b'x');
    Some((WindowId::new(wid_num), size))
}

pub(crate) fn is_control_client(stores: &Stores, client: ClientId) -> bool {
    stores
        .client_store
        .get(client)
        .is_some_and(|c| c.flags.contains(ClientFlags::CONTROL))
}

fn receives_control_notifications(stores: &Stores, client: ClientId) -> bool {
    stores.client_store.get(client).is_some_and(|c| {
        c.flags.contains(ClientFlags::CONTROL) && !c.flags.contains(ClientFlags::DETACHING)
    })
}

pub(crate) fn control_pane_output(
    stores: &Stores,
    client: ClientId,
    pane: PaneId,
) -> Option<ControlPaneOutput> {
    let client_snap = stores.state.client(client)?;
    let pane_snap = stores.state.pane(pane)?;
    let cs = stores.client_store.get(client)?;
    if !cs.flags.contains(ClientFlags::CONTROL) {
        return None;
    }
    let in_session = client_snap
        .session
        .is_some_and(|sid| stores.state.session_has_window(sid, pane_snap.window));
    let client_suppressed =
        cs.flags.intersects(ClientFlags::CONTROL_IGNORE_FLAGS) || cs.exit.is_some();
    let (off, paused) = cs
        .pane_state(pane)
        .map_or((false, false), |entry| (entry.off, entry.paused));
    let pause_after_ms = cs
        .flags
        .contains(ClientFlags::CONTROL_PAUSEAFTER)
        .then_some(cs.pause_age_ms);
    Some(ControlPaneOutput {
        in_session,
        client_suppressed,
        off,
        paused,
        pause_after_ms,
    })
}

pub(crate) fn update_client_environment(
    stores: &mut Stores,
    client: ClientId,
    env: &[(Vec<u8>, Vec<u8>)],
) {
    let Some(cs) = stores.client_store.get_mut(client) else {
        return;
    };
    let cap = environment::VARIABLES_MAX as usize;
    cs.environment.clear();
    let mut tmux_pane = None;
    for (name, value) in env.iter().take(cap) {
        if name.as_slice() == b"TMUX_PANE" {
            tmux_pane = Some(value.as_slice());
        }
        cs.environment.push((name.clone(), value.clone()));
    }
    let bounded = tmux_pane.filter(|value| value.len() <= multiplexer_state::NAME_BYTES_MAX);
    drop(stores.state.set_client_tmux_pane(client, bounded));
}

pub(crate) fn set_client_theme(stores: &mut Stores, client: ClientId, theme: ClientTheme) -> bool {
    if let Some(cs) = stores.client_store.get_mut(client) {
        let changed = cs.theme != Some(theme);
        cs.theme = Some(theme);
        return changed;
    }
    false
}

pub(crate) fn update_client_offset(stores: &mut Stores, client: ClientId) {
    let is_control = is_control_client(stores, client);
    let session = stores.state.client(client).and_then(|c| c.session);
    let window_id = session.and_then(|sid| active_window_of_session(&stores.state, sid));
    let Some(wid) = window_id.filter(|_| !is_control) else {
        if let Some(cs) = stores.client_store.get_mut(client) {
            cs.pan = ClientPanState::default();
        }
        return;
    };
    let Some(win) = stores.state.window(wid) else {
        return;
    };
    let (win_w, win_h, active_pane) = (win.width, win.height, win.active_pane);
    let pane_rect = stores.state.pane(active_pane).map(|p| p.rect);
    let meta = stores.client_meta(client);
    let cx = meta.map_or(DEFAULT_WIDTH, |m| m.width);
    let cy_raw = meta.map_or(DEFAULT_HEIGHT, |m| m.height);
    let cy = cy_raw.saturating_sub(status_line_size_for_client(stores, client));

    let Some(cs) = stores.client_store.get_mut(client) else {
        return;
    };
    let old = cs.pan;
    if cx >= win_w && cy >= win_h {
        cs.pan = ClientPanState {
            pan_window: None,
            pan_ox: 0,
            pan_oy: 0,
            oox: 0,
            ooy: 0,
            osx: win_w,
            osy: win_h,
            oflag: false,
        };
    } else if cs.pan.pan_window == Some(wid) {
        cs.pan.oflag = true;
        let horiz_max = win_w.saturating_sub(cx);
        let vert_max = win_h.saturating_sub(cy);
        cs.pan.pan_ox = cs.pan.pan_ox.min(horiz_max);
        cs.pan.pan_oy = cs.pan.pan_oy.min(vert_max);
        cs.pan.oox = cs.pan.pan_ox;
        cs.pan.ooy = cs.pan.pan_oy;
        cs.pan.osx = cx.min(win_w);
        cs.pan.osy = cy.min(win_h);
    } else {
        cs.pan.oflag = true;
        let (px, py, pw, ph) =
            pane_rect.map_or((0, 0, win_w, win_h), |r| (r.x, r.y, r.width, r.height));
        let (oox, osx) = compute_axis_offset(win_w, cx, px, pw);
        let (ooy, osy) = compute_axis_offset(win_h, cy, py, ph);
        cs.pan.oox = oox;
        cs.pan.ooy = ooy;
        cs.pan.osx = osx;
        cs.pan.osy = osy;
    }
    let changed = cs.pan.oox != old.oox
        || cs.pan.ooy != old.ooy
        || cs.pan.osx != old.osx
        || cs.pan.osy != old.osy;
    if changed {
        stores.mark_status_client(client);
    }
}

fn compute_axis_offset(win_len: u32, client_len: u32, pane_pos: u32, pane_len: u32) -> (u32, u32) {
    if client_len >= win_len {
        return (0, win_len);
    }
    let mut off = if pane_len >= client_len {
        pane_pos
    } else {
        let pad = (client_len - pane_len) / 2;
        pane_pos.saturating_sub(pad)
    };
    let max_off = win_len.saturating_sub(client_len);
    if off > max_off {
        off = max_off;
    }
    (off, client_len)
}

pub(crate) fn pan_client(
    stores: &mut Stores,
    client: ClientId,
    direction: PanDirection,
    adjust: u32,
) -> bool {
    if direction == PanDirection::Center {
        if let Some(cs) = stores.client_store.get_mut(client) {
            cs.pan.pan_window = None;
            cs.pan.pan_ox = 0;
            cs.pan.pan_oy = 0;
        }
        update_client_offset(stores, client);
        return true;
    }
    let session = stores.state.client(client).and_then(|c| c.session);
    let Some(wid) = session.and_then(|sid| active_window_of_session(&stores.state, sid)) else {
        return false;
    };
    let need_init = stores
        .client_store
        .get(client)
        .is_some_and(|cs| cs.pan.pan_window != Some(wid));
    if need_init {
        update_client_offset(stores, client);
        if let Some(cs) = stores.client_store.get_mut(client) {
            cs.pan.pan_window = Some(wid);
            cs.pan.pan_ox = cs.pan.oox;
            cs.pan.pan_oy = cs.pan.ooy;
        }
    }
    if let Some(cs) = stores.client_store.get_mut(client) {
        match direction {
            PanDirection::Left => cs.pan.pan_ox = cs.pan.pan_ox.saturating_sub(adjust),
            PanDirection::Right => cs.pan.pan_ox = cs.pan.pan_ox.saturating_add(adjust),
            PanDirection::Up => cs.pan.pan_oy = cs.pan.pan_oy.saturating_sub(adjust),
            PanDirection::Down => cs.pan.pan_oy = cs.pan.pan_oy.saturating_add(adjust),
            PanDirection::Center => {}
        }
    }
    update_client_offset(stores, client);
    true
}

pub(crate) fn parse_u32_exact(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse::<u32>().ok()
}

fn trim_ascii_whitespace_start(bytes: &[u8]) -> &[u8] {
    let pos = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[pos..]
}

pub(crate) fn c_string_prefix(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&b| b == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

pub(crate) fn default_key_table(stores: &Stores, session: Option<SessionId>) -> Vec<u8> {
    let node = match session {
        Some(sid) => Node::Session(OptSessionId(sid.raw())),
        None => Node::GlobalSession,
    };
    if let Some((_, entry)) = stores.options.get(node, b"key-table")
        && let OptionValue::Scalar(ScalarValue::String(value)) = &entry.value
        && !value.is_empty()
    {
        return value.clone();
    }
    DEFAULT_KEY_TABLE.to_vec()
}

pub(crate) fn session_status_lines(stores: &Stores, session: SessionId) -> u32 {
    let node = Node::Session(OptSessionId(session.raw()));
    let Some((_, entry)) = stores.options.get(node, b"status") else {
        return 1;
    };
    match entry.value {
        OptionValue::Scalar(ScalarValue::Choice(choice)) => choice,
        OptionValue::Scalar(ScalarValue::Flag(flag)) => u32::from(flag),
        OptionValue::Scalar(ScalarValue::Number(num)) => u32::try_from(num).unwrap_or(0),
        _ => 1,
    }
}

pub(crate) fn option_number(stores: &Stores, node: Node, name: &[u8], fallback: i64) -> i64 {
    let Some((_, entry)) = stores.options.get(node, name) else {
        return fallback;
    };
    scalar_number(&entry.value, fallback)
}

fn scalar_number(value: &OptionValue, fallback: i64) -> i64 {
    match *value {
        OptionValue::Scalar(ScalarValue::Number(num)) => num,
        OptionValue::Scalar(ScalarValue::Choice(choice)) => i64::from(choice),
        OptionValue::Scalar(ScalarValue::Flag(flag)) => i64::from(flag),
        _ => fallback,
    }
}

pub(crate) fn option_string<'a>(stores: &'a Stores, node: Node, name: &[u8]) -> Option<&'a [u8]> {
    let (_, entry) = stores.options.get(node, name)?;
    match &entry.value {
        OptionValue::Scalar(ScalarValue::String(bytes)) => Some(bytes.as_slice()),
        _ => None,
    }
}

pub(crate) fn message_limit(stores: &Stores) -> usize {
    let num = option_number(stores, Node::Server, b"message-limit", 100);
    usize::try_from(num).unwrap_or(0)
}

pub(crate) fn update_session_environment(
    stores: &mut Stores,
    session: SessionId,
    caller_env: &[(Vec<u8>, Vec<u8>)],
) {
    let node = Node::Session(OptSessionId(session.raw()));
    let patterns: Vec<Vec<u8>> = match stores.options.get(node, b"update-environment") {
        Some((_, entry)) => entry
            .array_items()
            .iter()
            .filter_map(|item| match &item.value {
                ScalarValue::String(bytes) if !bytes.is_empty() => Some(bytes.clone()),
                _ => None,
            })
            .collect(),
        None => Vec::new(),
    };
    if patterns.is_empty() {
        return;
    }
    let Some(target_env) = stores
        .environment
        .session_mut(environment::SessionKey::new(session.raw()))
    else {
        return;
    };
    for pattern in &patterns {
        if let Some(name) = pattern.strip_prefix(b"-") {
            let _ = target_env.unset(name);
            continue;
        }
        let mut matched = false;
        for (name, value) in caller_env {
            if glob::matches(pattern, name).unwrap_or(false) {
                if target_env
                    .set(name, value, environment::Visibility::Visible)
                    .is_err()
                {
                    break;
                }
                matched = true;
            }
        }
        if !matched && !has_glob_meta(pattern) {
            let _cleared = target_env.clear(pattern).is_ok();
        }
    }
}

fn has_glob_meta(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .any(|&b| matches!(b, b'*' | b'?' | b'[' | b'\\'))
}

pub(crate) fn emit_request(
    output: &mut Output,
    next_request_id: &mut u64,
    kind: RequestKind,
) -> RequestId {
    let request_id = allocate_request_id(next_request_id);
    output.push_request(Request {
        id: request_id,
        kind,
    });
    request_id
}

pub(crate) fn emit_client_end_request(
    output: &mut Output,
    next_request_id: &mut u64,
    kind: RequestKind,
) -> RequestId {
    let request_id = allocate_request_id(next_request_id);
    output.push_client_end(Request {
        id: request_id,
        kind,
    });
    request_id
}

pub(crate) fn emit_staged_requests(
    output: &mut Output,
    next_request_id: &mut u64,
    staged: &mut StagedRequests,
) {
    output.record_dropped_requests(staged.take_dropped());
    for entry in staged.drain() {
        match entry.room {
            RequestRoom::Ordinary => {
                emit_request(output, next_request_id, entry.kind);
            }
            RequestRoom::ClientEnd => {
                emit_client_end_request(output, next_request_id, entry.kind);
            }
        }
    }
}

pub(crate) fn encode_notification_line(notification: &Notification<'_>) -> Option<Vec<u8>> {
    let mut stack = [0_u8; 512];
    match write_notification(notification, &mut stack) {
        Ok(Some(written)) => Some(strip_trailing_lf(&stack[..written])),
        Ok(None) => None,
        Err(err) => {
            let mut heap = vec![0_u8; err.required];
            let written = write_notification(notification, &mut heap).ok()??;
            Some(strip_trailing_lf(&heap[..written]))
        }
    }
}

pub(crate) fn encode_guard_line(guard: &Guard) -> Vec<u8> {
    let mut buf = [0_u8; GUARD_LINE_LEN_MAX];
    let written = write_guard(guard, &mut buf).expect("GUARD_LINE_LEN_MAX fits every guard line");
    strip_trailing_lf(&buf[..written])
}

fn strip_trailing_lf(bytes: &[u8]) -> Vec<u8> {
    bytes.strip_suffix(b"\n").unwrap_or(bytes).to_vec()
}

pub(crate) fn begin_control_guard(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    client: Option<ClientId>,
    now_ms: u64,
    source: CommandSource,
) -> Option<ControlGuard> {
    let cid = client?;
    let is_control = stores
        .client_store
        .get(cid)
        .is_some_and(|c| c.flags.contains(ClientFlags::CONTROL));
    if !is_control {
        return None;
    }
    if output.remaining_request_capacity() < 2 {
        output.record_dropped_requests(2);
        return None;
    }
    let number = stores.client_store.next_guard_number();
    let time = i64::try_from(now_ms / 1_000).unwrap_or(i64::MAX);
    let guard = Guard {
        kind: GuardKind::Begin,
        time: GuardTime::new(time),
        number: CommandNumber::new(number),
        source,
    };
    let line = encode_guard_line(&guard);
    let id = allocate_request_id(next_request_id);
    let req = Request {
        id,
        kind: RequestKind::ClientBytes {
            client: cid,
            kind: ClientBytesKind::Control,
            data: line,
        },
    };
    let placed = output.push_guard_begin(req);
    assert!(placed, "guard begin room verified before allocation");
    if let Some(cs) = stores.client_store.get_mut(cid) {
        cs.guard_depth = cs.guard_depth.saturating_add(1);
    }
    Some(ControlGuard {
        client: cid,
        time,
        number,
        source,
    })
}

pub(crate) fn finish_control_guard(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    guard: Option<ControlGuard>,
    is_error: bool,
) {
    let Some(active) = guard else {
        return;
    };
    let line = encode_guard_line(&Guard {
        kind: if is_error {
            GuardKind::Error
        } else {
            GuardKind::End
        },
        time: GuardTime::new(active.time),
        number: CommandNumber::new(active.number),
        source: active.source,
    });
    let id = allocate_request_id(next_request_id);
    output.push_guard_end(Request {
        id,
        kind: RequestKind::ClientBytes {
            client: active.client,
            kind: ClientBytesKind::Control,
            data: line,
        },
    });
    let flush = if let Some(cs) = stores.client_store.get_mut(active.client) {
        cs.guard_depth = cs.guard_depth.saturating_sub(1);
        if cs.guard_depth == 0 {
            Some(ExitingClientFlush {
                deferred_notifications: std::mem::take(&mut cs.deferred_notifications),
                exit_line: None,
                end_request: None,
            })
        } else {
            None
        }
    } else {
        stores.client_store.finish_exiting_guard(active.client)
    };
    if let Some(flush) = flush {
        emit_exiting_client(output, next_request_id, active.client, flush);
    }
}

pub(crate) fn emit_exiting_client(
    output: &mut Output,
    next_request_id: &mut u64,
    client: ClientId,
    flush: ExitingClientFlush,
) {
    for pending in flush.deferred_notifications {
        emit_request(
            output,
            next_request_id,
            RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data: pending,
            },
        );
    }
    if let Some(exit_line) = flush.exit_line {
        emit_client_end_request(
            output,
            next_request_id,
            RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data: exit_line,
            },
        );
    }
    if let Some(req) = flush.end_request {
        emit_client_end_request(output, next_request_id, req);
    }
}

pub(crate) fn emit_control_parse_error(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    client: Option<ClientId>,
    now_ms: u64,
    message: &[u8],
) {
    let Some(guard) = begin_control_guard(
        stores,
        output,
        next_request_id,
        client,
        now_ms,
        CommandSource::Control,
    ) else {
        return;
    };
    let mut line = Vec::with_capacity(b"parse error: ".len() + message.len());
    line.extend_from_slice(b"parse error: ");
    line.extend_from_slice(message);
    emit_request(
        output,
        next_request_id,
        RequestKind::ClientBytes {
            client: guard.client,
            kind: ClientBytesKind::Control,
            data: line,
        },
    );
    finish_control_guard(stores, output, next_request_id, Some(guard), true);
}

pub(crate) enum ControlSink<'a> {
    Output {
        output: &'a mut Output,
        next_request_id: &'a mut u64,
    },
    Requests {
        requests: &'a mut StagedRequests,
        dropped_notifications: u32,
    },
}

impl<'a> ControlSink<'a> {
    pub(crate) const fn from_output(output: &'a mut Output, next_request_id: &'a mut u64) -> Self {
        Self::Output {
            output,
            next_request_id,
        }
    }

    pub(crate) const fn from_requests(requests: &'a mut StagedRequests) -> Self {
        Self::Requests {
            requests,
            dropped_notifications: 0,
        }
    }

    pub(crate) fn emit_request(&mut self, kind: RequestKind) {
        match self {
            Self::Output {
                output,
                next_request_id,
            } => {
                emit_request(output, next_request_id, kind);
            }
            Self::Requests { requests, .. } => {
                requests.push_ordinary(kind);
            }
        }
    }

    pub(crate) fn emit_client_end(&mut self, kind: RequestKind) {
        match self {
            Self::Output {
                output,
                next_request_id,
            } => {
                emit_client_end_request(output, next_request_id, kind);
            }
            Self::Requests { requests, .. } => {
                requests.push_client_end(kind);
            }
        }
    }

    fn note_dropped_notification(&mut self) {
        match self {
            Self::Output { output, .. } => {
                output.push_difference(Difference::new(DIFF_DEFERRED_NOTIFICATIONS_MAX));
            }
            Self::Requests {
                dropped_notifications,
                ..
            } => {
                *dropped_notifications = dropped_notifications.saturating_add(1);
            }
        }
    }

    pub(crate) fn finish(self, stores: &mut Stores) {
        if let Self::Requests {
            dropped_notifications,
            ..
        } = self
        {
            stores
                .client_store
                .note_dropped_deferred_notifications(dropped_notifications);
        }
    }
}

fn deliver_control_line_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    client: ClientId,
    line: Vec<u8>,
) {
    if let Some(cs) = stores.client_store.get_mut(client) {
        if !cs.flags.contains(ClientFlags::CONTROL) {
            return;
        }
        if cs.guard_depth > 0 {
            if cs.deferred_notifications.len() >= DEFERRED_NOTIFICATIONS_MAX {
                sink.note_dropped_notification();
                return;
            }
            cs.deferred_notifications.push(line);
            return;
        }
    }
    sink.emit_request(RequestKind::ClientBytes {
        client,
        kind: ClientBytesKind::Control,
        data: line,
    });
}

fn deliver_control_notification_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    client: ClientId,
    notification: &Notification<'_>,
) {
    if let Some(line) = encode_notification_line(notification) {
        deliver_control_line_into(stores, sink, client, line);
    }
}

pub(crate) fn deliver_control_line(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    client: ClientId,
    line: Vec<u8>,
) {
    let mut sink = ControlSink::from_output(output, next_request_id);
    deliver_control_line_into(stores, &mut sink, client, line);
}

pub(crate) fn write_control_line(
    output: &mut Output,
    next_request_id: &mut u64,
    client: ClientId,
    line: Vec<u8>,
) {
    let id = allocate_request_id(next_request_id);
    output.push_request(Request {
        id,
        kind: RequestKind::ClientBytes {
            client,
            kind: ClientBytesKind::Control,
            data: line,
        },
    });
}

pub(crate) fn deliver_control_notification(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    client: ClientId,
    notification: &Notification<'_>,
) {
    let mut sink = ControlSink::from_output(output, next_request_id);
    deliver_control_notification_into(stores, &mut sink, client, notification);
}

fn first_link_for_window(
    state: &State,
    session: SessionId,
    window: WindowId,
) -> Option<WindowLinkSnapshot> {
    let mut links = Vec::new();
    state.collect_session_links(session, &mut links);
    links.into_iter().find(|link| link.window == window)
}

#[derive(Clone, Copy)]
enum ReplayLastIndex {
    Live,
    Known(Option<u32>),
}

fn window_link_flags_at(
    state: &State,
    alerts: &AlertsState,
    session: SessionId,
    link: WindowLinkSnapshot,
    current_index: Option<u32>,
    last_index: ReplayLastIndex,
    zoomed: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    let alert_flags = alerts.window_alert_flags(session, link.index);
    if alert_flags.contains(AlertFlags::ACTIVITY) {
        out.push(b'#');
    }
    if alert_flags.contains(AlertFlags::BELL) {
        out.push(b'!');
    }
    if alert_flags.contains(AlertFlags::SILENCE) {
        out.push(b'~');
    }
    let cur_idx = current_index.or_else(|| state.session(session).map(|s| s.current_window_index));
    if cur_idx == Some(link.index) {
        out.push(b'*');
    }
    let is_last = if let ReplayLastIndex::Known(opt) = last_index {
        opt == Some(link.index)
    } else {
        let mut last_links = Vec::new();
        state.collect_session_last_links(session, &mut last_links);
        last_links.first() == Some(&link.index)
    };
    if is_last {
        out.push(b'-');
    }
    if let Some(mark) = state.marked_pane()
        && mark.session == session
        && mark.link_index == link.index
    {
        out.push(b'M');
    }
    if state.window_modal_pane(link.window).is_some() {
        out.push(b'O');
    }
    if zoomed {
        out.push(b'Z');
    }
    out
}

pub(crate) fn active_window_of_session(state: &State, session: SessionId) -> Option<WindowId> {
    let snap = state.session(session)?;
    state
        .window_link(session, snap.current_window_index)
        .map(|link| link.window)
}

pub(crate) fn session_has_window(state: &State, session: SessionId, window: WindowId) -> bool {
    first_link_for_window(state, session, window).is_some()
}

pub(crate) fn update_latest_for_client(stores: &mut Stores, client: ClientId) {
    let Some(session) = stores.state.client(client).and_then(|c| c.session) else {
        return;
    };
    if let Some(window) = active_window_of_session(&stores.state, session) {
        let _ = stores.client_store.set_window_latest(window, client);
    }
}

pub(crate) fn update_latest_and_record_active(stores: &mut Stores, client: ClientId) {
    let Some(session) = stores.state.client(client).and_then(|c| c.session) else {
        return;
    };
    if let Some(window) = active_window_of_session(&stores.state, session)
        && stores.client_store.set_window_latest(window, client)
    {
        stores.client_store.record_active_event(client);
    }
}

pub(crate) fn refresh_latest_after_client_removal(stores: &mut Stores) {
    let affected: Vec<WindowId> = stores
        .client_store
        .window_latest
        .iter()
        .filter(|&&(_, cid)| stores.state.client(cid).is_none())
        .map(|&(wid, _)| wid)
        .collect();
    if affected.is_empty() {
        return;
    }
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for wid in affected {
        let mut best: Option<(ClientId, multiplexer_state::ActivityStamp)> = None;
        for &cid in &clients {
            let Some(snap) = stores.state.client(cid) else {
                continue;
            };
            if snap
                .session
                .and_then(|sid| active_window_of_session(&stores.state, sid))
                != Some(wid)
            {
                continue;
            }
            if best.is_none_or(|(_, stamp)| snap.activity.is_newer_than(stamp)) {
                best = Some((cid, snap.activity));
            }
        }
        if let Some((cid, _)) = best {
            if stores.client_store.set_window_latest(wid, cid) {
                stores.client_store.record_active_event(cid);
            }
        } else {
            stores.client_store.window_latest.retain(|&(w, _)| w != wid);
        }
    }
}

pub(crate) fn is_client_server_owner(stores: &Stores, client: ClientId) -> bool {
    let Some(cs) = stores.client_store.get(client) else {
        return false;
    };
    match cs.peer_kind {
        ClientPeerKind::ServerOwner => true,
        ClientPeerKind::Credentials => cs.uid.is_some() && cs.uid == stores.host_info.uid,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "handles full ClientConnected lifecycle input"
)]
pub(crate) fn on_client_connected(
    stores: &mut Stores,
    next_request_id: &mut u64,
    id: ClientId,
    kind: ClientKind,
    session: Option<SessionId>,
    features: TerminalFeatures,
    peer: AdmittedPeer<'_>,
    now_ms: u64,
    output: &mut Output,
) {
    let key_table = default_key_table(stores, session);
    let mut cs = ClientState::new(id, kind, session.is_some(), features, now_ms);
    match peer {
        AdmittedPeer::Credentials {
            uid,
            gid,
            user,
            access,
        } => {
            cs.uid = Some(uid);
            cs.gid = gid;
            cs.peer_kind = ClientPeerKind::Credentials;
            cs.user = user
                .map(|raw| c_string_prefix(raw).to_vec())
                .filter(|name| !name.is_empty())
                .or_else(|| {
                    (Some(uid) == stores.host_info.uid).then(|| stores.host_info.user.clone())
                })
                .unwrap_or_default();
            match access {
                AclAccess::ReadOnly => cs.flags.insert(ClientFlags::READONLY),
                AclAccess::Write => {}
            }
        }
        AdmittedPeer::ServerOwner => {
            cs.uid = stores.host_info.uid;
            cs.user.clone_from(&stores.host_info.user);
            cs.peer_kind = ClientPeerKind::ServerOwner;
        }
    }
    stores.client_store.insert(cs);
    stores
        .modes
        .reset_client_key_table(id, &key_table, now_ms, &mut stores.deadlines);
    let _ = stores.keys.ensure_empty_table(&key_table).ok();
    if session.is_some() {
        update_latest_for_client(stores, id);
        recalculate_sizes_now(stores, output, next_request_id, false);
        apply_deferred_resizes(stores, output, next_request_id);
        update_client_offset(stores, id);
        stores.start_status_timer(id, now_ms);
        stores.mark_status_client(id);
    }
}

pub(crate) fn on_client_attached(
    stores: &mut Stores,
    next_request_id: &mut u64,
    client: ClientId,
    session: SessionId,
    now_ms: u64,
    output: &mut Output,
) {
    let is_terminal = stores
        .client_meta(client)
        .is_some_and(|meta| meta.kind == ClientKind::Terminal);
    let key_table = default_key_table(stores, Some(session));
    if let Some(cs) = stores.client_store.get_mut(client) {
        cs.flags.insert(ClientFlags::ATTACHED);
        cs.flags.insert(ClientFlags::FOCUSED);
        if is_terminal {
            cs.tty_started = true;
        }
    }
    stores
        .modes
        .reset_client_key_table(client, &key_table, now_ms, &mut stores.deadlines);
    let _ = stores.keys.ensure_empty_table(&key_table).ok();
    drop(stores.state.touch_session_activity(session, now_ms));
    update_latest_for_client(stores, client);
    recalculate_sizes_now(stores, output, next_request_id, false);
    apply_deferred_resizes(stores, output, next_request_id);
    update_client_offset(stores, client);
    stores.start_status_timer(client, now_ms);
    stores.mark_status_client(client);
}

pub(crate) fn on_client_resized(
    stores: &mut Stores,
    next_request_id: &mut u64,
    client: ClientId,
    output: &mut Output,
) {
    if is_control_client(stores, client) {
        return;
    }
    update_latest_and_record_active(stores, client);
    if let Some(cs) = stores.client_store.get_mut(client) {
        cs.flags.insert(ClientFlags::SIZECHANGED);
    }
    recalculate_sizes_now(stores, output, next_request_id, false);
    apply_deferred_resizes(stores, output, next_request_id);
    update_client_offset(stores, client);
    crate::modes::resize_client_popup(stores, client, output, next_request_id);
    stores.mark_status_client(client);
}

pub(crate) fn apply_server_acl_update(stores: &mut Stores) {
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for cid in clients {
        let Some((peer_kind, uid, gid)) = stores
            .client_store
            .get(cid)
            .map(|cs| (cs.peer_kind, cs.uid, cs.gid))
        else {
            continue;
        };
        if peer_kind == ClientPeerKind::ServerOwner {
            continue;
        }
        let Some(uid) = uid else {
            continue;
        };
        match stores.client_store.acl.check(uid, gid) {
            None => {
                let _ = mark_client_exiting(
                    stores,
                    cid,
                    ClientExitReason::MessageProvided,
                    Some(b"access not allowed"),
                );
            }
            Some(AclAccess::ReadOnly) => {
                if let Some(cs) = stores.client_store.get_mut(cid) {
                    cs.flags.insert(ClientFlags::READONLY);
                }
            }
            Some(AclAccess::Write) => {
                if let Some(cs) = stores.client_store.get_mut(cid) {
                    cs.flags.remove(ClientFlags::READONLY);
                }
            }
        }
    }
}

pub(crate) fn after_option_changed(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
) {
    apply_deferred_resizes(stores, output, next_request_id);
}

pub(crate) fn flush_control_notifications(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
) {
    let mut sink = ControlSink::Output {
        output,
        next_request_id,
    };
    flush_control_notifications_into(stores, &mut sink);
}

pub(crate) fn flush_control_notifications_into(stores: &mut Stores, sink: &mut ControlSink<'_>) {
    if !stores.client_store.has_control_clients() {
        stores.state.mark_events_notified();
        stores.modes.mark_events_notified();
        stores.clear_buffer_events();
        return;
    }
    let has_state = stores.state.has_unnotified_events();
    let has_modes = !stores.modes.unnotified_events().is_empty();
    let mut buffer_events = Vec::new();
    stores.drain_buffer_events(&mut buffer_events);
    if !has_state && !has_modes && buffer_events.is_empty() {
        return;
    }
    if has_state {
        flush_state_control_notifications(stores, sink);
        stores.state.mark_events_notified();
    }
    if has_modes {
        flush_mode_control_notifications(stores, sink);
        stores.modes.mark_events_notified();
    }
    if !buffer_events.is_empty() {
        flush_buffer_control_notifications(stores, sink, &buffer_events);
    }
}

fn is_control_state_event(event: &StateEvent) -> bool {
    matches!(
        event,
        StateEvent::WindowLayoutChanged { .. }
            | StateEvent::WindowPaneChanged { .. }
            | StateEvent::WindowUnlinked { .. }
            | StateEvent::WindowLinked { .. }
            | StateEvent::WindowRenamed { .. }
            | StateEvent::ClientSessionChanged { .. }
            | StateEvent::ClientDisconnected { .. }
            | StateEvent::SessionRenamed { .. }
            | StateEvent::SessionCreated { .. }
            | StateEvent::SessionClosed { .. }
            | StateEvent::SessionWindowChanged { .. }
    )
}

struct ControlReplay {
    recipients: Vec<(ClientId, Option<SessionId>)>,
    client_names: BTreeMap<u32, Vec<u8>>,
    tracked_sessions: BTreeSet<SessionId>,
    session_links: BTreeMap<(SessionId, WindowId), u32>,
    window_total_links: BTreeMap<u32, u32>,
    window_names_at: BTreeMap<usize, Vec<u8>>,
    session_names_at: BTreeMap<usize, Vec<u8>>,
    window_zoomed: BTreeMap<WindowId, bool>,
    session_current_index: BTreeMap<u32, u32>,
    session_last_index: BTreeMap<SessionId, Option<u32>>,
}

impl ControlReplay {
    fn build(stores: &Stores, events: &[StateEvent]) -> Self {
        let mut replay = Self {
            recipients: Vec::new(),
            client_names: BTreeMap::new(),
            tracked_sessions: BTreeSet::new(),
            session_links: BTreeMap::new(),
            window_total_links: BTreeMap::new(),
            window_names_at: BTreeMap::new(),
            session_names_at: BTreeMap::new(),
            window_zoomed: BTreeMap::new(),
            session_current_index: BTreeMap::new(),
            session_last_index: BTreeMap::new(),
        };
        replay.init_recipients_and_names(stores, events);
        replay.seed_links_and_layout(stores, events);
        replay.rewind_links_and_layout(events);
        replay.resolve_names(stores, events);
        replay
    }

    fn init_recipients_and_names(&mut self, stores: &Stores, events: &[StateEvent]) {
        let mut all_clients = Vec::new();
        stores.state.collect_clients(&mut all_clients);
        for cid in all_clients {
            if receives_control_notifications(stores, cid) {
                let sess = stores.state.client(cid).and_then(|c| c.session);
                self.recipients.push((cid, sess));
                if let Some(sid) = sess {
                    self.tracked_sessions.insert(sid);
                }
            }
        }
        for event in events.iter().rev() {
            match *event {
                StateEvent::ClientSessionChanged {
                    client,
                    old_session,
                    new_session,
                } => {
                    if let Some(entry) = self.recipients.iter_mut().find(|(c, _)| *c == client) {
                        entry.1 = old_session;
                        self.tracked_sessions.insert(new_session);
                        if let Some(old) = old_session {
                            self.tracked_sessions.insert(old);
                        }
                    }
                    self.client_names.entry(client.raw()).or_insert_with(|| {
                        stores
                            .state
                            .client(client)
                            .map(|c| c.name.to_vec())
                            .unwrap_or_default()
                    });
                }
                StateEvent::ClientSessionCleared {
                    client,
                    old_session,
                } => {
                    if let Some(entry) = self.recipients.iter_mut().find(|(c, _)| *c == client) {
                        entry.1 = Some(old_session);
                        self.tracked_sessions.insert(old_session);
                    }
                }
                StateEvent::ClientDisconnected { client, name, .. } => {
                    self.client_names
                        .insert(client.raw(), stores.state.event_bytes(name).to_vec());
                }
                _ => {}
            }
        }
    }

    fn seed_links_and_layout(&mut self, stores: &Stores, events: &[StateEvent]) {
        let mut links = Vec::new();
        for &sid in &self.tracked_sessions {
            links.clear();
            stores.state.collect_session_links(sid, &mut links);
            for link in &links {
                *self.session_links.entry((sid, link.window)).or_insert(0) += 1;
            }
            if let Some(snap) = stores.state.session(sid) {
                self.session_current_index
                    .insert(sid.raw(), snap.current_window_index);
                let mut last_links = Vec::new();
                stores
                    .state
                    .collect_session_last_links(sid, &mut last_links);
                self.session_last_index
                    .insert(sid, last_links.first().copied());
            }
        }
        for event in events {
            if let StateEvent::WindowLayoutChanged { window } = *event {
                self.window_total_links
                    .entry(window.raw())
                    .or_insert_with(|| stores.state.window_link_count(window).unwrap_or(0));
                self.window_zoomed
                    .entry(window)
                    .or_insert_with(|| stores.state.window_is_zoomed(window));
            }
        }
    }

    fn rewind_links_and_layout(&mut self, events: &[StateEvent]) {
        for event in events.iter().rev() {
            match *event {
                StateEvent::WindowLinked {
                    session,
                    window,
                    relinked,
                    ..
                } => {
                    if !relinked {
                        self.adjust_link_count(session, window, -1);
                    }
                }
                StateEvent::WindowUnlinked {
                    session, window, ..
                }
                | StateEvent::GroupDuplicateLinkDropped { session, window } => {
                    self.adjust_link_count(session, window, 1);
                }
                StateEvent::LinksSwapped {
                    src_session,
                    src_window,
                    dst_session,
                    dst_window,
                    ..
                } => {
                    self.swap_session_link(src_session, dst_window, src_window);
                    self.swap_session_link(dst_session, src_window, dst_window);
                }
                StateEvent::WindowZoomed { window } => {
                    if let Some(zoomed) = self.window_zoomed.get_mut(&window) {
                        *zoomed = false;
                    }
                }
                StateEvent::WindowUnzoomed { window } => {
                    if let Some(zoomed) = self.window_zoomed.get_mut(&window) {
                        *zoomed = true;
                    }
                }
                StateEvent::SessionWindowChanged {
                    session,
                    old_index,
                    old_last,
                    ..
                } if self.tracked_sessions.contains(&session) => {
                    self.session_current_index.insert(session.raw(), old_index);
                    self.session_last_index.insert(session, old_last);
                }
                _ => {}
            }
        }
    }

    fn adjust_link_count(&mut self, session: SessionId, window: WindowId, delta: i32) {
        if self.tracked_sessions.contains(&session) {
            if delta > 0 {
                *self.session_links.entry((session, window)).or_insert(0) += 1;
            } else {
                decrement_count(&mut self.session_links, (session, window));
            }
        }
        if let Some(total) = self.window_total_links.get_mut(&window.raw()) {
            *total = if delta > 0 {
                total.saturating_add(1)
            } else {
                total.saturating_sub(1)
            };
        }
    }

    fn swap_session_link(&mut self, session: SessionId, remove: WindowId, add: WindowId) {
        if self.tracked_sessions.contains(&session) {
            decrement_count(&mut self.session_links, (session, remove));
            *self.session_links.entry((session, add)).or_insert(0) += 1;
        }
    }

    fn resolve_names(&mut self, stores: &Stores, events: &[StateEvent]) {
        let mut win_names: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
        let mut sess_names: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
        for (idx, event) in events.iter().enumerate().rev() {
            match *event {
                StateEvent::WindowClosed { window, name } => {
                    win_names.insert(window.raw(), stores.state.event_bytes(name).to_vec());
                }
                StateEvent::WindowRenamed { window, old_name } => {
                    let cur = win_names
                        .entry(window.raw())
                        .or_insert_with(|| {
                            stores
                                .state
                                .window(window)
                                .map(|w| w.name.to_vec())
                                .unwrap_or_default()
                        })
                        .clone();
                    self.window_names_at.insert(idx, cur);
                    win_names.insert(window.raw(), stores.state.event_bytes(old_name).to_vec());
                }
                StateEvent::SessionClosed { session, name } => {
                    sess_names.insert(session.raw(), stores.state.event_bytes(name).to_vec());
                }
                StateEvent::SessionRenamed { session, old_name } => {
                    let cur = sess_names
                        .entry(session.raw())
                        .or_insert_with(|| {
                            stores
                                .state
                                .session(session)
                                .map(|s| s.name.to_vec())
                                .unwrap_or_default()
                        })
                        .clone();
                    self.session_names_at.insert(idx, cur);
                    sess_names.insert(session.raw(), stores.state.event_bytes(old_name).to_vec());
                }
                StateEvent::ClientSessionChanged { new_session, .. } => {
                    let cur = sess_names
                        .entry(new_session.raw())
                        .or_insert_with(|| {
                            stores
                                .state
                                .session(new_session)
                                .map(|s| s.name.to_vec())
                                .unwrap_or_default()
                        })
                        .clone();
                    self.session_names_at.insert(idx, cur);
                }
                _ => {}
            }
        }
    }

    fn has_link(&self, session: SessionId, window: WindowId) -> bool {
        self.session_links
            .get(&(session, window))
            .copied()
            .unwrap_or(0)
            > 0
    }
}

fn decrement_count(map: &mut BTreeMap<(SessionId, WindowId), u32>, key: (SessionId, WindowId)) {
    if let Some(count) = map.get_mut(&key) {
        *count = count.saturating_sub(1);
    }
}

fn flush_state_control_notifications(stores: &mut Stores, sink: &mut ControlSink<'_>) {
    let events: Vec<StateEvent> = stores.state.unnotified_events().to_vec();
    if !events.iter().any(is_control_state_event) {
        return;
    }
    let mut replay = ControlReplay::build(stores, &events);
    for (idx, &event) in events.iter().enumerate() {
        dispatch_control_state_event(stores, sink, &mut replay, idx, event);
    }
}

fn dispatch_control_state_event(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    replay: &mut ControlReplay,
    idx: usize,
    event: StateEvent,
) {
    match event {
        StateEvent::WindowLinked {
            session,
            window,
            relinked,
            ..
        } => {
            if !relinked {
                replay.adjust_link_count(session, window, 1);
            }
            emit_window_link_note(stores, sink, replay, window, true, None);
        }
        StateEvent::GroupDuplicateLinkDropped { session, window } => {
            replay.adjust_link_count(session, window, -1);
        }
        StateEvent::WindowUnlinked {
            session,
            index,
            window,
            already_removed,
            ..
        } => {
            emit_window_link_note(
                stores,
                sink,
                replay,
                window,
                false,
                already_removed.then_some(session),
            );
            replay.adjust_link_count(session, window, -1);
            if replay.session_last_index.get(&session) == Some(&Some(index)) {
                replay.session_last_index.remove(&session);
            }
        }
        StateEvent::LinksSwapped {
            src_session,
            src_window,
            dst_session,
            dst_window,
            ..
        } => {
            replay.swap_session_link(src_session, src_window, dst_window);
            replay.swap_session_link(dst_session, dst_window, src_window);
        }
        StateEvent::WindowRenamed { window, .. } => {
            if let Some(name) = replay.window_names_at.get(&idx) {
                emit_window_renamed_note(stores, sink, replay, window, name);
            }
        }
        StateEvent::WindowZoomed { window } | StateEvent::WindowUnzoomed { window } => {
            if let Some(zoomed) = replay.window_zoomed.get_mut(&window) {
                *zoomed = matches!(event, StateEvent::WindowZoomed { .. });
            }
        }
        other => {
            dispatch_control_other_event(stores, sink, replay, idx, other);
        }
    }
}

fn dispatch_control_other_event(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    replay: &mut ControlReplay,
    idx: usize,
    event: StateEvent,
) {
    match event {
        StateEvent::WindowLayoutChanged { window } => {
            emit_layout_change_note(stores, sink, replay, window);
        }
        StateEvent::WindowPaneChanged {
            window, new_pane, ..
        } => {
            let note = Notification::WindowPaneChanged {
                window: CtrlWindowId::new(window.raw()),
                pane: CtrlPaneId::new(new_pane.raw()),
            };
            broadcast_to_recipients(stores, sink, &replay.recipients, &note);
        }
        StateEvent::SessionWindowChanged {
            session,
            old_index,
            new_index,
            new_window,
            ..
        } => {
            if replay.tracked_sessions.contains(&session) {
                replay
                    .session_current_index
                    .insert(session.raw(), new_index);
                if old_index != new_index {
                    replay.session_last_index.insert(session, Some(old_index));
                }
            }
            let note = Notification::SessionWindowChanged {
                session: CtrlSessionId::new(session.raw()),
                window: CtrlWindowId::new(new_window.raw()),
            };
            broadcast_to_recipients(stores, sink, &replay.recipients, &note);
        }
        StateEvent::SessionRenamed { session, .. } => {
            if let Some(name) = replay.session_names_at.get(&idx)
                && let Ok(name_text) = ControlText::try_new(c_string_prefix(name))
            {
                let note = Notification::SessionRenamed {
                    session: CtrlSessionId::new(session.raw()),
                    name: name_text,
                };
                broadcast_to_recipients(stores, sink, &replay.recipients, &note);
            }
        }
        StateEvent::SessionCreated { .. } | StateEvent::SessionClosed { .. } => {
            broadcast_to_recipients(
                stores,
                sink,
                &replay.recipients,
                &Notification::SessionsChanged,
            );
        }
        other => {
            dispatch_control_client_event(stores, sink, replay, idx, other);
        }
    }
}

fn dispatch_control_client_event(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    replay: &mut ControlReplay,
    idx: usize,
    event: StateEvent,
) {
    match event {
        StateEvent::ClientSessionChanged {
            client,
            new_session,
            ..
        } => {
            if let Some(entry) = replay.recipients.iter_mut().find(|(c, _)| *c == client) {
                entry.1 = Some(new_session);
            }
            if let Some(session_name) = replay.session_names_at.get(&idx) {
                emit_client_session_changed_note(
                    stores,
                    sink,
                    replay,
                    client,
                    new_session,
                    session_name,
                );
            }
        }
        StateEvent::ClientSessionCleared { client, .. } => {
            if let Some(entry) = replay.recipients.iter_mut().find(|(c, _)| *c == client) {
                entry.1 = None;
            }
        }
        StateEvent::ClientDisconnected {
            client,
            name,
            prior,
        } => emit_client_disconnected_note(stores, sink, replay, client, name, prior),
        _ => {}
    }
}

fn emit_client_disconnected_note(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    replay: &mut ControlReplay,
    client: ClientId,
    name: multiplexer_state::EventBytes,
    prior: multiplexer_state::PriorClientTarget,
) {
    replay.recipients.retain(|&(c, _)| c != client);
    if !prior.had_session() {
        return;
    }
    let detached_name = stores.state.event_bytes(name).to_vec();
    if let Ok(client_text) = ControlText::try_new(c_string_prefix(&detached_name)) {
        let note = Notification::ClientDetached {
            client: client_text,
        };
        broadcast_to_recipients(stores, sink, &replay.recipients, &note);
    }
}

fn broadcast_to_recipients(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    recipients: &[(ClientId, Option<SessionId>)],
    note: &Notification<'_>,
) {
    let Some(line) = encode_notification_line(note) else {
        return;
    };
    for &(cid, _) in recipients {
        deliver_control_line_into(stores, sink, cid, line.clone());
    }
}

fn emit_window_link_note(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    replay: &ControlReplay,
    window: WindowId,
    is_add: bool,
    unlinked_for: Option<SessionId>,
) {
    for &(cid, c_session) in &replay.recipients {
        let Some(cs) = c_session else {
            continue;
        };
        let linked = unlinked_for != Some(cs) && replay.has_link(cs, window);
        let recipient = if linked {
            WindowLink::Linked
        } else {
            WindowLink::Unlinked
        };
        let note = if is_add {
            Notification::WindowAdd {
                window: CtrlWindowId::new(window.raw()),
                recipient,
            }
        } else {
            Notification::WindowClose {
                window: CtrlWindowId::new(window.raw()),
                recipient,
            }
        };
        deliver_control_notification_into(stores, sink, cid, &note);
    }
}

fn emit_window_renamed_note(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    replay: &ControlReplay,
    window: WindowId,
    name: &[u8],
) {
    let Ok(name_text) = ControlText::try_new(c_string_prefix(name)) else {
        return;
    };
    for &(cid, c_session) in &replay.recipients {
        let Some(cs) = c_session else {
            continue;
        };
        let recipient = if replay.has_link(cs, window) {
            WindowLink::Linked
        } else {
            WindowLink::Unlinked
        };
        let note = Notification::WindowRenamed {
            window: CtrlWindowId::new(window.raw()),
            name: name_text,
            recipient,
        };
        deliver_control_notification_into(stores, sink, cid, &note);
    }
}

fn emit_layout_change_note(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    replay: &ControlReplay,
    window: WindowId,
) {
    let total_links = replay
        .window_total_links
        .get(&window.raw())
        .copied()
        .unwrap_or(0);
    if total_links == 0 || stores.state.window(window).is_none() {
        return;
    }
    let zoomed = replay.window_zoomed.get(&window).copied().unwrap_or(false);
    for &(cid, c_session) in &replay.recipients {
        let Some(cs_sid) = c_session else {
            continue;
        };
        if !replay.has_link(cs_sid, window) {
            continue;
        }
        let Some(cs) = stores.client_store.get(cid) else {
            continue;
        };
        let json = cs.flags.contains(ClientFlags::CONTROL_NEWLAYOUTS);
        let Some((layout, visible)) = stores.state.window_layout_strings(window, json) else {
            continue;
        };
        let flags = match first_link_for_window(&stores.state, cs_sid, window) {
            Some(link) => window_link_flags_at(
                &stores.state,
                &stores.alerts,
                cs_sid,
                link,
                replay.session_current_index.get(&cs_sid.raw()).copied(),
                replay
                    .session_last_index
                    .get(&cs_sid)
                    .copied()
                    .map_or(ReplayLastIndex::Live, ReplayLastIndex::Known),
                zoomed,
            ),
            None => Vec::new(),
        };
        let layout = if zoomed {
            layout
        } else {
            stores
                .state
                .window_layout_string_before_zoom(window, json)
                .unwrap_or(layout)
        };
        let visible_bytes = if zoomed {
            visible.as_bytes()
        } else {
            layout.as_bytes()
        };
        let (Ok(l_text), Ok(v_text), Ok(f_text)) = (
            ControlText::try_new(layout.as_bytes()),
            ControlText::try_new(visible_bytes),
            ControlText::try_new(&flags),
        ) else {
            continue;
        };
        let note = Notification::LayoutChange {
            window: CtrlWindowId::new(window.raw()),
            layout: l_text,
            visible_layout: v_text,
            recipient: LayoutRecipient::Linked { flags: f_text },
        };
        deliver_control_notification_into(stores, sink, cid, &note);
    }
}

fn emit_client_session_changed_note(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    replay: &ControlReplay,
    subject: ClientId,
    session: SessionId,
    session_name: &[u8],
) {
    let Ok(name_text) = ControlText::try_new(c_string_prefix(session_name)) else {
        return;
    };
    let subject_name = replay
        .client_names
        .get(&subject.raw())
        .map(Vec::as_slice)
        .unwrap_or_default();
    for &(cid, c_session) in &replay.recipients {
        if c_session.is_none() {
            continue;
        }
        let recipient = if cid == subject {
            SessionRecipient::SwitchedClient
        } else {
            let Ok(client_text) = ControlText::try_new(c_string_prefix(subject_name)) else {
                continue;
            };
            SessionRecipient::OtherClient {
                client: client_text,
            }
        };
        let note = Notification::SessionChanged {
            session: CtrlSessionId::new(session.raw()),
            name: name_text,
            recipient,
        };
        deliver_control_notification_into(stores, sink, cid, &note);
    }
}

fn flush_mode_control_notifications(stores: &mut Stores, sink: &mut ControlSink<'_>) {
    let panes: Vec<PaneId> = stores
        .modes
        .unnotified_events()
        .iter()
        .filter_map(|event| match *event {
            ModeEvent::ModeEntered { pane, .. } | ModeEvent::ModeExited { pane, .. } => Some(pane),
            ModeEvent::PromptOpened { .. }
            | ModeEvent::PromptClosed { .. }
            | ModeEvent::SetClipboard { .. }
            | ModeEvent::ClientPopupFocus { .. }
            | ModeEvent::WindowMenuFocus { .. } => None,
        })
        .collect();
    if panes.is_empty() {
        return;
    }
    let mut recipients = Vec::new();
    collect_control_recipients(stores, &mut recipients);
    for pane in panes {
        let note = Notification::PaneModeChanged {
            pane: CtrlPaneId::new(pane.raw()),
        };
        broadcast_to_recipients(stores, sink, &recipients, &note);
    }
}

fn flush_buffer_control_notifications(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    events: &[buffers::Event],
) {
    let mut recipients = Vec::new();
    collect_control_recipients(stores, &mut recipients);
    for event in events {
        let note = match event {
            buffers::Event::Deleted { name } => {
                let Ok(name_text) = ControlText::try_new(c_string_prefix(name)) else {
                    continue;
                };
                Notification::PasteBufferDeleted { name: name_text }
            }
            buffers::Event::Changed { name } => {
                let Ok(name_text) = ControlText::try_new(c_string_prefix(name)) else {
                    continue;
                };
                Notification::PasteBufferChanged { name: name_text }
            }
        };
        broadcast_to_recipients(stores, sink, &recipients, &note);
    }
}

fn collect_control_recipients(stores: &Stores, out: &mut Vec<(ClientId, Option<SessionId>)>) {
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for cid in clients {
        if receives_control_notifications(stores, cid) {
            out.push((cid, stores.state.client(cid).and_then(|c| c.session)));
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClientExitRoom {
    pub(crate) ordinary: u32,
    pub(crate) client_end: u32,
}

pub(crate) fn client_exit_room(
    stores: &Stores,
    clients: &[ClientId],
    exclude_guard: Option<ClientId>,
) -> ClientExitRoom {
    let mut room = ClientExitRoom::default();
    for &cid in clients {
        if stores
            .modes
            .client_popup(cid)
            .is_some_and(crate::modes::PopupState::needs_host_close)
        {
            room.ordinary = room.ordinary.saturating_add(1);
        }
        if let Some(cs) = stores.client_store.get(cid)
            && cs.flags.contains(ClientFlags::CONTROL)
        {
            room.client_end = room.client_end.saturating_add(2);
            let counted_by_caller = exclude_guard == Some(cid) && cs.guard_depth == 1;
            if cs.guard_depth > 0 && !counted_by_caller {
                let held = u32::try_from(cs.deferred_notifications.len()).unwrap_or(u32::MAX);
                room.ordinary = room.ordinary.saturating_add(held);
            }
        } else {
            room.client_end = room.client_end.saturating_add(1);
        }
    }
    room
}

fn client_switches_on_session_destroy(stores: &Stores, cid: ClientId, sid: SessionId) -> bool {
    let (primary, fallback) = session_destroy_destinations(stores, sid);
    let no_detach = stores
        .client_store
        .get(cid)
        .is_some_and(|c| c.flags.contains(ClientFlags::NO_DETACH_ON_DESTROY));
    primary
        .or(if no_detach { fallback } else { None })
        .is_some()
}

pub(crate) fn sessions_clients_exit_room(
    stores: &Stores,
    victims: &[SessionId],
    exclude_guard: Option<ClientId>,
) -> ClientExitRoom {
    if victims.is_empty() {
        return ClientExitRoom::default();
    }
    let single = if victims.len() == 1 {
        Some(victims[0])
    } else {
        None
    };
    let mut all_clients = Vec::new();
    stores.state.collect_clients(&mut all_clients);
    let mut exiting = Vec::new();
    for cid in all_clients {
        let Some(sid) = stores.state.client(cid).and_then(|c| c.session) else {
            continue;
        };
        if !victims.contains(&sid) {
            continue;
        }
        if let Some(only_sid) = single
            && client_switches_on_session_destroy(stores, cid, only_sid)
        {
            continue;
        }
        exiting.push(cid);
    }
    client_exit_room(stores, &exiting, exclude_guard)
}

fn close_client_popup_on_exit_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    client: ClientId,
) {
    if let Some(popup) = stores.modes.take_client_popup(client) {
        if popup.needs_host_close() {
            sink.emit_request(RequestKind::ClosePopup { client });
        }
        stores.modes.push_closed_popup(client, popup.exit_status());
    }
}

pub(crate) fn close_client_popup_on_exit(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    client: ClientId,
) {
    let mut sink = ControlSink::Output {
        output,
        next_request_id,
    };
    close_client_popup_on_exit_into(stores, &mut sink, client);
}

pub(crate) fn on_client_disconnected(
    stores: &mut Stores,
    next_request_id: &mut u64,
    client: ClientId,
    output: &mut Output,
) {
    stores
        .deadlines
        .cancel_matching(DeadlineTag::ControlSubscription, client.raw());
    stores.cancel_status_timer(client);
    stores.cancel_format_cycle_timer(client);
    close_client_popup_on_exit(stores, output, next_request_id, client);
    let _ = stores.client_store.remove(client);
    stores.client_store.clear_exiting_client(client);
    if !stores.client_store.has_control_clients() {
        stores.clear_buffer_events();
    }
    refresh_latest_after_client_removal(stores);
    recalculate_sizes_now(stores, output, next_request_id, false);
    sweep_destroy_unattached(stores, output, next_request_id);
}

fn control_exit_notification(
    reason: ClientExitReason,
    exit_message: Option<&[u8]>,
) -> Notification<'_> {
    let reason_text = if reason == ClientExitReason::MessageProvided {
        exit_message
            .filter(|m| !m.is_empty())
            .and_then(|msg| ControlText::try_new(c_string_prefix(msg)).ok())
    } else {
        None
    };
    Notification::Exit {
        reason: reason_text,
    }
}

pub(crate) fn mark_client_exiting(
    stores: &mut Stores,
    client: ClientId,
    reason: ClientExitReason,
    exit_message: Option<&[u8]>,
) -> bool {
    let Some(cs) = stores.client_store.get_mut(client) else {
        return false;
    };
    if cs.flags.contains(ClientFlags::DETACHING) {
        return false;
    }
    cs.flags.insert(ClientFlags::DETACHING);
    cs.exit = Some(PendingExit {
        reason,
        message: exit_message.map(<[u8]>::to_vec),
        exec: None,
        request: None,
        prior: None,
        owed_before_wait: false,
    });
    true
}

pub(crate) fn mark_client_detaching(
    stores: &mut Stores,
    client: ClientId,
    reason: ClientExitReason,
    exec: Option<RequestKind>,
) -> bool {
    let session = stores
        .state
        .client(client)
        .and_then(|c| c.session)
        .and_then(|sid| stores.state.session(sid))
        .map(|s| s.name.to_vec());
    if !mark_client_exiting(stores, client, reason, None) {
        return false;
    }
    if let Some(exit) = pending_exit_mut(stores, client) {
        exit.exec = exec;
        exit.request = Some(RequestKind::DetachClient {
            client,
            reason,
            session,
        });
    }
    true
}

fn pending_exit_mut(stores: &mut Stores, client: ClientId) -> Option<&mut PendingExit> {
    stores
        .client_store
        .get_mut(client)
        .and_then(|cs| cs.exit.as_mut())
}

pub(crate) fn release_exits_before_wait(stores: &mut Stores, clients: &[ClientId]) {
    for &client in clients {
        if let Some(exit) = pending_exit_mut(stores, client) {
            exit.owed_before_wait = true;
        }
    }
}

pub(crate) fn has_exit_a_new_wait_holds(stores: &Stores) -> bool {
    let mut held = false;
    stores.state.for_each_client(|cid| {
        held |= stores
            .client_store
            .get(cid)
            .and_then(|cs| cs.exit.as_ref())
            .is_some_and(|exit| !exit.owed_before_wait);
    });
    held
}

pub(crate) fn first_exiting_client(stores: &Stores) -> Option<ClientId> {
    let mut first = None;
    stores.state.for_each_client(|cid| {
        let exiting = stores
            .client_store
            .get(cid)
            .is_some_and(|cs| cs.exit.is_some());
        if exiting && first.is_none() {
            first = Some(cid);
        }
    });
    first
}

fn release_exiting_client_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    client: ClientId,
    reason: ClientExitReason,
    exit_message: Option<&[u8]>,
) {
    if let Some(cs) = stores.client_store.remove(client) {
        let exit_line = cs
            .flags
            .contains(ClientFlags::CONTROL)
            .then(|| {
                let note = control_exit_notification(reason, exit_message);
                encode_notification_line(&note)
            })
            .flatten();
        if cs.guard_depth > 0 {
            stores.client_store.stash_exiting_client(
                client,
                cs.guard_depth,
                cs.deferred_notifications,
                exit_line,
                None,
            );
        } else if let Some(line) = exit_line {
            sink.emit_client_end(RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data: line,
            });
        }
    }
    if !stores.client_store.has_control_clients() {
        stores.clear_buffer_events();
    }
    stores
        .deadlines
        .cancel_matching(DeadlineTag::ControlSubscription, client.raw());
}

fn clear_exiting_client_session(stores: &mut Stores, client: ClientId) -> PriorClientTarget {
    let stale = stores
        .state
        .client(client)
        .and_then(|c| c.session)
        .and_then(|sid| Some((sid, stores.state.session_attached_count(sid)?)));
    let prior = stores
        .state
        .detach_client_for_exit(client)
        .expect("exiting client is live");
    if let Some((sid, attached)) = stale {
        stores
            .state
            .set_session_attached(sid, attached)
            .expect("session of the exiting client is live");
    }
    prior
}

pub(crate) fn complete_client_exit(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    client: ClientId,
) {
    let mut sink = ControlSink::from_output(output, next_request_id);
    complete_client_exit_into(stores, &mut sink, client);
}

fn complete_client_exit_into(stores: &mut Stores, sink: &mut ControlSink<'_>, client: ClientId) {
    let Some(exit) = stores
        .client_store
        .get_mut(client)
        .and_then(|cs| cs.exit.take())
    else {
        return;
    };
    if stores.state.client(client).is_none() {
        return;
    }
    let is_control = stores
        .client_store
        .get(client)
        .is_some_and(|cs| cs.flags.contains(ClientFlags::CONTROL));
    let session_cleared_first = !is_control
        || exit.prior.is_some()
        || matches!(exit.request, Some(RequestKind::DetachClient { .. }));
    flush_control_notifications_into(stores, sink);
    if let Some(exec) = exit.exec {
        sink.emit_client_end(exec);
    }
    release_exiting_client_into(stores, sink, client, exit.reason, exit.message.as_deref());
    let request = exit.request.unwrap_or(RequestKind::EndClient {
        client,
        reason: exit.reason,
        message: exit.message,
    });
    if let Some(request) = stores.client_store.store_exiting_request(client, request) {
        sink.emit_client_end(request);
    }
    let prior = exit
        .prior
        .unwrap_or_else(|| clear_exiting_client_session(stores, client));
    sweep_destroy_unattached_into(stores, sink, UnattachedSweep::ClientChange(None));
    recalculate_sizes_now_into(stores, sink, ResizeTiming::Deferred);
    apply_deferred_resizes_into(stores, sink);
    stores.cancel_status_timer(client);
    stores.cancel_format_cycle_timer(client);
    close_client_popup_on_exit_into(stores, sink, client);
    stores.modes.remove_client(client, &mut stores.deadlines);
    if session_cleared_first {
        stores.client_store.note_left_without_session(client);
    }
    stores
        .state
        .finish_disconnect_client(client, prior)
        .expect("exiting client is live");
    stores.remove_client_meta(client);
    refresh_latest_after_client_removal(stores);
    recalculate_sizes_now_into(stores, sink, ResizeTiming::Deferred);
    sweep_destroy_unattached_into(stores, sink, UnattachedSweep::ClientChange(None));
}

pub(crate) fn emit_client_exit_request_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    client: ClientId,
    request: RequestKind,
) {
    if let Some(exit) = pending_exit_mut(stores, client) {
        exit.request.get_or_insert(request);
        return;
    }
    if let Some(req) = stores.client_store.store_exiting_request(client, request) {
        sink.emit_client_end(req);
    }
}

fn session_destroy_destinations(
    stores: &Stores,
    sid: SessionId,
) -> (Option<SessionId>, Option<SessionId>) {
    let mode = option_number(
        stores,
        Node::Session(OptSessionId(sid.raw())),
        b"detach-on-destroy",
        1,
    );
    let primary = match mode {
        0 => stores.state.newest_other_session(sid, false),
        2 => stores.state.newest_other_session(sid, true),
        3 => stores.state.adjacent_session_by_name(sid, true),
        4 => stores.state.adjacent_session_by_name(sid, false),
        _ => None,
    };
    let fallback = if primary.is_none() && (mode == 1 || mode == 2) {
        stores.state.newest_other_session(sid, false)
    } else {
        None
    };
    (primary, fallback)
}

pub(crate) fn dispose_clients_for_destroyed_session_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    sid: SessionId,
    now_ms: u64,
    ended_priors: &mut Vec<(ClientId, PriorClientTarget)>,
) {
    dispose_session_clients_into(stores, sink, sid, now_ms, ended_priors, 0);
}

fn dispose_session_clients_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    sid: SessionId,
    now_ms: u64,
    ended_priors: &mut Vec<(ClientId, PriorClientTarget)>,
    depth: u32,
) {
    let nested = UnattachedSweep::ClientChange(Some(sid));
    let (primary, fallback) = session_destroy_destinations(stores, sid);
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for cid in clients {
        let attached_session = stores.state.client(cid).and_then(|c| c.session);
        if attached_session != Some(sid) {
            if let Some(meta) = stores.client_meta_mut(cid)
                && meta.last_session == Some(sid)
            {
                meta.last_session = None;
                if attached_session.is_some() {
                    stores.client_store.note_cleared_other_last_session();
                }
            }
            continue;
        }
        let no_detach = stores
            .client_store
            .get(cid)
            .is_some_and(|c| c.flags.contains(ClientFlags::NO_DETACH_ON_DESTROY));
        let chosen = primary.or(if no_detach { fallback } else { None });
        if let Some(meta) = stores.client_meta_mut(cid) {
            meta.last_session = None;
        }
        if let Some(dest_sid) = chosen {
            stores
                .state
                .attach_client(cid, dest_sid, now_ms)
                .expect("surviving destination session and client exist");
            stores
                .state
                .touch_session_activity(dest_sid, now_ms)
                .expect("surviving destination session exists");
            stores.start_status_timer(cid, now_ms);
            stores.mark_status_client(cid);
            if pending_exit_mut(stores, cid).is_some() {
                update_attached_counts_and_status(stores);
            }
            sweep_destroy_unattached_at(stores, sink, nested, depth);
        } else {
            stores.cancel_status_timer(cid);
            stores.cancel_format_cycle_timer(cid);
            close_client_popup_on_exit_into(stores, sink, cid);
            let prior = stores
                .state
                .detach_client_for_exit(cid)
                .expect("attached client is live");
            sweep_destroy_unattached_at(stores, sink, nested, depth);
            let _ = mark_client_exiting(stores, cid, ClientExitReason::None, None);
            if let Some(exit) = pending_exit_mut(stores, cid) {
                exit.prior = Some(prior);
            }
            ended_priors.push((cid, prior));
        }
    }
}

pub(crate) fn destroy_one_session_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    sid: SessionId,
    now_ms: u64,
    closed_panes: &mut Vec<PaneId>,
    ended_priors: &mut Vec<(ClientId, PriorClientTarget)>,
) -> Result<(), StateError> {
    if stores.state.session(sid).is_none() {
        return Ok(());
    }
    flush_control_notifications_into(stores, sink);
    dispose_clients_for_destroyed_session_into(stores, sink, sid, now_ms, ended_priors);
    stores.state.destroy_session_only(sid, closed_panes)?;
    flush_control_notifications_into(stores, sink);
    Ok(())
}

pub(crate) fn finish_exiting_clients_in_stores(
    stores: &mut Stores,
    ended_priors: &[(ClientId, PriorClientTarget)],
    ended_clients: &mut Vec<ClientId>,
) {
    for &(cid, _) in ended_priors {
        stores.modes.remove_client(cid, &mut stores.deadlines);
        ended_clients.push(cid);
    }
}

pub(crate) fn finish_destroyed_sessions_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    ended_priors: &[(ClientId, PriorClientTarget)],
    ended_clients: &mut Vec<ClientId>,
) {
    recalculate_sizes_now_into(stores, sink, ResizeTiming::Deferred);
    if !ended_priors.is_empty() {
        apply_deferred_resizes_into(stores, sink);
        flush_control_notifications_into(stores, sink);
    }
    finish_exiting_clients_in_stores(stores, ended_priors, ended_clients);
}

pub(crate) fn emit_ended_clients_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    ended_clients: &[ClientId],
) {
    for &client in ended_clients {
        emit_client_exit_request_into(
            stores,
            sink,
            client,
            RequestKind::EndClient {
                client,
                reason: ClientExitReason::Exited,
                message: Some(b"exited".to_vec()),
            },
        );
    }
}

pub(crate) fn end_client_now(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    client: ClientId,
    reason: ClientExitReason,
) {
    if stores.state.client(client).is_none() {
        return;
    }
    let mut sink = ControlSink::from_output(output, next_request_id);
    let guard_depth = stores.client_store.get(client).map_or(0, |c| c.guard_depth);
    if is_control_client(stores, client) && guard_depth == 0 {
        flush_control_notifications_into(stores, &mut sink);
    }
    release_exiting_client_into(stores, &mut sink, client, reason, None);
    stores.cancel_status_timer(client);
    stores.cancel_format_cycle_timer(client);
    close_client_popup_on_exit_into(stores, &mut sink, client);
    stores.modes.remove_client(client, &mut stores.deadlines);
    drop(stores.state.disconnect_client(client));
    stores.remove_client_meta(client);
    refresh_latest_after_client_removal(stores);
    let request = RequestKind::EndClient {
        client,
        reason,
        message: None,
    };
    if let Some(request) = stores.client_store.store_exiting_request(client, request) {
        sink.emit_client_end(request);
    }
}

pub(crate) fn control_clients(stores: &Stores) -> u32 {
    if !stores.client_store.has_control_clients() {
        return 0;
    }
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let mut count = 0u32;
    for cid in clients {
        if let Some(cs) = stores.client_store.get(cid)
            && cs.flags.contains(ClientFlags::CONTROL)
        {
            count = count.saturating_add(1);
        }
    }
    count
}

pub(crate) fn attached_control_clients(stores: &Stores) -> u32 {
    if !stores.client_store.has_control_clients() {
        return 0;
    }
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let mut count = 0u32;
    for cid in clients {
        if let Some(cs) = stores.client_store.get(cid)
            && cs.flags.contains(ClientFlags::CONTROL)
            && stores.state.client(cid).and_then(|c| c.session).is_some()
        {
            count = count.saturating_add(1);
        }
    }
    count
}

pub(crate) fn session_control_clients(stores: &Stores, session: SessionId) -> u32 {
    if !stores.client_store.has_control_clients() {
        return 0;
    }
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let mut count = 0u32;
    for cid in clients {
        if let Some(cs) = stores.client_store.get(cid)
            && cs.flags.contains(ClientFlags::CONTROL)
            && stores.state.client(cid).and_then(|c| c.session) == Some(session)
        {
            count = count.saturating_add(1);
        }
    }
    count
}

pub(crate) fn window_layout_change_room(stores: &Stores, window: WindowId) -> u32 {
    if !stores.client_store.has_control_clients() {
        return 0;
    }
    let mut hosts = Vec::new();
    stores.state.collect_window_sessions(window, &mut hosts);
    if hosts.is_empty() {
        return 0;
    }
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let mut needed = 0u32;
    for cid in clients {
        let Some(cs) = stores.client_store.get(cid) else {
            continue;
        };
        if !cs.flags.contains(ClientFlags::CONTROL) {
            continue;
        }
        if let Some(sid) = stores.state.client(cid).and_then(|c| c.session)
            && hosts.contains(&sid)
        {
            needed = needed.saturating_add(1);
        }
    }
    needed
}

pub(crate) fn window_resize_room(stores: &Stores, window: WindowId) -> u32 {
    let Some(win) = stores.state.window(window) else {
        return 0;
    };
    let layout_notes = window_layout_change_room(stores, window);
    let note_mult = if stores.state.window_zoomed_pane(window).is_some() {
        3
    } else {
        1
    };
    win.pane_count
        .saturating_add(layout_notes.saturating_mul(note_mult))
}

pub(crate) fn window_resize_room_in_session(
    stores: &Stores,
    window: WindowId,
    dst_session: SessionId,
) -> u32 {
    let Some(win) = stores.state.window(window) else {
        return 0;
    };
    let mut hosts = Vec::new();
    stores.state.collect_window_sessions(window, &mut hosts);
    let mut layout_notes = window_layout_change_room(stores, window);
    if !hosts.contains(&dst_session) {
        layout_notes = layout_notes.saturating_add(session_control_clients(stores, dst_session));
    }
    let note_mult = if stores.state.window_zoomed_pane(window).is_some() {
        3
    } else {
        1
    };
    win.pane_count
        .saturating_add(layout_notes.saturating_mul(note_mult))
}

pub(crate) fn pending_deferred_resize_room(stores: &Stores, extra: &[WindowId]) -> u32 {
    let mut windows: Vec<WindowId> = stores
        .client_store
        .pending_window_resizes
        .iter()
        .map(|&(wid, _, _)| wid)
        .chain(extra.iter().copied())
        .collect();
    crate::small_sort::sort_unstable(&mut windows);
    windows.dedup();
    windows.into_iter().fold(0u32, |total, wid| {
        total.saturating_add(window_resize_room(stores, wid))
    })
}

pub(crate) fn kill_sessions_ordinary_overhead(stores: &Stores, victims: &[SessionId]) -> u32 {
    let ctrl = control_clients(stores);
    let attached = attached_control_clients(stores);
    let mut total = 0u32;
    let mut links = Vec::new();
    for &sid in victims {
        links.clear();
        stores.state.collect_session_links(sid, &mut links);
        let link_count = u32::try_from(links.len()).unwrap_or(u32::MAX);
        total = total.saturating_add(link_count.saturating_mul(attached));
        total = total.saturating_add(ctrl);
    }
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let mut affected_clients = 0u32;
    for cid in clients {
        if let Some(sid) = stores.state.client(cid).and_then(|c| c.session)
            && victims.contains(&sid)
        {
            affected_clients = affected_clients.saturating_add(1);
        }
    }
    total = total.saturating_add(affected_clients.saturating_mul(ctrl));
    if affected_clients > 0 {
        total = total.saturating_add(disposition_sweep_room(stores, victims, ctrl, attached));
        let mut windows = Vec::new();
        stores.state.collect_windows(&mut windows);
        let mut hosts = Vec::new();
        for wid in windows {
            hosts.clear();
            stores.state.collect_window_sessions(wid, &mut hosts);
            if hosts.iter().all(|h| victims.contains(h)) {
                continue;
            }
            if window_displayed_in_attached_session(&stores.state, wid)
                || stores
                    .client_store
                    .has_pending_deferred_resize(wid)
                    .is_some()
            {
                total = total.saturating_add(window_resize_room(stores, wid));
            }
        }
    } else {
        total = total.saturating_add(pending_deferred_resize_room(stores, &[]));
    }
    total
}

fn disposition_sweep_room(stores: &Stores, victims: &[SessionId], ctrl: u32, attached: u32) -> u32 {
    let mut sessions = Vec::new();
    stores.state.collect_sessions(&mut sessions);
    let mut links = Vec::new();
    let mut needed = 0u32;
    for sid in sessions {
        if victims.contains(&sid) || !destroys_unattached(stores, sid) {
            continue;
        }
        needed = needed.saturating_add(ctrl);
        stores.state.collect_session_links(sid, &mut links);
        for link in &links {
            let panes = stores
                .state
                .window(link.window)
                .map_or(0, |window| window.pane_count);
            needed = needed.saturating_add(attached).saturating_add(panes);
        }
    }
    needed
}

pub(crate) fn kill_window_ordinary_overhead(stores: &Stores, window: WindowId) -> u32 {
    let mut hosts = Vec::new();
    stores.state.collect_window_sessions(window, &mut hosts);
    let ctrl = control_clients(stores);
    let attached = attached_control_clients(stores);
    let mut total = 0u32;
    let mut destroyed_sessions = Vec::new();
    let mut extra_windows = Vec::new();
    let mut links = Vec::new();
    for &sid in &hosts {
        links.clear();
        stores.state.collect_session_links(sid, &mut links);
        let matching = links.iter().filter(|l| l.window == window).count();
        if matching == links.len() {
            if !destroyed_sessions.contains(&sid) {
                destroyed_sessions.push(sid);
            }
            if let Some(group_name) = stores.state.session_group_of(sid).map(<[u8]>::to_vec) {
                let mut members = Vec::new();
                stores
                    .state
                    .collect_session_group_members(&group_name, &mut members);
                for member in members {
                    if !destroyed_sessions.contains(&member) {
                        destroyed_sessions.push(member);
                    }
                }
            }
        } else {
            let match_u32 = u32::try_from(matching).unwrap_or(u32::MAX);
            total = total.saturating_add(match_u32.saturating_mul(attached));
            total = total.saturating_add(ctrl);
            extra_windows.extend(links.iter().map(|l| l.window).filter(|&wid| wid != window));
        }
    }
    if !destroyed_sessions.is_empty() {
        total = total.saturating_add(kill_sessions_ordinary_overhead(stores, &destroyed_sessions));
    }
    total.saturating_add(pending_deferred_resize_room(stores, &extra_windows))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttachDetachTiming {
    RemoveBeforeFlush,
    FlushOnControlExit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadonlyFlagChange {
    Keep,
    Insert,
    Toggle,
}

pub(crate) struct AttachRoomPlan<'a> {
    pub(crate) client: ClientId,
    pub(crate) dest: SessionId,
    pub(crate) dest_flags: ClientFlags,
    pub(crate) detached_others: &'a [ClientId],
    pub(crate) dest_window_override: Option<WindowId>,
    pub(crate) unzoomed_window: Option<WindowId>,
    pub(crate) detach_timing: AttachDetachTiming,
}

pub(crate) fn preview_attach_client_flags(
    stores: &Stores,
    client: ClientId,
    raw_flags: Option<&[u8]>,
    readonly_change: ReadonlyFlagChange,
) -> ClientFlags {
    let mut flags = stores
        .client_store
        .get(client)
        .map_or(ClientFlags::NONE, |c| c.flags);
    flags.insert(ClientFlags::ATTACHED);
    if let Some(raw) = raw_flags {
        for token in c_string_prefix(raw).split(|&b| b == b',') {
            let (negated, name) = match token.strip_prefix(b"!") {
                Some(rest) => (true, rest),
                None => (false, token),
            };
            if name == b"ignore-size" {
                if negated {
                    flags.remove(ClientFlags::IGNORESIZE);
                } else {
                    flags.insert(ClientFlags::IGNORESIZE);
                }
            }
        }
    }
    match readonly_change {
        ReadonlyFlagChange::Keep => {}
        ReadonlyFlagChange::Insert => {
            flags.insert(ClientFlags::READONLY);
            flags.insert(ClientFlags::IGNORESIZE);
        }
        ReadonlyFlagChange::Toggle => {
            if flags.contains(ClientFlags::READONLY) {
                flags.remove(ClientFlags::READONLY);
                flags.remove(ClientFlags::IGNORESIZE);
            } else {
                flags.insert(ClientFlags::READONLY);
                flags.insert(ClientFlags::IGNORESIZE);
            }
        }
    }
    flags
}

struct AttachSim<'a> {
    stores: &'a Stores,
    plan: &'a AttachRoomPlan<'a>,
    live_clients: Vec<ClientId>,
    destroyed: Vec<SessionId>,
    has_non_ignore_size: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SimResizeMode {
    Normal,
    Aggressive,
}

impl<'a> AttachSim<'a> {
    fn new(stores: &'a Stores, plan: &'a AttachRoomPlan<'a>) -> Self {
        let mut all_clients = Vec::new();
        stores.state.collect_clients(&mut all_clients);
        let live_clients: Vec<ClientId> = all_clients
            .into_iter()
            .filter(|cid| !plan.detached_others.contains(cid))
            .collect();
        let mut sim = Self {
            stores,
            plan,
            live_clients,
            destroyed: Vec::new(),
            has_non_ignore_size: false,
        };
        sim.destroyed = sim.compute_destroyed_sessions();
        sim.has_non_ignore_size = sim.live_clients.iter().any(|&cid| {
            sim.client_session(cid).is_some()
                && !sim.client_flags(cid).intersects(ClientFlags::NOSIZE_FLAGS)
                && !sim.client_flags(cid).contains(ClientFlags::IGNORESIZE)
        });
        sim
    }

    fn client_session(&self, cid: ClientId) -> Option<SessionId> {
        if cid == self.plan.client {
            return Some(self.plan.dest);
        }
        if self.plan.detached_others.contains(&cid) {
            return None;
        }
        self.stores.state.client(cid).and_then(|c| c.session)
    }

    fn client_flags(&self, cid: ClientId) -> ClientFlags {
        if cid == self.plan.client {
            return self.plan.dest_flags;
        }
        self.stores
            .client_store
            .get(cid)
            .map_or(ClientFlags::NONE, |c| c.flags)
    }

    fn attached_count_after(&self, sid: SessionId) -> u32 {
        let mut count = 0u32;
        for &cid in &self.live_clients {
            if self.client_session(cid) != Some(sid) {
                continue;
            }
            if !self
                .client_flags(cid)
                .intersects(ClientFlags::UNATTACHED_FLAGS)
            {
                count = count.saturating_add(1);
            }
        }
        count
    }

    fn compute_destroyed_sessions(&self) -> Vec<SessionId> {
        let mut sessions = Vec::new();
        self.stores.state.collect_sessions(&mut sessions);
        let mut destroyed = Vec::new();
        for sid in sessions {
            if self.attached_count_after(sid) != 0 {
                continue;
            }
            let mode = option_number(
                self.stores,
                Node::Session(OptSessionId(sid.raw())),
                b"destroy-unattached",
                0,
            );
            if mode == 0 {
                continue;
            }
            if (mode == 2 || mode == 3) && self.group_keeps_session(sid, mode, &destroyed) {
                continue;
            }
            destroyed.push(sid);
        }
        destroyed
    }

    fn group_keeps_session(&self, sid: SessionId, mode: i64, destroyed: &[SessionId]) -> bool {
        let Some(group_name) = self.stores.state.session_group_of(sid).map(<[u8]>::to_vec) else {
            return mode == 2;
        };
        let mut members = Vec::new();
        self.stores
            .state
            .collect_session_group_members(&group_name, &mut members);
        members
            .iter()
            .filter(|&&member| !destroyed.contains(&member))
            .count()
            <= 1
    }

    fn active_window(&self, sid: SessionId) -> Option<WindowId> {
        if sid == self.plan.dest && self.plan.dest_window_override.is_some() {
            return self.plan.dest_window_override;
        }
        active_window_of_session(&self.stores.state, sid)
    }

    fn ignore_client_size(&self, cid: ClientId) -> bool {
        if self.client_session(cid).is_none() {
            return true;
        }
        let flags = self.client_flags(cid);
        if flags.intersects(ClientFlags::NOSIZE_FLAGS) {
            return true;
        }
        if flags.contains(ClientFlags::IGNORESIZE) && self.has_non_ignore_size {
            return true;
        }
        if flags.contains(ClientFlags::CONTROL)
            && !flags.contains(ClientFlags::SIZECHANGED)
            && !flags.contains(ClientFlags::WINDOWSIZECHANGED)
        {
            return true;
        }
        false
    }

    fn client_tty_dimensions(&self, cid: ClientId) -> (u32, u32) {
        let meta = self.stores.client_meta(cid);
        let cx = meta.map_or(DEFAULT_WIDTH, |m| m.width);
        let sy_raw = meta.map_or(DEFAULT_HEIGHT, |m| m.height);
        let Some(sid) = self.client_session(cid) else {
            return (cx, sy_raw);
        };
        let status_lines = session_status_lines(self.stores, sid);
        let status_off =
            sy_raw <= status_lines || self.client_flags(cid).contains(ClientFlags::CONTROL);
        let used = if status_off { 0 } else { status_lines };
        (cx, sy_raw.saturating_sub(used))
    }

    fn client_window_dimensions(&self, cid: ClientId, window: WindowId) -> (u32, u32) {
        if let Some(cs) = self.stores.client_store.get(cid)
            && let Some((cx, cy)) = cs.window_size(window)
            && cx != 0
            && cy != 0
        {
            return (cx, cy);
        }
        self.client_tty_dimensions(cid)
    }

    fn skip_client_for_window(&self, cid: ClientId, window: WindowId, mode: SimResizeMode) -> bool {
        if self.ignore_client_size(cid) {
            return true;
        }
        let Some(sid) = self.client_session(cid) else {
            return true;
        };
        match mode {
            SimResizeMode::Aggressive => self.active_window(sid) != Some(window),
            SimResizeMode::Normal => !session_has_window(&self.stores.state, sid, window),
        }
    }

    fn window_latest(&self, window: WindowId) -> Option<ClientId> {
        if self.active_window(self.plan.dest) == Some(window) {
            return Some(self.plan.client);
        }
        let current = self.stores.client_store.window_latest(window);
        if let Some(cid) = current
            && !self.plan.detached_others.contains(&cid)
        {
            return Some(cid);
        }
        let mut best: Option<(ClientId, multiplexer_state::ActivityStamp)> = None;
        for &cid in &self.live_clients {
            if self.client_session(cid).and_then(|s| self.active_window(s)) != Some(window) {
                continue;
            }
            let Some(snap) = self.stores.state.client(cid) else {
                continue;
            };
            if best.is_none_or(|(_, stamp)| snap.activity.is_newer_than(stamp)) {
                best = Some((cid, snap.activity));
            }
        }
        best.map(|(cid, _)| cid)
    }

    fn clamp_window_overrides(
        &self,
        window: WindowId,
        mode: SimResizeMode,
        sx: &mut u32,
        sy: &mut u32,
    ) {
        for &cid in &self.live_clients {
            if self.skip_client_for_window(cid, window, mode) {
                continue;
            }
            if let Some(cs) = self.stores.client_store.get(cid)
                && cs.flags.contains(ClientFlags::WINDOWSIZECHANGED)
                && let Some((cx, cy)) = cs.window_size(window)
            {
                if cx != 0 && *sx > cx {
                    *sx = cx;
                }
                if cy != 0 && *sy > cy {
                    *sy = cy;
                }
            }
        }
    }

    fn calculate_window_size(
        &self,
        window: WindowId,
        size_type: i64,
        mode: SimResizeMode,
    ) -> Option<(u32, u32)> {
        let (mut sx, mut sy) = match size_type {
            WINDOW_SIZE_LARGEST => (0_u32, 0_u32),
            WINDOW_SIZE_MANUAL => self.stores.state.window_manual_size(window).or_else(|| {
                self.stores
                    .state
                    .window(window)
                    .map(|w| (w.width, w.height))
            })?,
            _ => (u32::MAX, u32::MAX),
        };
        let n = if size_type == WINDOW_SIZE_LATEST {
            self.live_clients
                .iter()
                .filter(|&&cid| {
                    !self.ignore_client_size(cid)
                        && self
                            .client_session(cid)
                            .is_some_and(|sid| session_has_window(&self.stores.state, sid, window))
                })
                .take(2)
                .count()
        } else {
            0
        };
        let latest = self.window_latest(window);
        if size_type != WINDOW_SIZE_MANUAL {
            for &cid in &self.live_clients {
                if self.skip_client_for_window(cid, window, mode) {
                    continue;
                }
                if size_type == WINDOW_SIZE_LATEST && n > 1 && latest != Some(cid) {
                    continue;
                }
                let (cx, cy) = self.client_window_dimensions(cid, window);
                if size_type == WINDOW_SIZE_LARGEST {
                    sx = sx.max(cx);
                    sy = sy.max(cy);
                } else {
                    sx = sx.min(cx);
                    sy = sy.min(cy);
                }
            }
        }
        self.clamp_window_overrides(window, mode, &mut sx, &mut sy);
        let found = match size_type {
            WINDOW_SIZE_MANUAL => true,
            WINDOW_SIZE_LARGEST => sx != 0 && sy != 0,
            _ => sx != u32::MAX && sy != u32::MAX,
        };
        found.then_some((
            sx.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
            sy.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
        ))
    }

    fn window_displayed_after(&self, window: WindowId) -> bool {
        let mut sessions = Vec::new();
        self.stores.state.collect_sessions(&mut sessions);
        sessions.into_iter().any(|sid| {
            !self.destroyed.contains(&sid)
                && self.attached_count_after(sid) > 0
                && self.active_window(sid) == Some(window)
        })
    }

    fn layout_notes_for_window(&self, window: WindowId) -> u32 {
        if !self.stores.client_store.has_control_clients() {
            return 0;
        }
        let mut hosts = Vec::new();
        self.stores
            .state
            .collect_window_sessions(window, &mut hosts);
        let mut needed = 0u32;
        for &cid in &self.live_clients {
            let Some(cs) = self.stores.client_store.get(cid) else {
                continue;
            };
            if !cs.flags.contains(ClientFlags::CONTROL) {
                continue;
            }
            if let Some(sid) = self.client_session(cid)
                && !self.destroyed.contains(&sid)
                && hosts.contains(&sid)
            {
                needed = needed.saturating_add(1);
            }
        }
        needed
    }

    fn resize_room(&self) -> u32 {
        let mut windows = Vec::new();
        self.stores.state.collect_windows(&mut windows);
        let mut hosts = Vec::new();
        let mut total = 0u32;
        for wid in windows {
            hosts.clear();
            self.stores.state.collect_window_sessions(wid, &mut hosts);
            if hosts.iter().all(|h| self.destroyed.contains(h)) {
                continue;
            }
            let Some(win) = self.stores.state.window(wid) else {
                continue;
            };
            let node = Node::Window(OptWindowId(wid.raw()));
            let size_type = option_number(self.stores, node, b"window-size", WINDOW_SIZE_LATEST);
            let mode = if option_number(self.stores, node, b"aggressive-resize", 0) != 0 {
                SimResizeMode::Aggressive
            } else {
                SimResizeMode::Normal
            };
            let already_pending = self.stores.client_store.has_pending_deferred_resize(wid);
            let next_size = self.calculate_window_size(wid, size_type, mode);
            let applies = if size_type == WINDOW_SIZE_MANUAL {
                next_size.is_some_and(|(sx, sy)| sx != win.width || sy != win.height)
            } else {
                let will_be_pending = already_pending.is_some()
                    || next_size.is_some_and(|(sx, sy)| sx != win.width || sy != win.height);
                will_be_pending && self.window_displayed_after(wid)
            };
            if !applies {
                continue;
            }
            total = total.saturating_add(win.pane_count);
            let layout_notes = self.layout_notes_for_window(wid);
            let zoomed = self.stores.state.window_zoomed_pane(wid).is_some()
                && self.plan.unzoomed_window != Some(wid);
            let note_mult = if zoomed { 3 } else { 1 };
            total = total.saturating_add(layout_notes.saturating_mul(note_mult));
        }
        total
    }

    fn detached_victim_control_notes(&self, live_ctrl: u32, detached_ctrl_u32: u32) -> u32 {
        let mut total = 0u32;
        let mut remaining_ctrl = live_ctrl.saturating_add(detached_ctrl_u32);
        for &victim in self.plan.detached_others {
            let victim_is_ctrl = self
                .stores
                .client_store
                .get(victim)
                .is_some_and(|cs| cs.flags.contains(ClientFlags::CONTROL));
            if victim_is_ctrl {
                remaining_ctrl = remaining_ctrl.saturating_sub(1);
            }
            if self
                .stores
                .state
                .client(victim)
                .and_then(|c| c.session)
                .is_some()
            {
                let recipients = match self.plan.detach_timing {
                    AttachDetachTiming::RemoveBeforeFlush => live_ctrl,
                    AttachDetachTiming::FlushOnControlExit => remaining_ctrl,
                };
                total = total.saturating_add(recipients);
            }
        }
        total
    }

    fn control_notification_room(&self) -> u32 {
        if !self.stores.client_store.has_control_clients() {
            return 0;
        }
        let mut live_ctrl = 0u32;
        let mut live_attached_ctrl = 0u32;
        for &cid in &self.live_clients {
            if let Some(cs) = self.stores.client_store.get(cid)
                && cs.flags.contains(ClientFlags::CONTROL)
            {
                live_ctrl = live_ctrl.saturating_add(1);
                if self.client_session(cid).is_some() {
                    live_attached_ctrl = live_attached_ctrl.saturating_add(1);
                }
            }
        }
        let detached_ctrl = self
            .plan
            .detached_others
            .iter()
            .filter(|&&cid| {
                self.stores
                    .client_store
                    .get(cid)
                    .is_some_and(|cs| cs.flags.contains(ClientFlags::CONTROL))
            })
            .count();
        let detached_ctrl_u32 = u32::try_from(detached_ctrl).unwrap_or(u32::MAX);
        let mut total = match self.plan.detach_timing {
            AttachDetachTiming::RemoveBeforeFlush => live_attached_ctrl,
            AttachDetachTiming::FlushOnControlExit => {
                live_attached_ctrl.saturating_add(detached_ctrl_u32)
            }
        };
        total =
            total.saturating_add(self.detached_victim_control_notes(live_ctrl, detached_ctrl_u32));
        let mut links = Vec::new();
        for &sid in &self.destroyed {
            links.clear();
            self.stores.state.collect_session_links(sid, &mut links);
            let link_count = u32::try_from(links.len()).unwrap_or(u32::MAX);
            total = total.saturating_add(link_count.saturating_mul(live_attached_ctrl));
            total = total.saturating_add(live_ctrl);
        }
        total
    }
}

pub(crate) fn session_attach_ordinary_room(stores: &Stores, plan: &AttachRoomPlan<'_>) -> u32 {
    let sim = AttachSim::new(stores, plan);
    let destroy_panes = if sim.destroyed.is_empty() {
        0
    } else {
        count_closed_panes_for_sessions(stores, &sim.destroyed)
    };
    destroy_panes
        .saturating_add(sim.resize_room())
        .saturating_add(sim.control_notification_room())
}

fn count_closed_panes_for_sessions(stores: &Stores, destroyed: &[SessionId]) -> u32 {
    let mut seen_windows = Vec::new();
    let mut links = Vec::new();
    let mut hosts = Vec::new();
    let mut closed = 0u32;
    for &sid in destroyed {
        links.clear();
        stores.state.collect_session_links(sid, &mut links);
        for link in &links {
            if seen_windows.contains(&link.window) {
                continue;
            }
            seen_windows.push(link.window);
            hosts.clear();
            stores
                .state
                .collect_window_sessions(link.window, &mut hosts);
            if hosts.iter().all(|host| destroyed.contains(host)) {
                closed = closed
                    .saturating_add(stores.state.window(link.window).map_or(0, |w| w.pane_count));
            }
        }
    }
    closed
}

pub(crate) fn sweep_destroy_unattached(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
) {
    let mut sink = ControlSink::from_output(output, next_request_id);
    sweep_destroy_unattached_into(stores, &mut sink, UnattachedSweep::ClientChange(None));
}

pub(crate) fn sweep_cli_destroy_unattached(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
) -> bool {
    let mut sink = ControlSink::from_output(output, next_request_id);
    sweep_destroy_unattached_into(stores, &mut sink, UnattachedSweep::CliExit)
}

const UNATTACHED_SWEEP_DEPTH_MAX: u32 = 16;

#[derive(Clone, Copy)]
enum UnattachedSweep {
    ClientChange(Option<SessionId>),
    CliExit,
}

fn sweep_destroy_unattached_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    cause: UnattachedSweep,
) -> bool {
    sweep_destroy_unattached_at(stores, sink, cause, 0)
}

fn sweep_destroy_unattached_at(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    cause: UnattachedSweep,
    depth: u32,
) -> bool {
    if depth >= UNATTACHED_SWEEP_DEPTH_MAX {
        return true;
    }
    let now_ms = stores.now_ms;
    let mut sessions = Vec::new();
    stores.state.collect_sessions(&mut sessions);
    let mut destroyed_any = false;
    let mut complete = true;
    let mut upstream_skips: Option<SessionId> = None;
    for sid in sessions {
        if matches!(cause, UnattachedSweep::ClientChange(Some(excluded)) if excluded == sid)
            || !destroys_unattached(stores, sid)
        {
            continue;
        }
        if upstream_skips == Some(sid) {
            stores.client_store.note_swept_session_upstream_skips();
        }
        upstream_skips = None;
        let follower = session_after_unless_first(stores, sid);
        if let (UnattachedSweep::CliExit, ControlSink::Output { output, .. }) = (cause, &*sink)
            && output.remaining_request_capacity()
                < count_closed_panes_for_sessions(stores, &[sid]) as usize
        {
            complete = false;
            break;
        }
        let mut ended_priors = Vec::new();
        dispose_session_clients_into(stores, sink, sid, now_ms, &mut ended_priors, depth + 1);
        let mut ended_clients = Vec::new();
        finish_exiting_clients_in_stores(stores, &ended_priors, &mut ended_clients);
        emit_ended_clients_into(stores, sink, &ended_clients);
        let mut closed_panes = Vec::new();
        if stores.state.kill_session(sid, &mut closed_panes).is_ok() {
            destroyed_any = true;
            upstream_skips = follower;
            for pane in closed_panes {
                sink.emit_request(RequestKind::ClosePane { pane });
            }
            flush_control_notifications_into(stores, sink);
        }
    }
    if destroyed_any {
        recalculate_sizes_now_into(stores, sink, ResizeTiming::Deferred);
    }
    complete
}

fn session_after_unless_first(stores: &Stores, sid: SessionId) -> Option<SessionId> {
    let mut order = Vec::new();
    stores.state.collect_sessions(&mut order);
    let position = order.iter().position(|&other| other == sid)?;
    if position == 0 {
        return None;
    }
    order.get(position + 1).copied()
}

pub(crate) fn any_session_awaits_unattached_sweep(stores: &Stores) -> bool {
    let mut sessions = Vec::new();
    stores.state.collect_sessions(&mut sessions);
    sessions
        .into_iter()
        .any(|sid| destroys_unattached(stores, sid))
}

fn destroys_unattached(stores: &Stores, sid: SessionId) -> bool {
    if stores.state.session_attached_count(sid) != Some(0) {
        return false;
    }
    let mode = option_number(
        stores,
        Node::Session(OptSessionId(sid.raw())),
        b"destroy-unattached",
        0,
    );
    match mode {
        1 => true,
        2 | 3 => match stores.state.session_group_of(sid) {
            Some(group) => stores.state.session_group_member_count(group) > 1,
            None => mode == 3,
        },
        _ => false,
    }
}

fn ignore_client_size(stores: &Stores, client: ClientId) -> bool {
    let Some(snap) = stores.state.client(client) else {
        return true;
    };
    if snap.session.is_none() {
        return true;
    }
    let Some(cs) = stores.client_store.get(client) else {
        return true;
    };
    if cs.flags.intersects(ClientFlags::NOSIZE_FLAGS) {
        return true;
    }
    if cs.flags.contains(ClientFlags::IGNORESIZE) {
        let mut all = Vec::new();
        stores.state.collect_clients(&mut all);
        for other in all {
            if stores.state.client(other).and_then(|c| c.session).is_none() {
                continue;
            }
            let Some(ocs) = stores.client_store.get(other) else {
                continue;
            };
            if ocs.flags.intersects(ClientFlags::NOSIZE_FLAGS) {
                continue;
            }
            if !ocs.flags.contains(ClientFlags::IGNORESIZE) {
                return true;
            }
        }
    }
    if cs.flags.contains(ClientFlags::CONTROL)
        && !cs.flags.contains(ClientFlags::SIZECHANGED)
        && !cs.flags.contains(ClientFlags::WINDOWSIZECHANGED)
    {
        return true;
    }
    false
}

fn status_line_size_for_client(stores: &Stores, client: ClientId) -> u32 {
    let Some(cs) = stores.client_store.get(client) else {
        return 0;
    };
    if cs.flags.contains(ClientFlags::STATUSOFF) {
        return 0;
    }
    let Some(session) = stores.state.client(client).and_then(|c| c.session) else {
        return 0;
    };
    session_status_lines(stores, session)
}

fn clients_with_window(stores: &Stores, window: WindowId) -> u32 {
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let mut count = 0_u32;
    for cid in clients {
        if ignore_client_size(stores, cid) {
            continue;
        }
        let Some(sid) = stores.state.client(cid).and_then(|c| c.session) else {
            continue;
        };
        if !session_has_window(&stores.state, sid, window) {
            continue;
        }
        count += 1;
        if count > 1 {
            break;
        }
    }
    count
}

fn calculate_window_size(
    stores: &Stores,
    window: WindowId,
    size_type: i64,
    aggressive: bool,
) -> Option<(u32, u32)> {
    let (mut sx, mut sy) = match size_type {
        WINDOW_SIZE_LARGEST => (0_u32, 0_u32),
        WINDOW_SIZE_MANUAL => stores
            .state
            .window_manual_size(window)
            .or_else(|| stores.state.window(window).map(|w| (w.width, w.height)))?,
        _ => (u32::MAX, u32::MAX),
    };
    let n = if size_type == WINDOW_SIZE_LATEST {
        clients_with_window(stores, window)
    } else {
        0
    };
    let latest = stores.client_store.window_latest(window);
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    if size_type != WINDOW_SIZE_MANUAL {
        for &cid in &clients {
            if skip_client_for_window(stores, cid, window, aggressive) {
                continue;
            }
            if size_type == WINDOW_SIZE_LATEST && n > 1 && latest != Some(cid) {
                continue;
            }
            let (cx, cy) = client_window_dimensions(stores, cid, window);
            if size_type == WINDOW_SIZE_LARGEST {
                sx = sx.max(cx);
                sy = sy.max(cy);
            } else {
                sx = sx.min(cx);
                sy = sy.min(cy);
            }
        }
    }
    clamp_by_window_overrides(stores, &clients, window, aggressive, &mut sx, &mut sy);
    let found = match size_type {
        WINDOW_SIZE_MANUAL => true,
        WINDOW_SIZE_LARGEST => sx != 0 && sy != 0,
        _ => sx != u32::MAX && sy != u32::MAX,
    };
    found.then_some((
        sx.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
        sy.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
    ))
}

fn skip_client_for_window(
    stores: &Stores,
    client: ClientId,
    window: WindowId,
    aggressive: bool,
) -> bool {
    if ignore_client_size(stores, client) {
        return true;
    }
    let Some(sid) = stores.state.client(client).and_then(|c| c.session) else {
        return true;
    };
    if aggressive {
        active_window_of_session(&stores.state, sid) != Some(window)
    } else {
        !session_has_window(&stores.state, sid, window)
    }
}

fn client_tty_dimensions(stores: &Stores, client: ClientId) -> (u32, u32) {
    let meta = stores.client_meta(client);
    let cx = meta.map_or(DEFAULT_WIDTH, |m| m.width);
    let sy_raw = meta.map_or(DEFAULT_HEIGHT, |m| m.height);
    let cy = sy_raw.saturating_sub(status_line_size_for_client(stores, client));
    (cx, cy)
}

fn client_window_dimensions(stores: &Stores, client: ClientId, window: WindowId) -> (u32, u32) {
    if let Some(cs) = stores.client_store.get(client)
        && let Some((cx, cy)) = cs.window_size(window)
        && cx != 0
        && cy != 0
    {
        return (cx, cy);
    }
    client_tty_dimensions(stores, client)
}

pub(crate) fn default_window_size_for_client(
    stores: &Stores,
    client: Option<ClientId>,
    session: Option<SessionId>,
) -> Option<(u32, u32)> {
    let size_type = option_number(
        stores,
        Node::GlobalWindow,
        b"window-size",
        WINDOW_SIZE_LATEST,
    );
    if size_type == WINDOW_SIZE_LATEST
        && let Some(cid) = client
        && !ignore_client_size(stores, cid)
    {
        let (cx, cy) = client_tty_dimensions(stores, cid);
        return Some((
            cx.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
            cy.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
        ));
    }
    let client = client.filter(|&cid| !is_control_client(stores, cid));
    if size_type == WINDOW_SIZE_MANUAL {
        return None;
    }
    let (mut sx, mut sy) = if size_type == WINDOW_SIZE_LARGEST {
        (0_u32, 0_u32)
    } else {
        (u32::MAX, u32::MAX)
    };
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for cid in clients {
        if Some(cid) != client {
            if ignore_client_size(stores, cid) {
                continue;
            }
            if stores.state.client(cid).and_then(|c| c.session) != session {
                continue;
            }
        }
        let (cx, cy) = client_tty_dimensions(stores, cid);
        if size_type == WINDOW_SIZE_LARGEST {
            sx = sx.max(cx);
            sy = sy.max(cy);
        } else {
            sx = sx.min(cx);
            sy = sy.min(cy);
        }
    }
    let found = if size_type == WINDOW_SIZE_LARGEST {
        sx != 0 && sy != 0
    } else {
        sx != u32::MAX && sy != u32::MAX
    };
    found.then_some((
        sx.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
        sy.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
    ))
}

fn clamp_by_window_overrides(
    stores: &Stores,
    clients: &[ClientId],
    window: WindowId,
    aggressive: bool,
    sx: &mut u32,
    sy: &mut u32,
) {
    for &cid in clients {
        if skip_client_for_window(stores, cid, window, aggressive) {
            continue;
        }
        let Some(cs) = stores.client_store.get(cid) else {
            continue;
        };
        if !cs.flags.contains(ClientFlags::WINDOWSIZECHANGED) {
            continue;
        }
        let Some((cx, cy)) = cs.window_size(window) else {
            continue;
        };
        if cx != 0 && *sx > cx {
            *sx = cx;
        }
        if cy != 0 && *sy > cy {
            *sy = cy;
        }
    }
}

pub(crate) fn default_window_size(stores: &Stores, session: SessionId) -> (u32, u32) {
    if let Some(raw) = option_string(
        stores,
        Node::Session(OptSessionId(session.raw())),
        b"default-size",
    ) && let Some((sx, sy)) = parse_wxh_pair(raw, b'x')
    {
        return (
            sx.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
            sy.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX),
        );
    }
    (DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

pub(crate) fn parse_wxh_pair(raw: &[u8], sep: u8) -> Option<(u32, u32)> {
    let slice = c_string_prefix(raw);
    let pos = slice.iter().position(|&b| b == sep)?;
    let left = parse_u32_exact(&slice[..pos])?;
    let right = parse_u32_exact(&slice[pos + 1..])?;
    Some((left, right))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResizeTiming {
    Deferred,
    Immediate,
}

fn recalculate_sizes_now_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    timing: ResizeTiming,
) {
    update_attached_counts_and_status(stores);
    recalculate_window_sizes_into(stores, sink, timing);
}

fn recalculate_window_sizes_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    timing: ResizeTiming,
) {
    let defaults = WindowSizeOptions {
        size_type: option_number(
            stores,
            Node::GlobalWindow,
            b"window-size",
            WINDOW_SIZE_LATEST,
        ),
        aggressive: option_number(stores, Node::GlobalWindow, b"aggressive-resize", 0),
    };
    let mut windows = Vec::new();
    stores.state.collect_windows(&mut windows);
    crate::small_sort::sort_unstable(&mut windows);
    for wid in windows {
        recalculate_window_size_into(stores, sink, wid, defaults, timing);
    }
}

#[derive(Clone, Copy)]
struct WindowSizeOptions {
    size_type: i64,
    aggressive: i64,
}

fn window_option_number(tree: Option<&OptionTree>, name: &[u8], global: i64, fallback: i64) -> i64 {
    match tree.and_then(|tree| tree.get(name)) {
        Some(entry) => scalar_number(&entry.value, fallback),
        None => global,
    }
}

pub(crate) fn recalculate_sizes_now(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    now: bool,
) {
    let mut sink = ControlSink::from_output(output, next_request_id);
    let timing = if now {
        ResizeTiming::Immediate
    } else {
        ResizeTiming::Deferred
    };
    recalculate_sizes_now_into(stores, &mut sink, timing);
}

fn update_attached_counts_and_status(stores: &mut Stores) {
    let mut sessions = Vec::new();
    stores.state.collect_sessions(&mut sessions);
    let mut counts: Vec<(SessionId, u32)> = sessions.into_iter().map(|sid| (sid, 0)).collect();
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for cid in &clients {
        let Some(sid) = stores.state.client(*cid).and_then(|c| c.session) else {
            continue;
        };
        let unattached = stores
            .client_store
            .get(*cid)
            .is_some_and(|c| c.flags.intersects(ClientFlags::UNATTACHED_FLAGS));
        if !unattached && let Some(entry) = counts.iter_mut().find(|(id, _)| *id == sid) {
            entry.1 = entry.1.saturating_add(1);
        }
    }
    for (sid, count) in counts {
        drop(stores.state.set_session_attached(sid, count));
    }
    for cid in clients {
        if ignore_client_size(stores, cid) {
            continue;
        }
        let Some(sid) = stores.state.client(cid).and_then(|c| c.session) else {
            continue;
        };
        let status_lines = session_status_lines(stores, sid);
        let height = stores.client_meta(cid).map_or(DEFAULT_HEIGHT, |m| m.height);
        if let Some(cs) = stores.client_store.get_mut(cid) {
            if height <= status_lines || cs.flags.contains(ClientFlags::CONTROL) {
                cs.flags.insert(ClientFlags::STATUSOFF);
            } else {
                cs.flags.remove(ClientFlags::STATUSOFF);
            }
        }
    }
}

fn recalculate_window_size_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    window: WindowId,
    defaults: WindowSizeOptions,
    timing: ResizeTiming,
) {
    let Some(win_snap) = stores.state.window(window) else {
        return;
    };
    let tree = stores.options.tree(Node::Window(OptWindowId(window.raw())));
    let size_type =
        window_option_number(tree, b"window-size", defaults.size_type, WINDOW_SIZE_LATEST);
    let aggressive = window_option_number(tree, b"aggressive-resize", defaults.aggressive, 0) != 0;
    let Some((sx, sy)) = calculate_window_size(stores, window, size_type, aggressive) else {
        return;
    };
    let immediate = timing == ResizeTiming::Immediate;
    let unchanged = if let Some((px, py)) = stores.client_store.has_pending_deferred_resize(window)
    {
        !immediate && px == sx && py == sy
    } else {
        !immediate && win_snap.width == sx && win_snap.height == sy
    };
    if unchanged {
        return;
    }
    if immediate || size_type == WINDOW_SIZE_MANUAL {
        apply_window_resize_into(stores, sink, window, sx, sy);
    } else {
        stores
            .client_store
            .set_pending_deferred_resize(window, sx, sy);
    }
}

fn apply_deferred_resizes_into(stores: &mut Stores, sink: &mut ControlSink<'_>) {
    if stores.client_store.pending_window_resizes.is_empty() {
        return;
    }
    let mut pending = stores.client_store.pending_window_resizes.clone();
    crate::small_sort::sort_unstable_by_key(&mut pending, |&(wid, _, _)| wid);
    for (wid, sx, sy) in pending {
        if !window_displayed_in_attached_session(&stores.state, wid) {
            continue;
        }
        apply_window_resize_into(stores, sink, wid, sx, sy);
    }
}

pub(crate) fn apply_deferred_resizes(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
) {
    let mut sink = ControlSink::from_output(output, next_request_id);
    apply_deferred_resizes_into(stores, &mut sink);
}

fn window_displayed_in_attached_session(state: &State, window: WindowId) -> bool {
    let mut sessions = Vec::new();
    state.collect_sessions(&mut sessions);
    sessions.into_iter().any(|sid| {
        state.session_attached_count(sid).unwrap_or(0) > 0
            && active_window_of_session(state, sid) == Some(window)
    })
}

fn apply_window_resize_into(
    stores: &mut Stores,
    sink: &mut ControlSink<'_>,
    window: WindowId,
    sx: u32,
    sy: u32,
) {
    let sx = sx.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX);
    let sy = sy.clamp(WINDOW_SIZE_MIN, WINDOW_SIZE_MAX);
    if !stores.fits_resize(window, sx, sy) {
        stores.client_store.clear_pending_deferred_resize(window);
        return;
    }
    let mut panes = Vec::new();
    stores.state.collect_window_panes(window, &mut panes);
    let before: Vec<(PaneId, u32, u32)> = panes
        .iter()
        .filter_map(|&pid| {
            stores
                .state
                .pane(pid)
                .map(|p| (pid, p.rect.width, p.rect.height))
        })
        .collect();
    let zoomed_pane = stores.state.window_zoomed_pane(window);
    if zoomed_pane.is_some() {
        drop(stores.state.unzoom_window(window));
        flush_control_notifications_into(stores, sink);
    }
    if stores
        .state
        .fit_window_without_layout_event(window, sx, sy)
        .is_err()
    {
        return;
    }
    if let Some(zwp) = zoomed_pane {
        drop(stores.state.zoom_pane(window, zwp));
        flush_control_notifications_into(stores, sink);
    }
    stores.state.record_window_layout_changed(window);
    stores.client_store.clear_pending_deferred_resize(window);
    for (pid, old_w, old_h) in before {
        if let Some(after) = stores.state.pane(pid)
            && (after.rect.width != old_w || after.rect.height != old_h)
        {
            sink.emit_request(RequestKind::ResizePane {
                pane: pid,
                width: after.rect.width,
                height: after.rect.height,
            });
        }
    }
}

pub(crate) fn apply_window_resize(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    window: WindowId,
    sx: u32,
    sy: u32,
) {
    let mut sink = ControlSink::from_output(output, next_request_id);
    apply_window_resize_into(stores, &mut sink, window, sx, sy);
}

pub(crate) fn parse_subscription_spec(
    raw: &[u8],
) -> Option<(Vec<u8>, SubscriptionTargetKind, Vec<u8>)> {
    let slice = c_string_prefix(raw);
    let first_colon = slice.iter().position(|&b| b == b':')?;
    let name = &slice[..first_colon];
    let rest = &slice[first_colon + 1..];
    let second_colon = rest.iter().position(|&b| b == b':')?;
    let what = &rest[..second_colon];
    let format = &rest[second_colon + 1..];
    let kind = if what == b"%*" {
        SubscriptionTargetKind::AllPanes
    } else if let Some(id_bytes) = what.strip_prefix(b"%") {
        SubscriptionTargetKind::Pane(PaneId::new(parse_u32_exact(id_bytes)?))
    } else if what == b"@*" {
        SubscriptionTargetKind::AllWindows
    } else if let Some(id_bytes) = what.strip_prefix(b"@") {
        SubscriptionTargetKind::Window(WindowId::new(parse_u32_exact(id_bytes)?))
    } else if what.is_empty() {
        SubscriptionTargetKind::Session
    } else {
        return None;
    };
    Some((name.to_vec(), kind, format.to_vec()))
}

pub(crate) fn update_subscription(
    stores: &mut Stores,
    client: ClientId,
    raw: &[u8],
    now_ms: u64,
    output: &mut Output,
) -> Result<(), Vec<u8>> {
    let Some((name, kind, format)) = parse_subscription_spec(raw) else {
        let key = c_string_prefix(raw);
        if let Some(cs) = stores.client_store.get_mut(client) {
            cs.subscriptions.retain(|sub| sub.name.as_slice() != key);
            if cs.subscriptions.is_empty() {
                cs.subscription_timer_armed = false;
                stores
                    .deadlines
                    .cancel_matching(DeadlineTag::ControlSubscription, client.raw());
            }
        }
        return Ok(());
    };
    if name.len().saturating_add(format.len()) > CONTROL_SUBSCRIPTION_BYTES_MAX {
        output.push_difference(Difference::new(DIFF_CONTROL_SUBSCRIPTION_BYTES_MAX));
        return Err(format!(
            "limit reached for control subscription bytes (max {CONTROL_SUBSCRIPTION_BYTES_MAX})"
        )
        .into_bytes());
    }
    let Some(cs) = stores.client_store.get_mut(client) else {
        return Ok(());
    };
    cs.subscriptions.retain(|sub| sub.name != name);
    if cs.subscriptions.len() >= CONTROL_SUBSCRIPTIONS_MAX {
        output.push_difference(Difference::new(DIFF_CONTROL_SUBSCRIPTIONS_MAX));
        return Err(format!(
            "limit reached for control subscriptions (max {CONTROL_SUBSCRIPTIONS_MAX})"
        )
        .into_bytes());
    }
    cs.subscriptions.push(ControlSubscription {
        name,
        kind,
        format,
        last_values: Vec::new(),
    });
    if !cs.subscription_timer_armed {
        cs.subscription_timer_armed = stores
            .deadlines
            .arm(
                now_ms.saturating_add(SUBSCRIPTION_INTERVAL_MS),
                DeadlineTag::ControlSubscription,
                client.raw(),
            )
            .is_ok();
    }
    Ok(())
}

type SubSnapshot = (
    Vec<u8>,
    SubscriptionTargetKind,
    Vec<u8>,
    Vec<(SubscriptionCacheKey, Vec<u8>)>,
);

pub(crate) fn evaluate_client_subscriptions(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    client: ClientId,
    now_ms: u64,
) -> Result<(), Vec<crate::io::PaneFactQuery>> {
    evaluate_client_subscriptions_with_facts(stores, output, next_request_id, client, now_ms, &[])
}

pub(crate) fn evaluate_client_subscriptions_with_facts(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    client: ClientId,
    now_ms: u64,
    resolved_facts: &[(crate::io::PaneFactQuery, crate::io::ResolvedFactValue)],
) -> Result<(), Vec<crate::io::PaneFactQuery>> {
    let Some(session) = stores.state.client(client).and_then(|c| c.session) else {
        return Ok(());
    };
    let subs_snapshot: Vec<SubSnapshot> = match stores.client_store.get(client) {
        Some(cs) if !cs.subscriptions.is_empty() => cs
            .subscriptions
            .iter()
            .map(|sub| {
                (
                    sub.name.clone(),
                    sub.kind,
                    sub.format.clone(),
                    sub.last_values.clone(),
                )
            })
            .collect(),
        _ => return Ok(()),
    };
    let mut updated_caches = Vec::with_capacity(subs_snapshot.len());
    let mut to_emit = Vec::new();
    let mut missing_queries = Vec::new();
    for (name, kind, format, old_cache) in subs_snapshot {
        let cache = evaluate_one_subscription(
            stores,
            client,
            session,
            &name,
            kind,
            &format,
            &old_cache,
            now_ms,
            resolved_facts,
            &mut to_emit,
            &mut missing_queries,
        );
        updated_caches.push(cache);
    }
    if !missing_queries.is_empty() {
        return Err(missing_queries);
    }
    if let Some(cs) = stores.client_store.get_mut(client) {
        for (sub, cache) in cs.subscriptions.iter_mut().zip(updated_caches) {
            sub.last_values = cache;
        }
        if cs.subscriptions.is_empty() {
            cs.subscription_timer_armed = false;
        } else {
            cs.subscription_timer_armed = stores
                .deadlines
                .arm(
                    now_ms.saturating_add(SUBSCRIPTION_INTERVAL_MS),
                    DeadlineTag::ControlSubscription,
                    client.raw(),
                )
                .is_ok();
        }
    }
    for line in to_emit {
        deliver_control_line(stores, output, next_request_id, client, line);
    }
    Ok(())
}

pub(crate) fn rearm_subscriptions_after_eval_failure(
    stores: &mut Stores,
    client: ClientId,
    now_ms: u64,
) {
    if let Some(cs) = stores.client_store.get_mut(client) {
        if cs.subscriptions.is_empty() {
            cs.subscription_timer_armed = false;
        } else {
            cs.subscription_timer_armed = stores
                .deadlines
                .arm(
                    now_ms.saturating_add(SUBSCRIPTION_INTERVAL_MS),
                    DeadlineTag::ControlSubscription,
                    client.raw(),
                )
                .is_ok();
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "evaluates one control subscription against its targets"
)]
fn evaluate_one_subscription(
    stores: &Stores,
    client: ClientId,
    session: SessionId,
    name: &[u8],
    kind: SubscriptionTargetKind,
    format: &[u8],
    old_cache: &[(SubscriptionCacheKey, Vec<u8>)],
    now_ms: u64,
    resolved_facts: &[(crate::io::PaneFactQuery, crate::io::ResolvedFactValue)],
    to_emit: &mut Vec<Vec<u8>>,
    missing_queries: &mut Vec<crate::io::PaneFactQuery>,
) -> Vec<(SubscriptionCacheKey, Vec<u8>)> {
    let mut new_cache = Vec::new();
    let mut refs = stores.store_refs();
    refs.resolved_facts = resolved_facts;
    for (cache_key, ctrl_target, fmt_target) in subscription_targets(&stores.state, session, kind) {
        let mut value = Vec::new();
        match stores.format.borrow_mut().expand_into(
            format,
            refs,
            fmt_target.with_client(Some(client)),
            now_ms,
            &mut value,
        ) {
            Ok(_) => {}
            Err(crate::expand::ExpandError::NeedFacts(queries)) => {
                crate::commands::merge_needed_queries(missing_queries, queries);
                continue;
            }
            Err(_) => continue,
        }
        if !missing_queries.is_empty() {
            continue;
        }
        let changed = old_cache
            .iter()
            .find(|(k, _)| *k == cache_key)
            .is_none_or(|(_, prev)| prev != &value);
        if changed
            && let (Ok(name_text), Ok(val_text)) = (
                ControlText::try_new(c_string_prefix(name)),
                ControlText::try_new(c_string_prefix(&value)),
            )
        {
            let note = Notification::SubscriptionChanged {
                name: name_text,
                target: ctrl_target,
                value: val_text,
            };
            if let Some(line) = encode_notification_line(&note) {
                to_emit.push(line);
            }
        }
        new_cache.push((cache_key, value));
    }
    new_cache
}

type SubTargetRow = (
    SubscriptionCacheKey,
    SubscriptionTarget,
    FormatTarget<'static>,
);

fn subscription_targets(
    state: &State,
    session: SessionId,
    kind: SubscriptionTargetKind,
) -> Vec<SubTargetRow> {
    match kind {
        SubscriptionTargetKind::Session => vec![(
            SubscriptionCacheKey::Session(session),
            SubscriptionTarget::Session {
                session: CtrlSessionId::new(session.raw()),
            },
            FormatTarget::from_defaults(state, Some(session), None, None),
        )],
        SubscriptionTargetKind::Window(wid) => {
            let mut links = Vec::new();
            state.collect_session_links(session, &mut links);
            links
                .into_iter()
                .filter(|link| link.window == wid)
                .map(|link| window_sub_row(state, session, link))
                .collect()
        }
        SubscriptionTargetKind::AllWindows => {
            let mut links = Vec::new();
            state.collect_session_links(session, &mut links);
            links
                .into_iter()
                .map(|link| window_sub_row(state, session, link))
                .collect()
        }
        SubscriptionTargetKind::Pane(pid) => {
            let Some(pane) = state.pane(pid) else {
                return Vec::new();
            };
            let mut links = Vec::new();
            state.collect_session_links(session, &mut links);
            links
                .into_iter()
                .filter(|link| link.window == pane.window)
                .map(|link| pane_sub_row(state, session, link, pid))
                .collect()
        }
        SubscriptionTargetKind::AllPanes => all_pane_sub_rows(state, session),
    }
}

fn window_sub_row(state: &State, session: SessionId, link: WindowLinkSnapshot) -> SubTargetRow {
    (
        SubscriptionCacheKey::Window(session, link.window, link.index),
        SubscriptionTarget::Window {
            session: CtrlSessionId::new(session.raw()),
            window: CtrlWindowId::new(link.window.raw()),
            window_index: link.index,
        },
        FormatTarget::from_defaults(state, Some(session), Some(link.index), None),
    )
}

fn pane_sub_row(
    state: &State,
    session: SessionId,
    link: WindowLinkSnapshot,
    pid: PaneId,
) -> SubTargetRow {
    (
        SubscriptionCacheKey::Pane(session, link.window, link.index, pid),
        SubscriptionTarget::Pane {
            session: CtrlSessionId::new(session.raw()),
            window: CtrlWindowId::new(link.window.raw()),
            window_index: link.index,
            pane: CtrlPaneId::new(pid.raw()),
        },
        FormatTarget::from_defaults(state, Some(session), Some(link.index), Some(pid)),
    )
}

fn all_pane_sub_rows(state: &State, session: SessionId) -> Vec<SubTargetRow> {
    let mut links = Vec::new();
    state.collect_session_links(session, &mut links);
    let mut out = Vec::new();
    for link in links {
        let mut panes = Vec::new();
        state.collect_window_panes(link.window, &mut panes);
        for pid in panes {
            out.push(pane_sub_row(state, session, link, pid));
        }
    }
    out
}

pub(crate) fn caller_has_nested_tmux(
    state: &State,
    client: ClientId,
    caller: &OwnedCaller,
) -> bool {
    let has_tmux = caller
        .environment
        .iter()
        .any(|(name, value)| name.as_slice() == b"TMUX" && !value.is_empty());
    if !has_tmux {
        return false;
    }
    let Some(tty) = state.client(client).map(|c| c.tty) else {
        return false;
    };
    if tty.is_empty() {
        return false;
    }
    let mut panes = Vec::new();
    state.collect_pane_windows(&mut panes);
    panes
        .into_iter()
        .any(|(pid, _)| state.pane_detail(pid).is_some_and(|p| p.tty == tty))
}

pub(crate) fn is_readonly_terminal_client(stores: &Stores, client: Option<ClientId>) -> bool {
    let Some(cid) = client else {
        return false;
    };
    stores.client_store.get(cid).is_some_and(|c| {
        !c.flags.contains(ClientFlags::CONTROL) && c.flags.contains(ClientFlags::READONLY)
    })
}

pub(crate) fn record_command_message(
    stores: &mut Stores,
    client: Option<ClientId>,
    event_key: KeyCode,
    now_ms: u64,
    command_text: &[u8],
    output: &mut Output,
) {
    let limit = message_limit(stores);
    let mut text = Vec::new();
    let mut non_owner_user = false;
    if let Some(cid) = client
        && let Some(snap) = stores.state.client(cid)
    {
        text.extend_from_slice(snap.name);
        if let Some(cs) = stores.client_store.get(cid)
            && cs.peer_kind == ClientPeerKind::Credentials
            && cs.uid.is_some()
            && cs.uid != stores.host_info.uid
        {
            text.push(b'[');
            if cs.user.is_empty() {
                text.extend_from_slice(b"unknown");
            } else {
                text.extend_from_slice(&cs.user);
            }
            text.push(b']');
            non_owner_user = true;
        }
        if snap.session.is_some() && event_key != KeyCode::NONE {
            text.extend_from_slice(b" key ");
            let _ = event_key.format_into(&mut text);
            text.extend_from_slice(b": ");
        } else {
            text.extend_from_slice(b" command: ");
        }
    } else {
        text.extend_from_slice(b"command: ");
    }
    text.extend_from_slice(command_text);
    if non_owner_user {
        output.push_difference(Difference::new(DIFF_MESSAGE_LOG_USER_AT_CONNECT));
    }
    if stores.client_store.add_message(now_ms, text, limit) {
        output.push_difference(Difference::new(DIFF_MESSAGE_LOG_MAX));
    }
}

pub(crate) fn record_server_error_message(
    stores: &mut Stores,
    now_ms: u64,
    message: &[u8],
    output: &mut Output,
) {
    record_client_error_message(stores, None, now_ms, message, output);
}

pub(crate) fn record_client_error_message(
    stores: &mut Stores,
    client: Option<ClientId>,
    now_ms: u64,
    message: &[u8],
    output: &mut Output,
) {
    let limit = message_limit(stores);
    let mut text = Vec::new();
    if let Some(cid) = client
        && let Some(snap) = stores.state.client(cid)
        && !snap.name.is_empty()
    {
        text.extend_from_slice(snap.name);
        text.extend_from_slice(b" message: ");
    } else {
        text.extend_from_slice(b"message: ");
    }
    text.extend_from_slice(message);
    if stores.client_store.add_message(now_ms, text, limit) {
        output.push_difference(Difference::new(DIFF_MESSAGE_LOG_MAX));
    }
}

const DEFAULT_DISPLAY_TIME_MS: u32 = 750;

pub(crate) fn display_time_ms(stores: &Stores, client: ClientId) -> u32 {
    let node = stores
        .state
        .client(client)
        .and_then(|c| c.session)
        .map_or(Node::GlobalSession, |sid| {
            Node::Session(OptSessionId(sid.raw()))
        });
    let Some((_, entry)) = stores.options.get(node, b"display-time") else {
        return DEFAULT_DISPLAY_TIME_MS;
    };
    match entry.value {
        OptionValue::Scalar(ScalarValue::Number(val)) => {
            u32::try_from(val).unwrap_or(DEFAULT_DISPLAY_TIME_MS)
        }
        _ => DEFAULT_DISPLAY_TIME_MS,
    }
}

pub(crate) fn active_pane_for_attached_terminal(
    stores: &Stores,
    client: QueueClient,
) -> Option<PaneId> {
    let QueueClient::Connected(cid) = client else {
        return None;
    };
    if stores
        .client_meta(cid)
        .is_some_and(|meta| meta.kind == ClientKind::Control)
    {
        return None;
    }
    let session_id = stores.state.client(cid)?.session?;
    let session = stores.state.session(session_id)?;
    let link = stores
        .state
        .window_link(session_id, session.current_window_index)?;
    stores.state.window(link.window).map(|w| w.active_pane)
}

pub(crate) fn emit_pane_view_lines(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    now_ms: u64,
    pane: PaneId,
    lines: Vec<Vec<u8>>,
) -> Result<(), Vec<u8>> {
    let mut mode_requests = StagedRequests::new();
    let entered = match crate::modes::enter_pane_view_mode(stores, now_ms, pane, &mut mode_requests)
    {
        Ok(entered) => entered,
        Err(message) => {
            output.push_difference(Difference::new(QUIRK_PANE_MODES_LIMIT));
            return Err(message);
        }
    };
    emit_staged_requests(output, next_request_id, &mut mode_requests);
    if !entered {
        return Ok(());
    }
    for line in lines {
        if !line.contains(&b'\n') {
            emit_request(
                output,
                next_request_id,
                RequestKind::PaneViewLine {
                    pane,
                    line: c_string_prefix(&line).to_vec(),
                },
            );
            continue;
        }
        for part in line.split(|&byte| byte == b'\n') {
            emit_request(
                output,
                next_request_id,
                RequestKind::PaneViewLine {
                    pane,
                    line: c_string_prefix(part).to_vec(),
                },
            );
        }
    }
    Ok(())
}

pub(crate) fn emit_attached_terminal_error(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    now_ms: u64,
    client: ClientId,
    message: &[u8],
) {
    let mut cap = message.to_vec();
    if let Some(first) = cap.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    record_client_error_message(stores, Some(client), now_ms, &cap, output);
    let delay_ms = display_time_ms(stores, client);
    stores.apply_client_status_message(client, now_ms, cap.clone(), delay_ms, false);
    emit_request(
        output,
        next_request_id,
        RequestKind::ClientMessage {
            client,
            message: cap,
            delay_ms,
            ignore_keys: false,
            ignore_styles: true,
        },
    );
}

pub(crate) fn sanitize_client_bytes(stores: &Stores, client: ClientId, bytes: Vec<u8>) -> Vec<u8> {
    if stores
        .client_meta(client)
        .is_some_and(|meta| !meta.features.contains(TerminalFeatures::UTF8))
    {
        utf8_sanitize(&bytes, &stores.codepoint_widths)
    } else {
        bytes
    }
}

fn decode_utf8_sequence(bytes: &[u8]) -> Option<(u32, usize)> {
    let &lead = bytes.first()?;
    let (len, mask, min_point) = match lead {
        0xc2..=0xdf => (2, 0x1f, 0x80),
        0xe0..=0xef => (3, 0x0f, 0x800),
        0xf0..=0xf4 => (4, 0x07, 0x1_0000),
        _ => return None,
    };
    let seq = bytes.get(..len)?;
    let mut point = u32::from(lead & mask);
    for &byte in &seq[1..] {
        if (byte & 0xc0) != 0x80 {
            return None;
        }
        point = (point << 6) | u32::from(byte & 0x3f);
    }
    if point < min_point || point > 0x10_ffff || (0xd800..=0xdfff).contains(&point) {
        return None;
    }
    Some((point, len))
}

pub(crate) fn utf8_sanitize(input: &[u8], widths: &crate::stores::CodepointWidthTable) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        if let Some((point, len)) = decode_utf8_sequence(&input[index..]) {
            let cell_width = usize::from(widths.effective_non_ascii_width(point));
            out.extend(std::iter::repeat_n(b'_', cell_width));
            index += len;
        } else {
            let byte = input[index];
            if (0x20..=0x7e).contains(&byte) {
                out.push(byte);
            } else {
                out.push(b'_');
            }
            index += 1;
        }
    }
    out
}

pub(crate) fn format_true(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes != b"0"
}
