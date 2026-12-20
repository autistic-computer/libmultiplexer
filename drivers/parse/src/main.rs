use std::env;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use multiplexer_lang::{
    CommandAlias, Diagnostic, EnvVisibility, ParseContext, ParseEnv, ParseFix, ParseFixes,
    ParseLimitError, UserHome, parse_arguments, parse_string, print_escaped, print_list,
    source_file,
};

struct Session {
    env: ParseEnv,
    home: Option<Vec<u8>>,
    user_homes: Vec<UserHome>,
    aliases: Vec<CommandAlias>,
    setup: Vec<String>,
}

impl Session {
    const fn new() -> Self {
        Self {
            env: ParseEnv::new(),
            home: None,
            user_homes: Vec::new(),
            aliases: Vec::new(),
            setup: Vec::new(),
        }
    }

    fn reset(&mut self) {
        self.env.clear();
        self.home = None;
        self.user_homes.clear();
        self.aliases.clear();
        self.setup.clear();
    }
}

struct LoggedIds {
    fixes: ParseFixes,
    limit: Option<ParseLimitError>,
}

impl LoggedIds {
    const EMPTY: Self = Self {
        fixes: ParseFixes::EMPTY,
        limit: None,
    };

    const fn is_empty(&self) -> bool {
        self.fixes.is_empty() && self.limit.is_none()
    }

    fn ids(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self.fixes.iter().map(ParseFix::quirk_id).collect();
        if let Some(limit) = self.limit {
            out.push(limit.quirk_id());
        }
        out
    }
}

enum Request {
    Reset,
    Hidden,
    Env(Vec<u8>, Vec<u8>),
    Home(Vec<u8>),
    UserHome(Vec<u8>, Vec<u8>),
    Alias(Vec<u8>),
    String(Vec<u8>),
    File(Vec<u8>, Vec<u8>),
    Argv(Vec<Vec<u8>>),
}

fn main() -> ExitCode {
    let mut diff_log = match open_differences_log() {
        Ok(file) => file,
        Err(error) => {
            eprintln!("differences log error: {error}");
            return ExitCode::from(1);
        }
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut session = Session::new();
    let mut line = String::new();
    let mut reply = Vec::new();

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
        let trimmed = line.trim_ascii();
        let Some(request) = decode_request(trimmed) else {
            eprintln!("bad request: {trimmed}");
            return ExitCode::from(1);
        };
        reply.clear();
        let logged = match execute(&mut session, trimmed, request, &mut reply) {
            Ok(logged) => logged,
            Err(error) => {
                eprintln!("driver error: {error}");
                return ExitCode::from(1);
            }
        };
        if !logged.is_empty()
            && let Some(file) = diff_log.as_mut()
        {
            let reply_text = String::from_utf8_lossy(&reply);
            let hidden = session.env.hidden_names();
            if let Err(error) = append_difference_log(
                file,
                trimmed,
                &session.setup,
                &reply_text,
                &hidden,
                &logged.ids(),
            ) {
                eprintln!("differences log write error: {error}");
                return ExitCode::from(1);
            }
        }
        reply.push(b'\n');
        if let Err(error) = writer.write_all(&reply).and_then(|()| writer.flush()) {
            eprintln!("stdout write error: {error}");
            return ExitCode::from(1);
        }
    }
}

fn open_differences_log() -> io::Result<Option<File>> {
    let Some(path) = env::var_os("MUX_DIFFERENCES_LOG") else {
        return Ok(None);
    };
    if path.is_empty() {
        return Ok(None);
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    Ok(Some(file))
}

fn append_difference_log(
    file: &mut File,
    request: &str,
    setup: &[String],
    reply: &str,
    hidden: &[Vec<u8>],
    quirks: &[&str],
) -> io::Result<()> {
    let mut record = String::with_capacity(request.len() + reply.len() + 128);
    record.push_str("{\"request\":\"");
    write_json_escaped(request, &mut record);
    record.push_str("\",\"setup\":[");
    for (idx, line) in setup.iter().enumerate() {
        if idx > 0 {
            record.push(',');
        }
        record.push('"');
        write_json_escaped(line, &mut record);
        record.push('"');
    }
    record.push_str("],\"reply\":\"");
    write_json_escaped(reply, &mut record);
    record.push_str("\",\"hidden\":[");
    let mut hex_buf = Vec::new();
    for (idx, name) in hidden.iter().enumerate() {
        if idx > 0 {
            record.push(',');
        }
        hex_buf.clear();
        encode_hex_into(name, &mut hex_buf);
        record.push('"');
        record.push_str(std::str::from_utf8(&hex_buf).expect("hex encoding is ascii"));
        record.push('"');
    }
    record.push_str("],\"quirks\":[");
    for (idx, quirk) in quirks.iter().enumerate() {
        if idx > 0 {
            record.push(',');
        }
        record.push('"');
        record.push_str(quirk);
        record.push('"');
    }
    record.push_str("]}\n");
    file.lock()?;
    let write_res = file
        .write_all(record.as_bytes())
        .and_then(|()| file.flush());
    let unlock_res = file.unlock();
    write_res?;
    unlock_res
}

fn write_json_escaped(input: &str, out: &mut String) {
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                const DIGITS: &[u8; 16] = b"0123456789abcdef";
                let code = c as usize;
                out.push_str("\\u00");
                out.push(char::from(DIGITS[code >> 4]));
                out.push(char::from(DIGITS[code & 0x0f]));
            }
            c => out.push(c),
        }
    }
}

