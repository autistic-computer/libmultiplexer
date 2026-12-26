use std::sync::Arc;

use multiplexer_lang::{Command, CommandFlag, CommandKind, CommandValue, ParseEnv};
use multiplexer_modes::tree::{CustomizeItem, CustomizeRequest, CustomizeScope, ItemId};
use multiplexer_options::{
    Node as OptNode, OptionValue, OptionsHost, PaneId as OptPaneId, ScalarValue,
    SessionId as OptSessionId, Target as OptTarget, WindowId as OptWindowId,
    execute as execute_option_cmd, parse_array_key,
};
use multiplexer_state::{
    ClientId, PaneId, SessionId,
    environment::{SessionKey, Visibility},
    find::FindState,
    keys::{BindCommandsRequest, QuietMode, Repeat, TableScope, UnbindAction, UnbindRequest},
};
use multiplexer_text::key::KeyCode;

use crate::stores::Stores;

use super::editor::start_customize_editor;
use super::options::read_flag_option;
use super::templates::parse_command_bytes;
use super::tree::find_tree_meta;
use super::tree_items::{apply_rebuild_error, rebuild_pane_tree};
use super::{KeyStepResult, PaneMode, PendingCustomizeShellCheck, TreeMeta};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CustomizeErrorMode {
    Report,
    Silent,
}

struct EngineOptionsHost<'a> {
    paths: crate::stores::Paths,
    parse_env: &'a mut ParseEnv,
    valid_shells: Option<&'a [Vec<u8>]>,
}

impl OptionsHost for EngineOptionsHost<'_> {
    fn shell_valid(&self, path: &[u8]) -> bool {
        if let Some(list) = self.valid_shells {
            list.iter().any(|allowed| allowed.as_slice() == path)
        } else {
            crate::commands::option_commands::checkshell_local(self.paths, path)
        }
    }

    fn parse_env_mut(&mut self) -> &mut ParseEnv {
        self.parse_env
    }
}

pub(super) fn execute_customize_request(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    request: CustomizeRequest,
    step: &mut KeyStepResult,
) {
    let source_fs = match stores.modes.pane(pane).and_then(|p| p.stack.last()) {
        Some(entry) => match &entry.mode {
            PaneMode::Tree(state) => state.source_fs,
            _ => FindState::empty(),
        },
        None => FindState::empty(),
    };
    let opt_target = OptTarget {
        session: source_fs.session.map(|id| OptSessionId(id.raw())),
        window: source_fs.window.map(|id| OptWindowId(id.raw())),
        pane: source_fs.pane.map(|id| OptPaneId(id.raw())),
    };
    if let CustomizeRequest::OpenEditor(target) = request {
        start_customize_editor(stores, client, pane, source_fs, target, step);
        return;
    }
    dispatch_customize_mutation(stores, client, pane, source_fs, opt_target, request, step);
    if step.pending_customize_shell.is_some() {
        return;
    }
    if let Err(err) = rebuild_pane_tree(stores, pane) {
        apply_rebuild_error(err, pane, step);
    }
}

fn dispatch_customize_mutation(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    source_fs: FindState,
    opt_target: OptTarget,
    request: CustomizeRequest,
    step: &mut KeyStepResult,
) {
    match request {
        CustomizeRequest::OpenEditor(_) => {}
        CustomizeRequest::ToggleOptionFlag { name, scope } => {
            customize_toggle_flag(stores, opt_target, &name, scope, step);
        }
        CustomizeRequest::CycleOptionChoice { name, scope } => {
            customize_cycle_choice(stores, opt_target, &name, scope, step);
        }
        CustomizeRequest::SetOption {
            name,
            array_key,
            scope,
            is_hook,
            value,
        } => dispatch_customize_set_option(
            stores,
            client,
            pane,
            opt_target,
            &name,
            array_key.as_deref(),
            scope,
            is_hook,
            value,
            step,
        ),
        CustomizeRequest::RenameArrayKey {
            name,
            old_key,
            new_key,
            scope,
        } => customize_rename_array_key(stores, opt_target, &name, &old_key, &new_key, scope, step),
        CustomizeRequest::AddUserOption {
            name,
            value,
            scope,
            is_hook,
        } => customize_set_option(
            stores, opt_target, &name, None, scope, is_hook, &value, step,
        ),
        other => {
            dispatch_customize_env_and_key(
                stores, client, pane, source_fs, opt_target, other, step,
            );
        }
    }
}

