mod engine_mode;

use std::env;
use std::fs::OpenOptions;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use multiplexer_modes::prompt::{
    CommandPromptSequence, ConfirmOutcome, ConfirmPrompt, DEFAULT_HISTORY_LIMIT,
    DEFAULT_WORD_SEPARATORS, DefaultConfirm, KeyMode, PromptError, PromptFlags, PromptHistory,
    PromptSplit, PromptType, SequenceOutcome, build_prompt_steps, parse_key,
};
use multiplexer_text::key::KeyCode;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaseKind {
    Prompt,
    Confirm,
}

pub(crate) struct Case {
    pub(crate) kind: CaseKind,
    pub(crate) key_mode: KeyMode,
    pub(crate) prompt_type: PromptType,
    pub(crate) flags: PromptFlags,
    pub(crate) split: PromptSplit,
    pub(crate) prompts: Option<Vec<u8>>,
    pub(crate) initial: Option<Vec<u8>>,
    pub(crate) template: Option<Vec<u8>>,
    pub(crate) word_separators: Vec<u8>,
    pub(crate) paste_top: Option<Vec<u8>>,
    pub(crate) confirm_key: Option<Vec<u8>>,
    pub(crate) default_confirm: DefaultConfirm,
    pub(crate) history_limit: u32,
    pub(crate) history: Vec<(PromptType, Vec<u8>)>,
    pub(crate) completions: Vec<Vec<u8>>,
    pub(crate) later_completions: Vec<Vec<u8>>,
    pub(crate) keys: Vec<KeyCode>,
}

impl Case {
    fn new() -> Self {
        Self {
            kind: CaseKind::Prompt,
            key_mode: KeyMode::Emacs,
            prompt_type: PromptType::Command,
            flags: PromptFlags::EMPTY,
            split: PromptSplit::Comma,
            prompts: None,
            initial: None,
            template: None,
            word_separators: DEFAULT_WORD_SEPARATORS.to_vec(),
            paste_top: None,
            confirm_key: None,
            default_confirm: DefaultConfirm::No,
            history_limit: DEFAULT_HISTORY_LIMIT,
            history: Vec::new(),
            completions: Vec::new(),
            later_completions: Vec::new(),
            keys: Vec::new(),
        }
    }
}

fn main() -> ExitCode {
    let engine_mode = env::args().skip(1).any(|arg| arg == "--engine");
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();

    let case = match read_case(&mut reader) {
        Ok(case) => case,
        Err(message) => {
            eprintln!("bad input: {message}");
            return ExitCode::from(2);
        }
    };

    let output = if engine_mode {
        match engine_mode::run_engine_case(&case) {
            Ok(line) => line,
            Err(message) => {
                eprintln!("run error: {message}");
                return ExitCode::from(1);
            }
        }
    } else {
        match run_case(&case) {
            Ok(line) => line,
            Err(message) => {
                eprintln!("run error: {message}");
                return ExitCode::from(1);
            }
        }
    };

    if let Err(error) = writeln!(writer, "{output}") {
        eprintln!("stdout write error: {error}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn read_case(reader: &mut impl BufRead) -> Result<Case, String> {
    let mut case = Case::new();
    let mut line = String::new();
    let mut line_no = 0usize;

    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|error| format!("read error: {error}"))?;
        if read == 0 {
            break;
        }
        line_no += 1;
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (field, value) = match trimmed.split_once(' ') {
            Some((field, value)) => (field, value),
            None => (trimmed, ""),
        };
        apply_field(&mut case, field, value)
            .map_err(|message| format!("line {line_no}: {message}"))?;
    }
    Ok(case)
}

