use crate::{
    Change, LAYOUT_DEPTH_MAX, LayoutError, PANE_SIZE_MIN, PaneKey, QuirkFix, Rect, RotateDirection,
    SizeSpec, SplitAxis, SplitSide, WINDOW_PANES_MAX, WINDOW_SIZE_MAX,
    tree::{CellData, CellId, Minimum, Tree},
};

const SPLIT_SPAN_MIN: u32 = PANE_SIZE_MIN * 2 + 1;

pub(crate) fn split_span_min(tree: &Tree, cell_id: CellId, axis: SplitAxis, room: Minimum) -> u32 {
    match axis {
        SplitAxis::LeftRight => (PANE_SIZE_MIN * 2)
            .saturating_add(room.scrollbar)
            .max(SPLIT_SPAN_MIN),
        SplitAxis::TopBottom => {
            SPLIT_SPAN_MIN + u32::from(tree.on_status_edge(cell_id, room.status_row))
        }
    }
}

pub(crate) fn resolve_size(extent: u32, spec: SizeSpec) -> u64 {
    match spec {
        SizeSpec::Cells(n) => u64::from(n),
        SizeSpec::Percent(pct) => (u64::from(extent) * u64::from(pct)) / 100,
    }
}

pub(crate) fn resize_too_large(extent: u32, spec: SizeSpec) -> bool {
    let pct_over = match spec {
        SizeSpec::Percent(pct) => pct > 1_000,
        SizeSpec::Cells(_) => false,
    };
    pct_over || resolve_size(extent, spec) > u64::from(WINDOW_SIZE_MAX)
}

pub(crate) fn split_sizes(span: u32, requested: Option<u32>, side: SplitSide) -> (u32, u32) {
    assert!(span >= 3, "split_sizes requires span >= 3, got {span}");
    let max_second = span - 2;
    let second = match requested {
        None => (span.div_ceil(2) - 1).clamp(PANE_SIZE_MIN, max_second),
        Some(amount) => match side {
            SplitSide::Before => {
                if amount >= span {
                    max_second
                } else {
                    (span - amount - 1).clamp(PANE_SIZE_MIN, max_second)
                }
            }
            SplitSide::After => amount.clamp(PANE_SIZE_MIN, max_second),
        },
    };
    (span - 1 - second, second)
}

pub(crate) fn preview_split_rect(
    tree: &Tree,
    target: PaneKey,
    axis: SplitAxis,
    room: Minimum,
) -> Result<Rect, LayoutError> {
    if tree.pane_count() >= WINDOW_PANES_MAX {
        return Err(LayoutError::PaneLimit);
    }
    let Some(target_id) = tree.find_pane(target) else {
        return Err(LayoutError::PaneNotFound);
    };
    if !tree.cell(target_id).is_tiled_pane() {
        return Err(LayoutError::AlreadyFloating);
    }
    let same_axis_parent = tree
        .cell(target_id)
        .parent
        .and_then(|pid| tree.cell(pid).node_axis())
        == Some(axis);
    if !same_axis_parent && tree.depth_of(target_id) + 1 > LAYOUT_DEPTH_MAX {
        return Err(LayoutError::DepthLimit);
    }
    let needed = if same_axis_parent { 1 } else { 2 };
    if !tree.has_spare_cells(needed) {
        return Err(LayoutError::PaneLimit);
    }
    let rect = tree.pane_rect(target).ok_or(LayoutError::PaneNotFound)?;
    let span = match axis {
        SplitAxis::LeftRight => rect.width,
        SplitAxis::TopBottom => rect.height,
    };
    if span < split_span_min(tree, target_id, axis, room) {
        return Err(LayoutError::NoSpace);
    }
    let (first, second) = split_sizes(span, None, SplitSide::After);
    let new_rect = match axis {
        SplitAxis::LeftRight => Rect {
            x: rect.x + first + 1,
            y: rect.y,
            width: second,
            height: rect.height,
        },
        SplitAxis::TopBottom => Rect {
            x: rect.x,
            y: rect.y + first + 1,
            width: rect.width,
            height: second,
        },
    };
    Ok(new_rect)
}

