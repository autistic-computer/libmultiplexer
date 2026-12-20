use std::cmp::Ordering;

use multiplexer_text::key::{self, KeyCode};

use crate::tree::customize::{
    OptionTargetMode, activate_item, answer_customize_prompt, confirm_reset_current,
    confirm_unset_current, is_resettable, open_editor, prompt_rename_array_key,
    should_step_up_on_reset, should_step_up_on_unset, unset_resets_to_default,
};
use crate::tree::limits::{TreeError, len_to_u32};
use crate::tree::sort::{SortOrder, compare_sort_keys, next_sort_order};
use crate::tree::state::{
    MASK_FLAGS, PendingPrompt, Tree, validate_filter_len, validate_search_len,
};
use crate::tree::template::replace_template;
use crate::tree::users::{
    AfterCommands, CallerRequest, ChooserKind, ClientDetachMode, ConfirmRequest, CustomizeItem,
    CustomizeRequest, ItemId, ItemPayload, KeyOutcome, PromptAccept, PromptKind, PromptRequest,
    SearchDirection, TagPolicy, TreeItem,
};

const KEY_F1: u64 = 0x0000_0002_0000_0008;
const KEY_HOME: u64 = 0x0000_0002_0000_0016;
const KEY_END: u64 = 0x0000_0002_0000_0017;
const KEY_NPAGE: u64 = 0x0000_0002_0000_0018;
const KEY_PPAGE: u64 = 0x0000_0002_0000_0019;
const KEY_UP: u64 = 0x0000_0002_0000_001b;
const KEY_DOWN: u64 = 0x0000_0002_0000_001c;
const KEY_LEFT: u64 = 0x0000_0002_0000_001d;
const KEY_RIGHT: u64 = 0x0000_0002_0000_001e;
const KEY_WHEELUP_PANE: u64 = 0x0000_0009_0000_0000;
const KEY_WHEELDOWN_PANE: u64 = 0x0000_0008_0000_0000;
const KEY_ENTER: u64 = 0x0d;
const KEY_ESCAPE: u64 = 0x1b;
const KEY_MOUSE_TYPE_MIN: u64 = 0x0000_0003_0000_0000;

const fn ascii(byte: u8) -> u64 {
    u64::from_le_bytes([byte, 0, 0, 0, 0, 0, 0, 0])
}

const KEY_CTRL_B: u64 = ascii(b'b') | key::CTRL;
const KEY_CTRL_F: u64 = ascii(b'f') | key::CTRL;
const KEY_CTRL_G: u64 = ascii(b'g') | key::CTRL;
const KEY_CTRL_H: u64 = ascii(b'h') | key::CTRL;
const KEY_CTRL_LBRACKET: u64 = ascii(b'[') | key::CTRL;
const KEY_CTRL_N: u64 = ascii(b'n') | key::CTRL;
const KEY_CTRL_P: u64 = ascii(b'p') | key::CTRL;
const KEY_CTRL_S: u64 = ascii(b's') | key::CTRL;
const KEY_CTRL_T: u64 = ascii(b't') | key::CTRL;
const KEY_META_MINUS: u64 = ascii(b'-') | key::META;
const KEY_META_PLUS: u64 = ascii(b'+') | key::META;
const KEY_SHIFT_UP: u64 = KEY_UP | key::SHIFT;
const KEY_SHIFT_DOWN: u64 = KEY_DOWN | key::SHIFT;

pub(crate) fn activate_current(tree: &mut Tree) -> KeyOutcome {
    if tree.lines.is_empty() {
        return KeyOutcome::Closed;
    }
    let outcome = handle_user_key(tree, KEY_ENTER);
    if !matches!(outcome, KeyOutcome::Closed | KeyOutcome::Chosen { .. }) {
        tree.clamp_preview_offset();
    }
    outcome
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeySource {
    Direct,
    Menu,
}

/// Commands and auto-accepted kills a context-menu key would trigger.
///
/// Returned by [`Tree::preview_menu_commands`] without mutating the [`Tree`],
/// so you can verify command-queue capacity before dispatching a menu choice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuKeyCommands {
    /// Expanded command lines that choosing the menu key would run.
    pub commands: Vec<Vec<u8>>,
    /// Number of items `x` or `X` would kill immediately under
    /// [`PromptAccept::AutoAccept`].
    pub kill_count: usize,
}

pub(crate) fn handle_key(tree: &mut Tree, key: KeyCode) -> KeyOutcome {
    handle_key_with_source(tree, key, KeySource::Direct)
}

pub(crate) fn handle_menu_key(tree: &mut Tree, key: KeyCode) -> KeyOutcome {
    handle_key_with_source(tree, key, KeySource::Menu)
}

pub(crate) fn preview_menu_commands(tree: &Tree, line: u32, key: KeyCode) -> MenuKeyCommands {
    if tree.lines.is_empty() || tree.help_visible {
        return MenuKeyCommands::default();
    }
    let Ok(line_idx) = usize::try_from(line) else {
        return MenuKeyCommands::default();
    };
    let Some(entry) = tree.lines.get(line_idx) else {
        return MenuKeyCommands::default();
    };
    let raw = key.raw() & !MASK_FLAGS;
    if let Some(choice) = find_shortcut_line(tree, raw) {
        let node_idx = tree.lines[choice as usize].node;
        return preview_choose_node(tree, node_idx);
    }
    preview_user_menu_commands(tree, entry.node, raw)
}

fn preview_choose_node(tree: &Tree, node_idx: u32) -> MenuKeyCommands {
    let node = &tree.nodes[node_idx as usize];
    let Some(target) = item_target(&node.payload) else {
        return MenuKeyCommands::default();
    };
    let command = replace_template(&tree.command, &target).unwrap_or_default();
    let mut commands = Vec::new();
    if !command.is_empty() {
        commands.push(command);
    }
    MenuKeyCommands {
        commands,
        kill_count: 0,
    }
}

