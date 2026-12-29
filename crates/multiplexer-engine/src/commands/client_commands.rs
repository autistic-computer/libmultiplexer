use multiplexer_control::{Notification, PaneId as CtrlPaneId};
use multiplexer_lang::CommandKind;
use multiplexer_options::{Node, SessionId as OptSessionId};
use multiplexer_state::{
    ClientId, PaneId, SessionId, ZoomPolicy,
    find::{FindFlags, FindState, FindType},
};

use crate::{
    clients::{
        AclAccess, AttachDetachTiming, AttachRoomPlan, ClientExitRoom, ClientFlags,
        LOCK_COMMAND_BYTES_MAX, PanDirection, ReadonlyFlagChange, SortOrder, WINDOW_SIZE_MAX,
        WINDOW_SIZE_MIN, apply_client_flags, apply_server_acl_update, c_string_prefix,
        caller_has_nested_tmux, client_exit_room, control_clients, default_key_table,
        deliver_control_notification, emit_request, format_true, is_client_server_owner,
        option_string, pan_client, parse_control_window_size_prefix, parse_u32_exact,
        parse_wxh_prefix, preview_attach_client_flags, recalculate_sizes_now,
        session_attach_ordinary_room, sort_clients, sort_sessions, sweep_destroy_unattached,
        update_client_offset, update_latest_for_client, update_session_environment,
        update_subscription, window_layout_change_room,
    },
    commands::{
        expand_error_result, merge_needed_queries,
        option_commands::{FALLBACK_SHELL, checked_shell_outcome, spawn_shell_needs_check},
    },
    context::{CommandContext, CommandResult, TargetResolveError},
    expand::ExpandError,
    io::{
        ACCOUNT_NAME_BYTES_MAX, AccountIdQuery, AccountKind, ClientExitReason, ClientKind,
        CompletionOutcome, Difference, HOST_REPORT_BYTES_MAX, OUTPUT_REQUEST_LIMIT_MESSAGE,
        PaneFactQuery, RedrawScope, RequestKind,
    },
    table::CommandRegistration,
    variables::FormatTarget,
};

const LIST_CLIENTS_TEMPLATE: &[u8] = b"#{client_name}: #{session_name} \
[#{client_width}x#{client_height} #{client_termname}] \
#{?#{!=:#{client_uid},#{uid}},[user #{?client_user,#{client_user},#{client_uid},}] ,}\
#{?client_flags,(,}#{client_flags}#{?client_flags,),}";

const SHOW_MESSAGES_TEMPLATE: &[u8] = b"#{t/p:message_time}: #{message_text}";

pub(crate) const COMMANDS: &[CommandRegistration] = &[
    CommandRegistration {
        kind: CommandKind::AttachSession,
        check_supported: None,
        handler: exec_attach_session,
    },
    CommandRegistration {
        kind: CommandKind::DetachClient,
        check_supported: None,
        handler: exec_detach_client,
    },
    CommandRegistration {
        kind: CommandKind::SwitchClient,
        check_supported: None,
        handler: exec_switch_client,
    },
    CommandRegistration {
        kind: CommandKind::RefreshClient,
        check_supported: None,
        handler: exec_refresh_client,
    },
    CommandRegistration {
        kind: CommandKind::ListClients,
        check_supported: None,
        handler: exec_list_clients,
    },
    CommandRegistration {
        kind: CommandKind::SuspendClient,
        check_supported: None,
        handler: exec_suspend_client,
    },
    CommandRegistration {
        kind: CommandKind::LockClient,
        check_supported: None,
        handler: exec_lock_client,
    },
    CommandRegistration {
        kind: CommandKind::LockSession,
        check_supported: None,
        handler: exec_lock_session,
    },
    CommandRegistration {
        kind: CommandKind::LockServer,
        check_supported: None,
        handler: exec_lock_server,
    },
    CommandRegistration {
        kind: CommandKind::KillServer,
        check_supported: None,
        handler: exec_kill_server,
    },
    CommandRegistration {
        kind: CommandKind::StartServer,
        check_supported: None,
        handler: exec_start_server,
    },
    CommandRegistration {
        kind: CommandKind::ServerAccess,
        check_supported: None,
        handler: exec_server_access,
    },
    CommandRegistration {
        kind: CommandKind::ShowMessages,
        check_supported: None,
        handler: exec_show_messages,
    },
];

fn resolve_session_or_pane_target(
    ctx: &mut CommandContext<'_>,
    allow_pane_markers: bool,
) -> Result<FindState, CommandResult> {
    let raw = ctx.flag_value(b't').map(<[u8]>::to_vec);
    let is_pane = raw.as_deref().is_some_and(|name| {
        name.contains(&b':')
            || name.contains(&b'.')
            || (allow_pane_markers && (name.contains(&b'%') || name == b"="))
    });
    let (find_type, flags) = if is_pane {
        (FindType::Pane, FindFlags::NONE)
    } else {
        (FindType::Session, FindFlags::PREFER_UNATTACHED)
    };
    ctx.resolve_target(raw.as_deref(), find_type, flags)
        .map_err(|err| match err {
            TargetResolveError::Tmux(message) => CommandResult::Error(message),
            TargetResolveError::NotBuilt(reason) => CommandResult::NotBuilt(reason),
        })
}

fn destination_select_room(
    ctx: &CommandContext<'_>,
    sid: SessionId,
    target: &FindState,
    zoom: ZoomPolicy,
) -> (u32, Option<multiplexer_state::WindowId>) {
    let mut needed = 0u32;
    let mut unzoomed = None;
    if let (Some(window), Some(pane)) = (target.window, target.pane)
        && let Some(win) = ctx.state().window(window)
        && win.active_pane != pane
    {
        needed = needed
            .saturating_add(win.pane_count)
            .saturating_add(control_clients(ctx.stores()));
        if zoom == ZoomPolicy::Unzoom && ctx.state().window_zoomed_pane(window).is_some() {
            needed = needed.saturating_add(window_layout_change_room(ctx.stores(), window));
            unzoomed = Some(window);
        }
    }
    if let Some(link) = target.link
        && ctx
            .state()
            .session(sid)
            .is_some_and(|s| s.current_window_index != link.index)
    {
        needed = needed.saturating_add(control_clients(ctx.stores()));
    }
    (needed, unzoomed)
}

fn collect_other_clients_on_session(
    ctx: &CommandContext<'_>,
    sid: SessionId,
    keep: ClientId,
) -> Vec<ClientId> {
    let mut clients = Vec::new();
    ctx.state().collect_clients(&mut clients);
    clients
        .into_iter()
        .filter(|&cid| cid != keep && ctx.state().client(cid).and_then(|c| c.session) == Some(sid))
        .collect()
}

fn check_attach_session_rooms(
    ctx: &CommandContext<'_>,
    client: ClientId,
    sid: SessionId,
    select_room: u32,
    dest_window_override: Option<multiplexer_state::WindowId>,
    unzoomed_window: Option<multiplexer_state::WindowId>,
) -> Result<(), CommandResult> {
    let detach_others = ctx.has_flag(b'd') || ctx.has_flag(b'x');
    let victims = if detach_others {
        collect_other_clients_on_session(ctx, sid, client)
    } else {
        Vec::new()
    };
    let exit_room = if detach_others {
        client_exit_room(ctx.stores(), &victims, ctx.guard_client())
    } else {
        ClientExitRoom::default()
    };
    let readonly = if ctx.has_flag(b'r') {
        ReadonlyFlagChange::Insert
    } else {
        ReadonlyFlagChange::Keep
    };
    let dest_flags =
        preview_attach_client_flags(ctx.stores(), client, ctx.flag_value(b'f'), readonly);
    let plan = AttachRoomPlan {
        client,
        dest: sid,
        dest_flags,
        detached_others: &victims,
        dest_window_override,
        unzoomed_window,
        detach_timing: AttachDetachTiming::FlushOnControlExit,
    };
    let ordinary = select_room
        .saturating_add(session_attach_ordinary_room(ctx.stores(), &plan))
        .saturating_add(exit_room.ordinary);
    if !ctx.has_output_room(ordinary) || !ctx.has_client_end_room(exit_room.client_end) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    Ok(())
}

