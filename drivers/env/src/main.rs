#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

use std::{
    env,
    fs::OpenOptions,
    io::{self, BufRead, Write},
    mem,
    process::ExitCode,
};

use multiplexer_lang::{
    ArgsTemplate, CommandKind, FlagEntry, ParseOutcome, ParsedCommand, parse_command,
};
use multiplexer_state::environment::{
    Limits, NAME_BYTES_MAX, ResolvedTarget, SESSIONS_MAX, ScopeChoice, SessionKey, SetAction,
    SetRequest, ShowFormat, ShowRequest, Store, TOTAL_BYTES_MAX, VALUE_BYTES_MAX, VARIABLES_MAX,
    Visibility,
};

const SET_ENV_TEMPLATE: ArgsTemplate = ArgsTemplate {
    flags: b"Fhgrt:u",
    lower: 1,
    upper: Some(2),
    usage: b"[-Fhgru] [-t target-session] variable [value]",
};

const SHOW_ENV_TEMPLATE: ArgsTemplate = ArgsTemplate {
    flags: b"hgst:",
    lower: 0,
    upper: Some(1),
    usage: b"[-hgs] [-t target-session] [variable]",
};

enum Request {
    Reset,
    Global {
        name: Vec<u8>,
        value: Vec<u8>,
    },
    Session(SessionKey),
    Run {
        session: Option<SessionKey>,
        argv: Vec<Vec<u8>>,
    },
}

enum Parsed {
    Env(LocalCommand),
    Other,
}

struct LocalCommand {
    kind: CommandKind,
    flags: Vec<FlagEntry>,
    positionals: Vec<Vec<u8>>,
}

impl LocalCommand {
    fn from_lang(parsed: ParsedCommand) -> Self {
        let kind = parsed.kind();
        let flags = parsed.flags().to_vec();
        let positionals = parsed.into_positionals();
        Self {
            kind,
            flags,
            positionals,
        }
    }

    fn has_flag(&self, flag: u8) -> bool {
        self.flags
            .iter()
            .any(|entry| entry.flag == flag && entry.count > 0)
    }

    fn flag_value(&self, flag: u8) -> Option<&[u8]> {
        self.flags
            .iter()
            .find(|entry| entry.flag == flag)
            .and_then(|entry| entry.values.last().map(Vec::as_slice))
    }
}

fn default_store() -> Store {
    Store::try_new(Limits {
        sessions: SESSIONS_MAX,
        variables: VARIABLES_MAX,
        name_bytes: NAME_BYTES_MAX,
        value_bytes: VALUE_BYTES_MAX,
        total_bytes: TOTAL_BYTES_MAX,
    })
    .expect("maximum environment limits are valid")
}

fn main() -> ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut store = default_store();
    let mut line = String::new();

    loop {
        line.clear();
        let read = match reader.read_line(&mut line) {
            Ok(count) => count,
            Err(error) => {
                eprintln!("stdin read error: {error}");
                return ExitCode::from(1);
            }
        };
        if read == 0 {
            return ExitCode::SUCCESS;
        }
        let raw_line = line.trim_end_matches(['\r', '\n']);
        let reply = step(&mut store, raw_line);
        if let Err(error) = writer
            .write_all(reply.as_bytes())
            .and_then(|()| writer.write_all(b"\n"))
            .and_then(|()| writer.flush())
        {
            eprintln!("stdout write error: {error}");
            return ExitCode::from(1);
        }
    }
}

fn step(store: &mut Store, raw_line: &str) -> String {
    let Some(request) = decode_request(raw_line) else {
        return String::from("bad");
    };
    match request {
        Request::Reset => {
            *store = default_store();
            String::from("ok")
        }
        Request::Global { name, value } => {
            match store.global_mut().set(&name, &value, Visibility::Visible) {
                Ok(()) => String::from("ok"),
                Err(_) => String::from("bad"),
            }
        }
        Request::Session(id) => match store.add_session(id) {
            Ok(()) => String::from("ok"),
            Err(_) => String::from("bad"),
        },
        Request::Run { session, argv } => run_arguments(store, raw_line, session, &argv),
    }
}

