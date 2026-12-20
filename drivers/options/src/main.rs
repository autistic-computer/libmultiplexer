use std::env;
use std::fs::OpenOptions;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use multiplexer_lang::{
    ARGUMENTS_MAX, COMMAND_BYTES_MAX, COMMANDS_MAX, EnvVisibility, ParseContext, ParseEnv,
    ParseFix, TOTAL_BYTES_MAX, parse_arguments,
};
use multiplexer_options::{
    CommandOutcome, CommandResult, Fix, LimitError, OptionStore, OptionsHost, PaneId, SessionId,
    Startup, Target, VALUE_BYTES_MAX, WindowId, execute,
};

struct DriverHost {
    shells: Vec<Vec<u8>>,
    env: ParseEnv,
}

impl DriverHost {
    fn new() -> Self {
        Self {
            shells: Vec::new(),
            env: ParseEnv::new(),
        }
    }
}

impl OptionsHost for DriverHost {
    fn shell_valid(&self, path: &[u8]) -> bool {
        self.shells.iter().any(|candidate| candidate == path)
    }

    fn parse_env_mut(&mut self) -> &mut ParseEnv {
        &mut self.env
    }
}

struct Session {
    host: DriverHost,
    store: OptionStore,
    diff_log: Option<PathBuf>,
}

impl Session {
    fn new(diff_log: Option<PathBuf>) -> Self {
        Self {
            host: DriverHost::new(),
            store: OptionStore::try_new(&Startup {
                shell: b"/bin/sh".to_vec(),
                editor: None,
            })
            .expect("default startup shell fits within option limits"),
            diff_log,
        }
    }

    fn handle_line(&mut self, raw_line: &str) -> String {
        let trimmed = raw_line.trim_ascii();
        let words: Vec<&str> = trimmed.split(' ').filter(|word| !word.is_empty()).collect();
        match words.as_slice() {
            ["reset", shell_hex, editor_tok] => self.handle_reset(trimmed, shell_hex, editor_tok),
            ["env", name_hex, value_hex] => self.handle_env(name_hex, value_hex),
            ["shell", path_hex] => self.handle_shell(path_hex),
            ["session", sid] => self.handle_session(trimmed, sid),
            ["window", wid] => self.handle_window(trimmed, wid),
            ["pane", pid, wid] => self.handle_pane(trimmed, pid, wid),
            ["run", sid, wid, pid, args @ ..] => self.handle_run(trimmed, sid, wid, pid, args),
            _ => "bad".to_owned(),
        }
    }

    fn handle_reset(&mut self, raw_request: &str, shell_hex: &str, editor_tok: &str) -> String {
        let Some(shell_len) = decoded_hex_len(shell_hex) else {
            return "bad".to_owned();
        };
        let editor_len = if editor_tok == "none" {
            None
        } else {
            let Some(len) = decoded_hex_len(editor_tok) else {
                return "bad".to_owned();
            };
            Some(len)
        };
        if shell_len > VALUE_BYTES_MAX as usize {
            let limit = LimitError::ValueTooLong {
                len: u64::try_from(shell_len).unwrap_or(u64::MAX),
                max: VALUE_BYTES_MAX,
            };
            self.log_quirk_ids(raw_request, &[limit.quirk_id()]);
            return "bad".to_owned();
        }
        if let Some(len) = editor_len
            && len > VALUE_BYTES_MAX as usize
        {
            let limit = LimitError::ValueTooLong {
                len: u64::try_from(len).unwrap_or(u64::MAX),
                max: VALUE_BYTES_MAX,
            };
            self.log_quirk_ids(raw_request, &[limit.quirk_id()]);
            return "bad".to_owned();
        }
        let Some(shell) = decode_hex(shell_hex) else {
            return "bad".to_owned();
        };
        let editor = if editor_tok == "none" {
            None
        } else {
            let Some(bytes) = decode_hex(editor_tok) else {
                return "bad".to_owned();
            };
            Some(bytes)
        };
        match OptionStore::try_new(&Startup { shell, editor }) {
            Ok(store) => {
                self.host = DriverHost::new();
                self.store = store;
                "ok".to_owned()
            }
            Err(limit) => {
                self.log_quirk_ids(raw_request, &[limit.quirk_id()]);
                "bad".to_owned()
            }
        }
    }