fn dispatch_customize_set_option(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    opt_target: OptTarget,
    name: &[u8],
    array_key: Option<&[u8]>,
    scope: CustomizeScope,
    is_hook: bool,
    value: Vec<u8>,
    step: &mut KeyStepResult,
) {
    if name == b"default-shell" && array_key.is_none() && !is_hook {
        if u64::try_from(value.len()).unwrap_or(u64::MAX)
            <= u64::from(multiplexer_options::VALUE_BYTES_MAX)
            && crate::commands::option_commands::checkshell_local(stores.paths, &value)
        {
            step.pending_customize_shell = Some(PendingCustomizeShellCheck {
                client,
                chooser_pane: pane,
                opt_target,
                scope,
                value,
            });
        } else {
            let _ = customize_set_option_with_shells(
                stores,
                opt_target,
                name,
                None,
                scope,
                false,
                &value,
                Some(&[]),
                CustomizeErrorMode::Report,
                step,
            );
            if let Some(msg) = step.error.take() {
                step.client_error_message = Some((client, msg));
            }
        }
        return;
    }
    customize_set_option(
        stores, opt_target, name, array_key, scope, is_hook, &value, step,
    );
}

fn dispatch_customize_env_and_key(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    source_fs: FindState,
    opt_target: OptTarget,
    request: CustomizeRequest,
    step: &mut KeyStepResult,
) {
    match request {
        CustomizeRequest::SetEnvironment { name, scope, value } => {
            customize_set_env(stores, source_fs.session, &name, scope, Some(&value), step);
        }
        CustomizeRequest::AddEnvironment { name, scope, value } => {
            customize_set_env(
                stores,
                source_fs.session,
                &name,
                scope,
                value.as_deref(),
                step,
            );
        }
        CustomizeRequest::ToggleKeyRepeat { table, key } => {
            customize_toggle_key_repeat(stores, &table, key, step);
        }
        CustomizeRequest::SetKeyCommand {
            table,
            key,
            command,
        } => {
            let _ = customize_set_key_command(
                stores,
                Some(client),
                &table,
                key,
                &command,
                CustomizeErrorMode::Report,
                step,
            );
        }
        CustomizeRequest::SetKeyNote { table, key, note } => {
            customize_set_key_note(stores, &table, key, &note, step);
        }
        CustomizeRequest::AddKeyBinding {
            table,
            key,
            command,
        } => customize_add_key(stores, client, &table, key, &command, step),
        CustomizeRequest::ResetItems(ids) => {
            customize_reset_items(stores, pane, opt_target, &ids, step);
        }
        CustomizeRequest::UnsetItems(ids) => {
            customize_unset_items(stores, pane, opt_target, source_fs.session, &ids, step);
        }
        _ => {}
    }
}

fn opt_node_for_scope(scope: CustomizeScope, target: OptTarget) -> Option<OptNode> {
    match scope {
        CustomizeScope::Server => Some(OptNode::Server),
        CustomizeScope::GlobalSession => Some(OptNode::GlobalSession),
        CustomizeScope::Session => target.session.map(OptNode::Session),
        CustomizeScope::GlobalWindow => Some(OptNode::GlobalWindow),
        CustomizeScope::Window => target.window.map(OptNode::Window),
        CustomizeScope::Pane => target.pane.map(OptNode::Pane),
        CustomizeScope::GlobalEnvironment | CustomizeScope::SessionEnvironment => None,
    }
}

