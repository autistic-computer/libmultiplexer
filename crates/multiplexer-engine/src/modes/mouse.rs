use multiplexer_input::{
    LastMouseState, MouseButton, MouseEncoding, MouseEventKind, MouseFormatVars, MouseHit,
    MouseLocation, MouseOutcome, PaneMouseModes, PendingDoubleClick, RawMouseEvent, RoutingState,
    ScrollbarPart, route_double_click, route_mouse_captured,
};
use multiplexer_modes::copy::Action as CopyAction;
use multiplexer_options::{
    Node as OptNode, PaneId as OptPaneId, SessionId as OptSessionId, WindowId as OptWindowId,
};
use multiplexer_state::{
    ClientId, PaneFlags, PaneId, SessionId, WindowId,
    find::{self, MouseTarget},
};
use multiplexer_text::{
    key::{self, DRAGGING, KeyCode, MOUSEMOVE_PANE},
    push_display,
};
use multiplexer_view::{PaneBorderLines, StatusBarLayout};

use crate::{
    clients::{self, ClientFlags},
    deadline::DeadlineTag,
    io::RequestKind,
    stores::Stores,
    view::{
        MouseViewScratch, effective_pane_signed_rect, pane_scrollbar_size,
        pane_scrollbar_visibility, populate_mouse_frame_only, populate_mouse_view,
    },
};

use super::drag::{apply_mouse_drag_update, emit_window_redraws};
use super::keys::{
    ArrivalDispatch, KeyDelivery, MenuQueueMode, MessageArrival, PendingMessageClear,
    check_client_message_arrival, clear_pending_client_message, menu_mouse_choice_index,
    pane_accepts_input, required_menu_choice_queue_room, route_non_prompt_key, sync_key_deadline,
};
use super::menu::handle_menu_mouse;
use super::options::{read_choice_option, read_flag_option, read_number_option};
use super::popup::handle_popup_mouse;
use super::prompt::{
    find_visible_standalone_prompt_pane, handle_client_prompt_mouse_arrival,
    handle_pane_prompt_mouse_arrival,
};
use super::{KeyStepResult, MouseDragKind, MouseEventData, PaneModeKind};

pub(super) const MOUSE_MASK_BUTTONS: u32 = 195;
const MOUSE_MASK_DRAG: u32 = 32;
const MOUSE_WHEEL_UP: u32 = 64;
const MOUSE_WHEEL_DOWN: u32 = 65;
const MOUSE_RELEASE_CODE: u32 = 3;
const MOUSE_PARAM_BTN_OFF: u32 = 0x20;
const MOUSE_PARAM_POS_OFF: u32 = 0x21;
const MOUSE_PARAM_MAX: u32 = 0xff;
const MOUSE_PARAM_UTF8_MAX: u32 = 0x7ff;

pub(super) const KEY_MOUSEDOWN1_PANE: u64 = 0x0000_0004_0000_0100;
pub(super) const KEY_MOUSEDOWN3_PANE: u64 = 0x0000_0004_0000_0300;
pub(super) const KEY_DOUBLECLICK1_PANE: u64 = 0x0000_000b_0000_0100;
pub(super) const KEY_FLAGS_MASK: u64 = 0x00ff_0000_0000_0000;

const fn raw_mouse_button_bits(button: MouseButton) -> u32 {
    match button {
        MouseButton::Button1 => 0,
        MouseButton::Button2 => 1,
        MouseButton::Button3 => 2,
        MouseButton::Button6 => 66,
        MouseButton::Button7 => 67,
        MouseButton::Button8 => 128,
        MouseButton::Button9 => 129,
        MouseButton::Button10 => 130,
        MouseButton::Button11 => 131,
    }
}

pub(super) const fn encode_raw_mouse_bits(event: RawMouseEvent) -> (u32, u8, u32) {
    let mods = event.modifiers.bits() as u32;
    match event.encoding {
        MouseEncoding::Sgr => match event.kind {
            MouseEventKind::Down(btn) => {
                let bits = raw_mouse_button_bits(btn) | mods;
                (bits, b'M', bits)
            }
            MouseEventKind::Up(Some(btn)) => {
                (MOUSE_RELEASE_CODE, b'm', raw_mouse_button_bits(btn) | mods)
            }
            MouseEventKind::Up(None) => (MOUSE_RELEASE_CODE | mods, b' ', 0),
            MouseEventKind::Drag(btn) => {
                let bits = MOUSE_MASK_DRAG | raw_mouse_button_bits(btn) | mods;
                (bits, b'M', bits)
            }
            MouseEventKind::Move => {
                let bits = MOUSE_MASK_DRAG | MOUSE_RELEASE_CODE | mods;
                (bits, b'M', bits)
            }
            MouseEventKind::WheelUp => {
                let bits = MOUSE_WHEEL_UP | mods;
                (bits, b'M', bits)
            }
            MouseEventKind::WheelDown => {
                let bits = MOUSE_WHEEL_DOWN | mods;
                (bits, b'M', bits)
            }
        },
        MouseEncoding::Legacy => {
            let bits = match event.kind {
                MouseEventKind::Down(btn) => raw_mouse_button_bits(btn) | mods,
                MouseEventKind::Up(_) => MOUSE_RELEASE_CODE | mods,
                MouseEventKind::Drag(btn) => MOUSE_MASK_DRAG | raw_mouse_button_bits(btn) | mods,
                MouseEventKind::Move => MOUSE_MASK_DRAG | MOUSE_RELEASE_CODE | mods,
                MouseEventKind::WheelUp => MOUSE_WHEEL_UP | mods,
                MouseEventKind::WheelDown => MOUSE_WHEEL_DOWN | mods,
            };
            (bits, b' ', 0)
        }
    }
}

