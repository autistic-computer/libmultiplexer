use std::mem;

use multiplexer_control::CommandSource;
use multiplexer_lang::{Command, CommandKind, print_command};
use multiplexer_state::{
    ClientId, PaneId, State,
    find::{self, FindContext, FindFlags, FindOutcome, FindState, MouseTarget},
};
use multiplexer_text::key::KeyCode;

use crate::{
    clients::{self, ClientFlags, ControlGuard},
    commands::cmd_flag_value,
    context::{CommandContext, ContextEffects, ContextInit, OwnedCaller, QueueClient, QueueKey},
    hooks::{self, QueueHookContext},
    io::{CommandId, Difference, OUTPUT_REQUEST_LIMIT_MESSAGE, Output, Reply, ReplyKind},
    modes::MouseEventData,
    table::{CommandFlags, CommandHandler, CommandRow, TargetSpec, command_row},
};

use super::settle::push_error_reply;
use super::{Engine, ExecutionResolve, ResolvedExecution, SettledCommand, SharedCurrent};

impl Engine {
    fn resolve_exec_client(&self, queue_client: QueueClient) -> QueueClient {
        match queue_client {
            QueueClient::None => {
                let found = find::find_client(&self.stores.state, &FindContext::empty(), None);
                QueueClient::from_connected(found)
            }
            QueueClient::Lent(client) => QueueClient::Connected(client),
            QueueClient::Connected(_) | QueueClient::Cli(_) => queue_client,
        }
    }

    fn log_fired_command(
        &mut self,
        client: Option<ClientId>,
        event_key: KeyCode,
        now_ms: u64,
        command: &Command,
        output: &mut Output,
    ) {
        let printed = print_command(command);
        clients::record_command_message(
            &mut self.stores,
            client,
            event_key,
            now_ms,
            &printed,
            output,
        );
    }

    #[expect(clippy::too_many_arguments, reason = "executes one popped queue item")]
    pub(super) fn fire_command(
        &mut self,
        now_ms: u64,
        id: Option<CommandId>,
        group: u32,
        queue_client: QueueClient,
        source: CommandSource,
        caller: OwnedCaller,
        shared_current: SharedCurrent,
        event_key: KeyCode,
        mouse_event: Option<MouseEventData>,
        hook_ctx: QueueHookContext,
        source_file: Option<Vec<u8>>,
        parse_verbose: bool,
        command: Command,
        output: &mut Output,
    ) {
        let row = command_row(command.kind);
        let Some((handler, guard)) = self.prepare_command_run(
            now_ms,
            id,
            queue_client,
            group,
            source,
            row,
            &command,
            output,
        ) else {
            return;
        };
        let current = shared_current.get();
        self.log_fired_command(queue_client.carried(), event_key, now_ms, &command, output);
        self.sync_connected_caller_environment(queue_client, &caller);
        let exec_client = self.resolve_exec_client(queue_client);
        let resolved = match self.resolve_execution(
            exec_client.connected(),
            current,
            queue_client.caller_pane(&caller),
            mouse_event.map(|m| m.target),
            &command,
            row,
            output,
        ) {
            ExecutionResolve::Ready(resolved) => resolved,
            ExecutionResolve::Error(message) => {
                self.handle_resolve_error(
                    now_ms,
                    id,
                    queue_client,
                    exec_client,
                    group,
                    guard,
                    &caller,
                    event_key,
                    &command,
                    &current,
                    &hook_ctx,
                    message,
                    output,
                );
                return;
            }
            ExecutionResolve::NotBuilt(reason) => {
                self.finish_guard_and_resizes(guard, true, output);
                self.fail_not_built(id, queue_client.queue_key(), group, reason, output);
                return;
            }
        };
        let frame = SettledCommand::new_fresh(
            id,
            group,
            queue_client,
            exec_client,
            &resolved,
            source,
            guard,
            caller,
            command,
            current,
            shared_current,
            event_key,
            mouse_event,
            hook_ctx,
            source_file,
            parse_verbose,
        );
        self.execute_settled_frame(now_ms, frame, handler, output);
    }

    fn sync_connected_caller_environment(
        &mut self,
        queue_client: QueueClient,
        caller: &OwnedCaller,
    ) {
        if let Some(cid) = queue_client.connected()
            && !caller.environment.is_empty()
        {
            clients::update_client_environment(&mut self.stores, cid, &caller.environment);
        }
    }

