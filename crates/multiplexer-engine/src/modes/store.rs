use multiplexer_input::{RoutingState, TABLE_ACTIVITY_MAX, TableActivity, TableName};
use multiplexer_modes::copy::Settings as CopySettings;
use multiplexer_modes::prompt::{DEFAULT_HISTORY_LIMIT, PromptHistory};
use multiplexer_modes::tree::SortDirection;
use multiplexer_options::{Node as OptNode, OptionStore, SessionId as OptSessionId};
use multiplexer_state::{ClientId, PaneId, State, WindowId};

use crate::deadline::{DeadlineQueue, DeadlineTag};

use super::menu::cancel_menu_action;
use super::options::{read_number_option, read_string_option};
use super::{
    ActivePrompt, ClientModeState, CopyModeState, EditingPane, MODE_EVENTS_MAX, MenuSnapshot,
    MenuState, ModeEvent, ModeExitAction, ModePushPlan, ModeStore, ModeZoom, PANE_MODES_MAX,
    PaneEditorPid, PaneMode, PaneModeEntry, PaneModeKind, PaneModeState, PendingEditorStart,
    PoppedMode, PopupState, PromptSnapshot, ProvisionalPaneMode, PushOutcome, PushResult,
    SwitchModeState, SwitchSnapshot, TreeModeId, TreeModeState, TreeSnapshot, WINDOW_MENUS_MAX,
    WindowMenuFocusState, mode_updates_on_status,
};

impl ModeStore {
    pub(crate) fn new() -> Self {
        Self {
            prompt_history: PromptHistory::try_new(DEFAULT_HISTORY_LIMIT)
                .expect("default prompt history limit fits"),
            clients: Vec::new(),
            panes: Vec::new(),
            provisional_top: None,
            updatable_mode_panes: 0,
            window_menus: Vec::new(),
            table_activity: TableActivity::try_new(TABLE_ACTIVITY_MAX)
                .expect("the table activity maximum is its own limit and is not zero"),
            events: Vec::new(),
            notified_events: 0,
            editing_panes: Vec::new(),
            pending_editor_starts: Vec::new(),
            cancelled_editor_panes: Vec::new(),
            next_popup_open_id: 1,
            next_tree_mode_id: 1,
            next_mode_id: 1,
            closed_popups: Vec::new(),
        }
    }

    pub(crate) fn init_client(&mut self, id: ClientId) {
        let _ = self.client_mut_or_insert(id);
    }

    pub(crate) fn is_pane_editing(&self, pane: PaneId) -> bool {
        self.editing_panes.iter().any(|entry| entry.pane == pane)
    }

    pub(crate) fn pane_editor_pid(&self, pane: PaneId) -> Option<PaneEditorPid> {
        self.editing_panes
            .iter()
            .find(|entry| entry.pane == pane)
            .map(|entry| entry.pid)
    }

    pub(crate) fn editing_pane_count(&self) -> usize {
        self.editing_panes.len()
    }

    pub(crate) fn mark_pane_editing(&mut self, pane: PaneId) {
        if !self.is_pane_editing(pane) {
            self.editing_panes.push(EditingPane {
                pane,
                pid: PaneEditorPid::Pending,
            });
        }
    }

    pub(crate) fn set_pane_editor_pid(&mut self, pane: PaneId, pid: u32) {
        if let Some(entry) = self
            .editing_panes
            .iter_mut()
            .find(|entry| entry.pane == pane)
        {
            entry.pid = PaneEditorPid::Running(pid);
        }
    }

    pub(crate) fn clear_pane_editing(&mut self, pane: PaneId) {
        self.editing_panes.retain(|entry| entry.pane != pane);
    }

    pub(crate) fn queue_editor_start(&mut self, pending: PendingEditorStart) {
        self.mark_pane_editing(pending.chooser_pane);
        self.pending_editor_starts.push(pending);
    }

    pub(crate) fn drain_pending_editor_starts(&mut self) -> Vec<PendingEditorStart> {
        std::mem::take(&mut self.pending_editor_starts)
    }

    pub(crate) fn mark_editor_cancelled(&mut self, pane: PaneId) {
        self.clear_pane_editing(pane);
        if !self.cancelled_editor_panes.contains(&pane) {
            self.cancelled_editor_panes.push(pane);
        }
    }

    pub(crate) fn drain_cancelled_editor_panes(&mut self) -> Vec<PaneId> {
        std::mem::take(&mut self.cancelled_editor_panes)
    }

