use std::num::NonZeroU32;

use crate::{
    CellSpec, LAYOUT_DEPTH_MAX, LayoutError, LayoutInvariantError, PANE_SIZE_MIN, PaneKey, Rect,
    SignedRect, SplitAxis, StatusRow, WINDOW_PANES_MAX, WINDOW_SIZE_MAX,
    floating::floating_rect_valid,
};

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());

pub(crate) const CELLS_MAX: u32 = 8_192;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct CellId(NonZeroU32);

const _: () = assert!(size_of::<Option<CellId>>() == 4);

impl CellId {
    pub(crate) fn index(self) -> usize {
        usize::try_from(self.0.get() - 1).expect("cell index fits usize")
    }

    fn from_index(index: usize) -> Option<Self> {
        let raw = u32::try_from(index.checked_add(1)?).ok()?;
        NonZeroU32::new(raw).map(Self)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Minimum {
    pub(crate) scrollbar: u32,
    pub(crate) status_row: StatusRow,
}

impl Minimum {
    pub(crate) const fn width(self) -> u32 {
        PANE_SIZE_MIN.saturating_add(self.scrollbar)
    }

    pub(crate) const fn height(on_status_edge: bool) -> u32 {
        if on_status_edge {
            PANE_SIZE_MIN + 1
        } else {
            PANE_SIZE_MIN
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CellData {
    Pane {
        pane: PaneKey,
        floating: bool,
    },
    Node {
        axis: SplitAxis,
        first_child: Option<CellId>,
        last_child: Option<CellId>,
    },
    Free {
        next_free: Option<CellId>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cell {
    pub(crate) data: CellData,
    pub(crate) sx: u32,
    pub(crate) sy: u32,
    pub(crate) parent: Option<CellId>,
    pub(crate) prev_sibling: Option<CellId>,
    pub(crate) next_sibling: Option<CellId>,
}

const _: () = assert!(size_of::<Cell>() <= 32);

impl Cell {
    pub(crate) const fn extent(self, axis: SplitAxis) -> u32 {
        match axis {
            SplitAxis::LeftRight => self.sx,
            SplitAxis::TopBottom => self.sy,
        }
    }

    pub(crate) fn set_extent(&mut self, axis: SplitAxis, value: u32) {
        match axis {
            SplitAxis::LeftRight => self.sx = value,
            SplitAxis::TopBottom => self.sy = value,
        }
    }

    pub(crate) const fn is_pane(self) -> bool {
        matches!(self.data, CellData::Pane { .. })
    }

    pub(crate) const fn is_tiled_pane(self) -> bool {
        matches!(
            self.data,
            CellData::Pane {
                floating: false,
                ..
            }
        )
    }

    pub(crate) const fn is_floating_pane(self) -> bool {
        matches!(self.data, CellData::Pane { floating: true, .. })
    }

    pub(crate) const fn node_axis(self) -> Option<SplitAxis> {
        match self.data {
            CellData::Node { axis, .. } => Some(axis),
            CellData::Pane { .. } | CellData::Free { .. } => None,
        }
    }

    pub(crate) const fn first_child(self) -> Option<CellId> {
        match self.data {
            CellData::Node { first_child, .. } => first_child,
            CellData::Pane { .. } | CellData::Free { .. } => None,
        }
    }

    pub(crate) const fn last_child(self) -> Option<CellId> {
        match self.data {
            CellData::Node { last_child, .. } => last_child,
            CellData::Pane { .. } | CellData::Free { .. } => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Tree {
    cells: Vec<Cell>,
    offsets: Vec<(i32, i32)>,
    saved_floating: Vec<Option<SignedRect>>,
    pub(crate) root: CellId,
    free_head: Option<CellId>,
    live_count: u32,
    pub(crate) has_empty_split: bool,
    pub(crate) has_floating: bool,
    pub(crate) unassigned_pane: Option<PaneKey>,
}

impl PartialEq for Tree {
    fn eq(&self, other: &Self) -> bool {
        let mut stack = vec![(self.root, other.root)];
        while let Some((left_id, right_id)) = stack.pop() {
            let left = self.cell(left_id);
            let right = other.cell(right_id);
            if left.sx != right.sx || left.sy != right.sy {
                return false;
            }
            match (left.data, right.data) {
                (
                    CellData::Pane {
                        pane: a,
                        floating: af,
                    },
                    CellData::Pane {
                        pane: b,
                        floating: bf,
                    },
                ) => {
                    if a != b
                        || af != bf
                        || self.saved_floating(left_id) != other.saved_floating(right_id)
                        || (af && self.offset(left_id) != other.offset(right_id))
                    {
                        return false;
                    }
                }
                (
                    CellData::Node {
                        axis: left_axis,
                        first_child: mut left_child,
                        ..
                    },
                    CellData::Node {
                        axis: right_axis,
                        first_child: mut right_child,
                        ..
                    },
                ) => {
                    if left_axis != right_axis {
                        return false;
                    }
                    loop {
                        match (left_child, right_child) {
                            (Some(lc), Some(rc)) => {
                                stack.push((lc, rc));
                                left_child = self.cell(lc).next_sibling;
                                right_child = other.cell(rc).next_sibling;
                            }
                            (None, None) => break,
                            _ => return false,
                        }
                    }
                }
                _ => return false,
            }
        }
        true
    }
}

impl Eq for Tree {}

impl Tree {
    pub(crate) fn new_single(pane: PaneKey, sx: u32, sy: u32) -> Self {
        let cell = Cell {
            data: CellData::Pane {
                pane,
                floating: false,
            },
            sx,
            sy,
            parent: None,
            prev_sibling: None,
            next_sibling: None,
        };
        let root = CellId::from_index(0).expect("index 0 produces NonZeroU32 1");
        Self {
            cells: vec![cell],
            offsets: vec![(0, 0)],
            saved_floating: vec![None],
            root,
            free_head: None,
            live_count: 1,
            has_empty_split: false,
            has_floating: false,
            unassigned_pane: None,
        }
    }

    pub(crate) fn new_single_floating(pane: PaneKey, rect: SignedRect) -> Self {
        let cell = Cell {
            data: CellData::Pane {
                pane,
                floating: true,
            },
            sx: rect.width,
            sy: rect.height,
            parent: None,
            prev_sibling: None,
            next_sibling: None,
        };
        let root = CellId::from_index(0).expect("index 0 produces NonZeroU32 1");
        Self {
            cells: vec![cell],
            offsets: vec![(rect.x, rect.y)],
            saved_floating: vec![None],
            root,
            free_head: None,
            live_count: 1,
            has_empty_split: false,
            has_floating: true,
            unassigned_pane: None,
        }
    }

    pub(crate) fn new_root_node(axis: SplitAxis, sx: u32, sy: u32) -> Self {
        let cell = Cell {
            data: CellData::Node {
                axis,
                first_child: None,
                last_child: None,
            },
            sx,
            sy,
            parent: None,
            prev_sibling: None,
            next_sibling: None,
        };
        let root = CellId::from_index(0).expect("index 0 produces NonZeroU32 1");
        Self {
            cells: vec![cell],
            offsets: vec![(0, 0)],
            saved_floating: vec![None],
            root,
            free_head: None,
            live_count: 1,
            has_empty_split: false,
            has_floating: false,
            unassigned_pane: None,
        }
    }

    pub(crate) fn cell(&self, id: CellId) -> Cell {
        self.cells[id.index()]
    }

    pub(crate) fn cell_mut(&mut self, id: CellId) -> &mut Cell {
        &mut self.cells[id.index()]
    }

    pub(crate) fn offset(&self, id: CellId) -> (i32, i32) {
        self.offsets[id.index()]
    }

    pub(crate) fn set_offset(&mut self, id: CellId, x: i32, y: i32) {
        self.offsets[id.index()] = (x, y);
    }

    pub(crate) fn set_cell_rect(&mut self, id: CellId, rect: SignedRect) {
        let idx = id.index();
        self.cells[idx].sx = rect.width;
        self.cells[idx].sy = rect.height;
        self.offsets[idx] = (rect.x, rect.y);
    }

    pub(crate) fn cell_signed_rect(&self, id: CellId) -> SignedRect {
        let cell = self.cell(id);
        let (x, y) = self.offset(id);
        SignedRect {
            x,
            y,
            width: cell.sx,
            height: cell.sy,
        }
    }

    pub(crate) fn saved_floating(&self, id: CellId) -> Option<SignedRect> {
        self.saved_floating[id.index()]
    }

    pub(crate) fn set_saved_floating(&mut self, id: CellId, rect: Option<SignedRect>) {
        self.saved_floating[id.index()] = rect;
    }

    pub(crate) fn set_floating(&mut self, id: CellId, floating: bool) {
        if let CellData::Pane {
            floating: ref mut flag,
            ..
        } = self.cells[id.index()].data
        {
            *flag = floating;
        }
        if floating {
            self.has_floating = true;
        } else {
            self.recompute_flags();
        }
    }

    pub(crate) fn has_spare_cells(&self, needed: u32) -> bool {
        self.live_count
            .checked_add(needed)
            .is_some_and(|total| total <= CELLS_MAX)
    }

    pub(crate) fn any_cell_exceeds_maximum(&self) -> bool {
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            let cell = self.cell(id);
            if cell.sx > WINDOW_SIZE_MAX || cell.sy > WINDOW_SIZE_MAX {
                return true;
            }
            if let CellData::Node { first_child, .. } = cell.data {
                let mut child = first_child;
                while let Some(cid) = child {
                    stack.push(cid);
                    child = self.cell(cid).next_sibling;
                }
            }
        }
        false
    }

    pub(crate) fn alloc_pane(
        &mut self,
        pane: PaneKey,
        sx: u32,
        sy: u32,
    ) -> Result<CellId, LayoutError> {
        self.alloc_cell(
            Cell {
                data: CellData::Pane {
                    pane,
                    floating: false,
                },
                sx,
                sy,
                parent: None,
                prev_sibling: None,
                next_sibling: None,
            },
            (0, 0),
            None,
        )
    }

    pub(crate) fn alloc_floating_pane(
        &mut self,
        pane: PaneKey,
        rect: SignedRect,
    ) -> Result<CellId, LayoutError> {
        let id = self.alloc_cell(
            Cell {
                data: CellData::Pane {
                    pane,
                    floating: true,
                },
                sx: rect.width,
                sy: rect.height,
                parent: None,
                prev_sibling: None,
                next_sibling: None,
            },
            (rect.x, rect.y),
            None,
        )?;
        self.has_floating = true;
        Ok(id)
    }

    pub(crate) fn alloc_node(
        &mut self,
        axis: SplitAxis,
        sx: u32,
        sy: u32,
    ) -> Result<CellId, LayoutError> {
        self.alloc_cell(
            Cell {
                data: CellData::Node {
                    axis,
                    first_child: None,
                    last_child: None,
                },
                sx,
                sy,
                parent: None,
                prev_sibling: None,
                next_sibling: None,
            },
            (0, 0),
            None,
        )
    }

    fn alloc_cell(
        &mut self,
        cell: Cell,
        offset: (i32, i32),
        saved_fg: Option<SignedRect>,
    ) -> Result<CellId, LayoutError> {
        if self.live_count >= CELLS_MAX {
            return Err(LayoutError::PaneLimit);
        }
        if let Some(id) = self.free_head {
            let idx = id.index();
            let next = match self.cells[idx].data {
                CellData::Free { next_free } => next_free,
                CellData::Pane { .. } | CellData::Node { .. } => {
                    unreachable!("free list entry must be Free")
                }
            };
            self.free_head = next;
            self.cells[idx] = cell;
            self.offsets[idx] = offset;
            self.saved_floating[idx] = saved_fg;
            self.live_count += 1;
            return Ok(id);
        }
        let id = CellId::from_index(self.cells.len()).ok_or(LayoutError::PaneLimit)?;
        self.cells.push(cell);
        self.offsets.push(offset);
        self.saved_floating.push(saved_fg);
        self.live_count += 1;
        Ok(id)
    }

    pub(crate) fn free_single(&mut self, id: CellId) {
        let idx = id.index();
        let next_free = self.free_head;
        self.cells[idx] = Cell {
            data: CellData::Free { next_free },
            sx: 0,
            sy: 0,
            parent: None,
            prev_sibling: None,
            next_sibling: None,
        };
        self.offsets[idx] = (0, 0);
        self.saved_floating[idx] = None;
        self.free_head = Some(id);
        self.live_count -= 1;
    }

    pub(crate) fn append_child(&mut self, parent: CellId, child: CellId) {
        let old_last = self.cell(parent).last_child();
        self.cell_mut(child).parent = Some(parent);
        self.cell_mut(child).prev_sibling = old_last;
        self.cell_mut(child).next_sibling = None;
        if let Some(prev) = old_last {
            self.cell_mut(prev).next_sibling = Some(child);
        }
        let CellData::Node {
            first_child,
            last_child,
            ..
        } = &mut self.cell_mut(parent).data
        else {
            unreachable!("append_child parent must be Node");
        };
        if first_child.is_none() {
            *first_child = Some(child);
        }
        *last_child = Some(child);
    }

    pub(crate) fn prepend_child(&mut self, parent: CellId, child: CellId) {
        let old_first = self.cell(parent).first_child();
        self.cell_mut(child).parent = Some(parent);
        self.cell_mut(child).prev_sibling = None;
        self.cell_mut(child).next_sibling = old_first;
        if let Some(next) = old_first {
            self.cell_mut(next).prev_sibling = Some(child);
        }
        let CellData::Node {
            first_child,
            last_child,
            ..
        } = &mut self.cell_mut(parent).data
        else {
            unreachable!("prepend_child parent must be Node");
        };
        *first_child = Some(child);
        if last_child.is_none() {
            *last_child = Some(child);
        }
    }

    pub(crate) fn insert_before(&mut self, sibling: CellId, child: CellId) {
        let parent = self
            .cell(sibling)
            .parent
            .expect("insert_before sibling must have parent");
        let prev = self.cell(sibling).prev_sibling;
        self.cell_mut(child).parent = Some(parent);
        self.cell_mut(child).prev_sibling = prev;
        self.cell_mut(child).next_sibling = Some(sibling);
        self.cell_mut(sibling).prev_sibling = Some(child);
        if let Some(prev_id) = prev {
            self.cell_mut(prev_id).next_sibling = Some(child);
        } else {
            let CellData::Node { first_child, .. } = &mut self.cell_mut(parent).data else {
                unreachable!("parent must be Node");
            };
            *first_child = Some(child);
        }
    }

    pub(crate) fn insert_after(&mut self, sibling: CellId, child: CellId) {
        let parent = self
            .cell(sibling)
            .parent
            .expect("insert_after sibling must have parent");
        let next = self.cell(sibling).next_sibling;
        self.cell_mut(child).parent = Some(parent);
        self.cell_mut(child).prev_sibling = Some(sibling);
        self.cell_mut(child).next_sibling = next;
        self.cell_mut(sibling).next_sibling = Some(child);
        if let Some(next_id) = next {
            self.cell_mut(next_id).prev_sibling = Some(child);
        } else {
            let CellData::Node { last_child, .. } = &mut self.cell_mut(parent).data else {
                unreachable!("parent must be Node");
            };
            *last_child = Some(child);
        }
    }

    pub(crate) fn detach_child(&mut self, child: CellId) {
        let parent = self
            .cell(child)
            .parent
            .expect("detach_child target must have parent");
        let prev = self.cell(child).prev_sibling;
        let next = self.cell(child).next_sibling;
        if let Some(prev_id) = prev {
            self.cell_mut(prev_id).next_sibling = next;
        } else {
            let CellData::Node { first_child, .. } = &mut self.cell_mut(parent).data else {
                unreachable!("parent must be Node");
            };
            *first_child = next;
        }
        if let Some(next_id) = next {
            self.cell_mut(next_id).prev_sibling = prev;
        } else {
            let CellData::Node { last_child, .. } = &mut self.cell_mut(parent).data else {
                unreachable!("parent must be Node");
            };
            *last_child = prev;
        }
        self.cell_mut(child).parent = None;
        self.cell_mut(child).prev_sibling = None;
        self.cell_mut(child).next_sibling = None;
    }

    pub(crate) fn replace_child(&mut self, old: CellId, replacement: CellId) {
        let parent = self.cell(old).parent;
        let prev = self.cell(old).prev_sibling;
        let next = self.cell(old).next_sibling;
        self.cell_mut(replacement).parent = parent;
        self.cell_mut(replacement).prev_sibling = prev;
        self.cell_mut(replacement).next_sibling = next;
        if let Some(parent_id) = parent {
            if let Some(prev_id) = prev {
                self.cell_mut(prev_id).next_sibling = Some(replacement);
            } else {
                let CellData::Node { first_child, .. } = &mut self.cell_mut(parent_id).data else {
                    unreachable!("parent must be Node");
                };
                *first_child = Some(replacement);
            }
            if let Some(next_id) = next {
                self.cell_mut(next_id).prev_sibling = Some(replacement);
            } else {
                let CellData::Node { last_child, .. } = &mut self.cell_mut(parent_id).data else {
                    unreachable!("parent must be Node");
                };
                *last_child = Some(replacement);
            }
        } else {
            self.root = replacement;
        }
        self.cell_mut(old).parent = None;
        self.cell_mut(old).prev_sibling = None;
        self.cell_mut(old).next_sibling = None;
    }

    pub(crate) fn replace_with_node(
        &mut self,
        target: CellId,
        axis: SplitAxis,
    ) -> Result<CellId, LayoutError> {
        let old = self.cell(target);
        let old_off = self.offset(target);
        let wrapper = self.alloc_node(axis, old.sx, old.sy)?;
        self.set_offset(wrapper, old_off.0, old_off.1);
        self.replace_child(target, wrapper);
        self.append_child(wrapper, target);
        Ok(wrapper)
    }

    pub(crate) fn has_tiled(&self, start: CellId) -> bool {
        if !self.has_empty_split && !self.has_floating {
            return true;
        }
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            match self.cell(id).data {
                CellData::Pane { floating, .. } => {
                    if !floating {
                        return true;
                    }
                }
                CellData::Node { first_child, .. } => {
                    let mut child = first_child;
                    while let Some(cid) = child {
                        stack.push(cid);
                        child = self.cell(cid).next_sibling;
                    }
                }
                CellData::Free { .. } => unreachable!("walked into Free cell"),
            }
        }
        false
    }

    pub(crate) fn recompute_flags(&mut self) {
        let mut empty = false;
        let mut floating = false;
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            match self.cell(id).data {
                CellData::Pane {
                    floating: is_float, ..
                } => {
                    if is_float {
                        floating = true;
                    }
                }
                CellData::Node { first_child, .. } => {
                    if first_child.is_none() {
                        empty = true;
                    } else {
                        let mut child = first_child;
                        while let Some(cid) = child {
                            stack.push(cid);
                            child = self.cell(cid).next_sibling;
                        }
                    }
                }
                CellData::Free { .. } => unreachable!("walked into Free cell"),
            }
        }
        self.has_empty_split = empty;
        self.has_floating = floating;
    }

    pub(crate) fn fix_offsets(&mut self) {
        if self.cell(self.root).is_floating_pane() {
            return;
        }
        self.set_offset(self.root, 0, 0);
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            let Some(axis) = self.cell(id).node_axis() else {
                continue;
            };
            let (base_x, base_y) = self.offset(id);
            let mut cur_x = base_x;
            let mut cur_y = base_y;
            let children = self.tiled_children(id);
            for cid in children {
                self.set_offset(cid, cur_x, cur_y);
                let c = self.cell(cid);
                if c.node_axis().is_some() {
                    stack.push(cid);
                }
                match axis {
                    SplitAxis::LeftRight => {
                        let step = i32::from_ne_bytes(c.sx.wrapping_add(1).to_ne_bytes());
                        cur_x = cur_x.wrapping_add(step);
                    }
                    SplitAxis::TopBottom => {
                        let step = i32::from_ne_bytes(c.sy.wrapping_add(1).to_ne_bytes());
                        cur_y = cur_y.wrapping_add(step);
                    }
                }
            }
        }
    }

    pub(crate) fn find_pane(&self, target: PaneKey) -> Option<CellId> {
        for (idx, cell) in self.cells.iter().enumerate() {
            if let CellData::Pane { pane, .. } = cell.data
                && pane == target
            {
                return CellId::from_index(idx);
            }
        }
        None
    }

    pub(crate) fn is_pane_floating(&self, target: PaneKey) -> bool {
        if !self.has_floating {
            return false;
        }
        self.find_pane(target)
            .is_some_and(|id| self.cell(id).is_floating_pane())
    }

    pub(crate) fn depth_of(&self, mut id: CellId) -> usize {
        let mut depth = 1;
        while let Some(parent) = self.cell(id).parent {
            depth += 1;
            id = parent;
            assert!(
                depth <= LAYOUT_DEPTH_MAX + 2,
                "tree parent chain exceeded depth bound: {depth}"
            );
        }
        depth
    }

    pub(crate) fn max_depth(&self) -> usize {
        let mut max_seen = 0;
        let mut stack = vec![(self.root, 1_usize)];
        while let Some((id, depth)) = stack.pop() {
            if depth > max_seen {
                max_seen = depth;
            }
            if let CellData::Node { first_child, .. } = self.cell(id).data {
                let mut child = first_child;
                while let Some(cid) = child {
                    stack.push((cid, depth + 1));
                    child = self.cell(cid).next_sibling;
                }
            }
        }
        max_seen
    }

    pub(crate) fn pane_count(&self) -> u32 {
        let mut count = 0_u32;
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            match self.cell(id).data {
                CellData::Pane { .. } => count += 1,
                CellData::Node { first_child, .. } => {
                    let mut child = first_child;
                    while let Some(cid) = child {
                        stack.push(cid);
                        child = self.cell(cid).next_sibling;
                    }
                }
                CellData::Free { .. } => unreachable!("walked into Free cell"),
            }
        }
        count
    }

    pub(crate) fn floating_pane_count(&self) -> u32 {
        if !self.has_floating {
            return 0;
        }
        let mut count = 0_u32;
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            match self.cell(id).data {
                CellData::Pane { floating: true, .. } => count += 1,
                CellData::Pane {
                    floating: false, ..
                } => {}
                CellData::Node { first_child, .. } => {
                    let mut child = first_child;
                    while let Some(cid) = child {
                        stack.push(cid);
                        child = self.cell(cid).next_sibling;
                    }
                }
                CellData::Free { .. } => unreachable!("walked into Free cell"),
            }
        }
        count
    }

    pub(crate) fn all_panes_in_tree_order(&self) -> Vec<(PaneKey, SignedRect, bool)> {
        let mut out = Vec::new();
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            let cell = self.cell(id);
            match cell.data {
                CellData::Pane { pane, floating } => {
                    out.push((pane, self.cell_signed_rect(id), floating));
                }
                CellData::Node { first_child, .. } => {
                    let mut children = Vec::new();
                    let mut child = first_child;
                    while let Some(cid) = child {
                        children.push(cid);
                        child = self.cell(cid).next_sibling;
                    }
                    for cid in children.into_iter().rev() {
                        stack.push(cid);
                    }
                }
                CellData::Free { .. } => unreachable!("walked into Free cell"),
            }
        }
        out
    }

    pub(crate) fn panes_in_tree_order(&self) -> Vec<(PaneKey, Rect)> {
        let mut out = Vec::new();
        let mut stack = vec![(self.root, 0_u32, 0_u32)];
        while let Some((id, x, y)) = stack.pop() {
            let cell = self.cell(id);
            match cell.data {
                CellData::Pane {
                    pane,
                    floating: false,
                } => {
                    out.push((
                        pane,
                        Rect {
                            x,
                            y,
                            width: cell.sx,
                            height: cell.sy,
                        },
                    ));
                }
                CellData::Pane { floating: true, .. } => {}
                CellData::Node {
                    axis, first_child, ..
                } => {
                    let mut children = Vec::new();
                    let mut cur_x = x;
                    let mut cur_y = y;
                    let mut child = first_child;
                    while let Some(cid) = child {
                        if self.has_tiled(cid) {
                            children.push((cid, cur_x, cur_y));
                            let c = self.cell(cid);
                            match axis {
                                SplitAxis::LeftRight => {
                                    cur_x = cur_x.wrapping_add(c.sx.wrapping_add(1));
                                }
                                SplitAxis::TopBottom => {
                                    cur_y = cur_y.wrapping_add(c.sy.wrapping_add(1));
                                }
                            }
                        }
                        child = self.cell(cid).next_sibling;
                    }
                    for entry in children.into_iter().rev() {
                        stack.push(entry);
                    }
                }
                CellData::Free { .. } => unreachable!("walked into Free cell"),
            }
        }
        out
    }

    pub(crate) fn pane_rect(&self, target: PaneKey) -> Option<Rect> {
        let id = self.find_pane(target)?;
        let rect = self.cell_signed_rect(id);
        let x = u32::from_ne_bytes(rect.x.to_ne_bytes());
        let y = u32::from_ne_bytes(rect.y.to_ne_bytes());
        Some(Rect {
            x,
            y,
            width: rect.width,
            height: rect.height,
        })
    }

    pub(crate) fn remap_pane_ids(&mut self, mut map: impl FnMut(PaneKey) -> PaneKey) {
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            let cell = self.cell(id);
            match cell.data {
                CellData::Pane { pane, floating } => {
                    self.cell_mut(id).data = CellData::Pane {
                        pane: map(pane),
                        floating,
                    };
                }
                CellData::Node { first_child, .. } => {
                    let mut child = first_child;
                    while let Some(cid) = child {
                        stack.push(cid);
                        child = self.cell(cid).next_sibling;
                    }
                }
                CellData::Free { .. } => unreachable!("walked into Free cell"),
            }
        }
    }

    pub(crate) fn status_edge_child(&self, parent: CellId, status: StatusRow) -> Option<CellId> {
        let children = self.tiled_children(parent);
        match status {
            StatusRow::Off => None,
            StatusRow::Top => children.first().copied(),
            StatusRow::Bottom => children.last().copied(),
        }
    }

    pub(crate) fn on_status_edge(&self, start: CellId, status: StatusRow) -> bool {
        if status == StatusRow::Off {
            return false;
        }
        let mut id = start;
        while id != self.root {
            let Some(parent) = self.cell(id).parent else {
                return false;
            };
            if self.cell(parent).node_axis() == Some(SplitAxis::TopBottom)
                && self.status_edge_child(parent, status) != Some(id)
            {
                return false;
            }
            id = parent;
        }
        true
    }

    pub(crate) fn check_resize_available(
        &self,
        start: CellId,
        axis: SplitAxis,
        minimum: Minimum,
    ) -> u32 {
        enum Step {
            Enter(CellId, bool),
            FinishSame(usize),
            FinishCross(usize),
        }
        let start_on_edge =
            axis == SplitAxis::TopBottom && self.on_status_edge(start, minimum.status_row);
        let mut stack = vec![Step::Enter(start, start_on_edge)];
        let mut values: Vec<u32> = Vec::new();
        while let Some(step) = stack.pop() {
            match step {
                Step::Enter(id, on_edge) => {
                    if !self.has_tiled(id) {
                        values.push(0);
                        continue;
                    }
                    let cell = self.cell(id);
                    match cell.data {
                        CellData::Pane { .. } => {
                            let least = match axis {
                                SplitAxis::LeftRight => minimum.width(),
                                SplitAxis::TopBottom => Minimum::height(on_edge),
                            };
                            values.push(cell.extent(axis).saturating_sub(least));
                        }
                        CellData::Node {
                            axis: node_axis, ..
                        } => {
                            let tiled_children = self.tiled_children(id);
                            let count = tiled_children.len();
                            if node_axis == axis {
                                stack.push(Step::FinishSame(count));
                            } else {
                                stack.push(Step::FinishCross(count));
                            }
                            let edge_child = self.status_edge_child(id, minimum.status_row);
                            for cid in tiled_children.into_iter().rev() {
                                let child_on_edge = on_edge
                                    && (node_axis == SplitAxis::LeftRight
                                        || edge_child == Some(cid));
                                stack.push(Step::Enter(cid, child_on_edge));
                            }
                        }
                        CellData::Free { .. } => unreachable!("walked into Free cell"),
                    }
                }
                Step::FinishSame(count) => {
                    let base = values.len() - count;
                    let sum = values.drain(base..).fold(0_u32, u32::saturating_add);
                    values.push(sum);
                }
                Step::FinishCross(count) => {
                    let base = values.len() - count;
                    let min_val = values.drain(base..).min().unwrap_or(0);
                    values.push(min_val);
                }
            }
        }
        values.pop().unwrap_or(0)
    }

    pub(crate) fn grow(&mut self, start: CellId, axis: SplitAxis, amount: u32) {
        if amount == 0 {
            return;
        }
        let mut stack = vec![(start, amount, false)];
        while let Some((id, delta, single_step)) = stack.pop() {
            if delta == 0 || !self.has_tiled(id) {
                continue;
            }
            let cell = self.cell(id);
            let updated = cell.extent(axis).saturating_add(delta);
            self.cell_mut(id).set_extent(axis, updated);
            let CellData::Node {
                axis: node_axis,
                first_child,
                ..
            } = cell.data
            else {
                continue;
            };
            if node_axis != axis {
                let mut child = first_child;
                while let Some(cid) = child {
                    if self.has_tiled(cid) {
                        stack.push((cid, delta, single_step));
                    }
                    child = self.cell(cid).next_sibling;
                }
                continue;
            }
            let tiled_children = self.tiled_children(id);
            if tiled_children.is_empty() {
                continue;
            }
            if single_step {
                stack.push((tiled_children[0], delta, true));
                continue;
            }
            let count = u32::try_from(tiled_children.len()).expect("child count fits u32");
            let base = delta / count;
            let extra = delta % count;
            for (idx, cid) in tiled_children.into_iter().enumerate() {
                let idx_u32 = u32::try_from(idx).expect("child index fits u32");
                let share = base + u32::from(idx_u32 < extra);
                if share > 0 {
                    stack.push((cid, share, true));
                }
            }
        }
    }

    pub(crate) fn shrink(&mut self, start: CellId, axis: SplitAxis, amount: u32, minimum: Minimum) {
        if amount == 0 {
            return;
        }
        let mut stack = vec![(start, amount, false)];
        while let Some((id, delta, single_step)) = stack.pop() {
            if delta == 0 || !self.has_tiled(id) {
                continue;
            }
            let cell = self.cell(id);
            let updated = cell.extent(axis).saturating_sub(delta);
            self.cell_mut(id).set_extent(axis, updated);
            let CellData::Node {
                axis: node_axis,
                first_child,
                ..
            } = cell.data
            else {
                continue;
            };
            if node_axis != axis {
                let mut child = first_child;
                while let Some(cid) = child {
                    if self.has_tiled(cid) {
                        stack.push((cid, delta, single_step));
                    }
                    child = self.cell(cid).next_sibling;
                }
                continue;
            }
            let tiled_children = self.tiled_children(id);
            if tiled_children.is_empty() {
                continue;
            }
            let avail: Vec<u32> = tiled_children
                .iter()
                .map(|&cid| self.check_resize_available(cid, axis, minimum))
                .collect();
            if single_step {
                let mut remaining = delta;
                for (cid, cap) in tiled_children.into_iter().zip(avail) {
                    if remaining == 0 {
                        break;
                    }
                    let take = remaining.min(cap);
                    if take > 0 {
                        stack.push((cid, take, true));
                        remaining -= take;
                    }
                }
                continue;
            }
            let shares = round_robin_shrink(&avail, delta);
            for (cid, share) in tiled_children.into_iter().zip(shares) {
                if share > 0 {
                    stack.push((cid, share, true));
                }
            }
        }
    }

    pub(crate) fn tiled_children(&self, parent: CellId) -> Vec<CellId> {
        let mut out = Vec::new();
        let mut child = self.cell(parent).first_child();
        while let Some(cid) = child {
            if self.has_tiled(cid) {
                out.push(cid);
            }
            child = self.cell(cid).next_sibling;
        }
        out
    }

    pub(crate) fn all_children(&self, parent: CellId) -> Vec<CellId> {
        let mut out = Vec::new();
        let mut child = self.cell(parent).first_child();
        while let Some(cid) = child {
            out.push(cid);
            child = self.cell(cid).next_sibling;
        }
        out
    }

    pub(crate) fn is_well_formed_tiled(&self) -> bool {
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            let cell = self.cell(id);
            match cell.data {
                CellData::Pane { .. } => {
                    if cell.sx < PANE_SIZE_MIN || cell.sy < PANE_SIZE_MIN {
                        return false;
                    }
                }
                CellData::Node { axis, .. } => {
                    let children = self.tiled_children(id);
                    if !self.has_floating && children.len() < 2 {
                        return false;
                    }
                    if children.is_empty() {
                        continue;
                    }
                    let cross_axis = axis.flip();
                    let expected_cross = cell.extent(cross_axis);
                    let mut span = 0_u64;
                    for &cid in &children {
                        let child = self.cell(cid);
                        if child.extent(cross_axis) != expected_cross {
                            return false;
                        }
                        span += u64::from(child.extent(axis)) + 1;
                        stack.push(cid);
                    }
                    if span != u64::from(cell.extent(axis)) + 1 {
                        return false;
                    }
                }
                CellData::Free { .. } => return false,
            }
        }
        true
    }

    pub(crate) fn spans_hold(&self, start: CellId) -> bool {
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            let cell = self.cell(id);
            let Some(axis) = cell.node_axis() else {
                if cell.sx < PANE_SIZE_MIN || cell.sy < PANE_SIZE_MIN {
                    return false;
                }
                continue;
            };
            let cross_axis = axis.flip();
            let mut span = 0_u64;
            for cid in self.tiled_children(id) {
                let child = self.cell(cid);
                if child.extent(cross_axis) != cell.extent(cross_axis) {
                    return false;
                }
                span += u64::from(child.extent(axis)) + 1;
                stack.push(cid);
            }
            if span != 0 && span != u64::from(cell.extent(axis)) + 1 {
                return false;
            }
        }
        true
    }

