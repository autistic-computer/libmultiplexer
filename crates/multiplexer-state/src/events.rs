//! Change events recorded by [`State`] whenever sessions, windows, panes or
//! clients change.
//!
//! Every mutating [`State`] method appends [`StateEvent`] values to an
//! internal buffer so callers pay for what changed instead of diffing the whole
//! state. Read them through [`State::events`], [`State::unapplied_events`] or
//! [`State::unnotified_events`], resolve any [`EventBytes`] span with
//! [`State::event_bytes`], and drop them with [`State::clear_events`] once
//! handled. All public types here are also re-exported at the crate root.
//!
//! [`State`]: crate::State
//! [`State::clear_events`]: crate::State::clear_events
//! [`State::event_bytes`]: crate::State::event_bytes
//! [`State::events`]: crate::State::events
//! [`State::unapplied_events`]: crate::State::unapplied_events
//! [`State::unnotified_events`]: crate::State::unnotified_events

use crate::{
    find::FindState,
    ids::{ClientId, PaneId, SessionId, WindowId},
    limits::{
        CLIENTS_MAX, LINKS_MAX, Limits, NAME_BYTES_MAX, PANES_MAX, QUEUE_DEPTH_MAX, SESSIONS_MAX,
        WINDOW_PANES_MAX, WINDOWS_MAX,
    },
    state::{LinkRef, MarkedPane},
};

const STATE_EVENT_INITIAL_CAPACITY: usize = 64;
const STATE_EVENT_BYTES_INITIAL_CAPACITY: usize = 256;
const STATE_EVENT_SLACK: usize = 64;

const PRIOR_HAD_SESSION: u8 = 1 << 0;
const PRIOR_HAS_SESSION: u8 = 1 << 1;
const PRIOR_HAS_LINK: u8 = 1 << 2;
const PRIOR_HAS_WINDOW: u8 = 1 << 3;
const PRIOR_HAS_PANE: u8 = 1 << 4;

const _: () = assert!(size_of::<EventBytes>() == 8);
const _: () = assert!(size_of::<PriorClientTarget>() <= 24);
const _: () = assert!(size_of::<MarkedPaneChange>() <= 24);
const _: () = assert!(size_of::<StateEvent>() <= 48);

/// Byte span inside [`State`]'s event buffer.
///
/// Resolve it with [`State::event_bytes`]. Spans stay valid only until
/// [`State::clear_events`] or [`State::take_event_snapshot`] empties the
/// buffer. When a [`SavedStateEvents`] snapshot is restored with
/// [`State::prepend_event_snapshot`] or merged with
/// [`SavedStateEvents::append`], spans in the appended events are shifted to
/// match the combined byte buffer.
///
/// [`State`]: crate::State
/// [`State::clear_events`]: crate::State::clear_events
/// [`State::event_bytes`]: crate::State::event_bytes
/// [`State::prepend_event_snapshot`]: crate::State::prepend_event_snapshot
/// [`State::take_event_snapshot`]: crate::State::take_event_snapshot
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventBytes {
    start: u32,
    len: u32,
}

impl EventBytes {
    /// An empty span that resolves to `&[]`.
    pub const EMPTY: Self = Self { start: 0, len: 0 };

    pub const fn is_empty(self) -> bool {
        self.len == 0
    }
}

/// Compact snapshot of the target a client held before disconnecting.
///
/// Carried by [`StateEvent::ClientDisconnected`] and returned by
/// [`State::detach_client_for_exit`] so callers still know which session,
/// window link and pane a client was on after it leaves [`State`].
///
/// [`State`]: crate::State
/// [`State::detach_client_for_exit`]: crate::State::detach_client_for_exit
///
/// ```
/// use multiplexer_state::{
///     LinkRef, PaneId, PriorClientTarget, SessionId, WindowId,
///     find::FindState,
/// };
///
/// let target = FindState {
///     session: Some(SessionId::new(1)),
///     link: Some(LinkRef {
///         session: SessionId::new(1),
///         index: 2,
///     }),
///     window: Some(WindowId::new(3)),
///     pane: Some(PaneId::new(4)),
///     index: 2,
/// };
/// let prior = PriorClientTarget::new(true, target);
/// assert!(prior.had_session());
/// assert_eq!(prior.to_find_state(), target);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PriorClientTarget {
    flags: u8,
    session: u32,
    link_index: u32,
    window: u32,
    pane: u32,
}