    pub(crate) fn push_event(&mut self, event: ModeEvent) {
        assert!(
            self.events.len() < MODE_EVENTS_MAX,
            "mode event buffer overflow ({} events, max {MODE_EVENTS_MAX})",
            self.events.len() + 1
        );
        self.events.push(event);
    }

    pub(crate) fn has_events(&self) -> bool {
        !self.events.is_empty()
    }

    pub(crate) fn unnotified_events(&self) -> &[ModeEvent] {
        &self.events[self.notified_events..]
    }

    pub(crate) fn mark_events_notified(&mut self) {
        self.notified_events = self.events.len();
    }

    pub(crate) fn drain_events(&mut self, out: &mut Vec<ModeEvent>) {
        out.clear();
        out.append(&mut self.events);
        self.notified_events = 0;
    }

    pub(crate) const fn prompt_history(&self) -> &PromptHistory {
        &self.prompt_history
    }

    pub(crate) const fn prompt_history_mut(&mut self) -> &mut PromptHistory {
        &mut self.prompt_history
    }

    pub(crate) fn sync_history_limit(
        &mut self,
        options: &OptionStore,
    ) -> Result<(), (&'static str, Vec<u8>)> {
        let limit = read_number_option(options, OptNode::Server, b"prompt-history-limit")
            .unwrap_or(i64::from(DEFAULT_HISTORY_LIMIT));
        let limit_u32 = if limit <= 0 {
            0
        } else {
            u32::try_from(limit).unwrap_or(u32::MAX)
        };
        if let Err(err) = self.prompt_history.set_limit(limit_u32) {
            let quirk = err
                .quirk_id()
                .unwrap_or("limit.modes.prompt-history-entries");
            return Err((quirk, err.to_string().into_bytes()));
        }
        Ok(())
    }

    pub(crate) const fn has_any_updatable_pane_mode(&self) -> bool {
        self.updatable_mode_panes > 0
    }

    pub(crate) fn check_updatable_mode_count(&self) {
        assert!(self.provisional_top.is_none());
        let counted = u32::try_from(
            self.panes
                .iter()
                .filter(|state| mode_updates_on_status(state.stack.last().map(|top| top.kind)))
                .count(),
        )
        .expect("pane mode count fits u32");
        assert_eq!(self.updatable_mode_panes, counted);
    }

    pub(crate) fn pane_has_updatable_mode(&self, pane: PaneId) -> bool {
        mode_updates_on_status(self.pane(pane).and_then(|p| p.stack.last()).map(|e| e.kind))
    }

    pub(crate) fn pane_has_tree_mode(&self, pane: PaneId) -> bool {
        self.pane(pane)
            .and_then(|p| p.stack.last())
            .is_some_and(|e| matches!(e.mode, PaneMode::Tree(_)))
    }

    pub(crate) fn pane_mode_push_plan(&self, pane: PaneId, kind: PaneModeKind) -> ModePushPlan {
        let Some(state) = self.pane(pane) else {
            return ModePushPlan::PushNew { depth: 1 };
        };
        if state.stack.last().is_some_and(|top| top.kind == kind) {
            return ModePushPlan::AlreadyTop;
        }
        let no_stack = state.stack.last().is_some_and(|top| top.kind.no_stack());
        if no_stack
            && state
                .stack
                .last()
                .is_some_and(|top| top.exit_action == ModeExitAction::KillPane)
        {
            return ModePushPlan::KillNoStackTop;
        }
        let remaining = if no_stack {
            &state.stack[..state.stack.len() - 1]
        } else {
            &state.stack[..]
        };
        if remaining.iter().any(|entry| entry.kind == kind) {
            return ModePushPlan::MoveExistingToTop;
        }
        if remaining.len() >= PANE_MODES_MAX as usize {
            return ModePushPlan::StackFull;
        }
        ModePushPlan::PushNew {
            depth: u32::try_from(remaining.len() + 1)
                .expect("mode stack bounded by PANE_MODES_MAX"),
        }
    }

    pub(crate) const fn begin_provisional_mode(
        &mut self,
        pane: PaneId,
        kind: PaneModeKind,
        depth: u32,
    ) {
        self.provisional_top = Some(ProvisionalPaneMode { pane, kind, depth });
    }

    pub(crate) const fn clear_provisional_mode(&mut self) {
        self.provisional_top = None;
    }