fn apply_field(case: &mut Case, field: &str, value: &str) -> Result<(), String> {
    match field {
        "kind" => {
            case.kind = match value {
                "prompt" => CaseKind::Prompt,
                "confirm" => CaseKind::Confirm,
                _ => return Err(format!("unknown kind: {value}")),
            };
        }
        "mode" => {
            case.key_mode = match value {
                "emacs" => KeyMode::Emacs,
                "vi" => KeyMode::Vi,
                _ => return Err(format!("unknown mode: {value}")),
            };
        }
        "type" => {
            case.prompt_type = PromptType::parse(value.as_bytes())
                .ok_or_else(|| format!("unknown prompt type: {value}"))?;
        }
        "flags" => parse_flags(value, &mut case.flags, &mut case.split)?,
        "prompts_hex" => case.prompts = Some(decode_hex(value)?),
        "initial_hex" => case.initial = Some(decode_hex(value)?),
        "template_hex" => case.template = Some(decode_hex(value)?),
        "word_separators_hex" => case.word_separators = decode_hex(value)?,
        "paste_hex" => case.paste_top = Some(decode_hex(value)?),
        "confirm_key_hex" => case.confirm_key = Some(decode_hex(value)?),
        "default_yes" => {
            case.default_confirm = match value {
                "0" => DefaultConfirm::No,
                "1" => DefaultConfirm::Yes,
                _ => return Err(format!("invalid default_yes: {value}")),
            };
        }
        "history_limit" => {
            case.history_limit = value
                .parse::<u32>()
                .map_err(|_| format!("invalid history_limit: {value}"))?;
        }
        "history" => {
            let (kind_str, hex_str) = value
                .split_once(' ')
                .ok_or_else(|| format!("invalid history entry: {value}"))?;
            let prompt_type = PromptType::parse(kind_str.as_bytes())
                .ok_or_else(|| format!("unknown history type: {kind_str}"))?;
            case.history.push((prompt_type, decode_hex(hex_str)?));
        }
        "complete_hex" => case.completions.push(decode_hex(value)?),
        "complete_later_hex" => case.later_completions.push(decode_hex(value)?),
        "key" => {
            let key = parse_key(value.as_bytes()).ok_or_else(|| format!("unknown key: {value}"))?;
            case.keys.push(key);
        }
        "key_hex" => {
            let raw = decode_hex(value)?;
            let key = parse_key(&raw).ok_or_else(|| format!("unknown key_hex: {value}"))?;
            case.keys.push(key);
        }
        _ => return Err(format!("unknown field: {field}")),
    }
    Ok(())
}

fn parse_flags(
    value: &str,
    flags: &mut PromptFlags,
    split: &mut PromptSplit,
) -> Result<(), String> {
    if value.is_empty() {
        return Ok(());
    }
    for token in value.split(',') {
        match token {
            "" => {}
            "single" | "1" => flags.insert(PromptFlags::SINGLE),
            "numeric" | "N" => flags.insert(PromptFlags::NUMERIC),
            "incremental" | "i" => flags.insert(PromptFlags::INCREMENTAL),
            "key" | "k" => flags.insert(PromptFlags::KEY),
            "bspace_exit" | "e" => flags.insert(PromptFlags::BSPACE_EXIT),
            "noformat" => flags.insert(PromptFlags::NOFORMAT),
            "edit_arrows" => flags.insert(PromptFlags::EDIT_ARROWS),
            "literal" | "l" => *split = PromptSplit::Literal,
            _ => return Err(format!("unknown flag: {token}")),
        }
    }
    Ok(())
}

fn run_case(case: &Case) -> Result<String, String> {
    match case.kind {
        CaseKind::Confirm => run_confirm(case),
        CaseKind::Prompt => run_prompt(case),
    }
}

fn run_confirm(case: &Case) -> Result<String, String> {
    let mut confirm = ConfirmPrompt::try_new(
        case.confirm_key.as_deref(),
        case.default_confirm,
        case.prompts.as_deref(),
        b"set-option",
    )
    .map_err(|error| error.to_string())?;
    for &key in &case.keys {
        match confirm.handle_key(key) {
            ConfirmOutcome::Pending => {}
            ConfirmOutcome::Confirmed => return Ok("confirmed".to_owned()),
            ConfirmOutcome::Declined => return Ok("declined".to_owned()),
        }
    }
    Ok("open".to_owned())
}

