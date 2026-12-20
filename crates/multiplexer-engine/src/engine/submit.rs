use crate::{
    clients,
    io::{Difference, Input, Output},
};

use super::{
    DIFF_SILENCE_DEADLINES, Engine, QUIRK_CLIENT_LAST_SESSION_DANGLING,
    QUIRK_GROUP_SYNC_BREAKS_MARK,
};

#[cfg(doc)]
use crate::io::{OUTPUT_REQUESTS_MAX, RequestKind};

impl Engine {
    pub(super) fn clamp_time(&mut self, now_ms: u64) -> (u64, bool) {
        if now_ms < self.latest_time_ms {
            (self.latest_time_ms, true)
        } else {
            self.latest_time_ms = now_ms;
            (now_ms, false)
        }
    }

    pub(super) fn drain_silence_drops(&mut self, output: &mut Output) {
        let dropped = self.stores.deadlines.take_dropped_silence();
        if dropped > 0 {
            self.dropped_silence_timers = self
                .dropped_silence_timers
                .saturating_add(u64::from(dropped));
            output.push_difference(Difference::new(DIFF_SILENCE_DEADLINES));
        }
    }

    /// Processes one host input at `now_ms` and appends results to `output`.
    ///
    /// `now_ms` is the host clock in milliseconds. If `now_ms` is less than
    /// the highest timestamp seen earlier on this engine, it is clamped to
    /// that previous maximum.
    ///
    /// Replies, host requests, and deliberate differences are appended to
    /// `output`, and [`Output::deadline`] is overwritten with the engine's
    /// next timer timestamp. Drain `output` and call [`Output::clear`] before
    /// the next call so previous batches do not count against
    /// [`OUTPUT_REQUESTS_MAX`] or [`OUTPUT_REPLIES_MAX`].
    ///
    /// After [`RequestKind::StopServer`] is emitted (for `kill-server`), later
    /// `submit` calls return without changing state or touching `output`.
    ///
    /// [`OUTPUT_REPLIES_MAX`]: crate::OUTPUT_REPLIES_MAX
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_engine::{
    ///     Caller, Engine, Input, Output, ReplyKind,
    /// };
    /// use multiplexer_state::Limits;
    ///
    /// # let limits = Limits {
    /// #     sessions: 4,
    /// #     windows: 8,
    /// #     links: 8,
    /// #     panes: 16,
    /// #     panes_per_window: 8,
    /// #     queue_depth: 32,
    /// # };
    /// let mut engine = Engine::try_new(limits)?;
    /// let mut output = Output::new();
    /// engine.submit(
    ///     1_000,
    ///     Input::Command {
    ///         client: None,
    ///         caller: Caller::empty(),
    ///         arguments: &[b"display-message", b"-p", b"hello"],
    ///     },
    ///     &mut output,
    /// );
    /// assert_eq!(
    ///     output.replies()[0].kind,
    ///     ReplyKind::Ok {
    ///         lines: vec![b"hello".to_vec()],
    ///     },
    /// );
    /// # Ok::<(), multiplexer_state::LimitsError>(())
    /// ```
    pub fn submit(&mut self, now_ms: u64, input: Input<'_>, output: &mut Output) {
        if self.server_stopped {
            return;
        }
        let (now_ms, went_backwards) = self.clamp_time(now_ms);
        self.stores.now_ms = now_ms;
        self.ensure_format_job_tidy_armed(now_ms);
        let requests_start = output.requests().len();
        self.async_chooser_redraw_only = false;
        self.dispatch_input(now_ms, went_backwards, input, output);
        if self.has_client_exit_ready() {
            self.drain_queues(now_ms, output);
        }
        self.cancel_pane_inputs_for_closed_panes(now_ms, output);
        self.mark_clients_from_new_redraws(output, requests_start);
        self.check_client_modes(output, requests_start);
        self.flush_format_jobs(now_ms, output);
        self.drain_state_differences(output);
        self.drain_silence_drops(output);
        self.flush_orphaned_exiting_clients(output);
        output.set_deadline(self.deadline());
    }

    fn flush_orphaned_exiting_clients(&mut self, output: &mut Output) {
        if !self.stores.client_store.has_exiting_clients() {
            return;
        }
        self.purge_dead_clients(output);
        if !self.stores.client_store.has_exiting_clients() {
            return;
        }
        let queues = &self.queues;
        let delayed = &self.delayed_jobs;
        let background = &self.background_jobs;
        let orphaned = self
            .stores
            .client_store
            .take_orphaned_exiting_clients(|client| {
                !queues.has_client(client)
                    && !delayed
                        .iter()
                        .any(|job| job.frame.guard.is_some_and(|g| g.client == client))
                    && !background
                        .iter()
                        .any(|job| job.frame.guard.is_some_and(|g| g.client == client))
            });
        for entry in orphaned {
            clients::emit_exiting_client(
                output,
                &mut self.next_request_id,
                entry.client,
                clients::ExitingClientFlush {
                    deferred_notifications: entry.deferred_notifications,
                    exit_line: entry.exit_line,
                    end_request: entry.end_request,
                },
            );
        }
    }

    pub(super) fn drain_state_differences(&mut self, output: &mut Output) {
        if self.stores.state.take_group_sync_preserved_mark() {
            output.push_difference(Difference::new(QUIRK_GROUP_SYNC_BREAKS_MARK));
        }
        if self.stores.client_store.take_cleared_other_last_session() {
            output.push_difference(Difference::new(QUIRK_CLIENT_LAST_SESSION_DANGLING));
        }
        if self.stores.client_store.take_swept_session_upstream_skips() {
            output.push_difference(Difference::new(
                clients::QUIRK_UNATTACHED_WALK_SKIPS_SESSION,
            ));
        }
        for _ in 0..self
            .stores
            .client_store
            .take_dropped_deferred_notifications()
        {
            output.push_difference(Difference::new(clients::DIFF_DEFERRED_NOTIFICATIONS_MAX));
        }
    }

    fn dispatch_input(
        &mut self,
        now_ms: u64,
        went_backwards: bool,
        input: Input<'_>,
        output: &mut Output,
    ) {
        match input {
            Input::Command {
                client,
                caller,
                arguments,
            } => self.submit_command_argv(now_ms, client, caller, arguments, output),
            Input::CommandText {
                client,
                caller,
                text,
            } => self.submit_command_text(now_ms, client, caller, text, output),
            Input::Completion { request, outcome } => {
                self.submit_completion(now_ms, request, &outcome, output);
            }
            Input::ClientConnected {
                name,
                tty,
                kind,
                session,
                width,
                height,
                features,
                peer,
            } => self.submit_client_connected(
                now_ms, name, tty, kind, session, width, height, features, peer, output,
            ),
            Input::ClientAttached { client, session } => {
                self.submit_client_attached(now_ms, client, session, output);
            }
            Input::ClientResized {
                client,
                width,
                height,
            } => self.submit_client_resized(now_ms, client, width, height, output),
            Input::ClientResumed { client } => self.submit_client_resumed(now_ms, client, output),
            Input::ClientDisconnected { client } => {
                self.submit_client_disconnected(now_ms, client, output);
            }
            Input::KeyInput { client, key } => self.submit_key_input(now_ms, client, key, output),
            Input::Mouse { client, event } => self.submit_mouse(now_ms, client, event, output),
            Input::ClientFocus { client, focused } => {
                self.submit_client_focus(now_ms, client, focused, output);
            }
            Input::ClientThemeChanged { client, theme } => {
                self.submit_client_theme(now_ms, client, theme, output);
            }
            other => self.dispatch_pane_or_system_input(now_ms, went_backwards, &other, output),
        }
    }

    fn dispatch_pane_or_system_input(
        &mut self,
        now_ms: u64,
        went_backwards: bool,
        input: &Input<'_>,
        output: &mut Output,
    ) {
        match *input {
            Input::PaneExited { pane, status } => {
                self.submit_pane_exited(now_ms, pane, status, output);
            }
            Input::PaneActivity {
                pane,
                last_output_ms,
            } => {
                let effective_ms = if went_backwards {
                    last_output_ms.max(now_ms)
                } else {
                    last_output_ms
                };
                self.submit_pane_activity(now_ms, pane, effective_ms, output);
            }
            Input::PaneBell {
                pane,
                last_output_ms,
            } => {
                let effective_ms = if went_backwards {
                    last_output_ms.max(now_ms)
                } else {
                    last_output_ms
                };
                self.submit_pane_bell(now_ms, pane, effective_ms, output);
            }
            Input::PaneFact { pane, fact } => self.submit_pane_fact(now_ms, pane, fact, output),
            Input::PaneSetClipboard {
                pane,
                selection,
                data,
            } => {
                self.submit_pane_set_clipboard(now_ms, pane, selection, data, output);
            }
            Input::PaneShellMark { pane, mark } => {
                self.submit_pane_shell_mark(now_ms, pane, mark, output);
            }
            Input::PanePipeClosed { pane } => {
                self.submit_pane_pipe_closed(now_ms, pane, output);
            }
            Input::PopupExited { client, status } => {
                self.submit_popup_exited(now_ms, client, status, output);
            }
            Input::PopupFact { client, fact } => {
                self.submit_popup_fact(client, fact, output);
            }
            Input::Event { name } => self.submit_event(now_ms, name, output),
            Input::JobOutput { request, data } => {
                self.submit_job_output(now_ms, request, data, output);
            }
            Input::Deadline => self.submit_deadline(now_ms, output),
            Input::Command { .. }
            | Input::CommandText { .. }
            | Input::Completion { .. }
            | Input::ClientConnected { .. }
            | Input::ClientAttached { .. }
            | Input::ClientResized { .. }
            | Input::ClientResumed { .. }
            | Input::ClientDisconnected { .. }
            | Input::KeyInput { .. }
            | Input::Mouse { .. }
            | Input::ClientFocus { .. }
            | Input::ClientThemeChanged { .. } => {}
        }
    }
}