fn scope_flags_for_customize(scope: CustomizeScope, unset: bool) -> Vec<CommandFlag> {
    let mut flags = Vec::new();
    let push = |list: &mut Vec<CommandFlag>, flag: u8| {
        list.push(CommandFlag {
            flag,
            count: 1,
            missing_first: false,
            values: Vec::new(),
        });
    };
    match scope {
        CustomizeScope::Server => push(&mut flags, b's'),
        CustomizeScope::GlobalSession => push(&mut flags, b'g'),
        CustomizeScope::GlobalWindow => {
            push(&mut flags, b'g');
            push(&mut flags, b'w');
        }
        CustomizeScope::Window => push(&mut flags, b'w'),
        CustomizeScope::Pane => push(&mut flags, b'p'),
        CustomizeScope::Session
        | CustomizeScope::GlobalEnvironment
        | CustomizeScope::SessionEnvironment => {}
    }
    if unset {
        push(&mut flags, b'u');
    }
    crate::small_sort::sort_stable_by_key(&mut flags, |f| f.flag);
    flags
}

fn run_option_mutation(
    stores: &mut Stores,
    target: OptTarget,
    kind: CommandKind,
    flags: Vec<CommandFlag>,
    positionals: Vec<CommandValue>,
    step: &mut KeyStepResult,
) {
    let _ = run_option_mutation_with_shells(
        stores,
        target,
        kind,
        flags,
        positionals,
        None,
        CustomizeErrorMode::Report,
        step,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "runs option command with optional host-checked shells and error mode"
)]
fn run_option_mutation_with_shells(
    stores: &mut Stores,
    target: OptTarget,
    kind: CommandKind,
    flags: Vec<CommandFlag>,
    positionals: Vec<CommandValue>,
    valid_shells: Option<&[Vec<u8>]>,
    error_mode: CustomizeErrorMode,
    step: &mut KeyStepResult,
) -> bool {
    let cmd = Command {
        kind,
        file: None,
        line: 0,
        group: 0,
        flags,
        positionals,
    };
    let mut host = EngineOptionsHost {
        paths: stores.paths,
        parse_env: &mut stores.parse_env,
        valid_shells,
    };
    let outcome = execute_option_cmd(&mut stores.options, &cmd, target, &mut host);
    stores
        .hooks
        .prune_unset_options(&stores.options, &mut stores.deadlines);
    for fix in outcome.fixes {
        step.push_difference(fix.quirk_id());
    }
    if let multiplexer_options::CommandResult::Error { message } = outcome.result {
        if error_mode == CustomizeErrorMode::Report {
            step.error = Some(message);
        }
        return false;
    }
    if let Some(CommandValue::Text(raw_name)) = cmd.positionals.first() {
        let base_name = raw_name
            .split(|&byte| byte == b'[')
            .next()
            .unwrap_or(raw_name.as_slice());
        if base_name == b"status" || base_name == b"status-interval" {
            let now_ms = stores.now_ms;
            stores.start_all_status_timers(now_ms);
        }
    }
    stores.mark_status_all_attached();
    true
}

fn customize_toggle_flag(
    stores: &mut Stores,
    target: OptTarget,
    name: &[u8],
    scope: CustomizeScope,
    step: &mut KeyStepResult,
) {
    let Some(node) = opt_node_for_scope(scope, target) else {
        return;
    };
    let current = read_flag_option(&stores.options, node, name).unwrap_or(false);
    let next_val = if current {
        b"off".to_vec()
    } else {
        b"on".to_vec()
    };
    run_option_mutation(
        stores,
        target,
        CommandKind::SetOption,
        scope_flags_for_customize(scope, false),
        vec![
            CommandValue::Text(name.to_vec()),
            CommandValue::Text(next_val),
        ],
        step,
    );
}

