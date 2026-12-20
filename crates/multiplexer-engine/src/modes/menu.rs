use std::sync::Arc;

use multiplexer_modes::tree::ChooserKind;
use multiplexer_options::{Node as OptNode, SessionId as OptSessionId, WindowId as OptWindowId};
use multiplexer_state::{ClientId, PaneId, WindowId};
use multiplexer_text::key::{self, KeyCode};
use multiplexer_view::{StatusPosition, format_width};

use crate::{
    clients::ClientFlags,
    commands::expand_error_result,
    context::{CommandContext, CommandResult},
    stores::Stores,
    variables::FormatTarget,
    view::{MenuBorderLines, effective_pane_signed_rect},
};

use super::drag::emit_window_redraws;
use super::mouse::{
    MOUSE_MASK_BUTTONS, is_mouse_drag_bits, is_mouse_release_bits, is_mouse_wheel_bits,
};
use super::options::read_choice_option;
use super::templates::parse_command_bytes;
use super::tree::{TreeKeyOrigin, handle_tree_mode_key};
use super::tree_items::{apply_rebuild_error, rebuild_pane_tree};
use super::{
    KeyStepResult, MenuAction, MenuItemState, MenuState, ModeCommandOrder, ModeEvent,
    MouseEventData, PaneMode, QueuedModeCommand, TreeModeId, WindowMenuFocusState,
};

#[derive(Clone, Copy)]
enum MenuNavOutcome {
    Redraw,
    Keep,
    Choose,
    Close,
}

pub(super) fn cancel_menu_action(action: MenuAction) {
    match action {
        MenuAction::Command | MenuAction::ModeTree { .. } => {}
    }
}

fn close_window_menu(stores: &mut Stores, window: WindowId, step: &mut KeyStepResult) {
    stores.modes.push_event(ModeEvent::WindowMenuFocus {
        window,
        state: WindowMenuFocusState::Closed,
    });
    emit_window_redraws(stores, window, step);
}

fn cancel_window_menu(
    stores: &mut Stores,
    window: WindowId,
    action: MenuAction,
    step: &mut KeyStepResult,
) {
    cancel_menu_action(action);
    close_window_menu(stores, window, step);
}

fn menu_nav_key(menu: &mut MenuState, base: u64) -> MenuNavOutcome {
    const KEY_UP: u64 = 0x0000_0002_0000_001b;
    const KEY_DOWN: u64 = 0x0000_0002_0000_001c;
    const KEY_HOME: u64 = 0x0000_0002_0000_0016;
    const KEY_END: u64 = 0x0000_0002_0000_0017;
    const KEY_NPAGE: u64 = 0x0000_0002_0000_0018;
    const KEY_PPAGE: u64 = 0x0000_0002_0000_0019;
    const KEY_BTAB: u64 = 0x0000_0002_0000_0028;
    const KEY_CTRL_B: u64 = (b'b' as u64) | key::CTRL;
    const KEY_CTRL_C: u64 = (b'c' as u64) | key::CTRL;
    const KEY_CTRL_G: u64 = (b'g' as u64) | key::CTRL;
    const KEY_CTRL_LBRACKET: u64 = (b'[' as u64) | key::CTRL;

    match base {
        KEY_UP | KEY_BTAB | 0x6b => {
            menu_step_choice(menu, -1);
            MenuNavOutcome::Redraw
        }
        KEY_DOWN | 0x6a => {
            menu_step_choice(menu, 1);
            MenuNavOutcome::Redraw
        }
        KEY_PPAGE | KEY_CTRL_B => {
            menu_page_up(menu);
            MenuNavOutcome::Redraw
        }
        KEY_NPAGE => {
            menu_page_down(menu);
            MenuNavOutcome::Redraw
        }
        KEY_HOME | 0x67 => {
            menu.choice = menu
                .items
                .iter()
                .position(MenuItemState::is_selectable)
                .and_then(|idx| u32::try_from(idx).ok());
            MenuNavOutcome::Redraw
        }
        KEY_END | 0x47 => {
            menu.choice = menu
                .items
                .iter()
                .rposition(MenuItemState::is_selectable)
                .and_then(|idx| u32::try_from(idx).ok());
            MenuNavOutcome::Redraw
        }
        0x0d => MenuNavOutcome::Choose,
        0x1b | KEY_CTRL_LBRACKET | KEY_CTRL_C | KEY_CTRL_G | 0x71 => MenuNavOutcome::Close,
        _ => MenuNavOutcome::Keep,
    }
}