fn select_destination(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    target: &FindState,
    zoom: ZoomPolicy,
) -> Result<(), CommandResult> {
    if let (Some(window), Some(pane)) = (target.window, target.pane)
        && ctx
            .state()
            .window(window)
            .is_some_and(|win| win.active_pane != pane)
    {
        let count = ctx.snapshot_window_pane_sizes(window);
        if !ctx.has_output_room(count) {
            return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
        }
        let changed = ctx
            .stores_mut()
            .state
            .select_pane_with_zoom(window, pane, zoom)
            .unwrap_or(false);
        if changed {
            ctx.emit_resized_panes_live();
        }
    }
    if let Some(link) = target.link {
        drop(
            ctx.stores_mut()
                .state
                .select_window_link(session, link.index),
        );
    }
    Ok(())
}

fn exec_attach_session(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.state().session_count() == 0 {
        return CommandResult::Error(b"no sessions".to_vec());
    }
    let Some(client) = ctx.client() else {
        if let Err(err) = resolve_session_or_pane_target(ctx, false) {
            return err;
        }
        return CommandResult::Error(b"open terminal failed: not a terminal".to_vec());
    };
    if ctx.state().client(client).is_none() {
        return CommandResult::Done;
    }
    if caller_has_nested_tmux(ctx.state(), client, ctx.caller()) {
        return CommandResult::Error(
            b"sessions should be nested with care, unset $TMUX to force".to_vec(),
        );
    }
    let target = match resolve_session_or_pane_target(ctx, false) {
        Ok(fs) => fs,
        Err(err) => return err,
    };
    let Some(sid) = target.session else {
        return CommandResult::Error(b"can't find session".to_vec());
    };
    let (select_room, unzoomed) = destination_select_room(ctx, sid, &target, ZoomPolicy::Unzoom);
    let dest_window = target
        .link
        .and_then(|link| ctx.state().window_link(sid, link.index).map(|wl| wl.window));
    if let Err(err) =
        check_attach_session_rooms(ctx, client, sid, select_room, dest_window, unzoomed)
    {
        return err;
    }
    if let Err(err) = select_destination(ctx, sid, &target, ZoomPolicy::Unzoom) {
        return err;
    }
    finish_attach_session_after_select(ctx, client, sid, target)
}

fn finish_attach_session_after_select(
    ctx: &mut CommandContext<'_>,
    client: ClientId,
    sid: SessionId,
    target: FindState,
) -> CommandResult {
    let cwd = if let Some(raw) = ctx.flag_value(b'c').map(<[u8]>::to_vec) {
        let fmt_target = FormatTarget::from_find_state(ctx.state(), &target, Some(client));
        match ctx.expand_format(&raw, fmt_target) {
            Ok(val) => Some(val),
            Err(err) => {
                return super::expand_error_result_with_resume(
                    err,
                    Box::new(move |ctx| {
                        finish_attach_session_after_select(ctx, client, sid, target)
                    }),
                );
            }
        }
    } else {
        None
    };
    attach_client_to_session(ctx, client, sid, cwd)
}

fn apply_attach_readonly_flag(
    stores: &mut crate::stores::Stores,
    client: ClientId,
) -> Result<(), Vec<u8>> {
    let blocked = stores
        .client_store
        .get(client)
        .is_some_and(|c| c.flags.contains(ClientFlags::READONLY))
        && !is_client_server_owner(stores, client);
    if blocked {
        return Err(b"client is read-only".to_vec());
    }
    if let Some(cs) = stores.client_store.get_mut(client) {
        cs.flags.insert(ClientFlags::READONLY);
        cs.flags.insert(ClientFlags::IGNORESIZE);
    }
    Ok(())
}

fn attach_client_to_session(
    ctx: &mut CommandContext<'_>,
    client: ClientId,
    sid: SessionId,
    cwd: Option<Vec<u8>>,
) -> CommandResult {
    if let Err(err) = check_attach_session_rooms(ctx, client, sid, 0, None, None) {
        return err;
    }
    let flags_arg = ctx.flag_value(b'f').map(<[u8]>::to_vec);
    let has_r = ctx.has_flag(b'r');
    let has_e = ctx.has_flag(b'E');
    let detach_others = ctx.has_flag(b'd') || ctx.has_flag(b'x');
    let detach_reason = if ctx.has_flag(b'x') {
        ClientExitReason::DetachedHup
    } else {
        ClientExitReason::Detached
    };
    let caller_env = ctx.caller().environment.clone();
    let now_ms = ctx.now_ms();

    let (stores, output, next_req) = ctx.client_parts();
    if let Some(dir) = cwd {
        drop(stores.state.set_session_cwd(sid, dir));
    }
    if let Some(raw) = flags_arg.as_deref()
        && let Some(cs) = stores.client_store.get_mut(client)
    {
        apply_client_flags(cs, raw);
    }
    if has_r && let Err(msg) = apply_attach_readonly_flag(stores, client) {
        return CommandResult::Error(msg);
    }
    let old_session = stores.state.client(client).and_then(|c| c.session);
    if stores.state.attach_client(client, sid, now_ms).is_err() {
        return CommandResult::Error(b"can't find session".to_vec());
    }
    if let Some(meta) = stores.client_meta_mut(client) {
        meta.last_session = old_session;
    }
    let is_terminal = stores
        .client_meta(client)
        .is_some_and(|m| m.kind == ClientKind::Terminal);
    let key_table = default_key_table(stores, Some(sid));
    if let Some(cs) = stores.client_store.get_mut(client) {
        cs.flags.insert(ClientFlags::ATTACHED);
        cs.flags.insert(ClientFlags::FOCUSED);
        if is_terminal {
            cs.tty_started = true;
        }
    }
    stores
        .modes
        .reset_client_key_table(client, &key_table, now_ms, &mut stores.deadlines);
    let _ = stores.keys.ensure_empty_table(&key_table).ok();
    if !has_e {
        update_session_environment(stores, sid, &caller_env);
    }
    drop(stores.state.touch_session_activity(sid, now_ms));
    update_latest_for_client(stores, client);
    if detach_others {
        detach_other_clients_on_session(stores, client, sid, detach_reason);
    }
    recalculate_sizes_now(stores, output, next_req, false);
    update_client_offset(stores, client);
    stores.start_status_timer(client, now_ms);
    stores.mark_status_client(client);
    sweep_destroy_unattached(stores, output, next_req);
    CommandResult::Done
}

fn detach_other_clients_on_session(
    stores: &mut crate::stores::Stores,
    keep: ClientId,
    sid: SessionId,
    reason: ClientExitReason,
) {
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for victim in clients {
        if victim != keep && stores.state.client(victim).and_then(|c| c.session) == Some(sid) {
            let _ = crate::clients::mark_client_detaching(stores, victim, reason, None);
        }
    }
}

