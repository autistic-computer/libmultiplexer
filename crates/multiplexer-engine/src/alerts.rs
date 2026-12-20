use std::collections::VecDeque;

use multiplexer_options::{
    Node, OptionEntry, OptionStore, OptionValue, PaneId as OptPaneId, RowId, ScalarValue,
    SessionId as OptSessionId, WindowId as OptWindowId, match_option_name, search_builtin,
};
use multiplexer_state::{ClientId, Limits, PaneId, SessionId, State, StateEvent, WindowId};

use crate::{
    deadline::{DeadlineEntry, DeadlineQueue, DeadlineTag},
    engine::QueueItem,
    hooks,
    io::{
        ClientBytesKind, ClientKind, Output, Reply, ReplyKind, Request, RequestKind,
        allocate_request_id,
    },
    stores::Stores,
};

/// The most [`AlertPresentation`] records kept in [`AlertsState`].
///
/// Adding another past this limit drops the oldest record.
pub const ALERT_PRESENTATIONS_MAX: usize = 1_024;
const SILENCE_EXPIRE_STEPS_MAX: usize = 4_096;
const SESSION_ALERTS_BYTES_MAX: usize = 1_023;
const CLIENT_SCRATCH_INITIAL_CAPACITY: usize = 32;

/// Bitset of alert conditions active on a window link or session.
///
/// Matches tmux's `WINDOW_BELL`, `WINDOW_ACTIVITY` and `WINDOW_SILENCE` flags,
/// which format variables render as `!`, `#` and `~`.
///
/// ```
/// use multiplexer_engine::AlertFlags;
///
/// let flags = AlertFlags::ACTIVITY.union(AlertFlags::BELL);
/// assert!(flags.contains(AlertFlags::BELL));
/// assert_eq!(flags.remove(AlertFlags::BELL), AlertFlags::ACTIVITY);
/// assert_eq!(AlertFlags::from_bits_truncate(0xff), AlertFlags::ALL);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct AlertFlags(u8);

impl AlertFlags {
    pub const NONE: Self = Self(0);
    /// Bell alert (`!`).
    pub const BELL: Self = Self(1 << 0);
    /// Activity alert (`#`).
    pub const ACTIVITY: Self = Self(1 << 1);
    /// Silence alert (`~`).
    pub const SILENCE: Self = Self(1 << 2);
    pub const ALL: Self = Self(0x07);

