use multiplexer_state::{ClientId, SessionId, WindowId};

use crate::{
    clients::{self, AdmittedPeer, ClientFlags},
    hooks,
    io::{
        ACCOUNT_NAME_BYTES_MAX, ClientKind, ClientPeer, ClientTheme, Difference, Output,
        RedrawScope, Reply, ReplyKind, Request, RequestKind, TerminalFeatures,
    },
    modes::{DIFF_POPUP_FOCUS_DOES_NOT_CLOSE_ANY_KEY, PopupCloseAnyKey, PromptOwner},
    stores::ClientMeta,
};

use super::Engine;
use super::settle::push_error_reply;

impl Engine {
    fn admit_client_peer<'a>(&self, peer: ClientPeer<'a>) -> Result<AdmittedPeer<'a>, Vec<u8>> {
        match peer {
            ClientPeer::ServerOwner => Ok(AdmittedPeer::ServerOwner),
            ClientPeer::Unknown => Err(b"access not allowed".to_vec()),
            ClientPeer::Credentials { uid, gid, user } => {
                if let Some(raw_user) = user
                    && raw_user.len() > ACCOUNT_NAME_BYTES_MAX
                {
                    return Err(format!(
                        "account name too long (max {ACCOUNT_NAME_BYTES_MAX} bytes)"
                    )
                    .into_bytes());
                }
                let Some(access) = self.stores.client_store.acl.check(uid, gid) else {
                    return Err(b"access not allowed".to_vec());
                };
                Ok(AdmittedPeer::Credentials {
                    uid,
                    gid,
                    user,
                    access,
                })
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "carries all client connection fields from Input"
    )]
    pub(super) fn submit_client_connected(
        &mut self,
        now_ms: u64,
        name: &[u8],
        tty: &[u8],
        kind: ClientKind,
        session: Option<SessionId>,
        width: u32,
        height: u32,
        features: TerminalFeatures,
        peer: ClientPeer<'_>,
        output: &mut Output,
    ) {
        if !self.stores.fits_grid(width, height) {
            push_error_reply(output, None, b"terminal grid too large".to_vec());
            return;
        }
        let peer = match self.admit_client_peer(peer) {
            Ok(peer) => peer,
            Err(message) => {
                push_error_reply(output, None, message);
                return;
            }
        };
        let Ok(id) = self.stores.state.allocate_client_id() else {
            push_error_reply(output, None, b"client ids exhausted".to_vec());
            return;
        };
        if let Err(error) =
            self.stores
                .state
                .connect_client(id, name.to_vec(), tty.to_vec(), session, now_ms)
        {
            push_error_reply(output, None, error.to_string().into_bytes());
            return;
        }
        self.stores.insert_client_meta(ClientMeta {
            id,
            kind,
            width,
            height,
            features,
            last_session: None,
            key_table: b"root".to_vec(),
            repeating: false,
        });
        self.queues.init_client(id);
        self.stores.modes.init_client(id);
        clients::on_client_connected(
            &mut self.stores,
            &mut self.next_request_id,
            id,
            kind,
            session,
            features,
            peer,
            now_ms,
            output,
        );
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::ClientConnected { client: id },
        });
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            false,
            output,
        );
        self.flush_hook_stage_and_woken(output);
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_client_attached(
        &mut self,
        now_ms: u64,
        client: ClientId,
        session: SessionId,
        output: &mut Output,
    ) {
        let previous = self.stores.state.client(client).and_then(|c| c.session);
        if let Err(error) = self.stores.state.attach_client(client, session, now_ms) {
            push_error_reply(output, None, error.to_string().into_bytes());
            return;
        }
        if let Some(meta) = self.stores.client_meta_mut(client)
            && previous != Some(session)
        {
            meta.last_session = previous;
        }
        clients::on_client_attached(
            &mut self.stores,
            &mut self.next_request_id,
            client,
            session,
            now_ms,
            output,
        );
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            true,
            output,
        );
        self.flush_hook_stage_and_woken(output);
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_client_resized(
        &mut self,
        now_ms: u64,
        client: ClientId,
        width: u32,
        height: u32,
        output: &mut Output,
    ) {
        if !self.stores.fits_grid(width, height) {
            push_error_reply(output, None, b"terminal grid too large".to_vec());
            return;
        }
        if clients::is_control_client(&self.stores, client) {
            output.push_reply(Reply {
                command: None,
                kind: ReplyKind::Ok { lines: Vec::new() },
            });
            return;
        }
        let Some(meta) = self.stores.client_meta_mut(client) else {
            push_error_reply(
                output,
                None,
                format!("can't find client: {client}").into_bytes(),
            );
            return;
        };
        let (old_width, old_height) = (meta.width, meta.height);
        meta.width = width;
        meta.height = height;
        self.recalculate_client_size(now_ms, client, output);
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
        hooks::on_client_resized(
            &mut self.stores,
            &mut self.hook_stage,
            now_ms,
            client,
            old_width,
            old_height,
            width,
            height,
        );
        self.flush_hook_stage_and_woken(output);
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_client_resumed(
        &mut self,
        now_ms: u64,
        client: ClientId,
        output: &mut Output,
    ) {
        let Some(state) = self.stores.client_store.get_mut(client) else {
            push_error_reply(
                output,
                None,
                format!("can't find client: {client}").into_bytes(),
            );
            return;
        };
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
        if !state.flags.contains(ClientFlags::SUSPENDED) {
            return;
        }
        state.flags.remove(ClientFlags::SUSPENDED);
        let Some(session) = self.stores.state.client(client).and_then(|c| c.session) else {
            return;
        };
        self.stores.state.touch_client_activity(client, now_ms);
        drop(self.stores.state.touch_session_activity(session, now_ms));
        clients::emit_request(
            output,
            &mut self.next_request_id,
            RequestKind::RedrawClient {
                client,
                scope: RedrawScope::All,
            },
        );
        self.recalculate_client_size(now_ms, client, output);
        self.flush_hook_stage_and_woken(output);
        self.drain_if_ready(now_ms, output);
    }

    fn recalculate_client_size(&mut self, now_ms: u64, client: ClientId, output: &mut Output) {
        clients::on_client_resized(&mut self.stores, &mut self.next_request_id, client, output);
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
        if self.stores.state.has_pending_events() {
            self.stores.reconcile_events_phase1(now_ms);
            self.stores.reconcile_events_phase3();
        }
    }

    pub(super) fn submit_client_disconnected(
        &mut self,
        now_ms: u64,
        client: ClientId,
        output: &mut Output,
    ) {
        self.stores.set_defer_pruning(true);
        if let Err(error) = self.stores.state.disconnect_client(client) {
            self.stores.set_defer_pruning(false);
            push_error_reply(output, None, error.to_string().into_bytes());
            return;
        }
        self.stores.remove_client_meta(client);
        let cancelled = self.stores.format_jobs.get_mut().lost_client(client);
        self.emit_cancelled_format_jobs(&cancelled, output);
        clients::on_client_disconnected(
            &mut self.stores,
            &mut self.next_request_id,
            client,
            output,
        );
        self.purge_dead_client(client, output);
        let released = self
            .queues
            .take_prompts_matching(|wp| wp.owner == PromptOwner::Client(client));
        for wp in released {
            if self.client_is_alive(wp.client) {
                output.push_reply(Reply {
                    command: wp.id,
                    kind: ReplyKind::Ok { lines: Vec::new() },
                });
            }
        }
        self.drain_closed_popups(output);
        self.release_waiting_popup(client, 129, output);
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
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
        self.drain_if_ready(now_ms, output);
    }

    fn dispatch_client_focus_hooks(
        &mut self,
        now_ms: u64,
        client: ClientId,
        cur_window: Option<WindowId>,
        focused: bool,
    ) {
        if focused {
            hooks::fire_client_focus(
                &mut self.stores,
                &mut self.hook_stage,
                now_ms,
                client,
                true,
                false,
            );
            if let Some(win) = cur_window {
                hooks::update_window_focus(
                    &mut self.stores,
                    &mut self.hook_stage,
                    now_ms,
                    win,
                    false,
                );
            }
        } else {
            if let Some(win) = cur_window {
                hooks::update_window_focus(
                    &mut self.stores,
                    &mut self.hook_stage,
                    now_ms,
                    win,
                    false,
                );
            }
            hooks::fire_client_focus(
                &mut self.stores,
                &mut self.hook_stage,
                now_ms,
                client,
                false,
                false,
            );
        }
    }

    pub(super) fn submit_client_focus(
        &mut self,
        now_ms: u64,
        client: ClientId,
        focused: bool,
        output: &mut Output,
    ) {
        let Some(client_snap) = self.stores.state.client(client) else {
            push_error_reply(
                output,
                None,
                format!("can't find client: {client}").into_bytes(),
            );
            return;
        };
        let cur_window = client_snap.session.and_then(|sid| {
            let sess = self.stores.state.session(sid)?;
            self.stores
                .state
                .window_link(sid, sess.current_window_index)
                .map(|link| link.window)
        });
        if self
            .stores
            .modes
            .client_popup(client)
            .is_some_and(|p| !p.is_running() && p.close_any_key == PopupCloseAnyKey::Enabled)
        {
            output.push_difference(Difference::new(DIFF_POPUP_FOCUS_DOES_NOT_CLOSE_ANY_KEY));
        }
        if let Some(cs) = self.stores.client_store.get_mut(client) {
            if focused {
                cs.flags.insert(ClientFlags::FOCUSED);
            } else {
                cs.flags.remove(ClientFlags::FOCUSED);
            }
        }
        self.dispatch_client_focus_hooks(now_ms, client, cur_window, focused);
        self.flush_hook_stage_and_woken(output);
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_client_theme(
        &mut self,
        now_ms: u64,
        client: ClientId,
        theme: ClientTheme,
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
        let should_query_colours = self
            .stores
            .client_meta(client)
            .is_some_and(|meta| meta.kind == ClientKind::Terminal)
            && self
                .stores
                .client_store
                .get(client)
                .is_some_and(|cs| cs.tty_started);
        let changed = clients::set_client_theme(&mut self.stores, client, theme);
        hooks::fire_client_theme(
            &mut self.stores,
            &mut self.hook_stage,
            now_ms,
            client,
            theme,
            false,
        );
        if changed {
            let request_id = self.allocate_request_id();
            output.push_request(Request {
                id: request_id,
                kind: RequestKind::RedrawClient {
                    client,
                    scope: RedrawScope::All,
                },
            });
            self.notify_session_panes_theme(client);
        }
        if should_query_colours {
            let request_id = self.allocate_request_id();
            output.push_request(Request {
                id: request_id,
                kind: RequestKind::QueryTerminalColours { client },
            });
        }
        self.flush_hook_stage_and_woken(output);
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
        self.drain_if_ready(now_ms, output);
    }

    fn notify_session_panes_theme(&mut self, client: ClientId) {
        let Some(sid) = self.stores.state.client(client).and_then(|c| c.session) else {
            return;
        };
        let mut links = Vec::new();
        self.stores.state.collect_session_links(sid, &mut links);
        let mut seen_windows: Vec<WindowId> = Vec::new();
        let mut pane_ids = Vec::new();
        for link in links {
            if seen_windows.contains(&link.window) {
                continue;
            }
            seen_windows.push(link.window);
            let Some(theme) = self.window_theme(link.window) else {
                continue;
            };
            pane_ids.clear();
            self.stores
                .state
                .collect_window_panes(link.window, &mut pane_ids);
            for &pid in &pane_ids {
                let should_send = self.stores.pane_meta(pid).is_some_and(|meta| {
                    meta.dead_status.is_none()
                        && meta.terminal_modes.theme_updates
                        && meta.last_theme != Some(theme)
                });
                if should_send {
                    if let Some(meta) = self.stores.pane_meta_mut(pid) {
                        meta.last_theme = Some(theme);
                    }
                    let seq = match theme {
                        ClientTheme::Light => b"\x1b[?997;2n".to_vec(),
                        ClientTheme::Dark => b"\x1b[?997;1n".to_vec(),
                    };
                    self.stores.pending_pane_writes.push((pid, seq));
                }
            }
        }
    }

    fn next_client_exit(&self) -> Option<ClientId> {
        if self.queues.holds_client_exits() {
            return None;
        }
        clients::first_exiting_client(&self.stores)
    }

    pub(super) fn has_client_exit_ready(&self) -> bool {
        !self.server_stopped && self.next_client_exit().is_some()
    }

    pub(super) fn complete_next_client_exit(&mut self, now_ms: u64, output: &mut Output) -> bool {
        let Some(client) = self.next_client_exit() else {
            return false;
        };
        self.stores.set_defer_pruning(true);
        clients::complete_client_exit(&mut self.stores, output, &mut self.next_request_id, client);
        let cancelled = self.stores.format_jobs.get_mut().lost_client(client);
        self.emit_cancelled_format_jobs(&cancelled, output);
        self.purge_dead_clients(output);
        self.drain_closed_popups(output);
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
}
