use std::mem;

use crate::{
    clients,
    context::{
        CommandResult, ContextEffects, DelayedJobCallback, ExpectedCompletion, PrintedLine,
        QueueKey,
    },
    expand::ExpandError,
    hooks,
    io::{
        ACTIVE_TREE_REBUILDS_MAX, CompletionOutcome, FORMAT_FACT_ROUNDS_MAX,
        OUTPUT_REQUEST_LIMIT_MESSAGE, Output, PANE_FACT_CACHE_MAX, PANE_FACT_QUERIES_MAX,
        PANE_FACTS_TOTAL_BYTES_MAX, PANE_SEARCH_PATTERN_BYTES_MAX, PaneFactAnswer,
        PaneFactAnswerValue, PaneFactQuery, PaneFactQueryKindRef, PaneFactQueryRef, RequestId,
        RequestKind, ResolvedFactValue,
    },
    table::command_row,
};

use super::settle::push_error_reply;
use super::{AsyncEvalTarget, Engine, PendingAsyncEval, QueueWait, SettledCommand, WaitingFacts};

impl Engine {
    /// Checks whether `answers` fit within the pane-fact limits for a waiting
    /// [`RequestKind::QueryPaneFacts`] request.
    ///
    /// Use this to pre-validate a batch before sending
    /// [`CompletionOutcome::PaneFacts`], because submitting an oversized batch
    /// directly ends the waiting command with an error. Returns `Ok(())` if
    /// `request` is not waiting or its caller is gone.
    ///
    /// # Errors
    ///
    /// Returns [`PaneFactLimitError`] if the batch or the combined per-request
    /// cache exceeds [`PANE_FACT_CACHE_MAX`],
    /// [`PANE_SEARCH_PATTERN_BYTES_MAX`], or [`PANE_FACTS_TOTAL_BYTES_MAX`].
    pub fn check_pane_fact_answers_fit(
        &self,
        request: RequestId,
        answers: &[PaneFactAnswer<'_>],
    ) -> Result<(), PaneFactLimitError> {
        if let Some(waiting) = self.queues.waiting_facts(request) {
            if !self.client_is_alive(waiting.frame.client) {
                return Ok(());
            }
            return validate_host_fact_answers(
                &waiting.frame.resolved_facts,
                waiting.frame.resolved_facts_bytes,
                &waiting.sent_queries,
                answers,
            );
        }
        if let Some(pending) = self
            .pending_async_evals
            .iter()
            .find(|entry| entry.request == request)
        {
            if !self.async_eval_target_alive(pending.target) {
                return Ok(());
            }
            return validate_host_fact_answers(
                &pending.resolved_facts,
                pending.resolved_facts_bytes,
                &pending.sent_queries,
                answers,
            );
        }
        Ok(())
    }

    fn fail_waiting_facts(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        message: Vec<u8>,
        output: &mut Output,
    ) {
        let mut effects = empty_context_effects();
        effects.lines = mem::take(&mut frame.saved_trace)
            .into_iter()
            .map(PrintedLine::normal)
            .collect();
        self.restore_deferred_frame(frame, &mut effects);
        self.finish_command_failed(now_ms, frame, Some(message), effects, output);
    }

    pub(super) fn complete_waiting_facts(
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
        let Some(waiting) = self.queues.take_waiting_facts(owner) else {
            return;
        };
        let mut frame = waiting.frame;
        if !self.client_is_alive(frame.client) {
            self.finish_dropped_waiting_facts(now_ms, &mut frame, output);
            self.purge_dead_clients(output);
            self.drain_if_ready(now_ms, output);
            return;
        }
        if frame.guard.is_some() {
            output.reserve_guard_end();
        }
        match outcome {
            CompletionOutcome::Failed { reason } => {
                self.fail_waiting_facts(now_ms, &mut frame, reason.to_vec(), output);
            }
            CompletionOutcome::PaneFacts { answers } => {
                if let Err(message) = merge_host_fact_answers(
                    &mut frame.resolved_facts,
                    &mut frame.resolved_facts_bytes,
                    &waiting.sent_queries,
                    answers,
                ) {
                    self.fail_waiting_facts(now_ms, &mut frame, message, output);
                } else {
                    let events_before = self.stores.state.events().len();
                    let (result, effects) = if let Some(resume_cb) = waiting.resume {
                        self.run_with_frame(&frame, now_ms, output, |ctx| resume_cb(ctx))
                    } else if let Some(handler) = command_row(frame.command.kind).handler {
                        self.run_with_frame(&frame, now_ms, output, handler)
                    } else {
                        (
                            CommandResult::NotBuilt("command is not built"),
                            empty_context_effects(),
                        )
                    };
                    self.settle_command_result(
                        now_ms,
                        frame,
                        result,
                        effects,
                        events_before,
                        output,
                    );
                }
            }
            _ => {}
        }
        self.purge_dead_clients(output);
        self.drain_queue_before_global(now_ms, owner, output);
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn start_async_fact_eval(
        &mut self,
        target: AsyncEvalTarget,
        queries: Vec<PaneFactQuery>,
        report_error: bool,
        output: &mut Output,
    ) {
        if queries.is_empty() || queries.len() > PANE_FACT_QUERIES_MAX {
            if report_error {
                push_error_reply(
                    output,
                    None,
                    format!(
                        "invalid pane fact query count ({}, max {PANE_FACT_QUERIES_MAX})",
                        queries.len()
                    )
                    .into_bytes(),
                );
            }
            return;
        }
        self.prune_deferred_chooser_rebuilds();
        if let AsyncEvalTarget::ChooserRebuild(pane) = target {
            self.deferred_chooser_rebuilds
                .retain(|entry| entry.pane != pane);
        }
        self.pending_async_evals
            .retain(|entry| entry.target != target);
        if self
            .pending_async_evals
            .len()
            .saturating_add(self.deferred_chooser_rebuilds.len())
            >= ACTIVE_TREE_REBUILDS_MAX
        {
            if report_error {
                push_error_reply(
                    output,
                    None,
                    format!(
                        "too many pending async fact evaluations (max {ACTIVE_TREE_REBUILDS_MAX})"
                    )
                    .into_bytes(),
                );
            }
            return;
        }
        let Some(req_id) = self.try_emit_waited_request(
            RequestKind::QueryPaneFacts {
                queries: queries.clone(),
            },
            output,
        ) else {
            self.on_async_eval_aborted(target, self.stores.now_ms);
            push_error_reply(output, None, OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            return;
        };
        self.pending_async_evals.push(PendingAsyncEval {
            request: req_id,
            target,
            sent_queries: queries,
            resolved_facts: Vec::new(),
            resolved_facts_bytes: 0,
            rounds: 1,
            report_error,
        });
    }

    fn async_eval_target_alive(&self, target: AsyncEvalTarget) -> bool {
        match target {
            AsyncEvalTarget::ChooserRebuild(pane) => self.stores.state.pane(pane).is_some(),
            AsyncEvalTarget::AutomaticRename(window) => self.stores.state.window(window).is_some(),
            AsyncEvalTarget::HookMonitor(id) => hooks::monitor_exists(&self.stores, id),
            AsyncEvalTarget::ControlSubscription(client) => {
                self.stores.state.client(client).is_some()
            }
        }
    }

    fn on_async_eval_aborted(&mut self, target: AsyncEvalTarget, now_ms: u64) {
        match target {
            AsyncEvalTarget::ChooserRebuild(_) | AsyncEvalTarget::AutomaticRename(_) => {}
            AsyncEvalTarget::HookMonitor(id) => {
                hooks::rearm_monitor_after_eval_failure(&mut self.stores, now_ms, id);
            }
            AsyncEvalTarget::ControlSubscription(client) => {
                clients::rearm_subscriptions_after_eval_failure(&mut self.stores, client, now_ms);
            }
        }
    }

    pub(super) fn complete_async_fact_eval(
        &mut self,
        now_ms: u64,
        pos: usize,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        if !ExpectedCompletion::QueryPaneFacts.matches(outcome) {
            push_error_reply(
                output,
                None,
                b"completion does not match waiting request".to_vec(),
            );
            return;
        }
        let mut pending = self.pending_async_evals.remove(pos);
        if !self.async_eval_target_alive(pending.target) {
            return;
        }
        match outcome {
            CompletionOutcome::Failed { reason } => {
                self.on_async_eval_aborted(pending.target, now_ms);
                if pending.report_error {
                    push_error_reply(output, None, reason.to_vec());
                }
            }
            CompletionOutcome::PaneFacts { answers } => {
                if let Err(message) = merge_host_fact_answers(
                    &mut pending.resolved_facts,
                    &mut pending.resolved_facts_bytes,
                    &pending.sent_queries,
                    answers,
                ) {
                    self.on_async_eval_aborted(pending.target, now_ms);
                    if pending.report_error {
                        push_error_reply(output, None, message);
                    }
                    return;
                }
                self.finish_async_fact_eval_round(now_ms, pending, output);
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
            | CompletionOutcome::PopupOpened
            | CompletionOutcome::TempFileCreated { .. }
            | CompletionOutcome::AccountResolved { .. }
            | CompletionOutcome::AccountNamesResolved { .. }
            | CompletionOutcome::TerminalsReport { .. }
            | CompletionOutcome::JobsReport { .. }
            | CompletionOutcome::ExecutableChecked { .. } => {
                unreachable!("QueryPaneFacts completion kind checked above");
            }
        }
    }

    fn run_async_eval_target(
        &mut self,
        now_ms: u64,
        pending: PendingAsyncEval,
        output: &mut Output,
    ) -> Option<(PendingAsyncEval, Vec<PaneFactQuery>)> {
        match pending.target {
            AsyncEvalTarget::ChooserRebuild(pane) => {
                self.run_chooser_rebuild_target(pane, pending, output)
            }
            AsyncEvalTarget::AutomaticRename(window) => {
                match crate::commands::option_commands::try_automatic_rename_window(
                    &mut self.stores,
                    window,
                    now_ms,
                    &pending.resolved_facts,
                ) {
                    Ok(()) => {
                        clients::flush_control_notifications(
                            &mut self.stores,
                            output,
                            &mut self.next_request_id,
                        );
                        let _ = self.settle_idle_pending_events(now_ms, output);
                        self.drain_if_ready(now_ms, output);
                        None
                    }
                    Err(more) => Some((pending, more)),
                }
            }
            AsyncEvalTarget::HookMonitor(monitor_id) => {
                match hooks::sample_monitor_by_id_with_facts(
                    &mut self.stores,
                    &mut self.hook_stage,
                    now_ms,
                    monitor_id,
                    &pending.resolved_facts,
                ) {
                    Ok(()) => {
                        self.flush_hook_stage_and_woken(output);
                        self.drain_if_ready(now_ms, output);
                        None
                    }
                    Err(more) => Some((pending, more)),
                }
            }
            AsyncEvalTarget::ControlSubscription(client) => {
                match clients::evaluate_client_subscriptions_with_facts(
                    &mut self.stores,
                    output,
                    &mut self.next_request_id,
                    client,
                    now_ms,
                    &pending.resolved_facts,
                ) {
                    Ok(()) => None,
                    Err(more) => Some((pending, more)),
                }
            }
        }
    }

    fn finish_async_fact_eval_round(
        &mut self,
        now_ms: u64,
        pending: PendingAsyncEval,
        output: &mut Output,
    ) {
        let Some((pending, more_queries)) = self.run_async_eval_target(now_ms, pending, output)
        else {
            return;
        };
        self.schedule_next_async_fact_round(now_ms, pending, more_queries, output);
    }

    pub(super) fn schedule_next_async_fact_round(
        &mut self,
        now_ms: u64,
        mut pending: PendingAsyncEval,
        more_queries: Vec<PaneFactQuery>,
        output: &mut Output,
    ) {
        if pending.rounds >= FORMAT_FACT_ROUNDS_MAX {
            self.on_async_eval_aborted(pending.target, now_ms);
            if pending.report_error {
                push_error_reply(
                    output,
                    None,
                    format!("format expansion exceeded {FORMAT_FACT_ROUNDS_MAX} fact rounds")
                        .into_bytes(),
                );
            }
            return;
        }
        if more_queries.is_empty() || more_queries.len() > PANE_FACT_QUERIES_MAX {
            self.on_async_eval_aborted(pending.target, now_ms);
            if pending.report_error {
                push_error_reply(
                    output,
                    None,
                    format!(
                        "invalid pane fact query count ({}, max {PANE_FACT_QUERIES_MAX})",
                        more_queries.len()
                    )
                    .into_bytes(),
                );
            }
            return;
        }
        let Some(req_id) = self.try_emit_waited_request(
            RequestKind::QueryPaneFacts {
                queries: more_queries.clone(),
            },
            output,
        ) else {
            self.on_async_eval_aborted(pending.target, now_ms);
            push_error_reply(output, None, OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            return;
        };
        pending.request = req_id;
        pending.sent_queries = more_queries;
        pending.rounds = pending.rounds.saturating_add(1);
        self.pending_async_evals.push(pending);
    }

    fn finish_dropped_waiting_facts(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        output: &mut Output,
    ) {
        if let Some(deferred) = frame.deferred_effects.take() {
            self.release_unapplied_front_inserts(&deferred.queue_front);
        }
        let has_state = !frame.deferred_state_events.is_empty();
        if has_state {
            let saved = mem::take(&mut frame.deferred_state_events);
            self.stores.state.prepend_event_snapshot(saved);
        }
        let has_buffers = !frame.deferred_buffer_events.is_empty();
        if has_buffers {
            let saved = mem::take(&mut frame.deferred_buffer_events);
            self.stores.prepend_buffer_events(saved);
        }
        if has_state || has_buffers {
            self.finish_non_done_events(now_ms, output);
        }
        self.close_dropped_control_guard(frame.guard.take(), output);
    }

    fn stash_deferred_for_facts_pause(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        mut effects: ContextEffects,
    ) {
        if self.stores.state.has_pending_events() {
            self.stores.reconcile_events_phase1(now_ms);
            self.stores.prune_closed_for_facts_pause();
            let snapshot = self.stores.state.take_event_snapshot();
            frame.deferred_state_events.append(snapshot);
        }
        if let Some(pane) = self.stores.take_last_pane_meta_mut() {
            frame.deferred_last_pane_meta_mut = Some(pane);
        }
        if self.stores.has_buffer_events() {
            let mut drained = Vec::new();
            self.stores.drain_buffer_events(&mut drained);
            frame.deferred_buffer_events.extend(drained);
        }
        if let Some(earlier) = frame.deferred_effects.take() {
            effects.prepend(earlier);
        }
        frame.deferred_effects = Some(effects);
        self.stores.set_defer_pruning(false);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "parks command awaiting QueryPaneFacts while preserving guard and pre-stop trace"
    )]
    pub(super) fn enter_need_facts(
        &mut self,
        now_ms: u64,
        mut frame: SettledCommand,
        queries: Vec<PaneFactQuery>,
        resume: Option<DelayedJobCallback>,
        trace: Vec<Vec<u8>>,
        mut effects: ContextEffects,
        events_before: usize,
        output: &mut Output,
    ) {
        if !trace.is_empty() {
            frame.saved_trace = trace;
        }
        if resume.is_none() && self.stores.state.events().len() != events_before {
            debug_assert_eq!(
                self.stores.state.events().len(),
                events_before,
                "command mutated state before NeedFacts without a resumable step"
            );
            self.restore_deferred_frame(&mut frame, &mut effects);
            self.finish_command_failed(
                now_ms,
                &frame,
                Some(b"command mutated state before facts".to_vec()),
                effects,
                output,
            );
            return;
        }
        if let Err(message) = check_need_facts_limits(&frame, &queries) {
            if effects.lines.is_empty() && !frame.saved_trace.is_empty() {
                effects.lines = mem::take(&mut frame.saved_trace)
                    .into_iter()
                    .map(PrintedLine::normal)
                    .collect();
            }
            self.restore_deferred_frame(&mut frame, &mut effects);
            self.finish_command_failed(now_ms, &frame, Some(message), effects, output);
            return;
        }
        if !self.client_is_alive(frame.client) {
            self.restore_deferred_frame(&mut frame, &mut effects);
            self.release_unapplied_front_inserts(&effects.queue_front);
            self.finish_non_done_events(now_ms, output);
            self.close_dropped_control_guard(frame.guard.take(), output);
            return;
        }
        let request = RequestKind::QueryPaneFacts {
            queries: queries.clone(),
        };
        let Some(request_id) = self.try_emit_waited_request(request, output) else {
            self.restore_deferred_frame(&mut frame, &mut effects);
            self.release_unapplied_front_inserts(&effects.queue_front);
            self.finish_non_done_events(now_ms, output);
            self.finish_guard_error(
                frame.id,
                frame.queue_key(),
                frame.group,
                frame.guard.take(),
                OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec(),
                output,
            );
            return;
        };
        if resume.is_some() {
            self.stash_deferred_for_facts_pause(now_ms, &mut frame, effects);
        }
        frame.fact_rounds = frame.fact_rounds.saturating_add(1);
        let key = frame.queue_key();
        let during_exit = clients::has_exit_a_new_wait_holds(&self.stores);
        self.queues.set_host_wait(
            key,
            during_exit,
            QueueWait::Facts(WaitingFacts {
                frame,
                request: request_id,
                sent_queries: queries,
                resume,
            }),
        );
    }
}

fn empty_context_effects() -> ContextEffects {
    ContextEffects {
        lines: Vec::new(),
        raw_output: None,
        async_errors: Vec::new(),
        exit_status: None,
        run_hook_now: None,
        fire_event: None,
        inserted: Vec::new(),
        queue_front: Vec::new(),
        queue_back: Vec::new(),
        background_jobs: Vec::new(),
        delayed_jobs: Vec::new(),
        wait_prompt: None,
        wait_popup: None,
        installed_popup: None,
        closed_popup: None,
        updated_current: None,
        limit_error: None,
        stop_server: false,
    }
}

fn fact_query_bytes(query: PaneFactQueryRef<'_>) -> usize {
    match query.kind {
        PaneFactQueryKindRef::PaneSearch { pattern, .. } => pattern.len(),
        PaneFactQueryKindRef::HistoryAllBytes
        | PaneFactQueryKindRef::MouseWord { .. }
        | PaneFactQueryKindRef::MouseLine { .. }
        | PaneFactQueryKindRef::MouseHyperlink { .. } => 0,
    }
}

fn fact_value_bytes(value: PaneFactAnswerValue<'_>) -> usize {
    match value {
        PaneFactAnswerValue::Bytes(bytes) => bytes.len(),
        PaneFactAnswerValue::Missing | PaneFactAnswerValue::Search { .. } => 0,
    }
}

pub(super) fn validate_expand_fact_answers(
    answers: &[PaneFactAnswer<'_>],
) -> Result<(), ExpandError> {
    if answers.len() > PANE_FACT_CACHE_MAX {
        return Err(ExpandError::OutputLimit {
            max: u32::try_from(PANE_FACT_CACHE_MAX).unwrap_or(u32::MAX),
        });
    }
    let mut total_bytes = 0usize;
    for answer in answers {
        let q_bytes = fact_query_bytes(answer.query);
        if q_bytes > PANE_SEARCH_PATTERN_BYTES_MAX {
            return Err(ExpandError::OutputLimit {
                max: u32::try_from(PANE_SEARCH_PATTERN_BYTES_MAX).unwrap_or(u32::MAX),
            });
        }
        let v_bytes = fact_value_bytes(answer.value);
        total_bytes = total_bytes.saturating_add(q_bytes).saturating_add(v_bytes);
        if total_bytes > PANE_FACTS_TOTAL_BYTES_MAX {
            return Err(ExpandError::OutputLimit {
                max: u32::try_from(PANE_FACTS_TOTAL_BYTES_MAX).unwrap_or(u32::MAX),
            });
        }
    }
    Ok(())
}

fn check_need_facts_limits(
    frame: &SettledCommand,
    queries: &[PaneFactQuery],
) -> Result<(), Vec<u8>> {
    if frame.fact_rounds >= FORMAT_FACT_ROUNDS_MAX {
        return Err(
            format!("format expansion exceeded {FORMAT_FACT_ROUNDS_MAX} fact rounds").into_bytes(),
        );
    }
    if queries.is_empty() || queries.len() > PANE_FACT_QUERIES_MAX {
        return Err(format!(
            "invalid pane fact query count ({}, max {PANE_FACT_QUERIES_MAX})",
            queries.len()
        )
        .into_bytes());
    }
    Ok(())
}

/// Why a batch of [`PaneFactAnswer`] values exceeded pane-fact limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneFactLimitError {
    /// The batch has more entries than [`PANE_FACT_CACHE_MAX`].
    TooManyAnswers { count: usize, max: usize },
    /// A search pattern exceeds [`PANE_SEARCH_PATTERN_BYTES_MAX`].
    PatternTooLong { bytes: usize, max: usize },
    /// Combined pattern and answer bytes exceed [`PANE_FACTS_TOTAL_BYTES_MAX`].
    TotalBytesTooLarge { bytes: usize, max: usize },
    /// Adding the batch would exceed [`PANE_FACT_CACHE_MAX`] cached entries.
    CacheFull { max: usize },
}

impl std::fmt::Display for PaneFactLimitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::TooManyAnswers { count, max } => {
                write!(f, "too many pane fact answers ({count}, max {max})")
            }
            Self::PatternTooLong { bytes, max } => {
                write!(f, "pane search pattern too long ({bytes} bytes, max {max})")
            }
            Self::TotalBytesTooLarge { bytes, max } => {
                write!(f, "pane fact answers too large ({bytes} bytes, max {max})")
            }
            Self::CacheFull { max } => write!(f, "pane fact cache full (max {max})"),
        }
    }
}

impl std::error::Error for PaneFactLimitError {}

fn check_fact_total_bytes(next_total: usize) -> Result<(), PaneFactLimitError> {
    if next_total > PANE_FACTS_TOTAL_BYTES_MAX {
        return Err(PaneFactLimitError::TotalBytesTooLarge {
            bytes: next_total,
            max: PANE_FACTS_TOTAL_BYTES_MAX,
        });
    }
    Ok(())
}

pub(super) fn check_fact_batch_bounds(
    answers: &[PaneFactAnswer<'_>],
) -> Result<(), PaneFactLimitError> {
    if answers.len() > PANE_FACT_CACHE_MAX {
        return Err(PaneFactLimitError::TooManyAnswers {
            count: answers.len(),
            max: PANE_FACT_CACHE_MAX,
        });
    }
    let mut batch_bytes = 0usize;
    let mut pattern_bytes_max = 0usize;
    for answer in answers {
        let q_bytes = fact_query_bytes(answer.query);
        pattern_bytes_max = pattern_bytes_max.max(q_bytes);
        batch_bytes = batch_bytes
            .saturating_add(q_bytes)
            .saturating_add(fact_value_bytes(answer.value));
    }
    if pattern_bytes_max > PANE_SEARCH_PATTERN_BYTES_MAX {
        return Err(PaneFactLimitError::PatternTooLong {
            bytes: pattern_bytes_max,
            max: PANE_SEARCH_PATTERN_BYTES_MAX,
        });
    }
    check_fact_total_bytes(batch_bytes)
}

fn validate_fact_push<'a>(
    query: PaneFactQueryRef<'a>,
    entry_bytes: usize,
    sim_count: &mut usize,
    sim_total: &mut usize,
    added: &mut Vec<(PaneFactQueryRef<'a>, usize)>,
) -> Result<(), PaneFactLimitError> {
    if *sim_count >= PANE_FACT_CACHE_MAX {
        return Err(PaneFactLimitError::CacheFull {
            max: PANE_FACT_CACHE_MAX,
        });
    }
    *sim_total = sim_total.saturating_add(entry_bytes);
    *sim_count += 1;
    added.push((query, entry_bytes));
    Ok(())
}

fn validate_host_fact_answers(
    cache: &[(PaneFactQuery, ResolvedFactValue)],
    total_bytes: usize,
    sent_queries: &[PaneFactQuery],
    answers: &[PaneFactAnswer<'_>],
) -> Result<(), PaneFactLimitError> {
    check_fact_batch_bounds(answers)?;
    let mut sim_total = total_bytes;
    let mut sim_count = cache.len();
    let mut existing_bytes: Vec<usize> = cache
        .iter()
        .map(|(q, v)| fact_query_bytes(q.as_ref()).saturating_add(fact_value_bytes(v.as_answer())))
        .collect();
    let mut added: Vec<(PaneFactQueryRef<'_>, usize)> = Vec::new();
    for answer in answers {
        let entry_bytes =
            fact_query_bytes(answer.query).saturating_add(fact_value_bytes(answer.value));
        if let Some(pos) = cache
            .iter()
            .position(|(existing, _)| existing.as_ref() == answer.query)
        {
            sim_total = sim_total
                .saturating_sub(existing_bytes[pos])
                .saturating_add(entry_bytes);
            existing_bytes[pos] = entry_bytes;
        } else if let Some(pos) = added.iter().position(|&(q, _)| q == answer.query) {
            sim_total = sim_total
                .saturating_sub(added[pos].1)
                .saturating_add(entry_bytes);
            added[pos].1 = entry_bytes;
        } else {
            validate_fact_push(
                answer.query,
                entry_bytes,
                &mut sim_count,
                &mut sim_total,
                &mut added,
            )?;
        }
    }
    for sent in sent_queries {
        let sent_ref = sent.as_ref();
        if cache.iter().any(|(existing, _)| existing == sent)
            || added.iter().any(|&(q, _)| q == sent_ref)
        {
            continue;
        }
        let q_bytes = fact_query_bytes(sent_ref);
        validate_fact_push(
            sent_ref,
            q_bytes,
            &mut sim_count,
            &mut sim_total,
            &mut added,
        )?;
    }
    check_fact_total_bytes(sim_total)
}

pub(super) fn merge_host_fact_answers(
    cache: &mut Vec<(PaneFactQuery, ResolvedFactValue)>,
    total_bytes: &mut usize,
    sent_queries: &[PaneFactQuery],
    answers: &[PaneFactAnswer<'_>],
) -> Result<(), Vec<u8>> {
    validate_host_fact_answers(cache, *total_bytes, sent_queries, answers)
        .map_err(|err| err.to_string().into_bytes())?;
    for answer in answers {
        let entry_bytes =
            fact_query_bytes(answer.query).saturating_add(fact_value_bytes(answer.value));
        if let Some(pos) = cache
            .iter()
            .position(|(existing, _)| existing.as_ref() == answer.query)
        {
            let old_bytes = fact_query_bytes(cache[pos].0.as_ref())
                .saturating_add(fact_value_bytes(cache[pos].1.as_answer()));
            *total_bytes = total_bytes
                .saturating_sub(old_bytes)
                .saturating_add(entry_bytes);
            cache[pos].1 = ResolvedFactValue::from_answer(answer.value);
        } else {
            *total_bytes = total_bytes.saturating_add(entry_bytes);
            cache.push((
                answer.query.to_owned(),
                ResolvedFactValue::from_answer(answer.value),
            ));
        }
    }
    for sent in sent_queries {
        if cache.iter().any(|(existing, _)| existing == sent) {
            continue;
        }
        *total_bytes = total_bytes.saturating_add(fact_query_bytes(sent.as_ref()));
        cache.push((sent.clone(), ResolvedFactValue::Missing));
    }
    assert!(
        cache.len() <= PANE_FACT_CACHE_MAX,
        "validated fact cache count {} exceeds {PANE_FACT_CACHE_MAX}",
        cache.len()
    );
    assert!(
        *total_bytes <= PANE_FACTS_TOTAL_BYTES_MAX,
        "validated fact total bytes {} exceeds {PANE_FACTS_TOTAL_BYTES_MAX}",
        *total_bytes
    );
    Ok(())
}
