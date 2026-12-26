use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
};

use multiplexer_lang::{
    COMMAND_TABLE, Command, CommandEntry, CommandKind, CommandValue, EnvVisibility, FILE_BYTES_MAX,
    ParseContext, ParseEnv, SourceEnvMode, SourceVerboseMode, lookup_command,
    parse_file_with_modes, parse_string_at,
};
use multiplexer_options::{Node, OptionValue, ScalarValue};
use multiplexer_state::{
    ClientId, PaneId, SessionId,
    environment::{SessionKey, Visibility},
    find::{self, FindContext, FindFlags, FindOutcome, FindState, FindType},
};

use crate::{
    commands::{check_allowed_flags, expand_error_result, merge_needed_queries, prefixed},
    context::{CommandContext, CommandResult},
    expand::ExpandError,
    io::{ClientBytesKind, ClientKind, CompletionOutcome, JobStderr, PaneFactQuery, RequestKind},
    stores::{CFG_CAUSES_MAX, SOURCE_DEPTH_MAX},
    table::CommandRegistration,
    variables::FormatTarget,
};

pub const SOURCE_FILES_MAX: usize = 4_096;
/// The most lines kept from one `run-shell` job's output.
///
/// When a job prints more lines, older lines are dropped from the front and
/// [`DIFF_JOB_OUTPUT_TRUNCATED`] is recorded.
pub const JOB_OUTPUT_LINES_MAX: usize = 4_096;
/// The most bytes kept across all lines of one `run-shell` job's output.
///
/// A single line longer than this keeps only its trailing bytes, older lines
/// are dropped to fit, and [`DIFF_JOB_OUTPUT_TRUNCATED`] is recorded.
pub const JOB_OUTPUT_BYTES_MAX: usize = 1_048_576;
/// Difference id recorded when `run-shell` output is truncated to its limits.
///
/// Recorded on [`Output::differences`] when a job exceeds
/// [`JOB_OUTPUT_LINES_MAX`] or [`JOB_OUTPUT_BYTES_MAX`].
///
/// [`Output::differences`]: crate::Output::differences
pub const DIFF_JOB_OUTPUT_TRUNCATED: &str = "limit.engine.job-output";
const QUIRK_RUN_SHELL_D_C_NO_COMMAND: &str = "server.run-shell-d-C-no-command";
const DELAY_TIME_T_OVERFLOW: f64 = 9_223_372_036_854_775_808.0;

pub(crate) const COMMANDS: &[CommandRegistration] = &[
    CommandRegistration {
        kind: CommandKind::IfShell,
        check_supported: Some(check_if_shell),
        handler: exec_if_shell,
    },
    CommandRegistration {
        kind: CommandKind::ListCommands,
        check_supported: Some(check_list_commands),
        handler: exec_list_commands,
    },
    CommandRegistration {
        kind: CommandKind::RunShell,
        check_supported: Some(check_run_shell),
        handler: exec_run_shell,
    },
    CommandRegistration {
        kind: CommandKind::SourceFile,
        check_supported: Some(check_source_file),
        handler: exec_source_file,
    },
];

fn check_list_commands(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"F")
}

fn exec_list_commands(ctx: &mut CommandContext<'_>) -> CommandResult {
    let entries: Vec<&'static CommandEntry> = match ctx.positional_text(0) {
        None => COMMAND_TABLE.iter().collect(),
        Some(name) => match lookup_command(&name) {
            Ok(entry) => vec![entry],
            Err(message) => return CommandResult::Error(message),
        },
    };
    let template = ctx.flag_value(b'F').map(<[u8]>::to_vec);
    let target = FormatTarget::empty();
    let mut lines = Vec::with_capacity(entries.len());
    for entry in entries {
        let line = match template.as_deref() {
            None => default_command_usage_line(entry),
            Some(fmt) => {
                let alias = entry.alias.unwrap_or(b"");
                let usage = entry.template.map_or(b"".as_slice(), |spec| spec.usage);
                let locals = [
                    (b"command_list_name".as_slice(), entry.name),
                    (b"command_list_alias".as_slice(), alias),
                    (b"command_list_usage".as_slice(), usage),
                ];
                match ctx.expand_format_with_locals(fmt, target, &locals) {
                    Ok(expanded) => expanded,
                    Err(error) => return expand_error_result(error),
                }
            }
        };
        if !line.is_empty() {
            lines.push(line);
        }
    }
    for line in lines {
        ctx.print_line(line);
    }
    CommandResult::Done
}

fn default_command_usage_line(entry: &CommandEntry) -> Vec<u8> {
    let usage = entry.template.map_or(b"".as_slice(), |spec| spec.usage);
    let alias_extra = entry.alias.map_or(0, |alias| alias.len() + 3);
    let mut out = Vec::with_capacity(entry.name.len() + alias_extra + 1 + usage.len());
    out.extend_from_slice(entry.name);
    if let Some(alias) = entry.alias {
        out.extend_from_slice(b" (");
        out.extend_from_slice(alias);
        out.push(b')');
    }
    out.push(b' ');
    out.extend_from_slice(usage);
    out
}

fn check_if_shell(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"bFt")
}

fn exec_if_shell(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(cond_raw) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"invalid if-shell arguments".to_vec());
    };
    let Some(cmd_if) = ctx.positionals().get(1).cloned() else {
        return CommandResult::Error(b"invalid if-shell arguments".to_vec());
    };
    let cmd_else = ctx.positionals().get(2).cloned();
    let target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.client());
    let shellcmd = match ctx.expand_format(&cond_raw, target) {
        Ok(expanded) => expanded,
        Err(error) => return expand_error_result(error),
    };
    if ctx.has_flag(b'F') {
        return exec_if_shell_format(ctx, &shellcmd, cmd_if, cmd_else);
    }
    let wait = !ctx.has_flag(b'b');
    let target_client = ctx.target_client();
    let request = RequestKind::RunJob {
        command: shellcmd.clone(),
        directory: Some(resolve_job_cwd(ctx, ctx.target().session)),
        environment: build_job_environment(ctx, ctx.target().session),
        stderr: JobStderr::Discard,
        output_mode: crate::io::JobOutputMode::OnExit,
    };
    if wait {
        return CommandResult::Wait {
            request,
            on_complete: Box::new(move |ctx, outcome| {
                finish_if_shell(
                    ctx,
                    outcome,
                    true,
                    target_client,
                    cmd_if,
                    cmd_else,
                    &shellcmd,
                )
            }),
        };
    }
    match ctx.spawn_background_job(
        request,
        Box::new(move |ctx, outcome| {
            finish_if_shell(
                ctx,
                outcome,
                false,
                target_client,
                cmd_if,
                cmd_else,
                &shellcmd,
            )
        }),
    ) {
        Ok(_) => CommandResult::Done,
        Err(error) => CommandResult::Error(error),
    }
}