fn run_prompt(case: &Case) -> Result<String, String> {
    let mut history = PromptHistory::try_new(case.history_limit).map_err(|error| {
        log_prompt_difference(error, "prompt-history-limit");
        error.to_string()
    })?;
    for (prompt_type, entry) in &case.history {
        history
            .add(*prompt_type, entry)
            .map_err(|error| error.to_string())?;
    }

    let steps = build_prompt_steps(
        case.prompts.as_deref(),
        case.initial.as_deref(),
        case.template.as_deref(),
        case.split,
    )
    .map_err(|error| error.to_string())?;

    let mut sequence = CommandPromptSequence::try_new(
        steps,
        case.template.as_deref(),
        case.key_mode,
        case.prompt_type,
        case.flags,
        &case.word_separators,
    )
    .map_err(|error| error.to_string())?;

    let candidates: Vec<&[u8]> = case.completions.iter().map(Vec::as_slice).collect();
    let later = case.later_completions.iter().map(Vec::as_slice);
    let later_candidates: Vec<&[u8]> = candidates.iter().copied().chain(later).collect();
    let mut last_incremental: Option<Vec<u8>> = None;
    if let Some((event, command)) = sequence
        .incremental_start()
        .map_err(|error| error.to_string())?
    {
        last_incremental = Some(if case.template.is_some() {
            command
        } else {
            let mut value = Vec::with_capacity(event.text.len() + 1);
            value.push(event.prefix);
            value.extend_from_slice(&event.text);
            value
        });
    }

    for &key in &case.keys {
        let mut outcome = sequence
            .handle_key(key, &mut history, case.paste_top.as_deref())
            .map_err(|error| error.to_string())?;
        if let SequenceOutcome::Complete(request) = &outcome {
            let offered = if request.at_start() {
                &candidates
            } else {
                &later_candidates
            };
            outcome = sequence
                .finish_completion(offered)
                .map_err(|error| error.to_string())?;
        }
        match outcome {
            SequenceOutcome::Changed | SequenceOutcome::Unchanged | SequenceOutcome::Advanced => {}
            SequenceOutcome::Incremental {
                prefix,
                text,
                command,
            } => {
                last_incremental = Some(if case.template.is_some() {
                    command
                } else {
                    let mut value = Vec::with_capacity(text.len() + 1);
                    value.push(prefix);
                    value.extend_from_slice(&text);
                    value
                });
            }
            SequenceOutcome::Completed {
                answers, command, ..
            } => {
                let bytes = if case.template.is_some() {
                    command
                } else {
                    answers.into_iter().last().unwrap_or_default()
                };
                return Ok(format_outcome("accepted", &bytes));
            }
            SequenceOutcome::Cancelled | SequenceOutcome::NotHandled => {
                if let Some(value) = last_incremental {
                    return Ok(format_outcome("accepted", &value));
                }
                return Ok("cancelled".to_owned());
            }
            SequenceOutcome::Complete(_) => return Err("unexpected nested completion".to_owned()),
            SequenceOutcome::LimitExceeded => return Ok("limit_exceeded".to_owned()),
        }
    }

    if let Some(value) = last_incremental {
        return Ok(format_outcome("open", &value));
    }
    let text = sequence.prompt().text_bytes();
    Ok(format_outcome("open", &text))
}

pub(crate) fn format_outcome(tag: &str, bytes: &[u8]) -> String {
    if bytes.is_empty() {
        format!("{tag} -")
    } else {
        format!("{tag} {}", encode_hex(bytes))
    }
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn decode_hex(input: &str) -> Result<Vec<u8>, String> {
    if input == "-" || input.is_empty() {
        return Ok(Vec::new());
    }
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(format!("odd hex length: {input}"));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let (pairs, _) = bytes.as_chunks::<2>();
    for pair in pairs {
        let hi = hex_nibble(pair[0]).ok_or_else(|| format!("bad hex: {input}"))?;
        let lo = hex_nibble(pair[1]).ok_or_else(|| format!("bad hex: {input}"))?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn log_prompt_difference(error: PromptError, request: &str) {
    let Some(quirk_id) = error.quirk_id() else {
        return;
    };
    let Some(path) = env::var_os("MUX_DIFFERENCES_LOG") else {
        return;
    };
    if path.is_empty() {
        return;
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let line = format!("{{\"request\":\"{request}\",\"quirks\":[\"{quirk_id}\"]}}\n");
    if let Err(write_error) = file.write_all(line.as_bytes()) {
        eprintln!("difference log write error: {write_error}");
    }
}