fn decode_request(line: &str) -> Option<Request> {
    let words: Vec<&str> = line
        .trim_ascii()
        .split(' ')
        .filter(|word| !word.is_empty())
        .collect();
    match words.as_slice() {
        ["reset"] => Some(Request::Reset),
        ["global", name_hex, value_hex] => Some(Request::Global {
            name: decode_hex_no_nul(name_hex)?,
            value: decode_hex_no_nul(value_hex)?,
        }),
        ["session", id_text] => Some(Request::Session(SessionKey::new(parse_decimal(id_text)?))),
        ["run", session_tok, first, rest @ ..] => {
            let session = if *session_tok == "-" {
                None
            } else {
                Some(SessionKey::new(parse_decimal(session_tok)?))
            };
            let mut argv = Vec::with_capacity(1 + rest.len());
            argv.push(decode_hex_no_nul(first)?);
            for token in rest {
                argv.push(decode_hex_no_nul(token)?);
            }
            Some(Request::Run { session, argv })
        }
        _ => None,
    }
}

fn run_arguments(
    store: &mut Store,
    raw_line: &str,
    session: Option<SessionKey>,
    argv: &[Vec<u8>],
) -> String {
    let groups = split_arguments(argv);
    if groups.is_empty() {
        return String::from("ok 0");
    }
    let mut parsed_commands = Vec::with_capacity(groups.len());
    for group in &groups {
        match parse_one_command(group) {
            Ok(cmd) => parsed_commands.push(cmd),
            Err(message) => return render_error(&message),
        }
    }
    if parsed_commands.len() > 1 {
        return String::from("outside");
    }
    let Some(Parsed::Env(command)) = parsed_commands.pop() else {
        return String::from("outside");
    };
    dispatch_command(store, raw_line, session, &command)
}

fn dispatch_command(
    store: &mut Store,
    raw_line: &str,
    session: Option<SessionKey>,
    command: &LocalCommand,
) -> String {
    let target = resolve_target(store, session, command.flag_value(b't'));
    let scope = if command.has_flag(b'g') {
        ScopeChoice::Global
    } else {
        ScopeChoice::Session
    };
    let visibility = if command.has_flag(b'h') {
        Visibility::Hidden
    } else {
        Visibility::Visible
    };
    let outcome = match command.kind {
        CommandKind::SetEnvironment => {
            if command.has_flag(b'F') {
                return String::from("outside");
            }
            dispatch_set(store, command, scope, target, visibility)
        }
        CommandKind::ShowEnvironment => dispatch_show(store, command, scope, target, visibility),
        _ => return String::from("outside"),
    };
    if let Some(diff) = outcome.difference {
        append_difference_log(raw_line, &[diff.quirk_id()]);
        return String::from("outside");
    }
    match outcome.result {
        Ok(lines) => render_ok(&lines),
        Err(error) => render_error(&error.to_bytes()),
    }
}

fn resolve_target<'a>(
    store: &Store,
    session: Option<SessionKey>,
    target_text: Option<&'a [u8]>,
) -> ResolvedTarget<'a> {
    if let Some(key) = session.filter(|key| store.has_session(*key)) {
        return ResolvedTarget::Session {
            session: key,
            text: target_text,
        };
    }
    if matches!(target_text, Some(b"@" | b"{active}" | b"{current}")) {
        return ResolvedTarget::TargetError {
            message: b"no current client",
        };
    }
    ResolvedTarget::MissingSession { text: target_text }
}

fn dispatch_set(
    store: &mut Store,
    command: &LocalCommand,
    scope: ScopeChoice,
    target: ResolvedTarget<'_>,
    visibility: Visibility,
) -> multiplexer_state::environment::CommandOutcome {
    let action = if command.has_flag(b'u') {
        SetAction::Unset
    } else if command.has_flag(b'r') {
        SetAction::Clear
    } else {
        SetAction::Set
    };
    let name = command
        .positionals
        .first()
        .map_or(b"".as_slice(), Vec::as_slice);
    let value = command.positionals.get(1).map(Vec::as_slice);
    store.set_environment(SetRequest {
        name,
        value,
        scope,
        target,
        visibility,
        action,
    })
}

fn dispatch_show(
    store: &Store,
    command: &LocalCommand,
    scope: ScopeChoice,
    target: ResolvedTarget<'_>,
    visibility: Visibility,
) -> multiplexer_state::environment::CommandOutcome {
    let format = if command.has_flag(b's') {
        ShowFormat::Shell
    } else {
        ShowFormat::Plain
    };
    let name = command.positionals.first().map(Vec::as_slice);
    store.show_environment(ShowRequest {
        name,
        scope,
        target,
        visibility,
        format,
    })
}