pub(super) fn handle_menu_key(
    stores: &mut Stores,
    client: ClientId,
    window: WindowId,
    mut menu: MenuState,
    key: KeyCode,
    mouse: Option<MouseEventData>,
    step: &mut KeyStepResult,
) {
    if key.is_mouse() {
        handle_menu_mouse(stores, client, window, menu, mouse, step);
        return;
    }
    let base = key.raw() & !0x00ff_0000_0000_0000;
    for (idx, item) in menu.items.iter().enumerate() {
        if !item.is_selectable() || item.key == KeyCode::NONE || item.key == KeyCode::UNKNOWN {
            continue;
        }
        if base == (item.key.raw() & !0x00ff_0000_0000_0000) {
            menu.choice = u32::try_from(idx).ok();
            choose_menu_item(stores, client, window, menu, step);
            return;
        }
    }
    match menu_nav_key(&mut menu, base) {
        MenuNavOutcome::Redraw => {
            stores.modes.restore_window_menu(window, menu);
            emit_window_redraws(stores, window, step);
        }
        MenuNavOutcome::Keep => stores.modes.restore_window_menu(window, menu),
        MenuNavOutcome::Choose => choose_menu_item(stores, client, window, menu, step),
        MenuNavOutcome::Close => cancel_window_menu(stores, window, menu.action, step),
    }
}

fn menu_step_choice(menu: &mut MenuState, delta: i32) {
    let count = menu.items.len();
    if count == 0 {
        return;
    }
    let start = menu.choice.map_or(0usize, |c| (c as usize).min(count - 1));
    let mut cur = match menu.choice {
        None => {
            if delta < 0 {
                count - 1
            } else {
                0
            }
        }
        Some(c) => {
            let idx = (c as usize).min(count - 1);
            if delta < 0 {
                if idx == 0 { count - 1 } else { idx - 1 }
            } else if idx + 1 >= count {
                0
            } else {
                idx + 1
            }
        }
    };
    for _ in 0..count {
        if menu.items[cur].is_selectable() {
            menu.choice = u32::try_from(cur).ok();
            return;
        }
        if cur == start {
            break;
        }
        cur = if delta < 0 {
            if cur == 0 { count - 1 } else { cur - 1 }
        } else if cur + 1 >= count {
            0
        } else {
            cur + 1
        };
    }
}

fn menu_page_up(menu: &mut MenuState) {
    let Some(cur) = menu.choice else {
        menu.choice = menu
            .items
            .iter()
            .position(MenuItemState::is_selectable)
            .and_then(|idx| u32::try_from(idx).ok());
        return;
    };
    let mut idx = cur as usize;
    let mut steps = 5u32;
    while steps > 0 && idx > 0 {
        idx -= 1;
        if menu.items[idx].is_selectable() {
            steps -= 1;
        }
    }
    while idx < menu.items.len() && !menu.items[idx].is_selectable() {
        idx += 1;
    }
    if idx < menu.items.len() {
        menu.choice = u32::try_from(idx).ok();
    }
}

fn menu_page_down(menu: &mut MenuState) {
    let count = menu.items.len();
    if count == 0 {
        return;
    }
    let mut idx = menu.choice.map_or(0usize, |c| (c as usize).min(count - 1));
    let mut steps = 5u32;
    while steps > 0 && idx + 1 < count {
        idx += 1;
        if menu.items[idx].is_selectable() {
            steps -= 1;
        }
    }
    while !menu.items[idx].is_selectable() && idx > 0 {
        idx -= 1;
    }
    if menu.items[idx].is_selectable() {
        menu.choice = u32::try_from(idx).ok();
    }
}

