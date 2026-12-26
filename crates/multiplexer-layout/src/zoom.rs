use crate::{
    FloatingBorder, LayoutInvariantError, PaneKey, RotateDirection, SignedRect,
    floating::add_floating_cell_in_tree, tree::Tree,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaneMeta {
    pub(crate) pane: PaneKey,
    pub(crate) actual: SignedRect,
    pub(crate) border: FloatingBorder,
    pub(crate) over_zoom: bool,
    pub(crate) scrollbar: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ZoomState {
    pub(crate) zoomed_pane: PaneKey,
    pub(crate) live_tree: Tree,
    pub(crate) floats_ahead_before: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PushedZoom {
    pub(crate) restore: bool,
    pub(crate) was_zoomed: Option<PaneKey>,
}

pub(crate) fn find_meta(meta: &[PaneMeta], pane: PaneKey) -> Option<&PaneMeta> {
    meta.iter().find(|entry| entry.pane == pane)
}

pub(crate) fn find_meta_mut(meta: &mut [PaneMeta], pane: PaneKey) -> Option<&mut PaneMeta> {
    meta.iter_mut().find(|entry| entry.pane == pane)
}

pub(crate) fn build_zoom_live_tree(
    saved_tree: &Tree,
    pane_order: &[PaneKey],
    meta: &[PaneMeta],
    target: PaneKey,
    window_width: u32,
    window_height: u32,
) -> Tree {
    let mut live_tree = Tree::new_single(target, window_width, window_height);
    let target_live_id = live_tree.root;
    for &pane in pane_order {
        if pane == target {
            continue;
        }
        let is_over_zoom = find_meta(meta, pane).is_some_and(|entry| entry.over_zoom);
        if !is_over_zoom {
            continue;
        }
        let Some(saved_id) = saved_tree.find_pane(pane) else {
            continue;
        };
        if !saved_tree.cell(saved_id).is_floating_pane() {
            continue;
        }
        let rect = saved_tree.cell_signed_rect(saved_id);
        let new_id = add_floating_cell_in_tree(&mut live_tree, Some(target_live_id), pane, rect)
            .expect("over-zoom floating panes fit in live zoom tree");
        live_tree.set_saved_floating(new_id, saved_tree.saved_floating(saved_id));
    }
    live_tree.fix_offsets();
    live_tree
}

pub(crate) fn sync_over_zoom_to_saved(
    saved_tree: &mut Tree,
    zoom: &ZoomState,
    pane_order: &[PaneKey],
    meta: &[PaneMeta],
) {
    for &pane in pane_order {
        if pane == zoom.zoomed_pane {
            continue;
        }
        let is_over_zoom = find_meta(meta, pane).is_some_and(|entry| entry.over_zoom);
        if !is_over_zoom {
            continue;
        }
        let Some(saved_id) = saved_tree.find_pane(pane) else {
            continue;
        };
        let Some(live_id) = zoom.live_tree.find_pane(pane) else {
            continue;
        };
        let rect = zoom.live_tree.cell_signed_rect(live_id);
        saved_tree.set_cell_rect(saved_id, rect);
        saved_tree.set_saved_floating(saved_id, zoom.live_tree.saved_floating(live_id));
    }
}

pub(crate) fn restore_zoomed_in_z_order(
    z_order: &mut Vec<PaneKey>,
    saved_tree: &Tree,
    zoomed: PaneKey,
    active: PaneKey,
) {
    if !saved_tree.is_pane_floating(zoomed) {
        return;
    }
    if let Some(pos) = z_order.iter().position(|&id| id == zoomed) {
        z_order.remove(pos);
    }
    if zoomed == active {
        z_order.insert(0, zoomed);
    } else {
        let insert_at = z_order
            .iter()
            .position(|&pane| !saved_tree.is_pane_floating(pane))
            .unwrap_or(z_order.len());
        z_order.insert(insert_at, zoomed);
    }
}

pub(crate) fn fix_panes_actual(active_tree: &Tree, meta: &mut [PaneMeta], skip: Option<PaneKey>) {
    for entry in meta.iter_mut() {
        if skip == Some(entry.pane) {
            continue;
        }
        if let Some(id) = active_tree.find_pane(entry.pane) {
            entry.actual = active_tree.cell_signed_rect(id);
        }
    }
}

pub(crate) fn rotate_panes_actual(
    before: &[PaneKey],
    meta: &mut [PaneMeta],
    direction: RotateDirection,
) {
    let len = before.len();
    if len <= 1 {
        return;
    }
    let old_rects: Vec<Option<SignedRect>> = before
        .iter()
        .map(|&pane| find_meta(meta, pane).map(|entry| entry.actual))
        .collect();
    for (pos, rect_opt) in old_rects.into_iter().enumerate() {
        let Some(rect) = rect_opt else {
            continue;
        };
        let next_pos = match direction {
            RotateDirection::Up => (pos + 1) % len,
            RotateDirection::Down => (pos + len - 1) % len,
        };
        if let Some(entry) = find_meta_mut(meta, before[next_pos]) {
            entry.actual = rect;
        }
    }
}

pub(crate) fn pane_z_index_in_order(
    z_order: &[PaneKey],
    active_tree: &Tree,
    target: PaneKey,
) -> Option<u32> {
    let mut rank = 0_u32;
    for &pane in z_order {
        if pane == target {
            if !active_tree.is_pane_floating(target) {
                rank += 1;
            }
            return Some(rank);
        }
        if active_tree.is_pane_floating(pane) {
            rank += 1;
        }
    }
    None
}

pub(crate) fn cell_z_index_for_dump(
    z_order: &[PaneKey],
    saved_tree: &Tree,
    zoom: Option<&ZoomState>,
    active: PaneKey,
    pane: PaneKey,
    dumping_saved: bool,
) -> u32 {
    let mut rank = 0_u32;
    if dumping_saved
        && let Some(zstate) = zoom
        && zstate.zoomed_pane == active
        && saved_tree.is_pane_floating(active)
    {
        if pane == active {
            return 0;
        }
        rank = 1;
    }
    let tree_for_check = match (dumping_saved, zoom) {
        (true, _) | (false, None) => saved_tree,
        (false, Some(zstate)) => &zstate.live_tree,
    };
    for &other in z_order {
        if other == pane {
            break;
        }
        if tree_for_check.is_pane_floating(other) {
            rank += 1;
        }
    }
    rank
}

pub(crate) fn cell_z_index_before_zoom(
    z_order: &[PaneKey],
    saved_tree: &Tree,
    zoom: &ZoomState,
    pane: PaneKey,
) -> u32 {
    let mut others = z_order
        .iter()
        .filter(|&&other| other != zoom.zoomed_pane && saved_tree.is_pane_floating(other));
    let ahead = zoom.floats_ahead_before;
    if pane == zoom.zoomed_pane {
        return ahead.unwrap_or(0).min(to_rank(others.count()));
    }
    let rank = to_rank(others.position(|&other| other == pane).unwrap_or(0));
    rank + u32::from(ahead.is_some_and(|ahead| rank >= ahead))
}

fn to_rank(count: usize) -> u32 {
    u32::try_from(count).expect("a window holds fewer panes than u32::MAX")
}

pub(crate) fn check_zoom_invariants(
    saved_tree: &Tree,
    zoom: &ZoomState,
    sorted_panes: &[PaneKey],
    meta: &[PaneMeta],
    window_width: u32,
    window_height: u32,
) -> Result<(), LayoutInvariantError> {
    if sorted_panes.len() < 2 {
        return Err(LayoutInvariantError::ZoomStateInvalid);
    }
    if sorted_panes.binary_search(&zoom.zoomed_pane).is_err() {
        return Err(LayoutInvariantError::ZoomStateInvalid);
    }
    zoom.live_tree.check_tree_invariants()?;
    if !zoom.live_tree.has_tiled(zoom.live_tree.root) {
        return Err(LayoutInvariantError::ZoomStateInvalid);
    }
    let live_root = zoom.live_tree.cell(zoom.live_tree.root);
    if live_root.sx != window_width || live_root.sy != window_height {
        return Err(LayoutInvariantError::ZoomStateInvalid);
    }
    let live_panes = zoom.live_tree.all_panes_in_tree_order();
    let mut saw_zoomed = false;
    let mut live_floats = Vec::new();
    for (pane, rect, floating) in live_panes {
        if pane == zoom.zoomed_pane {
            if floating
                || rect
                    != (SignedRect {
                        x: 0,
                        y: 0,
                        width: window_width,
                        height: window_height,
                    })
            {
                return Err(LayoutInvariantError::ZoomStateInvalid);
            }
            saw_zoomed = true;
        } else {
            if !floating || !saved_tree.is_pane_floating(pane) {
                return Err(LayoutInvariantError::ZoomStateInvalid);
            }
            if !find_meta(meta, pane).is_some_and(|entry| entry.over_zoom) {
                return Err(LayoutInvariantError::ZoomStateInvalid);
            }
            live_floats.push(pane);
        }
    }
    if !saw_zoomed {
        return Err(LayoutInvariantError::ZoomStateInvalid);
    }
    crate::small_sort::sort_unstable(&mut live_floats);
    let mut expected_floats = Vec::new();
    for (pane, _, floating) in saved_tree.all_panes_in_tree_order() {
        if floating
            && pane != zoom.zoomed_pane
            && find_meta(meta, pane).is_some_and(|entry| entry.over_zoom)
        {
            expected_floats.push(pane);
        }
    }
    crate::small_sort::sort_unstable(&mut expected_floats);
    if live_floats != expected_floats {
        return Err(LayoutInvariantError::ZoomStateInvalid);
    }
    Ok(())
}