pub(crate) fn split_pane_in_tree(
    tree: &mut Tree,
    target: PaneKey,
    axis: SplitAxis,
    side: SplitSide,
    spec: Option<SizeSpec>,
    new_pane: PaneKey,
    room: Minimum,
) -> Result<(), LayoutError> {
    if tree.pane_count() >= WINDOW_PANES_MAX {
        return Err(LayoutError::PaneLimit);
    }
    if tree.find_pane(new_pane).is_some() {
        return Err(LayoutError::DuplicatePane);
    }
    let target_id = tree.find_pane(target).ok_or(LayoutError::PaneNotFound)?;
    let target_cell = tree.cell(target_id);
    if !target_cell.is_tiled_pane() {
        return Err(LayoutError::AlreadyFloating);
    }
    let span = target_cell.extent(axis);
    if span < split_span_min(tree, target_id, axis, room) {
        return Err(LayoutError::NoSpace);
    }
    let same_axis_parent = target_cell
        .parent
        .and_then(|pid| tree.cell(pid).node_axis())
        == Some(axis);
    if !same_axis_parent && tree.depth_of(target_id) + 1 > LAYOUT_DEPTH_MAX {
        return Err(LayoutError::DepthLimit);
    }
    let needed = if same_axis_parent { 1 } else { 2 };
    if !tree.has_spare_cells(needed) {
        return Err(LayoutError::PaneLimit);
    }
    let resolved = spec.map(|item| u32::try_from(resolve_size(span, item)).unwrap_or(u32::MAX));
    let (first_span, second_span) = split_sizes(span, resolved, side);
    let (target_span, added_span) = match side {
        SplitSide::Before => (second_span, first_span),
        SplitSide::After => (first_span, second_span),
    };
    let (added_width, added_height) = match axis {
        SplitAxis::LeftRight => (added_span, target_cell.sy),
        SplitAxis::TopBottom => (target_cell.sx, added_span),
    };
    let new_id = tree.alloc_pane(new_pane, added_width, added_height)?;
    if same_axis_parent {
        tree.cell_mut(target_id).set_extent(axis, target_span);
        match side {
            SplitSide::Before => tree.insert_before(target_id, new_id),
            SplitSide::After => tree.insert_after(target_id, new_id),
        }
    } else {
        let wrapper = tree.replace_with_node(target_id, axis)?;
        tree.cell_mut(target_id).set_extent(axis, target_span);
        match side {
            SplitSide::Before => tree.prepend_child(wrapper, new_id),
            SplitSide::After => tree.append_child(wrapper, new_id),
        }
    }
    tree.fix_offsets();
    Ok(())
}

pub(crate) fn split_full_in_tree(
    tree: &Tree,
    axis: SplitAxis,
    side: SplitSide,
    spec: Option<SizeSpec>,
    new_pane: PaneKey,
    room: Minimum,
    minimum: Minimum,
) -> (Result<Tree, LayoutError>, Option<QuirkFix>) {
    if tree.pane_count() >= WINDOW_PANES_MAX {
        return (Err(LayoutError::PaneLimit), None);
    }
    if tree.find_pane(new_pane).is_some() {
        return (Err(LayoutError::DuplicatePane), None);
    }
    if !tree.has_tiled(tree.root) {
        return (Err(LayoutError::NoSpace), None);
    }
    let root_cell = tree.cell(tree.root);
    let span = root_cell.extent(axis);
    if span < split_span_min(tree, tree.root, axis, room) {
        return (Err(LayoutError::NoSpace), None);
    }
    let resolved = spec.map(|item| u32::try_from(resolve_size(span, item)).unwrap_or(u32::MAX));
    let (first_span, second_span) = split_sizes(span, resolved, side);
    let (keep_span, fresh_span) = match side {
        SplitSide::Before => (second_span, first_span),
        SplitSide::After => (first_span, second_span),
    };
    if !size_check(tree, tree.root, axis, keep_span, minimum) {
        return (Err(LayoutError::NoSpace), None);
    }
    let same_root_axis = root_cell.node_axis() == Some(axis);
    if !same_root_axis && tree.max_depth() + 1 > LAYOUT_DEPTH_MAX {
        return (Err(LayoutError::DepthLimit), None);
    }
    let mut candidate = tree.clone();
    let candidate_root = candidate.root;
    let (keep_width, keep_height) = match axis {
        SplitAxis::LeftRight => (keep_span, root_cell.sy),
        SplitAxis::TopBottom => (root_cell.sx, keep_span),
    };
    if !refit_to(
        &mut candidate,
        candidate_root,
        keep_width,
        keep_height,
        minimum,
    ) {
        return (
            Err(LayoutError::NoSpace),
            Some(QuirkFix::FullSplitServerExit),
        );
    }
    let (fresh_width, fresh_height) = match axis {
        SplitAxis::LeftRight => (fresh_span, root_cell.sy),
        SplitAxis::TopBottom => (root_cell.sx, fresh_span),
    };
    if let Err(err) = attach_full_split_pane(
        &mut candidate,
        candidate_root,
        same_root_axis,
        axis,
        side,
        span,
        root_cell.sx,
        root_cell.sy,
        new_pane,
        fresh_width,
        fresh_height,
    ) {
        return (Err(err), None);
    }
    if !candidate.tiles_within_bounds() {
        return (Err(LayoutError::NoSpace), Some(QuirkFix::FullSplitZeroRows));
    }
    candidate.fix_offsets();
    (Ok(candidate), None)
}

