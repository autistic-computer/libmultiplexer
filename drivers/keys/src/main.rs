#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

use std::{
    borrow::Cow,
    env,
    fs::OpenOptions,
    io::{self, BufRead, Write},
    process::ExitCode,
    sync::Arc,
};

use multiplexer_lang::{
    Command, CommandAlias, CommandKind, CommandValue, ParseContext, ParseEnv, ParseFix, ParseFixes,
    ParseListOutcome, parse_arguments, parse_string, print_list,
};
use multiplexer_state::keys::{
    BINDINGS_PER_TABLE_MAX, BindCommandsRequest, COMMAND_BYTES_MAX, ClientAccess, DEFAULT_PREFIX,
    Failure, Limits, ListRequest, ListSink, NOTE_BYTES_MAX, NotesFilter, PaneKeyModes,
    PrefixChoice, QuietMode, Repeat, ResetInput, SendKeysRequest, SendMode, SendOutput,
    SendPrefixRequest, SingleMode, SortDirection, Store, TABLE_NAME_BYTES_MAX, TABLES_MAX,
    TOTAL_BYTES_MAX, TableScope, UnbindAction, UnbindRequest, send_keys, send_prefix,
};
use multiplexer_text::key::{KeyCode, KeyParse};

const DEFAULT_ALIAS_DEFINITIONS: &[&[u8]] = &[
    b"split-pane=split-window",
    b"splitp=split-window",
    b"server-info=show-messages -JT",
    b"info=show-messages -JT",
    b"choose-window=choose-tree -w",
    b"choose-session=choose-tree -s",
];

struct Session {
    defaults: Store,
    store: Store,
    env: ParseEnv,
    aliases: Vec<CommandAlias>,
}

impl Session {
    fn new() -> Self {
        let defaults = Store::try_with_defaults(Limits {
            tables: TABLES_MAX,
            bindings_per_table: BINDINGS_PER_TABLE_MAX,
            table_name_bytes: TABLE_NAME_BYTES_MAX,
            note_bytes: NOTE_BYTES_MAX,
            command_bytes: COMMAND_BYTES_MAX,
            total_bytes: TOTAL_BYTES_MAX,
        })
        .expect("maximum key limits hold default bindings");
        let aliases: Vec<CommandAlias> = DEFAULT_ALIAS_DEFINITIONS
            .iter()
            .map(|raw| {
                CommandAlias::from_definition(raw)
                    .expect("default command alias definition contains '='")
            })
            .collect();
        let store = defaults.clone();
        Self {
            defaults,
            store,
            env: ParseEnv::new(),
            aliases,
        }
    }

    fn reset(&mut self) {
        self.store = self.defaults.clone();
        self.env.clear();
    }
}

enum Request {
    Reset,
    Run(Vec<Vec<u8>>),
}

enum BindBody {
    EditExisting,
    Command(Arc<[Command]>),
    Error(Vec<u8>),
    Outside,
}

enum StepReply {
    Simple(String),
    Send {
        header: String,
        lines: Vec<Vec<u8>>,
        batches: Vec<SendOutput>,
    },
}

enum DispatchResult {
    Ok {
        lines: Vec<Vec<u8>>,
        send: Option<SendOutput>,
    },
    Error(Vec<u8>),
    Outside,
}

fn main() -> ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut session = Session::new();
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
        let reply = step(&mut session, raw_line);
        if let Err(error) = write_reply(&mut writer, &reply) {
            eprintln!("stdout write error: {error}");
            return ExitCode::from(1);
        }
    }
}

fn write_reply(writer: &mut impl Write, reply: &StepReply) -> io::Result<()> {
    match reply {
        StepReply::Simple(text) => {
            writer.write_all(text.as_bytes())?;
            writer.write_all(b"\n")?;
        }
        StepReply::Send {
            header,
            lines,
            batches,
        } => {
            writer.write_all(header.as_bytes())?;
            writer.write_all(b"\n")?;
            for line in lines {
                writer.write_all(encode_hex(line).as_bytes())?;
                writer.write_all(b"\n")?;
            }
            writer.write_all(b"keys")?;
            for batch in batches {
                if batch.pane_bytes.is_empty() {
                    continue;
                }
                let encoded = encode_pane_chunks(&batch.pane_bytes);
                for _ in 0..batch.repetitions {
                    writer.write_all(encoded.as_bytes())?;
                }
            }
            writer.write_all(b"\n")?;
        }
    }
    writer.flush()
}

fn encode_pane_chunks(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(4) {
        out.push(' ');
        out.push_str(&encode_hex(chunk));
    }
    out
}