    pub(crate) fn tiles_within_bounds(&self) -> bool {
        if !self.has_tiled(self.root) {
            return false;
        }
        let root = self.cell(self.root);
        if !dims_valid(root.sx, root.sy) {
            return false;
        }
        let mut stack = vec![(self.root, 1_usize)];
        while let Some((id, depth)) = stack.pop() {
            if depth > LAYOUT_DEPTH_MAX {
                return false;
            }
            let cell = self.cell(id);
            match cell.data {
                CellData::Pane {
                    floating: false, ..
                } => {
                    if !dims_valid(cell.sx, cell.sy) {
                        return false;
                    }
                }
                CellData::Pane { floating: true, .. } => {}
                CellData::Node { axis, .. } => {
                    let children = self.tiled_children(id);
                    if children.is_empty() {
                        return false;
                    }
                    let cross_axis = axis.flip();
                    let expected_cross = cell.extent(cross_axis);
                    let mut span = 0_u64;
                    for &cid in &children {
                        let child = self.cell(cid);
                        if child.extent(cross_axis) != expected_cross {
                            return false;
                        }
                        span += u64::from(child.extent(axis)) + 1;
                        stack.push((cid, depth + 1));
                    }
                    if span != u64::from(cell.extent(axis)) + 1 {
                        return false;
                    }
                }
                CellData::Free { .. } => return false,
            }
        }
        true
    }

