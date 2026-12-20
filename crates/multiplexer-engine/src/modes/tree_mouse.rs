use multiplexer_modes::prompt::KeyOutcome as PromptKeyOutcome;
use multiplexer_modes::tree::{
    ChooserKind, ItemId, ItemPayload, KeyOutcome as TreeKeyOutcome, PreviewMode,
    PreviewScrollDirection, PreviewView, Tree, TreeItem, TreeLayoutMetrics,
};
use multiplexer_options::{Node as OptNode, WindowId as OptWindowId};
use multiplexer_state::{
    ClientId, PaneId, SessionId, WindowId,
    find::{self, FindState},
};
use multiplexer_text::key::KeyCode;
use multiplexer_view::format_width;

use crate::{
    mode_views::{
        SlotStrip, collect_session_preview_slots, collect_window_preview_slots, compute_slot_strip,
    },
    stores::Stores,
    view::{MenuBorderLines, effective_pane_signed_rect},
};

use super::drag::emit_window_redraws;
use super::exit::pop_pane_mode_restoring_zoom;
use super::menu::format_menu_item_display;
use super::mouse::{
    KEY_DOUBLECLICK1_PANE, KEY_FLAGS_MASK, KEY_MOUSEDOWN1_PANE, KEY_MOUSEDOWN3_PANE, cmd_mouse_at,
    is_mouse_button1_press_bits,
};
use super::options::read_choice_option;
use super::tree::{ChangedKeyFormatRebuild, process_tree_outcome};
use super::tree_items::{pane_item_id, window_item_id};
use super::{
    ActivePrompt, DIFF_TREE_PREVIEW_MOUSE_HIDDEN_PANE, DIFF_TREE_PREVIEW_MOUSE_PAST_END,
    DIFF_TREE_PREVIEW_MOUSE_STALE_SLOTS, KeyStepResult, MenuAction, MenuItemState, MenuState,
    ModeEvent, MouseEventData, PaneMode, TreeModeId, TreePromptEdge,
};

struct StaticMenuItem {
    name: Option<&'static [u8]>,
    key: KeyCode,
}

const MENU_KEY_ENTER: KeyCode = KeyCode::from_raw(0x000d);
const MENU_KEY_RIGHT: KeyCode = KeyCode::from_raw(0x000c_0002_0000_001e);
const MENU_KEY_DC4: KeyCode = KeyCode::from_raw(0x0014);

const fn static_menu_item(name: &'static [u8], key: KeyCode) -> StaticMenuItem {
    StaticMenuItem {
        name: Some(name),
        key,
    }
}

const fn static_menu_ascii(name: &'static [u8], byte: u8) -> StaticMenuItem {
    static_menu_item(
        name,
        KeyCode::from_raw(u64::from_le_bytes([byte, 0, 0, 0, 0, 0, 0, 0])),
    )
}

const STATIC_MENU_SEP: StaticMenuItem = StaticMenuItem {
    name: None,
    key: KeyCode::NONE,
};

