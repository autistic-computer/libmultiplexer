use std::mem;

use multiplexer_state::{ClientId, PaneId};

use crate::{
    alerts, clients,
    deadline::DeadlineTag,
    hooks,
    io::{Output, RedrawScope, Reply, ReplyKind, Request, RequestKind},
    modes::expire_display_panes,
};

use super::{AsyncEvalTarget, Engine};

impl Engine {
    pub(super) fn submit_deadline(&mut self, now_ms: u64, output: &mut Output) {
        self.stores.alerts.advance_activity_pass();
        self.stores
            .deadlines
            .drain_due(now_ms, &mut self.due_scratch);
        let due = mem::take(&mut self.due_scratch);
        alerts::on_deadlines_due(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            &due,
            output,
        );
        let needed_monitors =
            hooks::on_deadlines_due(&mut self.stores, &mut self.hook_stage, now_ms, &due);
        for (monitor_id, queries) in needed_monitors {
            self.start_async_fact_eval(
                AsyncEvalTarget::HookMonitor(monitor_id),
                queries,
                false,
                output,
            );
        }
        self.flush_hook_stage_and_woken(output);
        let mut handled_reply = false;
        for entry in &due {
            if self.dispatch_due_deadline(entry, now_ms, output) {
                handled_reply = true;
            }
        }
        self.due_scratch = due;
        self.due_scratch.clear();
        hooks::settle_non_command_events(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            false,
            output,
        );
        self.flush_hook_stage_and_woken(output);
        self.purge_dead_clients(output);
        if handled_reply {
            output.push_reply(Reply {
                command: None,
                kind: ReplyKind::Ok { lines: Vec::new() },
            });
        }
        self.drain_if_ready(now_ms, output);
    }

    fn dispatch_due_deadline(
        &mut self,
        entry: &crate::deadline::DeadlineEntry,
        now_ms: u64,
        output: &mut Output,
    ) -> bool {
        match entry.tag {
            DeadlineTag::ControlSubscription => {
                let client = ClientId::new(entry.target_id);
                if let Err(queries) = clients::evaluate_client_subscriptions(
                    &mut self.stores,
                    output,
                    &mut self.next_request_id,
                    client,
                    now_ms,
                ) {
                    self.start_async_fact_eval(
                        AsyncEvalTarget::ControlSubscription(client),
                        queries,
                        false,
                        output,
                    );
                }
                true
            }
            DeadlineTag::DelayedJob => {
                self.fire_delayed_job(now_ms, entry.id, output);
                false
            }
            DeadlineTag::DisplayPanes => {
                expire_display_panes(
                    &mut self.stores,
                    output,
                    &mut self.next_request_id,
                    PaneId::new(entry.target_id),
                );
                true
            }
            DeadlineTag::KeyRepeat => {
                self.fire_key_repeat_deadline(ClientId::new(entry.target_id), now_ms, output)
            }
            DeadlineTag::ScrollbarAutoHide => {
                self.expire_scrollbar_auto_hide(PaneId::new(entry.target_id), output);
                true
            }
            DeadlineTag::MessageTimeout => {
                self.expire_message_timeout(ClientId::new(entry.target_id), output);
                true
            }
            DeadlineTag::FormatJobTidy => {
                let now_sec = i64::try_from(now_ms / 1_000).unwrap_or(i64::MAX);
                let cancelled = self.stores.format_jobs.get_mut().tidy(now_sec);
                self.stores.format_jobs.get_mut().set_tidy_armed(false);
                self.emit_cancelled_format_jobs(&cancelled, output);
                self.ensure_format_job_tidy_armed(now_ms);
                true
            }
            DeadlineTag::StatusInterval => {
                self.fire_status_interval_deadline(ClientId::new(entry.target_id), now_ms, output);
                true
            }
            DeadlineTag::FormatCycle => {
                self.fire_format_cycle_deadline(ClientId::new(entry.target_id), output);
                true
            }
            DeadlineTag::SilenceAlert
            | DeadlineTag::HookMonitor
            | DeadlineTag::LockTimeout
            | DeadlineTag::WindowNameCheck => false,
        }
    }

    fn fire_status_interval_deadline(&mut self, cid: ClientId, now_ms: u64, output: &mut Output) {
        let Some(session) = self.stores.state.client(cid).and_then(|c| c.session) else {
            return;
        };
        if !self.stores.client_has_message_or_prompt(cid) {
            self.stores.mark_status_client(cid);
            if !self.stores.client_is_control_or_suspended(cid) {
                let request_id = self.allocate_request_id();
                output.push_request(Request {
                    id: request_id,
                    kind: RequestKind::RedrawClient {
                        client: cid,
                        scope: RedrawScope::Status,
                    },
                });
            }
        }
        if let Some(interval_ms) = self.stores.status_interval_ms(session) {
            self.stores
                .deadlines
                .arm_status_interval(cid.raw(), now_ms.saturating_add(interval_ms));
        }
    }

    fn fire_format_cycle_deadline(&mut self, cid: ClientId, output: &mut Output) {
        if self
            .stores
            .state
            .client(cid)
            .and_then(|c| c.session)
            .is_none()
        {
            return;
        }
        if !self.stores.client_has_message_or_prompt(cid) {
            self.stores.mark_status_client(cid);
            if !self.stores.client_is_control_or_suspended(cid) {
                let request_id = self.allocate_request_id();
                output.push_request(Request {
                    id: request_id,
                    kind: RequestKind::RedrawClient {
                        client: cid,
                        scope: RedrawScope::Status,
                    },
                });
            }
        }
    }

    fn expire_message_timeout(&mut self, cid: ClientId, output: &mut Output) {
        self.stores.clear_client_message_and_maybe_unfreeze(cid);
        let request_id = self.allocate_request_id();
        output.push_request(Request {
            id: request_id,
            kind: RequestKind::RedrawClient {
                client: cid,
                scope: RedrawScope::All,
            },
        });
    }
}
