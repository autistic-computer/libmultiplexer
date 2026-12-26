use multiplexer_lang::{CommandKind, parse_strtonum};
use multiplexer_layout::{PANE_SIZE_MIN, WINDOW_SIZE_MAX};
use multiplexer_options::{
    Node, OptionValue, ScalarValue, SessionId as OptSessionId, WindowId as OptWindowId,
};
use multiplexer_state::{
    ClientId, DetachMode, LinkWindowSpec, NewSessionSpec, NewWindowSpec, PaneId, PriorClientTarget,
    SESSIONS_MAX, SessionId, StateError, WINDOW_INDEX_MAX, WindowId,
    environment::{self, SessionKey, Visibility},
    find::{FindFlags, FindState, FindType},
};
use multiplexer_text::glob;

use crate::{
    clients::{self, ClientFlags},
    commands::{
        detach_mode, expand_error_result, expand_error_result_with_resume, is_empty_pane_command,
        option_commands::with_checked_shell, prefixed, resolve_final_window_name,
        state_error_result,
    },
    context::{CommandContext, CommandResult, TargetResolveError, check_name_limit},
    expand::ExpandError,
    io::{
        ClientExitReason, ClientKind, CompletionOutcome, OUTPUT_REQUEST_LIMIT_MESSAGE,
        PaneStartMode, RequestKind,
    },
    names::{check_name, clean_name, default_window_name},
    stores::PaneMeta,
    table::CommandRegistration,
    upstream::TMUX_VERSION,
    variables::FormatTarget,
};

const DEFAULT_WINDOW_WIDTH: u32 = 80;
const DEFAULT_WINDOW_HEIGHT: u32 = 24;
const DIMENSION_MAX: i64 = 65_535;
const DEFAULT_SHELL: &[u8] = b"/bin/sh";
const DEFAULT_TERMINAL: &[u8] = b"tmux-256color";
const DEFAULT_PATH: &[u8] = b"/usr/bin:/bin";
const NEW_SESSION_TEMPLATE: &[u8] = b"#{session_name}:";
const NEW_WINDOW_TEMPLATE: &[u8] = b"#{session_name}:#{window_index}.#{pane_index}";

pub(crate) const QUIRK_LIMIT_NAME_BYTES: &str = "limit.state.name-bytes";
const QUIRK_NEW_WINDOW_FAILED_SPAWN_UNTOUCHED: &str = "server.new-window-failed-spawn-untouched";

const QUIRK_KILL_WINDOW_ALL_DOUBLE_LINK: &str = "server.kill-window-a-double-link-destroys";
const QUIRK_LINK_WINDOW_BREAKS_MARK: &str = "find.link-window-breaks-mark";
const QUIRK_MOVE_WINDOW_R_DOUBLE_LINK_HANG: &str = "server.move-window-r-double-link-hang";
const QUIRK_MOVE_WINDOW_R_CURW_IN_LASTW: &str = "server.move-window-r-curw-in-lastw";
const QUIRK_SWAP_WINDOW_BREAKS_TARGET_MARK: &str = "server.swap-window-breaks-target-mark";
const QUIRK_GROUP_CURRENT_REPLACEMENT_FAILED_SPAWN: &str =
    "server.group-current-replacement-failed-spawn";
const QUIRK_GROUP_REKEY_HISTORY_ALIAS_HANG: &str = "server.group-rekey-history-alias-hang";
const QUIRK_GROUP_NEW_SESSION_COLLISION: &str = "server.group-new-session-t-collision-desync";
const QUIRK_GROUP_MOVE_WINDOW_R_DESYNC: &str = "server.group-move-window-r-desync";
const QUIRK_GROUP_MOVE_WINDOW_B_SAME_GROUP: &str = "server.group-move-window-b-same-group-desync";
const QUIRK_GROUP_KILL_WINDOW_DIFF_BASE_INDEX: &str =
    "server.group-kill-window-diff-base-index-desync";
const QUIRK_GROUP_MOVE_WINDOW_IMPLICIT_RENUMBER: &str =
    "server.group-move-window-implicit-renumber-desync";
const QUIRK_NEW_WINDOW_K_RESURRECTS_MARK: &str = "server.new-window-k-resurrects-mark";
pub(crate) const QUIRK_SESSION_DESTROY_RB_ROOT_ORDER: &str = "server.session-destroy-rb-root-order";

pub(crate) const COMMANDS: &[CommandRegistration] = &[
    CommandRegistration {
        kind: CommandKind::NewSession,
        check_supported: None,
        handler: exec_new_session,
    },
    CommandRegistration {
        kind: CommandKind::NewWindow,
        check_supported: None,
        handler: exec_new_window,
    },
    CommandRegistration {
        kind: CommandKind::KillWindow,
        check_supported: None,
        handler: exec_kill_window,
    },
    CommandRegistration {
        kind: CommandKind::UnlinkWindow,
        check_supported: None,
        handler: exec_unlink_window,
    },
    CommandRegistration {
        kind: CommandKind::LinkWindow,
        check_supported: None,
        handler: exec_link_window,
    },
    CommandRegistration {
        kind: CommandKind::MoveWindow,
        check_supported: None,
        handler: exec_move_window,
    },
    CommandRegistration {
        kind: CommandKind::SwapWindow,
        check_supported: None,
        handler: exec_swap_window,
    },
    CommandRegistration {
        kind: CommandKind::SelectWindow,
        check_supported: None,
        handler: exec_select_window,
    },
    CommandRegistration {
        kind: CommandKind::NextWindow,
        check_supported: None,
        handler: exec_select_window,
    },
    CommandRegistration {
        kind: CommandKind::PreviousWindow,
        check_supported: None,
        handler: exec_select_window,
    },
    CommandRegistration {
        kind: CommandKind::LastWindow,
        check_supported: None,
        handler: exec_select_window,
    },
    CommandRegistration {
        kind: CommandKind::RenameWindow,
        check_supported: None,
        handler: exec_rename_window,
    },
    CommandRegistration {
        kind: CommandKind::RenameSession,
        check_supported: None,
        handler: exec_rename_session,
    },
    CommandRegistration {
        kind: CommandKind::KillSession,
        check_supported: None,
        handler: exec_kill_session,
    },
];

struct GroupJoinPlan {
    group_name: Vec<u8>,
    prefix: Vec<u8>,
    groupwith: Option<SessionId>,
    collision: bool,
}

struct PendingNewSession {
    session_id: SessionId,
    session_name: Vec<u8>,
    window_id: WindowId,
    window_name: Vec<u8>,
    explicit_window_name: bool,
    pane_id: PaneId,
    width: u32,
    height: u32,
    base_index: u32,
    session_cwd: Vec<u8>,
    start_command: Vec<Vec<u8>>,
    start_path: Option<Vec<u8>>,
    shell: Vec<u8>,
    session_default_size: Option<Vec<u8>>,
    session_env: environment::Environment,
    group_plan: Option<GroupJoinPlan>,
    detached: bool,
    client_flags_raw: Option<Vec<u8>>,
    print_template: Option<Vec<u8>>,
}

struct PendingNewWindow {
    session: SessionId,
    requested_index: Option<u32>,
    shuffle_anchor: Option<u32>,
    before: bool,
    wants_shuffle: bool,
    overwrite: bool,
    target_was_current_in_group: bool,
    would_mutate_on_fail: bool,
    window_id: WindowId,
    window_name: Vec<u8>,
    explicit_window_name: bool,
    pane_id: PaneId,
    width: u32,
    height: u32,
    detach: DetachMode,
    start_command: Vec<Vec<u8>>,
    start_path: Option<Vec<u8>>,
    shell: Vec<u8>,
    print_template: Option<Vec<u8>>,
}

#[derive(Clone, Copy)]
struct RelocateCommitSpec {
    src_session: SessionId,
    src_index: u32,
    dst_session: SessionId,
    dst_index: u32,
    overwrite: bool,
    detach: DetachMode,
    had_source_flag: bool,
    is_move: bool,
}

fn exec_new_session(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.has_flag(b't') && (!ctx.positionals().is_empty() || ctx.has_flag(b'n')) {
        return CommandResult::Error(b"command or window name given with target".to_vec());
    }
    let window_name =
        match expand_optional_session_name(ctx, b'n', "window", b"invalid window name: ") {
            Ok(name) => name,
            Err(result) => return result,
        };
    let session_name =
        match expand_optional_session_name(ctx, b's', "session", b"invalid session name: ") {
            Ok(name) => name,
            Err(result) => return result,
        };
    if ctx.has_flag(b'A') {
        let existing = match session_name.as_deref() {
            Some(name) => ctx.state().session_by_name(name),
            None => ctx.target().session,
        };
        if let Some(dest) = existing {
            return exec_new_session_attach(ctx, dest);
        }
    }
    if let Some(ref name) = session_name
        && ctx.state().session_by_name(name).is_some()
    {
        return CommandResult::Error(prefixed(b"duplicate session: ", name));
    }
    let group_plan = match resolve_group_target(ctx) {
        Ok(plan) => plan,
        Err(result) => return result,
    };
    exec_new_session_create(ctx, session_name, window_name, group_plan)
}

fn exec_new_session_create(
    ctx: &mut CommandContext<'_>,
    session_name: Option<Vec<u8>>,
    window_name: Option<Vec<u8>>,
    group_plan: Option<GroupJoinPlan>,
) -> CommandResult {
    let detached = ctx.has_flag(b'd') || ctx.client().is_none();
    if let Err(result) = check_new_session_attach_client(ctx, detached) {
        return result;
    }
    let print_template = match resolve_print_template(ctx, NEW_SESSION_TEMPLATE) {
        Ok(template) => template,
        Err(result) => return result,
    };
    let (session_cwd, pane_dir) = match resolve_new_session_dirs(ctx) {
        Ok(dirs) => dirs,
        Err(result) => return result,
    };
    let (width, height, session_default_size) = match parse_session_dimensions(ctx) {
        Ok(dims) => dims,
        Err(result) => return result,
    };
    let (width, height) = first_window_size(ctx, detached, width, height);
    if !ctx.stores().fits_grid(width, height) {
        return CommandResult::Error(b"terminal grid too large".to_vec());
    }
    if let Err(result) = check_new_session_capacities(ctx, group_plan.as_ref()) {
        return result;
    }
    let arguments = ctx.positional_texts();
    let spawn_args = resolve_spawn_arguments(ctx, None, arguments);
    let explicit_window_name = window_name.is_some();
    let final_window_name = match resolve_window_name_for(ctx, None, window_name, &spawn_args) {
        Ok(name) => name,
        Err(result) => return result,
    };
    let session_env = match build_new_session_env(ctx) {
        Ok(env) => env,
        Err(result) => return result,
    };
    if !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let (session_id, final_session_name) =
        match allocate_new_session_identity(ctx, session_name, group_plan.as_ref()) {
            Ok(pair) => pair,
            Err(result) => return result,
        };
    let (window_id, pane_id) = match allocate_window_and_pane_ids(ctx) {
        Ok(ids) => ids,
        Err(result) => return result,
    };
    let pending = PendingNewSession {
        session_id,
        session_name: final_session_name,
        window_id,
        window_name: final_window_name,
        explicit_window_name,
        pane_id,
        width,
        height,
        base_index: option_base_index(ctx, Node::GlobalSession),
        session_cwd,
        start_command: spawn_args,
        start_path: pane_dir,
        shell: Vec::new(),
        session_default_size,
        session_env,
        group_plan,
        detached,
        client_flags_raw: ctx.flag_value(b'f').map(<[u8]>::to_vec),
        print_template,
    };
    start_new_session_pane(ctx, pending)
}

fn first_window_size(
    ctx: &CommandContext<'_>,
    detached: bool,
    width: u32,
    height: u32,
) -> (u32, u32) {
    if detached {
        return (width, height);
    }
    clients::default_window_size_for_client(ctx.stores(), ctx.client(), None).map_or(
        (width, height),
        |(client_width, client_height)| {
            (
                client_width.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
                client_height.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
            )
        },
    )
}

fn start_new_session_pane(
    ctx: &mut CommandContext<'_>,
    pending: PendingNewSession,
) -> CommandResult {
    let raw_shell = raw_default_shell(ctx, None).to_vec();
    with_checked_shell(ctx, &raw_shell, move |ctx, shell_result| {
        let shell = match shell_result {
            Ok(shell) => shell,
            Err(result) => return result,
        };
        if let Some(plan) = pending.group_plan.as_ref()
            && let Some(gw) = plan.groupwith
            && ctx.state().session(gw).is_none()
        {
            return state_error_result(&StateError::SessionNotFound { id: gw });
        }
        let mut pending = pending;
        let empty_cmd = pending.start_command.is_empty()
            || (pending.start_command.len() == 1 && pending.start_command[0].is_empty());
        if !pending.explicit_window_name && empty_cmd {
            let derived = default_window_name(std::slice::from_ref(&shell));
            if let Err(result) = enforce_name_limit(ctx, "window", derived.len()) {
                return result;
            }
            pending.window_name = derived;
        }
        let pane_env = match build_pane_environment(
            ctx,
            None,
            Some(pending.session_id),
            Some(&pending.session_env),
            &[],
            pending.pane_id,
            &shell,
        ) {
            Ok(env) => env,
            Err(result) => return result,
        };
        let mode = pane_start_mode(&pending.start_command);
        pending.shell.clone_from(&shell);
        let spawn_args = pending.start_command.clone();
        let pane_dir = pending.start_path.clone();
        if !ctx.has_output_room(1) {
            return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
        }
        wait_for_new_session_pane(pending, spawn_args, shell, mode, pane_dir, pane_env)
    })
}