    /// Wraps `bits`, masking off any bits outside [`Self::ALL`].
    pub const fn from_bits_truncate(bits: u8) -> Self {
        Self(bits & 0x07)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn remove(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AlertKind {
    Bell,
    Activity,
    Silence,
}

impl AlertKind {
    const fn flag(self) -> AlertFlags {
        match self {
            Self::Bell => AlertFlags::BELL,
            Self::Activity => AlertFlags::ACTIVITY,
            Self::Silence => AlertFlags::SILENCE,
        }
    }

    const fn hook_name(self) -> &'static [u8] {
        match self {
            Self::Bell => b"alert-bell",
            Self::Activity => b"alert-activity",
            Self::Silence => b"alert-silence",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Bell => "Bell",
            Self::Activity => "Activity",
            Self::Silence => "Silence",
        }
    }
}

/// Visual alert message currently held for one client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientAlertMessage {
    pub client: ClientId,
    pub message: Vec<u8>,
}

/// One bell or visual alert emitted to an attached terminal client.
///
/// Recorded when a window alert fires and the session's `visual-bell`,
/// `visual-activity` or `visual-silence` option requests a bell, a status
/// message, or both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlertPresentation {
    pub client: ClientId,
    /// Whether a bell byte (`0x07`) was sent to the client.
    pub bell: bool,
    /// Visual status-bar message shown, if enabled by the visual option.
    pub message: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PaneWindowSlot {
    pane: PaneId,
    window: WindowId,
    window_slot: u32,
    last_activity_pass: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WindowAlertSlot {
    window: WindowId,
    pending_flags: AlertFlags,
    last_activity_ms: u64,
    silence_armed: bool,
    link_hint: u32,
}

#[derive(Debug, Default)]
pub(crate) struct SyncSourceFlags {
    source: Option<SessionId>,
    flags: Vec<(u32, AlertFlags)>,
}

impl SyncSourceFlags {
    pub(crate) fn clear(&mut self) {
        self.source = None;
    }

    pub(crate) fn lookup(
        &mut self,
        alerts: &AlertsState,
        source: SessionId,
        index: u32,
    ) -> AlertFlags {
        if self.source != Some(source) {
            alerts.collect_first_link_flags(source, &mut self.flags);
            self.source = Some(source);
        }
        self.flags
            .binary_search_by_key(&index, |&(link_index, _)| link_index)
            .map_or(AlertFlags::NONE, |pos| self.flags[pos].1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LinkAlertSlot {
    window: WindowId,
    session: SessionId,
    index: u32,
    order_seq: u64,
    flags: AlertFlags,
}

struct AlertOptionRows {
    monitor_bell: RowId,
    monitor_activity: RowId,
    monitor_silence: RowId,
    bell_action: RowId,
    activity_action: RowId,
    silence_action: RowId,
    visual_bell: RowId,
    visual_activity: RowId,
    visual_silence: RowId,
    alert_bell: RowId,
    alert_activity: RowId,
    alert_silence: RowId,
    pane_activity: RowId,
}

impl AlertOptionRows {
    fn resolve() -> Self {
        Self {
            monitor_bell: must_builtin(b"monitor-bell"),
            monitor_activity: must_builtin(b"monitor-activity"),
            monitor_silence: must_builtin(b"monitor-silence"),
            bell_action: must_builtin(b"bell-action"),
            activity_action: must_builtin(b"activity-action"),
            silence_action: must_builtin(b"silence-action"),
            visual_bell: must_builtin(b"visual-bell"),
            visual_activity: must_builtin(b"visual-activity"),
            visual_silence: must_builtin(b"visual-silence"),
            alert_bell: must_builtin(b"alert-bell"),
            alert_activity: must_builtin(b"alert-activity"),
            alert_silence: must_builtin(b"alert-silence"),
            pane_activity: must_builtin(b"pane-activity"),
        }
    }

    const fn action_row(&self, kind: AlertKind) -> RowId {
        match kind {
            AlertKind::Bell => self.bell_action,
            AlertKind::Activity => self.activity_action,
            AlertKind::Silence => self.silence_action,
        }
    }

    const fn visual_row(&self, kind: AlertKind) -> RowId {
        match kind {
            AlertKind::Bell => self.visual_bell,
            AlertKind::Activity => self.visual_activity,
            AlertKind::Silence => self.visual_silence,
        }
    }

    const fn hook_row(&self, kind: AlertKind) -> RowId {
        match kind {
            AlertKind::Bell => self.alert_bell,
            AlertKind::Activity => self.alert_activity,
            AlertKind::Silence => self.alert_silence,
        }
    }
}

#[derive(Default)]
struct AlertOptionHints {
    monitor_bell: usize,
    monitor_activity: usize,
    monitor_silence: usize,
    bell_action: usize,
    activity_action: usize,
    silence_action: usize,
    visual_bell: usize,
    visual_activity: usize,
    visual_silence: usize,
    alert_bell: usize,
    alert_activity: usize,
    alert_silence: usize,
    pane_activity: usize,
}

impl AlertOptionHints {
    const fn action_hint_mut(&mut self, kind: AlertKind) -> &mut usize {
        match kind {
            AlertKind::Bell => &mut self.bell_action,
            AlertKind::Activity => &mut self.activity_action,
            AlertKind::Silence => &mut self.silence_action,
        }
    }

    const fn visual_hint_mut(&mut self, kind: AlertKind) -> &mut usize {
        match kind {
            AlertKind::Bell => &mut self.visual_bell,
            AlertKind::Activity => &mut self.visual_activity,
            AlertKind::Silence => &mut self.visual_silence,
        }
    }

    const fn hook_hint_mut(&mut self, kind: AlertKind) -> &mut usize {
        match kind {
            AlertKind::Bell => &mut self.alert_bell,
            AlertKind::Activity => &mut self.alert_activity,
            AlertKind::Silence => &mut self.alert_silence,
        }
    }
}

/// Tracks window bell, activity and silence alerts across sessions.
///
/// Accessed through [`Engine::alerts`]. Flags are recorded per window link in
/// a session and cleared when a client views that window.
///
/// [`Engine::alerts`]: crate::Engine::alerts
pub struct AlertsState {
    pane_windows: Vec<PaneWindowSlot>,
    windows: Vec<WindowAlertSlot>,
    links: Vec<LinkAlertSlot>,
    scheduled: Vec<WindowId>,
    client_messages: Vec<ClientAlertMessage>,
    presentations: Vec<AlertPresentation>,
    next_link_seq: u64,
    activity_pass: u64,
    activity_pass_ms: Option<u64>,
    rows: AlertOptionRows,
    hints: AlertOptionHints,
    scratch_alerted_sessions: Vec<SessionId>,
    scratch_alert_events: Vec<(SessionId, u32)>,
    scratch_clients: Vec<ClientId>,
}

impl AlertsState {
    pub(crate) fn new(limits: Limits) -> Self {
        Self {
            pane_windows: Vec::with_capacity(limits.panes as usize),
            windows: Vec::with_capacity(limits.windows as usize),
            links: Vec::with_capacity(limits.links as usize),
            scheduled: Vec::with_capacity(limits.windows as usize),
            client_messages: Vec::new(),
            presentations: Vec::new(),
            next_link_seq: 1,
            activity_pass: 1,
            activity_pass_ms: None,
            rows: AlertOptionRows::resolve(),
            hints: AlertOptionHints::default(),
            scratch_alerted_sessions: Vec::with_capacity(limits.sessions as usize),
            scratch_alert_events: Vec::with_capacity(limits.sessions as usize),
            scratch_clients: Vec::with_capacity(CLIENT_SCRATCH_INITIAL_CAPACITY),
        }
    }

    /// Returns the active alert flags for the window link at `index` in
    /// `session`.
    pub fn window_alert_flags(&self, session: SessionId, index: u32) -> AlertFlags {
        self.links
            .iter()
            .find(|link| link.session == session && link.index == index)
            .map_or(AlertFlags::NONE, |link| link.flags)
    }

    fn collect_first_link_flags(&self, session: SessionId, out: &mut Vec<(u32, AlertFlags)>) {
        out.clear();
        out.extend(
            self.links
                .iter()
                .filter(|link| link.session == session)
                .map(|link| (link.index, link.flags)),
        );
        out.sort_by_key(|&(index, _)| index);
        out.dedup_by_key(|&mut (index, _)| index);
    }

    /// Returns the union of alert flags across all windows in `session`.
    pub fn session_alert_flags(&self, session: SessionId) -> AlertFlags {
        let mut combined = AlertFlags::NONE;
        for link in &self.links {
            if link.session == session {
                combined = combined.union(link.flags);
            }
        }
        combined
    }

    /// Appends tmux's `session_alert` symbols (`#`, `!`, `~`) to `out`.
    ///
    /// Scans alerted window links in ascending index order and writes each
    /// symbol at most once, matching `#{session_alert}`.
    pub fn write_session_alert_into(&self, session: SessionId, out: &mut Vec<u8>) {
        if !self
            .links
            .iter()
            .any(|link| link.session == session && !link.flags.is_empty())
        {
            return;
        }
        let mut links: Vec<(u32, AlertFlags)> = self
            .links
            .iter()
            .filter(|link| link.session == session && !link.flags.is_empty())
            .map(|link| (link.index, link.flags))
            .collect();
        links.sort_unstable_by_key(|&(index, _)| index);
        let mut seen = AlertFlags::NONE;
        for (_, flags) in links {
            if !seen.contains(AlertFlags::ACTIVITY) && flags.contains(AlertFlags::ACTIVITY) {
                out.push(b'#');
                seen = seen.union(AlertFlags::ACTIVITY);
            }
            if !seen.contains(AlertFlags::BELL) && flags.contains(AlertFlags::BELL) {
                out.push(b'!');
                seen = seen.union(AlertFlags::BELL);
            }
            if !seen.contains(AlertFlags::SILENCE) && flags.contains(AlertFlags::SILENCE) {
                out.push(b'~');
                seen = seen.union(AlertFlags::SILENCE);
            }
        }
    }

    /// Appends tmux's `session_alerts` list (such as `1#,3!~`) to `out`.
    ///
    /// Lists alerted windows in ascending index order separated by commas,
    /// truncated to 1,023 bytes to match tmux's `#{session_alerts}` buffer.
    pub fn write_session_alerts_into(&self, session: SessionId, out: &mut Vec<u8>) {
        if !self
            .links
            .iter()
            .any(|link| link.session == session && !link.flags.is_empty())
        {
            return;
        }
        let mut links: Vec<(u32, AlertFlags)> = self
            .links
            .iter()
            .filter(|link| link.session == session && !link.flags.is_empty())
            .map(|link| (link.index, link.flags))
            .collect();
        links.sort_unstable_by_key(|&(index, _)| index);
        let mut buf = Vec::new();
        for (pos, (index, flags)) in links.into_iter().enumerate() {
            if buf.len() >= SESSION_ALERTS_BYTES_MAX {
                break;
            }
            if pos > 0 {
                buf.push(b',');
            }
            push_u32_decimal(&mut buf, index);
            push_flag_symbols(&mut buf, flags);
        }
        let keep = buf.len().min(SESSION_ALERTS_BYTES_MAX);
        out.extend_from_slice(&buf[..keep]);
    }

    /// Returns tmux's `session_alert` symbols (`#`, `!`, `~`) for `session`.
    pub fn format_session_alert(&self, session: SessionId) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_session_alert_into(session, &mut out);
        out
    }

    /// Returns tmux's `session_alerts` list (such as `1#,3!~`) for `session`.
    pub fn format_session_alerts(&self, session: SessionId) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_session_alerts_into(session, &mut out);
        out
    }

    /// Returns the last activity timestamp recorded for `window`, in
    /// milliseconds.
    ///
    /// Returns `Some(0)` if `window` exists and has seen no activity yet, or
    /// `None` if `window` is unknown.
    pub fn window_activity_ms(&self, window: WindowId) -> Option<u64> {
        let idx = self
            .windows
            .binary_search_by_key(&window, |slot| slot.window)
            .ok()?;
        Some(self.windows[idx].last_activity_ms)
    }

    /// Returns the active visual alert message for `client`, if any.
    pub fn client_message(&self, client: ClientId) -> Option<&[u8]> {
        self.client_messages
            .iter()
            .find(|entry| entry.client == client)
            .map(|entry| entry.message.as_slice())
    }

    /// Returns recorded alert presentations, oldest first, capped at
    /// [`ALERT_PRESENTATIONS_MAX`].
    pub fn presentations(&self) -> &[AlertPresentation] {
        &self.presentations
    }

    /// Drops all recorded [`AlertPresentation`] entries.
    pub fn clear_presentations(&mut self) {
        self.presentations.clear();
    }

    /// Returns the next (or previous) alerted window index in `session`.
    ///
    /// Wraps around the session's window list and returns `None` if no window
    /// other than the session's current window has an alert flag set.
    pub fn next_alert_window(
        &self,
        state: &State,
        session: SessionId,
        previous: bool,
    ) -> Option<u32> {
        let current = state.session(session)?.current_window_index;
        let mut indices: Vec<u32> = self
            .links
            .iter()
            .filter(|link| link.session == session && !link.flags.is_empty())
            .map(|link| link.index)
            .collect();
        indices.sort_unstable();
        if previous {
            indices.reverse();
        }
        let later = indices.iter().copied().find(|&index| {
            if previous {
                index < current
            } else {
                index > current
            }
        });
        later
            .or_else(|| indices.first().copied())
            .filter(|&index| index != current)
    }

    pub(crate) fn has_scheduled(&self) -> bool {
        !self.scheduled.is_empty()
    }

    pub(crate) fn advance_activity_pass(&mut self) {
        self.activity_pass = self.activity_pass.saturating_add(1);
        self.activity_pass_ms = None;
    }

    fn current_activity_pass(&mut self, now_ms: u64) -> u64 {
        if self.activity_pass_ms != Some(now_ms) {
            self.activity_pass_ms = Some(now_ms);
            self.activity_pass = self.activity_pass.saturating_add(1);
        }
        self.activity_pass
    }

    pub(crate) fn on_window_created(&mut self, window: WindowId) {
        let slot = WindowAlertSlot {
            window,
            pending_flags: AlertFlags::NONE,
            last_activity_ms: 0,
            silence_armed: false,
            link_hint: 0,
        };
        if self
            .windows
            .last()
            .is_none_or(|existing| existing.window < window)
        {
            self.windows.push(slot);
            return;
        }
        if let Err(pos) = self
            .windows
            .binary_search_by_key(&window, |existing| existing.window)
        {
            self.windows.insert(pos, slot);
        }
    }

    pub(crate) fn on_window_closed(&mut self, window: WindowId, deadlines: &mut DeadlineQueue) {
        if let Ok(pos) = self
            .windows
            .binary_search_by_key(&window, |existing| existing.window)
        {
            if self.windows[pos].silence_armed {
                deadlines.cancel_matching(DeadlineTag::SilenceAlert, window.raw());
            }
            self.windows.remove(pos);
        }
        if !self.scheduled.is_empty() {
            self.scheduled.retain(|&w| w != window);
        }
        let start = self.links.partition_point(|link| link.window < window);
        let mut end = start;
        while end < self.links.len() && self.links[end].window == window {
            end += 1;
        }
        if start < end {
            self.links.drain(start..end);
        }
    }

    pub(crate) fn on_pane_created(&mut self, pane: PaneId, window: WindowId) {
        let window_slot = self
            .windows
            .binary_search_by_key(&window, |slot| slot.window)
            .map_or(0, |idx| {
                u32::try_from(idx).expect("window index fits in u32")
            });
        let entry = PaneWindowSlot {
            pane,
            window,
            window_slot,
            last_activity_pass: 0,
        };
        if self
            .pane_windows
            .last()
            .is_none_or(|existing| existing.pane < pane)
        {
            self.pane_windows.push(entry);
            return;
        }
        match self
            .pane_windows
            .binary_search_by_key(&pane, |existing| existing.pane)
        {
            Ok(pos) => {
                self.pane_windows[pos].window = window;
                self.pane_windows[pos].window_slot = window_slot;
            }
            Err(pos) => self.pane_windows.insert(pos, entry),
        }
    }

    pub(crate) fn on_pane_moved(&mut self, pane: PaneId, new_window: WindowId) {
        let Some(pw_idx) = self.find_pane_slot(pane) else {
            self.on_pane_created(pane, new_window);
            return;
        };
        let window_slot = self
            .windows
            .binary_search_by_key(&new_window, |slot| slot.window)
            .map_or(0, |idx| {
                u32::try_from(idx).expect("window index fits in u32")
            });
        self.pane_windows[pw_idx].window = new_window;
        self.pane_windows[pw_idx].window_slot = window_slot;
    }

    pub(crate) fn on_pane_closed(&mut self, pane: PaneId) {
        if let Some(pw_idx) = self.find_pane_slot(pane) {
            self.pane_windows.remove(pw_idx);
        }
    }

    pub(crate) fn on_window_linked_with_flags(
        &mut self,
        session: SessionId,
        index: u32,
        window: WindowId,
        flags: AlertFlags,
    ) {
        let win_idx = self
            .windows
            .binary_search_by_key(&window, |slot| slot.window)
            .ok();
        let (start, end) = if let Some(idx) = win_idx {
            self.window_links_range_mut(idx)
        } else {
            self.window_links_range_by_id(window)
        };
        if let Some(existing) = self.links[start..end]
            .iter_mut()
            .find(|link| link.session == session && link.index == index)
        {
            existing.flags = existing.flags.union(flags);
            return;
        }
        self.insert_link_slot(session, index, window, flags);
    }

    pub(crate) fn set_window_linked_flags(
        &mut self,
        session: SessionId,
        index: u32,
        window: WindowId,
        flags: AlertFlags,
    ) {
        let win_idx = self
            .windows
            .binary_search_by_key(&window, |slot| slot.window)
            .ok();
        let (start, end) = if let Some(idx) = win_idx {
            self.window_links_range_mut(idx)
        } else {
            self.window_links_range_by_id(window)
        };
        if let Some(existing) = self.links[start..end]
            .iter_mut()
            .find(|link| link.session == session && link.index == index)
        {
            existing.flags = flags;
            return;
        }
        self.insert_link_slot(session, index, window, flags);
    }

    pub(crate) fn prune_stale_links(&mut self, state: &State) {
        self.links.retain(|link| {
            state
                .window_link(link.session, link.index)
                .is_some_and(|live| live.window == link.window)
        });
    }

    pub(crate) fn on_window_unlinked(&mut self, session: SessionId, index: u32, window: WindowId) {
        let _ = self.remove_link_slot(session, index, window);
    }

    pub(crate) fn on_link_reindexed(
        &mut self,
        session: SessionId,
        old_index: u32,
        new_index: u32,
        window: WindowId,
    ) {
        let (start, end) = self.window_links_range_by_id(window);
        for link in &mut self.links[start..end] {
            if link.session == session && link.index == old_index {
                link.index = new_index;
                return;
            }
        }
    }

    pub(crate) fn on_links_swapped(
        &mut self,
        src_session: SessionId,
        src_index: u32,
        src_window: WindowId,
        dst_session: SessionId,
        dst_index: u32,
        dst_window: WindowId,
    ) {
        let src_flags = self
            .remove_link_slot(src_session, src_index, src_window)
            .unwrap_or(AlertFlags::NONE);
        let dst_flags = self
            .remove_link_slot(dst_session, dst_index, dst_window)
            .unwrap_or(AlertFlags::NONE);
        self.insert_link_slot(src_session, src_index, dst_window, src_flags);
        self.insert_link_slot(dst_session, dst_index, src_window, dst_flags);
    }

    pub(crate) fn on_client_disconnected(&mut self, client: ClientId) {
        if !self.client_messages.is_empty() {
            self.client_messages.retain(|entry| entry.client != client);
        }
    }

    pub(crate) fn clear_window_flags(&mut self, window: WindowId) {
        let (start, end) = self.window_links_range_by_id(window);
        for link in &mut self.links[start..end] {
            link.flags = AlertFlags::NONE;
        }
    }

    pub(crate) fn clear_session_flags(&mut self, session: SessionId) {
        for link in &mut self.links {
            if link.session == session {
                link.flags = AlertFlags::NONE;
                if let Ok(win_idx) = self
                    .windows
                    .binary_search_by_key(&link.window, |slot| slot.window)
                {
                    self.windows[win_idx].pending_flags = AlertFlags::NONE;
                }
            }
        }
    }

    fn insert_link_slot(
        &mut self,
        session: SessionId,
        index: u32,
        window: WindowId,
        flags: AlertFlags,
    ) {
        let win_idx = self
            .windows
            .binary_search_by_key(&window, |slot| slot.window)
            .ok();
        let (start, end) = if let Some(idx) = win_idx {
            self.window_links_range_mut(idx)
        } else {
            self.window_links_range_by_id(window)
        };
        if self.links[start..end]
            .iter()
            .any(|link| link.session == session && link.index == index)
        {
            return;
        }
        let order_seq = self.next_link_seq;
        self.next_link_seq = self.next_link_seq.saturating_add(1);
        let slot = LinkAlertSlot {
            window,
            session,
            index,
            order_seq,
            flags,
        };
        if end == self.links.len() {
            self.links.push(slot);
        } else {
            self.links.insert(end, slot);
        }
        if let Some(idx) = win_idx {
            self.windows[idx].link_hint = u32::try_from(start).expect("link index fits in u32");
        }
    }

    fn remove_link_slot(
        &mut self,
        session: SessionId,
        index: u32,
        window: WindowId,
    ) -> Option<AlertFlags> {
        let (start, end) = self.window_links_range_by_id(window);
        for pos in start..end {
            if self.links[pos].session == session && self.links[pos].index == index {
                return Some(self.links.remove(pos).flags);
            }
        }
        None
    }

    fn window_links_range_by_id(&mut self, window: WindowId) -> (usize, usize) {
        if let Ok(win_idx) = self
            .windows
            .binary_search_by_key(&window, |slot| slot.window)
        {
            return self.window_links_range_mut(win_idx);
        }
        let start = self.links.partition_point(|link| link.window < window);
        let mut end = start;
        while end < self.links.len() && self.links[end].window == window {
            end += 1;
        }
        (start, end)
    }

    fn window_links_range_mut(&mut self, win_idx: usize) -> (usize, usize) {
        let window = self.windows[win_idx].window;
        let hint = self.windows[win_idx].link_hint as usize;
        let start = if self.links.get(hint).is_some_and(|l| l.window == window)
            && (hint == 0 || self.links[hint - 1].window != window)
        {
            hint
        } else {
            let pos = self.links.partition_point(|l| l.window < window);
            self.windows[win_idx].link_hint = u32::try_from(pos).expect("link index fits in u32");
            pos
        };
        let mut end = start;
        while end < self.links.len() && self.links[end].window == window {
            end += 1;
        }
        (start, end)
    }

    fn find_pane_slot(&self, pane: PaneId) -> Option<usize> {
        let direct = pane.raw() as usize;
        if let Some(slot) = self.pane_windows.get(direct)
            && slot.pane == pane
        {
            return Some(direct);
        }
        self.pane_windows
            .binary_search_by_key(&pane, |slot| slot.pane)
            .ok()
    }

    fn resolve_window_slot(&mut self, pw_idx: usize, window: WindowId) -> Option<usize> {
        let hint = self.pane_windows[pw_idx].window_slot as usize;
        if self
            .windows
            .get(hint)
            .is_some_and(|slot| slot.window == window)
        {
            return Some(hint);
        }
        let idx = self
            .windows
            .binary_search_by_key(&window, |slot| slot.window)
            .ok()?;
        self.pane_windows[pw_idx].window_slot =
            u32::try_from(idx).expect("window index fits in u32");
        Some(idx)
    }

    fn clear_link_flags(&mut self, session: SessionId, index: u32) {
        for link in &mut self.links {
            if link.session == session && link.index == index {
                link.flags = AlertFlags::NONE;
            }
        }
    }

    pub(crate) fn clear_client_message(&mut self, client: ClientId) {
        if !self.client_messages.is_empty() {
            self.client_messages.retain(|entry| entry.client != client);
        }
    }

    fn set_client_message(&mut self, client: ClientId, message: Vec<u8>) {
        if let Some(entry) = self
            .client_messages
            .iter_mut()
            .find(|entry| entry.client == client)
        {
            entry.message = message;
        } else {
            self.client_messages
                .push(ClientAlertMessage { client, message });
        }
    }

    fn push_presentation(&mut self, presentation: AlertPresentation) {
        if self.presentations.len() >= ALERT_PRESENTATIONS_MAX {
            self.presentations.remove(0);
        }
        self.presentations.push(presentation);
    }
}

pub(crate) fn is_monitor_silence_option_name(raw: &[u8]) -> bool {
    match_option_name(raw).is_ok_and(|parsed| parsed.name.as_slice() == b"monitor-silence")
}

pub(crate) fn on_pane_activity(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    pane: PaneId,
    last_output_ms: u64,
    output: &mut Output,
) {
    let Some(pw_idx) = stores.alerts.find_pane_slot(pane) else {
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Error {
                message: format!("can't find pane: {pane}").into_bytes(),
            },
        });
        return;
    };
    let window = stores.alerts.pane_windows[pw_idx].window;
    if let Some(meta) = stores.panes.get_mut(pw_idx)
        && meta.id == pane
    {
        meta.last_activity_ms = last_output_ms;
    } else if let Some(meta) = stores.pane_meta_mut(pane) {
        meta.last_activity_ms = last_output_ms;
    }
    if stores.alerts.has_scheduled() {
        settle_selections(stores, queue, next_request_id, now_ms, output);
    }
    let Some(win_idx) = stores.alerts.resolve_window_slot(pw_idx, window) else {
        return;
    };
    stores.alerts.windows[win_idx].last_activity_ms = last_output_ms;
    stores.state.touch_window_activity(window, last_output_ms);
    let pass = stores.alerts.current_activity_pass(now_ms);
    if stores.alerts.pane_windows[pw_idx].last_activity_pass != pass {
        stores.alerts.pane_windows[pw_idx].last_activity_pass = pass;
        let fast_hook = hooks::try_fast_pane_activity_trees(
            &mut stores.hooks,
            stores.options.tree(Node::Pane(OptPaneId(pane.raw()))),
            stores.options.tree(Node::Window(OptWindowId(window.raw()))),
            stores.options.tree(Node::GlobalWindow),
            stores.alerts.rows.pane_activity,
            &mut stores.alerts.hints.pane_activity,
            now_ms,
        );
        if !fast_hook {
            hooks::fire_pane_event(stores, queue, now_ms, b"pane-activity", window, pane);
        }
    }
    finish_pane_activity_alert(
        stores,
        queue,
        next_request_id,
        now_ms,
        window,
        win_idx,
        output,
    );
}

fn finish_pane_activity_alert(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    window: WindowId,
    win_idx: usize,
    output: &mut Output,
) {
    let win_tree = stores.options.tree(Node::Window(OptWindowId(window.raw())));
    let global_win = stores.options.tree(Node::GlobalWindow);
    let silence_secs = read_window_number_fast(
        win_tree,
        global_win,
        stores.alerts.rows.monitor_silence,
        &mut stores.alerts.hints.monitor_silence,
    );
    let monitor_activity = read_window_flag_fast(
        win_tree,
        global_win,
        stores.alerts.rows.monitor_activity,
        &mut stores.alerts.hints.monitor_activity,
    );
    let slot = &mut stores.alerts.windows[win_idx];
    slot.pending_flags = slot.pending_flags.remove(AlertFlags::SILENCE);
    if slot.silence_armed || silence_secs > 0 {
        reset_window_silence_timer(slot, &mut stores.deadlines, now_ms, silence_secs);
    }
    let pending = stores.alerts.windows[win_idx]
        .pending_flags
        .union(AlertFlags::ACTIVITY);
    stores.alerts.windows[win_idx].pending_flags = pending;
    if !monitor_activity {
        return;
    }
    if pending == AlertFlags::ACTIVITY {
        let (start, end) = stores.alerts.window_links_range_mut(win_idx);
        if stores.alerts.links[start..end]
            .iter()
            .all(|link| link.flags.contains(AlertFlags::ACTIVITY))
        {
            stores.alerts.windows[win_idx].pending_flags = AlertFlags::NONE;
            return;
        }
    }
    check_window_at(
        stores,
        queue,
        next_request_id,
        now_ms,
        window,
        win_idx,
        output,
    );
    if let Some(slot) = stores.alerts.windows.get_mut(win_idx)
        && slot.window == window
    {
        slot.pending_flags = AlertFlags::NONE;
    } else if let Ok(idx) = stores
        .alerts
        .windows
        .binary_search_by_key(&window, |s| s.window)
    {
        stores.alerts.windows[idx].pending_flags = AlertFlags::NONE;
    }
}

pub(crate) fn on_pane_bell(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    pane: PaneId,
    last_output_ms: u64,
    output: &mut Output,
) {
    let Some(pw_idx) = stores.alerts.find_pane_slot(pane) else {
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Error {
                message: format!("can't find pane: {pane}").into_bytes(),
            },
        });
        return;
    };
    let window = stores.alerts.pane_windows[pw_idx].window;
    if let Some(meta) = stores.pane_meta_mut(pane) {
        meta.last_bell_ms = last_output_ms;
    }
    if stores.alerts.has_scheduled() {
        settle_selections(stores, queue, next_request_id, now_ms, output);
    }
    hooks::fire_pane_event(stores, queue, now_ms, b"pane-bell", window, pane);
    alerts_queue(
        stores,
        queue,
        next_request_id,
        now_ms,
        window,
        AlertKind::Bell,
        output,
    );
}

