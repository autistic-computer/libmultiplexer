use multiplexer_options::OptionStore;
use multiplexer_state::{ClientId, PaneId, SessionId, State, WindowId, buffers, environment, keys};

use crate::{
    alerts::{self, AlertsState},
    clients::{self, ClientFlags, ClientPanState, ControlPaneOutput},
    context::QueueKey,
    deadline::{DeadlineTag, FORMAT_CYCLE_PERIOD_MS},
    expand::ExpandError,
    hooks::HookState,
    io::{ClientTheme, CopySettings, Difference, Output, PaneFactAnswer, RequestId},
    mode_views::{
        self, ClientDetails, PaneClockSettings, PaneCopySettingsView, PaneModeInfo,
        PromptViewBuffer, SessionDetails, StyleScratch, SwitchViewBuffer, TreeViewBuffer,
    },
    modes::{
        DIFF_POPUP_FOCUS_DOES_NOT_CLOSE_ANY_KEY, MenuSnapshot, PaneModeKind, PopupCloseAnyKey,
        PromptSnapshot, SwitchSnapshot, TreeSnapshot,
    },
    stores::{EngineInvariantError, PaneMeta, Stores},
    variables::FormatTarget,
    view::{self, ClientViewBuffer, ClientViewError},
};

use super::Engine;
use super::facts::validate_expand_fact_answers;

#[cfg(doc)]
use crate::io::{
    Input, PANE_FACT_CACHE_MAX, PANE_FACTS_TOTAL_BYTES_MAX, PANE_SEARCH_PATTERN_BYTES_MAX,
    RequestKind,
};

impl Engine {
    /// Returns the total hook batches dropped because the command queue was
    /// full.
    pub const fn dropped_hooks(&self) -> u64 {
        self.dropped_hooks
    }

    /// Returns the total `monitor-silence` timers dropped because the deadline
    /// queue was full.
    pub const fn dropped_silence_timers(&self) -> u64 {
        self.dropped_silence_timers
    }

    /// Returns the earliest timestamp in milliseconds when the engine next
    /// needs [`Input::Deadline`], or `None` if no timer is armed.
    ///
    /// Once the engine sees its first timestamp, the hourly format-job tidy
    /// timer stays armed, so this typically returns `Some`.
    pub fn deadline(&self) -> Option<u64> {
        if !self.server_stopped && self.cli_client_exited && self.queues.command_lines_settled() {
            return Some(self.latest_time_ms);
        }
        self.stores.deadlines.next_deadline()
    }

    /// Returns whether a window whose active pane changed would take a new
    /// name now, had the interval between two automatic renames passed.
    pub fn has_rename_waiting_for_interval(&self) -> bool {
        crate::commands::option_commands::rename_waits_for_name_check(
            &self.stores,
            self.stores.now_ms,
        )
    }

    /// Returns the earliest armed deadline in milliseconds for a delayed shell
    /// job (`run-shell -d`), or `None`.
    pub fn delayed_job_deadline(&self) -> Option<u64> {
        self.stores
            .deadlines
            .next_deadline_for(DeadlineTag::DelayedJob)
    }

    /// Returns a read-only view of sessions, windows, links, panes, and
    /// clients.
    pub const fn state(&self) -> &State {
        &self.stores.state
    }

