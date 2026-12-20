use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
};

use crate::{
    ids::{
        ClientId, ClientSlot, LinkSlot, PaneId, PaneSlot, SessionGroupSlot, SessionId, SessionSlot,
        WindowId, WindowSlot,
    },
    limits::{
        CLIENTS_MAX, Limits, LimitsError, NAME_BYTES_MAX, PANE_BASE_INDEX_MAX, WINDOW_INDEX_MAX,
        is_valid_dimensions,
    },
    state::{
        ActivityStamp, BorderStatus, CapacityKind, ClientRecord, LinkAlertFlags, MarkedSlot,
        PaneFlags, PaneRecord, PaneRect, SessionGroupRecord, SessionRecord, State, WindowRecord,
    },
};

/// Full multiplexer topology and geometry loaded by [`State::from_snapshot`].
///
/// Session and group lists may be in any order and are sorted by name on load.
/// Each window's `panes` order is preserved for pane indexing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotSpec {
    pub sessions: Vec<SessionSpec>,
    pub session_groups: Vec<SessionGroupSpec>,
    pub windows: Vec<WindowSpec>,
    pub clients: Vec<ClientSpec>,
    pub marked: Option<MarkedSpec>,
}

/// Session entry in a [`SnapshotSpec`].
///
/// `name` must be unique across sessions and at most [`NAME_BYTES_MAX`] bytes.
/// `default_width` and `default_height` are in cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSpec {
    pub id: SessionId,
    pub name: Vec<u8>,
    /// Attached client count copied as given rather than counted from clients.
    pub attached: u32,
    /// Last activity timestamp, also used as the session's creation time.
    pub activity: ActivityStamp,
    pub default_width: u32,
    pub default_height: u32,
    /// Window links in any order; must be non-empty with unique indices at
    /// most [`WINDOW_INDEX_MAX`].
    pub links: Vec<LinkSpec>,
    /// Link index of the session's current window; must appear in `links`.
    pub current_index: u32,
    /// Most-recent-first history of previous link indices, excluding
    /// `current_index`.
    pub last_indices: Vec<u32>,
}

/// Session group entry in a [`SnapshotSpec`].
///
/// Must list at least one session. Every member must exist, belong to no other
/// group, and carry the exact same `(index, window)` link list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGroupSpec {
    pub name: Vec<u8>,
    pub sessions: Vec<SessionId>,
}

/// Window link mapping a session index to a [`WindowId`] in a [`SessionSpec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkSpec {
    pub index: u32,
    pub window: WindowId,
}

/// Window entry in a [`SnapshotSpec`].
///
/// Width and height are in cells ([`PANE_SIZE_MIN`]..=[`WINDOW_SIZE_MAX`]).
/// `panes` must be non-empty, and at least one session must link to the
/// window.
///
/// [`PANE_SIZE_MIN`]: crate::PANE_SIZE_MIN
/// [`WINDOW_SIZE_MAX`]: crate::WINDOW_SIZE_MAX
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowSpec {
    pub id: WindowId,
    pub name: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Base index added to pane positions (`0..=PANE_BASE_INDEX_MAX`).
    pub pane_base_index: u32,
    pub border_status: BorderStatus,
    /// Panes in window order, preserved for pane indexing.
    pub panes: Vec<PaneSpec>,
    /// Active pane id; must appear in `panes`.
    pub active_pane: PaneId,
    /// Most-recent-first history of previous panes, excluding `active_pane`.
    pub last_panes: Vec<PaneId>,
    /// Permutation of `panes` ordered front-to-back (topmost first).
    pub z_order: Vec<PaneId>,
    /// Modal pane, if any; when `Some`, must equal `active_pane`.
    pub modal_pane: Option<PaneId>,
}

/// Pane entry in a [`WindowSpec`].
///
/// Both `raw` and `full` dimensions must lie in
/// [`PANE_SIZE_MIN`]..=[`WINDOW_SIZE_MAX`], and `tty` must be at most
/// [`NAME_BYTES_MAX`] bytes.
///
/// [`PANE_SIZE_MIN`]: crate::PANE_SIZE_MIN
/// [`WINDOW_SIZE_MAX`]: crate::WINDOW_SIZE_MAX
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneSpec {
    pub id: PaneId,
    pub pid: u32,
    /// Pane content rectangle in cells.
    pub raw: PaneRect,
    /// Full pane rectangle used for directional neighbor and position lookups.
    pub full: PaneRect,
    /// Monotonic recency counter used to break ties between adjacent panes.
    pub active_point: u32,
    pub tty: Vec<u8>,
    pub flags: PaneFlags,
}