const MODE_TREE_OUTSIDE_MENU: &[StaticMenuItem] = &[
    static_menu_ascii(b"Scroll Left", b'<'),
    static_menu_ascii(b"Scroll Right", b'>'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Cancel", b'q'),
];

const WINDOW_TREE_MENU: &[StaticMenuItem] = &[
    static_menu_item(b"Select", MENU_KEY_ENTER),
    static_menu_item(b"Expand", MENU_KEY_RIGHT),
    static_menu_ascii(b"Mark", b'm'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Tag", b't'),
    static_menu_item(b"Tag All", MENU_KEY_DC4),
    static_menu_ascii(b"Tag None", b'T'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Kill", b'x'),
    static_menu_ascii(b"Kill Tagged", b'X'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Cancel", b'q'),
];

const WINDOW_CLIENT_MENU: &[StaticMenuItem] = &[
    static_menu_ascii(b"Detach", b'd'),
    static_menu_ascii(b"Detach Tagged", b'D'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Tag", b't'),
    static_menu_item(b"Tag All", MENU_KEY_DC4),
    static_menu_ascii(b"Tag None", b'T'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Cancel", b'q'),
];

const WINDOW_BUFFER_MENU: &[StaticMenuItem] = &[
    static_menu_ascii(b"Paste", b'p'),
    static_menu_ascii(b"Paste Tagged", b'P'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Tag", b't'),
    static_menu_item(b"Tag All", MENU_KEY_DC4),
    static_menu_ascii(b"Tag None", b'T'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Delete", b'd'),
    static_menu_ascii(b"Delete Tagged", b'D'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Cancel", b'q'),
];

const WINDOW_CUSTOMIZE_MENU: &[StaticMenuItem] = &[
    static_menu_item(b"Select", MENU_KEY_ENTER),
    static_menu_ascii(b"Edit", b'e'),
    static_menu_item(b"Expand", MENU_KEY_RIGHT),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Tag", b't'),
    static_menu_item(b"Tag All", MENU_KEY_DC4),
    static_menu_ascii(b"Tag None", b'T'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Changed Only", b'C'),
    STATIC_MENU_SEP,
    static_menu_ascii(b"Cancel", b'q'),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum TreeMenuPlacement {
    OnRow,
    Outside,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotClamp {
    InRange,
    PastEnd,
}

enum TreeMouseAction {
    Outcome {
        outcome: TreeKeyOutcome,
        differences: [Option<&'static str>; 2],
    },
    OpenMenu {
        x: u32,
        y: u32,
        line: u32,
        placement: TreeMenuPlacement,
    },
}

const fn mouse_outcome(outcome: TreeKeyOutcome) -> TreeMouseAction {
    TreeMouseAction::Outcome {
        outcome,
        differences: [None, None],
    }
}

#[derive(Clone, Copy)]
enum PreviewTarget {
    Session(SessionId),
    Window(SessionId, u32),
}

enum PreviewHit {
    Scroll(PreviewScrollDirection),
    Slot {
        slot: usize,
        c_slot: usize,
        clamp: SlotClamp,
    },
}

#[derive(Clone, Copy)]
enum PreviewResolution {
    None,
    Scroll(PreviewScrollDirection),
    Pick(ItemId),
}

#[derive(Clone, Copy)]
struct PreviewPressOutcome {
    resolution: PreviewResolution,
    differences: [Option<&'static str>; 2],
}

fn handle_tree_prompt_mouse(
    stores: &mut Stores,
    pane: PaneId,
    mouse: MouseEventData,
    coords: Option<(u32, u32)>,
    step: &mut KeyStepResult,
) -> bool {
    let Some(edge) = stores
        .modes
        .pane_prompt(pane)
        .and_then(ActivePrompt::tree_prompt_edge)
    else {
        return false;
    };
    if !is_mouse_button1_press_bits(mouse.b) {
        return false;
    }
    let Some((px, py)) = coords else {
        return false;
    };
    let Some(detail) = stores.state.pane_detail(pane) else {
        return false;
    };
    let Some(win) = stores.state.window(detail.window) else {
        return false;
    };
    let rect = effective_pane_signed_rect(stores, &win, &detail);
    let prompt_row = match edge {
        TreePromptEdge::Top => 0,
        TreePromptEdge::Bottom => rect.height.saturating_sub(1),
    };
    if py != prompt_row {
        return false;
    }
    let Some((outcome, closed, prompt_type)) = stores.modes.pane_prompt_mut(pane).map(|active| {
        let outcome = active.prompt_mut().click(px, rect.width);
        (outcome, active.prompt().is_closed(), active.prompt_type())
    }) else {
        return false;
    };
    if matches!(outcome, PromptKeyOutcome::Changed) {
        emit_window_redraws(stores, detail.window, step);
    }
    if closed {
        let _ = stores.modes.take_pane_prompt(pane);
        stores
            .modes
            .push_event(ModeEvent::PromptClosed { pane, prompt_type });
        emit_window_redraws(stores, detail.window, step);
    }
    !matches!(outcome, PromptKeyOutcome::NotHandled)
}

pub(super) fn handle_tree_mode_mouse(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    key: KeyCode,
    mouse: Option<MouseEventData>,
    step: &mut KeyStepResult,
) {
    let empty = stores
        .modes
        .pane_tree_state(pane)
        .is_some_and(|ts| ts.tree.line_count() == 0);
    if empty {
        pop_pane_mode_restoring_zoom(stores, pane, step);
        return;
    }
    let Some(m) = mouse else {
        return;
    };
    let coords = cmd_mouse_at(stores, pane, m);
    if handle_tree_prompt_mouse(stores, pane, m, coords, step) {
        return;
    }
    let (pane_w, pane_h, host_window) = stores.state.pane(pane).map_or((80, 24, None), |p| {
        (p.rect.width, p.rect.height, Some(p.window))
    });
    let action = compute_tree_mouse_action(stores, pane, host_window, pane_w, pane_h, key, coords);
    match action {
        TreeMouseAction::Outcome {
            outcome,
            differences,
        } => {
            for diff in differences.into_iter().flatten() {
                step.push_difference(diff);
            }
            process_tree_outcome(
                stores,
                client,
                pane,
                outcome,
                ChangedKeyFormatRebuild::KeepOffset,
                step,
            );
        }
        TreeMouseAction::OpenMenu {
            x,
            y,
            line,
            placement,
        } => {
            open_tree_mode_menu(stores, client, pane, x, y, line, placement, step);
        }
    }
}

fn compute_tree_mouse_action(
    stores: &mut Stores,
    pane: PaneId,
    host_window: Option<WindowId>,
    pane_w: u32,
    pane_h: u32,
    key: KeyCode,
    coords: Option<(u32, u32)>,
) -> TreeMouseAction {
    let base = key.raw() & !KEY_FLAGS_MASK;
    let metrics = {
        let Some(PaneMode::Tree(tree_state)) = stores
            .modes
            .pane_mut(pane)
            .and_then(|p| p.stack.last_mut())
            .map(|e| &mut e.mode)
        else {
            return mouse_outcome(TreeKeyOutcome::Unchanged);
        };
        if tree_state.tree.line_count() == 0 {
            return mouse_outcome(TreeKeyOutcome::Closed);
        }
        if tree_state.tree.help_visible() {
            return mouse_outcome(TreeKeyOutcome::Unchanged);
        }
        if base != KEY_MOUSEDOWN1_PANE
            && base != KEY_MOUSEDOWN3_PANE
            && base != KEY_DOUBLECLICK1_PANE
        {
            return mouse_outcome(TreeKeyOutcome::Unchanged);
        }
        if pane_w > 0
            && pane_h > 0
            && (pane_w != tree_state.tree.width() || pane_h != tree_state.tree.height())
            && tree_state.tree.resize(pane_w, pane_h).is_err()
        {
            return mouse_outcome(TreeKeyOutcome::Unchanged);
        }
        tree_state.tree.layout_metrics(pane_w, pane_h)
    };
    let Some((px, py)) = coords else {
        return mouse_outcome(TreeKeyOutcome::Unchanged);
    };
    if py > metrics.tree_height {
        return handle_tree_below_list_mouse(stores, pane, host_window, px, py, base, &metrics);
    }
    handle_tree_list_mouse(stores, pane, px, py, base, &metrics)
}

fn handle_tree_list_mouse(
    stores: &mut Stores,
    pane: PaneId,
    px: u32,
    py: u32,
    base: u64,
    metrics: &TreeLayoutMetrics,
) -> TreeMouseAction {
    let Some(PaneMode::Tree(tree_state)) = stores
        .modes
        .pane_mut(pane)
        .and_then(|p| p.stack.last_mut())
        .map(|e| &mut e.mode)
    else {
        return mouse_outcome(TreeKeyOutcome::Unchanged);
    };
    let line_count = tree_state.tree.line_count();
    let target_line = metrics.offset.saturating_add(py);
    if target_line < line_count {
        let moved = tree_state.tree.select_line(target_line);
        if base == KEY_DOUBLECLICK1_PANE {
            return mouse_outcome(tree_state.tree.activate_current());
        }
        if base == KEY_MOUSEDOWN3_PANE {
            return TreeMouseAction::OpenMenu {
                x: px,
                y: py,
                line: target_line,
                placement: TreeMenuPlacement::OnRow,
            };
        }
        return mouse_outcome(moved);
    }
    if base == KEY_MOUSEDOWN3_PANE {
        let line = tree_state.tree.current_line().unwrap_or(0);
        return TreeMouseAction::OpenMenu {
            x: px,
            y: py,
            line,
            placement: TreeMenuPlacement::OnRow,
        };
    }
    mouse_outcome(TreeKeyOutcome::Unchanged)
}

fn handle_tree_below_list_mouse(
    stores: &mut Stores,
    pane: PaneId,
    host_window: Option<WindowId>,
    px: u32,
    py: u32,
    base: u64,
    metrics: &TreeLayoutMetrics,
) -> TreeMouseAction {
    if base == KEY_MOUSEDOWN3_PANE {
        let line = stores
            .modes
            .pane(pane)
            .and_then(|p| p.stack.last())
            .and_then(|e| match &e.mode {
                PaneMode::Tree(ts) => {
                    let candidate = metrics.offset.saturating_add(py);
                    if candidate < ts.tree.line_count() {
                        Some(candidate)
                    } else {
                        ts.tree.current_line()
                    }
                }
                _ => None,
            })
            .unwrap_or(0);
        return TreeMouseAction::OpenMenu {
            x: px,
            y: py,
            line,
            placement: TreeMenuPlacement::Outside,
        };
    }
    if base != KEY_MOUSEDOWN1_PANE {
        return mouse_outcome(TreeKeyOutcome::Unchanged);
    }
    let press = resolve_tree_preview_press(stores, pane, host_window, px, metrics);
    let outcome = apply_tree_preview_resolution(stores, pane, press.resolution);
    TreeMouseAction::Outcome {
        outcome,
        differences: press.differences,
    }
}

fn resolve_preview_target(stores: &Stores, tree: &Tree) -> Option<PreviewTarget> {
    match tree.current_preview_item() {
        Some((_, _, ItemPayload::Tree(TreeItem::Session { session_id, .. }))) => {
            let sid = SessionId::new(*session_id);
            stores
                .state
                .session(sid)
                .map(|_| PreviewTarget::Session(sid))
        }
        Some((
            _,
            _,
            ItemPayload::Tree(TreeItem::Window {
                session_id,
                window_index,
                ..
            }),
        )) => {
            let sid = SessionId::new(*session_id);
            stores
                .state
                .window_link(sid, *window_index)
                .and_then(|link| stores.state.window(link.window))
                .map(|_| PreviewTarget::Window(sid, *window_index))
        }
        _ => None,
    }
}

fn resolve_tree_preview_press(
    stores: &Stores,
    pane: PaneId,
    host_window: Option<WindowId>,
    px: u32,
    metrics: &TreeLayoutMetrics,
) -> PreviewPressOutcome {
    let none = PreviewPressOutcome {
        resolution: PreviewResolution::None,
        differences: [None, None],
    };
    let stale = PreviewPressOutcome {
        resolution: PreviewResolution::None,
        differences: [Some(DIFF_TREE_PREVIEW_MOUSE_STALE_SLOTS), None],
    };
    let Some(PaneMode::Tree(tree_state)) = stores
        .modes
        .pane(pane)
        .and_then(|p| p.stack.last())
        .map(|e| &e.mode)
    else {
        return none;
    };
    if !matches!(tree_state.tree.kind(), ChooserKind::Tree(_))
        || tree_state.tree.preview() == PreviewMode::Off
    {
        return none;
    }
    if tree_state.tree.preview_view() != PreviewView::Preview {
        return stale;
    }
    let Some(inner) = metrics.preview_inner else {
        return stale;
    };
    let Some(target) = resolve_preview_target(stores, &tree_state.tree) else {
        return stale;
    };
    let click = PreviewClickBox {
        offset: tree_state.tree.preview_offset(),
        inner_x: inner.x,
        inner_width: inner.width,
        click_x: px,
    };
    let hidden_host = tree_state
        .hide_preview_this_pane
        .then_some(host_window.map(|w| (w, pane)))
        .flatten();
    match target {
        PreviewTarget::Session(sid) => {
            resolve_session_preview_hit(stores, &tree_state.tree, sid, click)
        }
        PreviewTarget::Window(sid, win_idx) => {
            resolve_window_preview_hit(stores, &tree_state.tree, hidden_host, sid, win_idx, click)
        }
    }
}

#[derive(Clone, Copy)]
struct PreviewClickBox {
    offset: i32,
    inner_x: u32,
    inner_width: u32,
    click_x: u32,
}

fn resolve_session_preview_hit(
    stores: &Stores,
    tree: &Tree,
    sid: SessionId,
    click: PreviewClickBox,
) -> PreviewPressOutcome {
    let mut links = Vec::new();
    let Some(slots) = collect_session_preview_slots(stores, sid, &mut links) else {
        return PreviewPressOutcome {
            resolution: PreviewResolution::None,
            differences: [Some(DIFF_TREE_PREVIEW_MOUSE_STALE_SLOTS), None],
        };
    };
    let Some(strip) =
        compute_slot_strip(links.len(), slots.current, click.offset, click.inner_width)
    else {
        return PreviewPressOutcome {
            resolution: PreviewResolution::None,
            differences: [Some(DIFF_TREE_PREVIEW_MOUSE_STALE_SLOTS), None],
        };
    };
    match preview_strip_hit(click.click_x, click.inner_x, click.inner_width, &strip) {
        Some(PreviewHit::Scroll(dir)) => PreviewPressOutcome {
            resolution: PreviewResolution::Scroll(dir),
            differences: [None, None],
        },
        Some(PreviewHit::Slot {
            slot,
            c_slot,
            clamp,
        }) => {
            let lib_id = links.get(slot).map(|l| window_item_id(sid, l.index));
            let c_id = links.get(c_slot).map(|l| window_item_id(sid, l.index));
            let lib_resolved = lib_id.filter(|&id| tree.contains_item(id));
            let c_resolved = c_id.filter(|&id| tree.contains_item(id));
            let diff = (clamp == SlotClamp::PastEnd && lib_resolved != c_resolved)
                .then_some(DIFF_TREE_PREVIEW_MOUSE_PAST_END);
            PreviewPressOutcome {
                resolution: lib_id.map_or(PreviewResolution::None, PreviewResolution::Pick),
                differences: [diff, None],
            }
        }
        None => PreviewPressOutcome {
            resolution: PreviewResolution::None,
            differences: [None, None],
        },
    }
}

fn resolve_window_preview_hit(
    stores: &Stores,
    tree: &Tree,
    hidden_host: Option<(WindowId, PaneId)>,
    sid: SessionId,
    window_index: u32,
    click: PreviewClickBox,
) -> PreviewPressOutcome {
    let Some(link) = stores.state.window_link(sid, window_index) else {
        return PreviewPressOutcome {
            resolution: PreviewResolution::None,
            differences: [Some(DIFF_TREE_PREVIEW_MOUSE_STALE_SLOTS), None],
        };
    };
    let mut panes = Vec::new();
    let Some(slots) = collect_window_preview_slots(stores, link.window, hidden_host, &mut panes)
    else {
        return PreviewPressOutcome {
            resolution: PreviewResolution::None,
            differences: [Some(DIFF_TREE_PREVIEW_MOUSE_STALE_SLOTS), None],
        };
    };
    let Some(strip) =
        compute_slot_strip(panes.len(), slots.current, click.offset, click.inner_width)
    else {
        return PreviewPressOutcome {
            resolution: PreviewResolution::None,
            differences: [Some(DIFF_TREE_PREVIEW_MOUSE_STALE_SLOTS), None],
        };
    };
    match preview_strip_hit(click.click_x, click.inner_x, click.inner_width, &strip) {
        Some(PreviewHit::Scroll(dir)) => PreviewPressOutcome {
            resolution: PreviewResolution::Scroll(dir),
            differences: [None, None],
        },
        Some(PreviewHit::Slot {
            slot,
            c_slot,
            clamp,
        }) => {
            let mut all_panes = Vec::new();
            stores
                .state
                .collect_window_panes(link.window, &mut all_panes);
            let lib_id = panes.get(slot).copied().map(|pid| pane_item_id(sid, pid));
            let differences =
                window_preview_slot_differences(tree, sid, &panes, &all_panes, slot, c_slot, clamp);
            PreviewPressOutcome {
                resolution: lib_id.map_or(PreviewResolution::None, PreviewResolution::Pick),
                differences,
            }
        }
        None => PreviewPressOutcome {
            resolution: PreviewResolution::None,
            differences: [None, None],
        },
    }
}

fn window_preview_slot_differences(
    tree: &Tree,
    sid: SessionId,
    drawn_panes: &[PaneId],
    all_panes: &[PaneId],
    slot: usize,
    c_slot: usize,
    clamp: SlotClamp,
) -> [Option<&'static str>; 2] {
    let resolve = |list: &[PaneId], idx: usize| {
        list.get(idx)
            .copied()
            .map(|pid| pane_item_id(sid, pid))
            .filter(|&id| tree.contains_item(id))
    };
    let lib_resolved = resolve(drawn_panes, slot);
    let c_resolved = resolve(all_panes, c_slot);
    if lib_resolved == c_resolved {
        return [None, None];
    }
    let c_no_past_end = resolve(all_panes, slot);
    let c_no_hidden = resolve(drawn_panes, c_slot);
    let mut past_end = clamp == SlotClamp::PastEnd && c_resolved != c_no_past_end;
    let mut hidden = c_resolved != c_no_hidden;
    if !past_end && !hidden {
        past_end = clamp == SlotClamp::PastEnd;
        hidden = !past_end;
    }
    match (past_end, hidden) {
        (true, true) => [
            Some(DIFF_TREE_PREVIEW_MOUSE_PAST_END),
            Some(DIFF_TREE_PREVIEW_MOUSE_HIDDEN_PANE),
        ],
        (true, false) => [Some(DIFF_TREE_PREVIEW_MOUSE_PAST_END), None],
        (false, true) => [Some(DIFF_TREE_PREVIEW_MOUSE_HIDDEN_PANE), None],
        (false, false) => [None, None],
    }
}

fn preview_strip_hit(
    px: u32,
    inner_x: u32,
    inner_width: u32,
    strip: &SlotStrip,
) -> Option<PreviewHit> {
    if strip.left && px <= inner_x.saturating_add(2) {
        return Some(PreviewHit::Scroll(PreviewScrollDirection::Left));
    }
    if strip.right && px >= inner_x.saturating_add(inner_width).saturating_sub(3) {
        return Some(PreviewHit::Scroll(PreviewScrollDirection::Right));
    }
    if strip.end == 0 || strip.each == 0 {
        return None;
    }
    let adj_x = if strip.left {
        px.saturating_sub(inner_x.saturating_add(2))
    } else {
        px.saturating_sub(1)
    };
    let offset = if adj_x == 0 {
        0usize
    } else {
        usize::try_from(adj_x.div_euclid(strip.each)).unwrap_or(usize::MAX)
    };
    let raw_target = strip.start.saturating_add(offset);
    let last_slot = strip.end.saturating_sub(1);
    if adj_x > 0 && raw_target >= strip.end {
        let (c_slot, clamp) = if strip.start > 0 {
            (strip.start.saturating_add(last_slot), SlotClamp::PastEnd)
        } else {
            (last_slot, SlotClamp::InRange)
        };
        return Some(PreviewHit::Slot {
            slot: last_slot,
            c_slot,
            clamp,
        });
    }
    Some(PreviewHit::Slot {
        slot: raw_target,
        c_slot: raw_target,
        clamp: SlotClamp::InRange,
    })
}

fn apply_tree_preview_resolution(
    stores: &mut Stores,
    pane: PaneId,
    resolution: PreviewResolution,
) -> TreeKeyOutcome {
    let Some(PaneMode::Tree(tree_state)) = stores
        .modes
        .pane_mut(pane)
        .and_then(|p| p.stack.last_mut())
        .map(|e| &mut e.mode)
    else {
        return TreeKeyOutcome::Unchanged;
    };
    match resolution {
        PreviewResolution::None => TreeKeyOutcome::Unchanged,
        PreviewResolution::Scroll(dir) => tree_state.tree.scroll_preview(dir),
        PreviewResolution::Pick(id) => {
            tree_state.tree.expand_current();
            let _ = tree_state.tree.select_item(id);
            tree_state.tree.activate_current()
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "opens a chooser button-3 menu matching mode_tree_display_menu"
)]
fn open_tree_mode_menu(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    x: u32,
    y: u32,
    line: u32,
    placement: TreeMenuPlacement,
    step: &mut KeyStepResult,
) {
    let Some((chooser_id, static_items, title)) =
        resolve_tree_menu_spec(stores, pane, line, placement)
    else {
        return;
    };
    let client_width = stores.client_meta(client).map_or(80, |m| m.width);
    let (items, content_width) = build_static_menu_items(static_items, &title, client_width);
    let box_w = content_width.saturating_add(4);
    let box_h = u32::try_from(items.len()).unwrap_or(0).saturating_add(2);
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let raw_x = x
        .saturating_sub(box_w.div_euclid(2))
        .saturating_add(pane_snap.rect.x);
    let raw_y = y.saturating_add(pane_snap.rect.y);
    let (win_id, target_fs) = resolve_menu_window_target(stores, client, pane_snap.window);
    let (px, py) = clamp_menu_to_window(stores, win_id, raw_x, raw_y, box_w, box_h);
    stores.set_window_menu_last_pos(win_id, px, py);
    let win_node = OptNode::Window(OptWindowId(win_id.raw()));
    let choice = read_choice_option(&stores.options, win_node, b"menu-border-lines").unwrap_or(0);
    let menu = MenuState {
        title,
        items,
        content_width,
        x: px,
        y: py,
        width: box_w,
        height: box_h,
        border_lines: MenuBorderLines::from_choice(choice),
        style_override: None,
        selected_style_override: None,
        border_style_override: None,
        choice: None,
        stay_open: false,
        no_mouse: false,
        target_fs,
        event_key: KeyCode::NONE,
        mouse_event: None,
        action: MenuAction::ModeTree {
            opener: client,
            pane,
            chooser_id,
            line,
        },
    };
    stores.modes.open_window_menu(win_id, menu);
    emit_window_redraws(stores, win_id, step);
}

fn resolve_tree_menu_spec(
    stores: &Stores,
    pane: PaneId,
    line: u32,
    placement: TreeMenuPlacement,
) -> Option<(TreeModeId, &'static [StaticMenuItem], Vec<u8>)> {
    let entry = stores.modes.pane(pane)?.stack.last()?;
    let PaneMode::Tree(tree_state) = &entry.mode else {
        return None;
    };
    let line_ref = tree_state.tree.visible_line_ref(line)?;
    let (static_items, title) = match placement {
        TreeMenuPlacement::Outside => (MODE_TREE_OUTSIDE_MENU, Vec::new()),
        TreeMenuPlacement::OnRow => {
            let items = match tree_state.tree.kind() {
                ChooserKind::Tree(_) => WINDOW_TREE_MENU,
                ChooserKind::Client => WINDOW_CLIENT_MENU,
                ChooserKind::Buffer => WINDOW_BUFFER_MENU,
                ChooserKind::Customize => WINDOW_CUSTOMIZE_MENU,
            };
            let mut title = Vec::with_capacity(15 + line_ref.name.len());
            title.extend_from_slice(b"#[align=centre]");
            title.extend_from_slice(line_ref.name);
            (items, title)
        }
    };
    Some((tree_state.id, static_items, title))
}

fn clamp_menu_to_window(
    stores: &Stores,
    win_id: WindowId,
    mut px: u32,
    mut py: u32,
    box_w: u32,
    box_h: u32,
) -> (u32, u32) {
    if let Some(win) = stores.state.window(win_id) {
        if box_w >= win.width {
            px = 0;
        } else if px.saturating_add(box_w) > win.width {
            px = win.width.saturating_sub(box_w);
        }
        if box_h >= win.height {
            py = 0;
        } else if py.saturating_add(box_h) > win.height {
            py = win.height.saturating_sub(box_h);
        }
    }
    (px, py)
}

fn build_static_menu_items(
    static_items: &[StaticMenuItem],
    title: &[u8],
    client_width: u32,
) -> (Vec<MenuItemState>, u32) {
    let mut items = Vec::with_capacity(static_items.len());
    let mut content_width = format_width(title).unwrap_or(0);
    for entry in static_items {
        let Some(name) = entry.name else {
            items.push(MenuItemState {
                name: None,
                display_name: None,
                key: KeyCode::NONE,
                command: None,
            });
            continue;
        };
        let display = format_menu_item_display(name, entry.key, client_width);
        let mut w = format_width(&display).unwrap_or(0);
        if display.first() == Some(&b'-') {
            w = w.saturating_sub(1);
        }
        content_width = content_width.max(w);
        items.push(MenuItemState {
            name: Some(name.to_vec()),
            display_name: Some(display),
            key: entry.key,
            command: None,
        });
    }
    (items, content_width)
}

fn resolve_menu_window_target(
    stores: &Stores,
    client: ClientId,
    fallback_window: WindowId,
) -> (WindowId, FindState) {
    let win_id = stores
        .client_current_window(client)
        .unwrap_or(fallback_window);
    let target_fs = find::from_window(&stores.state, win_id).unwrap_or_else(FindState::empty);
    (win_id, target_fs)
}