pub(crate) fn on_deadlines_due(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    due: &[DeadlineEntry],
    output: &mut Output,
) {
    if stores.alerts.has_scheduled() {
        settle_selections(stores, queue, next_request_id, now_ms, output);
    }
    let mut pending_silence: Vec<(u64, WindowId)> = due
        .iter()
        .filter(|entry| entry.tag == DeadlineTag::SilenceAlert)
        .map(|entry| (entry.at_ms, WindowId::new(entry.target_id)))
        .collect();
    let mut extra_due = Vec::new();
    for _ in 0..SILENCE_EXPIRE_STEPS_MAX {
        if pending_silence.is_empty() {
            return;
        }
        for (at_ms, window) in pending_silence.drain(..) {
            if stores.state.window(window).is_some() {
                alerts_queue(
                    stores,
                    queue,
                    next_request_id,
                    at_ms,
                    window,
                    AlertKind::Silence,
                    output,
                );
            }
        }
        stores.deadlines.drain_due(now_ms, &mut extra_due);
        for entry in extra_due.drain(..) {
            if entry.tag == DeadlineTag::SilenceAlert {
                pending_silence.push((entry.at_ms, WindowId::new(entry.target_id)));
            } else if stores
                .deadlines
                .arm(entry.at_ms, entry.tag, entry.target_id)
                .is_err()
            {
                break;
            }
        }
    }
}