fn attach_full_split_pane(
    candidate: &mut Tree,
    candidate_root: CellId,
    same_root_axis: bool,
    axis: SplitAxis,
    side: SplitSide,
    span: u32,
    root_width: u32,
    root_height: u32,
    new_pane: PaneKey,
    fresh_width: u32,
    fresh_height: u32,
) -> Result<(), LayoutError> {
    let needed = if same_root_axis { 1 } else { 2 };
    if !candidate.has_spare_cells(needed) {
        return Err(LayoutError::PaneLimit);
    }
    let added = candidate.alloc_pane(new_pane, fresh_width, fresh_height)?;
    if same_root_axis {
        candidate.cell_mut(candidate_root).set_extent(axis, span);
        match side {
            SplitSide::Before => candidate.prepend_child(candidate_root, added),
            SplitSide::After => candidate.append_child(candidate_root, added),
        }
    } else {
        let new_root = candidate.alloc_node(axis, root_width, root_height)?;
        candidate.root = new_root;
        match side {
            SplitSide::Before => {
                candidate.append_child(new_root, added);
                candidate.append_child(new_root, candidate_root);
            }
            SplitSide::After => {
                candidate.append_child(new_root, candidate_root);
                candidate.append_child(new_root, added);
            }
        }
    }
    Ok(())
}

fn new_pane_size(
    tree: &Tree,
    previous: u32,
    cell_id: CellId,
    axis: SplitAxis,
    size: u32,
    count_left: u32,
    size_left: u32,
    minimum: Minimum,
) -> u32 {
    if count_left == 1 {
        return size_left;
    }
    let current = tree.cell(cell_id).extent(axis);
    let available = tree.check_resize_available(cell_id, axis, minimum);
    let floor = 2_u32.saturating_mul(count_left - 1);
    let cell_min = current.saturating_sub(available);
    let least = floor.max(cell_min);
    let scaled = if previous == 0 {
        0
    } else {
        u32::try_from((u64::from(current) * u64::from(size)) / u64::from(previous))
            .unwrap_or(u32::MAX)
    };
    let capped = if least <= size_left && size_left - least < scaled {
        size_left - least
    } else {
        scaled
    };
    capped.max(PANE_SIZE_MIN)
}

fn size_check(
    tree: &Tree,
    root: CellId,
    axis: SplitAxis,
    initial_size: u32,
    minimum: Minimum,
) -> bool {
    let mut stack = vec![(root, initial_size)];
    while let Some((id, size)) = stack.pop() {
        let cell = tree.cell(id);
        let CellData::Node {
            axis: node_axis, ..
        } = cell.data
        else {
            if size < PANE_SIZE_MIN {
                return false;
            }
            continue;
        };
        let children = tree.all_children(id);
        if node_axis == axis {
            let count = u32::try_from(children.len()).expect("child count fits u32");
            if count == 0 || size < count.saturating_mul(2).saturating_sub(1) {
                return false;
            }
            let previous = cell.extent(axis);
            let mut available = size;
            for (idx, cid) in children.into_iter().enumerate() {
                let idx_u32 = u32::try_from(idx).expect("child index fits u32");
                let count_left = count - idx_u32;
                let next_sz = new_pane_size(
                    tree, previous, cid, axis, size, count_left, available, minimum,
                );
                let used = if count_left == 1 {
                    next_sz
                } else {
                    next_sz.saturating_add(1)
                };
                if available < used {
                    return false;
                }
                available -= used;
                stack.push((cid, next_sz));
            }
        } else {
            for cid in children {
                if !tree.cell(cid).is_pane() {
                    stack.push((cid, size));
                }
            }
        }
    }
    true
}

fn refit_to(
    tree: &mut Tree,
    root: CellId,
    root_width: u32,
    root_height: u32,
    minimum: Minimum,
) -> bool {
    let mut stack = vec![(root, root_width, root_height)];
    while let Some((id, nsx, nsy)) = stack.pop() {
        let cell = tree.cell(id);
        let CellData::Node { axis, .. } = cell.data else {
            tree.cell_mut(id).sx = nsx;
            tree.cell_mut(id).sy = nsy;
            continue;
        };
        let children = tree.tiled_children(id);
        if children.is_empty() {
            continue;
        }
        let count = u32::try_from(children.len()).expect("child count fits u32");
        let prev_sum: u32 = children
            .iter()
            .map(|&cid| tree.cell(cid).extent(axis))
            .fold(0_u32, u32::saturating_add);
        let prev = prev_sum.saturating_add(count - 1);
        tree.cell_mut(id).sx = nsx;
        tree.cell_mut(id).sy = nsy;
        let (target_along, target_cross) = match axis {
            SplitAxis::LeftRight => (nsx, nsy),
            SplitAxis::TopBottom => (nsy, nsx),
        };
        let mut available = target_along;
        let mut planned = Vec::with_capacity(children.len());
        for (idx, cid) in children.into_iter().enumerate() {
            let idx_u32 = u32::try_from(idx).expect("child index fits u32");
            let count_left = count - idx_u32;
            let ns = new_pane_size(
                tree,
                prev,
                cid,
                axis,
                target_along,
                count_left,
                available,
                minimum,
            );
            if count_left != 1 {
                if available < ns.saturating_add(1) {
                    return false;
                }
                available -= ns + 1;
            }
            let (cw, ch) = match axis {
                SplitAxis::LeftRight => (ns, target_cross),
                SplitAxis::TopBottom => (target_cross, ns),
            };
            planned.push((cid, cw, ch));
        }
        for item in planned.into_iter().rev() {
            stack.push(item);
        }
    }
    true
}