fn choose_menu_item(
    stores: &mut Stores,
    client: ClientId,
    window: WindowId,
    menu: MenuState,
    step: &mut KeyStepResult,
) {
    let Some(idx) = menu.choice.map(|c| c as usize) else {
        cancel_window_menu(stores, window, menu.action, step);
        return;
    };
    let Some(item) = menu.items.get(idx) else {
        cancel_window_menu(stores, window, menu.action, step);
        return;
    };
    if !item.is_selectable() {
        if menu.stay_open {
            stores.modes.restore_window_menu(window, menu);
        } else {
            cancel_window_menu(stores, window, menu.action, step);
        }
        return;
    }
    match menu.action {
        MenuAction::Command => {
            if let Some(cmd_bytes) = item.command.as_deref()
                && !cmd_bytes.is_empty()
            {
                match parse_command_bytes(stores, cmd_bytes) {
                    Ok((commands, fixes)) => {
                        step.extend_differences(fixes);
                        if !commands.is_empty() {
                            step.push_command(QueuedModeCommand {
                                client: Some(client),
                                commands: Arc::from(commands),
                                current: menu.target_fs,
                                event_key: menu.event_key,
                                mouse_event: menu.mouse_event,
                                order: ModeCommandOrder::Back,
                            });
                        }
                    }
                    Err(message) => step.error = Some(message),
                }
            }
        }
        MenuAction::ModeTree {
            opener,
            pane,
            chooser_id,
            line,
        } => {
            if stores.state.client(opener).is_some() {
                dispatch_tree_menu_choice(stores, opener, pane, chooser_id, line, item.key, step);
            }
        }
    }
    close_window_menu(stores, window, step);
}

fn dispatch_tree_menu_choice(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    chooser_id: TreeModeId,
    line: u32,
    key: KeyCode,
    step: &mut KeyStepResult,
) {
    if key == KeyCode::NONE || key == KeyCode::UNKNOWN {
        return;
    }
    {
        let Some(PaneMode::Tree(tree_state)) = stores
            .modes
            .pane_mut(pane)
            .and_then(|p| p.stack.last_mut())
            .map(|e| &mut e.mode)
        else {
            return;
        };
        if tree_state.id != chooser_id || line >= tree_state.tree.line_count() {
            return;
        }
        tree_state.tree.select_line_from_menu(line);
    }
    handle_tree_mode_key(
        stores,
        client,
        pane,
        key,
        None,
        TreeKeyOrigin::NoKeyEvent,
        step,
    );
    update_chooser_after_status_redraw(stores, pane, step);
}

fn update_chooser_after_status_redraw(stores: &mut Stores, pane: PaneId, step: &mut KeyStepResult) {
    let rebuilds = stores.modes.pane_tree_state(pane).is_some_and(|ts| {
        matches!(
            ts.tree.kind(),
            ChooserKind::Tree(_) | ChooserKind::Buffer | ChooserKind::Client
        )
    });
    if !rebuilds {
        return;
    }
    if let Err(err) = rebuild_pane_tree(stores, pane) {
        apply_rebuild_error(err, pane, step);
    }
}

#[derive(Clone, Copy)]
enum MenuOutsideAction {
    Close,
    ClearChoice,
}