pub(crate) fn on_client_attached(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    session: SessionId,
    output: &mut Output,
) {
    if stores.alerts.has_scheduled() {
        settle_selections(stores, queue, next_request_id, now_ms, output);
    }
    let Some(snap) = stores.state.session(session) else {
        return;
    };
    stores
        .alerts
        .clear_link_flags(session, snap.current_window_index);
    let mut links = Vec::new();
    stores.state.collect_session_links(session, &mut links);
    for link in links {
        check_window(stores, queue, next_request_id, now_ms, link.window, output);
    }
}

pub(crate) fn after_command_events(stores: &mut Stores, now_ms: u64) {
    let total = stores.state.events().len();
    for idx in 0..total {
        match stores.state.events()[idx] {
            StateEvent::WindowCreated { window, .. } => {
                schedule_window_activity(stores, now_ms, window, false);
            }
            StateEvent::SessionWindowChanged { new_window, .. } => {
                schedule_window_activity(stores, now_ms, new_window, true);
            }
            _ => {}
        }
    }
}

pub(crate) fn settle_selections(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    output: &mut Output,
) {
    if stores.alerts.scheduled.is_empty() {
        return;
    }
    let mut scheduled = std::mem::take(&mut stores.alerts.scheduled);
    for &window in &scheduled {
        if stores.state.window(window).is_some() {
            check_window(stores, queue, next_request_id, now_ms, window, output);
            if let Ok(win_idx) = stores
                .alerts
                .windows
                .binary_search_by_key(&window, |slot| slot.window)
            {
                stores.alerts.windows[win_idx].pending_flags = AlertFlags::NONE;
            }
        }
    }
    scheduled.clear();
    if stores.alerts.scheduled.is_empty() {
        stores.alerts.scheduled = scheduled;
    }
}