pub(crate) fn nearest_tiled_neighbour(tree: &Tree, cell_id: CellId) -> Option<CellId> {
    let parent = tree.cell(cell_id).parent?;
    let is_last = tree.cell(parent).last_child() == Some(cell_id);
    if is_last {
        scan_tiled_prev(tree, cell_id).or_else(|| scan_tiled_next(tree, cell_id))
    } else {
        scan_tiled_next(tree, cell_id).or_else(|| scan_tiled_prev(tree, cell_id))
    }
}

pub(crate) fn scan_tiled_next(tree: &Tree, mut id: CellId) -> Option<CellId> {
    while let Some(next) = tree.cell(id).next_sibling {
        if tree.has_tiled(next) {
            return Some(next);
        }
        id = next;
    }
    None
}

pub(crate) fn scan_tiled_prev(tree: &Tree, mut id: CellId) -> Option<CellId> {
    while let Some(prev) = tree.cell(id).prev_sibling {
        if tree.has_tiled(prev) {
            return Some(prev);
        }
        id = prev;
    }
    None
}

pub(crate) fn remove_tile(tree: &mut Tree, start: CellId) {
    if tree.cell(start).is_floating_pane() {
        return;
    }
    let mut cur = start;
    loop {
        if let Some(neighbour) = nearest_tiled_neighbour(tree, cur) {
            let parent = tree
                .cell(neighbour)
                .parent
                .expect("neighbour must have parent");
            let axis = tree.cell(parent).node_axis().expect("parent must be Node");
            let amount = tree.cell(cur).extent(axis).saturating_add(1);
            tree.grow(neighbour, axis, amount);
            zero_subtree_up_from(tree, start, cur);
            return;
        }
        let Some(parent) = tree.cell(cur).parent else {
            zero_subtree_up_from(tree, start, cur);
            return;
        };
        cur = parent;
    }
}

pub(crate) fn first_tiled_pane(tree: &Tree, start: CellId) -> Option<PaneKey> {
    let mut stack = vec![start];
    while let Some(id) = stack.pop() {
        match tree.cell(id).data {
            CellData::Pane { pane, floating } => {
                if !floating {
                    return Some(pane);
                }
            }
            CellData::Node { .. } => {
                for cid in tree.all_children(id).into_iter().rev() {
                    stack.push(cid);
                }
            }
            CellData::Free { .. } => unreachable!("walked into Free cell"),
        }
    }
    None
}

pub(crate) fn insert_tile(
    tree: &mut Tree,
    start: CellId,
    window_width: u32,
    window_height: u32,
    minimum: Minimum,
    room_for: impl Fn(PaneKey) -> Minimum,
) -> (Result<(), LayoutError>, Option<QuirkFix>) {
    if tree.cell(start).is_tiled_pane() {
        return (Err(LayoutError::NotFloating), None);
    }
    let mut chain = vec![start];
    let mut split_point = None;
    loop {
        let cur = *chain.last().expect("chain is non-empty");
        if tree.cell(cur).parent.is_none() {
            break;
        }
        if let Some(neighbour) = nearest_tiled_neighbour(tree, cur) {
            split_point = Some((cur, neighbour));
            break;
        }
        let parent = tree.cell(cur).parent.expect("checked parent above");
        chain.push(parent);
    }

    if let Some((cur, neighbour)) = split_point {
        let parent_id = tree.cell(cur).parent.expect("cur must have parent");
        let axis = tree
            .cell(parent_id)
            .node_axis()
            .expect("parent must be Node");
        let neighbour_span = tree.cell(neighbour).extent(axis);
        let room = first_tiled_pane(tree, neighbour).map_or(minimum, room_for);
        if neighbour_span < split_span_min(tree, neighbour, axis, room) {
            return (Err(LayoutError::NoSpace), None);
        }
        let (size1, size2) = split_sizes(neighbour_span, None, SplitSide::After);
        let shrink_needed = neighbour_span - size2;
        let available = tree.check_resize_available(neighbour, axis, minimum);
        if shrink_needed > available {
            return (
                Err(LayoutError::NoSpace),
                Some(QuirkFix::RetileNarrowNeighbour),
            );
        }
        tree.shrink(neighbour, axis, shrink_needed, minimum);
        let cross_axis = axis.flip();
        let parent_cross = tree.cell(parent_id).extent(cross_axis);
        tree.cell_mut(cur).set_extent(axis, size1);
        tree.cell_mut(cur).set_extent(cross_axis, parent_cross);
    } else {
        let root_id = tree.root;
        tree.cell_mut(root_id).sx = window_width;
        tree.cell_mut(root_id).sy = window_height;
        tree.set_offset(root_id, 0, 0);
    }

    for pair in chain.windows(2).rev() {
        let child_id = pair[0];
        let parent_id = pair[1];
        let parent = tree.cell(parent_id);
        tree.cell_mut(child_id).sx = parent.sx;
        tree.cell_mut(child_id).sy = parent.sy;
    }
    (Ok(()), None)
}