    fn adjust_updatable_mode_count(
        &mut self,
        before: Option<PaneModeKind>,
        after: Option<PaneModeKind>,
    ) {
        match (
            mode_updates_on_status(before),
            mode_updates_on_status(after),
        ) {
            (false, true) => {
                self.updatable_mode_panes = self.updatable_mode_panes.saturating_add(1);
            }
            (true, false) => {
                assert!(
                    self.updatable_mode_panes > 0,
                    "updatable mode count underflow: before={before:?}, after={after:?}"
                );
                self.updatable_mode_panes -= 1;
            }
            (false, false) | (true, true) => {}
        }
    }

    pub(crate) fn pane_top_mode(&self, pane: PaneId) -> Option<PaneModeKind> {
        if let Some(provisional) = self.provisional_top
            && provisional.pane == pane
        {
            return Some(provisional.kind);
        }
        self.pane(pane)?.stack.last().map(|entry| entry.kind)
    }

    pub(crate) fn pane_top_mode_meta(&self, pane: PaneId) -> Option<PoppedMode> {
        self.pane(pane)?.stack.last().map(|entry| PoppedMode {
            zoom: entry.zoom,
            exit_action: entry.exit_action,
        })
    }

    pub(crate) fn collect_pane_mode_metas(&self, pane: PaneId, out: &mut Vec<PoppedMode>) {
        out.clear();
        if let Some(state) = self.pane(pane) {
            out.extend(state.stack.iter().rev().map(|entry| PoppedMode {
                zoom: entry.zoom,
                exit_action: entry.exit_action,
            }));
        }
    }

    pub(crate) fn pane_mode_id(&self, pane: PaneId, kind: PaneModeKind) -> Option<u64> {
        self.pane(pane)?
            .stack
            .iter()
            .find(|entry| entry.kind == kind)
            .map(|entry| entry.id)
    }

    pub(crate) fn pane_mode_depth(&self, pane: PaneId) -> u32 {
        if let Some(provisional) = self.provisional_top
            && provisional.pane == pane
        {
            return provisional.depth;
        }
        self.pane(pane).map_or(0, |state| {
            u32::try_from(state.stack.len()).expect("mode stack bounded by PANE_MODES_MAX")
        })
    }

    pub(crate) fn pane_copy_mode(&self, pane: PaneId) -> Option<&CopyModeState> {
        match &self.pane(pane)?.stack.last()?.mode {
            PaneMode::Copy(state) => Some(state),
            _ => None,
        }
    }

    pub(crate) fn pane_copy_settings(&self, pane: PaneId) -> Option<&CopySettings> {
        self.pane_copy_mode(pane).map(|state| &state.settings)
    }

    pub(crate) fn pane_copy_repeat_prefix(&self, pane: PaneId) -> Option<u32> {
        self.pane_copy_mode(pane).map(|state| state.repeat_prefix)
    }

    pub(crate) fn pane_tree_state(&self, pane: PaneId) -> Option<&TreeModeState> {
        match &self.pane(pane)?.stack.last()?.mode {
            PaneMode::Tree(state) => Some(state),
            _ => None,
        }
    }

    pub(crate) fn pane_tree_identity(&self, pane: PaneId) -> Option<(TreeModeId, u64)> {
        self.pane_tree_state(pane)
            .map(|state| (state.id, state.rebuild_gen))
    }

    pub(crate) fn pane_switch_state(&self, pane: PaneId) -> Option<&SwitchModeState> {
        match &self.pane(pane)?.stack.last()?.mode {
            PaneMode::Switch(state) => Some(state),
            _ => None,
        }
    }

    pub(crate) fn pane_prompt(&self, pane: PaneId) -> Option<&ActivePrompt> {
        self.pane(pane)?.prompt.as_ref()
    }

    pub(crate) fn pane_tree_snapshot(
        &self,
        pane: PaneId,
        width: u32,
        height: u32,
    ) -> Option<TreeSnapshot> {
        let PaneMode::Tree(state) = &self.pane(pane)?.stack.last()?.mode else {
            return None;
        };
        let view = state.tree.view(width, height);
        let rows = view.rows.into_iter().map(|row| row.rendered).collect();
        Some(TreeSnapshot {
            rows,
            current: state.tree.current_line(),
            tagged_count: state.tree.tagged_count(),
            sort_order: state.tree.sort_order().map(|o| o.as_bytes().to_vec()),
            reversed: state.tree.sort_direction() == SortDirection::Reversed,
            filter: state.tree.filter().map(<[u8]>::to_vec),
            filter_no_matches: state.tree.filter_no_matches(),
            preview_view: state.tree.preview_view().as_bytes().to_vec(),
            hide_preview_this_pane: state.hide_preview_this_pane,
        })
    }