    fn handle_env(&mut self, name_hex: &str, value_hex: &str) -> String {
        let (Some(name), Some(value)) = (decode_hex(name_hex), decode_hex(value_hex)) else {
            return "bad".to_owned();
        };
        if self
            .host
            .env
            .put(name, value, EnvVisibility::Public)
            .is_err()
        {
            return "bad".to_owned();
        }
        "ok".to_owned()
    }

    fn handle_shell(&mut self, path_hex: &str) -> String {
        let Some(path) = decode_hex(path_hex) else {
            return "bad".to_owned();
        };
        self.host.shells.push(path);
        "ok".to_owned()
    }

    fn handle_session(&mut self, raw_request: &str, sid: &str) -> String {
        let Ok(id) = sid.parse::<u32>() else {
            return "bad".to_owned();
        };
        if let Err(limit) = self.store.add_session(SessionId(id)) {
            self.log_quirk_ids(raw_request, &[limit.quirk_id()]);
            return "bad".to_owned();
        }
        "ok".to_owned()
    }

    fn handle_window(&mut self, raw_request: &str, wid: &str) -> String {
        let Ok(id) = wid.parse::<u32>() else {
            return "bad".to_owned();
        };
        if let Err(limit) = self.store.add_window(WindowId(id)) {
            self.log_quirk_ids(raw_request, &[limit.quirk_id()]);
            return "bad".to_owned();
        }
        "ok".to_owned()
    }

    fn handle_pane(&mut self, raw_request: &str, pid: &str, wid: &str) -> String {
        let (Ok(pane_id), Ok(window_id)) = (pid.parse::<u32>(), wid.parse::<u32>()) else {
            return "bad".to_owned();
        };
        if let Err(limit) = self.store.add_pane(PaneId(pane_id), WindowId(window_id)) {
            self.log_quirk_ids(raw_request, &[limit.quirk_id()]);
            return "bad".to_owned();
        }
        "ok".to_owned()
    }

    fn handle_run(
        &mut self,
        raw_request: &str,
        sid: &str,
        wid: &str,
        pid: &str,
        arg_tokens: &[&str],
    ) -> String {
        let (Ok(session), Ok(window), Ok(pane)) = (
            parse_opt_id(sid, SessionId),
            parse_opt_id(wid, WindowId),
            parse_opt_id(pid, PaneId),
        ) else {
            return "bad".to_owned();
        };
        match check_arg_tokens_budget(arg_tokens) {
            Ok(()) => {}
            Err(BudgetError::BadHex) => return "bad".to_owned(),
            Err(BudgetError::Limit(message)) => return render_error(&[], &message),
        }
        let mut argv = Vec::with_capacity(arg_tokens.len());
        for token in arg_tokens {
            let Some(bytes) = decode_hex(token) else {
                return "bad".to_owned();
            };
            argv.push(bytes);
        }
        let target = Target {
            session,
            window,
            pane,
        };
        self.run_argv(raw_request, target, &argv)
    }