/// Client entry in a [`SnapshotSpec`].
///
/// Clients have no explicit id field; [`State::from_snapshot`] assigns
/// sequential [`ClientId`] values starting at `0` in slice order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientSpec {
    pub name: Vec<u8>,
    pub tty: Vec<u8>,
    pub session: Option<SessionId>,
    pub activity: ActivityStamp,
    /// Optional `TMUX_PANE` value (such as `b"%0"`) used for detached clients.
    pub tmux_pane: Option<Vec<u8>>,
}

/// Marked-pane entry in a [`SnapshotSpec`].
///
/// Must name a live session, a link index in that session, and a pane in that
/// link's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkedSpec {
    pub session: SessionId,
    pub link_index: u32,
    pub pane: PaneId,
}

/// Error returned by [`State::from_snapshot`] when a snapshot is invalid.
///
/// Every variant names the limit, bound or cross-reference rule that failed.
/// `Display` formats the variant with `Debug`, and `Error::source` returns the
/// inner [`LimitsError`] for [`SnapshotError::Limits`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnapshotError {
    Limits(LimitsError),
    CapacityExceeded {
        kind: CapacityKind,
        count: usize,
        max: u32,
    },
    NameTooLong {
        kind: &'static str,
        len: usize,
        max: usize,
    },
    /// A nested list (`session group members`, `window last panes`, or
    /// `session last windows`) exceeds its maximum length.
    ListTooLong {
        kind: &'static str,
        len: usize,
        max: usize,
    },
    DuplicateSessionId {
        id: SessionId,
    },
    DuplicateSessionName {
        name: Vec<u8>,
    },
    DuplicateSessionGroupName {
        name: Vec<u8>,
    },
    EmptySessionGroup {
        name: Vec<u8>,
    },
    SessionGroupMemberNotFound {
        session: SessionId,
    },
    SessionInMultipleGroups {
        session: SessionId,
    },
    SessionGroupLinksMismatch {
        name: Vec<u8>,
    },
    DuplicateWindowId {
        id: WindowId,
    },
    WindowSizeInvalid {
        window: WindowId,
        width: u32,
        height: u32,
    },
    WindowHasNoLinks {
        window: WindowId,
    },
    WindowHasNoPanes {
        window: WindowId,
    },
    PaneBaseIndexOutOfRange {
        window: WindowId,
        value: u32,
        max: u32,
    },
    PaneSizeInvalid {
        window: WindowId,
        pane: PaneId,
        width: u32,
        height: u32,
    },
    DuplicatePaneId {
        id: PaneId,
    },
    WindowActivePaneMissing {
        window: WindowId,
        pane: PaneId,
    },
    /// An entry in `last_panes` is missing, duplicated, or `active_pane`.
    WindowLastPaneInvalid {
        window: WindowId,
        pane: PaneId,
    },
    /// A window's `z_order` is not a permutation of its panes.
    WindowZOrderInvalid {
        window: WindowId,
    },
    /// A window's `modal_pane` is missing from `panes` or not `active_pane`.
    WindowModalPaneInvalid {
        window: WindowId,
        pane: PaneId,
    },
    SessionHasNoLinks {
        session: SessionId,
    },
    LinkIndexOutOfRange {
        session: SessionId,
        index: u32,
        max: u32,
    },
    DuplicateLinkIndex {
        session: SessionId,
        index: u32,
    },
    LinkTargetWindowMissing {
        session: SessionId,
        index: u32,
        window: WindowId,
    },
    SessionCurrentLinkMissing {
        session: SessionId,
        index: u32,
    },
    /// An entry in `last_indices` is missing, duplicated, or `current_index`.
    SessionLastLinkInvalid {
        session: SessionId,
        index: u32,
    },
    ClientSessionMissing {
        session: SessionId,
    },
    MarkedSessionMissing {
        session: SessionId,
    },
    MarkedLinkMissing {
        session: SessionId,
        index: u32,
    },
    MarkedPaneNotInWindow {
        window: WindowId,
        pane: PaneId,
    },
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl Error for SnapshotError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Limits(error) => Some(error),
            Self::CapacityExceeded { .. }
            | Self::NameTooLong { .. }
            | Self::ListTooLong { .. }
            | Self::DuplicateSessionId { .. }
            | Self::DuplicateSessionName { .. }
            | Self::DuplicateSessionGroupName { .. }
            | Self::EmptySessionGroup { .. }
            | Self::SessionGroupMemberNotFound { .. }
            | Self::SessionInMultipleGroups { .. }
            | Self::SessionGroupLinksMismatch { .. }
            | Self::DuplicateWindowId { .. }
            | Self::WindowSizeInvalid { .. }
            | Self::WindowHasNoLinks { .. }
            | Self::WindowHasNoPanes { .. }
            | Self::PaneBaseIndexOutOfRange { .. }
            | Self::PaneSizeInvalid { .. }
            | Self::DuplicatePaneId { .. }
            | Self::WindowActivePaneMissing { .. }
            | Self::WindowLastPaneInvalid { .. }
            | Self::WindowZOrderInvalid { .. }
            | Self::WindowModalPaneInvalid { .. }
            | Self::SessionHasNoLinks { .. }
            | Self::LinkIndexOutOfRange { .. }
            | Self::DuplicateLinkIndex { .. }
            | Self::LinkTargetWindowMissing { .. }
            | Self::SessionCurrentLinkMissing { .. }
            | Self::SessionLastLinkInvalid { .. }
            | Self::ClientSessionMissing { .. }
            | Self::MarkedSessionMissing { .. }
            | Self::MarkedLinkMissing { .. }
            | Self::MarkedPaneNotInWindow { .. } => None,
        }
    }
}