fn zero_subtree_up_from(tree: &mut Tree, mut cur: CellId, stop: CellId) {
    loop {
        if tree.cell(cur).parent.is_some() {
            tree.cell_mut(cur).sx = 0;
            tree.cell_mut(cur).sy = 0;
            tree.set_offset(cur, 0, 0);
        }
        if cur == stop {
            break;
        }
        let Some(parent) = tree.cell(cur).parent else {
            break;
        };
        cur = parent;
    }
}

pub(crate) fn destroy_cell(tree: &mut Tree, target_id: CellId) {
    let Some(parent_id) = tree.cell(target_id).parent else {
        return;
    };
    if tree.cell(target_id).is_tiled_pane() {
        let axis = tree
            .cell(parent_id)
            .node_axis()
            .expect("parent of cell must be Node");
        if let Some(neighbour) = nearest_tiled_neighbour(tree, target_id) {
            let amount = tree.cell(target_id).extent(axis).saturating_add(1);
            tree.grow(neighbour, axis, amount);
        } else {
            remove_tile(tree, parent_id);
        }
    }
    tree.detach_child(target_id);
    tree.free_single(target_id);
    let first = tree.cell(parent_id).first_child();
    let last = tree.cell(parent_id).last_child();
    match (first, last) {
        (Some(sole), Some(end)) if sole == end => {
            tree.detach_child(sole);
            tree.replace_child(parent_id, sole);
            if tree.cell(sole).parent.is_none() && tree.cell(sole).is_tiled_pane() {
                tree.set_offset(sole, 0, 0);
            }
            tree.free_single(parent_id);
        }
        (None, None) => {
            tree.has_empty_split = true;
        }
        _ => {}
    }
    tree.recompute_flags();
    tree.fix_offsets();
}

pub(crate) fn kill_pane_in_tree(tree: &mut Tree, target: PaneKey) -> Result<(), LayoutError> {
    let target_id = tree.find_pane(target).ok_or(LayoutError::PaneNotFound)?;
    if tree.pane_count() <= 1 {
        return Err(LayoutError::LastPane);
    }
    destroy_cell(tree, target_id);
    Ok(())
}

pub(crate) fn resize_pane_delta(
    tree: &mut Tree,
    target: PaneKey,
    axis: SplitAxis,
    delta: i64,
    minimum: Minimum,
) -> Change {
    let Some(pane_id) = tree.find_pane(target) else {
        return Change::Noop;
    };
    let Some((child_id, _parent_id)) = find_matching_ancestor(tree, pane_id, axis) else {
        return Change::Noop;
    };
    let active_child = if is_last_tiled(tree, child_id) {
        let Some(prev) = scan_tiled_prev(tree, child_id) else {
            return Change::Applied;
        };
        prev
    } else {
        child_id
    };
    resize_layout_loop(tree, active_child, axis, delta, minimum);
    tree.fix_offsets();
    Change::Applied
}

pub(crate) fn resize_by_border(
    tree: &mut Tree,
    lx: u32,
    ly: u32,
    x: u32,
    y: u32,
    minimum: Minimum,
) -> Change {
    const OFFSETS: [(i64, i64); 5] = [(0, 0), (0, 1), (1, 0), (0, -1), (-1, 0)];
    let mut cells: [Option<CellId>; 5] = [None; 5];
    let mut ncells = 0usize;
    for (ox, oy) in OFFSETS {
        let sx = i64::from(lx) + ox;
        let sy = i64::from(ly) + oy;
        if sx < 0 || sy < 0 {
            continue;
        }
        let Some(found) = search_by_border(tree, sx, sy) else {
            continue;
        };
        if cells[..ncells].contains(&Some(found)) {
            continue;
        }
        cells[ncells] = Some(found);
        ncells += 1;
    }
    if ncells == 0 {
        return Change::Noop;
    }
    let dx = i64::from(x) - i64::from(lx);
    let dy = i64::from(y) - i64::from(ly);
    let mut resizes = 0u32;
    for cell_id in cells[..ncells].iter().flatten().copied() {
        let Some(parent_id) = tree.cell(cell_id).parent else {
            continue;
        };
        let Some(axis) = tree.cell(parent_id).node_axis() else {
            continue;
        };
        match axis {
            SplitAxis::TopBottom if dy != 0 => {
                resize_layout_loop(tree, cell_id, SplitAxis::TopBottom, dy, minimum);
                resizes += 1;
            }
            SplitAxis::LeftRight if dx != 0 => {
                resize_layout_loop(tree, cell_id, SplitAxis::LeftRight, dx, minimum);
                resizes += 1;
            }
            _ => {}
        }
    }
    if resizes == 0 {
        return Change::Noop;
    }
    tree.fix_offsets();
    Change::Applied
}

