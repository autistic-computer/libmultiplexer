use multiplexer_modes::copy::{
    Action as CopyAction, ActionKind, CopyArgs, CopyPipeArgs, CopySource, CursorDrag, LineNumbers,
    Settings as CopySettings, SettingsChange,
};
use multiplexer_options::{Node as OptNode, OptionStore};
use multiplexer_state::{
    ClientId, PaneId, WindowId,
    buffers::{BufferLimit, Failure as BufferFailure},
    find,
};

use crate::{
    clients,
    context::{CommandContext, CommandResult},
    io::{CompletionOutcome, OUTPUT_REQUEST_LIMIT_MESSAGE, RequestKind, StagedRequests},
    stores::Stores,
};

use super::drag::{apply_key_step_in_context, set_client_drag};
use super::exit::finish_popped_mode;
use super::mouse::{cmd_mouse_at_pos, emit_copy_drag_action};
use super::options::{
    pane_line_numbers_option, pane_mode_keys, read_choice_option, read_u32_option,
};
use super::{
    COPY_APPEND_BYTES_MAX, CopyModeState, KeyStepResult, ModeEvent, ModeExitAction, ModeZoom,
    MouseDragKind, PaneMode, PaneModeKind, QUIRK_PANE_MODES_LIMIT,
};

pub(crate) fn dispatch_copy_action(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    source_pane: PaneId,
    action: CopyAction,
    repeat_count: u32,
) -> CommandResult {
    if action.kind() == ActionKind::Mode {
        let exited = {
            let Some(copy_state) = ctx.modes_mut().copy_mode_mut(pane) else {
                return CommandResult::Error(b"not in a mode".to_vec());
            };
            matches!(
                copy_state.settings.apply(&action),
                Some(SettingsChange::Exited)
            )
        };
        if exited && let Some(popped) = ctx.stores_mut().pop_pane_mode(pane) {
            let mut reqs = StagedRequests::new();
            finish_popped_mode(ctx.stores_mut(), pane, popped, &mut reqs);
            ctx.emit_staged_requests(&mut reqs);
        }
        return CommandResult::Done;
    }
    let Some(mut settings) = ctx.modes().pane_copy_settings(pane).cloned() else {
        return CommandResult::Error(b"not in a mode".to_vec());
    };
    settings.mode_keys = pane_mode_keys(ctx.options(), pane);
    let client = ctx.target_client().or(ctx.client());
    let action_for_finish = action.clone();
    CommandResult::Wait {
        request: RequestKind::CopyModeAction {
            pane,
            source_pane,
            action,
            settings,
            repeat_count,
        },
        on_complete: Box::new(move |ctx, outcome| {
            finish_copy_action(ctx, pane, client, &action_for_finish, outcome)
        }),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyPastePlan<'a> {
    Skip,
    Add {
        limit: BufferLimit,
        prefix: Option<&'a [u8]>,
    },
    ReplaceTop {
        limit: BufferLimit,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyClipboardMode {
    Skip,
    Emit,
}

struct CopyStorePlan<'a> {
    paste: CopyPastePlan<'a>,
    clipboard: CopyClipboardMode,
}

fn copy_buffer_limit(options: &OptionStore) -> BufferLimit {
    let limit_raw = read_u32_option(options, OptNode::Server, b"buffer-limit", 50);
    BufferLimit::try_new(limit_raw).unwrap_or_else(|_| BufferLimit::default_limit())
}

fn build_copy_store_plan<'a>(
    ctx: &CommandContext<'_>,
    client: Option<ClientId>,
    action: &'a CopyAction,
    copied: Option<&[u8]>,
) -> CopyStorePlan<'a> {
    let (set_paste, set_clipboard, prefix, append) = copy_action_flags(action);
    let paste = if copied.is_none() || !set_paste {
        CopyPastePlan::Skip
    } else {
        let limit = copy_buffer_limit(ctx.options());
        if append && ctx.buffers().top().is_some() {
            CopyPastePlan::ReplaceTop { limit }
        } else {
            CopyPastePlan::Add { limit, prefix }
        }
    };
    let emit_clip = copied.is_some()
        && set_clipboard
        && read_choice_option(ctx.options(), OptNode::Server, b"set-clipboard").unwrap_or(1) != 0
        && client.is_none_or(|cid| ctx.state().client(cid).is_some());
    let clipboard = if emit_clip {
        CopyClipboardMode::Emit
    } else {
        CopyClipboardMode::Skip
    };
    CopyStorePlan { paste, clipboard }
}

