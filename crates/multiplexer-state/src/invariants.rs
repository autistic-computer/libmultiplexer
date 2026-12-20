use std::{collections::BTreeSet, error::Error, fmt};

use multiplexer_layout::{LayoutInvariantError, PaneKey};

use crate::{
    ids::{
        ClientId, LinkSlot, PaneId, PaneSlot, SessionGroupSlot, SessionId, SessionSlot, WindowId,
        WindowSlot,
    },
    limits::{NAME_BYTES_MAX, PANE_BASE_INDEX_MAX, WINDOW_INDEX_MAX, is_valid_dimensions},
    state::{PaneRect, SessionRecord, State, WindowRecord},
};

/// Internal consistency violation reported by [`State::check_invariants`].
///
/// Each variant identifies one broken invariant across slab free lists, sorted
/// session and group orders, monotonic unique ids, name and dimension bounds,
/// session-group link equality, attached layouts, clients, the marked pane, or
/// lookup indexes. `Display` formats the variant with `Debug`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvariantError {
    /// A slab pool free list is corrupt (`pool` names the pool).
    PoolFreeListCorrupt {
        pool: &'static str,
    },
    SessionOrderCountMismatch {
        expected: u32,
        actual: usize,
    },
    SessionSlotDead {
        slot: u32,
    },
    /// Sessions are not strictly sorted by name bytes.
    SessionOrderNotSorted {
        previous: Vec<u8>,
        current: Vec<u8>,
    },
    DuplicateSessionId {
        id: SessionId,
    },
    SessionIdNotMonotonic {
        id: SessionId,
        next: u32,
    },
    SessionNameTooLong {
        session: SessionId,
        len: usize,
        max: usize,
    },
    SessionGroupLinkInvalid {
        session: SessionId,
    },
    SessionGroupOrderCountMismatch {
        expected: u32,
        actual: usize,
    },
    SessionGroupSlotDead {
        slot: u32,
    },
    /// Session groups are not strictly sorted by name bytes.
    SessionGroupOrderNotSorted {
        previous: Vec<u8>,
        current: Vec<u8>,
    },
    SessionGroupNameTooLong {
        len: usize,
        max: usize,
    },
    SessionGroupEmpty {
        name: Vec<u8>,
    },
    SessionGroupMemberInvalid {
        name: Vec<u8>,
    },
    SessionGroupLinksMismatch {
        name: Vec<u8>,
    },
    SessionHasNoLinks {
        session: SessionId,
    },
    SessionLinkCountMismatch {
        session: SessionId,
        expected: u32,
        actual: u32,
    },
    LinkIndexOutOfRange {
        session: SessionId,
        index: u32,
        max: u32,
    },
    SessionLinksNotOrdered {
        session: SessionId,
        previous: u32,
        current: u32,
    },
    SessionCurrentLinkInvalid {
        session: SessionId,
    },
    SessionLastLinkContainsCurrent {
        session: SessionId,
    },
    SessionLastLinkInvalid {
        session: SessionId,
    },
    LinkTargetWindowDead {
        session: SessionId,
        index: u32,
    },
    LinkSessionMismatch {
        session: SessionId,
        index: u32,
    },
    /// A doubly-linked link list is broken (`"session"` or `"window"`).
    LinkListCorrupt {
        context: &'static str,
    },
    OrphanLinks {
        expected: u32,
        actual: u32,
    },
    WindowHasNoLinks {
        window: WindowId,
    },
    WindowLinkCountMismatch {
        window: WindowId,
        expected: u32,
        actual: u32,
    },
    WindowLinkMismatch {
        window: WindowId,
    },
    DuplicateWindowId {
        id: WindowId,
    },
    WindowIdNotMonotonic {
        id: WindowId,
        next: u32,
    },
    WindowNameTooLong {
        window: WindowId,
        len: usize,
        max: usize,
    },
    WindowSizeInvalid {
        window: WindowId,
        width: u32,
        height: u32,
    },
    WindowPaneBaseIndexOutOfRange {
        window: WindowId,
        value: u32,
        max: u32,
    },
    WindowHasNoPanes {
        window: WindowId,
    },
    WindowPaneCountMismatch {
        window: WindowId,
        expected: u32,
        actual: u32,
    },
    WindowPaneLimitExceeded {
        window: WindowId,
        count: u32,
        max: u32,
    },
    WindowActivePaneInvalid {
        window: WindowId,
    },
    WindowLastPaneInvalid {
        window: WindowId,
    },
    WindowZOrderInvalid {
        window: WindowId,
    },
    /// A window's modal pane is not its active pane.
    WindowModalPaneInvalid {
        window: WindowId,
    },
    WindowLayoutInvalid {
        window: WindowId,
        error: LayoutInvariantError,
    },
    WindowLayoutSizeMismatch {
        window: WindowId,
    },
    /// A pane is missing from its window's layout or its `raw` rect differs.
    WindowLayoutPaneMismatch {
        window: WindowId,
        pane: PaneId,
    },
    DeadWindowHasLayout {
        slot: u32,
    },
    PaneListCorrupt {
        window: WindowId,
    },
    PaneWindowMismatch {
        window: WindowId,
        pane: PaneId,
    },
    DuplicatePaneId {
        id: PaneId,
    },
    PaneIdNotMonotonic {
        id: PaneId,
        next: u32,
    },
    PaneTtyTooLong {
        pane: PaneId,
        len: usize,
        max: usize,
    },
    PaneSizeInvalid {
        window: WindowId,
        pane: PaneId,
        width: u32,
        height: u32,
    },
    OrphanPanes {
        expected: u32,
        actual: u32,
    },
    ClientOrderCountMismatch {
        expected: u32,
        actual: usize,
    },
    ClientSlotDead {
        slot: u32,
    },
    DuplicateClientId {
        id: ClientId,
    },
    ClientIdNotMonotonic {
        id: ClientId,
        next: u32,
    },
    ClientNameTooLong {
        client: ClientId,
        len: usize,
        max: usize,
    },
    ClientTtyTooLong {
        client: ClientId,
        len: usize,
        max: usize,
    },
    ClientSessionDead {
        client: ClientId,
    },
    /// A session's sorted link lookup index disagrees with its link list.
    SessionLinkIndexMismatch {
        session: SessionId,
    },
    WindowIdIndexCorrupt,
    PaneIdIndexCorrupt,
    MarkedStateInvalid,
}