pub(crate) fn reset_all_timers(stores: &mut Stores, now_ms: u64) {
    let row = stores.alerts.rows.monitor_silence;
    for index in 0..stores.alerts.windows.len() {
        let window = stores.alerts.windows[index].window;
        let silence_secs = read_window_number_fast(
            stores.options.tree(Node::Window(OptWindowId(window.raw()))),
            stores.options.tree(Node::GlobalWindow),
            row,
            &mut stores.alerts.hints.monitor_silence,
        );
        let slot = &mut stores.alerts.windows[index];
        slot.pending_flags = slot.pending_flags.remove(AlertFlags::SILENCE);
        if slot.silence_armed || silence_secs > 0 {
            reset_window_silence_timer(slot, &mut stores.deadlines, now_ms, silence_secs);
        }
    }
}

fn alerts_queue(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    window: WindowId,
    kind: AlertKind,
    output: &mut Output,
) {
    let Ok(win_idx) = stores
        .alerts
        .windows
        .binary_search_by_key(&window, |slot| slot.window)
    else {
        return;
    };
    let silence_secs = read_window_number_fast(
        stores.options.tree(Node::Window(OptWindowId(window.raw()))),
        stores.options.tree(Node::GlobalWindow),
        stores.alerts.rows.monitor_silence,
        &mut stores.alerts.hints.monitor_silence,
    );
    let slot = &mut stores.alerts.windows[win_idx];
    slot.pending_flags = slot.pending_flags.remove(AlertFlags::SILENCE);
    if slot.silence_armed || silence_secs > 0 {
        reset_window_silence_timer(slot, &mut stores.deadlines, now_ms, silence_secs);
    }
    let slot = &mut stores.alerts.windows[win_idx];
    slot.pending_flags = slot.pending_flags.union(kind.flag());
    if !is_monitored(stores, window, kind) {
        return;
    }
    check_window_at(
        stores,
        queue,
        next_request_id,
        now_ms,
        window,
        win_idx,
        output,
    );
    if let Ok(idx) = stores
        .alerts
        .windows
        .binary_search_by_key(&window, |s| s.window)
    {
        stores.alerts.windows[idx].pending_flags = AlertFlags::NONE;
    }
    if !stores.alerts.scheduled.is_empty() {
        stores.alerts.scheduled.retain(|&w| w != window);
    }
}

