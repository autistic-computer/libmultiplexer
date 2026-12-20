use std::collections::VecDeque;

use multiplexer_state::{Limits, LimitsError, PaneId, SessionId, WindowId, find::FindState};

use crate::{
    context::Scratch,
    hooks::{self, HookMonitorSpec, HookScope},
    io::{ClientBytesKind, ClientKind, Output, Reply, ReplyKind, Request, RequestKind},
    modes::KeyStepResult,
    stores::{EngineStartup, HostInfo, Stores},
    view::MouseViewScratch,
};

use super::{CommandQueues, Engine};

impl Engine {
    /// Creates an engine with `limits` and [`EngineStartup::default`].
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] when any capacity in `limits` is zero or above
    /// its crate maximum.
    pub fn try_new(limits: Limits) -> Result<Self, LimitsError> {
        Self::try_new_with_startup(limits, &EngineStartup::default())
    }

    /// Creates an engine with explicit `limits` and startup settings.
    ///
    /// Set [`EngineStartup::time_zone`] (or `TZ` in
    /// [`EngineStartup::global_environment`]) if you use tmux's default
    /// `status-format`, so `strftime` directives can expand.
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] when any capacity in `limits` is zero or above
    /// its crate maximum.
    pub fn try_new_with_startup(
        limits: Limits,
        startup: &EngineStartup,
    ) -> Result<Self, LimitsError> {
        let stores = Stores::try_new(limits, startup)?;
        Ok(Self {
            stores,
            queues: CommandQueues::new(limits.queue_depth as usize),
            hook_stage: VecDeque::new(),
            deferred_callbacks: VecDeque::new(),
            background_jobs: Vec::new(),
            delayed_jobs: Vec::new(),
            active_editors: Vec::new(),
            pending_customize_shells: Vec::new(),
            pending_async_evals: Vec::new(),
            deferred_chooser_rebuilds: Vec::new(),
            next_command_id: 0,
            next_request_id: 0,
            next_group_id: 1,
            latest_time_ms: 0,
            dropped_hooks: 0,
            dropped_silence_timers: 0,
            scratch: Scratch::with_session_capacity(limits.sessions as usize),
            due_scratch: Vec::new(),
            status_redraw_clients_scratch: Vec::new(),
            check_modes_panes_scratch: Vec::new(),
            async_chooser_redraw_only: false,
            mouse_view_scratch: Box::new(MouseViewScratch::new()),
            key_step_scratch: KeyStepResult::default(),
            server_stopped: false,
            cli_raw_buffer_source: None,
            cli_client_exited: false,
            next_cli_caller: 0,
        })
    }

    /// Replaces the host identity used for `TMUX`, server format variables,
    /// and `server-access` ownership checks.
    ///
    /// Updating [`HostInfo::uid`] immediately updates the server owner in the
    /// access control list.
    pub fn set_host_info(&mut self, info: HostInfo) {
        self.stores.client_store.acl.sync_owner(info.uid);
        self.stores.host_info = info;
    }

    /// Enables drive-qualified paths and network shares for a Windows host.
    ///
    /// By default only a leading slash marks an absolute path. Set this before
    /// submitting commands to keep a drive or share separate from the caller's
    /// directory. A drive-relative name such as `C:log` remains relative.
    pub const fn set_windows_paths(&mut self, enabled: bool) {
        self.stores.paths = if enabled {
            crate::stores::Paths::Windows
        } else {
            crate::stores::Paths::Unix
        };
    }

    /// Sets the host's maximum grid width, height and total cell count.
    ///
    /// Set this before connecting clients or creating sessions. An explicit
    /// resize that would exceed a limit fails before changing the layout.
    /// Automatic sizing keeps the old size when no such resize fits. Existing
    /// grids are left alone. By default only the library's limits apply.
    pub const fn set_grid_limit(&mut self, columns: u32, rows: u32, cells: u32) {
        self.stores.grid_limit = Some((columns, rows, cells));
    }

    /// Registers or replaces a periodic hook monitor in `scope` and arms its
    /// timer.
    ///
    /// Replaces any existing monitor with the same name in `scope`. When
    /// `truth_only` is `true`, the monitor fires only on truthy/falsy
    /// transitions rather than every value change.
    ///
    /// # Errors
    ///
    /// Returns an error message if [`HOOK_MONITORS_MAX`] or the deadline queue
    /// is full, or monitor ids are exhausted.
    ///
    /// [`HOOK_MONITORS_MAX`]: crate::HOOK_MONITORS_MAX
    pub fn set_hook_monitor(
        &mut self,
        scope: HookScope,
        spec: HookMonitorSpec,
        session: Option<SessionId>,
        truth_only: bool,
        now_ms: u64,
    ) -> Result<(), Vec<u8>> {
        let (now_ms, _) = self.clamp_time(now_ms);
        self.stores.hooks.set_monitor(
            scope.to_node(),
            spec,
            FindState::empty(),
            session,
            truth_only,
            now_ms,
            &mut self.stores.deadlines,
        )
    }

    /// Applies an option command directly against the given targets without
    /// queuing.
    ///
    /// Resets silence alert timers when `monitor-silence` changes and prunes
    /// unset hook monitors.
    ///
    /// # Errors
    ///
    /// Returns an error message if parsing or option execution fails, or if
    /// the command is not supported by direct option setup.
    pub fn apply_option_setup(
        &mut self,
        now_ms: u64,
        session: Option<SessionId>,
        window: Option<WindowId>,
        pane: Option<PaneId>,
        arguments: &[&[u8]],
    ) -> Result<(), Vec<u8>> {
        let (now_ms, _) = self.clamp_time(now_ms);
        hooks::apply_option_setup(&mut self.stores, now_ms, session, window, pane, arguments)
    }

    /// Marks the start of loading a startup configuration file.
    ///
    /// While open, commands submitted with `client: None` run without a CLI
    /// client and collect config errors for [`Engine::finish_startup_config`].
    pub const fn begin_startup_config(&mut self) {
        self.stores.set_cfg_finished(false);
    }

    /// Marks the end of startup configuration loading and flushes collected
    /// config errors into `output`.
    ///
    /// If the first connected client is a control client, each error is
    /// emitted as a `%config-error` [`RequestKind::ClientBytes`]; otherwise
    /// all error lines are emitted together as one unindexed [`ReplyKind::Ok`].
    pub fn finish_startup_config(&mut self, output: &mut Output) {
        self.stores.set_cfg_finished(true);
        let causes = self.stores.drain_cfg_causes();
        if causes.is_empty() {
            return;
        }
        let control_client = self
            .stores
            .clients
            .first()
            .filter(|meta| meta.kind == ClientKind::Control)
            .map(|meta| meta.id);
        if let Some(client) = control_client {
            for cause in causes {
                let mut data = Vec::with_capacity(b"%config-error ".len() + cause.len());
                data.extend_from_slice(b"%config-error ");
                data.extend_from_slice(&cause);
                let id = self.allocate_request_id();
                output.push_request(Request {
                    id,
                    kind: RequestKind::ClientBytes {
                        client,
                        kind: ClientBytesKind::Control,
                        data,
                    },
                });
            }
        } else {
            output.push_reply(Reply {
                command: None,
                kind: ReplyKind::Ok { lines: causes },
            });
        }
    }
}