pub(crate) fn status_redraw_clients_for_window(ctx: &CommandContext<'_>, window: WindowId) -> u32 {
    let mut sessions = Vec::new();
    ctx.state().collect_window_sessions(window, &mut sessions);
    if sessions.is_empty() {
        return 0;
    }
    let mut clients = Vec::new();
    ctx.state().collect_clients(&mut clients);
    let mut count = 0u32;
    for cid in clients {
        if let Some(client) = ctx.state().client(cid)
            && let Some(sid) = client.session
            && sessions.contains(&sid)
        {
            count = count.saturating_add(1);
        }
    }
    count
}

fn popped_mode_exit_ordinary_room(ctx: &CommandContext<'_>, pane: PaneId) -> u32 {
    let Some(top) = ctx.modes().pane_top_mode_meta(pane) else {
        return 0;
    };
    let ctrl = clients::control_clients(ctx.stores());
    let mut total = ctrl;
    if let ModeZoom::RestoreUnzoom { window: zoom_win } = top.zoom
        && ctx.state().window_is_zoomed(zoom_win)
    {
        total = total
            .saturating_add(ctx.state().window(zoom_win).map_or(0, |w| w.pane_count))
            .saturating_add(clients::window_layout_change_room(ctx.stores(), zoom_win));
    }
    let Some(window) = ctx.state().pane(pane).map(|p| p.window) else {
        return total;
    };
    if top.exit_action == ModeExitAction::KillPane {
        let pane_count = ctx.state().window(window).map_or(0, |w| w.pane_count);
        if pane_count == 1 {
            let emptied = crate::commands::window_commands::sessions_emptied_by_window(ctx, window);
            let exit_room =
                clients::sessions_clients_exit_room(ctx.stores(), &emptied, ctx.guard_client());
            let killed_panes = pane_count.saturating_add(
                crate::commands::window_commands::sessions_total_panes(ctx, &emptied),
            );
            return total
                .saturating_add(killed_panes)
                .saturating_add(clients::kill_window_ordinary_overhead(ctx.stores(), window))
                .saturating_add(exit_room.ordinary);
        }
        let zoom_mult = if ctx.state().window_zoomed_pane(window).is_some() {
            2u32
        } else {
            1u32
        };
        total = total
            .saturating_add(pane_count)
            .saturating_add(1)
            .saturating_add(
                clients::window_layout_change_room(ctx.stores(), window).saturating_mul(zoom_mult),
            )
            .saturating_add(ctrl);
    }
    total.saturating_add(status_redraw_clients_for_window(ctx, window))
}

fn copy_paste_control_notes_room(
    ctx: &CommandContext<'_>,
    paste: CopyPastePlan<'_>,
    bytes: Option<&[u8]>,
) -> u32 {
    let Some(data) = bytes else {
        return 0;
    };
    let ctrl = clients::control_clients(ctx.stores());
    if ctrl == 0 {
        return 0;
    }
    let events = match paste {
        CopyPastePlan::Skip => 0,
        CopyPastePlan::Add { limit, .. } => ctx.buffers().paste_add_event_count(limit, data),
        CopyPastePlan::ReplaceTop { limit } => match ctx.buffers().top() {
            Some(top) => ctx
                .buffers()
                .paste_set_event_count(limit, Some(top.name), data),
            None => ctx.buffers().paste_add_event_count(limit, data),
        },
    };
    events.saturating_mul(ctrl)
}

fn pop_copy_mode_and_emit(ctx: &mut CommandContext<'_>, pane: PaneId) {
    if let Some(popped) = ctx.stores_mut().pop_pane_mode(pane) {
        let mut reqs = StagedRequests::new();
        finish_popped_mode(ctx.stores_mut(), pane, popped, &mut reqs);
        ctx.emit_staged_requests(&mut reqs);
    }
}