fn exec_detach_client(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(tc) = ctx.target_client() else {
        return CommandResult::Error(b"no current client".to_vec());
    };
    let has_s = ctx.has_flag(b's');
    let has_a = ctx.has_flag(b'a');
    let source_session = ctx.source().session;
    let caller_client = ctx.client();
    let caller_readonly = caller_client.is_some_and(|cid| {
        ctx.stores()
            .client_store
            .get(cid)
            .is_some_and(|c| c.flags.contains(ClientFlags::READONLY))
    });
    if caller_readonly && (has_s || has_a || caller_client != Some(tc)) {
        return CommandResult::Error(b"client is read-only".to_vec());
    }
    if has_s && source_session.is_none() {
        return CommandResult::Done;
    }
    let exec_cmd = if let Some(raw) = ctx.flag_value(b'E') {
        let trimmed = c_string_prefix(raw);
        if trimmed.is_empty() {
            return CommandResult::Done;
        }
        Some(trimmed.to_vec())
    } else {
        None
    };
    let reason = if ctx.has_flag(b'P') {
        ClientExitReason::DetachedHup
    } else {
        ClientExitReason::Detached
    };
    let victims = collect_detach_victims(ctx.stores(), tc, has_s, has_a, source_session);
    if exec_cmd.is_some() {
        let mut to_check: Vec<Vec<u8>> = Vec::new();
        for &victim in &victims {
            let raw = client_raw_default_shell(ctx.stores(), victim);
            if let Some(candidate) = spawn_shell_needs_check(ctx.stores().paths, raw)
                && !to_check.iter().any(|existing| existing == &candidate)
            {
                to_check.push(candidate);
            }
        }
        if !to_check.is_empty() {
            return check_detach_shells_and_finish(
                ctx,
                to_check,
                Vec::new(),
                victims,
                exec_cmd,
                reason,
            );
        }
    }
    finish_detach_clients(ctx, victims, exec_cmd.as_deref(), reason, &[])
}

fn check_detach_shells_and_finish(
    ctx: &mut CommandContext<'_>,
    mut pending: Vec<Vec<u8>>,
    checked: Vec<(Vec<u8>, Vec<u8>)>,
    victims: Vec<ClientId>,
    exec_cmd: Option<Vec<u8>>,
    reason: ClientExitReason,
) -> CommandResult {
    while let Some(candidate) = pending.pop() {
        let still_needed = victims.iter().any(|&victim| {
            ctx.state().client(victim).is_some()
                && spawn_shell_needs_check(
                    ctx.stores().paths,
                    client_raw_default_shell(ctx.stores(), victim),
                )
                .as_deref()
                    == Some(candidate.as_slice())
        });
        if still_needed {
            return CommandResult::Wait {
                request: RequestKind::CheckExecutable {
                    path: candidate.clone(),
                },
                on_complete: Box::new(move |ctx, outcome| {
                    let resolved = match checked_shell_outcome(candidate.clone(), outcome) {
                        Ok(shell) => shell,
                        Err(result) => return result,
                    };
                    let mut next_checked = checked;
                    next_checked.push((candidate, resolved));
                    check_detach_shells_and_finish(
                        ctx,
                        pending,
                        next_checked,
                        victims,
                        exec_cmd,
                        reason,
                    )
                }),
            };
        }
    }
    finish_detach_clients(ctx, victims, exec_cmd.as_deref(), reason, &checked)
}

fn finish_detach_clients(
    ctx: &mut CommandContext<'_>,
    victims: Vec<ClientId>,
    exec_cmd: Option<&[u8]>,
    reason: ClientExitReason,
    checked_shells: &[(Vec<u8>, Vec<u8>)],
) -> CommandResult {
    detach_victim_clients(ctx.stores_mut(), victims, exec_cmd, reason, checked_shells);
    CommandResult::Done
}

pub(crate) fn apply_tree_client_detach(
    stores: &mut crate::stores::Stores,
    output: &mut crate::io::Output,
    next_req: &mut u64,
    step: &mut crate::modes::KeyStepResult,
) -> bool {
    let Some(detach) = step.tree_client_detach.take() else {
        return false;
    };
    match detach.action {
        crate::modes::TreeClientAction::Detach(reason) => {
            detach_victim_clients(stores, detach.clients, None, reason, &[]);
        }
        crate::modes::TreeClientAction::Suspend => {
            for cid in detach.clients {
                let _ = suspend_client(stores, output, next_req, cid);
            }
        }
    }
    crate::modes::finish_tree_client_detach(stores, detach.pane, step);
    true
}

fn collect_detach_victims(
    stores: &crate::stores::Stores,
    tc: ClientId,
    has_s: bool,
    has_a: bool,
    source_session: Option<SessionId>,
) -> Vec<ClientId> {
    let mut all = Vec::new();
    stores.state.collect_clients(&mut all);
    all.into_iter()
        .filter(|&cid| {
            if has_s {
                stores.state.client(cid).and_then(|c| c.session) == source_session
            } else if has_a {
                cid != tc
                    && stores
                        .state
                        .client(cid)
                        .is_some_and(|c| c.session.is_some())
            } else {
                cid == tc
            }
        })
        .collect()
}

fn detach_victim_clients(
    stores: &mut crate::stores::Stores,
    victims: Vec<ClientId>,
    exec_cmd: Option<&[u8]>,
    reason: ClientExitReason,
    checked_shells: &[(Vec<u8>, Vec<u8>)],
) {
    for victim in victims {
        let exec = exec_cmd.map(|command| RequestKind::ExecClient {
            client: victim,
            command: command.to_vec(),
            shell: resolve_victim_shell(stores, victim, checked_shells),
        });
        let _ = crate::clients::mark_client_detaching(stores, victim, reason, exec);
    }
}

fn exec_switch_client(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(tc) = ctx.target_client() else {
        return CommandResult::Error(b"no current client".to_vec());
    };
    let target = match resolve_session_or_pane_target(ctx, true) {
        Ok(fs) => fs,
        Err(err) => return err,
    };
    if ctx.has_flag(b'r')
        && let Err(err) = check_switch_readonly_allowed(ctx, tc)
    {
        return err;
    }
    let order = SortOrder::parse(ctx.flag_value(b'O'));
    let valid_sort = order != SortOrder::End || !ctx.has_flag(b'O');
    if let Some(table) = ctx.flag_value(b'T').map(<[u8]>::to_vec) {
        if ctx.has_flag(b'r') {
            apply_switch_readonly_toggle(ctx, tc);
        }
        return switch_key_table(ctx, tc, &table);
    }
    if !valid_sort {
        if ctx.has_flag(b'r') {
            apply_switch_readonly_toggle(ctx, tc);
        }
        return CommandResult::Error(b"invalid sort order".to_vec());
    }
    let reversed = ctx.has_flag(b'r');
    let nav = if ctx.has_flag(b'n') {
        SwitchNav::Next
    } else if ctx.has_flag(b'p') {
        SwitchNav::Previous
    } else if ctx.has_flag(b'l') {
        SwitchNav::Last
    } else {
        SwitchNav::Target
    };

    let sid = match resolve_switch_destination(ctx, tc, &target, order, reversed, nav) {
        Ok(id) => id,
        Err(err) => {
            if ctx.has_flag(b'r') {
                apply_switch_readonly_toggle(ctx, tc);
            }
            return err;
        }
    };
    let zoom = if ctx.has_flag(b'Z') {
        ZoomPolicy::Preserve
    } else {
        ZoomPolicy::Unzoom
    };
    if let Err(err) = check_switch_client_room(ctx, tc, sid, &target, nav, zoom) {
        return err;
    }
    if ctx.has_flag(b'r') {
        apply_switch_readonly_toggle(ctx, tc);
    }
    if nav == SwitchNav::Target
        && let Err(err) = select_destination(ctx, sid, &target, zoom)
    {
        return err;
    }
    finish_switch_client(ctx, tc, sid)
}

