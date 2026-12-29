use multiplexer_options::{Node as OptNode, OptionValue, ScalarValue};
use multiplexer_state::{
    PaneId, WindowId,
    buffers::{BUFFER_BYTES_MAX, BufferLimit},
};

use crate::{
    alerts,
    clients::{self, ClientFlags},
    hooks,
    io::{
        CLIPBOARD_SELECTION_BYTES_MAX, CURSOR_CHARACTER_BYTES_MAX, ClientKind, Difference, Output,
        PANE_TABS_MAX, PaneFact, PaneShellMark, RedrawScope, Reply, ReplyKind, Request,
        RequestKind, TerminalFeatures,
    },
    stores::PaneMeta,
};

use super::settle::push_error_reply;
use super::{EditorPhase, Engine};

impl Engine {
    pub(super) fn submit_pane_fact(
        &mut self,
        now_ms: u64,
        pane: PaneId,
        fact: PaneFact<'_>,
        output: &mut Output,
    ) {
        let Some(meta) = self.stores.pane_meta_mut(pane) else {
            push_error_reply(
                output,
                None,
                format!("can't find pane: {pane}").into_bytes(),
            );
            return;
        };
        match apply_pane_fact(meta, fact) {
            Ok(effect) => {
                if effect.copy_scrolled {
                    self.show_pane_scrollbar_auto_hide(now_ms, pane, output);
                }
                if effect.status_changed
                    && let Some(window) = self.stores.state.pane(pane).map(|p| p.window)
                {
                    self.stores.mark_status_window(window);
                }
                if let PaneFact::Tty(tty) = fact {
                    if tty.len() <= multiplexer_state::NAME_BYTES_MAX {
                        drop(self.stores.state.set_pane_tty(pane, tty));
                    } else {
                        drop(self.stores.state.clear_pane_tty(pane));
                    }
                }
                output.push_reply(Reply {
                    command: None,
                    kind: ReplyKind::Ok { lines: Vec::new() },
                });
                if let PaneFact::Title(title) = fact {
                    hooks::on_pane_title_changed(
                        &mut self.stores,
                        &mut self.hook_stage,
                        now_ms,
                        pane,
                        title,
                    );
                    self.flush_hook_stage_and_woken(output);
                    self.drain_if_ready(now_ms, output);
                }
            }
            Err(message) => push_error_reply(output, None, message),
        }
    }

    fn show_pane_scrollbar_auto_hide(&mut self, now_ms: u64, pane: PaneId, output: &mut Output) {
        if let Some((win, true)) = self.stores.show_pane_scrollbar_auto_hide(pane, now_ms) {
            self.emit_window_redraw_all(win, output);
        }
    }

    pub(super) fn expire_scrollbar_auto_hide(&mut self, pane: PaneId, output: &mut Output) {
        let changed = self.stores.pane_meta_mut(pane).is_some_and(|meta| {
            meta.sb_auto_hover = false;
            let was = meta.sb_auto_visible;
            meta.sb_auto_visible = false;
            was
        });
        if changed && let Some(pane_snap) = self.stores.state.pane(pane) {
            self.emit_window_redraw_all(pane_snap.window, output);
        }
    }