fn preview_user_menu_commands(tree: &Tree, node_idx: u32, raw: u64) -> MenuKeyCommands {
    const P_LOWER: u64 = ascii(b'p');
    const P_UPPER: u64 = ascii(b'P');
    const X_LOWER: u64 = ascii(b'x');
    const X_UPPER: u64 = ascii(b'X');
    match (tree.kind, raw) {
        (ChooserKind::Tree(_) | ChooserKind::Client, KEY_ENTER)
        | (ChooserKind::Buffer, P_LOWER | KEY_ENTER) => preview_choose_node(tree, node_idx),
        (ChooserKind::Buffer, P_UPPER) => {
            let mut commands = Vec::new();
            for line in &tree.lines {
                let node = &tree.nodes[line.node as usize];
                if node.tagged
                    && let Some(target) = item_target(&node.payload)
                    && let Ok(cmd) = replace_template(&tree.command, &target)
                    && !cmd.is_empty()
                {
                    commands.push(cmd);
                }
            }
            MenuKeyCommands {
                commands,
                kill_count: 0,
            }
        }
        (ChooserKind::Tree(_), X_LOWER) if tree.auto_accept == PromptAccept::AutoAccept => {
            MenuKeyCommands {
                commands: Vec::new(),
                kill_count: 1,
            }
        }
        (ChooserKind::Tree(_), X_UPPER) if tree.auto_accept == PromptAccept::AutoAccept => {
            MenuKeyCommands {
                commands: Vec::new(),
                kill_count: usize::try_from(tree.tagged_count()).unwrap_or(usize::MAX),
            }
        }
        _ => MenuKeyCommands::default(),
    }
}

fn handle_key_with_source(tree: &mut Tree, key: KeyCode, source: KeySource) -> KeyOutcome {
    if tree.lines.is_empty() {
        return KeyOutcome::Closed;
    }
    let raw = key.raw() & !MASK_FLAGS;
    if tree.help_visible {
        if raw == key::FOCUS_IN || raw == key::FOCUS_OUT || is_mouse_key(raw) {
            return KeyOutcome::Unchanged;
        }
        tree.help_visible = false;
        return KeyOutcome::Changed;
    }
    let prev_id = tree.current();
    if let Some(choice) = find_shortcut_line(tree, raw) {
        tree.current = choice;
        if tree.current() != prev_id {
            tree.preview_offset = 0;
        }
        return handle_user_key(tree, KEY_ENTER);
    }
    if let Some(outcome) = handle_generic_key(tree, raw, source) {
        if tree.current() != prev_id {
            tree.preview_offset = 0;
        }
        if !matches!(outcome, KeyOutcome::Closed | KeyOutcome::Chosen { .. }) {
            tree.clamp_preview_offset();
        }
        return outcome;
    }
    if tree.current() != prev_id {
        tree.preview_offset = 0;
    }
    let outcome = handle_user_key(tree, raw);
    if !matches!(outcome, KeyOutcome::Closed | KeyOutcome::Chosen { .. }) {
        tree.clamp_preview_offset();
    }
    outcome
}

pub(crate) fn answer_prompt(
    tree: &mut Tree,
    input: Option<&[u8]>,
) -> Result<KeyOutcome, TreeError> {
    let Some((pending, _)) = tree.pending_prompt.take() else {
        return Ok(KeyOutcome::Unchanged);
    };
    match pending {
        PendingPrompt::Search => answer_search(tree, input),
        PendingPrompt::Filter => answer_filter(tree, input),
        PendingPrompt::TreeCommand => answer_tree_command(tree, input),
        PendingPrompt::TreeKillCurrent(id) => Ok(if is_yes(input) {
            KeyOutcome::Request(CallerRequest::KillTreeItems(vec![id]))
        } else {
            KeyOutcome::Unchanged
        }),
        PendingPrompt::TreeKillTagged(ids) => Ok(if is_yes(input) {
            KeyOutcome::Request(CallerRequest::KillTreeItems(ids))
        } else {
            KeyOutcome::Unchanged
        }),
        PendingPrompt::CustomizeResetCurrent(id) => {
            Ok(answer_customize_reset_current(tree, id, input))
        }
        PendingPrompt::CustomizeResetTagged => Ok(answer_customize_reset_tagged(tree, input)),
        PendingPrompt::CustomizeUnsetCurrent(id) => {
            Ok(answer_customize_unset_current(tree, id, input))
        }
        PendingPrompt::CustomizeUnsetTagged => Ok(answer_customize_unset_tagged(tree, input)),
        PendingPrompt::CustomizeEdit(edit) => Ok(answer_customize_prompt(edit, input)),
    }
}

fn is_mouse_key(raw: u64) -> bool {
    (raw & key::MASK_TYPE) >= KEY_MOUSE_TYPE_MIN || (raw & key::MASK_KEY) == key::MOUSE
}

fn find_shortcut_line(tree: &Tree, raw: u64) -> Option<u32> {
    if raw == key::NONE || raw == key::UNKNOWN {
        return None;
    }
    for (idx, line) in tree.lines.iter().enumerate() {
        if line.shortcut_key != KeyCode::NONE && line.shortcut_key.raw() == raw {
            return Some(len_to_u32(idx));
        }
    }
    None
}

fn handle_generic_key(tree: &mut Tree, raw: u64, source: KeySource) -> Option<KeyOutcome> {
    if let Some(outcome) = handle_navigation_key(tree, raw) {
        return Some(outcome);
    }
    if let Some(outcome) = handle_tree_structure_key(tree, raw, source) {
        return Some(outcome);
    }
    handle_tree_query_key(tree, raw)
}