fn exec_if_shell_format(
    ctx: &mut CommandContext<'_>,
    shellcmd: &[u8],
    cmd_if: CommandValue,
    cmd_else: Option<CommandValue>,
) -> CommandResult {
    let selected = if shellcmd.first().is_some_and(|&b| b != b'0' && b != 0) {
        Some(cmd_if)
    } else {
        cmd_else
    };
    let Some(branch) = selected else {
        return CommandResult::Done;
    };
    match make_commands_from_value(ctx, &branch) {
        Ok(cmds) => {
            insert_branch_foreground(ctx, cmds);
            CommandResult::Done
        }
        Err(error) => CommandResult::Error(error),
    }
}

fn finish_if_shell(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    foreground: bool,
    target_client: Option<ClientId>,
    cmd_if: CommandValue,
    cmd_else: Option<CommandValue>,
    err_cmd: &[u8],
) -> CommandResult {
    match *outcome {
        CompletionOutcome::JobFinished { status, .. } => {
            let selected = if status == 0 { Some(cmd_if) } else { cmd_else };
            let Some(branch) = selected else {
                return CommandResult::Done;
            };
            match make_commands_from_value(ctx, &branch) {
                Ok(cmds) => {
                    if foreground {
                        insert_branch_foreground(ctx, cmds);
                    } else {
                        append_for_target_client(ctx, target_client, cmds);
                    }
                }
                Err(message) => {
                    if foreground {
                        ctx.print_error(message);
                    }
                }
            }
            CommandResult::Done
        }
        CompletionOutcome::Failed { .. } => {
            CommandResult::Error(prefixed(b"failed to run command: ", err_cmd))
        }
        CompletionOutcome::Started { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            CommandResult::Error(b"unexpected completion for job".to_vec())
        }
    }
}

enum DelayParse {
    Millis(u64),
    Invalid,
}

enum RunPayload {
    SleepOnly,
    Commands(CommandValue),
    Shell(Vec<u8>),
}

struct RunPlan {
    payload: RunPayload,
    cwd: Option<Vec<u8>>,
    target_pane: Option<PaneId>,
    target_session: Option<SessionId>,
    target_client: Option<ClientId>,
    stderr: JobStderr,
}

fn check_run_shell(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"bdCtsEc")
}

fn exec_run_shell(ctx: &mut CommandContext<'_>) -> CommandResult {
    let delay_ms = if let Some(raw) = ctx.flag_value(b'd') {
        match parse_delay_ms(raw) {
            DelayParse::Millis(ms) => ms,
            DelayParse::Invalid => {
                return CommandResult::Error(prefixed(b"invalid delay time: ", raw));
            }
        }
    } else {
        if ctx.positionals().is_empty() {
            return CommandResult::Done;
        }
        0
    };
    let plan = match build_run_plan(ctx) {
        Ok(plan) => plan,
        Err(result) => return result,
    };
    let wait = !ctx.has_flag(b'b');
    if delay_ms > 0 {
        let at_ms = ctx.now_ms().saturating_add(delay_ms);
        if wait {
            return CommandResult::WaitDeadline {
                at_ms,
                on_fire: Box::new(move |ctx| fire_run_shell_plan(ctx, plan, true)),
            };
        }
        return match ctx.schedule_delayed_job(
            at_ms,
            Box::new(move |ctx| fire_run_shell_plan(ctx, plan, false)),
        ) {
            Ok(()) => CommandResult::Done,
            Err(error) => CommandResult::Error(error),
        };
    }
    if wait {
        return fire_run_shell_plan(ctx, plan, true);
    }
    ctx.append_callback(
        ctx.client(),
        Box::new(move |ctx| {
            if let CommandResult::Error(error) = fire_run_shell_plan(ctx, plan, false) {
                ctx.print_error(error);
            }
        }),
    );
    CommandResult::Done
}

fn build_run_plan(ctx: &mut CommandContext<'_>) -> Result<RunPlan, CommandResult> {
    let target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.client());
    let payload = if ctx.has_flag(b'C') {
        let Some(first) = ctx.positionals().first().cloned() else {
            ctx.record_difference(QUIRK_RUN_SHELL_D_C_NO_COMMAND);
            return Err(CommandResult::Error(b"argument out of range".to_vec()));
        };
        match first {
            CommandValue::Text(raw) => {
                let expanded = ctx
                    .expand_format(&raw, target)
                    .map_err(expand_error_result)?;
                RunPayload::Commands(CommandValue::Text(expanded))
            }
            CommandValue::Block(cmds) => RunPayload::Commands(CommandValue::Block(cmds)),
        }
    } else if let Some(template) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) {
        let texts = ctx.positional_texts();
        let keys: Vec<Vec<u8>> = (1..texts.len())
            .map(|index| index.to_string().into_bytes())
            .collect();
        let locals: Vec<(&[u8], &[u8])> = keys
            .iter()
            .zip(texts.iter().skip(1))
            .map(|(k, v)| (k.as_slice(), v.as_slice()))
            .collect();
        let expanded = ctx
            .expand_format_with_locals(&template, target, &locals)
            .map_err(expand_error_result)?;
        RunPayload::Shell(expanded)
    } else {
        RunPayload::SleepOnly
    };
    let cwd = match ctx.flag_value(b'c').map(<[u8]>::to_vec) {
        Some(raw) => Some(
            ctx.expand_format(&raw, target)
                .map_err(expand_error_result)?,
        ),
        None => Some(resolve_job_cwd(ctx, ctx.target().session)),
    };
    let target_pane = if ctx.has_flag(b't') {
        ctx.target().pane
    } else {
        None
    };
    let stderr = if ctx.has_flag(b'E') {
        JobStderr::Capture
    } else {
        JobStderr::Discard
    };
    Ok(RunPlan {
        payload,
        cwd,
        target_pane,
        target_session: ctx.target().session,
        target_client: ctx.target_client(),
        stderr,
    })
}

