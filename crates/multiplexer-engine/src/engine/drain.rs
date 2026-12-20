use multiplexer_control::CommandSource;
use multiplexer_lang::Command;
use multiplexer_state::{SavedStateEvents, find::FindState};
use multiplexer_text::key::KeyCode;

use crate::{
    alerts,
    clients::{self, ControlGuard},
    context::{ContextEffects, OwnedCaller, QueueCallback, QueueClient, QueueKey},
    hooks::{self, QueueHookContext},
    io::{ClientKind, CommandId, Difference, Output, Reply, ReplyKind},
};

use super::settle::{emit_resumed_wait_reply, push_error_reply};
use super::{
    AsyncEvalTarget, DeferredCallback, Engine, KeyOffer, QueueBody, QueueItem, QueueItemBody,
    SettledCommand, SharedCurrent, StepPop, pop_deque_step,
};

impl Engine {
    pub(super) fn drain_if_ready(&mut self, now_ms: u64, output: &mut Output) {
        if self.server_stopped {
            return;
        }
        if self.queues.has_runnable()
            || !self.deferred_callbacks.is_empty()
            || self.stores.alerts.has_scheduled()
            || self.stores.client_store.has_pending_deferred_resizes()
            || (self.cli_client_exited && self.queues.command_lines_settled())
            || self.has_client_exit_ready()
            || crate::commands::option_commands::has_unsettled_name_check(&self.stores)
        {
            self.drain_queues(now_ms, output);
        }
    }

    pub(super) fn abort_exhausted_queues(&mut self, output: &mut Output) {
        let dropped_depths = self.queues.clear_queued_items();
        self.release_dropped_source_depths(&dropped_depths);
        let mut dropped_guards: Vec<ControlGuard> = self
            .deferred_callbacks
            .drain(..)
            .filter_map(|cb| cb.frame.guard)
            .collect();
        self.close_dropped_control_guards(&mut dropped_guards, output);
        self.hook_stage.clear();
        push_error_reply(output, None, b"command queue exhausted".to_vec());
    }

    pub(super) fn drain_queues(&mut self, now_ms: u64, output: &mut Output) {
        let mut steps = 0usize;
        while !self.server_stopped {
            let Some(progressed) = self.drain_queue_pass(now_ms, &mut steps, output) else {
                return;
            };
            if self.server_stopped {
                return;
            }
            match pop_deque_step(&mut self.deferred_callbacks, &mut steps) {
                StepPop::Empty => {}
                StepPop::Exhausted => {
                    self.abort_exhausted_queues(output);
                    return;
                }
                StepPop::Item(cb) => {
                    self.run_deferred_callback(now_ms, cb, output);
                    continue;
                }
            }
            if !progressed && self.complete_next_client_exit(now_ms, output) {
                continue;
            }
            if !progressed && self.settle_idle_server_work(now_ms, output) {
                continue;
            }
            if !progressed {
                break;
            }
        }
        self.purge_dead_clients(output);
    }

    fn drain_queue_pass(
        &mut self,
        now_ms: u64,
        steps: &mut usize,
        output: &mut Output,
    ) -> Option<bool> {
        let mut progressed = self.drain_keyed_queue(now_ms, QueueKey::Global, steps, output)?;
        let mut client_idx = 0usize;
        while !self.server_stopped && client_idx < self.queues.clients.len() {
            let cid = self.queues.clients[client_idx].0;
            if !self.client_is_alive(Some(cid)) {
                self.purge_dead_client(cid, output);
                continue;
            }
            progressed |= self.drain_keyed_queue(now_ms, QueueKey::Client(cid), steps, output)?;
            client_idx = self.queues.clients.partition_point(|&(id, _)| id <= cid);
        }
        let mut cli_idx = 0usize;
        while !self.server_stopped && cli_idx < self.queues.cli.len() {
            let caller = self.queues.cli[cli_idx].0;
            progressed |= self.drain_keyed_queue(now_ms, QueueKey::Cli(caller), steps, output)?;
            if self.queues.holds_later_command_lines(caller) {
                break;
            }
            cli_idx = self.queues.cli.partition_point(|&(id, _)| id <= caller);
        }
        self.queues.drop_finished_cli();
        Some(progressed)
    }

    fn drain_keyed_queue(
        &mut self,
        now_ms: u64,
        key: QueueKey,
        steps: &mut usize,
        output: &mut Output,
    ) -> Option<bool> {
        let cid = match key {
            QueueKey::Client(cid) => Some(cid),
            QueueKey::Global | QueueKey::Cli(_) => None,
        };
        let mut progressed = false;
        loop {
            while !self.server_stopped && !self.queues.is_blocked(key) {
                let item = match self.queues.pop_front_step(key, steps) {
                    StepPop::Empty => break,
                    StepPop::Exhausted => {
                        self.abort_exhausted_queues(output);
                        return None;
                    }
                    StepPop::Item(item) => item,
                };
                progressed = true;
                self.run_queue_item(now_ms, item, output);
                if let Some(cid) = cid
                    && !self.client_is_alive(Some(cid))
                {
                    self.purge_dead_client(cid, output);
                    return Some(progressed);
                }
            }
            if self.server_stopped {
                return Some(progressed);
            }
            match self.offer_queued_key(now_ms, key, steps, output) {
                KeyOffer::Nothing => return Some(progressed),
                KeyOffer::Offered => progressed = true,
                KeyOffer::Exhausted => {
                    self.abort_exhausted_queues(output);
                    return None;
                }
            }
            if let Some(cid) = cid
                && !self.client_is_alive(Some(cid))
            {
                self.purge_dead_client(cid, output);
                return Some(progressed);
            }
        }
    }