pub(super) const fn is_mouse_drag_bits(b: u32) -> bool {
    (b & MOUSE_MASK_DRAG) != 0
}

pub(super) const fn is_mouse_release_bits(b: u32) -> bool {
    (b & MOUSE_MASK_BUTTONS) == MOUSE_RELEASE_CODE
}

pub(super) const fn is_mouse_wheel_bits(b: u32) -> bool {
    let masked = b & MOUSE_MASK_BUTTONS;
    masked == MOUSE_WHEEL_UP || masked == MOUSE_WHEEL_DOWN
}

pub(super) const fn is_mouse_button1_press_bits(b: u32) -> bool {
    (b & MOUSE_MASK_BUTTONS) == 0 && !is_mouse_drag_bits(b) && !is_mouse_release_bits(b)
}

fn mouse_slider_mpos(hit: &MouseHit) -> Option<u32> {
    match *hit {
        MouseHit::Scrollbar {
            part: ScrollbarPart::Slider { position },
            ..
        } => Some(position),
        _ => None,
    }
}

fn make_mouse_event_data(
    outcome: &MouseOutcome,
    x: u32,
    y: u32,
    lx: u32,
    ly: u32,
    b: u32,
    lb: u32,
    sgr_b: u32,
    sgr_type: u8,
    offset: (u32, u32),
    status_bar: &StatusBarLayout,
) -> MouseEventData {
    MouseEventData {
        key: outcome.key,
        x,
        y,
        lx,
        ly,
        b,
        lb,
        sgr_b,
        sgr_type,
        ox: offset.0,
        oy: offset.1,
        status_row: status_bar.status_row,
        status_lines: status_bar.status_lines,
        target: MouseTarget {
            session: Some(SessionId::new(outcome.target_session)),
            window: outcome.raw_window.map(WindowId::new),
            pane: outcome.raw_pane.map(PaneId::new),
        },
        location: outcome.location,
        vars: outcome.vars,
        ignore_for_pane: outcome.ignore_for_pane,
        slider_mpos: mouse_slider_mpos(&outcome.hit),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct QueuedMouse {
    pub(crate) event: RawMouseEvent,
    pub(crate) last: LastMouseState,
    pub(crate) delivery: KeyDelivery,
}

pub(crate) fn check_queued_mouse(
    stores: &mut Stores,
    client: ClientId,
    mouse: QueuedMouse,
    queue_room: usize,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> ArrivalDispatch {
    let QueuedMouse {
        event,
        last,
        delivery,
    } = mouse;
    let (x, y, b) = record_client_mouse_last(stores, client, last.x, last.y, last.buttons);
    let dispatch = handle_mouse_arrival(
        stores,
        client,
        event,
        Some(queue_room),
        delivery,
        mouse_scratch,
        step,
    );
    if stores.state.client(client).is_some() {
        let _ = record_client_mouse_last(stores, client, x, y, b);
    }
    dispatch
}

pub(crate) fn handle_mouse_arrival(
    stores: &mut Stores,
    client: ClientId,
    event: RawMouseEvent,
    queue_room: Option<usize>,
    delivery: KeyDelivery,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> ArrivalDispatch {
    step.clear();
    let Some(session_opt) = stores.state.client(client).map(|c| c.session) else {
        step.error = Some(format!("can't find client: {client}").into_bytes());
        return ArrivalDispatch::Handled;
    };
    let Some(session_id) = session_opt else {
        return ArrivalDispatch::Handled;
    };
    let flags = stores
        .client_store
        .get(client)
        .map_or(ClientFlags::NONE, |cs| cs.flags);
    if flags.intersects(ClientFlags::UNATTACHED_FLAGS) || flags.contains(ClientFlags::CONTROL) {
        return ArrivalDispatch::Handled;
    }
    if flags.contains(ClientFlags::READONLY) {
        return ArrivalDispatch::Queue(PendingMessageClear::Keep);
    }
    let (b, _, _) = encode_raw_mouse_bits(event);
    let pending_clear = match check_client_message_arrival(stores, client) {
        MessageArrival::IgnoreInput => {
            let _ = record_client_mouse_last(stores, client, event.x, event.y, b);
            return ArrivalDispatch::Handled;
        }
        MessageArrival::ClearPending => PendingMessageClear::Clear,
        MessageArrival::None => PendingMessageClear::Keep,
    };
    handle_writable_mouse_arrival(
        stores,
        client,
        session_id,
        event,
        b,
        pending_clear,
        queue_room,
        delivery,
        mouse_scratch,
        step,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "routes pre-queue mouse overlays, menus, and prompts matching server_client_handle_key0"
)]
fn handle_writable_mouse_arrival(
    stores: &mut Stores,
    client: ClientId,
    session_id: SessionId,
    event: RawMouseEvent,
    b: u32,
    pending_clear: PendingMessageClear,
    queue_room: Option<usize>,
    delivery: KeyDelivery,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> ArrivalDispatch {
    if stores.modes.has_client_popup(client) {
        clear_pending_client_message(stores, client, pending_clear, step);
        handle_popup_mouse(stores, client, event, step);
        let _ = record_client_mouse_last(stores, client, event.x, event.y, b);
        return ArrivalDispatch::Handled;
    }
    let window = stores.client_current_window(client);
    if let Some(win) = window
        && stores.modes.window_menu(win).is_some()
    {
        return handle_window_menu_raw_mouse(
            stores,
            client,
            session_id,
            win,
            event,
            pending_clear,
            queue_room,
            mouse_scratch,
            step,
        );
    }
    if delivery == KeyDelivery::NotConsumed {
        return ArrivalDispatch::Queue(pending_clear);
    }
    if stores.modes.has_client_prompt(client)
        && is_mouse_button1_press_bits(b)
        && handle_client_prompt_mouse_arrival(
            stores,
            client,
            session_id,
            event,
            pending_clear,
            mouse_scratch,
            step,
        )
    {
        let _ = record_client_mouse_last(stores, client, event.x, event.y, b);
        return ArrivalDispatch::Handled;
    }
    if let Some(win) = window {
        let active_pane = stores.state.window(win).map(|w| w.active_pane);
        if let Some(prompt_pane) = find_visible_standalone_prompt_pane(stores, win, active_pane) {
            clear_pending_client_message(stores, client, pending_clear, step);
            handle_pane_prompt_mouse_arrival(
                stores,
                client,
                session_id,
                win,
                prompt_pane,
                event,
                b,
                mouse_scratch,
                step,
            );
            let _ = record_client_mouse_last(stores, client, event.x, event.y, b);
            return ArrivalDispatch::Handled;
        }
    }
    ArrivalDispatch::Queue(pending_clear)
}

pub(crate) fn handle_queued_mouse_callback(
    stores: &mut Stores,
    now_ms: u64,
    client: ClientId,
    event: RawMouseEvent,
    last: LastMouseState,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) {
    step.clear();
    let Some(session_id) = stores.state.client(client).and_then(|c| c.session) else {
        return;
    };
    let flags = stores
        .client_store
        .get(client)
        .map_or(ClientFlags::NONE, |cs| cs.flags);
    if flags.intersects(ClientFlags::UNATTACHED_FLAGS) || flags.contains(ClientFlags::CONTROL) {
        return;
    }
    stores.state.touch_client_activity(client, now_ms);
    let _ = stores.state.touch_session_activity(session_id, now_ms).ok();
    clients::update_latest_and_record_active(stores, client);
    if flags.contains(ClientFlags::READONLY) {
        return;
    }
    let Some((mouse_data, active_drag)) =
        route_client_mouse_event(stores, now_ms, client, event, last, mouse_scratch, step)
    else {
        return;
    };
    dispatch_routed_mouse(
        stores,
        now_ms,
        client,
        session_id,
        mouse_data,
        active_drag,
        mouse_scratch,
        step,
    );
}

pub(super) fn record_client_mouse_last(
    stores: &mut Stores,
    client: ClientId,
    x: u32,
    y: u32,
    b: u32,
) -> (u32, u32, u32) {
    let cm = stores.modes.client_mut_or_insert(client);
    let prev = (cm.last_mouse_x, cm.last_mouse_y, cm.last_mouse_b);
    cm.last_mouse_x = x;
    cm.last_mouse_y = y;
    cm.last_mouse_b = b;
    cm.routing.set_last_mouse(x, y, b);
    prev
}

#[expect(
    clippy::too_many_arguments,
    reason = "routes raw mouse events straight into the current window menu matching server-client.c"
)]
fn handle_window_menu_raw_mouse(
    stores: &mut Stores,
    client: ClientId,
    session_id: SessionId,
    window: WindowId,
    event: RawMouseEvent,
    pending_clear: PendingMessageClear,
    queue_room: Option<usize>,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> ArrivalDispatch {
    let (b, sgr_type, sgr_b) = encode_raw_mouse_bits(event);
    match populate_mouse_frame_only(stores, client, mouse_scratch) {
        Ok(true) => {}
        Ok(false) => {
            clear_pending_client_message(stores, client, pending_clear, step);
            let _ = record_client_mouse_last(stores, client, event.x, event.y, b);
            return ArrivalDispatch::Handled;
        }
        Err(err) => {
            clear_pending_client_message(stores, client, pending_clear, step);
            let _ = record_client_mouse_last(stores, client, event.x, event.y, b);
            step.error = Some(err.to_string().into_bytes());
            return ArrivalDispatch::Handled;
        }
    }
    let (ox, oy) = mouse_scratch.offset();
    let status_bar = mouse_scratch.status_bar();
    let (lx, ly, lb) = stores.modes.client(client).map_or((0, 0, 0), |cm| {
        (cm.last_mouse_x, cm.last_mouse_y, cm.last_mouse_b)
    });
    let mouse_data = MouseEventData {
        key: KeyCode::from_raw(key::MOUSE),
        x: event.x,
        y: event.y,
        lx,
        ly,
        b,
        lb,
        sgr_b,
        sgr_type,
        ox,
        oy,
        status_row: status_bar.status_row,
        status_lines: status_bar.status_lines,
        target: MouseTarget {
            session: Some(session_id),
            window: None,
            pane: None,
        },
        location: MouseLocation::Nowhere,
        vars: MouseFormatVars::default(),
        ignore_for_pane: false,
        slider_mpos: None,
    };
    if let Some(room) = queue_room
        && let Some(menu) = stores.modes.window_menu(window)
        && let Some(idx) = menu_mouse_choice_index(menu, mouse_data)
        && required_menu_choice_queue_room(stores, menu, idx, MenuQueueMode::Direct) > room
    {
        return ArrivalDispatch::QueueFull;
    }
    clear_pending_client_message(stores, client, pending_clear, step);
    let _ = record_client_mouse_last(stores, client, event.x, event.y, b);
    let Some(menu) = stores.modes.take_window_menu(window) else {
        return ArrivalDispatch::Handled;
    };
    handle_menu_mouse(stores, client, window, menu, Some(mouse_data), step);
    ArrivalDispatch::Handled
}

fn route_client_mouse_event(
    stores: &mut Stores,
    now_ms: u64,
    client: ClientId,
    event: RawMouseEvent,
    last: LastMouseState,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> Option<(MouseEventData, Option<MouseDragKind>)> {
    let (b, sgr_type, sgr_b) = encode_raw_mouse_bits(event);
    let was_dragging = stores
        .modes
        .client(client)
        .is_some_and(|cm| cm.routing.is_dragging());
    let routing_before = prepare_mouse_route(stores, now_ms, client, event, mouse_scratch, step)?;
    update_scrollbar_hover_for_mouse(stores, now_ms, client, event, mouse_scratch, step);
    let outcome = match mouse_scratch
        .with_view(|view| route_mouse_captured(&routing_before, event, last, now_ms, view))
    {
        Ok(outcome) => outcome,
        Err(err) => {
            step.error = Some(err.to_string().into_bytes());
            return None;
        }
    };
    let mouse_data = make_mouse_event_data(
        &outcome,
        event.x,
        event.y,
        last.x,
        last.y,
        b,
        last.buttons,
        sgr_b,
        sgr_type,
        mouse_scratch.offset(),
        mouse_scratch.status_bar(),
    );
    let active_drag = commit_routed_mouse_state(
        stores,
        client,
        event,
        was_dragging,
        mouse_data,
        outcome.state,
        step,
    );
    sync_key_deadline(&mut stores.deadlines, client, outcome.next_deadline_ms);
    if outcome.key == KeyCode::UNKNOWN {
        return None;
    }
    Some((mouse_data, active_drag))
}

fn prepare_mouse_route(
    stores: &mut Stores,
    now_ms: u64,
    client: ClientId,
    event: RawMouseEvent,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> Option<RoutingState> {
    let routing_before = stores
        .modes
        .client(client)
        .map_or_else(RoutingState::new, |cm| cm.routing.clone());
    let force_status =
        routing_before.is_dragging() || matches!(event.kind, MouseEventKind::Drag(_));
    match populate_mouse_view(stores, client, now_ms, event.y, force_status, mouse_scratch) {
        Ok(true) => {}
        Ok(false) => return None,
        Err(err) => {
            step.error = Some(err.to_string().into_bytes());
            return None;
        }
    }
    if handle_modal_click_outside(
        stores,
        now_ms,
        client,
        event,
        &routing_before,
        mouse_scratch,
        step,
    ) {
        return None;
    }
    Some(routing_before)
}

fn commit_routed_mouse_state(
    stores: &mut Stores,
    client: ClientId,
    event: RawMouseEvent,
    was_dragging: bool,
    mouse_data: MouseEventData,
    next_state: RoutingState,
    step: &mut KeyStepResult,
) -> Option<MouseDragKind> {
    let is_dragging_now = next_state.is_dragging();
    let (active_drag, ended_copy_pane) = {
        let cm = stores.modes.client_mut_or_insert(client);
        cm.routing = next_state;
        if !was_dragging && is_dragging_now {
            let (wx, wy) = mouse_to_window_coords(mouse_data, event.x, event.y);
            cm.drag_start_x = u32::try_from(wx.max(0)).unwrap_or(0);
            cm.drag_start_y = u32::try_from(wy.max(0)).unwrap_or(0);
        }
        let mut ended_copy = None;
        if !is_dragging_now && let Some(MouseDragKind::CopyDrag { pane }) = cm.mouse_drag.take() {
            ended_copy = Some(pane);
        }
        (cm.mouse_drag, ended_copy)
    };
    if let Some(pane) = ended_copy_pane {
        emit_copy_drag_release(stores, pane, mouse_data, step);
    }
    active_drag
}

fn handle_modal_click_outside(
    stores: &mut Stores,
    now_ms: u64,
    client: ClientId,
    event: RawMouseEvent,
    routing: &RoutingState,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> bool {
    let status_bar = mouse_scratch.status_bar();
    if let Some(start) = status_bar.status_row
        && event.y >= start
        && event.y < start.saturating_add(status_bar.status_lines)
    {
        return false;
    }
    let Some(session_id) = stores.state.client(client).and_then(|c| c.session) else {
        return false;
    };
    let Some(sess) = stores.state.session(session_id) else {
        return false;
    };
    let Some(link) = stores
        .state
        .window_link(session_id, sess.current_window_index)
    else {
        return false;
    };
    let win_id = link.window;
    let Some(modal_id) = stores.state.window_modal_pane(win_id) else {
        return false;
    };
    let Some(win) = stores.state.window(win_id) else {
        return false;
    };
    let Some(modal_detail) = stores.state.pane_detail(modal_id) else {
        return false;
    };
    let (ox, oy) = mouse_scratch.offset();
    let py_raw = if status_bar.status_row == Some(0) && event.y >= status_bar.status_lines {
        event.y - status_bar.status_lines
    } else if let Some(sr) = status_bar.status_row
        && sr > 0
        && event.y >= sr
    {
        sr.saturating_sub(1)
    } else {
        event.y
    };
    let wx = i64::from(event.x) + i64::from(ox);
    let wy = i64::from(py_raw) + i64::from(oy);
    if pane_contains_point(stores, &win, &modal_detail, wx, wy) {
        return false;
    }
    let keep_modal_drag = routing.is_dragging()
        && routing.last_mouse_pane() == Some(modal_id.raw())
        && matches!(event.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_));
    if keep_modal_drag {
        return false;
    }
    update_scrollbar_hover_coords(stores, now_ms, win_id, event.kind, -1, -1, step);
    let cm = stores.modes.client_mut_or_insert(client);
    cm.routing = cm.routing.with_mouse_drag_cleared();
    cm.mouse_drag = None;
    let close_on_click = stores.pane_meta(modal_id).is_some_and(|m| m.close_on_click);
    if close_on_click && matches!(event.kind, MouseEventKind::Down(_)) {
        let mut closed = Vec::new();
        if stores
            .state
            .kill_pane(win_id, modal_id, &mut closed)
            .is_ok()
        {
            for pane in closed {
                step.push_request(RequestKind::ClosePane { pane });
            }
            emit_window_redraws(stores, win_id, step);
        }
    }
    true
}

fn pane_contains_point(
    stores: &Stores,
    win: &multiplexer_state::WindowSnapshot<'_>,
    detail: &multiplexer_state::PaneDetail<'_>,
    x: i64,
    y: i64,
) -> bool {
    if !detail.flags.contains(PaneFlags::VISIBLE) {
        return false;
    }
    let rect = detail.raw;
    let x0 = i64::from(rect.x);
    let y0 = i64::from(rect.y);
    let x1 = x0 + i64::from(rect.width);
    let y1 = y0 + i64::from(rect.height);
    let floating = detail.flags.contains(PaneFlags::FLOATING);
    if !floating {
        return x >= x0 && x <= x1 && y >= y0 && y <= y1;
    }
    let pane_node = OptNode::Pane(OptPaneId(detail.id.raw()));
    let win_node = OptNode::Window(OptWindowId(win.id.raw()));
    let lines = match read_choice_option(&stores.options, pane_node, b"pane-border-lines")
        .or_else(|| read_choice_option(&stores.options, win_node, b"pane-border-lines"))
    {
        Some(6) => PaneBorderLines::None,
        _ => PaneBorderLines::Single,
    };
    if lines == PaneBorderLines::None {
        x >= x0 && x < x1 && y >= y0 && y < y1
    } else {
        x >= x0 - 1 && x <= x1 && y >= y0 - 1 && y <= y1
    }
}

fn update_scrollbar_hover_for_mouse(
    stores: &mut Stores,
    now_ms: u64,
    client: ClientId,
    event: RawMouseEvent,
    mouse_scratch: &MouseViewScratch,
    step: &mut KeyStepResult,
) {
    if !matches!(event.kind, MouseEventKind::Move) {
        return;
    }
    let Some(session_id) = stores.state.client(client).and_then(|c| c.session) else {
        return;
    };
    let Some(sess) = stores.state.session(session_id) else {
        return;
    };
    let Some(link) = stores
        .state
        .window_link(session_id, sess.current_window_index)
    else {
        return;
    };
    let status_bar = mouse_scratch.status_bar();
    let on_status = status_bar.status_row.is_some_and(|start| {
        event.y >= start && event.y < start.saturating_add(status_bar.status_lines)
    });
    if on_status {
        update_scrollbar_hover_coords(stores, now_ms, link.window, event.kind, -1, -1, step);
        return;
    }
    let (ox, oy) = mouse_scratch.offset();
    let py = if status_bar.status_row == Some(0) && event.y >= status_bar.status_lines {
        event.y - status_bar.status_lines
    } else {
        event.y
    };
    let wx = i64::from(event.x) + i64::from(ox);
    let wy = i64::from(py) + i64::from(oy);
    update_scrollbar_hover_coords(stores, now_ms, link.window, event.kind, wx, wy, step);
}

fn update_scrollbar_hover_coords(
    stores: &mut Stores,
    now_ms: u64,
    win_id: WindowId,
    kind: MouseEventKind,
    px: i64,
    py: i64,
    step: &mut KeyStepResult,
) {
    if !matches!(kind, MouseEventKind::Move) {
        return;
    }
    let win_node = OptNode::Window(OptWindowId(win_id.raw()));
    let sb_mode = read_choice_option(&stores.options, win_node, b"pane-scrollbars").unwrap_or(0);
    if sb_mode != 1 && sb_mode != 3 {
        return;
    }
    let sb_left = read_choice_option(&stores.options, win_node, b"pane-scrollbars-position")
        .unwrap_or(0)
        == 1;
    let delay_ms = read_number_option(&stores.options, win_node, b"pane-scrollbars-timeout")
        .and_then(|v| u64::try_from(v).ok())
        .unwrap_or(500);
    let mut panes = Vec::new();
    stores.state.collect_window_panes(win_id, &mut panes);
    let mut redraw = false;
    for pid in panes {
        if update_pane_scrollbar_hover(
            stores, now_ms, win_id, pid, sb_mode, sb_left, delay_ms, px, py,
        ) {
            redraw = true;
        }
    }
    if redraw {
        emit_window_redraws(stores, win_id, step);
    }
}

fn update_pane_scrollbar_hover(
    stores: &mut Stores,
    now_ms: u64,
    win_id: WindowId,
    pid: PaneId,
    sb_mode: u32,
    sb_left: bool,
    delay_ms: u64,
    px: i64,
    py: i64,
) -> bool {
    let Some(win) = stores.state.window(win_id) else {
        return false;
    };
    let Some(detail) = stores.state.pane_detail(pid) else {
        return false;
    };
    if !detail.flags.contains(PaneFlags::VISIBLE) {
        return false;
    }
    let (show, reserve, _) =
        pane_scrollbar_visibility(stores, &win, &detail, stores.pane_meta(pid), sb_mode);
    if !show || reserve {
        return false;
    }
    let rect = effective_pane_signed_rect(stores, &win, &detail);
    let scrollbar = pane_scrollbar_size(stores.pane_meta(pid));
    let total = scrollbar.width.saturating_add(scrollbar.pad);
    let eff_total = if total == 0 || total > rect.width {
        rect.width
    } else {
        total
    };
    let in_area = py >= i64::from(rect.y)
        && py < i64::from(rect.y) + i64::from(rect.height)
        && if sb_left {
            px >= i64::from(rect.x) && px < i64::from(rect.x) + i64::from(eff_total)
        } else {
            let end = i64::from(rect.x) + i64::from(rect.width) - 1;
            let start = end - i64::from(eff_total) + 1;
            px >= start && px <= end
        };
    if in_area {
        let mut redraw = false;
        if let Some(meta) = stores.pane_meta_mut(pid) {
            meta.sb_auto_hover = true;
            if !meta.sb_auto_visible {
                meta.sb_auto_visible = true;
                redraw = true;
            }
        }
        stores
            .deadlines
            .cancel_matching(DeadlineTag::ScrollbarAutoHide, pid.raw());
        let _ = stores
            .deadlines
            .arm(
                now_ms.saturating_add(delay_ms),
                DeadlineTag::ScrollbarAutoHide,
                pid.raw(),
            )
            .ok();
        return redraw;
    }
    if let Some(meta) = stores.pane_meta_mut(pid) {
        meta.sb_auto_hover = false;
        if meta.sb_auto_visible {
            stores
                .deadlines
                .cancel_matching(DeadlineTag::ScrollbarAutoHide, pid.raw());
            let _ = stores
                .deadlines
                .arm(
                    now_ms.saturating_add(delay_ms),
                    DeadlineTag::ScrollbarAutoHide,
                    pid.raw(),
                )
                .ok();
        }
    }
    false
}

pub(super) fn emit_copy_drag_action(
    stores: &Stores,
    pane: PaneId,
    action: CopyAction,
    step: &mut KeyStepResult,
) {
    let Some(copy_state) = stores.modes.pane_copy_mode(pane) else {
        return;
    };
    step.push_request(RequestKind::CopyModeAction {
        pane,
        source_pane: copy_state.source_pane,
        action,
        settings: copy_state.settings.clone(),
        repeat_count: 1,
    });
}

fn emit_copy_drag_release(
    stores: &Stores,
    pane: PaneId,
    m: MouseEventData,
    step: &mut KeyStepResult,
) {
    if !stores
        .modes
        .pane_top_mode(pane)
        .is_some_and(PaneModeKind::is_copy_or_view)
    {
        return;
    }
    let (rx, ry) = cmd_mouse_at_clamped(stores, pane, m).unwrap_or((0, 0));
    emit_copy_drag_action(
        stores,
        pane,
        CopyAction::MouseDragRelease { x: rx, y: ry },
        step,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatches routed mouse event into drag, focus-follows-mouse, or key routing"
)]
fn dispatch_routed_mouse(
    stores: &mut Stores,
    now_ms: u64,
    client: ClientId,
    session_id: SessionId,
    mouse_data: MouseEventData,
    active_drag: Option<MouseDragKind>,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) {
    let base_key = mouse_data.key.raw() & !KEY_FLAGS_MASK;
    if base_key == DRAGGING {
        if let Some(drag) = active_drag {
            apply_mouse_drag_update(stores, client, drag, mouse_data, mouse_scratch, step);
        }
        return;
    }
    if base_key == MOUSEMOVE_PANE {
        maybe_focus_follows_mouse(stores, session_id, mouse_data, step);
    }
    let active_pane = stores
        .state
        .session(session_id)
        .and_then(|s| stores.state.window_link(session_id, s.current_window_index))
        .and_then(|link| stores.state.window(link.window))
        .map(|w| w.active_pane);
    route_non_prompt_key(
        stores,
        now_ms,
        client,
        session_id,
        active_pane,
        mouse_data.key,
        Some(mouse_data),
        step,
    );
}

pub(crate) fn handle_double_click_arrival(
    stores: &mut Stores,
    client: ClientId,
    pending: PendingDoubleClick,
    queue_room: Option<usize>,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> ArrivalDispatch {
    step.clear();
    let Some(session_id) = stores.state.client(client).and_then(|c| c.session) else {
        return ArrivalDispatch::Handled;
    };
    let flags = stores
        .client_store
        .get(client)
        .map_or(ClientFlags::NONE, |cs| cs.flags);
    if flags.intersects(ClientFlags::UNATTACHED_FLAGS) || flags.contains(ClientFlags::CONTROL) {
        return ArrivalDispatch::Handled;
    }
    if flags.contains(ClientFlags::READONLY) {
        return ArrivalDispatch::Queue(PendingMessageClear::Keep);
    }
    let pending_clear = match check_client_message_arrival(stores, client) {
        MessageArrival::IgnoreInput => return ArrivalDispatch::Handled,
        MessageArrival::ClearPending => PendingMessageClear::Clear,
        MessageArrival::None => PendingMessageClear::Keep,
    };
    if stores.modes.has_client_popup(client) {
        clear_pending_client_message(stores, client, pending_clear, step);
        return ArrivalDispatch::Handled;
    }
    if let Some(window) = stores.client_current_window(client)
        && stores.modes.window_menu(window).is_some()
    {
        return handle_double_click_menu(
            stores,
            client,
            session_id,
            window,
            pending,
            pending_clear,
            queue_room,
            mouse_scratch,
            step,
        );
    }
    ArrivalDispatch::Queue(pending_clear)
}

#[expect(
    clippy::too_many_arguments,
    reason = "routes double-click timer event into open window menu"
)]
fn handle_double_click_menu(
    stores: &mut Stores,
    client: ClientId,
    session_id: SessionId,
    window: WindowId,
    pending: PendingDoubleClick,
    pending_clear: PendingMessageClear,
    queue_room: Option<usize>,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> ArrivalDispatch {
    match populate_mouse_frame_only(stores, client, mouse_scratch) {
        Ok(true) => {}
        Ok(false) => {
            clear_pending_client_message(stores, client, pending_clear, step);
            return ArrivalDispatch::Handled;
        }
        Err(err) => {
            clear_pending_client_message(stores, client, pending_clear, step);
            step.error = Some(err.to_string().into_bytes());
            return ArrivalDispatch::Handled;
        }
    }
    let (ox, oy) = mouse_scratch.offset();
    let status_bar = mouse_scratch.status_bar();
    let mouse_data = MouseEventData {
        key: KeyCode::from_raw(key::MOUSE),
        x: pending.x,
        y: pending.y,
        lx: pending.lx,
        ly: pending.ly,
        b: pending.b,
        lb: pending.lb,
        sgr_b: pending.sgr_b,
        sgr_type: pending.sgr_type,
        ox,
        oy,
        status_row: status_bar.status_row,
        status_lines: status_bar.status_lines,
        target: MouseTarget {
            session: Some(session_id),
            window: None,
            pane: None,
        },
        location: MouseLocation::Nowhere,
        vars: MouseFormatVars::default(),
        ignore_for_pane: true,
        slider_mpos: None,
    };
    if let Some(room) = queue_room
        && let Some(menu) = stores.modes.window_menu(window)
        && let Some(idx) = menu_mouse_choice_index(menu, mouse_data)
        && required_menu_choice_queue_room(stores, menu, idx, MenuQueueMode::Direct) > room
    {
        return ArrivalDispatch::QueueFull;
    }
    clear_pending_client_message(stores, client, pending_clear, step);
    let Some(menu) = stores.modes.take_window_menu(window) else {
        return ArrivalDispatch::Handled;
    };
    handle_menu_mouse(stores, client, window, menu, Some(mouse_data), step);
    ArrivalDispatch::Handled
}

pub(crate) fn handle_queued_double_click_callback(
    stores: &mut Stores,
    now_ms: u64,
    client: ClientId,
    pending: PendingDoubleClick,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) {
    step.clear();
    let Some(session_id) = stores.state.client(client).and_then(|c| c.session) else {
        return;
    };
    let flags = stores
        .client_store
        .get(client)
        .map_or(ClientFlags::NONE, |cs| cs.flags);
    if flags.intersects(ClientFlags::UNATTACHED_FLAGS) || flags.contains(ClientFlags::CONTROL) {
        return;
    }
    stores.state.touch_client_activity(client, now_ms);
    let _ = stores.state.touch_session_activity(session_id, now_ms).ok();
    clients::update_latest_and_record_active(stores, client);
    if flags.contains(ClientFlags::READONLY) {
        return;
    }
    let Ok(true) = populate_mouse_view(stores, client, now_ms, 0, true, mouse_scratch) else {
        return;
    };
    let routing_before = stores
        .modes
        .client(client)
        .map_or_else(RoutingState::new, |cm| cm.routing.clone());
    let Ok(outcome) =
        mouse_scratch.with_view(|view| route_double_click(&routing_before, pending, view))
    else {
        return;
    };
    let offset = mouse_scratch.offset();
    let status_bar = mouse_scratch.status_bar().clone();
    let mouse_data = make_mouse_event_data(
        &outcome,
        pending.x,
        pending.y,
        pending.lx,
        pending.ly,
        pending.b,
        pending.lb,
        pending.sgr_b,
        pending.sgr_type,
        offset,
        &status_bar,
    );
    stores.modes.client_mut_or_insert(client).routing = outcome.state;
    sync_key_deadline(&mut stores.deadlines, client, outcome.next_deadline_ms);
    if outcome.key == KeyCode::UNKNOWN {
        return;
    }
    let active_pane = stores
        .state
        .session(session_id)
        .and_then(|s| stores.state.window_link(session_id, s.current_window_index))
        .and_then(|link| stores.state.window(link.window))
        .map(|w| w.active_pane);
    route_non_prompt_key(
        stores,
        now_ms,
        client,
        session_id,
        active_pane,
        outcome.key,
        Some(mouse_data),
        step,
    );
}

fn maybe_focus_follows_mouse(
    stores: &mut Stores,
    session_id: SessionId,
    mouse: MouseEventData,
    step: &mut KeyStepResult,
) {
    let enabled = read_flag_option(
        &stores.options,
        OptNode::Session(OptSessionId(session_id.raw())),
        b"focus-follows-mouse",
    )
    .unwrap_or(false);
    if !enabled {
        return;
    }
    let Some(fs) = find::resolve_from_mouse(&stores.state, mouse.target) else {
        return;
    };
    let (Some(win_id), Some(pane_id)) = (fs.window, fs.pane) else {
        return;
    };
    let already_active = stores
        .state
        .window(win_id)
        .is_some_and(|w| w.active_pane == pane_id);
    if already_active {
        return;
    }
    if stores.state.select_pane(win_id, pane_id).is_ok() {
        emit_window_redraws(stores, win_id, step);
    }
}

pub(super) fn mouse_to_window_coords(m: MouseEventData, raw_x: u32, raw_y: u32) -> (i64, i64) {
    let x = i64::from(raw_x) + i64::from(m.ox);
    let mut y = i64::from(raw_y) + i64::from(m.oy);
    if m.status_row == Some(0) && y >= i64::from(m.status_lines) {
        y -= i64::from(m.status_lines);
    }
    (x, y)
}

pub(super) fn cmd_mouse_at(stores: &Stores, pane: PaneId, m: MouseEventData) -> Option<(u32, u32)> {
    cmd_mouse_at_pos(stores, pane, m, false)
}

pub(super) fn cmd_mouse_at_pos(
    stores: &Stores,
    pane: PaneId,
    m: MouseEventData,
    use_last: bool,
) -> Option<(u32, u32)> {
    let detail = stores.state.pane_detail(pane)?;
    let win = stores.state.window(detail.window)?;
    let rect = effective_pane_signed_rect(stores, &win, &detail);
    let (raw_x, raw_y) = if use_last { (m.lx, m.ly) } else { (m.x, m.y) };
    let (wx, wy) = mouse_to_window_coords(m, raw_x, raw_y);
    let rx = i64::from(rect.x);
    let ry = i64::from(rect.y);
    let rw = i64::from(rect.width);
    let rh = i64::from(rect.height);
    if wx < rx || wx >= rx + rw || wy < ry || wy >= ry + rh {
        return None;
    }
    Some((u32::try_from(wx - rx).ok()?, u32::try_from(wy - ry).ok()?))
}

fn cmd_mouse_at_clamped(stores: &Stores, pane: PaneId, m: MouseEventData) -> Option<(u32, u32)> {
    let detail = stores.state.pane_detail(pane)?;
    let win = stores.state.window(detail.window)?;
    let rect = effective_pane_signed_rect(stores, &win, &detail);
    let (wx, wy) = mouse_to_window_coords(m, m.x, m.y);
    let rx = i64::from(rect.x);
    let ry = i64::from(rect.y);
    let max_x = i64::from(rect.width.saturating_sub(1));
    let max_y = i64::from(rect.height.saturating_sub(1));
    let cx = (wx - rx).clamp(0, max_x);
    let cy = (wy - ry).clamp(0, max_y);
    Some((u32::try_from(cx).ok()?, u32::try_from(cy).ok()?))
}

fn push_utf8_mouse_param(value: u32, out: &mut Vec<u8>) {
    if value < 0x80 {
        out.push(u8::try_from(value).unwrap_or(0));
    } else {
        out.push(u8::try_from(0xc0 | (value >> 6)).unwrap_or(0));
        out.push(u8::try_from(0x80 | (value & 0x3f)).unwrap_or(0));
    }
}

pub(super) fn encode_mouse_bytes(
    modes: PaneMouseModes,
    m: MouseEventData,
    px: u32,
    py: u32,
) -> Option<Vec<u8>> {
    let motion_modes = modes.button() || modes.all();
    if is_mouse_drag_bits(m.b) && !motion_modes {
        return None;
    }
    if !modes.any() {
        return None;
    }
    if m.sgr_type != b' ' {
        if is_mouse_drag_bits(m.sgr_b) && is_mouse_release_bits(m.sgr_b) && !modes.all() {
            return None;
        }
    } else if is_mouse_drag_bits(m.b)
        && is_mouse_release_bits(m.b)
        && is_mouse_release_bits(m.lb)
        && !modes.all()
    {
        return None;
    }
    if m.sgr_type != b' ' && modes.sgr() {
        let mut buf = Vec::with_capacity(24);
        push_display(
            &mut buf,
            format_args!(
                "\x1b[<{};{};{}{}",
                m.sgr_b,
                px.saturating_add(1),
                py.saturating_add(1),
                char::from(m.sgr_type)
            ),
        );
        return Some(buf);
    }
    if modes.utf8() {
        if m.b > MOUSE_PARAM_UTF8_MAX - MOUSE_PARAM_BTN_OFF
            || px > MOUSE_PARAM_UTF8_MAX - MOUSE_PARAM_POS_OFF
            || py > MOUSE_PARAM_UTF8_MAX - MOUSE_PARAM_POS_OFF
        {
            return None;
        }
        let mut buf = Vec::with_capacity(9);
        buf.extend_from_slice(b"\x1b[M");
        push_utf8_mouse_param(m.b + MOUSE_PARAM_BTN_OFF, &mut buf);
        push_utf8_mouse_param(px + MOUSE_PARAM_POS_OFF, &mut buf);
        push_utf8_mouse_param(py + MOUSE_PARAM_POS_OFF, &mut buf);
        return Some(buf);
    }
    let btn = m.b.saturating_add(MOUSE_PARAM_BTN_OFF);
    if btn > MOUSE_PARAM_MAX {
        return None;
    }
    let col = px.saturating_add(MOUSE_PARAM_POS_OFF).min(MOUSE_PARAM_MAX);
    let row = py.saturating_add(MOUSE_PARAM_POS_OFF).min(MOUSE_PARAM_MAX);
    Some(vec![
        0x1b,
        b'[',
        b'M',
        u8::try_from(btn).unwrap_or(0xff),
        u8::try_from(col).unwrap_or(0xff),
        u8::try_from(row).unwrap_or(0xff),
    ])
}

pub(super) fn write_mouse_to_pane(
    stores: &Stores,
    pane: PaneId,
    m: MouseEventData,
    step: &mut KeyStepResult,
) {
    if m.ignore_for_pane {
        return;
    }
    let Some(detail) = stores.state.pane_detail(pane) else {
        return;
    };
    let Some(meta) = stores.pane_meta(pane) else {
        return;
    };
    if !pane_accepts_input(detail.flags, meta) || !detail.flags.contains(PaneFlags::VISIBLE) {
        return;
    }
    let Some((px, py)) = cmd_mouse_at(stores, pane, m) else {
        return;
    };
    if let Some(data) = encode_mouse_bytes(meta.mouse_modes, m, px, py) {
        step.push_request(RequestKind::WritePane { pane, data });
    }
}
