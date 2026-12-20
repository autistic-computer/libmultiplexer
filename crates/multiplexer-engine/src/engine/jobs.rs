use crate::{
    context::{
        CommandResult, CompletionCallback, ContextEffects, ExpectedCompletion,
        PendingBackgroundJob, PendingDelayedJob,
    },
    deadline::{DeadlineId, DeadlineTag},
    format_jobs::{
        DIFF_FORMAT_JOB_OUTPUT_LIMIT, FORMAT_JOB_TIDY_INTERVAL_MS, PendingFormatJobLaunch,
    },
    hooks,
    io::{
        CompletionOutcome, Difference, JobOutputMode, JobStderr, OUTPUT_REQUEST_LIMIT_MESSAGE,
        Output, RedrawScope, Reply, ReplyKind, Request, RequestId, RequestKind,
    },
};

use super::completions::started_pane;
use super::queue::clone_frame;
use super::settle::{push_error_reply, push_unindexed_not_built};
use super::{BACKGROUND_JOBS_MAX, BackgroundJob, DelayedJob, Engine, SettledCommand};

impl Engine {
    pub(super) fn ensure_format_job_tidy_armed(&mut self, now_ms: u64) {
        if self.server_stopped || self.stores.format_jobs.get_mut().tidy_armed() {
            return;
        }
        let at_ms = now_ms.saturating_add(FORMAT_JOB_TIDY_INTERVAL_MS);
        if self
            .stores
            .deadlines
            .arm(at_ms, DeadlineTag::FormatJobTidy, 0)
            .is_ok()
        {
            self.stores.format_jobs.get_mut().set_tidy_armed(true);
        }
    }

    pub(super) fn emit_cancelled_format_jobs(
        &mut self,
        cancelled: &[RequestId],
        output: &mut Output,
    ) {
        for &req in cancelled {
            let cancel_id = self.allocate_request_id();
            output.push_request(Request {
                id: cancel_id,
                kind: RequestKind::CancelJob { request: req },
            });
        }
    }