fn search_by_border(tree: &Tree, x: i64, y: i64) -> Option<CellId> {
    let mut cur = tree.root;
    loop {
        let axis = tree.cell(cur).node_axis()?;
        let mut last: Option<CellId> = None;
        let mut child_opt = tree.cell(cur).first_child();
        let mut descended = None;
        while let Some(child_id) = child_opt {
            let child = tree.cell(child_id);
            child_opt = child.next_sibling;
            if child.is_floating_pane() {
                continue;
            }
            let rect = tree.cell_signed_rect(child_id);
            let cx = i64::from(rect.x);
            let cy = i64::from(rect.y);
            let cw = i64::from(rect.width);
            let ch = i64::from(rect.height);
            if x >= cx && x < cx + cw && y >= cy && y < cy + ch {
                descended = Some(child_id);
                break;
            }
            if let Some(prev_id) = last {
                let prev = tree.cell_signed_rect(prev_id);
                match axis {
                    SplitAxis::LeftRight => {
                        if x < cx && x >= i64::from(prev.x) + i64::from(prev.width) {
                            return Some(prev_id);
                        }
                    }
                    SplitAxis::TopBottom => {
                        if y < cy && y >= i64::from(prev.y) + i64::from(prev.height) {
                            return Some(prev_id);
                        }
                    }
                }
            }
            last = Some(child_id);
        }
        cur = descended?;
    }
}

pub(crate) fn resize_pane_absolute(
    tree: &mut Tree,
    target: PaneKey,
    axis: SplitAxis,
    spec: SizeSpec,
    window_extent: u32,
    minimum: Minimum,
) -> Result<Change, LayoutError> {
    if resize_too_large(window_extent, spec) {
        return Err(match axis {
            SplitAxis::LeftRight => LayoutError::WidthTooLarge,
            SplitAxis::TopBottom => LayoutError::HeightTooLarge,
        });
    }
    let Some(pane_id) = tree.find_pane(target) else {
        return Ok(Change::Noop);
    };
    let Some((child_id, _parent_id)) = find_matching_ancestor(tree, pane_id, axis) else {
        return Ok(Change::Noop);
    };
    let resolved =
        i64::try_from(resolve_size(window_extent, spec)).expect("resolved size fits i64");
    let cur = i64::from(tree.cell(child_id).extent(axis));
    let (active_child, delta) = if is_last_tiled(tree, child_id) {
        let Some(prev) = scan_tiled_prev(tree, child_id) else {
            return Ok(Change::Applied);
        };
        (prev, cur - resolved)
    } else {
        (child_id, resolved - cur)
    };
    resize_layout_loop(tree, active_child, axis, delta, minimum);
    tree.fix_offsets();
    Ok(Change::Applied)
}

fn find_matching_ancestor(
    tree: &Tree,
    mut cell_id: CellId,
    axis: SplitAxis,
) -> Option<(CellId, CellId)> {
    while let Some(parent_id) = tree.cell(cell_id).parent {
        if tree.cell(parent_id).node_axis() == Some(axis) {
            return Some((cell_id, parent_id));
        }
        cell_id = parent_id;
    }
    None
}

fn is_last_tiled(tree: &Tree, cell_id: CellId) -> bool {
    scan_tiled_next(tree, cell_id).is_none()
}

fn resize_layout_loop(
    tree: &mut Tree,
    child_id: CellId,
    axis: SplitAxis,
    delta: i64,
    minimum: Minimum,
) {
    if delta == 0 {
        return;
    }
    let needed = delta.unsigned_abs();
    if delta > 0 {
        resize_grow_donors(tree, child_id, axis, needed, minimum);
    } else {
        resize_shrink_donors(tree, child_id, axis, needed, minimum);
    }
}

fn resize_grow_donors(
    tree: &mut Tree,
    child_id: CellId,
    axis: SplitAxis,
    mut needed: u64,
    minimum: Minimum,
) {
    let mut forward = scan_tiled_next(tree, child_id);
    while needed > 0
        && let Some(donor) = forward
    {
        let next = scan_tiled_next(tree, donor);
        needed -= transfer_from_donor(tree, child_id, donor, axis, needed, minimum);
        forward = next;
    }
    let mut backward = scan_tiled_prev(tree, child_id);
    while needed > 0
        && let Some(donor) = backward
    {
        let prev = scan_tiled_prev(tree, donor);
        needed -= transfer_from_donor(tree, child_id, donor, axis, needed, minimum);
        backward = prev;
    }
}