pub(super) fn handle_menu_mouse(
    stores: &mut Stores,
    client: ClientId,
    window: WindowId,
    mut menu: MenuState,
    mouse: Option<MouseEventData>,
    step: &mut KeyStepResult,
) {
    let Some(m) = mouse else {
        stores.modes.restore_window_menu(window, menu);
        return;
    };
    let is_move = is_mouse_drag_bits(m.b) && is_mouse_release_bits(m.b);
    let is_release = is_mouse_release_bits(m.b);
    let is_wheel = is_mouse_wheel_bits(m.b);
    let is_drag = is_mouse_drag_bits(m.b);
    if menu.no_mouse {
        if (m.b & MOUSE_MASK_BUTTONS) != 0 {
            cancel_window_menu(stores, window, menu.action, step);
            return;
        }
        stores.modes.restore_window_menu(window, menu);
        return;
    }
    let (mx, my) = menu_mouse_window_coords(m);
    let count = u32::try_from(menu.items.len()).unwrap_or(0);
    let px = menu.x;
    let py = menu.y;
    let width = menu.content_width;
    let inside = count > 0
        && mx >= px
        && mx <= px.saturating_add(4).saturating_add(width)
        && my >= py.saturating_add(1)
        && my < py.saturating_add(1).saturating_add(count);

    if !inside {
        let should_close = if menu.stay_open {
            !is_release && !is_wheel && !is_drag
        } else {
            !is_move && is_release
        };
        let action = if should_close {
            MenuOutsideAction::Close
        } else {
            MenuOutsideAction::ClearChoice
        };
        handle_menu_mouse_outside(stores, window, menu, action, step);
        return;
    }

    let row = my.saturating_sub(py.saturating_add(1));
    let old = menu.choice;
    let should_choose = if menu.stay_open {
        !is_wheel && !is_drag
    } else {
        !is_move && is_release
    };
    if should_choose {
        choose_menu_item(stores, client, window, menu, step);
        return;
    }
    menu.choice = Some(row);
    stores.modes.restore_window_menu(window, menu);
    if old != Some(row) {
        emit_window_redraws(stores, window, step);
    }
}

fn handle_menu_mouse_outside(
    stores: &mut Stores,
    window: WindowId,
    mut menu: MenuState,
    action: MenuOutsideAction,
    step: &mut KeyStepResult,
) {
    if matches!(action, MenuOutsideAction::Close) {
        cancel_window_menu(stores, window, menu.action, step);
        return;
    }
    let changed = menu.choice.is_some();
    menu.choice = None;
    stores.modes.restore_window_menu(window, menu);
    if changed {
        emit_window_redraws(stores, window, step);
    }
}

pub(super) fn menu_mouse_window_coords(m: MouseEventData) -> (u32, u32) {
    if let Some(sr) = m.status_row {
        if sr == 0 {
            if m.y < m.status_lines {
                return (u32::MAX, u32::MAX);
            }
            return (
                m.x.saturating_add(m.ox),
                m.y.saturating_sub(m.status_lines).saturating_add(m.oy),
            );
        }
        if m.y >= sr {
            return (u32::MAX, u32::MAX);
        }
    }
    (m.x.saturating_add(m.ox), m.y.saturating_add(m.oy))
}

pub(crate) fn format_menu_item_display(
    expanded_name: &[u8],
    key: KeyCode,
    client_width: u32,
) -> Vec<u8> {
    let mut max_w = client_width.saturating_sub(4);
    let mut key_buf = Vec::new();
    let slen = u32::try_from(expanded_name.len()).unwrap_or(u32::MAX);
    if expanded_name.first() != Some(&b'-') && key != KeyCode::NONE && key != KeyCode::UNKNOWN {
        let _ = key.format_into(&mut key_buf);
        if !key_buf.is_empty() {
            let keylen = u32::try_from(key_buf.len())
                .unwrap_or(u32::MAX)
                .saturating_add(3);
            if keylen <= max_w / 4 {
                max_w = max_w.saturating_sub(keylen);
            } else if keylen >= max_w || slen >= max_w.saturating_sub(keylen) {
                key_buf.clear();
            }
        }
    }
    let truncated = slen > max_w;
    if truncated {
        max_w = max_w.saturating_sub(1);
    }
    let mut out = trim_format_right(expanded_name, max_w);
    if truncated {
        out.push(b'>');
    }
    if !key_buf.is_empty() {
        out.extend_from_slice(b"#[default] #[align=right](");
        out.extend_from_slice(&key_buf);
        out.push(b')');
    }
    out
}