fn check_switch_client_room(
    ctx: &CommandContext<'_>,
    tc: ClientId,
    sid: SessionId,
    target: &FindState,
    nav: SwitchNav,
    zoom: ZoomPolicy,
) -> Result<(), CommandResult> {
    let (select_room, unzoomed) = if nav == SwitchNav::Target {
        destination_select_room(ctx, sid, target, zoom)
    } else {
        (0, None)
    };
    let dest_window = if nav == SwitchNav::Target {
        target
            .link
            .and_then(|link| ctx.state().window_link(sid, link.index).map(|wl| wl.window))
    } else {
        None
    };
    let readonly = if ctx.has_flag(b'r') {
        ReadonlyFlagChange::Toggle
    } else {
        ReadonlyFlagChange::Keep
    };
    let dest_flags = preview_attach_client_flags(ctx.stores(), tc, None, readonly);
    let plan = AttachRoomPlan {
        client: tc,
        dest: sid,
        dest_flags,
        detached_others: &[],
        dest_window_override: dest_window,
        unzoomed_window: unzoomed,
        detach_timing: AttachDetachTiming::RemoveBeforeFlush,
    };
    let needed = select_room.saturating_add(session_attach_ordinary_room(ctx.stores(), &plan));
    if !ctx.has_output_room(needed) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SwitchNav {
    Next,
    Previous,
    Last,
    Target,
}

fn check_switch_readonly_allowed(
    ctx: &CommandContext<'_>,
    tc: ClientId,
) -> Result<(), CommandResult> {
    let tc_readonly = ctx
        .stores()
        .client_store
        .get(tc)
        .is_some_and(|c| c.flags.contains(ClientFlags::READONLY));
    if tc_readonly {
        let caller_owner = ctx
            .client()
            .is_none_or(|cid| is_client_server_owner(ctx.stores(), cid));
        if !caller_owner {
            return Err(CommandResult::Error(b"client is read-only".to_vec()));
        }
    }
    Ok(())
}

fn apply_switch_readonly_toggle(ctx: &mut CommandContext<'_>, tc: ClientId) {
    if let Some(cs) = ctx.stores_mut().client_store.get_mut(tc) {
        if cs.flags.contains(ClientFlags::READONLY) {
            cs.flags.remove(ClientFlags::READONLY);
            cs.flags.remove(ClientFlags::IGNORESIZE);
        } else {
            cs.flags.insert(ClientFlags::READONLY);
            cs.flags.insert(ClientFlags::IGNORESIZE);
        }
    }
}

fn switch_key_table(ctx: &mut CommandContext<'_>, tc: ClientId, table: &[u8]) -> CommandResult {
    let table_c = c_string_prefix(table);
    if !ctx.keys().has_table(table_c) {
        let mut msg = Vec::with_capacity(b"table  doesn't exist".len() + table_c.len());
        msg.extend_from_slice(b"table ");
        msg.extend_from_slice(table_c);
        msg.extend_from_slice(b" doesn't exist");
        return CommandResult::Error(msg);
    }
    if let Err(err) = ctx.modes_mut().switch_client_key_table(tc, table_c) {
        return CommandResult::Error(err);
    }
    CommandResult::Done
}

fn resolve_switch_destination(
    ctx: &CommandContext<'_>,
    tc: ClientId,
    target: &FindState,
    order: SortOrder,
    reversed: bool,
    nav: SwitchNav,
) -> Result<SessionId, CommandResult> {
    match nav {
        SwitchNav::Next | SwitchNav::Previous => {
            let err_msg: &[u8] = if nav == SwitchNav::Next {
                b"can't find next session"
            } else {
                b"can't find previous session"
            };
            let current = ctx
                .state()
                .client(tc)
                .and_then(|c| c.session)
                .ok_or_else(|| CommandResult::Error(err_msg.to_vec()))?;
            let mut sessions = Vec::new();
            ctx.state().collect_sessions(&mut sessions);
            sort_sessions(ctx.stores(), &mut sessions, order, reversed);
            let pos = sessions
                .iter()
                .position(|&sid| sid == current)
                .ok_or_else(|| CommandResult::Error(err_msg.to_vec()))?;
            let next_pos = if nav == SwitchNav::Previous {
                if pos == 0 {
                    sessions.len() - 1
                } else {
                    pos - 1
                }
            } else if pos + 1 >= sessions.len() {
                0
            } else {
                pos + 1
            };
            Ok(sessions[next_pos])
        }
        SwitchNav::Last => ctx
            .client_meta(tc)
            .and_then(|m| m.last_session)
            .filter(|&sid| ctx.state().session(sid).is_some())
            .ok_or_else(|| CommandResult::Error(b"can't find last session".to_vec())),
        SwitchNav::Target => target
            .session
            .ok_or_else(|| CommandResult::Error(b"can't find session".to_vec())),
    }
}

fn finish_switch_client(
    ctx: &mut CommandContext<'_>,
    tc: ClientId,
    sid: SessionId,
) -> CommandResult {
    let has_e = ctx.has_flag(b'E');
    let now_ms = ctx.now_ms();
    let (stores, output, next_req) = ctx.client_parts();

    let old_session = stores.state.client(tc).and_then(|c| c.session);
    if !has_e {
        let tc_env = stores
            .client_store
            .get(tc)
            .map(|cs| cs.environment.clone())
            .unwrap_or_default();
        update_session_environment(stores, sid, &tc_env);
    }
    if stores.state.attach_client(tc, sid, now_ms).is_err() {
        return CommandResult::Error(b"can't find session".to_vec());
    }
    if old_session != Some(sid)
        && let Some(meta) = stores.client_meta_mut(tc)
    {
        meta.last_session = old_session;
    }
    let key_table = default_key_table(stores, Some(sid));
    let is_terminal = stores
        .client_meta(tc)
        .is_some_and(|m| m.kind == ClientKind::Terminal);
    if let Some(cs) = stores.client_store.get_mut(tc) {
        cs.flags.insert(ClientFlags::ATTACHED);
        cs.flags.insert(ClientFlags::FOCUSED);
        if is_terminal {
            cs.tty_started = true;
        }
    }
    stores
        .modes
        .reset_client_key_table(tc, &key_table, now_ms, &mut stores.deadlines);
    let _ = stores.keys.ensure_empty_table(&key_table).ok();
    drop(stores.state.touch_session_activity(sid, now_ms));
    update_latest_for_client(stores, tc);
    recalculate_sizes_now(stores, output, next_req, false);
    update_client_offset(stores, tc);
    stores.start_status_timer(tc, now_ms);
    stores.mark_status_client(tc);
    sweep_destroy_unattached(stores, output, next_req);
    CommandResult::Done
}

fn client_raw_default_shell(stores: &crate::stores::Stores, client: ClientId) -> &[u8] {
    let node = match stores.state.client(client).and_then(|c| c.session) {
        Some(sid) => Node::Session(OptSessionId(sid.raw())),
        None => Node::GlobalSession,
    };
    option_string(stores, node, b"default-shell").unwrap_or(b"")
}

fn resolve_victim_shell(
    stores: &crate::stores::Stores,
    client: ClientId,
    checked_shells: &[(Vec<u8>, Vec<u8>)],
) -> Vec<u8> {
    let raw = client_raw_default_shell(stores, client);
    let Some(candidate) = spawn_shell_needs_check(stores.paths, raw) else {
        return FALLBACK_SHELL.to_vec();
    };
    checked_shells
        .iter()
        .find(|(path, _)| path == &candidate)
        .map_or_else(|| FALLBACK_SHELL.to_vec(), |(_, resolved)| resolved.clone())
}

fn exec_refresh_client(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(tc) = ctx.target_client() else {
        return CommandResult::Error(b"no current client".to_vec());
    };
    if let Some(direction) = parse_pan_direction(ctx) {
        let adjust = if let Some(raw) = ctx.positional_text(0) {
            match validate_pan_adjustment(&raw) {
                Ok(n) => n,
                Err(err) => return CommandResult::Error(err),
            }
        } else {
            1
        };
        let (stores, output, next_req) = ctx.client_parts();
        if pan_client(stores, tc, direction, adjust) {
            stores.mark_status_client(tc);
            emit_request(
                output,
                next_req,
                RequestKind::RedrawClient {
                    client: tc,
                    scope: RedrawScope::All,
                },
            );
        }
        return CommandResult::Done;
    }
    if ctx.has_flag(b'l') {
        let (_, output, next_req) = ctx.client_parts();
        emit_request(output, next_req, RequestKind::QueryClipboard { client: tc });
        return CommandResult::Done;
    }
    if let Some(val) = ctx.flag_value(b'F').map(<[u8]>::to_vec)
        && let Some(cs) = ctx.stores_mut().client_store.get_mut(tc)
    {
        apply_client_flags(cs, &val);
    }
    if let Some(val) = ctx.flag_value(b'f').map(<[u8]>::to_vec)
        && let Some(cs) = ctx.stores_mut().client_store.get_mut(tc)
    {
        apply_client_flags(cs, &val);
    }
    if ctx.has_flag(b'r') {
        return refresh_client_report(ctx, tc);
    }
    if ctx.has_flag(b'A') {
        return refresh_client_pane_states(ctx, tc);
    }
    if ctx.has_flag(b'B') {
        return refresh_client_subscriptions(ctx, tc);
    }
    if ctx.has_flag(b'C') {
        return refresh_client_control_size(ctx, tc);
    }
    let scope = if ctx.has_flag(b'S') {
        RedrawScope::Status
    } else {
        RedrawScope::All
    };
    let (stores, output, next_req) = ctx.client_parts();
    if let Some(cs) = stores.client_store.get_mut(tc) {
        cs.flags.insert(ClientFlags::STATUSFORCE);
    }
    stores.mark_status_client(tc);
    emit_request(
        output,
        next_req,
        RequestKind::RedrawClient { client: tc, scope },
    );
    CommandResult::Done
}

fn parse_pan_direction(ctx: &CommandContext<'_>) -> Option<PanDirection> {
    if ctx.has_flag(b'c') {
        Some(PanDirection::Center)
    } else if ctx.has_flag(b'L') {
        Some(PanDirection::Left)
    } else if ctx.has_flag(b'R') {
        Some(PanDirection::Right)
    } else if ctx.has_flag(b'U') {
        Some(PanDirection::Up)
    } else if ctx.has_flag(b'D') {
        Some(PanDirection::Down)
    } else {
        None
    }
}

fn refresh_client_report(ctx: &mut CommandContext<'_>, tc: ClientId) -> CommandResult {
    let values: Vec<Vec<u8>> = ctx.flag_values(b'r').to_vec();
    let (stores, output, next_req) = ctx.client_parts();
    for raw in &values {
        let slice = c_string_prefix(raw);
        let Some(rest) = slice.strip_prefix(b"%") else {
            continue;
        };
        let Some(colon) = rest.iter().position(|&b| b == b':') else {
            continue;
        };
        let Some(pane_num) = parse_u32_exact(&rest[..colon]) else {
            continue;
        };
        let pane = PaneId::new(pane_num);
        if stores.state.pane(pane).is_none() {
            continue;
        }
        let report = rest[colon + 1..].to_vec();
        emit_request(
            output,
            next_req,
            RequestKind::ReportPaneColours {
                client: tc,
                pane,
                report,
            },
        );
    }
    CommandResult::Done
}

fn validate_pan_adjustment(raw: &[u8]) -> Result<u32, Vec<u8>> {
    let text = std::str::from_utf8(raw).map_err(|_| b"adjustment invalid".to_vec())?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(b"adjustment invalid".to_vec());
    }
    let parsed = trimmed
        .parse::<i64>()
        .map_err(|_| b"adjustment invalid".to_vec())?;
    if parsed < 1 {
        return Err(b"adjustment too small".to_vec());
    }
    if parsed > i64::from(i32::MAX) {
        return Err(b"adjustment too large".to_vec());
    }
    u32::try_from(parsed).map_err(|_| b"adjustment too large".to_vec())
}

