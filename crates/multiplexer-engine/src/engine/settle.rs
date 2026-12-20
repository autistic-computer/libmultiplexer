use multiplexer_lang::CommandKind;
use multiplexer_state::{LinkRef, SessionId, State, StateEvent, WindowId, find::FindState};

use crate::{
    clients::{self, ControlGuard},
    commands::cmd_has_flag,
    context::{
        BackAppend, CommandResult, ContextEffects, FrontInsert, InsertedCommands, LineSanitize,
        PendingBackgroundJob, PendingDelayedJob, PrintedLine, QueueClient,
    },
    hooks,
    io::{ClientKind, CommandId, Difference, Output, Reply, ReplyKind},
};

use super::{
    Engine, QUIRK_CLI_PRINT_BEFORE_SHOW_BUFFER, QUIRK_CLI_SAVE_BUFFER_CONSUMES_STDOUT,
    QUIRK_CLI_SHOW_BUFFER_CONSUMES_STDOUT, SettledCommand,
};

impl Engine {
    pub(super) fn settle_command_result(
        &mut self,
        now_ms: u64,
        mut frame: SettledCommand,
        result: CommandResult,
        mut effects: ContextEffects,
        events_before: usize,
        output: &mut Output,
    ) {
        if let Some(installed) = effects.installed_popup.take() {
            frame.installed_popup = Some(installed);
        }
        if let Some((quirk_id, message)) = effects.limit_error.take() {
            self.finish_context_limit_error(now_ms, frame, effects, quirk_id, message, output);
            return;
        }
        if !matches!(result, CommandResult::NeedFacts { .. }) {
            self.restore_deferred_frame(&mut frame, &mut effects);
        }
        match result {
            CommandResult::Done => {
                self.finish_command_done(now_ms, &mut frame, effects, output);
            }
            CommandResult::QuietError => {
                self.finish_command_failed(now_ms, &frame, None, effects, output);
            }
            CommandResult::Error(message) => {
                self.finish_command_failed(now_ms, &frame, Some(message), effects, output);
            }
            CommandResult::ContinueError(message) => {
                self.finish_command_continue_error(now_ms, &frame, message, effects, output);
            }
            CommandResult::NotBuilt(reason) => {
                self.release_unapplied_front_inserts(&effects.queue_front);
                self.finish_non_done_events(now_ms, output);
                self.finish_guard_and_resizes(frame.guard, true, output);
                self.fail_not_built(frame.id, frame.queue_key(), frame.group, reason, output);
            }
            CommandResult::Park(request) => {
                self.finish_wait_or_park_events(now_ms, &mut frame, output);
                self.enter_park(now_ms, frame, request, effects, output);
            }
            CommandResult::Wait {
                request,
                on_complete,
            } => {
                self.finish_wait_or_park_events(now_ms, &mut frame, output);
                self.enter_wait(now_ms, frame, request, on_complete, effects, output);
            }
            CommandResult::WaitDeadline { at_ms, on_fire } => {
                self.finish_non_done_events(now_ms, output);
                self.enter_wait_deadline(now_ms, frame, at_ms, on_fire, effects, output);
            }
            CommandResult::NeedFacts {
                queries,
                resume,
                trace,
            } => {
                self.enter_need_facts(
                    now_ms,
                    frame,
                    queries,
                    resume,
                    trace,
                    effects,
                    events_before,
                    output,
                );
            }
        }
    }