    pub(crate) fn check_tree_invariants(&self) -> Result<(), LayoutInvariantError> {
        if self.offsets.len() != self.cells.len() || self.saved_floating.len() != self.cells.len() {
            return Err(LayoutInvariantError::ArenaLinksCorrupt);
        }
        let order = self.check_arena_structure()?;
        self.check_tree_geometry(&order)
    }

    fn check_arena_structure(&self) -> Result<Vec<CellId>, LayoutInvariantError> {
        self.check_arena_root()?;
        let mut slot_state = vec![0_u8; self.cells.len()];
        slot_state[self.root.index()] = 1;
        let mut reachable = 1_u32;
        let mut actual_empty = false;
        let mut actual_floating = false;
        let mut order = Vec::with_capacity(self.cells.len());
        let mut stack = vec![(self.root, 1_usize)];
        while let Some((id, depth)) = stack.pop() {
            if depth > LAYOUT_DEPTH_MAX {
                return Err(LayoutInvariantError::DepthExceeded);
            }
            order.push(id);
            match self.cells[id.index()].data {
                CellData::Pane { floating, .. } => actual_floating |= floating,
                CellData::Node {
                    first_child,
                    last_child,
                    ..
                } => self.visit_node_children(
                    id,
                    first_child,
                    last_child,
                    depth,
                    &mut slot_state,
                    &mut reachable,
                    &mut actual_empty,
                    &mut stack,
                )?,
                CellData::Free { .. } => return Err(LayoutInvariantError::ArenaLinksCorrupt),
            }
        }
        if reachable != self.live_count {
            return Err(LayoutInvariantError::ArenaReachabilityMismatch {
                live: self.live_count,
                reachable,
            });
        }
        self.check_free_list(&mut slot_state, reachable)?;
        if self.has_empty_split != actual_empty {
            return Err(LayoutInvariantError::EmptySplitFlagMismatch {
                cached: self.has_empty_split,
                actual: actual_empty,
            });
        }
        if self.has_floating != actual_floating {
            return Err(LayoutInvariantError::FloatingFlagMismatch {
                cached: self.has_floating,
                actual: actual_floating,
            });
        }
        Ok(order)
    }

