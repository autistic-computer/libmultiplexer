use multiplexer_lang::{Command, CommandKind};

use crate::{
    commands::{check_allowed_flags, check_format_supported, cmd_flag_value, prefixed},
    context::{CommandContext, CommandResult},
    hooks::{self, WaitRequest, WakeError},
    table::CommandRegistration,
};

pub(crate) const COMMANDS: &[CommandRegistration] = &[CommandRegistration {
    kind: CommandKind::WaitFor,
    check_supported: Some(check_wait_for),
    handler: exec_wait_for,
}];

fn check_wait_for(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"EFLSUlvw")?;
    if let Some(filter) = cmd_flag_value(cmd, b'F') {
        check_format_supported(filter)?;
    }
    Ok(())
}

fn exec_wait_for(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(name) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"not enough arguments".to_vec());
    };
    if ctx.has_flag(b'E') {
        return exec_wait_for_event(ctx, name);
    }
    if ctx.has_flag(b'l') {
        return print_waiters(
            ctx,
            hooks::wait_channel_list(ctx.hooks(), ctx.state(), &name),
        );
    }
    if let Some(client_name) = ctx.flag_value(b'w').map(<[u8]>::to_vec) {
        return match ctx.wake_channel_waiter(&name, &client_name) {
            Ok(()) => CommandResult::Done,
            Err(reason) => CommandResult::NotBuilt(reason),
        };
    }
    if ctx.has_flag(b'S') {
        return match hooks::wait_channel_signal(ctx.hooks_mut(), &name) {
            Ok(()) => CommandResult::Done,
            Err(message) => CommandResult::Error(message),
        };
    }
    let has_client = ctx.has_client();
    if ctx.has_flag(b'L') {
        if !has_client {
            return CommandResult::Error(b"not able to lock".to_vec());
        }
        return match hooks::wait_channel_try_lock(ctx.hooks_mut(), &name) {
            Ok(true) => CommandResult::Done,
            Ok(false) => CommandResult::Park(WaitRequest::ChannelLock { name }),
            Err(message) => CommandResult::Error(message),
        };
    }
    if ctx.has_flag(b'U') {
        return match hooks::wait_channel_unlock(ctx.hooks_mut(), &name) {
            Ok(()) => CommandResult::Done,
            Err(message) => CommandResult::Error(message),
        };
    }
    if !has_client {
        return CommandResult::Error(b"not able to wait".to_vec());
    }
    match hooks::wait_channel_try_wait(ctx.hooks_mut(), &name) {
        Ok(true) => CommandResult::Done,
        Ok(false) => CommandResult::Park(WaitRequest::ChannelWait { name }),
        Err(message) => CommandResult::Error(message),
    }
}

fn print_waiters(
    ctx: &mut CommandContext<'_>,
    names: Result<Vec<Vec<u8>>, &'static str>,
) -> CommandResult {
    match names {
        Ok(lines) => {
            for line in lines {
                ctx.print_line(line);
            }
            CommandResult::Done
        }
        Err(reason) => CommandResult::NotBuilt(reason),
    }
}

fn exec_wait_for_event(ctx: &mut CommandContext<'_>, name: Vec<u8>) -> CommandResult {
    if !hooks::is_valid_event_name(&name) {
        return CommandResult::Error(prefixed(b"invalid event: ", &name));
    }
    if ctx.has_flag(b'l') {
        return print_waiters(ctx, hooks::wait_event_list(ctx.hooks(), ctx.state(), &name));
    }
    if let Some(client_name) = ctx.flag_value(b'w').map(<[u8]>::to_vec) {
        return match ctx.wake_event_waiter(&name, &client_name) {
            Ok(()) => CommandResult::Done,
            Err(WakeError::NotFound(message)) => CommandResult::Error(message),
            Err(WakeError::NameUnavailable(reason)) => CommandResult::NotBuilt(reason),
        };
    }
    let has_client = ctx.has_client();
    if !has_client {
        return CommandResult::Error(b"not able to wait".to_vec());
    }
    if let Err(message) = hooks::check_event_waiter_capacity(ctx.hooks()) {
        return CommandResult::Error(message);
    }
    let filter = ctx.flag_value(b'F').map(<[u8]>::to_vec);
    if let Some(template) = &filter
        && let Err(reason) = check_format_supported(template)
    {
        return CommandResult::NotBuilt(reason);
    }
    CommandResult::Park(WaitRequest::Event {
        name,
        filter,
        verbose: ctx.has_flag(b'v'),
    })
}