fn ensure_control_client(ctx: &CommandContext<'_>, tc: ClientId) -> Result<(), CommandResult> {
    let is_control = ctx
        .stores()
        .client_store
        .get(tc)
        .is_some_and(|c| c.flags.contains(ClientFlags::CONTROL));
    if !is_control {
        return Err(CommandResult::Error(b"not a control client".to_vec()));
    }
    Ok(())
}

fn refresh_client_pane_states(ctx: &mut CommandContext<'_>, tc: ClientId) -> CommandResult {
    if let Err(err) = ensure_control_client(ctx, tc) {
        return err;
    }
    let values: Vec<Vec<u8>> = ctx.flag_values(b'A').to_vec();
    let (stores, output, next_req) = ctx.client_parts();
    for raw in &values {
        if let Err(err) = apply_pane_state_spec(stores, output, next_req, tc, raw) {
            return err;
        }
    }
    CommandResult::Done
}

fn parse_pane_state_spec(raw: &[u8]) -> Option<(PaneId, &[u8])> {
    let rest = raw.strip_prefix(b"%")?;
    let colon = rest.iter().position(|&b| b == b':')?;
    let pane_num = parse_u32_exact(&rest[..colon])?;
    Some((PaneId::new(pane_num), &rest[colon + 1..]))
}

fn apply_pane_state_spec(
    stores: &mut crate::stores::Stores,
    output: &mut crate::io::Output,
    next_req: &mut u64,
    tc: ClientId,
    raw: &[u8],
) -> Result<(), CommandResult> {
    let Some((pane, action)) = parse_pane_state_spec(raw) else {
        return Ok(());
    };
    if stores.state.pane(pane).is_none() {
        return Ok(());
    }
    let Some(cs) = stores.client_store.get_mut(tc) else {
        return Ok(());
    };
    match action {
        b"on" => {
            if let Some(entry) = cs.pane_state_mut(pane) {
                entry.off = false;
                if !entry.paused {
                    cs.remove_pane_state(pane);
                }
            }
        }
        b"off" => match cs.ensure_pane_state(pane) {
            Ok(entry) => entry.off = true,
            Err(diff) => {
                output.push_difference(Difference::new(diff));
                return Err(CommandResult::Error(
                    b"limit reached for control pane states".to_vec(),
                ));
            }
        },
        b"pause" => match cs.ensure_pane_state(pane) {
            Ok(entry) => {
                if !entry.paused {
                    entry.paused = true;
                    let note = Notification::Pause {
                        pane: CtrlPaneId::new(pane.raw()),
                    };
                    deliver_control_notification(stores, output, next_req, tc, &note);
                }
            }
            Err(diff) => {
                output.push_difference(Difference::new(diff));
                return Err(CommandResult::Error(
                    b"limit reached for control pane states".to_vec(),
                ));
            }
        },
        b"continue" => {
            let was_paused = cs.pane_state_mut(pane).is_some_and(|entry| {
                let prev = entry.paused;
                entry.paused = false;
                prev
            });
            if cs
                .pane_state(pane)
                .is_some_and(|entry| !entry.off && !entry.paused)
            {
                cs.remove_pane_state(pane);
            }
            if was_paused {
                let note = Notification::Continue {
                    pane: CtrlPaneId::new(pane.raw()),
                };
                deliver_control_notification(stores, output, next_req, tc, &note);
            }
        }
        _ => {}
    }
    Ok(())
}

