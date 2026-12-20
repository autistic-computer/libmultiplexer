use multiplexer_lang::{Command, CommandKind, CommandValue, parse_strtonum, print_list};
use multiplexer_modes::copy::Action as CopyAction;
use multiplexer_modes::prompt::{
    CommandPromptSequence, ConfirmPrompt, DefaultConfirm, DisplayPanes, DisplayPanesKeys,
    PromptFlags, PromptSplit, PromptType, build_prompt_steps,
};
use multiplexer_modes::tree::{
    ChooserKind, CustomizeTarget, PreviewMode, PreviewView, PromptAccept, ShortcutKeys,
    SortDirection, SortOrder, TreeConfig, TreeScope,
};
use multiplexer_options::{
    Node as OptNode, OptionValue, ScalarValue, SessionId as OptSessionId, WindowId as OptWindowId,
};
use multiplexer_state::{
    ClientId, PaneId, SessionId, WindowId,
    environment::{self, SessionKey, Visibility},
};
use multiplexer_text::key::{KeyCode, KeyParse};

use crate::{
    commands::{
        expand_error_result,
        option_commands::{FALLBACK_SHELL, checked_shell_outcome, spawn_shell_needs_check},
        pane_commands::parse_percentage,
        prefixed, window_commands,
    },
    context::{CommandContext, CommandResult},
    deadline::DeadlineTag,
    io::{
        ClientKind, CompletionOutcome, OUTPUT_REQUEST_LIMIT_MESSAGE, POPUP_TITLE_BYTES_MAX,
        PaneStartMode, PromptFreeze, RedrawScope, RequestKind, StagedRequests,
    },
    modes::{
        ActivePrompt, CommandTemplate, CopyModeState, DIFF_POPUP_MODIFY_BORDER_ZERO_SIZE,
        DIFF_POPUP_MODIFY_EXITED_BORDER_CRASH, DIFF_POPUP_NARROW_TITLE_UNDERFLOW,
        DIFF_POPUP_TITLE_BYTES_MAX, DISPLAY_PANES_DEFAULT_TEMPLATE, DisplayPanesState,
        MENU_ITEMS_MAX, MenuItemState, ModeExitAction, ModePushPlan, ModeZoom, PANE_MODES_MAX,
        PaneMode, PaneModeKind, PopupCloseAnyKey, PopupCloseOnExit, PopupHostState, PopupState,
        PromptOwner, PushOutcome, QUIRK_PANE_MODES_LIMIT, RebuildError, SwitchInitError,
        SwitchScope, TreeModeId, WINDOW_SWITCH_DEFAULT_COMMAND, WINDOW_SWITCH_DEFAULT_FORMAT,
        build_and_place_menu, compute_popup_position, dispatch_copy_action, finish_copy_action,
        finish_popped_mode, format_menu_item_display, initial_popup_key_modes,
        kill_pane_for_mode_exit, make_switch_mode_state, make_tree_mode_state,
        maybe_show_modal_scrollbar_on_copy_entry, new_copy_settings, parse_command_bytes,
        restore_mode_zoom, session_key_mode, session_word_separators, substitute_command_template,
        window_display_panes_time,
    },
    table::CommandRegistration,
    upstream::TMUX_VERSION,
    variables::FormatTarget,
    view::MenuBorderLines,
};

pub(crate) const COMMANDS: &[CommandRegistration] = &[
    CommandRegistration {
        kind: CommandKind::CommandPrompt,
        check_supported: None,
        handler: exec_command_prompt,
    },
    CommandRegistration {
        kind: CommandKind::ConfirmBefore,
        check_supported: None,
        handler: exec_confirm_before,
    },
    CommandRegistration {
        kind: CommandKind::ShowPromptHistory,
        check_supported: None,
        handler: exec_show_prompt_history,
    },
    CommandRegistration {
        kind: CommandKind::ClearPromptHistory,
        check_supported: None,
        handler: exec_clear_prompt_history,
    },
    CommandRegistration {
        kind: CommandKind::ChooseTree,
        check_supported: None,
        handler: exec_choose_tree,
    },
    CommandRegistration {
        kind: CommandKind::ChooseBuffer,
        check_supported: None,
        handler: exec_choose_buffer,
    },
    CommandRegistration {
        kind: CommandKind::ChooseClient,
        check_supported: None,
        handler: exec_choose_client,
    },
    CommandRegistration {
        kind: CommandKind::CustomizeMode,
        check_supported: None,
        handler: exec_customize_mode,
    },
    CommandRegistration {
        kind: CommandKind::CopyMode,
        check_supported: None,
        handler: exec_copy_mode,
    },
    CommandRegistration {
        kind: CommandKind::SwitchMode,
        check_supported: None,
        handler: exec_switch_mode,
    },
    CommandRegistration {
        kind: CommandKind::ClockMode,
        check_supported: None,
        handler: exec_clock_mode,
    },
    CommandRegistration {
        kind: CommandKind::DisplayPanes,
        check_supported: None,
        handler: exec_display_panes,
    },
    CommandRegistration {
        kind: CommandKind::FindWindow,
        check_supported: None,
        handler: exec_find_window,
    },
    CommandRegistration {
        kind: CommandKind::DisplayMenu,
        check_supported: None,
        handler: exec_display_menu,
    },
    CommandRegistration {
        kind: CommandKind::DisplayPopup,
        check_supported: None,
        handler: exec_display_popup,
    },
];

enum PopupLaunchCommand {
    CheckedShellDirect,
    ShellCommand(Vec<u8>),
    Direct(Vec<Vec<u8>>),
}

struct PopupOpenPlan {
    open_id: u64,
    client: ClientId,
    session: Option<SessionId>,
    directory: Option<Vec<u8>>,
    launch: PopupLaunchCommand,
    extra_env: Vec<Vec<u8>>,
}

struct PopupOpenGeom {
    tty_w: u32,
    tty_h: u32,
    px: u32,
    py: u32,
    w: u32,
    h: u32,
    directory: Option<Vec<u8>>,
    launch: PopupLaunchCommand,
    extra_env: Vec<Vec<u8>>,
}