fn fire_run_shell_plan(
    ctx: &mut CommandContext<'_>,
    plan: RunPlan,
    foreground: bool,
) -> CommandResult {
    match plan.payload {
        RunPayload::SleepOnly => CommandResult::Done,
        RunPayload::Commands(value) => {
            match make_commands_from_value(ctx, &value) {
                Ok(cmds) => {
                    if foreground {
                        insert_branch_foreground(ctx, cmds);
                    } else {
                        append_for_target_client(ctx, plan.target_client, cmds);
                    }
                }
                Err(message) => {
                    if foreground {
                        ctx.print_error(message);
                    }
                }
            }
            CommandResult::Done
        }
        RunPayload::Shell(command) => {
            let live_session = plan
                .target_session
                .filter(|&sid| ctx.state().session(sid).is_some());
            let environment = build_job_environment(ctx, live_session);
            let cmd_label = command.clone();
            let target_pane = plan.target_pane;
            let target_client = plan.target_client;
            let request = RequestKind::RunJob {
                command,
                directory: plan.cwd,
                environment,
                stderr: plan.stderr,
                output_mode: crate::io::JobOutputMode::OnExit,
            };
            if foreground {
                CommandResult::Wait {
                    request,
                    on_complete: Box::new(move |ctx, outcome| {
                        finish_run_shell_job(
                            ctx,
                            outcome,
                            true,
                            target_pane,
                            target_client,
                            &cmd_label,
                        )
                    }),
                }
            } else {
                match ctx.spawn_background_job(
                    request,
                    Box::new(move |ctx, outcome| {
                        finish_run_shell_job(
                            ctx,
                            outcome,
                            false,
                            target_pane,
                            target_client,
                            &cmd_label,
                        )
                    }),
                ) {
                    Ok(_) => CommandResult::Done,
                    Err(error) => CommandResult::Error(error),
                }
            }
        }
    }
}

fn finish_run_shell_job(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    foreground: bool,
    target_pane: Option<PaneId>,
    target_client: Option<ClientId>,
    cmd_label: &[u8],
) -> CommandResult {
    match *outcome {
        CompletionOutcome::JobFinished { status, output } => {
            let mut raw_lines: Vec<Vec<u8>> = split_job_output_lines(output)
                .into_iter()
                .map(<[u8]>::to_vec)
                .collect();
            let retcode = match status.cmp(&0) {
                std::cmp::Ordering::Greater => {
                    raw_lines.push(format_returned_line(cmd_label, status));
                    status.unsigned_abs()
                }
                std::cmp::Ordering::Less => {
                    let signal = status.unsigned_abs();
                    raw_lines.push(format_signaled_line(cmd_label, signal));
                    128u32.saturating_add(signal)
                }
                std::cmp::Ordering::Equal => 0,
            };
            let bounded = bound_job_output_lines(raw_lines);
            if bounded.dropped_lines > 0 || bounded.dropped_bytes > 0 {
                ctx.record_job_output_drop(bounded.dropped_lines, bounded.dropped_bytes);
                ctx.record_difference(DIFF_JOB_OUTPUT_TRUNCATED);
            }
            route_run_shell_lines(ctx, foreground, target_pane, target_client, bounded.lines);
            if foreground && retcode != 0 && is_unattached_client(ctx) {
                ctx.set_exit_status(retcode);
            }
            CommandResult::Done
        }
        CompletionOutcome::Failed { .. } => {
            if foreground {
                ctx.print_error(prefixed(b"failed to run command: ", cmd_label));
            }
            CommandResult::Done
        }
        CompletionOutcome::Started { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            CommandResult::Error(b"unexpected completion for job".to_vec())
        }
    }
}

fn route_run_shell_lines(
    ctx: &mut CommandContext<'_>,
    foreground: bool,
    target_pane: Option<PaneId>,
    target_client: Option<ClientId>,
    lines: Vec<Vec<u8>>,
) {
    if lines.is_empty() {
        return;
    }
    let explicit_pane = target_pane.filter(|&pane| ctx.state().pane(pane).is_some());
    if let Some(pane) = explicit_pane {
        let _ = ctx.deliver_pane_view_lines(pane, lines).ok();
        return;
    }
    if foreground {
        for line in lines {
            ctx.print_line(line);
        }
        return;
    }
    let fallback_pane = resolve_background_view_pane(ctx, target_client);
    if let Some(pane) = fallback_pane {
        let _ = ctx.deliver_pane_view_lines(pane, lines).ok();
    }
}

fn is_unattached_client(ctx: &CommandContext<'_>) -> bool {
    ctx.is_unattached_client()
}

struct BoundedJobOutput {
    lines: Vec<Vec<u8>>,
    dropped_lines: u64,
    dropped_bytes: u64,
}

