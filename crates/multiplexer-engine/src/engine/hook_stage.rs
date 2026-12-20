use std::mem;

use multiplexer_control::CommandSource;
use multiplexer_state::{ClientId, find::FindState};
use multiplexer_text::key::KeyCode;

use crate::{
    clients,
    context::{OwnedCaller, QueueClient},
    hooks::{self, QueueHookContext},
    io::{Caller, Difference, Output, RedrawScope, Request, RequestKind},
};

use super::{DIFF_HOOK_QUEUE_FULL, Engine, QueueBody, QueueItem, QueueItemBody};

impl Engine {
    /// Dispatches hook `name` directly against `target` and drains any ready
    /// queued commands into `output`.
    ///
    /// # Errors
    ///
    /// Returns an error message if `caller` exceeds size limits or hook
    /// staging fails.
    #[expect(
        clippy::too_many_arguments,
        reason = "exposes direct hook dispatch with caller, target, and active chain"
    )]
    pub fn run_hook_now(
        &mut self,
        now_ms: u64,
        client: Option<ClientId>,
        caller: Caller<'_>,
        target: FindState,
        parent_ctx: &QueueHookContext,
        name: &[u8],
        output: &mut Output,
    ) -> Result<(), Vec<u8>> {
        let (now_ms, _) = self.clamp_time(now_ms);
        self.stores.now_ms = now_ms;
        let requests_start = output.requests().len();
        self.async_chooser_redraw_only = false;
        let owned_caller = OwnedCaller::from_caller(caller)?;
        let queue_client = self.submission_queue_client(client);
        hooks::run_hook_now(
            &mut self.stores,
            &mut self.hook_stage,
            now_ms,
            queue_client,
            &owned_caller,
            KeyCode::NONE,
            &target,
            parent_ctx,
            name,
            output,
        )?;
        self.flush_hook_stage_and_woken(output);
        self.drain_if_ready(now_ms, output);
        self.mark_clients_from_new_redraws(output, requests_start);
        self.check_client_modes(output, requests_start);
        self.drain_silence_drops(output);
        output.set_deadline(self.stores.deadlines.next_deadline());
        Ok(())
    }

    pub(super) fn submit_event(&mut self, now_ms: u64, name: &[u8], output: &mut Output) {
        hooks::on_external_event(&mut self.stores, &mut self.hook_stage, now_ms, name);
        self.flush_hook_stage_and_woken(output);
        self.drain_if_ready(now_ms, output);
    }

    fn flush_pending_window_redraws(&mut self, output: &mut Output) {
        if self.stores.pending_window_redraws.is_empty() {
            return;
        }
        let windows = mem::take(&mut self.stores.pending_window_redraws);
        for window in windows {
            let clients = self.stores.window_redraw_clients(window);
            for client in clients {
                let request_id = self.allocate_request_id();
                output.push_request(Request {
                    id: request_id,
                    kind: RequestKind::RedrawClient {
                        client,
                        scope: RedrawScope::All,
                    },
                });
            }
        }
    }

    pub(super) fn flush_hook_stage_and_woken(&mut self, output: &mut Output) {
        self.flush_pending_window_redraws(output);
        if !self.stores.pending_pane_writes.is_empty() {
            let writes = mem::take(&mut self.stores.pending_pane_writes);
            for (pane, data) in writes {
                let request_id = self.allocate_request_id();
                output.push_request(Request {
                    id: request_id,
                    kind: RequestKind::WritePane { pane, data },
                });
            }
        }
        if self.stores.hooks.has_dropped_hooks() {
            let pre_drops = self.stores.hooks.take_dropped_hooks();
            self.dropped_hooks = self.dropped_hooks.saturating_add(u64::from(pre_drops));
            output.push_difference(Difference::new(DIFF_HOOK_QUEUE_FULL));
        }
        if !self.hook_stage.is_empty() {
            self.flush_hook_stage(output);
        }
        if self.stores.hooks.has_woken_waits() {
            let woken = hooks::take_woken_waits(&mut self.stores);
            for entry in woken {
                if !self.client_is_alive(entry.client) {
                    continue;
                }
                let resumed = QueueItem {
                    id: entry.id,
                    group: 0,
                    queue_client: QueueClient::from_connected(entry.client),
                    source: CommandSource::Other,
                    body: QueueItemBody::Boxed(Box::new(QueueBody::ResumedWait {
                        lines: entry.lines,
                        error: entry.error,
                        difference: entry.difference,
                        exit_status: entry.exit_status,
                    })),
                };
                let _ = self.queues.unpark(entry.queue, entry.wait_id, resumed);
            }
        }
    }

    fn flush_hook_stage(&mut self, output: &mut Output) {
        let queue_limit = self.stores.state.limits().queue_depth as usize;
        while let Some(first) = self.hook_stage.pop_front() {
            let (front_insert, stage_batch) = match &first.body {
                QueueItemBody::Boxed(body) => match body.as_ref() {
                    QueueBody::Command {
                        front_insert,
                        stage_batch,
                        ..
                    } => (*front_insert, *stage_batch),
                    _ => (false, 0),
                },
                _ => (false, 0),
            };
            let mut batch = vec![first];
            while let Some(peek) = self.hook_stage.front() {
                let same_batch = matches!(
                    &peek.body,
                    QueueItemBody::Boxed(body)
                        if matches!(
                            body.as_ref(),
                            QueueBody::Command { stage_batch: next_batch, .. }
                                if *next_batch == stage_batch
                        )
                );
                if !same_batch {
                    break;
                }
                if let Some(next_item) = self.hook_stage.pop_front() {
                    batch.push(next_item);
                }
            }
            if self.total_queued().saturating_add(batch.len()) > queue_limit {
                self.dropped_hooks = self.dropped_hooks.saturating_add(1);
                output.push_difference(Difference::new(DIFF_HOOK_QUEUE_FULL));
                continue;
            }
            let mut group_map: Vec<(u32, u32)> = Vec::new();
            for item in &mut batch {
                item.group = self.map_group(&mut group_map, item.group);
            }
            if front_insert {
                for item in batch.into_iter().rev() {
                    self.queues.push_front(item.queue_client.queue_key(), item);
                }
            } else {
                for item in batch {
                    self.queues.push_back(item.queue_client.queue_key(), item);
                }
            }
        }
    }

    pub(super) fn record_detached_hook_error(
        &mut self,
        now_ms: u64,
        message: &[u8],
        output: &mut Output,
    ) {
        if self.stores.cfg_finished() {
            clients::record_server_error_message(&mut self.stores, now_ms, message, output);
        } else {
            drop(self.stores.push_cfg_cause(message.to_vec()));
        }
    }
}
