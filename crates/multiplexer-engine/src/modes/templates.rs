use multiplexer_lang::{
    BLOCK_DEPTH_MAX, Command, CommandValue, ParseContext, ParseEnv, parse_string,
};
use multiplexer_modes::prompt::expand_template;

use crate::{
    expand::ExpandError,
    io::{PaneFactQuery, ResolvedFactValue},
    stores::Stores,
    variables::FormatTarget,
};

use super::CommandTemplate;

pub(crate) fn expand_with_stores_facts(
    stores: &Stores,
    template: &[u8],
    target: FormatTarget<'_>,
    resolved_facts: &[(PaneFactQuery, ResolvedFactValue)],
) -> Result<Vec<u8>, ExpandError> {
    expand_with_stores_facts_locals_tagged(
        stores,
        template,
        target,
        &[],
        resolved_facts,
        crate::format_jobs::FORMAT_TAG_NONE,
    )
}

pub(super) fn expand_with_stores_facts_locals_tagged(
    stores: &Stores,
    template: &[u8],
    target: FormatTarget<'_>,
    locals: &[(&[u8], &[u8])],
    resolved_facts: &[(PaneFactQuery, ResolvedFactValue)],
    job_tag: u32,
) -> Result<Vec<u8>, ExpandError> {
    let mut out = Vec::with_capacity(template.len());
    let mut refs = stores.store_refs();
    refs.resolved_facts = resolved_facts;
    refs.job_tag = job_tag;
    stores.format.borrow_mut().expand_into_with_locals(
        template,
        refs,
        target,
        locals,
        &[],
        stores.now_ms,
        &mut out,
    )?;
    Ok(out)
}

pub(crate) fn format_is_true(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes != b"0"
}

pub(crate) fn substitute_command_template(
    template: &CommandTemplate,
    answers: &[&[u8]],
    stores: &mut Stores,
) -> Result<(Vec<Command>, Vec<&'static str>), Vec<u8>> {
    match template {
        CommandTemplate::Text(raw) => {
            let expanded =
                expand_template(raw, answers).map_err(|err| err.to_string().into_bytes())?;
            parse_command_bytes(stores, &expanded)
        }
        CommandTemplate::Block(commands) => {
            let replaced = substitute_command_list(commands, answers)
                .map_err(|err| err.to_string().into_bytes())?;
            Ok((replaced, Vec::new()))
        }
    }
}

pub(crate) fn parse_command_bytes(
    stores: &mut Stores,
    bytes: &[u8],
) -> Result<(Vec<Command>, Vec<&'static str>), Vec<u8>> {
    let aliases = stores.command_aliases();
    parse_command_bytes_with_aliases(&aliases, &mut stores.parse_env, bytes)
}

pub(super) fn parse_command_bytes_with_aliases(
    aliases: &[multiplexer_lang::CommandAlias],
    parse_env: &mut ParseEnv,
    bytes: &[u8],
) -> Result<(Vec<Command>, Vec<&'static str>), Vec<u8>> {
    let parse_ctx = ParseContext {
        home: None,
        user_homes: &[],
        aliases,
        expand: None,
    };
    let outcome = parse_string(&parse_ctx, parse_env, bytes);
    let fixes: Vec<&'static str> = outcome
        .fixes
        .iter()
        .map(multiplexer_lang::ParseFix::quirk_id)
        .collect();
    match outcome.result {
        Ok(commands) => Ok((commands, fixes)),
        Err(diagnostic) => Err(diagnostic.message),
    }
}

pub(super) fn substitute_command_list(
    commands: &[Command],
    answers: &[&[u8]],
) -> Result<Vec<Command>, multiplexer_modes::prompt::PromptError> {
    let mut cloned = commands.to_vec();
    let mut current_level: Vec<&mut Command> = cloned.iter_mut().collect();
    for _ in 0..=BLOCK_DEPTH_MAX {
        if current_level.is_empty() {
            break;
        }
        let mut next_level: Vec<&mut Command> = Vec::new();
        for cmd in current_level {
            for flag in &mut cmd.flags {
                for val in &mut flag.values {
                    *val = expand_template(val, answers)?;
                }
            }
            for pos in &mut cmd.positionals {
                match pos {
                    CommandValue::Text(bytes) => {
                        *bytes = expand_template(bytes, answers)?;
                    }
                    CommandValue::Block(inner) => {
                        next_level.extend(inner.iter_mut());
                    }
                }
            }
        }
        current_level = next_level;
    }
    Ok(cloned)
}