    fn check_arena_root(&self) -> Result<(), LayoutInvariantError> {
        let max_cells = usize::try_from(CELLS_MAX).expect("CELLS_MAX fits usize");
        if self.cells.len() > max_cells || self.live_count > CELLS_MAX {
            return Err(LayoutInvariantError::ArenaLinksCorrupt);
        }
        let root_idx = self.root.index();
        if root_idx >= self.cells.len() {
            return Err(LayoutInvariantError::ArenaLinksCorrupt);
        }
        let root_cell = self.cells[root_idx];
        if matches!(root_cell.data, CellData::Free { .. })
            || root_cell.parent.is_some()
            || root_cell.prev_sibling.is_some()
            || root_cell.next_sibling.is_some()
        {
            return Err(LayoutInvariantError::ArenaLinksCorrupt);
        }
        Ok(())
    }

    fn visit_node_children(
        &self,
        parent_id: CellId,
        first_child: Option<CellId>,
        last_child: Option<CellId>,
        depth: usize,
        slot_state: &mut [u8],
        reachable: &mut u32,
        actual_empty: &mut bool,
        stack: &mut Vec<(CellId, usize)>,
    ) -> Result<(), LayoutInvariantError> {
        match (first_child, last_child) {
            (None, None) => {
                *actual_empty = true;
                Ok(())
            }
            (Some(first), Some(last)) => {
                let mut prev = None;
                let mut cur = Some(first);
                while let Some(cid) = cur {
                    let idx = cid.index();
                    if idx >= self.cells.len() || slot_state[idx] != 0 {
                        return Err(LayoutInvariantError::ArenaLinksCorrupt);
                    }
                    let child = self.cells[idx];
                    if matches!(child.data, CellData::Free { .. })
                        || child.parent != Some(parent_id)
                        || child.prev_sibling != prev
                    {
                        return Err(LayoutInvariantError::ArenaLinksCorrupt);
                    }
                    if child.next_sibling.is_none() != (cid == last) {
                        return Err(LayoutInvariantError::ArenaLinksCorrupt);
                    }
                    slot_state[idx] = 1;
                    *reachable += 1;
                    stack.push((cid, depth + 1));
                    prev = Some(cid);
                    cur = child.next_sibling;
                }
                if prev != Some(last) {
                    return Err(LayoutInvariantError::ArenaLinksCorrupt);
                }
                Ok(())
            }
            (Some(_), None) | (None, Some(_)) => Err(LayoutInvariantError::ArenaLinksCorrupt),
        }
    }

