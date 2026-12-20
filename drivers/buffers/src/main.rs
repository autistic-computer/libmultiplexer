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
use multiplexer_state::buffers::{
    AppendMode, BUFFER_BYTES_MAX, BUFFERS_MAX, BracketMode, BracketedPaste, BufferLimit,
    CommandOutcome, DeleteAfterPaste, Failure, FileReadOutcome, FileWriteOutcome, Limits,
    ListRequest, NAME_BYTES_MAX, PASTE_OUTPUT_BYTES_MAX, PaneInput, PaneState, PasteEncoding,
    PasteRequest, SaveMode, SetRequest, SortDirection, Store, TOTAL_BYTES_MAX,
};

const SET_BUFFER_TEMPLATE: ArgsTemplate = ArgsTemplate {
    flags: b"ab:t:n:w",
    lower: 0,
    upper: Some(1),
    usage: b"[-aw] [-b buffer-name] [-n new-buffer-name] [-t target-client] [data]",
};

const DELETE_BUFFER_TEMPLATE: ArgsTemplate = ArgsTemplate {
    flags: b"b:",
    lower: 0,
    upper: Some(0),
    usage: b"[-b buffer-name]",
};

const SHOW_BUFFER_TEMPLATE: ArgsTemplate = ArgsTemplate {
    flags: b"b:",
    lower: 0,
    upper: Some(0),
    usage: b"[-b buffer-name]",
};

const LIST_BUFFERS_TEMPLATE: ArgsTemplate = ArgsTemplate {
    flags: b"F:f:O:r",
    lower: 0,
    upper: Some(0),
    usage: b"[-F format] [-f filter] [-O order]",
};

const LOAD_BUFFER_TEMPLATE: ArgsTemplate = ArgsTemplate {
    flags: b"b:t:w",
    lower: 1,
    upper: Some(1),
    usage: b"[-b buffer-name] [-t target-client] path",
};

const SAVE_BUFFER_TEMPLATE: ArgsTemplate = ArgsTemplate {
    flags: b"ab:",
    lower: 1,
    upper: Some(1),
    usage: b"[-a] [-b buffer-name] path",
};

const PASTE_BUFFER_TEMPLATE: ArgsTemplate = ArgsTemplate {
    flags: b"db:prSs:t:",
    lower: 0,
    upper: Some(0),
    usage: b"[-dprS] [-s separator] [-b buffer-name] [-t target-pane]",
};

struct Session {
    store: Store,
    limit: BufferLimit,
    pane_exists: bool,
    pane_input: PaneInput,
    pane_bracketed: BracketedPaste,
    file: Result<Vec<u8>, Vec<u8>>,
    clock: u64,
}

impl Session {
    fn new() -> Self {
        let store = Store::try_new(Limits {
            buffers: BUFFERS_MAX,
            buffer_bytes: BUFFER_BYTES_MAX,
            total_bytes: TOTAL_BYTES_MAX,
            name_bytes: NAME_BYTES_MAX,
            paste_output_bytes: PASTE_OUTPUT_BYTES_MAX,
        })
        .expect("maximum buffer limits are valid");
        Self {
            store,
            limit: BufferLimit::default_limit(),
            pane_exists: true,
            pane_input: PaneInput::Enabled,
            pane_bracketed: BracketedPaste::Disabled,
            file: Ok(Vec::new()),
            clock: 1,
        }
    }

    fn pane_state(&self) -> PaneState<'static> {
        if self.pane_exists {
            PaneState::Live {
                input: self.pane_input,
                bracketed: self.pane_bracketed,
            }
        } else {
            PaneState::Missing {
                message: b"no current target",
            }
        }
    }
}

enum Request {
    Reset,
    Limit(BufferLimit),
    Pane {
        exists: bool,
        input: PaneInput,
        bracketed: BracketedPaste,
    },
    File(Result<Vec<u8>, Vec<u8>>),
    Run(Vec<Vec<u8>>),
}

enum Parsed {
    Buffer(LocalCommand),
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

    fn first_positional(&self) -> Option<&[u8]> {
        self.positionals.first().map(Vec::as_slice)
    }
}

