use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::VecDeque,
    fmt,
    mem::{self, MaybeUninit},
    panic::{self, AssertUnwindSafe},
    thread,
};

use multiplexer_engine::{
    AlternateScreen, ClientKind, ClientTheme, ClientViewBuffer, ClientViewError, CompletionOutcome,
    Difference, DisplayPanesView, Engine, EngineStartup, ExpandError, HostInfo, Input,
    JobOutputMode, KeyFormatContext, OUTPUT_REQUESTS_TOTAL_MAX, Output, PaneExitStatus, PaneFact,
    PaneFactAnswer, PaneShellMark, PromptViewBuffer, Reply, Request, RequestId, RequestKind,
    StatusDrawBuffer, StyleScratch, SwitchViewBuffer, TreeViewBuffer,
};
use multiplexer_state::{
    ClientId, Limits, LinkAlertFlags, PaneId, SessionId, WindowId, keys::Repeat,
};

use crate::{
    abi::{
        self, ByteOut, DecodedFormatTarget, IN_FLIGHT_MAX, MuxClientInfo, MuxFixes,
        MuxOutputCounters, MuxPaneRect, MuxReply, MuxRequest, MuxRequestHeadroom, MuxSessionLink,
        MuxWindowInfo, PENDING_FIXES_MAX, PENDING_REPLIES_MAX, PENDING_REQUESTS_MAX,
        PENDING_REQUESTS_QUEUE_MAX, SliceOut,
    },
    mode_abi::{
        self, MuxClientDetails, MuxControlPaneOutput, MuxPaneClockSettings, MuxPaneCopySettings,
        MuxPaneFacts, MuxPaneMode, MuxPromptView, MuxSessionInfo, MuxSwitchView, MuxSwitchViewRow,
        MuxTreePreviewSlot, MuxTreeView, MuxTreeViewRow, PaneCopyBytesField,
    },
    raw::FactAnswerScratch,
    status::{Code, Failure, Outcome},
    view_abi::{
        self, MuxClientView, MuxViewDisplayPaneEntry, MuxViewDisplayPanes, MuxViewMenu,
        MuxViewMenuRow, MuxViewPane, MuxViewPaneStatus, MuxViewPopup, MuxViewRange, MuxViewRun,
        MuxViewSpan, MuxViewStatusLine,
    },
};