fn wait_for_new_session_pane(
    pending: PendingNewSession,
    arguments: Vec<Vec<u8>>,
    shell: Vec<u8>,
    mode: PaneStartMode,
    directory: Option<Vec<u8>>,
    environment: Vec<(Vec<u8>, Vec<u8>)>,
) -> CommandResult {
    let request = RequestKind::StartPane {
        pane: pending.pane_id,
        arguments,
        shell,
        mode,
        directory,
        environment,
        width: pending.width,
        height: pending.height,
    };
    CommandResult::Wait {
        request,
        on_complete: Box::new(move |ctx, outcome| finish_new_session(ctx, outcome, pending)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaneSpawnKind {
    Normal,
    Empty,
}

fn finish_new_session(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    pending: PendingNewSession,
) -> CommandResult {
    let pid = match *outcome {
        CompletionOutcome::Started { pid } => pid,
        CompletionOutcome::Failed { reason } => {
            return CommandResult::Error(prefixed(b"create window failed: ", reason));
        }
        CompletionOutcome::JobFinished { .. }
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
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            return CommandResult::Error(b"unexpected completion for pane start".to_vec());
        }
    };
    commit_new_session_now(ctx, pending, pid)
}

fn commit_new_session_now(
    ctx: &mut CommandContext<'_>,
    pending: PendingNewSession,
    pid: u32,
) -> CommandResult {
    if let Err(result) = check_commit_new_session_room(ctx, &pending) {
        return result;
    }
    let spec = NewSessionSpec {
        id: pending.session_id,
        name: pending.session_name,
        window_id: pending.window_id,
        window_name: pending.window_name,
        pane_id: pending.pane_id,
        pid,
        width: pending.width,
        height: pending.height,
        now_ms: ctx.now_ms(),
    };
    let commit_res = if pending.group_plan.is_some() {
        ctx.state_mut().commit_new_session_at_deferred(
            spec,
            pending.base_index,
            pending.session_cwd,
        )
    } else {
        ctx.state_mut()
            .commit_new_session_at(spec, pending.base_index, pending.session_cwd)
    };
    if let Err(error) = commit_res {
        return state_error_result(&error);
    }
    ctx.sync_stores();
    if let Err(result) = apply_spawned_pane_meta(
        ctx,
        pending.pane_id,
        PaneSpawnKind::Normal,
        pending.start_command,
        pending.start_path.as_deref(),
        &pending.shell,
    ) {
        return result;
    }
    if let Some(plan) = pending.group_plan {
        if pending.explicit_window_name {
            disable_window_automatic_rename(ctx, pending.window_id);
        }
        if let Err(result) = finish_new_session_group_join(ctx, pending.session_id, &plan) {
            return result;
        }
        ctx.state_mut().record_session_created(pending.session_id);
        ctx.sync_stores();
        apply_new_session_options_and_env(
            ctx,
            pending.session_id,
            pending.session_default_size.as_deref(),
            &pending.session_env,
        );
    } else {
        apply_new_session_metadata(
            ctx,
            pending.session_id,
            pending.window_id,
            pending.explicit_window_name,
            pending.session_default_size.as_deref(),
            &pending.session_env,
        );
    }
    finish_new_session_attach_and_print(
        ctx,
        pending.session_id,
        pending.detached,
        pending.client_flags_raw.as_deref(),
        pending.print_template.as_deref(),
    )
}

fn finish_new_session_attach_and_print(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    detached: bool,
    client_flags_raw: Option<&[u8]>,
    print_template: Option<&[u8]>,
) -> CommandResult {
    if !detached && let Some(cid) = ctx.client() {
        attach_control_client_to_new_session(ctx, cid, session_id, client_flags_raw);
    }
    if let Some(template) = print_template {
        return finish_new_session_print(ctx, session_id, template.to_vec());
    }
    CommandResult::Done
}

fn finish_new_session_print(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    template: Vec<u8>,
) -> CommandResult {
    let target = FormatTarget::from_defaults(ctx.state(), Some(session_id), None, None)
        .with_client(ctx.client());
    match ctx.expand_format(&template, target) {
        Ok(line) => {
            ctx.print_line(line);
            CommandResult::Done
        }
        Err(error) => expand_error_result_with_resume(
            error,
            Box::new(move |ctx| finish_new_session_print(ctx, session_id, template)),
        ),
    }
}

fn apply_spawned_pane_meta(
    ctx: &mut CommandContext<'_>,
    pane_id: PaneId,
    kind: PaneSpawnKind,
    start_command: Vec<Vec<u8>>,
    start_path: Option<&[u8]>,
    shell: &[u8],
) -> Result<(), CommandResult> {
    if let Some(meta) = ctx.pane_meta_mut(pane_id) {
        meta.empty = kind == PaneSpawnKind::Empty;
        if meta.empty {
            meta.cursor.visible = false;
        }
        meta.start_command = start_command;
        meta.shell = shell.to_vec();
        if let Some(dir) = start_path
            && !dir.is_empty()
        {
            PaneMeta::set_bounded(&mut meta.start_path, dir).map_err(CommandResult::Error)?;
        }
    }
    Ok(())
}

fn apply_new_session_metadata(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    window_id: WindowId,
    explicit_window_name: bool,
    session_default_size: Option<&[u8]>,
    session_env: &environment::Environment,
) {
    if explicit_window_name {
        disable_window_automatic_rename(ctx, window_id);
    }
    apply_new_session_options_and_env(ctx, session_id, session_default_size, session_env);
}

fn disable_window_automatic_rename(ctx: &mut CommandContext<'_>, window_id: WindowId) {
    ctx.options_mut()
        .set_builtin_scalar(
            Node::Window(OptWindowId(window_id.raw())),
            b"automatic-rename",
            ScalarValue::Flag(false),
        )
        .expect("automatic-rename flag fits option store");
}

fn apply_new_session_options_and_env(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    session_default_size: Option<&[u8]>,
    session_env: &environment::Environment,
) {
    if let Some(size_bytes) = session_default_size {
        ctx.options_mut()
            .set_builtin_scalar(
                Node::Session(OptSessionId(session_id.raw())),
                b"default-size",
                ScalarValue::String(size_bytes.to_vec()),
            )
            .expect("default-size string fits option value limit");
    }
    if let Some(target_env) = ctx
        .environment_mut()
        .session_mut(SessionKey::new(session_id.raw()))
    {
        target_env
            .copy_from(session_env)
            .expect("session environment already checked against limits");
    }
}

fn finish_new_session_group_join(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    plan: &GroupJoinPlan,
) -> Result<(), CommandResult> {
    if plan.collision {
        ctx.record_difference(QUIRK_GROUP_NEW_SESSION_COLLISION);
    }
    let mut closed_panes = Vec::new();
    if let Some(groupwith) = plan.groupwith {
        ctx.state_mut()
            .add_session_to_group_with_closed(&plan.group_name, groupwith, &mut closed_panes)
            .map_err(|error| state_error_result(&error))?;
    }
    ctx.state_mut()
        .add_session_to_group_with_closed(&plan.group_name, session_id, &mut closed_panes)
        .map_err(|error| state_error_result(&error))?;
    let links = ctx.collect_session_links_scratch(session_id);
    if let Some(first) = links.first()
        && ctx
            .state()
            .session(session_id)
            .is_some_and(|s| s.current_window_index != first.index)
    {
        ctx.state_mut()
            .select_window_index(session_id, first.index)
            .map_err(|error| state_error_result(&error))?;
    }
    ctx.emit_closed_panes(&closed_panes);
    ctx.sync_stores();
    Ok(())
}

fn group_plan_link_count(ctx: &CommandContext<'_>, plan: &GroupJoinPlan) -> u32 {
    if ctx.state().has_session_group(&plan.group_name) {
        let mut members = Vec::new();
        ctx.state()
            .collect_session_group_members(&plan.group_name, &mut members);
        if let Some(&first) = members.first() {
            return ctx.state().session(first).map_or(0, |s| s.window_count);
        }
    }
    plan.groupwith
        .and_then(|gw| ctx.state().session(gw))
        .map_or(0, |s| s.window_count)
}

fn check_commit_new_session_room(
    ctx: &CommandContext<'_>,
    pending: &PendingNewSession,
) -> Result<(), CommandResult> {
    if let Some(plan) = pending.group_plan.as_ref()
        && let Some(gw) = plan.groupwith
        && ctx.state().session(gw).is_none()
    {
        return Err(state_error_result(&StateError::SessionNotFound { id: gw }));
    }
    let ctrl = clients::control_clients(ctx.stores());
    let attached = clients::attached_control_clients(ctx.stores());
    let mut total = ctrl;
    if let Some(plan) = pending.group_plan.as_ref() {
        let group_links = group_plan_link_count(ctx, plan);
        total = total
            .saturating_add(1)
            .saturating_add(attached)
            .saturating_add(group_links.saturating_mul(attached))
            .saturating_add(ctrl);
        if plan.collision
            && let Some(gw) = plan.groupwith
        {
            let gw_links = ctx.state().session(gw).map_or(0, |s| s.window_count);
            total = total
                .saturating_add(session_total_panes(ctx, gw))
                .saturating_add(gw_links.saturating_mul(attached))
                .saturating_add(group_links.saturating_mul(attached));
        }
    } else {
        total = total.saturating_add(attached);
    }
    if !pending.detached && ctx.client().is_some() {
        total = total.saturating_add(ctrl).saturating_add(1);
    }
    if !ctx.has_output_room(total) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    Ok(())
}

fn attach_control_client_to_new_session(
    ctx: &mut CommandContext<'_>,
    client_id: ClientId,
    session_id: SessionId,
    flags_raw: Option<&[u8]>,
) {
    if let Some(flags) = flags_raw {
        apply_client_flags(ctx, client_id, flags);
    }
    let old_session = ctx.state().client(client_id).and_then(|c| c.session);
    if old_session.is_some()
        && let Some(meta) = ctx.client_meta_mut(client_id)
    {
        meta.last_session = old_session;
    }
    let now_ms = ctx.now_ms();
    ctx.state_mut()
        .attach_client(client_id, session_id, now_ms)
        .expect("live client and session exist");
    ctx.state_mut()
        .touch_session_activity(session_id, now_ms)
        .expect("live session exists");
    let is_terminal = ctx
        .client_meta(client_id)
        .is_some_and(|m| m.kind == ClientKind::Terminal);
    if let Some(cs) = ctx.stores_mut().client_store.get_mut(client_id) {
        cs.flags.insert(ClientFlags::ATTACHED);
        if is_terminal {
            cs.tty_started = true;
            cs.flags.insert(ClientFlags::FOCUSED);
        }
    }
    let (stores, output, next_req) = ctx.client_parts();
    reset_newly_attached_client(stores, client_id, session_id, now_ms);
    clients::recalculate_sizes_now(stores, output, next_req, false);
}

fn reset_newly_attached_client(
    stores: &mut crate::stores::Stores,
    client_id: ClientId,
    session_id: SessionId,
    now_ms: u64,
) {
    let key_table = clients::default_key_table(stores, Some(session_id));
    stores
        .modes
        .reset_client_key_table(client_id, &key_table, now_ms, &mut stores.deadlines);
    let _ = stores.keys.ensure_empty_table(&key_table).ok();
    clients::update_latest_for_client(stores, client_id);
    stores.start_status_timer(client_id, now_ms);
    stores.mark_status_client(client_id);
}

fn check_new_session_attach_rooms(
    ctx: &CommandContext<'_>,
    client_id: ClientId,
    dest: SessionId,
) -> Result<Vec<ClientId>, CommandResult> {
    let others = collect_other_attached_clients(ctx, dest, client_id);
    let detach_others = ctx.has_flag(b'D') || ctx.has_flag(b'X');
    let detached: &[ClientId] = if detach_others { &others } else { &[] };
    let exit_room = if detach_others {
        clients::client_exit_room(ctx.stores(), detached, ctx.guard_client())
    } else {
        clients::ClientExitRoom::default()
    };
    let dest_flags = clients::preview_attach_client_flags(
        ctx.stores(),
        client_id,
        ctx.flag_value(b'f'),
        clients::ReadonlyFlagChange::Keep,
    );
    let plan = clients::AttachRoomPlan {
        client: client_id,
        dest,
        dest_flags,
        detached_others: detached,
        dest_window_override: None,
        unzoomed_window: None,
        detach_timing: clients::AttachDetachTiming::RemoveBeforeFlush,
    };
    let ordinary = clients::session_attach_ordinary_room(ctx.stores(), &plan);
    check_kill_rooms(ctx, ordinary, exit_room)?;
    Ok(others)
}

fn exec_new_session_attach(ctx: &mut CommandContext<'_>, dest: SessionId) -> CommandResult {
    let Some(client_id) = ctx.client() else {
        return exec_new_session_attach_cli(ctx, dest);
    };
    let Some(kind) = ctx.client_meta(client_id).map(|m| m.kind) else {
        return CommandResult::Error(format!("can't find client: {client_id}").into_bytes());
    };
    if is_nested_tmux_client(ctx, client_id) {
        return CommandResult::Error(
            b"sessions should be nested with care, unset $TMUX to force".to_vec(),
        );
    }
    let dflag = ctx.has_flag(b'D');
    let xflag = ctx.has_flag(b'X');
    let others = match check_new_session_attach_rooms(ctx, client_id, dest) {
        Ok(others) => others,
        Err(result) => return result,
    };
    if let Some(raw_c) = ctx.flag_value(b'c').map(<[u8]>::to_vec) {
        let target = FormatTarget::from_defaults(ctx.state(), Some(dest), None, None)
            .with_client(Some(client_id));
        let expanded = match ctx.expand_format(&raw_c, target) {
            Ok(value) => value,
            Err(error) => return expand_error_result(error),
        };
        if let Err(error) = ctx.state_mut().set_session_cwd(dest, expanded) {
            return state_error_result(&error);
        }
    }
    if let Some(raw_f) = ctx.flag_value(b'f').map(<[u8]>::to_vec) {
        apply_client_flags(ctx, client_id, &raw_f);
    }
    let old_session = ctx.state().client(client_id).and_then(|c| c.session);
    if let Some(meta) = ctx.client_meta_mut(client_id) {
        meta.last_session = old_session;
    }
    if let Some(cs) = ctx.stores_mut().client_store.get_mut(client_id) {
        cs.flags.insert(ClientFlags::ATTACHED);
        if kind == ClientKind::Terminal {
            cs.tty_started = true;
            cs.flags.insert(ClientFlags::FOCUSED);
        }
    }
    if !ctx.has_flag(b'E')
        && let Err(result) = update_session_env_from_caller(ctx, dest)
    {
        return result;
    }
    let now_ms = ctx.now_ms();
    if let Err(error) = ctx.state_mut().attach_client(client_id, dest, now_ms) {
        return state_error_result(&error);
    }
    drop(ctx.state_mut().touch_session_activity(dest, now_ms));
    let (stores, output, next_req) = ctx.client_parts();
    reset_newly_attached_client(stores, client_id, dest, now_ms);
    finish_new_session_attach_sizes(
        stores,
        output,
        next_req,
        client_id,
        dflag || xflag,
        &others,
        xflag,
    );
    CommandResult::Done
}

fn exec_new_session_attach_cli(ctx: &mut CommandContext<'_>, dest: SessionId) -> CommandResult {
    if ctx.source_file().is_some() || !ctx.hook_ctx().active_hooks.is_empty() {
        return CommandResult::Done;
    }
    if let Some(raw_c) = ctx.flag_value(b'c').map(<[u8]>::to_vec) {
        let target = FormatTarget::from_defaults(ctx.state(), Some(dest), None, None);
        let expanded = match ctx.expand_format(&raw_c, target) {
            Ok(value) => value,
            Err(error) => return expand_error_result(error),
        };
        if let Err(error) = ctx.state_mut().set_session_cwd(dest, expanded) {
            return state_error_result(&error);
        }
    }
    CommandResult::Error(b"open terminal failed: not a terminal".to_vec())
}

fn is_nested_tmux_client(ctx: &CommandContext<'_>, client_id: ClientId) -> bool {
    let has_tmux_env = ctx
        .caller()
        .environment
        .iter()
        .any(|(k, v)| k.as_slice() == b"TMUX" && !v.is_empty());
    if !has_tmux_env {
        return false;
    }
    let Some(tty) = ctx.state().client(client_id).map(|c| c.tty) else {
        return false;
    };
    if tty.is_empty() {
        return false;
    }
    let mut panes = Vec::new();
    ctx.state().collect_pane_windows(&mut panes);
    panes.iter().any(|&(pane_id, _)| {
        ctx.state()
            .pane_detail(pane_id)
            .is_some_and(|detail| detail.tty == tty)
    })
}

fn collect_other_attached_clients(
    ctx: &CommandContext<'_>,
    session: SessionId,
    exclude: ClientId,
) -> Vec<ClientId> {
    let mut all = Vec::new();
    ctx.state().collect_clients(&mut all);
    all.into_iter()
        .filter(|&cid| {
            cid != exclude
                && ctx
                    .state()
                    .client(cid)
                    .is_some_and(|c| c.session == Some(session))
        })
        .collect()
}

fn finish_new_session_attach_sizes(
    stores: &mut crate::stores::Stores,
    output: &mut crate::io::Output,
    next_req: &mut u64,
    client_id: ClientId,
    detach_others: bool,
    others: &[ClientId],
    hup: bool,
) {
    if detach_others {
        let reason = if hup {
            ClientExitReason::DetachedHup
        } else {
            ClientExitReason::Detached
        };
        for &other in others {
            let _ = clients::mark_client_detaching(stores, other, reason, None);
        }
    }
    clients::recalculate_sizes_now(stores, output, next_req, false);
    clients::update_client_offset(stores, client_id);
    clients::sweep_destroy_unattached(stores, output, next_req);
}

fn check_new_session_attach_client(
    ctx: &CommandContext<'_>,
    detached: bool,
) -> Result<(), CommandResult> {
    if detached {
        return Ok(());
    }
    let Some(cid) = ctx.client() else {
        return Ok(());
    };
    if ctx.client_meta(cid).is_none() {
        return Err(CommandResult::Error(
            format!("can't find client: {cid}").into_bytes(),
        ));
    }
    if is_nested_tmux_client(ctx, cid) {
        return Err(CommandResult::Error(
            b"sessions should be nested with care, unset $TMUX to force".to_vec(),
        ));
    }
    Ok(())
}

fn resolve_group_target(
    ctx: &mut CommandContext<'_>,
) -> Result<Option<GroupJoinPlan>, CommandResult> {
    let Some(raw_group) = ctx.flag_value(b't').map(<[u8]>::to_vec) else {
        return Ok(None);
    };
    if let Some(groupwith) = ctx.target().session {
        if let Some(existing_group) = ctx.state().session_group_of(groupwith) {
            return Ok(Some(GroupJoinPlan {
                group_name: existing_group.to_vec(),
                prefix: existing_group.to_vec(),
                groupwith: None,
                collision: false,
            }));
        }
        let gw_name = ctx
            .state()
            .session(groupwith)
            .expect("resolved target session exists")
            .name
            .to_vec();
        let collision = ctx.state().has_session_group(&gw_name);
        return Ok(Some(GroupJoinPlan {
            group_name: gw_name.clone(),
            prefix: gw_name,
            groupwith: Some(groupwith),
            collision,
        }));
    }
    if ctx.state().has_session_group(&raw_group) {
        return Ok(Some(GroupJoinPlan {
            group_name: raw_group.clone(),
            prefix: raw_group,
            groupwith: None,
            collision: false,
        }));
    }
    enforce_name_limit(ctx, "session group", raw_group.len())?;
    if !check_name(&raw_group) {
        return Err(CommandResult::Error(prefixed(
            b"invalid session group name: ",
            &raw_group,
        )));
    }
    let prefix = clean_name(&raw_group);
    enforce_name_limit(ctx, "session group", prefix.len())?;
    Ok(Some(GroupJoinPlan {
        group_name: raw_group,
        prefix,
        groupwith: None,
        collision: false,
    }))
}

fn check_new_session_capacities(
    ctx: &CommandContext<'_>,
    group_plan: Option<&GroupJoinPlan>,
) -> Result<(), CommandResult> {
    ctx.state()
        .check_new_session_capacity()
        .map_err(|error| state_error_result(&error))?;
    if let Some(plan) = group_plan {
        if !ctx.state().has_session_group(&plan.group_name) {
            ctx.state()
                .check_new_session_group_capacity()
                .map_err(|error| state_error_result(&error))?;
        }
        let mut members = Vec::new();
        ctx.state()
            .collect_session_group_members(&plan.group_name, &mut members);
        let peer_links = members
            .first()
            .and_then(|&id| ctx.state().session(id))
            .map_or(0, |s| s.window_count);
        let gw_links = plan
            .groupwith
            .and_then(|id| ctx.state().session(id))
            .map_or(0, |s| s.window_count);
        let extra = if plan.collision {
            peer_links.saturating_add(peer_links.saturating_sub(gw_links))
        } else {
            peer_links.max(gw_links)
        };
        ctx.state()
            .check_links_capacity(extra.max(1))
            .map_err(|error| state_error_result(&error))?;
    }
    Ok(())
}

fn allocate_new_session_identity(
    ctx: &mut CommandContext<'_>,
    explicit: Option<Vec<u8>>,
    group_plan: Option<&GroupJoinPlan>,
) -> Result<(SessionId, Vec<u8>), CommandResult> {
    if let Some(name) = explicit {
        let id = ctx
            .state_mut()
            .allocate_session_id()
            .map_err(|_| CommandResult::Error(b"session ids exhausted".to_vec()))?;
        return Ok((id, name));
    }
    let prefix = group_plan.map(|plan| plan.prefix.as_slice());
    let bound = SESSIONS_MAX.saturating_add(2);
    for _ in 0..bound {
        let id = ctx
            .state_mut()
            .allocate_session_id()
            .map_err(|_| CommandResult::Error(b"session ids exhausted".to_vec()))?;
        let candidate = match prefix {
            Some(stem) => {
                let mut out = Vec::with_capacity(stem.len() + 12);
                out.extend_from_slice(stem);
                out.push(b'-');
                out.extend_from_slice(id.raw().to_string().as_bytes());
                out
            }
            None => id.raw().to_string().into_bytes(),
        };
        enforce_name_limit(ctx, "session", candidate.len())?;
        if ctx.state().session_by_name(&candidate).is_none() {
            return Ok((id, candidate));
        }
    }
    Err(CommandResult::Error(b"session ids exhausted".to_vec()))
}

fn allocate_window_and_pane_ids(
    ctx: &mut CommandContext<'_>,
) -> Result<(WindowId, PaneId), CommandResult> {
    let window_id = ctx
        .state_mut()
        .allocate_window_id()
        .map_err(|_| CommandResult::Error(b"window ids exhausted".to_vec()))?;
    let pane_id = ctx
        .state_mut()
        .allocate_pane_id()
        .map_err(|_| CommandResult::Error(b"pane ids exhausted".to_vec()))?;
    Ok((window_id, pane_id))
}

fn parse_session_dimensions(
    ctx: &CommandContext<'_>,
) -> Result<(u32, u32, Option<Vec<u8>>), CommandResult> {
    let has_x = ctx.has_flag(b'x');
    let has_y = ctx.has_flag(b'y');
    let client_size = ctx
        .client()
        .and_then(|id| ctx.client_meta(id))
        .map(|m| (m.width, m.height));
    let dsx = parse_dimension(
        ctx.flag_value(b'x'),
        DEFAULT_WINDOW_WIDTH,
        client_size.map(|s| s.0),
        b"width ",
    )?;
    let dsy = parse_dimension(
        ctx.flag_value(b'y'),
        DEFAULT_WINDOW_HEIGHT,
        client_size.map(|s| s.1),
        b"height ",
    )?;
    let default_size = option_default_size(ctx, Node::GlobalSession);
    let (raw_width, raw_height) = match default_size {
        Some((ox, oy)) => (if has_x { dsx } else { ox }, if has_y { dsy } else { oy }),
        None => (dsx, dsy),
    };
    let sx = raw_width.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX);
    let sy = raw_height.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX);
    let override_opt = if has_x || has_y {
        let opt_x = if has_x { dsx } else { raw_width.max(1) };
        let opt_y = if has_y { dsy } else { raw_height.max(1) };
        Some(format!("{opt_x}x{opt_y}").into_bytes())
    } else {
        None
    };
    Ok((sx, sy, override_opt))
}

