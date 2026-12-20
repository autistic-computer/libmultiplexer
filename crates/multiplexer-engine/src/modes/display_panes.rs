use std::sync::Arc;

use multiplexer_modes::prompt::DisplayPanesOutcome;
use multiplexer_state::{PaneFlags, PaneId, WindowId, find::FindState};
use multiplexer_text::key::KeyCode;

use crate::stores::Stores;

use super::exit::{pop_pane_mode_restoring_zoom, unzoom_window_emitting};
use super::mouse::{KEY_FLAGS_MASK, KEY_MOUSEDOWN1_PANE, cmd_mouse_at};
use super::templates::substitute_command_template;
use super::{KeyStepResult, ModeCommandOrder, MouseEventData, PaneMode, QueuedModeCommand};

pub(super) fn handle_display_panes_key(
    stores: &mut Stores,
    pane: PaneId,
    key: KeyCode,
    mouse: Option<MouseEventData>,
    step: &mut KeyStepResult,
) {
    if key.is_mouse() {
        handle_display_panes_mouse(stores, pane, key, mouse, step);
        return;
    }
    let Some((panes_mode, source_window, template)) = stores
        .modes
        .pane(pane)
        .and_then(|p| p.stack.last())
        .and_then(|entry| match &entry.mode {
            PaneMode::DisplayPanes(state) => {
                Some((state.panes, state.source_window, state.template.clone()))
            }
            _ => None,
        })
    else {
        return;
    };
    let target_window = stores.state.pane(pane).map(|p| p.window);
    match panes_mode.handle_key(key) {
        DisplayPanesOutcome::Ignored => {}
        DisplayPanesOutcome::Cancelled => {
            pop_pane_mode_restoring_zoom(stores, pane, step);
        }
        DisplayPanesOutcome::Selected { position, .. } => {
            let mut window_panes = Vec::new();
            stores
                .state
                .collect_window_panes(source_window, &mut window_panes);
            let selected = window_panes.get(position as usize).copied();
            if let Some(win) = target_window {
                unzoom_window_emitting(stores, win, &mut step.requests);
            }
            pop_pane_mode_restoring_zoom(stores, pane, step);
            let Some(target_pane) = selected else {
                return;
            };
            let answer = format!("%{}", target_pane.raw()).into_bytes();
            match substitute_command_template(&template, &[answer.as_slice()], stores) {
                Ok((commands, fixes)) => {
                    step.extend_differences(fixes);
                    if !commands.is_empty() {
                        step.push_command(QueuedModeCommand {
                            client: None,
                            commands: Arc::from(commands),
                            current: FindState::empty(),
                            event_key: KeyCode::NONE,
                            mouse_event: None,
                            order: ModeCommandOrder::FollowKey,
                        });
                    }
                }
                Err(message) => step.error = Some(message),
            }
        }
    }
}

fn handle_display_panes_mouse(
    stores: &mut Stores,
    pane: PaneId,
    key: KeyCode,
    mouse: Option<MouseEventData>,
    step: &mut KeyStepResult,
) {
    if (key.raw() & !KEY_FLAGS_MASK) != KEY_MOUSEDOWN1_PANE {
        return;
    }
    let Some(m) = mouse else {
        return;
    };
    let Some((source_window, template)) = stores
        .modes
        .pane(pane)
        .and_then(|p| p.stack.last())
        .and_then(|entry| match &entry.mode {
            PaneMode::DisplayPanes(state) => Some((state.source_window, state.template.clone())),
            _ => None,
        })
    else {
        return;
    };
    let Some((wx, wy)) = cmd_mouse_at(stores, pane, m) else {
        return;
    };
    let Some(target_pane) = display_panes_pane_at(stores, source_window, wx, wy) else {
        return;
    };
    if let Some(win) = stores.state.pane(pane).map(|p| p.window) {
        unzoom_window_emitting(stores, win, &mut step.requests);
    }
    pop_pane_mode_restoring_zoom(stores, pane, step);
    let answer = format!("%{}", target_pane.raw()).into_bytes();
    match substitute_command_template(&template, &[answer.as_slice()], stores) {
        Ok((commands, fixes)) => {
            step.extend_differences(fixes);
            if !commands.is_empty() {
                step.push_command(QueuedModeCommand {
                    client: None,
                    commands: Arc::from(commands),
                    current: FindState::empty(),
                    event_key: KeyCode::NONE,
                    mouse_event: None,
                    order: ModeCommandOrder::FollowKey,
                });
            }
        }
        Err(message) => step.error = Some(message),
    }
}

fn display_panes_pane_at(
    stores: &Stores,
    source_window: WindowId,
    wx: u32,
    wy: u32,
) -> Option<PaneId> {
    let mut panes = Vec::new();
    stores.state.collect_window_panes(source_window, &mut panes);
    let mut best_floating: Option<(u32, PaneId)> = None;
    let mut tiled_hit: Option<PaneId> = None;
    let x = i32::try_from(wx).ok()?;
    let y = i32::try_from(wy).ok()?;
    for pid in panes {
        let Some(detail) = stores.state.pane_detail(pid) else {
            continue;
        };
        let r = stores
            .state
            .pane_unzoomed_rect(source_window, pid)
            .map_or(detail.raw, |(rect, _)| rect);
        let right =
            r.x.saturating_add(i32::try_from(r.width).unwrap_or(i32::MAX));
        let bottom =
            r.y.saturating_add(i32::try_from(r.height).unwrap_or(i32::MAX));
        if x < r.x || x >= right || y < r.y || y >= bottom {
            continue;
        }
        if detail.flags.contains(PaneFlags::FLOATING) {
            let z = stores.state.pane_z_index(source_window, pid).unwrap_or(0);
            if best_floating.is_none_or(|(best_z, _)| z >= best_z) {
                best_floating = Some((z, pid));
            }
        } else if tiled_hit.is_none() {
            tiled_hit = Some(pid);
        }
    }
    best_floating.map(|(_, pid)| pid).or(tiled_hit)
}
