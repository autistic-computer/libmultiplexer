use multiplexer_lang::CommandKind;
use multiplexer_state::StateEvent;

use crate::{
    clients,
    context::{CompletionCallback, ContextEffects, DelayedJobCallback, ExpectedCompletion},
    deadline::DeadlineTag,
    hooks,
    io::{OUTPUT_REQUEST_LIMIT_MESSAGE, Output, Request, RequestId, RequestKind, RequestPush},
};

use super::settle::compute_updated_current;
use super::{DelayedJob, Engine, QueueWait, SettledCommand, WaitingItem};

impl Engine {
    pub(super) fn finish_wait_or_park_events(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        output: &mut Output,
    ) {
        let committed_split = matches!(
            frame.command.kind,
            CommandKind::SplitWindow | CommandKind::NewPane
        ) && !frame.after_hook_fired
            && self
                .stores
                .state
                .events()
                .iter()
                .any(|ev| matches!(ev, StateEvent::PaneCreated { respawn: false, .. }));
        if !committed_split {
            if frame.command.kind == CommandKind::SplitWindow {
                self.park_events_for_wait(now_ms, frame, output);
            } else {
                self.finish_non_done_events(now_ms, output);
            }
            return;
        }
        if let Some(next) = compute_updated_current(&self.stores.state, frame) {
            frame.shared_current.set(next);
            frame.current = next;
        }
        self.drain_state_differences(output);
        clients::recalculate_sizes_now(&mut self.stores, output, &mut self.next_request_id, false);
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
        hooks::after_command_ok(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            frame,
            output,
        );
        frame.after_hook_fired = true;
        self.stores.set_defer_pruning(false);
    }

    fn park_events_for_wait(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        output: &mut Output,
    ) {
        self.drain_state_differences(output);
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
        if self.stores.state.has_pending_events() {
            self.stores.reconcile_events_phase1(now_ms);
            self.stores.prune_closed_for_facts_pause();
            let snapshot = self.stores.state.take_event_snapshot();
            frame.deferred_state_events.append(snapshot);
        }
        self.stores.set_defer_pruning(false);
    }

