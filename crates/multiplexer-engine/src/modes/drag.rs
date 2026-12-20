use multiplexer_input::DragCapture;
use multiplexer_lang::{Command, CommandKind};
use multiplexer_layout::{FloatingMoveSpec, PANE_SIZE_MIN, PositionSpec, ResizeAnchor, SplitAxis};
use multiplexer_modes::copy::Action as CopyAction;
use multiplexer_options::{Node as OptNode, PaneId as OptPaneId};
use multiplexer_state::{ClientId, PaneId, WindowId, find};

use crate::{
    context::{CommandContext, CommandResult},
    io::{ClientKind, RedrawScope, RequestKind},
    stores::Stores,
    view::MouseViewScratch,
};

use super::keys::deliver_pane_key;
use super::mouse::{cmd_mouse_at_pos, emit_copy_drag_action, mouse_to_window_coords};
use super::options::read_choice_option;
use super::{KeyStepResult, MouseDragKind, MouseEventData, PaneModeKind};

fn clear_client_drag(stores: &mut Stores, client: ClientId) {
    if let Some(cm) = stores.modes.client_mut(client) {
        cm.mouse_drag = None;
        cm.routing = cm.routing.with_drag_capture(DragCapture::Inactive);
    }
}

pub(super) fn set_client_drag(stores: &mut Stores, client: ClientId, drag: MouseDragKind) {
    let cm = stores.modes.client_mut_or_insert(client);
    cm.mouse_drag = Some(drag);
    cm.routing = cm.routing.with_drag_capture(DragCapture::Active);
}

pub(super) fn emit_window_redraws(stores: &Stores, window: WindowId, step: &mut KeyStepResult) {
    let mut panes_changed = false;
    for &event in stores.state.events() {
        if let multiplexer_state::StateEvent::PaneResized {
            pane,
            width,
            height,
            ..
        } = event
        {
            step.push_request(RequestKind::ResizePane {
                pane,
                width,
                height,
            });
            panes_changed = true;
        }
    }
    let _ = panes_changed;
    for meta in &stores.clients {
        if meta.kind != ClientKind::Terminal {
            continue;
        }
        if let Some(sid) = stores.state.client(meta.id).and_then(|c| c.session)
            && let Some(sess) = stores.state.session(sid)
            && stores
                .state
                .window_link(sid, sess.current_window_index)
                .is_some_and(|link| link.window == window)
        {
            step.push_request(RequestKind::RedrawClient {
                client: meta.id,
                scope: RedrawScope::All,
            });
        }
    }
}

pub(super) fn apply_mouse_drag_update(
    stores: &mut Stores,
    client: ClientId,
    drag: MouseDragKind,
    m: MouseEventData,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) {
    match drag {
        MouseDragKind::ResizeTiled { window } => {
            if !apply_mouse_resize_tiled(stores, window, m, mouse_scratch.pane_ids_mut(), step) {
                clear_client_drag(stores, client);
            }
        }
        MouseDragKind::ResizeMoveFloating { window, pane } => {
            if !apply_mouse_resize_move_floating(stores, window, pane, m, step) {
                clear_client_drag(stores, client);
            }
        }
        MouseDragKind::MoveFloating { window, pane } => {
            if !apply_mouse_move_floating(stores, window, pane, m, step) {
                clear_client_drag(stores, client);
            }
        }
        MouseDragKind::NewFloatingPane { window, pane } => {
            let (start_x, start_y) = stores
                .modes
                .client(client)
                .map_or((0, 0), |cm| (cm.drag_start_x, cm.drag_start_y));
            if !apply_mouse_new_floating(stores, window, pane, start_x, start_y, m, step) {
                clear_client_drag(stores, client);
            }
        }
        MouseDragKind::CopyDrag { pane } => {
            if !stores
                .modes
                .pane_top_mode(pane)
                .is_some_and(PaneModeKind::is_copy_or_view)
            {
                clear_client_drag(stores, client);
            } else if let Some((px, py)) = cmd_mouse_at_pos(stores, pane, m, false) {
                emit_copy_drag_action(
                    stores,
                    pane,
                    CopyAction::MouseDragUpdate { x: px, y: py },
                    step,
                );
            }
        }
    }
}