const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<MuxEngine>();
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExpectedCompletionKind {
    StartPane,
    RunJobOnExit,
    RunJobStream,
    ReadFile,
    WriteFile,
    GlobPaths,
    CopyModeAction,
    CapturePane,
    ClearPaneHistory,
    OpenPanePipe,
    TrimPaneHistory,
    FeedPaneInput,
    QueryPaneFacts,
    OpenPopup,
    CreateTempFile,
    LookupAccount,
    LookupAccountNames,
    QueryTerminals,
    QueryJobs,
    CheckExecutable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Health {
    Live,
    Panicked,
}

#[derive(Default)]
struct PendingDifferences {
    items: Vec<Difference>,
    dropped: u32,
}

impl PendingDifferences {
    fn push(&mut self, difference: Difference) {
        if self.items.len() < PENDING_FIXES_MAX {
            self.items.push(difference);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    fn extend(&mut self, differences: &[Difference]) {
        for &difference in differences {
            self.push(difference);
        }
    }

    fn clear(&mut self) {
        self.items.clear();
        self.dropped = 0;
    }
}

/// Opaque C handle to a tmux multiplexer engine instance.
///
/// Create one with [`mux_engine_create`] or [`mux_engine_create_with_startup`]
/// and release it with [`mux_engine_free`]. The handle owns the multiplexer
/// state, queued requests and replies, recorded error text and one reusable
/// buffer per view kind (client, prompt, tree and switch).
///
/// `MuxEngine` is `Send` and not `Sync`. Calls on one handle must never
/// overlap, and moving a handle between threads requires external
/// synchronization between every two calls, including `*const` reads. A caught
/// panic poisons the handle so later calls return `-2` (`MUX_PANIC`) except
/// [`mux_last_error`] and [`mux_engine_free`].
///
/// [`mux_engine_create`]: crate::mux_engine_create
/// [`mux_engine_create_with_startup`]: crate::mux_engine_create_with_startup
/// [`mux_engine_free`]: crate::mux_engine_free
/// [`mux_last_error`]: crate::mux_last_error
pub struct MuxEngine {
    engine: Engine,
    output: Output,
    view: ClientViewBuffer,
    view_valid: bool,
    last_view_missing_facts: Vec<u8>,
    has_view_missing_facts: bool,
    prompt_view: PromptViewBuffer,
    prompt_view_valid: bool,
    tree_view: TreeViewBuffer,
    tree_view_valid: bool,
    last_tree_view_missing_facts: Vec<u8>,
    has_tree_view_missing_facts: bool,
    switch_view: SwitchViewBuffer,
    switch_view_valid: bool,
    style_scratch: RefCell<StyleScratch>,
    fact_answers: FactAnswerScratch,
    requests: VecDeque<Request>,
    replies: VecDeque<Reply>,
    in_flight: Vec<(RequestId, ExpectedCompletionKind)>,
    differences: RefCell<PendingDifferences>,
    dropped_requests: u64,
    dropped_replies: u64,
    dropped_differences: u64,
    reserved_replies: usize,
    reply_limit: usize,
    request_burst: usize,
    request_limit: usize,
    health: Cell<Health>,
    last_error: Cell<Option<Vec<u8>>>,
    #[cfg(test)]
    panic_on_next_submit: Cell<bool>,
}

impl fmt::Debug for MuxEngine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MuxEngine")
            .field("health", &self.health.get())
            .field("requests", &self.requests.len())
            .field("replies", &self.replies.len())
            .field("in_flight", &self.in_flight.len())
            .field("reserved_replies", &self.reserved_replies)
            .finish_non_exhaustive()
    }
}

impl MuxEngine {
    #[cfg(test)]
    pub(crate) fn create(limits: Limits) -> Result<Self, Failure> {
        Self::create_with_startup(limits, &EngineStartup::default(), None)
    }

    pub(crate) fn create_with_startup(
        limits: Limits,
        startup: &EngineStartup,
        host_info: Option<HostInfo>,
    ) -> Result<Self, Failure> {
        let mut engine = Engine::try_new_with_startup(limits, startup)?;
        if let Some(info) = host_info {
            engine.set_host_info(info);
        }
        let reply_limit = limits.queue_depth as usize;
        let request_burst = (limits.panes as usize) + (limits.panes_per_window as usize) + 1;
        let request_limit = request_burst * 2;
        assert!(reply_limit >= 1, "reply_limit must be at least 1");
        assert!(
            reply_limit <= PENDING_REPLIES_MAX,
            "reply_limit {reply_limit} exceeds {PENDING_REPLIES_MAX}"
        );
        assert!(
            request_limit >= request_burst,
            "request_limit {request_limit} below burst {request_burst}"
        );
        assert!(
            request_limit <= PENDING_REQUESTS_MAX,
            "request_limit {request_limit} exceeds {PENDING_REQUESTS_MAX}"
        );
        let request_queue_max = (request_limit - request_burst) + OUTPUT_REQUESTS_TOTAL_MAX;
        assert!(
            request_queue_max <= PENDING_REQUESTS_QUEUE_MAX,
            "request_queue_max {request_queue_max} exceeds {PENDING_REQUESTS_QUEUE_MAX}"
        );
        Ok(Self {
            engine,
            output: Output::new(),
            view: ClientViewBuffer::new(),
            view_valid: false,
            last_view_missing_facts: Vec::new(),
            has_view_missing_facts: false,
            prompt_view: PromptViewBuffer::new(),
            prompt_view_valid: false,
            tree_view: TreeViewBuffer::new(),
            tree_view_valid: false,
            last_tree_view_missing_facts: Vec::new(),
            has_tree_view_missing_facts: false,
            switch_view: SwitchViewBuffer::new(),
            switch_view_valid: false,
            style_scratch: RefCell::new(StyleScratch::new()),
            fact_answers: FactAnswerScratch::new(),
            requests: VecDeque::with_capacity(request_limit),
            replies: VecDeque::with_capacity(reply_limit),
            in_flight: Vec::with_capacity(IN_FLIGHT_MAX),
            differences: RefCell::new(PendingDifferences::default()),
            dropped_requests: 0,
            dropped_replies: 0,
            dropped_differences: 0,
            reserved_replies: 0,
            reply_limit,
            request_burst,
            request_limit,
            health: Cell::new(Health::Live),
            last_error: Cell::new(None),
            #[cfg(test)]
            panic_on_next_submit: Cell::new(false),
        })
    }

    #[cfg(test)]
    pub(crate) fn arm_test_panic(&self) {
        self.panic_on_next_submit.set(true);
    }

    pub(crate) fn with_fact_answers<R>(
        &mut self,
        f: impl FnOnce(&mut Self, &mut FactAnswerScratch) -> R,
    ) -> R {
        let mut scratch = mem::replace(&mut self.fact_answers, FactAnswerScratch::new());
        let result = f(self, &mut scratch);
        self.fact_answers = scratch;
        result
    }

    pub(crate) fn enter(
        engine: Option<&Self>,
        call: impl FnOnce(&Self) -> Result<Outcome, Failure>,
    ) -> i32 {
        let Some(engine) = engine else {
            return Code::BadArgument.status();
        };
        if let Err(stopped) = engine.alive() {
            return stopped.status();
        }
        let result = panic::catch_unwind(AssertUnwindSafe(|| call(engine)));
        engine.settle(result)
    }

    pub(crate) fn enter_mut(
        engine: Option<&mut Self>,
        call: impl FnOnce(&mut Self) -> Result<Outcome, Failure>,
    ) -> i32 {
        let Some(engine) = engine else {
            return Code::BadArgument.status();
        };
        if let Err(stopped) = engine.alive() {
            return stopped.status();
        }
        let result = panic::catch_unwind(AssertUnwindSafe(|| call(&mut *engine)));
        engine.settle(result)
    }

    pub(crate) fn set_host_info(&mut self, info: HostInfo) -> Outcome {
        self.engine.set_host_info(info);
        Outcome::Done
    }

    pub(crate) const fn begin_startup_config(&mut self) -> Outcome {
        self.engine.begin_startup_config();
        Outcome::Done
    }

    pub(crate) fn finish_startup_config(&mut self) -> Result<Outcome, Failure> {
        if self.replies.len() >= self.reply_limit {
            return Err(Failure::too_large(format!(
                "pending replies reached limit {}",
                self.reply_limit
            )));
        }
        if self.requests.len() + self.request_burst > self.request_limit {
            return Err(Failure::too_large(format!(
                "pending requests reached limit {}",
                self.request_limit
            )));
        }
        self.engine.finish_startup_config(&mut self.output);
        self.drain_output();
        Ok(Outcome::Done)
    }

    pub(crate) fn last_error(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        let stored = self.last_error.take();
        let result = match stored.as_deref() {
            Some(bytes) => into.fill_bytes(bytes).map(|()| Outcome::Done),
            None => Ok(Outcome::Absent),
        };
        self.last_error.set(stored);
        result
    }

    pub(crate) fn take_fixes(
        &mut self,
        out: &mut MaybeUninit<MuxFixes>,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let pending = self.differences.get_mut();
        let count = into.fill_differences(&pending.items)?;
        let dropped = pending.dropped;
        out.write(MuxFixes { count, dropped });
        pending.clear();
        Ok(Outcome::Done)
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.health.get() == Health::Live
    }

    pub(crate) fn invalidate_client_view(&mut self) {
        self.view.clear();
        self.view_valid = false;
        self.last_view_missing_facts.clear();
        self.has_view_missing_facts = false;
    }

    pub(crate) fn invalidate_tree_view(&mut self) {
        self.tree_view.clear();
        self.tree_view_valid = false;
        self.last_tree_view_missing_facts.clear();
        self.has_tree_view_missing_facts = false;
    }

    pub(crate) fn invalidate_prompt_view(&mut self) {
        self.prompt_view.clear();
        self.prompt_view_valid = false;
    }

    pub(crate) fn invalidate_switch_view(&mut self) {
        self.switch_view.clear();
        self.switch_view_valid = false;
    }

    pub(crate) fn read_output_counters(&self, out: &mut MaybeUninit<MuxOutputCounters>) -> Outcome {
        out.write(MuxOutputCounters {
            dropped_requests: self.dropped_requests,
            dropped_replies: self.dropped_replies,
            dropped_differences: self.dropped_differences,
        });
        Outcome::Done
    }

    pub(crate) fn read_request_headroom(
        &self,
        out: &mut MaybeUninit<MuxRequestHeadroom>,
    ) -> Outcome {
        let pending = u32::try_from(self.requests.len()).unwrap_or(u32::MAX);
        let limit = u32::try_from(self.request_limit).unwrap_or(u32::MAX);
        let needed_room = u32::try_from(self.request_burst).unwrap_or(u32::MAX);
        let free_room = limit.saturating_sub(pending);
        out.write(MuxRequestHeadroom {
            free_room,
            needed_room,
            limit,
            pending,
        });
        Outcome::Done
    }

    pub(crate) fn in_flight_kind(&self, request_id: u64) -> Option<ExpectedCompletionKind> {
        self.in_flight
            .iter()
            .find(|&&(candidate, _)| candidate.raw() == request_id)
            .map(|&(_, kind)| kind)
    }

    pub(crate) fn has_in_flight_for(
        &self,
        request_id: u64,
        expected: Option<ExpectedCompletionKind>,
    ) -> bool {
        self.in_flight.iter().any(|&(candidate, kind)| {
            candidate.raw() == request_id && expected.is_none_or(|wanted| wanted == kind)
        })
    }

    pub(crate) fn submit_input(
        &mut self,
        now_ms: u64,
        input: Input<'_>,
    ) -> Result<Outcome, Failure> {
        #[cfg(test)]
        assert!(
            !self.panic_on_next_submit.replace(false),
            "forced boundary panic"
        );
        let reserves_reply = classify_input(&input);
        let reply_full = if reserves_reply {
            self.replies.len().max(self.reserved_replies) >= self.reply_limit
        } else {
            self.replies.len() >= self.reply_limit
        };
        if reply_full {
            return Err(Failure::too_large(format!(
                "pending replies reached limit {}",
                self.reply_limit
            )));
        }
        if self.requests.len() + self.request_burst > self.request_limit {
            return Err(Failure::too_large(format!(
                "pending requests reached limit {}",
                self.request_limit
            )));
        }
        if reserves_reply {
            self.reserved_replies += 1;
        }
        self.engine.submit(now_ms, input, &mut self.output);
        self.drain_output();
        Ok(Outcome::Done)
    }

    pub(crate) fn submit_job_output(
        &mut self,
        now_ms: u64,
        request_id: u64,
        data: &[u8],
    ) -> Result<Outcome, Failure> {
        let Some(&(request, kind)) = self
            .in_flight
            .iter()
            .find(|&&(candidate, _)| candidate.raw() == request_id)
        else {
            return Ok(Outcome::Absent);
        };
        match kind {
            ExpectedCompletionKind::RunJobStream => {
                self.submit_input(now_ms, Input::JobOutput { request, data })
            }
            ExpectedCompletionKind::RunJobOnExit => Err(Failure::argument(
                "mux_submit_job_output requires a streaming job".to_owned(),
            )),
            _ => Ok(Outcome::Absent),
        }
    }

    pub(crate) fn complete_pane_facts(
        &mut self,
        now_ms: u64,
        request_id: u64,
        answers: &[PaneFactAnswer<'_>],
    ) -> Result<Outcome, Failure> {
        let expected = Some(ExpectedCompletionKind::QueryPaneFacts);
        let Some(&(request, _)) = self
            .in_flight
            .iter()
            .find(|&&(candidate, kind)| candidate.raw() == request_id && expected == Some(kind))
        else {
            return Ok(Outcome::Absent);
        };
        if let Err(err) = self.engine.check_pane_fact_answers_fit(request, answers) {
            return Err(Failure::too_large(err.to_string()));
        }
        self.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::PaneFacts { answers },
        )
    }

    pub(crate) fn complete(
        &mut self,
        now_ms: u64,
        request_id: u64,
        expected: Option<ExpectedCompletionKind>,
        outcome: CompletionOutcome<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(position) = self.in_flight.iter().position(|&(candidate, kind)| {
            candidate.raw() == request_id && expected.is_none_or(|wanted| wanted == kind)
        }) else {
            return Ok(Outcome::Absent);
        };
        if self.requests.len() + self.request_burst > self.request_limit {
            return Err(Failure::too_large(format!(
                "pending requests reached limit {}",
                self.request_limit
            )));
        }
        let (request, _) = self.in_flight.swap_remove(position);
        let input = Input::Completion { request, outcome };
        let _ = classify_input(&input);
        self.engine.submit(now_ms, input, &mut self.output);
        self.drain_output();
        Ok(Outcome::Done)
    }

    pub(crate) fn next_request(
        &mut self,
        out: &mut MaybeUninit<MuxRequest>,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(front) = self.requests.front() else {
            return Ok(Outcome::Absent);
        };
        let header = abi::encode_request(front, into)?;
        out.write(header);
        let popped = self
            .requests
            .pop_front()
            .expect("front request exists after front check");
        if let Some(target_id) = cancelled_job_in_flight(&popped.kind) {
            self.in_flight.retain(|&(id, kind)| {
                !(id == target_id
                    && matches!(
                        kind,
                        ExpectedCompletionKind::RunJobOnExit | ExpectedCompletionKind::RunJobStream
                    ))
            });
        } else if let Some((target_id, target_kind)) = cancelled_in_flight(&popped.kind) {
            self.in_flight
                .retain(|&(id, kind)| !(id == target_id && kind == target_kind));
        }
        if let Some(expected) = expected_completion_kind(&popped.kind) {
            assert!(
                self.in_flight.len() < IN_FLIGHT_MAX,
                "in-flight requests {} reached limit {IN_FLIGHT_MAX}",
                self.in_flight.len()
            );
            self.in_flight.push((popped.id, expected));
        }
        Ok(Outcome::Done)
    }

    pub(crate) fn next_reply(
        &mut self,
        out: &mut MaybeUninit<MuxReply>,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(front) = self.replies.front() else {
            return Ok(Outcome::Absent);
        };
        let header = abi::encode_reply(front, into)?;
        out.write(header);
        let _popped = self.replies.pop_front();
        self.reserved_replies = self.reserved_replies.saturating_sub(1);
        Ok(Outcome::Done)
    }

    pub(crate) fn deadline(&self) -> Option<u64> {
        self.engine.deadline()
    }

    pub(crate) fn read_sessions(&self, into: SliceOut<'_, u32>) -> Result<Outcome, Failure> {
        let mut sessions = Vec::new();
        self.engine.state().collect_sessions(&mut sessions);
        let ids: Vec<u32> = sessions.into_iter().map(SessionId::raw).collect();
        into.fill_slice(&ids)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_windows(&self, into: SliceOut<'_, u32>) -> Result<Outcome, Failure> {
        let mut windows = Vec::new();
        self.engine.state().collect_windows(&mut windows);
        windows.sort_unstable();
        let ids: Vec<u32> = windows.into_iter().map(WindowId::raw).collect();
        into.fill_slice(&ids)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_panes(&self, into: SliceOut<'_, u32>) -> Result<Outcome, Failure> {
        let mut pane_windows = Vec::new();
        self.engine.state().collect_pane_windows(&mut pane_windows);
        let mut ids: Vec<u32> = pane_windows
            .into_iter()
            .map(|(pane, _)| pane.raw())
            .collect();
        ids.sort_unstable();
        into.fill_slice(&ids)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_clients(&self, into: SliceOut<'_, u32>) -> Result<Outcome, Failure> {
        let mut clients = Vec::new();
        self.engine.state().collect_clients(&mut clients);
        let ids: Vec<u32> = clients.into_iter().map(ClientId::raw).collect();
        into.fill_slice(&ids)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_session_links(
        &self,
        session_id: u32,
        into: SliceOut<'_, MuxSessionLink>,
    ) -> Result<Outcome, Failure> {
        let state = self.engine.state();
        let sid = SessionId::new(session_id);
        if state.session(sid).is_none() {
            return Ok(Outcome::Absent);
        }
        let mut links = Vec::new();
        state.collect_session_links(sid, &mut links);
        let alerts = self.engine.alerts();
        let encoded: Vec<MuxSessionLink> = links
            .into_iter()
            .map(|link| {
                let state_flags = state
                    .link_alert_flags(sid, link.index)
                    .unwrap_or(LinkAlertFlags::NONE);
                let alert_flags = alerts.window_alert_flags(sid, link.index);
                MuxSessionLink {
                    index: link.index,
                    window_id: link.window.raw(),
                    flags: abi::encode_link_flags(state_flags, alert_flags),
                }
            })
            .collect();
        into.fill_slice(&encoded)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_window_info(
        &self,
        window_id: u32,
        out: &mut MaybeUninit<MuxWindowInfo>,
    ) -> Outcome {
        let Some(window) = self.engine.state().window(WindowId::new(window_id)) else {
            return Outcome::Absent;
        };
        out.write(MuxWindowInfo {
            id: window.id.raw(),
            width: window.width,
            height: window.height,
            active_pane_id: window.active_pane.raw(),
            pane_count: window.pane_count,
        });
        Outcome::Done
    }

    pub(crate) fn read_window_panes(
        &self,
        window_id: u32,
        into: SliceOut<'_, MuxPaneRect>,
    ) -> Result<Outcome, Failure> {
        let state = self.engine.state();
        let wid = WindowId::new(window_id);
        let Some(window) = state.window(wid) else {
            return Ok(Outcome::Absent);
        };
        let mut panes = Vec::new();
        state.collect_window_panes(wid, &mut panes);
        let mut rects = Vec::with_capacity(panes.len());
        for pid in panes {
            let detail = state.pane_detail(pid).expect("window pane exists in state");
            rects.push(abi::encode_pane_rect(detail, window.active_pane));
        }
        into.fill_slice(&rects)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_client_info(
        &self,
        client_id: u32,
        out: &mut MaybeUninit<MuxClientInfo>,
    ) -> Outcome {
        let state = self.engine.state();
        let Some(client) = state.client(ClientId::new(client_id)) else {
            return Outcome::Absent;
        };
        let (has_session, session_id, has_window, current_window_id, current_window_index) =
            match client.session {
                Some(sid) => {
                    let window_pair = state
                        .session(sid)
                        .and_then(|sess| state.window_link(sid, sess.current_window_index));
                    match window_pair {
                        Some(link) => (1, sid.raw(), 1, link.window.raw(), link.index),
                        None => (1, sid.raw(), 0, 0, 0),
                    }
                }
                None => (0, 0, 0, 0, 0),
            };
        out.write(MuxClientInfo {
            id: client.id.raw(),
            has_session,
            session_id,
            has_window,
            current_window_id,
            current_window_index,
        });
        Outcome::Done
    }

    pub(crate) fn expand_format(
        &self,
        now_ms: u64,
        target: Option<&DecodedFormatTarget<'_>>,
        format: &[u8],
        facts: &[PaneFactAnswer<'_>],
        mut into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let base_target = abi::build_format_target(self.engine.state(), target);
        let mut key_string = Vec::new();
        let mut key_prefix = Vec::new();
        let fmt_target = if let Some(key_code) = target.and_then(|t| t.key) {
            let table = target.and_then(|t| t.key_table).unwrap_or(b"prefix");
            let _ = key_code.format_into(&mut key_string);
            let binding = self.engine.keys().binding(table, key_code);
            if self
                .engine
                .expand_format_with_facts(now_ms, b"#{prefix}", base_target, &[], &mut key_prefix)
                .is_err()
                || key_prefix == b"None"
            {
                key_prefix.clear();
            }
            let repeat = binding.as_ref().is_some_and(|b| b.repeat == Repeat::Yes);
            let key_ctx = KeyFormatContext {
                notes_only: 0,
                has_repeat: repeat,
                key_string_width: u32::try_from(key_string.len()).unwrap_or(u32::MAX),
                key_table_width: u32::try_from(table.len()).unwrap_or(u32::MAX),
                repeat,
                note: binding.as_ref().and_then(|b| b.note).unwrap_or(b""),
                prefix: &key_prefix,
                table,
                key_string: &key_string,
                command: binding.as_ref().map_or(b"", |b| b.command),
            };
            base_target
                .with_key(Some(key_ctx))
                .with_key_table(Some(table))
        } else {
            base_target
        };
        let mut expanded = Vec::new();
        match self
            .engine
            .expand_format_with_facts(now_ms, format, fmt_target, facts, &mut expanded)
        {
            Ok(fixes) => {
                into.check_fit(expanded.len())?;
                if !fixes.is_empty() {
                    self.differences.borrow_mut().extend(&fixes);
                }
                into.write_checked(&expanded);
                Ok(Outcome::Done)
            }
            Err(ExpandError::NeedFacts(queries)) => {
                let encoded = abi::encode_fact_queries_bytes(&queries, true)?;
                into.check_fit(encoded.len())?;
                into.write_checked(&encoded);
                Ok(Outcome::NeedFacts)
            }
            Err(err) => Err(Failure::from(err)),
        }
    }

    pub(crate) fn build_client_view(
        &mut self,
        now_ms: u64,
        client_id: u32,
        out: &mut MaybeUninit<MuxClientView>,
    ) -> Result<Outcome, Failure> {
        self.build_client_view_with_facts(now_ms, client_id, &[], out, None)
    }

    pub(crate) fn build_client_view_with_facts(
        &mut self,
        now_ms: u64,
        client_id: u32,
        facts: &[PaneFactAnswer<'_>],
        out: &mut MaybeUninit<MuxClientView>,
        missing: Option<ByteOut<'_>>,
    ) -> Result<Outcome, Failure> {
        self.invalidate_client_view();
        if self.requests.len() + self.request_burst > self.request_limit {
            return Err(Failure::too_large(format!(
                "pending requests reached limit {}",
                self.request_limit
            )));
        }
        self.output.clear();
        match self.engine.build_client_view_with_output_and_facts(
            ClientId::new(client_id),
            now_ms,
            facts,
            &mut self.view,
            &mut self.output,
        ) {
            Ok(()) => {
                self.drain_output();
                match view_abi::encode_client_view(&self.view) {
                    Ok(encoded) => {
                        self.view_valid = true;
                        out.write(encoded);
                        if let Some(into) = missing {
                            into.len.write(0);
                        }
                        Ok(Outcome::Done)
                    }
                    Err(err) => {
                        self.invalidate_client_view();
                        Err(err)
                    }
                }
            }
            Err(ClientViewError::ClientNotFound(_)) => {
                self.output.clear();
                self.invalidate_client_view();
                Ok(Outcome::Absent)
            }
            Err(ClientViewError::Expand(ExpandError::NeedFacts(queries))) => {
                self.output.clear();
                self.invalidate_client_view();
                let encoded = abi::encode_fact_queries_bytes(&queries, true)?;
                self.last_view_missing_facts = encoded;
                self.has_view_missing_facts = true;
                if let Some(mut into) = missing {
                    into.check_fit(self.last_view_missing_facts.len())?;
                    into.write_checked(&self.last_view_missing_facts);
                    Ok(Outcome::NeedFacts)
                } else {
                    Err(Failure::from(ExpandError::NeedFacts(queries)))
                }
            }
            Err(err) => {
                self.output.clear();
                self.invalidate_client_view();
                Err(Failure::from(err))
            }
        }
    }

    pub(crate) fn view_missing_facts(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.has_view_missing_facts {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(&self.last_view_missing_facts)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_panes(&self, into: SliceOut<'_, MuxViewPane>) -> Result<Outcome, Failure> {
        if !self.view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_from_iter(self.view.panes().iter().map(view_abi::encode_view_pane))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_runs(&self, into: SliceOut<'_, MuxViewRun>) -> Result<Outcome, Failure> {
        if !self.view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_from_iter(
            self.view
                .window_view()
                .runs()
                .iter()
                .map(view_abi::encode_view_run),
        )?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_status_line_info(
        &self,
        line_index: u32,
        out: &mut MaybeUninit<MuxViewStatusLine>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.status_draw(line_index) else {
            return Ok(Outcome::Absent);
        };
        let encoded = view_abi::encode_status_line_info(draw)?;
        out.write(encoded);
        Ok(Outcome::Done)
    }

    pub(crate) fn view_status_line_spans(
        &self,
        line_index: u32,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.status_draw(line_index) else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(draw, into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_status_line_ranges(
        &self,
        line_index: u32,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.status_draw(line_index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(draw.ranges().iter().map(view_abi::encode_view_range))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_status_line_text(
        &self,
        line_index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.status_draw(line_index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_status_line_links(
        &self,
        line_index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.status_draw(line_index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_pane_status_lines(
        &self,
        into: SliceOut<'_, MuxViewPaneStatus>,
    ) -> Result<Outcome, Failure> {
        if !self.view_valid {
            return Ok(Outcome::Absent);
        }
        view_abi::fill_pane_status_lines(self.view.pane_status_lines(), into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_pane_status_spans(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.pane_status_draw(index) else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(draw, into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_pane_status_ranges(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.pane_status_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(draw.ranges().iter().map(view_abi::encode_view_range))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_pane_status_text(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.pane_status_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_pane_status_links(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.pane_status_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_override_spans(
        &self,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        if !self.view_valid {
            return Ok(Outcome::Absent);
        }
        view_abi::fill_draw_spans(self.view.override_draw(), into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_override_ranges(
        &self,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        if !self.view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_from_iter(
            self.view
                .override_draw()
                .ranges()
                .iter()
                .map(view_abi::encode_view_range),
        )?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_override_text(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_draw_text(self.view.override_draw())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_override_links(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_draw_links(self.view.override_draw())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_override_raw_text(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(self.view.override_text())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_info(
        &self,
        out: &mut MaybeUninit<MuxViewMenu>,
    ) -> Result<Outcome, Failure> {
        let Some(menu) = self.menu_overlay() else {
            return Ok(Outcome::Absent);
        };
        let encoded = view_abi::encode_view_menu(menu)?;
        out.write(encoded);
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_title_spans(
        &self,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(menu) = self.menu_overlay() else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(menu.title(), into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_title_ranges(
        &self,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(menu) = self.menu_overlay() else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(
            menu.title()
                .ranges()
                .iter()
                .map(view_abi::encode_view_range),
        )?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_title_text(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        let Some(menu) = self.menu_overlay() else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(menu.title())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_title_links(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        let Some(menu) = self.menu_overlay() else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(menu.title())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_rows(
        &self,
        into: SliceOut<'_, MuxViewMenuRow>,
    ) -> Result<Outcome, Failure> {
        let Some(menu) = self.menu_overlay() else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_view_menu_rows(menu.rows(), into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_row_spans(
        &self,
        row_index: u32,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.menu_row_draw(row_index) else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(draw, into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_row_ranges(
        &self,
        row_index: u32,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.menu_row_draw(row_index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(draw.ranges().iter().map(view_abi::encode_view_range))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_row_text(
        &self,
        row_index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.menu_row_draw(row_index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_menu_row_links(
        &self,
        row_index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.menu_row_draw(row_index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(draw)?;
        Ok(Outcome::Done)
    }

    fn menu_overlay(&self) -> Option<&multiplexer_engine::MenuOverlay> {
        if !self.view_valid {
            return None;
        }
        self.view.menu()
    }

    pub(crate) fn view_popup_info(
        &self,
        out: &mut MaybeUninit<MuxViewPopup>,
    ) -> Result<Outcome, Failure> {
        let Some(popup) = self.popup_overlay() else {
            return Ok(Outcome::Absent);
        };
        let encoded = view_abi::encode_view_popup(popup)?;
        out.write(encoded);
        Ok(Outcome::Done)
    }

    pub(crate) fn view_popup_title_spans(
        &self,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(popup) = self.popup_overlay() else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(popup.title(), into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_popup_title_ranges(
        &self,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(popup) = self.popup_overlay() else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(
            popup
                .title()
                .ranges()
                .iter()
                .map(view_abi::encode_view_range),
        )?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_popup_title_text(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        let Some(popup) = self.popup_overlay() else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(popup.title())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_popup_title_links(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        let Some(popup) = self.popup_overlay() else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(popup.title())?;
        Ok(Outcome::Done)
    }

    fn popup_overlay(&self) -> Option<&multiplexer_engine::PopupOverlay> {
        if !self.view_valid {
            return None;
        }
        self.view.popup()
    }

    fn display_panes_overlay(&self) -> Option<&DisplayPanesView> {
        if !self.view_valid {
            return None;
        }
        self.view.display_panes()
    }

    pub(crate) fn view_display_panes_info(
        &self,
        out: &mut MaybeUninit<MuxViewDisplayPanes>,
    ) -> Result<Outcome, Failure> {
        let Some(dp) = self.display_panes_overlay() else {
            return Ok(Outcome::Absent);
        };
        out.write(view_abi::encode_display_panes(dp)?);
        Ok(Outcome::Done)
    }

    pub(crate) fn view_display_panes_entries(
        &self,
        into: SliceOut<'_, MuxViewDisplayPaneEntry>,
    ) -> Result<Outcome, Failure> {
        let Some(dp) = self.display_panes_overlay() else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_display_pane_entries(dp.entries(), into)?;
        Ok(Outcome::Done)
    }

    fn display_pane_format_draw(&self, index: u32) -> Option<&StatusDrawBuffer> {
        let dp = self.display_panes_overlay()?;
        let entry = dp.entries().get(index as usize)?;
        entry.has_format().then(|| entry.format_draw())
    }

    pub(crate) fn view_display_panes_entry_format_spans(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.display_pane_format_draw(index) else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(draw, into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_display_panes_entry_format_ranges(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.display_pane_format_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(draw.ranges().iter().map(view_abi::encode_view_range))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_display_panes_entry_format_text(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.display_pane_format_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn view_display_panes_entry_format_links(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.display_pane_format_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_session_info(
        &self,
        session_id: u32,
        out: &mut MaybeUninit<MuxSessionInfo>,
    ) -> Result<Outcome, Failure> {
        let Some(details) = self.engine.session_details(SessionId::new(session_id)) else {
            return Ok(Outcome::Absent);
        };
        out.write(mode_abi::encode_session_info(&details)?);
        Ok(Outcome::Done)
    }

    pub(crate) fn read_session_name(
        &self,
        session_id: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(details) = self.engine.session_details(SessionId::new(session_id)) else {
            return Ok(Outcome::Absent);
        };
        into.fill_bytes(details.name)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_session_group(
        &self,
        session_id: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(details) = self.engine.session_details(SessionId::new(session_id)) else {
            return Ok(Outcome::Absent);
        };
        let Some(group) = details.group else {
            return Ok(Outcome::Absent);
        };
        into.fill_bytes(group)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_window_name(
        &self,
        window_id: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(name) = self.engine.window_name(WindowId::new(window_id)) else {
            return Ok(Outcome::Absent);
        };
        into.fill_bytes(name)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_client_details(
        &self,
        client_id: u32,
        out: &mut MaybeUninit<MuxClientDetails>,
    ) -> Result<Outcome, Failure> {
        let cid = ClientId::new(client_id);
        let Some(details) = self.engine.client_details(cid) else {
            return Ok(Outcome::Absent);
        };
        let key_table = self.engine.client_key_table(cid);
        let message = self.engine.client_message(cid);
        out.write(mode_abi::encode_client_details(
            &details, key_table, message,
        )?);
        Ok(Outcome::Done)
    }

    pub(crate) fn read_control_pane_output(
        &self,
        client_id: u32,
        pane_id: u32,
        out: &mut MaybeUninit<MuxControlPaneOutput>,
    ) -> Outcome {
        let Some(state) = self
            .engine
            .control_pane_output(ClientId::new(client_id), PaneId::new(pane_id))
        else {
            return Outcome::Absent;
        };
        out.write(mode_abi::encode_control_pane_output(state));
        Outcome::Done
    }

    pub(crate) fn read_client_name(
        &self,
        client_id: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(details) = self.engine.client_details(ClientId::new(client_id)) else {
            return Ok(Outcome::Absent);
        };
        into.fill_bytes(details.name)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_client_tty(
        &self,
        client_id: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(details) = self.engine.client_details(ClientId::new(client_id)) else {
            return Ok(Outcome::Absent);
        };
        into.fill_bytes(details.tty)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_client_key_table(
        &self,
        client_id: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(table) = self.engine.client_key_table(ClientId::new(client_id)) else {
            return Ok(Outcome::Absent);
        };
        into.fill_bytes(table)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_client_message(
        &self,
        client_id: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(msg) = self.engine.client_message(ClientId::new(client_id)) else {
            return Ok(Outcome::Absent);
        };
        into.fill_bytes(msg)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_pane_facts(
        &self,
        pane_id: u32,
        out: &mut MaybeUninit<MuxPaneFacts>,
    ) -> Result<Outcome, Failure> {
        let Some(meta) = self.engine.pane_meta(PaneId::new(pane_id)) else {
            return Ok(Outcome::Absent);
        };
        out.write(mode_abi::encode_pane_facts(meta)?);
        Ok(Outcome::Done)
    }

    pub(crate) fn read_pane_fact_bytes(
        &self,
        pane_id: u32,
        field: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let field = mode_abi::decode_pane_fact_bytes_field(field)?;
        let Some(meta) = self.engine.pane_meta(PaneId::new(pane_id)) else {
            return Ok(Outcome::Absent);
        };
        let Some(bytes) = mode_abi::select_pane_fact_bytes(meta, field) else {
            return Ok(Outcome::Absent);
        };
        into.fill_bytes(bytes)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_pane_start_command(
        &self,
        pane_id: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(meta) = self.engine.pane_meta(PaneId::new(pane_id)) else {
            return Ok(Outcome::Absent);
        };
        into.fill_vec_records(&meta.start_command)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_pane_tabs(
        &self,
        pane_id: u32,
        into: SliceOut<'_, u32>,
    ) -> Result<Outcome, Failure> {
        let Some(meta) = self.engine.pane_meta(PaneId::new(pane_id)) else {
            return Ok(Outcome::Absent);
        };
        let Some(tabs) = meta.tabs.as_deref() else {
            return Ok(Outcome::Absent);
        };
        into.fill_slice(tabs)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn read_pane_mode(
        &self,
        pane_id: u32,
        out: &mut MaybeUninit<MuxPaneMode>,
    ) -> Outcome {
        let Some(info) = self.engine.pane_mode_info(PaneId::new(pane_id)) else {
            return Outcome::Absent;
        };
        out.write(mode_abi::encode_pane_mode_info(info));
        Outcome::Done
    }

    pub(crate) fn read_pane_clock_settings(
        &self,
        now_ms: u64,
        pane_id: u32,
        out: &mut MaybeUninit<MuxPaneClockSettings>,
    ) -> Outcome {
        let mut scratch = self.style_scratch.borrow_mut();
        let Some(settings) = self.engine.pane_clock_settings_with_scratch(
            PaneId::new(pane_id),
            now_ms,
            &mut scratch,
        ) else {
            return Outcome::Absent;
        };
        out.write(mode_abi::encode_pane_clock_settings(settings));
        Outcome::Done
    }

    pub(crate) fn read_pane_copy_settings(
        &self,
        now_ms: u64,
        pane_id: u32,
        out: &mut MaybeUninit<MuxPaneCopySettings>,
    ) -> Result<Outcome, Failure> {
        let mut scratch = self.style_scratch.borrow_mut();
        let Some(view) =
            self.engine
                .pane_copy_view_with_scratch(PaneId::new(pane_id), now_ms, &mut scratch)
        else {
            return Ok(Outcome::Absent);
        };
        out.write(mode_abi::encode_pane_copy_settings(&view)?);
        Ok(Outcome::Done)
    }

    pub(crate) fn read_pane_copy_bytes(
        &self,
        pane_id: u32,
        field: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let field = mode_abi::decode_pane_copy_bytes_field(field)?;
        let pid = PaneId::new(pane_id);
        let Some(settings) = self.engine.pane_copy_settings(pid) else {
            return Ok(Outcome::Absent);
        };
        let bytes = match field {
            PaneCopyBytesField::SearchText => {
                let Some(search) = &settings.search else {
                    return Ok(Outcome::Absent);
                };
                search.text.as_slice()
            }
            PaneCopyBytesField::JumpChar => {
                let Some(jump) = &settings.jump else {
                    return Ok(Outcome::Absent);
                };
                jump.character.as_bytes()
            }
            PaneCopyBytesField::WordSeparators => {
                let Some((separators, _)) = self.engine.pane_copy_option_strings(pid) else {
                    return Ok(Outcome::Absent);
                };
                separators
            }
            PaneCopyBytesField::PositionFormat => {
                let Some((_, fmt)) = self.engine.pane_copy_option_strings(pid) else {
                    return Ok(Outcome::Absent);
                };
                fmt
            }
        };
        into.fill_bytes(bytes)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn build_client_prompt_view(
        &mut self,
        now_ms: u64,
        client_id: u32,
        width: u32,
        out: &mut MaybeUninit<MuxPromptView>,
    ) -> Result<Outcome, Failure> {
        self.invalidate_prompt_view();
        match self.engine.build_client_prompt_view(
            ClientId::new(client_id),
            now_ms,
            width,
            &mut self.prompt_view,
        ) {
            Ok(true) => match mode_abi::encode_prompt_view(&self.prompt_view) {
                Ok(encoded) => {
                    self.prompt_view_valid = true;
                    out.write(encoded);
                    Ok(Outcome::Done)
                }
                Err(err) => {
                    self.invalidate_prompt_view();
                    Err(err)
                }
            },
            Ok(false) | Err(ClientViewError::ClientNotFound(_)) => {
                self.invalidate_prompt_view();
                Ok(Outcome::Absent)
            }
            Err(err) => {
                self.invalidate_prompt_view();
                Err(Failure::from(err))
            }
        }
    }

    pub(crate) fn build_pane_prompt_view(
        &mut self,
        now_ms: u64,
        pane_id: u32,
        width: u32,
        height: u32,
        out: &mut MaybeUninit<MuxPromptView>,
    ) -> Result<Outcome, Failure> {
        self.invalidate_prompt_view();
        match self.engine.build_pane_prompt_view(
            PaneId::new(pane_id),
            now_ms,
            width,
            height,
            &mut self.prompt_view,
        ) {
            Ok(true) => match mode_abi::encode_prompt_view(&self.prompt_view) {
                Ok(encoded) => {
                    self.prompt_view_valid = true;
                    out.write(encoded);
                    Ok(Outcome::Done)
                }
                Err(err) => {
                    self.invalidate_prompt_view();
                    Err(err)
                }
            },
            Ok(false) => {
                self.invalidate_prompt_view();
                Ok(Outcome::Absent)
            }
            Err(err) => {
                self.invalidate_prompt_view();
                Err(Failure::from(err))
            }
        }
    }

    pub(crate) fn prompt_view_label(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.prompt_view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(self.prompt_view.label())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn prompt_view_text(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.prompt_view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(self.prompt_view.text())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn prompt_view_rendered(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.prompt_view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(self.prompt_view.rendered())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn prompt_view_spans(
        &self,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        if !self.prompt_view_valid {
            return Ok(Outcome::Absent);
        }
        view_abi::fill_draw_spans(self.prompt_view.draw(), into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn prompt_view_ranges(
        &self,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        if !self.prompt_view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_from_iter(
            self.prompt_view
                .draw()
                .ranges()
                .iter()
                .map(view_abi::encode_view_range),
        )?;
        Ok(Outcome::Done)
    }

    pub(crate) fn prompt_view_span_text(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.prompt_view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_draw_text(self.prompt_view.draw())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn prompt_view_span_links(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.prompt_view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_draw_links(self.prompt_view.draw())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn build_pane_tree_view(
        &mut self,
        now_ms: u64,
        pane_id: u32,
        width: u32,
        height: u32,
        out: &mut MaybeUninit<MuxTreeView>,
    ) -> Result<Outcome, Failure> {
        self.build_pane_tree_view_with_facts(now_ms, pane_id, width, height, &[], out, None)
    }

    pub(crate) fn build_pane_tree_view_with_facts(
        &mut self,
        now_ms: u64,
        pane_id: u32,
        width: u32,
        height: u32,
        facts: &[PaneFactAnswer<'_>],
        out: &mut MaybeUninit<MuxTreeView>,
        missing: Option<ByteOut<'_>>,
    ) -> Result<Outcome, Failure> {
        self.invalidate_tree_view();
        if self.requests.len() + self.request_burst > self.request_limit {
            return Err(Failure::too_large(format!(
                "pending requests reached limit {}",
                self.request_limit
            )));
        }
        self.output.clear();
        match self.engine.build_pane_tree_view_with_output_and_facts(
            PaneId::new(pane_id),
            now_ms,
            width,
            height,
            facts,
            &mut self.tree_view,
            &mut self.output,
        ) {
            Ok(true) => {
                self.drain_output();
                match mode_abi::encode_tree_view(&self.tree_view) {
                    Ok(encoded) => {
                        self.tree_view_valid = true;
                        out.write(encoded);
                        if let Some(into) = missing {
                            into.len.write(0);
                        }
                        Ok(Outcome::Done)
                    }
                    Err(err) => {
                        self.invalidate_tree_view();
                        Err(err)
                    }
                }
            }
            Ok(false) => {
                self.output.clear();
                self.invalidate_tree_view();
                Ok(Outcome::Absent)
            }
            Err(ClientViewError::Expand(ExpandError::NeedFacts(queries))) => {
                self.output.clear();
                self.invalidate_tree_view();
                let encoded = abi::encode_fact_queries_bytes(&queries, true)?;
                self.last_tree_view_missing_facts = encoded;
                self.has_tree_view_missing_facts = true;
                if let Some(mut into) = missing {
                    into.check_fit(self.last_tree_view_missing_facts.len())?;
                    into.write_checked(&self.last_tree_view_missing_facts);
                    Ok(Outcome::NeedFacts)
                } else {
                    Err(Failure::from(ExpandError::NeedFacts(queries)))
                }
            }
            Err(err) => {
                self.output.clear();
                self.invalidate_tree_view();
                Err(Failure::from(err))
            }
        }
    }

    pub(crate) fn tree_view_missing_facts(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.has_tree_view_missing_facts {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(&self.last_tree_view_missing_facts)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_rows(
        &self,
        into: SliceOut<'_, MuxTreeViewRow>,
    ) -> Result<Outcome, Failure> {
        if !self.tree_view_valid {
            return Ok(Outcome::Absent);
        }
        mode_abi::fill_tree_rows(self.tree_view.rows(), into)?;
        Ok(Outcome::Done)
    }

    fn tree_row_draw(&self, index: u32) -> Option<&StatusDrawBuffer> {
        if !self.tree_view_valid {
            return None;
        }
        self.tree_view
            .rows()
            .get(index as usize)
            .map(multiplexer_engine::TreeViewRow::draw)
    }

    pub(crate) fn tree_view_row_spans(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_row_draw(index) else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(draw, into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_row_ranges(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_row_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(draw.ranges().iter().map(view_abi::encode_view_range))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_row_text(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_row_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_row_links(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_row_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_filter(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.tree_view_valid || !self.tree_view.filter_active() {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(self.tree_view.filter())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_search(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.tree_view_valid || !self.tree_view.search_active() {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(self.tree_view.search())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_preview_title(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.tree_view_valid || !self.tree_view.preview_visible() {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(self.tree_view.preview_title())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_preview_slots(
        &self,
        into: SliceOut<'_, MuxTreePreviewSlot>,
    ) -> Result<Outcome, Failure> {
        if !self.tree_view_valid {
            return Ok(Outcome::Absent);
        }
        mode_abi::fill_tree_preview_slots(self.tree_view.preview_slots(), into)?;
        Ok(Outcome::Done)
    }

    fn tree_slot_label_draw(&self, index: u32) -> Option<&StatusDrawBuffer> {
        if !self.tree_view_valid {
            return None;
        }
        let slot = self.tree_view.preview_slots().get(index as usize)?;
        slot.has_label().then(|| slot.label_draw())
    }

    pub(crate) fn tree_view_preview_slot_label_spans(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_slot_label_draw(index) else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(draw, into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_preview_slot_label_ranges(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_slot_label_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(draw.ranges().iter().map(view_abi::encode_view_range))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_preview_slot_label_text(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_slot_label_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_preview_slot_label_links(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_slot_label_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_preview_lines(
        &self,
        into: SliceOut<'_, MuxViewStatusLine>,
    ) -> Result<Outcome, Failure> {
        if !self.tree_view_valid {
            return Ok(Outcome::Absent);
        }
        mode_abi::fill_status_draw_lines(self.tree_view.preview_lines(), into)?;
        Ok(Outcome::Done)
    }

    fn tree_preview_line_draw(&self, index: u32) -> Option<&StatusDrawBuffer> {
        if !self.tree_view_valid {
            return None;
        }
        self.tree_view.preview_lines().get(index as usize)
    }

    pub(crate) fn tree_view_preview_line_spans(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_preview_line_draw(index) else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(draw, into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_preview_line_ranges(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_preview_line_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(draw.ranges().iter().map(view_abi::encode_view_range))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_preview_line_text(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_preview_line_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_preview_line_links(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_preview_line_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_help_lines(
        &self,
        into: SliceOut<'_, MuxViewStatusLine>,
    ) -> Result<Outcome, Failure> {
        if !self.tree_view_valid || !self.tree_view.help_visible() {
            return Ok(Outcome::Absent);
        }
        mode_abi::fill_status_draw_lines(self.tree_view.help_lines(), into)?;
        Ok(Outcome::Done)
    }

    fn tree_help_line_draw(&self, index: u32) -> Option<&StatusDrawBuffer> {
        if !self.tree_view_valid || !self.tree_view.help_visible() {
            return None;
        }
        self.tree_view.help_lines().get(index as usize)
    }

    pub(crate) fn tree_view_help_line_spans(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_help_line_draw(index) else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(draw, into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_help_line_ranges(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_help_line_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(draw.ranges().iter().map(view_abi::encode_view_range))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_help_line_text(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_help_line_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_help_line_links(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.tree_help_line_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn tree_view_waiting_text(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.tree_view_valid || self.tree_view.waiting_box().is_none() {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(self.tree_view.waiting_text())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn build_pane_switch_view(
        &mut self,
        now_ms: u64,
        pane_id: u32,
        width: u32,
        height: u32,
        out: &mut MaybeUninit<MuxSwitchView>,
    ) -> Result<Outcome, Failure> {
        self.invalidate_switch_view();
        match self.engine.build_pane_switch_view(
            PaneId::new(pane_id),
            now_ms,
            width,
            height,
            &mut self.switch_view,
        ) {
            Ok(true) => match mode_abi::encode_switch_view(&self.switch_view) {
                Ok(encoded) => {
                    self.switch_view_valid = true;
                    out.write(encoded);
                    Ok(Outcome::Done)
                }
                Err(err) => {
                    self.invalidate_switch_view();
                    Err(err)
                }
            },
            Ok(false) => {
                self.invalidate_switch_view();
                Ok(Outcome::Absent)
            }
            Err(err) => {
                self.invalidate_switch_view();
                Err(Failure::from(err))
            }
        }
    }

    pub(crate) fn switch_view_filter(&self, into: ByteOut<'_>) -> Result<Outcome, Failure> {
        if !self.switch_view_valid {
            return Ok(Outcome::Absent);
        }
        into.fill_bytes(self.switch_view.filter())?;
        Ok(Outcome::Done)
    }

    pub(crate) fn switch_view_rows(
        &self,
        into: SliceOut<'_, MuxSwitchViewRow>,
    ) -> Result<Outcome, Failure> {
        if !self.switch_view_valid {
            return Ok(Outcome::Absent);
        }
        mode_abi::fill_switch_rows(self.switch_view.rows(), into)?;
        Ok(Outcome::Done)
    }

    fn switch_row_draw(&self, index: u32) -> Option<&StatusDrawBuffer> {
        if !self.switch_view_valid {
            return None;
        }
        self.switch_view
            .rows()
            .get(index as usize)
            .map(multiplexer_engine::SwitchViewRow::draw)
    }

    pub(crate) fn switch_view_row_spans(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewSpan>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.switch_row_draw(index) else {
            return Ok(Outcome::Absent);
        };
        view_abi::fill_draw_spans(draw, into)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn switch_view_row_ranges(
        &self,
        index: u32,
        into: SliceOut<'_, MuxViewRange>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.switch_row_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_from_iter(draw.ranges().iter().map(view_abi::encode_view_range))?;
        Ok(Outcome::Done)
    }

    pub(crate) fn switch_view_row_text(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.switch_row_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_text(draw)?;
        Ok(Outcome::Done)
    }

    pub(crate) fn switch_view_row_links(
        &self,
        index: u32,
        into: ByteOut<'_>,
    ) -> Result<Outcome, Failure> {
        let Some(draw) = self.switch_row_draw(index) else {
            return Ok(Outcome::Absent);
        };
        into.fill_draw_links(draw)?;
        Ok(Outcome::Done)
    }

    fn menu_row_draw(&self, row_index: u32) -> Option<&StatusDrawBuffer> {
        let menu = self.menu_overlay()?;
        menu.rows()
            .get(row_index as usize)
            .map(multiplexer_engine::MenuOverlayRow::draw)
    }

    fn status_draw(&self, line_index: u32) -> Option<&StatusDrawBuffer> {
        if !self.view_valid {
            return None;
        }
        self.view.status_lines().get(line_index as usize)
    }

    fn pane_status_draw(&self, index: u32) -> Option<&StatusDrawBuffer> {
        if !self.view_valid {
            return None;
        }
        self.view
            .pane_status_lines()
            .get(index as usize)
            .map(multiplexer_engine::PaneStatusView::draw)
    }

    fn drain_output(&mut self) {
        self.dropped_requests = self
            .dropped_requests
            .saturating_add(u64::from(self.output.dropped_requests()));
        self.dropped_replies = self
            .dropped_replies
            .saturating_add(u64::from(self.output.dropped_replies()));
        self.dropped_differences = self
            .dropped_differences
            .saturating_add(u64::from(self.output.dropped_differences()));
        for request in self.output.requests() {
            self.requests.push_back(request.clone());
        }
        let handle_queue_max =
            (self.request_limit - self.request_burst) + OUTPUT_REQUESTS_TOTAL_MAX;
        assert!(
            self.requests.len() <= handle_queue_max,
            "pending requests {} exceeded handle queue max {}",
            self.requests.len(),
            handle_queue_max
        );
        assert!(
            self.requests.len() <= PENDING_REQUESTS_QUEUE_MAX,
            "pending requests {} exceeded {PENDING_REQUESTS_QUEUE_MAX}",
            self.requests.len()
        );
        for reply in self.output.replies() {
            self.replies.push_back(reply.clone());
        }
        self.differences.get_mut().extend(self.output.differences());
        self.output.clear();
    }

    fn alive(&self) -> Result<(), Code> {
        match self.health.get() {
            Health::Live => Ok(()),
            Health::Panicked => Err(Code::Panic),
        }
    }

    fn settle(&self, result: thread::Result<Result<Outcome, Failure>>) -> i32 {
        match result {
            Ok(Ok(outcome)) => outcome.status(),
            Ok(Err(failure)) => {
                if failure.record_error {
                    self.last_error.set(Some(failure.message));
                }
                failure.code.status()
            }
            Err(payload) => {
                self.health.set(Health::Panicked);
                shield(Code::Panic.status(), || {
                    let message =
                        format!("panicked: {}", panic_text(payload.as_ref())).into_bytes();
                    self.last_error.set(Some(message));
                    drop(payload);
                    Code::Panic.status()
                })
            }
        }
    }
}

const fn cancelled_job_in_flight(kind: &RequestKind) -> Option<RequestId> {
    match kind {
        RequestKind::CancelJob { request } => Some(*request),
        _ => None,
    }
}

const fn cancelled_in_flight(kind: &RequestKind) -> Option<(RequestId, ExpectedCompletionKind)> {
    match kind {
        RequestKind::CancelPaneInput { request } => {
            Some((*request, ExpectedCompletionKind::FeedPaneInput))
        }
        RequestKind::StartPane { .. }
        | RequestKind::ResizePane { .. }
        | RequestKind::WritePane { .. }
        | RequestKind::ResetPane { .. }
        | RequestKind::ClosePane { .. }
        | RequestKind::RunJob { .. }
        | RequestKind::CancelJob { .. }
        | RequestKind::ReadFile { .. }
        | RequestKind::WriteFile { .. }
        | RequestKind::GlobPaths { .. }
        | RequestKind::PaneViewLine { .. }
        | RequestKind::ClientBytes { .. }
        | RequestKind::DetachClient { .. }
        | RequestKind::SuspendClient { .. }
        | RequestKind::LockClient { .. }
        | RequestKind::ExecClient { .. }
        | RequestKind::RedrawClient { .. }
        | RequestKind::QueryClipboard { .. }
        | RequestKind::QueryTerminalColours { .. }
        | RequestKind::ReportPaneColours { .. }
        | RequestKind::ClientMessage { .. }
        | RequestKind::PromptOpened { .. }
        | RequestKind::EndClient { .. }
        | RequestKind::SetClipboard { .. }
        | RequestKind::CopyModeAction { .. }
        | RequestKind::CapturePane { .. }
        | RequestKind::ClearPaneHistory { .. }
        | RequestKind::OpenPanePipe { .. }
        | RequestKind::ClosePanePipe { .. }
        | RequestKind::TrimPaneHistory { .. }
        | RequestKind::FeedPaneInput { .. }
        | RequestKind::QueryPaneFacts { .. }
        | RequestKind::OpenPopup { .. }
        | RequestKind::ResizePopup { .. }
        | RequestKind::WritePopup { .. }
        | RequestKind::ClosePopup { .. }
        | RequestKind::CreateTempFile { .. }
        | RequestKind::RemoveFile { .. }
        | RequestKind::LookupAccount { .. }
        | RequestKind::LookupAccountNames { .. }
        | RequestKind::QueryTerminals { .. }
        | RequestKind::QueryJobs
        | RequestKind::CheckExecutable { .. }
        | RequestKind::StopServer => None,
    }
}

const fn expected_completion_kind(kind: &RequestKind) -> Option<ExpectedCompletionKind> {
    match kind {
        RequestKind::StartPane { .. } => Some(ExpectedCompletionKind::StartPane),
        RequestKind::RunJob { output_mode, .. } => match output_mode {
            JobOutputMode::OnExit => Some(ExpectedCompletionKind::RunJobOnExit),
            JobOutputMode::Stream => Some(ExpectedCompletionKind::RunJobStream),
        },
        RequestKind::ReadFile { .. } => Some(ExpectedCompletionKind::ReadFile),
        RequestKind::WriteFile { .. } => Some(ExpectedCompletionKind::WriteFile),
        RequestKind::GlobPaths { .. } => Some(ExpectedCompletionKind::GlobPaths),
        RequestKind::CopyModeAction { .. } => Some(ExpectedCompletionKind::CopyModeAction),
        RequestKind::CapturePane { .. } => Some(ExpectedCompletionKind::CapturePane),
        RequestKind::ClearPaneHistory { .. } => Some(ExpectedCompletionKind::ClearPaneHistory),
        RequestKind::OpenPanePipe { .. } => Some(ExpectedCompletionKind::OpenPanePipe),
        RequestKind::TrimPaneHistory { .. } => Some(ExpectedCompletionKind::TrimPaneHistory),
        RequestKind::FeedPaneInput { .. } => Some(ExpectedCompletionKind::FeedPaneInput),
        RequestKind::QueryPaneFacts { .. } => Some(ExpectedCompletionKind::QueryPaneFacts),
        RequestKind::OpenPopup { .. } => Some(ExpectedCompletionKind::OpenPopup),
        RequestKind::CreateTempFile { .. } => Some(ExpectedCompletionKind::CreateTempFile),
        RequestKind::LookupAccount { .. } => Some(ExpectedCompletionKind::LookupAccount),
        RequestKind::LookupAccountNames { .. } => Some(ExpectedCompletionKind::LookupAccountNames),
        RequestKind::QueryTerminals { .. } => Some(ExpectedCompletionKind::QueryTerminals),
        RequestKind::QueryJobs => Some(ExpectedCompletionKind::QueryJobs),
        RequestKind::CheckExecutable { .. } => Some(ExpectedCompletionKind::CheckExecutable),
        RequestKind::ResizePane { .. }
        | RequestKind::WritePane { .. }
        | RequestKind::ResetPane { .. }
        | RequestKind::ClosePane { .. }
        | RequestKind::CancelJob { .. }
        | RequestKind::PaneViewLine { .. }
        | RequestKind::ClientBytes { .. }
        | RequestKind::DetachClient { .. }
        | RequestKind::SuspendClient { .. }
        | RequestKind::LockClient { .. }
        | RequestKind::ExecClient { .. }
        | RequestKind::RedrawClient { .. }
        | RequestKind::QueryClipboard { .. }
        | RequestKind::QueryTerminalColours { .. }
        | RequestKind::ReportPaneColours { .. }
        | RequestKind::ClientMessage { .. }
        | RequestKind::PromptOpened { .. }
        | RequestKind::EndClient { .. }
        | RequestKind::SetClipboard { .. }
        | RequestKind::ClosePanePipe { .. }
        | RequestKind::CancelPaneInput { .. }
        | RequestKind::ResizePopup { .. }
        | RequestKind::WritePopup { .. }
        | RequestKind::ClosePopup { .. }
        | RequestKind::RemoveFile { .. }
        | RequestKind::StopServer => None,
    }
}

fn classify_input(input: &Input<'_>) -> bool {
    match input {
        Input::Command { .. } | Input::CommandText { .. } => true,
        Input::Completion { outcome, .. } => {
            verify_completion_outcome(outcome);
            false
        }
        Input::ClientConnected { kind, .. } => {
            match kind {
                ClientKind::Terminal | ClientKind::Control => {}
            }
            false
        }
        Input::ClientAttached { .. }
        | Input::ClientResized { .. }
        | Input::ClientResumed { .. }
        | Input::ClientDisconnected { .. }
        | Input::KeyInput { .. }
        | Input::Mouse { .. }
        | Input::ClientFocus { .. }
        | Input::PaneActivity { .. }
        | Input::PaneBell { .. }
        | Input::PaneSetClipboard { .. }
        | Input::PanePipeClosed { .. }
        | Input::Event { .. }
        | Input::JobOutput { .. }
        | Input::Deadline => false,
        Input::ClientThemeChanged { theme, .. } => {
            match theme {
                ClientTheme::Light | ClientTheme::Dark => {}
            }
            false
        }
        Input::PaneShellMark { mark, .. } => {
            match mark {
                PaneShellMark::Prompt
                | PaneShellMark::CommandStarted
                | PaneShellMark::CommandFinished { .. } => {}
            }
            false
        }
        Input::PaneExited { status, .. } | Input::PopupExited { status, .. } => {
            match status {
                PaneExitStatus::Exited(_) | PaneExitStatus::Signaled(_) => {}
            }
            false
        }
        Input::PopupFact { fact, .. } => {
            match fact {
                multiplexer_engine::PopupFact::KeyModes(_)
                | multiplexer_engine::PopupFact::MouseModes(_) => {}
            }
            false
        }
        Input::PaneFact { fact, .. } => {
            verify_pane_fact(fact);
            false
        }
    }
}

const fn verify_completion_outcome(outcome: &CompletionOutcome<'_>) {
    match outcome {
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
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. }
        | CompletionOutcome::Failed { .. } => {}
    }
}

const fn verify_pane_fact(fact: &PaneFact<'_>) {
    match fact {
        PaneFact::Title(_)
        | PaneFact::WorkingDirectory(_)
        | PaneFact::CurrentCommand(_)
        | PaneFact::CurrentPid(_)
        | PaneFact::KeyModes(_)
        | PaneFact::MouseModes(_)
        | PaneFact::Cursor(_)
        | PaneFact::CursorCharacter(_)
        | PaneFact::History(_)
        | PaneFact::TerminalModes(_)
        | PaneFact::Colours(_)
        | PaneFact::ScrollRegion(_)
        | PaneFact::Output(_)
        | PaneFact::SearchString(_)
        | PaneFact::Tabs(_)
        | PaneFact::Path(_)
        | PaneFact::ProgressBar(_)
        | PaneFact::Tty(_) => {}
        PaneFact::AlternateScreen(screen) => match screen {
            AlternateScreen::Normal | AlternateScreen::Alternate => {}
        },
    }
}

fn dispose_payload(mut payload: Box<dyn Any + Send>) {
    const DROP_ATTEMPTS_MAX: usize = 4;
    for _ in 0..DROP_ATTEMPTS_MAX {
        match panic::catch_unwind(AssertUnwindSafe(move || drop(payload))) {
            Ok(()) => return,
            Err(next) => payload = next,
        }
    }
    mem::forget(payload);
}

pub(crate) fn unattached(call: impl FnOnce() -> Result<Outcome, Failure>) -> i32 {
    match panic::catch_unwind(AssertUnwindSafe(call)) {
        Ok(Ok(outcome)) => outcome.status(),
        Ok(Err(failure)) => failure.code.status(),
        Err(payload) => {
            dispose_payload(payload);
            Code::Panic.status()
        }
    }
}

pub(crate) fn shield<T>(fallback: T, call: impl FnOnce() -> T) -> T {
    match panic::catch_unwind(AssertUnwindSafe(call)) {
        Ok(value) => value,
        Err(payload) => {
            dispose_payload(payload);
            fallback
        }
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> &str {
    if let Some(text) = payload.downcast_ref::<&'static str>() {
        return text;
    }
    if let Some(text) = payload.downcast_ref::<String>() {
        return text;
    }
    "no message"
}

#[cfg(test)]
mod tests {
    use super::*;
    use multiplexer_engine::{ReplyKind, RequestKind};

    fn test_limits() -> Limits {
        Limits {
            sessions: 8,
            windows: 16,
            links: 32,
            panes: 32,
            panes_per_window: 8,
            queue_depth: 16,
        }
    }

    #[test]
    fn panic_is_caught_poisons_handle_and_preserves_message() {
        let mut engine = MuxEngine::create(test_limits()).unwrap();
        let code = MuxEngine::enter_mut(Some(&mut engine), |_| panic!("boom {}", 7));
        assert_eq!(code, Code::Panic.status());
        assert_eq!(
            MuxEngine::enter(Some(&engine), |_| Ok(Outcome::Done)),
            Code::Panic.status()
        );
        assert_eq!(
            MuxEngine::enter_mut(Some(&mut engine), |_| Ok(Outcome::Done)),
            Code::Panic.status()
        );
        let mut buf = [MaybeUninit::<u8>::uninit(); 64];
        let mut len = MaybeUninit::<usize>::uninit();
        let read_outcome = engine
            .last_error(ByteOut {
                room: &mut buf,
                len: &mut len,
            })
            .unwrap();
        assert_eq!(read_outcome, Outcome::Done);
        assert_eq!(engine.last_error.take().unwrap(), b"panicked: boom 7");

        struct DropPanic(u8);
        impl Drop for DropPanic {
            fn drop(&mut self) {
                if self.0 > 0 {
                    panic::panic_any(DropPanic(self.0 - 1));
                }
                panic!("drop boom");
            }
        }

        let mut drop_engine = MuxEngine::create(test_limits()).unwrap();
        let drop_code =
            MuxEngine::enter_mut(Some(&mut drop_engine), |_| panic::panic_any(DropPanic(1)));
        assert_eq!(drop_code, Code::Panic.status());
        assert_eq!(
            MuxEngine::enter(Some(&drop_engine), |_| Ok(Outcome::Done)),
            Code::Panic.status()
        );
        assert_eq!(
            drop_engine.last_error.take().unwrap(),
            b"panicked: no message"
        );
        assert_eq!(
            unattached(|| panic::panic_any(DropPanic(0))),
            Code::Panic.status()
        );
    }

    #[test]
    fn reply_without_command_id_and_raw_and_client_connected_encode_distinctly() {
        let mut buf = [MaybeUninit::<u8>::uninit(); 64];
        let mut len = MaybeUninit::<usize>::uninit();
        let err_reply = Reply {
            command: None,
            kind: ReplyKind::Error {
                message: b"command ids exhausted".to_vec(),
            },
        };
        let encoded = abi::encode_reply(
            &err_reply,
            ByteOut {
                room: &mut buf,
                len: &mut len,
            },
        )
        .unwrap();
        assert_eq!(
            encoded,
            MuxReply {
                command_id: 0,
                has_command_id: 0,
                kind: abi::REPLY_ERROR,
                line_count: 0,
                client_id: 0,
                exit_status: 0,
            }
        );

        let raw_reply = Reply {
            command: None,
            kind: ReplyKind::OkRaw {
                data: b"raw".to_vec(),
            },
        };
        let encoded_raw = abi::encode_reply(
            &raw_reply,
            ByteOut {
                room: &mut buf,
                len: &mut len,
            },
        )
        .unwrap();
        assert_eq!(encoded_raw.kind, abi::REPLY_OK_RAW);

        let connected_reply = Reply {
            command: None,
            kind: ReplyKind::ClientConnected {
                client: ClientId::new(4),
            },
        };
        let encoded_connected = abi::encode_reply(
            &connected_reply,
            ByteOut {
                room: &mut buf,
                len: &mut len,
            },
        )
        .unwrap();
        assert_eq!(encoded_connected.kind, abi::REPLY_CLIENT_CONNECTED);
        assert_eq!(encoded_connected.client_id, 4);
    }

    #[test]
    fn stop_server_request_encodes_with_zero_payload() {
        let mut engine = MuxEngine::create(test_limits()).unwrap();
        let mut output = Output::new();
        engine.engine.submit(
            1,
            Input::Command {
                client: None,
                caller: multiplexer_engine::Caller::empty(),
                arguments: &[b"kill-server"],
            },
            &mut output,
        );
        assert!(matches!(
            output.requests().first().map(|req| &req.kind),
            Some(RequestKind::StopServer)
        ));
    }
}