    pub(super) fn finish_command_failed(
        &mut self,
        now_ms: u64,
        frame: &SettledCommand,
        error_message: Option<Vec<u8>>,
        effects: ContextEffects,
        output: &mut Output,
    ) {
        self.drain_state_differences(output);
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            false,
            output,
        );
        self.stores.set_defer_pruning(false);
        if let Some(message) = error_message {
            self.deliver_async_prefix(now_ms, frame, effects.lines, effects.async_errors, output);
            self.deliver_command_error(
                now_ms,
                frame.id,
                frame.queue_client,
                frame.exec_client,
                frame.guard.is_some(),
                message,
                output,
            );
        } else if frame.guard.is_some() {
            self.deliver_async_prefix(now_ms, frame, effects.lines, effects.async_errors, output);
            push_error_reply(output, frame.id, Vec::new());
        } else {
            self.deliver_done_output(
                now_ms,
                frame,
                effects.lines,
                effects.raw_output,
                effects.async_errors,
                effects.exit_status,
                output,
            );
        }
        self.finish_guard_and_resizes(frame.guard, true, output);
        self.finish_command_error(
            now_ms,
            frame,
            effects.inserted,
            effects.queue_front,
            effects.queue_back,
            effects.background_jobs,
            effects.delayed_jobs,
            output,
        );
    }

    pub(super) fn finish_non_done_events(&mut self, now_ms: u64, output: &mut Output) {
        self.drain_state_differences(output);
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
        if self.stores.state.has_pending_events() {
            self.stores.reconcile_events_phase1(now_ms);
            self.stores.reconcile_events_phase3();
        }
        self.stores.set_defer_pruning(false);
    }

    fn finish_command_continue_error(
        &mut self,
        now_ms: u64,
        frame: &SettledCommand,
        message: Vec<u8>,
        effects: ContextEffects,
        output: &mut Output,
    ) {
        self.finish_non_done_events(now_ms, output);
        self.deliver_async_prefix(now_ms, frame, effects.lines, effects.async_errors, output);
        self.deliver_command_error(
            now_ms,
            frame.id,
            frame.queue_client,
            frame.exec_client,
            frame.guard.is_some(),
            message,
            output,
        );
        self.finish_guard_and_resizes(frame.guard, false, output);
        let _ = self.apply_queue_effects(
            frame,
            0,
            effects.inserted,
            effects.queue_front,
            effects.queue_back,
        );
        self.register_async_jobs(frame, effects.background_jobs, effects.delayed_jobs);
        self.flush_hook_stage_and_woken(output);
    }

    fn finish_stop_server(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        effects: ContextEffects,
        output: &mut Output,
    ) {
        self.release_unapplied_front_inserts(&effects.queue_front);
        self.finish_non_done_events(now_ms, output);
        self.server_stopped = true;
        let (mut dropped_guards, dropped_depths) = self.queues.clear_all();
        self.release_dropped_source_depths(&dropped_depths);
        self.hook_stage.clear();
        dropped_guards.extend(
            self.deferred_callbacks
                .drain(..)
                .filter_map(|cb| cb.frame.guard),
        );
        dropped_guards.extend(
            self.background_jobs
                .drain(..)
                .filter_map(|job| job.frame.guard),
        );
        dropped_guards.extend(
            self.delayed_jobs
                .drain(..)
                .filter_map(|job| job.frame.guard),
        );
        self.stores.format_jobs.get_mut().clear();
        self.drain_state_differences(output);
        self.record_cli_buffer_stream_differences(
            frame,
            effects.raw_output.is_some(),
            !effects.lines.is_empty(),
            output,
        );
        self.deliver_done_output(
            now_ms,
            frame,
            effects.lines,
            effects.raw_output,
            effects.async_errors,
            effects.exit_status,
            output,
        );
        clients::finish_control_guard(
            &mut self.stores,
            output,
            &mut self.next_request_id,
            frame.guard.take(),
            false,
        );
        self.close_dropped_control_guards(&mut dropped_guards, output);
    }

    fn finish_command_done(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        effects: ContextEffects,
        output: &mut Output,
    ) {
        if effects.stop_server {
            self.finish_stop_server(now_ms, frame, effects, output);
            return;
        }
        if !self.apply_queue_effects(
            frame,
            frame.group,
            effects.inserted,
            effects.queue_front,
            effects.queue_back,
        ) {
            self.finish_non_done_events(now_ms, output);
            self.finish_guard_error(
                frame.id,
                frame.queue_key(),
                frame.group,
                frame.guard.take(),
                b"command queue full".to_vec(),
                output,
            );
            return;
        }
        self.register_async_jobs(frame, effects.background_jobs, effects.delayed_jobs);
        if let Some(explicit) = effects.updated_current {
            frame.shared_current.set(explicit);
            frame.current = explicit;
        } else if let Some(next) = compute_updated_current(&self.stores.state, frame) {
            frame.shared_current.set(next);
            frame.current = next;
        }
        if let Some((popup_client, status)) = effects.closed_popup {
            let _ = self.release_waiting_popup(popup_client, status, output);
        }
        let _ = self.drain_closed_popups(output);
        self.flush_pending_editors(now_ms, output);
        self.cleanup_vanished_editors(output);
        if let Some(owner) = effects.wait_prompt {
            self.finish_command_done_prompt(now_ms, frame, owner, output);
            return;
        }
        if let Some(popup_client) = effects.wait_popup {
            self.finish_command_done_popup(now_ms, frame, popup_client, output);
            return;
        }
        self.drain_state_differences(output);
        self.record_cli_buffer_stream_differences(
            frame,
            effects.raw_output.is_some(),
            !effects.lines.is_empty(),
            output,
        );
        self.deliver_done_output(
            now_ms,
            frame,
            effects.lines,
            effects.raw_output,
            effects.async_errors,
            effects.exit_status,
            output,
        );
        self.finish_done_notifications_and_hooks(
            now_ms,
            frame,
            effects.run_hook_now,
            effects.fire_event,
            output,
        );
    }

    fn finish_done_sizes(&mut self, frame: &SettledCommand, output: &mut Output) {
        let kind = frame.command.kind;
        if matches!(kind, CommandKind::SetOption | CommandKind::SetWindowOption) {
            clients::after_option_changed(&mut self.stores, output, &mut self.next_request_id);
            return;
        }
        if command_updates_window_latest(kind)
            && let Some(cid) = frame.client.or(frame.target_client)
        {
            clients::update_latest_for_client(&mut self.stores, cid);
        }
        if !command_recalculates_sizes(kind) {
            return;
        }
        clients::recalculate_sizes_now(&mut self.stores, output, &mut self.next_request_id, false);
    }

    fn finish_done_notifications_and_hooks(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        run_hook_now: Option<Vec<u8>>,
        fire_event: Option<Vec<u8>>,
        output: &mut Output,
    ) {
        self.finish_done_sizes(frame, output);
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
        self.finish_guard_and_resizes(frame.guard.take(), false, output);
        self.release_stale_waiting_prompt(output);
        if let Some(hook_name) = run_hook_now
            && let Err(message) = hooks::run_hook_now(
                &mut self.stores,
                &mut self.hook_stage,
                now_ms,
                frame.insert_client(),
                &frame.caller,
                frame.event_key,
                &frame.target,
                &frame.hook_ctx,
                &hook_name,
                output,
            )
        {
            self.deliver_command_error(
                now_ms,
                frame.id,
                frame.queue_client,
                frame.exec_client,
                false,
                message,
                output,
            );
        }
        if let Some(event_name) = fire_event {
            hooks::on_user_event(
                &mut self.stores,
                &mut self.hook_stage,
                now_ms,
                frame.exec_client,
                &frame.target,
                &frame.hook_ctx,
                &event_name,
            );
        }
        hooks::after_command_ok(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            frame,
            output,
        );
        self.stores.set_defer_pruning(false);
        self.flush_hook_stage_and_woken(output);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "applies queue effects, async jobs, and error hooks on command error"
    )]
    fn finish_command_error(
        &mut self,
        now_ms: u64,
        frame: &SettledCommand,
        inserted: Vec<InsertedCommands>,
        queue_front: Vec<FrontInsert>,
        queue_back: Vec<BackAppend>,
        background_jobs: Vec<PendingBackgroundJob>,
        delayed_jobs: Vec<PendingDelayedJob>,
        output: &mut Output,
    ) {
        self.remove_group(frame.queue_key(), frame.group);
        let _ = self.apply_queue_effects(frame, 0, inserted, queue_front, queue_back);
        self.register_async_jobs(frame, background_jobs, delayed_jobs);
        hooks::after_command_error(&mut self.stores, &mut self.hook_stage, now_ms, frame);
        self.flush_hook_stage_and_woken(output);
    }

    pub(super) fn finish_guard_and_resizes(
        &mut self,
        guard: Option<ControlGuard>,
        is_error: bool,
        output: &mut Output,
    ) {
        clients::finish_control_guard(
            &mut self.stores,
            output,
            &mut self.next_request_id,
            guard,
            is_error,
        );
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
    }

    fn deliver_command_lines(
        &mut self,
        now_ms: u64,
        frame: &SettledCommand,
        lines: Vec<PrintedLine>,
        output: &mut Output,
    ) -> Vec<Vec<u8>> {
        if lines.is_empty() {
            return Vec::new();
        }
        match frame.exec_client {
            QueueClient::Connected(cid) | QueueClient::Lent(cid) => {
                if let Some(pane) =
                    clients::active_pane_for_attached_terminal(&self.stores, frame.exec_client)
                {
                    let plain: Vec<Vec<u8>> = lines.into_iter().map(|line| line.bytes).collect();
                    if let Err(err) = clients::emit_pane_view_lines(
                        &mut self.stores,
                        output,
                        &mut self.next_request_id,
                        now_ms,
                        pane,
                        plain,
                    ) {
                        self.deliver_command_error(
                            now_ms,
                            frame.id,
                            frame.queue_client,
                            frame.exec_client,
                            frame.guard.is_some(),
                            err,
                            output,
                        );
                    }
                    return Vec::new();
                }
                let sanitized: Vec<Vec<u8>> = lines
                    .into_iter()
                    .map(|line| match line.sanitize {
                        LineSanitize::Normal => {
                            clients::sanitize_client_bytes(&self.stores, cid, line.bytes)
                        }
                        LineSanitize::PreserveRaw => line.bytes,
                    })
                    .collect();
                let is_control = self
                    .stores
                    .client_meta(cid)
                    .is_some_and(|meta| meta.kind == ClientKind::Control);
                let in_open_guard = frame.id.is_none() && frame.guard.is_some();
                if is_control && (in_open_guard || frame.queue_client.carried() != Some(cid)) {
                    for line in sanitized {
                        let ids = &mut self.next_request_id;
                        if in_open_guard {
                            clients::write_control_line(output, ids, cid, line);
                        } else {
                            clients::deliver_control_line(&mut self.stores, output, ids, cid, line);
                        }
                    }
                    return Vec::new();
                }
                sanitized
            }
            QueueClient::Cli(_) => lines.into_iter().map(|line| line.bytes).collect(),
            QueueClient::None => {
                if frame.id.is_none() {
                    Vec::new()
                } else {
                    lines.into_iter().map(|line| line.bytes).collect()
                }
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "routes command errors across attached terminal, control, unattached, and null clients"
    )]
    pub(super) fn deliver_command_error(
        &mut self,
        now_ms: u64,
        id: Option<CommandId>,
        queue_client: QueueClient,
        exec_client: QueueClient,
        has_guard: bool,
        message: Vec<u8>,
        output: &mut Output,
    ) {
        match exec_client {
            QueueClient::Connected(cid) | QueueClient::Lent(cid) => {
                if clients::active_pane_for_attached_terminal(&self.stores, exec_client).is_some() {
                    clients::emit_attached_terminal_error(
                        &mut self.stores,
                        output,
                        &mut self.next_request_id,
                        now_ms,
                        cid,
                        &message,
                    );
                    if id.is_some() || queue_client == QueueClient::Connected(cid) {
                        push_error_reply(output, id, message);
                    }
                    return;
                }
                clients::record_client_error_message(
                    &mut self.stores,
                    Some(cid),
                    now_ms,
                    &message,
                    output,
                );
                let sanitized = clients::sanitize_client_bytes(&self.stores, cid, message);
                let is_control = self
                    .stores
                    .client_meta(cid)
                    .is_some_and(|meta| meta.kind == ClientKind::Control);
                if is_control && id.is_none() && has_guard {
                    clients::write_control_line(output, &mut self.next_request_id, cid, sanitized);
                } else if is_control && !has_guard && queue_client != QueueClient::Connected(cid) {
                    clients::deliver_control_line(
                        &mut self.stores,
                        output,
                        &mut self.next_request_id,
                        cid,
                        sanitized,
                    );
                } else {
                    push_error_reply(output, id, sanitized);
                }
            }
            QueueClient::Cli(_) => {
                clients::record_client_error_message(
                    &mut self.stores,
                    None,
                    now_ms,
                    &message,
                    output,
                );
                push_error_reply(output, id, message);
            }
            QueueClient::None => {
                if id.is_none() {
                    self.record_detached_hook_error(now_ms, &message, output);
                } else {
                    push_error_reply(output, id, message);
                }
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "delivers final command lines, raw output, async errors, and exit status"
    )]
    fn deliver_done_output(
        &mut self,
        now_ms: u64,
        frame: &SettledCommand,
        lines: Vec<PrintedLine>,
        raw_output: Option<Vec<u8>>,
        async_errors: Vec<Vec<u8>>,
        exit_status: Option<u32>,
        output: &mut Output,
    ) {
        let reply_lines = self.deliver_command_lines(now_ms, frame, lines, output);
        if async_errors.is_empty() {
            let kind = match raw_output {
                Some(data) => ReplyKind::OkRaw { data },
                None => match exit_status {
                    Some(status) if status != 0 => ReplyKind::ExitStatus {
                        lines: reply_lines,
                        status,
                    },
                    _ => ReplyKind::Ok { lines: reply_lines },
                },
            };
            output.push_reply(Reply {
                command: frame.id,
                kind,
            });
            return;
        }
        if let Some(data) = raw_output {
            output.push_reply(Reply {
                command: frame.id,
                kind: ReplyKind::OkRaw { data },
            });
        } else if !reply_lines.is_empty() {
            output.push_reply(Reply {
                command: frame.id,
                kind: ReplyKind::Ok { lines: reply_lines },
            });
        }
        for message in async_errors {
            self.deliver_command_error(
                now_ms,
                frame.id,
                frame.queue_client,
                frame.exec_client,
                frame.guard.is_some(),
                message,
                output,
            );
        }
    }

    pub(super) fn deliver_async_prefix(
        &mut self,
        now_ms: u64,
        frame: &SettledCommand,
        lines: Vec<PrintedLine>,
        async_errors: Vec<Vec<u8>>,
        output: &mut Output,
    ) {
        let reply_lines = self.deliver_command_lines(now_ms, frame, lines, output);
        if !reply_lines.is_empty() {
            output.push_reply(Reply {
                command: frame.id,
                kind: ReplyKind::Ok { lines: reply_lines },
            });
        }
        for message in async_errors {
            self.deliver_command_error(
                now_ms,
                frame.id,
                frame.queue_client,
                frame.exec_client,
                frame.guard.is_some(),
                message,
                output,
            );
        }
    }

    fn record_cli_buffer_stream_differences(
        &mut self,
        frame: &SettledCommand,
        has_raw_output: bool,
        has_lines: bool,
        output: &mut Output,
    ) {
        if frame.client.is_some() {
            return;
        }
        if has_raw_output {
            let prior_printed = output.replies().iter().any(|reply| match &reply.kind {
                ReplyKind::Ok { lines } | ReplyKind::ExitStatus { lines, .. } => !lines.is_empty(),
                ReplyKind::OkRaw { .. }
                | ReplyKind::Error { .. }
                | ReplyKind::NotBuilt { .. }
                | ReplyKind::ClientConnected { .. } => false,
            });
            if prior_printed {
                output.push_difference(Difference::new(QUIRK_CLI_PRINT_BEFORE_SHOW_BUFFER));
            }
            self.cli_raw_buffer_source = Some(frame.command.kind);
        } else if has_lines && let Some(source_kind) = self.cli_raw_buffer_source {
            let quirk = if source_kind == CommandKind::SaveBuffer {
                QUIRK_CLI_SAVE_BUFFER_CONSUMES_STDOUT
            } else {
                QUIRK_CLI_SHOW_BUFFER_CONSUMES_STDOUT
            };
            output.push_difference(Difference::new(quirk));
        }
    }
}

pub(super) fn emit_resumed_wait_reply(
    output: &mut Output,
    command: Option<CommandId>,
    lines: Vec<Vec<u8>>,
    error: Option<Vec<u8>>,
    difference: Option<&'static str>,
    exit_status: Option<u32>,
) {
    if let Some(quirk) = difference {
        output.push_difference(Difference::new(quirk));
    }
    if let Some(message) = error {
        push_error_reply(output, command, message);
    } else if let Some(status) = exit_status
        && status != 0
    {
        output.push_reply(Reply {
            command,
            kind: ReplyKind::ExitStatus { lines, status },
        });
    } else {
        output.push_reply(Reply {
            command,
            kind: ReplyKind::Ok { lines },
        });
    }
}

pub(super) fn push_error_reply(output: &mut Output, command: Option<CommandId>, message: Vec<u8>) {
    output.push_reply(Reply {
        command,
        kind: ReplyKind::Error { message },
    });
}

const fn command_updates_window_latest(kind: CommandKind) -> bool {
    matches!(
        kind,
        CommandKind::SelectWindow
            | CommandKind::NextWindow
            | CommandKind::PreviousWindow
            | CommandKind::LastWindow
            | CommandKind::NewWindow
    )
}

const fn command_recalculates_sizes(kind: CommandKind) -> bool {
    matches!(
        kind,
        CommandKind::LinkWindow
            | CommandKind::MoveWindow
            | CommandKind::SwapWindow
            | CommandKind::SelectWindow
            | CommandKind::NextWindow
            | CommandKind::PreviousWindow
            | CommandKind::LastWindow
            | CommandKind::KillWindow
            | CommandKind::KillSession
            | CommandKind::KillPane
            | CommandKind::SelectLayout
            | CommandKind::NextLayout
            | CommandKind::PreviousLayout
            | CommandKind::LockServer
            | CommandKind::LockSession
            | CommandKind::LockClient
    )
}

fn find_state_from_session(state: &State, sid: SessionId) -> Option<FindState> {
    let sess = state.session(sid)?;
    let link = state.window_link(sid, sess.current_window_index)?;
    let win = state.window(link.window)?;
    Some(FindState {
        session: Some(sid),
        link: Some(LinkRef {
            session: sid,
            index: link.index,
        }),
        window: Some(link.window),
        pane: Some(win.active_pane),
        index: -1,
    })
}

fn find_state_from_link(
    state: &State,
    sid: SessionId,
    index: u32,
    wid: WindowId,
) -> Option<FindState> {
    let win = state.window(wid)?;
    Some(FindState {
        session: Some(sid),
        link: Some(LinkRef {
            session: sid,
            index,
        }),
        window: Some(wid),
        pane: Some(win.active_pane),
        index: -1,
    })
}

pub(super) fn compute_updated_current(state: &State, frame: &SettledCommand) -> Option<FindState> {
    let cmd = &frame.command;
    match cmd.kind {
        CommandKind::SelectWindow
        | CommandKind::NextWindow
        | CommandKind::PreviousWindow
        | CommandKind::LastWindow => compute_select_window_current(state, frame),
        CommandKind::SelectPane | CommandKind::LastPane => {
            let wid = frame.target.window?;
            let after_active = state.events().iter().rev().find_map(|ev| match *ev {
                StateEvent::WindowPaneChanged {
                    window, new_pane, ..
                } if window == wid => Some(new_pane),
                _ => None,
            })?;
            Some(FindState {
                session: frame.target.session,
                link: frame.target.link,
                window: Some(wid),
                pane: Some(after_active),
                index: -1,
            })
        }
        CommandKind::RotateWindow => {
            let wid = frame.target.window?;
            let after_active = state.window(wid)?.active_pane;
            Some(FindState {
                session: frame.target.session,
                link: frame.target.link,
                window: Some(wid),
                pane: Some(after_active),
                index: -1,
            })
        }
        CommandKind::NewSession
        | CommandKind::NewWindow
        | CommandKind::SplitWindow
        | CommandKind::NewPane => compute_creation_current(state, frame),
        CommandKind::BreakPane | CommandKind::JoinPane | CommandKind::MovePane => {
            compute_join_or_move_current(state, frame)
        }
        CommandKind::SwitchClient => {
            if frame.client.is_none()
                || cmd_has_flag(cmd, b'T')
                || cmd_has_flag(cmd, b'n')
                || cmd_has_flag(cmd, b'p')
                || cmd_has_flag(cmd, b'l')
            {
                return None;
            }
            let sid = frame
                .target_client
                .and_then(|cid| state.client(cid).and_then(|c| c.session))?;
            find_state_from_session(state, sid)
        }
        CommandKind::AttachSession => {
            let sid = frame
                .client
                .and_then(|cid| state.client(cid).and_then(|c| c.session))?;
            find_state_from_session(state, sid)
        }
        _ => None,
    }
}

fn compute_join_or_move_current(state: &State, frame: &SettledCommand) -> Option<FindState> {
    let cmd = &frame.command;
    if cmd_has_flag(cmd, b'd') {
        return None;
    }
    if cmd.kind == CommandKind::BreakPane {
        if cmd_has_flag(cmd, b'W') {
            return None;
        }
    } else if frame.source.pane == frame.target.pane
        || (cmd.kind == CommandKind::MovePane
            && b"MPzXYUDLR".iter().any(|&flag| cmd_has_flag(cmd, flag)))
    {
        return None;
    }
    find_state_from_session(state, frame.target.session?)
}

fn compute_creation_current(state: &State, frame: &SettledCommand) -> Option<FindState> {
    let cmd = &frame.command;
    let events = state.events();
    match cmd.kind {
        CommandKind::NewSession => {
            if cmd_has_flag(cmd, b'd') {
                return None;
            }
            let created = events.iter().find_map(|ev| match *ev {
                StateEvent::SessionCreated { session } => Some(session),
                _ => None,
            });
            let sid = created.or_else(|| {
                frame
                    .client
                    .and_then(|cid| state.client(cid).and_then(|c| c.session))
            })?;
            find_state_from_session(state, sid)
        }
        CommandKind::NewWindow => {
            let sid = frame.target.session?;
            let created = events.iter().find_map(|ev| match *ev {
                StateEvent::WindowCreated { window, .. } => Some(window),
                _ => None,
            })?;
            let index = events.iter().find_map(|ev| match *ev {
                StateEvent::WindowLinked {
                    session,
                    index,
                    window,
                    ..
                } if session == sid && window == created => Some(index),
                _ => None,
            })?;
            let is_curw = state
                .session(sid)
                .is_some_and(|s| s.current_window_index == index);
            (!cmd_has_flag(cmd, b'd') || is_curw)
                .then(|| find_state_from_link(state, sid, index, created))
                .flatten()
        }
        CommandKind::SplitWindow | CommandKind::NewPane => {
            if cmd_has_flag(cmd, b'd') {
                return None;
            }
            let wid = frame.target.window?;
            let created = events.iter().find_map(|ev| match *ev {
                StateEvent::PaneCreated {
                    window,
                    pane,
                    respawn: false,
                } if window == wid => Some(pane),
                _ => None,
            })?;
            Some(FindState {
                pane: Some(created),
                index: -1,
                ..frame.target
            })
        }
        _ => None,
    }
}

fn compute_select_window_current(state: &State, frame: &SettledCommand) -> Option<FindState> {
    let cmd = &frame.command;
    let sid = frame.target.session?;
    let nav = matches!(
        cmd.kind,
        CommandKind::NextWindow | CommandKind::PreviousWindow | CommandKind::LastWindow
    ) || cmd_has_flag(cmd, b'n')
        || cmd_has_flag(cmd, b'p')
        || cmd_has_flag(cmd, b'l');
    if nav {
        return find_state_from_session(state, sid);
    }
    let before_curw = state.events().iter().find_map(|ev| match *ev {
        StateEvent::SessionWindowChanged {
            session, old_index, ..
        } if session == sid => Some(old_index),
        _ => None,
    })?;
    if cmd_has_flag(cmd, b'T')
        && frame.target.link.map(|l| l.index) == Some(before_curw)
        && frame.current.session != Some(sid)
    {
        return None;
    }
    find_state_from_session(state, sid)
}

pub(super) fn push_unindexed_not_built(output: &mut Output, reason: &'static str) {
    output.push_reply(Reply {
        command: None,
        kind: ReplyKind::NotBuilt { reason },
    });
}