fn step(session: &mut Session, raw_line: &str) -> StepReply {
    let Some(request) = decode_request(raw_line) else {
        return StepReply::Simple(String::from("bad"));
    };
    match request {
        Request::Reset => {
            session.reset();
            StepReply::Simple(String::from("ok 0"))
        }
        Request::Run(argv) => run_arguments(session, raw_line, &argv),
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
        ["run", first, rest @ ..] => {
            let mut argv = Vec::with_capacity(1 + rest.len());
            argv.push(decode_hex(first)?);
            for token in rest {
                argv.push(decode_hex(token)?);
            }
            Some(Request::Run(argv))
        }
        _ => None,
    }
}

fn run_arguments(session: &mut Session, raw_line: &str, argv: &[Vec<u8>]) -> StepReply {
    if let Err(limit) = session.store.with_command_client() {
        append_difference_log(raw_line, &[limit.difference().quirk_id()]);
        return StepReply::Simple(String::from("outside"));
    }
    let refs: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
    let ctx = ParseContext {
        aliases: &session.aliases,
        ..ParseContext::empty()
    };
    let parsed = parse_arguments(&ctx, &mut session.env, &refs);
    if !parsed.fixes.is_empty() {
        log_parse_fixes(raw_line, parsed.fixes);
        return StepReply::Simple(String::from("outside"));
    }
    let commands = match parsed.result {
        Ok(commands) => commands,
        Err(diagnostic) => return StepReply::Simple(render_error(&[], &diagnostic.message)),
    };
    if commands.is_empty() {
        return StepReply::Simple(String::from("ok 0"));
    }
    execute_commands(session, raw_line, &commands)
}

fn execute_commands(session: &mut Session, raw_line: &str, commands: &[Command]) -> StepReply {
    let mut lines = Vec::new();
    let mut batches: Option<Vec<SendOutput>> = None;
    for command in commands {
        let is_send = matches!(
            command.kind,
            CommandKind::SendKeys | CommandKind::SendPrefix
        );
        if is_send && has_unsupported_send_flags(command) {
            return StepReply::Simple(String::from("outside"));
        }
        match dispatch_one(session, raw_line, command) {
            DispatchResult::Ok {
                lines: cmd_lines,
                send,
            } => {
                lines.extend(cmd_lines);
                if let Some(output) = send {
                    batches.get_or_insert_with(Vec::new).push(output);
                }
            }
            DispatchResult::Error(message) => {
                let final_batches = if is_send {
                    Some(batches.unwrap_or_default())
                } else {
                    batches
                };
                if let Some(list) = final_batches {
                    return StepReply::Send {
                        header: format!("error {} {}", lines.len(), encode_hex(&message)),
                        lines,
                        batches: list,
                    };
                }
                return StepReply::Simple(render_error(&lines, &message));
            }
            DispatchResult::Outside => return StepReply::Simple(String::from("outside")),
        }
    }
    if let Some(list) = batches {
        StepReply::Send {
            header: format!("ok {}", lines.len()),
            lines,
            batches: list,
        }
    } else {
        StepReply::Simple(render_ok(&lines))
    }
}

fn has_unsupported_send_flags(command: &Command) -> bool {
    match command.kind {
        CommandKind::SendKeys => {
            has_flag(command, b'c')
                || has_flag(command, b't')
                || has_flag(command, b'X')
                || has_flag(command, b'M')
                || has_flag(command, b'K')
        }
        CommandKind::SendPrefix => has_flag(command, b't'),
        _ => false,
    }
}

fn dispatch_one(session: &mut Session, raw_line: &str, command: &Command) -> DispatchResult {
    match command.kind {
        CommandKind::BindKey => dispatch_bind(session, raw_line, command),
        CommandKind::UnbindKey => dispatch_unbind(session, raw_line, command),
        CommandKind::ListKeys => dispatch_list(session, raw_line, command),
        CommandKind::SendKeys => dispatch_send_keys(raw_line, command),
        CommandKind::SendPrefix => dispatch_send_prefix(raw_line, command),
        _ => DispatchResult::Outside,
    }
}

fn target_table(command: &Command) -> &[u8] {
    if let Some(name) = flag_value(command, b'T') {
        name
    } else if has_flag(command, b'n') {
        b"root"
    } else {
        b"prefix"
    }
}

