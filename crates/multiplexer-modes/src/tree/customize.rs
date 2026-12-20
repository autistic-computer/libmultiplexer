use multiplexer_text::key::{KeyCode, KeyParse};

use crate::tree::users::{
    CallerRequest, ConfirmRequest, CustomizeEditorTarget, CustomizeEnvironment, CustomizeItem,
    CustomizeKeyField, CustomizeOption, CustomizeOptionKind, CustomizeRequest, CustomizeScope,
    CustomizeSection, CustomizeTarget, KeyOutcome, PromptAccept, PromptKind, PromptRequest,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingCustomizePrompt {
    SetOption {
        name: Vec<u8>,
        array_key: Option<Vec<u8>>,
        scope: CustomizeScope,
        is_hook: bool,
    },
    RenameArrayKey {
        name: Vec<u8>,
        old_key: Vec<u8>,
        scope: CustomizeScope,
    },
    AddUserOption {
        scope: CustomizeScope,
        is_hook: bool,
    },
    SetEnvironment {
        name: Vec<u8>,
        scope: CustomizeScope,
    },
    AddEnvironment {
        scope: CustomizeScope,
    },
    SetKeyCommand {
        table: Vec<u8>,
        key: KeyCode,
    },
    SetKeyNote {
        table: Vec<u8>,
        key: KeyCode,
    },
    AddKeyBinding {
        table: Vec<u8>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OptionTargetMode {
    LocalPane,
    LocalWindow,
    Global,
}

pub(crate) fn open_editor(item: &CustomizeItem) -> KeyOutcome {
    let target = match item {
        CustomizeItem::Option(option) if option.kind == CustomizeOptionKind::Editable => {
            CustomizeEditorTarget::Option {
                name: option.name.clone(),
                array_key: option.array_key.clone(),
                scope: option.scope,
                value: option.value.clone(),
            }
        }
        CustomizeItem::KeyField {
            table,
            key,
            field: CustomizeKeyField::Command(value),
            ..
        } => CustomizeEditorTarget::KeyCommand {
            table: table.clone(),
            key: *key,
            value: value.clone(),
        },
        CustomizeItem::KeyField {
            table,
            key,
            field: CustomizeKeyField::Note(value),
            ..
        } => CustomizeEditorTarget::KeyNote {
            table: table.clone(),
            key: *key,
            value: value.clone().unwrap_or_default(),
        },
        CustomizeItem::Environment(env) => {
            let Some(value) = &env.value else {
                return KeyOutcome::Unchanged;
            };
            CustomizeEditorTarget::Environment {
                name: env.name.clone(),
                scope: env.scope,
                value: value.clone(),
            }
        }
        CustomizeItem::Section(_)
        | CustomizeItem::Option(_)
        | CustomizeItem::KeyBinding { .. }
        | CustomizeItem::KeyField {
            field: CustomizeKeyField::Repeat,
            ..
        } => return KeyOutcome::Unchanged,
    };
    KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::OpenEditor(
        target,
    )))
}

pub(crate) fn prompt_rename_array_key(
    item: &CustomizeItem,
) -> Option<(PendingCustomizePrompt, PromptRequest)> {
    let CustomizeItem::Option(option) = item else {
        return None;
    };
    let array_key = option.array_key.as_ref()?;
    let mut label = Vec::with_capacity(option.name.len() + array_key.len() + 5);
    label.push(b'(');
    label.extend_from_slice(&option.name);
    label.push(b'[');
    label.extend_from_slice(array_key);
    label.extend_from_slice(b"]) ");
    Some((
        PendingCustomizePrompt::RenameArrayKey {
            name: option.name.clone(),
            old_key: array_key.clone(),
            scope: option.scope,
        },
        PromptRequest {
            kind: PromptKind::CustomizeEdit,
            label,
            initial: array_key.clone(),
        },
    ))
}

pub(crate) fn activate_item(
    item: &CustomizeItem,
    mode: OptionTargetMode,
    target: Option<&CustomizeTarget>,
) -> (Option<PendingCustomizePrompt>, KeyOutcome) {
    match item {
        CustomizeItem::Section(section) => match mode {
            OptionTargetMode::LocalPane => prompt_add_section(section),
            OptionTargetMode::LocalWindow | OptionTargetMode::Global => {
                (None, KeyOutcome::Unchanged)
            }
        },
        CustomizeItem::Option(option) => activate_option(option, mode, target),
        CustomizeItem::Environment(env) => match mode {
            OptionTargetMode::LocalPane => prompt_environment(env, false, target),
            OptionTargetMode::Global => prompt_environment(env, true, target),
            OptionTargetMode::LocalWindow => (None, KeyOutcome::Unchanged),
        },
        CustomizeItem::KeyBinding { .. } => (None, KeyOutcome::Unchanged),
        CustomizeItem::KeyField {
            table,
            key,
            key_name,
            field,
        } => match mode {
            OptionTargetMode::LocalPane => activate_key_field(table, *key, key_name, field),
            OptionTargetMode::LocalWindow | OptionTargetMode::Global => {
                (None, KeyOutcome::Unchanged)
            }
        },
    }
}

pub(crate) fn confirm_reset_current(
    item: &CustomizeItem,
    auto_accept: PromptAccept,
) -> Option<ConfirmRequest> {
    let name = match item {
        CustomizeItem::Option(option) if option.array_key.is_none() => &option.name,
        CustomizeItem::KeyBinding { key_name, .. } | CustomizeItem::KeyField { key_name, .. } => {
            key_name
        }
        CustomizeItem::Section(_) | CustomizeItem::Option(_) | CustomizeItem::Environment(_) => {
            return None;
        }
    };
    let mut label = Vec::with_capacity(name.len() + 20);
    label.extend_from_slice(b"Reset ");
    label.extend_from_slice(name);
    label.extend_from_slice(b" to default? ");
    Some(ConfirmRequest { label, auto_accept })
}

pub(crate) fn confirm_unset_current(
    item: &CustomizeItem,
    auto_accept: PromptAccept,
) -> Option<ConfirmRequest> {
    let mut label = Vec::new();
    label.extend_from_slice(b"Unset ");
    match item {
        CustomizeItem::Section(_) => return None,
        CustomizeItem::Option(option) => {
            label.extend_from_slice(&option.name);
            if let Some(array_key) = &option.array_key {
                label.push(b'[');
                label.extend_from_slice(array_key);
                label.push(b']');
            }
        }
        CustomizeItem::Environment(env) => label.extend_from_slice(&env.name),
        CustomizeItem::KeyBinding { key_name, .. } | CustomizeItem::KeyField { key_name, .. } => {
            label.extend_from_slice(key_name);
        }
    }
    label.extend_from_slice(b"? ");
    Some(ConfirmRequest { label, auto_accept })
}

pub(crate) fn should_step_up_on_unset(item: &CustomizeItem) -> bool {
    match item {
        CustomizeItem::Option(option) => option.array_key.is_some(),
        CustomizeItem::Environment(_)
        | CustomizeItem::KeyBinding { .. }
        | CustomizeItem::KeyField { .. } => true,
        CustomizeItem::Section(_) => false,
    }
}

pub(crate) fn should_step_up_on_reset(
    item: &CustomizeItem,
    parent: Option<&CustomizeItem>,
) -> bool {
    match item {
        CustomizeItem::KeyBinding { has_default, .. } => !has_default,
        CustomizeItem::KeyField { .. } => matches!(
            parent,
            Some(CustomizeItem::KeyBinding {
                has_default: false,
                ..
            })
        ),
        CustomizeItem::Section(_) | CustomizeItem::Option(_) | CustomizeItem::Environment(_) => {
            false
        }
    }
}

pub(crate) fn is_resettable(item: &CustomizeItem) -> bool {
    match item {
        CustomizeItem::Option(option) => option.array_key.is_none(),
        CustomizeItem::KeyBinding { .. } | CustomizeItem::KeyField { .. } => true,
        CustomizeItem::Section(_) | CustomizeItem::Environment(_) => false,
    }
}

pub(crate) fn unset_resets_to_default(item: &CustomizeItem) -> bool {
    match item {
        CustomizeItem::Option(option) => {
            option.array_key.is_none()
                && !option.name.starts_with(b"@")
                && matches!(
                    option.scope,
                    CustomizeScope::Server
                        | CustomizeScope::GlobalSession
                        | CustomizeScope::GlobalWindow
                )
        }
        CustomizeItem::Section(_)
        | CustomizeItem::Environment(_)
        | CustomizeItem::KeyBinding { .. }
        | CustomizeItem::KeyField { .. } => false,
    }
}

pub(crate) fn answer_customize_prompt(
    pending: PendingCustomizePrompt,
    input: Option<&[u8]>,
) -> KeyOutcome {
    let Some(bytes) = input else {
        return KeyOutcome::Unchanged;
    };
    match pending {
        PendingCustomizePrompt::SetEnvironment { name, scope } => {
            KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::SetEnvironment {
                name,
                scope,
                value: bytes.to_vec(),
            }))
        }
        _ if bytes.is_empty() => KeyOutcome::Unchanged,
        PendingCustomizePrompt::SetOption {
            name,
            array_key,
            scope,
            is_hook,
        } => KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::SetOption {
            name,
            array_key,
            scope,
            is_hook,
            value: bytes.to_vec(),
        })),
        PendingCustomizePrompt::RenameArrayKey {
            name,
            old_key,
            scope,
        } => KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::RenameArrayKey {
            name,
            old_key,
            new_key: bytes.to_vec(),
            scope,
        })),
        PendingCustomizePrompt::AddUserOption { scope, is_hook } => {
            parse_add_user_option(bytes, scope, is_hook)
        }
        PendingCustomizePrompt::AddEnvironment { scope } => parse_add_environment(bytes, scope),
        PendingCustomizePrompt::SetKeyCommand { table, key } => {
            KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::SetKeyCommand {
                table,
                key,
                command: bytes.to_vec(),
            }))
        }
        PendingCustomizePrompt::SetKeyNote { table, key } => {
            KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::SetKeyNote {
                table,
                key,
                note: bytes.to_vec(),
            }))
        }
        PendingCustomizePrompt::AddKeyBinding { table } => parse_add_key_binding(bytes, table),
    }
}