impl fmt::Display for InvariantError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl Error for InvariantError {}

impl State {
    /// Verifies every internal invariant of the multiplexer state.
    ///
    /// Checks all six pool free lists, sorted session and group orders,
    /// monotonic unique ids, name/size/index bounds, session-group link
    /// equality, window link and pane lists, attached layouts (when present),
    /// clients, marked-pane pointers, id lookup indexes, and absence of orphan
    /// links or panes. Call this after every step in tests or harnesses.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_layout::SplitAxis;
    /// use multiplexer_state::{
    ///     DetachMode, Limits, NewSessionSpec, SplitPaneSpec, State,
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
    /// let p0 = state.allocate_pane_id()?;
    /// state.commit_new_session(NewSessionSpec {
    ///     id: s,
    ///     name: b"s0".to_vec(),
    ///     window_id: w,
    ///     window_name: b"w0".to_vec(),
    ///     pane_id: p0,
    ///     pid: 100,
    ///     width: 80,
    ///     height: 24,
    ///     now_ms: 1,
    /// })?;
    /// let p1 = state.allocate_pane_id()?;
    /// state.commit_split_pane(SplitPaneSpec {
    ///     window: w,
    ///     target_pane: p0,
    ///     axis: SplitAxis::LeftRight,
    ///     new_pane: p1,
    ///     pid: 101,
    ///     detach: DetachMode::Select,
    /// })?;
    /// assert_eq!(state.check_invariants(), Ok(()));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the first [`InvariantError`] found if internal state is
    /// inconsistent.
    pub fn check_invariants(&self) -> Result<(), InvariantError> {
        self.check_pool_freelists()?;
        let session_links = self.check_sessions_and_links()?;
        self.check_session_groups()?;
        let (window_links, window_panes) = self.check_windows_and_panes()?;
        self.check_dead_window_layouts()?;
        self.check_clients()?;
        self.check_marked_pane()?;
        self.check_id_indexes()?;
        if session_links != self.links.live_count() {
            return Err(InvariantError::OrphanLinks {
                expected: self.links.live_count(),
                actual: session_links,
            });
        }
        if window_links != self.links.live_count() {
            return Err(InvariantError::OrphanLinks {
                expected: self.links.live_count(),
                actual: window_links,
            });
        }
        if window_panes != self.panes.live_count() {
            return Err(InvariantError::OrphanPanes {
                expected: self.panes.live_count(),
                actual: window_panes,
            });
        }
        Ok(())
    }

