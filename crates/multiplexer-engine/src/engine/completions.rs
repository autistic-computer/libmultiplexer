use multiplexer_state::PaneId;

use crate::{
    context::{ExpectedCompletion, QueueKey},
    io::{CompletionOutcome, Output, Request, RequestId, RequestKind},
};

use super::settle::push_error_reply;
use super::{Engine, StepPop};

impl Engine {
    pub(super) fn cancel_pane_inputs_for_closed_panes(&mut self, now_ms: u64, output: &mut Output) {
        while !self.server_stopped
            && let Some((owner_client, request_id, expected)) =
                self.queues.find_closed_pane_input(&self.stores.state)
        {
            let cancel_id = self.allocate_request_id();
            output.push_request(Request {
                id: cancel_id,
                kind: RequestKind::CancelPaneInput {
                    request: request_id,
                },
            });
            self.complete_waiting_request(
                now_ms,
                owner_client,
                expected,
                &CompletionOutcome::PaneInputFinished,
                output,
            );
        }
    }

    pub(super) fn submit_completion(
        &mut self,
        now_ms: u64,
        request: RequestId,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        if let Some((owner_client, expected)) = self.queues.find_waiting_request(request) {
            if expected == ExpectedCompletion::QueryPaneFacts {
                self.complete_waiting_facts(now_ms, owner_client, expected, outcome, output);
            } else {
                self.complete_waiting_request(now_ms, owner_client, expected, outcome, output);
            }
            return;
        }
        if self
            .stores
            .format_jobs
            .get_mut()
            .is_tracked_request(request)
        {
            self.complete_format_job(request, outcome, output);
            return;
        }
        if let Some(pos) = self.find_active_editor_by_request(request) {
            self.complete_active_editor(now_ms, pos, outcome, output);
            return;
        }
        if let Some(pos) = self
            .pending_customize_shells
            .iter()
            .position(|entry| entry.request == request)
        {
            self.complete_customize_shell_check(now_ms, pos, outcome, output);
            return;
        }
        if let Some(pos) = self
            .pending_async_evals
            .iter()
            .position(|entry| entry.request == request)
        {
            self.complete_async_fact_eval(now_ms, pos, outcome, output);
            return;
        }
        let Some(pos) = self
            .background_jobs
            .iter()
            .position(|job| job.request == request)
        else {
            return;
        };
        self.complete_background_job(now_ms, pos, outcome, output);
    }

    fn complete_waiting_request(
        &mut self,
        now_ms: u64,
        owner: QueueKey,
        expected: ExpectedCompletion,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        if !expected.matches(outcome) {
            push_error_reply(
                output,
                None,
                b"completion does not match waiting request".to_vec(),
            );
            return;
        }
        let Some(mut waiting) = self.queues.take_waiting_request(owner) else {
            return;
        };
        let started_pane = started_pane(expected, outcome);
        let requests_start = output.requests().len();
        if !self.client_is_alive(waiting.frame.client) {
            if let Some(installed) = waiting.frame.installed_popup.take() {
                self.cleanup_dropped_wait_popup(installed, output);
            }
            self.close_dropped_control_guard(waiting.frame.guard.take(), output);
            if let Some(pane) = started_pane {
                self.close_started_pane_left_out(pane, requests_start, output);
            }
            self.purge_dead_clients(output);
            self.drain_if_ready(now_ms, output);
            return;
        }
        if waiting.frame.guard.is_some() {
            output.reserve_guard_end();
        }
        let events_before = self.stores.state.events().len();
        let (result, effects) = self.run_with_frame(&waiting.frame, now_ms, output, |ctx| {
            (waiting.on_complete)(ctx, outcome)
        });
        if let Some(pane) = started_pane {
            self.close_started_pane_left_out(pane, requests_start, output);
        }
        self.settle_command_result(
            now_ms,
            waiting.frame,
            result,
            effects,
            events_before,
            output,
        );
        self.purge_dead_clients(output);
        self.drain_queue_before_global(now_ms, owner, output);
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn drain_queue_before_global(
        &mut self,
        now_ms: u64,
        key: QueueKey,
        output: &mut Output,
    ) {
        let cid = match key {
            QueueKey::Global => return,
            QueueKey::Client(cid) => Some(cid),
            QueueKey::Cli(_) => None,
        };
        let mut steps = 0usize;
        while !self.server_stopped && self.client_is_alive(cid) && !self.queues.is_blocked(key) {
            let item = match self.queues.pop_front_step(key, &mut steps) {
                StepPop::Empty => break,
                StepPop::Exhausted => {
                    self.abort_exhausted_queues(output);
                    return;
                }
                StepPop::Item(item) => item,
            };
            self.run_queue_item(now_ms, item, output);
            if let Some(cid) = cid
                && !self.client_is_alive(Some(cid))
            {
                self.purge_dead_client(cid, output);
                break;
            }
        }
    }

    pub(super) fn close_started_pane_left_out(
        &mut self,
        pane: PaneId,
        requests_start: usize,
        output: &mut Output,
    ) {
        if self.stores.state.pane(pane).is_some() {
            return;
        }
        let closed = output.requests()[requests_start..].iter().any(
            |request| matches!(request.kind, RequestKind::ClosePane { pane: closed } if closed == pane),
        );
        if closed {
            return;
        }
        let id = self.allocate_request_id();
        output.push_request(Request {
            id,
            kind: RequestKind::ClosePane { pane },
        });
    }
}

pub(super) fn started_pane(
    expected: ExpectedCompletion,
    outcome: &CompletionOutcome<'_>,
) -> Option<PaneId> {
    if let ExpectedCompletion::StartPane(pane) = expected
        && matches!(outcome, CompletionOutcome::Started { .. })
    {
        Some(pane)
    } else {
        None
    }
}