fn prompt_add_section(section: &CustomizeSection) -> (Option<PendingCustomizePrompt>, KeyOutcome) {
    let (pending, label, initial) = match section {
        CustomizeSection::ServerOptions => add_option_prompt(CustomizeScope::Server, false),
        CustomizeSection::SessionOptions => add_option_prompt(CustomizeScope::Session, false),
        CustomizeSection::WindowPaneOptions => add_option_prompt(CustomizeScope::Pane, false),
        CustomizeSection::SessionHooks => add_option_prompt(CustomizeScope::Session, true),
        CustomizeSection::WindowPaneHooks => add_option_prompt(CustomizeScope::Pane, true),
        CustomizeSection::GlobalEnvironment => (
            PendingCustomizePrompt::AddEnvironment {
                scope: CustomizeScope::GlobalEnvironment,
            },
            b"New environment: ".to_vec(),
            Vec::new(),
        ),
        CustomizeSection::SessionEnvironment => (
            PendingCustomizePrompt::AddEnvironment {
                scope: CustomizeScope::SessionEnvironment,
            },
            b"New environment: ".to_vec(),
            Vec::new(),
        ),
        CustomizeSection::KeyTable { table } => add_key_prompt(table),
    };
    (
        Some(pending),
        KeyOutcome::Prompt(PromptRequest {
            kind: PromptKind::CustomizeEdit,
            label,
            initial,
        }),
    )
}

