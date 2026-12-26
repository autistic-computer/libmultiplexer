use std::sync::Arc;

use multiplexer_input::RawMouseEvent;
use multiplexer_lang::COMMAND_TABLE;
use multiplexer_modes::prompt::{
    CommandPromptSequence, CompletionRequest, ConfirmOutcome, ConfirmPrompt,
    KeyOutcome as PromptKeyOutcome, Prompt, PromptHistory, PromptType, SequenceOutcome,
};
use multiplexer_options::{Node as OptNode, OPTION_TABLE, SessionId as OptSessionId};
use multiplexer_state::{ClientId, PaneId, SessionId, WindowId, find::FindState};
use multiplexer_text::{key::KeyCode, push_display};
use multiplexer_view::{CellStyle, ParsedStyle, StatusPosition, parse_style};

use crate::{
    io::{RedrawScope, RequestKind},
    stores::Stores,
    view::{
        MouseViewScratch, compute_message_area, effective_pane_signed_rect,
        populate_mouse_frame_only, status_prompt_screen_row,
    },
};

use super::drag::emit_window_redraws;
use super::keys::{
    PendingMessageClear, clear_pending_client_message, maybe_unfreeze_client_after_override,
};
use super::mouse::is_mouse_button1_press_bits;
use super::options::{read_choice_option, read_string_option};
use super::templates::substitute_command_template;
use super::tree::{ChangedKeyFormatRebuild, process_tree_outcome};
use super::{
    ActivePrompt, COMPLETION_LIMIT, CommandTemplate, KeyStepResult, ModeCommandOrder, PaneMode,
    PromptOwner, QueuedModeCommand, TreePromptEdge,
};

pub(super) fn handle_active_prompt(
    stores: &mut Stores,
    client: ClientId,
    prompt: ActivePrompt,
    owner: PromptOwner,
    key: KeyCode,
    step: &mut KeyStepResult,
) -> bool {
    match prompt {
        ActivePrompt::CommandPrompt {
            sequence,
            template,
            owner: prompt_owner,
            target_fs,
            wait_queue,
        } => handle_command_prompt_key(
            stores,
            sequence,
            template,
            prompt_owner,
            target_fs,
            wait_queue,
            key,
            step,
        ),
        ActivePrompt::Confirm { .. } => {
            handle_confirm_prompt(stores, prompt, owner, key, step);
            false
        }
        ActivePrompt::TreePrompt {
            mut prompt,
            pane,
            edge,
        } => {
            handle_tree_prompt_key(stores, client, &mut prompt, pane, edge, key, step);
            false
        }
        ActivePrompt::TreeConfirm {
            mut prompt,
            pane,
            edge,
        } => {
            handle_tree_confirm_key(stores, client, &mut prompt, pane, edge, key, step);
            false
        }
    }
}