    fn check_pool_freelists(&self) -> Result<(), InvariantError> {
        if !self.sessions.validate_freelist() {
            return Err(InvariantError::PoolFreeListCorrupt { pool: "sessions" });
        }
        if !self.session_groups.validate_freelist() {
            return Err(InvariantError::PoolFreeListCorrupt {
                pool: "session_groups",
            });
        }
        if !self.windows.validate_freelist() {
            return Err(InvariantError::PoolFreeListCorrupt { pool: "windows" });
        }
        if !self.links.validate_freelist() {
            return Err(InvariantError::PoolFreeListCorrupt { pool: "links" });
        }
        if !self.panes.validate_freelist() {
            return Err(InvariantError::PoolFreeListCorrupt { pool: "panes" });
        }
        if !self.clients.validate_freelist() {
            return Err(InvariantError::PoolFreeListCorrupt { pool: "clients" });
        }
        Ok(())
    }

    fn check_sessions_and_links(&self) -> Result<u32, InvariantError> {
        if self.session_order.len() != self.sessions.live_count() as usize {
            return Err(InvariantError::SessionOrderCountMismatch {
                expected: self.sessions.live_count(),
                actual: self.session_order.len(),
            });
        }
        let mut seen_ids = BTreeSet::new();
        let mut previous_name: Option<&[u8]> = None;
        let mut total_links = 0_u32;
        for &session_slot in &self.session_order {
            let Some(session) = self.sessions.get(session_slot.index()) else {
                return Err(InvariantError::SessionSlotDead {
                    slot: session_slot.index(),
                });
            };
            self.check_session_metadata(session_slot, session, &mut seen_ids, &mut previous_name)?;
            total_links += self.check_one_session_links(session_slot)?;
        }
        Ok(total_links)
    }