fn decode_request(trimmed: &str) -> Option<Request> {
    let words: Vec<&str> = trimmed.split(' ').filter(|word| !word.is_empty()).collect();
    match words.as_slice() {
        ["reset"] => Some(Request::Reset),
        ["hidden"] => Some(Request::Hidden),
        ["env", name, value] => Some(Request::Env(decode_hex(name)?, decode_hex(value)?)),
        ["home", path] => Some(Request::Home(decode_hex(path)?)),
        ["userhome", user, path] => Some(Request::UserHome(decode_hex(user)?, decode_hex(path)?)),
        ["alias", definition] => Some(Request::Alias(decode_hex(definition)?)),
        ["string", data] => Some(Request::String(decode_hex(data)?)),
        ["file", name, data] => Some(Request::File(decode_hex(name)?, decode_hex(data)?)),
        ["argv", rest @ ..] => {
            let mut args = Vec::with_capacity(rest.len());
            for token in rest {
                args.push(decode_hex(token)?);
            }
            Some(Request::Argv(args))
        }
        _ => None,
    }
}

fn execute(
    session: &mut Session,
    raw_line: &str,
    request: Request,
    reply: &mut Vec<u8>,
) -> Result<LoggedIds, String> {
    match request {
        Request::Reset => {
            session.reset();
            reply.extend_from_slice(b"ok");
            Ok(LoggedIds::EMPTY)
        }
        Request::Hidden => {
            reply.extend_from_slice(b"ok");
            for name in session.env.hidden_names() {
                reply.push(b' ');
                encode_hex_into(&name, reply);
            }
            Ok(LoggedIds::EMPTY)
        }
        Request::Env(name, value) => {
            session
                .env
                .put(name, value, EnvVisibility::Public)
                .map_err(|error| error.to_string())?;
            session.setup.push(raw_line.to_owned());
            reply.extend_from_slice(b"ok");
            Ok(LoggedIds::EMPTY)
        }
        Request::Home(path) => {
            session.home = Some(path);
            session.setup.push(raw_line.to_owned());
            reply.extend_from_slice(b"ok");
            Ok(LoggedIds::EMPTY)
        }
        Request::UserHome(user, path) => {
            session.user_homes.push(UserHome { user, path });
            session.setup.push(raw_line.to_owned());
            reply.extend_from_slice(b"ok");
            Ok(LoggedIds::EMPTY)
        }
        Request::Alias(definition) => {
            if let Some(alias) = CommandAlias::from_definition(&definition) {
                session.aliases.push(alias);
            }
            session.setup.push(raw_line.to_owned());
            reply.extend_from_slice(b"ok");
            Ok(LoggedIds::EMPTY)
        }
        Request::String(data) => {
            let ctx = ParseContext {
                home: session.home.as_deref(),
                user_homes: &session.user_homes,
                aliases: &session.aliases,
                expand: None,
            };
            let outcome = parse_string(&ctx, &mut session.env, &data);
            write_parse_answer(&outcome.result, print_list, reply);
            let limit = outcome.result.as_ref().err().and_then(Diagnostic::limit);
            Ok(LoggedIds {
                fixes: outcome.fixes,
                limit,
            })
        }
        Request::Argv(args) => {
            let refs: Vec<&[u8]> = args.iter().map(Vec::as_slice).collect();
            let ctx = ParseContext {
                home: session.home.as_deref(),
                user_homes: &session.user_homes,
                aliases: &session.aliases,
                expand: None,
            };
            let outcome = parse_arguments(&ctx, &mut session.env, &refs);
            write_parse_answer(&outcome.result, print_escaped, reply);
            let limit = outcome.result.as_ref().err().and_then(Diagnostic::limit);
            Ok(LoggedIds {
                fixes: outcome.fixes,
                limit,
            })
        }
        Request::File(name, data) => {
            let ctx = ParseContext {
                home: session.home.as_deref(),
                user_homes: &session.user_homes,
                aliases: &session.aliases,
                expand: None,
            };
            let outcome = source_file(&ctx, &session.env, &name, &data);
            reply.extend_from_slice(b"ok ");
            encode_hex_into(&outcome.output, reply);
            Ok(LoggedIds {
                fixes: outcome.fixes,
                limit: outcome.limit,
            })
        }
    }
}

fn write_parse_answer(
    result: &Result<Vec<multiplexer_lang::Command>, multiplexer_lang::Diagnostic>,
    printer: fn(&[multiplexer_lang::Command]) -> Vec<u8>,
    reply: &mut Vec<u8>,
) {
    match result {
        Ok(commands) => {
            reply.extend_from_slice(b"ok ");
            let bytes = printer(commands);
            encode_hex_into(&bytes, reply);
        }
        Err(diagnostic) => {
            reply.extend_from_slice(b"error ");
            encode_hex_into(&diagnostic.message, reply);
        }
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
        let hi = hex_value(high)?;
        let lo = hex_value(low)?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn encode_hex_into(bytes: &[u8], out: &mut Vec<u8>) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    if bytes.is_empty() {
        out.push(b'-');
        return;
    }
    out.reserve(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)]);
        out.push(DIGITS[usize::from(byte & 0x0f)]);
    }
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