fn add_option_prompt(
    scope: CustomizeScope,
    is_hook: bool,
) -> (PendingCustomizePrompt, Vec<u8>, Vec<u8>) {
    let label = if is_hook {
        b"New user hook: ".to_vec()
    } else {
        b"New user option: ".to_vec()
    };
    (
        PendingCustomizePrompt::AddUserOption { scope, is_hook },
        label,
        b"@".to_vec(),
    )
}

fn add_key_prompt(table: &[u8]) -> (PendingCustomizePrompt, Vec<u8>, Vec<u8>) {
    let mut prompt = Vec::with_capacity(table.len() + 13);
    prompt.extend_from_slice(b"New key in ");
    prompt.extend_from_slice(table);
    prompt.extend_from_slice(b": ");
    (
        PendingCustomizePrompt::AddKeyBinding {
            table: table.to_vec(),
        },
        prompt,
        Vec::new(),
    )
}

fn activate_option(
    option: &CustomizeOption,
    mode: OptionTargetMode,
    target: Option<&CustomizeTarget>,
) -> (Option<PendingCustomizePrompt>, KeyOutcome) {
    let scope = resolve_option_scope(option, mode);
    match option.kind {
        CustomizeOptionKind::Flag => (
            None,
            KeyOutcome::Request(CallerRequest::Customize(
                CustomizeRequest::ToggleOptionFlag {
                    name: option.name.clone(),
                    scope,
                },
            )),
        ),
        CustomizeOptionKind::Choice => (
            None,
            KeyOutcome::Request(CallerRequest::Customize(
                CustomizeRequest::CycleOptionChoice {
                    name: option.name.clone(),
                    scope,
                },
            )),
        ),
        CustomizeOptionKind::Editable => {
            let label = build_option_prompt_label(option, scope, target);
            (
                Some(PendingCustomizePrompt::SetOption {
                    name: option.name.clone(),
                    array_key: option.array_key.clone(),
                    scope,
                    is_hook: option.is_hook,
                }),
                KeyOutcome::Prompt(PromptRequest {
                    kind: PromptKind::CustomizeEdit,
                    label,
                    initial: option.value.clone(),
                }),
            )
        }
    }
}