fn handle_navigation_key(tree: &mut Tree, raw: u64) -> Option<KeyOutcome> {
    const Q: u64 = ascii(b'q');
    const K_LOWER: u64 = ascii(b'k');
    const J_LOWER: u64 = ascii(b'j');
    const K_UPPER: u64 = ascii(b'K');
    const J_UPPER: u64 = ascii(b'J');
    const G_LOWER: u64 = ascii(b'g');
    const G_UPPER: u64 = ascii(b'G');
    match raw {
        Q | KEY_ESCAPE | KEY_CTRL_LBRACKET | KEY_CTRL_G => Some(KeyOutcome::Closed),
        KEY_F1 | KEY_CTRL_H => {
            tree.help_visible = true;
            Some(KeyOutcome::Changed)
        }
        KEY_UP | K_LOWER | KEY_WHEELUP_PANE | KEY_CTRL_P => {
            move_up(tree, true);
            Some(KeyOutcome::Changed)
        }
        KEY_DOWN | J_LOWER | KEY_WHEELDOWN_PANE | KEY_CTRL_N => {
            let _ = move_down(tree, true);
            Some(KeyOutcome::Changed)
        }
        KEY_SHIFT_UP | K_UPPER => Some(handle_swap(tree, -1)),
        KEY_SHIFT_DOWN | J_UPPER => Some(handle_swap(tree, 1)),
        KEY_PPAGE | KEY_CTRL_B => {
            page_up(tree);
            Some(KeyOutcome::Changed)
        }
        KEY_NPAGE | KEY_CTRL_F => {
            page_down(tree);
            Some(KeyOutcome::Changed)
        }
        G_LOWER | KEY_HOME => {
            tree.current = 0;
            tree.offset = 0;
            Some(KeyOutcome::Changed)
        }
        G_UPPER | KEY_END => {
            move_to_bottom(tree);
            Some(KeyOutcome::Changed)
        }
        _ => None,
    }
}

fn handle_tree_structure_key(tree: &mut Tree, raw: u64, source: KeySource) -> Option<KeyOutcome> {
    const T_LOWER: u64 = ascii(b't');
    const T_UPPER: u64 = ascii(b'T');
    const O_UPPER: u64 = ascii(b'O');
    const R_LOWER: u64 = ascii(b'r');
    const H_LOWER: u64 = ascii(b'h');
    const L_LOWER: u64 = ascii(b'l');
    const MINUS: u64 = ascii(b'-');
    const PLUS: u64 = ascii(b'+');
    match raw {
        T_LOWER => {
            toggle_tag_current(tree, source);
            Some(KeyOutcome::Changed)
        }
        T_UPPER => {
            untag_visible(tree);
            Some(KeyOutcome::Changed)
        }
        KEY_CTRL_T => {
            tag_all_visible(tree);
            Some(KeyOutcome::Changed)
        }
        O_UPPER => {
            cycle_sort(tree);
            Some(KeyOutcome::Changed)
        }
        R_LOWER => {
            reverse_sort(tree);
            Some(KeyOutcome::Changed)
        }
        KEY_LEFT | H_LOWER | MINUS => {
            collapse_or_parent(tree);
            Some(KeyOutcome::Changed)
        }
        KEY_RIGHT | L_LOWER | PLUS => {
            expand_or_down(tree);
            Some(KeyOutcome::Changed)
        }
        KEY_META_MINUS => {
            set_all_roots_expanded(tree, false);
            Some(KeyOutcome::Changed)
        }
        KEY_META_PLUS => {
            set_all_roots_expanded(tree, true);
            Some(KeyOutcome::Changed)
        }
        _ => None,
    }
}

fn handle_tree_query_key(tree: &mut Tree, raw: u64) -> Option<KeyOutcome> {
    const QMARK: u64 = ascii(b'?');
    const SLASH: u64 = ascii(b'/');
    const N_LOWER: u64 = ascii(b'n');
    const N_UPPER: u64 = ascii(b'N');
    const F_LOWER: u64 = ascii(b'f');
    const C_LOWER: u64 = ascii(b'c');
    const V_LOWER: u64 = ascii(b'v');
    match raw {
        QMARK | SLASH | KEY_CTRL_S => Some(open_search_prompt(tree)),
        N_LOWER => {
            tree.search_dir = SearchDirection::Forward;
            run_search(tree);
            Some(KeyOutcome::Changed)
        }
        N_UPPER => {
            tree.search_dir = SearchDirection::Backward;
            run_search(tree);
            Some(KeyOutcome::Changed)
        }
        F_LOWER => Some(open_filter_prompt(tree)),
        C_LOWER => {
            tree.pending_prompt = None;
            tree.filter = None;
            tree.no_matches = false;
            Some(KeyOutcome::NeedsRebuild)
        }
        V_LOWER => {
            tree.preview = tree.preview.next();
            tree.recompute_layout();
            Some(KeyOutcome::Changed)
        }
        _ => None,
    }
}

fn handle_user_key(tree: &mut Tree, raw: u64) -> KeyOutcome {
    match tree.kind {
        ChooserKind::Tree(_) => handle_tree_user_key(tree, raw),
        ChooserKind::Buffer => handle_buffer_user_key(tree, raw),
        ChooserKind::Client => handle_client_user_key(tree, raw),
        ChooserKind::Customize => handle_customize_user_key(tree, raw),
    }
}

fn handle_tree_user_key(tree: &mut Tree, raw: u64) -> KeyOutcome {
    const LT: u64 = ascii(b'<');
    const GT: u64 = ascii(b'>');
    const H_UPPER: u64 = ascii(b'H');
    const M_LOWER: u64 = ascii(b'm');
    const M_UPPER: u64 = ascii(b'M');
    const I_LOWER: u64 = ascii(b'i');
    const X_LOWER: u64 = ascii(b'x');
    const X_UPPER: u64 = ascii(b'X');
    const COLON: u64 = ascii(b':');
    let node_idx = tree.lines[tree.current as usize].node;
    let current_id = tree.nodes[node_idx as usize].id;
    match raw {
        LT => {
            tree.preview_offset = tree.preview_offset.saturating_sub(1);
            KeyOutcome::Changed
        }
        GT => {
            tree.preview_offset = tree.preview_offset.saturating_add(1);
            KeyOutcome::Changed
        }
        H_UPPER => jump_to_tree_start(tree),
        M_LOWER => KeyOutcome::Request(CallerRequest::SetMarked(current_id)),
        M_UPPER => KeyOutcome::Request(CallerRequest::ClearMarked),
        I_LOWER => {
            tree.preview_view = tree.preview_view.toggled();
            KeyOutcome::Changed
        }
        X_LOWER => confirm_tree_kill_current(tree, node_idx),
        X_UPPER => confirm_tree_kill_tagged(tree),
        COLON => open_tree_command_prompt(tree),
        KEY_ENTER => choose_current(tree, node_idx),
        _ => KeyOutcome::Unchanged,
    }
}