pub(crate) fn finish_copy_action(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    client: Option<ClientId>,
    action: &CopyAction,
    outcome: &CompletionOutcome<'_>,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::CopyModeDone {
            exited,
            copied,
            pipe_command,
        } => {
            if ctx.state().pane(pane).is_none() {
                return CommandResult::Done;
            }
            if !exited && let Some(mode) = ctx.modes_mut().copy_mode_mut(pane) {
                update_selection_drag(&mut mode.settings, action);
            }
            let copied_bytes = copied.filter(|bytes| !bytes.is_empty());
            let store_plan = build_copy_store_plan(ctx, client, action, copied_bytes);
            let pipe_cmd = pipe_command
                .filter(|cmd| !cmd.is_empty())
                .map(<[u8]>::to_vec)
                .or_else(|| action_pipe_command(action).map(<[u8]>::to_vec));
            let refusable = u32::from(store_plan.clipboard == CopyClipboardMode::Emit)
                .saturating_add(u32::from(pipe_cmd.is_some()));
            if refusable > 0 {
                let exit_room = if exited {
                    popped_mode_exit_ordinary_room(ctx, pane)
                } else {
                    0
                };
                let needed = refusable.saturating_add(exit_room).saturating_add(
                    copy_paste_control_notes_room(ctx, store_plan.paste, copied_bytes),
                );
                if !ctx.has_output_room(needed) {
                    if exited {
                        pop_copy_mode_and_emit(ctx, pane);
                    }
                    return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
                }
            }
            let store_err = copied_bytes
                .and_then(|bytes| store_copied_bytes(ctx, pane, client, &store_plan, bytes).err());
            if exited {
                pop_copy_mode_and_emit(ctx, pane);
            }
            if let Some(result) = store_err {
                return result;
            }
            if let Some(command) = pipe_cmd {
                return start_copy_pipe_job(command);
            }
            CommandResult::Done
        }
        CompletionOutcome::Failed { reason } => CommandResult::Error(reason.to_vec()),
        _ => CommandResult::Error(b"unexpected completion for copy mode action".to_vec()),
    }
}

fn update_selection_drag(settings: &mut CopySettings, action: &CopyAction) {
    use CopyAction::*;
    settings.cursor_drag = match action {
        BeginSelection | SelectLine | SelectWord | MouseDragStart { .. } => {
            CursorDrag::EndSelection
        }
        OtherEnd => match settings.cursor_drag {
            CursorDrag::EndSelection => CursorDrag::StartSelection,
            CursorDrag::StartSelection | CursorDrag::None => CursorDrag::EndSelection,
        },
        ClearSelection | AppendSelection | CopySelection(_) | CopyEndOfLine(_) | CopyLine(_)
        | CopyPipe(_) | CopyPipeEndOfLine(_) | CopyPipeLine(_) | Pipe(_) => CursorDrag::None,
        _ => return,
    };
}

fn start_copy_pipe_job(command: Vec<u8>) -> CommandResult {
    CommandResult::Wait {
        request: RequestKind::RunJob {
            command,
            directory: None,
            environment: Vec::new(),
            stderr: crate::io::JobStderr::Discard,
            output_mode: crate::io::JobOutputMode::OnExit,
        },
        on_complete: Box::new(|_, job_outcome| match *job_outcome {
            CompletionOutcome::Failed { reason } => CommandResult::Error(reason.to_vec()),
            _ => CommandResult::Done,
        }),
    }
}