    pub(crate) fn pane_switch_snapshot(&self, pane: PaneId) -> Option<SwitchSnapshot> {
        let PaneMode::Switch(state) = &self.pane(pane)?.stack.last()?.mode else {
            return None;
        };
        let matches = state
            .matches
            .iter()
            .filter_map(|&idx| state.items.get(idx).map(|item| item.text.clone()))
            .collect();
        Some(SwitchSnapshot {
            filter: state.filter.clone(),
            matches,
            current: state.current,
        })
    }

    pub(crate) fn client_prompt_snapshot(
        &self,
        client: ClientId,
        width: u32,
    ) -> Option<PromptSnapshot> {
        self.client(client)?
            .prompt
            .as_ref()
            .map(|p| p.snapshot(width))
    }

    pub(crate) fn pane_prompt_snapshot(&self, pane: PaneId, width: u32) -> Option<PromptSnapshot> {
        self.pane(pane)?.prompt.as_ref().map(|p| p.snapshot(width))
    }

    pub(crate) fn client_message(&self, client: ClientId) -> Option<&[u8]> {
        self.client(client)?.last_message.as_deref()
    }

    pub(crate) fn client_message_ignore_keys(&self, client: ClientId) -> bool {
        self.client(client)
            .is_some_and(|c| c.last_message.is_some() && c.message_ignore_keys)
    }

    pub(crate) fn clear_client_message(&mut self, client: ClientId) {
        if let Some(cm) = self.client_mut(client) {
            cm.last_message = None;
            cm.message_ignore_keys = false;
        }
    }

    pub(crate) fn client_prompt(&self, client: ClientId) -> Option<&ActivePrompt> {
        self.client(client)?.prompt.as_ref()
    }

    pub(crate) fn client_prompt_mut(&mut self, client: ClientId) -> Option<&mut ActivePrompt> {
        self.client_mut(client)?.prompt.as_mut()
    }

    pub(crate) fn pane_prompt_mut(&mut self, pane: PaneId) -> Option<&mut ActivePrompt> {
        self.pane_mut(pane)?.prompt.as_mut()
    }

    pub(crate) fn has_client_prompt(&self, client: ClientId) -> bool {
        self.client(client).is_some_and(|c| c.prompt.is_some())
    }

    pub(crate) fn has_pane_prompt(&self, pane: PaneId) -> bool {
        self.pane(pane).is_some_and(|p| p.prompt.is_some())
    }

    pub(crate) fn has_any_pane_prompt(&self) -> bool {
        self.panes.iter().any(|p| p.prompt.is_some())
    }

    pub(crate) fn set_client_prompt(&mut self, client: ClientId, prompt: ActivePrompt) {
        self.client_mut_or_insert(client).prompt = Some(prompt);
    }

    pub(crate) fn set_pane_prompt(&mut self, pane: PaneId, prompt: ActivePrompt) {
        let prompt_type = prompt.prompt_type();
        let old = self.pane_mut_or_insert(pane).prompt.replace(prompt);
        if let Some(prev) = old {
            self.push_event(ModeEvent::PromptClosed {
                pane,
                prompt_type: prev.prompt_type(),
            });
        }
        self.push_event(ModeEvent::PromptOpened { pane, prompt_type });
    }

    pub(super) fn restore_pane_prompt(&mut self, pane: PaneId, prompt: ActivePrompt) {
        self.pane_mut_or_insert(pane).prompt = Some(prompt);
    }

    pub(crate) fn has_window_menu(&self, window: WindowId) -> bool {
        self.window_menus
            .binary_search_by_key(&window, |&(wid, _)| wid)
            .is_ok()
    }

    pub(crate) fn window_menu(&self, window: WindowId) -> Option<&MenuState> {
        let idx = self
            .window_menus
            .binary_search_by_key(&window, |&(wid, _)| wid)
            .ok()?;
        Some(&self.window_menus[idx].1)
    }

    pub(crate) fn pane_display_panes_info(&self, pane: PaneId) -> Option<(WindowId, u32, u32)> {
        match &self.pane(pane)?.stack.last()?.mode {
            PaneMode::DisplayPanes(state) => Some((
                state.source_window,
                state.panes.pane_count(),
                state.panes.base_index(),
            )),
            _ => None,
        }
    }