fn handle_buffer_user_key(tree: &mut Tree, raw: u64) -> KeyOutcome {
    const E_LOWER: u64 = ascii(b'e');
    const D_LOWER: u64 = ascii(b'd');
    const D_UPPER: u64 = ascii(b'D');
    const P_LOWER: u64 = ascii(b'p');
    const P_UPPER: u64 = ascii(b'P');
    let node_idx = tree.lines[tree.current as usize].node;
    let current_id = tree.nodes[node_idx as usize].id;
    match raw {
        E_LOWER => KeyOutcome::Request(CallerRequest::EditBuffer(current_id)),
        D_LOWER => {
            if !move_down(tree, false) {
                move_up(tree, false);
            }
            KeyOutcome::Request(CallerRequest::DeleteBuffers(vec![current_id]))
        }
        D_UPPER => {
            let mut ids = Vec::new();
            for line_idx in 0..tree.lines.len() {
                let node_idx = tree.lines[line_idx].node;
                if tree.nodes[node_idx as usize].tagged {
                    ids.push(tree.nodes[node_idx as usize].id);
                    if len_to_u32(line_idx) == tree.current && !move_down(tree, false) {
                        move_up(tree, false);
                    }
                }
            }
            if ids.is_empty() {
                return KeyOutcome::Unchanged;
            }
            KeyOutcome::Request(CallerRequest::DeleteBuffers(ids))
        }
        P_UPPER => paste_tagged_buffers(tree),
        P_LOWER | KEY_ENTER => choose_current(tree, node_idx),
        _ => KeyOutcome::Unchanged,
    }
}

fn handle_client_user_key(tree: &mut Tree, raw: u64) -> KeyOutcome {
    const D_LOWER: u64 = ascii(b'd');
    const X_LOWER: u64 = ascii(b'x');
    const Z_LOWER: u64 = ascii(b'z');
    const D_UPPER: u64 = ascii(b'D');
    const X_UPPER: u64 = ascii(b'X');
    const Z_UPPER: u64 = ascii(b'Z');
    const I_LOWER: u64 = ascii(b'i');
    let node_idx = tree.lines[tree.current as usize].node;
    let current_id = tree.nodes[node_idx as usize].id;
    match raw {
        D_LOWER | X_LOWER | Z_LOWER => {
            let mode = detach_mode(raw);
            let _ = move_down(tree, false);
            KeyOutcome::Request(CallerRequest::DetachClients {
                ids: vec![current_id],
                mode,
            })
        }
        D_UPPER | X_UPPER | Z_UPPER => {
            let mut ids = Vec::new();
            for line_idx in 0..tree.lines.len() {
                let node_idx = tree.lines[line_idx].node;
                if tree.nodes[node_idx as usize].tagged {
                    ids.push(tree.nodes[node_idx as usize].id);
                    if len_to_u32(line_idx) == tree.current {
                        let _ = move_down(tree, false);
                    }
                }
            }
            if ids.is_empty() {
                return KeyOutcome::Unchanged;
            }
            KeyOutcome::Request(CallerRequest::DetachClients {
                ids,
                mode: detach_mode(raw),
            })
        }
        I_LOWER => {
            tree.preview_view = tree.preview_view.toggled();
            KeyOutcome::Changed
        }
        KEY_ENTER => choose_current(tree, node_idx),
        _ => KeyOutcome::Unchanged,
    }
}

fn handle_customize_user_key(tree: &mut Tree, raw: u64) -> KeyOutcome {
    const E_LOWER: u64 = ascii(b'e');
    const A_LOWER: u64 = ascii(b'a');
    const S_LOWER: u64 = ascii(b's');
    const W_LOWER: u64 = ascii(b'w');
    const S_UPPER: u64 = ascii(b'S');
    const W_UPPER: u64 = ascii(b'W');
    const D_LOWER: u64 = ascii(b'd');
    const D_UPPER: u64 = ascii(b'D');
    const U_LOWER: u64 = ascii(b'u');
    const U_UPPER: u64 = ascii(b'U');
    const H_UPPER: u64 = ascii(b'H');
    const C_UPPER: u64 = ascii(b'C');
    match raw {
        H_UPPER => {
            tree.hide_global = !tree.hide_global;
            return KeyOutcome::NeedsRebuild;
        }
        C_UPPER => {
            tree.hide_default = !tree.hide_default;
            return KeyOutcome::NeedsRebuild;
        }
        _ => {}
    }
    let node_idx = tree.lines[tree.current as usize].node;
    let current_id = tree.nodes[node_idx as usize].id;
    let ItemPayload::Customize(item) = &tree.nodes[node_idx as usize].payload else {
        return KeyOutcome::Unchanged;
    };
    let item = item.clone();
    match raw {
        E_LOWER => open_editor(&item),
        A_LOWER => {
            if let Some((pending, req)) = prompt_rename_array_key(&item) {
                tree.pending_prompt = Some((PendingPrompt::CustomizeEdit(pending), req.clone()));
                KeyOutcome::Prompt(req)
            } else {
                KeyOutcome::Unchanged
            }
        }
        KEY_ENTER | S_LOWER => activate_customize(tree, &item, OptionTargetMode::LocalPane),
        W_LOWER => activate_customize(tree, &item, OptionTargetMode::LocalWindow),
        S_UPPER | W_UPPER => activate_customize(tree, &item, OptionTargetMode::Global),
        D_LOWER => {
            let Some(confirm) = confirm_reset_current(&item, tree.auto_accept) else {
                return KeyOutcome::Unchanged;
            };
            store_confirm(
                tree,
                PendingPrompt::CustomizeResetCurrent(current_id),
                confirm,
            )
        }
        D_UPPER => confirm_customize_tagged(tree, true),
        U_LOWER => {
            let Some(confirm) = confirm_unset_current(&item, tree.auto_accept) else {
                return KeyOutcome::Unchanged;
            };
            store_confirm(
                tree,
                PendingPrompt::CustomizeUnsetCurrent(current_id),
                confirm,
            )
        }
        U_UPPER => confirm_customize_tagged(tree, false),
        _ => KeyOutcome::Unchanged,
    }
}