fn parse_dimension(
    value: Option<&[u8]>,
    default: u32,
    client_dim: Option<u32>,
    prefix: &[u8],
) -> Result<u32, CommandResult> {
    let Some(raw) = value else {
        return Ok(default);
    };
    if raw == b"-" {
        return Ok(client_dim.unwrap_or(default));
    }
    let parsed = parse_strtonum(raw, 1, DIMENSION_MAX)
        .map_err(|err| CommandResult::Error(prefixed(prefix, err.as_bytes())))?;
    Ok(u32::try_from(parsed).expect("dimension bounded to 1..=65535"))
}

pub(crate) fn resolve_server_client_cwd(
    ctx: &CommandContext<'_>,
    target_session: Option<SessionId>,
) -> Vec<u8> {
    resolve_server_client_cwd_for(ctx, ctx.client(), target_session)
}

pub(crate) fn resolve_server_client_cwd_for(
    ctx: &CommandContext<'_>,
    client: Option<ClientId>,
    target_session: Option<SessionId>,
) -> Vec<u8> {
    let attached = client
        .and_then(|cid| ctx.state().client(cid))
        .is_some_and(|c| c.session.is_some());
    if !attached
        && client == ctx.client()
        && let Some(dir) = ctx.caller().directory.as_deref()
        && !dir.is_empty()
    {
        return dir.to_vec();
    }
    if let Some(sid) = target_session
        && let Some(cwd) = ctx.state().session_cwd(sid)
        && !cwd.is_empty()
    {
        return cwd.to_vec();
    }
    if let Some(cid) = client
        && let Some(sid) = ctx.state().client(cid).and_then(|c| c.session)
        && let Some(cwd) = ctx.state().session_cwd(sid)
        && !cwd.is_empty()
    {
        return cwd.to_vec();
    }
    ctx.client_base_directory().to_vec()
}

pub(crate) fn join_relative_dir(paths: crate::stores::Paths, path: &[u8], base: &[u8]) -> Vec<u8> {
    if paths.is_absolute(path) {
        return path.to_vec();
    }
    let effective_base = if base.is_empty() { b"/" } else { base };
    if path.is_empty() {
        return effective_base.to_vec();
    }
    let mut out = Vec::with_capacity(effective_base.len() + 1 + path.len());
    out.extend_from_slice(effective_base);
    if !effective_base.ends_with(b"/") {
        out.push(b'/');
    }
    out.extend_from_slice(path);
    out
}

fn resolve_new_session_dirs(
    ctx: &mut CommandContext<'_>,
) -> Result<(Vec<u8>, Option<Vec<u8>>), CommandResult> {
    let raw_c = ctx.flag_value(b'c').map(<[u8]>::to_vec);
    let has_explicit_base = ctx
        .client()
        .and_then(|cid| ctx.state().client(cid))
        .and_then(|c| c.session)
        .and_then(|sid| ctx.state().session_cwd(sid))
        .is_some_and(|d| !d.is_empty())
        || ctx
            .caller()
            .directory
            .as_deref()
            .is_some_and(|d| !d.is_empty())
        || ctx.caller().home.as_deref().is_some_and(|d| !d.is_empty());
    let base = ctx.client_base_directory().to_vec();
    let Some(raw) = raw_c else {
        if has_explicit_base {
            return Ok((base.clone(), Some(base)));
        }
        return Ok((Vec::new(), None));
    };
    let session_target = FormatTarget::empty().with_client(ctx.client());
    let session_cwd = ctx
        .expand_format(&raw, session_target)
        .map_err(expand_error_result)?;
    let pane_target = match ctx.target().session {
        Some(sid) => FormatTarget::from_defaults(ctx.state(), Some(sid), None, None)
            .with_client(ctx.client()),
        None => FormatTarget::empty().with_client(ctx.client()),
    };
    let pane_expanded = ctx
        .expand_format(&raw, pane_target)
        .map_err(expand_error_result)?;
    let pane_dir = join_relative_dir(ctx.stores().paths, &pane_expanded, &base);
    Ok((session_cwd, Some(pane_dir)))
}

fn exec_new_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let empty_arg = is_empty_pane_command(ctx.positionals());
    if ctx.has_flag(b'E') && !ctx.positionals().is_empty() && !empty_arg {
        return CommandResult::Error(b"command cannot be given for empty pane".to_vec());
    }
    let session_id = ctx.target().session.expect("resolved target has session");
    let requested_index = u32::try_from(ctx.target().index).ok();
    let window_name = match expand_optional_name_in_session(
        ctx,
        b'n',
        session_id,
        "window",
        b"invalid window name: ",
    ) {
        Ok(name) => name,
        Err(result) => return result,
    };
    let (existing_index, scanned_by_name) = match find_existing_window_for_select(
        ctx,
        session_id,
        requested_index,
        window_name.as_deref(),
    ) {
        Ok(found) => found,
        Err(result) => return result,
    };
    if let Some(found_idx) = existing_index {
        return select_existing_window(ctx, session_id, found_idx);
    }
    exec_new_window_spawn(
        ctx,
        session_id,
        requested_index,
        window_name,
        scanned_by_name,
        ctx.has_flag(b'E') || empty_arg,
    )
}

fn select_existing_window(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    index: u32,
) -> CommandResult {
    if ctx.has_flag(b'd') {
        return CommandResult::Done;
    }
    if let Err(error) = ctx.state_mut().select_window_index(session_id, index) {
        return state_error_result(&error);
    }
    let client = ctx.client().or(ctx.target_client());
    let (stores, output, next_req) = ctx.client_parts();
    if let Some(client_id) = client {
        clients::update_latest_for_client(stores, client_id);
    }
    clients::recalculate_sizes_now(stores, output, next_req, false);
    CommandResult::Done
}

fn exec_new_window_spawn(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    requested_index: Option<u32>,
    window_name: Option<Vec<u8>>,
    scanned_by_name: bool,
    empty: bool,
) -> CommandResult {
    let spawn_kind = if empty {
        PaneSpawnKind::Empty
    } else {
        PaneSpawnKind::Normal
    };
    let pending = match prepare_pending_new_window(
        ctx,
        session_id,
        requested_index,
        window_name,
        scanned_by_name,
        spawn_kind,
    ) {
        Ok(pending) => pending,
        Err(result) => return result,
    };
    let spawn_args = pending.start_command.clone();
    let pane_dir = pending.start_path.clone();
    dispatch_new_window_pending(ctx, pending, spawn_args, pane_dir, empty)
}

fn prepare_pending_new_window(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    requested_index: Option<u32>,
    window_name: Option<Vec<u8>>,
    scanned_by_name: bool,
    spawn_kind: PaneSpawnKind,
) -> Result<PendingNewWindow, CommandResult> {
    let print_template = resolve_print_template(ctx, NEW_WINDOW_TEMPLATE)?;
    let before = ctx.has_flag(b'b');
    let wants_shuffle = ctx.has_flag(b'a') || before;
    let overwrite = ctx.has_flag(b'k');
    let shuffle_anchor = (!scanned_by_name)
        .then(|| ctx.target().link.map(|link| link.index))
        .flatten();
    let (planned_index, target_was_current_in_group, would_mutate_on_fail) =
        validate_new_window_slot(
            ctx,
            session_id,
            requested_index,
            shuffle_anchor,
            wants_shuffle,
            before,
            overwrite,
        )?;
    check_new_window_resources(ctx, session_id, planned_index, overwrite, spawn_kind)?;
    let (width, height) = resolve_session_window_size(ctx, session_id);
    if !ctx.stores().fits_grid(width, height) {
        return Err(CommandResult::Error(b"terminal grid too large".to_vec()));
    }
    let preview_window_id = ctx
        .state()
        .next_window_id()
        .map(WindowId::new)
        .ok_or_else(|| CommandResult::Error(b"window ids exhausted".to_vec()))?;
    let pane_dir = resolve_new_window_dir(
        ctx,
        session_id,
        overwrite,
        planned_index,
        preview_window_id,
        width,
        height,
    )?;
    let spawn_args = resolve_spawn_arguments(ctx, Some(session_id), ctx.positional_texts());
    let explicit_window_name = window_name.is_some();
    let final_window_name =
        resolve_window_name_for(ctx, Some(session_id), window_name, &spawn_args)?;
    let (window_id, pane_id) = allocate_window_and_pane_ids(ctx)?;
    Ok(PendingNewWindow {
        session: session_id,
        requested_index,
        shuffle_anchor,
        before,
        wants_shuffle,
        overwrite,
        target_was_current_in_group,
        would_mutate_on_fail,
        window_id,
        window_name: final_window_name,
        explicit_window_name,
        pane_id,
        width,
        height,
        detach: detach_mode(ctx.has_flag(b'd')),
        start_command: spawn_args,
        start_path: pane_dir,
        shell: option_default_shell(ctx, session_node(Some(session_id))).to_vec(),
        print_template,
    })
}

fn dispatch_new_window_pending(
    ctx: &mut CommandContext<'_>,
    pending: PendingNewWindow,
    spawn_args: Vec<Vec<u8>>,
    pane_dir: Option<Vec<u8>>,
    empty: bool,
) -> CommandResult {
    if empty {
        return commit_new_window_now(ctx, pending, 0, true);
    }
    let extra_env = ctx.flag_values(b'e').to_vec();
    let raw_shell = raw_default_shell(ctx, Some(pending.session)).to_vec();
    with_checked_shell(ctx, &raw_shell, move |ctx, shell_result| {
        let shell = match shell_result {
            Ok(shell) => shell,
            Err(result) => return result,
        };
        if ctx.state().session(pending.session).is_none() {
            return state_error_result(&StateError::SessionNotFound {
                id: pending.session,
            });
        }
        let mut pending = pending;
        let empty_cmd =
            spawn_args.is_empty() || (spawn_args.len() == 1 && spawn_args[0].is_empty());
        if !pending.explicit_window_name && empty_cmd {
            let derived = default_window_name(std::slice::from_ref(&shell));
            if let Err(result) = enforce_name_limit(ctx, "window", derived.len()) {
                return result;
            }
            pending.window_name = derived;
        }
        let pane_env = match build_pane_environment(
            ctx,
            Some(pending.session),
            Some(pending.session),
            None,
            &extra_env,
            pending.pane_id,
            &shell,
        ) {
            Ok(env) => env,
            Err(result) => return result,
        };
        let mode = pane_start_mode(&spawn_args);
        pending.shell.clone_from(&shell);
        if !ctx.has_output_room(1) {
            return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
        }
        let request = RequestKind::StartPane {
            pane: pending.pane_id,
            arguments: spawn_args,
            shell,
            mode,
            directory: pane_dir,
            environment: pane_env,
            width: pending.width,
            height: pending.height,
        };
        CommandResult::Wait {
            request,
            on_complete: Box::new(move |ctx, outcome| finish_new_window(ctx, outcome, pending)),
        }
    })
}

fn find_existing_window_for_select(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    requested_index: Option<u32>,
    window_name: Option<&[u8]>,
) -> Result<(Option<u32>, bool), CommandResult> {
    if !ctx.has_flag(b'S') {
        return Ok((None, false));
    }
    if let Some(idx) = requested_index {
        let found = ctx.state().window_link(session_id, idx).map(|l| l.index);
        return Ok((found, false));
    }
    let Some(wname) = window_name else {
        return Ok((None, false));
    };
    let target = FormatTarget::from_defaults(ctx.state(), Some(session_id), None, None)
        .with_client(ctx.client());
    let expanded = ctx
        .expand_format(wname, target)
        .map_err(expand_error_result)?;
    let links = ctx.collect_session_links_scratch(session_id);
    let mut found_idx: Option<u32> = None;
    for link in links {
        let same_name = ctx
            .state()
            .window(link.window)
            .is_some_and(|w| w.name == expanded.as_slice());
        if !same_name {
            continue;
        }
        if found_idx.is_some() {
            return Err(CommandResult::Error(prefixed(
                b"multiple windows named ",
                wname,
            )));
        }
        found_idx = Some(link.index);
    }
    Ok((found_idx, true))
}

fn validate_new_window_slot(
    ctx: &CommandContext<'_>,
    session_id: SessionId,
    requested_index: Option<u32>,
    shuffle_anchor: Option<u32>,
    wants_shuffle: bool,
    before: bool,
    overwrite: bool,
) -> Result<(u32, bool, bool), CommandResult> {
    let shuffled = if wants_shuffle {
        shuffle_anchor.and_then(|anchor| ctx.state().preview_shuffle_up(session_id, anchor, before))
    } else {
        None
    };
    if let Some(outcome) = shuffled {
        let moved = outcome.gap_index > outcome.inserted_index;
        return Ok((outcome.inserted_index, false, moved));
    }
    let target_idx = if let Some(idx) = requested_index {
        if idx > WINDOW_INDEX_MAX {
            return Err(CommandResult::Error(
                format!("create window failed: couldn't add window {idx}").into_bytes(),
            ));
        }
        if ctx.state().window_link(session_id, idx).is_some() && !overwrite {
            return Err(CommandResult::Error(
                format!("create window failed: index {idx} in use").into_bytes(),
            ));
        }
        idx
    } else {
        let base = session_base_index(ctx, session_id);
        ctx.state()
            .next_free_window_index_from(session_id, base)
            .ok_or_else(|| {
                CommandResult::Error(
                    format!("create window failed: couldn't add window -{}", base + 1).into_bytes(),
                )
            })?
    };
    let existing = ctx.state().window_link(session_id, target_idx).is_some();
    let is_current = ctx
        .state()
        .session(session_id)
        .is_some_and(|s| s.current_window_index == target_idx);
    let in_group = ctx.state().session_group_of(session_id).is_some();
    Ok((
        target_idx,
        overwrite && existing && is_current && in_group,
        overwrite && existing,
    ))
}

fn check_new_window_resources(
    ctx: &CommandContext<'_>,
    session_id: SessionId,
    planned_index: u32,
    overwrite: bool,
    spawn_kind: PaneSpawnKind,
) -> Result<(), CommandResult> {
    let existing_link = ctx.state().window_link(session_id, planned_index);
    let replacing = overwrite && existing_link.is_some();
    if !replacing {
        ctx.state()
            .check_new_window_capacity()
            .map_err(|error| state_error_result(&error))?;
        let peer_count = group_member_count(ctx, session_id);
        ctx.state()
            .check_links_capacity(peer_count)
            .map_err(|error| state_error_result(&error))?;
    }
    if spawn_kind == PaneSpawnKind::Normal && !ctx.has_output_room(1) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    if let Some(link) = existing_link
        && overwrite
    {
        let pane_count = ctx.state().window(link.window).map_or(0, |w| w.pane_count);
        if !ctx.has_output_room(pane_count) {
            return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
        }
    }
    Ok(())
}

fn finish_new_window(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    pending: PendingNewWindow,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::Started { pid } => commit_new_window_now(ctx, pending, pid, false),
        CompletionOutcome::Failed { reason } => {
            if pending.target_was_current_in_group {
                ctx.record_difference(QUIRK_GROUP_CURRENT_REPLACEMENT_FAILED_SPAWN);
            } else if pending.would_mutate_on_fail {
                ctx.record_difference(QUIRK_NEW_WINDOW_FAILED_SPAWN_UNTOUCHED);
            }
            CommandResult::Error(prefixed(b"create window failed: ", reason))
        }
        CompletionOutcome::JobFinished { .. }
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
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            CommandResult::Error(b"unexpected completion for pane start".to_vec())
        }
    }
}

fn resolve_commit_new_window_index(
    ctx: &mut CommandContext<'_>,
    pending: &PendingNewWindow,
) -> Result<u32, CommandResult> {
    let shuffled = if pending.wants_shuffle {
        pending.shuffle_anchor.and_then(|anchor| {
            ctx.state_mut()
                .shuffle_window_links_up(pending.session, anchor, pending.before)
                .ok()
                .flatten()
                .map(|outcome| outcome.inserted_index)
        })
    } else {
        None
    };
    if let Some(idx) = shuffled.or(pending.requested_index) {
        return Ok(idx);
    }
    let base = session_base_index(ctx, pending.session);
    ctx.state()
        .next_free_window_index_from(pending.session, base)
        .ok_or_else(|| {
            CommandResult::Error(
                format!("create window failed: couldn't add window -{}", base + 1).into_bytes(),
            )
        })
}

