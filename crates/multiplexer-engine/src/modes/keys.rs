use std::sync::Arc;

use multiplexer_input::{
    KeyAction, KeyContext, KeyOptions, LastMouseState, PendingDoubleClick, RawMouseEvent,
    RoutingState, on_deadline as input_on_deadline, route_key,
};
use multiplexer_lang::{Command, ParseEnv};
use multiplexer_modes::prompt::{NumericPassThrough, expand_template};
use multiplexer_options::{
    Node as OptNode, OptionStore, PaneId as OptPaneId, ScalarValue, SessionId as OptSessionId,
};
use multiplexer_state::{
    ClientId, PaneFlags, PaneId, SessionId, WindowId,
    find::{self, FindFlags, FindState},
    keys::{
        DEFAULT_PREFIX, EncodeOutcome, ExtendedKeysFormat, ExtendedKeysMode, PaneKeyModes,
        encode_key,
    },
};
use multiplexer_text::key::{FOCUS_OUT, KeyCode};

use crate::{
    clients::{self, ClientFlags},
    deadline::{DeadlineQueue, DeadlineTag},
    io::{Output, RedrawScope, RequestKind, StagedRequests},
    stores::{PaneMeta, Stores},
    table::{CommandFlags, command_row},
};

use super::display_panes::handle_display_panes_key;
use super::drag::emit_window_redraws;
use super::exit::{finish_popped_mode, kill_pane_for_mode_exit, pop_pane_mode_restoring_zoom};
use super::menu::{handle_menu_key, menu_mouse_window_coords};
use super::mouse::{
    encode_raw_mouse_bits, is_mouse_drag_bits, is_mouse_release_bits, is_mouse_wheel_bits,
    record_client_mouse_last, write_mouse_to_pane,
};
use super::options::{
    pane_copy_mode_table, read_choice_option, read_flag_option, read_key_option,
    read_string_option, read_u32_option,
};
use super::popup::handle_popup_key;
use super::prompt::{find_visible_standalone_prompt_pane, handle_active_prompt};
use super::switch::handle_switch_mode_key;
use super::templates::{parse_command_bytes_with_aliases, substitute_command_list};
use super::tree::{TreeKeyOrigin, handle_tree_mode_key};
use super::{
    ActivePrompt, CommandTemplate, KEY_CTRL_C, KeyStepResult, MenuAction, MenuState,
    ModeCommandOrder, ModeEvent, MouseEventData, PaneModeKind, PromptOwner, QueuedModeCommand,
    TreeModeId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingMessageClear {
    Keep,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArrivalDispatch {
    Handled,
    Queue(PendingMessageClear),
    QueueFull,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MessageArrival {
    None,
    IgnoreInput,
    ClearPending,
}

pub(crate) fn clear_pending_client_message(
    stores: &mut Stores,
    client: ClientId,
    clear: PendingMessageClear,
    step: &mut KeyStepResult,
) {
    if clear == PendingMessageClear::Clear {
        clear_client_message_and_unfreeze(stores, client, step);
    }
}

pub(crate) fn capture_client_mouse_last(
    stores: &mut Stores,
    client: ClientId,
    event: RawMouseEvent,
) -> LastMouseState {
    let (b, _, _) = encode_raw_mouse_bits(event);
    let (x, y, buttons) = record_client_mouse_last(stores, client, event.x, event.y, b);
    LastMouseState { x, y, buttons }
}

pub(crate) fn expire_key_routing(
    stores: &mut Stores,
    client: ClientId,
    now_ms: u64,
) -> Option<PendingDoubleClick> {
    let routing = stores
        .modes
        .client(client)
        .map(|state| state.routing.clone())?;
    let default_table = stores
        .state
        .client(client)
        .and_then(|snap| snap.session)
        .and_then(|session| {
            read_string_option(
                &stores.options,
                OptNode::Session(OptSessionId(session.raw())),
                b"key-table",
            )
        })
        .unwrap_or(b"root");
    let Ok(outcome) = input_on_deadline(
        &routing,
        &mut stores.modes.table_activity,
        default_table,
        now_ms,
    ) else {
        return None;
    };
    stores.modes.client_mut_or_insert(client).routing = outcome.state;
    sync_key_deadline(&mut stores.deadlines, client, outcome.next_deadline_ms);
    if outcome.repeat_expired {
        stores.mark_status_client(client);
    }
    outcome.double_click
}

pub(crate) fn expire_display_panes(
    stores: &mut Stores,
    output: &mut Output,
    next_request_id: &mut u64,
    pane: PaneId,
) {
    if let Some(popped) = stores.modes.expire_display_panes(pane) {
        let mut reqs = StagedRequests::new();
        finish_popped_mode(stores, pane, popped, &mut reqs);
        clients::emit_staged_requests(output, next_request_id, &mut reqs);
    }
}

pub(crate) fn deliver_pane_mode_key(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    key: KeyCode,
) -> KeyStepResult {
    let mut step = KeyStepResult::default();
    if key.is_mouse() {
        return step;
    }
    let Some(kind) = stores.modes.pane_top_mode(pane) else {
        return step;
    };
    match kind {
        PaneModeKind::Clock => {
            pop_pane_mode_restoring_zoom(stores, pane, &mut step);
        }
        PaneModeKind::DisplayPanes => {
            handle_display_panes_key(stores, pane, key, None, &mut step);
        }
        PaneModeKind::Tree
        | PaneModeKind::Buffer
        | PaneModeKind::Client
        | PaneModeKind::Customize => {
            handle_tree_mode_key(
                stores,
                client,
                pane,
                key,
                None,
                TreeKeyOrigin::NoKeyEvent,
                &mut step,
            );
        }
        PaneModeKind::Switch => {
            handle_switch_mode_key(stores, pane, key, &mut step);
        }
        PaneModeKind::Copy | PaneModeKind::View => {}
    }
    step
}

pub(super) fn check_client_message_arrival(stores: &Stores, client: ClientId) -> MessageArrival {
    if stores.modes.client_message(client).is_some()
        || stores.alerts.client_message(client).is_some()
    {
        if stores.modes.client_message_ignore_keys(client) {
            return MessageArrival::IgnoreInput;
        }
        return MessageArrival::ClearPending;
    }
    MessageArrival::None
}

fn is_dead_pane_key(stores: &Stores, pane: PaneId, key: KeyCode) -> bool {
    if key.is_mouse() || key.is_paste() {
        return false;
    }
    if stores
        .pane_meta(pane)
        .is_none_or(|meta| meta.dead_status.is_none())
    {
        return false;
    }
    let opt_pane = OptNode::Pane(OptPaneId(pane.raw()));
    let remain = read_choice_option(&stores.options, opt_pane, b"remain-on-exit");
    matches!(remain, Some(3 | 4))
}

fn handle_dead_pane_key(
    stores: &mut Stores,
    window: WindowId,
    pane: PaneId,
    key: KeyCode,
    step: &mut KeyStepResult,
) -> bool {
    if !is_dead_pane_key(stores, pane, key) {
        return false;
    }
    let opt_pane = OptNode::Pane(OptPaneId(pane.raw()));
    if let Err(err) =
        stores
            .options
            .set_builtin_scalar(opt_pane, b"remain-on-exit", ScalarValue::Choice(0))
    {
        step.error = Some(err.to_string().into_bytes());
        return true;
    }
    kill_pane_for_mode_exit(stores, pane, &mut step.requests);
    if stores.state.window(window).is_some() {
        emit_window_redraws(stores, window, step);
    }
    true
}

fn is_modal_cancel_key(stores: &Stores, window: WindowId, pane: PaneId, key: KeyCode) -> bool {
    if stores.state.window_modal_pane(window) != Some(pane) {
        return false;
    }
    if stores
        .pane_meta(pane)
        .is_none_or(|meta| !meta.close_on_cancel)
    {
        return false;
    }
    let raw = key.raw();
    raw == 0x1b || raw == KEY_CTRL_C
}

fn handle_modal_cancel_key(
    stores: &mut Stores,
    window: WindowId,
    pane: PaneId,
    key: KeyCode,
    step: &mut KeyStepResult,
) -> bool {
    if !is_modal_cancel_key(stores, window, pane, key) {
        return false;
    }
    kill_pane_for_mode_exit(stores, pane, &mut step.requests);
    if stores.state.window(window).is_some() {
        emit_window_redraws(stores, window, step);
    }
    true
}

fn is_capture_all_keys(stores: &Stores, pane: PaneId, key: KeyCode) -> bool {
    if key.is_mouse() || stores.modes.pane_top_mode(pane).is_some() {
        return false;
    }
    stores
        .pane_meta(pane)
        .is_some_and(|meta| meta.capture_all_keys && meta.dead_status.is_none())
}

fn handle_capture_all_keys(
    stores: &Stores,
    pane: PaneId,
    key: KeyCode,
    step: &mut KeyStepResult,
) -> bool {
    if !is_capture_all_keys(stores, pane, key) {
        return false;
    }
    write_key_to_pane(stores, pane, key, step);
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrivalQueueRoom {
    Host(usize),
    SendKeys(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyDelivery {
    NotOffered,
    NotConsumed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuQueueMode {
    Direct,
    Queued,
}

#[derive(Clone, Copy)]
struct WritableKeyArrival {
    client: ClientId,
    window: WindowId,
    active_pane: Option<PaneId>,
    clean_key: KeyCode,
    pending_clear: PendingMessageClear,
    queue_room: Option<ArrivalQueueRoom>,
    delivery: KeyDelivery,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptPassThrough {
    HandlesKey,
    TemplateError,
    PassThrough { commands: usize },
}

fn preview_prompt_pass_through(
    stores: &Stores,
    preview_env: &mut Option<ParseEnv>,
    active: &ActivePrompt,
    clean_key: KeyCode,
) -> PromptPassThrough {
    let ActivePrompt::CommandPrompt {
        sequence, template, ..
    } = active
    else {
        return PromptPassThrough::HandlesKey;
    };
    let answers = match sequence.preview_numeric_pass_through(clean_key) {
        NumericPassThrough::HandlesKey => return PromptPassThrough::HandlesKey,
        NumericPassThrough::MultiStep => return PromptPassThrough::PassThrough { commands: 0 },
        NumericPassThrough::FinalStep(answers) => answers,
    };
    let refs: Vec<&[u8]> = answers.iter().map(Vec::as_slice).collect();
    match template {
        CommandTemplate::Text(raw) => {
            let Ok(expanded) = expand_template(raw, &refs) else {
                return PromptPassThrough::TemplateError;
            };
            let env = preview_env.get_or_insert_with(|| stores.parse_env.clone());
            let aliases = stores.command_aliases();
            match parse_command_bytes_with_aliases(&aliases, env, &expanded) {
                Ok((commands, _)) => PromptPassThrough::PassThrough {
                    commands: commands.len(),
                },
                Err(_) => PromptPassThrough::TemplateError,
            }
        }
        CommandTemplate::Block(commands) => match substitute_command_list(commands, &refs) {
            Ok(replaced) => PromptPassThrough::PassThrough {
                commands: replaced.len(),
            },
            Err(_) => PromptPassThrough::TemplateError,
        },
    }
}

fn required_host_key_queue_room(
    stores: &Stores,
    client: ClientId,
    window: WindowId,
    active_pane: Option<PaneId>,
    clean_key: KeyCode,
) -> Option<usize> {
    let mut commands = 0usize;
    let mut preview_env = None;
    if let Some(prompt) = stores.modes.client_prompt(client) {
        match preview_prompt_pass_through(stores, &mut preview_env, prompt, clean_key) {
            PromptPassThrough::HandlesKey | PromptPassThrough::TemplateError => return None,
            PromptPassThrough::PassThrough { commands: n } => {
                commands = commands.saturating_add(n);
            }
        }
    }
    if let Some(prompt_pane) = find_visible_standalone_prompt_pane(stores, window, active_pane)
        && let Some(prompt) = stores.modes.pane_prompt(prompt_pane)
    {
        match preview_prompt_pass_through(stores, &mut preview_env, prompt, clean_key) {
            PromptPassThrough::HandlesKey => return (commands > 0).then_some(commands),
            PromptPassThrough::TemplateError => return None,
            PromptPassThrough::PassThrough { commands: n } => {
                commands = commands.saturating_add(n);
            }
        }
    }
    Some(commands.saturating_add(1))
}

fn menu_key_choice_index(menu: &MenuState, clean_key: KeyCode) -> Option<usize> {
    if clean_key.is_mouse() {
        return None;
    }
    let base = clean_key.raw() & !0x00ff_0000_0000_0000;
    for (idx, item) in menu.items.iter().enumerate() {
        if !item.is_selectable() || item.key == KeyCode::NONE || item.key == KeyCode::UNKNOWN {
            continue;
        }
        if base == (item.key.raw() & !0x00ff_0000_0000_0000) {
            return Some(idx);
        }
    }
    if base == 0x0d {
        return menu.choice.map(|c| c as usize);
    }
    None
}

pub(super) fn menu_mouse_choice_index(menu: &MenuState, mouse: MouseEventData) -> Option<usize> {
    if menu.no_mouse {
        return None;
    }
    let is_move = is_mouse_drag_bits(mouse.b) && is_mouse_release_bits(mouse.b);
    let is_release = is_mouse_release_bits(mouse.b);
    let is_wheel = is_mouse_wheel_bits(mouse.b);
    let is_drag = is_mouse_drag_bits(mouse.b);
    let (mx, my) = menu_mouse_window_coords(mouse);
    let count = u32::try_from(menu.items.len()).unwrap_or(0);
    let inside = count > 0
        && mx >= menu.x
        && mx <= menu.x.saturating_add(4).saturating_add(menu.content_width)
        && my >= menu.y.saturating_add(1)
        && my < menu.y.saturating_add(1).saturating_add(count);
    if !inside {
        return None;
    }
    let should_choose = if menu.stay_open {
        !is_wheel && !is_drag
    } else {
        !is_move && is_release
    };
    if should_choose {
        menu.choice.map(|c| c as usize)
    } else {
        None
    }
}

pub(super) fn required_menu_choice_queue_room(
    stores: &Stores,
    menu: &MenuState,
    idx: usize,
    mode: MenuQueueMode,
) -> usize {
    let Some(item) = menu.items.get(idx) else {
        return 0;
    };
    if !item.is_selectable() {
        return 0;
    }
    match menu.action {
        MenuAction::Command => {
            let Some(cmd_bytes) = item.command.as_deref() else {
                return 0;
            };
            if cmd_bytes.is_empty() {
                return 0;
            }
            let aliases = stores.command_aliases();
            let mut preview_env = stores.parse_env.clone();
            match parse_command_bytes_with_aliases(&aliases, &mut preview_env, cmd_bytes) {
                Ok((commands, _)) => commands.len(),
                Err(_) => 0,
            }
        }
        MenuAction::ModeTree {
            opener,
            pane,
            chooser_id,
            line,
        } => required_tree_menu_choice_queue_room(
            stores, opener, pane, chooser_id, line, item.key, mode,
        ),
    }
}

fn required_tree_menu_choice_queue_room(
    stores: &Stores,
    opener: ClientId,
    pane: PaneId,
    chooser_id: TreeModeId,
    line: u32,
    key: KeyCode,
    mode: MenuQueueMode,
) -> usize {
    if key == KeyCode::NONE
        || key == KeyCode::UNKNOWN
        || stores.state.client(opener).is_none()
        || stores.modes.is_pane_editing(pane)
    {
        return 0;
    }
    let Some(tree_state) = stores.modes.pane_tree_state(pane) else {
        return 0;
    };
    if tree_state.id != chooser_id || line >= tree_state.tree.line_count() {
        return 0;
    }
    let mut preview_env = None;
    let mut total = 0usize;
    if let Some(prompt) = stores.modes.pane_prompt(pane) {
        match preview_prompt_pass_through(stores, &mut preview_env, prompt, key) {
            PromptPassThrough::HandlesKey | PromptPassThrough::TemplateError => return 0,
            PromptPassThrough::PassThrough { commands } => {
                total = total.saturating_add(commands);
            }
        }
    }
    let preview = tree_state.tree.preview_menu_commands(line, key);
    total = total.saturating_add(preview.kill_count);
    if preview.kill_count > 0 && mode == MenuQueueMode::Queued {
        total = total.saturating_add(1);
    }
    if !preview.commands.is_empty() {
        let aliases = stores.command_aliases();
        let env = preview_env.get_or_insert_with(|| stores.parse_env.clone());
        for cmd_bytes in &preview.commands {
            if let Ok((commands, _)) = parse_command_bytes_with_aliases(&aliases, env, cmd_bytes) {
                total = total.saturating_add(commands.len());
            }
        }
    }
    total
}

fn handle_window_menu_key_arrival(
    stores: &mut Stores,
    arrival: WritableKeyArrival,
    step: &mut KeyStepResult,
) -> Option<ArrivalDispatch> {
    let menu = stores.modes.window_menu(arrival.window)?;
    let room_check = match arrival.queue_room {
        Some(ArrivalQueueRoom::Host(room)) => Some((room, MenuQueueMode::Direct)),
        Some(ArrivalQueueRoom::SendKeys(room)) => Some((room, MenuQueueMode::Queued)),
        None => None,
    };
    if let Some((room, menu_mode)) = room_check
        && let Some(idx) = menu_key_choice_index(menu, arrival.clean_key)
        && required_menu_choice_queue_room(stores, menu, idx, menu_mode) > room
    {
        return Some(ArrivalDispatch::QueueFull);
    }
    clear_pending_client_message(stores, arrival.client, arrival.pending_clear, step);
    let menu = stores.modes.take_window_menu(arrival.window)?;
    handle_menu_key(
        stores,
        arrival.client,
        arrival.window,
        menu,
        arrival.clean_key,
        None,
        step,
    );
    Some(ArrivalDispatch::Handled)
}

fn handle_writable_key_arrival(
    stores: &mut Stores,
    arrival: WritableKeyArrival,
    step: &mut KeyStepResult,
) -> ArrivalDispatch {
    let WritableKeyArrival {
        client,
        window,
        active_pane,
        clean_key,
        mut pending_clear,
        queue_room,
        delivery,
    } = arrival;
    if stores.modes.has_client_popup(client) {
        clear_pending_client_message(stores, client, pending_clear, step);
        handle_popup_key(stores, client, clean_key, step);
        return ArrivalDispatch::Handled;
    }
    if let Some(pane) = active_pane {
        if is_dead_pane_key(stores, pane, clean_key) {
            clear_pending_client_message(stores, client, pending_clear, step);
            let _ = handle_dead_pane_key(stores, window, pane, clean_key, step);
            return ArrivalDispatch::Handled;
        }
        if is_modal_cancel_key(stores, window, pane, clean_key) {
            clear_pending_client_message(stores, client, pending_clear, step);
            let _ = handle_modal_cancel_key(stores, window, pane, clean_key, step);
            return ArrivalDispatch::Handled;
        }
        if is_capture_all_keys(stores, pane, clean_key) {
            clear_pending_client_message(stores, client, pending_clear, step);
            let _ = handle_capture_all_keys(stores, pane, clean_key, step);
            return ArrivalDispatch::Handled;
        }
    }
    if let Some(dispatch) = handle_window_menu_key_arrival(stores, arrival, step) {
        return dispatch;
    }
    if let Some(ArrivalQueueRoom::Host(room)) = queue_room
        && let Some(needed) =
            required_host_key_queue_room(stores, client, window, active_pane, clean_key)
        && needed > room
    {
        return ArrivalDispatch::QueueFull;
    }
    if delivery == KeyDelivery::NotConsumed {
        return ArrivalDispatch::Queue(pending_clear);
    }
    if stores.modes.has_client_prompt(client) {
        clear_pending_client_message(stores, client, pending_clear, step);
        pending_clear = PendingMessageClear::Keep;
        if let Some(prompt) = stores.modes.take_client_prompt(client)
            && !handle_client_prompt_key(stores, client, prompt, clean_key, step)
        {
            return ArrivalDispatch::Handled;
        }
    }
    if let Some(prompt_pane) = find_visible_standalone_prompt_pane(stores, window, active_pane) {
        clear_pending_client_message(stores, client, pending_clear, step);
        pending_clear = PendingMessageClear::Keep;
        if !handle_pane_prompt_for_pane(stores, client, prompt_pane, clean_key, step) {
            return ArrivalDispatch::Handled;
        }
    }
    ArrivalDispatch::Queue(pending_clear)
}

pub(crate) fn key_meets_arrival_handler(stores: &Stores, client: ClientId, key: KeyCode) -> bool {
    let flags = stores
        .client_store
        .get(client)
        .map_or(ClientFlags::NONE, |cs| cs.flags);
    if flags.intersects(ClientFlags::UNATTACHED_FLAGS) {
        return true;
    }
    let Some(window) = stores.client_current_window(client) else {
        return true;
    };
    if flags.contains(ClientFlags::READONLY) {
        return false;
    }
    let clean_key = KeyCode::from_raw(key.raw() & !multiplexer_input::KEY_SENT);
    let active_pane = stores.state.window(window).map(|w| w.active_pane);
    matches!(
        check_client_message_arrival(stores, client),
        MessageArrival::IgnoreInput
    ) || stores.modes.has_client_popup(client)
        || active_pane.is_some_and(|pane| {
            is_dead_pane_key(stores, pane, clean_key)
                || is_modal_cancel_key(stores, window, pane, clean_key)
                || is_capture_all_keys(stores, pane, clean_key)
        })
        || stores.modes.window_menu(window).is_some()
        || stores.modes.has_client_prompt(client)
        || find_visible_standalone_prompt_pane(stores, window, active_pane).is_some()
}

pub(crate) fn handle_key_arrival(
    stores: &mut Stores,
    client: ClientId,
    key: KeyCode,
    queue_room: Option<ArrivalQueueRoom>,
    delivery: KeyDelivery,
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
    if flags.intersects(ClientFlags::UNATTACHED_FLAGS) {
        return ArrivalDispatch::Handled;
    }
    let Some(session_snap) = stores.state.session(session_id) else {
        return ArrivalDispatch::Handled;
    };
    let Some(link) = stores
        .state
        .window_link(session_id, session_snap.current_window_index)
    else {
        return ArrivalDispatch::Handled;
    };
    if flags.contains(ClientFlags::READONLY) {
        if queue_room == Some(ArrivalQueueRoom::Host(0)) {
            return ArrivalDispatch::QueueFull;
        }
        return ArrivalDispatch::Queue(PendingMessageClear::Keep);
    }
    let pending_clear = match check_client_message_arrival(stores, client) {
        MessageArrival::IgnoreInput => return ArrivalDispatch::Handled,
        MessageArrival::ClearPending => PendingMessageClear::Clear,
        MessageArrival::None => PendingMessageClear::Keep,
    };
    let active_pane = stores.state.window(link.window).map(|w| w.active_pane);
    let clean_key = KeyCode::from_raw(key.raw() & !multiplexer_input::KEY_SENT);
    handle_writable_key_arrival(
        stores,
        WritableKeyArrival {
            client,
            window: link.window,
            active_pane,
            clean_key,
            pending_clear,
            queue_room,
            delivery,
        },
        step,
    )
}

pub(crate) fn handle_queued_key_callback(
    stores: &mut Stores,
    now_ms: u64,
    client: ClientId,
    key: KeyCode,
    step: &mut KeyStepResult,
) {
    let _ = stores.client_store.next_guard_number();
    let Some(session_id) = stores.state.client(client).and_then(|c| c.session) else {
        return;
    };
    if stores
        .client_store
        .get(client)
        .is_some_and(|cs| cs.flags.intersects(ClientFlags::UNATTACHED_FLAGS))
    {
        return;
    }
    let Some(session_snap) = stores.state.session(session_id) else {
        return;
    };
    let Some(link) = stores
        .state
        .window_link(session_id, session_snap.current_window_index)
    else {
        return;
    };
    let active_pane = stores.state.window(link.window).map(|w| w.active_pane);
    stores.state.touch_client_activity(client, now_ms);
    let _ = stores.state.touch_session_activity(session_id, now_ms).ok();
    let clean_key = KeyCode::from_raw(key.raw() & !multiplexer_input::KEY_SENT);
    if clean_key.raw() != FOCUS_OUT {
        clients::update_latest_and_record_active(stores, client);
    }
    route_non_prompt_key(
        stores,
        now_ms,
        client,
        session_id,
        active_pane,
        key,
        None,
        step,
    );
}

fn handle_client_prompt_key(
    stores: &mut Stores,
    client: ClientId,
    prompt: ActivePrompt,
    clean_key: KeyCode,
    step: &mut KeyStepResult,
) -> bool {
    let pass_through = handle_active_prompt(
        stores,
        client,
        prompt,
        PromptOwner::Client(client),
        clean_key,
        step,
    );
    if !stores.modes.has_client_prompt(client) {
        maybe_unfreeze_client_after_override(stores, client);
        stores.mark_status_client(client);
    }
    pass_through
}

pub(super) fn handle_pane_prompt_for_pane(
    stores: &mut Stores,
    client: ClientId,
    prompt_pane: PaneId,
    clean_key: KeyCode,
    step: &mut KeyStepResult,
) -> bool {
    let Some(prompt) = stores.modes.take_pane_prompt(prompt_pane) else {
        return true;
    };
    let prompt_type = prompt.prompt_type();
    let pass_through = handle_active_prompt(
        stores,
        client,
        prompt,
        PromptOwner::Pane(prompt_pane),
        clean_key,
        step,
    );
    if !stores.modes.has_pane_prompt(prompt_pane) {
        stores.modes.push_event(ModeEvent::PromptClosed {
            pane: prompt_pane,
            prompt_type,
        });
    }
    pass_through
}

fn clear_client_message_and_unfreeze(
    stores: &mut Stores,
    client: ClientId,
    step: &mut KeyStepResult,
) {
    stores.clear_client_message_and_maybe_unfreeze(client);
    step.push_request(RequestKind::RedrawClient {
        client,
        scope: RedrawScope::All,
    });
}

pub(super) fn maybe_unfreeze_client_after_override(stores: &mut Stores, client: ClientId) {
    if stores.modes.has_client_prompt(client)
        || stores.modes.client_message(client).is_some()
        || stores.alerts.client_message(client).is_some()
    {
        return;
    }
    if let Some(cs) = stores.client_store.get_mut(client) {
        cs.flags.remove(ClientFlags::FROZEN);
        cs.saved_status = None;
    }
}

fn build_route_key_context(
    stores: &Stores,
    client: ClientId,
    effective_pane: Option<PaneId>,
) -> KeyContext<'static> {
    let pane_mode_table = effective_pane
        .filter(|&p| {
            stores
                .modes
                .pane_top_mode(p)
                .is_some_and(PaneModeKind::is_copy_or_view)
        })
        .map(|p| pane_copy_mode_table(&stores.options, p));
    let pane_exited = effective_pane
        .and_then(|p| stores.pane_meta(p))
        .is_some_and(|meta| meta.dead_status.is_some());
    let pane_capture_all_keys = effective_pane
        .filter(|&p| stores.modes.pane_top_mode(p).is_none())
        .and_then(|p| stores.pane_meta(p))
        .is_some_and(|meta| meta.capture_all_keys && meta.dead_status.is_none());
    KeyContext {
        pane: effective_pane.map(PaneId::raw),
        pane_mode_table,
        pane_capture_all_keys,
        pane_exited,
        read_only: clients::is_readonly_terminal_client(stores, Some(client)),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "routes key or mouse-derived key through client key tables and pane modes"
)]
pub(super) fn route_non_prompt_key(
    stores: &mut Stores,
    now_ms: u64,
    client: ClientId,
    session: SessionId,
    active_pane: Option<PaneId>,
    key: KeyCode,
    mouse: Option<MouseEventData>,
    step: &mut KeyStepResult,
) {
    let mouse_current = mouse.and_then(|m| find::resolve_from_mouse(&stores.state, m.target));
    let effective_pane = if key.is_mouse() {
        mouse_current.and_then(|fs| fs.pane).or(active_pane)
    } else {
        active_pane
    };
    let key_ctx = build_route_key_context(stores, client, effective_pane);
    let key_table = read_string_option(
        &stores.options,
        OptNode::Session(OptSessionId(session.raw())),
        b"key-table",
    )
    .filter(|s| !s.is_empty())
    .unwrap_or(b"root");
    let key_opts = build_key_options(&stores.options, session, key_table);
    let current_routing = stores
        .modes
        .client(client)
        .map_or_else(RoutingState::new, |c| c.routing.clone());
    let outcome = match route_key(
        &current_routing,
        &mut stores.modes.table_activity,
        key,
        now_ms,
        &key_ctx,
        &key_opts,
        &stores.keys,
    ) {
        Ok(outcome) => outcome,
        Err(error) => {
            step.error = Some(error.to_string().into_bytes());
            return;
        }
    };
    let redraw_status = outcome.redraw_status;
    let action_owned = match outcome.action {
        KeyAction::RunBinding { binding, .. } => {
            RoutedAction::RunBinding(binding.shared_commands())
        }
        KeyAction::SendToPane { pane, key } | KeyAction::PasteToPane { pane, key } => {
            RoutedAction::SendToPane(PaneId::new(pane), key)
        }
        KeyAction::Drop => RoutedAction::Drop,
    };
    stores.modes.client_mut_or_insert(client).routing = outcome.state;
    sync_key_deadline(&mut stores.deadlines, client, outcome.next_deadline_ms);
    if redraw_status {
        stores.mark_status_client(client);
    }
    execute_routed_action(
        stores,
        client,
        key,
        mouse,
        mouse_current,
        action_owned,
        step,
    );
}

fn execute_routed_action(
    stores: &mut Stores,
    client: ClientId,
    key: KeyCode,
    mouse: Option<MouseEventData>,
    mouse_current: Option<FindState>,
    action: RoutedAction,
    step: &mut KeyStepResult,
) {
    let clean_key = KeyCode::from_raw(key.raw() & !multiplexer_input::KEY_SENT);
    match action {
        RoutedAction::Drop | RoutedAction::RunBinding(None) => {}
        RoutedAction::RunBinding(Some(commands)) => {
            if !commands.is_empty() {
                let is_readonly = stores
                    .client_store
                    .get(client)
                    .is_some_and(|cs| cs.flags.contains(ClientFlags::READONLY));
                if is_readonly
                    && !commands
                        .iter()
                        .all(|cmd| command_row(cmd.kind).flags.contains(CommandFlags::READONLY))
                {
                    step.readonly_binding_error = true;
                    return;
                }
                let current = if key.is_mouse() {
                    mouse_current
                        .or_else(|| find::from_client(&stores.state, Some(client), FindFlags::NONE))
                        .unwrap_or_else(FindState::empty)
                } else {
                    find::from_client(&stores.state, Some(client), FindFlags::NONE)
                        .unwrap_or_else(FindState::empty)
                };
                step.push_command(QueuedModeCommand {
                    client: None,
                    commands,
                    current,
                    event_key: clean_key,
                    mouse_event: mouse,
                    order: ModeCommandOrder::FollowKey,
                });
            }
        }
        RoutedAction::SendToPane(pane, forwarded_key) => {
            let clean_forwarded =
                KeyCode::from_raw(forwarded_key.raw() & !multiplexer_input::KEY_SENT);
            deliver_pane_key(stores, client, pane, clean_forwarded, mouse, step);
        }
    }
}

enum RoutedAction {
    RunBinding(Option<Arc<[Command]>>),
    SendToPane(PaneId, KeyCode),
    Drop,
}

fn build_key_options<'a>(
    options: &OptionStore,
    session: SessionId,
    key_table: &'a [u8],
) -> KeyOptions<'a> {
    let snode = OptNode::Session(OptSessionId(session.raw()));
    KeyOptions {
        prefix: read_key_option(options, snode, b"prefix").unwrap_or(DEFAULT_PREFIX),
        prefix2: read_key_option(options, snode, b"prefix2").unwrap_or(KeyCode::NONE),
        key_table,
        repeat_time_ms: read_u32_option(options, snode, b"repeat-time", 500),
        initial_repeat_time_ms: read_u32_option(options, snode, b"initial-repeat-time", 0),
        prefix_timeout_ms: read_u32_option(options, OptNode::Server, b"prefix-timeout", 0),
        assume_paste_time_ms: read_u32_option(options, snode, b"assume-paste-time", 1),
        mouse: read_flag_option(options, snode, b"mouse").unwrap_or(false),
        terminal_bracketed_paste: false,
    }
}

pub(super) fn sync_key_deadline(
    deadlines: &mut DeadlineQueue,
    client: ClientId,
    next_ms: Option<u64>,
) {
    deadlines.cancel_matching(DeadlineTag::KeyRepeat, client.raw());
    if let Some(at_ms) = next_ms {
        let _ = deadlines
            .arm(at_ms, DeadlineTag::KeyRepeat, client.raw())
            .ok();
    }
}

pub(super) fn deliver_pane_key(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    key: KeyCode,
    mouse: Option<MouseEventData>,
    step: &mut KeyStepResult,
) {
    if let Some(window) = stores.state.pane(pane).map(|p| p.window)
        && handle_dead_pane_key(stores, window, pane, key, step)
    {
        return;
    }
    let Some(kind) = stores.modes.pane_top_mode(pane) else {
        if key.is_mouse() {
            if let Some(m) = mouse {
                write_mouse_to_pane(stores, pane, m, step);
            }
        } else {
            write_key_to_pane(stores, pane, key, step);
        }
        return;
    };
    match kind {
        PaneModeKind::Clock => {
            if !key.is_mouse() {
                pop_pane_mode_restoring_zoom(stores, pane, step);
            }
        }
        PaneModeKind::DisplayPanes => {
            handle_display_panes_key(stores, pane, key, mouse, step);
        }
        PaneModeKind::Tree
        | PaneModeKind::Buffer
        | PaneModeKind::Client
        | PaneModeKind::Customize => {
            handle_tree_mode_key(
                stores,
                client,
                pane,
                key,
                mouse,
                TreeKeyOrigin::KeyEvent,
                step,
            );
        }
        PaneModeKind::Switch => {
            if !key.is_mouse() {
                handle_switch_mode_key(stores, pane, key, step);
            }
        }
        PaneModeKind::Copy | PaneModeKind::View => {}
    }
}

pub(super) fn pane_accepts_input(flags: PaneFlags, meta: &PaneMeta) -> bool {
    flags.contains(PaneFlags::HAS_PTY) && meta.dead_status.is_none() && !meta.input_off
}

pub(super) fn effective_popup_modes(options: &OptionStore, base: PaneKeyModes) -> PaneKeyModes {
    let mut modes = base;
    let opt_backspace = read_key_option(options, OptNode::Server, b"backspace")
        .unwrap_or_else(|| KeyCode::from_raw(0x7f));
    if opt_backspace != KeyCode::from_raw(0x7f) {
        modes.backspace = opt_backspace;
    }
    if read_choice_option(options, OptNode::Server, b"extended-keys-format").unwrap_or(1) == 0 {
        modes.extended_keys_format = ExtendedKeysFormat::CsiU;
    }
    modes
}

fn effective_pane_modes(options: &OptionStore, base: PaneKeyModes) -> PaneKeyModes {
    let mut modes = base;
    let opt_backspace = read_key_option(options, OptNode::Server, b"backspace")
        .unwrap_or_else(|| KeyCode::from_raw(0x7f));
    if opt_backspace != KeyCode::from_raw(0x7f) {
        modes.backspace = opt_backspace;
    }
    if read_choice_option(options, OptNode::Server, b"extended-keys-format").unwrap_or(1) == 0 {
        modes.extended_keys_format = ExtendedKeysFormat::CsiU;
    }
    if read_choice_option(options, OptNode::Server, b"extended-keys").unwrap_or(0) == 2
        && modes.extended_keys == ExtendedKeysMode::Standard
    {
        modes.extended_keys = ExtendedKeysMode::Mode1;
    }
    modes
}

fn write_key_to_pane(stores: &Stores, pane: PaneId, key: KeyCode, step: &mut KeyStepResult) {
    if key.is_mouse() {
        return;
    }
    let Some(detail) = stores.state.pane_detail(pane) else {
        return;
    };
    let Some(meta) = stores.pane_meta(pane) else {
        return;
    };
    if !pane_accepts_input(detail.flags, meta) {
        return;
    }
    let target_modes = effective_pane_modes(&stores.options, meta.key_modes);
    let mut data = Vec::new();
    match encode_key(key, target_modes, &mut data) {
        EncodeOutcome::Accepted => {
            if !data.is_empty() {
                step.push_request(RequestKind::WritePane { pane, data });
            }
            if read_flag_option(
                &stores.options,
                OptNode::Pane(OptPaneId(pane.raw())),
                b"synchronize-panes",
            )
            .unwrap_or(false)
            {
                write_key_to_sync_peers(stores, detail.window, pane, key, step);
            }
        }
        EncodeOutcome::Rejected { difference } => {
            if let Some(diff) = difference {
                step.push_difference(diff.quirk_id());
            }
        }
    }
}

fn write_key_to_sync_peers(
    stores: &Stores,
    window: WindowId,
    pane: PaneId,
    key: KeyCode,
    step: &mut KeyStepResult,
) {
    let mut window_panes = Vec::new();
    stores.state.collect_window_panes(window, &mut window_panes);
    for other in window_panes {
        if other == pane {
            continue;
        }
        let Some(other_detail) = stores.state.pane_detail(other) else {
            continue;
        };
        let Some(other_meta) = stores.pane_meta(other) else {
            continue;
        };
        if !pane_accepts_input(other_detail.flags, other_meta)
            || !other_detail.flags.contains(PaneFlags::VISIBLE)
            || stores.modes.pane_top_mode(other).is_some()
            || !read_flag_option(
                &stores.options,
                OptNode::Pane(OptPaneId(other.raw())),
                b"synchronize-panes",
            )
            .unwrap_or(false)
        {
            continue;
        }
        let other_modes = effective_pane_modes(&stores.options, other_meta.key_modes);
        let mut other_data = Vec::new();
        if matches!(
            encode_key(key, other_modes, &mut other_data),
            EncodeOutcome::Accepted
        ) && !other_data.is_empty()
        {
            step.push_request(RequestKind::WritePane {
                pane: other,
                data: other_data,
            });
        }
    }
}