fn bound_job_output_lines(raw_lines: Vec<Vec<u8>>) -> BoundedJobOutput {
    let mut kept: VecDeque<Vec<u8>> = VecDeque::new();
    let mut kept_bytes: usize = 0;
    let mut dropped_lines: u64 = 0;
    let mut dropped_bytes: u64 = 0;
    for mut line in raw_lines {
        if line.len() > JOB_OUTPUT_BYTES_MAX {
            for old in kept.drain(..) {
                dropped_lines = dropped_lines.saturating_add(1);
                dropped_bytes =
                    dropped_bytes.saturating_add(u64::try_from(old.len()).unwrap_or(u64::MAX));
            }
            let excess = line.len() - JOB_OUTPUT_BYTES_MAX;
            dropped_bytes = dropped_bytes.saturating_add(u64::try_from(excess).unwrap_or(u64::MAX));
            line.drain(..excess);
            kept_bytes = line.len();
            kept.push_back(line);
            continue;
        }
        while kept.len() >= JOB_OUTPUT_LINES_MAX
            || kept_bytes.saturating_add(line.len()) > JOB_OUTPUT_BYTES_MAX
        {
            let Some(old) = kept.pop_front() else {
                break;
            };
            kept_bytes = kept_bytes.saturating_sub(old.len());
            dropped_lines = dropped_lines.saturating_add(1);
            dropped_bytes =
                dropped_bytes.saturating_add(u64::try_from(old.len()).unwrap_or(u64::MAX));
        }
        kept_bytes = kept_bytes.saturating_add(line.len());
        kept.push_back(line);
    }
    BoundedJobOutput {
        lines: kept.into_iter().collect(),
        dropped_lines,
        dropped_bytes,
    }
}

fn resolve_background_view_pane(
    ctx: &CommandContext<'_>,
    target_client: Option<ClientId>,
) -> Option<PaneId> {
    if let Some(client_id) = target_client
        && let Some(client) = ctx.state().client(client_id)
        && let Some(session_id) = client.session
        && let Some(session) = ctx.state().session(session_id)
        && let Some(link) = ctx
            .state()
            .window_link(session_id, session.current_window_index)
        && let Some(window) = ctx.state().window(link.window)
    {
        return Some(window.active_pane);
    }
    let resolution = find::resolve(
        ctx.state(),
        &FindContext::empty(),
        None,
        FindType::Pane,
        FindFlags::CANFAIL,
    )
    .ok()?;
    match resolution.outcome {
        FindOutcome::Found(fs) => fs.pane,
        FindOutcome::Failed { .. } | FindOutcome::NotCovered(_) | FindOutcome::Fatal => None,
    }
}

fn parse_delay_ms(text: &[u8]) -> DelayParse {
    if text.is_empty() {
        return DelayParse::Millis(0);
    }
    let start = text
        .iter()
        .position(|&b| !(b == b' ' || (9..=13).contains(&b)))
        .unwrap_or(text.len());
    let input = &text[start..];
    if input.is_empty() {
        return DelayParse::Invalid;
    }
    let negative = input[0] == b'-';
    let unsigned = if matches!(input[0], b'+' | b'-') {
        &input[1..]
    } else {
        input
    };
    if is_strtod_special(unsigned) {
        return DelayParse::Millis(0);
    }
    let parsed = if unsigned.starts_with(b"0x") || unsigned.starts_with(b"0X") {
        parse_hex_float(&unsigned[2..])
    } else {
        parse_decimal_float(unsigned)
    };
    let Some(magnitude) = parsed else {
        return DelayParse::Invalid;
    };
    let value = if negative { -magnitude } else { magnitude };
    if !value.is_finite() || value <= 0.0 || value >= DELAY_TIME_T_OVERFLOW {
        return DelayParse::Millis(0);
    }
    let secs = value.trunc();
    let sub_micros = ((value - secs) * 1_000_000.0).round();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite and strictly bounded in (0.0, 2^63)"
    )]
    let whole_ms = (secs as u64).saturating_mul(1_000);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "sub_micros is finite and bounded in [0.0, 1_000_000.0]"
    )]
    let sub_millis = (sub_micros as u64) / 1_000;
    let total = whole_ms.saturating_add(sub_millis);
    DelayParse::Millis(if total == 0 { 1 } else { total })
}

fn is_strtod_special(bytes: &[u8]) -> bool {
    if bytes.eq_ignore_ascii_case(b"inf")
        || bytes.eq_ignore_ascii_case(b"infinity")
        || bytes.eq_ignore_ascii_case(b"nan")
    {
        return true;
    }
    if bytes.len() >= 5
        && bytes[..3].eq_ignore_ascii_case(b"nan")
        && bytes[3] == b'('
        && bytes.last() == Some(&b')')
    {
        return bytes[4..bytes.len() - 1]
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'_');
    }
    false
}

fn parse_decimal_float(unsigned: &[u8]) -> Option<f64> {
    let whole_len = unsigned.iter().take_while(|&&b| b.is_ascii_digit()).count();
    let mut rest = &unsigned[whole_len..];
    let mut frac_len = 0usize;
    if let Some(after_dot) = rest.strip_prefix(b".") {
        frac_len = after_dot
            .iter()
            .take_while(|&&b| b.is_ascii_digit())
            .count();
        rest = &after_dot[frac_len..];
    }
    if whole_len == 0 && frac_len == 0 {
        return None;
    }
    if let Some(after_exp) = rest.strip_prefix(b"e").or_else(|| rest.strip_prefix(b"E")) {
        let exp_digits = if matches!(after_exp.first(), Some(b'+' | b'-')) {
            &after_exp[1..]
        } else {
            after_exp
        };
        let exp_len = exp_digits
            .iter()
            .take_while(|&&b| b.is_ascii_digit())
            .count();
        if exp_len == 0 || exp_len != exp_digits.len() {
            return None;
        }
    } else if !rest.is_empty() {
        return None;
    }
    std::str::from_utf8(unsigned).ok()?.parse::<f64>().ok()
}