fn check_commit_new_window_room(
    ctx: &CommandContext<'_>,
    pending: &PendingNewWindow,
) -> Result<(), CommandResult> {
    if ctx.state().session(pending.session).is_none() {
        return Ok(());
    }
    let members = collect_group_members_or_self(ctx, pending.session);
    let group_peers = u32::try_from(members.len()).unwrap_or(u32::MAX).max(1);
    let ctrl = clients::control_clients(ctx.stores());
    let attached = clients::attached_control_clients(ctx.stores());
    let shuffled = pending.wants_shuffle
        && pending
            .shuffle_anchor
            .and_then(|anchor| {
                ctx.state()
                    .preview_shuffle_up(pending.session, anchor, pending.before)
            })
            .is_some();
    let mut total = group_peers.saturating_mul(attached);
    if pending.overwrite
        && !shuffled
        && let Some(idx) = pending.requested_index
        && let Some(link) = ctx.state().window_link(pending.session, idx)
    {
        let pane_count = ctx.state().window(link.window).map_or(0, |w| w.pane_count);
        total = total
            .saturating_add(pane_count)
            .saturating_add(group_peers.saturating_mul(attached));
    }
    if pending.detach == DetachMode::Select {
        total = total.saturating_add(group_peers.saturating_mul(ctrl));
    }
    let mut current_windows = Vec::new();
    for sid in members {
        if let Some(sess) = ctx.state().session(sid)
            && let Some(link) = ctx.state().window_link(sid, sess.current_window_index)
            && !current_windows.contains(&link.window)
        {
            current_windows.push(link.window);
        }
    }
    total = total
        .saturating_add(1u32.saturating_add(ctrl))
        .saturating_add(clients::pending_deferred_resize_room(
            ctx.stores(),
            &current_windows,
        ));
    if !ctx.has_output_room(total) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    Ok(())
}

fn commit_new_window_now(
    ctx: &mut CommandContext<'_>,
    pending: PendingNewWindow,
    pid: u32,
    empty: bool,
) -> CommandResult {
    if let Err(result) = check_commit_new_window_room(ctx, &pending) {
        return result;
    }
    let final_index = match resolve_commit_new_window_index(ctx, &pending) {
        Ok(idx) => idx,
        Err(result) => return result,
    };
    let outcome = match ctx.state_mut().commit_new_window_at(
        NewWindowSpec {
            session: pending.session,
            index: final_index,
            window_id: pending.window_id,
            window_name: pending.window_name,
            pane_id: pending.pane_id,
            pid,
            width: pending.width,
            height: pending.height,
            detach: pending.detach,
        },
        pending.overwrite,
        empty,
    ) {
        Ok(outcome) => outcome,
        Err(error) => return state_error_result(&error),
    };
    if outcome.cleared_mark {
        ctx.record_difference(QUIRK_NEW_WINDOW_K_RESURRECTS_MARK);
    }
    let now_ms = ctx.now_ms();
    ctx.state_mut()
        .set_window_timestamps(pending.window_id, now_ms);
    ctx.sync_stores();
    if let Err(result) = apply_spawned_pane_meta(
        ctx,
        pending.pane_id,
        if empty {
            PaneSpawnKind::Empty
        } else {
            PaneSpawnKind::Normal
        },
        pending.start_command,
        pending.start_path.as_deref(),
        &pending.shell,
    ) {
        return result;
    }
    if pending.explicit_window_name {
        ctx.options_mut()
            .set_builtin_scalar(
                Node::Window(OptWindowId(pending.window_id.raw())),
                b"automatic-rename",
                ScalarValue::Flag(false),
            )
            .expect("automatic-rename flag fits option store");
    }
    ctx.emit_closed_panes(&outcome.closed_panes);
    ctx.sync_stores();
    if let Some(template) = pending.print_template {
        return finish_new_window_print(
            ctx,
            pending.session,
            final_index,
            pending.pane_id,
            template,
        );
    }
    CommandResult::Done
}

fn finish_new_window_print(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    window_index: u32,
    pane_id: PaneId,
    template: Vec<u8>,
) -> CommandResult {
    let target = FormatTarget::from_defaults(
        ctx.state(),
        Some(session),
        Some(window_index),
        Some(pane_id),
    )
    .with_client(ctx.target_client());
    match ctx.expand_format(&template, target) {
        Ok(line) => {
            ctx.print_line(line);
            CommandResult::Done
        }
        Err(error) => expand_error_result_with_resume(
            error,
            Box::new(move |ctx| {
                finish_new_window_print(ctx, session, window_index, pane_id, template)
            }),
        ),
    }
}

fn resolve_new_window_dir(
    ctx: &mut CommandContext<'_>,
    session_id: SessionId,
    overwrite: bool,
    planned_index: u32,
    new_window_id: WindowId,
    width: u32,
    height: u32,
) -> Result<Option<Vec<u8>>, CommandResult> {
    let has_explicit = ctx
        .caller()
        .directory
        .as_deref()
        .is_some_and(|d| !d.is_empty())
        || ctx.caller().home.as_deref().is_some_and(|d| !d.is_empty())
        || ctx
            .state()
            .session_cwd(session_id)
            .is_some_and(|d| !d.is_empty())
        || ctx
            .client()
            .and_then(|cid| ctx.state().client(cid))
            .and_then(|c| c.session)
            .and_then(|sid| ctx.state().session_cwd(sid))
            .is_some_and(|d| !d.is_empty());
    let base = resolve_server_client_cwd(ctx, Some(session_id));
    let Some(raw) = ctx.flag_value(b'c').map(<[u8]>::to_vec) else {
        return Ok(has_explicit.then_some(base));
    };
    let replacing_current = overwrite
        && ctx
            .state()
            .session(session_id)
            .is_some_and(|s| s.current_window_index == planned_index);
    let expanded = if replacing_current {
        let extras = [
            (
                b"window_id".to_vec(),
                format!("{new_window_id}").into_bytes(),
            ),
            (
                b"window_index".to_vec(),
                format!("{planned_index}").into_bytes(),
            ),
            (b"window_name".to_vec(), Vec::new()),
            (b"window_panes".to_vec(), b"0".to_vec()),
            (b"window_width".to_vec(), format!("{width}").into_bytes()),
            (b"window_height".to_vec(), format!("{height}").into_bytes()),
            (b"window_active".to_vec(), b"1".to_vec()),
            (b"window_zoomed_flag".to_vec(), b"0".to_vec()),
            (b"window_linked".to_vec(), b"0".to_vec()),
            (b"window_linked_sessions".to_vec(), b"1".to_vec()),
            (b"window_active_sessions".to_vec(), b"1".to_vec()),
        ];
        let mut target = FormatTarget::empty()
            .with_client(ctx.client())
            .with_extra_formats(&extras);
        target.session = Some(session_id);
        ctx.expand_format(&raw, target)
            .map_err(expand_error_result)?
    } else {
        let target = FormatTarget::from_defaults(ctx.state(), Some(session_id), None, None)
            .with_client(ctx.client());
        ctx.expand_format(&raw, target)
            .map_err(expand_error_result)?
    };
    Ok(Some(join_relative_dir(
        ctx.stores().paths,
        &expanded,
        &base,
    )))
}

fn exec_kill_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let filter = ctx.flag_value(b'f').map(<[u8]>::to_vec);
    if filter.is_some() && !ctx.has_flag(b'a') {
        return CommandResult::Error(b"-f only valid with -a".to_vec());
    }
    if !ctx.has_flag(b'a') {
        let window = ctx
            .target()
            .window
            .expect("resolved window target has window");
        return kill_single_window_command(ctx, window);
    }
    exec_kill_window_all(ctx, filter.as_deref())
}

pub(crate) fn kill_single_window_command(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
) -> CommandResult {
    let (panes, exit_room) = estimate_window_kill_rooms(ctx, window);
    if let Err(result) = check_kill_rooms(ctx, panes, exit_room) {
        return result;
    }
    let mut closed_panes = Vec::new();
    let mut ended_clients = Vec::new();
    let mut affected = Vec::new();
    if let Err(result) = kill_window_across_sessions(
        ctx,
        window,
        &mut closed_panes,
        &mut ended_clients,
        &mut affected,
    ) {
        return result;
    }
    renumber_sessions_or_groups_if_enabled(ctx, &affected);
    let (stores, output, next_req) = ctx.client_parts();
    clients::recalculate_sizes_now(stores, output, next_req, false);
    emit_kill_effects(ctx, &closed_panes, &ended_clients);
    CommandResult::Done
}

fn exec_kill_window_all(ctx: &mut CommandContext<'_>, filter: Option<&[u8]>) -> CommandResult {
    let session = ctx
        .target()
        .session
        .expect("resolved window target has session");
    let keep_index = ctx
        .target()
        .link
        .expect("resolved window target has link")
        .index;
    let keep_window = ctx
        .target()
        .window
        .expect("resolved window target has window");
    let link_count = ctx.state().session(session).map_or(0, |s| s.window_count);
    if link_count <= 1 {
        return CommandResult::Done;
    }
    if let Some(raw_filter) = filter
        && let Err(error) = ctx.validate_format(raw_filter)
    {
        return expand_error_result(error);
    }
    let mut killed_windows = Vec::new();
    for link in ctx.collect_session_links_scratch(session) {
        if link.window != keep_window && !killed_windows.contains(&link.window) {
            killed_windows.push(link.window);
        }
    }
    let victim_sessions = sessions_emptied_by_windows(ctx, &killed_windows);
    let killed_panes = windows_total_panes(ctx, &killed_windows);
    let exit_room =
        clients::sessions_clients_exit_room(ctx.stores(), &victim_sessions, ctx.guard_client());
    let overhead = killed_windows
        .iter()
        .map(|&window| unzoom_notification_room(ctx, window))
        .fold(kill_window_all_ordinary_overhead(ctx), u32::saturating_add);
    if let Err(result) = check_kill_rooms(ctx, killed_panes.saturating_add(overhead), exit_room) {
        return result;
    }
    let max_iters = ctx.state().session(session).map_or(0, |s| s.window_count);
    resume_kill_window_all(
        ctx,
        KillWindowAllState {
            session,
            keep_index,
            keep_window,
            filter: filter.map(<[u8]>::to_vec),
            remaining_iters: max_iters,
        },
    )
}

struct KillWindowAllState {
    session: SessionId,
    keep_index: u32,
    keep_window: WindowId,
    filter: Option<Vec<u8>>,
    remaining_iters: u32,
}

fn pause_kill_window_all(
    ctx: &mut CommandContext<'_>,
    queries: Vec<crate::io::PaneFactQuery>,
    state: KillWindowAllState,
    closed_panes: &[PaneId],
    ended_clients: &[ClientId],
) -> CommandResult {
    flush_kill_window_all_partial(ctx, closed_panes, ended_clients);
    CommandResult::NeedFacts {
        queries,
        resume: Some(Box::new(move |ctx| resume_kill_window_all(ctx, state))),
        trace: Vec::new(),
    }
}

fn flush_kill_window_all_partial(
    ctx: &mut CommandContext<'_>,
    closed_panes: &[PaneId],
    ended_clients: &[ClientId],
) {
    if closed_panes.is_empty() && ended_clients.is_empty() {
        return;
    }
    let (stores, output, next_req) = ctx.client_parts();
    clients::recalculate_sizes_now(stores, output, next_req, false);
    emit_kill_effects(ctx, closed_panes, ended_clients);
    clients::release_exits_before_wait(ctx.stores_mut(), ended_clients);
}

fn resume_kill_window_all(
    ctx: &mut CommandContext<'_>,
    mut state: KillWindowAllState,
) -> CommandResult {
    let mut closed_panes = Vec::new();
    let mut ended_clients = Vec::new();
    let mut ignored_affected = Vec::new();
    while state.remaining_iters > 0 {
        let next_wid = match find_next_filtered_other_window(
            ctx,
            state.session,
            state.keep_window,
            state.filter.as_deref(),
        ) {
            Ok(Some(wid)) => wid,
            Ok(None) => break,
            Err(CommandResult::NeedFacts { queries, .. }) => {
                return pause_kill_window_all(ctx, queries, state, &closed_panes, &ended_clients);
            }
            Err(result) => {
                flush_kill_window_all_partial(ctx, &closed_panes, &ended_clients);
                return result;
            }
        };
        state.remaining_iters -= 1;
        if let Err(result) = kill_window_across_sessions(
            ctx,
            next_wid,
            &mut closed_panes,
            &mut ended_clients,
            &mut ignored_affected,
        ) {
            flush_kill_window_all_partial(ctx, &closed_panes, &ended_clients);
            return result;
        }
        flush_control_events(ctx);
    }
    match handle_kill_window_all_duplicates(
        ctx,
        state.session,
        state.keep_index,
        state.keep_window,
        state.filter.as_deref(),
        &mut closed_panes,
    ) {
        Ok(()) => {}
        Err(CommandResult::NeedFacts { queries, .. }) => {
            state.remaining_iters = 0;
            return pause_kill_window_all(ctx, queries, state, &closed_panes, &ended_clients);
        }
        Err(result) => {
            flush_kill_window_all_partial(ctx, &closed_panes, &ended_clients);
            return result;
        }
    }
    renumber_all_sessions(ctx);
    let (stores, output, next_req) = ctx.client_parts();
    clients::recalculate_sizes_now(stores, output, next_req, false);
    emit_kill_effects(ctx, &closed_panes, &ended_clients);
    CommandResult::Done
}

fn find_next_filtered_other_window(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    keep_window: WindowId,
    filter: Option<&[u8]>,
) -> Result<Option<WindowId>, CommandResult> {
    if ctx.state().session(session).is_none() {
        return Ok(None);
    }
    let links = ctx.collect_session_links_scratch(session);
    for link in links {
        if link.window == keep_window {
            continue;
        }
        if matches_window_filter(ctx, session, link.index, filter)? {
            return Ok(Some(link.window));
        }
    }
    Ok(None)
}

fn handle_kill_window_all_duplicates(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    keep_index: u32,
    keep_window: WindowId,
    filter: Option<&[u8]>,
    closed_panes: &mut Vec<PaneId>,
) -> Result<(), CommandResult> {
    if ctx.state().session(session).is_none() {
        return Ok(());
    }
    let links = ctx.collect_session_links_scratch(session);
    let mut same_window_indices = Vec::new();
    let mut any_matches = false;
    for link in links {
        if link.window != keep_window {
            continue;
        }
        same_window_indices.push(link.index);
        if matches_window_filter(ctx, session, link.index, filter)? {
            any_matches = true;
        }
    }
    if same_window_indices.len() <= 1 || !any_matches {
        return Ok(());
    }
    for idx in same_window_indices {
        if idx != keep_index {
            let _ = ctx
                .state_mut()
                .detach_single_link(session, idx, closed_panes)
                .map_err(|error| state_error_result(&error))?;
        }
    }
    ctx.state_mut()
        .select_window_index(session, keep_index)
        .map_err(|error| state_error_result(&error))?;
    ctx.record_difference(QUIRK_KILL_WINDOW_ALL_DOUBLE_LINK);
    Ok(())
}

fn kill_window_across_sessions(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    closed_panes: &mut Vec<PaneId>,
    ended_clients: &mut Vec<ClientId>,
    affected_sessions: &mut Vec<SessionId>,
) -> Result<(), CommandResult> {
    if ctx
        .state_mut()
        .unzoom_window(window)
        .map_err(|error| state_error_result(&error))?
    {
        flush_control_events(ctx);
    }
    let mut hosts = Vec::new();
    ctx.state().collect_window_sessions(window, &mut hosts);
    for sid in hosts {
        if ctx.state().session(sid).is_none() || ctx.state().window(window).is_none() {
            continue;
        }
        let links = ctx.collect_session_links_scratch(sid);
        let matching: Vec<u32> = links
            .iter()
            .filter(|link| link.window == window)
            .map(|link| link.index)
            .collect();
        if matching.is_empty() {
            continue;
        }
        if matching.len() == links.len() {
            for &idx in &matching[..matching.len() - 1] {
                let _ = ctx
                    .state_mut()
                    .detach_single_link(sid, idx, closed_panes)
                    .map_err(|error| state_error_result(&error))?;
            }
            destroy_session_group_with_disposition(ctx, sid, closed_panes, ended_clients)?;
            continue;
        }
        for idx in matching {
            let _ = ctx
                .state_mut()
                .detach_single_link(sid, idx, closed_panes)
                .map_err(|error| state_error_result(&error))?;
        }
        if !affected_sessions.contains(&sid) {
            affected_sessions.push(sid);
        }
    }
    if ctx.state().window(window).is_some() {
        let mut extra = Vec::new();
        ctx.state_mut()
            .kill_window(window, &mut extra)
            .map_err(|error| state_error_result(&error))?;
        closed_panes.extend(extra);
    }
    Ok(())
}

fn exec_unlink_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let session = ctx
        .target()
        .session
        .expect("resolved window target has session");
    let link_index = ctx
        .target()
        .link
        .expect("resolved window target has link")
        .index;
    let window = ctx
        .target()
        .window
        .expect("resolved window target has window");
    if !ctx.has_flag(b'k') {
        let total_links = ctx.state().window_link_count(window).unwrap_or(0);
        let group_size = group_member_count(ctx, session);
        if total_links == group_size {
            return CommandResult::Error(b"window only linked to one session".to_vec());
        }
    }
    let session_link_count = ctx.state().session(session).map_or(0, |s| s.window_count);
    let (panes, exit_room) = estimate_unlink_window_rooms(ctx, session, window, session_link_count);
    if let Err(result) = check_kill_rooms(ctx, panes, exit_room) {
        return result;
    }
    let mut closed_panes = Vec::new();
    let mut ended_clients = Vec::new();
    if session_link_count <= 1 {
        if let Err(result) = destroy_session_group_with_disposition(
            ctx,
            session,
            &mut closed_panes,
            &mut ended_clients,
        ) {
            return result;
        }
    } else if let Err(error) =
        ctx.state_mut()
            .detach_single_link(session, link_index, &mut closed_panes)
    {
        return state_error_result(&error);
    }
    let (stores, output, next_req) = ctx.client_parts();
    clients::recalculate_sizes_now(stores, output, next_req, false);
    emit_kill_effects(ctx, &closed_panes, &ended_clients);
    CommandResult::Done
}