    fn emit_window_redraw_all(&mut self, window: WindowId, output: &mut Output) {
        let count = self.stores.clients.len();
        for idx in 0..count {
            let meta = &self.stores.clients[idx];
            if meta.kind != ClientKind::Terminal {
                continue;
            }
            let cid = meta.id;
            let Some(sid) = self.stores.state.client(cid).and_then(|c| c.session) else {
                continue;
            };
            let Some(sess) = self.stores.state.session(sid) else {
                continue;
            };
            if self
                .stores
                .state
                .window_link(sid, sess.current_window_index)
                .is_some_and(|link| link.window == window)
            {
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
    }

    pub(super) fn submit_pane_set_clipboard(
        &mut self,
        now_ms: u64,
        pane: PaneId,
        selection: &[u8],
        data: &[u8],
        output: &mut Output,
    ) {
        if let Err(msg) = validate_clipboard_sizes(selection, data) {
            push_error_reply(output, None, msg);
            return;
        }
        let Some(pane_snap) = self.stores.state.pane(pane) else {
            push_error_reply(
                output,
                None,
                format!("can't find pane: {pane}").into_bytes(),
            );
            return;
        };
        let set_clipboard = self
            .stores
            .options
            .get_only(OptNode::Server, b"set-clipboard")
            .map_or(1u32, |entry| match entry.value {
                OptionValue::Scalar(ScalarValue::Choice(choice)) => choice,
                _ => 1,
            });
        if set_clipboard != 2 || data.is_empty() {
            output.push_reply(Reply {
                command: None,
                kind: ReplyKind::Ok { lines: Vec::new() },
            });
            return;
        }
        let filtered_selection = filter_clipboard_selection(selection);
        self.emit_window_clipboard_requests(pane_snap.window, &filtered_selection, data, output);
        let limit = self.read_server_buffer_limit();
        match self
            .stores
            .buffers
            .paste_add(limit, now_ms / 1_000, None, data)
        {
            Ok(events) => self.stores.push_buffer_events(events),
            Err(err) => {
                if let Some(diff) = err.difference() {
                    output.push_difference(Difference::new(diff.quirk_id()));
                }
            }
        }
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
        hooks::fire_pane_set_clipboard(&mut self.stores, &mut self.hook_stage, now_ms, pane, false);
        self.flush_hook_stage_and_woken(output);
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
        self.drain_if_ready(now_ms, output);
    }

    fn emit_window_clipboard_requests(
        &mut self,
        window: WindowId,
        selection: &[u8],
        data: &[u8],
        output: &mut Output,
    ) {
        let mut client_ids = Vec::new();
        self.stores.state.collect_clients(&mut client_ids);
        for cid in client_ids {
            let Some(sid) = self.stores.state.client(cid).and_then(|c| c.session) else {
                continue;
            };
            let Some(cs) = self.stores.client_store.get(cid) else {
                continue;
            };
            if cs.flags.intersects(ClientFlags::UNATTACHED_FLAGS)
                || cs.flags.contains(ClientFlags::FROZEN)
            {
                continue;
            }
            let Some(meta) = self.stores.client_meta(cid) else {
                continue;
            };
            if meta.kind != ClientKind::Terminal
                || !meta.features.contains(TerminalFeatures::CLIPBOARD)
            {
                continue;
            }
            let Some(sess) = self.stores.state.session(sid) else {
                continue;
            };
            if self
                .stores
                .state
                .window_link(sid, sess.current_window_index)
                .is_none_or(|link| link.window != window)
            {
                continue;
            }
            let request_id = self.allocate_request_id();
            output.push_request(Request {
                id: request_id,
                kind: RequestKind::SetClipboard {
                    client: Some(cid),
                    selection: selection.to_vec(),
                    data: data.to_vec(),
                },
            });
        }
    }

    fn read_server_buffer_limit(&self) -> BufferLimit {
        let limit_num = self
            .stores
            .options
            .get_only(OptNode::Server, b"buffer-limit")
            .and_then(|entry| match entry.value {
                OptionValue::Scalar(ScalarValue::Number(n)) => u32::try_from(n).ok(),
                _ => None,
            })
            .unwrap_or(50)
            .max(1);
        BufferLimit::try_new(limit_num)
            .unwrap_or_else(|_| BufferLimit::try_new(50).expect("50 is a valid buffer limit"))
    }

    pub(super) fn submit_pane_shell_mark(
        &mut self,
        now_ms: u64,
        pane: PaneId,
        mark: PaneShellMark,
        output: &mut Output,
    ) {
        let Some(meta) = self.stores.pane_meta_mut(pane) else {
            push_error_reply(
                output,
                None,
                format!("can't find pane: {pane}").into_bytes(),
            );
            return;
        };
        let now_sec = i64::try_from(now_ms / 1_000).unwrap_or(i64::MAX);
        match mark {
            PaneShellMark::Prompt => {
                meta.last_prompt_sec = Some(now_sec);
                hooks::fire_pane_shell_prompt(
                    &mut self.stores,
                    &mut self.hook_stage,
                    now_ms,
                    pane,
                    false,
                );
            }
            PaneShellMark::CommandStarted => {
                meta.cmd_start_sec = Some(now_sec);
                meta.cmd_end_sec = None;
                meta.cmd_running = true;
                meta.cmd_status = None;
                hooks::fire_pane_command_event(
                    &mut self.stores,
                    &mut self.hook_stage,
                    now_ms,
                    pane,
                    b"pane-command-started",
                    false,
                );
            }
            PaneShellMark::CommandFinished { exit_status } => {
                meta.cmd_end_sec = Some(now_sec);
                meta.cmd_running = false;
                meta.cmd_status = Some(exit_status.unwrap_or(0));
                hooks::fire_pane_command_event(
                    &mut self.stores,
                    &mut self.hook_stage,
                    now_ms,
                    pane,
                    b"pane-command-finished",
                    false,
                );
            }
        }
        self.flush_hook_stage_and_woken(output);
        output.push_reply(Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        });
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_pane_exited(
        &mut self,
        now_ms: u64,
        pane: PaneId,
        status: crate::io::PaneExitStatus,
        output: &mut Output,
    ) {
        let editor_pos = self.active_editors.iter().position(|ed| {
            matches!(ed.phase, EditorPhase::Running { editor_pane, .. } if editor_pane == pane)
        });
        hooks::on_pane_exited(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            pane,
            status,
            output,
        );
        if let Some(pos) = editor_pos {
            self.on_editor_pane_exited(pos, status, output);
        }
        self.cleanup_vanished_editors(output);
        self.flush_hook_stage_and_woken(output);
        self.release_stale_waiting_prompt(output);
        self.purge_dead_clients(output);
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_pane_pipe_closed(
        &mut self,
        now_ms: u64,
        pane: PaneId,
        output: &mut Output,
    ) {
        hooks::on_pane_pipe_closed(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            pane,
            output,
        );
        self.flush_hook_stage_and_woken(output);
        self.release_stale_waiting_prompt(output);
        self.purge_dead_clients(output);
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_pane_activity(
        &mut self,
        now_ms: u64,
        pane: PaneId,
        last_output_ms: u64,
        output: &mut Output,
    ) {
        alerts::on_pane_activity(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            pane,
            last_output_ms,
            output,
        );
        self.flush_hook_stage_and_woken(output);
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn submit_pane_bell(
        &mut self,
        now_ms: u64,
        pane: PaneId,
        last_output_ms: u64,
        output: &mut Output,
    ) {
        alerts::on_pane_bell(
            &mut self.stores,
            &mut self.hook_stage,
            &mut self.next_request_id,
            now_ms,
            pane,
            last_output_ms,
            output,
        );
        self.flush_hook_stage_and_woken(output);
        self.drain_if_ready(now_ms, output);
    }
}

fn apply_cursor_character(meta: &mut PaneMeta, bytes: Option<&[u8]>) -> Result<(), Vec<u8>> {
    if let Some(slice) = bytes {
        if slice.len() > CURSOR_CHARACTER_BYTES_MAX {
            return Err(format!(
                "cursor character too long ({} bytes, max {CURSOR_CHARACTER_BYTES_MAX})",
                slice.len()
            )
            .into_bytes());
        }
        meta.cursor_character = Some(slice.to_vec());
    } else {
        meta.cursor_character = None;
    }
    Ok(())
}

fn apply_pane_tabs(meta: &mut PaneMeta, stops: &[u32]) -> Result<(), Vec<u8>> {
    if stops.len() > PANE_TABS_MAX {
        return Err(format!(
            "pane tabs too long ({} entries, max {PANE_TABS_MAX})",
            stops.len()
        )
        .into_bytes());
    }
    let mut sorted = stops.to_vec();
    crate::small_sort::sort_unstable(&mut sorted);
    sorted.dedup();
    meta.tabs = Some(sorted);
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct PaneFactEffect {
    copy_scrolled: bool,
    status_changed: bool,
}

fn set_bounded_changed(slot: &mut Vec<u8>, value: &[u8]) -> Result<bool, Vec<u8>> {
    let changed = slot.as_slice() != value;
    PaneMeta::set_bounded(slot, value)?;
    Ok(changed)
}

fn apply_pane_fact(meta: &mut PaneMeta, fact: PaneFact<'_>) -> Result<PaneFactEffect, Vec<u8>> {
    let mut effect = PaneFactEffect::default();
    match fact {
        PaneFact::Title(bytes) => {
            effect.status_changed = set_bounded_changed(&mut meta.title, bytes)?;
        }
        PaneFact::WorkingDirectory(bytes) => {
            PaneMeta::set_bounded(&mut meta.working_directory, bytes)?;
        }
        PaneFact::CurrentCommand(bytes) => {
            PaneMeta::set_bounded(&mut meta.current_command, bytes)?;
        }
        PaneFact::CurrentPid(pid) => meta.current_pid = pid,
        PaneFact::AlternateScreen(screen) => meta.alternate_screen = screen,
        PaneFact::KeyModes(modes) => meta.key_modes = modes,
        PaneFact::MouseModes(modes) => meta.mouse_modes = modes,
        PaneFact::Cursor(cursor) => meta.cursor = cursor,
        PaneFact::CursorCharacter(bytes) => apply_cursor_character(meta, bytes)?,
        PaneFact::History(history) => {
            effect.copy_scrolled =
                history.in_copy && history.copy_offset != meta.history.copy_offset;
            meta.history = history;
        }
        PaneFact::TerminalModes(modes) => meta.terminal_modes = modes,
        PaneFact::Colours(colours) => meta.colours = colours,
        PaneFact::ScrollRegion(region) => meta.scroll_region = Some(region),
        PaneFact::Output(output) => meta.output = output,
        PaneFact::SearchString(bytes) => PaneMeta::set_bounded(&mut meta.search_string, bytes)?,
        PaneFact::Tabs(stops) => apply_pane_tabs(meta, stops)?,
        PaneFact::Path(bytes) => {
            effect.status_changed = set_bounded_changed(&mut meta.path, bytes)?;
        }
        PaneFact::ProgressBar(pb) => {
            effect.status_changed = meta.progress_bar != pb;
            meta.progress_bar = pb;
        }
        PaneFact::Tty(bytes) => PaneMeta::set_bounded(&mut meta.tty, bytes)?,
    }
    Ok(effect)
}

fn validate_clipboard_sizes(selection: &[u8], data: &[u8]) -> Result<(), Vec<u8>> {
    if selection.len() > CLIPBOARD_SELECTION_BYTES_MAX {
        return Err(format!(
            "clipboard selection too large ({} bytes, max {CLIPBOARD_SELECTION_BYTES_MAX})",
            selection.len()
        )
        .into_bytes());
    }
    if data.len() > BUFFER_BYTES_MAX as usize {
        return Err(format!(
            "clipboard too large ({} bytes, max {BUFFER_BYTES_MAX})",
            data.len()
        )
        .into_bytes());
    }
    Ok(())
}

fn filter_clipboard_selection(raw: &[u8]) -> Vec<u8> {
    const ALLOWED: &[u8] = b"cpqs01234567";
    let mut out = Vec::with_capacity(ALLOWED.len());
    for &byte in raw {
        if ALLOWED.contains(&byte) && !out.contains(&byte) {
            out.push(byte);
        }
    }
    out
}