fn activate_customize(tree: &mut Tree, item: &CustomizeItem, mode: OptionTargetMode) -> KeyOutcome {
    let (pending, outcome) = activate_item(item, mode, tree.customize_target.as_ref());
    if let Some(pending) = pending
        && let KeyOutcome::Prompt(req) = &outcome
    {
        tree.pending_prompt = Some((PendingPrompt::CustomizeEdit(pending), req.clone()));
    }
    outcome
}

fn confirm_customize_tagged(tree: &mut Tree, is_reset: bool) -> KeyOutcome {
    let tagged = tree.tagged_count();
    if tagged == 0 {
        return KeyOutcome::Unchanged;
    }
    let label = if is_reset {
        format!("Reset {tagged} tagged to default? ").into_bytes()
    } else {
        format!("Unset {tagged} tagged? ").into_bytes()
    };
    let pending = if is_reset {
        PendingPrompt::CustomizeResetTagged
    } else {
        PendingPrompt::CustomizeUnsetTagged
    };
    store_confirm(
        tree,
        pending,
        ConfirmRequest {
            label,
            auto_accept: tree.auto_accept,
        },
    )
}

fn store_confirm(tree: &mut Tree, pending: PendingPrompt, confirm: ConfirmRequest) -> KeyOutcome {
    tree.pending_prompt = Some((
        pending,
        PromptRequest {
            kind: PromptKind::Command,
            label: confirm.label.clone(),
            initial: Vec::new(),
        },
    ));
    KeyOutcome::Confirm(confirm)
}

fn detach_mode(raw: u64) -> ClientDetachMode {
    const D_LOWER: u64 = ascii(b'd');
    const D_UPPER: u64 = ascii(b'D');
    const X_LOWER: u64 = ascii(b'x');
    const X_UPPER: u64 = ascii(b'X');
    match raw {
        D_LOWER | D_UPPER => ClientDetachMode::Detach,
        X_LOWER | X_UPPER => ClientDetachMode::DetachKill,
        _ => ClientDetachMode::Suspend,
    }
}

fn move_up(tree: &mut Tree, wrap: bool) {
    let size = len_to_u32(tree.lines.len());
    if size == 0 {
        return;
    }
    if tree.current == 0 {
        if wrap {
            tree.current = size - 1;
            if size >= tree.tree_height {
                tree.offset = size - tree.tree_height;
            }
        }
    } else {
        tree.current -= 1;
        if tree.current < tree.offset {
            tree.offset -= 1;
        }
    }
}

fn move_down(tree: &mut Tree, wrap: bool) -> bool {
    let size = len_to_u32(tree.lines.len());
    if size == 0 {
        return false;
    }
    if tree.current == size - 1 {
        if wrap {
            tree.current = 0;
            tree.offset = 0;
            true
        } else {
            false
        }
    } else {
        tree.current += 1;
        if tree.tree_height > 0 && tree.current >= tree.offset.saturating_add(tree.tree_height) {
            tree.offset += 1;
        }
        true
    }
}

fn page_up(tree: &mut Tree) {
    for _ in 0..tree.tree_height {
        if tree.current == 0 {
            break;
        }
        move_up(tree, true);
    }
}

fn page_down(tree: &mut Tree) {
    let last = len_to_u32(tree.lines.len()).saturating_sub(1);
    for _ in 0..tree.tree_height {
        if tree.current == last {
            break;
        }
        let _ = move_down(tree, true);
    }
}

fn move_to_bottom(tree: &mut Tree) {
    let size = len_to_u32(tree.lines.len());
    if size == 0 {
        return;
    }
    tree.current = size - 1;
    if tree.tree_height > 0 && tree.current >= tree.tree_height {
        tree.offset = tree.current + 1 - tree.tree_height;
    } else {
        tree.offset = 0;
    }
}

fn toggle_tag_current(tree: &mut Tree, source: KeySource) {
    let node_idx = tree.lines[tree.current as usize].node;
    if tree.nodes[node_idx as usize].tag_policy == TagPolicy::Disabled {
        return;
    }
    if tree.nodes[node_idx as usize].tagged {
        tree.nodes[node_idx as usize].tagged = false;
    } else {
        let mut ancestor = tree.nodes[node_idx as usize].parent;
        while let Some(parent_idx) = ancestor {
            tree.nodes[parent_idx as usize].tagged = false;
            ancestor = tree.nodes[parent_idx as usize].parent;
        }
        tree.clear_descendant_tags(node_idx);
        tree.nodes[node_idx as usize].tagged = true;
    }
    if source == KeySource::Direct {
        let _ = move_down(tree, false);
    }
}

fn untag_visible(tree: &mut Tree) {
    for line in &tree.lines {
        tree.nodes[line.node as usize].tagged = false;
    }
}

fn tag_all_visible(tree: &mut Tree) {
    for line in &tree.lines {
        let idx = line.node as usize;
        let should_tag = match tree.nodes[idx].parent {
            None => tree.nodes[idx].tag_policy == TagPolicy::Allowed,
            Some(parent_idx) => tree.nodes[parent_idx as usize].tag_policy == TagPolicy::Disabled,
        };
        tree.nodes[idx].tagged = should_tag;
    }
}

fn cycle_sort(tree: &mut Tree) {
    let target = tree.current();
    let cycle = tree.kind.sort_cycle();
    if !cycle.is_empty() {
        tree.sort_order = next_sort_order(tree.sort_order, cycle);
    }
    tree.resort_and_rebuild_preserving(target);
}

fn reverse_sort(tree: &mut Tree) {
    let target = tree.current();
    tree.sort_direction = tree.sort_direction.toggled();
    tree.resort_and_rebuild_preserving(target);
}