    fn execute_settled_frame(
        &mut self,
        now_ms: u64,
        frame: SettledCommand,
        handler: CommandHandler,
        output: &mut Output,
    ) {
        let events_before = self.stores.state.events().len();
        let (result, effects) = self.run_with_frame(&frame, now_ms, output, handler);
        self.settle_command_result(now_ms, frame, result, effects, events_before, output);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "checks command support and opens control guard"
    )]
    fn prepare_command_run(
        &mut self,
        now_ms: u64,
        id: Option<CommandId>,
        queue_client: QueueClient,
        group: u32,
        source: CommandSource,
        row: &CommandRow,
        command: &Command,
        output: &mut Output,
    ) -> Option<(CommandHandler, Option<ControlGuard>)> {
        let client = queue_client.connected();
        let item_client = queue_client.carried();
        if client != item_client && !self.client_is_alive(item_client) {
            self.remove_group(queue_client.queue_key(), group);
            return None;
        }
        let is_control = item_client.is_some_and(|cid| {
            self.stores
                .client_store
                .get(cid)
                .is_some_and(|cs| cs.flags.contains(ClientFlags::CONTROL))
        });
        if is_control
            && output.remaining_request_capacity() < 2
            && !matches!(
                command.kind,
                CommandKind::DetachClient | CommandKind::KillServer
            )
        {
            self.finish_guard_error(
                id,
                queue_client.queue_key(),
                group,
                None,
                OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec(),
                output,
            );
            return None;
        }
        let guard = clients::begin_control_guard(
            &mut self.stores,
            output,
            &mut self.next_request_id,
            item_client,
            now_ms,
            source,
        );
        if guard.is_none() {
            let _ = self.stores.client_store.next_guard_number();
        }
        let Some(handler) = row.handler else {
            self.fail_not_built(
                id,
                queue_client.queue_key(),
                group,
                "command is not built",
                output,
            );
            self.finish_guard_and_resizes(guard, true, output);
            return None;
        };
        if let Some(check) = row.check_supported
            && let Err(reason) = check(command)
        {
            self.fail_not_built(id, queue_client.queue_key(), group, reason, output);
            self.finish_guard_and_resizes(guard, true, output);
            return None;
        }
        Some((handler, guard))
    }

    pub(super) fn run_with_frame<R>(
        &mut self,
        frame: &SettledCommand,
        now_ms: u64,
        output: &mut Output,
        run: impl FnOnce(&mut CommandContext<'_>) -> R,
    ) -> (R, ContextEffects) {
        self.stores.set_defer_pruning(true);
        self.stores.clear_last_pane_meta_mut();
        let mut ctx = CommandContext::new(
            &mut self.stores,
            output,
            &mut self.next_request_id,
            &mut self.scratch,
            ContextInit {
                command: &frame.command,
                exec_client: frame.exec_client,
                guard_client: frame.guard.as_ref().map(|g| g.client),
                target_client: frame.target_client,
                caller: &frame.caller,
                current: frame.current,
                source: frame.source,
                target: frame.target,
                event_key: frame.event_key,
                hook_ctx: &frame.hook_ctx,
                source_file: frame.source_file.as_deref(),
                parse_verbose: frame.parse_verbose,
                active_background_jobs: self.background_jobs.len(),
                now_ms,
                resolved_facts: &frame.resolved_facts,
                group: frame.group,
            },
        )
        .with_mouse_event(frame.mouse_event);
        let result = run(&mut ctx);
        let effects = ctx.finish();
        (result, effects)
    }

    pub(super) fn finish_guard_error(
        &mut self,
        id: Option<CommandId>,
        key: QueueKey,
        group: u32,
        guard: Option<ControlGuard>,
        message: Vec<u8>,
        output: &mut Output,
    ) {
        push_error_reply(output, id, message);
        clients::finish_control_guard(
            &mut self.stores,
            output,
            &mut self.next_request_id,
            guard,
            true,
        );
        self.remove_group(key, group);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "emits target-resolution failure and runs command-error hook"
    )]
    fn handle_resolve_error(
        &mut self,
        now_ms: u64,
        id: Option<CommandId>,
        queue_client: QueueClient,
        exec_client: QueueClient,
        group: u32,
        guard: Option<ControlGuard>,
        caller: &OwnedCaller,
        event_key: KeyCode,
        command: &Command,
        current: &FindState,
        hook_ctx: &QueueHookContext,
        message: Vec<u8>,
        output: &mut Output,
    ) {
        self.deliver_command_error(
            now_ms,
            id,
            queue_client,
            exec_client,
            guard.is_some(),
            message,
            output,
        );
        clients::finish_control_guard(
            &mut self.stores,
            output,
            &mut self.next_request_id,
            guard,
            true,
        );
        self.remove_group(queue_client.queue_key(), group);
        hooks::after_command_error_parts(
            &mut self.stores,
            &mut self.hook_stage,
            now_ms,
            queue_client,
            caller,
            event_key,
            command,
            current,
            &FindState::empty(),
            hook_ctx,
        );
        self.flush_hook_stage_and_woken(output);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "resolves client, source, and target from the command row"
    )]
    fn resolve_execution(
        &self,
        client: Option<ClientId>,
        current: FindState,
        caller_pane: Option<PaneId>,
        mouse: Option<MouseTarget>,
        command: &Command,
        row: &CommandRow,
        output: &mut Output,
    ) -> ExecutionResolve {
        let valid_current = if find::valid_state(&self.stores.state, &current) {
            current
        } else {
            FindState::empty()
        };
        let find_ctx = FindContext {
            client,
            current: valid_current,
            caller_pane,
        };
        let target_client =
            match resolve_target_client(&self.stores.state, &find_ctx, command, row.flags) {
                Ok(tc) => tc,
                Err(message) => return ExecutionResolve::Error(message),
            };
        let source = match resolve_spec(
            &self.stores.state,
            &find_ctx,
            mouse,
            target_client,
            command,
            row.source,
            output,
        ) {
            Ok(fs) => fs,
            Err(resolve_err) => return resolve_err,
        };
        let target = match resolve_spec(
            &self.stores.state,
            &find_ctx,
            mouse,
            target_client,
            command,
            row.target,
            output,
        ) {
            Ok(fs) => fs,
            Err(resolve_err) => return resolve_err,
        };
        ExecutionResolve::Ready(ResolvedExecution {
            target_client,
            source,
            target,
        })
    }

    pub(super) fn restore_deferred_frame(
        &mut self,
        frame: &mut SettledCommand,
        effects: &mut ContextEffects,
    ) {
        if !frame.deferred_state_events.is_empty() {
            let saved = mem::take(&mut frame.deferred_state_events);
            self.stores.state.prepend_event_snapshot(saved);
        }
        if let Some(pane) = frame.deferred_last_pane_meta_mut.take() {
            self.stores.restore_last_pane_meta_mut(Some(pane));
        }
        if !frame.deferred_buffer_events.is_empty() {
            let saved = mem::take(&mut frame.deferred_buffer_events);
            self.stores.prepend_buffer_events(saved);
        }
        if let Some(earlier) = frame.deferred_effects.take() {
            effects.prepend(earlier);
        }
    }

    pub(super) fn finish_context_limit_error(
        &mut self,
        now_ms: u64,
        mut frame: SettledCommand,
        mut effects: ContextEffects,
        quirk_id: &'static str,
        message: Vec<u8>,
        output: &mut Output,
    ) {
        self.restore_deferred_frame(&mut frame, &mut effects);
        self.release_unapplied_front_inserts(&effects.queue_front);
        self.cleanup_failed_wait_popup(&frame);
        self.finish_non_done_events(now_ms, output);
        output.push_difference(Difference::new(quirk_id));
        self.finish_guard_error(
            frame.id,
            frame.queue_key(),
            frame.group,
            frame.guard,
            message,
            output,
        );
    }

    pub(super) fn fail_not_built(
        &mut self,
        id: Option<CommandId>,
        key: QueueKey,
        group: u32,
        reason: &'static str,
        output: &mut Output,
    ) {
        output.push_reply(Reply {
            command: id,
            kind: ReplyKind::NotBuilt { reason },
        });
        self.remove_group(key, group);
    }
}