fn mouse_resize_window_coords(m: MouseEventData, raw_x: u32, raw_y: u32) -> (u32, u32) {
    let x = raw_x.saturating_add(m.ox);
    let mut y = raw_y.saturating_add(m.oy);
    if let Some(sr) = m.status_row {
        if sr == 0 && y >= m.status_lines {
            y = y.saturating_sub(m.status_lines);
        } else if sr > 0 && y >= sr {
            y = sr.saturating_sub(1);
        }
    }
    (x, y)
}

fn apply_mouse_resize_tiled(
    stores: &mut Stores,
    window: WindowId,
    m: MouseEventData,
    _pane_ids: &mut Vec<PaneId>,
    step: &mut KeyStepResult,
) -> bool {
    if stores.state.window(window).is_none() {
        return false;
    }
    let (x, y) = mouse_resize_window_coords(m, m.x, m.y);
    let (lx, ly) = mouse_resize_window_coords(m, m.lx, m.ly);
    if matches!(
        stores.state.resize_window_by_border(window, lx, ly, x, y),
        Ok(true)
    ) {
        emit_window_redraws(stores, window, step);
    }
    true
}

fn apply_mouse_move_floating(
    stores: &mut Stores,
    window: WindowId,
    pane: PaneId,
    m: MouseEventData,
    step: &mut KeyStepResult,
) -> bool {
    if !stores.state.pane_is_floating(window, pane) {
        return false;
    }
    let (x, y) = mouse_to_window_coords(m, m.x, m.y);
    let (lx, ly) = mouse_to_window_coords(m, m.lx, m.ly);
    if x == lx && y == ly {
        return true;
    }
    let Some(detail) = stores.state.pane_detail(pane) else {
        return false;
    };
    let next_x = i32::try_from(i64::from(detail.raw.x) + (x - lx)).unwrap_or(0);
    let next_y = i32::try_from(i64::from(detail.raw.y) + (y - ly)).unwrap_or(0);
    let spec = FloatingMoveSpec {
        x: Some(PositionSpec::Cells(next_x)),
        y: Some(PositionSpec::Cells(next_y)),
        dx: 0,
        dy: 0,
    };
    if stores.state.move_floating_pane(window, pane, spec).is_ok() {
        emit_window_redraws(stores, window, step);
    }
    true
}

fn apply_mouse_resize_move_floating(
    stores: &mut Stores,
    window: WindowId,
    pane: PaneId,
    m: MouseEventData,
    step: &mut KeyStepResult,
) -> bool {
    if !stores.state.pane_is_floating(window, pane) {
        return false;
    }
    let Some(detail) = stores.state.pane_detail(pane) else {
        return false;
    };
    let (x, y) = mouse_to_window_coords(m, m.x, m.y);
    let (lx, ly) = mouse_to_window_coords(m, m.lx, m.ly);
    let px = i64::from(detail.raw.x);
    let py = i64::from(detail.raw.y);
    let left = px - 1;
    let right = px + i64::from(detail.raw.width);
    let top = py - 1;
    let bottom = py + i64::from(detail.raw.height);
    let on_left_corner = lx == left || lx == left + 1;
    let on_right_corner = lx == right || lx == right + 1;

    let changed = if (on_left_corner || on_right_corner) && (ly == top || ly == bottom) {
        let (dx, ha) = if on_left_corner {
            (lx - x, ResizeAnchor::End)
        } else {
            (x - lx, ResizeAnchor::Start)
        };
        let (dy, va) = if ly == top {
            (ly - y, ResizeAnchor::End)
        } else {
            (y - ly, ResizeAnchor::Start)
        };
        let horiz = resize_float_delta(stores, window, pane, SplitAxis::LeftRight, dx, ha);
        let vert = resize_float_delta(stores, window, pane, SplitAxis::TopBottom, dy, va);
        horiz || vert
    } else if lx == right || lx == left {
        let (dx, ha) = if lx == left {
            (lx - x, ResizeAnchor::End)
        } else {
            (x - lx, ResizeAnchor::Start)
        };
        resize_float_delta(stores, window, pane, SplitAxis::LeftRight, dx, ha)
    } else if ly == bottom {
        resize_float_delta(
            stores,
            window,
            pane,
            SplitAxis::TopBottom,
            y - ly,
            ResizeAnchor::Start,
        )
    } else if ly == top {
        let spec = FloatingMoveSpec {
            x: Some(PositionSpec::Cells(
                i32::try_from(px + (x - lx)).unwrap_or(0),
            )),
            y: Some(PositionSpec::Cells(i32::try_from(y + 1).unwrap_or(0))),
            dx: 0,
            dy: 0,
        };
        stores.state.move_floating_pane(window, pane, spec).is_ok()
    } else {
        false
    };
    if changed {
        emit_window_redraws(stores, window, step);
    }
    true
}

