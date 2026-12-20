use std::mem;

use multiplexer_control::CommandSource;
use multiplexer_input::PendingDoubleClick;
use multiplexer_lang::Command;
use multiplexer_state::{ClientId, PaneId};
use multiplexer_text::key::{KeyCode, REPORT_DARK_THEME, REPORT_LIGHT_THEME};

use crate::{
    clients::{self, ClientFlags},
    commands::client_commands,
    context::{OwnedCaller, QueueClient, QueueKey},
    hooks::{self, QueueHookContext},
    io::{
        ClientTheme, Difference, Output, RawMouseEvent, Reply, ReplyKind, Request, RequestKind,
        RequestRoom,
    },
    modes::{
        ArrivalDispatch, ArrivalQueueRoom, KeyDelivery, KeyStepResult, MouseEventData,
        PendingMessageClear, QueuedMouse, capture_client_mouse_last, check_queued_mouse,
        clear_pending_client_message, expire_key_routing, handle_double_click_arrival,
        handle_key_arrival, handle_mouse_arrival, handle_queued_double_click_callback,
        handle_queued_key_callback, handle_queued_mouse_callback,
    },
};

use super::settle::{push_error_reply, push_unindexed_not_built};
use super::{
    AsyncEvalTarget, DIFF_KEY_STEP_LIMIT, Engine, KEY_STEP_BATCHES_MAX, KEY_STEP_DIFFERENCES_MAX,
    KeyEventOrigin, KeyOffer, QUEUE_DRAIN_STEPS_MAX, QueueBody, QueueItem, QueueItemBody,
    QueuedInput, QueuedInputKind, SharedCurrent, WaitingPrompt,
};

impl Engine {
    pub(super) fn client_accepts_key_input(&self, client: ClientId) -> Result<bool, Vec<u8>> {
        let Some(client_snap) = self.stores.state.client(client) else {
            return Err(format!("can't find client: {client}").into_bytes());
        };
        let unattached = client_snap.session.is_none()
            || self
                .stores
                .client_store
                .get(client)
                .is_some_and(|cs| cs.flags.intersects(ClientFlags::UNATTACHED_FLAGS));
        Ok(!unattached)
    }

    pub(super) fn submit_key_input(
        &mut self,
        now_ms: u64,
        client: ClientId,
        key: KeyCode,
        output: &mut Output,
    ) {
        let reply_mark = output.unindexed_reply_count();
        self.submit_key_input_body(now_ms, client, key, output);
        ensure_unindexed_reply(output, reply_mark);
    }

    fn submit_key_input_body(
        &mut self,
        now_ms: u64,
        client: ClientId,
        key: KeyCode,
        output: &mut Output,
    ) {
        match self.client_accepts_key_input(client) {
            Err(message) => {
                push_error_reply(output, None, message);
                return;
            }
            Ok(false) => {
                output.push_reply(Reply {
                    command: None,
                    kind: ReplyKind::Ok { lines: Vec::new() },
                });
                return;
            }
            Ok(true) => {}
        }
        if key.raw() == REPORT_LIGHT_THEME {
            self.submit_client_theme(now_ms, client, ClientTheme::Light, output);
            return;
        }
        if key.raw() == REPORT_DARK_THEME {
            self.submit_client_theme(now_ms, client, ClientTheme::Dark, output);
            return;
        }
        let queue_room =
            (self.stores.state.limits().queue_depth as usize).saturating_sub(self.total_queued());
        let mut step = mem::take(&mut self.key_step_scratch);
        match handle_key_arrival(
            &mut self.stores,
            client,
            key,
            Some(ArrivalQueueRoom::Host(queue_room)),
            KeyDelivery::NotOffered,
            &mut step,
        ) {
            ArrivalDispatch::Handled => {
                let _ = self.apply_key_step(
                    now_ms,
                    QueueClient::Connected(client),
                    &mut step,
                    KeyStepMode::Direct,
                    output,
                );
                step.clear();
                self.key_step_scratch = step;
            }
            ArrivalDispatch::Queue(pending_clear) => {
                self.enqueue_host_key(now_ms, client, key, pending_clear, step, output);
            }
            ArrivalDispatch::QueueFull => {
                step.clear();
                self.key_step_scratch = step;
                push_error_reply(output, None, b"command queue full".to_vec());
            }
        }
    }