    pub(crate) fn window_menu_snapshot(&self, window: WindowId) -> Option<MenuSnapshot> {
        self.window_menu(window).map(MenuState::snapshot)
    }

    pub(crate) fn window_menu_ids(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.window_menus.iter().map(|&(wid, _)| wid)
    }

    pub(crate) fn open_window_menu(&mut self, window: WindowId, menu: MenuState) {
        if let Some(old) = self.take_window_menu(window) {
            cancel_menu_action(old.action);
            self.push_event(ModeEvent::WindowMenuFocus {
                window,
                state: WindowMenuFocusState::Closed,
            });
        }
        self.restore_window_menu(window, menu);
        self.push_event(ModeEvent::WindowMenuFocus {
            window,
            state: WindowMenuFocusState::Opened,
        });
    }

    pub(crate) fn resize_window_menu(&mut self, window: WindowId, width: u32, height: u32) -> bool {
        let Ok(idx) = self
            .window_menus
            .binary_search_by_key(&window, |&(wid, _)| wid)
        else {
            return false;
        };
        let menu = &mut self.window_menus[idx].1;
        if menu.x.saturating_add(menu.width) > width {
            menu.x = width.saturating_sub(menu.width);
        }
        if menu.y.saturating_add(menu.height) > height {
            menu.y = height.saturating_sub(menu.height);
        }
        true
    }

    pub(crate) fn remove_window(&mut self, window: WindowId) {
        if let Some(old) = self.take_window_menu(window) {
            cancel_menu_action(old.action);
        }
    }

    pub(crate) fn has_client_popup(&self, client: ClientId) -> bool {
        self.client(client).is_some_and(|c| c.popup.is_some())
    }

    pub(crate) fn client_popup(&self, client: ClientId) -> Option<&PopupState> {
        self.client(client)?.popup.as_ref()
    }

    pub(crate) fn client_popup_mut(&mut self, client: ClientId) -> Option<&mut PopupState> {
        self.client_mut(client)?.popup.as_mut()
    }

    pub(crate) fn allocate_popup_open_id(&mut self) -> u64 {
        let id = self.next_popup_open_id;
        self.next_popup_open_id = id.wrapping_add(1).max(1);
        id
    }

    pub(crate) fn allocate_tree_mode_id(&mut self) -> TreeModeId {
        let id = self.next_tree_mode_id;
        self.next_tree_mode_id = id.wrapping_add(1).max(1);
        TreeModeId(id)
    }

    #[cfg(test)]
    pub(crate) const fn next_tree_mode_id(&self) -> u64 {
        self.next_tree_mode_id
    }

    pub(crate) fn push_closed_popup(&mut self, client: ClientId, status: u32) {
        if self.closed_popups.len() < MODE_EVENTS_MAX {
            self.closed_popups.push((client, status));
        }
    }

    pub(crate) fn take_closed_popups(&mut self) -> Vec<(ClientId, u32)> {
        std::mem::take(&mut self.closed_popups)
    }

    pub(crate) fn set_client_popup(&mut self, client: ClientId, popup: PopupState) {
        self.client_mut_or_insert(client).popup = Some(popup);
        self.push_event(ModeEvent::ClientPopupFocus { client });
    }

    pub(crate) fn take_client_popup(&mut self, client: ClientId) -> Option<PopupState> {
        let taken = self.client_mut(client)?.popup.take()?;
        self.push_event(ModeEvent::ClientPopupFocus { client });
        Some(taken)
    }