impl PriorClientTarget {
    /// Packs `had_session` and `target` into a compact snapshot.
    ///
    /// Only one session id is stored, so if `target.link` is `Some`, its
    /// session is reconstructed from `target.session` on decode.
    pub const fn new(had_session: bool, target: FindState) -> Self {
        let mut flags = 0_u8;
        if had_session {
            flags |= PRIOR_HAD_SESSION;
        }
        let session = match target.session {
            Some(id) => {
                flags |= PRIOR_HAS_SESSION;
                id.raw()
            }
            None => 0,
        };
        let link_index = match target.link {
            Some(link) => {
                flags |= PRIOR_HAS_LINK;
                link.index
            }
            None => 0,
        };
        let window = match target.window {
            Some(id) => {
                flags |= PRIOR_HAS_WINDOW;
                id.raw()
            }
            None => 0,
        };
        let pane = match target.pane {
            Some(id) => {
                flags |= PRIOR_HAS_PANE;
                id.raw()
            }
            None => 0,
        };
        Self {
            flags,
            session,
            link_index,
            window,
            pane,
        }
    }

    /// Returns `true` if the client was attached to a session when captured.
    pub const fn had_session(self) -> bool {
        (self.flags & PRIOR_HAD_SESSION) != 0
    }

    /// Unpacks the stored target into a [`FindState`].
    ///
    /// Sets `index` to the link index (or `-1` when unlinked or above
    /// `i32::MAX`) and pairs any stored link with the stored session id.
    pub fn to_find_state(self) -> FindState {
        let session =
            ((self.flags & PRIOR_HAS_SESSION) != 0).then_some(SessionId::new(self.session));
        let link = ((self.flags & PRIOR_HAS_LINK) != 0).then_some(LinkRef {
            session: SessionId::new(self.session),
            index: self.link_index,
        });
        let window = ((self.flags & PRIOR_HAS_WINDOW) != 0).then_some(WindowId::new(self.window));
        let pane = ((self.flags & PRIOR_HAS_PANE) != 0).then_some(PaneId::new(self.pane));
        let index = if link.is_some() {
            i32::try_from(self.link_index).unwrap_or(-1)
        } else {
            -1
        };
        FindState {
            session,
            link,
            window,
            pane,
            index,
        }
    }
}

/// Before-and-after record for [`StateEvent::MarkedPaneChanged`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkedPaneChange {
    pub old_pane: Option<PaneId>,
    pub new_pane: Option<PaneId>,
    /// Window of the new mark when set, or of the old mark when cleared.
    pub active_window: WindowId,
    /// Pane of the new mark when set, or of the old mark when cleared.
    pub active_pane: PaneId,
}

impl MarkedPaneChange {
    /// Builds a change record from the previous and new [`MarkedPane`] values.
    ///
    /// Returns `None` when both `old` and `new` are `None`. Uses `new` for
    /// `active_window` and `active_pane` when present, falling back to `old`
    /// when the mark is cleared.
    ///
    /// ```
    /// use multiplexer_state::{
    ///     MarkedPane, MarkedPaneChange, PaneId, SessionId, WindowId,
    /// };
    ///
    /// let mark = MarkedPane {
    ///     session: SessionId::new(0),
    ///     link_index: 0,
    ///     window: WindowId::new(1),
    ///     pane: PaneId::new(2),
    /// };
    /// let cleared = MarkedPaneChange::from_marks(Some(mark), None);
    /// assert_eq!(
    ///     cleared,
    ///     Some(MarkedPaneChange {
    ///         old_pane: Some(PaneId::new(2)),
    ///         new_pane: None,
    ///         active_window: WindowId::new(1),
    ///         active_pane: PaneId::new(2),
    ///     }),
    /// );
    /// assert_eq!(MarkedPaneChange::from_marks(None, None), None);
    /// ```
    pub const fn from_marks(old: Option<MarkedPane>, new: Option<MarkedPane>) -> Option<Self> {
        let active = match new {
            Some(mark) => mark,
            None => match old {
                Some(mark) => mark,
                None => return None,
            },
        };
        let old_pane = match old {
            Some(mark) => Some(mark.pane),
            None => None,
        };
        let new_pane = match new {
            Some(mark) => Some(mark.pane),
            None => None,
        };
        Some(Self {
            old_pane,
            new_pane,
            active_window: active.window,
            active_pane: active.pane,
        })
    }
}

