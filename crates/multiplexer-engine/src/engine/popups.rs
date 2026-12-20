use multiplexer_lang::CommandKind;
use multiplexer_state::ClientId;

use crate::{
    clients,
    context::{InstalledPopup, QueueClient},
    hooks,
    io::{Output, PaneExitStatus, PopupFact, RedrawScope, Reply, ReplyKind, RequestKind},
    modes::{PopupHostState, PromptOwner, apply_popup_fact, on_popup_exited},
};

use super::settle::push_error_reply;
use super::{Engine, QueueWait, SettledCommand, WaitingPopup, WaitingPrompt};

impl Engine {
    pub(super) fn drain_closed_popups(&mut self, output: &mut Output) -> bool {
        let mut resumed = false;
        for (popup_client, status) in self.stores.modes.take_closed_popups() {
            resumed |= self.release_waiting_popup(popup_client, status, output);
        }
        resumed
    }

    pub(super) fn release_stale_waiting_prompt(&mut self, output: &mut Output) {
        let _ = self.drain_closed_popups(output);
        let modes = &self.stores.modes;
        let released = self.queues.take_prompts_matching(|wp| match wp.owner {
            PromptOwner::Client(cid) => !modes.has_client_prompt(cid),
            PromptOwner::Pane(pid) => !modes.has_pane_prompt(pid),
        });
        for wp in released {
            if self.client_is_alive(wp.client) {
                output.push_reply(Reply {
                    command: wp.id,
                    kind: ReplyKind::Ok { lines: Vec::new() },
                });
            }
        }
        let stale_popups = self
            .queues
            .take_popups_matching(|wp| !self.stores.modes.has_client_popup(wp.popup_client));
        for wp in stale_popups {
            self.deliver_popup_wait_reply(&wp, 129, output);
        }
    }

    pub(super) fn release_waiting_popup(
        &mut self,
        popup_client: ClientId,
        status: u32,
        output: &mut Output,
    ) -> bool {
        let released = self
            .queues
            .take_popups_matching(|wp| wp.popup_client == popup_client);
        let any = !released.is_empty();
        for wp in released {
            self.deliver_popup_wait_reply(&wp, status, output);
        }
        any
    }

    fn deliver_popup_wait_reply(&self, wp: &WaitingPopup, status: u32, output: &mut Output) {
        if !self.client_is_alive(wp.client) {
            return;
        }
        let unattached = match wp.exec_client {
            QueueClient::Cli(_) => true,
            QueueClient::Connected(cid) | QueueClient::Lent(cid) => self
                .stores
                .state
                .client(cid)
                .is_none_or(|c| c.session.is_none()),
            QueueClient::None => false,
        };
        let kind = if unattached && status != 0 {
            ReplyKind::ExitStatus {
                lines: Vec::new(),
                status,
            }
        } else {
            ReplyKind::Ok { lines: Vec::new() }
        };
        output.push_reply(Reply {
            command: wp.id,
            kind,
        });
    }

    pub(super) fn submit_popup_exited(
        &mut self,
        now_ms: u64,
        client: ClientId,
        status: PaneExitStatus,
        output: &mut Output,
    ) {
        if self.stores.state.client(client).is_none() {
            return;
        }
        if let Some(exit_code) = on_popup_exited(
            &mut self.stores,
            client,
            status,
            output,
            &mut self.next_request_id,
        ) {
            let _ = self.release_waiting_popup(client, exit_code, output);
        }
        if self.stores.modes.has_events() {
            hooks::settle_non_command_events(
                &mut self.stores,
                &mut self.hook_stage,
                &mut self.next_request_id,
                now_ms,
                false,
                output,
            );
            self.flush_hook_stage_and_woken(output);
        }
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_popup_fact(
        &mut self,
        client: ClientId,
        fact: PopupFact,
        output: &mut Output,
    ) {
        if self.stores.state.client(client).is_none() {
            push_error_reply(
                output,
                None,
                format!("can't find client: {client}").into_bytes(),
            );
            return;
        }
        let _ = apply_popup_fact(&mut self.stores, client, fact);
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
    }

    pub(super) fn finish_command_done_prompt(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        owner: PromptOwner,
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
        self.finish_guard_and_resizes(frame.guard.take(), false, output);
        self.queues.set_wait(
            frame.queue_key(),
            QueueWait::Prompt(WaitingPrompt {
                owner,
                id: frame.id,
                client: frame.client,
                queue_client: frame.queue_client,
                caller: frame.caller.clone(),
                event_key: frame.event_key,
                shared_current: frame.shared_current.clone(),
            }),
        );
    }

    pub(super) fn finish_command_done_popup(
        &mut self,
        now_ms: u64,
        frame: &mut SettledCommand,
        popup_client: ClientId,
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
        self.finish_guard_and_resizes(frame.guard.take(), false, output);
        self.queues.set_wait(
            frame.queue_key(),
            QueueWait::Popup(WaitingPopup {
                popup_client,
                id: frame.id,
                client: frame.client,
                exec_client: frame.exec_client,
            }),
        );
    }

    pub(super) fn cleanup_failed_wait_popup(&mut self, frame: &SettledCommand) {
        if let Some(installed) = frame.installed_popup {
            if self
                .stores
                .modes
                .client_popup(installed.client)
                .is_some_and(|p| p.open_id == installed.open_id)
            {
                let _ = self.stores.modes.take_client_popup(installed.client);
            }
            return;
        }
        if frame.command.kind != CommandKind::DisplayPopup {
            return;
        }
        if let Some(tc) = frame.target_client
            && self.stores.modes.client_popup(tc).is_some_and(|p| {
                matches!(
                    p.host_state,
                    PopupHostState::CheckingShell | PopupHostState::Opening
                )
            })
        {
            let _ = self.stores.modes.take_client_popup(tc);
        }
    }

    pub(super) fn cleanup_dropped_wait_popup(
        &mut self,
        installed: InstalledPopup,
        output: &mut Output,
    ) {
        if self.stores.state.client(installed.client).is_none() {
            return;
        }
        if self
            .stores
            .modes
            .client_popup(installed.client)
            .is_none_or(|popup| popup.open_id != installed.open_id)
        {
            return;
        }
        if let Some(popup) = self.stores.modes.take_client_popup(installed.client) {
            if popup.needs_host_close() {
                clients::emit_request(
                    output,
                    &mut self.next_request_id,
                    RequestKind::ClosePopup {
                        client: installed.client,
                    },
                );
            }
            clients::emit_request(
                output,
                &mut self.next_request_id,
                RequestKind::RedrawClient {
                    client: installed.client,
                    scope: RedrawScope::All,
                },
            );
        }
    }
}