fn customize_cycle_choice(
    stores: &mut Stores,
    target: OptTarget,
    name: &[u8],
    scope: CustomizeScope,
    step: &mut KeyStepResult,
) {
    let Some(node) = opt_node_for_scope(scope, target) else {
        return;
    };
    let Some((_, entry)) = stores.options.get(node, name) else {
        return;
    };
    let Some(spec) = entry.spec() else {
        return;
    };
    if spec.choices.is_empty() {
        return;
    }
    let current = match entry.value {
        OptionValue::Scalar(ScalarValue::Choice(idx)) => idx as usize,
        _ => 0,
    };
    let next_idx = (current + 1) % spec.choices.len();
    let next_val = spec.choices[next_idx].to_vec();
    run_option_mutation(
        stores,
        target,
        CommandKind::SetOption,
        scope_flags_for_customize(scope, false),
        vec![
            CommandValue::Text(name.to_vec()),
            CommandValue::Text(next_val),
        ],
        step,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "carries option name, array key, scope, hook flag, shell list, and error mode"
)]
pub(super) fn customize_set_option_with_shells(
    stores: &mut Stores,
    target: OptTarget,
    name: &[u8],
    array_key: Option<&[u8]>,
    scope: CustomizeScope,
    is_hook: bool,
    value: &[u8],
    valid_shells: Option<&[Vec<u8>]>,
    error_mode: CustomizeErrorMode,
    step: &mut KeyStepResult,
) -> bool {
    let full_name = if let Some(key) = array_key {
        let mut buf = Vec::with_capacity(name.len() + key.len() + 2);
        buf.extend_from_slice(name);
        buf.push(b'[');
        buf.extend_from_slice(key);
        buf.push(b']');
        buf
    } else {
        name.to_vec()
    };
    let kind = if is_hook {
        CommandKind::SetHook
    } else {
        CommandKind::SetOption
    };
    run_option_mutation_with_shells(
        stores,
        target,
        kind,
        scope_flags_for_customize(scope, false),
        vec![
            CommandValue::Text(full_name),
            CommandValue::Text(value.to_vec()),
        ],
        valid_shells,
        error_mode,
        step,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "carries option name, array key, scope, hook flag, and value"
)]
fn customize_set_option(
    stores: &mut Stores,
    target: OptTarget,
    name: &[u8],
    array_key: Option<&[u8]>,
    scope: CustomizeScope,
    is_hook: bool,
    value: &[u8],
    step: &mut KeyStepResult,
) {
    let _ = customize_set_option_with_shells(
        stores,
        target,
        name,
        array_key,
        scope,
        is_hook,
        value,
        None,
        CustomizeErrorMode::Report,
        step,
    );
}

fn customize_rename_array_key(
    stores: &mut Stores,
    target: OptTarget,
    name: &[u8],
    old_key: &[u8],
    new_key: &[u8],
    scope: CustomizeScope,
    step: &mut KeyStepResult,
) {
    let Some(node) = opt_node_for_scope(scope, target) else {
        return;
    };
    let existing_val = stores.options.get(node, name).and_then(|(_, entry)| {
        let parsed_key = parse_array_key(old_key)?;
        let mut formatted = Vec::new();
        entry.array_get(&parsed_key)?;
        let _ = entry.format_into(Some(&parsed_key), false, &mut formatted);
        Some(formatted)
    });
    let Some(val_bytes) = existing_val else {
        return;
    };
    customize_set_option(
        stores,
        target,
        name,
        Some(new_key),
        scope,
        false,
        &val_bytes,
        step,
    );
    if step.error.is_none() && old_key != new_key {
        let mut old_full = Vec::with_capacity(name.len() + old_key.len() + 2);
        old_full.extend_from_slice(name);
        old_full.push(b'[');
        old_full.extend_from_slice(old_key);
        old_full.push(b']');
        run_option_mutation(
            stores,
            target,
            CommandKind::SetOption,
            scope_flags_for_customize(scope, true),
            vec![CommandValue::Text(old_full)],
            step,
        );
    }
}