fn parse_hex_float(bytes: &[u8]) -> Option<f64> {
    let whole_len = bytes.iter().take_while(|&&b| b.is_ascii_hexdigit()).count();
    let whole = &bytes[..whole_len];
    let mut rest = &bytes[whole_len..];
    let frac = if let Some(after_dot) = rest.strip_prefix(b".") {
        let frac_len = after_dot
            .iter()
            .take_while(|&&b| b.is_ascii_hexdigit())
            .count();
        rest = &after_dot[frac_len..];
        &after_dot[..frac_len]
    } else {
        b"".as_slice()
    };
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    let exp_pow2: i32 =
        if let Some(after_p) = rest.strip_prefix(b"p").or_else(|| rest.strip_prefix(b"P")) {
            let exp_neg = after_p.first() == Some(&b'-');
            let exp_digits = if matches!(after_p.first(), Some(b'+' | b'-')) {
                &after_p[1..]
            } else {
                after_p
            };
            if exp_digits.is_empty() || !exp_digits.iter().all(u8::is_ascii_digit) {
                return None;
            }
            let mut acc: i32 = 0;
            for &digit in exp_digits {
                acc = acc
                    .saturating_mul(10)
                    .saturating_add(i32::from(digit - b'0'));
            }
            if exp_neg { acc.saturating_neg() } else { acc }
        } else if rest.is_empty() {
            0
        } else {
            return None;
        };
    let mut value = 0.0_f64;
    for &byte in whole {
        value = value * 16.0 + f64::from(hex_digit(byte));
    }
    let mut scale = 1.0_f64 / 16.0;
    for &byte in frac {
        let digit = hex_digit(byte);
        if digit != 0 && scale > 0.0 {
            value += f64::from(digit) * scale;
        }
        scale /= 16.0;
    }
    if value == 0.0 {
        return Some(0.0);
    }
    let scaled = value * 2.0_f64.powi(exp_pow2);
    Some(scaled)
}

const fn hex_digit(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => 0,
    }
}

fn split_job_output_lines(output: &[u8]) -> Vec<&[u8]> {
    if output.is_empty() {
        return Vec::new();
    }
    let trimmed = output.strip_suffix(b"\n").unwrap_or(output);
    trimmed.split(|&byte| byte == b'\n').collect()
}

fn format_returned_line(cmd: &[u8], code: i32) -> Vec<u8> {
    let suffix = format!("' returned {code}");
    let mut out = Vec::with_capacity(1 + cmd.len() + suffix.len());
    out.push(b'\'');
    out.extend_from_slice(cmd);
    out.extend_from_slice(suffix.as_bytes());
    out
}

fn format_signaled_line(cmd: &[u8], signal: u32) -> Vec<u8> {
    let suffix = format!("' terminated by signal {signal}");
    let mut out = Vec::with_capacity(1 + cmd.len() + suffix.len());
    out.push(b'\'');
    out.extend_from_slice(cmd);
    out.extend_from_slice(suffix.as_bytes());
    out
}

enum SourceArg {
    Stdin,
    Glob { display: Vec<u8>, pattern: Vec<u8> },
}

struct SourceRun {
    owner_client: Option<ClientId>,
    target: FindState,
    quiet: bool,
    parse_only: bool,
    verbose: bool,
    pending_args: VecDeque<SourceArg>,
    pending_files: VecDeque<Vec<u8>>,
    parsed_batches: Vec<(Vec<u8>, Vec<Command>)>,
    parse_causes: Vec<Vec<u8>>,
    glob_errors: Vec<Vec<u8>>,
    failed: bool,
    had_error_message: bool,
}

enum SourceParseResult {
    Ok {
        commands: Vec<Command>,
        verbose_lines: Vec<Vec<u8>>,
    },
    ParseError {
        cause: Vec<u8>,
        verbose_lines: Vec<Vec<u8>>,
    },
    NotBuilt(&'static str),
    NeedFacts(Vec<PaneFactQuery>),
}

fn check_source_file(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"tFnqv")
}

fn exec_source_file(ctx: &mut CommandContext<'_>) -> CommandResult {
    let owner_client = ctx.client();
    let active_depth = ctx.source_depth(owner_client);
    if active_depth >= SOURCE_DEPTH_MAX {
        return CommandResult::Error(b"too many nested files".to_vec());
    }
    let record_startup_fix = !ctx.cfg_finished() && ctx.startup_source_count() >= SOURCE_DEPTH_MAX;
    let pending_args = match prepare_source_args(ctx) {
        Ok(args) => args,
        Err(result) => return result,
    };
    if record_startup_fix {
        ctx.record_difference("server.startup-source-file-depth-kept");
    }
    if !ctx.cfg_finished() {
        ctx.increment_startup_source_count();
    }
    ctx.increment_source_depth(owner_client);
    let is_control = owner_client
        .and_then(|id| ctx.client_meta(id))
        .is_some_and(|meta| meta.kind == ClientKind::Control);
    let verbose = !is_control && (ctx.has_flag(b'v') || ctx.parse_verbose());
    let run = SourceRun {
        owner_client,
        target: *ctx.target(),
        quiet: ctx.has_flag(b'q'),
        parse_only: ctx.has_flag(b'n'),
        verbose,
        pending_args,
        pending_files: VecDeque::new(),
        parsed_batches: Vec::new(),
        parse_causes: Vec::new(),
        glob_errors: Vec::new(),
        failed: false,
        had_error_message: false,
    };
    advance_source_glob(ctx, run)
}

fn prepare_source_args(ctx: &mut CommandContext<'_>) -> Result<VecDeque<SourceArg>, CommandResult> {
    let expand_flag = ctx.has_flag(b'F');
    let target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.client());
    let raw_args = ctx.positional_texts();
    let mut prepared = VecDeque::with_capacity(raw_args.len());
    for raw in raw_args {
        let display = if expand_flag {
            ctx.expand_format(&raw, target)
                .map_err(expand_error_result)?
        } else {
            raw
        };
        if display == b"-" {
            prepared.push_back(SourceArg::Stdin);
            continue;
        }
        if ctx.stores().paths.is_absolute(&display) {
            prepared.push_back(SourceArg::Glob {
                pattern: display.clone(),
                display,
            });
            continue;
        }
        let cwd = ctx.client_base_directory();
        let quoted_cwd = quote_for_glob(ctx.stores().paths, cwd);
        let mut pattern = Vec::with_capacity(quoted_cwd.len() + 1 + display.len());
        pattern.extend_from_slice(&quoted_cwd);
        pattern.push(b'/');
        pattern.extend_from_slice(&display);
        prepared.push_back(SourceArg::Glob { display, pattern });
    }
    Ok(prepared)
}