fn store_copied_bytes(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    client: Option<ClientId>,
    plan: &CopyStorePlan<'_>,
    bytes: &[u8],
) -> Result<(), CommandResult> {
    let now_secs = ctx.now_ms().div_euclid(1_000);
    let paste_result = match plan.paste {
        CopyPastePlan::Skip => None,
        CopyPastePlan::ReplaceTop { limit } => {
            if let Some((top_name, mut combined)) = ctx
                .buffers()
                .top()
                .map(|top| (top.name.to_vec(), top.data.to_vec()))
            {
                if combined.len().saturating_add(bytes.len()) > COPY_APPEND_BYTES_MAX {
                    return Err(CommandResult::Error(
                        format!("copy append too large (max {COPY_APPEND_BYTES_MAX} bytes)")
                            .into_bytes(),
                    ));
                }
                combined.extend_from_slice(bytes);
                Some(
                    ctx.buffers_mut()
                        .paste_set(limit, now_secs, Some(&top_name), &combined),
                )
            } else {
                Some(ctx.buffers_mut().paste_add(limit, now_secs, None, bytes))
            }
        }
        CopyPastePlan::Add { limit, prefix } => {
            Some(ctx.buffers_mut().paste_add(limit, now_secs, prefix, bytes))
        }
    };
    if let Some(res) = paste_result {
        match res {
            Ok(events) => ctx.push_buffer_events(events),
            Err(err) => return Err(buffer_failure_result(ctx, &err)),
        }
    }
    if plan.clipboard == CopyClipboardMode::Emit {
        let _ = ctx
            .emit_request(RequestKind::SetClipboard {
                client,
                selection: Vec::new(),
                data: bytes.to_vec(),
            })
            .expect("output room checked before copy-mode clipboard");
        ctx.modes_mut().push_event(ModeEvent::SetClipboard { pane });
    }
    Ok(())
}

fn buffer_failure_result(ctx: &mut CommandContext<'_>, error: &BufferFailure) -> CommandResult {
    if let Some(diff) = error.difference() {
        ctx.record_difference(diff.quirk_id());
    }
    CommandResult::Error(error.to_bytes())
}

fn copy_action_flags(action: &CopyAction) -> (bool, bool, Option<&[u8]>, bool) {
    match action {
        CopyAction::AppendSelection | CopyAction::AppendSelectionAndCancel => {
            (true, true, None, true)
        }
        CopyAction::CopyEndOfLine(a)
        | CopyAction::CopyEndOfLineAndCancel(a)
        | CopyAction::CopyLine(a)
        | CopyAction::CopyLineAndCancel(a)
        | CopyAction::CopySelection(a)
        | CopyAction::CopySelectionAndCancel(a)
        | CopyAction::CopySelectionNoClear(a) => copy_args_flags(a),
        CopyAction::CopyPipe(a)
        | CopyAction::CopyPipeAndCancel(a)
        | CopyAction::CopyPipeEndOfLine(a)
        | CopyAction::CopyPipeEndOfLineAndCancel(a)
        | CopyAction::CopyPipeLine(a)
        | CopyAction::CopyPipeLineAndCancel(a)
        | CopyAction::CopyPipeNoClear(a) => copy_pipe_args_flags(a),
        CopyAction::Pipe(_) | CopyAction::PipeAndCancel(_) | CopyAction::PipeNoClear(_) => {
            (false, false, None, false)
        }
        _ => (true, false, None, false),
    }
}

fn copy_args_flags(args: &CopyArgs) -> (bool, bool, Option<&[u8]>, bool) {
    (
        args.set_paste,
        args.set_clipboard,
        args.prefix.as_deref(),
        false,
    )
}

fn copy_pipe_args_flags(args: &CopyPipeArgs) -> (bool, bool, Option<&[u8]>, bool) {
    (
        args.set_paste,
        args.set_clipboard,
        args.prefix.as_deref(),
        false,
    )
}

fn action_pipe_command(action: &CopyAction) -> Option<&[u8]> {
    match action {
        CopyAction::CopyPipe(a)
        | CopyAction::CopyPipeAndCancel(a)
        | CopyAction::CopyPipeEndOfLine(a)
        | CopyAction::CopyPipeEndOfLineAndCancel(a)
        | CopyAction::CopyPipeLine(a)
        | CopyAction::CopyPipeLineAndCancel(a)
        | CopyAction::CopyPipeNoClear(a) => a.command.as_deref(),
        CopyAction::Pipe(a) | CopyAction::PipeAndCancel(a) | CopyAction::PipeNoClear(a) => {
            a.command.as_deref()
        }
        _ => None,
    }
}