    fn check_free_list(
        &self,
        slot_state: &mut [u8],
        reachable: u32,
    ) -> Result<(), LayoutInvariantError> {
        let mut free_count = 0_u32;
        let mut cur = self.free_head;
        while let Some(fid) = cur {
            let idx = fid.index();
            if idx >= self.cells.len() || slot_state[idx] != 0 {
                return Err(LayoutInvariantError::FreeListCorrupt);
            }
            let cell = self.cells[idx];
            let CellData::Free { next_free } = cell.data else {
                return Err(LayoutInvariantError::FreeListCorrupt);
            };
            if cell.parent.is_some()
                || cell.prev_sibling.is_some()
                || cell.next_sibling.is_some()
                || cell.sx != 0
                || cell.sy != 0
            {
                return Err(LayoutInvariantError::FreeListCorrupt);
            }
            slot_state[idx] = 2;
            free_count += 1;
            cur = next_free;
        }
        let total = reachable.saturating_add(free_count);
        if usize::try_from(total) != Ok(self.cells.len()) {
            return Err(LayoutInvariantError::ArenaReachabilityMismatch {
                live: self.live_count,
                reachable,
            });
        }
        Ok(())
    }

    fn check_tree_geometry(&self, order: &[CellId]) -> Result<(), LayoutInvariantError> {
        let mut has_tiled = vec![false; self.cells.len()];
        for &id in order.iter().rev() {
            let cell = self.cells[id.index()];
            match cell.data {
                CellData::Pane { pane, floating } => {
                    if cell.sx < PANE_SIZE_MIN || cell.sy < PANE_SIZE_MIN {
                        return Err(LayoutInvariantError::ZeroSizedPane { pane });
                    }
                    if cell.sx > WINDOW_SIZE_MAX || cell.sy > WINDOW_SIZE_MAX {
                        return Err(LayoutInvariantError::SizeExceedsMaximum {
                            width: cell.sx,
                            height: cell.sy,
                        });
                    }
                    if floating && !floating_rect_valid(self.cell_signed_rect(id)) {
                        return Err(LayoutInvariantError::FloatingBoundsOutOfRange { pane });
                    }
                    has_tiled[id.index()] = !floating;
                }
                CellData::Node {
                    axis, first_child, ..
                } => {
                    let tiled =
                        self.check_node_geometry(id, cell, axis, first_child, &has_tiled)?;
                    has_tiled[id.index()] = tiled;
                }
                CellData::Free { .. } => return Err(LayoutInvariantError::ArenaLinksCorrupt),
            }
        }
        Ok(())
    }