fn advance_source_glob(ctx: &mut CommandContext<'_>, mut run: SourceRun) -> CommandResult {
    while let Some(arg) = run.pending_args.pop_front() {
        match arg {
            SourceArg::Stdin => {
                if run.pending_files.len() >= SOURCE_FILES_MAX {
                    ctx.decrement_source_depth(run.owner_client);
                    return CommandResult::Error(
                        format!("too many source files (max {SOURCE_FILES_MAX})").into_bytes(),
                    );
                }
                run.pending_files.push_back(b"-".to_vec());
            }
            SourceArg::Glob { display, pattern } => {
                ctx.decrement_source_depth(run.owner_client);
                return CommandResult::Wait {
                    request: RequestKind::GlobPaths { pattern },
                    on_complete: Box::new(move |ctx, outcome| {
                        ctx.increment_source_depth(run.owner_client);
                        handle_source_glob(ctx, run, &display, outcome)
                    }),
                };
            }
        }
    }
    if run.pending_files.is_empty() {
        let silent = SourceSilentFailure::from_run(run.failed, run.had_error_message);
        insert_source_complete(ctx, run.owner_client, Vec::new(), silent);
        if let Some(last_err) = run.glob_errors.pop() {
            for earlier in run.glob_errors {
                ctx.print_error(earlier);
            }
            return CommandResult::Error(last_err);
        }
        return CommandResult::Done;
    }
    for err in run.glob_errors.drain(..) {
        ctx.print_error(err);
    }
    advance_source_read(ctx, run)
}

fn handle_source_glob(
    ctx: &mut CommandContext<'_>,
    mut run: SourceRun,
    display: &[u8],
    outcome: &CompletionOutcome<'_>,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::GlobMatched { paths } => {
            if paths.is_empty() {
                if !run.quiet {
                    run.glob_errors
                        .push(prefixed(b"No such file or directory: ", display));
                    run.failed = true;
                    run.had_error_message = true;
                }
            } else {
                let mut sorted: Vec<&[u8]> = paths.to_vec();
                crate::small_sort::sort_unstable(&mut sorted);
                for path in sorted {
                    if run.pending_files.len() >= SOURCE_FILES_MAX {
                        ctx.decrement_source_depth(run.owner_client);
                        return CommandResult::Error(
                            format!("too many source files (max {SOURCE_FILES_MAX})").into_bytes(),
                        );
                    }
                    run.pending_files.push_back(path.to_vec());
                }
            }
            advance_source_glob(ctx, run)
        }
        CompletionOutcome::Failed { reason } => {
            if reason == b"source-file glob character class locale unavailable" {
                ctx.decrement_source_depth(run.owner_client);
                return CommandResult::NotBuilt(
                    "source-file glob character class locale unavailable",
                );
            }
            run.glob_errors.push(format_cause_path(reason, display));
            run.failed = true;
            run.had_error_message = true;
            advance_source_glob(ctx, run)
        }
        CompletionOutcome::Started { .. }
        | CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            ctx.decrement_source_depth(run.owner_client);
            CommandResult::Error(b"unexpected completion for glob".to_vec())
        }
    }
}

fn advance_source_read(ctx: &mut CommandContext<'_>, mut run: SourceRun) -> CommandResult {
    while let Some(path) = run.pending_files.pop_front() {
        if path == b"-" && stdin_rejected_for_client(ctx, run.owner_client) {
            ctx.print_error(b"Bad file descriptor: -".to_vec());
            run.had_error_message = true;
            continue;
        }
        ctx.decrement_source_depth(run.owner_client);
        return CommandResult::Wait {
            request: RequestKind::ReadFile { path: path.clone() },
            on_complete: Box::new(move |ctx, outcome| {
                ctx.increment_source_depth(run.owner_client);
                handle_source_read(ctx, run, path, outcome)
            }),
        };
    }
    if ctx.cfg_causes_len().saturating_add(run.parse_causes.len()) > CFG_CAUSES_MAX {
        ctx.decrement_source_depth(run.owner_client);
        return CommandResult::Error(
            format!("too many config errors (max {CFG_CAUSES_MAX})").into_bytes(),
        );
    }
    let current = if find::valid_state(ctx.state(), &run.target) {
        run.target
    } else {
        FindState::empty()
    };
    for (file_path, commands) in run.parsed_batches {
        ctx.insert_after_with_state(commands, current, Some(file_path), run.verbose);
    }
    let silent = SourceSilentFailure::from_run(run.failed, run.had_error_message);
    insert_source_complete(ctx, run.owner_client, run.parse_causes, silent);
    CommandResult::Done
}

fn handle_source_read(
    ctx: &mut CommandContext<'_>,
    mut run: SourceRun,
    path: Vec<u8>,
    outcome: &CompletionOutcome<'_>,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::FileRead { contents } => {
            process_source_file_contents(ctx, run, path, contents.to_vec())
        }
        CompletionOutcome::Failed { reason } => {
            ctx.print_error(format_cause_path(reason, &path));
            run.had_error_message = true;
            advance_source_read(ctx, run)
        }
        CompletionOutcome::Started { .. }
        | CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            ctx.decrement_source_depth(run.owner_client);
            CommandResult::Error(b"unexpected completion for file read".to_vec())
        }
    }
}