fn dispatch_bind(session: &mut Session, raw_line: &str, command: &Command) -> DispatchResult {
    let Some((first, rest)) = command.positionals.split_first() else {
        return DispatchResult::Error(b"missing key".to_vec());
    };
    let key = value_text(first);
    match KeyCode::parse(&key) {
        KeyParse::Unknown => {
            return DispatchResult::Error(join_prefix(b"unknown key: ", &key));
        }
        KeyParse::Key(code) if code == KeyCode::NONE => {
            return DispatchResult::Error(join_prefix(b"unknown key: ", &key));
        }
        KeyParse::Key(_) => {}
    }
    let commands = match parse_bind_body(session, raw_line, rest) {
        BindBody::EditExisting => None,
        BindBody::Command(cmds) => Some(cmds),
        BindBody::Error(message) => return DispatchResult::Error(message),
        BindBody::Outside => return DispatchResult::Outside,
    };
    let repeat = if has_flag(command, b'r') {
        Repeat::Yes
    } else {
        Repeat::No
    };
    let outcome = session.store.bind_key_commands(BindCommandsRequest {
        table: target_table(command),
        key: &key,
        note: flag_value(command, b'N'),
        repeat,
        commands,
    });
    if !outcome.differences.is_empty() {
        let quirks: Vec<&str> = outcome.differences.iter().map(|d| d.quirk_id()).collect();
        append_difference_log(raw_line, &quirks);
        return DispatchResult::Outside;
    }
    match outcome.result {
        Ok(()) => DispatchResult::Ok {
            lines: Vec::new(),
            send: None,
        },
        Err(Failure::Command(error)) => DispatchResult::Error(error.to_bytes()),
        Err(Failure::NotCovered(_)) => DispatchResult::Outside,
    }
}

fn parse_bind_body(session: &mut Session, raw_line: &str, tail: &[CommandValue]) -> BindBody {
    match tail {
        [] => BindBody::EditExisting,
        [CommandValue::Block(commands)] => BindBody::Command(Arc::from(commands.as_slice())),
        [CommandValue::Text(text)] => {
            let ctx = ParseContext {
                aliases: &session.aliases,
                ..ParseContext::empty()
            };
            let parsed = parse_string(&ctx, &mut session.env, c_string(text));
            finish_bind_body(raw_line, parsed)
        }
        many => {
            let mut refs = Vec::with_capacity(many.len());
            for value in many {
                match value {
                    CommandValue::Text(bytes) => refs.push(c_string(bytes)),
                    CommandValue::Block(_) => return BindBody::Outside,
                }
            }
            let ctx = ParseContext {
                aliases: &session.aliases,
                ..ParseContext::empty()
            };
            let parsed = parse_arguments(&ctx, &mut session.env, &refs);
            finish_bind_body(raw_line, parsed)
        }
    }
}

fn finish_bind_body(raw_line: &str, parsed: ParseListOutcome) -> BindBody {
    if !parsed.fixes.is_empty() {
        log_parse_fixes(raw_line, parsed.fixes);
        return BindBody::Outside;
    }
    match parsed.result {
        Ok(commands) => BindBody::Command(Arc::from(commands)),
        Err(diagnostic) => BindBody::Error(diagnostic.message),
    }
}

fn dispatch_unbind(session: &mut Session, raw_line: &str, command: &Command) -> DispatchResult {
    let key = command.positionals.first().map(value_text);
    let action = if has_flag(command, b'a') {
        UnbindAction::All {
            extra_key: key.as_deref(),
        }
    } else {
        let scope = if has_flag(command, b'T') {
            TableScope::Explicit
        } else {
            TableScope::Implicit
        };
        UnbindAction::Single {
            key: key.as_deref(),
            scope,
        }
    };
    let quiet = if has_flag(command, b'q') {
        QuietMode::Quiet
    } else {
        QuietMode::Loud
    };
    let outcome = session.store.unbind_key(UnbindRequest {
        table: target_table(command),
        action,
        quiet,
    });
    if !outcome.differences.is_empty() {
        let quirks: Vec<&str> = outcome.differences.iter().map(|d| d.quirk_id()).collect();
        append_difference_log(raw_line, &quirks);
        return DispatchResult::Outside;
    }
    match outcome.result {
        Ok(()) => DispatchResult::Ok {
            lines: Vec::new(),
            send: None,
        },
        Err(Failure::Command(error)) => DispatchResult::Error(error.to_bytes()),
        Err(Failure::NotCovered(_)) => DispatchResult::Outside,
    }
}

