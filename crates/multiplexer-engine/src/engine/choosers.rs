use std::mem;

use multiplexer_state::{ClientId, PaneId, WindowId};

use crate::{
    expand::ExpandError,
    io::{
        ACTIVE_TREE_REBUILDS_MAX, Output, PaneFactQuery, RedrawScope, Request, RequestId,
        RequestKind, RequestPush,
    },
    modes::{
        RebuildError, UpdatePaneMode, rebuild_pane_tree_if_active, rebuild_pane_tree_with_facts,
    },
};

use super::settle::{push_error_reply, push_unindexed_not_built};
use super::{AsyncEvalTarget, DeferredChooserRebuild, Engine, PendingAsyncEval};

impl Engine {
    pub(super) fn mark_clients_from_new_redraws(&mut self, output: &Output, requests_start: usize) {
        if self.async_chooser_redraw_only || !self.stores.modes.has_any_updatable_pane_mode() {
            return;
        }
        for req in &output.requests()[requests_start..] {
            if let RequestKind::RedrawClient { client, .. } = req.kind {
                self.stores.mark_status_client_preserving_just_built(client);
            }
        }
    }

    fn has_pending_chooser_rebuild(&self, pane: PaneId) -> bool {
        self.pending_async_evals
            .iter()
            .any(|pending| pending.target == AsyncEvalTarget::ChooserRebuild(pane))
            || self
                .deferred_chooser_rebuilds
                .iter()
                .any(|entry| entry.pane == pane)
    }

    fn deferred_chooser_is_live(&self, entry: &DeferredChooserRebuild) -> bool {
        self.stores.state.pane(entry.pane).is_some()
            && self.stores.modes.pane_tree_identity(entry.pane)
                == Some((entry.chooser_id, entry.rebuild_gen))
    }

    pub(super) fn prune_deferred_chooser_rebuilds(&mut self) {
        if self.deferred_chooser_rebuilds.is_empty() {
            return;
        }
        let state = &self.stores.state;
        let modes = &self.stores.modes;
        self.deferred_chooser_rebuilds.retain(|entry| {
            state.pane(entry.pane).is_some()
                && modes.pane_tree_identity(entry.pane)
                    == Some((entry.chooser_id, entry.rebuild_gen))
        });
    }

    fn drain_deferred_chooser_rebuilds(
        &mut self,
        output: &mut Output,
        requests_start: usize,
        rebuilt: &mut Vec<PaneId>,
    ) {
        if self.deferred_chooser_rebuilds.is_empty() {
            return;
        }
        let entries = mem::take(&mut self.deferred_chooser_rebuilds);
        let mut redraw_clients = Vec::new();
        for entry in entries {
            if !self.deferred_chooser_is_live(&entry) {
                continue;
            }
            self.collect_redraw_clients_for_pane(
                entry.pane,
                Some(requests_start),
                output,
                &mut redraw_clients,
            );
            if redraw_clients.len() > output.remaining_request_capacity() {
                self.deferred_chooser_rebuilds.push(entry);
                continue;
            }
            match rebuild_pane_tree_with_facts(&mut self.stores, entry.pane, &entry.resolved_facts)
            {
                Ok(()) => {
                    self.emit_redraw_clients(&redraw_clients, output);
                    rebuilt.push(entry.pane);
                }
                Err(RebuildError::Expand(ExpandError::NeedFacts(more))) => {
                    if output.remaining_request_capacity() == 0 {
                        self.deferred_chooser_rebuilds.push(entry);
                        continue;
                    }
                    let pending = PendingAsyncEval {
                        request: RequestId(0),
                        target: AsyncEvalTarget::ChooserRebuild(entry.pane),
                        sent_queries: Vec::new(),
                        resolved_facts: entry.resolved_facts,
                        resolved_facts_bytes: entry.resolved_facts_bytes,
                        rounds: entry.rounds,
                        report_error: entry.report_error,
                    };
                    self.schedule_next_async_fact_round(self.stores.now_ms, pending, more, output);
                }
                Err(err) => {
                    if entry.report_error {
                        report_chooser_rebuild_error(err, output);
                    }
                }
            }
        }
    }