fn exec_display_popup_close(ctx: &mut CommandContext<'_>, tc: ClientId) -> CommandResult {
    let Some(needs_close) = ctx
        .modes()
        .client_popup(tc)
        .map(PopupState::needs_host_close)
    else {
        return CommandResult::Done;
    };
    let need = if needs_close { 2 } else { 1 };
    if !ctx.has_output_room(need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if let Some(popup) = ctx.modes_mut().take_client_popup(tc) {
        if popup.needs_host_close() {
            let _ = ctx
                .emit_request(RequestKind::ClosePopup { client: tc })
                .expect("output room checked before close popup");
        }
        let _ = ctx
            .emit_request(RequestKind::RedrawClient {
                client: tc,
                scope: RedrawScope::All,
            })
            .expect("output room checked before redraw popup");
        ctx.set_closed_popup(tc, popup.exit_status());
    }
    CommandResult::Done
}

fn resolve_popup_open_geom(
    ctx: &mut CommandContext<'_>,
    tc: ClientId,
    session: Option<SessionId>,
    cur_win: WindowId,
    target_win: WindowId,
    fmt_target: FormatTarget,
) -> Result<Option<PopupOpenGeom>, CommandResult> {
    let (tty_w, tty_h) = ctx
        .client_meta(tc)
        .map_or((80, 24), |m| (m.width, m.height));
    let h = if let Some(raw_h) = ctx.flag_value(b'h') {
        match parse_percentage(raw_h, 1, i64::from(tty_h), tty_h) {
            Ok(val) => u32::try_from(val).unwrap_or(tty_h),
            Err(cause) => return Err(CommandResult::Error(prefixed(b"height ", cause))),
        }
    } else {
        tty_h / 2
    };
    let w = if let Some(raw_w) = ctx.flag_value(b'w') {
        match parse_percentage(raw_w, 1, i64::from(tty_w), tty_w) {
            Ok(val) => u32::try_from(val).unwrap_or(tty_w),
            Err(cause) => return Err(CommandResult::Error(prefixed(b"width ", cause))),
        }
    } else {
        tty_w / 2
    };
    let w = w.min(tty_w);
    let h = h.min(tty_h);
    let Some((px, py)) = compute_popup_position(ctx, tc, cur_win, target_win, tty_w, tty_h, w, h)?
    else {
        return Ok(None);
    };
    let directory = if let Some(raw_d) = ctx.flag_value(b'd').map(<[u8]>::to_vec) {
        match ctx.expand_format(&raw_d, fmt_target) {
            Ok(expanded) => Some(expanded),
            Err(err) => return Err(expand_error_result(err)),
        }
    } else {
        let cwd = window_commands::resolve_server_client_cwd_for(ctx, Some(tc), session);
        (!cwd.is_empty()).then_some(cwd)
    };
    let launch = resolve_popup_command(ctx, session);
    let extra_env = ctx.flag_values(b'e').to_vec();
    Ok(Some(PopupOpenGeom {
        tty_w,
        tty_h,
        px,
        py,
        w,
        h,
        directory,
        launch,
        extra_env,
    }))
}

fn parse_popup_border_override(
    ctx: &CommandContext<'_>,
) -> Result<Option<MenuBorderLines>, CommandResult> {
    if ctx.has_flag(b'B') {
        return Ok(Some(MenuBorderLines::None));
    }
    let Some(raw_b) = ctx.flag_value(b'b') else {
        return Ok(None);
    };
    MenuBorderLines::parse(raw_b)
        .map(Some)
        .ok_or_else(|| CommandResult::Error(prefixed(b"popup-border-lines unknown value: ", raw_b)))
}

fn parse_popup_close_rule(
    ctx: &CommandContext<'_>,
    modify: bool,
) -> Option<(PopupCloseOnExit, PopupCloseAnyKey)> {
    let e_count = ctx.flag_count(b'E');
    let has_k = ctx.has_flag(b'k');
    let has_n = ctx.has_flag(b'N');
    if modify && !has_n && e_count == 0 && !has_k {
        return None;
    }
    let close_on_exit = match e_count {
        0 => PopupCloseOnExit::Never,
        1 => PopupCloseOnExit::Always,
        _ => PopupCloseOnExit::Zero,
    };
    let close_any_key = if has_k {
        PopupCloseAnyKey::Enabled
    } else {
        PopupCloseAnyKey::Disabled
    };
    Some((close_on_exit, close_any_key))
}

fn resolve_popup_border_lines(
    ctx: &CommandContext<'_>,
    cur_win: WindowId,
    border_override: Option<MenuBorderLines>,
) -> MenuBorderLines {
    border_override.unwrap_or_else(|| {
        let win_node = OptNode::Window(OptWindowId(cur_win.raw()));
        let choice = ctx
            .options()
            .get(win_node, b"popup-border-lines")
            .and_then(|(_, entry)| match entry.value {
                OptionValue::Scalar(ScalarValue::Choice(val)) => Some(val),
                _ => None,
            })
            .unwrap_or(0);
        MenuBorderLines::from_choice(choice)
    })
}

fn popup_inner_dimensions(border_lines: MenuBorderLines, w: u32, h: u32) -> Option<(u32, u32)> {
    if border_lines == MenuBorderLines::None {
        if w >= 1 && h >= 1 { Some((w, h)) } else { None }
    } else if w >= 3 && h >= 3 {
        Some((w - 2, h - 2))
    } else {
        None
    }
}

struct PopupAppearance {
    title: Vec<u8>,
    style: Option<Vec<u8>>,
    border_style: Option<Vec<u8>>,
    border_override: Option<MenuBorderLines>,
    close_rule: Option<(PopupCloseOnExit, PopupCloseAnyKey)>,
}

fn install_popup_state(
    ctx: &mut CommandContext<'_>,
    tc: ClientId,
    border_lines: MenuBorderLines,
    geom: &PopupOpenGeom,
    appearance: PopupAppearance,
    host_state: PopupHostState,
) -> Result<u64, CommandResult> {
    let (close_on_exit, close_any_key) = appearance
        .close_rule
        .unwrap_or((PopupCloseOnExit::Never, PopupCloseAnyKey::Disabled));
    let key_modes = initial_popup_key_modes(ctx.options());
    let open_id = ctx.modes_mut().allocate_popup_open_id();
    let popup = PopupState::new(
        open_id,
        host_state,
        close_on_exit,
        close_any_key,
        appearance.title,
        appearance.style,
        appearance.border_style,
        border_lines,
        geom.px,
        geom.py,
        geom.w,
        geom.h,
        key_modes,
    );
    ctx.modes_mut().set_client_popup(tc, popup);
    if ctx
        .emit_request(RequestKind::RedrawClient {
            client: tc,
            scope: RedrawScope::All,
        })
        .is_err()
    {
        let _ = ctx.modes_mut().take_client_popup(tc);
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    ctx.set_installed_popup(tc, open_id);
    Ok(open_id)
}

fn open_popup_from_geom(
    ctx: &mut CommandContext<'_>,
    tc: ClientId,
    session: Option<SessionId>,
    cur_win: WindowId,
    geom: PopupOpenGeom,
    appearance: PopupAppearance,
) -> CommandResult {
    let border_lines = resolve_popup_border_lines(ctx, cur_win, appearance.border_override);
    if popup_inner_dimensions(border_lines, geom.w, geom.h).is_none()
        || geom.tty_w < geom.w
        || geom.tty_h < geom.h
    {
        return CommandResult::Done;
    }
    if !ctx.has_output_room(2) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if border_lines != MenuBorderLines::None && geom.w == 3 && !appearance.title.is_empty() {
        ctx.record_difference(DIFF_POPUP_NARROW_TITLE_UNDERFLOW);
    }
    let raw_shell = window_commands::raw_default_shell(ctx, session).to_vec();
    let candidate = spawn_shell_needs_check(ctx.stores().paths, &raw_shell);
    let host_state = if candidate.is_some() {
        PopupHostState::CheckingShell
    } else {
        PopupHostState::Opening
    };
    let open_id = match install_popup_state(ctx, tc, border_lines, &geom, appearance, host_state) {
        Ok(id) => id,
        Err(result) => return result,
    };
    let plan = PopupOpenPlan {
        open_id,
        client: tc,
        session,
        directory: geom.directory,
        launch: geom.launch,
        extra_env: geom.extra_env,
    };
    let Some(check_path) = candidate else {
        return open_popup_with_shell(ctx, plan, FALLBACK_SHELL.to_vec());
    };
    CommandResult::Wait {
        request: RequestKind::CheckExecutable {
            path: check_path.clone(),
        },
        on_complete: Box::new(move |ctx, outcome| {
            match checked_shell_outcome(check_path, outcome) {
                Ok(shell) => open_popup_with_shell(ctx, plan, shell),
                Err(result) => {
                    remove_installed_popup_if_same(ctx, plan.client, plan.open_id);
                    result
                }
            }
        }),
    }
}

fn remove_installed_popup_if_same(ctx: &mut CommandContext<'_>, client: ClientId, open_id: u64) {
    if ctx
        .modes()
        .client_popup(client)
        .is_some_and(|p| p.open_id == open_id)
    {
        let _ = ctx.modes_mut().take_client_popup(client);
        let (_, output, next_req) = ctx.client_parts();
        crate::clients::emit_request(
            output,
            next_req,
            RequestKind::RedrawClient {
                client,
                scope: RedrawScope::All,
            },
        );
    }
}

fn parse_popup_title(
    ctx: &mut CommandContext<'_>,
    fmt_target: FormatTarget,
) -> Result<Vec<u8>, CommandResult> {
    match expand_optional_flag(ctx, b'T', fmt_target)? {
        Some(expanded) => {
            if expanded.len() > POPUP_TITLE_BYTES_MAX {
                ctx.record_difference(DIFF_POPUP_TITLE_BYTES_MAX);
                return Err(CommandResult::Error(
                    format!("popup title too long (max {POPUP_TITLE_BYTES_MAX} bytes)")
                        .into_bytes(),
                ));
            }
            Ok(expanded)
        }
        None => Ok(Vec::new()),
    }
}

fn exec_display_popup(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(tc) = ctx.target_client() else {
        return CommandResult::Error(b"no current client".to_vec());
    };
    if ctx.has_flag(b'C') {
        return exec_display_popup_close(ctx, tc);
    }
    if ctx
        .client_meta(tc)
        .is_some_and(|meta| meta.kind == ClientKind::Control)
    {
        return CommandResult::Done;
    }
    let modify = ctx.modes().has_client_popup(tc);
    let session = ctx.target().session;
    let cur_win = session
        .and_then(|sid| {
            let sess = ctx.state().session(sid)?;
            ctx.state()
                .window_link(sid, sess.current_window_index)
                .map(|link| link.window)
        })
        .or_else(|| ctx.target().window)
        .unwrap_or(WindowId::new(0));
    let target_win = ctx.target().window.unwrap_or(cur_win);
    let fmt_target = FormatTarget::from_find_state(ctx.state(), ctx.target(), Some(tc));

    let open_geom = if modify {
        None
    } else {
        match resolve_popup_open_geom(ctx, tc, session, cur_win, target_win, fmt_target) {
            Ok(Some(geom)) => Some(geom),
            Ok(None) => return CommandResult::Done,
            Err(result) => return result,
        }
    };
    let border_override = match parse_popup_border_override(ctx) {
        Ok(val) => val,
        Err(result) => return result,
    };
    let title = match parse_popup_title(ctx, fmt_target) {
        Ok(val) => val,
        Err(result) => return result,
    };
    let appearance = PopupAppearance {
        title,
        style: ctx.flag_value(b's').map(<[u8]>::to_vec),
        border_style: ctx.flag_value(b'S').map(<[u8]>::to_vec),
        border_override,
        close_rule: parse_popup_close_rule(ctx, modify),
    };

    if modify {
        return apply_popup_modify(
            ctx,
            tc,
            appearance.title,
            appearance.style,
            appearance.border_style,
            appearance.border_override,
            appearance.close_rule,
        );
    }
    let Some(geom) = open_geom else {
        return CommandResult::Done;
    };
    open_popup_from_geom(ctx, tc, session, cur_win, geom, appearance)
}

fn resolve_popup_command(
    ctx: &CommandContext<'_>,
    session: Option<SessionId>,
) -> PopupLaunchCommand {
    let positionals = ctx.positional_texts();
    let count = positionals.len();
    if count > 1 {
        return PopupLaunchCommand::Direct(positionals);
    }
    let shellcmd = if count == 0 {
        let node = session.map_or(OptNode::GlobalSession, |sid| {
            OptNode::Session(OptSessionId(sid.raw()))
        });
        ctx.options()
            .get(node, b"default-command")
            .and_then(|(_, entry)| match &entry.value {
                OptionValue::Scalar(ScalarValue::String(text)) => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default()
    } else {
        positionals[0].clone()
    };
    if shellcmd.is_empty() {
        PopupLaunchCommand::CheckedShellDirect
    } else {
        PopupLaunchCommand::ShellCommand(shellcmd)
    }
}

fn popup_modify_room_needed(
    ctx: &CommandContext<'_>,
    tc: ClientId,
    border_override: Option<MenuBorderLines>,
) -> Option<u32> {
    ctx.modes().client_popup(tc).map(|popup| {
        let resizes = border_override.is_some_and(|lines| {
            let was_none = popup.border_lines == MenuBorderLines::None;
            let now_none = lines == MenuBorderLines::None;
            was_none != now_none
                && popup.is_running()
                && !(was_none && !now_none && (popup.width <= 2 || popup.height <= 2))
                && popup.needs_host_close()
                && popup_inner_dimensions(lines, popup.width, popup.height).is_some()
        });
        if resizes { 2 } else { 1 }
    })
}

fn apply_popup_modify(
    ctx: &mut CommandContext<'_>,
    tc: ClientId,
    title: Vec<u8>,
    style: Option<Vec<u8>>,
    border_style: Option<Vec<u8>>,
    border_override: Option<MenuBorderLines>,
    close_rule: Option<(PopupCloseOnExit, PopupCloseAnyKey)>,
) -> CommandResult {
    let Some(need) = popup_modify_room_needed(ctx, tc, border_override) else {
        return CommandResult::Done;
    };
    if !ctx.has_output_room(need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let mut diffs: Vec<&'static str> = Vec::new();
    let resize_req = {
        let Some(popup) = ctx.modes_mut().client_popup_mut(tc) else {
            return CommandResult::Done;
        };
        popup.title = title;
        if let Some(s) = style {
            popup.style_override = Some(s);
        }
        if let Some(bs) = border_style {
            popup.border_style_override = Some(bs);
        }
        let mut resize = None;
        if let Some(lines) = border_override {
            let was_none = popup.border_lines == MenuBorderLines::None;
            let now_none = lines == MenuBorderLines::None;
            popup.border_lines = lines;
            if was_none != now_none {
                if !popup.is_running() {
                    diffs.push(DIFF_POPUP_MODIFY_EXITED_BORDER_CRASH);
                } else if was_none && !now_none && (popup.width <= 2 || popup.height <= 2) {
                    diffs.push(DIFF_POPUP_MODIFY_BORDER_ZERO_SIZE);
                } else if popup.needs_host_close() {
                    let (iw, ih) = popup.inner_size();
                    if iw > 0 && ih > 0 {
                        resize = Some((iw, ih));
                    }
                }
            }
        }
        if popup.border_lines != MenuBorderLines::None
            && popup.width == 3
            && !popup.title.is_empty()
        {
            diffs.push(DIFF_POPUP_NARROW_TITLE_UNDERFLOW);
        }
        if let Some((close_on_exit, close_any_key)) = close_rule {
            popup.close_on_exit = close_on_exit;
            popup.close_any_key = close_any_key;
        }
        resize
    };
    for diff in diffs {
        ctx.record_difference(diff);
    }
    if let Some((width, height)) = resize_req {
        let _ = ctx
            .emit_request(RequestKind::ResizePopup {
                client: tc,
                width,
                height,
            })
            .expect("output room checked before popup modify");
    }
    let _ = ctx
        .emit_request(RequestKind::RedrawClient {
            client: tc,
            scope: RedrawScope::All,
        })
        .expect("output room checked before popup modify");
    CommandResult::Done
}

fn build_popup_environment(
    ctx: &CommandContext<'_>,
    session: Option<SessionId>,
    extra_assignments: &[Vec<u8>],
    shell: &[u8],
    mode: PaneStartMode,
) -> Result<Vec<(Vec<u8>, Vec<u8>)>, CommandResult> {
    let limits = ctx.environment().limits();
    let mut child = environment::Environment::try_new(limits)
        .expect("environment store limits already validated");
    let map_err = |err: environment::LimitError| CommandResult::Error(err.to_string().into_bytes());
    child
        .copy_from(ctx.environment().global())
        .map_err(map_err)?;
    if let Some(sid) = session
        && let Some(senv) = ctx.environment().session(SessionKey::new(sid.raw()))
    {
        child.copy_from(senv).map_err(map_err)?;
    }
    if ctx.cfg_finished() {
        let default_term = ctx
            .options()
            .get(OptNode::Server, b"default-terminal")
            .and_then(|(_, entry)| match &entry.value {
                OptionValue::Scalar(ScalarValue::String(text)) => Some(text.as_slice()),
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .unwrap_or(b"tmux-256color");
        child
            .set(b"TERM", default_term, Visibility::Visible)
            .map_err(map_err)?;
        child
            .set(b"TERM_PROGRAM", b"tmux", Visibility::Visible)
            .map_err(map_err)?;
        child
            .set(
                b"TERM_PROGRAM_VERSION",
                TMUX_VERSION.as_bytes(),
                Visibility::Visible,
            )
            .map_err(map_err)?;
        child
            .set(b"COLORTERM", b"truecolor", Visibility::Visible)
            .map_err(map_err)?;
        let host = ctx.host_info();
        if !host.socket_path.is_empty()
            && let Some(pid) = host.pid
        {
            let idx = session.map_or(-1_i64, |id| i64::from(id.raw()));
            let mut tmux_val = Vec::with_capacity(host.socket_path.len() + 24);
            tmux_val.extend_from_slice(&host.socket_path);
            tmux_val.extend_from_slice(format!(",{pid},{idx}").as_bytes());
            child
                .set(b"TMUX", &tmux_val, Visibility::Visible)
                .map_err(map_err)?;
        }
    }
    for assignment in extra_assignments {
        child
            .put(assignment, Visibility::Visible)
            .map_err(map_err)?;
    }
    if mode == PaneStartMode::ShellCommand {
        child
            .set(b"SHELL", shell, Visibility::Visible)
            .map_err(map_err)?;
    }
    Ok(child
        .process_entries()
        .map(|(k, v)| (k.to_vec(), v.to_vec()))
        .collect())
}

fn close_opened_popup_if_same(ctx: &mut CommandContext<'_>, client: ClientId, open_id: u64) {
    if ctx
        .modes()
        .client_popup(client)
        .is_some_and(|p| p.open_id == open_id)
    {
        let _ = ctx.modes_mut().take_client_popup(client);
        let (_, output, next_req) = ctx.client_parts();
        crate::clients::emit_request(output, next_req, RequestKind::ClosePopup { client });
        crate::clients::emit_request(
            output,
            next_req,
            RequestKind::RedrawClient {
                client,
                scope: RedrawScope::All,
            },
        );
    }
}

fn finish_popup_open(
    ctx: &mut CommandContext<'_>,
    plan: &PopupOpenPlan,
    outcome: &CompletionOutcome<'_>,
) -> CommandResult {
    match outcome {
        CompletionOutcome::PopupOpened => {
            if ctx.state().client(plan.client).is_none()
                || ctx
                    .modes()
                    .client_popup(plan.client)
                    .is_none_or(|popup| popup.open_id != plan.open_id)
            {
                return CommandResult::Done;
            }
            if !ctx.has_output_room(0) {
                close_opened_popup_if_same(ctx, plan.client, plan.open_id);
                return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            }
            if let Some(popup) = ctx.modes_mut().client_popup_mut(plan.client)
                && popup.open_id == plan.open_id
            {
                popup.host_state = PopupHostState::Open;
                ctx.set_wait_popup(plan.client);
            }
            CommandResult::Done
        }
        CompletionOutcome::Failed { .. } => {
            remove_installed_popup_if_same(ctx, plan.client, plan.open_id);
            CommandResult::Done
        }
        CompletionOutcome::Started { .. }
        | CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            remove_installed_popup_if_same(ctx, plan.client, plan.open_id);
            CommandResult::Error(b"unexpected completion for popup open".to_vec())
        }
    }
}

fn open_popup_with_shell(
    ctx: &mut CommandContext<'_>,
    plan: PopupOpenPlan,
    shell: Vec<u8>,
) -> CommandResult {
    let Some((inner_width, inner_height)) = ctx
        .state()
        .client(plan.client)
        .and_then(|_| ctx.modes().client_popup(plan.client))
        .filter(|popup| popup.open_id == plan.open_id)
        .map(PopupState::inner_size)
    else {
        return CommandResult::Done;
    };
    if inner_width == 0 || inner_height == 0 {
        let has_room = ctx.has_output_room(1);
        remove_installed_popup_if_same(ctx, plan.client, plan.open_id);
        return if has_room {
            CommandResult::Done
        } else {
            CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec())
        };
    }
    let (mode, arguments) = match &plan.launch {
        PopupLaunchCommand::CheckedShellDirect => (PaneStartMode::Direct, vec![shell.clone()]),
        PopupLaunchCommand::ShellCommand(cmd) => (PaneStartMode::ShellCommand, vec![cmd.clone()]),
        PopupLaunchCommand::Direct(args) => (PaneStartMode::Direct, args.clone()),
    };
    let environment =
        match build_popup_environment(ctx, plan.session, &plan.extra_env, &shell, mode) {
            Ok(env) => env,
            Err(result) => {
                remove_installed_popup_if_same(ctx, plan.client, plan.open_id);
                return result;
            }
        };
    if !ctx.has_output_room(1) {
        remove_installed_popup_if_same(ctx, plan.client, plan.open_id);
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if let Some(popup) = ctx.modes_mut().client_popup_mut(plan.client)
        && popup.open_id == plan.open_id
    {
        popup.host_state = PopupHostState::Opening;
    }
    let request = RequestKind::OpenPopup {
        client: plan.client,
        arguments,
        shell,
        mode,
        directory: plan.directory.clone(),
        environment,
        width: inner_width,
        height: inner_height,
    };
    CommandResult::Wait {
        request,
        on_complete: Box::new(move |ctx, outcome| finish_popup_open(ctx, &plan, outcome)),
    }
}

fn exec_display_menu(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(tc) = ctx.target_client() else {
        return CommandResult::Error(b"no current client".to_vec());
    };
    let starting_choice = match parse_menu_starting_choice(ctx) {
        Ok(choice) => choice,
        Err(result) => return result,
    };
    let border_override = if let Some(border) = ctx.flag_value(b'b') {
        match MenuBorderLines::parse(border) {
            Some(lines) => Some(lines),
            None => return CommandResult::Error(b"menu-border-lines invalid".to_vec()),
        }
    } else {
        None
    };
    let fmt_target = FormatTarget::from_find_state(ctx.state(), ctx.target(), Some(tc));
    let title = match expand_optional_flag(ctx, b'T', fmt_target) {
        Ok(Some(expanded)) => expanded,
        Ok(None) => Vec::new(),
        Err(result) => return result,
    };
    let client_w = ctx.client_meta(tc).map_or(80, |m| m.width);
    let items = match parse_menu_items(ctx, fmt_target, client_w) {
        Ok(items) => items,
        Err(result) => return result,
    };
    if items.is_empty() {
        return CommandResult::Done;
    }
    let (win_id, menu) =
        match build_and_place_menu(ctx, tc, title, items, starting_choice, border_override) {
            Ok(placed) => placed,
            Err(result) => return result,
        };
    let redraw_clients = ctx.stores().window_redraw_clients(win_id);
    if !ctx.has_output_room(u32::try_from(redraw_clients.len()).unwrap_or(u32::MAX)) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    ctx.modes_mut().open_window_menu(win_id, menu);
    for client in redraw_clients {
        if ctx
            .emit_request(RequestKind::RedrawClient {
                client,
                scope: RedrawScope::All,
            })
            .is_err()
        {
            return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
        }
    }
    CommandResult::Done
}

fn parse_menu_starting_choice(ctx: &CommandContext<'_>) -> Result<Option<u32>, CommandResult> {
    let Some(raw) = ctx.flag_value(b'C') else {
        return Ok(Some(0));
    };
    if raw == b"-" {
        return Ok(None);
    }
    let parsed = parse_strtonum(raw, 0, i64::from(u32::MAX))
        .map_err(|err| CommandResult::Error(prefixed(b"starting choice ", err.as_bytes())))?;
    Ok(Some(
        u32::try_from(parsed).expect("starting choice bounded to u32"),
    ))
}

fn push_menu_item(
    items: &mut Vec<MenuItemState>,
    item: MenuItemState,
) -> Result<(), CommandResult> {
    if items.len() >= MENU_ITEMS_MAX {
        return Err(CommandResult::Error(
            format!("too many menu items (max {MENU_ITEMS_MAX})").into_bytes(),
        ));
    }
    items.push(item);
    Ok(())
}

fn parse_menu_entry(
    ctx: &mut CommandContext<'_>,
    fmt_target: FormatTarget<'_>,
    client_width: u32,
    name_raw: &[u8],
    key_raw: &[u8],
    cmd_val: &CommandValue,
) -> Result<Option<MenuItemState>, CommandResult> {
    let expanded_name = ctx
        .expand_format(name_raw, fmt_target)
        .map_err(expand_error_result)?;
    if expanded_name.is_empty() {
        return Ok(None);
    }
    let key = match KeyCode::parse(key_raw) {
        KeyParse::Key(code) => code,
        KeyParse::Unknown => KeyCode::UNKNOWN,
    };
    let display_name = format_menu_item_display(&expanded_name, key, client_width);
    let command = match cmd_val {
        CommandValue::Text(raw) => {
            let expanded = ctx
                .expand_format(raw, fmt_target)
                .map_err(expand_error_result)?;
            (!expanded.is_empty()).then_some(expanded)
        }
        CommandValue::Block(cmds) => Some(print_list(cmds)),
    };
    Ok(Some(MenuItemState {
        name: Some(expanded_name),
        display_name: Some(display_name),
        key,
        command,
    }))
}

fn parse_menu_items(
    ctx: &mut CommandContext<'_>,
    fmt_target: FormatTarget<'_>,
    client_width: u32,
) -> Result<Vec<MenuItemState>, CommandResult> {
    let positionals = ctx.positionals().to_vec();
    let count = positionals.len();
    let mut idx = 0usize;
    let mut items: Vec<MenuItemState> = Vec::new();
    while idx < count {
        let name_raw = match &positionals[idx] {
            CommandValue::Text(bytes) => std::borrow::Cow::Borrowed(bytes.as_slice()),
            CommandValue::Block(cmds) => std::borrow::Cow::Owned(print_list(cmds)),
        };
        idx += 1;
        if name_raw.is_empty() {
            if !items.is_empty() && items.last().is_some_and(|prev| prev.name.is_some()) {
                push_menu_item(
                    &mut items,
                    MenuItemState {
                        name: None,
                        display_name: None,
                        key: KeyCode::NONE,
                        command: None,
                    },
                )?;
            }
            continue;
        }
        if count - idx < 2 {
            return Err(CommandResult::Error(b"not enough arguments".to_vec()));
        }
        let key_raw = match &positionals[idx] {
            CommandValue::Text(bytes) => std::borrow::Cow::Borrowed(bytes.as_slice()),
            CommandValue::Block(cmds) => std::borrow::Cow::Owned(print_list(cmds)),
        };
        let cmd_val = &positionals[idx + 1];
        idx += 2;
        if let Some(item) =
            parse_menu_entry(ctx, fmt_target, client_width, &name_raw, &key_raw, cmd_val)?
        {
            push_menu_item(&mut items, item)?;
        }
    }
    Ok(items)
}

fn exec_command_prompt(ctx: &mut CommandContext<'_>) -> CommandResult {
    let pane_mode = ctx.has_flag(b'P');
    let owner = match resolve_prompt_owner(ctx, pane_mode) {
        Ok(Some(owner)) => owner,
        Ok(None) => return CommandResult::Done,
        Err(result) => return result,
    };
    let prompt_type = match parse_command_prompt_type(ctx) {
        Ok(pt) => pt,
        Err(result) => return result,
    };
    if let Err((quirk, msg)) = ctx.stores_mut().sync_prompt_history_limit() {
        ctx.record_difference(quirk);
        return CommandResult::Error(msg);
    }
    let (sequence, template) = match build_command_prompt_sequence(ctx, pane_mode, prompt_type) {
        Ok(built) => built,
        Err(result) => return result,
    };
    let incremental = ctx.has_flag(b'i');
    let wait_queue = !ctx.has_flag(b'b') && !incremental;
    let freeze = if ctx.has_flag(b'C') || incremental {
        PromptFreeze::NoFreeze
    } else {
        PromptFreeze::Freeze
    };
    let inc_start = if incremental {
        sequence.incremental_start().ok().flatten()
    } else {
        None
    };
    let tpl_for_inc = incremental.then(|| template.clone());
    let active = ActivePrompt::CommandPrompt {
        sequence,
        template,
        owner,
        target_fs: *ctx.target(),
        wait_queue,
    };
    if !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let prompt_req = match owner {
        PromptOwner::Client(client) => {
            ctx.modes_mut().set_client_prompt(client, active);
            RequestKind::PromptOpened {
                client: Some(client),
                pane: None,
                freeze,
            }
        }
        PromptOwner::Pane(pane) => {
            ctx.modes_mut().set_pane_prompt(pane, active);
            RequestKind::PromptOpened {
                client: ctx.target_client(),
                pane: Some(pane),
                freeze,
            }
        }
    };
    let _ = ctx
        .emit_request(prompt_req)
        .expect("output room checked before prompt open");
    if let (Some((event, _)), Some(tpl)) = (inc_start, tpl_for_inc) {
        run_incremental_prompt_start(ctx, event.prefix, &event.text, &tpl);
    }
    if wait_queue {
        ctx.set_wait_prompt(owner);
    }
    CommandResult::Done
}

fn resolve_prompt_owner(
    ctx: &CommandContext<'_>,
    pane_mode: bool,
) -> Result<Option<PromptOwner>, CommandResult> {
    if pane_mode {
        let Some(pane) = ctx.target().pane else {
            return Ok(None);
        };
        if ctx.modes().has_pane_prompt(pane) {
            return Ok(None);
        }
        return Ok(Some(PromptOwner::Pane(pane)));
    }
    let Some(tc) = ctx.target_client() else {
        return Err(CommandResult::Error(b"no current client".to_vec()));
    };
    if ctx.modes().has_client_prompt(tc) {
        return Ok(None);
    }
    Ok(Some(PromptOwner::Client(tc)))
}

fn build_command_prompt_sequence(
    ctx: &mut CommandContext<'_>,
    pane_mode: bool,
    prompt_type: PromptType,
) -> Result<(CommandPromptSequence, CommandTemplate), CommandResult> {
    let fmt_target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let template = resolve_prompt_template(ctx, fmt_target)?;
    let raw_prompts = ctx.flag_value(b'p').map(<[u8]>::to_vec);
    let raw_inputs = ctx.flag_value(b'I').map(<[u8]>::to_vec);
    let split = if ctx.has_flag(b'l') {
        PromptSplit::Literal
    } else {
        PromptSplit::Comma
    };
    let template_hint = (!ctx.positionals().is_empty()).then(|| template.first_command_word());
    let mut steps = build_prompt_steps(
        raw_prompts.as_deref(),
        raw_inputs.as_deref(),
        template_hint.as_deref(),
        split,
    )
    .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
    for step in &mut steps {
        step.label = ctx
            .expand_format(&step.label, fmt_target)
            .map_err(expand_error_result)?;
        step.initial = ctx
            .expand_format(&step.initial, fmt_target)
            .map_err(expand_error_result)?;
    }
    let flags = build_command_prompt_flags(ctx, pane_mode);
    let session = ctx.target().session;
    let key_mode = session_key_mode(ctx.options(), session);
    let word_separators = session_word_separators(ctx.options(), session);
    let seq_tpl = match &template {
        CommandTemplate::Text(bytes) => Some(bytes.as_slice()),
        CommandTemplate::Block(_) => None,
    };
    let sequence = CommandPromptSequence::try_new(
        steps,
        seq_tpl,
        key_mode,
        prompt_type,
        flags,
        &word_separators,
    )
    .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
    Ok((sequence, template))
}

fn run_incremental_prompt_start(
    ctx: &mut CommandContext<'_>,
    prefix: u8,
    text: &[u8],
    template: &CommandTemplate,
) {
    let mut combined = Vec::with_capacity(text.len() + 1);
    combined.push(prefix);
    combined.extend_from_slice(text);
    match substitute_command_template(template, &[combined.as_slice()], ctx.stores_mut()) {
        Ok((commands, fixes)) => {
            for quirk in fixes {
                ctx.record_difference(quirk);
            }
            ctx.insert_after_ungrouped(commands);
        }
        Err(message) => ctx.insert_parse_error_after(message),
    }
}

fn parse_command_prompt_type(ctx: &CommandContext<'_>) -> Result<PromptType, CommandResult> {
    let Some(raw) = ctx.flag_value(b'T') else {
        return Ok(PromptType::Command);
    };
    PromptType::parse(raw).ok_or_else(|| CommandResult::Error(prefixed(b"unknown type: ", raw)))
}

fn resolve_prompt_template(
    ctx: &mut CommandContext<'_>,
    fmt_target: FormatTarget<'_>,
) -> Result<CommandTemplate, CommandResult> {
    let Some(pos) = ctx.positionals().first().cloned() else {
        return Ok(CommandTemplate::Text(b"%1".to_vec()));
    };
    match pos {
        CommandValue::Block(commands) => Ok(CommandTemplate::Block(commands)),
        CommandValue::Text(raw) => {
            if ctx.has_flag(b'F') {
                let expanded = ctx
                    .expand_format(&raw, fmt_target)
                    .map_err(expand_error_result)?;
                Ok(CommandTemplate::Text(expanded))
            } else {
                Ok(CommandTemplate::Text(raw))
            }
        }
    }
}

fn expand_optional_flag(
    ctx: &mut CommandContext<'_>,
    flag: u8,
    target: FormatTarget<'_>,
) -> Result<Option<Vec<u8>>, CommandResult> {
    let Some(raw) = ctx.flag_value(flag).map(<[u8]>::to_vec) else {
        return Ok(None);
    };
    let expanded = ctx
        .expand_format(&raw, target)
        .map_err(expand_error_result)?;
    Ok(Some(expanded))
}

fn build_command_prompt_flags(ctx: &CommandContext<'_>, pane_mode: bool) -> PromptFlags {
    let mut flags = PromptFlags::NOFORMAT;
    if ctx.has_flag(b'1') {
        flags.insert(PromptFlags::SINGLE);
    } else if ctx.has_flag(b'N') {
        flags.insert(PromptFlags::NUMERIC);
    } else if ctx.has_flag(b'i') {
        flags.insert(PromptFlags::INCREMENTAL);
    } else if ctx.has_flag(b'k') {
        flags.insert(PromptFlags::KEY);
    } else if ctx.has_flag(b'e') {
        flags.insert(PromptFlags::BSPACE_EXIT);
    }
    if ctx.has_flag(b'C') {
        flags.insert(PromptFlags::NOFREEZE);
    }
    if pane_mode {
        flags.insert(PromptFlags::IS_PANE);
    }
    flags
}

fn exec_confirm_before(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(tc) = ctx.target_client() else {
        return CommandResult::Error(b"no current client".to_vec());
    };
    let fmt_target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let commands = match parse_confirm_commands(ctx, fmt_target) {
        Ok(cmds) => cmds,
        Err(result) => return result,
    };
    let first_name: &[u8] = commands.first().map_or(&[][..], Command::name);
    let custom_prompt = match expand_optional_flag(ctx, b'p', fmt_target) {
        Ok(val) => val,
        Err(result) => return result,
    };
    let confirm_key = ctx.flag_value(b'c').map(<[u8]>::to_vec);
    let default_confirm = if ctx.has_flag(b'y') {
        DefaultConfirm::Yes
    } else {
        DefaultConfirm::No
    };
    let prompt = match ConfirmPrompt::try_new(
        confirm_key.as_deref(),
        default_confirm,
        custom_prompt.as_deref(),
        first_name,
    ) {
        Ok(prompt) => prompt,
        Err(err) => return CommandResult::Error(err.to_string().into_bytes()),
    };
    let wait_queue = !ctx.has_flag(b'b');
    let owner = PromptOwner::Client(tc);
    let target_fs = *ctx.target();
    if !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    ctx.modes_mut().set_client_prompt(
        tc,
        ActivePrompt::Confirm {
            prompt,
            commands,
            owner,
            target_fs,
            wait_queue,
        },
    );
    let _ = ctx
        .emit_request(RequestKind::PromptOpened {
            client: Some(tc),
            pane: None,
            freeze: PromptFreeze::Freeze,
        })
        .expect("output room checked before confirm prompt open");
    if wait_queue {
        ctx.set_wait_prompt(owner);
    }
    CommandResult::Done
}

fn parse_confirm_commands(
    ctx: &mut CommandContext<'_>,
    fmt_target: FormatTarget<'_>,
) -> Result<Vec<Command>, CommandResult> {
    let Some(pos) = ctx.positionals().first().cloned() else {
        return Err(CommandResult::Error(b"missing command".to_vec()));
    };
    match pos {
        CommandValue::Block(cmds) => Ok(cmds),
        CommandValue::Text(raw) => {
            let expanded = ctx
                .expand_format(&raw, fmt_target)
                .map_err(expand_error_result)?;
            match parse_command_bytes(ctx.stores_mut(), &expanded) {
                Ok((cmds, fixes)) => {
                    for quirk in fixes {
                        ctx.record_difference(quirk);
                    }
                    Ok(cmds)
                }
                Err(message) => Err(CommandResult::Error(message)),
            }
        }
    }
}

fn parse_history_type(ctx: &CommandContext<'_>) -> Result<Option<PromptType>, CommandResult> {
    let Some(raw) = ctx.flag_value(b'T') else {
        return Ok(None);
    };
    match PromptType::parse(raw) {
        Some(pt) => Ok(Some(pt)),
        None => Err(CommandResult::Error(prefixed(b"invalid type: ", raw))),
    }
}

fn exec_show_prompt_history(ctx: &mut CommandContext<'_>) -> CommandResult {
    let prompt_type = match parse_history_type(ctx) {
        Ok(pt) => pt,
        Err(result) => return result,
    };
    let lines = crate::modes::format_history_lines(ctx.modes().prompt_history(), prompt_type);
    for line in lines {
        ctx.print_line(line);
    }
    CommandResult::Done
}

fn exec_clear_prompt_history(ctx: &mut CommandContext<'_>) -> CommandResult {
    let prompt_type = match parse_history_type(ctx) {
        Ok(pt) => pt,
        Err(result) => return result,
    };
    ctx.modes_mut().prompt_history_mut().clear(prompt_type);
    CommandResult::Done
}

fn exec_choose_tree(ctx: &mut CommandContext<'_>) -> CommandResult {
    let scope = if ctx.has_flag(b's') {
        TreeScope::Sessions
    } else if ctx.has_flag(b'w') {
        TreeScope::Windows
    } else {
        TreeScope::Panes
    };
    open_chooser(
        ctx,
        ChooserKind::Tree(scope),
        !ctx.has_flag(b'G'),
        ctx.has_flag(b'h'),
        PreviewView::Preview,
        None,
    )
}

fn exec_choose_buffer(ctx: &mut CommandContext<'_>) -> CommandResult {
    if let Err(result) = parse_sort_order_flag(ctx) {
        return result;
    }
    if ctx.buffers().is_empty() {
        return CommandResult::Done;
    }
    open_chooser(
        ctx,
        ChooserKind::Buffer,
        false,
        false,
        PreviewView::Preview,
        None,
    )
}

fn exec_choose_client(ctx: &mut CommandContext<'_>) -> CommandResult {
    if let Err(result) = parse_sort_order_flag(ctx) {
        return result;
    }
    if ctx.state().client_count() == 0 {
        return CommandResult::Done;
    }
    let view = if ctx.has_flag(b'i') {
        PreviewView::Info
    } else {
        PreviewView::Preview
    };
    open_chooser(
        ctx,
        ChooserKind::Client,
        false,
        ctx.has_flag(b'h'),
        view,
        None,
    )
}

fn exec_customize_mode(ctx: &mut CommandContext<'_>) -> CommandResult {
    open_chooser(
        ctx,
        ChooserKind::Customize,
        false,
        false,
        PreviewView::Preview,
        None,
    )
}

fn parse_sort_order_flag(ctx: &CommandContext<'_>) -> Result<Option<SortOrder>, CommandResult> {
    let Some(raw) = ctx.flag_value(b'O') else {
        return Ok(None);
    };
    SortOrder::parse(raw)
        .map(Some)
        .ok_or_else(|| CommandResult::Error(b"invalid sort order".to_vec()))
}

fn open_chooser(
    ctx: &mut CommandContext<'_>,
    kind: ChooserKind,
    squash_groups: bool,
    hide_preview_this_pane: bool,
    preview_view: PreviewView,
    override_filter: Option<Vec<u8>>,
) -> CommandResult {
    let pane = ctx.target().pane.expect("resolved chooser target has pane");
    let window = ctx
        .target()
        .window
        .expect("resolved chooser target has window");
    if ctx.state().pane(pane).is_none() {
        return CommandResult::Done;
    }
    let mode_kind = PaneModeKind::from_chooser(kind);
    if ctx.modes().pane_top_mode(pane) == Some(mode_kind) {
        return CommandResult::Done;
    }
    let exit_action = mode_exit_action(ctx);
    let source_fs = *ctx.target();
    let (config, format, key_format) =
        match build_chooser_config(ctx, kind, pane, preview_view, override_filter) {
            Ok(built) => built,
            Err(result) => return result,
        };
    let enter_need = mode_enter_ordinary_room(ctx, window);
    let zoom_need = mode_entry_zoom_room(ctx, window);
    let pre_need = zoom_need.saturating_add(enter_need.max(1));
    if !ctx.has_output_room(pre_need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let zoomed_for_mode = if ctx.has_flag(b'Z') {
        match zoom_window_for_mode_entry(ctx, window, pane) {
            Ok(zoomed) => zoomed,
            Err(result) => return result,
        }
    } else {
        false
    };
    let mut config = config;
    if zoomed_for_mode && let Some(p) = ctx.state().pane(pane) {
        config.width = p.rect.width;
        config.height = p.rect.height;
    }
    finish_chooser_open(
        ctx,
        ChooserOpenSpec {
            window,
            pane,
            mode_kind,
            config,
            format,
            key_format,
            squash_groups,
            hide_preview_this_pane,
            source_fs,
            exit_action,
            zoomed_for_mode,
        },
    )
}

struct ChooserOpenSpec {
    window: WindowId,
    pane: PaneId,
    mode_kind: PaneModeKind,
    config: TreeConfig,
    format: Vec<u8>,
    key_format: Option<Vec<u8>>,
    squash_groups: bool,
    hide_preview_this_pane: bool,
    source_fs: multiplexer_state::find::FindState,
    exit_action: ModeExitAction,
    zoomed_for_mode: bool,
}

fn prepare_provisional_mode_depth(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    mode_kind: PaneModeKind,
    exit_action: ModeExitAction,
) -> Result<u32, CommandResult> {
    match ctx.modes().pane_mode_push_plan(pane, mode_kind) {
        ModePushPlan::AlreadyTop => Err(CommandResult::Done),
        ModePushPlan::StackFull => {
            ctx.record_difference(QUIRK_PANE_MODES_LIMIT);
            Err(CommandResult::Error(
                format!("pane mode stack full (max {PANE_MODES_MAX})").into_bytes(),
            ))
        }
        ModePushPlan::KillNoStackTop | ModePushPlan::MoveExistingToTop => {
            match push_pane_mode_result(ctx, pane, mode_kind, PaneMode::Clock, exit_action) {
                Ok(_) => Err(CommandResult::Done),
                Err(result) => Err(result),
            }
        }
        ModePushPlan::PushNew { depth } => Ok(depth),
    }
}

fn finish_chooser_open(ctx: &mut CommandContext<'_>, spec: ChooserOpenSpec) -> CommandResult {
    if ctx.state().pane(spec.pane).is_none() {
        return CommandResult::Done;
    }
    if !ctx.has_output_room(mode_enter_ordinary_room(ctx, spec.window)) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let provisional_depth =
        match prepare_provisional_mode_depth(ctx, spec.pane, spec.mode_kind, spec.exit_action) {
            Ok(depth) => depth,
            Err(result) => return result,
        };
    ctx.modes_mut()
        .begin_provisional_mode(spec.pane, spec.mode_kind, provisional_depth);
    let built = make_tree_mode_state(
        ctx.stores(),
        TreeModeId::UNASSIGNED,
        spec.config.clone(),
        spec.format.clone(),
        spec.key_format.clone(),
        spec.squash_groups,
        spec.hide_preview_this_pane,
        spec.source_fs,
        ctx.resolved_facts(),
    );
    ctx.modes_mut().clear_provisional_mode();
    let mut tree_state = match built {
        Ok(state) => state,
        Err(RebuildError::Expand(err)) => {
            if spec.zoomed_for_mode {
                return super::expand_error_result_with_resume(
                    err,
                    Box::new(move |ctx| finish_chooser_open(ctx, spec)),
                );
            }
            return expand_error_result(err);
        }
        Err(RebuildError::Tree(err)) => return CommandResult::Error(err.to_string().into_bytes()),
    };
    for &fix in &tree_state.customize_fixes {
        ctx.record_difference(fix);
    }
    tree_state.id = ctx.modes_mut().allocate_tree_mode_id();
    let restore = spec.zoomed_for_mode.then_some(spec.window);
    if let Err(result) = install_opened_mode(
        ctx,
        spec.window,
        spec.pane,
        spec.mode_kind,
        PaneMode::Tree(Box::new(tree_state)),
        spec.exit_action,
        restore,
    ) {
        return result;
    }
    ctx.stores_mut().note_tree_just_built(spec.pane);
    CommandResult::Done
}

fn install_opened_mode(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    mode_kind: PaneModeKind,
    mode: PaneMode,
    exit_action: ModeExitAction,
    restore_zoom: Option<WindowId>,
) -> Result<(), CommandResult> {
    if !ctx.has_output_room(mode_enter_ordinary_room(ctx, window)) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    let result = push_pane_mode_result(ctx, pane, mode_kind, mode, exit_action)?;
    if result.outcome == PushOutcome::Entered
        && let Some(zoom_window) = restore_zoom
    {
        ctx.modes_mut().set_top_mode_zoom(
            pane,
            ModeZoom::RestoreUnzoom {
                window: zoom_window,
            },
        );
    }
    Ok(())
}

fn build_chooser_config(
    ctx: &CommandContext<'_>,
    kind: ChooserKind,
    pane: PaneId,
    preview_view: PreviewView,
    override_filter: Option<Vec<u8>>,
) -> Result<(TreeConfig, Vec<u8>, Option<Vec<u8>>), CommandResult> {
    let sort_order = parse_sort_order_flag(ctx)?;
    let key_format = ctx.flag_value(b'K').map(<[u8]>::to_vec);
    let shortcut_keys = if let Some(kf) = &key_format {
        if kf.is_empty() {
            ShortcutKeys::None
        } else {
            ctx.validate_format(kf).map_err(expand_error_result)?;
            ShortcutKeys::Default
        }
    } else {
        ShortcutKeys::Default
    };
    let (width, height) = ctx
        .state()
        .pane(pane)
        .map_or((80, 24), |p| (p.rect.width, p.rect.height));
    let command = ctx.positionals().first().map(|pos| match pos {
        CommandValue::Text(bytes) => bytes.clone(),
        CommandValue::Block(cmds) => print_list(cmds),
    });
    let filter = override_filter.or_else(|| ctx.flag_value(b'f').map(<[u8]>::to_vec));
    let format = ctx
        .flag_value(b'F')
        .unwrap_or_else(|| kind.default_format())
        .to_vec();
    let config = TreeConfig {
        kind,
        command,
        sort_order,
        sort_direction: if ctx.has_flag(b'r') {
            SortDirection::Reversed
        } else {
            SortDirection::Normal
        },
        filter,
        preview: PreviewMode::from_n_flag_count(ctx.flag_count(b'N')),
        preview_view,
        shortcut_keys,
        auto_accept_prompts: if ctx.has_flag(b'y') {
            PromptAccept::AutoAccept
        } else {
            PromptAccept::Ask
        },
        customize_target: build_customize_target(ctx, kind),
        width,
        height,
    };
    Ok((config, format, key_format))
}

fn build_customize_target(ctx: &CommandContext<'_>, kind: ChooserKind) -> Option<CustomizeTarget> {
    if kind != ChooserKind::Customize {
        return None;
    }
    let fs = ctx.target();
    let session_name = fs
        .session
        .and_then(|sid| ctx.state().session(sid))
        .map(|s| s.name.to_vec())
        .unwrap_or_default();
    let window_index = fs.link.map_or(0, |l| l.index);
    let pane_index = fs
        .pane
        .and_then(|pid| ctx.state().pane(pid))
        .map_or(0, |p| p.index);
    Some(CustomizeTarget {
        session_name,
        window_index,
        pane_index,
    })
}

#[derive(Clone, Copy)]
pub(crate) struct ResetModesRoom {
    pub(crate) ordinary: u32,
    pub(crate) client_end: u32,
    pub(crate) kills_pane: bool,
}

pub(crate) fn reset_pane_modes_all_room(ctx: &CommandContext<'_>, pane: PaneId) -> ResetModesRoom {
    let mut stack = Vec::new();
    ctx.modes().collect_pane_mode_metas(pane, &mut stack);
    if stack.is_empty() {
        return ResetModesRoom {
            ordinary: 0,
            client_end: 0,
            kills_pane: false,
        };
    }
    let ctrl = crate::clients::control_clients(ctx.stores());
    let mode_count = u32::try_from(stack.len()).unwrap_or(u32::MAX);
    let mut ordinary = mode_count.saturating_mul(ctrl);
    let mut unzoomed: Vec<WindowId> = Vec::new();
    let mut kills_pane = false;
    for popped in &stack {
        if let ModeZoom::RestoreUnzoom { window: zoom_win } = popped.zoom
            && ctx.state().window_is_zoomed(zoom_win)
            && !unzoomed.contains(&zoom_win)
        {
            unzoomed.push(zoom_win);
            ordinary = ordinary
                .saturating_add(ctx.state().window(zoom_win).map_or(0, |w| w.pane_count))
                .saturating_add(crate::clients::window_layout_change_room(
                    ctx.stores(),
                    zoom_win,
                ));
        }
        if popped.exit_action == ModeExitAction::KillPane {
            kills_pane = true;
        }
    }
    let Some(window) = ctx.state().pane(pane).map(|p| p.window) else {
        return ResetModesRoom {
            ordinary,
            client_end: 0,
            kills_pane,
        };
    };
    if kills_pane {
        return reset_modes_kill_pane_room(ctx, window, pane, &unzoomed, ordinary, ctrl);
    }
    ResetModesRoom {
        ordinary: ordinary
            .saturating_add(crate::modes::status_redraw_clients_for_window(ctx, window)),
        client_end: 0,
        kills_pane: false,
    }
}

fn reset_modes_kill_pane_room(
    ctx: &CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    unzoomed: &[WindowId],
    ordinary: u32,
    ctrl: u32,
) -> ResetModesRoom {
    let pane_count = ctx.state().window(window).map_or(0, |w| w.pane_count);
    if pane_count == 1 {
        let emptied = window_commands::sessions_emptied_by_window(ctx, window);
        let exit_room =
            crate::clients::sessions_clients_exit_room(ctx.stores(), &emptied, ctx.guard_client());
        let killed_panes =
            pane_count.saturating_add(window_commands::sessions_total_panes(ctx, &emptied));
        return ResetModesRoom {
            ordinary: ordinary
                .saturating_add(killed_panes)
                .saturating_add(crate::clients::kill_window_ordinary_overhead(
                    ctx.stores(),
                    window,
                ))
                .saturating_add(exit_room.ordinary),
            client_end: exit_room.client_end,
            kills_pane: true,
        };
    }
    let prev_zoomed = if unzoomed.contains(&window) {
        None
    } else {
        ctx.state().window_zoomed_pane(window)
    };
    let over_zoom = ctx
        .state()
        .pane_detail(pane)
        .is_some_and(|p| p.flags.contains(multiplexer_state::PaneFlags::OVER_ZOOM));
    let zoom_mult: u32 = match prev_zoomed {
        None => 1,
        Some(zp) if over_zoom && zp != pane => 3,
        Some(_) => 2,
    };
    let layout =
        crate::clients::window_layout_change_room(ctx.stores(), window).saturating_mul(zoom_mult);
    let redraws = crate::modes::status_redraw_clients_for_window(ctx, window);
    ResetModesRoom {
        ordinary: ordinary
            .saturating_add(pane_count)
            .saturating_add(layout)
            .saturating_add(ctrl)
            .saturating_add(redraws),
        client_end: 0,
        kills_pane: true,
    }
}

pub(crate) fn reset_pane_modes_all(ctx: &mut CommandContext<'_>, pane: PaneId) {
    let window = ctx.state().pane(pane).map(|p| p.window);
    let popped_all = ctx.stores_mut().pop_all_pane_modes(pane);
    let had_modes = !popped_all.is_empty();
    let mut kill_pane = false;
    let mut reqs = StagedRequests::new();
    for popped in popped_all {
        restore_mode_zoom(ctx.stores_mut(), popped.zoom, &mut reqs);
        if popped.exit_action == ModeExitAction::KillPane {
            kill_pane = true;
        }
    }
    if kill_pane {
        kill_pane_for_mode_exit(ctx.stores_mut(), pane, &mut reqs);
    }
    if had_modes
        && let Some(win) = window
        && ctx.state().window(win).is_some()
    {
        crate::modes::emit_status_redraw_for_window(ctx.stores(), win, &mut reqs);
    }
    ctx.emit_staged_requests(&mut reqs);
}

fn exec_copy_mode(ctx: &mut CommandContext<'_>) -> CommandResult {
    let pane = ctx
        .target()
        .pane
        .expect("resolved copy-mode target has pane");
    if ctx.has_flag(b'q') {
        reset_pane_modes_all(ctx, pane);
        return CommandResult::Done;
    }
    if ctx.has_flag(b'M') || ctx.has_flag(b'S') {
        return crate::modes::exec_copy_mode_mouse(ctx);
    }
    let source_pane = if ctx.has_flag(b's') {
        ctx.source()
            .pane
            .expect("resolved copy-mode source has pane")
    } else {
        pane
    };
    let scroll_exit = ctx.has_flag(b'e');
    let hide_position = ctx.has_flag(b'H');
    let exit_action = mode_exit_action(ctx);
    let settings = new_copy_settings(ctx.options(), pane, source_pane, scroll_exit, hide_position);
    let initial_scroll = if ctx.has_flag(b'u') || ctx.has_flag(b'd') {
        CopyInitialScroll::Page
    } else {
        CopyInitialScroll::None
    };
    if let Some(win) = ctx.state().pane(pane).map(|p| p.window)
        && !ctx.has_output_room(copy_mode_enter_ordinary_room(
            ctx,
            win,
            pane,
            initial_scroll,
        ))
    {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let result = match push_pane_mode_result(
        ctx,
        pane,
        PaneModeKind::Copy,
        PaneMode::Copy(CopyModeState {
            source_pane,
            settings,
            repeat_prefix: 1,
        }),
        exit_action,
    ) {
        Ok(res) => res,
        Err(result) => return result,
    };
    if result.killed_no_stack.is_some() {
        return CommandResult::Done;
    }
    maybe_show_modal_scrollbar_on_copy_entry(ctx, pane);
    let active_source = ctx
        .modes()
        .pane_copy_mode(pane)
        .map_or(source_pane, |m| m.source_pane);
    dispatch_initial_copy_scroll(ctx, pane, active_source, scroll_exit)
}

fn dispatch_initial_copy_scroll(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    source_pane: PaneId,
    scroll_exit: bool,
) -> CommandResult {
    let page_up = ctx.has_flag(b'u');
    let page_down = ctx.has_flag(b'd');
    let down_action = if scroll_exit {
        CopyAction::PageDownAndCancel
    } else {
        CopyAction::PageDown
    };
    if page_up && page_down {
        let Some(cur_settings) = ctx.modes().pane_copy_settings(pane).cloned() else {
            return CommandResult::Done;
        };
        let client = ctx.target_client().or(ctx.client());
        return CommandResult::Wait {
            request: RequestKind::CopyModeAction {
                pane,
                source_pane,
                action: CopyAction::PageUp,
                settings: cur_settings,
                repeat_count: 1,
            },
            on_complete: Box::new(move |ctx, outcome| {
                let first = finish_copy_action(ctx, pane, client, &CopyAction::PageUp, outcome);
                match first {
                    CommandResult::Done => {
                        if ctx
                            .modes()
                            .pane_top_mode(pane)
                            .is_some_and(PaneModeKind::is_copy_or_view)
                        {
                            dispatch_copy_action(ctx, pane, source_pane, down_action, 1)
                        } else {
                            CommandResult::Done
                        }
                    }
                    other => other,
                }
            }),
        };
    }
    if page_up {
        return dispatch_copy_action(ctx, pane, source_pane, CopyAction::PageUp, 1);
    }
    if page_down {
        return dispatch_copy_action(ctx, pane, source_pane, down_action, 1);
    }
    CommandResult::Done
}

fn exec_switch_mode(ctx: &mut CommandContext<'_>) -> CommandResult {
    let pane = ctx
        .target()
        .pane
        .expect("resolved switch-mode target has pane");
    let window = ctx
        .target()
        .window
        .expect("resolved switch-mode target has window");
    if ctx.state().pane(pane).is_none() {
        return CommandResult::Done;
    }
    if ctx.modes().pane_top_mode(pane) == Some(PaneModeKind::Switch) {
        return CommandResult::Done;
    }
    let scope = if ctx.has_flag(b'w') {
        SwitchScope::Window
    } else {
        SwitchScope::Session
    };
    let format = ctx
        .flag_value(b'F')
        .unwrap_or(WINDOW_SWITCH_DEFAULT_FORMAT)
        .to_vec();
    let command = match ctx.positionals().first().cloned() {
        Some(CommandValue::Text(bytes)) => CommandTemplate::Text(bytes),
        Some(CommandValue::Block(cmds)) => CommandTemplate::Block(cmds),
        None => CommandTemplate::Text(WINDOW_SWITCH_DEFAULT_COMMAND.to_vec()),
    };
    let session = ctx.target().session;
    let exit_action = mode_exit_action(ctx);
    let zoomed_for_mode = match prepare_mode_entry_zoom(ctx, window, pane) {
        Ok(zoomed) => zoomed,
        Err(result) => return result,
    };
    let (width, height) = ctx
        .state()
        .pane(pane)
        .map_or((80, 24), |p| (p.rect.width, p.rect.height));
    finish_switch_mode_open(
        ctx,
        SwitchOpenSpec {
            window,
            pane,
            scope,
            format,
            command,
            session,
            width,
            height,
            exit_action,
            zoomed_for_mode,
        },
    )
}

fn prepare_mode_entry_zoom(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
) -> Result<bool, CommandResult> {
    let enter_need = mode_enter_ordinary_room(ctx, window);
    let zoom_need = if ctx.has_flag(b'Z') && !ctx.state().window_is_zoomed(window) {
        let count = ctx.state().window(window).map_or(0, |w| w.pane_count);
        count
            .saturating_add(crate::clients::window_layout_change_room(
                ctx.stores(),
                window,
            ))
            .saturating_add(crate::clients::control_clients(ctx.stores()))
    } else {
        0
    };
    let pre_need = zoom_need.saturating_add(enter_need.max(1));
    if !ctx.has_output_room(pre_need) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    if ctx.has_flag(b'Z') {
        zoom_window_for_mode_entry(ctx, window, pane)
    } else {
        Ok(false)
    }
}

struct SwitchOpenSpec {
    window: WindowId,
    pane: PaneId,
    scope: SwitchScope,
    format: Vec<u8>,
    command: CommandTemplate,
    session: Option<SessionId>,
    width: u32,
    height: u32,
    exit_action: ModeExitAction,
    zoomed_for_mode: bool,
}

fn finish_switch_mode_open(ctx: &mut CommandContext<'_>, spec: SwitchOpenSpec) -> CommandResult {
    if ctx.state().pane(spec.pane).is_none() {
        return CommandResult::Done;
    }
    if !ctx.has_output_room(mode_enter_ordinary_room(ctx, spec.window)) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let provisional_depth = match prepare_provisional_mode_depth(
        ctx,
        spec.pane,
        PaneModeKind::Switch,
        spec.exit_action,
    ) {
        Ok(depth) => depth,
        Err(result) => return result,
    };
    ctx.modes_mut()
        .begin_provisional_mode(spec.pane, PaneModeKind::Switch, provisional_depth);
    let built = make_switch_mode_state(
        ctx.stores(),
        spec.scope,
        spec.format.clone(),
        spec.command.clone(),
        spec.session,
        spec.width,
        spec.height,
        ctx.resolved_facts(),
    );
    ctx.modes_mut().clear_provisional_mode();
    let switch_state = match built {
        Ok(state) => state,
        Err(SwitchInitError::Expand(err)) => {
            if spec.zoomed_for_mode {
                return super::expand_error_result_with_resume(
                    err,
                    Box::new(move |ctx| finish_switch_mode_open(ctx, spec)),
                );
            }
            return expand_error_result(err);
        }
        Err(SwitchInitError::Message(msg)) => return CommandResult::Error(msg),
    };
    let restore = spec.zoomed_for_mode.then_some(spec.window);
    if let Err(result) = install_opened_mode(
        ctx,
        spec.window,
        spec.pane,
        PaneModeKind::Switch,
        PaneMode::Switch(Box::new(switch_state)),
        spec.exit_action,
        restore,
    ) {
        return result;
    }
    CommandResult::Done
}

fn exec_clock_mode(ctx: &mut CommandContext<'_>) -> CommandResult {
    let pane = ctx
        .target()
        .pane
        .expect("resolved clock-mode target has pane");
    push_pane_mode_checked(
        ctx,
        pane,
        PaneModeKind::Clock,
        PaneMode::Clock,
        ModeExitAction::Keep,
    )
}

fn exec_display_panes(ctx: &mut CommandContext<'_>) -> CommandResult {
    let pane = ctx
        .target()
        .pane
        .expect("resolved display-panes target has pane");
    if ctx.modes().pane_top_mode(pane) == Some(PaneModeKind::DisplayPanes) {
        return CommandResult::Done;
    }
    let target_window = ctx
        .target()
        .window
        .expect("resolved display-panes target has window");
    let delay = match resolve_display_panes_delay(ctx, target_window) {
        Ok(delay) => delay,
        Err(result) => return result,
    };
    let source_window = if ctx.has_flag(b's') {
        ctx.source()
            .window
            .expect("resolved display-panes source has window")
    } else {
        target_window
    };
    let panes = match build_display_panes(ctx, source_window) {
        Ok(dp) => dp,
        Err(result) => return result,
    };
    let template = match ctx.positionals().first().cloned() {
        Some(CommandValue::Text(bytes)) => CommandTemplate::Text(bytes),
        Some(CommandValue::Block(cmds)) => CommandTemplate::Block(cmds),
        None => CommandTemplate::Text(DISPLAY_PANES_DEFAULT_TEMPLATE.to_vec()),
    };
    let exit_action = mode_exit_action(ctx);
    if let Err(result) = check_display_panes_zoom_room(ctx, target_window) {
        return result;
    }
    let result = match push_pane_mode_result(
        ctx,
        pane,
        PaneModeKind::DisplayPanes,
        PaneMode::DisplayPanes(DisplayPanesState {
            source_window,
            panes,
            template,
        }),
        exit_action,
    ) {
        Ok(res) => res,
        Err(result) => return result,
    };
    if result.outcome == PushOutcome::AlreadyTop || result.killed_no_stack.is_some() {
        return CommandResult::Done;
    }
    if result.outcome == PushOutcome::Entered
        && !ctx.has_flag(b'Z')
        && let Err(result) = zoom_for_mode_entry(ctx, target_window, pane)
    {
        return result;
    }
    arm_display_panes_deadline(ctx, pane, delay)
}

fn build_display_panes(
    ctx: &CommandContext<'_>,
    source_window: WindowId,
) -> Result<DisplayPanes, CommandResult> {
    let pane_count = ctx
        .state()
        .window(source_window)
        .map_or(0, |w| w.pane_count);
    let base_index = ctx
        .state()
        .window_pane_base_index(source_window)
        .unwrap_or(0);
    let keys = if ctx.has_flag(b'N') {
        DisplayPanesKeys::Ignore
    } else {
        DisplayPanesKeys::Accept
    };
    DisplayPanes::try_new(pane_count, base_index, keys)
        .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyInitialScroll {
    None,
    Page,
}

fn copy_mode_enter_ordinary_room(
    ctx: &CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    initial_scroll: CopyInitialScroll,
) -> u32 {
    let extra_no_stack_ctrl = if ctx
        .modes()
        .pane_top_mode(pane)
        .is_some_and(|top| top != PaneModeKind::Copy && top.no_stack())
    {
        crate::clients::control_clients(ctx.stores())
    } else {
        0
    };
    let scroll_wait = match initial_scroll {
        CopyInitialScroll::None => 0,
        CopyInitialScroll::Page => 1,
    };
    mode_enter_ordinary_room(ctx, window)
        .saturating_add(extra_no_stack_ctrl)
        .saturating_add(scroll_wait)
}

fn mode_enter_ordinary_room(ctx: &CommandContext<'_>, window: WindowId) -> u32 {
    let redraws = u32::try_from(ctx.stores().window_redraw_clients(window).len()).unwrap_or(0);
    crate::clients::control_clients(ctx.stores()).saturating_add(redraws)
}

fn mode_entry_zoom_room(ctx: &CommandContext<'_>, window: WindowId) -> u32 {
    if !ctx.has_flag(b'Z') || ctx.state().window_is_zoomed(window) {
        return 0;
    }
    let count = ctx.state().window(window).map_or(0, |w| w.pane_count);
    count
        .saturating_add(crate::clients::window_layout_change_room(
            ctx.stores(),
            window,
        ))
        .saturating_add(crate::clients::control_clients(ctx.stores()))
}

fn check_display_panes_zoom_room(
    ctx: &CommandContext<'_>,
    target_window: WindowId,
) -> Result<(), CommandResult> {
    let mut needed = mode_enter_ordinary_room(ctx, target_window);
    if !ctx.has_flag(b'Z') && !ctx.state().window_is_zoomed(target_window) {
        let count = ctx
            .state()
            .window(target_window)
            .map_or(0, |w| w.pane_count);
        needed = needed
            .saturating_add(count)
            .saturating_add(crate::clients::window_layout_change_room(
                ctx.stores(),
                target_window,
            ))
            .saturating_add(crate::clients::control_clients(ctx.stores()));
    }
    if !ctx.has_output_room(needed) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    Ok(())
}

fn resolve_display_panes_delay(
    ctx: &CommandContext<'_>,
    target_window: multiplexer_state::WindowId,
) -> Result<u32, CommandResult> {
    if let Some(raw) = ctx.flag_value(b'd') {
        let parsed = parse_strtonum(raw, 0, i64::from(u32::MAX))
            .map_err(|err| CommandResult::ContinueError(prefixed(b"delay ", err.as_bytes())))?;
        Ok(u32::try_from(parsed).expect("delay bounded to u32"))
    } else {
        Ok(window_display_panes_time(ctx.options(), target_window))
    }
}

fn arm_display_panes_deadline(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    delay: u32,
) -> CommandResult {
    if delay == 0 {
        return CommandResult::Done;
    }
    let at_ms = ctx.now_ms().saturating_add(u64::from(delay));
    ctx.deadlines_mut()
        .cancel_matching(DeadlineTag::DisplayPanes, pane.raw());
    if let Err(err) = ctx
        .deadlines_mut()
        .arm(at_ms, DeadlineTag::DisplayPanes, pane.raw())
    {
        ctx.stores_mut().pop_pane_mode(pane);
        return CommandResult::Error(err.to_string().into_bytes());
    }
    CommandResult::Done
}

#[derive(Clone, Copy)]
pub(crate) struct FindWindowFlags {
    pub(crate) match_content: bool,
    pub(crate) match_name: bool,
    pub(crate) match_title: bool,
    pub(crate) regex: bool,
    pub(crate) ignore_case: bool,
}

fn exec_find_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(pattern) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"not enough arguments".to_vec());
    };
    let pane = ctx
        .target()
        .pane
        .expect("resolved find-window target has pane");
    let window = ctx
        .target()
        .window
        .expect("resolved find-window target has window");
    if ctx.state().pane(pane).is_none() {
        return CommandResult::Done;
    }
    if ctx.modes().pane_top_mode(pane) == Some(PaneModeKind::Tree) {
        return CommandResult::Done;
    }
    let flags = parse_find_window_flags(ctx);
    let filter = build_find_window_filter(&pattern, flags);
    let enter_need = mode_enter_ordinary_room(ctx, window);
    let zoom_need = mode_entry_zoom_room(ctx, window);
    let pre_need = zoom_need.saturating_add(enter_need.max(1));
    if !ctx.has_output_room(pre_need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let zoomed_for_mode = if ctx.has_flag(b'Z') {
        match zoom_window_for_mode_entry(ctx, window, pane) {
            Ok(zoomed) => zoomed,
            Err(result) => return result,
        }
    } else {
        false
    };
    let config = build_find_window_config(ctx, pane, filter);
    let source_fs = *ctx.target();
    finish_chooser_open(
        ctx,
        ChooserOpenSpec {
            window,
            pane,
            mode_kind: PaneModeKind::Tree,
            config,
            format: ChooserKind::Tree(TreeScope::Panes)
                .default_format()
                .to_vec(),
            key_format: None,
            squash_groups: true,
            hide_preview_this_pane: false,
            source_fs,
            exit_action: ModeExitAction::Keep,
            zoomed_for_mode,
        },
    )
}

fn parse_find_window_flags(ctx: &CommandContext<'_>) -> FindWindowFlags {
    let mut match_content = ctx.has_flag(b'C');
    let mut match_name = ctx.has_flag(b'N');
    let mut match_title = ctx.has_flag(b'T');
    if !match_content && !match_name && !match_title {
        match_content = true;
        match_name = true;
        match_title = true;
    }
    FindWindowFlags {
        match_content,
        match_name,
        match_title,
        regex: ctx.has_flag(b'r'),
        ignore_case: ctx.has_flag(b'i'),
    }
}

fn build_find_window_config(ctx: &CommandContext<'_>, pane: PaneId, filter: Vec<u8>) -> TreeConfig {
    let (width, height) = ctx
        .state()
        .pane(pane)
        .map_or((80, 24), |p| (p.rect.width, p.rect.height));
    TreeConfig {
        kind: ChooserKind::Tree(TreeScope::Panes),
        command: None,
        sort_order: None,
        sort_direction: SortDirection::Normal,
        filter: Some(filter),
        preview: PreviewMode::Normal,
        preview_view: PreviewView::Preview,
        shortcut_keys: ShortcutKeys::Default,
        auto_accept_prompts: PromptAccept::Ask,
        customize_target: None,
        width,
        height,
    }
}

pub(crate) fn build_find_window_filter(pattern: &[u8], flags: FindWindowFlags) -> Vec<u8> {
    let star: &[u8] = if flags.regex { b"" } else { b"*" };
    let suffix: &[u8] = match (flags.regex, flags.ignore_case) {
        (true, true) => b"/ri",
        (true, false) => b"/r",
        (false, true) => b"/i",
        (false, false) => b"",
    };
    let content_expr = |out: &mut Vec<u8>| {
        out.extend_from_slice(b"#{C");
        out.extend_from_slice(suffix);
        out.push(b':');
        out.extend_from_slice(pattern);
        out.push(b'}');
    };
    let match_expr = |out: &mut Vec<u8>, field: &[u8]| {
        out.extend_from_slice(b"#{m");
        out.extend_from_slice(suffix);
        out.push(b':');
        out.extend_from_slice(star);
        out.extend_from_slice(pattern);
        out.extend_from_slice(star);
        out.push(b',');
        out.extend_from_slice(field);
        out.push(b'}');
    };
    let mut out = Vec::new();
    match (flags.match_content, flags.match_name, flags.match_title) {
        (true, true, true) => {
            out.extend_from_slice(b"#{||:");
            content_expr(&mut out);
            out.extend_from_slice(b",#{||:");
            match_expr(&mut out, b"#{window_name}");
            out.push(b',');
            match_expr(&mut out, b"#{pane_title}");
            out.extend_from_slice(b"}}");
        }
        (true, true, false) => {
            out.extend_from_slice(b"#{||:");
            content_expr(&mut out);
            out.push(b',');
            match_expr(&mut out, b"#{window_name}");
            out.push(b'}');
        }
        (true, false, true) => {
            out.extend_from_slice(b"#{||:");
            content_expr(&mut out);
            out.push(b',');
            match_expr(&mut out, b"#{pane_title}");
            out.push(b'}');
        }
        (false, true, true) => {
            out.extend_from_slice(b"#{||:");
            match_expr(&mut out, b"#{window_name}");
            out.push(b',');
            match_expr(&mut out, b"#{pane_title}");
            out.push(b'}');
        }
        (true, false, false) => content_expr(&mut out),
        (false, true, false) => match_expr(&mut out, b"#{window_name}"),
        (false, false, true) => match_expr(&mut out, b"#{pane_title}"),
        (false, false, false) => {}
    }
    out
}

fn zoom_window_for_mode_entry(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
) -> Result<bool, CommandResult> {
    if ctx.state().window_is_zoomed(window) {
        return Ok(false);
    }
    let count = ctx
        .snapshot_window_pane_sizes(window)
        .saturating_add(crate::clients::window_layout_change_room(
            ctx.stores(),
            window,
        ))
        .saturating_add(crate::clients::control_clients(ctx.stores()));
    if !ctx.has_output_room(count) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    if ctx
        .stores_mut()
        .state
        .zoom_pane(window, pane)
        .unwrap_or(false)
    {
        ctx.emit_resized_panes_live();
        let (stores, output, next_req) = ctx.client_parts();
        crate::clients::flush_control_notifications(stores, output, next_req);
        return Ok(true);
    }
    Ok(false)
}

fn zoom_for_mode_entry(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
) -> Result<(), CommandResult> {
    if zoom_window_for_mode_entry(ctx, window, pane)? {
        ctx.modes_mut()
            .set_top_mode_zoom(pane, ModeZoom::RestoreUnzoom { window });
    }
    Ok(())
}

fn mode_exit_action(ctx: &CommandContext<'_>) -> ModeExitAction {
    if ctx.has_flag(b'k') {
        ModeExitAction::KillPane
    } else {
        ModeExitAction::Keep
    }
}

fn push_pane_mode_checked(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    kind: PaneModeKind,
    mode: PaneMode,
    exit_action: ModeExitAction,
) -> CommandResult {
    match push_pane_mode_result(ctx, pane, kind, mode, exit_action) {
        Ok(_) => CommandResult::Done,
        Err(result) => result,
    }
}

fn push_pane_mode_result(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    kind: PaneModeKind,
    mode: PaneMode,
    exit_action: ModeExitAction,
) -> Result<crate::modes::PushResult, CommandResult> {
    let result = ctx
        .stores_mut()
        .push_pane_mode_with_exit(pane, kind, mode, exit_action)
        .map_err(|msg| {
            ctx.record_difference(QUIRK_PANE_MODES_LIMIT);
            CommandResult::Error(msg)
        })?;
    if let Some(popped) = result.killed_no_stack {
        let mut reqs = StagedRequests::new();
        finish_popped_mode(ctx.stores_mut(), pane, popped, &mut reqs);
        ctx.emit_staged_requests(&mut reqs);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::{FindWindowFlags, build_find_window_filter};

    #[test]
    fn builds_exact_tmux_find_window_filters() {
        assert_eq!(
            build_find_window_filter(
                b"foo",
                FindWindowFlags {
                    match_content: true,
                    match_name: true,
                    match_title: true,
                    regex: false,
                    ignore_case: false,
                }
            ),
            b"#{||:#{C:foo},#{||:#{m:*foo*,#{window_name}},#{m:*foo*,#{pane_title}}}}"
        );
        assert_eq!(
            build_find_window_filter(
                b"foo",
                FindWindowFlags {
                    match_content: false,
                    match_name: true,
                    match_title: false,
                    regex: false,
                    ignore_case: true,
                }
            ),
            b"#{m/i:*foo*,#{window_name}}"
        );
        assert_eq!(
            build_find_window_filter(
                b"^bar$",
                FindWindowFlags {
                    match_content: false,
                    match_name: false,
                    match_title: true,
                    regex: true,
                    ignore_case: true,
                }
            ),
            b"#{m/ri:^bar$,#{pane_title}}"
        );
        assert_eq!(
            build_find_window_filter(
                b"baz",
                FindWindowFlags {
                    match_content: false,
                    match_name: true,
                    match_title: true,
                    regex: true,
                    ignore_case: false,
                }
            ),
            b"#{||:#{m/r:baz,#{window_name}},#{m/r:baz,#{pane_title}}}"
        );
    }
}