fn resize_float_delta(
    stores: &mut Stores,
    window: WindowId,
    pane: PaneId,
    axis: SplitAxis,
    delta: i64,
    anchor: ResizeAnchor,
) -> bool {
    if delta == 0 {
        return false;
    }
    stores
        .state
        .resize_floating_pane_delta(window, pane, axis, delta, anchor)
        .is_ok()
}

fn apply_mouse_new_floating(
    stores: &mut Stores,
    window: WindowId,
    pane: PaneId,
    start_x: u32,
    start_y: u32,
    m: MouseEventData,
    step: &mut KeyStepResult,
) -> bool {
    if !stores.state.pane_is_floating(window, pane) {
        return false;
    }
    let (x, y) = mouse_to_window_coords(m, m.x, m.y);
    let sx0 = i64::from(start_x);
    let sy0 = i64::from(start_y);
    let border = i64::from(
        read_choice_option(
            &stores.options,
            OptNode::Pane(OptPaneId(pane.raw())),
            b"pane-border-lines",
        )
        .unwrap_or(0)
            != 6,
    );
    let (xoff, width) = if x >= sx0 {
        (sx0 + border, (x - sx0 + 1).max(i64::from(PANE_SIZE_MIN)))
    } else {
        let w = (sx0 - x + 1).max(i64::from(PANE_SIZE_MIN));
        (sx0 - w + 1 + border, w)
    };
    let (yoff, height) = if y >= sy0 {
        (sy0 + border, (y - sy0 + 1).max(i64::from(PANE_SIZE_MIN)))
    } else {
        let h = (sy0 - y + 1).max(i64::from(PANE_SIZE_MIN));
        (sy0 - h + 1 + border, h)
    };
    let w_u32 = u32::try_from(width).unwrap_or(PANE_SIZE_MIN);
    let h_u32 = u32::try_from(height).unwrap_or(PANE_SIZE_MIN);
    let _ = stores
        .state
        .move_floating_pane(
            window,
            pane,
            FloatingMoveSpec {
                x: Some(PositionSpec::Cells(i32::try_from(xoff).unwrap_or(0))),
                y: Some(PositionSpec::Cells(i32::try_from(yoff).unwrap_or(0))),
                dx: 0,
                dy: 0,
            },
        )
        .ok();
    let _ = stores
        .state
        .resize_floating_pane_to(
            window,
            pane,
            SplitAxis::LeftRight,
            multiplexer_layout::SizeSpec::Cells(w_u32),
        )
        .ok();
    let _ = stores
        .state
        .resize_floating_pane_to(
            window,
            pane,
            SplitAxis::TopBottom,
            multiplexer_layout::SizeSpec::Cells(h_u32),
        )
        .ok();
    emit_window_redraws(stores, window, step);
    true
}

pub(crate) fn exec_send_keys_mouse(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(m) = ctx.mouse_event() else {
        return CommandResult::Error(b"no mouse target".to_vec());
    };
    let Some(fs) = find::resolve_from_mouse(ctx.state(), m.target) else {
        return CommandResult::Error(b"no mouse target".to_vec());
    };
    let Some(pane) = fs.pane else {
        return CommandResult::Error(b"no mouse target".to_vec());
    };
    let client = ctx
        .target_client()
        .or(ctx.client())
        .unwrap_or(ClientId::new(0));
    let mut step = KeyStepResult::default();
    deliver_pane_key(ctx.stores_mut(), client, pane, m.key, Some(m), &mut step);
    apply_key_step_in_context(ctx, step)
}