    pub(super) fn check_client_modes(&mut self, output: &mut Output, requests_start: usize) {
        let just_built = self.stores.just_built_tree_pane();
        self.stores.clear_just_built_tree_pane();
        let mut deferred_rebuilt = Vec::new();
        self.drain_deferred_chooser_rebuilds(output, requests_start, &mut deferred_rebuilt);
        if !self.stores.has_status_redraw() {
            return;
        }
        if !self.stores.modes.has_any_updatable_pane_mode() {
            self.stores.clear_status_redraw_marks();
            return;
        }
        let mut clients = mem::take(&mut self.status_redraw_clients_scratch);
        self.stores
            .collect_and_clear_status_redraw_clients(&mut clients);
        if !clients.is_empty() {
            self.update_marked_client_modes(
                &clients,
                just_built,
                &deferred_rebuilt,
                requests_start,
                output,
            );
        }
        clients.clear();
        self.status_redraw_clients_scratch = clients;
        self.stores.clear_just_built_tree_pane();
    }

    fn update_marked_client_modes(
        &mut self,
        clients: &[ClientId],
        just_built: Option<PaneId>,
        deferred_rebuilt: &[PaneId],
        requests_start: usize,
        output: &mut Output,
    ) {
        let mut panes = mem::take(&mut self.check_modes_panes_scratch);
        let mut visited_windows: Vec<WindowId> = Vec::new();
        let mut redraw_clients: Vec<ClientId> = Vec::new();
        for &client in clients {
            let Some(window) = self.stores.client_current_window(client) else {
                continue;
            };
            if visited_windows.contains(&window) {
                continue;
            }
            visited_windows.push(window);
            panes.clear();
            self.stores.state.collect_window_panes(window, &mut panes);
            for &pane in &panes {
                if just_built == Some(pane)
                    || deferred_rebuilt.contains(&pane)
                    || self.has_pending_chooser_rebuild(pane)
                    || !self.stores.modes.pane_has_updatable_mode(pane)
                {
                    continue;
                }
                self.collect_redraw_clients_for_pane(
                    pane,
                    Some(requests_start),
                    output,
                    &mut redraw_clients,
                );
                if redraw_clients.len() > output.remaining_request_capacity() {
                    for &cid in &redraw_clients {
                        self.stores.mark_status_client_preserving_just_built(cid);
                    }
                    continue;
                }
                match crate::modes::update_pane_mode(&mut self.stores, pane) {
                    UpdatePaneMode::Unchanged => {}
                    UpdatePaneMode::Updated => {
                        self.emit_redraw_clients(&redraw_clients, output);
                    }
                    UpdatePaneMode::NeedFacts(queries) => {
                        self.start_async_fact_eval(
                            AsyncEvalTarget::ChooserRebuild(pane),
                            queries,
                            true,
                            output,
                        );
                    }
                    UpdatePaneMode::Failed(err) => {
                        report_chooser_rebuild_error(err, output);
                    }
                }
            }
        }
        panes.clear();
        self.check_modes_panes_scratch = panes;
    }

    pub(super) fn run_queued_rebuild_tree(&mut self, pane: PaneId, output: &mut Output) {
        if let Some(queries) = rebuild_pane_tree_if_active(&mut self.stores, pane) {
            self.start_async_fact_eval(
                AsyncEvalTarget::ChooserRebuild(pane),
                queries,
                false,
                output,
            );
        }
    }

    fn defer_chooser_rebuild(&mut self, pane: PaneId, pending: PendingAsyncEval) {
        let Some((chooser_id, rebuild_gen)) = self.stores.modes.pane_tree_identity(pane) else {
            return;
        };
        self.prune_deferred_chooser_rebuilds();
        self.deferred_chooser_rebuilds
            .retain(|entry| entry.pane != pane);
        if self
            .pending_async_evals
            .len()
            .saturating_add(self.deferred_chooser_rebuilds.len())
            >= ACTIVE_TREE_REBUILDS_MAX
        {
            return;
        }
        self.deferred_chooser_rebuilds.push(DeferredChooserRebuild {
            pane,
            chooser_id,
            rebuild_gen,
            resolved_facts: pending.resolved_facts,
            resolved_facts_bytes: pending.resolved_facts_bytes,
            rounds: pending.rounds,
            report_error: pending.report_error,
        });
    }