fn parse_one_command(words: &[Vec<u8>]) -> Result<Parsed, Vec<u8>> {
    let refs: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
    match parse_command(&refs) {
        Err(error) => Err(error.into_bytes()),
        Ok(ParseOutcome::Parsed(parsed)) => {
            if matches!(
                parsed.kind(),
                CommandKind::SetEnvironment | CommandKind::ShowEnvironment
            ) {
                Ok(Parsed::Env(LocalCommand::from_lang(parsed)))
            } else {
                Ok(Parsed::Other)
            }
        }
        Ok(ParseOutcome::NotBuilt { kind, name }) => {
            let Some(template) = local_template(kind) else {
                return Ok(Parsed::Other);
            };
            let command = parse_local(kind, name, template, &refs[1..])?;
            Ok(Parsed::Env(command))
        }
    }
}

fn local_template(kind: CommandKind) -> Option<ArgsTemplate> {
    match kind {
        CommandKind::SetEnvironment => Some(SET_ENV_TEMPLATE),
        CommandKind::ShowEnvironment => Some(SHOW_ENV_TEMPLATE),
        _ => None,
    }
}

fn parse_local(
    kind: CommandKind,
    name: &[u8],
    template: ArgsTemplate,
    args: &[&[u8]],
) -> Result<LocalCommand, Vec<u8>> {
    let mut flags = Vec::new();
    let mut index = 0usize;
    while let Some(&word) = args.get(index) {
        if word.len() < 2 || word[0] != b'-' {
            break;
        }
        index += 1;
        if word == b"--" {
            break;
        }
        parse_flag_cluster(name, template, &word[1..], args, &mut index, &mut flags)?;
    }
    let positionals: Vec<Vec<u8>> = args[index..].iter().map(|arg| (*arg).to_vec()).collect();
    validate_bounds(name, template, positionals.len())?;
    Ok(LocalCommand {
        kind,
        flags,
        positionals,
    })
}

fn parse_flag_cluster(
    name: &[u8],
    template: ArgsTemplate,
    cluster: &[u8],
    args: &[&[u8]],
    index: &mut usize,
    flags: &mut Vec<FlagEntry>,
) -> Result<(), Vec<u8>> {
    for (pos, &flag) in cluster.iter().enumerate() {
        if flag == b'?' {
            return Err(usage_error(name, template.usage));
        }
        if !flag.is_ascii_alphanumeric() {
            return Err(command_flag_error(name, b"invalid flag -", flag));
        }
        let Some(takes_arg) = flag_takes_arg(template.flags, flag) else {
            return Err(command_flag_error(name, b"unknown flag -", flag));
        };
        if !takes_arg {
            record_flag(flags, flag, None);
            continue;
        }
        let rest = &cluster[pos + 1..];
        let value = if !rest.is_empty() {
            rest
        } else if let Some(&next) = args.get(*index) {
            *index += 1;
            next
        } else {
            return Err(missing_arg_error(name, flag));
        };
        record_flag(flags, flag, Some(value));
        break;
    }
    Ok(())
}

fn flag_takes_arg(template: &[u8], flag: u8) -> Option<bool> {
    let pos = template.iter().position(|&candidate| candidate == flag)?;
    Some(template.get(pos + 1) == Some(&b':'))
}

fn record_flag(flags: &mut Vec<FlagEntry>, flag: u8, value: Option<&[u8]>) {
    if let Some(existing) = flags.iter_mut().find(|entry| entry.flag == flag) {
        existing.count = existing.count.saturating_add(1);
        if let Some(bytes) = value {
            existing.values.push(bytes.to_vec());
        }
        return;
    }
    let mut values = Vec::new();
    if let Some(bytes) = value {
        values.push(bytes.to_vec());
    }
    flags.push(FlagEntry {
        flag,
        count: 1,
        values,
    });
}