enum StepOutput {
    Reply {
        lines: Vec<Vec<u8>>,
        pane: Vec<u8>,
        error: Option<Vec<u8>>,
    },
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

fn step(session: &mut Session, raw_line: &str) -> String {
    let Some(request) = decode_request(raw_line) else {
        return String::from("bad");
    };
    match request {
        Request::Reset => {
            *session = Session::new();
            String::from("ok")
        }
        Request::Limit(limit) => {
            session.limit = limit;
            String::from("ok")
        }
        Request::Pane {
            exists,
            input,
            bracketed,
        } => {
            session.pane_exists = exists;
            session.pane_input = input;
            session.pane_bracketed = bracketed;
            String::from("ok")
        }
        Request::File(file) => {
            session.file = file;
            String::from("ok")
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
        ["limit", token] => {
            let value = parse_decimal(token)?;
            let limit = BufferLimit::try_new(value).ok()?;
            Some(Request::Limit(limit))
        }
        ["pane", exists_tok, input_tok, bracketed_tok] => {
            let exists = parse_bit(exists_tok)?;
            let input = if parse_bit(input_tok)? {
                PaneInput::Disabled
            } else {
                PaneInput::Enabled
            };
            let bracketed = if parse_bit(bracketed_tok)? {
                BracketedPaste::Enabled
            } else {
                BracketedPaste::Disabled
            };
            Some(Request::Pane {
                exists,
                input,
                bracketed,
            })
        }
        ["file", token] => Some(Request::File(Ok(decode_hex(token)?))),
        ["file-error", token] => Some(Request::File(Err(decode_hex(token)?))),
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

fn run_arguments(session: &mut Session, raw_line: &str, argv: &[Vec<u8>]) -> String {
    let groups = split_arguments(argv);
    if groups.is_empty() {
        return render_reply(&[], &[], None);
    }
    let mut parsed_commands = Vec::with_capacity(groups.len());
    for group in &groups {
        match parse_one_command(group) {
            Ok(cmd) => parsed_commands.push(cmd),
            Err(message) => return render_reply(&[], &[], Some(&message)),
        }
    }
    if parsed_commands.len() > 1 {
        return String::from("outside");
    }
    let Some(Parsed::Buffer(command)) = parsed_commands.pop() else {
        return String::from("outside");
    };
    if is_unsupported(&command) {
        return String::from("outside");
    }
    match dispatch_command(session, raw_line, &command) {
        StepOutput::Outside => String::from("outside"),
        StepOutput::Reply { lines, pane, error } => {
            session.clock = session.clock.saturating_add(1);
            render_reply(&lines, &pane, error.as_deref())
        }
    }
}

fn is_unsupported(command: &LocalCommand) -> bool {
    match command.kind {
        CommandKind::ListBuffers => command.has_flag(b'F') || command.has_flag(b'f'),
        CommandKind::SetBuffer => command.has_flag(b'w'),
        CommandKind::LoadBuffer => {
            command.has_flag(b'w')
                || command
                    .first_positional()
                    .is_some_and(|path| path.contains(&b'#'))
        }
        CommandKind::SaveBuffer => command
            .first_positional()
            .is_some_and(|path| path.contains(&b'#')),
        _ => false,
    }
}

fn dispatch_command(session: &mut Session, raw_line: &str, command: &LocalCommand) -> StepOutput {
    let name = command.flag_value(b'b');
    match command.kind {
        CommandKind::SetBuffer => dispatch_set(session, raw_line, command, name),
        CommandKind::DeleteBuffer => match session.store.delete_buffer(name) {
            Ok(_) => ok_empty(),
            Err(error) => err_reply(error.to_bytes()),
        },
        CommandKind::ShowBuffer => match session.store.show_buffer(name) {
            Ok(data) => StepOutput::Reply {
                lines: vec![data.to_vec()],
                pane: Vec::new(),
                error: None,
            },
            Err(error) => err_reply(error.to_bytes()),
        },
        CommandKind::ListBuffers => dispatch_list(session, command),
        CommandKind::LoadBuffer => dispatch_load(session, raw_line, command, name),
        CommandKind::SaveBuffer => dispatch_save(session, command, name),
        CommandKind::PasteBuffer => dispatch_paste(session, raw_line, command, name),
        _ => StepOutput::Outside,
    }
}

fn dispatch_set(
    session: &mut Session,
    raw_line: &str,
    command: &LocalCommand,
    name: Option<&[u8]>,
) -> StepOutput {
    let append = if command.has_flag(b'a') {
        AppendMode::Append
    } else {
        AppendMode::Replace
    };
    let outcome = session.store.set_buffer(
        session.limit,
        session.clock,
        SetRequest {
            name,
            rename: command.flag_value(b'n'),
            data: command.first_positional(),
            append,
        },
    );
    finish_outcome(raw_line, outcome, |_| ok_empty())
}

fn dispatch_list(session: &Session, command: &LocalCommand) -> StepOutput {
    let direction = if command.has_flag(b'r') {
        SortDirection::Reverse
    } else {
        SortDirection::Forward
    };
    match session.store.list_buffers(ListRequest {
        sort: command.flag_value(b'O'),
        direction,
    }) {
        Ok(lines) => StepOutput::Reply {
            lines,
            pane: Vec::new(),
            error: None,
        },
        Err(error) => err_reply(error.to_bytes()),
    }
}

fn dispatch_load(
    session: &mut Session,
    raw_line: &str,
    command: &LocalCommand,
    name: Option<&[u8]>,
) -> StepOutput {
    let path = command.first_positional().unwrap_or(b"");
    let request = session.store.prepare_load(path);
    let outcome = match &session.file {
        Ok(bytes) => FileReadOutcome::Ok { data: bytes },
        Err(reason) => FileReadOutcome::Err {
            reason,
            path: &request.path,
        },
    };
    let outcome = session
        .store
        .finish_load(session.limit, session.clock, name, outcome);
    finish_outcome(raw_line, outcome, |_| ok_empty())
}

fn dispatch_save(session: &Session, command: &LocalCommand, name: Option<&[u8]>) -> StepOutput {
    let path = command.first_positional().unwrap_or(b"");
    let mode = if command.has_flag(b'a') {
        SaveMode::Append
    } else {
        SaveMode::Truncate
    };
    let request = match session.store.prepare_save(name, path, mode) {
        Ok(req) => req,
        Err(error) => return err_reply(error.to_bytes()),
    };
    match Store::finish_save(&request, FileWriteOutcome::Ok) {
        Ok(Some(bytes)) => StepOutput::Reply {
            lines: vec![bytes],
            pane: Vec::new(),
            error: None,
        },
        Ok(None) => ok_empty(),
        Err(error) => err_reply(error.to_bytes()),
    }
}

fn dispatch_paste(
    session: &mut Session,
    raw_line: &str,
    command: &LocalCommand,
    name: Option<&[u8]>,
) -> StepOutput {
    let separator = command
        .flag_value(b's')
        .unwrap_or_else(|| if command.has_flag(b'r') { b"\n" } else { b"\r" });
    let delete = if command.has_flag(b'd') {
        DeleteAfterPaste::Delete
    } else {
        DeleteAfterPaste::Keep
    };
    let encoding = if command.has_flag(b'S') {
        PasteEncoding::Raw
    } else {
        PasteEncoding::Safe
    };
    let bracket = if command.has_flag(b'p') {
        BracketMode::Bracketed
    } else {
        BracketMode::Plain
    };
    let pane = session.pane_state();
    let outcome = session.store.paste_buffer(PasteRequest {
        name,
        delete,
        encoding,
        bracket,
        separator,
        pane,
    });
    finish_outcome(raw_line, outcome, |reply| StepOutput::Reply {
        lines: Vec::new(),
        pane: reply.pane_bytes,
        error: None,
    })
}

fn finish_outcome<T>(
    raw_line: &str,
    outcome: CommandOutcome<T>,
    on_ok: impl FnOnce(T) -> StepOutput,
) -> StepOutput {
    if let Some(diff) = outcome.difference {
        append_difference_log(raw_line, &[diff.quirk_id()]);
        return StepOutput::Outside;
    }
    match outcome.result {
        Ok(value) => on_ok(value),
        Err(Failure::Command(error)) => err_reply(error.to_bytes()),
        Err(Failure::Fault(_)) => StepOutput::Outside,
        Err(Failure::Limit(error)) => err_reply(error.to_string().into_bytes()),
    }
}

fn ok_empty() -> StepOutput {
    StepOutput::Reply {
        lines: Vec::new(),
        pane: Vec::new(),
        error: None,
    }
}

fn err_reply(message: Vec<u8>) -> StepOutput {
    StepOutput::Reply {
        lines: Vec::new(),
        pane: Vec::new(),
        error: Some(message),
    }
}

fn parse_one_command(words: &[Vec<u8>]) -> Result<Parsed, Vec<u8>> {
    let refs: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
    match parse_command(&refs) {
        Err(error) => Err(error.into_bytes()),
        Ok(ParseOutcome::Parsed(parsed)) => {
            if local_template(parsed.kind()).is_some() {
                Ok(Parsed::Buffer(LocalCommand::from_lang(parsed)))
            } else {
                Ok(Parsed::Other)
            }
        }
        Ok(ParseOutcome::NotBuilt { kind, name }) => {
            let Some(template) = local_template(kind) else {
                return Ok(Parsed::Other);
            };
            let command = parse_local(kind, name, template, &refs[1..])?;
            Ok(Parsed::Buffer(command))
        }
    }
}

fn local_template(kind: CommandKind) -> Option<ArgsTemplate> {
    match kind {
        CommandKind::SetBuffer => Some(SET_BUFFER_TEMPLATE),
        CommandKind::DeleteBuffer => Some(DELETE_BUFFER_TEMPLATE),
        CommandKind::ShowBuffer => Some(SHOW_BUFFER_TEMPLATE),
        CommandKind::ListBuffers => Some(LIST_BUFFERS_TEMPLATE),
        CommandKind::LoadBuffer => Some(LOAD_BUFFER_TEMPLATE),
        CommandKind::SaveBuffer => Some(SAVE_BUFFER_TEMPLATE),
        CommandKind::PasteBuffer => Some(PASTE_BUFFER_TEMPLATE),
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

fn parse_bit(token: &str) -> Option<bool> {
    match token {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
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

fn render_reply(lines: &[Vec<u8>], pane: &[u8], error: Option<&[u8]>) -> String {
    let mut out = match error {
        None => format!("ok {}", lines.len()),
        Some(message) => format!("error {} {}", lines.len(), encode_hex(message)),
    };
    for line in lines {
        out.push('\n');
        out.push_str(&encode_hex(line));
    }
    out.push_str("\npane ");
    out.push_str(&encode_hex(pane));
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
