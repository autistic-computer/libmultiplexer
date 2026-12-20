use multiplexer_input::{MouseFormatVars, MouseLocation, RawMouseEvent};
use multiplexer_state::{
    ClientId, WindowId,
    find::MouseTarget,
    keys::{EncodeOutcome, encode_key},
};
use multiplexer_text::key::{FOCUS_IN, FOCUS_OUT, KeyCode};
use multiplexer_view::StatusPosition;

use crate::{
    clients,
    context::{CommandContext, CommandResult},
    io::{Difference, Output, PaneExitStatus, PopupFact, RedrawScope, RequestKind},
    stores::Stores,
    variables::FormatTarget,
    view::{MenuBorderLines, effective_pane_signed_rect},
};

use super::keys::effective_popup_modes;
use super::menu::{
    expand_menu_coord, find_window_status_range_xy, menu_client_metrics, menu_x_template,
    menu_y_template,
};
use super::mouse::{
    MOUSE_MASK_BUTTONS, encode_mouse_bytes, encode_raw_mouse_bits, is_mouse_drag_bits,
};
use super::{
    DIFF_POPUP_DRAG_START_OUTSIDE_UNDERFLOW, DIFF_POPUP_FOCUS_DOES_NOT_CLOSE_ANY_KEY,
    DIFF_POPUP_MOUSE_BORDER_UNDERFLOW, DIFF_POPUP_MOUSE_BOTTOM_UNDERFLOW,
    DIFF_POPUP_NARROW_TITLE_UNDERFLOW, DIFF_POPUP_PANE_LEFT_UNDERFLOW, KEY_CTRL_C, KeyStepResult,
    MouseEventData, PopupCloseAnyKey, PopupCloseOnExit, PopupDrag, PopupProgramState, PopupState,
};

fn bytes_contain(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|win| win == needle)
}

#[derive(Clone, Copy, Default)]
struct PopupMouseUnderflow {
    bottom: bool,
    centre_y: bool,
    centre_x: bool,
}