fn resolve_target_client(
    state: &State,
    find_ctx: &FindContext,
    command: &Command,
    flags: CommandFlags,
) -> Result<Option<ClientId>, Vec<u8>> {
    let quiet = flags.contains(CommandFlags::CLIENT_CANFAIL);
    let raw = if flags.contains(CommandFlags::CLIENT_CFLAG) {
        cmd_flag_value(command, b'c')
    } else if flags.contains(CommandFlags::CLIENT_TFLAG) {
        cmd_flag_value(command, b't')
    } else {
        return Ok(find::find_client(state, find_ctx, None));
    };
    let found = find::find_client(state, find_ctx, raw);
    if found.is_none() && !quiet {
        return Err(missing_client_message(raw));
    }
    Ok(found)
}

fn missing_client_message(raw: Option<&[u8]>) -> Vec<u8> {
    let Some(target) = raw else {
        return b"no current client".to_vec();
    };
    let trimmed = target.strip_suffix(b":").unwrap_or(target);
    let mut message = Vec::with_capacity(b"can't find client: ".len() + trimmed.len());
    message.extend_from_slice(b"can't find client: ");
    message.extend_from_slice(trimmed);
    message
}

fn resolve_spec(
    state: &State,
    find_ctx: &FindContext,
    mouse: Option<MouseTarget>,
    target_client: Option<ClientId>,
    command: &Command,
    spec: Option<TargetSpec>,
    output: &mut Output,
) -> Result<FindState, ExecutionResolve> {
    let Some(spec) = spec else {
        return Ok(find::from_client(state, target_client, FindFlags::NONE)
            .unwrap_or_else(FindState::empty));
    };
    let raw = cmd_flag_value(command, spec.flag);
    let resolution =
        find::resolve_with_mouse(state, find_ctx, mouse, raw, spec.find_type, spec.flags)
            .map_err(|error| ExecutionResolve::Error(error.to_string().into_bytes()))?;
    for &fix in resolution.fixes.as_slice() {
        output.push_difference(Difference::new(fix.quirk_id()));
    }
    match resolution.outcome {
        FindOutcome::Found(fs) => Ok(fs),
        FindOutcome::Failed {
            message,
            reported,
            state: partial,
        } => {
            if spec.flags.contains(FindFlags::CANFAIL) && !reported {
                Ok(partial)
            } else {
                Err(ExecutionResolve::Error(message))
            }
        }
        FindOutcome::NotCovered(reason) => Err(ExecutionResolve::NotBuilt(reason.message())),
        FindOutcome::Fatal => Err(ExecutionResolve::Error(
            b"invalid current find state".to_vec(),
        )),
    }
}