pub(crate) fn new_copy_settings(
    options: &OptionStore,
    pane: PaneId,
    source_pane: PaneId,
    scroll_exit: bool,
    hide_position: bool,
) -> CopySettings {
    let mut settings = CopySettings::new();
    settings.source = if source_pane == pane {
        CopySource::SamePane
    } else {
        CopySource::OtherPane
    };
    settings.mode_keys = pane_mode_keys(options, pane);
    settings.scroll_exit = scroll_exit;
    settings.hide_position = hide_position;
    settings.line_numbers = LineNumbers::FromOption;
    settings.line_numbers_option = pane_line_numbers_option(options, pane);
    settings
}

fn resolve_copy_mode_mouse_pane(ctx: &CommandContext<'_>) -> Option<PaneId> {
    if !ctx.has_flag(b'M') {
        return ctx.target().pane;
    }
    let m = ctx.mouse_event()?;
    let fs = find::resolve_from_mouse(ctx.state(), m.target)?;
    let (sid, mpane) = (fs.session?, fs.pane?);
    let client_session = ctx
        .client()
        .and_then(|c| ctx.state().client(c))
        .and_then(|c| c.session);
    (client_session == Some(sid)).then_some(mpane)
}

fn copy_mode_mouse_scroll_room(ctx: &CommandContext<'_>, pane: PaneId) -> Option<u32> {
    let top = ctx.modes().pane_top_mode(pane);
    if top.is_some_and(PaneModeKind::no_stack)
        && ctx
            .modes()
            .pane_top_mode_meta(pane)
            .is_some_and(|meta| meta.exit_action == ModeExitAction::KillPane)
    {
        return None;
    }
    let ctrl = clients::control_clients(ctx.stores());
    let mode_notes = match top {
        Some(PaneModeKind::Copy) => 0,
        Some(kind) if kind.no_stack() => ctrl.saturating_mul(2),
        _ => ctrl,
    };
    let drag_reqs = if ctx.has_flag(b'M')
        && let Some(m) = ctx.mouse_event()
        && cmd_mouse_at_pos(ctx.stores(), pane, m, true)
            .or_else(|| cmd_mouse_at_pos(ctx.stores(), pane, m, false))
            .is_some()
    {
        1u32.saturating_add(u32::from(
            cmd_mouse_at_pos(ctx.stores(), pane, m, false).is_some(),
        ))
    } else {
        0
    };
    Some(mode_notes.saturating_add(drag_reqs).saturating_add(1))
}