fn refresh_client_subscriptions(ctx: &mut CommandContext<'_>, tc: ClientId) -> CommandResult {
    if let Err(err) = ensure_control_client(ctx, tc) {
        return err;
    }
    let values: Vec<Vec<u8>> = ctx.flag_values(b'B').to_vec();
    let now_ms = ctx.now_ms();
    let (stores, output, _) = ctx.client_parts();
    for raw in &values {
        if let Err(message) = update_subscription(stores, tc, raw, now_ms, output) {
            return CommandResult::Error(message);
        }
    }
    CommandResult::Done
}

fn refresh_client_control_size(ctx: &mut CommandContext<'_>, tc: ClientId) -> CommandResult {
    if let Err(err) = ensure_control_client(ctx, tc) {
        return err;
    }
    let Some(size) = ctx.flag_value(b'C').map(<[u8]>::to_vec) else {
        return CommandResult::Error(b"bad size argument".to_vec());
    };
    if let Some((wid, parsed)) = parse_control_window_size_prefix(&size) {
        if let Some((x, y)) = parsed {
            if !ctx.stores().fits_grid(x, y)
                || !(WINDOW_SIZE_MIN..=WINDOW_SIZE_MAX).contains(&x)
                || !(WINDOW_SIZE_MIN..=WINDOW_SIZE_MAX).contains(&y)
            {
                return CommandResult::Error(b"size too small or too big".to_vec());
            }
            let (stores, output, next_req) = ctx.client_parts();
            if let Some(cs) = stores.client_store.get_mut(tc) {
                if let Err(diff) = cs.set_window_size(wid, x, y) {
                    output.push_difference(Difference::new(diff));
                    return CommandResult::Error(
                        b"limit reached for control window sizes".to_vec(),
                    );
                }
                cs.flags.insert(ClientFlags::WINDOWSIZECHANGED);
            }
            recalculate_sizes_now(stores, output, next_req, true);
            return CommandResult::Done;
        }
        let (stores, output, next_req) = ctx.client_parts();
        if let Some(cs) = stores.client_store.get_mut(tc) {
            cs.clear_window_size(wid);
        }
        recalculate_sizes_now(stores, output, next_req, true);
        return CommandResult::Done;
    }
    let Some((x, y)) = parse_wxh_prefix(&size, b',').or_else(|| parse_wxh_prefix(&size, b'x'))
    else {
        return CommandResult::Error(b"bad size argument".to_vec());
    };
    if !ctx.stores().fits_grid(x, y)
        || !(WINDOW_SIZE_MIN..=WINDOW_SIZE_MAX).contains(&x)
        || !(WINDOW_SIZE_MIN..=WINDOW_SIZE_MAX).contains(&y)
    {
        return CommandResult::Error(b"size too small or too big".to_vec());
    }
    let (stores, output, next_req) = ctx.client_parts();
    if let Some(meta) = stores.client_meta_mut(tc) {
        meta.width = x;
        meta.height = y;
    }
    if let Some(cs) = stores.client_store.get_mut(tc) {
        cs.flags.insert(ClientFlags::SIZECHANGED);
    }
    recalculate_sizes_now(stores, output, next_req, true);
    CommandResult::Done
}

fn collect_attached_clients(ctx: &CommandContext<'_>) -> Vec<ClientId> {
    let mut clients = Vec::new();
    ctx.state().collect_clients(&mut clients);
    clients.retain(|&cid| {
        ctx.stores().client_store.get(cid).is_some_and(|cs| {
            cs.flags.contains(ClientFlags::ATTACHED)
                && !cs.flags.intersects(ClientFlags::UNATTACHED_FLAGS)
        })
    });
    clients
}

fn exec_list_clients(ctx: &mut CommandContext<'_>) -> CommandResult {
    let filter_session = if ctx.has_flag(b't') {
        ctx.target().session
    } else {
        None
    };
    let template = ctx
        .flag_value(b'F')
        .map_or_else(|| LIST_CLIENTS_TEMPLATE.to_vec(), <[u8]>::to_vec);
    let filter = ctx.flag_value(b'f').map(<[u8]>::to_vec);
    let order = SortOrder::parse(ctx.flag_value(b'O'));
    if order == SortOrder::End && ctx.has_flag(b'O') {
        return CommandResult::Error(b"invalid sort order".to_vec());
    }
    let reversed = ctx.has_flag(b'r');
    let mut clients = collect_attached_clients(ctx);
    sort_clients(ctx.stores(), &mut clients, order, reversed);
    let mut missing_queries: Vec<PaneFactQuery> = Vec::new();
    for (line_no, cid) in clients.into_iter().enumerate() {
        let Some(session) = ctx.state().client(cid).and_then(|c| c.session) else {
            continue;
        };
        if filter_session.is_some_and(|want| want != session) {
            continue;
        }
        let target = FormatTarget::from_defaults(ctx.state(), Some(session), None, None)
            .with_client(Some(cid))
            .with_line(Some(u32::try_from(line_no).unwrap_or(u32::MAX)));
        if let Some(expr) = filter.as_deref() {
            let expanded = match ctx.expand_format(expr, target) {
                Ok(val) => val,
                Err(ExpandError::NeedFacts(queries)) => {
                    merge_needed_queries(&mut missing_queries, queries);
                    continue;
                }
                Err(err) => return expand_error_result(err),
            };
            if !format_true(&expanded) {
                continue;
            }
        }
        let line = match ctx.expand_format(&template, target) {
            Ok(val) => val,
            Err(ExpandError::NeedFacts(queries)) => {
                merge_needed_queries(&mut missing_queries, queries);
                continue;
            }
            Err(err) => return expand_error_result(err),
        };
        if missing_queries.is_empty() {
            ctx.print_line(line);
        }
    }
    if !missing_queries.is_empty() {
        return CommandResult::NeedFacts {
            queries: missing_queries,
            resume: None,
            trace: Vec::new(),
        };
    }
    CommandResult::Done
}

pub(crate) fn suspend_client(
    stores: &mut crate::stores::Stores,
    output: &mut crate::io::Output,
    next_req: &mut u64,
    client: ClientId,
) -> bool {
    let eligible = stores
        .state
        .client(client)
        .is_some_and(|c| c.session.is_some())
        && stores
            .client_store
            .get(client)
            .is_some_and(|c| !c.flags.intersects(ClientFlags::UNATTACHED_FLAGS));
    if !eligible {
        return false;
    }
    if let Some(cs) = stores.client_store.get_mut(client) {
        cs.flags.insert(ClientFlags::SUSPENDED);
    }
    emit_request(output, next_req, RequestKind::SuspendClient { client });
    recalculate_sizes_now(stores, output, next_req, false);
    true
}

fn exec_suspend_client(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(tc) = ctx.target_client() else {
        return CommandResult::Error(b"no current client".to_vec());
    };
    let (stores, output, next_req) = ctx.client_parts();
    let _ = suspend_client(stores, output, next_req, tc);
    CommandResult::Done
}