    fn enqueue_host_key(
        &mut self,
        now_ms: u64,
        client: ClientId,
        key: KeyCode,
        pending_clear: PendingMessageClear,
        mut step: KeyStepResult,
        output: &mut Output,
    ) {
        let queue_limit = self.stores.state.limits().queue_depth as usize;
        clear_pending_client_message(&mut self.stores, client, pending_clear, &mut step);
        let has_effects = key_step_has_effects(&step) || self.stores.modes.has_events();
        if has_effects
            && self
                .apply_key_step_body(
                    now_ms,
                    QueueClient::Connected(client),
                    &mut step,
                    KeyStepMode::ArrivalPassThrough,
                    output,
                )
                .is_none()
        {
            step.clear();
            self.key_step_scratch = step;
            self.drain_if_ready(now_ms, output);
            return;
        }
        assert!(
            self.total_queued() < queue_limit,
            "host key queue {} reached limit {queue_limit} after pre-check",
            self.total_queued()
        );
        self.queues.push_back(
            QueueKey::Client(client),
            QueueItem {
                id: None,
                group: 0,
                queue_client: QueueClient::Connected(client),
                source: CommandSource::Other,
                body: QueueItemBody::KeyEvent {
                    target_client: client,
                    key,
                    origin: KeyEventOrigin::Arrived,
                    delivery: KeyDelivery::NotOffered,
                },
            },
        );
        if has_effects {
            self.settle_key_step_tail(now_ms, KeyStepMode::ArrivalPassThrough, &mut step, output);
        }
        step.clear();
        self.key_step_scratch = step;
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_mouse(
        &mut self,
        now_ms: u64,
        client: ClientId,
        event: RawMouseEvent,
        output: &mut Output,
    ) {
        let reply_mark = output.unindexed_reply_count();
        self.submit_mouse_body(now_ms, client, event, output);
        ensure_unindexed_reply(output, reply_mark);
    }

    fn submit_mouse_body(
        &mut self,
        now_ms: u64,
        client: ClientId,
        event: RawMouseEvent,
        output: &mut Output,
    ) {
        let queue_room =
            (self.stores.state.limits().queue_depth as usize).saturating_sub(self.total_queued());
        let mut step = mem::take(&mut self.key_step_scratch);
        match handle_mouse_arrival(
            &mut self.stores,
            client,
            event,
            Some(queue_room),
            KeyDelivery::NotOffered,
            &mut self.mouse_view_scratch,
            &mut step,
        ) {
            ArrivalDispatch::Handled => {
                let _ = self.apply_key_step(
                    now_ms,
                    QueueClient::Connected(client),
                    &mut step,
                    KeyStepMode::Direct,
                    output,
                );
                step.clear();
                self.key_step_scratch = step;
            }
            ArrivalDispatch::Queue(pending_clear) => {
                self.enqueue_host_mouse(now_ms, client, event, pending_clear, step, output);
            }
            ArrivalDispatch::QueueFull => {
                step.clear();
                self.key_step_scratch = step;
                push_error_reply(output, None, b"command queue full".to_vec());
            }
        }
    }

    fn enqueue_host_mouse(
        &mut self,
        now_ms: u64,
        client: ClientId,
        event: RawMouseEvent,
        pending_clear: PendingMessageClear,
        mut step: KeyStepResult,
        output: &mut Output,
    ) {
        assert!(
            !key_step_has_effects(&step),
            "mouse arrival queued with pending step effects"
        );
        assert!(
            !self.stores.modes.has_events(),
            "mouse arrival queued with pending mode events"
        );
        let queue_limit = self.stores.state.limits().queue_depth as usize;
        if self.total_queued() >= queue_limit {
            step.clear();
            self.key_step_scratch = step;
            push_error_reply(output, None, b"command queue full".to_vec());
            return;
        }
        let last = capture_client_mouse_last(&mut self.stores, client, event);
        clear_pending_client_message(&mut self.stores, client, pending_clear, &mut step);
        if !step.requests.is_empty() {
            self.emit_key_step_requests(&mut step, output);
        }
        step.clear();
        self.key_step_scratch = step;
        self.queues.push_back(
            QueueKey::Client(client),
            QueueItem {
                id: None,
                group: 0,
                queue_client: QueueClient::Connected(client),
                source: CommandSource::Other,
                body: QueueItemBody::MouseEvent {
                    event,
                    last,
                    delivery: KeyDelivery::NotOffered,
                },
            },
        );
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn run_queued_input(
        &mut self,
        now_ms: u64,
        input: QueuedInput,
        output: &mut Output,
    ) {
        let client = input.target_client;
        if !self.client_is_alive(Some(client)) {
            return;
        }
        let mut step = mem::take(&mut self.key_step_scratch);
        let mode = match self.check_queued_input(input, &mut step) {
            ArrivalDispatch::Handled => {
                if matches!(
                    input.kind,
                    QueuedInputKind::Key {
                        origin: KeyEventOrigin::Arrived,
                        ..
                    }
                ) {
                    let _ = self.stores.client_store.next_guard_number();
                }
                KeyStepMode::ArrivalPassThrough
            }
            ArrivalDispatch::Queue(pending_clear) => {
                clear_pending_client_message(&mut self.stores, client, pending_clear, &mut step);
                if key_step_has_effects(&step) || self.stores.modes.has_events() {
                    let mode = KeyStepMode::ArrivalPassThrough;
                    let checked =
                        self.apply_key_step(now_ms, input.queue_client, &mut step, mode, output);
                    step.clear();
                    if checked == KeyStepOutcome::Stopped {
                        self.key_step_scratch = step;
                        return;
                    }
                }
                self.route_queued_input(now_ms, input, &mut step);
                KeyStepMode::Queued
            }
            ArrivalDispatch::QueueFull => {
                step.clear();
                self.key_step_scratch = step;
                push_error_reply(output, None, b"command queue full".to_vec());
                return;
            }
        };
        let _ = self.apply_key_step(now_ms, input.queue_client, &mut step, mode, output);
        step.clear();
        self.key_step_scratch = step;
    }

    fn route_queued_input(&mut self, now_ms: u64, input: QueuedInput, step: &mut KeyStepResult) {
        let client = input.target_client;
        let stores = &mut self.stores;
        let scratch = &mut self.mouse_view_scratch;
        match input.kind {
            QueuedInputKind::Key { key, .. } => {
                handle_queued_key_callback(stores, now_ms, client, key, step);
            }
            QueuedInputKind::Mouse { event, last } => {
                handle_queued_mouse_callback(stores, now_ms, client, event, last, scratch, step);
            }
            QueuedInputKind::DoubleClick(pending) => {
                handle_queued_double_click_callback(stores, now_ms, client, pending, scratch, step);
            }
        }
    }

    fn check_queued_input(
        &mut self,
        input: QueuedInput,
        step: &mut KeyStepResult,
    ) -> ArrivalDispatch {
        let room =
            (self.stores.state.limits().queue_depth as usize).saturating_sub(self.total_queued());
        let client = input.target_client;
        let scratch = &mut self.mouse_view_scratch;
        match input.kind {
            QueuedInputKind::Key { key, .. } => handle_key_arrival(
                &mut self.stores,
                client,
                key,
                Some(ArrivalQueueRoom::SendKeys(room)),
                input.delivery,
                step,
            ),
            QueuedInputKind::Mouse { event, last } => check_queued_mouse(
                &mut self.stores,
                client,
                QueuedMouse {
                    event,
                    last,
                    delivery: input.delivery,
                },
                room,
                scratch,
                step,
            ),
            QueuedInputKind::DoubleClick(pending) => handle_double_click_arrival(
                &mut self.stores,
                client,
                pending,
                Some(room),
                scratch,
                step,
            ),
        }
    }

    pub(super) fn offer_queued_key(
        &mut self,
        now_ms: u64,
        queue: QueueKey,
        steps: &mut usize,
        output: &mut Output,
    ) -> KeyOffer {
        let Some((index, input)) = self.queues.key_to_offer(queue) else {
            return KeyOffer::Nothing;
        };
        if *steps >= QUEUE_DRAIN_STEPS_MAX {
            return KeyOffer::Exhausted;
        }
        *steps = steps.saturating_add(1);
        if !self.client_is_alive(Some(input.target_client)) {
            self.queues.settle_offered_key(queue, index, false);
            return KeyOffer::Offered;
        }
        let mut step = mem::take(&mut self.key_step_scratch);
        match self.check_queued_input(input, &mut step) {
            ArrivalDispatch::Handled => {
                self.queues.settle_offered_key(queue, index, true);
                if matches!(input.kind, QueuedInputKind::Key { .. }) {
                    let _ = self.stores.client_store.next_guard_number();
                }
                let mode = KeyStepMode::ArrivalPassThrough;
                let _ = self.apply_key_step(now_ms, input.queue_client, &mut step, mode, output);
            }
            ArrivalDispatch::Queue(pending_clear) => {
                self.queues.settle_offered_key(queue, index, false);
                clear_pending_client_message(
                    &mut self.stores,
                    input.target_client,
                    pending_clear,
                    &mut step,
                );
                let mode = KeyStepMode::ArrivalPassThrough;
                let _ = self.apply_key_step(now_ms, input.queue_client, &mut step, mode, output);
            }
            ArrivalDispatch::QueueFull => {
                self.queues.settle_offered_key(queue, index, true);
                push_error_reply(output, None, b"command queue full".to_vec());
            }
        }
        step.clear();
        self.key_step_scratch = step;
        KeyOffer::Offered
    }

    fn apply_tree_client_detach(&mut self, step: &mut KeyStepResult, output: &mut Output) {
        if client_commands::apply_tree_client_detach(
            &mut self.stores,
            output,
            &mut self.next_request_id,
            step,
        ) {
            self.purge_dead_clients(output);
        }
    }

    pub(super) fn emit_key_step_requests(&mut self, step: &mut KeyStepResult, output: &mut Output) {
        for quirk in step.differences.drain(..) {
            output.push_difference(Difference::new(quirk));
        }
        output.record_dropped_requests(step.requests.take_dropped());
        for staged in step.requests.drain() {
            if let RequestKind::DetachClient { client, .. } | RequestKind::EndClient { client, .. } =
                staged.kind
                && self.stores.state.client(client).is_none()
            {
                self.purge_dead_client(client, output);
            }
            let request_id = self.allocate_request_id();
            let request = Request {
                id: request_id,
                kind: staged.kind,
            };
            match staged.room {
                RequestRoom::Ordinary => output.push_request(request),
                RequestRoom::ClientEnd => output.push_client_end(request),
            }
        }
    }

    fn handle_key_step_error(
        &mut self,
        now_ms: u64,
        queue_client: QueueClient,
        step: &mut KeyStepResult,
        mode: KeyStepMode,
        resumed_any: bool,
        output: &mut Output,
    ) -> bool {
        if let Some(reason) = step.not_built.take() {
            push_unindexed_not_built(output, reason);
            if resumed_any && mode == KeyStepMode::Direct {
                self.drain_if_ready(now_ms, output);
            }
            return true;
        }
        if step.readonly_binding_error {
            step.readonly_binding_error = false;
            self.deliver_command_error(
                now_ms,
                None,
                queue_client,
                queue_client,
                false,
                b"client is read-only".to_vec(),
                output,
            );
            if resumed_any && mode == KeyStepMode::Direct {
                self.drain_if_ready(now_ms, output);
            }
            return true;
        }
        if let Some(message) = step.error.take() {
            push_error_reply(output, None, message);
            if resumed_any && mode == KeyStepMode::Direct {
                self.drain_if_ready(now_ms, output);
            }
            return true;
        }
        false
    }

    fn apply_key_step_body(
        &mut self,
        now_ms: u64,
        queue_client: QueueClient,
        step: &mut KeyStepResult,
        mode: KeyStepMode,
        output: &mut Output,
    ) -> Option<KeyStepApplied> {
        if let Some(limit_msg) = check_key_step_limits(step) {
            output.push_difference(Difference::new(DIFF_KEY_STEP_LIMIT));
            push_error_reply(output, None, limit_msg);
            return None;
        }
        self.apply_tree_client_detach(step, output);
        self.emit_key_step_requests(step, output);
        let resumed_prompt = step
            .completed_wait_prompt
            .take()
            .and_then(|owner| self.queues.take_waiting_prompt(owner))
            .filter(|wp| self.client_is_alive(wp.client));
        if let Some(wp) = &resumed_prompt {
            output.push_reply(Reply {
                command: wp.id,
                kind: ReplyKind::Ok { lines: Vec::new() },
            });
        }
        let resumed_any =
            resumed_prompt.is_some() | self.apply_key_step_side_effects(now_ms, step, output);
        if self.handle_key_step_error(now_ms, queue_client, step, mode, resumed_any, output) {
            return None;
        }
        let queued_any = !step.commands.is_empty();
        let deferred_rebuild = if queued_any && mode.is_queued() {
            step.rebuild_tree_pane.take()
        } else {
            None
        };
        if queued_any
            && !self.enqueue_mode_commands(
                queue_client,
                resumed_prompt.as_ref(),
                mode,
                &mut step.commands,
                deferred_rebuild,
            )
        {
            push_error_reply(output, None, b"command queue full".to_vec());
            return None;
        }
        Some(KeyStepApplied {
            resumed_any,
            queued_any,
        })
    }

    fn apply_key_step(
        &mut self,
        now_ms: u64,
        queue_client: QueueClient,
        step: &mut KeyStepResult,
        mode: KeyStepMode,
        output: &mut Output,
    ) -> KeyStepOutcome {
        let Some(applied) = self.apply_key_step_body(now_ms, queue_client, step, mode, output)
        else {
            return KeyStepOutcome::Stopped;
        };
        self.settle_key_step_tail(now_ms, mode, step, output);
        if applied.resumed_any || applied.queued_any {
            KeyStepOutcome::Replied
        } else {
            KeyStepOutcome::Quiet
        }
    }

    fn apply_key_step_side_effects(
        &mut self,
        now_ms: u64,
        step: &mut KeyStepResult,
        output: &mut Output,
    ) -> bool {
        let mut resumed_popup = if let Some((popup_client, status)) = step.closed_popup.take() {
            self.release_waiting_popup(popup_client, status, output)
        } else {
            false
        };
        resumed_popup |= self.drain_closed_popups(output);
        self.flush_pending_editors(now_ms, output);
        if let Some(pending) = step.pending_customize_shell.take() {
            self.launch_customize_shell_check(pending, output);
        }
        if let Some((cid, msg)) = step.client_error_message.take()
            && self.client_is_alive(Some(cid))
        {
            clients::emit_attached_terminal_error(
                &mut self.stores,
                output,
                &mut self.next_request_id,
                now_ms,
                cid,
                &msg,
            );
        }
        if let Some((pane, queries)) = step.needed_rebuild_facts.take() {
            self.start_async_fact_eval(
                AsyncEvalTarget::ChooserRebuild(pane),
                queries,
                true,
                output,
            );
        }
        resumed_popup
    }

    fn settle_key_step_tail(
        &mut self,
        now_ms: u64,
        mode: KeyStepMode,
        step: &mut KeyStepResult,
        output: &mut Output,
    ) {
        let had_state_events = !self.stores.state.events().is_empty();
        if had_state_events
            || self.stores.modes.has_events()
            || self.stores.client_store.has_active_events()
            || self.stores.has_buffer_events()
        {
            hooks::settle_non_command_events(
                &mut self.stores,
                &mut self.hook_stage,
                &mut self.next_request_id,
                now_ms,
                false,
                output,
            );
            self.flush_hook_stage_and_woken(output);
            if had_state_events {
                self.release_stale_waiting_prompt(output);
                self.purge_dead_clients(output);
            }
        }
        if mode == KeyStepMode::Direct {
            self.drain_if_ready(now_ms, output);
        }
        if let Some(pane) = step.rebuild_tree_pane.take() {
            self.run_queued_rebuild_tree(pane, output);
        }
    }

    fn enqueue_mode_commands(
        &mut self,
        queue_client: QueueClient,
        resumed: Option<&WaitingPrompt>,
        mode: KeyStepMode,
        batches: &mut Vec<crate::modes::QueuedModeCommand>,
        deferred_rebuild: Option<PaneId>,
    ) -> bool {
        let queue_limit = self.stores.state.limits().queue_depth as usize;
        let added = batches
            .iter()
            .map(|batch| batch.commands.len())
            .sum::<usize>()
            .saturating_add(usize::from(deferred_rebuild.is_some()));
        if self.total_queued().saturating_add(added) > queue_limit {
            return false;
        }
        if let Some(pane) = deferred_rebuild {
            self.queues.push_front(
                queue_client.queue_key(),
                QueueItem {
                    id: None,
                    group: 0,
                    queue_client,
                    source: CommandSource::Other,
                    body: QueueItemBody::Boxed(Box::new(QueueBody::RebuildTree { pane })),
                },
            );
        }
        for batch in batches.iter().rev() {
            if mode_batch_to_front(batch.order, mode) {
                self.enqueue_one_mode_batch(queue_client, resumed, mode, batch);
            }
        }
        for batch in batches.iter() {
            if !mode_batch_to_front(batch.order, mode) {
                self.enqueue_one_mode_batch(queue_client, resumed, mode, batch);
            }
        }
        batches.clear();
        true
    }

    fn enqueue_one_mode_batch(
        &mut self,
        queue_client: QueueClient,
        resumed: Option<&WaitingPrompt>,
        mode: KeyStepMode,
        batch: &crate::modes::QueuedModeCommand,
    ) {
        let (cmd_client, caller, event_key, mouse_event, shared_current) =
            resolve_mode_batch_context(queue_client, resumed, batch);
        let to_front = mode_batch_to_front(batch.order, mode);
        if let [single] = batch.commands.as_ref() {
            let group = self.allocate_group_id();
            let item = make_mode_command_item(
                cmd_client,
                group,
                single.clone(),
                caller,
                shared_current,
                event_key,
                mouse_event,
            );
            if to_front {
                self.queues.push_front(cmd_client.queue_key(), item);
            } else {
                self.queues.push_back(cmd_client.queue_key(), item);
            }
            return;
        }
        let mapped = self.map_command_groups(batch.commands.to_vec());
        if to_front {
            for (command, group) in mapped.into_iter().rev() {
                let item = make_mode_command_item(
                    cmd_client,
                    group,
                    command,
                    caller.clone(),
                    shared_current.clone(),
                    event_key,
                    mouse_event,
                );
                self.queues.push_front(cmd_client.queue_key(), item);
            }
        } else {
            for (command, group) in mapped {
                let item = make_mode_command_item(
                    cmd_client,
                    group,
                    command,
                    caller.clone(),
                    shared_current.clone(),
                    event_key,
                    mouse_event,
                );
                self.queues.push_back(cmd_client.queue_key(), item);
            }
        }
    }

    fn enqueue_double_click(
        &mut self,
        cid: ClientId,
        pending: PendingDoubleClick,
        pending_clear: PendingMessageClear,
        step: &mut KeyStepResult,
        output: &mut Output,
    ) -> bool {
        assert!(
            !key_step_has_effects(step),
            "double-click arrival queued with pending step effects"
        );
        assert!(
            !self.stores.modes.has_events(),
            "double-click arrival queued with pending mode events"
        );
        let queue_limit = self.stores.state.limits().queue_depth as usize;
        if self.total_queued() >= queue_limit {
            push_error_reply(output, None, b"command queue full".to_vec());
            return false;
        }
        clear_pending_client_message(&mut self.stores, cid, pending_clear, step);
        if !step.requests.is_empty() {
            self.emit_key_step_requests(step, output);
        }
        self.queues.push_back(
            QueueKey::Client(cid),
            QueueItem {
                id: None,
                group: 0,
                queue_client: QueueClient::Connected(cid),
                source: CommandSource::Other,
                body: QueueItemBody::Boxed(Box::new(QueueBody::DoubleClick {
                    pending,
                    delivery: KeyDelivery::NotOffered,
                })),
            },
        );
        true
    }

    pub(super) fn fire_key_repeat_deadline(
        &mut self,
        cid: ClientId,
        now_ms: u64,
        output: &mut Output,
    ) -> bool {
        let Some(pending) = expire_key_routing(&mut self.stores, cid, now_ms) else {
            return true;
        };
        let queue_room =
            (self.stores.state.limits().queue_depth as usize).saturating_sub(self.total_queued());
        let mut step = mem::take(&mut self.key_step_scratch);
        let keep_reply = match handle_double_click_arrival(
            &mut self.stores,
            cid,
            pending,
            Some(queue_room),
            &mut self.mouse_view_scratch,
            &mut step,
        ) {
            ArrivalDispatch::Handled => {
                if key_step_has_effects(&step) || self.stores.modes.has_events() {
                    self.apply_key_step(
                        now_ms,
                        QueueClient::Connected(cid),
                        &mut step,
                        KeyStepMode::ArrivalPassThrough,
                        output,
                    ) != KeyStepOutcome::Stopped
                } else {
                    true
                }
            }
            ArrivalDispatch::Queue(pending_clear) => {
                self.enqueue_double_click(cid, pending, pending_clear, &mut step, output)
            }
            ArrivalDispatch::QueueFull => {
                push_error_reply(output, None, b"command queue full".to_vec());
                false
            }
        };
        step.clear();
        self.key_step_scratch = step;
        keep_reply
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyStepMode {
    Direct,
    ArrivalPassThrough,
    Queued,
}

impl KeyStepMode {
    const fn is_queued(self) -> bool {
        matches!(self, Self::Queued)
    }
}

fn ensure_unindexed_reply(output: &mut Output, before: u64) {
    if output.unindexed_reply_count() == before {
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
    }
}

#[derive(Clone, Copy)]
struct KeyStepApplied {
    resumed_any: bool,
    queued_any: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyStepOutcome {
    Quiet,
    Replied,
    Stopped,
}

const fn mode_batch_to_front(order: crate::modes::ModeCommandOrder, mode: KeyStepMode) -> bool {
    match order {
        crate::modes::ModeCommandOrder::Front => true,
        crate::modes::ModeCommandOrder::FollowKey => mode.is_queued(),
        crate::modes::ModeCommandOrder::Back => false,
    }
}

fn key_step_has_effects(step: &KeyStepResult) -> bool {
    !step.commands.is_empty()
        || !step.requests.is_empty()
        || !step.differences.is_empty()
        || step.error.is_some()
        || step.client_error_message.is_some()
        || step.readonly_binding_error
        || step.not_built.is_some()
        || step.completed_wait_prompt.is_some()
        || step.closed_popup.is_some()
        || step.rebuild_tree_pane.is_some()
        || step.needed_rebuild_facts.is_some()
        || step.pending_customize_shell.is_some()
        || step.tree_client_detach.is_some()
}

fn resolve_mode_batch_context(
    queue_client: QueueClient,
    resumed: Option<&WaitingPrompt>,
    batch: &crate::modes::QueuedModeCommand,
) -> (
    QueueClient,
    OwnedCaller,
    KeyCode,
    Option<MouseEventData>,
    SharedCurrent,
) {
    match (resumed, batch.order) {
        (Some(wp), crate::modes::ModeCommandOrder::Front) => {
            let current = if wp.shared_current.get().is_empty() && !batch.current.is_empty() {
                SharedCurrent::new(batch.current)
            } else {
                wp.shared_current.clone()
            };
            (
                wp.queue_client,
                wp.caller.clone(),
                wp.event_key,
                None,
                current,
            )
        }
        _ => (
            batch.client.map_or(queue_client, QueueClient::Connected),
            OwnedCaller::default(),
            batch.event_key,
            batch.mouse_event,
            SharedCurrent::new(batch.current),
        ),
    }
}

fn make_mode_command_item(
    queue_client: QueueClient,
    group: u32,
    command: Command,
    caller: OwnedCaller,
    current: SharedCurrent,
    event_key: KeyCode,
    mouse_event: Option<MouseEventData>,
) -> QueueItem {
    QueueItem {
        id: None,
        group,
        queue_client,
        source: CommandSource::Other,
        body: QueueItemBody::Boxed(Box::new(QueueBody::Command {
            command,
            caller,
            current,
            event_key,
            mouse_event,
            hook_ctx: Box::new(QueueHookContext::default()),
            source_file: None,
            parse_verbose: false,
            front_insert: false,
            stage_batch: 0,
        })),
    }
}

fn check_key_step_limits(step: &crate::modes::KeyStepResult) -> Option<Vec<u8>> {
    if step.differences.len() > KEY_STEP_DIFFERENCES_MAX {
        return Some(
            format!("too many key step fixes (max {KEY_STEP_DIFFERENCES_MAX})").into_bytes(),
        );
    }
    if step.commands.len() > KEY_STEP_BATCHES_MAX {
        return Some(
            format!("too many key step batches (max {KEY_STEP_BATCHES_MAX})").into_bytes(),
        );
    }
    None
}