    fn check_node_geometry(
        &self,
        id: CellId,
        cell: Cell,
        axis: SplitAxis,
        first_child: Option<CellId>,
        has_tiled: &[bool],
    ) -> Result<bool, LayoutInvariantError> {
        let cross_axis = axis.flip();
        let expected_cross = cell.extent(cross_axis);
        let mut total_count = 0_u32;
        let mut tiled_count = 0_u32;
        let mut span = 0_u64;
        let mut cur = first_child;
        while let Some(cid) = cur {
            let child = self.cells[cid.index()];
            total_count += 1;
            if has_tiled[cid.index()] {
                if child.extent(cross_axis) != expected_cross {
                    return Err(LayoutInvariantError::CrossAxisMismatch);
                }
                span = span
                    .checked_add(u64::from(child.extent(axis)) + 1)
                    .ok_or(LayoutInvariantError::SpanMismatch)?;
                tiled_count += 1;
            }
            cur = child.next_sibling;
        }
        if tiled_count == 0 {
            if total_count == 0 {
                if id == self.root {
                    return Err(LayoutInvariantError::EmptySplit);
                }
                if cell.sx != 0 || cell.sy != 0 {
                    return Err(LayoutInvariantError::SpanMismatch);
                }
                return Ok(false);
            }
            if id == self.root {
                if cell.sx > WINDOW_SIZE_MAX || cell.sy > WINDOW_SIZE_MAX {
                    return Err(LayoutInvariantError::SizeExceedsMaximum {
                        width: cell.sx,
                        height: cell.sy,
                    });
                }
                if cell.sx < PANE_SIZE_MIN || cell.sy < PANE_SIZE_MIN {
                    return Err(LayoutInvariantError::SpanMismatch);
                }
                return Ok(false);
            }
            if cell.sx > WINDOW_SIZE_MAX || cell.sy > WINDOW_SIZE_MAX {
                return Err(LayoutInvariantError::SizeExceedsMaximum {
                    width: cell.sx,
                    height: cell.sy,
                });
            }
            if (cell.sx != 0 || cell.sy != 0)
                && (cell.sx < PANE_SIZE_MIN || cell.sy < PANE_SIZE_MIN)
            {
                return Err(LayoutInvariantError::SpanMismatch);
            }
            return Ok(false);
        }
        if cell.sx > WINDOW_SIZE_MAX || cell.sy > WINDOW_SIZE_MAX {
            return Err(LayoutInvariantError::SizeExceedsMaximum {
                width: cell.sx,
                height: cell.sy,
            });
        }
        if cell.sx < PANE_SIZE_MIN || cell.sy < PANE_SIZE_MIN {
            return Err(LayoutInvariantError::SpanMismatch);
        }
        if span != u64::from(cell.extent(axis)) + 1 {
            return Err(LayoutInvariantError::SpanMismatch);
        }
        Ok(true)
    }