fn trim_format_right(input: &[u8], max_width: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut used = 0u32;
    let mut idx = 0usize;
    while idx < input.len() {
        if input[idx] == b'#' && idx + 1 < input.len() {
            if input[idx + 1] == b'[' {
                let start = idx;
                idx += 2;
                let mut depth = 1u32;
                while idx < input.len() && depth > 0 {
                    if input[idx] == b'[' {
                        depth += 1;
                    } else if input[idx] == b']' {
                        depth -= 1;
                    }
                    idx += 1;
                }
                out.extend_from_slice(&input[start..idx]);
                continue;
            }
            if input[idx + 1] == b'#' {
                if used + 1 > max_width {
                    break;
                }
                out.extend_from_slice(b"##");
                used += 1;
                idx += 2;
                continue;
            }
        }
        let next = next_utf8_char_end(input, idx);
        let ch_bytes = &input[idx..next];
        let cw = multiplexer_text::width::bytes(ch_bytes);
        if used.saturating_add(cw) > max_width {
            break;
        }
        out.extend_from_slice(ch_bytes);
        used = used.saturating_add(cw);
        idx = next;
    }
    out
}

fn next_utf8_char_end(bytes: &[u8], start: usize) -> usize {
    let first = bytes[start];
    let len = if first < 0x80 {
        1
    } else if first & 0xe0 == 0xc0 {
        2
    } else if first & 0xf0 == 0xe0 {
        3
    } else if first & 0xf8 == 0xf0 {
        4
    } else {
        1
    };
    (start + len).min(bytes.len())
}