    pub(crate) fn client_key_table<'a>(
        &'a self,
        state: &State,
        options: &'a OptionStore,
        client: ClientId,
    ) -> Option<&'a [u8]> {
        let client_snap = state.client(client)?;
        let node = match client_snap.session {
            Some(sid) => OptNode::Session(OptSessionId(sid.raw())),
            None => OptNode::GlobalSession,
        };
        let default_table = read_string_option(options, node, b"key-table")
            .filter(|s| !s.is_empty())
            .unwrap_or(b"root");
        match self.client(client) {
            Some(entry) => Some(entry.routing.active_table(default_table)),
            None => Some(default_table),
        }
    }

    pub(crate) fn switch_client_key_table(
        &mut self,
        client: ClientId,
        table: &[u8],
    ) -> Result<(), Vec<u8>> {
        let name = TableName::try_new(table).map_err(|err| err.to_string().into_bytes())?;
        let entry = self.client_mut_or_insert(client);
        entry.routing = entry.routing.with_table(name);
        Ok(())
    }

    pub(crate) fn reset_client_key_table(
        &mut self,
        client: ClientId,
        default_table: &[u8],
        now_ms: u64,
        deadlines: &mut DeadlineQueue,
    ) {
        deadlines.cancel_matching(DeadlineTag::KeyRepeat, client.raw());
        let next = RoutingState::new()
            .with_default_table(default_table, &mut self.table_activity, now_ms)
            .unwrap_or_else(|_| RoutingState::new());
        self.client_mut_or_insert(client).routing = next;
    }

    pub(crate) fn set_top_mode_zoom(&mut self, pane: PaneId, zoom: ModeZoom) {
        if let Some(entry) = self.pane_mut(pane).and_then(|p| p.stack.last_mut()) {
            entry.zoom = zoom;
        }
    }

    fn pop_no_stack_top(
        entry_state: &mut PaneModeState,
        pane: PaneId,
        deadlines: &mut DeadlineQueue,
    ) -> Option<(PaneModeKind, Option<PaneModeKind>, PoppedMode)> {
        if !entry_state
            .stack
            .last()
            .is_some_and(|top| top.kind.no_stack())
        {
            return None;
        }
        let popped = entry_state.stack.pop()?;
        if popped.kind == PaneModeKind::DisplayPanes {
            deadlines.cancel_matching(DeadlineTag::DisplayPanes, pane.raw());
        }
        let next_top = entry_state.stack.last().map(|top| top.kind);
        let popped_info = PoppedMode {
            zoom: popped.zoom,
            exit_action: popped.exit_action,
        };
        Some((popped.kind, next_top, popped_info))
    }

    pub(crate) fn push_pane_mode_with_exit(
        &mut self,
        pane: PaneId,
        kind: PaneModeKind,
        mode: PaneMode,
        exit_action: ModeExitAction,
        deadlines: &mut DeadlineQueue,
    ) -> Result<PushResult, Vec<u8>> {
        let before_top = self.pane_top_mode(pane);
        let id = self.next_mode_id;
        let exited_no_stack: Option<(PaneModeKind, Option<PaneModeKind>, PoppedMode)>;
        let mut killed_no_stack: Option<PoppedMode> = None;
        let previous: Option<PaneModeKind>;
        let outcome: PushOutcome;
        let mut overflow_err: Option<Vec<u8>> = None;
        {
            let entry_state = self.pane_mut_or_insert(pane);
            if entry_state.stack.last().is_some_and(|top| top.kind == kind) {
                return Ok(PushResult {
                    outcome: PushOutcome::AlreadyTop,
                    killed_no_stack: None,
                });
            }
            exited_no_stack = Self::pop_no_stack_top(entry_state, pane, deadlines);
            if let Some((_, _, popped_info)) = exited_no_stack
                && popped_info.exit_action == ModeExitAction::KillPane
            {
                killed_no_stack = Some(popped_info);
                outcome = PushOutcome::AlreadyTop;
                previous = None;
            } else {
                previous = entry_state.stack.last().map(|top| top.kind);
                if let Some(pos) = entry_state.stack.iter().position(|e| e.kind == kind) {
                    let mut existing = entry_state.stack.remove(pos);
                    existing.exit_action = exit_action;
                    entry_state.stack.push(existing);
                    outcome = PushOutcome::MovedToTop;
                } else if entry_state.stack.len() >= PANE_MODES_MAX as usize {
                    outcome = PushOutcome::AlreadyTop;
                    overflow_err =
                        Some(format!("pane mode stack full (max {PANE_MODES_MAX})").into_bytes());
                } else {
                    entry_state.stack.push(PaneModeEntry {
                        id,
                        kind,
                        mode,
                        zoom: ModeZoom::None,
                        exit_action,
                    });
                    self.next_mode_id = id.wrapping_add(1).max(1);
                    outcome = PushOutcome::Entered;
                }
            }
        }
        let after_top = self.pane_top_mode(pane);
        self.adjust_updatable_mode_count(before_top, after_top);
        if let Some(err) = overflow_err {
            return Err(err);
        }
        if let Some((prev_kind, next_top, _)) = exited_no_stack {
            self.push_event(ModeEvent::ModeExited {
                pane,
                previous: prev_kind,
                current: next_top,
            });
        }
        if killed_no_stack.is_none() {
            self.push_event(ModeEvent::ModeEntered {
                pane,
                previous,
                current: kind,
            });
        }
        Ok(PushResult {
            outcome,
            killed_no_stack,
        })
    }

    pub(crate) fn pop_pane_mode(
        &mut self,
        pane: PaneId,
        deadlines: &mut DeadlineQueue,
    ) -> Option<PoppedMode> {
        let (popped_kind, popped_mode, next_kind) = {
            let state = self.pane_mut(pane)?;
            let popped = state.stack.pop()?;
            if popped.kind == PaneModeKind::DisplayPanes {
                deadlines.cancel_matching(DeadlineTag::DisplayPanes, pane.raw());
            }
            if matches!(popped.mode, PaneMode::Tree(_))
                && matches!(
                    state.prompt,
                    Some(ActivePrompt::TreePrompt { .. } | ActivePrompt::TreeConfirm { .. })
                )
            {
                state.prompt = None;
            }
            (
                popped.kind,
                PoppedMode {
                    zoom: popped.zoom,
                    exit_action: popped.exit_action,
                },
                state.stack.last().map(|top| top.kind),
            )
        };
        self.adjust_updatable_mode_count(Some(popped_kind), next_kind);
        self.push_event(ModeEvent::ModeExited {
            pane,
            previous: popped_kind,
            current: next_kind,
        });
        Some(popped_mode)
    }

    pub(crate) fn pop_all_pane_modes(
        &mut self,
        pane: PaneId,
        deadlines: &mut DeadlineQueue,
    ) -> Vec<PoppedMode> {
        let before_top = self.pane_top_mode(pane);
        let mut popped_list = Vec::new();
        let mut popped_modes: Vec<(PaneModeKind, Option<PaneModeKind>)> = Vec::new();
        if let Some(state) = self.pane_mut(pane) {
            while let Some(popped) = state.stack.pop() {
                if matches!(popped.mode, PaneMode::Tree(_))
                    && matches!(
                        state.prompt,
                        Some(ActivePrompt::TreePrompt { .. } | ActivePrompt::TreeConfirm { .. })
                    )
                {
                    state.prompt = None;
                }
                popped_list.push(PoppedMode {
                    zoom: popped.zoom,
                    exit_action: popped.exit_action,
                });
                let next_kind = state.stack.last().map(|top| top.kind);
                popped_modes.push((popped.kind, next_kind));
            }
        }
        self.adjust_updatable_mode_count(before_top, None);
        deadlines.cancel_matching(DeadlineTag::DisplayPanes, pane.raw());
        for (previous, current) in popped_modes {
            self.push_event(ModeEvent::ModeExited {
                pane,
                previous,
                current,
            });
        }
        popped_list
    }

    pub(crate) fn expire_display_panes(&mut self, pane: PaneId) -> Option<PoppedMode> {
        let (popped_mode, next_kind) = {
            let state = self.pane_mut(pane)?;
            if !state
                .stack
                .last()
                .is_some_and(|entry| entry.kind == PaneModeKind::DisplayPanes)
            {
                return None;
            }
            let popped = state.stack.pop()?;
            (
                PoppedMode {
                    zoom: popped.zoom,
                    exit_action: popped.exit_action,
                },
                state.stack.last().map(|top| top.kind),
            )
        };
        self.adjust_updatable_mode_count(Some(PaneModeKind::DisplayPanes), next_kind);
        self.push_event(ModeEvent::ModeExited {
            pane,
            previous: PaneModeKind::DisplayPanes,
            current: next_kind,
        });
        Some(popped_mode)
    }

    pub(crate) fn remove_pane(&mut self, pane: PaneId, deadlines: &mut DeadlineQueue) {
        if let Ok(idx) = self.panes.binary_search_by_key(&pane, |p| p.id) {
            let removed = self.panes.remove(idx);
            let before_top = removed.stack.last().map(|top| top.kind);
            self.adjust_updatable_mode_count(before_top, None);
        }
        deadlines.cancel_matching(DeadlineTag::DisplayPanes, pane.raw());
        for client in &mut self.clients {
            let stale = matches!(
                client.prompt,
                Some(ActivePrompt::TreePrompt { pane: p, .. } | ActivePrompt::TreeConfirm { pane: p, .. })
                    if p == pane
            );
            if stale {
                client.prompt = None;
            }
        }
    }

    pub(crate) fn remove_client(&mut self, client: ClientId, deadlines: &mut DeadlineQueue) {
        if let Ok(idx) = self.clients.binary_search_by_key(&client, |c| c.id) {
            self.clients.remove(idx);
        }
        deadlines.cancel_matching(DeadlineTag::KeyRepeat, client.raw());
    }

    pub(crate) fn copy_mode_mut(&mut self, pane: PaneId) -> Option<&mut CopyModeState> {
        match &mut self.pane_mut(pane)?.stack.last_mut()?.mode {
            PaneMode::Copy(state) => Some(state),
            _ => None,
        }
    }

    pub(super) fn client(&self, id: ClientId) -> Option<&ClientModeState> {
        let idx = self.clients.binary_search_by_key(&id, |c| c.id).ok()?;
        Some(&self.clients[idx])
    }

    pub(super) fn client_mut(&mut self, id: ClientId) -> Option<&mut ClientModeState> {
        let idx = self.clients.binary_search_by_key(&id, |c| c.id).ok()?;
        Some(&mut self.clients[idx])
    }

    pub(super) fn client_mut_or_insert(&mut self, id: ClientId) -> &mut ClientModeState {
        match self.clients.binary_search_by_key(&id, |c| c.id) {
            Ok(idx) => &mut self.clients[idx],
            Err(pos) => {
                self.clients.insert(
                    pos,
                    ClientModeState {
                        id,
                        routing: RoutingState::new(),
                        prompt: None,
                        popup: None,
                        last_message: None,
                        message_ignore_keys: false,
                        last_mouse_x: 0,
                        last_mouse_y: 0,
                        last_mouse_b: 0,
                        drag_start_x: 0,
                        drag_start_y: 0,
                        mouse_drag: None,
                    },
                );
                &mut self.clients[pos]
            }
        }
    }

    pub(super) fn pane(&self, id: PaneId) -> Option<&PaneModeState> {
        let idx = self.panes.binary_search_by_key(&id, |p| p.id).ok()?;
        Some(&self.panes[idx])
    }

    pub(super) fn pane_mut(&mut self, id: PaneId) -> Option<&mut PaneModeState> {
        let idx = self.panes.binary_search_by_key(&id, |p| p.id).ok()?;
        Some(&mut self.panes[idx])
    }

    fn pane_mut_or_insert(&mut self, id: PaneId) -> &mut PaneModeState {
        match self.panes.binary_search_by_key(&id, |p| p.id) {
            Ok(idx) => &mut self.panes[idx],
            Err(pos) => {
                self.panes.insert(
                    pos,
                    PaneModeState {
                        id,
                        stack: Vec::new(),
                        prompt: None,
                    },
                );
                &mut self.panes[pos]
            }
        }
    }

    pub(super) fn take_client_prompt(&mut self, client: ClientId) -> Option<ActivePrompt> {
        self.client_mut(client)?.prompt.take()
    }

    pub(super) fn take_pane_prompt(&mut self, pane: PaneId) -> Option<ActivePrompt> {
        self.pane_mut(pane)?.prompt.take()
    }

    pub(super) fn take_window_menu(&mut self, window: WindowId) -> Option<MenuState> {
        let idx = self
            .window_menus
            .binary_search_by_key(&window, |&(wid, _)| wid)
            .ok()?;
        Some(self.window_menus.remove(idx).1)
    }

    pub(super) fn restore_window_menu(&mut self, window: WindowId, menu: MenuState) {
        let Err(pos) = self
            .window_menus
            .binary_search_by_key(&window, |&(wid, _)| wid)
        else {
            panic!("window menu already open for window {window}");
        };
        assert!(
            self.window_menus.len() < WINDOW_MENUS_MAX,
            "window menu limit exceeded ({} menus, max {WINDOW_MENUS_MAX})",
            self.window_menus.len() + 1
        );
        self.window_menus.insert(pos, (window, menu));
    }

    pub(crate) fn set_client_message(&mut self, client: ClientId, message: Vec<u8>) {
        self.set_client_message_with_flags(client, message, false);
    }

    pub(crate) fn set_client_message_with_flags(
        &mut self,
        client: ClientId,
        message: Vec<u8>,
        ignore_keys: bool,
    ) {
        let cm = self.client_mut_or_insert(client);
        cm.last_message = Some(message);
        cm.message_ignore_keys = ignore_keys;
    }
}