pub(super) fn customize_set_env(
    stores: &mut Stores,
    session: Option<SessionId>,
    name: &[u8],
    scope: CustomizeScope,
    value: Option<&[u8]>,
    step: &mut KeyStepResult,
) {
    let env = match scope {
        CustomizeScope::GlobalEnvironment => Some(stores.environment.global_mut()),
        CustomizeScope::SessionEnvironment => {
            session.and_then(|sid| stores.environment.session_mut(SessionKey::new(sid.raw())))
        }
        _ => None,
    };
    let Some(env) = env else {
        return;
    };
    let res = match value {
        Some(val) => env.set(name, val, Visibility::Visible),
        None => env.clear(name),
    };
    if let Err(err) = res {
        step.error = Some(err.to_string().into_bytes());
    }
}

fn customize_toggle_key_repeat(
    stores: &mut Stores,
    table: &[u8],
    key: KeyCode,
    step: &mut KeyStepResult,
) {
    let Some((cmds, note, repeat)) = stores.keys.binding(table, key).map(|b| {
        (
            b.shared_commands(),
            b.note.map(<[u8]>::to_vec),
            if b.repeat == Repeat::Yes {
                Repeat::No
            } else {
                Repeat::Yes
            },
        )
    }) else {
        return;
    };
    let mut key_name = Vec::new();
    let _ = key.format_into(&mut key_name);
    let outcome = stores.keys.bind_key_commands(BindCommandsRequest {
        table,
        key: &key_name,
        note: note.as_deref(),
        repeat,
        commands: cmds,
    });
    if let Err(err) = outcome.result {
        step.error = Some(format!("{err:?}").into_bytes());
    }
}

pub(super) fn customize_set_key_command(
    stores: &mut Stores,
    client: Option<ClientId>,
    table: &[u8],
    key: KeyCode,
    command: &[u8],
    error_mode: CustomizeErrorMode,
    step: &mut KeyStepResult,
) -> bool {
    let (cmds, fixes) = match parse_command_bytes(stores, command) {
        Ok(parsed) => parsed,
        Err(msg) => {
            if error_mode == CustomizeErrorMode::Report
                && let Some(cid) = client
            {
                stores.modes.set_client_message(cid, msg);
                stores.mark_status_client(cid);
            }
            return false;
        }
    };
    step.extend_differences(fixes);
    let Some((note, repeat)) = stores
        .keys
        .binding(table, key)
        .map(|b| (b.note.map(<[u8]>::to_vec), b.repeat))
    else {
        return false;
    };
    let mut key_name = Vec::new();
    let _ = key.format_into(&mut key_name);
    let outcome = stores.keys.bind_key_commands(BindCommandsRequest {
        table,
        key: &key_name,
        note: note.as_deref(),
        repeat,
        commands: Some(Arc::from(cmds)),
    });
    if let Err(err) = outcome.result {
        if error_mode == CustomizeErrorMode::Report {
            step.error = Some(format!("{err:?}").into_bytes());
        }
        return false;
    }
    true
}

pub(super) fn customize_set_key_note(
    stores: &mut Stores,
    table: &[u8],
    key: KeyCode,
    note: &[u8],
    step: &mut KeyStepResult,
) {
    let Some((cmds, repeat)) = stores
        .keys
        .binding(table, key)
        .map(|b| (b.shared_commands(), b.repeat))
    else {
        return;
    };
    let mut key_name = Vec::new();
    let _ = key.format_into(&mut key_name);
    let new_note = (!note.is_empty()).then_some(note);
    let outcome = stores.keys.bind_key_commands(BindCommandsRequest {
        table,
        key: &key_name,
        note: new_note,
        repeat,
        commands: cmds,
    });
    if let Err(err) = outcome.result {
        step.error = Some(format!("{err:?}").into_bytes());
    }
}

