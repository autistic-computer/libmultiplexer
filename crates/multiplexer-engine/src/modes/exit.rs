use multiplexer_options::{Node as OptNode, OptionValue, ScalarValue, SessionId as OptSessionId};
use multiplexer_state::{ClientId, PaneFlags, PaneId, PriorClientTarget, SessionId, WindowId};

use crate::{
    clients,
    io::{RequestKind, StagedRequests},
    stores::Stores,
};

use super::{KeyStepResult, ModeExitAction, ModeZoom, PoppedMode};

pub(crate) fn restore_mode_zoom(
    stores: &mut Stores,
    zoom: ModeZoom,
    requests: &mut StagedRequests,
) {
    let ModeZoom::RestoreUnzoom { window } = zoom else {
        return;
    };
    unzoom_window_emitting(stores, window, requests);
}

pub(super) fn unzoom_window_emitting(
    stores: &mut Stores,
    window: WindowId,
    requests: &mut StagedRequests,
) {
    if !stores.state.window_is_zoomed(window) {
        return;
    }
    let mut panes = Vec::new();
    stores.state.collect_window_panes(window, &mut panes);
    let before: Vec<(PaneId, u32, u32)> = panes
        .iter()
        .filter_map(|&pid| {
            stores
                .state
                .pane(pid)
                .map(|p| (pid, p.rect.width, p.rect.height))
        })
        .collect();
    if stores.state.unzoom_window(window).unwrap_or(false) {
        for (pid, old_w, old_h) in before {
            if let Some(after) = stores.state.pane(pid)
                && (after.rect.width != old_w || after.rect.height != old_h)
            {
                requests.push_ordinary(RequestKind::ResizePane {
                    pane: pid,
                    width: after.rect.width,
                    height: after.rect.height,
                });
            }
        }
    }
}

pub(crate) fn emit_status_redraw_for_window(
    stores: &Stores,
    window: WindowId,
    reqs: &mut StagedRequests,
) {
    let mut sessions = Vec::new();
    stores.state.collect_window_sessions(window, &mut sessions);
    if sessions.is_empty() {
        return;
    }
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    for cid in clients {
        if let Some(client) = stores.state.client(cid)
            && let Some(sid) = client.session
            && sessions.contains(&sid)
        {
            reqs.push_ordinary(RequestKind::RedrawClient {
                client: cid,
                scope: crate::io::RedrawScope::Status,
            });
        }
    }
}

pub(crate) fn finish_popped_mode(
    stores: &mut Stores,
    pane: PaneId,
    popped: PoppedMode,
    reqs: &mut StagedRequests,
) {
    let window = stores.state.pane(pane).map(|p| p.window);
    restore_mode_zoom(stores, popped.zoom, reqs);
    if popped.exit_action == ModeExitAction::KillPane {
        kill_pane_for_mode_exit(stores, pane, reqs);
    }
    if let Some(win) = window
        && stores.state.window(win).is_some()
    {
        emit_status_redraw_for_window(stores, win, reqs);
    }
}

pub(crate) fn kill_pane_for_mode_exit(
    stores: &mut Stores,
    pane: PaneId,
    reqs: &mut StagedRequests,
) {
    let Some(pane_snap) = stores.state.pane(pane) else {
        return;
    };
    let window = pane_snap.window;
    if stores
        .state
        .window(window)
        .is_some_and(|w| w.pane_count == 1)
    {
        kill_window_everywhere(stores, window, true, reqs);
    } else {
        kill_multi_pane_for_mode_exit(stores, window, pane, reqs);
    }
}

fn kill_multi_pane_for_mode_exit(
    stores: &mut Stores,
    window: WindowId,
    pane: PaneId,
    reqs: &mut StagedRequests,
) {
    let mut pane_ids = Vec::new();
    stores.state.collect_window_panes(window, &mut pane_ids);
    let before: Vec<(PaneId, u32, u32)> = pane_ids
        .iter()
        .filter_map(|&pid| {
            stores
                .state
                .pane(pid)
                .map(|p| (pid, p.rect.width, p.rect.height))
        })
        .collect();
    let over_zoom = stores
        .state
        .pane_detail(pane)
        .is_some_and(|p| p.flags.contains(PaneFlags::OVER_ZOOM));
    let prev_zoomed = stores.state.window_zoomed_pane(window);
    if prev_zoomed.is_some() {
        let _ = stores.state.unzoom_window(window).ok();
    }
    let mut closed = Vec::new();
    if stores.state.close_pane_layout(window, pane).is_ok()
        && stores
            .state
            .finish_kill_pane(window, pane, &mut closed)
            .is_ok()
        && over_zoom
        && let Some(zp) = prev_zoomed
        && stores.state.pane(zp).is_some()
    {
        let _ = stores.state.zoom_pane(window, zp).ok();
    }
    for (pid, old_w, old_h) in before {
        if let Some(after) = stores.state.pane(pid)
            && (after.rect.width != old_w || after.rect.height != old_h)
        {
            reqs.push_ordinary(RequestKind::ResizePane {
                pane: pid,
                width: after.rect.width,
                height: after.rect.height,
            });
        }
    }
    for pid in closed {
        reqs.push_ordinary(RequestKind::ClosePane { pane: pid });
    }
}