fn check_window(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    window: WindowId,
    output: &mut Output,
) {
    let Ok(win_idx) = stores
        .alerts
        .windows
        .binary_search_by_key(&window, |slot| slot.window)
    else {
        return;
    };
    check_window_at(
        stores,
        queue,
        next_request_id,
        now_ms,
        window,
        win_idx,
        output,
    );
}

fn check_window_at(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    window: WindowId,
    win_idx: usize,
    output: &mut Output,
) {
    let pending = stores.alerts.windows[win_idx].pending_flags;
    for kind in [AlertKind::Bell, AlertKind::Activity, AlertKind::Silence] {
        if !pending.contains(kind.flag()) || !is_monitored(stores, window, kind) {
            continue;
        }
        check_window_kind(
            stores,
            queue,
            next_request_id,
            now_ms,
            window,
            win_idx,
            kind,
            output,
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "checks one alert kind across a window's links with reused scratch storage"
)]
fn check_window_kind(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    next_request_id: &mut u64,
    now_ms: u64,
    window: WindowId,
    win_idx: usize,
    kind: AlertKind,
    output: &mut Output,
) {
    if stores
        .alerts
        .windows
        .get(win_idx)
        .is_none_or(|slot| slot.window != window)
    {
        return;
    }
    let (start, end) = stores.alerts.window_links_range_mut(win_idx);
    let mut alerted_sessions = std::mem::take(&mut stores.alerts.scratch_alerted_sessions);
    let mut events_to_fire = std::mem::take(&mut stores.alerts.scratch_alert_events);
    alerted_sessions.clear();
    events_to_fire.clear();

    for link_pos in start..end {
        let link = stores.alerts.links[link_pos];
        if kind != AlertKind::Bell && link.flags.contains(kind.flag()) {
            continue;
        }
        let Some(session_snap) = stores.state.session(link.session) else {
            continue;
        };
        let is_current = session_snap.current_window_index == link.index;
        let attached = stores
            .state
            .session_attached_count(link.session)
            .unwrap_or(0);
        if !is_current || attached == 0 {
            stores.alerts.links[link_pos].flags = link.flags.union(kind.flag());
            stores.mark_status_session(link.session);
        }
        if !action_applies(stores, link.session, is_current, kind) {
            continue;
        }
        events_to_fire.push((link.session, link.index));
        if alerted_sessions.contains(&link.session) {
            continue;
        }
        alerted_sessions.push(link.session);
        emit_alert_presentations(
            stores,
            next_request_id,
            now_ms,
            link.session,
            link.index,
            is_current,
            kind,
            output,
        );
    }
    for &(session, index) in &events_to_fire {
        fire_alert_hook(stores, queue, now_ms, kind, session, index, window);
    }
    alerted_sessions.clear();
    events_to_fire.clear();
    stores.alerts.scratch_alerted_sessions = alerted_sessions;
    stores.alerts.scratch_alert_events = events_to_fire;
}

fn fire_alert_hook(
    stores: &mut Stores,
    queue: &mut VecDeque<QueueItem>,
    now_ms: u64,
    kind: AlertKind,
    session: SessionId,
    index: u32,
    window: WindowId,
) {
    let row = stores.alerts.rows.hook_row(kind);
    let fast = hooks::try_fast_session_hook_trees(
        &mut stores.hooks,
        stores
            .options
            .tree(Node::Session(OptSessionId(session.raw()))),
        stores.options.tree(Node::GlobalSession),
        row,
        stores.alerts.hints.hook_hint_mut(kind),
        now_ms,
    );
    if !fast {
        hooks::fire_winlink_event(
            stores,
            queue,
            now_ms,
            kind.hook_name(),
            session,
            index,
            window,
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "emits bell and visual alert message presentations to clients on one session"
)]
fn emit_alert_presentations(
    stores: &mut Stores,
    next_request_id: &mut u64,
    now_ms: u64,
    session: SessionId,
    link_index: u32,
    is_current: bool,
    kind: AlertKind,
    output: &mut Output,
) {
    if stores.state.client_count() == 0 {
        return;
    }
    let visual = read_session_choice_fast(
        stores
            .options
            .tree(Node::Session(OptSessionId(session.raw()))),
        stores.options.tree(Node::GlobalSession),
        stores.alerts.rows.visual_row(kind),
        stores.alerts.hints.visual_hint_mut(kind),
    );
    let mut clients = std::mem::take(&mut stores.alerts.scratch_clients);
    clients.clear();
    stores.state.collect_clients(&mut clients);
    for &client_id in &clients {
        let Some(client_snap) = stores.state.client(client_id) else {
            continue;
        };
        if client_snap.session != Some(session) {
            continue;
        }
        if stores
            .client_meta(client_id)
            .is_some_and(|meta| meta.kind == ClientKind::Control)
        {
            continue;
        }
        let send_bell = visual == 0 || visual == 2;
        if send_bell {
            let req_id = allocate_request_id(next_request_id);
            output.push_request(Request {
                id: req_id,
                kind: RequestKind::ClientBytes {
                    client: client_id,
                    kind: ClientBytesKind::Reply,
                    data: vec![0x07],
                },
            });
        }
        let message = if visual == 0 {
            None
        } else {
            let text = if is_current {
                format!("{} in current window", kind.title()).into_bytes()
            } else {
                format!("{} in window {link_index}", kind.title()).into_bytes()
            };
            crate::view::snapshot_client_status(stores, client_id, now_ms);
            if let Some(cs) = stores.client_store.get_mut(client_id) {
                cs.flags.insert(crate::clients::ClientFlags::FROZEN);
            }
            stores.alerts.set_client_message(client_id, text.clone());
            stores.mark_status_client(client_id);
            Some(text)
        };
        stores.alerts.push_presentation(AlertPresentation {
            client: client_id,
            bell: send_bell,
            message,
        });
    }
    clients.clear();
    stores.alerts.scratch_clients = clients;
}

fn schedule_window_activity(
    stores: &mut Stores,
    now_ms: u64,
    window: WindowId,
    clear_existing: bool,
) {
    if clear_existing {
        stores.alerts.clear_window_flags(window);
    }
    let Ok(win_idx) = stores
        .alerts
        .windows
        .binary_search_by_key(&window, |slot| slot.window)
    else {
        return;
    };
    let win_tree = stores.options.tree(Node::Window(OptWindowId(window.raw())));
    let global_win = stores.options.tree(Node::GlobalWindow);
    let silence_secs = read_window_number_fast(
        win_tree,
        global_win,
        stores.alerts.rows.monitor_silence,
        &mut stores.alerts.hints.monitor_silence,
    );
    let monitor_activity = read_window_flag_fast(
        win_tree,
        global_win,
        stores.alerts.rows.monitor_activity,
        &mut stores.alerts.hints.monitor_activity,
    );
    let slot = &mut stores.alerts.windows[win_idx];
    slot.last_activity_ms = now_ms;
    if clear_existing {
        slot.pending_flags = AlertFlags::ACTIVITY;
    } else {
        slot.pending_flags = slot
            .pending_flags
            .remove(AlertFlags::SILENCE)
            .union(AlertFlags::ACTIVITY);
    }
    if slot.silence_armed || silence_secs > 0 {
        reset_window_silence_timer(slot, &mut stores.deadlines, now_ms, silence_secs);
    }
    if monitor_activity && !stores.alerts.scheduled.contains(&window) {
        stores.alerts.scheduled.push(window);
    }
}

fn reset_window_silence_timer(
    slot: &mut WindowAlertSlot,
    deadlines: &mut DeadlineQueue,
    now_ms: u64,
    silence_secs: u64,
) {
    if slot.silence_armed {
        deadlines.cancel_matching(DeadlineTag::SilenceAlert, slot.window.raw());
        slot.silence_armed = false;
    }
    if silence_secs > 0 {
        let at_ms = now_ms.saturating_add(silence_secs.saturating_mul(1_000));
        if deadlines
            .arm(at_ms, DeadlineTag::SilenceAlert, slot.window.raw())
            .is_ok()
        {
            slot.silence_armed = true;
        }
    }
}

pub(crate) fn pane_write_affects_alerts_or_hooks(
    state: &State,
    options: &OptionStore,
    pane: PaneId,
    data: &[u8],
) -> bool {
    const HOOK_NAMES: [&[u8]; 5] = [
        b"pane-activity",
        b"pane-bell",
        b"alert-activity",
        b"alert-bell",
        b"alert-silence",
    ];
    if data.is_empty() {
        return false;
    }
    let node_has_hook = |node: Node| -> bool {
        let Some(tree) = options.tree(node) else {
            return false;
        };
        HOOK_NAMES.iter().any(|&name| {
            tree.get(name).is_some_and(|entry| match &entry.value {
                OptionValue::Array(items) => !items.is_empty(),
                OptionValue::Scalar(_) => true,
            })
        })
    };
    if node_has_hook(Node::GlobalSession) || node_has_hook(Node::GlobalWindow) {
        return true;
    }
    let Some(pane_snap) = state.pane(pane) else {
        return false;
    };
    let window = pane_snap.window;
    if node_has_hook(Node::Window(OptWindowId(window.raw())))
        || node_has_hook(Node::Pane(OptPaneId(pane.raw())))
    {
        return true;
    }
    let mut links = Vec::new();
    state.collect_window_links(window, &mut links);
    if links
        .iter()
        .any(|link| node_has_hook(Node::Session(OptSessionId(link.session.raw()))))
    {
        return true;
    }
    is_monitored_option(options, window, AlertKind::Activity)
        || (data.contains(&7) && is_monitored_option(options, window, AlertKind::Bell))
        || is_monitored_option(options, window, AlertKind::Silence)
}

fn is_monitored_option(options: &OptionStore, window: WindowId, kind: AlertKind) -> bool {
    let node = Node::Window(OptWindowId(window.raw()));
    let name: &[u8] = match kind {
        AlertKind::Bell => b"monitor-bell",
        AlertKind::Activity => b"monitor-activity",
        AlertKind::Silence => b"monitor-silence",
    };
    options
        .get(node, name)
        .is_some_and(|(_, entry)| match entry.value {
            OptionValue::Scalar(ScalarValue::Flag(flag)) => flag,
            OptionValue::Scalar(ScalarValue::Number(value)) => value > 0,
            _ => false,
        })
}

fn is_monitored(stores: &mut Stores, window: WindowId, kind: AlertKind) -> bool {
    let win_tree = stores.options.tree(Node::Window(OptWindowId(window.raw())));
    let global_win = stores.options.tree(Node::GlobalWindow);
    match kind {
        AlertKind::Bell => read_window_flag_fast(
            win_tree,
            global_win,
            stores.alerts.rows.monitor_bell,
            &mut stores.alerts.hints.monitor_bell,
        ),
        AlertKind::Activity => read_window_flag_fast(
            win_tree,
            global_win,
            stores.alerts.rows.monitor_activity,
            &mut stores.alerts.hints.monitor_activity,
        ),
        AlertKind::Silence => {
            read_window_number_fast(
                win_tree,
                global_win,
                stores.alerts.rows.monitor_silence,
                &mut stores.alerts.hints.monitor_silence,
            ) > 0
        }
    }
}

fn action_applies(
    stores: &mut Stores,
    session: SessionId,
    is_current: bool,
    kind: AlertKind,
) -> bool {
    let choice = read_session_choice_fast(
        stores
            .options
            .tree(Node::Session(OptSessionId(session.raw()))),
        stores.options.tree(Node::GlobalSession),
        stores.alerts.rows.action_row(kind),
        stores.alerts.hints.action_hint_mut(kind),
    );
    match choice {
        1 => true,
        2 => is_current,
        3 => !is_current,
        _ => false,
    }
}

fn must_builtin(name: &[u8]) -> RowId {
    search_builtin(name).expect("alert option exists in option table")
}

fn lookup_builtin_in_tree(
    tree: Option<&multiplexer_options::OptionTree>,
    row: RowId,
) -> Option<&OptionEntry> {
    let entries = tree?.entries();
    if entries.is_empty() {
        return None;
    }
    entries.iter().find(|entry| entry.name.row() == Some(row))
}

fn lookup_global_builtin_hinted<'a>(
    global_tree: Option<&'a multiplexer_options::OptionTree>,
    row: RowId,
    hint: &mut usize,
) -> Option<&'a OptionEntry> {
    let entries = global_tree?.entries();
    if let Some(entry) = entries.get(*hint)
        && entry.name.row() == Some(row)
    {
        return Some(entry);
    }
    let name = row.spec().name;
    let idx = entries
        .binary_search_by(|entry| entry.name.as_bytes().cmp(name))
        .ok()?;
    *hint = idx;
    Some(&entries[idx])
}