fn handle_confirm_prompt(
    stores: &mut Stores,
    active: ActivePrompt,
    owner: PromptOwner,
    key: KeyCode,
    step: &mut KeyStepResult,
) {
    let ActivePrompt::Confirm {
        mut prompt,
        commands,
        owner: prompt_owner,
        target_fs,
        wait_queue,
    } = active
    else {
        return;
    };
    match prompt.handle_key(key) {
        ConfirmOutcome::Pending => {
            put_prompt(
                stores,
                owner,
                ActivePrompt::Confirm {
                    prompt,
                    commands,
                    owner: prompt_owner,
                    target_fs,
                    wait_queue,
                },
            );
        }
        ConfirmOutcome::Confirmed => {
            let order = if wait_queue {
                step.completed_wait_prompt = Some(prompt_owner);
                ModeCommandOrder::Front
            } else {
                ModeCommandOrder::FollowKey
            };
            if !commands.is_empty() {
                step.push_command(QueuedModeCommand {
                    client: None,
                    commands: Arc::from(commands),
                    current: target_fs,
                    event_key: KeyCode::NONE,
                    mouse_event: None,
                    order,
                });
            }
        }
        ConfirmOutcome::Declined => {
            if wait_queue {
                step.completed_wait_prompt = Some(prompt_owner);
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "routes one key through an active command-prompt sequence"
)]
fn handle_command_prompt_key(
    stores: &mut Stores,
    mut sequence: CommandPromptSequence,
    template: CommandTemplate,
    owner: PromptOwner,
    target_fs: FindState,
    wait_queue: bool,
    key: KeyCode,
    step: &mut KeyStepResult,
) -> bool {
    let paste_top = stores.buffers.top().map(|b| b.data.to_vec());
    let outcome =
        match sequence.handle_key(key, stores.modes.prompt_history_mut(), paste_top.as_deref()) {
            Ok(outcome) => outcome,
            Err(err) => {
                step.error = Some(err.to_string().into_bytes());
                if wait_queue {
                    step.completed_wait_prompt = Some(owner);
                }
                return false;
            }
        };
    let resolved = match outcome {
        SequenceOutcome::Complete(req) => {
            let candidates = collect_completion_candidates(stores, &req);
            let refs: Vec<&[u8]> = candidates.iter().map(Vec::as_slice).collect();
            match sequence.finish_completion(&refs) {
                Ok(next) => next,
                Err(err) => {
                    step.error = Some(err.to_string().into_bytes());
                    if wait_queue {
                        step.completed_wait_prompt = Some(owner);
                    }
                    return false;
                }
            }
        }
        other => other,
    };
    mark_client_prompt_redraw(stores, owner, &resolved);
    settle_command_prompt_outcome(
        stores, sequence, template, owner, target_fs, wait_queue, resolved, step,
    )
}

fn mark_client_prompt_redraw(stores: &mut Stores, owner: PromptOwner, outcome: &SequenceOutcome) {
    if let PromptOwner::Client(cid) = owner
        && matches!(
            outcome,
            SequenceOutcome::Changed
                | SequenceOutcome::Advanced
                | SequenceOutcome::Complete(_)
                | SequenceOutcome::Incremental { .. }
        )
    {
        stores.mark_status_client(cid);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "settles sequence outcome and restores or closes prompt"
)]
fn settle_command_prompt_outcome(
    stores: &mut Stores,
    sequence: CommandPromptSequence,
    template: CommandTemplate,
    owner: PromptOwner,
    target_fs: FindState,
    wait_queue: bool,
    outcome: SequenceOutcome,
    step: &mut KeyStepResult,
) -> bool {
    let restore =
        |stores: &mut Stores, sequence: CommandPromptSequence, template: CommandTemplate| {
            put_prompt(
                stores,
                owner,
                ActivePrompt::CommandPrompt {
                    sequence,
                    template,
                    owner,
                    target_fs,
                    wait_queue,
                },
            );
        };
    match outcome {
        SequenceOutcome::Changed
        | SequenceOutcome::Unchanged
        | SequenceOutcome::Advanced
        | SequenceOutcome::Complete(_) => {
            restore(stores, sequence, template);
            false
        }
        SequenceOutcome::NotHandled => {
            if !sequence.is_finished() {
                restore(stores, sequence, template);
            } else if wait_queue {
                step.completed_wait_prompt = Some(owner);
            }
            true
        }
        SequenceOutcome::LimitExceeded => {
            restore(stores, sequence, template);
            step.error = Some(b"prompt buffer full".to_vec());
            false
        }
        SequenceOutcome::Cancelled => {
            if wait_queue {
                step.completed_wait_prompt = Some(owner);
            }
            false
        }
        SequenceOutcome::Incremental {
            prefix,
            text,
            command: _,
        } => {
            queue_incremental_prompt(stores, &sequence, &template, target_fs, prefix, &text, step);
            restore(stores, sequence, template);
            false
        }
        SequenceOutcome::Completed {
            answers,
            command: _,
            pass_through,
        } => {
            let order = if wait_queue {
                step.completed_wait_prompt = Some(owner);
                ModeCommandOrder::Front
            } else {
                ModeCommandOrder::FollowKey
            };
            let refs: Vec<&[u8]> = answers.iter().map(Vec::as_slice).collect();
            queue_substituted_template(stores, &template, &refs, target_fs, order, step);
            pass_through
        }
    }
}

fn queue_incremental_prompt(
    stores: &mut Stores,
    sequence: &CommandPromptSequence,
    template: &CommandTemplate,
    target_fs: FindState,
    prefix: u8,
    text: &[u8],
    step: &mut KeyStepResult,
) {
    let mut combined = Vec::with_capacity(text.len() + 1);
    combined.push(prefix);
    combined.extend_from_slice(text);
    let mut refs: Vec<&[u8]> = sequence.answers().iter().map(Vec::as_slice).collect();
    refs.push(&combined);
    queue_substituted_template(
        stores,
        template,
        &refs,
        target_fs,
        ModeCommandOrder::FollowKey,
        step,
    );
}

pub(super) fn queue_substituted_template(
    stores: &mut Stores,
    template: &CommandTemplate,
    answers: &[&[u8]],
    current: FindState,
    order: ModeCommandOrder,
    step: &mut KeyStepResult,
) {
    match substitute_command_template(template, answers, stores) {
        Ok((commands, fixes)) => {
            step.extend_differences(fixes);
            if !commands.is_empty() {
                step.push_command(QueuedModeCommand {
                    client: None,
                    commands: Arc::from(commands),
                    current,
                    event_key: KeyCode::NONE,
                    mouse_event: None,
                    order,
                });
            }
        }
        Err(message) => step.error = Some(message),
    }
}

fn handle_tree_prompt_key(
    stores: &mut Stores,
    client: ClientId,
    prompt: &mut Prompt,
    pane: PaneId,
    edge: TreePromptEdge,
    key: KeyCode,
    step: &mut KeyStepResult,
) {
    let paste_top = stores.buffers.top().map(|b| b.data.to_vec());
    let outcome = prompt.handle_key(key, stores.modes.prompt_history_mut(), paste_top.as_deref());
    let resolved = match outcome {
        PromptKeyOutcome::Complete(req) => {
            let candidates = collect_completion_candidates(stores, &req);
            let refs: Vec<&[u8]> = candidates.iter().map(Vec::as_slice).collect();
            prompt.finish_completion(&refs)
        }
        other => other,
    };
    match resolved {
        PromptKeyOutcome::Accepted(text) | PromptKeyOutcome::AcceptedNotHandled(text) => {
            answer_pane_tree_prompt(stores, client, pane, Some(&text), step);
        }
        PromptKeyOutcome::Cancelled | PromptKeyOutcome::Move(_) => {
            answer_pane_tree_prompt(stores, client, pane, None, step);
        }
        PromptKeyOutcome::LimitExceeded => {
            stores.modes.set_pane_prompt(
                pane,
                ActivePrompt::TreePrompt {
                    prompt: prompt.clone(),
                    pane,
                    edge,
                },
            );
            step.error = Some(b"prompt buffer full".to_vec());
        }
        PromptKeyOutcome::Changed
        | PromptKeyOutcome::Unchanged
        | PromptKeyOutcome::Incremental { .. }
        | PromptKeyOutcome::Complete(_)
        | PromptKeyOutcome::NotHandled => {
            stores.modes.set_pane_prompt(
                pane,
                ActivePrompt::TreePrompt {
                    prompt: prompt.clone(),
                    pane,
                    edge,
                },
            );
        }
    }
}

fn handle_tree_confirm_key(
    stores: &mut Stores,
    client: ClientId,
    prompt: &mut ConfirmPrompt,
    pane: PaneId,
    edge: TreePromptEdge,
    key: KeyCode,
    step: &mut KeyStepResult,
) {
    match prompt.handle_key(key) {
        ConfirmOutcome::Pending => {
            stores.modes.set_pane_prompt(
                pane,
                ActivePrompt::TreeConfirm {
                    prompt: prompt.clone(),
                    pane,
                    edge,
                },
            );
        }
        ConfirmOutcome::Confirmed => {
            answer_pane_tree_prompt(stores, client, pane, Some(b"y"), step);
        }
        ConfirmOutcome::Declined => {
            answer_pane_tree_prompt(stores, client, pane, None, step);
        }
    }
}

pub(super) fn answer_pane_tree_prompt(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    input: Option<&[u8]>,
    step: &mut KeyStepResult,
) {
    let outcome = {
        let Some(PaneMode::Tree(tree_state)) = stores
            .modes
            .pane_mut(pane)
            .and_then(|p| p.stack.last_mut())
            .map(|e| &mut e.mode)
        else {
            return;
        };
        match tree_state.tree.answer_prompt(input) {
            Ok(outcome) => outcome,
            Err(err) => {
                step.error = Some(err.to_string().into_bytes());
                return;
            }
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

fn put_prompt(stores: &mut Stores, owner: PromptOwner, prompt: ActivePrompt) {
    match owner {
        PromptOwner::Client(client) => stores.modes.set_client_prompt(client, prompt),
        PromptOwner::Pane(pane) => stores.modes.restore_pane_prompt(pane, prompt),
    }
}

const COMPLETION_LAYOUTS: [&[u8]; 7] = [
    b"even-horizontal",
    b"even-vertical",
    b"main-horizontal",
    b"main-horizontal-mirrored",
    b"main-vertical",
    b"main-vertical-mirrored",
    b"tiled",
];

fn collect_completion_candidates(stores: &Stores, request: &CompletionRequest) -> Vec<Vec<u8>> {
    let prefix = request.word();
    let mut out: Vec<Vec<u8>> = COMMAND_TABLE
        .iter()
        .map(|entry| entry.name)
        .filter(|name| name.starts_with(prefix))
        .map(<[u8]>::to_vec)
        .collect();
    for alias in stores.command_aliases() {
        if out.len() >= COMPLETION_LIMIT {
            break;
        }
        if alias.name.starts_with(prefix) {
            out.push(alias.name.clone());
        }
    }
    if !request.at_start() {
        let options = OPTION_TABLE.iter().map(|spec| spec.name);
        out.extend(
            options
                .chain(COMPLETION_LAYOUTS)
                .filter(|name| name.starts_with(prefix))
                .map(<[u8]>::to_vec),
        );
    }
    crate::small_sort::sort_stable(&mut out);
    out.dedup();
    out.truncate(COMPLETION_LIMIT);
    out
}

pub(crate) fn format_history_lines(
    history: &PromptHistory,
    prompt_type: Option<PromptType>,
) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    let types: &[PromptType] = match prompt_type {
        Some(PromptType::Command) => &[PromptType::Command],
        Some(PromptType::Search) => &[PromptType::Search],
        None => &PromptType::ALL,
    };
    for &kind in types {
        lines.push(format!("History for {}:", kind.as_str()).into_bytes());
        lines.push(Vec::new());
        for (idx, entry) in history.entries(kind).iter().enumerate() {
            let mut line = Vec::with_capacity(entry.len() + 12);
            push_display(&mut line, format_args!("{}: ", idx + 1));
            line.extend_from_slice(entry);
            lines.push(line);
        }
        lines.push(Vec::new());
    }
    lines
}

pub(super) fn handle_client_prompt_mouse_arrival(
    stores: &mut Stores,
    client: ClientId,
    session_id: SessionId,
    event: RawMouseEvent,
    pending_clear: PendingMessageClear,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) -> bool {
    match populate_mouse_frame_only(stores, client, mouse_scratch) {
        Ok(true) => {}
        Ok(false) => return false,
        Err(err) => {
            step.error = Some(err.to_string().into_bytes());
            return true;
        }
    }
    let session_node = OptNode::Session(OptSessionId(session_id.raw()));
    let status_pos =
        if read_choice_option(&stores.options, session_node, b"status-position") == Some(0) {
            StatusPosition::Top
        } else {
            StatusPosition::Bottom
        };
    let message_line =
        read_choice_option(&stores.options, session_node, b"message-line").unwrap_or(0);
    let (cw, ch) = stores
        .client_meta(client)
        .map_or((80, 24), |meta| (meta.width, meta.height));
    let prompt_row =
        status_prompt_screen_row(mouse_scratch.status_bar(), status_pos, ch, message_line);
    if event.y != prompt_row {
        return false;
    }
    let style_raw =
        read_string_option(&stores.options, session_node, b"message-style").unwrap_or(b"");
    let parsed = parse_style(CellStyle::DEFAULT, style_raw)
        .unwrap_or_else(|_| ParsedStyle::from_base(CellStyle::DEFAULT));
    let (ax, aw) = compute_message_area(&parsed, cw);
    if event.x < ax || event.x >= ax.saturating_add(aw) {
        return false;
    }
    let Some((outcome, closed)) = stores.modes.client_prompt_mut(client).map(|active| {
        let outcome = active.prompt_mut().click(event.x - ax, aw);
        (outcome, active.prompt().is_closed())
    }) else {
        return false;
    };
    if matches!(outcome, PromptKeyOutcome::NotHandled) && !closed {
        return false;
    }
    clear_pending_client_message(stores, client, pending_clear, step);
    if matches!(outcome, PromptKeyOutcome::Changed) {
        step.push_request(RequestKind::RedrawClient {
            client,
            scope: RedrawScope::Status,
        });
    }
    if closed {
        let _ = stores.modes.take_client_prompt(client);
        maybe_unfreeze_client_after_override(stores, client);
        step.push_request(RequestKind::RedrawClient {
            client,
            scope: RedrawScope::All,
        });
    }
    true
}

fn has_standalone_pane_prompt(stores: &Stores, pane: PaneId) -> bool {
    stores.modes.pane_prompt(pane).is_some_and(|active| {
        matches!(
            active,
            ActivePrompt::CommandPrompt { .. } | ActivePrompt::Confirm { .. }
        )
    })
}

pub(super) fn find_visible_standalone_prompt_pane(
    stores: &Stores,
    window: WindowId,
    active_pane: Option<PaneId>,
) -> Option<PaneId> {
    if !stores.modes.has_any_pane_prompt() {
        return None;
    }
    if let Some(pane) = active_pane
        && stores.state.is_pane_visible(window, pane)
        && has_standalone_pane_prompt(stores, pane)
    {
        return Some(pane);
    }
    let mut panes = Vec::new();
    stores.state.collect_window_panes(window, &mut panes);
    panes.into_iter().find(|&pane| {
        stores.state.is_pane_visible(window, pane) && has_standalone_pane_prompt(stores, pane)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "routes arrival mouse press to visible standalone pane prompt matching window_pane_prompt_key"
)]
pub(super) fn handle_pane_prompt_mouse_arrival(
    stores: &mut Stores,
    client: ClientId,
    session_id: SessionId,
    window: WindowId,
    prompt_pane: PaneId,
    event: RawMouseEvent,
    b: u32,
    mouse_scratch: &mut MouseViewScratch,
    step: &mut KeyStepResult,
) {
    if !is_mouse_button1_press_bits(b) {
        return;
    }
    match populate_mouse_frame_only(stores, client, mouse_scratch) {
        Ok(true) => {}
        Ok(false) => return,
        Err(err) => {
            step.error = Some(err.to_string().into_bytes());
            return;
        }
    }
    let (ox, oy) = mouse_scratch.offset();
    let status_bar = mouse_scratch.status_bar();
    let Some(detail) = stores.state.pane_detail(prompt_pane) else {
        return;
    };
    let Some(win) = stores.state.window(detail.window) else {
        return;
    };
    let rect = effective_pane_signed_rect(stores, &win, &detail);
    let session_node = OptNode::Session(OptSessionId(session_id.raw()));
    let top = read_choice_option(&stores.options, session_node, b"status-position") == Some(0);
    let prompt_wy = if top {
        i64::from(rect.y)
    } else {
        i64::from(rect.y) + i64::from(rect.height) - 1
    };
    let wx = i64::from(event.x) + i64::from(ox);
    let mut wy = i64::from(event.y) + i64::from(oy);
    if status_bar.status_row == Some(0) && wy >= i64::from(status_bar.status_lines) {
        wy -= i64::from(status_bar.status_lines);
    }
    let rx = i64::from(rect.x);
    if wy != prompt_wy || wx < rx || wx >= rx + i64::from(rect.width) {
        return;
    }
    let Ok(col) = u32::try_from(wx - rx) else {
        return;
    };
    let Some((changed, closed)) = stores.modes.pane_prompt_mut(prompt_pane).map(|active| {
        let outcome = active.prompt_mut().click(col, rect.width);
        (
            matches!(outcome, PromptKeyOutcome::Changed),
            active.prompt().is_closed(),
        )
    }) else {
        return;
    };
    if changed {
        emit_window_redraws(stores, window, step);
    }
    if closed {
        let _ = stores.modes.take_pane_prompt(prompt_pane);
        emit_window_redraws(stores, window, step);
    }
}