    fn run_argv(&mut self, raw_request: &str, target: Target, argv: &[Vec<u8>]) -> String {
        let aliases = self.store.parsed_command_aliases();
        let ctx = ParseContext {
            aliases: &aliases,
            ..ParseContext::empty()
        };
        let refs: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
        let parsed = parse_arguments(&ctx, self.host.parse_env_mut(), &refs);
        if !parsed.fixes.is_empty() {
            let ids: Vec<&str> = parsed.fixes.iter().map(ParseFix::quirk_id).collect();
            self.log_quirk_ids(raw_request, &ids);
            return "outside".to_owned();
        }
        let commands = match parsed.result {
            Ok(list) => list,
            Err(diagnostic) => return render_error(&[], &diagnostic.message),
        };
        let mut lines = Vec::new();
        for command in &commands {
            let outcome = execute(&mut self.store, command, target, &mut self.host);
            if !outcome.fixes.is_empty() {
                let ids: Vec<&str> = outcome.fixes.iter().map(|fix| fix.quirk_id()).collect();
                self.log_quirk_ids(raw_request, &ids);
                if outcome
                    .fixes
                    .iter()
                    .any(|&fix| fix != Fix::MalformedKeyUninit)
                {
                    return "outside".to_owned();
                }
            }
            match outcome {
                CommandOutcome {
                    result: CommandResult::Ok { lines: cmd_lines },
                    ..
                } => lines.extend(cmd_lines),
                CommandOutcome {
                    result: CommandResult::Error { message },
                    ..
                } => return render_error(&lines, &message),
                CommandOutcome {
                    result: CommandResult::NotCovered(_),
                    ..
                } => return "outside".to_owned(),
            }
        }
        render_ok(&lines)
    }

    fn log_quirk_ids(&self, raw_request: &str, ids: &[&str]) {
        let Some(path) = &self.diff_log else {
            return;
        };
        let mut line = String::from("{\"request\":\"");
        push_json_escaped(&mut line, raw_request);
        line.push_str("\",\"quirks\":[");
        for (index, id) in ids.iter().enumerate() {
            if index > 0 {
                line.push(',');
            }
            line.push('"');
            line.push_str(id);
            line.push('"');
        }
        line.push_str("]}\n");
        match OpenOptions::new().create(true).append(true).open(path) {
            Ok(mut file) => {
                if let Err(error) = file.lock() {
                    eprintln!("differences log lock error: {error}");
                    return;
                }
                let write_res = file.write_all(line.as_bytes()).and_then(|()| file.flush());
                let unlock_res = file.unlock();
                if let Err(error) = write_res {
                    eprintln!("differences log write error: {error}");
                }
                if let Err(error) = unlock_res {
                    eprintln!("differences log unlock error: {error}");
                }
            }
            Err(error) => {
                eprintln!("differences log open error: {error}");
            }
        }
    }
}

enum BudgetError {
    BadHex,
    Limit(Vec<u8>),
}

fn check_arg_tokens_budget(arg_tokens: &[&str]) -> Result<(), BudgetError> {
    for token in arg_tokens {
        if decoded_hex_len(token).is_none() {
            return Err(BudgetError::BadHex);
        }
    }
    let mut commands: u32 = 0;
    let mut current_args: usize = 0;
    let mut cmd_bytes: u32 = 0;
    let mut total_bytes: u32 = 0;
    for token in arg_tokens {
        let (ends, piece_len) = token_argument_end_len(token);
        if let Some(raw_len) = piece_len {
            if current_args >= ARGUMENTS_MAX {
                return Err(BudgetError::Limit(
                    format!("too many arguments (max {ARGUMENTS_MAX})").into_bytes(),
                ));
            }
            let Ok(len) = u32::try_from(raw_len) else {
                return Err(BudgetError::Limit(b"command is too long".to_vec()));
            };
            let Some(next_cmd) = cmd_bytes.checked_add(len) else {
                return Err(BudgetError::Limit(b"command is too long".to_vec()));
            };
            if next_cmd > COMMAND_BYTES_MAX {
                return Err(BudgetError::Limit(b"command is too long".to_vec()));
            }
            let Some(next_total) = total_bytes.checked_add(len) else {
                return Err(BudgetError::Limit(b"input exceeds byte limit".to_vec()));
            };
            if next_total > TOTAL_BYTES_MAX {
                return Err(BudgetError::Limit(b"input exceeds byte limit".to_vec()));
            }
            current_args += 1;
            cmd_bytes = next_cmd;
            total_bytes = next_total;
        }
        if ends {
            if commands >= COMMANDS_MAX {
                return Err(BudgetError::Limit(b"too many commands".to_vec()));
            }
            commands += 1;
            current_args = 0;
            cmd_bytes = 0;
        }
    }
    if current_args > 0 && commands >= COMMANDS_MAX {
        return Err(BudgetError::Limit(b"too many commands".to_vec()));
    }
    Ok(())
}