fn collapse_or_parent(tree: &mut Tree) {
    let line = &tree.lines[tree.current as usize];
    let mut target_node = Some(line.node);
    if line.flat || !tree.nodes[line.node as usize].expanded {
        target_node = tree.nodes[line.node as usize].parent;
    }
    let Some(target) = target_node else {
        move_up(tree, false);
        return;
    };
    tree.nodes[target as usize].expanded = false;
    if let Some(line_idx) = tree.nodes[target as usize].line_index {
        tree.current = line_idx;
    }
    let target_id = tree.nodes[target as usize].id;
    tree.rebuild_lines_preserving(Some(target_id));
}

fn expand_or_down(tree: &mut Tree) {
    let line = &tree.lines[tree.current as usize];
    let node_idx = line.node;
    if line.flat || tree.nodes[node_idx as usize].expanded {
        let _ = move_down(tree, false);
    } else {
        tree.nodes[node_idx as usize].expanded = true;
        let target_id = tree.nodes[node_idx as usize].id;
        tree.rebuild_lines_preserving(Some(target_id));
    }
}

fn set_all_roots_expanded(tree: &mut Tree, expanded: bool) {
    let target = tree.current();
    for &root in &tree.roots {
        tree.nodes[root as usize].expanded = expanded;
    }
    tree.rebuild_lines_preserving(target);
}

fn handle_swap(tree: &mut Tree, direction: i32) -> KeyOutcome {
    if !matches!(tree.kind, ChooserKind::Tree(_)) {
        return KeyOutcome::Unchanged;
    }
    let Some(swap_line) = find_swap_sibling(tree, direction) else {
        return KeyOutcome::Unchanged;
    };
    let cur_idx = tree.lines[tree.current as usize].node;
    let other_idx = tree.lines[swap_line as usize].node;
    if !can_swap_windows(tree, cur_idx, other_idx) {
        return KeyOutcome::Unchanged;
    }
    tree.current = swap_line;
    KeyOutcome::Request(CallerRequest::SwapWindows {
        current: tree.nodes[cur_idx as usize].id,
        other: tree.nodes[other_idx as usize].id,
    })
}

fn find_swap_sibling(tree: &Tree, direction: i32) -> Option<u32> {
    let cur_depth = tree.lines[tree.current as usize].depth;
    let size = len_to_u32(tree.lines.len());
    let mut pos = tree.current;
    loop {
        if direction < 0 {
            if pos == 0 {
                return None;
            }
            pos -= 1;
        } else {
            if pos + 1 >= size {
                return None;
            }
            pos += 1;
        }
        let depth = tree.lines[pos as usize].depth;
        if depth < cur_depth {
            return None;
        }
        if depth == cur_depth {
            return Some(pos);
        }
    }
}

fn can_swap_windows(tree: &Tree, cur_idx: u32, other_idx: u32) -> bool {
    let (
        ItemPayload::Tree(TreeItem::Window {
            session_id: cur_sess,
            ..
        }),
        ItemPayload::Tree(TreeItem::Window {
            session_id: other_sess,
            ..
        }),
    ) = (
        &tree.nodes[cur_idx as usize].payload,
        &tree.nodes[other_idx as usize].payload,
    )
    else {
        return false;
    };
    if cur_sess != other_sess {
        return false;
    }
    let order = tree.sort_order.unwrap_or(SortOrder::Index);
    if order == SortOrder::Index {
        return true;
    }
    compare_sort_keys(
        &tree.nodes[cur_idx as usize].sort_keys,
        &tree.nodes[other_idx as usize].sort_keys,
        order,
        tree.sort_direction,
    ) == Ordering::Equal
}

fn open_search_prompt(tree: &mut Tree) -> KeyOutcome {
    tree.search_dir = SearchDirection::Forward;
    let req = PromptRequest {
        kind: PromptKind::Search,
        label: b"(search) ".to_vec(),
        initial: Vec::new(),
    };
    tree.pending_prompt = Some((PendingPrompt::Search, req.clone()));
    KeyOutcome::Prompt(req)
}

fn open_filter_prompt(tree: &mut Tree) -> KeyOutcome {
    let req = PromptRequest {
        kind: PromptKind::Filter,
        label: b"(filter) ".to_vec(),
        initial: tree.filter.clone().unwrap_or_default(),
    };
    tree.pending_prompt = Some((PendingPrompt::Filter, req.clone()));
    KeyOutcome::Prompt(req)
}

fn answer_search(tree: &mut Tree, input: Option<&[u8]>) -> Result<KeyOutcome, TreeError> {
    let Some(query) = input else {
        tree.search = None;
        return Ok(KeyOutcome::Changed);
    };
    if query.is_empty() {
        tree.search = None;
        return Ok(KeyOutcome::Changed);
    }
    validate_search_len(query)?;
    tree.search = Some(query.to_vec());
    tree.search_icase = is_all_ascii_lowercase(query);
    run_search(tree);
    Ok(KeyOutcome::Changed)
}

fn answer_filter(tree: &mut Tree, input: Option<&[u8]>) -> Result<KeyOutcome, TreeError> {
    let Some(expr) = input else {
        tree.filter = None;
        tree.no_matches = false;
        return Ok(KeyOutcome::NeedsRebuild);
    };
    if expr.is_empty() {
        tree.filter = None;
        tree.no_matches = false;
        return Ok(KeyOutcome::NeedsRebuild);
    }
    validate_filter_len(expr)?;
    tree.filter = Some(expr.to_vec());
    tree.no_matches = false;
    Ok(KeyOutcome::NeedsRebuild)
}