fn resize_shrink_donors(
    tree: &mut Tree,
    child_id: CellId,
    axis: SplitAxis,
    mut needed: u64,
    minimum: Minimum,
) {
    let Some(recipient) = scan_tiled_next(tree, child_id) else {
        return;
    };
    let mut cur = Some(child_id);
    while needed > 0
        && let Some(donor) = cur
    {
        let prev = scan_tiled_prev(tree, donor);
        needed -= transfer_from_donor(tree, recipient, donor, axis, needed, minimum);
        cur = prev;
    }
}

fn transfer_from_donor(
    tree: &mut Tree,
    recipient: CellId,
    donor: CellId,
    axis: SplitAxis,
    needed: u64,
    minimum: Minimum,
) -> u64 {
    let avail = tree.check_resize_available(donor, axis, minimum);
    if avail == 0 {
        return 0;
    }
    let step = u32::try_from(u64::from(avail).min(needed)).expect("step fits u32");
    tree.grow(recipient, axis, step);
    tree.shrink(donor, axis, step, minimum);
    u64::from(step)
}

pub(crate) fn resize_window_tree(tree: &mut Tree, width: u32, height: u32, minimum: Minimum) {
    if tree.cell(tree.root).is_floating_pane() {
        return;
    }
    fit_axis(tree, SplitAxis::LeftRight, width, minimum);
    fit_axis(tree, SplitAxis::TopBottom, height, minimum);
    tree.fix_offsets();
}

fn fit_axis(tree: &mut Tree, axis: SplitAxis, target: u32, minimum: Minimum) {
    let root = tree.root;
    let current = tree.cell(root).extent(axis);
    if !tree.has_tiled(root) {
        if current < target {
            tree.cell_mut(root).set_extent(axis, target);
        }
        return;
    }
    if current <= target {
        tree.grow(root, axis, target - current);
    } else {
        let limit = tree.check_resize_available(root, axis, minimum);
        let delta = (current - target).min(limit);
        tree.shrink(root, axis, delta, minimum);
    }
}

pub(crate) fn swap_panes_in_tree(
    tree: &mut Tree,
    pane_order: &mut [PaneKey],
    z_order: &mut [PaneKey],
    source: PaneKey,
    target: PaneKey,
) -> Change {
    if !pane_order.contains(&source) || !pane_order.contains(&target) {
        return Change::Noop;
    }
    tree.remap_pane_ids(|id| swap_key(source, target, id));
    for id in pane_order.iter_mut() {
        *id = swap_key(source, target, *id);
    }
    for id in z_order.iter_mut() {
        *id = swap_key(source, target, *id);
    }
    Change::Applied
}

fn swap_key(source: PaneKey, target: PaneKey, id: PaneKey) -> PaneKey {
    if id == source {
        target
    } else if id == target {
        source
    } else {
        id
    }
}

pub(crate) fn rotate_in_tree(
    tree: &mut Tree,
    pane_order: &mut [PaneKey],
    direction: RotateDirection,
) {
    let len = pane_order.len();
    if len <= 1 {
        return;
    }
    let mut mapping: Vec<(PaneKey, PaneKey)> = Vec::with_capacity(len);
    for (pos, &id) in pane_order.iter().enumerate() {
        let next_pos = match direction {
            RotateDirection::Up => (pos + 1) % len,
            RotateDirection::Down => (pos + len - 1) % len,
        };
        mapping.push((id, pane_order[next_pos]));
    }
    crate::small_sort::sort_unstable_by_key(&mut mapping, |&(from, _)| from);
    tree.remap_pane_ids(|id| {
        mapping
            .binary_search_by_key(&id, |&(from, _)| from)
            .map_or(id, |idx| mapping[idx].1)
    });
    match direction {
        RotateDirection::Up => pane_order.rotate_left(1),
        RotateDirection::Down => pane_order.rotate_right(1),
    }
}

pub(crate) fn spread_in_tree(
    tree: &mut Tree,
    target: PaneKey,
    minimum: Minimum,
) -> (Change, Option<QuirkFix>) {
    let Some(pane_id) = tree.find_pane(target) else {
        return (Change::Noop, None);
    };
    let mut fix = None;
    let mut parent_opt = tree.cell(pane_id).parent;
    while let Some(parent_id) = parent_opt {
        let (changed, step_fix) = spread_parent(tree, parent_id, minimum);
        if fix.is_none() {
            fix = step_fix;
        }
        if changed {
            tree.fix_offsets();
            return (Change::Applied, fix);
        }
        parent_opt = tree.cell(parent_id).parent;
    }
    (Change::Noop, fix)
}