fn estimate_unlink_window_rooms(
    ctx: &CommandContext<'_>,
    session: SessionId,
    window: WindowId,
    session_link_count: u32,
) -> (u32, clients::ClientExitRoom) {
    if session_link_count <= 1 {
        let members = collect_group_members_or_self(ctx, session);
        return (
            sessions_total_panes(ctx, &members).saturating_add(
                clients::kill_sessions_ordinary_overhead(ctx.stores(), &members),
            ),
            clients::sessions_clients_exit_room(ctx.stores(), &members, ctx.guard_client()),
        );
    }
    let mut links = Vec::new();
    ctx.state().collect_session_links(session, &mut links);
    let next_windows: Vec<WindowId> = links
        .iter()
        .map(|l| l.window)
        .filter(|&wid| wid != window)
        .collect();
    let overhead = clients::attached_control_clients(ctx.stores())
        .saturating_add(clients::control_clients(ctx.stores()))
        .saturating_add(clients::pending_deferred_resize_room(
            ctx.stores(),
            &next_windows,
        ));
    (
        ctx.state()
            .window(window)
            .map_or(0, |w| w.pane_count)
            .saturating_add(overhead),
        clients::ClientExitRoom::default(),
    )
}

fn exec_link_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let target = *ctx.target();
    exec_relocate_window(ctx, target, false)
}

fn exec_move_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.has_flag(b'r') {
        return exec_move_window_renumber(ctx);
    }
    let raw_target = ctx.flag_value(b't').map(<[u8]>::to_vec);
    let target = match ctx.resolve_target(
        raw_target.as_deref(),
        FindType::Window,
        FindFlags::WINDOW_INDEX,
    ) {
        Ok(fs) => fs,
        Err(TargetResolveError::Tmux(message)) => return CommandResult::Error(message),
        Err(TargetResolveError::NotBuilt(reason)) => return CommandResult::NotBuilt(reason),
    };
    exec_relocate_window(ctx, target, true)
}

fn exec_move_window_renumber(ctx: &mut CommandContext<'_>) -> CommandResult {
    let raw_target = ctx.flag_value(b't').map(<[u8]>::to_vec);
    let target =
        match ctx.resolve_target(raw_target.as_deref(), FindType::Session, FindFlags::QUIET) {
            Ok(fs) => fs,
            Err(TargetResolveError::Tmux(_)) => return CommandResult::QuietError,
            Err(TargetResolveError::NotBuilt(reason)) => return CommandResult::NotBuilt(reason),
        };
    let sid = target.session.expect("resolved session target has session");
    let base = session_base_index(ctx, sid);
    let members = collect_group_members_or_self(ctx, sid);
    let mut any_peer_changed = false;
    let mut double_link = false;
    let mut curw_in_lastw = false;
    for member in &members {
        let outcome = match ctx.state_mut().renumber_session_windows(*member, base) {
            Ok(outcome) => outcome,
            Err(error) => return state_error_result(&error),
        };
        if *member != sid && outcome.changed {
            any_peer_changed = true;
        }
        double_link |= outcome.double_link_in_last_links;
        curw_in_lastw |= outcome.curw_window_in_last_links;
    }
    if members.len() > 1 && any_peer_changed {
        ctx.record_difference(QUIRK_GROUP_MOVE_WINDOW_R_DESYNC);
    }
    if double_link {
        ctx.record_difference(QUIRK_MOVE_WINDOW_R_DOUBLE_LINK_HANG);
    } else if curw_in_lastw {
        ctx.record_difference(QUIRK_MOVE_WINDOW_R_CURW_IN_LASTW);
    }
    ctx.stores_mut().mark_status_session(sid);
    CommandResult::Done
}

fn exec_relocate_window(
    ctx: &mut CommandContext<'_>,
    target: FindState,
    is_move: bool,
) -> CommandResult {
    match prepare_relocate_window(ctx, target, is_move) {
        Ok(spec) => commit_relocate_window(ctx, spec),
        Err(result) => result,
    }
}

fn prepare_relocate_window(
    ctx: &mut CommandContext<'_>,
    target: FindState,
    is_move: bool,
) -> Result<RelocateCommitSpec, CommandResult> {
    let src_session = ctx.source().session.expect("resolved source has session");
    let mut src_index = ctx.source().link.expect("resolved source has link").index;
    let src_window = ctx.source().window.expect("resolved source has window");
    let dst_session = target.session.expect("resolved target has session");
    let kflag = ctx.has_flag(b'k');
    let dflag = ctx.has_flag(b'd');
    let before = ctx.has_flag(b'b');
    let wants_shuffle = ctx.has_flag(b'a') || before;
    let shuffle_anchor = target.link.map(|l| l.index).or_else(|| {
        ctx.state()
            .session(dst_session)
            .map(|s| s.current_window_index)
    });
    let side = if before {
        ShuffleSide::Before
    } else {
        ShuffleSide::After
    };
    check_relocate_same_group(
        ctx,
        src_session,
        dst_session,
        wants_shuffle.then_some((shuffle_anchor, side)),
    )?;
    let (dst_index, shuffle_plan) = plan_relocate_destination(
        ctx,
        dst_session,
        src_window,
        u32::try_from(target.index).ok(),
        shuffle_anchor,
        wants_shuffle,
        before,
        kflag,
    )?;
    check_relocate_resources(
        ctx,
        RelocateCheckSpec {
            src_session,
            src_window,
            dst_session,
            dst_index,
            overwrite: kflag,
            detach: dflag,
            is_move,
        },
    )?;
    apply_relocate_shuffle(
        ctx,
        src_session,
        dst_session,
        &mut src_index,
        side,
        shuffle_plan,
    )?;
    Ok(RelocateCommitSpec {
        src_session,
        src_index,
        dst_session,
        dst_index,
        overwrite: kflag,
        detach: detach_mode(dflag),
        had_source_flag: ctx.has_flag(b's'),
        is_move,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "validates relocation target slot before mutating state"
)]
fn plan_relocate_destination(
    ctx: &CommandContext<'_>,
    dst_session: SessionId,
    src_window: WindowId,
    raw_idx: Option<u32>,
    shuffle_anchor: Option<u32>,
    wants_shuffle: bool,
    before: bool,
    kflag: bool,
) -> Result<(u32, Option<(u32, multiplexer_state::ShuffleOutcome)>), CommandResult> {
    if wants_shuffle {
        let Some(anchor) = shuffle_anchor else {
            return Err(CommandResult::QuietError);
        };
        let Some(outcome) = ctx.state().preview_shuffle_up(dst_session, anchor, before) else {
            return Err(CommandResult::QuietError);
        };
        return Ok((outcome.inserted_index, Some((anchor, outcome))));
    }
    let dst_index = if let Some(idx) = raw_idx {
        if idx > WINDOW_INDEX_MAX {
            return Err(CommandResult::Error(
                format!("index in use: {idx}").into_bytes(),
            ));
        }
        idx
    } else {
        let base = session_base_index(ctx, dst_session);
        ctx.state()
            .next_free_window_index_from(dst_session, base)
            .ok_or_else(|| {
                CommandResult::Error(format!("index in use: -{}", base + 1).into_bytes())
            })?
    };
    if let Some(existing) = ctx.state().window_link(dst_session, dst_index) {
        if existing.window == src_window {
            return Err(CommandResult::Error(
                format!("same index: {dst_index}").into_bytes(),
            ));
        }
        if !kflag {
            return Err(CommandResult::Error(
                format!("index in use: {dst_index}").into_bytes(),
            ));
        }
    }
    Ok((dst_index, None))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShuffleSide {
    Before,
    After,
}

fn apply_relocate_shuffle(
    ctx: &mut CommandContext<'_>,
    src_session: SessionId,
    dst_session: SessionId,
    src_index: &mut u32,
    side: ShuffleSide,
    shuffle_plan: Option<(u32, multiplexer_state::ShuffleOutcome)>,
) -> Result<(), CommandResult> {
    if let Some((anchor, outcome)) = shuffle_plan {
        ctx.state_mut()
            .shuffle_window_links_up(dst_session, anchor, side == ShuffleSide::Before)
            .map_err(|error| state_error_result(&error))?;
        if src_session == dst_session
            && *src_index >= outcome.inserted_index
            && *src_index < outcome.gap_index
        {
            *src_index += 1;
        }
    }
    Ok(())
}

fn check_relocate_same_group(
    ctx: &mut CommandContext<'_>,
    src_session: SessionId,
    dst_session: SessionId,
    shuffle: Option<(Option<u32>, ShuffleSide)>,
) -> Result<(), CommandResult> {
    if !sessions_in_same_group(ctx, src_session, dst_session) {
        return Ok(());
    }
    if let Some((anchor, side)) = shuffle
        && anchor
            .and_then(|a| {
                ctx.state()
                    .preview_shuffle_up(dst_session, a, side == ShuffleSide::Before)
            })
            .is_some()
    {
        ctx.record_difference(QUIRK_GROUP_MOVE_WINDOW_B_SAME_GROUP);
    }
    Err(CommandResult::Error(b"sessions are grouped".to_vec()))
}

#[derive(Clone, Copy)]
struct RelocateCheckSpec {
    src_session: SessionId,
    src_window: WindowId,
    dst_session: SessionId,
    dst_index: u32,
    overwrite: bool,
    detach: bool,
    is_move: bool,
}

fn check_relocate_resources(
    ctx: &CommandContext<'_>,
    spec: RelocateCheckSpec,
) -> Result<(), CommandResult> {
    let existing = ctx.state().window_link(spec.dst_session, spec.dst_index);
    let replacing = spec.overwrite && existing.is_some();
    let dst_peers = group_member_count(ctx, spec.dst_session);
    if !replacing {
        ctx.state()
            .check_links_capacity(dst_peers)
            .map_err(|error| state_error_result(&error))?;
    }
    let mut panes = existing
        .filter(|_| spec.overwrite)
        .and_then(|link| ctx.state().window(link.window))
        .map_or(0, |w| w.pane_count);
    let mut exit_room = clients::ClientExitRoom::default();
    let attached = clients::attached_control_clients(ctx.stores());
    let unguarded = clients::control_clients(ctx.stores());
    let src_peers = group_member_count(ctx, spec.src_session);
    let link_notes = attached.saturating_mul(dst_peers.saturating_mul(1 + u32::from(replacing)));
    panes = panes.saturating_add(link_notes);
    if !spec.detach {
        panes = panes.saturating_add(unguarded.saturating_mul(dst_peers));
    }
    panes = panes
        .saturating_add(clients::window_resize_room_in_session(
            ctx.stores(),
            spec.src_window,
            spec.dst_session,
        ))
        .saturating_add(clients::pending_deferred_resize_room(ctx.stores(), &[]));
    if spec.is_move {
        if ctx
            .state()
            .session(spec.src_session)
            .is_some_and(|s| s.window_count <= 1)
        {
            let members = collect_group_members_or_self(ctx, spec.src_session);
            panes = panes
                .saturating_add(sessions_total_panes(ctx, &members))
                .saturating_add(clients::kill_sessions_ordinary_overhead(
                    ctx.stores(),
                    &members,
                ));
            exit_room =
                clients::sessions_clients_exit_room(ctx.stores(), &members, ctx.guard_client());
        } else {
            let mut links = Vec::new();
            ctx.state()
                .collect_session_links(spec.src_session, &mut links);
            let next_windows: Vec<WindowId> = links
                .iter()
                .map(|l| l.window)
                .filter(|&wid| wid != spec.src_window)
                .collect();
            panes = panes
                .saturating_add(attached.saturating_mul(src_peers))
                .saturating_add(unguarded.saturating_mul(src_peers))
                .saturating_add(clients::pending_deferred_resize_room(
                    ctx.stores(),
                    &next_windows,
                ));
        }
    }
    check_kill_rooms(ctx, panes, exit_room)
}

fn commit_relocate_window(ctx: &mut CommandContext<'_>, spec: RelocateCommitSpec) -> CommandResult {
    let mut link_outcome = match ctx.state_mut().link_window_at(LinkWindowSpec {
        source_session: spec.src_session,
        source_index: spec.src_index,
        dest_session: spec.dst_session,
        dest_index: spec.dst_index,
        overwrite: spec.overwrite,
        detach: spec.detach,
        is_move: spec.is_move,
    }) {
        Ok(outcome) => outcome,
        Err(error) => return state_error_result(&error),
    };
    if link_outcome.kept_mark_across_sessions {
        ctx.record_difference(QUIRK_LINK_WINDOW_BREAKS_MARK);
    }
    let mut ended_clients = Vec::new();
    if spec.is_move {
        flush_control_events(ctx);
        let src_count = ctx
            .state()
            .session(spec.src_session)
            .map_or(0, |s| s.window_count);
        if src_count <= 1 {
            if let Err(result) = destroy_session_group_with_disposition(
                ctx,
                spec.src_session,
                &mut link_outcome.closed_panes,
                &mut ended_clients,
            ) {
                return result;
            }
        } else if let Err(error) = ctx.state_mut().detach_single_link(
            spec.src_session,
            spec.src_index,
            &mut link_outcome.closed_panes,
        ) {
            return state_error_result(&error);
        }
    }
    if !spec.had_source_flag
        && ctx.state().session(spec.src_session).is_some()
        && session_renumber_windows(ctx, spec.src_session)
    {
        renumber_after_implicit_move(ctx, spec.src_session);
    }
    let (stores, output, next_req) = ctx.client_parts();
    clients::recalculate_sizes_now(stores, output, next_req, false);
    emit_kill_effects(ctx, &link_outcome.closed_panes, &ended_clients);
    CommandResult::Done
}

fn renumber_after_implicit_move(ctx: &mut CommandContext<'_>, src_session: SessionId) {
    let base = session_base_index(ctx, src_session);
    let members = collect_group_members_or_self(ctx, src_session);
    let mut any_peer_changed = false;
    let mut double_link = false;
    let mut curw_in_lastw = false;
    for member in &members {
        if let Ok(outcome) = ctx.state_mut().renumber_session_windows(*member, base) {
            if *member != src_session && outcome.changed {
                any_peer_changed = true;
            }
            double_link |= outcome.double_link_in_last_links;
            curw_in_lastw |= outcome.curw_window_in_last_links;
        }
    }
    if members.len() > 1 && any_peer_changed {
        ctx.record_difference(QUIRK_GROUP_MOVE_WINDOW_IMPLICIT_RENUMBER);
    }
    if double_link {
        if members.len() > 1 {
            ctx.record_difference(QUIRK_GROUP_REKEY_HISTORY_ALIAS_HANG);
        } else {
            ctx.record_difference(QUIRK_MOVE_WINDOW_R_DOUBLE_LINK_HANG);
        }
    } else if curw_in_lastw {
        ctx.record_difference(QUIRK_MOVE_WINDOW_R_CURW_IN_LASTW);
    }
}

fn exec_swap_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let src_session = ctx.source().session.expect("resolved source has session");
    let src_index = ctx.source().link.expect("resolved source has link").index;
    let src_window = ctx.source().window.expect("resolved source has window");
    let dst_session = ctx.target().session.expect("resolved target has session");
    let dst_index = ctx.target().link.expect("resolved target has link").index;
    let dst_window = ctx.target().window.expect("resolved target has window");
    if sessions_in_same_group(ctx, src_session, dst_session) {
        return CommandResult::Error(b"can't move window, sessions are grouped".to_vec());
    }
    if src_window == dst_window {
        return CommandResult::Done;
    }
    let select = ctx.has_flag(b'd');
    let select_sessions = if select {
        if src_session == dst_session {
            1u32
        } else {
            2u32
        }
    } else {
        0u32
    };
    let swap_need = clients::control_clients(ctx.stores())
        .saturating_mul(select_sessions)
        .saturating_add(clients::window_resize_room_in_session(
            ctx.stores(),
            src_window,
            dst_session,
        ))
        .saturating_add(clients::window_resize_room_in_session(
            ctx.stores(),
            dst_window,
            src_session,
        ))
        .saturating_add(clients::pending_deferred_resize_room(ctx.stores(), &[]));
    if !ctx.has_output_room(swap_need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let outcome = match ctx.state_mut().swap_window_links(
        src_session,
        src_index,
        dst_session,
        dst_index,
        select,
    ) {
        Ok(outcome) => outcome,
        Err(error) => return state_error_result(&error),
    };
    if outcome.fixed_mark {
        ctx.record_difference(QUIRK_SWAP_WINDOW_BREAKS_TARGET_MARK);
    }
    CommandResult::Done
}

fn touch_current_window_activity(ctx: &mut CommandContext<'_>, session: SessionId) {
    let now_ms = ctx.now_ms();
    if let Some(idx) = ctx.state().session(session).map(|s| s.current_window_index)
        && let Some(link) = ctx.state().window_link(session, idx)
    {
        ctx.state_mut().touch_window_activity(link.window, now_ms);
    }
}

fn select_window_ordinary_room(ctx: &CommandContext<'_>, session: SessionId) -> u32 {
    let mut links = Vec::new();
    ctx.state().collect_session_links(session, &mut links);
    let mut session_windows = Vec::new();
    for l in links {
        if !session_windows.contains(&l.window) {
            session_windows.push(l.window);
        }
    }
    clients::control_clients(ctx.stores()).saturating_add(clients::pending_deferred_resize_room(
        ctx.stores(),
        &session_windows,
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RelativeWindowNav {
    Next,
    Previous,
    Last,
}

fn exec_select_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let kind = ctx.command().kind;
    let session = ctx.target().session.expect("resolved target has session");
    if !ctx.has_output_room(select_window_ordinary_room(ctx, session)) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let nav = if kind == CommandKind::NextWindow || ctx.has_flag(b'n') {
        Some(RelativeWindowNav::Next)
    } else if kind == CommandKind::PreviousWindow || ctx.has_flag(b'p') {
        Some(RelativeWindowNav::Previous)
    } else if kind == CommandKind::LastWindow || ctx.has_flag(b'l') {
        Some(RelativeWindowNav::Last)
    } else {
        None
    };
    if let Some(nav) = nav {
        return exec_select_window_relative(ctx, session, nav);
    }
    let target_index = ctx
        .target()
        .link
        .expect("resolved window target has link")
        .index;
    let is_current = ctx
        .state()
        .session(session)
        .is_some_and(|s| s.current_window_index == target_index);
    if ctx.has_flag(b'T') && is_current {
        return match ctx.state_mut().last_window(session) {
            Ok(true) => {
                touch_current_window_activity(ctx, session);
                CommandResult::Done
            }
            Ok(false) => CommandResult::Error(b"no last window".to_vec()),
            Err(error) => state_error_result(&error),
        };
    }
    match ctx.state_mut().select_window_index(session, target_index) {
        Ok(_) => {
            touch_current_window_activity(ctx, session);
            CommandResult::Done
        }
        Err(error) => state_error_result(&error),
    }
}

fn exec_select_window_relative(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    nav: RelativeWindowNav,
) -> CommandResult {
    let alert_only = ctx.has_flag(b'a');
    match nav {
        RelativeWindowNav::Next => {
            if alert_only {
                return select_alerted_window(ctx, session, true);
            }
            match ctx.state_mut().next_window(session, false) {
                Ok(true) => {
                    touch_current_window_activity(ctx, session);
                    CommandResult::Done
                }
                Ok(false) => CommandResult::Error(b"no next window".to_vec()),
                Err(error) => state_error_result(&error),
            }
        }
        RelativeWindowNav::Previous => {
            if alert_only {
                return select_alerted_window(ctx, session, false);
            }
            match ctx.state_mut().previous_window(session, false) {
                Ok(true) => {
                    touch_current_window_activity(ctx, session);
                    CommandResult::Done
                }
                Ok(false) => CommandResult::Error(b"no previous window".to_vec()),
                Err(error) => state_error_result(&error),
            }
        }
        RelativeWindowNav::Last => match ctx.state_mut().last_window(session) {
            Ok(true) => {
                touch_current_window_activity(ctx, session);
                CommandResult::Done
            }
            Ok(false) => CommandResult::Error(b"no last window".to_vec()),
            Err(error) => state_error_result(&error),
        },
    }
}

fn select_alerted_window(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    next: bool,
) -> CommandResult {
    let err_msg = if next {
        b"no next window".as_slice()
    } else {
        b"no previous window".as_slice()
    };
    let Some(cur_idx) = ctx.state().session(session).map(|s| s.current_window_index) else {
        return CommandResult::Error(err_msg.to_vec());
    };
    let links = ctx.collect_session_links_scratch(session);
    let Some(cur_pos) = links.iter().position(|link| link.index == cur_idx) else {
        return CommandResult::Error(err_msg.to_vec());
    };
    let has_alert = |idx: u32| {
        !ctx.stores()
            .alerts
            .window_alert_flags(session, idx)
            .is_empty()
            || ctx
                .state()
                .link_alert_flags(session, idx)
                .is_some_and(|flags| !flags.is_empty())
    };
    let chosen = if next {
        links[cur_pos + 1..]
            .iter()
            .chain(links[..cur_pos].iter())
            .find(|link| has_alert(link.index))
            .map(|link| link.index)
    } else {
        links[..cur_pos]
            .iter()
            .rev()
            .chain(links[cur_pos + 1..].iter().rev())
            .find(|link| has_alert(link.index))
            .map(|link| link.index)
    };
    let Some(target_index) = chosen else {
        return CommandResult::Error(err_msg.to_vec());
    };
    match ctx.state_mut().select_window_index(session, target_index) {
        Ok(true) => {
            touch_current_window_activity(ctx, session);
            CommandResult::Done
        }
        Ok(false) => CommandResult::Error(err_msg.to_vec()),
        Err(error) => state_error_result(&error),
    }
}

fn exec_rename_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let window_id = ctx
        .target()
        .window
        .expect("resolved window target has window");
    let Some(raw) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"missing window name".to_vec());
    };
    let format_target =
        FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let expanded = match ctx.expand_format(&raw, format_target) {
        Ok(value) => value,
        Err(error) => return expand_error_result(error),
    };
    if let Err(result) = enforce_name_limit(ctx, "window", expanded.len()) {
        return result;
    }
    if !check_name(&expanded) {
        return CommandResult::Error(prefixed(b"invalid window name: ", &expanded));
    }
    let cleaned = clean_name(&expanded);
    if let Err(result) = enforce_name_limit(ctx, "window", cleaned.len()) {
        return result;
    }
    if let Err(error) = ctx.state_mut().rename_window(window_id, cleaned) {
        return state_error_result(&error);
    }
    ctx.options_mut()
        .set_builtin_scalar(
            Node::Window(OptWindowId(window_id.raw())),
            b"automatic-rename",
            ScalarValue::Flag(false),
        )
        .expect("automatic-rename flag fits option store");
    CommandResult::Done
}

fn exec_rename_session(ctx: &mut CommandContext<'_>) -> CommandResult {
    let session_id = ctx
        .target()
        .session
        .expect("resolved session target has session");
    let Some(raw) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"missing session name".to_vec());
    };
    let format_target =
        FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let expanded = match ctx.expand_format(&raw, format_target) {
        Ok(value) => value,
        Err(error) => return expand_error_result(error),
    };
    if let Err(result) = enforce_name_limit(ctx, "session", expanded.len()) {
        return result;
    }
    if !check_name(&expanded) {
        return CommandResult::Error(prefixed(b"invalid session name: ", &expanded));
    }
    let cleaned = clean_name(&expanded);
    if let Err(result) = enforce_name_limit(ctx, "session", cleaned.len()) {
        return result;
    }
    if ctx
        .state()
        .session(session_id)
        .is_some_and(|s| s.name == cleaned.as_slice())
    {
        return CommandResult::Done;
    }
    if ctx.state().session_by_name(&cleaned).is_some() {
        return CommandResult::Error(prefixed(b"duplicate session: ", &cleaned));
    }
    match ctx.state_mut().rename_session(session_id, cleaned) {
        Ok(()) => CommandResult::Done,
        Err(error) => state_error_result(&error),
    }
}