fn run_search(tree: &mut Tree) {
    let Some(query) = tree.search.as_deref() else {
        return;
    };
    if tree.lines.is_empty() || tree.all_order.is_empty() {
        return;
    }
    let start_node = tree.lines[tree.current as usize].node;
    let Some(start_pos) = tree.all_order.iter().position(|&idx| idx == start_node) else {
        return;
    };
    let len = tree.all_order.len();
    let icase = tree.search_icase;
    let mut found_node = None;
    for step in 1..len {
        let pos = match tree.search_dir {
            SearchDirection::Forward => (start_pos + step) % len,
            SearchDirection::Backward => (start_pos + len - step) % len,
        };
        let candidate = tree.all_order[pos];
        if node_matches_search(&tree.nodes[candidate as usize], query, icase) {
            found_node = Some(candidate);
            break;
        }
    }
    let Some(matched) = found_node else {
        return;
    };
    let target_id = tree.nodes[matched as usize].id;
    let mut ancestor = tree.nodes[matched as usize].parent;
    while let Some(parent_idx) = ancestor {
        tree.nodes[parent_idx as usize].expanded = true;
        ancestor = tree.nodes[parent_idx as usize].parent;
    }
    tree.rebuild_lines_preserving(Some(target_id));
}

fn node_matches_search(node: &crate::tree::state::Node, query: &[u8], icase: bool) -> bool {
    if node.search_text.is_empty() {
        return contains_bytes(&node.name, query, icase);
    }
    node.search_text
        .iter()
        .any(|haystack| contains_bytes(haystack, query, icase))
}

fn contains_bytes(haystack: &[u8], needle: &[u8], icase: bool) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.len() < needle.len() {
        return false;
    }
    for window in haystack.windows(needle.len()) {
        let matched = if icase {
            window.eq_ignore_ascii_case(needle)
        } else {
            window == needle
        };
        if matched {
            return true;
        }
    }
    false
}

fn is_all_ascii_lowercase(bytes: &[u8]) -> bool {
    bytes.iter().all(|&byte| !byte.is_ascii_uppercase())
}

fn jump_to_tree_start(tree: &mut Tree) -> KeyOutcome {
    let Some((session_id, window_id, pane_id)) = tree.tree_start else {
        return KeyOutcome::Unchanged;
    };
    expand_by_id(tree, session_id);
    expand_by_id(tree, window_id);
    if !tree.select_id(pane_id) {
        let _ = tree.select_id(window_id);
    }
    KeyOutcome::Changed
}

fn expand_by_id(tree: &mut Tree, id: ItemId) {
    if let Some(line) = tree
        .lines
        .iter()
        .find(|line| tree.nodes[line.node as usize].id == id)
    {
        let idx = line.node as usize;
        if !tree.nodes[idx].expanded {
            tree.nodes[idx].expanded = true;
            let current = tree.current();
            tree.rebuild_lines_preserving(current);
        }
    }
}

fn confirm_tree_kill_current(tree: &mut Tree, node_idx: u32) -> KeyOutcome {
    let node = &tree.nodes[node_idx as usize];
    let label = match &node.payload {
        ItemPayload::Tree(TreeItem::Session { name, .. }) => {
            let mut out = Vec::with_capacity(name.len() + 15);
            out.extend_from_slice(b"Kill session ");
            out.extend_from_slice(name);
            out.extend_from_slice(b"? ");
            out
        }
        ItemPayload::Tree(TreeItem::Window { window_index, .. }) => {
            format!("Kill window {window_index}? ").into_bytes()
        }
        ItemPayload::Tree(TreeItem::Pane { pane_index, .. }) => {
            format!("Kill pane {pane_index}? ").into_bytes()
        }
        ItemPayload::Buffer { .. } | ItemPayload::Client { .. } | ItemPayload::Customize(_) => {
            return KeyOutcome::Unchanged;
        }
    };
    store_confirm(
        tree,
        PendingPrompt::TreeKillCurrent(node.id),
        ConfirmRequest {
            label,
            auto_accept: tree.auto_accept,
        },
    )
}

fn confirm_tree_kill_tagged(tree: &mut Tree) -> KeyOutcome {
    let ids = tree.tagged_ids();
    if ids.is_empty() {
        return KeyOutcome::Unchanged;
    }
    let label = format!("Kill {} tagged? ", ids.len()).into_bytes();
    store_confirm(
        tree,
        PendingPrompt::TreeKillTagged(ids),
        ConfirmRequest {
            label,
            auto_accept: tree.auto_accept,
        },
    )
}

fn open_tree_command_prompt(tree: &mut Tree) -> KeyOutcome {
    let tagged = tree.tagged_count();
    let label = if tagged > 0 {
        format!("({tagged} tagged) ").into_bytes()
    } else {
        b"(current) ".to_vec()
    };
    let req = PromptRequest {
        kind: PromptKind::Command,
        label,
        initial: Vec::new(),
    };
    tree.pending_prompt = Some((PendingPrompt::TreeCommand, req.clone()));
    KeyOutcome::Prompt(req)
}

fn answer_tree_command(tree: &Tree, input: Option<&[u8]>) -> Result<KeyOutcome, TreeError> {
    let Some(template) = input else {
        return Ok(KeyOutcome::Unchanged);
    };
    if template.is_empty() || tree.lines.is_empty() {
        return Ok(KeyOutcome::Unchanged);
    }
    let mut commands = Vec::new();
    let mut any_tagged = false;
    for line in &tree.lines {
        let node = &tree.nodes[line.node as usize];
        if node.tagged {
            any_tagged = true;
            if let Some(target) = item_target(&node.payload) {
                let cmd = replace_template(template, &target)?;
                if !cmd.is_empty() {
                    commands.push(cmd);
                }
            }
        }
    }
    if !any_tagged {
        let node = &tree.nodes[tree.lines[tree.current as usize].node as usize];
        if let Some(target) = item_target(&node.payload) {
            let cmd = replace_template(template, &target)?;
            if !cmd.is_empty() {
                commands.push(cmd);
            }
        }
    }
    Ok(KeyOutcome::RunCommands {
        commands,
        after: AfterCommands::Rebuild,
    })
}

fn paste_tagged_buffers(tree: &Tree) -> KeyOutcome {
    let mut commands = Vec::new();
    for line in &tree.lines {
        let node = &tree.nodes[line.node as usize];
        if node.tagged
            && let Some(target) = item_target(&node.payload)
            && let Ok(cmd) = replace_template(&tree.command, &target)
            && !cmd.is_empty()
        {
            commands.push(cmd);
        }
    }
    KeyOutcome::RunCommands {
        commands,
        after: AfterCommands::Close,
    }
}