    /// Builds draw data for `client` into `out` without starting `#(...)`
    /// format jobs or supplying on-demand pane facts.
    ///
    /// Clears `out` before building and on any error. Reuse `out` across
    /// frames so warm builds allocate nothing. This read-only builder reads
    /// cached `#(...)` output only and never arms the 100 ms `#{A:...}`
    /// animation timer; live hosts should prefer
    /// [`Engine::build_client_view_with_output`].
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] if `client` does not exist, a format needs
    /// on-demand pane facts ([`ExpandError::NeedFacts`]), or a view limit is
    /// exceeded.
    pub fn build_client_view(
        &self,
        client: ClientId,
        now_ms: u64,
        out: &mut ClientViewBuffer,
    ) -> Result<(), ClientViewError> {
        self.build_client_view_with_facts(client, now_ms, &[], out)
    }

    /// Same as [`Engine::build_client_view`], supplying caller-computed
    /// answers for on-demand pane facts.
    ///
    /// `facts` are used only for this call and never stored. Validates `facts`
    /// against [`PANE_FACT_CACHE_MAX`], [`PANE_SEARCH_PATTERN_BYTES_MAX`], and
    /// [`PANE_FACTS_TOTAL_BYTES_MAX`].
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] on a missing client, oversized `facts`,
    /// missing on-demand facts ([`ExpandError::NeedFacts`]), or a view limit;
    /// clears `out` on error.
    pub fn build_client_view_with_facts(
        &self,
        client: ClientId,
        now_ms: u64,
        facts: &[PaneFactAnswer<'_>],
        out: &mut ClientViewBuffer,
    ) -> Result<(), ClientViewError> {
        out.clear();
        validate_expand_fact_answers(facts).map_err(ClientViewError::Expand)?;
        view::build_client_view_with_facts(
            &self.stores,
            client,
            now_ms,
            facts,
            view::ExpandJobMode::ReadOnly,
            out,
        )
    }

    /// Builds draw data for `client` into `out` and flushes any `#(...)`
    /// format job requests into `output`.
    ///
    /// Call this when handling [`RequestKind::RedrawClient`]. On success, it
    /// flushes staged `#(...)` jobs into `output`, clears any pending forced
    /// status redraw (`refresh-client -S`), arms the 100 ms animation timer
    /// when a status format uses multi-frame `#{A:...}`, and updates
    /// [`Output::deadline`]. On error, it clears `out` and discards all staged
    /// job launches.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] if `client` does not exist, a format needs
    /// on-demand pane facts ([`ExpandError::NeedFacts`]), or a view limit is
    /// exceeded.
    pub fn build_client_view_with_output(
        &mut self,
        client: ClientId,
        now_ms: u64,
        out: &mut ClientViewBuffer,
        output: &mut Output,
    ) -> Result<(), ClientViewError> {
        self.build_client_view_with_output_and_facts(client, now_ms, &[], out, output)
    }

    /// Same as [`Engine::build_client_view_with_output`], supplying
    /// caller-computed answers for on-demand pane facts.
    ///
    /// Call this after [`Engine::build_client_view_with_output`] returns
    /// `ClientViewError::Expand(ExpandError::NeedFacts(queries))`, passing the
    /// answers computed from your terminal grids.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] on a missing client, oversized `facts`,
    /// additional missing facts ([`ExpandError::NeedFacts`]), or a view limit;
    /// clears `out` and discards staged format jobs on error.
    pub fn build_client_view_with_output_and_facts(
        &mut self,
        client: ClientId,
        now_ms: u64,
        facts: &[PaneFactAnswer<'_>],
        out: &mut ClientViewBuffer,
        output: &mut Output,
    ) -> Result<(), ClientViewError> {
        out.clear();
        let (now_ms, _) = self.clamp_time(now_ms);
        self.stores.now_ms = now_ms;
        validate_expand_fact_answers(facts).map_err(ClientViewError::Expand)?;
        self.stores.format_jobs.get_mut().begin_batch();
        let result = view::build_client_view_with_facts(
            &self.stores,
            client,
            now_ms,
            facts,
            view::ExpandJobMode::Stage,
            out,
        );
        self.ensure_format_job_tidy_armed(now_ms);
        if result.is_ok() {
            if self
                .stores
                .modes
                .client_popup(client)
                .is_some_and(|p| !p.is_running() && p.close_any_key == PopupCloseAnyKey::Enabled)
            {
                output.push_difference(Difference::new(DIFF_POPUP_FOCUS_DOES_NOT_CLOSE_ANY_KEY));
            }
            if let Some(cs) = self.stores.client_store.get_mut(client) {
                cs.flags.remove(ClientFlags::STATUSFORCE);
            }
            if self
                .stores
                .format_jobs
                .get_mut()
                .commit_batch_taking_cycle()
            {
                self.stores.deadlines.arm_format_cycle_if_absent(
                    client.raw(),
                    now_ms.saturating_add(FORMAT_CYCLE_PERIOD_MS),
                );
            }
            self.flush_format_jobs(now_ms, output);
        } else {
            self.stores.format_jobs.get_mut().discard_batch();
        }
        output.set_deadline(self.stores.deadlines.next_deadline());
        result
    }

    /// Returns a read-only view of the option store across all scopes.
    pub const fn options(&self) -> &OptionStore {
        &self.stores.options
    }

    /// Returns a read-only view of window activity, bell, and silence alert
    /// state.
    pub const fn alerts(&self) -> &AlertsState {
        &self.stores.alerts
    }

    /// Returns `true` if writing `data` to `pane` could trigger an alert
    /// option or an alert hook.
    ///
    /// Checks `monitor-activity`, `monitor-silence`, `monitor-bell` (when
    /// `data` contains `0x07`), and the `pane-activity`, `pane-bell`,
    /// `alert-activity`, `alert-bell`, and `alert-silence` hooks. Returns
    /// `false` if `data` is empty or `pane` does not exist.
    pub fn pane_write_affects_alerts(&self, pane: PaneId, data: &[u8]) -> bool {
        alerts::pane_write_affects_alerts_or_hooks(
            &self.stores.state,
            &self.stores.options,
            pane,
            data,
        )
    }

    /// Returns `true` if a session with no client has `destroy-unattached`
    /// set and is still there.
    ///
    /// Such a session goes when a client changes session or leaves, or when
    /// a command-line caller's commands finish. Setting the option or killing
    /// another session does not remove it.
    pub fn has_session_awaiting_unattached_sweep(&self) -> bool {
        clients::any_session_awaits_unattached_sweep(&self.stores)
    }

    /// Returns a read-only view of registered hooks, monitors, and wait
    /// channels.
    pub const fn hooks(&self) -> &HookState {
        &self.stores.hooks
    }

    /// Returns a read-only view of the global and per-session environment
    /// tables.
    pub const fn environment(&self) -> &environment::Store {
        &self.stores.environment
    }

    /// Returns a read-only view of the paste-buffer store.
    pub const fn buffers(&self) -> &buffers::Store {
        &self.stores.buffers
    }

    /// Returns a read-only view of key tables and bindings.
    pub const fn keys(&self) -> &keys::Store {
        &self.stores.keys
    }

    /// Returns `(lines, bytes)` of `run-shell` output dropped past
    /// [`JOB_OUTPUT_LINES_MAX`] or [`JOB_OUTPUT_BYTES_MAX`].
    ///
    /// [`JOB_OUTPUT_LINES_MAX`]: crate::JOB_OUTPUT_LINES_MAX
    /// [`JOB_OUTPUT_BYTES_MAX`]: crate::JOB_OUTPUT_BYTES_MAX
    pub const fn job_output_dropped(&self) -> (u64, u64) {
        self.stores.job_output_dropped()
    }

    /// Returns the number of command ids issued so far.
    ///
    /// Read this before and after submitting command text or arguments. A reply
    /// belongs to that submission if its command id falls in `before..after`,
    /// even when it arrives while a different command runs. An error can skip
    /// later commands in the same group, so some ids can have no reply.
    pub const fn command_cursor(&self) -> u32 {
        self.next_command_id
    }

    /// Returns whether the queue has neither waiting nor queued work.
    ///
    /// Pass `None` for the global queue and the queues of commands submitted
    /// with no client; a command waiting in `wait-for` does not count. A
    /// disconnected client has no queue and counts as idle. Background jobs
    /// can outlive the queue.
    pub fn command_queue_idle(&self, client: Option<ClientId>) -> bool {
        match client {
            Some(cid) => self.queues.is_queue_idle_and_empty(QueueKey::Client(cid)),
            None => self.queues.command_lines_settled(),
        }
    }

    /// Returns the client whose queue is waiting for this request.
    ///
    /// Use this before completing a file read from standard input. Several
    /// clients can ask to read `-` in the same step. The global queue and
    /// requests with no waiting client return `None`.
    pub fn request_client(&self, request: RequestId) -> Option<ClientId> {
        match self.queues.find_waiting_request(request)?.0 {
            QueueKey::Client(cid) => Some(cid),
            QueueKey::Global | QueueKey::Cli(_) => None,
        }
    }

    /// Returns the name of `client`'s active key table, or `None` if `client`
    /// does not exist.
    pub fn client_key_table(&self, client: ClientId) -> Option<&[u8]> {
        self.stores
            .modes
            .client_key_table(&self.stores.state, &self.stores.options, client)
    }

    /// Returns `client`'s viewport pan offset, or `None` if `client` does not
    /// exist.
    pub fn client_pan_state(&self, client: ClientId) -> Option<ClientPanState> {
        self.stores.client_store.pan_state(client)
    }

    /// Returns control-mode `%output` state for `client` and `pane`, or `None`
    /// if either does not exist or `client` is not a control client.
    ///
    /// Hosts encoding raw PTY bytes with `multiplexer-control` read this before
    /// emitting `%output` or `%extended-output` lines.
    pub fn control_pane_output(&self, client: ClientId, pane: PaneId) -> Option<ControlPaneOutput> {
        clients::control_pane_output(&self.stores, client, pane)
    }

    /// Returns a snapshot of the open menu on `window`, if any.
    pub fn window_menu_snapshot(&self, window: WindowId) -> Option<MenuSnapshot> {
        self.stores.modes.window_menu_snapshot(window)
    }

    /// Returns the kind of the topmost interactive mode on `pane`, if any.
    pub fn pane_top_mode(&self, pane: PaneId) -> Option<PaneModeKind> {
        self.stores.modes.pane_top_mode(pane)
    }

    /// Identifies an open mode on `pane`, even when another mode covers it.
    ///
    /// The ID stays the same when the mode returns to the top. Closing and
    /// reopening it gives a new ID, even within one command list. A host can
    /// use this to keep a copy selection while a chooser is open and discard
    /// it when copy mode ends. Returns `None` if the mode is closed.
    pub fn pane_mode_id(&self, pane: PaneId, kind: PaneModeKind) -> Option<u64> {
        self.stores.modes.pane_mode_id(pane, kind)
    }

    /// Returns the number of stacked interactive modes currently open on
    /// `pane`.
    pub fn pane_mode_depth(&self, pane: PaneId) -> u32 {
        self.stores.modes.pane_mode_depth(pane)
    }

    /// Returns copy-mode settings for `pane`, or `None` if its top mode is not
    /// copy or view mode.
    pub fn pane_copy_settings(&self, pane: PaneId) -> Option<&CopySettings> {
        self.stores.modes.pane_copy_settings(pane)
    }

    /// Returns the numeric repeat prefix (`0` if none typed) when `pane`'s top
    /// mode is copy or view mode, or `None` otherwise.
    pub fn pane_copy_repeat_prefix(&self, pane: PaneId) -> Option<u32> {
        self.stores.modes.pane_copy_repeat_prefix(pane)
    }

    /// Returns a snapshot of the active chooser on `pane` laid out for
    /// `width` by `height` cells, if any.
    pub fn pane_tree_snapshot(
        &self,
        pane: PaneId,
        width: u32,
        height: u32,
    ) -> Option<TreeSnapshot> {
        self.stores.modes.pane_tree_snapshot(pane, width, height)
    }

    /// Returns a snapshot of the active switch mode on `pane`, if any.
    pub fn pane_switch_snapshot(&self, pane: PaneId) -> Option<SwitchSnapshot> {
        self.stores.modes.pane_switch_snapshot(pane)
    }

    /// Returns a snapshot of the active status-line prompt on `client`, if
    /// any.
    pub fn client_prompt_snapshot(&self, client: ClientId) -> Option<PromptSnapshot> {
        let width = self.stores.client_meta(client).map_or(80, |m| m.width);
        self.stores.modes.client_prompt_snapshot(client, width)
    }

    /// Returns a snapshot of the active pane prompt on `pane`, if any.
    pub fn pane_prompt_snapshot(&self, pane: PaneId) -> Option<PromptSnapshot> {
        let width = self.stores.state.pane(pane).map_or(80, |p| p.rect.width);
        self.stores.modes.pane_prompt_snapshot(pane, width)
    }

    /// Returns the active status-bar message text set on `client`, if any.
    pub fn client_message(&self, client: ClientId) -> Option<&[u8]> {
        self.stores.modes.client_message(client)
    }

    /// Iterates over retained server log entries (`show-messages`), from
    /// oldest to newest.
    pub fn message_log(&self) -> impl Iterator<Item = crate::clients::MessageLogEntry<'_>> {
        self.stores.client_store.messages()
    }

    /// Returns summary metadata for `session`, or `None` if it does not exist.
    pub fn session_details(&self, session: SessionId) -> Option<SessionDetails<'_>> {
        mode_views::session_details(&self.stores, session)
    }

    /// Returns the raw byte name of `window`, or `None` if it does not exist.
    pub fn window_name(&self, window: WindowId) -> Option<&[u8]> {
        self.stores.state.window(window).map(|w| w.name)
    }

    /// Returns the theme for terminal queries from any pane in `window`.
    ///
    /// Clients in every session linked to the window count. Returns `None`
    /// when no attached client has reported a theme or their reports disagree.
    pub fn window_theme(&self, window: WindowId) -> Option<ClientTheme> {
        resolve_window_theme(&self.stores, window)
    }

    /// Returns summary metadata and overlay flags for `client`, or `None` if
    /// it does not exist.
    pub fn client_details(&self, client: ClientId) -> Option<ClientDetails<'_>> {
        mode_views::client_details(&self.stores, client)
    }

    /// Returns stored metadata and pushed terminal facts for `pane`, or `None`
    /// if it does not exist.
    pub fn pane_meta(&self, pane: PaneId) -> Option<&PaneMeta> {
        self.stores.pane_meta(pane)
    }

    /// Returns the top mode, stack depth, and prompt presence for `pane`, or
    /// `None` if it does not exist.
    pub fn pane_mode_info(&self, pane: PaneId) -> Option<PaneModeInfo> {
        mode_views::pane_mode_info(&self.stores, pane)
    }

    /// Resolves `clock-mode-colour` and `clock-mode-style` for `pane`, or
    /// `None` if `pane` does not exist.
    pub fn pane_clock_settings(&self, pane: PaneId, now_ms: u64) -> Option<PaneClockSettings> {
        let mut scratch = StyleScratch::new();
        self.pane_clock_settings_with_scratch(pane, now_ms, &mut scratch)
    }

    /// Same as [`Engine::pane_clock_settings`], reusing `scratch` to avoid
    /// temporary allocations.
    pub fn pane_clock_settings_with_scratch(
        &self,
        pane: PaneId,
        now_ms: u64,
        scratch: &mut StyleScratch,
    ) -> Option<PaneClockSettings> {
        mode_views::pane_clock_settings_with_scratch(&self.stores, pane, now_ms, scratch)
    }

    /// Resolves copy-mode styles, options, and settings for `pane`, or `None`
    /// if its top mode is not copy or view mode.
    pub fn pane_copy_view(&self, pane: PaneId, now_ms: u64) -> Option<PaneCopySettingsView<'_>> {
        let mut scratch = StyleScratch::new();
        self.pane_copy_view_with_scratch(pane, now_ms, &mut scratch)
    }

    /// Same as [`Engine::pane_copy_view`], reusing `scratch` to avoid
    /// temporary allocations.
    pub fn pane_copy_view_with_scratch(
        &self,
        pane: PaneId,
        now_ms: u64,
        scratch: &mut StyleScratch,
    ) -> Option<PaneCopySettingsView<'_>> {
        mode_views::pane_copy_view_with_scratch(&self.stores, pane, now_ms, scratch)
    }

    /// Returns `(word_separators, copy_mode_position_format)` for `pane` when
    /// its top mode is copy or view mode, or `None` otherwise.
    pub fn pane_copy_option_strings(&self, pane: PaneId) -> Option<(&[u8], &[u8])> {
        mode_views::pane_copy_option_strings(&self.stores, pane)
    }

    /// Builds draw data for `client`'s active status-line prompt into `out`.
    ///
    /// Returns `Ok(true)` if a prompt is active, or `Ok(false)` with `out`
    /// cleared if none is open. Passing `width == 0` uses the client's current
    /// width. Clears `out` on error.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError::ClientNotFound`] if `client` does not exist,
    /// or another [`ClientViewError`] if style or status expansion fails.
    pub fn build_client_prompt_view(
        &self,
        client: ClientId,
        now_ms: u64,
        width: u32,
        out: &mut PromptViewBuffer,
    ) -> Result<bool, ClientViewError> {
        mode_views::build_client_prompt_view(&self.stores, client, now_ms, width, out)
    }

    /// Builds draw data for `pane`'s active pane prompt (or switch-mode
    /// prompt) into `out`.
    ///
    /// Returns `Ok(true)` if a prompt is active, or `Ok(false)` if `pane` does
    /// not exist or has no prompt. Passing `0` for `width` or `height` uses
    /// the pane's current dimensions. Clears `out` on error.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] if style or prompt rendering fails.
    pub fn build_pane_prompt_view(
        &self,
        pane: PaneId,
        now_ms: u64,
        width: u32,
        height: u32,
        out: &mut PromptViewBuffer,
    ) -> Result<bool, ClientViewError> {
        mode_views::build_pane_prompt_view(&self.stores, pane, now_ms, width, height, out)
    }

    /// Builds draw data for an active chooser on `pane` into `out` without
    /// starting `#(...)` format jobs.
    ///
    /// Covers `choose-tree`, `choose-buffer`, `choose-client`, and
    /// `customize-mode`. Returns `Ok(true)` if a chooser is active, or
    /// `Ok(false)` otherwise. Passing `0` for `width` or `height` uses the
    /// pane's current dimensions. Clears `out` on error.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] if expansion needs on-demand pane facts
    /// ([`ExpandError::NeedFacts`]) or hits a rendering limit.
    pub fn build_pane_tree_view(
        &self,
        pane: PaneId,
        now_ms: u64,
        width: u32,
        height: u32,
        out: &mut TreeViewBuffer,
    ) -> Result<bool, ClientViewError> {
        self.build_pane_tree_view_with_facts(pane, now_ms, width, height, &[], out)
    }

    /// Same as [`Engine::build_pane_tree_view`], supplying caller-computed
    /// answers for on-demand pane facts.
    ///
    /// `facts` are used only for this call and never stored.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] if `facts` exceed bounds, more facts are
    /// needed ([`ExpandError::NeedFacts`]), or rendering hits a limit; clears
    /// `out` on error.
    pub fn build_pane_tree_view_with_facts(
        &self,
        pane: PaneId,
        now_ms: u64,
        width: u32,
        height: u32,
        facts: &[PaneFactAnswer<'_>],
        out: &mut TreeViewBuffer,
    ) -> Result<bool, ClientViewError> {
        out.clear();
        validate_expand_fact_answers(facts).map_err(ClientViewError::Expand)?;
        mode_views::build_pane_tree_view_with_facts(
            &self.stores,
            pane,
            now_ms,
            width,
            height,
            facts,
            view::ExpandJobMode::ReadOnly,
            out,
        )
    }

    /// Builds chooser draw data for `pane` into `out` and flushes any `#(...)`
    /// format job requests into `output`.
    ///
    /// Returns `Ok(true)` if a chooser is active, or `Ok(false)` otherwise. On
    /// error, clears `out` and discards staged format jobs. Updates
    /// [`Output::deadline`].
    ///
    /// # Errors
    ///
    /// Same as [`Engine::build_pane_tree_view`].
    pub fn build_pane_tree_view_with_output(
        &mut self,
        pane: PaneId,
        now_ms: u64,
        width: u32,
        height: u32,
        out: &mut TreeViewBuffer,
        output: &mut Output,
    ) -> Result<bool, ClientViewError> {
        self.build_pane_tree_view_with_output_and_facts(
            pane,
            now_ms,
            width,
            height,
            &[],
            out,
            output,
        )
    }

    /// Same as [`Engine::build_pane_tree_view_with_output`], supplying
    /// caller-computed answers for on-demand pane facts.
    ///
    /// # Errors
    ///
    /// Same as [`Engine::build_pane_tree_view_with_facts`]; clears `out` and
    /// discards staged format jobs on error.
    pub fn build_pane_tree_view_with_output_and_facts(
        &mut self,
        pane: PaneId,
        now_ms: u64,
        width: u32,
        height: u32,
        facts: &[PaneFactAnswer<'_>],
        out: &mut TreeViewBuffer,
        output: &mut Output,
    ) -> Result<bool, ClientViewError> {
        out.clear();
        let (now_ms, _) = self.clamp_time(now_ms);
        self.stores.now_ms = now_ms;
        validate_expand_fact_answers(facts).map_err(ClientViewError::Expand)?;
        self.stores.format_jobs.get_mut().begin_batch();
        let result = mode_views::build_pane_tree_view_with_facts(
            &self.stores,
            pane,
            now_ms,
            width,
            height,
            facts,
            view::ExpandJobMode::Stage,
            out,
        );
        self.ensure_format_job_tidy_armed(now_ms);
        if result.is_ok() {
            self.stores.format_jobs.get_mut().commit_batch();
            self.flush_format_jobs(now_ms, output);
        } else {
            self.stores.format_jobs.get_mut().discard_batch();
        }
        output.set_deadline(self.stores.deadlines.next_deadline());
        result
    }

    /// Builds draw data for an active switch-mode overlay on `pane` into
    /// `out`.
    ///
    /// Returns `Ok(true)` if switch mode is active on `pane`, or `Ok(false)`
    /// otherwise. Passing `0` for `width` or `height` uses the pane's current
    /// dimensions. Clears `out` on error.
    ///
    /// # Errors
    ///
    /// Returns [`ClientViewError`] if style or row rendering fails.
    pub fn build_pane_switch_view(
        &self,
        pane: PaneId,
        now_ms: u64,
        width: u32,
        height: u32,
        out: &mut SwitchViewBuffer,
    ) -> Result<bool, ClientViewError> {
        mode_views::build_pane_switch_view(&self.stores, pane, now_ms, width, height, out)
    }

    /// Expands a tmux `#{...}` format `template` for `target`, appending the
    /// result to `out`.
    ///
    /// Expands `strftime` directives using `now_ms` and reads cached `#(...)`
    /// job output without starting new jobs. Returns any [`Difference`]
    /// records triggered during expansion.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_engine::{Engine, FormatTarget};
    /// # use multiplexer_engine::{
    /// #     Caller, CompletionOutcome, Input, Output, RequestKind,
    /// # };
    /// # use multiplexer_state::Limits;
    /// # let limits = Limits {
    /// #     sessions: 4,
    /// #     windows: 8,
    /// #     links: 8,
    /// #     panes: 16,
    /// #     panes_per_window: 8,
    /// #     queue_depth: 32,
    /// # };
    /// # let mut engine = Engine::try_new(limits)?;
    /// # let mut output = Output::new();
    /// # engine.submit(
    /// #     1_000,
    /// #     Input::Command {
    /// #         client: None,
    /// #         caller: Caller::empty(),
    /// #         arguments: &[b"new-session", b"-d", b"-s", b"work", b"sh"],
    /// #     },
    /// #     &mut output,
    /// # );
    /// # let start = output
    /// #     .requests()
    /// #     .iter()
    /// #     .find(|req| matches!(req.kind, RequestKind::StartPane { .. }))
    /// #     .expect("StartPane request")
    /// #     .id;
    /// # output.clear();
    /// # engine.submit(
    /// #     1_001,
    /// #     Input::Completion {
    /// #         request: start,
    /// #         outcome: CompletionOutcome::Started { pid: 42 },
    /// #     },
    /// #     &mut output,
    /// # );
    ///
    /// let target = FormatTarget {
    ///     session: engine.state().session_by_name(b"work"),
    ///     ..FormatTarget::empty()
    /// };
    /// let mut out = Vec::new();
    /// let diffs = engine.expand_format_into(
    ///     1_002,
    ///     b"#{session_name}:#{session_windows}",
    ///     target,
    ///     &mut out,
    /// )?;
    /// assert_eq!(out, b"work:1");
    /// assert_eq!(diffs, Vec::new());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`ExpandError::NeedFacts`] if `template` requires on-demand
    /// pane facts, or another [`ExpandError`] on syntax or limit errors.
    pub fn expand_format_into(
        &self,
        now_ms: u64,
        template: &[u8],
        target: FormatTarget<'_>,
        out: &mut Vec<u8>,
    ) -> Result<Vec<Difference>, ExpandError> {
        self.expand_format_with_facts(now_ms, template, target, &[], out)
    }

    /// Same as [`Engine::expand_format_into`], supplying caller-computed
    /// answers for on-demand pane facts.
    ///
    /// `facts` are used only for this call and never stored.
    ///
    /// # Errors
    ///
    /// Returns [`ExpandError`] if `facts` exceed bounds, additional facts are
    /// needed ([`ExpandError::NeedFacts`]), or expansion fails.
    pub fn expand_format_with_facts(
        &self,
        now_ms: u64,
        template: &[u8],
        target: FormatTarget<'_>,
        facts: &[PaneFactAnswer<'_>],
        out: &mut Vec<u8>,
    ) -> Result<Vec<Difference>, ExpandError> {
        validate_expand_fact_answers(facts)?;
        let mut refs = self.stores.store_refs();
        refs.job_read_only = true;
        refs.job_client = target.client;
        refs.resolved_answers = facts;
        let flags = multiplexer_format::Flags {
            time: true,
            ..multiplexer_format::Flags::PLAIN
        };
        let fixes = self.stores.format.borrow_mut().expand_into_with_flags(
            template,
            refs,
            target,
            &[],
            &[],
            flags,
            now_ms,
            out,
        )?;
        Ok(fixes.iter().map(|fix| Difference::new(fix.id())).collect())
    }

    /// Checks internal consistency across state, options, environments, and
    /// pane metadata.
    ///
    /// # Errors
    ///
    /// Returns [`EngineInvariantError`] describing the first broken invariant.
    pub fn check_invariants(&self) -> Result<(), EngineInvariantError> {
        self.stores.check_invariants()
    }

    /// Returns `(width, height)` in cells from `session`'s `default-size`
    /// option, clamped to window limits, or `(80, 24)` when unset or invalid.
    pub fn default_window_size(&self, session: SessionId) -> (u32, u32) {
        clients::default_window_size(&self.stores, session)
    }
}

fn resolve_window_theme(stores: &Stores, window: WindowId) -> Option<ClientTheme> {
    let mut sessions = Vec::new();
    stores.state.collect_window_sessions(window, &mut sessions);
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let mut found_light = false;
    let mut found_dark = false;
    for cid in clients {
        let Some(cs) = stores.client_store.get(cid) else {
            continue;
        };
        if cs.flags.intersects(ClientFlags::UNATTACHED_FLAGS) {
            continue;
        }
        let Some(sid) = stores.state.client(cid).and_then(|c| c.session) else {
            continue;
        };
        if !sessions.contains(&sid) {
            continue;
        }
        match cs.theme {
            Some(ClientTheme::Light) => found_light = true,
            Some(ClientTheme::Dark) => found_dark = true,
            None => {}
        }
    }
    if found_dark && !found_light {
        Some(ClientTheme::Dark)
    } else if found_light && !found_dark {
        Some(ClientTheme::Light)
    } else {
        None
    }
}