fn dispatch_list(session: &Session, raw_line: &str, command: &Command) -> DispatchResult {
    let key = command.positionals.first().map(value_text);
    let notes_filter = if has_flag(command, b'a') {
        NotesFilter::All
    } else {
        NotesFilter::NotedOnly
    };
    let single = if has_flag(command, b'1') {
        SingleMode::First
    } else {
        SingleMode::All
    };
    let direction = if has_flag(command, b'r') {
        SortDirection::Reverse
    } else {
        SortDirection::Forward
    };
    let outcome = session.store.list_keys(ListRequest {
        table: flag_value(command, b'T'),
        key: key.as_deref(),
        notes_count: flag_count(command, b'N'),
        notes_filter,
        single,
        sort: flag_value(command, b'O'),
        direction,
        format: flag_value(command, b'F'),
        prefix_override: flag_value(command, b'P'),
        global_prefix: DEFAULT_PREFIX,
        sink: ListSink::Output,
    });
    if !outcome.differences.is_empty() {
        let quirks: Vec<&str> = outcome.differences.iter().map(|d| d.quirk_id()).collect();
        append_difference_log(raw_line, &quirks);
        return DispatchResult::Outside;
    }
    match outcome.result {
        Ok(output) => DispatchResult::Ok {
            lines: output.lines,
            send: None,
        },
        Err(Failure::Command(error)) => DispatchResult::Error(error.to_bytes()),
        Err(Failure::NotCovered(_)) => DispatchResult::Outside,
    }
}

fn dispatch_send_keys(raw_line: &str, command: &Command) -> DispatchResult {
    let mode = if has_flag(command, b'H') {
        SendMode::Hex
    } else if has_flag(command, b'l') {
        SendMode::Literal
    } else {
        SendMode::Named
    };
    let reset_input = if has_flag(command, b'R') {
        ResetInput::Yes
    } else {
        ResetInput::No
    };
    let owned: Vec<Cow<'_, [u8]>> = command.positionals.iter().map(value_text).collect();
    let args: Vec<&[u8]> = owned.iter().map(Cow::as_ref).collect();
    let outcome = send_keys(SendKeysRequest {
        args: &args,
        mode,
        repeat_count: flag_value(command, b'N'),
        reset_input,
        client_access: ClientAccess::ReadWrite,
        event_key: KeyCode::NONE,
        pane_modes: PaneKeyModes::standard(),
    });
    if !outcome.differences.is_empty() {
        let quirks: Vec<&str> = outcome.differences.iter().map(|d| d.quirk_id()).collect();
        append_difference_log(raw_line, &quirks);
        return DispatchResult::Outside;
    }
    match outcome.result {
        Ok(output) => DispatchResult::Ok {
            lines: Vec::new(),
            send: Some(output),
        },
        Err(Failure::Command(error)) => DispatchResult::Error(error.to_bytes()),
        Err(Failure::NotCovered(_)) => DispatchResult::Outside,
    }
}

fn dispatch_send_prefix(raw_line: &str, command: &Command) -> DispatchResult {
    let choice = if has_flag(command, b'2') {
        PrefixChoice::Secondary
    } else {
        PrefixChoice::Primary
    };
    let outcome = send_prefix(SendPrefixRequest {
        choice,
        prefix: DEFAULT_PREFIX,
        prefix2: KeyCode::NONE,
        client_access: ClientAccess::ReadWrite,
        pane_modes: PaneKeyModes::standard(),
    });
    if !outcome.differences.is_empty() {
        let quirks: Vec<&str> = outcome.differences.iter().map(|d| d.quirk_id()).collect();
        append_difference_log(raw_line, &quirks);
        return DispatchResult::Outside;
    }
    match outcome.result {
        Ok(output) => DispatchResult::Ok {
            lines: Vec::new(),
            send: Some(output),
        },
        Err(Failure::Command(error)) => DispatchResult::Error(error.to_bytes()),
        Err(Failure::NotCovered(_)) => DispatchResult::Outside,
    }
}

fn flag_count(command: &Command, flag: u8) -> u32 {
    command
        .flags
        .iter()
        .find(|entry| entry.flag == flag)
        .map_or(0, |entry| entry.count)
}

fn has_flag(command: &Command, flag: u8) -> bool {
    flag_count(command, flag) > 0
}

fn flag_value(command: &Command, flag: u8) -> Option<&[u8]> {
    command
        .flags
        .iter()
        .find(|entry| entry.flag == flag)
        .and_then(|entry| entry.values.last().map(Vec::as_slice))
}

fn value_text(value: &CommandValue) -> Cow<'_, [u8]> {
    match value {
        CommandValue::Text(bytes) => Cow::Borrowed(c_string(bytes)),
        CommandValue::Block(commands) => Cow::Owned(print_list(commands)),
    }
}

fn log_parse_fixes(raw_line: &str, fixes: ParseFixes) {
    let quirks: Vec<&str> = fixes.iter().map(ParseFix::quirk_id).collect();
    append_difference_log(raw_line, &quirks);
}

fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn join_prefix(prefix: &[u8], tail: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(prefix.len() + tail.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(tail);
    out
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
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

fn render_error(lines: &[Vec<u8>], message: &[u8]) -> String {
    let mut out = format!("error {} {}", lines.len(), encode_hex(message));
    for line in lines {
        out.push('\n');
        out.push_str(&encode_hex(line));
    }
    out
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