fn exec_kill_session(ctx: &mut CommandContext<'_>) -> CommandResult {
    let filter = ctx.flag_value(b'f').map(<[u8]>::to_vec);
    if filter.is_some() && (!ctx.has_flag(b'a') || ctx.has_flag(b'C')) {
        return CommandResult::Error(b"-f only valid with -a".to_vec());
    }
    let target_sid = ctx
        .target()
        .session
        .expect("resolved session target has session");
    if ctx.has_flag(b'C') {
        return match ctx.state_mut().clear_session_alerts(target_sid) {
            Ok(()) => CommandResult::Done,
            Err(error) => state_error_result(&error),
        };
    }
    let victims_for_room: Vec<SessionId> = if ctx.has_flag(b'a') {
        ctx.collect_sessions_scratch()
            .into_iter()
            .filter(|&id| id != target_sid)
            .collect()
    } else if ctx.has_flag(b'g') {
        collect_group_members_or_self(ctx, target_sid)
    } else {
        vec![target_sid]
    };
    let victim_panes = sessions_total_panes(ctx, &victims_for_room);
    let exit_room =
        clients::sessions_clients_exit_room(ctx.stores(), &victims_for_room, ctx.guard_client());
    let overhead = clients::kill_sessions_ordinary_overhead(ctx.stores(), &victims_for_room);
    if let Err(result) = check_kill_rooms(ctx, victim_panes.saturating_add(overhead), exit_room) {
        return result;
    }
    if ctx.has_flag(b'a') {
        return exec_kill_session_all(ctx, target_sid, filter);
    }
    let victims = if ctx.has_flag(b'g') {
        collect_group_members_or_self(ctx, target_sid)
    } else {
        vec![target_sid]
    };
    let mut closed_panes = Vec::new();
    let mut ended_clients = Vec::new();
    if let Err(result) =
        destroy_sessions_with_disposition(ctx, &victims, &mut closed_panes, &mut ended_clients)
    {
        return result;
    }
    emit_kill_effects(ctx, &closed_panes, &ended_clients);
    CommandResult::Done
}

fn exec_kill_session_all(
    ctx: &mut CommandContext<'_>,
    keep: SessionId,
    filter: Option<Vec<u8>>,
) -> CommandResult {
    let all = ctx.collect_sessions_scratch();
    let candidates: Vec<SessionId> = all.into_iter().filter(|&id| id != keep).collect();
    if candidates.is_empty() {
        return CommandResult::Done;
    }
    if let Some(ref raw_filter) = filter
        && let Err(err) = ctx.validate_format(raw_filter)
    {
        return expand_error_result(err);
    }
    resume_kill_session_all(ctx, candidates, 0, filter)
}

fn flush_kill_session_all_partial(
    ctx: &mut CommandContext<'_>,
    closed_panes: &[PaneId],
    ended_priors: &[(ClientId, PriorClientTarget)],
    ended_clients: &mut Vec<ClientId>,
) {
    if closed_panes.is_empty() && ended_priors.is_empty() && ended_clients.is_empty() {
        return;
    }
    finish_destroyed_sessions(ctx, ended_priors, ended_clients);
    emit_kill_effects(ctx, closed_panes, ended_clients);
    clients::release_exits_before_wait(ctx.stores_mut(), ended_clients);
}

fn resume_kill_session_all(
    ctx: &mut CommandContext<'_>,
    candidates: Vec<SessionId>,
    start_idx: usize,
    filter: Option<Vec<u8>>,
) -> CommandResult {
    let mut closed_panes = Vec::new();
    let mut ended_priors = Vec::new();
    let mut ended_clients = Vec::new();
    for idx in start_idx..candidates.len() {
        let sid = candidates[idx];
        if ctx.state().session(sid).is_none() {
            continue;
        }
        if let Some(ref raw_filter) = filter {
            let target = FormatTarget::from_defaults(ctx.state(), Some(sid), None, None)
                .with_client(ctx.client());
            let expanded = match ctx.expand_format(raw_filter, target) {
                Ok(val) => val,
                Err(ExpandError::NeedFacts(queries)) => {
                    flush_kill_session_all_partial(
                        ctx,
                        &closed_panes,
                        &ended_priors,
                        &mut ended_clients,
                    );
                    return CommandResult::NeedFacts {
                        queries,
                        resume: Some(Box::new(move |ctx| {
                            resume_kill_session_all(ctx, candidates, idx, filter)
                        })),
                        trace: Vec::new(),
                    };
                }
                Err(err) => {
                    flush_kill_session_all_partial(
                        ctx,
                        &closed_panes,
                        &ended_priors,
                        &mut ended_clients,
                    );
                    return expand_error_result(err);
                }
            };
            if !format_true(&expanded) {
                continue;
            }
        }
        if let Err(result) =
            destroy_one_session_in_batch(ctx, sid, &mut closed_panes, &mut ended_priors)
        {
            flush_kill_session_all_partial(ctx, &closed_panes, &ended_priors, &mut ended_clients);
            return result;
        }
        ctx.sync_stores();
    }
    finish_destroyed_sessions(ctx, &ended_priors, &mut ended_clients);
    emit_kill_effects(ctx, &closed_panes, &ended_clients);
    CommandResult::Done
}

pub(crate) fn destroy_session_group_with_disposition(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    closed_panes: &mut Vec<PaneId>,
    ended_clients: &mut Vec<ClientId>,
) -> Result<(), CommandResult> {
    let members = collect_group_members_or_self(ctx, session);
    destroy_sessions_with_disposition(ctx, &members, closed_panes, ended_clients)
}

fn flush_control_events(ctx: &mut CommandContext<'_>) {
    let (stores, output, next_request_id) = ctx.client_parts();
    clients::flush_control_notifications(stores, output, next_request_id);
}

fn has_any_control_client(ctx: &CommandContext<'_>) -> bool {
    ctx.clients_meta().iter().any(|meta| {
        ctx.stores()
            .client_store
            .get(meta.id)
            .is_some_and(|cs| cs.flags.contains(ClientFlags::CONTROL))
    })
}

pub(crate) fn finish_exiting_clients(
    ctx: &mut CommandContext<'_>,
    ended_priors: &[(ClientId, PriorClientTarget)],
    ended_clients: &mut Vec<ClientId>,
) {
    clients::finish_exiting_clients_in_stores(ctx.stores_mut(), ended_priors, ended_clients);
}

fn destroy_one_session_in_batch(
    ctx: &mut CommandContext<'_>,
    sid: SessionId,
    closed_panes: &mut Vec<PaneId>,
    ended_priors: &mut Vec<(ClientId, PriorClientTarget)>,
) -> Result<(), CommandResult> {
    if ctx.state().session(sid).is_none() {
        return Ok(());
    }
    if ctx
        .state()
        .session(sid)
        .is_some_and(|s| s.window_count >= 2)
        && has_any_control_client(ctx)
    {
        ctx.record_difference(QUIRK_SESSION_DESTROY_RB_ROOT_ORDER);
    }
    let now_ms = ctx.now_ms();
    let (stores, output, next_req) = ctx.client_parts();
    let mut sink = clients::ControlSink::from_output(output, next_req);
    clients::destroy_one_session_into(stores, &mut sink, sid, now_ms, closed_panes, ended_priors)
        .map_err(|error| state_error_result(&error))
}

fn finish_destroyed_sessions(
    ctx: &mut CommandContext<'_>,
    ended_priors: &[(ClientId, PriorClientTarget)],
    ended_clients: &mut Vec<ClientId>,
) {
    let (stores, output, next_req) = ctx.client_parts();
    let mut sink = clients::ControlSink::from_output(output, next_req);
    clients::finish_destroyed_sessions_into(stores, &mut sink, ended_priors, ended_clients);
}

fn destroy_sessions_with_disposition(
    ctx: &mut CommandContext<'_>,
    victims: &[SessionId],
    closed_panes: &mut Vec<PaneId>,
    ended_clients: &mut Vec<ClientId>,
) -> Result<(), CommandResult> {
    let mut ended_priors = Vec::new();
    for &sid in victims {
        destroy_one_session_in_batch(ctx, sid, closed_panes, &mut ended_priors)?;
    }
    finish_destroyed_sessions(ctx, &ended_priors, ended_clients);
    Ok(())
}

pub(crate) fn dispose_sessions_for_emptied_window(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    ended_priors: &mut Vec<(ClientId, PriorClientTarget)>,
) {
    let mut hosts = Vec::new();
    ctx.state().collect_window_sessions(window, &mut hosts);
    let now_ms = ctx.now_ms();
    for sid in hosts {
        if ctx.state().session(sid).is_none() {
            continue;
        }
        let links = ctx.collect_session_links_scratch(sid);
        if links.iter().all(|link| link.window == window) {
            let (stores, output, next_req) = ctx.client_parts();
            let mut sink = clients::ControlSink::from_output(output, next_req);
            clients::flush_control_notifications_into(stores, &mut sink);
            clients::dispose_clients_for_destroyed_session_into(
                stores,
                &mut sink,
                sid,
                now_ms,
                ended_priors,
            );
        }
    }
}

pub(crate) fn emit_ended_clients(ctx: &mut CommandContext<'_>, ended_clients: &[ClientId]) {
    let (stores, output, next_req) = ctx.client_parts();
    let mut sink = clients::ControlSink::from_output(output, next_req);
    clients::emit_ended_clients_into(stores, &mut sink, ended_clients);
}

fn emit_kill_effects(
    ctx: &mut CommandContext<'_>,
    closed_panes: &[PaneId],
    ended_clients: &[ClientId],
) {
    ctx.emit_closed_panes(closed_panes);
    emit_ended_clients(ctx, ended_clients);
}

fn renumber_all_sessions(ctx: &mut CommandContext<'_>) {
    let sessions = ctx.collect_sessions_scratch();
    let mut visited_groups = Vec::new();
    for sid in sessions {
        if ctx.state().session(sid).is_some() {
            renumber_session_or_group_if_enabled(ctx, sid, &mut visited_groups);
        }
    }
}

pub(crate) fn renumber_sessions_or_groups_if_enabled(
    ctx: &mut CommandContext<'_>,
    sessions: &[SessionId],
) {
    let mut visited_groups = Vec::new();
    for &sid in sessions {
        if ctx.state().session(sid).is_some() {
            renumber_session_or_group_if_enabled(ctx, sid, &mut visited_groups);
        }
    }
}

fn renumber_session_or_group_if_enabled(
    ctx: &mut CommandContext<'_>,
    sid: SessionId,
    visited_groups: &mut Vec<Vec<u8>>,
) {
    let Some(group_name) = ctx.state().session_group_of(sid).map(<[u8]>::to_vec) else {
        if !session_renumber_windows(ctx, sid) {
            return;
        }
        let base = session_base_index(ctx, sid);
        if let Ok(outcome) = ctx.state_mut().renumber_session_windows(sid, base) {
            if outcome.double_link_in_last_links {
                ctx.record_difference(QUIRK_MOVE_WINDOW_R_DOUBLE_LINK_HANG);
            } else if outcome.curw_window_in_last_links {
                ctx.record_difference(QUIRK_MOVE_WINDOW_R_CURW_IN_LASTW);
            }
        }
        return;
    };
    if visited_groups.contains(&group_name) {
        return;
    }
    visited_groups.push(group_name.clone());
    let mut members = Vec::new();
    ctx.state()
        .collect_session_group_members(&group_name, &mut members);
    crate::small_sort::sort_unstable(&mut members);
    let Some(chosen) = members
        .iter()
        .copied()
        .find(|&member| session_renumber_windows(ctx, member))
    else {
        return;
    };
    let chosen_base = session_base_index(ctx, chosen);
    let diff_base = members
        .iter()
        .any(|&member| session_base_index(ctx, member) != chosen_base);
    let mut double_link = false;
    let mut curw_in_lastw = false;
    let mut any_eligible = false;
    for &member in &members {
        let count = ctx.state().session(member).map_or(0, |s| s.window_count);
        let fits = u64::from(chosen_base).saturating_add(u64::from(count.saturating_sub(1)))
            <= u64::from(WINDOW_INDEX_MAX);
        if fits {
            any_eligible = true;
        }
        if let Ok(outcome) = ctx
            .state_mut()
            .renumber_session_windows(member, chosen_base)
        {
            double_link |= outcome.double_link_in_last_links;
            curw_in_lastw |= outcome.curw_window_in_last_links;
        }
    }
    if members.len() > 1 && diff_base && any_eligible {
        ctx.record_difference(QUIRK_GROUP_KILL_WINDOW_DIFF_BASE_INDEX);
    }
    if double_link {
        ctx.record_difference(QUIRK_GROUP_REKEY_HISTORY_ALIAS_HANG);
    } else if curw_in_lastw {
        ctx.record_difference(QUIRK_MOVE_WINDOW_R_CURW_IN_LASTW);
    }
}

fn sessions_in_same_group(ctx: &CommandContext<'_>, a: SessionId, b: SessionId) -> bool {
    if a == b {
        return false;
    }
    matches!(
        (ctx.state().session_group_of(a), ctx.state().session_group_of(b)),
        (Some(ga), Some(gb)) if ga == gb
    )
}