pub(crate) fn build_and_place_menu(
    ctx: &mut CommandContext<'_>,
    tc: ClientId,
    title: Vec<u8>,
    items: Vec<MenuItemState>,
    starting_choice: Option<u32>,
    border_override: Option<MenuBorderLines>,
) -> Result<(WindowId, MenuState), CommandResult> {
    let mut content_width = format_width(&title).unwrap_or(0);
    for item in &items {
        if let Some(display) = item.display_name.as_deref() {
            let mut w = format_width(display).unwrap_or(0);
            if display.first() == Some(&b'-') {
                w = w.saturating_sub(1);
            }
            content_width = content_width.max(w);
        }
    }
    let box_w = content_width.saturating_add(4);
    let box_h = u32::try_from(items.len()).unwrap_or(0).saturating_add(2);
    let target_win = ctx.target().window;
    let current_win = ctx.stores().client_current_window(tc);
    let shown_win = if ctx.mouse_event().is_some() {
        current_win.or(target_win)
    } else {
        target_win.or(current_win)
    };
    let Some(win_id) = shown_win.filter(|&wid| ctx.state().window(wid).is_some()) else {
        return Err(CommandResult::Done);
    };
    let win_node = OptNode::Window(OptWindowId(target_win.unwrap_or(win_id).raw()));
    let border_lines = border_override.unwrap_or_else(|| {
        let choice = read_choice_option(ctx.options(), win_node, b"menu-border-lines").unwrap_or(0);
        MenuBorderLines::from_choice(choice)
    });
    let (mut px, mut py) = compute_menu_position(ctx, tc, win_id, box_w, box_h)?;
    if let Some(win) = ctx.state().window(win_id) {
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
    ctx.stores_mut().set_window_menu_last_pos(win_id, px, py);
    let no_mouse = ctx.mouse_event().is_none() && !ctx.has_flag(b'M');
    let choice = resolve_menu_initial_choice_tmux(&items, starting_choice, no_mouse);
    Ok((
        win_id,
        MenuState {
            title,
            items,
            content_width,
            x: px,
            y: py,
            width: box_w,
            height: box_h,
            border_lines,
            style_override: ctx.flag_value(b's').map(<[u8]>::to_vec),
            selected_style_override: ctx.flag_value(b'H').map(<[u8]>::to_vec),
            border_style_override: ctx.flag_value(b'S').map(<[u8]>::to_vec),
            choice,
            stay_open: ctx.has_flag(b'O'),
            no_mouse,
            target_fs: *ctx.target(),
            event_key: ctx.event_key(),
            mouse_event: ctx.mouse_event(),
            action: MenuAction::Command,
        },
    ))
}

fn resolve_menu_initial_choice_tmux(
    items: &[MenuItemState],
    starting: Option<u32>,
    no_mouse: bool,
) -> Option<u32> {
    if !no_mouse {
        return None;
    }
    let start_u32 = starting?;
    let count = items.len();
    if count == 0 {
        return None;
    }
    if (start_u32 as usize) >= count {
        let mut idx = count - 1;
        for _ in 0..count {
            if items[idx].is_selectable() {
                return u32::try_from(idx).ok();
            }
            idx = if idx == 0 { count - 1 } else { idx - 1 };
        }
        None
    } else {
        let start = start_u32 as usize;
        for offset in 0..count {
            let idx = (start + offset) % count;
            if items[idx].is_selectable() {
                return u32::try_from(idx).ok();
            }
        }
        None
    }
}

fn compute_menu_position(
    ctx: &mut CommandContext<'_>,
    tc: ClientId,
    win_id: WindowId,
    w: u32,
    h: u32,
) -> Result<(u32, u32), CommandResult> {
    let (win_width, win_height, active_pane) =
        ctx.state().window(win_id).map_or((80, 24, None), |win| {
            (win.width, win.height, Some(win.active_pane))
        });
    let max_x = i64::from(win_width.saturating_sub(w));
    let max_y = i64::from(win_height.saturating_sub(h));
    let locals_owned = collect_menu_position_locals(
        ctx,
        tc,
        win_id,
        win_width,
        win_height,
        active_pane,
        w,
        h,
        max_y,
    );
    let locals_ref: Vec<(&[u8], &[u8])> = locals_owned
        .iter()
        .map(|(k, v)| (*k, v.as_slice()))
        .collect();
    let fmt_target = FormatTarget::from_find_state(ctx.state(), ctx.target(), Some(tc));
    let xp_tmpl = menu_x_template(ctx.flag_value(b'x'));
    let yp_tmpl = menu_y_template(ctx.flag_value(b'y'));
    let px = expand_menu_coord(ctx, xp_tmpl, fmt_target, &locals_ref)?.clamp(0, max_x);
    let raw_y = expand_menu_coord(ctx, yp_tmpl, fmt_target, &locals_ref)?;
    let py = if raw_y < i64::from(h) {
        0
    } else {
        (raw_y - i64::from(h)).clamp(0, max_y)
    };
    Ok((
        u32::try_from(px).unwrap_or(0),
        u32::try_from(py).unwrap_or(0),
    ))
}

pub(super) const fn menu_x_template(flag: Option<&[u8]>) -> &[u8] {
    match flag {
        None | Some(b"C") => b"#{popup_centre_x}",
        Some(b"R") => b"#{popup_pane_right}",
        Some(b"P") => b"#{popup_pane_left}",
        Some(b"M") => b"#{popup_mouse_centre_x}",
        Some(b"L") => b"#{popup_last_x}",
        Some(b"W") => b"#{popup_window_status_line_x}",
        Some(other) => other,
    }
}

pub(super) const fn menu_y_template(flag: Option<&[u8]>) -> &[u8] {
    match flag {
        None | Some(b"C") => b"#{popup_centre_y}",
        Some(b"P") => b"#{popup_pane_bottom}",
        Some(b"M") => b"#{popup_mouse_top}",
        Some(b"L") => b"#{popup_last_y}",
        Some(b"S") => b"#{popup_status_line_y}",
        Some(b"W") => b"#{popup_window_status_line_y}",
        Some(other) => other,
    }
}

pub(super) fn expand_menu_coord(
    ctx: &CommandContext<'_>,
    template: &[u8],
    fmt_target: FormatTarget<'_>,
    locals: &[(&[u8], &[u8])],
) -> Result<i64, CommandResult> {
    let mut scratch = Vec::new();
    ctx.expand_format_into_with_locals(template, fmt_target, locals, &mut scratch)
        .map_err(expand_error_result)?;
    Ok(parse_strtol_prefix(&scratch))
}

fn collect_menu_position_locals(
    ctx: &CommandContext<'_>,
    tc: ClientId,
    win_id: WindowId,
    win_width: u32,
    win_height: u32,
    active_pane: Option<PaneId>,
    w: u32,
    h: u32,
    max_y: i64,
) -> Vec<(&'static [u8], Vec<u8>)> {
    let (ox, oy, status_lines, status_pos, vis_h) =
        menu_client_metrics(ctx, tc, win_id, win_width, win_height, active_pane);
    let mut locals_owned: Vec<(&[u8], Vec<u8>)> = Vec::with_capacity(20);
    push_menu_mouse_locals(
        ctx,
        ox,
        oy,
        vis_h,
        win_height,
        w,
        h,
        max_y,
        &mut locals_owned,
    );
    let (last_col, last_row) = ctx.stores().window_menu_last_pos(win_id);
    locals_owned.push((b"popup_last_x", last_col.to_string().into_bytes()));
    locals_owned.push((
        b"popup_last_y",
        last_row.saturating_add(h).to_string().into_bytes(),
    ));
    if status_lines > 0 {
        let status_y = if status_pos == StatusPosition::Top {
            h
        } else {
            win_height
        };
        locals_owned.push((b"popup_status_line_y", status_y.to_string().into_bytes()));
        if let Some(win_status_x) = find_window_status_range_x(ctx, tc) {
            locals_owned.push((
                b"popup_window_status_line_x",
                win_status_x.saturating_add(ox).to_string().into_bytes(),
            ));
            locals_owned.push((
                b"popup_window_status_line_y",
                status_y.to_string().into_bytes(),
            ));
        }
    }
    locals_owned.push((b"popup_width", w.to_string().into_bytes()));
    locals_owned.push((b"popup_height", h.to_string().into_bytes()));
    let centre_x = ((i64::from(win_width) - 1) / 2 - i64::from(w) / 2).max(0);
    let centre_y_raw = (i64::from(win_height) - 1) / 2 + i64::from(h) / 2;
    let centre_y = if centre_y_raw >= i64::from(win_height) {
        max_y
    } else {
        centre_y_raw
    };
    locals_owned.push((b"popup_centre_x", centre_x.to_string().into_bytes()));
    locals_owned.push((b"popup_centre_y", centre_y.to_string().into_bytes()));
    push_menu_pane_locals(ctx, win_height, w, h, max_y, &mut locals_owned);
    locals_owned
}

pub(super) fn menu_client_metrics(
    ctx: &CommandContext<'_>,
    tc: ClientId,
    win_id: WindowId,
    win_width: u32,
    win_height: u32,
    active_pane: Option<PaneId>,
) -> (u32, u32, u32, StatusPosition, u32) {
    let Some(meta) = ctx.client_meta(tc) else {
        return (0, 0, 0, StatusPosition::Bottom, win_height);
    };
    let cs = ctx.stores().client_store.get(tc);
    let session = ctx.state().client(tc).and_then(|c| c.session);
    let session_node = session.map_or(OptNode::GlobalSession, |sid| {
        OptNode::Session(OptSessionId(sid.raw()))
    });
    let status_pos =
        if read_choice_option(ctx.options(), session_node, b"status-position") == Some(0) {
            StatusPosition::Top
        } else {
            StatusPosition::Bottom
        };
    let status_lines = if cs.is_some_and(|c| {
        c.flags.contains(ClientFlags::STATUSOFF) || c.flags.contains(ClientFlags::CONTROL)
    }) {
        0
    } else {
        read_choice_option(ctx.options(), session_node, b"status")
            .unwrap_or(1)
            .min(crate::view::VIEW_STATUS_LINES_MAX)
    };
    let vis_h = meta.height.saturating_sub(status_lines);
    let (ox, oy) = crate::view::compute_client_offset(
        ctx.stores(),
        cs,
        Some(win_id),
        win_width,
        win_height,
        active_pane,
        meta.width,
        vis_h,
    );
    (ox, oy, status_lines, status_pos, vis_h)
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates tmux popup_mouse_* format locals for menu positioning"
)]
fn push_menu_mouse_locals(
    ctx: &CommandContext<'_>,
    ox: u32,
    oy: u32,
    sy: u32,
    win_sy: u32,
    w: u32,
    h: u32,
    max_y: i64,
    locals: &mut Vec<(&'static [u8], Vec<u8>)>,
) {
    let Some(m) = ctx.mouse_event() else {
        return;
    };
    let mx = i64::from(m.x) + i64::from(ox);
    let my = if m.status_row == Some(0) {
        if m.y >= m.status_lines {
            i64::from(m.y - m.status_lines) + i64::from(oy)
        } else {
            i64::from(oy)
        }
    } else if let Some(sr) = m.status_row
        && sr > 0
        && m.y >= sr
    {
        i64::from(oy) + i64::from(sy) - 1
    } else {
        i64::from(m.y) + i64::from(oy)
    };
    locals.push((b"popup_mouse_x", mx.to_string().into_bytes()));
    locals.push((b"popup_mouse_y", my.to_string().into_bytes()));
    let mcx = (mx - i64::from(w) / 2).max(0);
    let mcy_raw = my - i64::from(h) / 2;
    let mcy = if mcy_raw + i64::from(h) >= i64::from(win_sy) {
        max_y
    } else {
        mcy_raw
    };
    let mtop_raw = my + i64::from(h);
    let mtop = if mtop_raw >= i64::from(win_sy) {
        i64::from(win_sy.saturating_sub(1))
    } else {
        mtop_raw
    };
    let mbot = (my - i64::from(h)).max(0);
    locals.push((b"popup_mouse_centre_x", mcx.to_string().into_bytes()));
    locals.push((b"popup_mouse_centre_y", mcy.to_string().into_bytes()));
    locals.push((b"popup_mouse_top", mtop.to_string().into_bytes()));
    locals.push((b"popup_mouse_bottom", mbot.to_string().into_bytes()));
}

fn push_menu_pane_locals(
    ctx: &CommandContext<'_>,
    win_sy: u32,
    w: u32,
    h: u32,
    max_y: i64,
    locals: &mut Vec<(&'static [u8], Vec<u8>)>,
) {
    let Some(pane_id) = ctx.target().pane else {
        return;
    };
    let Some(detail) = ctx.state().pane_detail(pane_id) else {
        return;
    };
    let Some(win) = ctx.state().window(detail.window) else {
        return;
    };
    let rect = effective_pane_signed_rect(ctx.stores(), &win, &detail);
    let top_raw = i64::from(rect.y) + i64::from(h);
    let ptop = if top_raw >= i64::from(win_sy) {
        max_y
    } else {
        top_raw
    };
    let pbot = i64::from(rect.y) + i64::from(rect.height);
    let pleft = i64::from(rect.x);
    let pright = (i64::from(rect.x) + i64::from(rect.width) - i64::from(w)).max(0);
    locals.push((b"popup_pane_top", ptop.to_string().into_bytes()));
    locals.push((b"popup_pane_bottom", pbot.to_string().into_bytes()));
    locals.push((b"popup_pane_left", pleft.to_string().into_bytes()));
    locals.push((b"popup_pane_right", pright.to_string().into_bytes()));
}

fn find_window_status_range_x(ctx: &CommandContext<'_>, tc: ClientId) -> Option<u32> {
    find_window_status_range_xy(ctx, tc).map(|(_, start_x)| start_x)
}

pub(super) fn find_window_status_range_xy(
    ctx: &CommandContext<'_>,
    tc: ClientId,
) -> Option<(u32, u32)> {
    let link_idx = ctx.target().link?.index;
    let mut view_buf = crate::view::ClientViewBuffer::new();
    crate::view::build_client_view(ctx.stores(), tc, ctx.now_ms(), &mut view_buf).ok()?;
    for (line_idx, line) in view_buf.status_lines().iter().enumerate() {
        for range in line.ranges() {
            if range.target == multiplexer_view::RangeTarget::Window(link_idx) {
                let line_u32 = u32::try_from(line_idx).unwrap_or(0);
                return Some((line_u32, range.start));
            }
        }
    }
    None
}

fn parse_strtol_prefix(bytes: &[u8]) -> i64 {
    let mut idx = 0usize;
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    if idx >= bytes.len() {
        return 0;
    }
    let neg = if bytes[idx] == b'-' {
        idx += 1;
        true
    } else {
        if bytes[idx] == b'+' {
            idx += 1;
        }
        false
    };
    let mut acc: i64 = 0;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        let d = i64::from(bytes[idx] - b'0');
        acc = acc.saturating_mul(10).saturating_add(d);
        idx += 1;
    }
    if neg { -acc } else { acc }
}