fn token_argument_end_len(token: &str) -> (bool, Option<usize>) {
    if token == "-" {
        return (false, Some(0));
    }
    if token == "3b" {
        return (true, None);
    }
    let len = token.len() / 2;
    if token.len() >= 4 && token.ends_with("5c3b") {
        return (false, Some(len - 1));
    }
    if token.len() >= 2 && token.ends_with("3b") {
        return (true, Some(len - 1));
    }
    (false, Some(len))
}

fn decoded_hex_len(token: &str) -> Option<usize> {
    if token == "-" {
        return Some(0);
    }
    let bytes = token.as_bytes();
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    for &[high, low] in pairs {
        let _ = hex_value(high)?;
        let _ = hex_value(low)?;
    }
    Some(pairs.len())
}

fn render_ok(lines: &[Vec<u8>]) -> String {
    let mut out = format!("ok {}", lines.len());
    for line in lines {
        out.push('\n');
        encode_hex_into(line, &mut out);
    }
    out
}

fn render_error(lines: &[Vec<u8>], error: &[u8]) -> String {
    let mut out = format!("error {} ", lines.len());
    encode_hex_into(error, &mut out);
    for line in lines {
        out.push('\n');
        encode_hex_into(line, &mut out);
    }
    out
}

fn parse_opt_id<T>(token: &str, wrap: fn(u32) -> T) -> Result<Option<T>, ()> {
    if token == "-" {
        Ok(None)
    } else {
        token
            .parse::<u32>()
            .map(|id| Some(wrap(id)))
            .map_err(|_| ())
    }
}

fn decode_hex(token: &str) -> Option<Vec<u8>> {
    if token == "-" {
        return Some(Vec::new());
    }
    let bytes = token.as_bytes();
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

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn encode_hex_into(bytes: &[u8], out: &mut String) {
    if bytes.is_empty() {
        out.push('-');
        return;
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.reserve(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[(byte >> 4) as usize]));
        out.push(char::from(HEX[(byte & 0x0f) as usize]));
    }
}

fn push_json_escaped(out: &mut String, text: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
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
}