fn resolve_option_scope(option: &CustomizeOption, mode: OptionTargetMode) -> CustomizeScope {
    if option.is_array {
        return option.scope;
    }
    let pane = matches!(mode, OptionTargetMode::LocalPane) && option.has_pane_scope;
    match mode {
        OptionTargetMode::Global => match option.scope {
            CustomizeScope::Session => CustomizeScope::GlobalSession,
            CustomizeScope::Window | CustomizeScope::Pane => CustomizeScope::GlobalWindow,
            CustomizeScope::Server
            | CustomizeScope::GlobalSession
            | CustomizeScope::GlobalWindow
            | CustomizeScope::GlobalEnvironment
            | CustomizeScope::SessionEnvironment => option.scope,
        },
        OptionTargetMode::LocalPane | OptionTargetMode::LocalWindow => match option.scope {
            CustomizeScope::GlobalSession => CustomizeScope::Session,
            CustomizeScope::GlobalWindow | CustomizeScope::Window | CustomizeScope::Pane => {
                if pane {
                    CustomizeScope::Pane
                } else {
                    CustomizeScope::Window
                }
            }
            CustomizeScope::Server
            | CustomizeScope::Session
            | CustomizeScope::GlobalEnvironment
            | CustomizeScope::SessionEnvironment => option.scope,
        },
    }
}