fn validate_bounds(name: &[u8], template: ArgsTemplate, actual: usize) -> Result<(), Vec<u8>> {
    let count = u32::try_from(actual).unwrap_or(u32::MAX);
    if count < template.lower {
        let suffix = format!("too few arguments (need at least {})", template.lower);
        return Err(command_cause(name, suffix.as_bytes()));
    }
    if let Some(upper) = template.upper
        && count > upper
    {
        let suffix = format!("too many arguments (need at most {upper})");
        return Err(command_cause(name, suffix.as_bytes()));
    }
    Ok(())
}

fn usage_error(name: &[u8], usage: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b"usage: ".len() + name.len() + 1 + usage.len());
    out.extend_from_slice(b"usage: ");
    out.extend_from_slice(name);
    out.push(b' ');
    out.extend_from_slice(usage);
    out
}

fn command_cause(name: &[u8], cause: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b"command ".len() + name.len() + 2 + cause.len());
    out.extend_from_slice(b"command ");
    out.extend_from_slice(name);
    out.extend_from_slice(b": ");
    out.extend_from_slice(cause);
    out
}

fn command_flag_error(name: &[u8], prefix: &[u8], flag: u8) -> Vec<u8> {
    let mut cause = Vec::with_capacity(prefix.len() + 1);
    cause.extend_from_slice(prefix);
    cause.push(flag);
    command_cause(name, &cause)
}

fn missing_arg_error(name: &[u8], flag: u8) -> Vec<u8> {
    let mut cause = Vec::with_capacity(2 + b" expects an argument".len());
    cause.push(b'-');
    cause.push(flag);
    cause.extend_from_slice(b" expects an argument");
    command_cause(name, &cause)
}

fn split_arguments(argv: &[Vec<u8>]) -> Vec<Vec<Vec<u8>>> {
    let mut commands = Vec::new();
    let mut current = Vec::new();
    for raw in argv {
        let (ends, text) = argument_end(raw);
        if let Some(word) = text {
            current.push(word);
        }
        if ends && !current.is_empty() {
            commands.push(mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        commands.push(current);
    }
    commands
}

fn argument_end(raw: &[u8]) -> (bool, Option<Vec<u8>>) {
    let trimmed = match raw.iter().position(|&byte| byte == 0) {
        Some(pos) => &raw[..pos],
        None => raw,
    };
    match trimmed {
        [rest @ .., b'\\', b';'] => {
            let mut out = Vec::with_capacity(rest.len() + 1);
            out.extend_from_slice(rest);
            out.push(b';');
            (false, Some(out))
        }
        [b';'] => (true, None),
        [rest @ .., b';'] => (true, Some(rest.to_vec())),
        _ => (false, Some(trimmed.to_vec())),
    }
}

fn parse_decimal(token: &str) -> Option<u32> {
    if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    token.parse::<u32>().ok()
}

fn decode_hex_no_nul(text: &str) -> Option<Vec<u8>> {
    if text == "-" {
        return Some(Vec::new());
    }
    let bytes = text.as_bytes();
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(pairs.len());
    for &[high, low] in pairs {
        let byte = (hex_value(high)? << 4) | hex_value(low)?;
        if byte == 0 {
            return None;
        }
        out.push(byte);
    }
    Some(out)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    if bytes.is_empty() {
        return String::from("-");
    }
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn render_ok(lines: &[Vec<u8>]) -> String {
    let mut out = format!("ok {}", lines.len());
    for line in lines {
        out.push('\n');
        out.push_str(&encode_hex(line));
    }
    out
}

fn render_error(message: &[u8]) -> String {
    format!("error 0 {}", encode_hex(message))
}

fn append_difference_log(raw_request: &str, quirks: &[&str]) {
    let Some(path) = env::var_os("MUX_DIFFERENCES_LOG") else {
        return;
    };
    if path.is_empty() {
        return;
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let mut line = String::from("{\"request\":");
    push_json_string(&mut line, raw_request);
    line.push_str(",\"quirks\":[");
    for (index, quirk) in quirks.iter().enumerate() {
        if index > 0 {
            line.push(',');
        }
        push_json_string(&mut line, quirk);
    }
    line.push_str("]}\n");
    if let Err(error) = file.write_all(line.as_bytes()) {
        eprintln!("difference log write error: {error}");
    }
}

fn push_json_string(out: &mut String, text: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str("\\u00");
                out.push(char::from(HEX[c as usize >> 4]));
                out.push(char::from(HEX[c as usize & 0x0f]));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