#[derive(Clone, Copy)]
struct SpreadChild {
    cell: CellId,
    current: u32,
    floor: u32,
    edge_row: u32,
}

fn spread_children(
    tree: &Tree,
    parent_id: CellId,
    axis: SplitAxis,
    minimum: Minimum,
) -> Vec<SpreadChild> {
    tree.tiled_children(parent_id)
        .into_iter()
        .map(|cell| {
            let child = tree.cell(cell);
            let current = child.extent(axis);
            let floor = if child.is_pane() {
                PANE_SIZE_MIN
            } else {
                current.saturating_sub(tree.check_resize_available(cell, axis, minimum))
            };
            let on_edge =
                axis == SplitAxis::TopBottom && tree.on_status_edge(cell, minimum.status_row);
            SpreadChild {
                cell,
                current,
                floor,
                edge_row: u32::from(on_edge),
            }
        })
        .collect()
}

fn spread_parent(tree: &mut Tree, parent_id: CellId, minimum: Minimum) -> (bool, Option<QuirkFix>) {
    let parent = tree.cell(parent_id);
    let Some(axis) = parent.node_axis() else {
        return (false, None);
    };
    let children = spread_children(tree, parent_id, axis, minimum);
    if children.len() <= 1 {
        return (false, None);
    }
    let on_edge =
        axis == SplitAxis::TopBottom && tree.on_status_edge(parent_id, minimum.status_row);
    let size = parent.extent(axis).saturating_sub(u32::from(on_edge));
    let Some(even) = spread_shares(&children, size, &[]) else {
        return (false, None);
    };
    let mut candidate = tree.clone();
    let changed = apply_spread(&mut candidate, &children, &even, axis, minimum);
    if !tree.spans_hold(parent_id) || candidate.spans_hold(parent_id) {
        *tree = candidate;
        return (changed, None);
    }
    let fix = Some(QuirkFix::SpreadSqueezesNestedSplit);
    let Some(held) = spread_shares_above_floors(&children, size) else {
        return (false, fix);
    };
    (apply_spread(tree, &children, &held, axis, minimum), fix)
}

fn spread_shares(children: &[SpreadChild], size: u32, held: &[bool]) -> Option<Vec<u32>> {
    let is_held = |index: usize| held.get(index).copied().unwrap_or(false);
    let borders = u32::try_from(children.len()).expect("child count fits u32") - 1;
    let mut available = size.checked_sub(borders)?;
    let mut free = 0_u32;
    for (index, child) in children.iter().enumerate() {
        if is_held(index) {
            available = available.checked_sub(child.floor.saturating_sub(child.edge_row))?;
        } else {
            free += 1;
        }
    }
    if free == 0 {
        return (available == 0).then(|| children.iter().map(|child| child.floor).collect());
    }
    let each = available / free;
    if each == 0 {
        return None;
    }
    let mut remainder = available % free;
    let mut shares = Vec::with_capacity(children.len());
    for (index, child) in children.iter().enumerate() {
        if is_held(index) {
            shares.push(child.floor);
            continue;
        }
        shares.push(each + child.edge_row + u32::from(remainder > 0));
        remainder = remainder.saturating_sub(1);
    }
    Some(shares)
}

fn spread_shares_above_floors(children: &[SpreadChild], size: u32) -> Option<Vec<u32>> {
    let mut held = vec![false; children.len()];
    loop {
        let shares = spread_shares(children, size, &held)?;
        let mut settled = true;
        for (index, child) in children.iter().enumerate() {
            if !held[index] && shares[index] < child.floor {
                held[index] = true;
                settled = false;
            }
        }
        if settled {
            return Some(shares);
        }
    }
}

fn apply_spread(
    tree: &mut Tree,
    children: &[SpreadChild],
    shares: &[u32],
    axis: SplitAxis,
    minimum: Minimum,
) -> bool {
    let mut changed = false;
    for (child, &share) in children.iter().zip(shares) {
        if share > child.current {
            tree.grow(child.cell, axis, share - child.current);
        } else if share < child.current {
            tree.shrink(child.cell, axis, child.current - share, minimum);
        }
        changed |= share != child.current;
    }
    changed
}

pub(crate) fn insert_pane_order(
    order: &mut Vec<PaneKey>,
    target: PaneKey,
    new_pane: PaneKey,
    side: SplitSide,
) {
    if let Some(pos) = order.iter().position(|&id| id == target) {
        let insert_at = match side {
            SplitSide::Before => pos,
            SplitSide::After => pos + 1,
        };
        order.insert(insert_at, new_pane);
    } else {
        order.push(new_pane);
    }
}

pub(crate) fn insert_full_pane_order(order: &mut Vec<PaneKey>, new_pane: PaneKey, side: SplitSide) {
    match side {
        SplitSide::Before => order.insert(0, new_pane),
        SplitSide::After => order.push(new_pane),
    }
}