pub(crate) fn exec_resize_pane_mouse(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(m) = ctx.mouse_event() else {
        return CommandResult::Done;
    };
    let Some(client) = ctx.client() else {
        return CommandResult::Done;
    };
    let Some(fs) = find::resolve_from_mouse(ctx.state(), m.target) else {
        return CommandResult::Done;
    };
    let (Some(sid), Some(window), Some(pane)) = (fs.session, fs.window, fs.pane) else {
        return CommandResult::Done;
    };
    if ctx.state().client(client).and_then(|c| c.session) != Some(sid) {
        return CommandResult::Done;
    }
    let mut step = KeyStepResult::default();
    if ctx.state().pane_is_floating(window, pane) {
        let _ = ctx.state_mut().select_pane(window, pane).ok();
        set_client_drag(
            ctx.stores_mut(),
            client,
            MouseDragKind::ResizeMoveFloating { window, pane },
        );
        let _ = apply_mouse_resize_move_floating(ctx.stores_mut(), window, pane, m, &mut step);
    } else {
        set_client_drag(
            ctx.stores_mut(),
            client,
            MouseDragKind::ResizeTiled { window },
        );
        let mut pane_ids = Vec::new();
        let _ = apply_mouse_resize_tiled(ctx.stores_mut(), window, m, &mut pane_ids, &mut step);
    }
    apply_key_step_in_context(ctx, step)
}

pub(crate) fn exec_move_pane_mouse(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(m) = ctx.mouse_event() else {
        return CommandResult::Done;
    };
    let Some(client) = ctx.client() else {
        return CommandResult::Done;
    };
    let Some(fs) = find::resolve_from_mouse(ctx.state(), m.target) else {
        return CommandResult::Done;
    };
    let (Some(sid), Some(window), Some(pane)) = (fs.session, fs.window, fs.pane) else {
        return CommandResult::Done;
    };
    if ctx.state().client(client).and_then(|c| c.session) != Some(sid) {
        return CommandResult::Done;
    }
    if !ctx.state().pane_is_floating(window, pane) {
        return CommandResult::Done;
    }
    let _ = ctx.state_mut().select_pane(window, pane).ok();
    set_client_drag(
        ctx.stores_mut(),
        client,
        MouseDragKind::MoveFloating { window, pane },
    );
    let mut step = KeyStepResult::default();
    let _ = apply_mouse_move_floating(ctx.stores_mut(), window, pane, m, &mut step);
    apply_key_step_in_context(ctx, step)
}

pub(crate) fn start_new_pane_mouse_resize(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    new_pane: PaneId,
) {
    if ctx.command().kind != CommandKind::NewPane || !ctx.has_flag(b'M') {
        return;
    }
    let (Some(m), Some(tc)) = (ctx.mouse_event(), ctx.target_client()) else {
        return;
    };
    set_client_drag(
        ctx.stores_mut(),
        tc,
        MouseDragKind::NewFloatingPane {
            window,
            pane: new_pane,
        },
    );
    let (start_x, start_y) = ctx
        .modes()
        .client(tc)
        .map_or((0, 0), |cm| (cm.drag_start_x, cm.drag_start_y));
    let mut step = KeyStepResult::default();
    let _ = apply_mouse_new_floating(
        ctx.stores_mut(),
        window,
        new_pane,
        start_x,
        start_y,
        m,
        &mut step,
    );
    ctx.emit_staged_requests(&mut step.requests);
}

pub(super) fn apply_key_step_in_context(
    ctx: &mut CommandContext<'_>,
    mut step: KeyStepResult,
) -> CommandResult {
    for quirk in step.differences {
        ctx.record_difference(quirk);
    }
    ctx.emit_staged_requests(&mut step.requests);
    for batch in step.commands {
        let cmds: Vec<Command> = batch.commands.to_vec();
        ctx.insert_after_with_state(cmds, batch.current, None, false);
    }
    if let Some(reason) = step.not_built {
        return CommandResult::NotBuilt(reason);
    }
    if let Some(err) = step.error {
        return CommandResult::Error(err);
    }
    CommandResult::Done
}