    pub(super) fn enter_park(
        &mut self,
        now_ms: u64,
        mut frame: SettledCommand,
        request: crate::hooks::WaitRequest,
        effects: ContextEffects,
        output: &mut Output,
    ) {
        let key = frame.queue_key();
        let group = frame.group;
        let guard = frame.guard.take();
        if !self.apply_queue_effects(
            &frame,
            group,
            effects.inserted,
            effects.queue_front,
            effects.queue_back,
        ) {
            self.finish_guard_error(
                frame.id,
                key,
                group,
                guard,
                b"command queue full".to_vec(),
                output,
            );
            return;
        }
        self.register_async_jobs(&frame, effects.background_jobs, effects.delayed_jobs);
        self.deliver_async_prefix(now_ms, &frame, effects.lines, effects.async_errors, output);
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            false,
            output,
        );
        if !frame.after_hook_fired
            && hooks::queue_after_hook_on_wait(
                &mut self.stores,
                &mut self.hook_stage,
                now_ms,
                &frame,
            )
        {
            frame.after_hook_fired = true;
        }
        let holder = frame.wait_holder();
        let parked_id = hooks::park_command(
            &mut self.stores,
            frame.id,
            frame.client,
            holder,
            frame.hook_ctx,
            Vec::new(),
            request,
            output,
        );
        if let Some(wait_id) = parked_id {
            self.queues.set_wait(key, QueueWait::Parked(wait_id));
        }
        self.flush_hook_stage_and_woken(output);
        self.finish_guard_and_resizes(guard, false, output);
    }

    pub(super) fn try_emit_waited_request(
        &mut self,
        kind: RequestKind,
        output: &mut Output,
    ) -> Option<RequestId> {
        if output.remaining_request_capacity() == 0 {
            output.record_dropped_requests(1);
            return None;
        }
        let id = self.allocate_request_id();
        assert_eq!(
            output.try_push_request(Request { id, kind }),
            RequestPush::Placed,
            "ordinary output room verified before waited request push"
        );
        Some(id)
    }

    fn cleanup_failed_wait_request(&mut self, frame: &SettledCommand, request: &RequestKind) {
        self.cleanup_failed_wait_popup(frame);
        if matches!(request, RequestKind::FeedPaneInput { .. }) {
            self.stores
                .release_stdin_reader(frame.exec_client, frame.group);
        }
    }

    fn finish_async_wait_guard(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        output: &mut Output,
    ) {
        if !frame.after_hook_fired
            && hooks::queue_after_hook_on_wait(
                &mut self.stores,
                &mut self.hook_stage,
                now_ms,
                frame,
            )
        {
            frame.after_hook_fired = true;
        }
        self.flush_hook_stage_and_woken(output);
        let guard = frame.guard.take();
        self.finish_guard_and_resizes(guard, false, output);
    }

    pub(super) fn enter_wait(
        &mut self,
        now_ms: u64,
        mut frame: SettledCommand,
        request: RequestKind,
        on_complete: CompletionCallback,
        effects: ContextEffects,
        output: &mut Output,
    ) {
        let Some((expected, request_id)) = self.prepare_wait_request(&mut frame, &request, output)
        else {
            self.release_unapplied_front_inserts(&effects.queue_front);
            return;
        };
        let key = frame.queue_key();
        let group = frame.group;
        if !self.apply_queue_effects(
            &frame,
            group,
            effects.inserted,
            effects.queue_front,
            effects.queue_back,
        ) {
            self.cleanup_failed_wait_request(&frame, &request);
            self.finish_guard_error(
                frame.id,
                key,
                group,
                frame.guard.take(),
                b"command queue full".to_vec(),
                output,
            );
            return;
        }
        self.register_async_jobs(&frame, effects.background_jobs, effects.delayed_jobs);
        self.deliver_async_prefix(now_ms, &frame, effects.lines, effects.async_errors, output);
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            false,
            output,
        );
        self.flush_hook_stage_and_woken(output);
        let keeps_guard = wait_keeps_control_guard(&request);
        let stdin_claim = if matches!(request, RequestKind::FeedPaneInput { .. }) {
            WaitStdinClaim::Release
        } else {
            WaitStdinClaim::None
        };
        if output.try_push_request(Request {
            id: request_id,
            kind: request,
        }) == RequestPush::Dropped
        {
            self.fail_dropped_wait_push(&mut frame, stdin_claim, output);
            return;
        }
        if !keeps_guard {
            self.finish_async_wait_guard(now_ms, &mut frame, output);
        }
        let during_exit = clients::has_exit_a_new_wait_holds(&self.stores);
        self.queues.set_host_wait(
            key,
            during_exit,
            QueueWait::Request(WaitingItem {
                frame,
                request: request_id,
                expected,
                on_complete,
            }),
        );
    }

    fn fail_dropped_wait_push(
        &mut self,
        frame: &mut SettledCommand,
        stdin_claim: WaitStdinClaim,
        output: &mut Output,
    ) {
        self.cleanup_failed_wait_popup(frame);
        if stdin_claim == WaitStdinClaim::Release {
            self.stores
                .release_stdin_reader(frame.exec_client, frame.group);
        }
        self.finish_guard_error(
            frame.id,
            frame.queue_key(),
            frame.group,
            frame.guard.take(),
            OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec(),
            output,
        );
    }

    fn prepare_wait_request(
        &mut self,
        frame: &mut SettledCommand,
        request: &RequestKind,
        output: &mut Output,
    ) -> Option<(ExpectedCompletion, RequestId)> {
        let Some(expected) = ExpectedCompletion::from_request(request) else {
            self.cleanup_failed_wait_request(frame, request);
            self.finish_guard_error(
                frame.id,
                frame.queue_key(),
                frame.group,
                frame.guard.take(),
                b"waiting request does not expect completion".to_vec(),
                output,
            );
            return None;
        };
        if output.remaining_request_capacity() == 0 {
            output.record_dropped_requests(1);
            self.cleanup_failed_wait_request(frame, request);
            self.finish_guard_error(
                frame.id,
                frame.queue_key(),
                frame.group,
                frame.guard.take(),
                OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec(),
                output,
            );
            return None;
        }
        let request_id = self.allocate_request_id();
        Some((expected, request_id))
    }

    pub(super) fn enter_wait_deadline(
        &mut self,
        now_ms: u64,
        mut frame: SettledCommand,
        at_ms: u64,
        on_fire: DelayedJobCallback,
        effects: ContextEffects,
        output: &mut Output,
    ) {
        let id = frame.id;
        let key = frame.queue_key();
        let group = frame.group;
        let deadline_id = match self.stores.deadlines.arm(at_ms, DeadlineTag::DelayedJob, 0) {
            Ok(deadline_id) => deadline_id,
            Err(error) => {
                self.release_unapplied_front_inserts(&effects.queue_front);
                self.finish_guard_error(
                    id,
                    key,
                    group,
                    frame.guard.take(),
                    error.to_string().into_bytes(),
                    output,
                );
                return;
            }
        };
        if !self.apply_queue_effects(
            &frame,
            group,
            effects.inserted,
            effects.queue_front,
            effects.queue_back,
        ) {
            let _ = self.stores.deadlines.cancel(deadline_id);
            self.finish_guard_error(
                id,
                key,
                group,
                frame.guard.take(),
                b"command queue full".to_vec(),
                output,
            );
            return;
        }
        self.register_async_jobs(&frame, effects.background_jobs, effects.delayed_jobs);
        self.deliver_async_prefix(now_ms, &frame, effects.lines, effects.async_errors, output);
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            false,
            output,
        );
        if !frame.after_hook_fired
            && hooks::queue_after_hook_on_wait(
                &mut self.stores,
                &mut self.hook_stage,
                now_ms,
                &frame,
            )
        {
            frame.after_hook_fired = true;
        }
        self.flush_hook_stage_and_woken(output);
        let guard = frame.guard.take();
        self.finish_guard_and_resizes(guard, false, output);
        self.queues.set_wait(
            key,
            QueueWait::Deadline(DelayedJob {
                frame,
                deadline_id,
                on_fire,
            }),
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WaitStdinClaim {
    None,
    Release,
}

const fn wait_keeps_control_guard(request: &RequestKind) -> bool {
    matches!(
        request,
        RequestKind::StartPane { .. }
            | RequestKind::GlobPaths { .. }
            | RequestKind::CopyModeAction { .. }
            | RequestKind::CapturePane { .. }
            | RequestKind::OpenPanePipe { .. }
            | RequestKind::QueryPaneFacts { .. }
            | RequestKind::OpenPopup { .. }
            | RequestKind::LookupAccount { .. }
            | RequestKind::LookupAccountNames { .. }
            | RequestKind::QueryTerminals { .. }
            | RequestKind::QueryJobs
            | RequestKind::CheckExecutable { .. }
    )
}