fn build_option_prompt_label(
    option: &CustomizeOption,
    scope: CustomizeScope,
    target: Option<&CustomizeTarget>,
) -> Vec<u8> {
    let scope_text = format_scope_text(scope, target);
    let mut label = Vec::with_capacity(option.name.len() + scope_text.len() + 20);
    label.push(b'(');
    label.extend_from_slice(&option.name);
    if option.is_array {
        label.push(b'[');
        if let Some(key) = &option.array_key {
            label.extend_from_slice(key);
        } else {
            label.push(b'+');
        }
        label.push(b']');
    }
    match scope {
        CustomizeScope::Server => {}
        CustomizeScope::GlobalSession
        | CustomizeScope::GlobalWindow
        | CustomizeScope::GlobalEnvironment => {
            label.extend_from_slice(b", global");
        }
        CustomizeScope::Session
        | CustomizeScope::Window
        | CustomizeScope::Pane
        | CustomizeScope::SessionEnvironment => {
            if !scope_text.is_empty() {
                label.extend_from_slice(b", for ");
                label.extend_from_slice(&scope_text);
            }
        }
    }
    label.extend_from_slice(b") ");
    label
}

fn prompt_environment(
    env: &CustomizeEnvironment,
    global: bool,
    target: Option<&CustomizeTarget>,
) -> (Option<PendingCustomizePrompt>, KeyOutcome) {
    let scope = if global {
        CustomizeScope::GlobalEnvironment
    } else {
        env.scope
    };
    let scope_text = format_scope_text(scope, target);
    let mut label = Vec::with_capacity(env.name.len() + scope_text.len() + 16);
    label.push(b'(');
    label.extend_from_slice(&env.name);
    if scope == CustomizeScope::GlobalEnvironment {
        label.extend_from_slice(b", global");
    } else if !scope_text.is_empty() {
        label.extend_from_slice(b", for ");
        label.extend_from_slice(&scope_text);
    }
    label.extend_from_slice(b") ");
    (
        Some(PendingCustomizePrompt::SetEnvironment {
            name: env.name.clone(),
            scope,
        }),
        KeyOutcome::Prompt(PromptRequest {
            kind: PromptKind::CustomizeEdit,
            label,
            initial: env.value.clone().unwrap_or_default(),
        }),
    )
}

fn format_scope_text(scope: CustomizeScope, target: Option<&CustomizeTarget>) -> Vec<u8> {
    let Some(target) = target else {
        return Vec::new();
    };
    match scope {
        CustomizeScope::Pane => format!("pane {}", target.pane_index).into_bytes(),
        CustomizeScope::Session | CustomizeScope::SessionEnvironment => {
            let mut out = Vec::with_capacity(target.session_name.len() + 8);
            out.extend_from_slice(b"session ");
            out.extend_from_slice(&target.session_name);
            out
        }
        CustomizeScope::Window => format!("window {}", target.window_index).into_bytes(),
        CustomizeScope::Server
        | CustomizeScope::GlobalSession
        | CustomizeScope::GlobalWindow
        | CustomizeScope::GlobalEnvironment => Vec::new(),
    }
}

fn activate_key_field(
    table: &[u8],
    key: KeyCode,
    key_name: &[u8],
    field: &CustomizeKeyField,
) -> (Option<PendingCustomizePrompt>, KeyOutcome) {
    match field {
        CustomizeKeyField::Repeat => (
            None,
            KeyOutcome::Request(CallerRequest::Customize(
                CustomizeRequest::ToggleKeyRepeat {
                    table: table.to_vec(),
                    key,
                },
            )),
        ),
        CustomizeKeyField::Command(command) => {
            let label = wrap_parentheses(key_name);
            (
                Some(PendingCustomizePrompt::SetKeyCommand {
                    table: table.to_vec(),
                    key,
                }),
                KeyOutcome::Prompt(PromptRequest {
                    kind: PromptKind::CustomizeEdit,
                    label,
                    initial: command.clone(),
                }),
            )
        }
        CustomizeKeyField::Note(note) => {
            let label = wrap_parentheses(key_name);
            (
                Some(PendingCustomizePrompt::SetKeyNote {
                    table: table.to_vec(),
                    key,
                }),
                KeyOutcome::Prompt(PromptRequest {
                    kind: PromptKind::CustomizeEdit,
                    label,
                    initial: note.clone().unwrap_or_default(),
                }),
            )
        }
    }
}