fn main() -> ExitCode {
    let diff_log = env::var_os("MUX_DIFFERENCES_LOG")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let mut session = Session::new(diff_log);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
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
        let reply = session.handle_line(&line);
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process;

    use super::*;

    fn hex(bytes: &[u8]) -> String {
        let mut out = String::new();
        encode_hex_into(bytes, &mut out);
        out
    }

    #[test]
    fn handles_protocol_and_logs_fixes() {
        let log_path = env::temp_dir().join(format!("options-driver-test-{}.jsonl", process::id()));
        let _ = fs::remove_file(&log_path);
        let mut session = Session::new(Some(log_path.clone()));

        assert_eq!(
            session.handle_line(&format!("reset {} none", hex(b"/bin/sh"))),
            "ok"
        );
        assert_eq!(session.handle_line("session 0"), "ok");
        assert_eq!(session.handle_line("window 0"), "ok");
        assert_eq!(session.handle_line("pane 0 0"), "ok");
        assert_eq!(session.handle_line("bogus"), "bad");

        let set_escaped = format!(
            "run 0 0 0 {} {} {} {}",
            hex(b"set-option"),
            hex(b"-g"),
            hex(b"@k"),
            hex(b"a\\;")
        );
        assert_eq!(session.handle_line(&set_escaped), "ok 0");

        let show_escaped = format!(
            "run 0 0 0 {} {} {} {}",
            hex(b"show-options"),
            hex(b"-gv"),
            hex(b"@k"),
            hex(b";")
        );
        assert_eq!(
            session.handle_line(&show_escaped),
            format!("ok 1\n{}", hex(b"a;"))
        );

        let fix_req = format!(
            "run 0 0 0 {} {} {} {} {}",
            hex(b"set-option"),
            hex(b"-t"),
            hex(b"$0"),
            hex(b"status-left-style"),
            hex(b"notastyle")
        );
        assert_eq!(session.handle_line(&fix_req), "outside");

        let logged = fs::read_to_string(&log_path).unwrap();
        let _ = fs::remove_file(&log_path);
        let expected =
            format!("{{\"request\":\"{fix_req}\",\"quirks\":[\"options.failed-string-local\"]}}\n");
        assert_eq!(logged, expected);
    }

    #[test]
    fn expands_aliases_parses_commands_and_logs_limits() {
        let log_path =
            env::temp_dir().join(format!("options-driver-alias-test-{}.jsonl", process::id()));
        let _ = fs::remove_file(&log_path);
        let mut session = Session::new(Some(log_path.clone()));

        assert_eq!(
            session.handle_line(&format!("reset {} none", hex(b"/bin/sh"))),
            "ok"
        );
        assert_eq!(
            session.handle_line(&format!("env {} {}", hex(b"GREET"), hex(b"hi"))),
            "ok"
        );
        assert_eq!(session.handle_line("session 0"), "ok");
        assert_eq!(session.handle_line("window 0"), "ok");
        assert_eq!(session.handle_line("pane 0 0"), "ok");

        let set_alias = format!(
            "run 0 0 0 {} {} {} {}",
            hex(b"set-option"),
            hex(b"-s"),
            hex(b"command-alias[99]"),
            hex(b"so=set-option")
        );
        assert_eq!(session.handle_line(&set_alias), "ok 0");

        let use_alias = format!(
            "run 0 0 0 {} {} {} {}",
            hex(b"so"),
            hex(b"-g"),
            hex(b"status"),
            hex(b"3")
        );
        assert_eq!(session.handle_line(&use_alias), "ok 0");

        let show_status = format!(
            "run 0 0 0 {} {} {}",
            hex(b"show-options"),
            hex(b"-gv"),
            hex(b"status")
        );
        assert_eq!(
            session.handle_line(&show_status),
            format!("ok 1\n{}", hex(b"3"))
        );

        let set_cmd = format!(
            "run 0 0 0 {} {} {} {}",
            hex(b"set-option"),
            hex(b"-s"),
            hex(b"default-client-command"),
            hex(b"display-message $GREET")
        );
        assert_eq!(session.handle_line(&set_cmd), "ok 0");

        let show_cmd = format!(
            "run 0 0 0 {} {} {}",
            hex(b"show-options"),
            hex(b"-sv"),
            hex(b"default-client-command")
        );
        assert_eq!(
            session.handle_line(&show_cmd),
            format!("ok 1\n{}", hex(b"display-message hi"))
        );

        let long_name = [b"@".as_slice(), &vec![b'a'; 1_024]].concat();
        let limit_req = format!(
            "run 0 0 0 {} {} {} {}",
            hex(b"set-option"),
            hex(b"-g"),
            hex(&long_name),
            hex(b"ok")
        );
        assert_eq!(session.handle_line(&limit_req), "outside");

        let huge_hex = "61".repeat(COMMAND_BYTES_MAX as usize + 1);
        let oversize_req = format!(
            "run 0 0 0 {} {} {} {huge_hex}",
            hex(b"set-option"),
            hex(b"-g"),
            hex(b"@v")
        );
        assert_eq!(
            session.handle_line(&oversize_req),
            format!("error 0 {}", hex(b"command is too long"))
        );

        let bad_key_req = format!(
            "run 0 0 0 {} {} {}",
            hex(b"show-options"),
            hex(b"-s"),
            hex(b"user-keys[]")
        );
        assert_eq!(
            session.handle_line(&bad_key_req),
            format!("error 0 {}", hex(b"invalid option: user-keys[]"))
        );

        let logged = fs::read_to_string(&log_path).unwrap();
        let _ = fs::remove_file(&log_path);
        let expected = format!(
            "{{\"request\":\"{limit_req}\",\"quirks\":[\"limit.options.name-bytes\"]}}\n\
             {{\"request\":\"{bad_key_req}\",\"quirks\":[\"options.malformed-key-uninit\"]}}\n"
        );
        assert_eq!(logged, expected);
    }
}