impl State {
    /// Builds a [`State`] directly from a [`SnapshotSpec`] under `limits`.
    ///
    /// Validates `limits`, pool capacities (including [`CLIENTS_MAX`]) and
    /// nested list lengths before allocating pools. Session, window, pane and
    /// client id counters start one past the highest id loaded (or `0` when
    /// empty; loading `u32::MAX` exhausts future allocations for that kind).
    /// The active-point counter starts one past the highest `active_point`
    /// loaded (or `1` when no panes exist). The event buffer is cleared before
    /// returning.
    ///
    /// Snapshot-loaded windows carry no layout tree, so layout-mutating and
    /// layout-dumping methods fail with [`StateError::Layout`] or return
    /// `None` on those windows. Use `from_snapshot` for target resolution,
    /// queries and test fixtures.
    ///
    /// [`StateError::Layout`]: crate::StateError::Layout
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_state::{
    ///     ActivityStamp, BorderStatus, Limits, LinkSpec, PaneFlags, PaneId,
    ///     PaneRect, PaneSpec, SessionId, SessionSpec, SnapshotSpec, State,
    ///     WindowId, WindowSpec,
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
    /// let rect = PaneRect {
    ///     x: 0,
    ///     y: 0,
    ///     width: 80,
    ///     height: 24,
    /// };
    /// let mut state = State::from_snapshot(
    ///     limits,
    ///     SnapshotSpec {
    ///         sessions: vec![SessionSpec {
    ///             id: SessionId::new(2),
    ///             name: b"work".to_vec(),
    ///             attached: 0,
    ///             activity: ActivityStamp::new(10, 0),
    ///             default_width: 80,
    ///             default_height: 24,
    ///             links: vec![LinkSpec {
    ///                 index: 0,
    ///                 window: WindowId::new(5),
    ///             }],
    ///             current_index: 0,
    ///             last_indices: Vec::new(),
    ///         }],
    ///         session_groups: Vec::new(),
    ///         windows: vec![WindowSpec {
    ///             id: WindowId::new(5),
    ///             name: b"shell".to_vec(),
    ///             width: 80,
    ///             height: 24,
    ///             pane_base_index: 0,
    ///             border_status: BorderStatus::Off,
    ///             panes: vec![PaneSpec {
    ///                 id: PaneId::new(9),
    ///                 pid: 1000,
    ///                 raw: rect,
    ///                 full: rect,
    ///                 active_point: 3,
    ///                 tty: b"/dev/pts/0".to_vec(),
    ///                 flags: PaneFlags::DEFAULT_TILED,
    ///             }],
    ///             active_pane: PaneId::new(9),
    ///             last_panes: Vec::new(),
    ///             z_order: vec![PaneId::new(9)],
    ///             modal_pane: None,
    ///         }],
    ///         clients: Vec::new(),
    ///         marked: None,
    ///     },
    /// )?;
    ///
    /// assert_eq!(state.check_invariants(), Ok(()));
    /// assert!(state.events().is_empty());
    /// assert_eq!(state.allocate_session_id()?, SessionId::new(3));
    /// assert_eq!(state.allocate_window_id()?, WindowId::new(6));
    /// assert_eq!(state.allocate_pane_id()?, PaneId::new(10));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`SnapshotError`] if `limits` are invalid or any entry breaks a
    /// capacity, bound or cross-reference rule.
    pub fn from_snapshot(limits: Limits, snapshot: SnapshotSpec) -> Result<Self, SnapshotError> {
        limits.validate().map_err(SnapshotError::Limits)?;
        check_snapshot_capacities(limits, &snapshot)?;
        let mut state = Self::try_new(limits).map_err(SnapshotError::Limits)?;
        let window_slots = state.load_snapshot_windows(snapshot.windows)?;
        let session_slots = state.load_snapshot_sessions(snapshot.sessions, &window_slots)?;
        check_all_windows_linked(&state)?;
        state.load_snapshot_groups(snapshot.session_groups, &session_slots)?;
        state.load_snapshot_clients(snapshot.clients, &session_slots)?;
        state.load_snapshot_mark(snapshot.marked, &session_slots)?;
        state.finalize_snapshot_counters();
        state.clear_events();
        Ok(state)
    }

    fn load_snapshot_windows(
        &mut self,
        windows: Vec<WindowSpec>,
    ) -> Result<BTreeMap<WindowId, WindowSlot>, SnapshotError> {
        let mut window_slots = BTreeMap::new();
        let mut seen_panes = BTreeSet::new();
        for spec in windows {
            if window_slots.contains_key(&spec.id) {
                return Err(SnapshotError::DuplicateWindowId { id: spec.id });
            }
            let slot = self.load_one_snapshot_window(spec, &mut seen_panes)?;
            let previous = window_slots.insert(self.window_record(slot).id, slot);
            assert!(previous.is_none(), "duplicate window id after check");
        }
        Ok(window_slots)
    }

    fn load_one_snapshot_window(
        &mut self,
        spec: WindowSpec,
        seen_panes: &mut BTreeSet<PaneId>,
    ) -> Result<WindowSlot, SnapshotError> {
        check_snap_name("window", &spec.name)?;
        if !is_valid_dimensions(spec.width, spec.height) {
            return Err(SnapshotError::WindowSizeInvalid {
                window: spec.id,
                width: spec.width,
                height: spec.height,
            });
        }
        if spec.pane_base_index > PANE_BASE_INDEX_MAX {
            return Err(SnapshotError::PaneBaseIndexOutOfRange {
                window: spec.id,
                value: spec.pane_base_index,
                max: PANE_BASE_INDEX_MAX,
            });
        }
        if spec.panes.is_empty() {
            return Err(SnapshotError::WindowHasNoPanes { window: spec.id });
        }
        if spec.panes.len() > self.limits.panes_per_window as usize {
            return Err(SnapshotError::CapacityExceeded {
                kind: CapacityKind::PanesPerWindow,
                count: spec.panes.len(),
                max: self.limits.panes_per_window,
            });
        }
        let window_id = spec.id;
        let (first_pane, pane_slots) =
            self.insert_snapshot_panes(window_id, spec.panes, seen_panes)?;
        let active_pane = pane_slots.get(&spec.active_pane).copied().ok_or(
            SnapshotError::WindowActivePaneMissing {
                window: window_id,
                pane: spec.active_pane,
            },
        )?;
        let last_panes = resolve_last_panes(window_id, active_pane, &spec.last_panes, &pane_slots)?;
        let z_order = resolve_z_order(window_id, &spec.z_order, &pane_slots)?;
        let modal_pane = resolve_modal_pane(window_id, active_pane, spec.modal_pane, &pane_slots)?;
        let pane_count = u32::try_from(pane_slots.len()).expect("window pane count fits u32");
        let window_index = self
            .windows
            .insert(WindowRecord {
                id: window_id,
                name: spec.name,
                width: spec.width,
                height: spec.height,
                manual_width: spec.width,
                manual_height: spec.height,
                pane_base_index: spec.pane_base_index,
                border_status: spec.border_status,
                alert_flags: LinkAlertFlags::NONE,
                created: ActivityStamp::ZERO,
                activity: ActivityStamp::ZERO,
                first_link: None,
                link_count: 0,
                first_pane,
                pane_count,
                active_pane,
                modal_pane,
                float_cascade: (0, 0),
                last_panes,
                z_order,
            })
            .expect("window capacity checked");
        let window_slot = WindowSlot::from_index(window_index);
        self.register_window_slot(window_id, window_slot);
        assign_pane_window_slots(self, first_pane, window_slot);
        Ok(window_slot)
    }

    fn insert_snapshot_panes(
        &mut self,
        window_id: WindowId,
        panes: Vec<PaneSpec>,
        seen_panes: &mut BTreeSet<PaneId>,
    ) -> Result<(PaneSlot, BTreeMap<PaneId, PaneSlot>), SnapshotError> {
        let placeholder_window = WindowSlot::from_index(0);
        let mut pane_slots = BTreeMap::new();
        let mut first_slot: Option<PaneSlot> = None;
        let mut prev_slot: Option<PaneSlot> = None;
        for pane in panes {
            check_snap_name("pane tty", &pane.tty)?;
            if !is_valid_dimensions(pane.raw.width, pane.raw.height) {
                return Err(SnapshotError::PaneSizeInvalid {
                    window: window_id,
                    pane: pane.id,
                    width: pane.raw.width,
                    height: pane.raw.height,
                });
            }
            if !is_valid_dimensions(pane.full.width, pane.full.height) {
                return Err(SnapshotError::PaneSizeInvalid {
                    window: window_id,
                    pane: pane.id,
                    width: pane.full.width,
                    height: pane.full.height,
                });
            }
            if !seen_panes.insert(pane.id) {
                return Err(SnapshotError::DuplicatePaneId { id: pane.id });
            }
            let index = self
                .panes
                .insert(PaneRecord {
                    id: pane.id,
                    window: placeholder_window,
                    prev_in_window: prev_slot,
                    next_in_window: None,
                    pid: pane.pid,
                    active_point: pane.active_point,
                    raw: pane.raw,
                    full: pane.full,
                    tty: pane.tty,
                    flags: pane.flags,
                })
                .expect("pane capacity checked");
            let slot = PaneSlot::from_index(index);
            self.register_pane_slot(pane.id, slot);
            if first_slot.is_none() {
                first_slot = Some(slot);
            }
            if let Some(prev) = prev_slot {
                self.pane_record_mut(prev).next_in_window = Some(slot);
            }
            let previous = pane_slots.insert(pane.id, slot);
            assert!(previous.is_none(), "duplicate pane id after check");
            prev_slot = Some(slot);
        }
        Ok((
            first_slot.expect("window has at least one pane"),
            pane_slots,
        ))
    }

    fn load_snapshot_sessions(
        &mut self,
        sessions: Vec<SessionSpec>,
        window_slots: &BTreeMap<WindowId, WindowSlot>,
    ) -> Result<BTreeMap<SessionId, SessionSlot>, SnapshotError> {
        let mut session_slots = BTreeMap::new();
        let mut seen_names = BTreeSet::new();
        for spec in sessions {
            if session_slots.contains_key(&spec.id) {
                return Err(SnapshotError::DuplicateSessionId { id: spec.id });
            }
            check_snap_name("session", &spec.name)?;
            if !seen_names.insert(spec.name.clone()) {
                return Err(SnapshotError::DuplicateSessionName { name: spec.name });
            }
            let slot = self.load_one_snapshot_session(spec, window_slots)?;
            let previous = session_slots.insert(self.session_record(slot).id, slot);
            assert!(previous.is_none(), "duplicate session id after check");
        }
        Ok(session_slots)
    }

    fn load_one_snapshot_session(
        &mut self,
        spec: SessionSpec,
        window_slots: &BTreeMap<WindowId, WindowSlot>,
    ) -> Result<SessionSlot, SnapshotError> {
        if spec.links.is_empty() {
            return Err(SnapshotError::SessionHasNoLinks { session: spec.id });
        }
        let session_id = spec.id;
        let placeholder_link = LinkSlot::from_index(0);
        let session_index = self
            .sessions
            .insert(SessionRecord {
                id: session_id,
                name: spec.name,
                default_width: spec.default_width,
                default_height: spec.default_height,
                attached: spec.attached,
                created: spec.activity,
                activity: spec.activity,
                last_attached: ActivityStamp::ZERO,
                first_link: None,
                link_count: 0,
                link_index: Vec::new(),
                current_link: placeholder_link,
                last_links: Vec::new(),
                group: None,
                cwd: Vec::new(),
            })
            .expect("session capacity checked");
        let session_slot = SessionSlot::from_index(session_index);
        let link_slots =
            self.attach_snapshot_links(session_slot, session_id, &spec.links, window_slots)?;
        let current_link = link_slots.get(&spec.current_index).copied().ok_or(
            SnapshotError::SessionCurrentLinkMissing {
                session: session_id,
                index: spec.current_index,
            },
        )?;
        let last_links =
            resolve_last_links(session_id, current_link, &spec.last_indices, &link_slots)?;
        let session = self.session_record_mut(session_slot);
        session.current_link = current_link;
        session.last_links = last_links;
        self.insert_session_order(session_slot);
        Ok(session_slot)
    }

    fn attach_snapshot_links(
        &mut self,
        session_slot: SessionSlot,
        session_id: SessionId,
        links: &[LinkSpec],
        window_slots: &BTreeMap<WindowId, WindowSlot>,
    ) -> Result<BTreeMap<u32, LinkSlot>, SnapshotError> {
        let mut planned = BTreeMap::new();
        for link in links {
            if link.index > WINDOW_INDEX_MAX {
                return Err(SnapshotError::LinkIndexOutOfRange {
                    session: session_id,
                    index: link.index,
                    max: WINDOW_INDEX_MAX,
                });
            }
            if planned.contains_key(&link.index) {
                return Err(SnapshotError::DuplicateLinkIndex {
                    session: session_id,
                    index: link.index,
                });
            }
            let window_slot = window_slots.get(&link.window).copied().ok_or(
                SnapshotError::LinkTargetWindowMissing {
                    session: session_id,
                    index: link.index,
                    window: link.window,
                },
            )?;
            let previous = planned.insert(link.index, window_slot);
            assert!(previous.is_none(), "duplicate link index after check");
        }
        let mut link_slots = BTreeMap::new();
        let mut tail = None;
        for (index, window_slot) in planned {
            let link_slot = self.append_link_after(session_slot, tail, window_slot, index);
            tail = Some(link_slot);
            let previous = link_slots.insert(index, link_slot);
            assert!(previous.is_none(), "sorted link index is unique");
        }
        Ok(link_slots)
    }

    fn load_snapshot_groups(
        &mut self,
        groups: Vec<SessionGroupSpec>,
        session_slots: &BTreeMap<SessionId, SessionSlot>,
    ) -> Result<(), SnapshotError> {
        let mut seen_names = BTreeSet::new();
        let mut grouped_sessions = BTreeSet::new();
        for group in groups {
            check_snap_name("session group", &group.name)?;
            if !seen_names.insert(group.name.clone()) {
                return Err(SnapshotError::DuplicateSessionGroupName { name: group.name });
            }
            if group.sessions.is_empty() {
                return Err(SnapshotError::EmptySessionGroup { name: group.name });
            }
            if group.sessions.len() > session_slots.len() {
                return Err(SnapshotError::ListTooLong {
                    kind: "session group members",
                    len: group.sessions.len(),
                    max: session_slots.len(),
                });
            }
            let mut members = Vec::with_capacity(group.sessions.len());
            for sid in group.sessions {
                let Some(&session_slot) = session_slots.get(&sid) else {
                    return Err(SnapshotError::SessionGroupMemberNotFound { session: sid });
                };
                if !grouped_sessions.insert(sid) {
                    return Err(SnapshotError::SessionInMultipleGroups { session: sid });
                }
                members.push(session_slot);
            }
            let first = members[0];
            for &member in &members[1..] {
                if !self.sessions_have_equal_links(first, member) {
                    return Err(SnapshotError::SessionGroupLinksMismatch { name: group.name });
                }
            }
            let index = self
                .session_groups
                .insert(SessionGroupRecord {
                    name: group.name,
                    members,
                })
                .expect("session group capacity checked");
            let group_slot = SessionGroupSlot::from_index(index);
            if let Some(record) = self.session_groups.get(group_slot.index()) {
                for &session_slot in &record.members {
                    self.sessions
                        .get_mut(session_slot.index())
                        .expect("session slot must be live")
                        .group = Some(group_slot);
                }
            }
            let name = self.session_group_record(group_slot).name.as_slice();
            let pos = self
                .session_group_order
                .binary_search_by(|&existing| {
                    self.session_group_record(existing)
                        .name
                        .as_slice()
                        .cmp(name)
                })
                .expect_err("session group name is unique");
            self.session_group_order.insert(pos, group_slot);
        }
        Ok(())
    }

    fn load_snapshot_clients(
        &mut self,
        clients: Vec<ClientSpec>,
        session_slots: &BTreeMap<SessionId, SessionSlot>,
    ) -> Result<(), SnapshotError> {
        for (idx, client) in clients.into_iter().enumerate() {
            check_snap_name("client", &client.name)?;
            check_snap_name("client tty", &client.tty)?;
            if let Some(ref tmux_pane) = client.tmux_pane {
                check_snap_name("client tmux_pane", tmux_pane)?;
            }
            let session = match client.session {
                Some(sid) => Some(
                    session_slots
                        .get(&sid)
                        .copied()
                        .ok_or(SnapshotError::ClientSessionMissing { session: sid })?,
                ),
                None => None,
            };
            let id = ClientId::new(u32::try_from(idx).expect("client count fits in u32"));
            let pool_index = self
                .clients
                .insert(ClientRecord {
                    id,
                    name: client.name,
                    tty: client.tty,
                    session,
                    activity: client.activity,
                    tmux_pane: client.tmux_pane,
                })
                .expect("client capacity checked");
            self.client_order.push(ClientSlot::from_index(pool_index));
        }
        Ok(())
    }

    fn load_snapshot_mark(
        &mut self,
        marked: Option<MarkedSpec>,
        session_slots: &BTreeMap<SessionId, SessionSlot>,
    ) -> Result<(), SnapshotError> {
        let Some(mark) = marked else {
            return Ok(());
        };
        let session_slot = session_slots.get(&mark.session).copied().ok_or(
            SnapshotError::MarkedSessionMissing {
                session: mark.session,
            },
        )?;
        let link_slot = self
            .find_link_in_session(session_slot, mark.link_index)
            .ok_or(SnapshotError::MarkedLinkMissing {
                session: mark.session,
                index: mark.link_index,
            })?;
        let window_slot = self.link_record(link_slot).window;
        let window_id = self.window_record(window_slot).id;
        let pane_slot = self.find_pane_in_window(window_slot, mark.pane).ok_or(
            SnapshotError::MarkedPaneNotInWindow {
                window: window_id,
                pane: mark.pane,
            },
        )?;
        self.marked = Some(MarkedSlot {
            session: session_slot,
            link: link_slot,
            window: window_slot,
            pane: pane_slot,
        });
        Ok(())
    }

    fn finalize_snapshot_counters(&mut self) {
        let max_session = self.sessions.iter_live().map(|(_, s)| s.id.raw()).max();
        let max_window = self.windows.iter_live().map(|(_, w)| w.id.raw()).max();
        let max_pane = self.panes.iter_live().map(|(_, p)| p.id.raw()).max();
        let max_client = self.clients.iter_live().map(|(_, c)| c.id.raw()).max();
        let max_active_point = self.panes.iter_live().map(|(_, p)| p.active_point).max();
        self.last_committed_session_id = max_session;
        self.last_committed_window_id = max_window;
        self.last_committed_pane_id = max_pane;
        self.next_session_id = match max_session {
            Some(max) => max.checked_add(1),
            None => Some(0),
        };
        self.next_window_id = match max_window {
            Some(max) => max.checked_add(1),
            None => Some(0),
        };
        self.next_pane_id = match max_pane {
            Some(max) => max.checked_add(1),
            None => Some(0),
        };
        self.next_client_id = match max_client {
            Some(max) => max.checked_add(1),
            None => Some(0),
        };
        self.next_active_point = match max_active_point {
            Some(max) => max.saturating_add(1),
            None => 1,
        };
    }
}

fn check_snapshot_capacities(limits: Limits, snapshot: &SnapshotSpec) -> Result<(), SnapshotError> {
    if snapshot.sessions.len() > limits.sessions as usize {
        return Err(SnapshotError::CapacityExceeded {
            kind: CapacityKind::Sessions,
            count: snapshot.sessions.len(),
            max: limits.sessions,
        });
    }
    if snapshot.session_groups.len() > limits.sessions as usize {
        return Err(SnapshotError::CapacityExceeded {
            kind: CapacityKind::SessionGroups,
            count: snapshot.session_groups.len(),
            max: limits.sessions,
        });
    }
    if snapshot.windows.len() > limits.windows as usize {
        return Err(SnapshotError::CapacityExceeded {
            kind: CapacityKind::Windows,
            count: snapshot.windows.len(),
            max: limits.windows,
        });
    }
    let total_links = snapshot
        .sessions
        .iter()
        .fold(0_usize, |acc, s| acc.saturating_add(s.links.len()));
    if total_links > limits.links as usize {
        return Err(SnapshotError::CapacityExceeded {
            kind: CapacityKind::Links,
            count: total_links,
            max: limits.links,
        });
    }
    let total_panes = snapshot
        .windows
        .iter()
        .fold(0_usize, |acc, w| acc.saturating_add(w.panes.len()));
    if total_panes > limits.panes as usize {
        return Err(SnapshotError::CapacityExceeded {
            kind: CapacityKind::Panes,
            count: total_panes,
            max: limits.panes,
        });
    }
    if snapshot.clients.len() > CLIENTS_MAX as usize {
        return Err(SnapshotError::CapacityExceeded {
            kind: CapacityKind::Clients,
            count: snapshot.clients.len(),
            max: CLIENTS_MAX,
        });
    }
    check_snapshot_list_bounds(snapshot)
}

fn check_snapshot_list_bounds(snapshot: &SnapshotSpec) -> Result<(), SnapshotError> {
    let mut total_group_members = 0_usize;
    for group in &snapshot.session_groups {
        if group.sessions.len() > snapshot.sessions.len() {
            return Err(SnapshotError::ListTooLong {
                kind: "session group members",
                len: group.sessions.len(),
                max: snapshot.sessions.len(),
            });
        }
        total_group_members = total_group_members.saturating_add(group.sessions.len());
    }
    if total_group_members > snapshot.sessions.len() {
        return Err(SnapshotError::ListTooLong {
            kind: "session group members",
            len: total_group_members,
            max: snapshot.sessions.len(),
        });
    }
    for window in &snapshot.windows {
        let max_last = window.panes.len().saturating_sub(1);
        if window.last_panes.len() > max_last {
            return Err(SnapshotError::ListTooLong {
                kind: "window last panes",
                len: window.last_panes.len(),
                max: max_last,
            });
        }
        if window.z_order.len() != window.panes.len() {
            return Err(SnapshotError::WindowZOrderInvalid { window: window.id });
        }
    }
    for session in &snapshot.sessions {
        let max_last = session.links.len().saturating_sub(1);
        if session.last_indices.len() > max_last {
            return Err(SnapshotError::ListTooLong {
                kind: "session last windows",
                len: session.last_indices.len(),
                max: max_last,
            });
        }
    }
    Ok(())
}

fn check_snap_name(kind: &'static str, name: &[u8]) -> Result<(), SnapshotError> {
    if name.len() > NAME_BYTES_MAX {
        return Err(SnapshotError::NameTooLong {
            kind,
            len: name.len(),
            max: NAME_BYTES_MAX,
        });
    }
    Ok(())
}

fn check_all_windows_linked(state: &State) -> Result<(), SnapshotError> {
    for (_, window) in state.windows.iter_live() {
        if window.link_count == 0 {
            return Err(SnapshotError::WindowHasNoLinks { window: window.id });
        }
    }
    Ok(())
}

fn assign_pane_window_slots(state: &mut State, first: PaneSlot, window_slot: WindowSlot) {
    let mut cursor = Some(first);
    while let Some(pane_slot) = cursor {
        let pane = state.pane_record_mut(pane_slot);
        pane.window = window_slot;
        cursor = pane.next_in_window;
    }
}

fn resolve_last_panes(
    window: WindowId,
    active_pane: PaneSlot,
    last_panes: &[PaneId],
    pane_slots: &BTreeMap<PaneId, PaneSlot>,
) -> Result<Vec<PaneSlot>, SnapshotError> {
    let max_last = pane_slots.len().saturating_sub(1);
    if last_panes.len() > max_last {
        return Err(SnapshotError::ListTooLong {
            kind: "window last panes",
            len: last_panes.len(),
            max: max_last,
        });
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(last_panes.len());
    for &pid in last_panes {
        let Some(&slot) = pane_slots.get(&pid) else {
            return Err(SnapshotError::WindowLastPaneInvalid { window, pane: pid });
        };
        if slot == active_pane || !seen.insert(slot) {
            return Err(SnapshotError::WindowLastPaneInvalid { window, pane: pid });
        }
        out.push(slot);
    }
    Ok(out)
}

fn resolve_z_order(
    window: WindowId,
    z_order: &[PaneId],
    pane_slots: &BTreeMap<PaneId, PaneSlot>,
) -> Result<Vec<PaneSlot>, SnapshotError> {
    if z_order.len() != pane_slots.len() {
        return Err(SnapshotError::WindowZOrderInvalid { window });
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(z_order.len());
    for &pid in z_order {
        let Some(&slot) = pane_slots.get(&pid) else {
            return Err(SnapshotError::WindowZOrderInvalid { window });
        };
        if !seen.insert(slot) {
            return Err(SnapshotError::WindowZOrderInvalid { window });
        }
        out.push(slot);
    }
    Ok(out)
}

fn resolve_modal_pane(
    window: WindowId,
    active_pane: PaneSlot,
    modal_pane: Option<PaneId>,
    pane_slots: &BTreeMap<PaneId, PaneSlot>,
) -> Result<Option<PaneSlot>, SnapshotError> {
    let Some(pid) = modal_pane else {
        return Ok(None);
    };
    let Some(&slot) = pane_slots.get(&pid) else {
        return Err(SnapshotError::WindowModalPaneInvalid { window, pane: pid });
    };
    if slot != active_pane {
        return Err(SnapshotError::WindowModalPaneInvalid { window, pane: pid });
    }
    Ok(Some(slot))
}

fn resolve_last_links(
    session: SessionId,
    current_link: LinkSlot,
    last_indices: &[u32],
    link_slots: &BTreeMap<u32, LinkSlot>,
) -> Result<Vec<LinkSlot>, SnapshotError> {
    let max_last = link_slots.len().saturating_sub(1);
    if last_indices.len() > max_last {
        return Err(SnapshotError::ListTooLong {
            kind: "session last windows",
            len: last_indices.len(),
            max: max_last,
        });
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(last_indices.len());
    for &index in last_indices {
        let Some(&slot) = link_slots.get(&index) else {
            return Err(SnapshotError::SessionLastLinkInvalid { session, index });
        };
        if slot == current_link || !seen.insert(slot) {
            return Err(SnapshotError::SessionLastLinkInvalid { session, index });
        }
        out.push(slot);
    }
    Ok(out)
}