fn lock_one_client(
    stores: &mut crate::stores::Stores,
    output: &mut crate::io::Output,
    next_req: &mut u64,
    cid: ClientId,
) -> bool {
    let Some(sid) = stores.state.client(cid).and_then(|c| c.session) else {
        return false;
    };
    let eligible = stores.client_store.get(cid).is_some_and(|c| {
        !c.flags.contains(ClientFlags::CONTROL)
            && !c.flags.intersects(ClientFlags::UNATTACHED_FLAGS)
    });
    if !eligible {
        return false;
    }
    let Some(cmd) = option_string(
        stores,
        Node::Session(OptSessionId(sid.raw())),
        b"lock-command",
    ) else {
        return false;
    };
    if cmd.is_empty() || cmd.len().saturating_add(1) > LOCK_COMMAND_BYTES_MAX {
        return false;
    }
    let cmd_bytes = cmd.to_vec();
    if let Some(cs) = stores.client_store.get_mut(cid) {
        cs.flags.insert(ClientFlags::SUSPENDED);
    }
    emit_request(
        output,
        next_req,
        RequestKind::LockClient {
            client: cid,
            command: cmd_bytes,
        },
    );
    true
}

fn exec_lock_client(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(tc) = ctx.target_client() else {
        return CommandResult::Error(b"no current client".to_vec());
    };
    let (stores, output, next_req) = ctx.client_parts();
    if lock_one_client(stores, output, next_req, tc) {
        recalculate_sizes_now(stores, output, next_req, false);
    }
    CommandResult::Done
}

fn exec_lock_session(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(sid) = ctx.target().session else {
        return CommandResult::Error(b"can't find session".to_vec());
    };
    let (stores, output, next_req) = ctx.client_parts();
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let mut locked = false;
    for cid in clients {
        if stores.state.client(cid).and_then(|c| c.session) == Some(sid)
            && lock_one_client(stores, output, next_req, cid)
        {
            locked = true;
        }
    }
    if locked {
        recalculate_sizes_now(stores, output, next_req, false);
    }
    CommandResult::Done
}

fn exec_lock_server(ctx: &mut CommandContext<'_>) -> CommandResult {
    let (stores, output, next_req) = ctx.client_parts();
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let mut locked = false;
    for cid in clients {
        if lock_one_client(stores, output, next_req, cid) {
            locked = true;
        }
    }
    if locked {
        recalculate_sizes_now(stores, output, next_req, false);
    }
    CommandResult::Done
}

fn exec_kill_server(ctx: &mut CommandContext<'_>) -> CommandResult {
    let (stores, output, next_req) = ctx.client_parts();
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for cid in clients {
        let suspended = stores
            .client_store
            .get(cid)
            .is_some_and(|c| c.flags.contains(ClientFlags::SUSPENDED));
        let reason = if suspended {
            ClientExitReason::LostServer
        } else {
            ClientExitReason::ServerExited
        };
        crate::clients::end_client_now(stores, output, next_req, cid, reason);
    }
    let mut sessions = Vec::new();
    stores.state.collect_sessions(&mut sessions);
    let mut closed = Vec::new();
    for sid in sessions {
        closed.clear();
        if stores.state.kill_session(sid, &mut closed).is_ok() {
            for &pane in &closed {
                emit_request(output, next_req, RequestKind::ClosePane { pane });
            }
        }
    }
    emit_request(output, next_req, RequestKind::StopServer);
    ctx.mark_stop_server();
    CommandResult::Done
}

fn exec_start_server(_ctx: &mut CommandContext<'_>) -> CommandResult {
    CommandResult::Done
}

#[derive(Clone, Copy)]
struct ServerAccessFlags {
    add: bool,
    deny: bool,
    readonly: bool,
    write: bool,
}

fn exec_server_access(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.has_flag(b'l') {
        let entries = ctx.stores().client_store.acl.listed_entries();
        if entries.is_empty() {
            return CommandResult::Done;
        }
        let queries: Vec<AccountIdQuery> = entries.iter().map(|&(query, _)| query).collect();
        return CommandResult::Wait {
            request: RequestKind::LookupAccountNames { queries },
            on_complete: Box::new(move |ctx, outcome| {
                finish_server_access_list(ctx, outcome, &entries)
            }),
        };
    }
    let Some(raw_arg) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"missing user or group argument".to_vec());
    };
    let fmt_target =
        FormatTarget::from_find_state(ctx.state(), &FindState::empty(), ctx.target_client());
    let arg = match ctx.expand_format(&raw_arg, fmt_target) {
        Ok(expanded) => expanded,
        Err(err) => return expand_error_result(err),
    };
    let kind = if ctx.has_flag(b'g') {
        AccountKind::Group
    } else {
        AccountKind::User
    };
    let flags = ServerAccessFlags {
        add: ctx.has_flag(b'a'),
        deny: ctx.has_flag(b'd'),
        readonly: ctx.has_flag(b'r'),
        write: ctx.has_flag(b'w'),
    };
    let lookup_name = c_string_prefix(&arg).to_vec();
    CommandResult::Wait {
        request: RequestKind::LookupAccount {
            kind,
            name: lookup_name.clone(),
        },
        on_complete: Box::new(move |ctx, outcome| {
            finish_server_access(ctx, outcome, kind, &lookup_name, flags)
        }),
    }
}

fn finish_server_access_list(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    entries: &[(AccountIdQuery, AclAccess)],
) -> CommandResult {
    let names = match outcome {
        CompletionOutcome::Failed { reason } => return CommandResult::Error(reason.to_vec()),
        CompletionOutcome::AccountNamesResolved { names } => *names,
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
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            return CommandResult::Error(b"unexpected completion for account name lookup".to_vec());
        }
    };
    if names.len() != entries.len() {
        return CommandResult::Error(b"account name count mismatch".to_vec());
    }
    for name_opt in names {
        if let Some(raw) = name_opt
            && raw.len() > ACCOUNT_NAME_BYTES_MAX
        {
            return CommandResult::Error(
                format!("account name too long (max {ACCOUNT_NAME_BYTES_MAX} bytes)").into_bytes(),
            );
        }
    }
    for (&(query, access), name_opt) in entries.iter().zip(names.iter()) {
        let name = name_opt
            .map(c_string_prefix)
            .filter(|slice| !slice.is_empty())
            .unwrap_or(b"unknown");
        let kind_char = match query.kind {
            AccountKind::User => b'U',
            AccountKind::Group => b'G',
        };
        let access_char = match access {
            AclAccess::ReadOnly => b'R',
            AclAccess::Write => b'W',
        };
        let mut line = Vec::with_capacity(name.len() + 6);
        line.extend_from_slice(name);
        line.extend_from_slice(b" (");
        line.push(kind_char);
        line.push(b',');
        line.push(access_char);
        line.push(b')');
        ctx.print_line(line);
    }
    CommandResult::Done
}

fn decode_resolved_account(
    outcome: &CompletionOutcome<'_>,
    type_label: &[u8],
    arg: &[u8],
) -> Result<(u32, Vec<u8>), CommandResult> {
    let resolved = match outcome {
        CompletionOutcome::Failed { reason } => return Err(CommandResult::Error(reason.to_vec())),
        CompletionOutcome::AccountResolved { account: None } => {
            let mut msg = Vec::with_capacity(b"unknown : ".len() + type_label.len() + arg.len());
            msg.extend_from_slice(b"unknown ");
            msg.extend_from_slice(type_label);
            msg.extend_from_slice(b": ");
            msg.extend_from_slice(arg);
            return Err(CommandResult::Error(msg));
        }
        CompletionOutcome::AccountResolved {
            account: Some(account),
        } => *account,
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
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            return Err(CommandResult::Error(
                b"unexpected completion for account lookup".to_vec(),
            ));
        }
    };
    if resolved.name.len() > ACCOUNT_NAME_BYTES_MAX {
        return Err(CommandResult::Error(
            format!("account name too long (max {ACCOUNT_NAME_BYTES_MAX} bytes)").into_bytes(),
        ));
    }
    Ok((resolved.id, c_string_prefix(resolved.name).to_vec()))
}