    pub(crate) fn from_cell_spec(spec: &CellSpec) -> Result<Self, LayoutError> {
        let (mut tree, initial_children) = match spec {
            CellSpec::Pane {
                pane,
                width,
                height,
            } => {
                if !dims_valid(*width, *height) {
                    return Err(LayoutError::InvalidSize);
                }
                return Ok(Self::new_single(*pane, *width, *height));
            }
            CellSpec::Node {
                axis,
                width,
                height,
                children,
            } => {
                if !dims_valid(*width, *height) {
                    return Err(LayoutError::InvalidSize);
                }
                if children.is_empty() {
                    return Err(LayoutError::InvalidLayout);
                }
                (
                    Self::new_root_node(*axis, *width, *height),
                    children.as_slice(),
                )
            }
        };
        let mut panes_seen = 0_u32;
        let mut stack: Vec<(CellId, &[CellSpec], usize)> = vec![(tree.root, initial_children, 1)];
        while let Some((parent, children, depth)) = stack.pop() {
            if children.is_empty() {
                tree.has_empty_split = true;
            }
            if depth >= LAYOUT_DEPTH_MAX && !children.is_empty() {
                return Err(LayoutError::DepthLimit);
            }
            for child_spec in children {
                tree.append_spec_child(parent, child_spec, depth, &mut panes_seen, &mut stack)?;
            }
        }
        tree.validate_imported_geometry()?;
        tree.fix_offsets();
        Ok(tree)
    }