fn read_window_flag_fast(
    win_tree: Option<&multiplexer_options::OptionTree>,
    global_win: Option<&multiplexer_options::OptionTree>,
    row: RowId,
    hint: &mut usize,
) -> bool {
    let entry = lookup_builtin_in_tree(win_tree, row)
        .or_else(|| lookup_global_builtin_hinted(global_win, row, hint));
    let Some(entry) = entry else {
        return false;
    };
    match entry.value {
        OptionValue::Scalar(ScalarValue::Flag(flag)) => flag,
        OptionValue::Scalar(ScalarValue::Number(num)) => num != 0,
        _ => false,
    }
}

fn read_window_number_fast(
    win_tree: Option<&multiplexer_options::OptionTree>,
    global_win: Option<&multiplexer_options::OptionTree>,
    row: RowId,
    hint: &mut usize,
) -> u64 {
    let entry = lookup_builtin_in_tree(win_tree, row)
        .or_else(|| lookup_global_builtin_hinted(global_win, row, hint));
    let Some(entry) = entry else {
        return 0;
    };
    match entry.value {
        OptionValue::Scalar(ScalarValue::Number(num)) => u64::try_from(num).unwrap_or(0),
        _ => 0,
    }
}

fn read_session_choice_fast(
    session_tree: Option<&multiplexer_options::OptionTree>,
    global_session: Option<&multiplexer_options::OptionTree>,
    row: RowId,
    hint: &mut usize,
) -> u32 {
    let entry = lookup_builtin_in_tree(session_tree, row)
        .or_else(|| lookup_global_builtin_hinted(global_session, row, hint));
    entry.map_or(0, choice_value)
}

const fn choice_value(entry: &OptionEntry) -> u32 {
    match entry.value {
        OptionValue::Scalar(ScalarValue::Choice(choice)) => choice,
        OptionValue::Scalar(ScalarValue::Flag(true)) => 1,
        _ => 0,
    }
}

fn push_u32_decimal(out: &mut Vec<u8>, mut value: u32) {
    let mut digits = [0_u8; 10];
    let mut len = 0_usize;
    if value == 0 {
        out.push(b'0');
        return;
    }
    while value > 0 {
        digits[len] = b'0' + u8::try_from(value % 10).expect("digit fits in u8");
        value /= 10;
        len += 1;
    }
    while len > 0 {
        len -= 1;
        out.push(digits[len]);
    }
}

fn push_flag_symbols(out: &mut Vec<u8>, flags: AlertFlags) {
    if flags.contains(AlertFlags::ACTIVITY) {
        out.push(b'#');
    }
    if flags.contains(AlertFlags::BELL) {
        out.push(b'!');
    }
    if flags.contains(AlertFlags::SILENCE) {
        out.push(b'~');
    }
}