pub(super) fn kill_window_everywhere(
    stores: &mut Stores,
    window: WindowId,
    renumber: bool,
    reqs: &mut StagedRequests,
) {
    let mut hosts = Vec::new();
    stores.state.collect_window_sessions(window, &mut hosts);
    let mut closed_panes = Vec::new();
    let mut ended_priors = Vec::new();
    let mut affected_sessions = Vec::new();
    let mut sink = clients::ControlSink::from_requests(reqs);
    for sid in hosts {
        if stores.state.session(sid).is_none() || stores.state.window(window).is_none() {
            continue;
        }
        let mut links = Vec::new();
        stores.state.collect_session_links(sid, &mut links);
        let matching: Vec<u32> = links
            .iter()
            .filter(|link| link.window == window)
            .map(|link| link.index)
            .collect();
        if matching.is_empty() {
            continue;
        }
        if matching.len() == links.len() {
            for &idx in &matching[..matching.len() - 1] {
                let _ = stores
                    .state
                    .detach_single_link(sid, idx, &mut closed_panes)
                    .ok();
            }
            destroy_mode_exit_session_group(
                stores,
                &mut sink,
                sid,
                &mut closed_panes,
                &mut ended_priors,
            );
            continue;
        }
        for idx in matching {
            let _ = stores
                .state
                .detach_single_link(sid, idx, &mut closed_panes)
                .ok();
        }
        if renumber && !affected_sessions.contains(&sid) {
            affected_sessions.push(sid);
        }
    }
    if stores.state.window(window).is_some() {
        let _ = stores.state.kill_window(window, &mut closed_panes).ok();
    }
    for sid in affected_sessions {
        if stores.state.session(sid).is_some() {
            renumber_mode_exit_session(stores, sid);
        }
    }
    let mut ended_clients = Vec::new();
    clients::finish_destroyed_sessions_into(stores, &mut sink, &ended_priors, &mut ended_clients);
    for pid in closed_panes {
        sink.emit_request(RequestKind::ClosePane { pane: pid });
    }
    clients::emit_ended_clients_into(stores, &mut sink, &ended_clients);
    sink.finish(stores);
}

fn destroy_mode_exit_session_group(
    stores: &mut Stores,
    sink: &mut clients::ControlSink<'_>,
    session: SessionId,
    closed_panes: &mut Vec<PaneId>,
    ended_priors: &mut Vec<(ClientId, PriorClientTarget)>,
) {
    let mut victims = Vec::new();
    if let Some(group_name) = stores.state.session_group_of(session).map(<[u8]>::to_vec) {
        stores
            .state
            .collect_session_group_members(&group_name, &mut victims);
    }
    if victims.is_empty() {
        victims.push(session);
    }
    let now_ms = stores.now_ms;
    for sid in victims {
        drop(clients::destroy_one_session_into(
            stores,
            sink,
            sid,
            now_ms,
            closed_panes,
            ended_priors,
        ));
    }
}

pub(super) fn renumber_mode_exit_session(stores: &mut Stores, sid: SessionId) {
    let node = OptNode::Session(OptSessionId(sid.raw()));
    let enabled = matches!(
        stores.options.get(node, b"renumber-windows"),
        Some((_, entry)) if matches!(entry.value, OptionValue::Scalar(ScalarValue::Flag(true)))
    );
    if !enabled {
        return;
    }
    let base = match stores.options.get(node, b"base-index") {
        Some((_, entry)) => match entry.value {
            OptionValue::Scalar(ScalarValue::Number(n)) => u32::try_from(n.max(0))
                .unwrap_or(multiplexer_state::WINDOW_INDEX_MAX)
                .min(multiplexer_state::WINDOW_INDEX_MAX),
            _ => 0,
        },
        None => 0,
    };
    let _ = stores.state.renumber_session_windows(sid, base).ok();
}

pub(super) fn pop_pane_mode_restoring_zoom(
    stores: &mut Stores,
    pane: PaneId,
    step: &mut KeyStepResult,
) {
    if let Some(popped) = stores.pop_pane_mode(pane) {
        finish_popped_mode(stores, pane, popped, &mut step.requests);
    }
}