fn group_member_count(ctx: &CommandContext<'_>, session: SessionId) -> u32 {
    let Some(group_name) = ctx.state().session_group_of(session) else {
        return 1;
    };
    let mut members = Vec::new();
    ctx.state()
        .collect_session_group_members(group_name, &mut members);
    u32::try_from(members.len()).unwrap_or(u32::MAX).max(1)
}

pub(crate) fn collect_group_members_or_self(
    ctx: &CommandContext<'_>,
    session: SessionId,
) -> Vec<SessionId> {
    let Some(group_name) = ctx.state().session_group_of(session) else {
        return vec![session];
    };
    let mut members = Vec::new();
    ctx.state()
        .collect_session_group_members(group_name, &mut members);
    if members.is_empty() {
        members.push(session);
    }
    members
}

pub(crate) fn check_kill_rooms(
    ctx: &CommandContext<'_>,
    panes: u32,
    exit_room: clients::ClientExitRoom,
) -> Result<(), CommandResult> {
    let ordinary = panes.saturating_add(exit_room.ordinary);
    if !ctx.has_output_room(ordinary) || !ctx.has_client_end_room(exit_room.client_end) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    Ok(())
}

fn kill_window_all_ordinary_overhead(ctx: &CommandContext<'_>) -> u32 {
    let mut sessions = Vec::new();
    ctx.state().collect_sessions(&mut sessions);
    clients::kill_sessions_ordinary_overhead(ctx.stores(), &sessions)
}

pub(crate) fn sessions_emptied_by_window(
    ctx: &CommandContext<'_>,
    window: WindowId,
) -> Vec<SessionId> {
    let mut hosts = Vec::new();
    ctx.state().collect_window_sessions(window, &mut hosts);
    let mut destroyed = Vec::new();
    let mut links = Vec::new();
    for sid in hosts {
        links.clear();
        ctx.state().collect_session_links(sid, &mut links);
        if !links.is_empty() && links.iter().all(|l| l.window == window) {
            for member in collect_group_members_or_self(ctx, sid) {
                if !destroyed.contains(&member) {
                    destroyed.push(member);
                }
            }
        }
    }
    destroyed
}

fn sessions_emptied_by_windows(ctx: &CommandContext<'_>, killed: &[WindowId]) -> Vec<SessionId> {
    if killed.is_empty() {
        return Vec::new();
    }
    let mut all_sessions = Vec::new();
    ctx.state().collect_sessions(&mut all_sessions);
    let mut destroyed = Vec::new();
    let mut links = Vec::new();
    for sid in all_sessions {
        links.clear();
        ctx.state().collect_session_links(sid, &mut links);
        if !links.is_empty() && links.iter().all(|l| killed.contains(&l.window)) {
            for member in collect_group_members_or_self(ctx, sid) {
                if !destroyed.contains(&member) {
                    destroyed.push(member);
                }
            }
        }
    }
    destroyed
}

fn estimate_window_kill_rooms(
    ctx: &CommandContext<'_>,
    window: WindowId,
) -> (u32, clients::ClientExitRoom) {
    let pane_count = ctx.state().window(window).map_or(0, |w| w.pane_count);
    let destroyed = sessions_emptied_by_window(ctx, window);
    let overhead = clients::kill_window_ordinary_overhead(ctx.stores(), window)
        .saturating_add(unzoom_notification_room(ctx, window));
    if destroyed.is_empty() {
        (
            pane_count.saturating_add(overhead),
            clients::ClientExitRoom::default(),
        )
    } else {
        (
            sessions_total_panes(ctx, &destroyed)
                .max(pane_count)
                .saturating_add(overhead),
            clients::sessions_clients_exit_room(ctx.stores(), &destroyed, ctx.guard_client()),
        )
    }
}

fn unzoom_notification_room(ctx: &CommandContext<'_>, window: WindowId) -> u32 {
    if ctx.state().window_zoomed_pane(window).is_some() {
        clients::window_layout_change_room(ctx.stores(), window)
    } else {
        0
    }
}

fn windows_total_panes(ctx: &CommandContext<'_>, windows: &[WindowId]) -> u32 {
    let mut total = 0_u32;
    for &wid in windows {
        total = total.saturating_add(ctx.state().window(wid).map_or(0, |w| w.pane_count));
    }
    total
}

pub(crate) fn sessions_total_panes(ctx: &CommandContext<'_>, sessions: &[SessionId]) -> u32 {
    let mut seen = Vec::new();
    let mut links = Vec::new();
    for &sid in sessions {
        links.clear();
        ctx.state().collect_session_links(sid, &mut links);
        for link in &links {
            if !seen.contains(&link.window) {
                seen.push(link.window);
            }
        }
    }
    windows_total_panes(ctx, &seen)
}

fn session_total_panes(ctx: &CommandContext<'_>, session: SessionId) -> u32 {
    sessions_total_panes(ctx, &[session])
}

fn matches_window_filter(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    window_index: u32,
    filter: Option<&[u8]>,
) -> Result<bool, CommandResult> {
    let Some(raw) = filter else {
        return Ok(true);
    };
    let target = FormatTarget::from_defaults(ctx.state(), Some(session), Some(window_index), None)
        .with_client(ctx.client());
    let expanded = ctx
        .expand_format(raw, target)
        .map_err(expand_error_result)?;
    Ok(format_true(&expanded))
}

fn format_true(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes != b"0"
}

fn resolve_print_template(
    ctx: &CommandContext<'_>,
    default_template: &'static [u8],
) -> Result<Option<Vec<u8>>, CommandResult> {
    if !ctx.has_flag(b'P') {
        return Ok(None);
    }
    let template = ctx.flag_value(b'F').unwrap_or(default_template);
    ctx.validate_format(template).map_err(expand_error_result)?;
    Ok(Some(template.to_vec()))
}

pub(crate) fn enforce_name_limit(
    ctx: &mut CommandContext<'_>,
    kind: &'static str,
    len: usize,
) -> Result<(), CommandResult> {
    if let Err(msg) = check_name_limit(kind, len) {
        ctx.record_difference(QUIRK_LIMIT_NAME_BYTES);
        return Err(CommandResult::Error(msg));
    }
    Ok(())
}

fn expand_optional_session_name(
    ctx: &mut CommandContext<'_>,
    flag: u8,
    kind: &'static str,
    error_prefix: &[u8],
) -> Result<Option<Vec<u8>>, CommandResult> {
    let raw = ctx.flag_value(flag).map(<[u8]>::to_vec);
    let result =
        crate::commands::resolve_optional_name(ctx, raw.as_deref(), None, kind, error_prefix);
    record_name_limit_if_too_long(ctx, &result);
    result
}

fn expand_optional_name_in_session(
    ctx: &mut CommandContext<'_>,
    flag: u8,
    session: SessionId,
    kind: &'static str,
    error_prefix: &[u8],
) -> Result<Option<Vec<u8>>, CommandResult> {
    let raw = ctx.flag_value(flag).map(<[u8]>::to_vec);
    let result = crate::commands::resolve_optional_name(
        ctx,
        raw.as_deref(),
        Some(session),
        kind,
        error_prefix,
    );
    record_name_limit_if_too_long(ctx, &result);
    result
}

fn record_name_limit_if_too_long<T>(
    ctx: &mut CommandContext<'_>,
    result: &Result<T, CommandResult>,
) {
    if let Err(CommandResult::Error(msg)) = result
        && msg.windows(14).any(|w| w == b" name too long")
    {
        ctx.record_difference(QUIRK_LIMIT_NAME_BYTES);
    }
}

fn session_node(session: Option<SessionId>) -> Node {
    match session {
        Some(id) => Node::Session(OptSessionId(id.raw())),
        None => Node::GlobalSession,
    }
}

fn session_base_index(ctx: &CommandContext<'_>, session: SessionId) -> u32 {
    option_base_index(ctx, Node::Session(OptSessionId(session.raw())))
}

fn option_base_index(ctx: &CommandContext<'_>, node: Node) -> u32 {
    let Some((_, entry)) = ctx.options().get(node, b"base-index") else {
        return 0;
    };
    match entry.value {
        OptionValue::Scalar(ScalarValue::Number(n)) => u32::try_from(n.max(0))
            .unwrap_or(WINDOW_INDEX_MAX)
            .min(WINDOW_INDEX_MAX),
        _ => 0,
    }
}

fn session_renumber_windows(ctx: &CommandContext<'_>, session: SessionId) -> bool {
    let node = Node::Session(OptSessionId(session.raw()));
    match ctx.options().get(node, b"renumber-windows") {
        Some((_, entry)) => matches!(entry.value, OptionValue::Scalar(ScalarValue::Flag(true))),
        None => false,
    }
}

fn option_default_size(ctx: &CommandContext<'_>, node: Node) -> Option<(u32, u32)> {
    let (_, entry) = ctx.options().get(node, b"default-size")?;
    let OptionValue::Scalar(ScalarValue::String(ref bytes)) = entry.value else {
        return None;
    };
    parse_size_option(bytes)
}

fn resolve_session_window_size(ctx: &CommandContext<'_>, session_id: SessionId) -> (u32, u32) {
    if let Some((w, h)) =
        clients::default_window_size_for_client(ctx.stores(), ctx.target_client(), Some(session_id))
    {
        return (
            w.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
            h.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
        );
    }
    let node = Node::Session(OptSessionId(session_id.raw()));
    if let Some((w, h)) = option_default_size(ctx, node) {
        return (
            w.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
            h.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
        );
    }
    let session = ctx
        .state()
        .session(session_id)
        .expect("resolved session exists");
    (
        session.default_width.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
        session.default_height.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
    )
}

fn parse_size_option(bytes: &[u8]) -> Option<(u32, u32)> {
    let (width, rest) = parse_c_uint_prefix(bytes)?;
    let rest = rest.strip_prefix(b"x")?;
    let (height, _) = parse_c_uint_prefix(rest)?;
    Some((width, height))
}

fn parse_c_uint_prefix(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let mut cursor = 0;
    while cursor < bytes.len()
        && matches!(bytes[cursor], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
    {
        cursor += 1;
    }
    let slice = &bytes[cursor..];
    let (negative, digits_slice) = match slice.first() {
        Some(b'-') => (true, &slice[1..]),
        Some(b'+') => (false, &slice[1..]),
        _ => (false, slice),
    };
    let mut count = 0;
    let mut acc: u64 = 0;
    while count < digits_slice.len() && digits_slice[count].is_ascii_digit() {
        let digit = u64::from(digits_slice[count] - b'0');
        acc = acc.saturating_mul(10).saturating_add(digit);
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let raw = u32::try_from(acc & 0xffff_ffff).expect("masked to u32");
    let value = if negative { raw.wrapping_neg() } else { raw };
    Some((value, &digits_slice[count..]))
}

fn option_string_bytes<'a>(ctx: &'a CommandContext<'_>, node: Node, name: &[u8]) -> &'a [u8] {
    match ctx.options().get(node, name) {
        Some((_, entry)) => match &entry.value {
            OptionValue::Scalar(ScalarValue::String(bytes)) => bytes.as_slice(),
            _ => b"",
        },
        None => b"",
    }
}

fn resolve_spawn_arguments(
    ctx: &CommandContext<'_>,
    session: Option<SessionId>,
    arguments: Vec<Vec<u8>>,
) -> Vec<Vec<u8>> {
    if !arguments.is_empty() {
        return arguments;
    }
    let default_cmd = option_string_bytes(ctx, session_node(session), b"default-command");
    if default_cmd.is_empty() {
        Vec::new()
    } else {
        vec![default_cmd.to_vec()]
    }
}

fn resolve_window_name_for(
    ctx: &mut CommandContext<'_>,
    session: Option<SessionId>,
    explicit: Option<Vec<u8>>,
    arguments: &[Vec<u8>],
) -> Result<Vec<u8>, CommandResult> {
    let empty_cmd = arguments.is_empty() || (arguments.len() == 1 && arguments[0].is_empty());
    if explicit.is_some() || !empty_cmd {
        return resolve_final_window_name(explicit, arguments);
    }
    let shell = option_default_shell(ctx, session_node(session));
    let derived = default_window_name(&[shell.to_vec()]);
    enforce_name_limit(ctx, "window", derived.len())?;
    Ok(derived)
}

pub(crate) fn pane_start_mode(arguments: &[Vec<u8>]) -> PaneStartMode {
    match arguments.len() {
        0 => PaneStartMode::LoginShell,
        1 => PaneStartMode::ShellCommand,
        _ => PaneStartMode::Direct,
    }
}

pub(crate) fn raw_default_shell<'a>(
    ctx: &'a CommandContext<'_>,
    session: Option<SessionId>,
) -> &'a [u8] {
    option_string_bytes(ctx, session_node(session), b"default-shell")
}

pub(crate) fn resolve_pane_start_mode(
    ctx: &CommandContext<'_>,
    session: Option<SessionId>,
    arguments: &[Vec<u8>],
) -> (Vec<u8>, PaneStartMode) {
    let shell = option_default_shell(ctx, session_node(session)).to_vec();
    (shell, pane_start_mode(arguments))
}

fn option_default_shell<'a>(ctx: &'a CommandContext<'_>, node: Node) -> &'a [u8] {
    let shell = option_string_bytes(ctx, node, b"default-shell");
    if ctx.stores().paths.is_absolute(shell) {
        shell
    } else {
        DEFAULT_SHELL
    }
}

fn build_new_session_env(
    ctx: &CommandContext<'_>,
) -> Result<environment::Environment, CommandResult> {
    let limits = ctx.environment().limits();
    let mut env = environment::Environment::try_new(limits)
        .expect("environment store limits already validated");
    if !ctx.has_flag(b'E') && !ctx.caller().environment.is_empty() {
        apply_update_environment_to(ctx, Node::GlobalSession, &mut env)?;
    }
    for assignment in ctx.flag_values(b'e') {
        env.put(assignment, Visibility::Visible)
            .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
    }
    Ok(env)
}

fn update_session_env_from_caller(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
) -> Result<(), CommandResult> {
    if ctx.caller().environment.is_empty() {
        return Ok(());
    }
    let limits = ctx.environment().limits();
    let mut source = environment::Environment::try_new(limits)
        .expect("environment store limits already validated");
    for (name, value) in &ctx.caller().environment {
        if source.set(name, value, Visibility::Visible).is_err() {
            break;
        }
    }
    let patterns =
        collect_update_environment_patterns(ctx, Node::Session(OptSessionId(session.raw())));
    let pattern_refs: Vec<&[u8]> = patterns.iter().map(Vec::as_slice).collect();
    if let Some(target) = ctx
        .environment_mut()
        .session_mut(SessionKey::new(session.raw()))
    {
        target
            .update(&pattern_refs, &source, |pat, name| {
                glob::matches(pat, name).unwrap_or(false)
            })
            .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
    }
    Ok(())
}

fn apply_update_environment_to(
    ctx: &CommandContext<'_>,
    node: Node,
    target: &mut environment::Environment,
) -> Result<(), CommandResult> {
    let limits = ctx.environment().limits();
    let mut source = environment::Environment::try_new(limits)
        .expect("environment store limits already validated");
    for (name, value) in &ctx.caller().environment {
        if source.set(name, value, Visibility::Visible).is_err() {
            break;
        }
    }
    let patterns = collect_update_environment_patterns(ctx, node);
    let pattern_refs: Vec<&[u8]> = patterns.iter().map(Vec::as_slice).collect();
    target
        .update(&pattern_refs, &source, |pat, name| {
            glob::matches(pat, name).unwrap_or(false)
        })
        .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))
}

fn collect_update_environment_patterns(ctx: &CommandContext<'_>, node: Node) -> Vec<Vec<u8>> {
    let Some((_, entry)) = ctx.options().get(node, b"update-environment") else {
        return Vec::new();
    };
    entry
        .array_items()
        .iter()
        .filter_map(|item| match &item.value {
            ScalarValue::String(bytes) => Some(bytes.clone()),
            _ => None,
        })
        .collect()
}

pub(crate) fn build_pane_environment(
    ctx: &CommandContext<'_>,
    session: Option<SessionId>,
    tmux_session_id: Option<SessionId>,
    pending_session_env: Option<&environment::Environment>,
    extra_assignments: &[Vec<u8>],
    pane_id: PaneId,
    checked_shell: &[u8],
) -> Result<Vec<(Vec<u8>, Vec<u8>)>, CommandResult> {
    let limits = ctx.environment().limits();
    let mut child = environment::Environment::try_new(limits)
        .expect("environment store limits already validated");
    child
        .copy_from(ctx.environment().global())
        .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
    if let Some(sid) = session
        && let Some(senv) = ctx.environment().session(SessionKey::new(sid.raw()))
    {
        child
            .copy_from(senv)
            .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
    }
    if let Some(pending) = pending_session_env {
        child
            .copy_from(pending)
            .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
    }
    populate_session_pane_env(ctx, &mut child, session, tmux_session_id)?;
    for assignment in extra_assignments {
        child
            .put(assignment, Visibility::Visible)
            .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
    }
    let pane_var = format!("%{}", pane_id.raw());
    child
        .set(b"TMUX_PANE", pane_var.as_bytes(), Visibility::Visible)
        .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
    apply_pane_path_and_shell_env(ctx, &mut child, checked_shell)?;
    Ok(child
        .process_entries()
        .map(|(k, v)| (k.to_vec(), v.to_vec()))
        .collect())
}

fn populate_session_pane_env(
    ctx: &CommandContext<'_>,
    child: &mut environment::Environment,
    _session: Option<SessionId>,
    tmux_session_id: Option<SessionId>,
) -> Result<(), CommandResult> {
    let default_term = option_string_bytes(ctx, Node::Server, b"default-terminal");
    let term = if default_term.is_empty() {
        DEFAULT_TERMINAL
    } else {
        default_term
    };
    let map_err = |err: environment::LimitError| CommandResult::Error(err.to_string().into_bytes());
    child
        .set(b"TERM", term, Visibility::Visible)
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
        let idx = tmux_session_id.map_or(-1_i64, |id| i64::from(id.raw()));
        let mut tmux_val = Vec::with_capacity(host.socket_path.len() + 24);
        tmux_val.extend_from_slice(&host.socket_path);
        tmux_val.extend_from_slice(format!(",{pid},{idx}").as_bytes());
        child
            .set(b"TMUX", &tmux_val, Visibility::Visible)
            .map_err(map_err)?;
    }
    Ok(())
}