    fn append_spec_child<'a>(
        &mut self,
        parent: CellId,
        child_spec: &'a CellSpec,
        depth: usize,
        panes_seen: &mut u32,
        stack: &mut Vec<(CellId, &'a [CellSpec], usize)>,
    ) -> Result<(), LayoutError> {
        match child_spec {
            CellSpec::Pane {
                pane,
                width,
                height,
            } => {
                if !dims_valid(*width, *height) {
                    return Err(LayoutError::InvalidSize);
                }
                *panes_seen += 1;
                if *panes_seen > WINDOW_PANES_MAX {
                    return Err(LayoutError::PaneLimit);
                }
                let cid = self.alloc_pane(*pane, *width, *height)?;
                self.append_child(parent, cid);
                Ok(())
            }
            CellSpec::Node {
                axis,
                width,
                height,
                children: grand,
            } => {
                if grand.is_empty() && (*width != 0 || *height != 0) {
                    return Err(LayoutError::InvalidLayout);
                }
                if !grand.is_empty() && (*width > WINDOW_SIZE_MAX || *height > WINDOW_SIZE_MAX) {
                    return Err(LayoutError::InvalidSize);
                }
                let cid = self.alloc_node(*axis, *width, *height)?;
                self.append_child(parent, cid);
                stack.push((cid, grand.as_slice(), depth + 1));
                Ok(())
            }
        }
    }

    fn validate_imported_geometry(&self) -> Result<(), LayoutError> {
        let mut order = Vec::with_capacity(self.cells.len());
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            order.push(id);
            if let CellData::Node { first_child, .. } = self.cells[id.index()].data {
                let mut cur = first_child;
                while let Some(cid) = cur {
                    stack.push(cid);
                    cur = self.cells[cid.index()].next_sibling;
                }
            }
        }
        self.check_tree_geometry(&order).map_err(|err| match err {
            LayoutInvariantError::ZeroSizedPane { .. }
            | LayoutInvariantError::SizeExceedsMaximum { .. }
            | LayoutInvariantError::InvalidWindowSize { .. } => LayoutError::InvalidSize,
            LayoutInvariantError::DepthExceeded => LayoutError::DepthLimit,
            LayoutInvariantError::PaneLimitExceeded { .. } => LayoutError::PaneLimit,
            LayoutInvariantError::FloatingLimitExceeded { .. } => LayoutError::FloatingPaneLimit,
            LayoutInvariantError::FloatingBoundsOutOfRange { .. } => LayoutError::InvalidPosition,
            LayoutInvariantError::DuplicatePane { .. }
            | LayoutInvariantError::DuplicateLastPane { .. }
            | LayoutInvariantError::ActiveOnLastStack { .. } => LayoutError::DuplicatePane,
            LayoutInvariantError::InvalidActivePane { .. }
            | LayoutInvariantError::InvalidLastPane { .. }
            | LayoutInvariantError::InvalidModalPane { .. }
            | LayoutInvariantError::InvalidModalLastPane { .. } => LayoutError::PaneNotFound,
            LayoutInvariantError::EmptySplit
            | LayoutInvariantError::UnarySplit
            | LayoutInvariantError::CrossAxisMismatch
            | LayoutInvariantError::SpanMismatch
            | LayoutInvariantError::PaneCountMismatch
            | LayoutInvariantError::InvalidNextPane { .. }
            | LayoutInvariantError::InvalidManualSize { .. }
            | LayoutInvariantError::ArenaLinksCorrupt
            | LayoutInvariantError::ArenaReachabilityMismatch { .. }
            | LayoutInvariantError::FreeListCorrupt
            | LayoutInvariantError::EmptySplitFlagMismatch { .. }
            | LayoutInvariantError::FloatingFlagMismatch { .. }
            | LayoutInvariantError::ZOrderMismatch
            | LayoutInvariantError::ZoomStateInvalid => LayoutError::InvalidLayout,
        })
    }
}

const fn dims_valid(width: u32, height: u32) -> bool {
    width >= PANE_SIZE_MIN
        && width <= WINDOW_SIZE_MAX
        && height >= PANE_SIZE_MIN
        && height <= WINDOW_SIZE_MAX
}

fn round_robin_shrink(avail: &[u32], k: u32) -> Vec<u32> {
    let target = u64::from(k);
    let max_cap = avail.iter().copied().max().unwrap_or(0);
    let mut lo = 0_u32;
    let mut hi = max_cap;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let sum: u64 = avail.iter().map(|&cap| u64::from(cap.min(mid))).sum();
        if sum <= target {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let full_rounds = lo;
    let mut shares: Vec<u32> = avail.iter().map(|&cap| cap.min(full_rounds)).collect();
    let used: u64 = shares.iter().map(|&s| u64::from(s)).sum();
    let mut rem = target.saturating_sub(used);
    for (share, &cap) in shares.iter_mut().zip(avail) {
        if rem == 0 {
            break;
        }
        if cap > full_rounds {
            *share += 1;
            rem -= 1;
        }
    }
    shares
}