fn customize_add_key(
    stores: &mut Stores,
    client: ClientId,
    table: &[u8],
    key: KeyCode,
    command: &[u8],
    step: &mut KeyStepResult,
) {
    let (cmds, fixes) = match parse_command_bytes(stores, command) {
        Ok(parsed) => parsed,
        Err(msg) => {
            stores.modes.set_client_message(client, msg);
            stores.mark_status_client(client);
            return;
        }
    };
    step.extend_differences(fixes);
    let mut key_name = Vec::new();
    let _ = key.format_into(&mut key_name);
    let outcome = stores.keys.bind_key_commands(BindCommandsRequest {
        table,
        key: &key_name,
        note: None,
        repeat: Repeat::No,
        commands: Some(Arc::from(cmds)),
    });
    if let Err(err) = outcome.result {
        step.error = Some(format!("{err:?}").into_bytes());
    }
}

fn customize_reset_items(
    stores: &mut Stores,
    pane: PaneId,
    target: OptTarget,
    ids: &[ItemId],
    step: &mut KeyStepResult,
) {
    let mut items = Vec::new();
    for &id in ids {
        if let Some(TreeMeta::Customize(item)) = find_tree_meta(stores, pane, id) {
            items.push(item);
        }
    }
    for item in items {
        match item {
            CustomizeItem::Option(opt) => {
                run_option_mutation(
                    stores,
                    target,
                    CommandKind::SetOption,
                    scope_flags_for_customize(opt.scope, true),
                    vec![CommandValue::Text(opt.name)],
                    step,
                );
            }
            CustomizeItem::KeyBinding { table, key, .. }
            | CustomizeItem::KeyField { table, key, .. } => {
                if let Err(err) = stores.keys.reset_key(&table, key) {
                    step.error = Some(err.to_string().into_bytes());
                }
            }
            CustomizeItem::Section(_) | CustomizeItem::Environment(_) => {}
        }
    }
}

fn customize_unset_items(
    stores: &mut Stores,
    pane: PaneId,
    target: OptTarget,
    session: Option<SessionId>,
    ids: &[ItemId],
    step: &mut KeyStepResult,
) {
    let mut items = Vec::new();
    for &id in ids {
        if let Some(TreeMeta::Customize(item)) = find_tree_meta(stores, pane, id) {
            items.push(item);
        }
    }
    for item in items {
        match item {
            CustomizeItem::Option(opt) => {
                let mut full = opt.name;
                if let Some(key) = opt.array_key {
                    full.push(b'[');
                    full.extend_from_slice(&key);
                    full.push(b']');
                }
                run_option_mutation(
                    stores,
                    target,
                    CommandKind::SetOption,
                    scope_flags_for_customize(opt.scope, true),
                    vec![CommandValue::Text(full)],
                    step,
                );
            }
            CustomizeItem::Environment(env) => {
                let target_env = match env.scope {
                    CustomizeScope::GlobalEnvironment => Some(stores.environment.global_mut()),
                    CustomizeScope::SessionEnvironment => session
                        .and_then(|sid| stores.environment.session_mut(SessionKey::new(sid.raw()))),
                    _ => None,
                };
                if let Some(env_store) = target_env {
                    let _ = env_store.unset(&env.name);
                }
            }
            CustomizeItem::KeyBinding {
                table, key_name, ..
            }
            | CustomizeItem::KeyField {
                table, key_name, ..
            } => {
                let _ = stores.keys.unbind_key(UnbindRequest {
                    table: &table,
                    action: UnbindAction::Single {
                        key: Some(&key_name),
                        scope: TableScope::Explicit,
                    },
                    quiet: QuietMode::Quiet,
                });
            }
            CustomizeItem::Section(_) => {}
        }
    }
}