pub(crate) fn exec_copy_mode_mouse(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(pane) = resolve_copy_mode_mouse_pane(ctx) else {
        return CommandResult::Done;
    };
    let client = ctx.client();
    if ctx.has_flag(b'S')
        && client.is_some()
        && let Some(needed) = copy_mode_mouse_scroll_room(ctx, pane)
        && !ctx.has_output_room(needed)
    {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let source_pane = if ctx.has_flag(b's') {
        ctx.source().pane.unwrap_or(pane)
    } else {
        pane
    };
    let scroll_exit = ctx.has_flag(b'e');
    let hide_position = ctx.has_flag(b'H');
    let mut settings =
        new_copy_settings(ctx.options(), pane, source_pane, scroll_exit, hide_position);
    settings.line_numbers = LineNumbers::Off;
    let exit_action = if ctx.has_flag(b'k') {
        ModeExitAction::KillPane
    } else {
        ModeExitAction::Keep
    };
    match ctx.stores_mut().push_pane_mode_with_exit(
        pane,
        PaneModeKind::Copy,
        PaneMode::Copy(CopyModeState {
            source_pane,
            settings: settings.clone(),
            repeat_prefix: 1,
        }),
        exit_action,
    ) {
        Ok(pushed) => {
            if let Some(popped) = pushed.killed_no_stack {
                let mut requests = StagedRequests::new();
                finish_popped_mode(ctx.stores_mut(), pane, popped, &mut requests);
                ctx.emit_staged_requests(&mut requests);
                return CommandResult::Done;
            }
            maybe_show_modal_scrollbar_on_copy_entry(ctx, pane);
            if let Some(result) = maybe_start_copy_mode_mouse_drag(ctx, client, pane) {
                return result;
            }
        }
        Err(message) => {
            ctx.record_difference(QUIRK_PANE_MODES_LIMIT);
            return CommandResult::Error(message);
        }
    }
    if ctx.has_flag(b'S') && client.is_some() {
        return dispatch_copy_mode_mouse_scroll(
            ctx,
            client,
            pane,
            source_pane,
            settings,
            scroll_exit,
        );
    }
    CommandResult::Done
}

fn dispatch_copy_mode_mouse_scroll(
    ctx: &CommandContext<'_>,
    client: Option<ClientId>,
    pane: PaneId,
    source_pane: PaneId,
    settings: CopySettings,
    scroll_exit: bool,
) -> CommandResult {
    let active_source = ctx
        .modes()
        .pane_copy_mode(pane)
        .map_or(source_pane, |m| m.source_pane);
    let cur_settings = ctx
        .modes()
        .pane_copy_settings(pane)
        .cloned()
        .unwrap_or(settings);
    let action = CopyAction::ScrollToMouse { scroll_exit };
    let tc = ctx.target_client().or(client);
    CommandResult::Wait {
        request: RequestKind::CopyModeAction {
            pane,
            source_pane: active_source,
            action: action.clone(),
            settings: cur_settings,
            repeat_count: 1,
        },
        on_complete: Box::new(move |ctx, outcome| {
            finish_copy_action(ctx, pane, tc, &action, outcome)
        }),
    }
}

fn maybe_start_copy_mode_mouse_drag(
    ctx: &mut CommandContext<'_>,
    client: Option<ClientId>,
    pane: PaneId,
) -> Option<CommandResult> {
    if !ctx.has_flag(b'M') {
        return None;
    }
    let cid = client?;
    let m = ctx.mouse_event()?;
    let (sx, sy) = cmd_mouse_at_pos(ctx.stores(), pane, m, true)
        .or_else(|| cmd_mouse_at_pos(ctx.stores(), pane, m, false))?;
    if let Some(mode) = ctx.modes_mut().copy_mode_mut(pane) {
        mode.settings.cursor_drag = CursorDrag::EndSelection;
    }
    set_client_drag(ctx.stores_mut(), cid, MouseDragKind::CopyDrag { pane });
    let mut drag_step = KeyStepResult::default();
    emit_copy_drag_action(
        ctx.stores(),
        pane,
        CopyAction::MouseDragStart { x: sx, y: sy },
        &mut drag_step,
    );
    if let Some((ux, uy)) = cmd_mouse_at_pos(ctx.stores(), pane, m, false) {
        emit_copy_drag_action(
            ctx.stores(),
            pane,
            CopyAction::MouseDragUpdate { x: ux, y: uy },
            &mut drag_step,
        );
    }
    let res = apply_key_step_in_context(ctx, drag_step);
    (!matches!(res, CommandResult::Done)).then_some(res)
}

pub(crate) fn maybe_show_modal_scrollbar_on_copy_entry(ctx: &mut CommandContext<'_>, pane: PaneId) {
    let now_ms = ctx.now_ms();
    let _ = ctx.stores_mut().show_pane_scrollbar_auto_hide(pane, now_ms);
}

pub(crate) fn enter_pane_view_mode(
    stores: &mut Stores,
    now_ms: u64,
    pane: PaneId,
    requests: &mut StagedRequests,
) -> Result<bool, Vec<u8>> {
    if stores.state.pane(pane).is_none() {
        return Ok(false);
    }
    if stores.modes.pane_top_mode(pane) == Some(PaneModeKind::View) {
        return Ok(true);
    }
    let mut settings = CopySettings::view();
    settings.mode_keys = pane_mode_keys(&stores.options, pane);
    settings.line_numbers_option = pane_line_numbers_option(&stores.options, pane);
    let result = stores.push_pane_mode_with_exit(
        pane,
        PaneModeKind::View,
        PaneMode::Copy(CopyModeState {
            source_pane: pane,
            settings,
            repeat_prefix: 1,
        }),
        ModeExitAction::Keep,
    )?;
    if let Some(popped) = result.killed_no_stack {
        finish_popped_mode(stores, pane, popped, requests);
        return Ok(false);
    }
    let _ = stores.show_pane_scrollbar_auto_hide(pane, now_ms);
    Ok(true)
}