fn process_source_file_contents(
    ctx: &mut CommandContext<'_>,
    mut run: SourceRun,
    path: Vec<u8>,
    contents: Vec<u8>,
) -> CommandResult {
    match parse_source_file_bytes(ctx, &path, &contents, run.parse_only, run.verbose) {
        SourceParseResult::Ok {
            commands,
            verbose_lines,
        } => {
            for line in verbose_lines {
                ctx.print_line(line);
            }
            if !run.parse_only && !commands.is_empty() {
                run.parsed_batches.push((path, commands));
            }
        }
        SourceParseResult::ParseError {
            cause,
            verbose_lines,
        } => {
            for line in verbose_lines {
                ctx.print_line(line);
            }
            if ctx.cfg_causes_len().saturating_add(run.parse_causes.len()) >= CFG_CAUSES_MAX {
                ctx.decrement_source_depth(run.owner_client);
                return CommandResult::Error(
                    format!("too many config errors (max {CFG_CAUSES_MAX})").into_bytes(),
                );
            }
            run.parse_causes.push(cause);
            run.failed = true;
        }
        SourceParseResult::NotBuilt(reason) => {
            ctx.decrement_source_depth(run.owner_client);
            return CommandResult::NotBuilt(reason);
        }
        SourceParseResult::NeedFacts(queries) => {
            ctx.decrement_source_depth(run.owner_client);
            return CommandResult::NeedFacts {
                queries,
                resume: Some(Box::new(move |ctx| {
                    ctx.increment_source_depth(run.owner_client);
                    process_source_file_contents(ctx, run, path, contents)
                })),
                trace: Vec::new(),
            };
        }
    }
    advance_source_read(ctx, run)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceSilentFailure {
    None,
    PrintEmptyError,
}

impl SourceSilentFailure {
    const fn from_run(failed: bool, had_error_message: bool) -> Self {
        if failed && !had_error_message {
            Self::PrintEmptyError
        } else {
            Self::None
        }
    }
}

fn insert_source_complete(
    ctx: &mut CommandContext<'_>,
    owner_client: Option<ClientId>,
    parse_causes: Vec<Vec<u8>>,
    silent_failure: SourceSilentFailure,
) {
    ctx.insert_source_complete_callback(
        owner_client,
        parse_causes,
        Box::new(move |ctx| {
            ctx.decrement_source_depth(owner_client);
            if !ctx.cfg_finished() {
                return;
            }
            let causes = ctx.drain_cfg_causes();
            let is_control = owner_client
                .and_then(|id| ctx.client_meta(id))
                .is_some_and(|meta| meta.kind == ClientKind::Control);
            for cause in causes {
                if is_control && let Some(client) = owner_client {
                    if ctx
                        .emit_request(RequestKind::ClientBytes {
                            client,
                            kind: ClientBytesKind::Control,
                            data: prefixed(b"%config-error ", &cause),
                        })
                        .is_err()
                    {
                        break;
                    }
                } else {
                    ctx.print_line(cause);
                }
            }
            if silent_failure == SourceSilentFailure::PrintEmptyError && owner_client.is_none() {
                ctx.print_error(Vec::new());
            }
        }),
    );
}

fn parse_source_file_bytes(
    ctx: &mut CommandContext<'_>,
    path: &[u8],
    input: &[u8],
    parse_only: bool,
    verbose: bool,
) -> SourceParseResult {
    if input.is_empty() {
        return SourceParseResult::Ok {
            commands: Vec::new(),
            verbose_lines: Vec::new(),
        };
    }
    if input.len() > FILE_BYTES_MAX as usize {
        return SourceParseResult::ParseError {
            cause: format_file_line(path, 1, b"file is too large"),
            verbose_lines: Vec::new(),
        };
    }
    let aliases = ctx.command_aliases();
    let mut working_env = ctx.parse_env().clone();
    seed_parse_env_from_global(ctx.environment(), &mut working_env);
    let before_env = working_env.clone();
    let target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.client());
    let expand_not_built: Cell<Option<&'static str>> = Cell::new(None);
    let expand_need_facts: RefCell<Vec<PaneFactQuery>> = RefCell::new(Vec::new());
    let expand_cb = |raw: &[u8]| {
        expand_source_condition(ctx, target, raw, &expand_not_built, &expand_need_facts)
    };
    let parse_ctx = ParseContext {
        home: ctx.caller().home.as_deref(),
        user_homes: &[],
        aliases: &aliases,
        expand: Some(&expand_cb),
    };
    let env_mode = if parse_only {
        SourceEnvMode::ParseOnly
    } else {
        SourceEnvMode::Apply
    };
    let verbose_mode = if verbose {
        SourceVerboseMode::Trace
    } else {
        SourceVerboseMode::Quiet
    };
    let outcome = parse_file_with_modes(
        &parse_ctx,
        &mut working_env,
        path,
        input,
        env_mode,
        verbose_mode,
    );
    if let Some(reason) = expand_not_built.get() {
        return SourceParseResult::NotBuilt(reason);
    }
    let needed_facts = expand_need_facts.into_inner();
    if !needed_facts.is_empty() {
        return SourceParseResult::NeedFacts(needed_facts);
    }
    for fix in outcome.fixes.iter() {
        ctx.record_difference(fix.quirk_id());
    }
    if !parse_only {
        sync_parse_env_to_global(&before_env, &working_env, ctx.environment_mut());
        *ctx.parse_env_mut() = working_env;
    }
    match outcome.result {
        Err(diag) => SourceParseResult::ParseError {
            cause: diag.message,
            verbose_lines: outcome.verbose_lines,
        },
        Ok(commands) => SourceParseResult::Ok {
            commands,
            verbose_lines: outcome.verbose_lines,
        },
    }
}

fn expand_source_condition(
    ctx: &CommandContext<'_>,
    target: FormatTarget<'_>,
    raw: &[u8],
    expand_not_built: &Cell<Option<&'static str>>,
    expand_need_facts: &RefCell<Vec<PaneFactQuery>>,
) -> Vec<u8> {
    let mut out = Vec::new();
    match ctx.expand_format_into_no_jobs(raw, target, &mut out) {
        Ok(()) => out,
        Err(ExpandError::NotBuilt(reason)) => {
            if expand_not_built.get().is_none() {
                expand_not_built.set(Some(reason));
            }
            Vec::new()
        }
        Err(ExpandError::NeedFacts(queries)) => {
            merge_needed_queries(&mut expand_need_facts.borrow_mut(), queries);
            Vec::new()
        }
        Err(
            ExpandError::StepLimit { .. }
            | ExpandError::OutputLimit { .. }
            | ExpandError::CompileLimit(_)
            | ExpandError::BufferOverflow,
        ) => Vec::new(),
    }
}