fn push_popup_mouse_locals(
    locals: &mut Vec<(&'static [u8], Vec<u8>)>,
    m: &MouseEventData,
    tty_h: u32,
    w: u32,
    h: u32,
) -> PopupMouseUnderflow {
    locals.push((b"popup_mouse_x", m.x.to_string().into_bytes()));
    locals.push((b"popup_mouse_y", m.y.to_string().into_bytes()));
    let mcx = (i64::from(m.x) - i64::from(w) / 2).max(0);
    let mcy_raw = (i64::from(m.y) - i64::from(h) / 2).max(0);
    let mcy = if mcy_raw + i64::from(h) >= i64::from(tty_h) {
        i64::from(tty_h.saturating_sub(h))
    } else {
        mcy_raw
    };
    let mtop_raw = i64::from(m.y) + i64::from(h);
    let mtop = if mtop_raw >= i64::from(tty_h) {
        i64::from(tty_h.saturating_sub(1))
    } else {
        mtop_raw
    };
    let mbot = (i64::from(m.y) - i64::from(h)).max(0);
    locals.push((b"popup_mouse_centre_x", mcx.to_string().into_bytes()));
    locals.push((b"popup_mouse_centre_y", mcy.to_string().into_bytes()));
    locals.push((b"popup_mouse_top", mtop.to_string().into_bytes()));
    locals.push((b"popup_mouse_bottom", mbot.to_string().into_bytes()));
    PopupMouseUnderflow {
        bottom: m.y < h,
        centre_y: m.y < h / 2,
        centre_x: m.x < w / 2,
    }
}

fn push_popup_status_locals(
    ctx: &CommandContext<'_>,
    tc: ClientId,
    tty_h: u32,
    h: u32,
    status_lines: u32,
    status_pos: StatusPosition,
    locals: &mut Vec<(&'static [u8], Vec<u8>)>,
) -> u32 {
    if status_lines == 0 {
        return 0;
    }
    if let Some((line, start_x)) = find_window_status_range_xy(ctx, tc) {
        locals.push((
            b"popup_window_status_line_x",
            start_x.to_string().into_bytes(),
        ));
        let win_status_y = if status_pos == StatusPosition::Top {
            line.saturating_add(1).saturating_add(h)
        } else {
            tty_h.saturating_sub(status_lines).saturating_add(line)
        };
        locals.push((
            b"popup_window_status_line_y",
            win_status_y.to_string().into_bytes(),
        ));
    }
    let status_y = if status_pos == StatusPosition::Top {
        status_lines.saturating_add(h)
    } else {
        tty_h.saturating_sub(status_lines)
    };
    locals.push((b"popup_status_line_y", status_y.to_string().into_bytes()));
    if status_pos == StatusPosition::Top {
        status_lines
    } else {
        0
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates tmux popup_pane_* format locals from pane geometry"
)]
fn push_popup_pane_locals(
    ctx: &CommandContext<'_>,
    win_id: WindowId,
    top: u32,
    ox: u32,
    oy: u32,
    tty_h: u32,
    w: u32,
    h: u32,
    locals: &mut Vec<(&'static [u8], Vec<u8>)>,
) -> bool {
    let Some(pane_id) = ctx.target().pane else {
        return false;
    };
    let Some(win) = ctx.state().window(win_id) else {
        return false;
    };
    let Some(detail) = ctx.state().pane_detail(pane_id) else {
        return false;
    };
    let rect = effective_pane_signed_rect(ctx.stores(), &win, &detail);
    let ptop_raw = i64::from(top) + i64::from(rect.y) - i64::from(oy) + i64::from(h);
    let ptop = if ptop_raw >= i64::from(tty_h) {
        i64::from(tty_h.saturating_sub(h))
    } else {
        ptop_raw
    };
    let pbot = (i64::from(top) + i64::from(rect.y) + i64::from(rect.height) - i64::from(oy)).max(0);
    let pane_left_underflow = i64::from(rect.x) < i64::from(ox);
    let pleft = (i64::from(rect.x) - i64::from(ox)).max(0);
    let pright = (i64::from(rect.x) + i64::from(rect.width) - i64::from(ox) - i64::from(w)).max(0);
    locals.push((b"popup_pane_top", ptop.to_string().into_bytes()));
    locals.push((b"popup_pane_bottom", pbot.to_string().into_bytes()));
    locals.push((b"popup_pane_left", pleft.to_string().into_bytes()));
    locals.push((b"popup_pane_right", pright.to_string().into_bytes()));
    pane_left_underflow
}

fn record_popup_pos_underflow_diffs(
    ctx: &mut CommandContext<'_>,
    pane_left_underflow: bool,
    mouse_underflow: PopupMouseUnderflow,
    xp_tmpl: &[u8],
    yp_tmpl: &[u8],
) {
    if pane_left_underflow
        && (bytes_contain(xp_tmpl, b"popup_pane_left")
            || bytes_contain(yp_tmpl, b"popup_pane_left"))
    {
        ctx.record_difference(DIFF_POPUP_PANE_LEFT_UNDERFLOW);
    }
    let uses_mouse_underflow = (mouse_underflow.bottom
        && (bytes_contain(xp_tmpl, b"popup_mouse_bottom")
            || bytes_contain(yp_tmpl, b"popup_mouse_bottom")))
        || (mouse_underflow.centre_y
            && (bytes_contain(xp_tmpl, b"popup_mouse_centre_y")
                || bytes_contain(yp_tmpl, b"popup_mouse_centre_y")))
        || (mouse_underflow.centre_x
            && (bytes_contain(xp_tmpl, b"popup_mouse_centre_x")
                || bytes_contain(yp_tmpl, b"popup_mouse_centre_x")));
    if uses_mouse_underflow {
        ctx.record_difference(DIFF_POPUP_MOUSE_BOTTOM_UNDERFLOW);
    }
}

fn push_popup_centre_locals(
    tty_w: u32,
    tty_h: u32,
    w: u32,
    h: u32,
    locals: &mut Vec<(&'static [u8], Vec<u8>)>,
) {
    locals.push((b"popup_width", w.to_string().into_bytes()));
    locals.push((b"popup_height", h.to_string().into_bytes()));
    let centre_x = ((i64::from(tty_w) - 1) / 2 - i64::from(w) / 2).max(0);
    let centre_y_raw = (i64::from(tty_h) - 1) / 2 + i64::from(h) / 2;
    let centre_y = if centre_y_raw >= i64::from(tty_h) {
        i64::from(tty_h.saturating_sub(h))
    } else {
        centre_y_raw
    };
    locals.push((b"popup_centre_x", centre_x.to_string().into_bytes()));
    locals.push((b"popup_centre_y", centre_y.to_string().into_bytes()));
}

#[expect(
    clippy::too_many_arguments,
    reason = "resolves popup x/y using client viewport window and target window"
)]
pub(crate) fn compute_popup_position(
    ctx: &mut CommandContext<'_>,
    tc: ClientId,
    cur_win: WindowId,
    target_win: WindowId,
    tty_w: u32,
    tty_h: u32,
    w: u32,
    h: u32,
) -> Result<Option<(u32, u32)>, CommandResult> {
    if w > tty_w || h > tty_h {
        return Ok(None);
    }
    let (win_width, win_height, active_pane) = ctx
        .state()
        .window(cur_win)
        .map_or((tty_w, tty_h, None), |win| {
            (win.width, win.height, Some(win.active_pane))
        });
    let (ox, oy, status_lines, status_pos, _vis_h) =
        menu_client_metrics(ctx, tc, cur_win, win_width, win_height, active_pane);
    let mut locals_owned: Vec<(&'static [u8], Vec<u8>)> = Vec::with_capacity(20);
    let mouse_underflow = ctx
        .mouse_event()
        .map_or_else(PopupMouseUnderflow::default, |m| {
            push_popup_mouse_locals(&mut locals_owned, &m, tty_h, w, h)
        });
    let (last_col, last_row) = ctx.stores().window_menu_last_pos(target_win);
    locals_owned.push((b"popup_last_x", last_col.to_string().into_bytes()));
    locals_owned.push((
        b"popup_last_y",
        last_row.saturating_add(h).to_string().into_bytes(),
    ));
    let top = push_popup_status_locals(
        ctx,
        tc,
        tty_h,
        h,
        status_lines,
        status_pos,
        &mut locals_owned,
    );
    push_popup_centre_locals(tty_w, tty_h, w, h, &mut locals_owned);
    let pane_left_underflow =
        push_popup_pane_locals(ctx, target_win, top, ox, oy, tty_h, w, h, &mut locals_owned);
    let locals_ref: Vec<(&[u8], &[u8])> = locals_owned
        .iter()
        .map(|(k, v)| (*k, v.as_slice()))
        .collect();
    let fmt_target = FormatTarget::from_find_state(ctx.state(), ctx.target(), Some(tc));
    let xp_tmpl = menu_x_template(ctx.flag_value(b'x')).to_vec();
    let yp_tmpl = menu_y_template(ctx.flag_value(b'y')).to_vec();
    record_popup_pos_underflow_diffs(
        ctx,
        pane_left_underflow,
        mouse_underflow,
        &xp_tmpl,
        &yp_tmpl,
    );
    let max_x = i64::from(tty_w.saturating_sub(w));
    let max_y = i64::from(tty_h.saturating_sub(h));
    let px = expand_menu_coord(ctx, &xp_tmpl, fmt_target, &locals_ref)?.clamp(0, max_x);
    let raw_y = expand_menu_coord(ctx, &yp_tmpl, fmt_target, &locals_ref)?;
    let py = if raw_y < i64::from(h) {
        0
    } else {
        (raw_y - i64::from(h)).clamp(0, max_y)
    };
    Ok(Some((
        u32::try_from(px).unwrap_or(0),
        u32::try_from(py).unwrap_or(0),
    )))
}

pub(super) fn handle_popup_key(
    stores: &mut Stores,
    client: ClientId,
    key: KeyCode,
    step: &mut KeyStepResult,
) {
    let Some(popup) = stores.modes.client_popup(client) else {
        return;
    };
    let close_on_escape = popup.close_on_exit == PopupCloseOnExit::Never;
    let raw = key.raw();
    if raw == FOCUS_IN || raw == FOCUS_OUT {
        if !popup.is_running() && popup.close_any_key == PopupCloseAnyKey::Enabled {
            step.push_difference(DIFF_POPUP_FOCUS_DOES_NOT_CLOSE_ANY_KEY);
        }
        return;
    }
    let is_cancel = raw == 0x1b || raw == KEY_CTRL_C;
    if (close_on_escape || !popup.is_running()) && is_cancel {
        close_popup_from_step(stores, client, step);
        return;
    }
    if !popup.is_running()
        && popup.close_any_key == PopupCloseAnyKey::Enabled
        && !key.is_mouse()
        && !key.is_paste()
    {
        close_popup_from_step(stores, client, step);
        return;
    }
    if !popup.is_running() || key.is_mouse() {
        return;
    }
    let key_modes = effective_popup_modes(&stores.options, popup.key_modes);
    let mut data = Vec::new();
    match encode_key(key, key_modes, &mut data) {
        EncodeOutcome::Accepted => {
            if !data.is_empty() {
                step.push_request(RequestKind::WritePopup { client, data });
            }
        }
        EncodeOutcome::Rejected { difference } => {
            if let Some(diff) = difference {
                step.push_difference(diff.quirk_id());
            }
        }
    }
}

fn close_popup_from_step(stores: &mut Stores, client: ClientId, step: &mut KeyStepResult) {
    let Some(popup) = stores.modes.take_client_popup(client) else {
        return;
    };
    if popup.needs_host_close() {
        step.push_request(RequestKind::ClosePopup { client });
    }
    step.push_request(RequestKind::RedrawClient {
        client,
        scope: RedrawScope::All,
    });
    step.closed_popup = Some((client, popup.exit_status()));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PopupBorderSide {
    None,
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy)]
struct PopupMouseContext {
    event: RawMouseEvent,
    lx: u32,
    ly: u32,
    b: u32,
    lb: u32,
    sgr_type: u8,
    sgr_b: u32,
}

fn popup_border_side(popup: &PopupState, x: u32, y: u32) -> PopupBorderSide {
    if popup.border_lines == MenuBorderLines::None {
        PopupBorderSide::None
    } else if x == popup.x {
        PopupBorderSide::Left
    } else if x == popup.x + popup.width - 1 {
        PopupBorderSide::Right
    } else if y == popup.y {
        PopupBorderSide::Top
    } else if y == popup.y + popup.height - 1 {
        PopupBorderSide::Bottom
    } else {
        PopupBorderSide::None
    }
}

fn forward_popup_mouse(
    client: ClientId,
    popup: &PopupState,
    mc: PopupMouseContext,
    step: &mut KeyStepResult,
) {
    let (px, py) = if popup.border_lines == MenuBorderLines::None {
        (
            mc.event.x.saturating_sub(popup.x),
            mc.event.y.saturating_sub(popup.y),
        )
    } else {
        if mc.event.x <= popup.x || mc.event.y <= popup.y {
            step.push_difference(DIFF_POPUP_MOUSE_BORDER_UNDERFLOW);
        }
        (
            mc.event.x.saturating_sub(popup.x).saturating_sub(1),
            mc.event.y.saturating_sub(popup.y).saturating_sub(1),
        )
    };
    let mouse_data = MouseEventData {
        location: MouseLocation::Pane,
        x: mc.event.x,
        y: mc.event.y,
        lx: mc.lx,
        ly: mc.ly,
        b: mc.b,
        lb: mc.lb,
        sgr_type: mc.sgr_type,
        sgr_b: mc.sgr_b,
        ox: 0,
        oy: 0,
        status_row: None,
        status_lines: 0,
        target: MouseTarget::default(),
        key: KeyCode::NONE,
        vars: MouseFormatVars::default(),
        ignore_for_pane: false,
        slider_mpos: None,
    };
    if let Some(data) = encode_mouse_bytes(popup.mouse_modes, mouse_data, px, py) {
        step.push_request(RequestKind::WritePopup { client, data });
    }
}

pub(super) fn handle_popup_mouse(
    stores: &mut Stores,
    client: ClientId,
    event: RawMouseEvent,
    step: &mut KeyStepResult,
) {
    let (b, sgr_type, sgr_b) = encode_raw_mouse_bits(event);
    let (tty_w, tty_h) = stores
        .client_meta(client)
        .map_or((80, 24), |m| (m.width, m.height));
    let (lx, ly, lb) = stores.modes.client(client).map_or((0, 0, 0), |cm| {
        (cm.last_mouse_x, cm.last_mouse_y, cm.last_mouse_b)
    });
    let Some(popup) = stores.modes.client_popup_mut(client) else {
        return;
    };
    if popup.dragging != PopupDrag::Off {
        popup_handle_drag(client, popup, event.x, event.y, b, tty_w, tty_h, step);
        record_popup_mouse_last(stores, client, event.x, event.y, b);
        return;
    }
    let inside = popup.width > 0
        && popup.height > 0
        && event.x >= popup.x
        && event.x < popup.x.saturating_add(popup.width)
        && event.y >= popup.y
        && event.y < popup.y.saturating_add(popup.height);
    if !inside {
        record_popup_mouse_last(stores, client, event.x, event.y, b);
        return;
    }
    let border = popup_border_side(popup, event.x, event.y);
    let button = b & MOUSE_MASK_BUTTONS;
    if event.modifiers.is_empty()
        && button == 2
        && matches!(border, PopupBorderSide::Left | PopupBorderSide::Top)
    {
        record_popup_mouse_last(stores, client, event.x, event.y, b);
        return;
    }
    if event.modifiers == multiplexer_input::MouseModifiers::META
        || (border != PopupBorderSide::None && !is_mouse_drag_bits(lb))
    {
        if is_mouse_drag_bits(b) {
            let last_button = lb & MOUSE_MASK_BUTTONS;
            if last_button == 0 {
                popup.dragging = PopupDrag::Move;
            } else if last_button == 2 {
                popup.dragging = PopupDrag::Size;
            }
            if (last_button == 0 || last_button == 2) && (lx < popup.x || ly < popup.y) {
                step.push_difference(DIFF_POPUP_DRAG_START_OUTSIDE_UNDERFLOW);
            }
            popup.drag_dx = lx.saturating_sub(popup.x);
            popup.drag_dy = ly.saturating_sub(popup.y);
        }
        record_popup_mouse_last(stores, client, event.x, event.y, b);
        return;
    }
    if popup.is_running() {
        let mc = PopupMouseContext {
            event,
            lx,
            ly,
            b,
            lb,
            sgr_type,
            sgr_b,
        };
        forward_popup_mouse(client, popup, mc, step);
    }
    record_popup_mouse_last(stores, client, event.x, event.y, b);
}

fn record_popup_mouse_last(stores: &mut Stores, client: ClientId, x: u32, y: u32, b: u32) {
    let cm = stores.modes.client_mut_or_insert(client);
    cm.last_mouse_x = x;
    cm.last_mouse_y = y;
    cm.last_mouse_b = b;
    cm.routing.set_last_mouse(x, y, b);
    if let Some(popup) = cm.popup.as_mut() {
        popup.last_x = x;
        popup.last_y = y;
        popup.last_b = b;
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "applies tmux popup_handle_drag bounds and resize updates"
)]
fn popup_handle_drag(
    client: ClientId,
    popup: &mut PopupState,
    mx: u32,
    my: u32,
    b: u32,
    tty_w: u32,
    tty_h: u32,
    step: &mut KeyStepResult,
) {
    if !is_mouse_drag_bits(b) {
        popup.dragging = PopupDrag::Off;
        return;
    }
    match popup.dragging {
        PopupDrag::Off => {}
        PopupDrag::Move => {
            let px = if mx < popup.drag_dx {
                0
            } else if (mx - popup.drag_dx).saturating_add(popup.width) > tty_w {
                tty_w.saturating_sub(popup.width)
            } else {
                mx - popup.drag_dx
            };
            let py = if my < popup.drag_dy {
                0
            } else if (my - popup.drag_dy).saturating_add(popup.height) > tty_h {
                tty_h.saturating_sub(popup.height)
            } else {
                my - popup.drag_dy
            };
            popup.x = px;
            popup.y = py;
            popup.drag_dx = mx.saturating_sub(px);
            popup.drag_dy = my.saturating_sub(py);
            popup.preferred_x = px;
            popup.preferred_y = py;
            step.push_request(RequestKind::RedrawClient {
                client,
                scope: RedrawScope::All,
            });
        }
        PopupDrag::Size => {
            let min_size = if popup.border_lines == MenuBorderLines::None {
                1
            } else {
                3
            };
            if mx < popup.x.saturating_add(min_size) || my < popup.y.saturating_add(min_size) {
                return;
            }
            let sx = (mx - popup.x).min(multiplexer_view::WINDOW_WIDTH_MAX);
            let sy = (my - popup.y).min(multiplexer_view::WINDOW_HEIGHT_MAX);
            if sx < min_size || sy < min_size {
                return;
            }
            popup.width = sx;
            popup.height = sy;
            popup.preferred_width = sx;
            popup.preferred_height = sy;
            if popup.is_running() {
                let (iw, ih) = popup.inner_size();
                step.push_request(RequestKind::ResizePopup {
                    client,
                    width: iw,
                    height: ih,
                });
            }
            step.push_request(RequestKind::RedrawClient {
                client,
                scope: RedrawScope::All,
            });
        }
    }
}

pub(crate) fn resize_client_popup(
    stores: &mut Stores,
    client: ClientId,
    output: &mut Output,
    next_request_id: &mut u64,
) {
    let Some((tty_w, tty_h)) = stores.client_meta(client).map(|m| (m.width, m.height)) else {
        return;
    };
    let (resize_target, narrow_title) = {
        let Some(popup) = stores.modes.client_popup_mut(client) else {
            return;
        };
        popup.height = popup.preferred_height.min(tty_h);
        popup.width = popup.preferred_width.min(tty_w);
        popup.y = if popup.preferred_y.saturating_add(popup.height) > tty_h {
            tty_h.saturating_sub(popup.height)
        } else {
            popup.preferred_y
        };
        popup.x = if popup.preferred_x.saturating_add(popup.width) > tty_w {
            tty_w.saturating_sub(popup.width)
        } else {
            popup.preferred_x
        };
        let narrow = popup.border_lines != MenuBorderLines::None
            && popup.width == 3
            && !popup.title.is_empty();
        let target = if !popup.is_running() {
            None
        } else if popup.border_lines == MenuBorderLines::None {
            if popup.width > 0 && popup.height > 0 {
                Some((popup.width, popup.height))
            } else {
                None
            }
        } else if popup.width > 2 && popup.height > 2 {
            Some((popup.width - 2, popup.height - 2))
        } else {
            None
        };
        (target, narrow)
    };
    if narrow_title {
        output.push_difference(Difference::new(DIFF_POPUP_NARROW_TITLE_UNDERFLOW));
    }
    if let Some((width, height)) = resize_target {
        clients::emit_request(
            output,
            next_request_id,
            RequestKind::ResizePopup {
                client,
                width,
                height,
            },
        );
    }
    clients::emit_request(
        output,
        next_request_id,
        RequestKind::RedrawClient {
            client,
            scope: RedrawScope::All,
        },
    );
}

pub(crate) fn apply_popup_fact(stores: &mut Stores, client: ClientId, fact: PopupFact) -> bool {
    let Some(popup) = stores.modes.client_popup_mut(client) else {
        return false;
    };
    match fact {
        PopupFact::KeyModes(modes) => popup.key_modes = modes,
        PopupFact::MouseModes(modes) => popup.mouse_modes = modes,
    }
    true
}

pub(crate) fn on_popup_exited(
    stores: &mut Stores,
    client: ClientId,
    exit_status: PaneExitStatus,
    output: &mut Output,
    next_request_id: &mut u64,
) -> Option<u32> {
    let code = match exit_status {
        PaneExitStatus::Exited(val) => u32::try_from(val.max(0)).unwrap_or(0) & 0xff,
        PaneExitStatus::Signaled(sig) => u32::try_from(sig.max(0)).unwrap_or(0),
    };
    let should_close = {
        let popup = stores.modes.client_popup_mut(client)?;
        popup.program = PopupProgramState::Exited { status: code };
        match popup.close_on_exit {
            PopupCloseOnExit::Never => false,
            PopupCloseOnExit::Always => true,
            PopupCloseOnExit::Zero => code == 0,
        }
    };
    if !should_close {
        return None;
    }
    let popup = stores.modes.take_client_popup(client)?;
    if popup.needs_host_close() {
        clients::emit_request(output, next_request_id, RequestKind::ClosePopup { client });
    }
    clients::emit_request(
        output,
        next_request_id,
        RequestKind::RedrawClient {
            client,
            scope: RedrawScope::All,
        },
    );
    Some(popup.exit_status())
}