    pub(super) fn run_chooser_rebuild_target(
        &mut self,
        pane: PaneId,
        pending: PendingAsyncEval,
        output: &mut Output,
    ) -> Option<(PendingAsyncEval, Vec<PaneFactQuery>)> {
        if !self.stores.modes.pane_has_tree_mode(pane) {
            return None;
        }
        let mut redraw_clients = Vec::new();
        self.collect_redraw_clients_for_pane(pane, None, output, &mut redraw_clients);
        if redraw_clients.len() > output.remaining_request_capacity() {
            self.defer_chooser_rebuild(pane, pending);
            return None;
        }
        match rebuild_pane_tree_with_facts(&mut self.stores, pane, &pending.resolved_facts) {
            Ok(()) => {
                self.async_chooser_redraw_only = true;
                self.emit_redraw_clients(&redraw_clients, output);
                None
            }
            Err(RebuildError::Expand(ExpandError::NeedFacts(more))) => {
                if output.remaining_request_capacity() == 0 {
                    self.defer_chooser_rebuild(pane, pending);
                    None
                } else {
                    Some((pending, more))
                }
            }
            Err(err) => {
                if pending.report_error {
                    report_chooser_rebuild_error(err, output);
                }
                None
            }
        }
    }

    fn collect_redraw_clients_for_pane(
        &self,
        pane: PaneId,
        dedup_from: Option<usize>,
        output: &Output,
        out: &mut Vec<ClientId>,
    ) {
        out.clear();
        let Some(window) = self.stores.state.pane(pane).map(|p| p.window) else {
            return;
        };
        let mut client_ids = Vec::new();
        self.stores.state.collect_clients(&mut client_ids);
        for cid in client_ids {
            if self.stores.client_is_control_or_suspended(cid) {
                continue;
            }
            if self.stores.client_current_window(cid) != Some(window) {
                continue;
            }
            if let Some(start) = dedup_from
                && output.requests()[start..].iter().any(|req| {
                    matches!(
                        req.kind,
                        RequestKind::RedrawClient {
                            client,
                            scope: RedrawScope::All,
                        } if client == cid
                    )
                })
            {
                continue;
            }
            out.push(cid);
        }
    }

    pub(super) fn emit_redraw_for_pane(&mut self, pane: PaneId, output: &mut Output) {
        let mut redraw_clients = Vec::new();
        self.collect_redraw_clients_for_pane(pane, None, output, &mut redraw_clients);
        for cid in redraw_clients {
            let req_id = self.allocate_request_id();
            output.push_request(Request {
                id: req_id,
                kind: RequestKind::RedrawClient {
                    client: cid,
                    scope: RedrawScope::All,
                },
            });
        }
    }

    fn emit_redraw_clients(&mut self, clients: &[ClientId], output: &mut Output) {
        for &cid in clients {
            let req_id = self.allocate_request_id();
            let pushed = output.try_push_request(Request {
                id: req_id,
                kind: RequestKind::RedrawClient {
                    client: cid,
                    scope: RedrawScope::All,
                },
            });
            assert!(
                pushed == RequestPush::Placed,
                "pre-checked chooser redraw dropped for client {cid}"
            );
        }
    }
}

fn report_chooser_rebuild_error(err: RebuildError, output: &mut Output) {
    match err {
        RebuildError::Expand(ExpandError::NotBuilt(reason)) => {
            push_unindexed_not_built(output, reason);
        }
        RebuildError::Expand(err) => {
            push_error_reply(output, None, err.to_string().into_bytes());
        }
        RebuildError::Tree(err) => {
            push_error_reply(output, None, err.to_string().into_bytes());
        }
    }
}