    pub(crate) fn flush_format_jobs(&mut self, _now_ms: u64, output: &mut Output) {
        if !self.stores.format_jobs.get_mut().has_pending_work() {
            return;
        }
        let mut cancelled: Vec<RequestId> = Vec::new();
        self.stores
            .format_jobs
            .get_mut()
            .take_cancelled_requests(&mut cancelled);
        self.emit_cancelled_format_jobs(&cancelled, output);
        let mut pending: Vec<PendingFormatJobLaunch> = Vec::new();
        self.stores
            .format_jobs
            .get_mut()
            .take_pending_launches(&mut pending);
        for launch in pending {
            if !self.stores.format_jobs.get_mut().has_entry(launch.entry_id) {
                continue;
            }
            let kind = RequestKind::RunJob {
                command: launch.command,
                directory: launch.directory,
                environment: Vec::new(),
                stderr: JobStderr::Discard,
                output_mode: JobOutputMode::Stream,
            };
            if let Some(request_id) = self.try_emit_waited_request(kind, output) {
                let attached = self
                    .stores
                    .format_jobs
                    .get_mut()
                    .attach_request(launch.entry_id, request_id);
                assert!(attached, "checked format job entry must attach");
            } else {
                let _ = self
                    .stores
                    .format_jobs
                    .get_mut()
                    .mark_launch_failed(launch.entry_id);
                push_error_reply(output, None, OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            }
        }
    }

    pub(super) fn submit_job_output(
        &mut self,
        now_ms: u64,
        request: RequestId,
        data: &[u8],
        output: &mut Output,
    ) {
        let now_sec = i64::try_from(now_ms / 1_000).unwrap_or(i64::MAX);
        match self
            .stores
            .format_jobs
            .get_mut()
            .job_output(request, data, now_sec)
        {
            Ok(Some(res)) => {
                if let Some(cid) = res.redraw_client
                    && self.client_is_alive(Some(cid))
                {
                    let req_id = self.allocate_request_id();
                    output.push_request(Request {
                        id: req_id,
                        kind: RequestKind::RedrawClient {
                            client: cid,
                            scope: RedrawScope::Status,
                        },
                    });
                }
                output.push_reply(Reply {
                    command: None,
                    kind: ReplyKind::Ok { lines: Vec::new() },
                });
            }
            Ok(None) => {
                output.push_reply(Reply {
                    command: None,
                    kind: ReplyKind::Ok { lines: Vec::new() },
                });
            }
            Err(message) => {
                output.push_difference(Difference::new(DIFF_FORMAT_JOB_OUTPUT_LIMIT));
                push_error_reply(output, None, message);
            }
        }
    }

    pub(super) fn complete_format_job(
        &mut self,
        request: RequestId,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        let redraw_client = match outcome {
            CompletionOutcome::JobFinished {
                output: job_out, ..
            } => match self
                .stores
                .format_jobs
                .get_mut()
                .complete_job(request, job_out)
            {
                Ok(Some(res)) => res.redraw_client,
                Ok(None) => None,
                Err(message) => {
                    output.push_difference(Difference::new(DIFF_FORMAT_JOB_OUTPUT_LIMIT));
                    push_error_reply(output, None, message);
                    return;
                }
            },
            CompletionOutcome::Failed { .. } => self
                .stores
                .format_jobs
                .get_mut()
                .fail_job(request)
                .and_then(|res| res.redraw_client),
            CompletionOutcome::Started { .. }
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
                push_error_reply(
                    output,
                    None,
                    b"completion does not match waiting request".to_vec(),
                );
                return;
            }
        };
        if let Some(cid) = redraw_client
            && self.client_is_alive(Some(cid))
        {
            let req_id = self.allocate_request_id();
            output.push_request(Request {
                id: req_id,
                kind: RequestKind::RedrawClient {
                    client: cid,
                    scope: RedrawScope::Status,
                },
            });
        }
    }

