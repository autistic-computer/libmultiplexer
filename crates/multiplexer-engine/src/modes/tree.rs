use std::sync::Arc;

use multiplexer_modes::prompt::{
    ConfirmPrompt, DefaultConfirm, Prompt, PromptConfig, PromptFlags, PromptType,
};
use multiplexer_modes::tree::{
    AfterCommands, CallerRequest, ClientDetachMode, ItemId, KeyOutcome as TreeKeyOutcome,
    PromptAccept, PromptKind, Tree, TreeConfig, TreeItem,
};
use multiplexer_options::{Node as OptNode, SessionId as OptSessionId};
use multiplexer_state::{ClientId, PaneId, SessionId, find::FindState};
use multiplexer_text::key::KeyCode;

use crate::{
    clients::{self, ClientFlags},
    io::{ClientExitReason, PaneFactQuery, RequestKind, ResolvedFactValue},
    stores::Stores,
};

use super::customize::execute_customize_request;
use super::customize_items::record_pane_customize_fixes;
use super::editor::start_buffer_editor;
use super::exit::{
    kill_pane_for_mode_exit, kill_window_everywhere, pop_pane_mode_restoring_zoom,
    renumber_mode_exit_session,
};
use super::keys::handle_pane_prompt_for_pane;
use super::options::{read_choice_option, session_key_mode, session_word_separators};
use super::prompt::answer_pane_tree_prompt;
use super::templates::parse_command_bytes;
use super::tree_items::{
    RebuildError, apply_rebuild_error, build_and_install_tree, rebuild_pane_tree,
};
use super::tree_mouse::handle_tree_mode_mouse;
use super::{
    ActivePrompt, KEY_CTRL_C, KeyStepResult, ModeCommandOrder, MouseEventData, PaneMode,
    PaneModeKind, QueuedModeCommand, TreeClientAction, TreeClientDetach, TreeMeta, TreeModeId,
    TreeModeState, TreePromptEdge,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TreeKeyOrigin {
    KeyEvent,
    NoKeyEvent,
}

pub(super) fn handle_tree_mode_key(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    key: KeyCode,
    mouse: Option<MouseEventData>,
    origin: TreeKeyOrigin,
    step: &mut KeyStepResult,
) {
    if stores.modes.is_pane_editing(pane) {
        let raw = key.raw();
        if matches!(raw, 0x71 | 0x1b | 0x03 | KEY_CTRL_C) {
            stores.modes.mark_editor_cancelled(pane);
            pop_pane_mode_restoring_zoom(stores, pane, step);
        }
        return;
    }
    if key.is_mouse() {
        handle_tree_mode_mouse(stores, client, pane, key, mouse, step);
    } else {
        let empty = stores
            .modes
            .pane_tree_state(pane)
            .is_some_and(|ts| ts.tree.line_count() == 0);
        if empty {
            pop_pane_mode_restoring_zoom(stores, pane, step);
            return;
        }
        if stores.modes.has_pane_prompt(pane)
            && !handle_pane_prompt_for_pane(stores, client, pane, key, step)
        {
            close_client_chooser_without_clients(stores, pane, step);
            return;
        }
        let outcome = {
            let Some(PaneMode::Tree(tree_state)) = stores
                .modes
                .pane_mut(pane)
                .and_then(|p| p.stack.last_mut())
                .map(|e| &mut e.mode)
            else {
                return;
            };
            match origin {
                TreeKeyOrigin::KeyEvent => tree_state.tree.key(key),
                TreeKeyOrigin::NoKeyEvent => tree_state.tree.key_from_menu(key),
            }
        };
        process_tree_outcome(
            stores,
            client,
            pane,
            outcome,
            ChangedKeyFormatRebuild::Rebuild,
            step,
        );
    }
    close_client_chooser_without_clients(stores, pane, step);
}

fn close_client_chooser_without_clients(
    stores: &mut Stores,
    pane: PaneId,
    step: &mut KeyStepResult,
) {
    if stores.modes.pane_top_mode(pane) != Some(PaneModeKind::Client) {
        return;
    }
    let mut clients = Vec::new();
    stores.state.collect_clients(&mut clients);
    let any_attached = clients
        .into_iter()
        .any(|cid| client_counted_attached(stores, cid));
    if !any_attached {
        pop_pane_mode_restoring_zoom(stores, pane, step);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChangedKeyFormatRebuild {
    Rebuild,
    KeepOffset,
}

pub(super) fn process_tree_outcome(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    outcome: TreeKeyOutcome,
    changed_rebuild: ChangedKeyFormatRebuild,
    step: &mut KeyStepResult,
) {
    match outcome {
        TreeKeyOutcome::Unchanged => {}
        TreeKeyOutcome::Changed => {
            if changed_rebuild == ChangedKeyFormatRebuild::Rebuild {
                let has_key_format = stores
                    .modes
                    .pane(pane)
                    .and_then(|p| p.stack.last())
                    .and_then(|e| match &e.mode {
                        PaneMode::Tree(ts) => ts.key_format.as_deref(),
                        _ => None,
                    })
                    .is_some_and(|kf| !kf.is_empty());
                if has_key_format && let Err(err) = rebuild_pane_tree(stores, pane) {
                    apply_rebuild_error(err, pane, step);
                }
            }
        }
        TreeKeyOutcome::Closed => {
            pop_pane_mode_restoring_zoom(stores, pane, step);
        }
        TreeKeyOutcome::NeedsRebuild => {
            if let Err(err) = rebuild_pane_tree(stores, pane) {
                apply_rebuild_error(err, pane, step);
            } else {
                record_pane_customize_fixes(stores, pane, step);
            }
        }
        TreeKeyOutcome::Chosen { command, .. } => {
            pop_pane_mode_restoring_zoom(stores, pane, step);
            if !command.is_empty() {
                enqueue_parsed_command(stores, client, &command, step);
            }
        }
        TreeKeyOutcome::RunCommands { commands, after } => {
            if after == AfterCommands::Close {
                pop_pane_mode_restoring_zoom(stores, pane, step);
            } else {
                step.rebuild_tree_pane = Some(pane);
            }
            for cmd_bytes in &commands {
                if !enqueue_parsed_command(stores, client, cmd_bytes, step) {
                    break;
                }
            }
        }
        TreeKeyOutcome::Prompt(req) => open_tree_prompt(stores, client, pane, &req, step),
        TreeKeyOutcome::Confirm(confirm) => open_tree_confirm(stores, client, pane, &confirm, step),
        TreeKeyOutcome::Request(caller_req) => {
            execute_caller_request(stores, client, pane, caller_req, step);
        }
        TreeKeyOutcome::Message(msg) => {
            stores.modes.set_client_message(client, msg);
            stores.mark_status_client(client);
        }
    }
}

fn enqueue_parsed_command(
    stores: &mut Stores,
    client: ClientId,
    bytes: &[u8],
    step: &mut KeyStepResult,
) -> bool {
    match parse_command_bytes(stores, bytes) {
        Ok((commands, fixes)) => {
            step.extend_differences(fixes);
            if !commands.is_empty() {
                step.push_command(QueuedModeCommand {
                    client: Some(client),
                    commands: Arc::from(commands),
                    current: FindState::empty(),
                    event_key: KeyCode::NONE,
                    mouse_event: None,
                    order: ModeCommandOrder::FollowKey,
                });
            }
            true
        }
        Err(message) => {
            step.error = Some(message);
            false
        }
    }
}

fn tree_prompt_edge_for_client(stores: &Stores, client: ClientId) -> TreePromptEdge {
    let opt_node = stores
        .state
        .client(client)
        .and_then(|c| c.session)
        .map_or(OptNode::GlobalSession, |sid| {
            OptNode::Session(OptSessionId(sid.raw()))
        });
    if read_choice_option(&stores.options, opt_node, b"status-position") == Some(0) {
        TreePromptEdge::Top
    } else {
        TreePromptEdge::Bottom
    }
}

fn open_tree_confirm(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    confirm: &multiplexer_modes::tree::ConfirmRequest,
    step: &mut KeyStepResult,
) {
    if confirm.auto_accept == PromptAccept::AutoAccept {
        answer_pane_tree_prompt(stores, client, pane, Some(b"y"), step);
        return;
    }
    let edge = tree_prompt_edge_for_client(stores, client);
    let trimmed = confirm.label.strip_suffix(b" ").unwrap_or(&confirm.label);
    match ConfirmPrompt::try_new(None, DefaultConfirm::No, Some(trimmed), b"") {
        Ok(prompt) => {
            stores
                .modes
                .set_pane_prompt(pane, ActivePrompt::TreeConfirm { prompt, pane, edge });
        }
        Err(err) => step.error = Some(err.to_string().into_bytes()),
    }
}

fn open_tree_prompt(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    req: &multiplexer_modes::tree::PromptRequest,
    step: &mut KeyStepResult,
) {
    let session = stores.state.client(client).and_then(|c| c.session);
    let edge = tree_prompt_edge_for_client(stores, client);
    let key_mode = session_key_mode(&stores.options, session);
    let word_separators = session_word_separators(&stores.options, session);
    let prompt_type = match req.kind {
        PromptKind::Search => PromptType::Search,
        PromptKind::Filter | PromptKind::Command | PromptKind::CustomizeEdit => PromptType::Command,
    };
    let config = PromptConfig {
        label: &req.label,
        initial: &req.initial,
        key_mode,
        prompt_type,
        flags: PromptFlags::NOFORMAT | PromptFlags::IS_MODE,
        word_separators: &word_separators,
    };
    match Prompt::try_new(&config) {
        Ok(prompt) => {
            stores
                .modes
                .set_pane_prompt(pane, ActivePrompt::TreePrompt { prompt, pane, edge });
        }
        Err(err) => step.error = Some(err.to_string().into_bytes()),
    }
}

fn execute_caller_request(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    request: CallerRequest,
    step: &mut KeyStepResult,
) {
    match request {
        CallerRequest::SetMarked(id) => {
            if let Some(TreeMeta::Tree(item)) = find_tree_meta(stores, pane, id) {
                set_marked_from_item(stores, &item);
            }
            if let Err(err) = rebuild_pane_tree(stores, pane) {
                apply_rebuild_error(err, pane, step);
            }
        }
        CallerRequest::ClearMarked => {
            stores.state.clear_marked_pane();
            if let Err(err) = rebuild_pane_tree(stores, pane) {
                apply_rebuild_error(err, pane, step);
            }
        }
        CallerRequest::SwapWindows { current, other } => {
            let cur_meta = find_tree_meta(stores, pane, current);
            let oth_meta = find_tree_meta(stores, pane, other);
            if let (Some(TreeMeta::Tree(a)), Some(TreeMeta::Tree(b))) = (cur_meta, oth_meta) {
                let cmd_text = format!(
                    "swap-window -s '{}' -t '{}'",
                    String::from_utf8_lossy(&a.target_bytes()),
                    String::from_utf8_lossy(&b.target_bytes())
                );
                if let Ok((cmds, fixes)) = parse_command_bytes(stores, cmd_text.as_bytes()) {
                    step.extend_differences(fixes);
                    step.push_command(QueuedModeCommand {
                        client: Some(client),
                        commands: Arc::from(cmds),
                        current: FindState::empty(),
                        event_key: KeyCode::NONE,
                        mouse_event: None,
                        order: ModeCommandOrder::FollowKey,
                    });
                    step.rebuild_tree_pane = Some(pane);
                }
            }
        }
        CallerRequest::KillTreeItems(ids) => {
            kill_tree_items(stores, pane, &ids, step);
        }
        CallerRequest::DeleteBuffers(ids) => {
            delete_tree_buffers(stores, pane, &ids, step);
        }
        CallerRequest::EditBuffer(id) => {
            start_buffer_editor(stores, client, pane, id, step);
        }
        CallerRequest::DetachClients { ids, mode } => {
            detach_tree_clients(stores, pane, &ids, mode, step);
        }
        CallerRequest::Customize(req) => {
            execute_customize_request(stores, client, pane, req, step);
        }
    }
}

fn set_marked_from_item(stores: &mut Stores, item: &TreeItem) {
    match item {
        TreeItem::Session { session_id, .. } => {
            let sid = SessionId::new(*session_id);
            if let Some(sess) = stores.state.session(sid)
                && let Some(link) = stores.state.window_link(sid, sess.current_window_index)
                && let Some(win) = stores.state.window(link.window)
            {
                let _ = stores
                    .state
                    .set_marked_pane(sid, link.index, win.active_pane)
                    .ok();
            }
        }
        TreeItem::Window {
            session_id,
            window_index,
            ..
        } => {
            let sid = SessionId::new(*session_id);
            if let Some(link) = stores.state.window_link(sid, *window_index)
                && let Some(win) = stores.state.window(link.window)
            {
                let _ = stores
                    .state
                    .set_marked_pane(sid, *window_index, win.active_pane)
                    .ok();
            }
        }
        TreeItem::Pane {
            session_id,
            window_index,
            pane_id,
            ..
        } => {
            let _ = stores
                .state
                .set_marked_pane(
                    SessionId::new(*session_id),
                    *window_index,
                    PaneId::new(*pane_id),
                )
                .ok();
        }
    }
}

fn kill_tree_items(stores: &mut Stores, pane: PaneId, ids: &[ItemId], step: &mut KeyStepResult) {
    for &id in ids {
        let Some(TreeMeta::Tree(item)) = find_tree_meta(stores, pane, id) else {
            continue;
        };
        match item {
            TreeItem::Session { session_id, .. } => {
                kill_tree_session(stores, SessionId::new(session_id), step);
            }
            TreeItem::Window {
                session_id,
                window_index,
                ..
            } => {
                if let Some(link) = stores
                    .state
                    .window_link(SessionId::new(session_id), window_index)
                {
                    kill_window_everywhere(stores, link.window, false, &mut step.requests);
                }
            }
            TreeItem::Pane { pane_id, .. } => {
                if stores.state.pane(PaneId::new(pane_id)).is_some() {
                    kill_pane_for_mode_exit(stores, PaneId::new(pane_id), &mut step.requests);
                }
            }
        }
    }
    let mut sessions = Vec::new();
    stores.state.collect_sessions(&mut sessions);
    for sid in sessions {
        renumber_mode_exit_session(stores, sid);
    }
    step.rebuild_tree_pane = Some(pane);
}

fn kill_tree_session(stores: &mut Stores, sid: SessionId, step: &mut KeyStepResult) {
    let Some(session) = stores.state.session(sid) else {
        return;
    };
    if session.window_count >= 2 && stores.client_store.has_control_clients() {
        step.push_difference(crate::commands::window_commands::QUIRK_SESSION_DESTROY_RB_ROOT_ORDER);
    }
    let mut closed_panes = Vec::new();
    let mut ended_priors = Vec::new();
    let mut ended_clients = Vec::new();
    let now_ms = stores.now_ms;
    let mut sink = clients::ControlSink::from_requests(&mut step.requests);
    drop(clients::destroy_one_session_into(
        stores,
        &mut sink,
        sid,
        now_ms,
        &mut closed_panes,
        &mut ended_priors,
    ));
    clients::finish_destroyed_sessions_into(stores, &mut sink, &ended_priors, &mut ended_clients);
    for pid in closed_panes {
        sink.emit_request(RequestKind::ClosePane { pane: pid });
    }
    clients::emit_ended_clients_into(stores, &mut sink, &ended_clients);
    sink.finish(stores);
}

fn delete_tree_buffers(
    stores: &mut Stores,
    pane: PaneId,
    ids: &[ItemId],
    step: &mut KeyStepResult,
) {
    let mut names = Vec::new();
    for &id in ids {
        if let Some(TreeMeta::Buffer(name)) = find_tree_meta(stores, pane, id) {
            names.push(name);
        }
    }
    for name in names {
        if let Ok(events) = stores.buffers.delete_buffer(Some(&name)) {
            stores.push_buffer_events(events);
        }
    }
    if stores.buffers.is_empty() {
        pop_pane_mode_restoring_zoom(stores, pane, step);
    } else if let Err(err) = rebuild_pane_tree(stores, pane) {
        apply_rebuild_error(err, pane, step);
    }
}

pub(super) fn client_visible_in_chooser(stores: &Stores, cid: ClientId) -> bool {
    stores
        .state
        .client(cid)
        .is_some_and(|c| c.session.is_some())
        && stores
            .client_store
            .get(cid)
            .is_some_and(|cs| !cs.flags.intersects(ClientFlags::UNATTACHED_FLAGS))
}

fn client_counted_attached(stores: &Stores, cid: ClientId) -> bool {
    stores
        .state
        .client(cid)
        .is_some_and(|c| c.session.is_some())
        && stores
            .client_store
            .get(cid)
            .is_some_and(|cs| !cs.flags.contains(ClientFlags::UNATTACHED_FLAGS))
}

fn detach_tree_clients(
    stores: &Stores,
    pane: PaneId,
    ids: &[ItemId],
    mode: ClientDetachMode,
    step: &mut KeyStepResult,
) {
    let mut clients = Vec::new();
    for &id in ids {
        if let Some(TreeMeta::Client { id: cid }) = find_tree_meta(stores, pane, id) {
            clients.push(cid);
        }
    }
    let action = match mode {
        ClientDetachMode::Suspend => TreeClientAction::Suspend,
        ClientDetachMode::Detach => TreeClientAction::Detach(ClientExitReason::Detached),
        ClientDetachMode::DetachKill => TreeClientAction::Detach(ClientExitReason::DetachedHup),
    };
    if matches!(action, TreeClientAction::Detach(_)) {
        clients.retain(|&cid| {
            stores
                .state
                .client(cid)
                .is_some_and(|c| c.session.is_some())
        });
    }
    if !clients.is_empty() {
        step.tree_client_detach = Some(TreeClientDetach {
            pane,
            clients,
            action,
        });
    }
}

pub(crate) fn finish_tree_client_detach(
    stores: &mut Stores,
    pane: PaneId,
    step: &mut KeyStepResult,
) {
    if let Err(err) = rebuild_pane_tree(stores, pane) {
        apply_rebuild_error(err, pane, step);
    }
}

pub(super) fn find_tree_meta(stores: &Stores, pane: PaneId, id: ItemId) -> Option<TreeMeta> {
    let PaneMode::Tree(state) = &stores.modes.pane(pane)?.stack.last()?.mode else {
        return None;
    };
    state
        .meta
        .iter()
        .find(|(item_id, _)| *item_id == id)
        .map(|(_, meta)| meta.clone())
}

#[expect(
    clippy::too_many_arguments,
    reason = "constructs chooser state from validated config, formats, flags, and resolved facts"
)]
pub(crate) fn make_tree_mode_state(
    stores: &Stores,
    id: TreeModeId,
    config: TreeConfig,
    format: Vec<u8>,
    key_format: Option<Vec<u8>>,
    squash_groups: bool,
    hide_preview_this_pane: bool,
    source_fs: FindState,
    resolved_facts: &[(PaneFactQuery, ResolvedFactValue)],
) -> Result<TreeModeState, RebuildError> {
    let tree = Tree::try_new(config).map_err(RebuildError::Tree)?;
    let mut state = TreeModeState {
        id,
        rebuild_gen: 0,
        tree,
        format,
        key_format,
        squash_groups,
        hide_preview_this_pane,
        source_fs,
        meta: Vec::new(),
        customize_fixes: Vec::new(),
    };
    build_and_install_tree(stores, &mut state, resolved_facts)?;
    Ok(state)
}