    fn run_deferred_callback(
        &mut self,
        now_ms: u64,
        mut deferred: DeferredCallback,
        output: &mut Output,
    ) {
        if !self.client_is_alive(deferred.client) || !self.client_is_alive(deferred.frame.client) {
            self.close_dropped_control_guard(deferred.frame.guard.take(), output);
            return;
        }
        let ((), effects) = self.run_with_frame(&deferred.frame, now_ms, output, |ctx| {
            (deferred.callback)(ctx);
        });
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            false,
            output,
        );
        self.stores.set_defer_pruning(false);
        self.flush_hook_stage_and_woken(output);
        self.settle_callback_effects(now_ms, &deferred.frame, effects, output);
    }

    pub(super) fn run_queue_item(&mut self, now_ms: u64, item: QueueItem, output: &mut Output) {
        if !self.client_is_alive(item.client()) {
            if let QueueItemBody::Boxed(body) = &item.body
                && let QueueBody::Callback {
                    source_depth: Some(owner),
                    ..
                } = body.as_ref()
            {
                self.stores.decrement_source_depth(owner.0);
            }
            return;
        }
        if let Some(input) = item.queued_input() {
            self.run_queued_input(now_ms, input, output);
            return;
        }
        let (id, group, queue_client, source) =
            (item.id, item.group, item.queue_client, item.source);
        match item.body {
            QueueItemBody::Empty => self.run_empty_queue_item(id, output),
            QueueItemBody::CommandLineDone => {
                let _ = self.stores.client_store.next_guard_number();
            }
            QueueItemBody::KeyEvent { .. } | QueueItemBody::MouseEvent { .. } => {}
            QueueItemBody::Boxed(body) => {
                self.run_boxed_queue_body(now_ms, id, group, queue_client, source, *body, output);
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "dispatches one heap-backed queue item body"
    )]
    fn run_boxed_queue_body(
        &mut self,
        now_ms: u64,
        id: Option<CommandId>,
        group: u32,
        queue_client: QueueClient,
        source: CommandSource,
        body: QueueBody,
        output: &mut Output,
    ) {
        match body {
            QueueBody::ResumedWait {
                lines,
                error,
                difference,
                exit_status,
            } => emit_resumed_wait_reply(output, id, lines, error, difference, exit_status),
            QueueBody::DoubleClick { .. } => {}
            QueueBody::RebuildTree { pane } => self.run_queued_rebuild_tree(pane, output),
            QueueBody::ParseError { message } => {
                self.run_parse_error_item(now_ms, id, queue_client, group, message, output);
            }
            QueueBody::Command {
                command,
                caller,
                current,
                event_key,
                mouse_event,
                hook_ctx,
                source_file,
                parse_verbose,
                ..
            } => self.fire_command(
                now_ms,
                id,
                group,
                queue_client,
                source,
                caller,
                current,
                event_key,
                mouse_event,
                *hook_ctx,
                source_file,
                parse_verbose,
                command,
                output,
            ),
            QueueBody::Callback {
                command,
                caller,
                current,
                source_file,
                parse_verbose,
                source_depth: _,
                callback,
            } => self.run_queue_callback(
                now_ms,
                id,
                group,
                queue_client,
                source,
                command,
                caller,
                current,
                source_file,
                parse_verbose,
                callback,
                output,
            ),
        }
    }

    fn run_empty_queue_item(&mut self, id: Option<CommandId>, output: &mut Output) {
        let _ = self.stores.client_store.next_guard_number();
        output.push_reply(Reply {
            command: id,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "runs one queued callback item with its execution context"
    )]
    fn run_queue_callback(
        &mut self,
        now_ms: u64,
        id: Option<CommandId>,
        group: u32,
        queue_client: QueueClient,
        command_source: CommandSource,
        command: Command,
        caller: OwnedCaller,
        shared_current: SharedCurrent,
        source_file: Option<Vec<u8>>,
        parse_verbose: bool,
        callback: QueueCallback,
        output: &mut Output,
    ) {
        let _ = self.stores.client_store.next_guard_number();
        let current = shared_current.get();
        let client = queue_client.connected();
        let frame = SettledCommand {
            id,
            group,
            client,
            queue_client,
            exec_client: queue_client,
            target_client: None,
            command_source,
            guard: None,
            caller,
            command,
            current,
            shared_current,
            source: FindState::empty(),
            target: FindState::empty(),
            event_key: KeyCode::NONE,
            mouse_event: None,
            hook_ctx: QueueHookContext::default(),
            source_file,
            parse_verbose,
            after_hook_fired: false,
            resolved_facts: Vec::new(),
            resolved_facts_bytes: 0,
            fact_rounds: 0,
            saved_trace: Vec::new(),
            deferred_state_events: SavedStateEvents::empty(),
            deferred_effects: None,
            deferred_last_pane_meta_mut: None,
            deferred_buffer_events: Vec::new(),
            installed_popup: None,
        };
        let ((), effects) = self.run_with_frame(&frame, now_ms, output, |ctx| callback(ctx));
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            false,
            output,
        );
        self.stores.set_defer_pruning(false);
        self.flush_hook_stage_and_woken(output);
        self.settle_callback_effects(now_ms, &frame, effects, output);
    }

    fn run_parse_error_item(
        &mut self,
        now_ms: u64,
        id: Option<CommandId>,
        queue_client: QueueClient,
        group: u32,
        message: Vec<u8>,
        output: &mut Output,
    ) {
        let client = queue_client.connected();
        let is_control = client
            .and_then(|cid| self.stores.client_meta(cid))
            .is_some_and(|meta| meta.kind == ClientKind::Control);
        if is_control {
            clients::emit_control_parse_error(
                &mut self.stores,
                output,
                &mut self.next_request_id,
                client,
                now_ms,
                &message,
            );
            push_error_reply(output, id, message);
        } else {
            let _ = self.stores.client_store.next_guard_number();
            self.deliver_command_error(
                now_ms,
                id,
                queue_client,
                queue_client,
                false,
                message,
                output,
            );
        }
        self.remove_group(queue_client.queue_key(), group);
    }

    fn settle_idle_server_work(&mut self, now_ms: u64, output: &mut Output) -> bool {
        let mut did_work = false;
        if self.cli_client_exited && self.queues.command_lines_settled() {
            clients::recalculate_sizes_now(
                &mut self.stores,
                output,
                &mut self.next_request_id,
                false,
            );
            self.cli_client_exited = !clients::sweep_cli_destroy_unattached(
                &mut self.stores,
                output,
                &mut self.next_request_id,
            );
            clients::flush_control_notifications(
                &mut self.stores,
                output,
                &mut self.next_request_id,
            );
            did_work |= self.settle_idle_pending_events(now_ms, output);
        }
        if !self.queues.has_sync_host_wait()
            && self.stores.client_store.has_pending_deferred_resizes()
        {
            clients::apply_deferred_resizes(&mut self.stores, output, &mut self.next_request_id);
            clients::flush_control_notifications(
                &mut self.stores,
                output,
                &mut self.next_request_id,
            );
            did_work |= self.settle_idle_pending_events(now_ms, output);
        }
        if self.stores.pending_automatic_rename || !self.stores.name_checks.is_empty() {
            let mut needed = crate::commands::option_commands::apply_pending_automatic_rename(
                &mut self.stores,
                now_ms,
            );
            needed.extend(crate::commands::option_commands::apply_due_name_checks(
                &mut self.stores,
                now_ms,
            ));
            for (window, queries) in needed {
                self.start_async_fact_eval(
                    AsyncEvalTarget::AutomaticRename(window),
                    queries,
                    false,
                    output,
                );
            }
            clients::flush_control_notifications(
                &mut self.stores,
                output,
                &mut self.next_request_id,
            );
            did_work |= self.settle_idle_pending_events(now_ms, output);
        }
        if self.stores.alerts.has_scheduled() {
            alerts::settle_selections(
                &mut self.stores,
                &mut self.hook_stage,
                &mut self.next_request_id,
                now_ms,
                output,
            );
            self.flush_hook_stage_and_woken(output);
            did_work = true;
        }
        did_work && self.queues.has_runnable()
    }

    pub(super) fn settle_idle_pending_events(&mut self, now_ms: u64, output: &mut Output) -> bool {
        if !self.stores.state.has_pending_events() {
            return false;
        }
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            false,
            output,
        );
        self.stores.set_defer_pruning(false);
        self.flush_hook_stage_and_woken(output);
        true
    }

    fn settle_callback_effects(
        &mut self,
        now_ms: u64,
        frame: &SettledCommand,
        mut effects: ContextEffects,
        output: &mut Output,
    ) {
        if let Some((quirk_id, message)) = effects.limit_error.take() {
            self.release_unapplied_front_inserts(&effects.queue_front);
            output.push_difference(Difference::new(quirk_id));
            push_error_reply(output, frame.id, message);
            return;
        }
        if !self.apply_queue_effects(
            frame,
            frame.group,
            effects.inserted,
            effects.queue_front,
            effects.queue_back,
        ) {
            push_error_reply(output, frame.id, b"command queue full".to_vec());
            return;
        }
        self.register_async_jobs(frame, effects.background_jobs, effects.delayed_jobs);
        self.deliver_async_prefix(now_ms, frame, effects.lines, effects.async_errors, output);
    }
}