fn choose_current(tree: &Tree, node_idx: u32) -> KeyOutcome {
    let node = &tree.nodes[node_idx as usize];
    let Some(target) = item_target(&node.payload) else {
        return KeyOutcome::Closed;
    };
    let command = replace_template(&tree.command, &target).unwrap_or_default();
    KeyOutcome::Chosen {
        id: node.id,
        target,
        command,
    }
}

fn item_target(payload: &ItemPayload) -> Option<Vec<u8>> {
    match payload {
        ItemPayload::Tree(item) => Some(item.target_bytes()),
        ItemPayload::Buffer { name } => Some(name.clone()),
        ItemPayload::Client { tty_name } => Some(tty_name.clone()),
        ItemPayload::Customize(_) => None,
    }
}

fn answer_customize_reset_current(tree: &mut Tree, id: ItemId, input: Option<&[u8]>) -> KeyOutcome {
    if !is_yes(input) {
        return KeyOutcome::Unchanged;
    }
    if tree.current() == Some(id)
        && let Some(line) = tree.lines.get(tree.current as usize)
        && node_steps_up_on_reset(tree, line.node)
    {
        move_up(tree, false);
    }
    KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::ResetItems(
        vec![id],
    )))
}

fn answer_customize_reset_tagged(tree: &mut Tree, input: Option<&[u8]>) -> KeyOutcome {
    if !is_yes(input) {
        return KeyOutcome::Unchanged;
    }
    let mut ids = Vec::new();
    for line_idx in 0..tree.lines.len() {
        let node_idx = tree.lines[line_idx].node;
        if !tree.nodes[node_idx as usize].tagged {
            continue;
        }
        let resettable = matches!(
            &tree.nodes[node_idx as usize].payload,
            ItemPayload::Customize(item) if is_resettable(item)
        );
        if !resettable {
            continue;
        }
        ids.push(tree.nodes[node_idx as usize].id);
        if is_current_customize_node(tree, node_idx) && node_steps_up_on_reset(tree, node_idx) {
            move_up(tree, false);
        }
    }
    if ids.is_empty() {
        return KeyOutcome::Unchanged;
    }
    KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::ResetItems(ids)))
}

fn answer_customize_unset_current(tree: &mut Tree, id: ItemId, input: Option<&[u8]>) -> KeyOutcome {
    if !is_yes(input) {
        return KeyOutcome::Unchanged;
    }
    let resets_default = tree
        .nodes
        .iter()
        .find(|node| node.id == id)
        .is_some_and(|node| {
            matches!(
                &node.payload,
                ItemPayload::Customize(item) if unset_resets_to_default(item)
            )
        });
    if tree.current() == Some(id)
        && let Some(line) = tree.lines.get(tree.current as usize)
        && let ItemPayload::Customize(item) = &tree.nodes[line.node as usize].payload
        && should_step_up_on_unset(item)
    {
        move_up(tree, false);
    }
    let request = if resets_default {
        CustomizeRequest::ResetItems(vec![id])
    } else {
        CustomizeRequest::UnsetItems(vec![id])
    };
    KeyOutcome::Request(CallerRequest::Customize(request))
}

fn answer_customize_unset_tagged(tree: &mut Tree, input: Option<&[u8]>) -> KeyOutcome {
    if !is_yes(input) {
        return KeyOutcome::Unchanged;
    }
    let mut reset = Vec::new();
    let mut unset = Vec::new();
    for line_idx in 0..tree.lines.len() {
        let node_idx = tree.lines[line_idx].node;
        if !tree.nodes[node_idx as usize].tagged {
            continue;
        }
        let (step_up, resets, is_section) = match &tree.nodes[node_idx as usize].payload {
            ItemPayload::Customize(item) => (
                should_step_up_on_unset(item),
                unset_resets_to_default(item),
                matches!(item, CustomizeItem::Section(_)),
            ),
            ItemPayload::Tree(_) | ItemPayload::Buffer { .. } | ItemPayload::Client { .. } => {
                continue;
            }
        };
        if is_section {
            continue;
        }
        if step_up && is_current_customize_node(tree, node_idx) {
            move_up(tree, false);
        }
        let id = tree.nodes[node_idx as usize].id;
        if resets {
            reset.push(id);
        } else {
            unset.push(id);
        }
    }
    match (reset.is_empty(), unset.is_empty()) {
        (true, true) => KeyOutcome::Unchanged,
        (false, true) => KeyOutcome::Request(CallerRequest::Customize(
            CustomizeRequest::ResetItems(reset),
        )),
        (true, false) => KeyOutcome::Request(CallerRequest::Customize(
            CustomizeRequest::UnsetItems(unset),
        )),
        (false, false) => {
            KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::ChangeItems {
                reset,
                unset,
            }))
        }
    }
}

fn is_current_customize_node(tree: &Tree, node_idx: u32) -> bool {
    let Some(cur_line) = tree.lines.get(tree.current as usize) else {
        return false;
    };
    if cur_line.node == node_idx {
        return true;
    }
    let cur_node = &tree.nodes[cur_line.node as usize];
    matches!(
        &cur_node.payload,
        ItemPayload::Customize(CustomizeItem::KeyField { .. })
    ) && cur_node.parent == Some(node_idx)
}

fn node_steps_up_on_reset(tree: &Tree, node_idx: u32) -> bool {
    let node = &tree.nodes[node_idx as usize];
    let ItemPayload::Customize(item) = &node.payload else {
        return false;
    };
    let parent_item =
        node.parent.and_then(
            |parent_idx| match &tree.nodes[parent_idx as usize].payload {
                ItemPayload::Customize(parent) => Some(parent),
                ItemPayload::Tree(_) | ItemPayload::Buffer { .. } | ItemPayload::Client { .. } => {
                    None
                }
            },
        );
    should_step_up_on_reset(item, parent_item)
}

fn is_yes(input: Option<&[u8]>) -> bool {
    matches!(input, Some([b'y' | b'Y']))
}