    pub(super) fn complete_background_job(
        &mut self,
        now_ms: u64,
        pos: usize,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        if !self.background_jobs[pos].expected.matches(outcome) {
            push_error_reply(
                output,
                None,
                b"completion does not match waiting request".to_vec(),
            );
            return;
        }
        let job = self.background_jobs.remove(pos);
        let started_pane = started_pane(job.expected, outcome);
        let requests_start = output.requests().len();
        let client_alive = self.client_is_alive(job.frame.client);
        let (result, effects) = self.run_with_frame(&job.frame, now_ms, output, |ctx| {
            (job.on_complete)(ctx, outcome)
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
        self.settle_background_result(now_ms, &job.frame, client_alive, result, effects, output);
        if let Some(pane) = started_pane {
            self.close_started_pane_left_out(pane, requests_start, output);
        }
        self.purge_dead_clients(output);
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn fire_delayed_job(
        &mut self,
        now_ms: u64,
        deadline_id: DeadlineId,
        output: &mut Output,
    ) {
        if let Some(mut job) = self.queues.take_waiting_deadline(deadline_id) {
            if !self.client_is_alive(job.frame.client) {
                self.close_dropped_control_guard(job.frame.guard.take(), output);
                self.purge_dead_clients(output);
                return;
            }
            let events_before = self.stores.state.events().len();
            let (result, effects) =
                self.run_with_frame(&job.frame, now_ms, output, |ctx| (job.on_fire)(ctx));
            self.settle_command_result(now_ms, job.frame, result, effects, events_before, output);
            self.purge_dead_clients(output);
            return;
        }
        if let Some(pos) = self
            .delayed_jobs
            .iter()
            .position(|job| job.deadline_id == deadline_id)
        {
            let job = self.delayed_jobs.remove(pos);
            let client_alive = self.client_is_alive(job.frame.client);
            let (result, effects) =
                self.run_with_frame(&job.frame, now_ms, output, |ctx| (job.on_fire)(ctx));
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
            self.settle_background_result(
                now_ms,
                &job.frame,
                client_alive,
                result,
                effects,
                output,
            );
            self.purge_dead_clients(output);
        }
    }

    fn settle_background_result(
        &mut self,
        now_ms: u64,
        frame: &SettledCommand,
        client_alive: bool,
        result: CommandResult,
        mut effects: ContextEffects,
        output: &mut Output,
    ) {
        if let Some((quirk_id, message)) = effects.limit_error.take() {
            self.release_unapplied_front_inserts(&effects.queue_front);
            output.push_difference(Difference::new(quirk_id));
            if client_alive {
                push_error_reply(output, None, message);
            }
            return;
        }
        if client_alive {
            if !self.apply_queue_effects(
                frame,
                0,
                effects.inserted,
                effects.queue_front,
                effects.queue_back,
            ) {
                push_error_reply(output, None, b"command queue full".to_vec());
                return;
            }
        } else {
            self.release_unapplied_front_inserts(&effects.queue_front);
            self.push_back_appends(frame, effects.queue_back);
        }
        self.register_async_jobs(frame, effects.background_jobs, effects.delayed_jobs);
        if client_alive {
            self.deliver_async_prefix(now_ms, frame, effects.lines, effects.async_errors, output);
        }
        match result {
            CommandResult::Done | CommandResult::QuietError => {}
            CommandResult::Error(message) | CommandResult::ContinueError(message) => {
                if client_alive {
                    self.deliver_command_error(
                        now_ms,
                        None,
                        frame.queue_client,
                        frame.exec_client,
                        false,
                        message,
                        output,
                    );
                }
            }
            CommandResult::NotBuilt(reason) => {
                if client_alive {
                    push_unindexed_not_built(output, reason);
                }
            }
            CommandResult::Wait {
                request,
                on_complete,
            } => self.queue_background_wait(frame, request, on_complete, output),
            CommandResult::WaitDeadline { .. }
            | CommandResult::Park(_)
            | CommandResult::NeedFacts { .. } => {
                if client_alive {
                    push_error_reply(output, None, b"background job cannot wait".to_vec());
                }
            }
        }
    }

    fn queue_background_wait(
        &mut self,
        frame: &SettledCommand,
        request: RequestKind,
        on_complete: CompletionCallback,
        output: &mut Output,
    ) {
        let client_alive = self.client_is_alive(frame.client);
        let Some(expected) = ExpectedCompletion::from_request(&request) else {
            if client_alive {
                push_error_reply(
                    output,
                    None,
                    b"background job request does not wait for completion".to_vec(),
                );
            }
            return;
        };
        if self.background_jobs.len() >= BACKGROUND_JOBS_MAX {
            output.push_difference(Difference::new("limit.engine.background-jobs"));
            if client_alive {
                push_error_reply(
                    output,
                    None,
                    format!("too many background jobs (max {BACKGROUND_JOBS_MAX})").into_bytes(),
                );
            }
            return;
        }
        let Some(request_id) = self.try_emit_waited_request(request, output) else {
            push_error_reply(output, None, OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            return;
        };
        self.background_jobs.push(BackgroundJob {
            frame: clone_frame(frame),
            request: request_id,
            expected,
            on_complete,
        });
    }

    pub(super) fn register_async_jobs(
        &mut self,
        frame: &SettledCommand,
        background_jobs: Vec<PendingBackgroundJob>,
        delayed_jobs: Vec<PendingDelayedJob>,
    ) {
        for pending in background_jobs {
            self.background_jobs.push(BackgroundJob {
                frame: clone_frame(frame),
                request: pending.request,
                expected: pending.expected,
                on_complete: pending.on_complete,
            });
        }
        for pending in delayed_jobs {
            self.delayed_jobs.push(DelayedJob {
                frame: clone_frame(frame),
                deadline_id: pending.deadline_id,
                on_fire: pending.on_fire,
            });
        }
    }
}
