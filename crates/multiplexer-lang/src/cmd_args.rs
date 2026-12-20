use crate::{
    arguments::ARGUMENTS_MAX,
    model::{Command, CommandFlag, CommandValue, ParseLimit, ParseLimitError},
    table::{ArgsTemplate, CommandEntry, PosKind, PosPolicy, PosTest, lookup_command},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlagArity {
    Required,
    Optional,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlagMode {
    Bare,
    Argument(FlagArity),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OptionalState {
    Present,
    Omitted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuSlot {
    Name,
    Key,
    Command,
}

impl MenuSlot {
    const fn kind(self) -> PosKind {
        match self {
            Self::Name | Self::Key => PosKind::String,
            Self::Command => PosKind::Either,
        }
    }

    fn advance(self, value: &CommandValue) -> Self {
        match self {
            Self::Name => match value {
                CommandValue::Text(bytes) if bytes.is_empty() => Self::Name,
                CommandValue::Text(_) | CommandValue::Block(_) => Self::Key,
            },
            Self::Key => Self::Command,
            Self::Command => Self::Name,
        }
    }
}

pub(crate) fn parse_cmd_values(
    file: Option<&[u8]>,
    line: u32,
    group: u32,
    values: Vec<CommandValue>,
) -> Result<Command, (Vec<u8>, Option<ParseLimitError>)> {
    if values.len() > ARGUMENTS_MAX {
        let limit = ParseLimitError::new(ParseLimit::Arguments);
        return Err((limit.to_bytes(), Some(limit)));
    }
    let mut iter = values.into_iter();
    let Some(CommandValue::Text(name)) = iter.next() else {
        return Err((b"no command".to_vec(), None));
    };
    let entry = lookup_command(&name).map_err(|message| (message, None))?;
    let template = entry.template.expect("every table entry has a template");
    let tail: Vec<CommandValue> = iter.collect();
    match parse_positionals(entry, template, tail) {
        Ok((flags, positionals)) => Ok(Command {
            kind: entry.kind,
            file: file.map(<[u8]>::to_vec),
            line,
            group,
            flags,
            positionals,
        }),
        Err(cause) => Err((format_command_error(entry, template, cause), None)),
    }
}

fn parse_positionals(
    entry: &CommandEntry,
    template: ArgsTemplate,
    values: Vec<CommandValue>,
) -> Result<(Vec<CommandFlag>, Vec<CommandValue>), Option<Vec<u8>>> {
    let (flags, positionals) = scan_flags(template.flags, values)?;
    check_positionals(entry, template, &flags, &positionals)?;
    Ok((flags, positionals))
}

fn scan_flags(
    template: &[u8],
    values: Vec<CommandValue>,
) -> Result<(Vec<CommandFlag>, Vec<CommandValue>), Option<Vec<u8>>> {
    let mut flags = Vec::new();
    let mut pending: Option<(u8, FlagArity)> = None;
    let mut iter = values.into_iter();
    let mut positionals = Vec::new();
    while let Some(value) = iter.next() {
        if let Some((key, arity)) = pending.take() {
            match value {
                CommandValue::Block(_) => {
                    return Err(Some(flag_block_error(key)));
                }
                CommandValue::Text(arg) => {
                    if arity == FlagArity::Optional && skips_optional(&arg) {
                        insert_flag(&mut flags, key, OptionalState::Omitted, None);
                        if !process_flag_word(
                            template,
                            CommandValue::Text(arg),
                            &mut flags,
                            &mut pending,
                            &mut positionals,
                        )? {
                            positionals.extend(iter);
                            return Ok((flags, positionals));
                        }
                    } else {
                        insert_flag(&mut flags, key, OptionalState::Present, Some(arg));
                    }
                }
            }
            continue;
        }
        if !process_flag_word(template, value, &mut flags, &mut pending, &mut positionals)? {
            positionals.extend(iter);
            return Ok((flags, positionals));
        }
    }
    if let Some((key, arity)) = pending {
        match arity {
            FlagArity::Optional => insert_flag(&mut flags, key, OptionalState::Omitted, None),
            FlagArity::Required => return Err(Some(missing_flag_value_error(key))),
        }
    }
    Ok((flags, positionals))
}

fn process_flag_word(
    template: &[u8],
    value: CommandValue,
    flags: &mut Vec<CommandFlag>,
    pending: &mut Option<(u8, FlagArity)>,
    positionals: &mut Vec<CommandValue>,
) -> Result<bool, Option<Vec<u8>>> {
    let CommandValue::Text(word) = value else {
        positionals.push(value);
        return Ok(false);
    };
    if word.len() < 2 || word[0] != b'-' {
        positionals.push(CommandValue::Text(word));
        return Ok(false);
    }
    if word == b"--" {
        return Ok(false);
    }
    *pending = scan_cluster(template, &word[1..], flags)?;
    Ok(true)
}

fn scan_cluster(
    template: &[u8],
    cluster: &[u8],
    flags: &mut Vec<CommandFlag>,
) -> Result<Option<(u8, FlagArity)>, Option<Vec<u8>>> {
    for (pos, &key) in cluster.iter().enumerate() {
        if key == b'?' {
            return Err(None);
        }
        if !key.is_ascii_alphanumeric() {
            return Err(Some(flag_cause(b"invalid flag -", key)));
        }
        let Some(mode) = flag_mode(template, key) else {
            return Err(Some(flag_cause(b"unknown flag -", key)));
        };
        let rest = &cluster[pos + 1..];
        match mode {
            FlagMode::Bare => insert_flag(flags, key, OptionalState::Present, None),
            FlagMode::Argument(arity) => {
                if rest.is_empty() {
                    return Ok(Some((key, arity)));
                }
                insert_flag(flags, key, OptionalState::Present, Some(rest.to_vec()));
                return Ok(None);
            }
        }
    }
    Ok(None)
}

fn flag_mode(template: &[u8], flag: u8) -> Option<FlagMode> {
    if !flag.is_ascii_alphanumeric() {
        return None;
    }
    let pos = template.iter().position(|&candidate| candidate == flag)?;
    if template.get(pos + 1) != Some(&b':') {
        return Some(FlagMode::Bare);
    }
    if template.get(pos + 2) == Some(&b':') {
        Some(FlagMode::Argument(FlagArity::Optional))
    } else {
        Some(FlagMode::Argument(FlagArity::Required))
    }
}

fn skips_optional(argument: &[u8]) -> bool {
    argument.len() >= 2
        && argument[0] == b'-'
        && (argument[1] == b'-' || argument[1].is_ascii_alphabetic())
}

fn insert_flag(
    flags: &mut Vec<CommandFlag>,
    flag: u8,
    state: OptionalState,
    value: Option<Vec<u8>>,
) {
    match flags.binary_search_by_key(&flag, |entry| entry.flag) {
        Ok(index) => {
            let entry = &mut flags[index];
            entry.count = entry.count.saturating_add(1);
            if let Some(bytes) = value {
                entry.values.push(bytes);
            }
        }
        Err(index) => {
            let mut values = Vec::new();
            if let Some(bytes) = value {
                values.push(bytes);
            }
            flags.insert(
                index,
                CommandFlag {
                    flag,
                    count: 1,
                    missing_first: state == OptionalState::Omitted,
                    values,
                },
            );
        }
    }
}

fn check_positionals(
    entry: &CommandEntry,
    template: ArgsTemplate,
    flags: &[CommandFlag],
    positionals: &[CommandValue],
) -> Result<(), Option<Vec<u8>>> {
    let policy = entry.kind.policy();
    let mut slot = MenuSlot::Name;
    for (idx, value) in positionals.iter().enumerate() {
        let index = u32::try_from(idx).unwrap_or(u32::MAX);
        let kind = position_kind(policy, flags, index, slot);
        check_value(index, kind, value)?;
        slot = slot.advance(value);
    }
    let count = u32::try_from(positionals.len()).unwrap_or(u32::MAX);
    if count < template.lower {
        return Err(Some(
            format!("too few arguments (need at least {})", template.lower).into_bytes(),
        ));
    }
    if let Some(upper) = template.upper
        && count > upper
    {
        return Err(Some(
            format!("too many arguments (need at most {upper})").into_bytes(),
        ));
    }
    Ok(())
}

fn position_kind(
    policy: Option<PosPolicy>,
    flags: &[CommandFlag],
    index: u32,
    slot: MenuSlot,
) -> PosKind {
    match policy {
        None => PosKind::String,
        Some(PosPolicy::MenuItems) => slot.kind(),
        Some(PosPolicy::Rules { rules, fallback }) => {
            for rule in rules {
                if test_position(flags, index, rule.test) {
                    return rule.kind;
                }
            }
            fallback
        }
    }
}

fn test_position(flags: &[CommandFlag], index: u32, test: PosTest) -> bool {
    match test {
        PosTest::FlagPresent(flag) => flags
            .iter()
            .any(|entry| entry.flag == flag && entry.count != 0),
        PosTest::IndexIn(indices) => indices.contains(&index),
    }
}

fn check_value(index: u32, kind: PosKind, value: &CommandValue) -> Result<(), Option<Vec<u8>>> {
    match (kind, value) {
        (PosKind::Either, _)
        | (PosKind::String, CommandValue::Text(_))
        | (PosKind::Commands, CommandValue::Block(_)) => Ok(()),
        (PosKind::String, CommandValue::Block(_)) => Err(Some(
            format!("argument {} must be \"string\"", index + 1).into_bytes(),
        )),
        (PosKind::Commands, CommandValue::Text(_)) => Err(Some(
            format!("argument {} must be {{ commands }}", index + 1).into_bytes(),
        )),
        (PosKind::Invalid(cause), _) => Err(cause.map(<[u8]>::to_vec)),
    }
}

fn flag_cause(prefix: &[u8], flag: u8) -> Vec<u8> {
    let mut cause = Vec::with_capacity(prefix.len() + 1);
    cause.extend_from_slice(prefix);
    cause.push(flag);
    cause
}

fn missing_flag_value_error(flag: u8) -> Vec<u8> {
    let mut cause = Vec::with_capacity(2 + b" expects an argument".len());
    cause.push(b'-');
    cause.push(flag);
    cause.extend_from_slice(b" expects an argument");
    cause
}

fn flag_block_error(flag: u8) -> Vec<u8> {
    let mut cause = Vec::with_capacity(2 + b" argument must be a string".len());
    cause.push(b'-');
    cause.push(flag);
    cause.extend_from_slice(b" argument must be a string");
    cause
}

fn format_command_error(
    entry: &CommandEntry,
    template: ArgsTemplate,
    cause: Option<Vec<u8>>,
) -> Vec<u8> {
    let Some(cause) = cause else {
        let mut msg =
            Vec::with_capacity(b"usage: ".len() + entry.name.len() + 1 + template.usage.len());
        msg.extend_from_slice(b"usage: ");
        msg.extend_from_slice(entry.name);
        msg.push(b' ');
        msg.extend_from_slice(template.usage);
        return msg;
    };
    let mut msg = Vec::with_capacity(b"command ".len() + entry.name.len() + 2 + cause.len());
    msg.extend_from_slice(b"command ");
    msg.extend_from_slice(entry.name);
    msg.extend_from_slice(b": ");
    msg.extend_from_slice(&cause);
    msg
}