/// One change recorded by [`State`] during a mutation.
///
/// Every variant carries ids for the objects involved and [`EventBytes`] spans
/// for any names that may no longer exist in [`State`] by the time you read
/// the buffer (resolve spans with [`State::event_bytes`]). Widths and heights
/// are in cells. Clear the buffer with [`State::clear_events`] between steps
/// so it stays within [`State::event_buffer_max`].
///
/// [`State`]: crate::State
/// [`State::clear_events`]: crate::State::clear_events
/// [`State::event_buffer_max`]: crate::State::event_buffer_max
/// [`State::event_bytes`]: crate::State::event_bytes
///
/// # Example
///
/// ```
/// use multiplexer_state::{
///     Limits, NewSessionSpec, PaneId, SessionId, State, StateEvent, WindowId,
/// };
///
/// # let limits = Limits {
/// #     sessions: 4,
/// #     windows: 4,
/// #     links: 4,
/// #     panes: 4,
/// #     panes_per_window: 4,
/// #     queue_depth: 4,
/// # };
/// let mut state = State::try_new(limits)?;
/// let s = state.allocate_session_id()?;
/// let w = state.allocate_window_id()?;
/// let p = state.allocate_pane_id()?;
/// state.commit_new_session(NewSessionSpec {
///     id: s,
///     name: b"work".to_vec(),
///     window_id: w,
///     window_name: b"shell".to_vec(),
///     pane_id: p,
///     pid: 100,
///     width: 80,
///     height: 24,
///     now_ms: 1,
/// })?;
/// state.clear_events();
///
/// state.rename_window_bytes(w, b"editor")?;
/// assert_eq!(state.events().len(), 1);
/// let event = state.events()[0];
/// let StateEvent::WindowRenamed { window, old_name } = event else {
///     panic!("expected WindowRenamed");
/// };
/// assert_eq!(window, WindowId::new(0));
/// assert_eq!(state.event_bytes(old_name), b"shell");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateEvent {
    PaneCreated {
        window: WindowId,
        pane: PaneId,
        /// `true` when an existing pane was respawned rather than created new.
        respawn: bool,
    },
    PaneClosed {
        window: WindowId,
        pane: PaneId,
    },
    PaneResized {
        window: WindowId,
        pane: PaneId,
        old_width: u32,
        old_height: u32,
        width: u32,
        height: u32,
    },
    /// A pane moved to another window or link index.
    ///
    /// [`State::break_pane_single`] sets `old_window == new_window` while
    /// updating the link index.
    ///
    /// [`State::break_pane_single`]: crate::State::break_pane_single
    PaneMoved {
        pane: PaneId,
        old_window: WindowId,
        old_window_name: EventBytes,
        old_window_index: Option<u32>,
        new_window: WindowId,
        new_window_index: Option<u32>,
    },
    WindowCreated {
        window: WindowId,
        name: EventBytes,
    },
    WindowClosed {
        window: WindowId,
        name: EventBytes,
    },
    WindowRenamed {
        window: WindowId,
        old_name: EventBytes,
    },
    WindowResized {
        window: WindowId,
        old_width: u32,
        old_height: u32,
        width: u32,
        height: u32,
    },
    WindowLayoutChanged {
        window: WindowId,
    },
    /// A window's active pane changed.
    WindowPaneChanged {
        window: WindowId,
        old_pane: PaneId,
        new_pane: PaneId,
    },
    WindowZoomed {
        window: WindowId,
    },
    WindowUnzoomed {
        window: WindowId,
    },
    WindowLinked {
        session: SessionId,
        index: u32,
        window: WindowId,
        /// `true` when session-group sync re-linked a window already in
        /// `session`.
        relinked: bool,
        /// Source session when this link came from session-group sync, or
        /// `None` for a direct link.
        sync_source: Option<SessionId>,
    },
    /// An extra duplicate link to `window` was dropped from `session` during
    /// session-group sync while `window` stayed linked in `session`.
    GroupDuplicateLinkDropped {
        session: SessionId,
        window: WindowId,
    },
    WindowUnlinked {
        session: SessionId,
        session_name: EventBytes,
        index: u32,
        window: WindowId,
        window_name: EventBytes,
        active_pane: PaneId,
        /// `true` when unlinking as part of closing `session`.
        session_closing: bool,
        /// `true` when session-group sync already removed the link before
        /// recording this event.
        already_removed: bool,
    },
    /// A window link moved to a new index during renumbering or shuffling.
    LinkReindexed {
        session: SessionId,
        old_index: u32,
        new_index: u32,
        window: WindowId,
    },
    LinksSwapped {
        src_session: SessionId,
        src_index: u32,
        src_window: WindowId,
        dst_session: SessionId,
        dst_index: u32,
        dst_window: WindowId,
    },
    SessionCreated {
        session: SessionId,
    },
    SessionClosed {
        session: SessionId,
        name: EventBytes,
    },
    SessionRenamed {
        session: SessionId,
        old_name: EventBytes,
    },
    SessionAddedToGroup {
        session: SessionId,
        group: EventBytes,
        /// Member count of `group` after adding `session`.
        group_size: u32,
    },
    SessionRemovedFromGroup {
        session: SessionId,
        group: EventBytes,
        /// Member count of `group` before removing `session`.
        group_size: u32,
        /// `true` when removed because `session` is closing.
        session_closing: bool,
    },
    /// A session's current window changed.
    SessionWindowChanged {
        session: SessionId,
        old_index: u32,
        old_window: WindowId,
        old_window_name: EventBytes,
        new_index: u32,
        new_window: WindowId,
        /// Previous top index of the session's last-window stack, if any.
        old_last: Option<u32>,
    },
    SessionAlertsCleared {
        session: SessionId,
    },
    WindowAlertsCleared {
        window: WindowId,
    },
    MarkedPaneChanged {
        change: MarkedPaneChange,
    },
    ClientConnected {
        client: ClientId,
    },
    /// A client attached to or switched sessions.
    ///
    /// Emitted by [`State::attach_client`] even when
    /// `old_session == Some(new_session)`.
    ///
    /// [`State::attach_client`]: crate::State::attach_client
    ClientSessionChanged {
        client: ClientId,
        old_session: Option<SessionId>,
        new_session: SessionId,
    },
    /// A client was detached from `old_session` without disconnecting yet.
    ClientSessionCleared {
        client: ClientId,
        old_session: SessionId,
    },
    ClientDisconnected {
        client: ClientId,
        name: EventBytes,
        prior: PriorClientTarget,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct StateEventBuffer {
    events: Vec<StateEvent>,
    bytes: Vec<u8>,
    applied_len: usize,
    notified_len: usize,
    max_events: usize,
    max_bytes: usize,
}

const MAX_LIMITS: Limits = Limits {
    sessions: SESSIONS_MAX,
    windows: WINDOWS_MAX,
    links: LINKS_MAX,
    panes: PANES_MAX,
    panes_per_window: WINDOW_PANES_MAX,
    queue_depth: QUEUE_DEPTH_MAX,
};

const WORST_TEARDOWN_NAMES: usize = (SESSIONS_MAX as usize) * 2
    + (WINDOWS_MAX as usize)
    + (LINKS_MAX as usize) * 3
    + (CLIENTS_MAX as usize);
const WORST_TEARDOWN_EVENTS: usize = (SESSIONS_MAX as usize) * 2
    + (WINDOWS_MAX as usize)
    + (LINKS_MAX as usize) * 2
    + (PANES_MAX as usize)
    + (CLIENTS_MAX as usize) * 2;

const _: () =
    assert!(WORST_TEARDOWN_NAMES * NAME_BYTES_MAX <= StateEventBuffer::max_bytes_for(MAX_LIMITS));
const _: () = assert!(StateEventBuffer::max_bytes_for(MAX_LIMITS) <= u32::MAX as usize);
const _: () = assert!(WORST_TEARDOWN_EVENTS <= StateEventBuffer::max_events_for(MAX_LIMITS));

impl StateEventBuffer {
    pub(crate) fn new(limits: Limits) -> Self {
        let max_events = Self::max_events_for(limits);
        let max_bytes = Self::max_bytes_for(limits);
        Self {
            events: Vec::with_capacity(STATE_EVENT_INITIAL_CAPACITY.min(max_events)),
            bytes: Vec::with_capacity(STATE_EVENT_BYTES_INITIAL_CAPACITY.min(max_bytes)),
            applied_len: 0,
            notified_len: 0,
            max_events,
            max_bytes,
        }
    }

    pub(crate) const fn max_events_for(limits: Limits) -> usize {
        (limits.sessions as usize) * 4
            + (limits.windows as usize) * 4
            + (limits.links as usize) * 5
            + (limits.panes as usize) * 3
            + (CLIENTS_MAX as usize) * 3
            + STATE_EVENT_SLACK
    }

    pub(crate) const fn max_bytes_for(limits: Limits) -> usize {
        ((limits.sessions as usize) * 3
            + (limits.windows as usize) * 2
            + (limits.links as usize) * 3
            + (CLIENTS_MAX as usize)
            + STATE_EVENT_SLACK)
            * NAME_BYTES_MAX
    }

    pub(crate) const fn max_events(&self) -> usize {
        self.max_events
    }

    pub(crate) fn push(&mut self, event: StateEvent) {
        assert!(
            self.events.len() < self.max_events,
            "state event buffer overflow ({} events, max {})",
            self.events.len() + 1,
            self.max_events
        );
        self.events.push(event);
    }

    pub(crate) fn push_bytes(&mut self, slice: &[u8]) -> EventBytes {
        if slice.is_empty() {
            return EventBytes::EMPTY;
        }
        let next_len = self
            .bytes
            .len()
            .checked_add(slice.len())
            .expect("state event byte buffer length overflow");
        assert!(
            next_len <= self.max_bytes,
            "state event byte buffer overflow ({next_len} bytes, max {})",
            self.max_bytes
        );
        let start = u32::try_from(self.bytes.len()).expect("state event byte offset fits in u32");
        let len = u32::try_from(slice.len()).expect("state event byte slice fits in u32");
        self.bytes.extend_from_slice(slice);
        EventBytes { start, len }
    }

    pub(crate) fn bytes(&self, span: EventBytes) -> &[u8] {
        if span.len == 0 {
            return &[];
        }
        let start = span.start as usize;
        let end = start + (span.len as usize);
        &self.bytes[start..end]
    }

    pub(crate) fn events(&self) -> &[StateEvent] {
        &self.events
    }

    pub(crate) const fn len(&self) -> usize {
        self.events.len()
    }

    pub(crate) fn since_mut(&mut self, start: usize) -> &mut [StateEvent] {
        assert!(
            self.applied_len <= start && self.notified_len <= start,
            "events before {start} were already read (applied {}, notified {})",
            self.applied_len,
            self.notified_len
        );
        &mut self.events[start..]
    }

    pub(crate) fn unapplied_events(&self) -> &[StateEvent] {
        &self.events[self.applied_len..]
    }

    pub(crate) fn mark_applied(&mut self) {
        self.applied_len = self.events.len();
    }

    pub(crate) fn unnotified_events(&self) -> &[StateEvent] {
        &self.events[self.notified_len..]
    }

    pub(crate) fn mark_notified(&mut self) {
        self.notified_len = self.events.len();
    }

    pub(crate) fn clear(&mut self) {
        self.events.clear();
        self.bytes.clear();
        self.applied_len = 0;
        self.notified_len = 0;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub(crate) fn has_unapplied(&self) -> bool {
        self.applied_len < self.events.len()
    }

    pub(crate) fn has_unnotified(&self) -> bool {
        self.notified_len < self.events.len()
    }

    pub(crate) fn take_snapshot(&mut self) -> SavedStateEvents {
        SavedStateEvents {
            events: std::mem::take(&mut self.events),
            bytes: std::mem::take(&mut self.bytes),
            applied_len: std::mem::replace(&mut self.applied_len, 0),
            notified_len: std::mem::replace(&mut self.notified_len, 0),
        }
    }

    pub(crate) fn prepend_snapshot(&mut self, mut saved: SavedStateEvents) {
        if saved.events.is_empty() {
            return;
        }
        if self.events.is_empty() {
            self.events = saved.events;
            self.bytes = saved.bytes;
            self.applied_len = saved.applied_len;
            self.notified_len = saved.notified_len;
            return;
        }
        let saved_len = saved.events.len();
        let byte_delta = u32::try_from(saved.bytes.len()).unwrap_or(u32::MAX);
        if byte_delta > 0 {
            for event in &mut self.events {
                shift_event_bytes(event, byte_delta);
            }
        }
        saved.events.append(&mut self.events);
        saved.bytes.append(&mut self.bytes);
        let applied_len = if saved.applied_len == saved_len {
            saved_len.saturating_add(self.applied_len)
        } else {
            saved.applied_len
        };
        let notified_len = if saved.notified_len == saved_len {
            saved_len.saturating_add(self.notified_len)
        } else {
            saved.notified_len
        };
        self.events = saved.events;
        self.bytes = saved.bytes;
        self.applied_len = applied_len.min(self.events.len());
        self.notified_len = notified_len.min(self.events.len());
    }
}

/// Detached batch of [`StateEvent`] records, their byte arena and read cursors.
///
/// Taken from [`State::take_event_snapshot`] when a caller pauses event
/// dispatch (for instance while waiting on a host completion) and put back
/// ahead of newer events with [`State::prepend_event_snapshot`].
///
/// [`State::prepend_event_snapshot`]: crate::State::prepend_event_snapshot
/// [`State::take_event_snapshot`]: crate::State::take_event_snapshot
///
/// ```
/// use multiplexer_state::{
///     Limits, NewSessionSpec, SavedStateEvents, State, StateEvent,
/// };
///
/// # let limits = Limits {
/// #     sessions: 4,
/// #     windows: 4,
/// #     links: 4,
/// #     panes: 4,
/// #     panes_per_window: 4,
/// #     queue_depth: 4,
/// # };
/// let mut state = State::try_new(limits)?;
/// let s = state.allocate_session_id()?;
/// let w = state.allocate_window_id()?;
/// let p = state.allocate_pane_id()?;
/// state.commit_new_session(NewSessionSpec {
///     id: s,
///     name: b"s0".to_vec(),
///     window_id: w,
///     window_name: b"one".to_vec(),
///     pane_id: p,
///     pid: 1,
///     width: 80,
///     height: 24,
///     now_ms: 1,
/// })?;
/// state.clear_events();
///
/// state.rename_window_bytes(w, b"two")?;
/// let mut saved = SavedStateEvents::empty();
/// saved.append(state.take_event_snapshot());
/// state.rename_window_bytes(w, b"three")?;
/// state.prepend_event_snapshot(saved);
///
/// let names: Vec<&[u8]> = state
///     .events()
///     .iter()
///     .map(|ev| match *ev {
///         StateEvent::WindowRenamed { old_name, .. } => {
///             state.event_bytes(old_name)
///         }
///         _ => unreachable!(),
///     })
///     .collect();
/// assert_eq!(names, vec![b"one".as_slice(), b"two".as_slice()]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct SavedStateEvents {
    events: Vec<StateEvent>,
    bytes: Vec<u8>,
    applied_len: usize,
    notified_len: usize,
}

impl SavedStateEvents {
    /// Returns an empty event snapshot.
    pub const fn empty() -> Self {
        Self {
            events: Vec::new(),
            bytes: Vec::new(),
            applied_len: 0,
            notified_len: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Appends `other` after `self`, shifting its [`EventBytes`] offsets.
    ///
    /// If every event in `self` was already marked applied (or notified), that
    /// cursor advances by `other`'s corresponding cursor; otherwise `self`'s
    /// cursor stays where it was.
    pub fn append(&mut self, mut other: Self) {
        if other.events.is_empty() {
            return;
        }
        if self.events.is_empty() {
            *self = other;
            return;
        }
        let self_len = self.events.len();
        let byte_delta = u32::try_from(self.bytes.len()).unwrap_or(u32::MAX);
        if byte_delta > 0 {
            for event in &mut other.events {
                shift_event_bytes(event, byte_delta);
            }
        }
        let applied_len = if self.applied_len == self_len {
            self_len.saturating_add(other.applied_len)
        } else {
            self.applied_len
        };
        let notified_len = if self.notified_len == self_len {
            self_len.saturating_add(other.notified_len)
        } else {
            self.notified_len
        };
        self.events.append(&mut other.events);
        self.bytes.append(&mut other.bytes);
        self.applied_len = applied_len.min(self.events.len());
        self.notified_len = notified_len.min(self.events.len());
    }
}

fn shift_span(span: &mut EventBytes, delta: u32) {
    if span.len > 0 {
        span.start = span.start.saturating_add(delta);
    }
}

fn shift_event_bytes(event: &mut StateEvent, delta: u32) {
    match event {
        StateEvent::PaneMoved {
            old_window_name, ..
        }
        | StateEvent::SessionWindowChanged {
            old_window_name, ..
        } => shift_span(old_window_name, delta),
        StateEvent::WindowCreated { name, .. }
        | StateEvent::WindowClosed { name, .. }
        | StateEvent::SessionClosed { name, .. }
        | StateEvent::ClientDisconnected { name, .. } => shift_span(name, delta),
        StateEvent::WindowRenamed { old_name, .. }
        | StateEvent::SessionRenamed { old_name, .. } => shift_span(old_name, delta),
        StateEvent::WindowUnlinked {
            session_name,
            window_name,
            ..
        } => {
            shift_span(session_name, delta);
            shift_span(window_name, delta);
        }
        StateEvent::SessionAddedToGroup { group, .. }
        | StateEvent::SessionRemovedFromGroup { group, .. } => shift_span(group, delta),
        StateEvent::PaneCreated { .. }
        | StateEvent::PaneClosed { .. }
        | StateEvent::PaneResized { .. }
        | StateEvent::WindowResized { .. }
        | StateEvent::WindowLayoutChanged { .. }
        | StateEvent::WindowPaneChanged { .. }
        | StateEvent::WindowZoomed { .. }
        | StateEvent::WindowUnzoomed { .. }
        | StateEvent::WindowLinked { .. }
        | StateEvent::GroupDuplicateLinkDropped { .. }
        | StateEvent::LinkReindexed { .. }
        | StateEvent::LinksSwapped { .. }
        | StateEvent::SessionCreated { .. }
        | StateEvent::SessionAlertsCleared { .. }
        | StateEvent::WindowAlertsCleared { .. }
        | StateEvent::MarkedPaneChanged { .. }
        | StateEvent::ClientConnected { .. }
        | StateEvent::ClientSessionChanged { .. }
        | StateEvent::ClientSessionCleared { .. } => {}
    }
}
