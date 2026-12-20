pub(crate) mod client_commands;
pub(crate) mod hook_commands;
pub(crate) mod key_commands;
pub(crate) mod mode_commands;
pub(crate) mod option_commands;
pub(crate) mod pane_commands;
pub(crate) mod queue_commands;
pub(crate) mod setup_commands;
pub(crate) mod store_commands;
pub(crate) mod window_commands;

use multiplexer_lang::{Command, CommandValue};
use multiplexer_state::{DetachMode, SessionId, StateError};

use crate::{
    context::{CommandContext, CommandResult, DelayedJobCallback, check_name_limit},
    expand::{self, ExpandError},
    io::{PANE_FACT_QUERIES_MAX, PaneFactQuery},
    names::{check_name, clean_name, default_window_name},
    variables::FormatTarget,
};

pub(crate) fn check_allowed_flags(cmd: &Command, allowed: &[u8]) -> Result<(), &'static str> {
    for entry in &cmd.flags {
        if !allowed.contains(&entry.flag) {
            return Err("flag is not built");
        }
    }
    Ok(())
}

pub(crate) fn cmd_has_flag(cmd: &Command, flag: u8) -> bool {
    cmd.flags
        .iter()
        .any(|entry| entry.flag == flag && entry.count > 0)
}

pub(crate) fn cmd_flag_value(cmd: &Command, flag: u8) -> Option<&[u8]> {
    cmd.flags
        .iter()
        .find(|entry| entry.flag == flag)
        .and_then(|entry| entry.values.last().map(Vec::as_slice))
}

pub(crate) fn is_empty_pane_command(positionals: &[CommandValue]) -> bool {
    matches!(
        positionals,
        [CommandValue::Text(arg)] if arg.is_empty()
    ) || matches!(
        positionals,
        [CommandValue::Block(cmds)] if cmds.is_empty()
    )
}

pub(crate) fn check_format_supported(template: &[u8]) -> Result<(), &'static str> {
    match expand::validate_template(template) {
        Ok(())
        | Err(
            ExpandError::StepLimit { .. }
            | ExpandError::OutputLimit { .. }
            | ExpandError::CompileLimit(_)
            | ExpandError::BufferOverflow
            | ExpandError::NeedFacts(_),
        ) => Ok(()),
        Err(ExpandError::NotBuilt(reason)) => Err(reason),
    }
}

pub(crate) const fn detach_mode(detached: bool) -> DetachMode {
    if detached {
        DetachMode::Detached
    } else {
        DetachMode::Select
    }
}

pub(crate) fn expand_error_result(error: ExpandError) -> CommandResult {
    match error {
        ExpandError::StepLimit { .. }
        | ExpandError::OutputLimit { .. }
        | ExpandError::CompileLimit(_)
        | ExpandError::BufferOverflow => CommandResult::Error(error.to_string().into_bytes()),
        ExpandError::NotBuilt(reason) => CommandResult::NotBuilt(reason),
        ExpandError::NeedFacts(queries) => CommandResult::NeedFacts {
            queries,
            resume: None,
            trace: Vec::new(),
        },
    }
}

pub(crate) fn expand_error_result_with_resume(
    error: ExpandError,
    resume: DelayedJobCallback,
) -> CommandResult {
    match error {
        ExpandError::NeedFacts(queries) => CommandResult::NeedFacts {
            queries,
            resume: Some(resume),
            trace: Vec::new(),
        },
        other => expand_error_result(other),
    }
}

pub(crate) fn merge_needed_queries(batch: &mut Vec<PaneFactQuery>, queries: Vec<PaneFactQuery>) {
    for query in queries {
        if batch.len() >= PANE_FACT_QUERIES_MAX {
            break;
        }
        if !batch.contains(&query) {
            batch.push(query);
        }
    }
}

pub(crate) fn state_error_result(error: &StateError) -> CommandResult {
    CommandResult::Error(error.to_string().into_bytes())
}

pub(crate) fn prefixed(prefix: &[u8], suffix: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(prefix.len() + suffix.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(suffix);
    out
}

pub(crate) fn resolve_optional_name(
    ctx: &mut CommandContext<'_>,
    raw: Option<&[u8]>,
    session: Option<SessionId>,
    kind: &'static str,
    error_prefix: &[u8],
) -> Result<Option<Vec<u8>>, CommandResult> {
    match raw {
        Some(value) => expand_and_clean_name(ctx, value, session, kind, error_prefix).map(Some),
        None => Ok(None),
    }
}

pub(crate) fn expand_and_clean_name(
    ctx: &mut CommandContext<'_>,
    raw: &[u8],
    session: Option<SessionId>,
    kind: &'static str,
    error_prefix: &[u8],
) -> Result<Vec<u8>, CommandResult> {
    let target = match session {
        Some(id) => FormatTarget::from_defaults(ctx.state(), Some(id), None, None),
        None => FormatTarget::empty(),
    };
    let expanded = ctx
        .expand_format(raw, target)
        .map_err(expand_error_result)?;
    check_name_limit(kind, expanded.len()).map_err(CommandResult::Error)?;
    if !check_name(&expanded) {
        return Err(CommandResult::Error(prefixed(error_prefix, &expanded)));
    }
    let cleaned = clean_name(&expanded);
    check_name_limit(kind, cleaned.len()).map_err(CommandResult::Error)?;
    Ok(cleaned)
}

pub(crate) fn resolve_final_window_name(
    explicit: Option<Vec<u8>>,
    arguments: &[Vec<u8>],
) -> Result<Vec<u8>, CommandResult> {
    if let Some(name) = explicit {
        return Ok(name);
    }
    let derived = default_window_name(arguments);
    check_name_limit("window", derived.len()).map_err(CommandResult::Error)?;
    Ok(derived)
}