fn wrap_parentheses(name: &[u8]) -> Vec<u8> {
    let mut label = Vec::with_capacity(name.len() + 3);
    label.push(b'(');
    label.extend_from_slice(name);
    label.extend_from_slice(b") ");
    label
}

fn parse_add_user_option(bytes: &[u8], scope: CustomizeScope, is_hook: bool) -> KeyOutcome {
    let Some(split) = bytes.iter().position(|&b| b == b' ' || b == b'\t') else {
        return KeyOutcome::Message(b"User option must be @name value".to_vec());
    };
    if split == 0 {
        return KeyOutcome::Message(b"User option must be @name value".to_vec());
    }
    let name = &bytes[..split];
    let mut val_start = split;
    while matches!(bytes.get(val_start), Some(b' ' | b'\t')) {
        val_start += 1;
    }
    let value = &bytes[val_start..];
    if value.is_empty() {
        return KeyOutcome::Message(b"User option must be @name value".to_vec());
    }
    if name.first() != Some(&b'@') || name.contains(&b'[') {
        let message = if is_hook {
            b"User hook name must start with @".to_vec()
        } else {
            b"User option name must start with @".to_vec()
        };
        return KeyOutcome::Message(message);
    }
    KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::AddUserOption {
        name: name.to_vec(),
        value: value.to_vec(),
        scope,
        is_hook,
    }))
}

fn parse_add_environment(bytes: &[u8], scope: CustomizeScope) -> KeyOutcome {
    if let Some(rest) = bytes.strip_prefix(b"-") {
        if rest.is_empty() || rest.contains(&b'=') {
            let mut message = Vec::with_capacity(bytes.len() + 26);
            message.extend_from_slice(b"Bad environment variable: ");
            message.extend_from_slice(bytes);
            return KeyOutcome::Message(message);
        }
        return KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::AddEnvironment {
            name: rest.to_vec(),
            scope,
            value: None,
        }));
    }
    let Some(eq) = bytes.iter().position(|&b| b == b'=') else {
        return KeyOutcome::Message(b"Environment variable must be NAME=value".to_vec());
    };
    if eq == 0 {
        return KeyOutcome::Message(b"Environment variable must be NAME=value".to_vec());
    }
    KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::AddEnvironment {
        name: bytes[..eq].to_vec(),
        scope,
        value: Some(bytes[eq + 1..].to_vec()),
    }))
}

fn parse_add_key_binding(bytes: &[u8], table: Vec<u8>) -> KeyOutcome {
    let Some(split) = bytes.iter().position(|&b| b == b' ' || b == b'\t') else {
        return KeyOutcome::Message(b"Key binding must be key command".to_vec());
    };
    if split == 0 {
        return KeyOutcome::Message(b"Key binding must be key command".to_vec());
    }
    let key_bytes = &bytes[..split];
    let mut cmd_start = split;
    while matches!(bytes.get(cmd_start), Some(b' ' | b'\t')) {
        cmd_start += 1;
    }
    let command = &bytes[cmd_start..];
    if command.is_empty() {
        return KeyOutcome::Message(b"Key binding must be key command".to_vec());
    }
    let KeyParse::Key(code) = KeyCode::parse(key_bytes) else {
        return unknown_key_message(key_bytes);
    };
    if code == KeyCode::NONE || code == KeyCode::UNKNOWN {
        return unknown_key_message(key_bytes);
    }
    KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::AddKeyBinding {
        table,
        key: code,
        command: command.to_vec(),
    }))
}

fn unknown_key_message(key_bytes: &[u8]) -> KeyOutcome {
    let mut message = Vec::with_capacity(key_bytes.len() + 13);
    message.extend_from_slice(b"Unknown key: ");
    message.extend_from_slice(key_bytes);
    KeyOutcome::Message(message)
}