fn finish_server_access(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    kind: AccountKind,
    arg: &[u8],
    flags: ServerAccessFlags,
) -> CommandResult {
    let type_label: &[u8] = match kind {
        AccountKind::User => b"user",
        AccountKind::Group => b"group",
    };
    let (id, name) = match decode_resolved_account(outcome, type_label, arg) {
        Ok(vals) => vals,
        Err(result) => return result,
    };
    if kind == AccountKind::User && (id == 0 || Some(id) == ctx.stores().host_info.uid) {
        let mut msg =
            Vec::with_capacity(name.len() + b" owns the server, can't change access".len());
        msg.extend_from_slice(&name);
        msg.extend_from_slice(b" owns the server, can't change access");
        return CommandResult::Error(msg);
    }
    if flags.add && flags.deny {
        return CommandResult::Error(b"-a and -d cannot be used together".to_vec());
    }
    if flags.write && flags.readonly {
        return CommandResult::Error(b"-r and -w cannot be used together".to_vec());
    }
    apply_server_access_mutation(ctx, kind, type_label, id, &name, flags)
}

fn apply_server_access_mutation(
    ctx: &mut CommandContext<'_>,
    kind: AccountKind,
    type_label: &[u8],
    id: u32,
    name: &[u8],
    flags: ServerAccessFlags,
) -> CommandResult {
    if flags.deny {
        if !ctx.stores().client_store.acl.contains(kind, id) {
            return CommandResult::Error(format_acl_target_error(type_label, name, b" not found"));
        }
        ctx.stores_mut().client_store.acl.deny(kind, id);
        apply_server_acl_update(ctx.stores_mut());
        return CommandResult::Done;
    }
    if flags.add {
        if ctx.stores().client_store.acl.contains(kind, id) {
            return CommandResult::Error(format_acl_target_error(
                type_label,
                name,
                b" is already added",
            ));
        }
        if let Err(diff) = ctx.stores_mut().client_store.acl.allow(kind, id) {
            ctx.record_difference(diff);
            return CommandResult::Error(b"limit reached for server ACL entries".to_vec());
        }
    } else if (flags.readonly || flags.write)
        && !ctx.stores().client_store.acl.contains(kind, id)
        && let Err(diff) = ctx.stores_mut().client_store.acl.allow(kind, id)
    {
        ctx.record_difference(diff);
        return CommandResult::Error(b"limit reached for server ACL entries".to_vec());
    }
    let next_access = if flags.write {
        Some(AclAccess::Write)
    } else if flags.readonly {
        Some(AclAccess::ReadOnly)
    } else {
        None
    };
    if let Some(access) = next_access {
        if !ctx
            .stores_mut()
            .client_store
            .acl
            .set_access(kind, id, access)
        {
            return CommandResult::Error(format_acl_target_error(type_label, name, b" not found"));
        }
        apply_server_acl_update(ctx.stores_mut());
    }
    CommandResult::Done
}

fn format_acl_target_error(type_label: &[u8], name: &[u8], suffix: &[u8]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(type_label.len() + 1 + name.len() + suffix.len());
    msg.extend_from_slice(type_label);
    msg.push(b' ');
    msg.extend_from_slice(name);
    msg.extend_from_slice(suffix);
    msg
}

fn split_report_lines(text: &[u8]) -> Vec<Vec<u8>> {
    if text.is_empty() {
        return Vec::new();
    }
    let body = text.strip_suffix(b"\n").unwrap_or(text);
    body.split(|&b| b == b'\n').map(<[u8]>::to_vec).collect()
}

fn wait_show_messages_jobs(prefix_lines: Vec<Vec<u8>>) -> CommandResult {
    CommandResult::Wait {
        request: RequestKind::QueryJobs,
        on_complete: Box::new(move |ctx, outcome| match outcome {
            CompletionOutcome::Failed { reason } => CommandResult::Error(reason.to_vec()),
            CompletionOutcome::JobsReport { text } => {
                if text.len() > HOST_REPORT_BYTES_MAX {
                    return CommandResult::Error(
                        format!("jobs report too large (max {HOST_REPORT_BYTES_MAX} bytes)")
                            .into_bytes(),
                    );
                }
                let had_prefix = !prefix_lines.is_empty();
                for line in prefix_lines {
                    ctx.print_line(line);
                }
                let lines = split_report_lines(text);
                if !lines.is_empty() && had_prefix {
                    ctx.print_line(Vec::new());
                }
                for line in lines {
                    ctx.print_line(line);
                }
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
            | CompletionOutcome::PopupOpened
            | CompletionOutcome::TempFileCreated { .. }
            | CompletionOutcome::AccountResolved { .. }
            | CompletionOutcome::AccountNamesResolved { .. }
            | CompletionOutcome::TerminalsReport { .. }
            | CompletionOutcome::ExecutableChecked { .. } => {
                CommandResult::Error(b"unexpected completion for jobs report".to_vec())
            }
        }),
    }
}

fn wait_show_messages_terminals(target_client: Option<ClientId>, has_j: bool) -> CommandResult {
    CommandResult::Wait {
        request: RequestKind::QueryTerminals {
            client: target_client,
        },
        on_complete: Box::new(move |ctx, outcome| match outcome {
            CompletionOutcome::Failed { reason } => CommandResult::Error(reason.to_vec()),
            CompletionOutcome::TerminalsReport { text } => {
                if text.len() > HOST_REPORT_BYTES_MAX {
                    return CommandResult::Error(
                        format!("terminals report too large (max {HOST_REPORT_BYTES_MAX} bytes)")
                            .into_bytes(),
                    );
                }
                let lines = split_report_lines(text);
                if has_j {
                    wait_show_messages_jobs(lines)
                } else {
                    for line in lines {
                        ctx.print_line(line);
                    }
                    CommandResult::Done
                }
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
            | CompletionOutcome::PopupOpened
            | CompletionOutcome::TempFileCreated { .. }
            | CompletionOutcome::AccountResolved { .. }
            | CompletionOutcome::AccountNamesResolved { .. }
            | CompletionOutcome::JobsReport { .. }
            | CompletionOutcome::ExecutableChecked { .. } => {
                CommandResult::Error(b"unexpected completion for terminals report".to_vec())
            }
        }),
    }
}

fn exec_show_messages(ctx: &mut CommandContext<'_>) -> CommandResult {
    let has_t = ctx.has_flag(b'T');
    let has_j = ctx.has_flag(b'J');
    if has_t {
        let target_client = if ctx.has_flag(b't') {
            ctx.target_client()
        } else {
            None
        };
        return wait_show_messages_terminals(target_client, has_j);
    }
    if has_j {
        return wait_show_messages_jobs(Vec::new());
    }
    let rows: Vec<(u32, u64, Vec<u8>)> = ctx
        .stores()
        .client_store
        .messages_rev()
        .map(|entry| (entry.number, entry.time_ms / 1_000, entry.text.clone()))
        .collect();
    if rows.is_empty() {
        return CommandResult::Done;
    }
    let base_target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    for (number, time_secs, text) in rows {
        let extras = vec![
            (b"message_number".to_vec(), number.to_string().into_bytes()),
            (b"message_time".to_vec(), time_secs.to_string().into_bytes()),
            (b"message_text".to_vec(), text),
        ];
        let target = base_target.with_extra_formats(&extras);
        match ctx.expand_format(SHOW_MESSAGES_TEMPLATE, target) {
            Ok(line) => ctx.print_line(line),
            Err(err) => return expand_error_result(err),
        }
    }
    CommandResult::Done
}