    fn check_session_metadata<'a>(
        &'a self,
        session_slot: SessionSlot,
        session: &'a SessionRecord,
        seen_ids: &mut BTreeSet<SessionId>,
        previous_name: &mut Option<&'a [u8]>,
    ) -> Result<(), InvariantError> {
        if let Some(next) = self.next_session_id
            && session.id.raw() >= next
        {
            return Err(InvariantError::SessionIdNotMonotonic {
                id: session.id,
                next,
            });
        }
        if !seen_ids.insert(session.id) {
            return Err(InvariantError::DuplicateSessionId { id: session.id });
        }
        if session.name.len() > NAME_BYTES_MAX {
            return Err(InvariantError::SessionNameTooLong {
                session: session.id,
                len: session.name.len(),
                max: NAME_BYTES_MAX,
            });
        }
        if let Some(prev) = *previous_name
            && prev >= session.name.as_slice()
        {
            return Err(InvariantError::SessionOrderNotSorted {
                previous: prev.to_vec(),
                current: session.name.clone(),
            });
        }
        *previous_name = Some(&session.name);
        if let Some(group_slot) = session.group {
            let Some(group) = self.session_groups.get(group_slot.index()) else {
                return Err(InvariantError::SessionGroupLinkInvalid {
                    session: session.id,
                });
            };
            if !group.members.contains(&session_slot) {
                return Err(InvariantError::SessionGroupLinkInvalid {
                    session: session.id,
                });
            }
        }
        Ok(())
    }

    fn check_session_groups(&self) -> Result<(), InvariantError> {
        if self.session_group_order.len() != self.session_groups.live_count() as usize {
            return Err(InvariantError::SessionGroupOrderCountMismatch {
                expected: self.session_groups.live_count(),
                actual: self.session_group_order.len(),
            });
        }
        let mut previous_name: Option<&[u8]> = None;
        for &group_slot in &self.session_group_order {
            let Some(group) = self.session_groups.get(group_slot.index()) else {
                return Err(InvariantError::SessionGroupSlotDead {
                    slot: group_slot.index(),
                });
            };
            if group.name.len() > NAME_BYTES_MAX {
                return Err(InvariantError::SessionGroupNameTooLong {
                    len: group.name.len(),
                    max: NAME_BYTES_MAX,
                });
            }
            if let Some(prev) = previous_name
                && prev >= group.name.as_slice()
            {
                return Err(InvariantError::SessionGroupOrderNotSorted {
                    previous: prev.to_vec(),
                    current: group.name.clone(),
                });
            }
            previous_name = Some(&group.name);
            self.check_one_session_group(group_slot, &group.name, &group.members)?;
        }
        Ok(())
    }

    fn check_one_session_group(
        &self,
        group_slot: SessionGroupSlot,
        name: &[u8],
        members: &[SessionSlot],
    ) -> Result<(), InvariantError> {
        if members.is_empty() {
            return Err(InvariantError::SessionGroupEmpty {
                name: name.to_vec(),
            });
        }
        let mut seen = BTreeSet::new();
        for &member in members {
            if !seen.insert(member) {
                return Err(InvariantError::SessionGroupMemberInvalid {
                    name: name.to_vec(),
                });
            }
            let Some(session) = self.sessions.get(member.index()) else {
                return Err(InvariantError::SessionGroupMemberInvalid {
                    name: name.to_vec(),
                });
            };
            if session.group != Some(group_slot) {
                return Err(InvariantError::SessionGroupMemberInvalid {
                    name: name.to_vec(),
                });
            }
        }
        let first = members[0];
        for &member in &members[1..] {
            if !self.sessions_have_equal_links(first, member) {
                return Err(InvariantError::SessionGroupLinksMismatch {
                    name: name.to_vec(),
                });
            }
        }
        Ok(())
    }

    fn check_one_session_links(&self, session_slot: SessionSlot) -> Result<u32, InvariantError> {
        let session = self.session_record(session_slot);
        if session.link_count == 0 {
            return Err(InvariantError::SessionHasNoLinks {
                session: session.id,
            });
        }
        let mut seen_links = BTreeSet::new();
        let mut previous_slot: Option<LinkSlot> = None;
        let mut previous_index: Option<u32> = None;
        let mut cursor = session.first_link;
        let mut count = 0_u32;
        while let Some(link_slot) = cursor {
            if count >= self.limits.links || !seen_links.insert(link_slot) {
                return Err(InvariantError::LinkListCorrupt { context: "session" });
            }
            let Some(link) = self.links.get(link_slot.index()) else {
                return Err(InvariantError::LinkListCorrupt { context: "session" });
            };
            if link.session != session_slot {
                return Err(InvariantError::LinkSessionMismatch {
                    session: session.id,
                    index: link.index,
                });
            }
            if link.index > WINDOW_INDEX_MAX {
                return Err(InvariantError::LinkIndexOutOfRange {
                    session: session.id,
                    index: link.index,
                    max: WINDOW_INDEX_MAX,
                });
            }
            if link.prev_in_session != previous_slot {
                return Err(InvariantError::LinkListCorrupt { context: "session" });
            }
            if let Some(prev_idx) = previous_index
                && prev_idx >= link.index
            {
                return Err(InvariantError::SessionLinksNotOrdered {
                    session: session.id,
                    previous: prev_idx,
                    current: link.index,
                });
            }
            if self.windows.get(link.window.index()).is_none() {
                return Err(InvariantError::LinkTargetWindowDead {
                    session: session.id,
                    index: link.index,
                });
            }
            previous_slot = Some(link_slot);
            previous_index = Some(link.index);
            cursor = link.next_in_session;
            count += 1;
        }
        if count != session.link_count {
            return Err(InvariantError::SessionLinkCountMismatch {
                session: session.id,
                expected: session.link_count,
                actual: count,
            });
        }
        Self::check_session_link_selection(session, &seen_links)?;
        Ok(count)
    }

    fn check_session_link_selection(
        session: &SessionRecord,
        seen_links: &BTreeSet<LinkSlot>,
    ) -> Result<(), InvariantError> {
        if !seen_links.contains(&session.current_link) {
            return Err(InvariantError::SessionCurrentLinkInvalid {
                session: session.id,
            });
        }
        let mut seen_last = BTreeSet::new();
        for &last_slot in &session.last_links {
            if last_slot == session.current_link {
                return Err(InvariantError::SessionLastLinkContainsCurrent {
                    session: session.id,
                });
            }
            if !seen_links.contains(&last_slot) || !seen_last.insert(last_slot) {
                return Err(InvariantError::SessionLastLinkInvalid {
                    session: session.id,
                });
            }
        }
        Ok(())
    }

    fn check_windows_and_panes(&self) -> Result<(u32, u32), InvariantError> {
        let mut seen_window_ids = BTreeSet::new();
        let mut seen_pane_ids = BTreeSet::new();
        let mut total_links = 0_u32;
        let mut total_panes = 0_u32;
        for (index, window) in self.windows.iter_live() {
            let window_slot = WindowSlot::from_index(index);
            if let Some(next) = self.next_window_id
                && window.id.raw() >= next
            {
                return Err(InvariantError::WindowIdNotMonotonic {
                    id: window.id,
                    next,
                });
            }
            if !seen_window_ids.insert(window.id) {
                return Err(InvariantError::DuplicateWindowId { id: window.id });
            }
            if window.name.len() > NAME_BYTES_MAX {
                return Err(InvariantError::WindowNameTooLong {
                    window: window.id,
                    len: window.name.len(),
                    max: NAME_BYTES_MAX,
                });
            }
            if !is_valid_dimensions(window.width, window.height) {
                return Err(InvariantError::WindowSizeInvalid {
                    window: window.id,
                    width: window.width,
                    height: window.height,
                });
            }
            if window.pane_base_index > PANE_BASE_INDEX_MAX {
                return Err(InvariantError::WindowPaneBaseIndexOutOfRange {
                    window: window.id,
                    value: window.pane_base_index,
                    max: PANE_BASE_INDEX_MAX,
                });
            }
            total_links += self.check_one_window_links(window_slot)?;
            total_panes += self.check_one_window_panes(window_slot, &mut seen_pane_ids)?;
        }
        Ok((total_links, total_panes))
    }

    fn check_one_window_links(&self, window_slot: WindowSlot) -> Result<u32, InvariantError> {
        let window = self.window_record(window_slot);
        if window.link_count == 0 {
            return Err(InvariantError::WindowHasNoLinks { window: window.id });
        }
        let mut previous: Option<LinkSlot> = None;
        let mut cursor = window.first_link;
        let mut count = 0_u32;
        while let Some(link_slot) = cursor {
            if count >= self.limits.links {
                return Err(InvariantError::LinkListCorrupt { context: "window" });
            }
            let Some(link) = self.links.get(link_slot.index()) else {
                return Err(InvariantError::LinkListCorrupt { context: "window" });
            };
            if link.window != window_slot {
                return Err(InvariantError::WindowLinkMismatch { window: window.id });
            }
            if link.prev_in_window != previous {
                return Err(InvariantError::LinkListCorrupt { context: "window" });
            }
            if self.sessions.get(link.session.index()).is_none() {
                return Err(InvariantError::LinkListCorrupt { context: "window" });
            }
            previous = Some(link_slot);
            cursor = link.next_in_window;
            count += 1;
        }
        if count != window.link_count {
            return Err(InvariantError::WindowLinkCountMismatch {
                window: window.id,
                expected: window.link_count,
                actual: count,
            });
        }
        Ok(count)
    }

    fn check_one_window_panes(
        &self,
        window_slot: WindowSlot,
        seen_pane_ids: &mut BTreeSet<PaneId>,
    ) -> Result<u32, InvariantError> {
        let window = self.window_record(window_slot);
        if window.pane_count == 0 {
            return Err(InvariantError::WindowHasNoPanes { window: window.id });
        }
        if window.pane_count > self.limits.panes_per_window {
            return Err(InvariantError::WindowPaneLimitExceeded {
                window: window.id,
                count: window.pane_count,
                max: self.limits.panes_per_window,
            });
        }
        self.check_window_layout(window_slot, window)?;
        let mut window_panes = BTreeSet::new();
        let mut previous: Option<PaneSlot> = None;
        let mut cursor = Some(window.first_pane);
        let mut count = 0_u32;
        while let Some(pane_slot) = cursor {
            if count >= self.limits.panes_per_window || !window_panes.insert(pane_slot) {
                return Err(InvariantError::PaneListCorrupt { window: window.id });
            }
            let next =
                self.check_pane_in_window(window_slot, pane_slot, previous, seen_pane_ids)?;
            previous = Some(pane_slot);
            cursor = next;
            count += 1;
        }
        let layout_count_ok = self
            .window_layout(window_slot)
            .is_none_or(|layout| count == layout.pane_count());
        if count != window.pane_count || !layout_count_ok {
            return Err(InvariantError::WindowPaneCountMismatch {
                window: window.id,
                expected: window.pane_count,
                actual: count,
            });
        }
        check_window_pane_relations(window, &window_panes)?;
        Ok(count)
    }

    fn check_window_layout(
        &self,
        window_slot: WindowSlot,
        window: &WindowRecord,
    ) -> Result<(), InvariantError> {
        let Some(layout) = self.window_layout(window_slot) else {
            return Ok(());
        };
        layout
            .check_invariants()
            .map_err(|error| InvariantError::WindowLayoutInvalid {
                window: window.id,
                error,
            })?;
        if layout.width() != window.width || layout.height() != window.height {
            return Err(InvariantError::WindowLayoutSizeMismatch { window: window.id });
        }
        Ok(())
    }

    fn check_pane_in_window(
        &self,
        window_slot: WindowSlot,
        pane_slot: PaneSlot,
        previous: Option<PaneSlot>,
        seen_pane_ids: &mut BTreeSet<PaneId>,
    ) -> Result<Option<PaneSlot>, InvariantError> {
        let window = self.window_record(window_slot);
        let Some(pane) = self.panes.get(pane_slot.index()) else {
            return Err(InvariantError::PaneListCorrupt { window: window.id });
        };
        if pane.window != window_slot {
            return Err(InvariantError::PaneWindowMismatch {
                window: window.id,
                pane: pane.id,
            });
        }
        if pane.prev_in_window != previous {
            return Err(InvariantError::PaneListCorrupt { window: window.id });
        }
        if let Some(next) = self.next_pane_id
            && pane.id.raw() >= next
        {
            return Err(InvariantError::PaneIdNotMonotonic { id: pane.id, next });
        }
        if !seen_pane_ids.insert(pane.id) {
            return Err(InvariantError::DuplicatePaneId { id: pane.id });
        }
        if pane.tty.len() > NAME_BYTES_MAX {
            return Err(InvariantError::PaneTtyTooLong {
                pane: pane.id,
                len: pane.tty.len(),
                max: NAME_BYTES_MAX,
            });
        }
        if !is_valid_dimensions(pane.raw.width, pane.raw.height) {
            return Err(InvariantError::PaneSizeInvalid {
                window: window.id,
                pane: pane.id,
                width: pane.raw.width,
                height: pane.raw.height,
            });
        }
        if !is_valid_dimensions(pane.full.width, pane.full.height) {
            return Err(InvariantError::PaneSizeInvalid {
                window: window.id,
                pane: pane.id,
                width: pane.full.width,
                height: pane.full.height,
            });
        }
        if let Some(layout) = self.window_layout(window_slot) {
            let Some(rect) = layout.pane_signed_rect(PaneKey::new(pane.id.raw())) else {
                return Err(InvariantError::WindowLayoutPaneMismatch {
                    window: window.id,
                    pane: pane.id,
                });
            };
            let expected = PaneRect {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            };
            if expected != pane.raw {
                return Err(InvariantError::WindowLayoutPaneMismatch {
                    window: window.id,
                    pane: pane.id,
                });
            }
        }
        Ok(pane.next_in_window)
    }

    fn check_dead_window_layouts(&self) -> Result<(), InvariantError> {
        for (index, layout) in self.window_layouts.iter().enumerate() {
            let slot = u32::try_from(index).expect("window layout index fits in u32");
            if layout.is_some() && self.windows.get(slot).is_none() {
                return Err(InvariantError::DeadWindowHasLayout { slot });
            }
        }
        Ok(())
    }

    fn check_id_indexes(&self) -> Result<(), InvariantError> {
        for &session_slot in &self.session_order {
            let session = self.session_record(session_slot);
            let mut cursor = session.first_link;
            let mut pos = 0_usize;
            while let Some(link_slot) = cursor {
                let link = self.link_record(link_slot);
                if session.link_index.get(pos) != Some(&(link.index, link_slot)) {
                    return Err(InvariantError::SessionLinkIndexMismatch {
                        session: session.id,
                    });
                }
                pos += 1;
                cursor = link.next_in_session;
            }
            if pos != session.link_index.len() {
                return Err(InvariantError::SessionLinkIndexMismatch {
                    session: session.id,
                });
            }
        }
        if self.window_id_index.len() != self.windows.live_count() as usize {
            return Err(InvariantError::WindowIdIndexCorrupt);
        }
        let mut prev_win: Option<WindowId> = None;
        for &(id, slot) in &self.window_id_index {
            if prev_win.is_some_and(|prev| prev >= id) {
                return Err(InvariantError::WindowIdIndexCorrupt);
            }
            let Some(record) = self.windows.get(slot.index()) else {
                return Err(InvariantError::WindowIdIndexCorrupt);
            };
            if record.id != id {
                return Err(InvariantError::WindowIdIndexCorrupt);
            }
            prev_win = Some(id);
        }
        if self.pane_id_index.len() != self.panes.live_count() as usize {
            return Err(InvariantError::PaneIdIndexCorrupt);
        }
        let mut prev_pane: Option<PaneId> = None;
        for &(id, slot) in &self.pane_id_index {
            if prev_pane.is_some_and(|prev| prev >= id) {
                return Err(InvariantError::PaneIdIndexCorrupt);
            }
            let Some(record) = self.panes.get(slot.index()) else {
                return Err(InvariantError::PaneIdIndexCorrupt);
            };
            if record.id != id {
                return Err(InvariantError::PaneIdIndexCorrupt);
            }
            prev_pane = Some(id);
        }
        Ok(())
    }

    fn check_clients(&self) -> Result<(), InvariantError> {
        if self.client_order.len() != self.clients.live_count() as usize {
            return Err(InvariantError::ClientOrderCountMismatch {
                expected: self.clients.live_count(),
                actual: self.client_order.len(),
            });
        }
        let mut seen_ids = BTreeSet::new();
        for &client_slot in &self.client_order {
            let Some(client) = self.clients.get(client_slot.index()) else {
                return Err(InvariantError::ClientSlotDead {
                    slot: client_slot.index(),
                });
            };
            if let Some(next) = self.next_client_id
                && client.id.raw() >= next
            {
                return Err(InvariantError::ClientIdNotMonotonic {
                    id: client.id,
                    next,
                });
            }
            if !seen_ids.insert(client.id) {
                return Err(InvariantError::DuplicateClientId { id: client.id });
            }
            if client.name.len() > NAME_BYTES_MAX {
                return Err(InvariantError::ClientNameTooLong {
                    client: client.id,
                    len: client.name.len(),
                    max: NAME_BYTES_MAX,
                });
            }
            if client.tty.len() > NAME_BYTES_MAX {
                return Err(InvariantError::ClientTtyTooLong {
                    client: client.id,
                    len: client.tty.len(),
                    max: NAME_BYTES_MAX,
                });
            }
            if let Some(session_slot) = client.session
                && self.sessions.get(session_slot.index()).is_none()
            {
                return Err(InvariantError::ClientSessionDead { client: client.id });
            }
        }
        Ok(())
    }

    fn check_marked_pane(&self) -> Result<(), InvariantError> {
        let Some(mark) = self.marked else {
            return Ok(());
        };
        if self.sessions.get(mark.session.index()).is_none() {
            return Err(InvariantError::MarkedStateInvalid);
        }
        let Some(link) = self.links.get(mark.link.index()) else {
            return Err(InvariantError::MarkedStateInvalid);
        };
        if link.session != mark.session || link.window != mark.window {
            return Err(InvariantError::MarkedStateInvalid);
        }
        if self.windows.get(mark.window.index()).is_none() {
            return Err(InvariantError::MarkedStateInvalid);
        }
        let Some(pane) = self.panes.get(mark.pane.index()) else {
            return Err(InvariantError::MarkedStateInvalid);
        };
        if pane.window != mark.window {
            return Err(InvariantError::MarkedStateInvalid);
        }
        Ok(())
    }
}

fn check_window_pane_relations(
    window: &WindowRecord,
    window_panes: &BTreeSet<PaneSlot>,
) -> Result<(), InvariantError> {
    if !window_panes.contains(&window.active_pane) {
        return Err(InvariantError::WindowActivePaneInvalid { window: window.id });
    }
    let mut seen_last = BTreeSet::new();
    for &pane_slot in &window.last_panes {
        if pane_slot == window.active_pane
            || !window_panes.contains(&pane_slot)
            || !seen_last.insert(pane_slot)
        {
            return Err(InvariantError::WindowLastPaneInvalid { window: window.id });
        }
    }
    if window.z_order.len() != window_panes.len() {
        return Err(InvariantError::WindowZOrderInvalid { window: window.id });
    }
    let mut seen_z = BTreeSet::new();
    for &pane_slot in &window.z_order {
        if !window_panes.contains(&pane_slot) || !seen_z.insert(pane_slot) {
            return Err(InvariantError::WindowZOrderInvalid { window: window.id });
        }
    }
    if let Some(modal) = window.modal_pane
        && modal != window.active_pane
    {
        return Err(InvariantError::WindowModalPaneInvalid { window: window.id });
    }
    Ok(())
}