fn make_commands_from_value(
    ctx: &mut CommandContext<'_>,
    value: &CommandValue,
) -> Result<Vec<Command>, Vec<u8>> {
    match value {
        CommandValue::Block(commands) => Ok(commands.clone()),
        CommandValue::Text(text) => {
            let aliases = ctx.command_aliases();
            let mut working_env = ctx.parse_env().clone();
            seed_parse_env_from_global(ctx.environment(), &mut working_env);
            let before_env = working_env.clone();
            let parse_ctx = ParseContext {
                home: ctx.caller().home.as_deref(),
                user_homes: &[],
                aliases: &aliases,
                expand: None,
            };
            let outcome = parse_string_at(
                &parse_ctx,
                &mut working_env,
                ctx.command().file.as_deref(),
                ctx.command().line,
                text,
            );
            for fix in outcome.fixes.iter() {
                ctx.record_difference(fix.quirk_id());
            }
            sync_parse_env_to_global(&before_env, &working_env, ctx.environment_mut());
            *ctx.parse_env_mut() = working_env;
            outcome.result.map_err(|diag| diag.message)
        }
    }
}

fn insert_branch_foreground(ctx: &mut CommandContext<'_>, commands: Vec<Command>) {
    let current = *ctx.current();
    let source_file = ctx.source_file().map(<[u8]>::to_vec);
    let parse_verbose = ctx.parse_verbose();
    ctx.insert_after_with_state(commands, current, source_file, parse_verbose);
}

fn append_for_target_client(
    ctx: &mut CommandContext<'_>,
    target_client: Option<ClientId>,
    commands: Vec<Command>,
) {
    if let Some(client) = target_client {
        if ctx.state().client(client).is_some() {
            ctx.append_to_queue(Some(client), commands);
        }
    } else {
        ctx.append_to_queue(None, commands);
    }
}

fn resolve_job_cwd(ctx: &CommandContext<'_>, session: Option<SessionId>) -> Vec<u8> {
    let attached = ctx
        .client()
        .and_then(|id| ctx.state().client(id))
        .is_some_and(|client| client.session.is_some());
    if !attached
        && let Some(dir) = ctx.caller().directory.as_deref()
        && !dir.is_empty()
    {
        return dir.to_vec();
    }
    if let Some(sid) = session
        && let Some(cwd) = ctx.state().session_cwd(sid)
        && !cwd.is_empty()
    {
        return cwd.to_vec();
    }
    ctx.client_base_directory().to_vec()
}

fn build_job_environment(
    ctx: &CommandContext<'_>,
    session: Option<SessionId>,
) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut map: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
    for (name, value) in ctx.environment().global().process_entries() {
        map.insert(name.to_vec(), value.to_vec());
    }
    if let Some(session_id) = session
        && let Some(sess_env) = ctx.environment().session(SessionKey::new(session_id.raw()))
    {
        for entry in sess_env.iter() {
            if entry.visibility == Visibility::Hidden || entry.value.is_none() {
                map.remove(entry.name);
            } else if let Some(value) = entry.value
                && !entry.name.is_empty()
                && !entry.name.contains(&b'=')
            {
                map.insert(entry.name.to_vec(), value.to_vec());
            }
        }
    }
    if ctx.cfg_finished() {
        let default_term = ctx
            .options()
            .get(Node::Server, b"default-terminal")
            .and_then(|(_, entry)| match &entry.value {
                OptionValue::Scalar(ScalarValue::String(text)) => Some(text.as_slice()),
                _ => None,
            })
            .unwrap_or(b"tmux-256color");
        map.insert(b"TERM".to_vec(), default_term.to_vec());
        map.insert(b"TERM_PROGRAM".to_vec(), b"tmux".to_vec());
        map.insert(b"COLORTERM".to_vec(), b"truecolor".to_vec());
    }
    map.into_iter().collect()
}

fn seed_parse_env_from_global(
    env_store: &multiplexer_state::environment::Store,
    parse_env: &mut ParseEnv,
) {
    for entry in env_store.global().iter() {
        if let Some(value) = entry.value
            && parse_env.get(entry.name).is_none()
        {
            let visibility = match entry.visibility {
                Visibility::Visible => EnvVisibility::Public,
                Visibility::Hidden => EnvVisibility::Hidden,
            };
            if parse_env
                .put(entry.name.to_vec(), value.to_vec(), visibility)
                .is_err()
            {
                break;
            }
        }
    }
}

pub(crate) fn sync_parse_env_to_global(
    before: &ParseEnv,
    after: &ParseEnv,
    env: &mut multiplexer_state::environment::Store,
) {
    let global = env.global_mut();
    for (name, value, vis) in after.iter() {
        if before.get_entry(name) == Some((value, vis)) {
            continue;
        }
        let visibility = match vis {
            EnvVisibility::Public => Visibility::Visible,
            EnvVisibility::Hidden => Visibility::Hidden,
        };
        if global.set(name, value, visibility).is_err() {
            break;
        }
    }
}

fn stdin_rejected_for_client(ctx: &CommandContext<'_>, _owner_client: Option<ClientId>) -> bool {
    !ctx.is_unattached_non_control_client()
}

fn quote_for_glob(paths: crate::stores::Paths, path: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(path.len().saturating_mul(2));
    for &byte in path {
        if paths == crate::stores::Paths::Windows {
            match byte {
                b'\\' => out.push(b'/'),
                b'[' | b'*' | b'?' => out.extend_from_slice(&[b'[', byte, b']']),
                _ => out.push(byte),
            }
            continue;
        }
        if byte < 128 && !byte.is_ascii_alphanumeric() && byte != b'/' {
            out.push(b'\\');
        }
        out.push(byte);
    }
    out
}

fn format_cause_path(cause: &[u8], path: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cause.len() + 2 + path.len());
    out.extend_from_slice(cause);
    out.extend_from_slice(b": ");
    out.extend_from_slice(path);
    out
}

fn format_file_line(path: &[u8], line: u32, message: &[u8]) -> Vec<u8> {
    let mid = format!(":{line}: ");
    let mut out = Vec::with_capacity(path.len() + mid.len() + message.len());
    out.extend_from_slice(path);
    out.extend_from_slice(mid.as_bytes());
    out.extend_from_slice(message);
    out
}