fn apply_pane_path_and_shell_env(
    ctx: &CommandContext<'_>,
    child: &mut environment::Environment,
    checked_shell: &[u8],
) -> Result<(), CommandResult> {
    let map_err = |err: environment::LimitError| CommandResult::Error(err.to_string().into_bytes());
    let client_unattached = ctx
        .client()
        .and_then(|id| ctx.state().client(id))
        .is_none_or(|c| c.session.is_none());
    if client_unattached
        && let Some((_, path)) = ctx
            .caller()
            .environment
            .iter()
            .find(|(k, _)| k.as_slice() == b"PATH")
    {
        child
            .set(b"PATH", path, Visibility::Visible)
            .map_err(map_err)?;
    }
    if child.find(b"PATH").is_none() {
        child
            .set(b"PATH", DEFAULT_PATH, Visibility::Visible)
            .map_err(map_err)?;
    }
    child
        .set(b"SHELL", checked_shell, Visibility::Visible)
        .map_err(map_err)
}

fn apply_client_flags(ctx: &mut CommandContext<'_>, client_id: ClientId, raw: &[u8]) {
    if let Some(cs) = ctx.stores_mut().client_store.get_mut(client_id) {
        clients::apply_client_flags(cs, raw);
    }
}

#[cfg(test)]
mod tests {
    use multiplexer_lang::{Command, ParseContext, parse_arguments};
    use multiplexer_options::{Node, ScalarValue, SessionId as OptSessionId};
    use multiplexer_state::{
        ClientId, Limits, LinkAlertFlags, MarkedPane, PaneId, SessionId, WindowId,
        find::{self, FindContext, FindOutcome, FindState},
    };
    use multiplexer_text::key::KeyCode;

    use super::*;
    use crate::{
        commands::cmd_flag_value,
        context::{ContextInit, OwnedCaller, QueueClient, Scratch},
        hooks::QueueHookContext,
        io::{
            ClientExitReason, ClientKind, Difference, Output, Request, RequestKind,
            TerminalFeatures,
        },
        stores::{ClientMeta, EngineStartup, Stores},
        table::command_row,
    };

    struct TestHost {
        stores: Stores,
        scratch: Scratch,
        next_request_id: u64,
        now_ms: u64,
        next_pid: u32,
    }

    impl TestHost {
        fn new() -> Self {
            let limits = Limits {
                sessions: 16,
                windows: 32,
                links: 64,
                panes: 64,
                panes_per_window: 16,
                queue_depth: 64,
            };
            let stores = Stores::try_new(limits, &EngineStartup::default()).unwrap();
            Self {
                stores,
                scratch: Scratch::with_session_capacity(16),
                next_request_id: 1,
                now_ms: 1,
                next_pid: 1_000,
            }
        }

        fn add_control_client(&mut self, name: &[u8], session: Option<SessionId>) -> ClientId {
            let id = self.stores.state.allocate_client_id().unwrap();
            self.stores
                .state
                .connect_client(id, name.to_vec(), Vec::new(), session, self.now_ms)
                .unwrap();
            self.now_ms += 1;
            self.stores.clients.push(ClientMeta {
                id,
                kind: ClientKind::Control,
                width: 80,
                height: 24,
                features: TerminalFeatures::NONE,
                last_session: None,
                key_table: b"root".to_vec(),
                repeating: false,
            });
            self.stores.reconcile_at(self.now_ms);
            id
        }

        fn set_session_opt(&mut self, sid: SessionId, name: &[u8], value: ScalarValue) {
            self.stores
                .options
                .set_builtin_scalar(Node::Session(OptSessionId(sid.raw())), name, value)
                .unwrap();
        }

        fn set_global_session_opt(&mut self, name: &[u8], value: ScalarValue) {
            self.stores
                .options
                .set_builtin_scalar(Node::GlobalSession, name, value)
                .unwrap();
        }

        fn run(&mut self, args: &[&str]) -> (CommandResult, Vec<Difference>, Vec<Request>) {
            let byte_args: Vec<&[u8]> = args.iter().map(|s| s.as_bytes()).collect();
            let outcome = parse_arguments(
                &ParseContext::default(),
                &mut self.stores.parse_env,
                &byte_args,
            );
            let mut cmds = outcome.result.expect("command arguments parse");
            assert_eq!(cmds.len(), 1);
            let cmd = cmds.remove(0);
            let row = command_row(cmd.kind);
            let current = find::from_client(&self.stores.state, None, FindFlags::NONE)
                .unwrap_or_else(FindState::empty);
            let source = self.resolve_spec(&cmd, row.source, current);
            let target = self.resolve_spec(&cmd, row.target, current);
            let handler = COMMANDS
                .iter()
                .find(|reg| reg.kind == cmd.kind)
                .expect("Wave C command registered")
                .handler;
            let mut output = Output::new();
            let caller = OwnedCaller::default();
            let hook_ctx = QueueHookContext::default();
            let init = ContextInit {
                command: &cmd,
                exec_client: QueueClient::Cli(0),
                guard_client: None,
                target_client: None,
                caller: &caller,
                current,
                source,
                target,
                event_key: KeyCode::NONE,
                hook_ctx: &hook_ctx,
                source_file: None,
                parse_verbose: false,
                active_background_jobs: 0,
                now_ms: self.now_ms,
                resolved_facts: &[],
                group: 0,
            };
            let mut result = self.call_with_ctx(&mut output, init, handler);
            if let CommandResult::Wait {
                request: RequestKind::StartPane { .. },
                on_complete,
            } = result
            {
                let pid = self.next_pid;
                self.next_pid += 1;
                let init2 = ContextInit {
                    now_ms: self.now_ms,
                    ..init
                };
                result = self.call_with_ctx(&mut output, init2, |ctx| {
                    on_complete(ctx, &CompletionOutcome::Started { pid })
                });
            }
            self.stores.reconcile();
            self.stores.check_invariants().unwrap();
            (
                result,
                output.differences().to_vec(),
                output.requests().to_vec(),
            )
        }

        fn call_with_ctx<F>(
            &mut self,
            output: &mut Output,
            init: ContextInit<'_>,
            f: F,
        ) -> CommandResult
        where
            F: FnOnce(&mut CommandContext<'_>) -> CommandResult,
        {
            let mut ctx = CommandContext::new(
                &mut self.stores,
                output,
                &mut self.next_request_id,
                &mut self.scratch,
                init,
            );
            let result = f(&mut ctx);
            self.now_ms += 1;
            result
        }

        fn run_ok(&mut self, args: &[&str]) -> Vec<Difference> {
            let (result, diffs, _) = self.run(args);
            assert!(
                matches!(result, CommandResult::Done),
                "expected Done for {args:?}"
            );
            diffs
        }

        fn resolve_spec(
            &self,
            cmd: &Command,
            spec: Option<crate::table::TargetSpec>,
            current: FindState,
        ) -> FindState {
            let Some(spec) = spec else {
                return FindState::empty();
            };
            let raw = cmd_flag_value(cmd, spec.flag);
            let ctx = FindContext {
                client: None,
                current,
                caller_pane: None,
            };
            match find::resolve(&self.stores.state, &ctx, raw, spec.find_type, spec.flags)
                .unwrap()
                .outcome
            {
                FindOutcome::Found(state)
                | FindOutcome::Failed {
                    reported: false,
                    state,
                    ..
                } => state,
                other => panic!("unexpected resolve outcome {other:?} for {:?}", cmd.kind),
            }
        }

        fn window_pairs(&self, sid: SessionId) -> Vec<(u32, WindowId)> {
            let mut links = Vec::new();
            self.stores.state.collect_session_links(sid, &mut links);
            links.into_iter().map(|l| (l.index, l.window)).collect()
        }
    }

    #[test]
    fn fix_link_window_and_relink_mark_preservation() {
        let mut host = TestHost::new();
        host.run_ok(&["new-session", "-d", "-s", "s0", "-n", "w0"]);
        host.run_ok(&["new-session", "-d", "-s", "s1", "-n", "w1"]);
        host.stores
            .state
            .set_marked_pane(SessionId::new(0), 0, PaneId::new(0))
            .unwrap();

        let link_diffs = host.run_ok(&["link-window", "-d", "-s", "$0:0", "-t", "$1:5"]);
        assert_eq!(
            link_diffs,
            vec![Difference::new(QUIRK_LINK_WINDOW_BREAKS_MARK)]
        );
        let original_mark = Some(MarkedPane {
            session: SessionId::new(0),
            link_index: 0,
            window: WindowId::new(0),
            pane: PaneId::new(0),
        });
        assert_eq!(host.stores.state.marked_pane(), original_mark);

        assert_eq!(host.run_ok(&["kill-session", "-t", "$1"]), Vec::new());
        assert_eq!(host.stores.state.marked_pane(), original_mark);

        assert_eq!(
            host.run_ok(&["link-window", "-d", "-s", "$0:0", "-t", "$0:5"]),
            Vec::new()
        );
        assert_eq!(
            host.stores.state.marked_pane(),
            Some(MarkedPane {
                session: SessionId::new(0),
                link_index: 5,
                window: WindowId::new(0),
                pane: PaneId::new(0),
            })
        );
    }

    #[test]
    fn fix_swap_window_and_new_window_k_mark_updates() {
        let mut host = TestHost::new();
        host.run_ok(&["new-session", "-d", "-s", "s0", "-n", "w0"]);
        host.run_ok(&["new-window", "-dE", "-t", "$0:1", "-n", "w1"]);
        host.stores
            .state
            .set_marked_pane(SessionId::new(0), 1, PaneId::new(1))
            .unwrap();

        let swap_diffs = host.run_ok(&["swap-window", "-s", "$0:0", "-t", "$0:1"]);
        assert_eq!(
            swap_diffs,
            vec![Difference::new(QUIRK_SWAP_WINDOW_BREAKS_TARGET_MARK)]
        );
        assert_eq!(
            host.stores.state.marked_pane(),
            Some(MarkedPane {
                session: SessionId::new(0),
                link_index: 0,
                window: WindowId::new(1),
                pane: PaneId::new(1),
            })
        );

        let replace_diffs = host.run_ok(&["new-window", "-k", "-dE", "-t", "$0:0", "-n", "tab"]);
        assert_eq!(
            replace_diffs,
            vec![Difference::new(QUIRK_NEW_WINDOW_K_RESURRECTS_MARK)]
        );
        assert_eq!(host.stores.state.marked_pane(), None);
    }

    #[test]
    fn fix_group_rekey_history_alias_hang_and_diff_base_index() {
        let mut host = TestHost::new();
        host.run_ok(&["new-session", "-d", "-s", "a", "-n", "base"]);
        host.run_ok(&["new-session", "-d", "-s", "b", "-t", "a"]);
        host.run_ok(&["link-window", "-d", "-s", "a:0", "-t", "a:3"]);
        host.run_ok(&["new-window", "-dE", "-t", "a:5"]);
        host.run_ok(&["new-window", "-dE", "-t", "a:9"]);
        host.run_ok(&["select-window", "-t", "a:3"]);
        host.run_ok(&["select-window", "-t", "a:5"]);
        host.set_session_opt(
            SessionId::new(0),
            b"renumber-windows",
            ScalarValue::Flag(true),
        );

        let kill_diffs = host.run_ok(&["kill-window", "-t", "a:9"]);
        assert_eq!(
            kill_diffs,
            vec![Difference::new(QUIRK_GROUP_REKEY_HISTORY_ALIAS_HANG)]
        );
        let mut last_links = Vec::new();
        host.stores
            .state
            .collect_session_last_links(SessionId::new(0), &mut last_links);
        assert_eq!(last_links, vec![1, 0]);
        assert_eq!(
            host.window_pairs(SessionId::new(0)),
            host.window_pairs(SessionId::new(1))
        );

        let mut host2 = TestHost::new();
        host2.run_ok(&["new-session", "-d", "-s", "a", "-n", "A0"]);
        host2.run_ok(&["new-session", "-d", "-s", "b", "-t", "a"]);
        host2.run_ok(&["new-window", "-dE", "-t", "a:2", "-n", "A2"]);
        host2.run_ok(&["new-window", "-dE", "-t", "a:5", "-n", "A5"]);
        host2.set_session_opt(
            SessionId::new(0),
            b"renumber-windows",
            ScalarValue::Flag(true),
        );
        host2.set_session_opt(SessionId::new(1), b"base-index", ScalarValue::Number(4));

        let diff_base = host2.run_ok(&["kill-window", "-t", "b:2"]);
        assert_eq!(
            diff_base,
            vec![Difference::new(QUIRK_GROUP_KILL_WINDOW_DIFF_BASE_INDEX)]
        );
        assert_eq!(
            host2.window_pairs(SessionId::new(0)),
            vec![(0, WindowId::new(0)), (1, WindowId::new(3))]
        );
        assert_eq!(
            host2.window_pairs(SessionId::new(1)),
            vec![(0, WindowId::new(0)), (1, WindowId::new(3))]
        );
    }

    #[test]
    fn fix_group_move_window_implicit_renumber_desync() {
        let mut host = TestHost::new();
        host.run_ok(&["new-session", "-d", "-s", "x", "-n", "X0"]);
        host.run_ok(&["new-session", "-d", "-s", "a", "-n", "A0"]);
        host.run_ok(&["new-session", "-d", "-s", "b", "-t", "a"]);
        host.run_ok(&["new-window", "-dE", "-t", "a:2", "-n", "A2"]);
        host.run_ok(&["new-window", "-dE", "-t", "a:5", "-n", "A5"]);
        host.set_session_opt(
            SessionId::new(2),
            b"renumber-windows",
            ScalarValue::Flag(true),
        );

        let implicit = host.run_ok(&["move-window", "-d", "-t", "x:3"]);
        assert_eq!(
            implicit,
            vec![Difference::new(QUIRK_GROUP_MOVE_WINDOW_IMPLICIT_RENUMBER)]
        );
        assert_eq!(
            host.window_pairs(SessionId::new(1)),
            vec![(0, WindowId::new(3)), (1, WindowId::new(4))]
        );
        assert_eq!(
            host.window_pairs(SessionId::new(2)),
            vec![(0, WindowId::new(3)), (1, WindowId::new(4))]
        );
    }

    #[test]
    fn alerts_and_base_index_behavior() {
        let mut host = TestHost::new();
        host.set_global_session_opt(b"base-index", ScalarValue::Number(1));
        host.run_ok(&["new-session", "-d", "-s", "alpha", "-n", "w1"]);
        host.run_ok(&["new-window", "-dE", "-t", "alpha", "-n", "w2"]);
        host.run_ok(&["new-window", "-dE", "-t", "alpha", "-n", "w3"]);
        assert_eq!(
            host.window_pairs(SessionId::new(0)),
            vec![
                (1, WindowId::new(0)),
                (2, WindowId::new(1)),
                (3, WindowId::new(2)),
            ]
        );

        host.stores
            .state
            .set_link_alert_flags(SessionId::new(0), 3, LinkAlertFlags::ACTIVITY)
            .unwrap();
        host.run_ok(&["next-window", "-a", "-t", "alpha"]);
        assert_eq!(
            host.stores
                .state
                .session(SessionId::new(0))
                .unwrap()
                .current_window_index,
            3
        );
        assert_eq!(
            host.stores.state.link_alert_flags(SessionId::new(0), 3),
            Some(LinkAlertFlags::NONE)
        );

        host.stores
            .state
            .set_link_alert_flags(SessionId::new(0), 1, LinkAlertFlags::BELL)
            .unwrap();
        host.run_ok(&["kill-session", "-C", "-t", "alpha"]);
        assert_eq!(
            host.stores.state.link_alert_flags(SessionId::new(0), 1),
            Some(LinkAlertFlags::NONE)
        );
    }

    #[test]
    fn detach_on_destroy_modes() {
        let mut host = TestHost::new();
        host.run_ok(&["new-session", "-d", "-s", "alpha", "-n", "a1"]);
        host.run_ok(&["new-session", "-d", "-s", "beta", "-n", "b1"]);
        host.run_ok(&["new-session", "-d", "-s", "gamma", "-n", "g1"]);

        let c_off = host.add_control_client(b"c-off", Some(SessionId::new(1)));
        host.set_session_opt(
            SessionId::new(1),
            b"detach-on-destroy",
            ScalarValue::Choice(0),
        );
        let (_, _, reqs_off) = host.run(&["kill-session", "-t", "beta"]);
        assert!(
            !reqs_off
                .iter()
                .any(|r| matches!(r.kind, RequestKind::EndClient { .. }))
        );
        assert_eq!(
            host.stores.state.client(c_off).unwrap().session,
            Some(SessionId::new(2))
        );

        host.run_ok(&["new-session", "-d", "-s", "delta", "-n", "d1"]);
        let c_prev = host.add_control_client(b"c-prev", Some(SessionId::new(3)));
        host.set_session_opt(
            SessionId::new(3),
            b"detach-on-destroy",
            ScalarValue::Choice(3),
        );
        host.run_ok(&["kill-session", "-t", "delta"]);
        assert_eq!(
            host.stores.state.client(c_prev).unwrap().session,
            Some(SessionId::new(0))
        );

        let c_next = host.add_control_client(b"c-next", Some(SessionId::new(0)));
        host.set_session_opt(
            SessionId::new(0),
            b"detach-on-destroy",
            ScalarValue::Choice(4),
        );
        host.run_ok(&["kill-session", "-t", "alpha"]);
        assert_eq!(
            host.stores.state.client(c_next).unwrap().session,
            Some(SessionId::new(2))
        );

        host.set_session_opt(
            SessionId::new(2),
            b"detach-on-destroy",
            ScalarValue::Choice(2),
        );
        let (_, _, reqs_nodet) = host.run(&["kill-session", "-t", "gamma"]);
        assert!(reqs_nodet.iter().any(|r| matches!(
            r.kind,
            RequestKind::EndClient {
                client,
                reason: ClientExitReason::Exited,
                message: Some(ref msg),
            } if client == c_next && msg == b"exited"
        )));
    }
}
