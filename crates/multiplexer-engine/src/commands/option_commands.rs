use std::mem;

use multiplexer_lang::{Command, CommandKind, CommandValue, EnvVisibility, ParseEnv, print_list};
use multiplexer_options::{
    ArrayKey, Fix, LimitError, MatchError, Node, OPTION_TABLE, OptionEntry, OptionSpec,
    OptionStore, OptionValue, OptionsHost, PaneId as OptPaneId, ResolvedSetOutcome,
    ResolvedSetResult, ScalarValue, SessionId as OptSessionId, Target, VALUE_BYTES_MAX,
    WindowId as OptWindowId, execute_resolved_set, is_user_name, match_option_name, search_builtin,
};
use multiplexer_state::{BorderStatus, PaneId, WindowId, environment::Visibility, find::FindState};
use multiplexer_text::{key::KeyFormat, push_display, vis};

use crate::{
    alerts, clients,
    commands::{check_allowed_flags, expand_error_result, prefixed},
    context::{CommandContext, CommandResult},
    deadline::DeadlineTag,
    hooks::{
        HOOK_DEPTH_MAX, HookMonitorSpec, HookState, QUIRK_SET_HOOK_R_CYCLE,
        parse_monitor_subscription,
    },
    io::{CompletionOutcome, ExecutableCheck, RequestKind},
    names,
    stores::{NameCheck, Stores},
    table::CommandRegistration,
    variables::FormatTarget,
};

const SHOW_HOOKS_MONITOR_TEMPLATE: &[u8] =
    b"#{option_name}:#{hook_monitor_target}:#{hook_monitor_format}";
const DIFF_HOOK_MONITORS_MAX: &str = "limit.hooks.monitors";
const DIFF_ZOOMED_OPTION_SKIPS_HIDDEN_PANES: &str = "server.zoomed-option-skips-hidden-panes";
pub(crate) const FALLBACK_SHELL: &[u8] = b"/bin/sh";
const NAME_CHECK_INTERVAL_MS: u64 = 500;

pub(crate) fn checkshell_local(paths: crate::stores::Paths, shell: &[u8]) -> bool {
    let path = clients::c_string_prefix(shell);
    if !paths.is_absolute(path) {
        return false;
    }
    let basename = match path
        .iter()
        .rposition(|&b| b == b'/' || paths == crate::stores::Paths::Windows && b == b'\\')
    {
        Some(pos) => &path[pos + 1..],
        None => path,
    };
    basename != b"tmux"
}

pub(crate) fn spawn_shell_needs_check(paths: crate::stores::Paths, raw: &[u8]) -> Option<Vec<u8>> {
    let path = clients::c_string_prefix(raw);
    if !checkshell_local(paths, path) || path == FALLBACK_SHELL {
        return None;
    }
    Some(path.to_vec())
}

pub(crate) fn checked_shell_outcome(
    candidate: Vec<u8>,
    outcome: &CompletionOutcome<'_>,
) -> Result<Vec<u8>, CommandResult> {
    match outcome {
        CompletionOutcome::Failed { reason } => Err(CommandResult::Error(reason.to_vec())),
        CompletionOutcome::ExecutableChecked { executable } => match executable {
            ExecutableCheck::Executable => Ok(candidate),
            ExecutableCheck::NotExecutable => Ok(FALLBACK_SHELL.to_vec()),
        },
        CompletionOutcome::Started { .. }
        | CompletionOutcome::JobFinished { .. }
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
        | CompletionOutcome::JobsReport { .. } => Err(CommandResult::Error(
            b"unexpected completion for executable check".to_vec(),
        )),
    }
}

pub(crate) fn with_checked_shell<F>(
    ctx: &mut CommandContext<'_>,
    raw: &[u8],
    finish: F,
) -> CommandResult
where
    F: FnOnce(&mut CommandContext<'_>, Result<Vec<u8>, CommandResult>) -> CommandResult
        + Send
        + 'static,
{
    let Some(candidate) = spawn_shell_needs_check(ctx.stores().paths, raw) else {
        return finish(ctx, Ok(FALLBACK_SHELL.to_vec()));
    };
    if !ctx.has_output_room(1) {
        return finish(
            ctx,
            Err(CommandResult::Error(
                crate::io::OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec(),
            )),
        );
    }
    CommandResult::Wait {
        request: RequestKind::CheckExecutable {
            path: candidate.clone(),
        },
        on_complete: Box::new(move |ctx, outcome| {
            let checked = checked_shell_outcome(candidate, outcome);
            finish(ctx, checked)
        }),
    }
}

pub(crate) const COMMANDS: &[CommandRegistration] = &[
    CommandRegistration {
        kind: CommandKind::SetOption,
        check_supported: Some(check_set_option),
        handler: exec_set_option,
    },
    CommandRegistration {
        kind: CommandKind::SetWindowOption,
        check_supported: Some(check_set_window_option),
        handler: exec_set_window_option,
    },
    CommandRegistration {
        kind: CommandKind::ShowOptions,
        check_supported: Some(check_show_options),
        handler: exec_show_options,
    },
    CommandRegistration {
        kind: CommandKind::ShowWindowOptions,
        check_supported: Some(check_show_window_options),
        handler: exec_show_window_options,
    },
    CommandRegistration {
        kind: CommandKind::SetHook,
        check_supported: Some(check_set_hook),
        handler: exec_set_hook,
    },
    CommandRegistration {
        kind: CommandKind::ShowHooks,
        check_supported: Some(check_show_hooks),
        handler: exec_show_hooks,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommandScopeKind {
    General,
    WindowOnly,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShowMode {
    Options,
    Hooks,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InheritMode {
    LocalOnly,
    IncludeInherited,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HookVisibility {
    ExcludeHooks,
    IncludeHooks,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueDisplay {
    NameAndValue,
    ValueOnly,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetWindowMode {
    LinkOnly,
    LinkOrRawWindow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuietMode {
    Report,
    Quiet,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowInheritance {
    Local,
    Inherited,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowValuePresence {
    Absent,
    Present,
}

#[derive(Clone, Copy)]
struct ScopeFlags<'a> {
    server: bool,
    pane: bool,
    window: bool,
    global: bool,
    command_scope: CommandScopeKind,
    target_text: Option<&'a [u8]>,
}

enum ScopeError {
    Message(Vec<u8>),
    InvalidOption,
}

struct ShowRow<'a> {
    owner: Node,
    entry: &'a OptionEntry,
    key: Option<ArrayKey>,
    inheritance: RowInheritance,
    presence: RowValuePresence,
}

struct EngineOptionsHost {
    valid_shells: Vec<Vec<u8>>,
    parse_env: ParseEnv,
}

impl OptionsHost for EngineOptionsHost {
    fn shell_valid(&self, path: &[u8]) -> bool {
        self.valid_shells.iter().any(|known| known == path)
    }

    fn parse_env_mut(&mut self) -> &mut ParseEnv {
        &mut self.parse_env
    }
}

fn check_set_option(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"aFgopqstuUw")
}

fn check_set_window_option(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"aFgoqtu")
}

fn check_show_options(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"AgFHpqstvw")
}

fn check_show_window_options(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"Fgvt")
}

fn check_set_hook(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"agpERTtuBw")
}

fn check_show_hooks(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"BFgptw")
}

fn exec_set_option(ctx: &mut CommandContext<'_>) -> CommandResult {
    exec_set(ctx, CommandScopeKind::General)
}

fn exec_set_window_option(ctx: &mut CommandContext<'_>) -> CommandResult {
    exec_set(ctx, CommandScopeKind::WindowOnly)
}

fn exec_set_hook(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.has_flag(b'E') {
        return exec_set_hook_event(ctx);
    }
    if ctx.has_flag(b'B') {
        return exec_set_hook_monitor(ctx);
    }
    if ctx.has_flag(b'R') {
        return exec_set_hook_run(ctx);
    }
    exec_set(ctx, CommandScopeKind::General)
}

fn exec_set_hook_event(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.positionals().is_empty() {
        return CommandResult::Error(b"missing argument".to_vec());
    }
    if ctx.positionals().len() != 1 {
        return CommandResult::Error(b"too many arguments".to_vec());
    }
    let first_raw = positional_bytes(&ctx.positionals()[0]);
    let format_target =
        FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let argument = match ctx.expand_format(&first_raw, format_target) {
        Ok(expanded) => expanded,
        Err(error) => return expand_error_result(error),
    };
    if argument.first() != Some(&b'@') {
        return CommandResult::Error(b"event name must start with @".to_vec());
    }
    ctx.schedule_fire_event(argument);
    CommandResult::Done
}

fn exec_set_hook_run(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(first_raw) = ctx.positionals().first().map(positional_bytes) else {
        return CommandResult::Error(b"missing argument".to_vec());
    };
    let format_target =
        FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let argument = match ctx.expand_format(&first_raw, format_target) {
        Ok(expanded) => expanded,
        Err(error) => return expand_error_result(error),
    };
    if ctx
        .hook_ctx()
        .active_hooks
        .iter()
        .any(|active| active.as_slice() == argument.as_slice())
        || ctx.hook_ctx().active_hooks.len() >= HOOK_DEPTH_MAX
    {
        ctx.record_difference(QUIRK_SET_HOOK_R_CYCLE);
        return CommandResult::Error(prefixed(b"recursive hook: ", &argument));
    }
    ctx.schedule_run_hook_now(argument);
    CommandResult::Done
}

fn exec_set_hook_monitor(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.positionals().len() > 1 {
        return CommandResult::Error(b"too many arguments".to_vec());
    }
    let raw_sub = ctx.flag_value(b'B').unwrap_or_default().to_vec();
    let target = option_target(ctx.state(), ctx.target(), TargetWindowMode::LinkOnly);
    let flags = scope_flags(ctx, CommandScopeKind::General);
    if ctx.has_flag(b'u') {
        let name =
            parse_monitor_subscription(&raw_sub).map_or_else(|| raw_sub.clone(), |spec| spec.name);
        if name.first() != Some(&b'@') {
            return CommandResult::Error(b"monitor hook name must start with @".to_vec());
        }
        let node = match scope_from_name(flags, target, &name) {
            Ok(node) => node,
            Err(error) => return scope_error_result(error, QuietMode::Report, Some(&name)),
        };
        let stores = ctx.stores_mut();
        let _ = stores
            .hooks
            .remove_monitor(node, &name, &mut stores.deadlines);
        return CommandResult::Done;
    }
    let Some(spec) = parse_monitor_subscription(&raw_sub) else {
        return CommandResult::Error(prefixed(b"invalid subscription: ", &raw_sub));
    };
    if spec.name.first() != Some(&b'@') {
        return CommandResult::Error(b"monitor hook name must start with @".to_vec());
    }
    let node = match scope_from_name(flags, target, &spec.name) {
        Ok(node) => node,
        Err(error) => return scope_error_result(error, QuietMode::Report, Some(&spec.name)),
    };
    if let Err(result) = apply_monitor_option_value(ctx, node, &spec.name) {
        return result;
    }
    if ctx.options().get_only(node, &spec.name).is_none()
        && let Err(limit) = ctx
            .options_mut()
            .set_user_string(node, &spec.name, Vec::new())
    {
        return record_option_limit_error(ctx, limit);
    }
    let session = match node {
        Node::Server | Node::GlobalSession | Node::GlobalWindow => None,
        Node::Session(_) | Node::Window(_) | Node::Pane(_) => ctx.target().session,
    };
    let truth_only = ctx.has_flag(b'T');
    let fallback_target = *ctx.target();
    let now_ms = ctx.now_ms();
    let stores = ctx.stores_mut();
    if let Err(message) = stores.hooks.set_monitor(
        node,
        spec,
        fallback_target,
        session,
        truth_only,
        now_ms,
        &mut stores.deadlines,
    ) {
        if message.starts_with(b"too many hook monitors") {
            ctx.record_difference(DIFF_HOOK_MONITORS_MAX);
        }
        return CommandResult::Error(message);
    }
    CommandResult::Done
}

fn apply_monitor_option_value(
    ctx: &mut CommandContext<'_>,
    node: Node,
    name: &[u8],
) -> Result<(), CommandResult> {
    let Some(raw) = ctx.positionals().first().map(positional_bytes) else {
        return Ok(());
    };
    let value = if ctx.has_flag(b'F') {
        let format_target =
            FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
        ctx.expand_format(&raw, format_target)
            .map_err(expand_error_result)?
    } else {
        raw
    };
    let existing = ctx.options().get_only(node, name).is_some();
    if ctx.has_flag(b'o') && existing {
        return Ok(());
    }
    let final_value = build_append_candidate(ctx, node, name, &value);
    if let Err(limit) = ctx.options_mut().set_user_string(node, name, final_value) {
        return Err(record_option_limit_error(ctx, limit));
    }
    push_option_changes(ctx, name);
    Ok(())
}

fn record_option_limit_error(ctx: &mut CommandContext<'_>, limit: LimitError) -> CommandResult {
    let fix = match limit {
        LimitError::TooManySessions { .. } => Fix::LimitSessions,
        LimitError::TooManyWindows { .. } => Fix::LimitWindows,
        LimitError::TooManyPanes { .. } => Fix::LimitPanes,
        LimitError::TooManyUserOptions { .. } => Fix::LimitUserOptions,
        LimitError::TooManyArrayItems { .. } => Fix::LimitArrayItems,
        LimitError::TooManyUserHooks { .. } => Fix::LimitUserHooks,
        LimitError::NameTooLong { .. } => Fix::LimitNameBytes,
        LimitError::ValueTooLong { .. } => Fix::LimitValueBytes,
    };
    ctx.record_difference(fix.quirk_id());
    CommandResult::Error(limit.to_bytes())
}

fn exec_show_options(ctx: &mut CommandContext<'_>) -> CommandResult {
    exec_show(ctx, ShowMode::Options, CommandScopeKind::General)
}

fn exec_show_window_options(ctx: &mut CommandContext<'_>) -> CommandResult {
    exec_show(ctx, ShowMode::Options, CommandScopeKind::WindowOnly)
}

fn exec_show_hooks(ctx: &mut CommandContext<'_>) -> CommandResult {
    exec_show(ctx, ShowMode::Hooks, CommandScopeKind::General)
}

fn exec_set(ctx: &mut CommandContext<'_>, command_scope: CommandScopeKind) -> CommandResult {
    let Some(first_raw) = ctx.positionals().first().map(positional_bytes) else {
        return CommandResult::Error(b"missing argument".to_vec());
    };
    let format_target =
        FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let argument = match ctx.expand_format(&first_raw, format_target) {
        Ok(expanded) => expanded,
        Err(error) => return expand_error_result(error),
    };
    let parsed = match match_option_name(&argument) {
        Ok(parsed) => parsed,
        Err(error) => return match_error_result(ctx, error, &argument),
    };
    let expanded_value = match expand_set_value(ctx, format_target) {
        Ok(value) => value,
        Err(result) => return result,
    };
    let window_mode =
        if ctx.command().kind == CommandKind::SetOption && ctx.has_flag(b'g') && ctx.has_flag(b'U')
        {
            TargetWindowMode::LinkOrRawWindow
        } else {
            TargetWindowMode::LinkOnly
        };
    let target = option_target(ctx.state(), ctx.target(), window_mode);
    let flags = scope_flags(ctx, command_scope);
    let resolved_node = scope_from_name(flags, target, &parsed.name).ok();
    let command = ctx.command().clone();
    if let Some(candidate) = default_shell_check_candidate(
        ctx,
        resolved_node,
        &parsed.name,
        parsed.key.as_ref(),
        expanded_value.as_deref(),
    ) {
        return wait_exec_set_shell_check(
            command,
            target,
            argument,
            expanded_value,
            resolved_node,
            parsed.name,
            parsed.key,
            candidate,
        );
    }
    finish_exec_set(
        ctx,
        &command,
        target,
        &argument,
        expanded_value.as_deref(),
        resolved_node,
        &parsed.name,
        parsed.key.as_ref(),
        Vec::new(),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "waits for host executable check before completing option set"
)]
fn wait_exec_set_shell_check(
    command: Command,
    target: Target,
    argument: Vec<u8>,
    expanded_value: Option<Vec<u8>>,
    resolved_node: Option<Node>,
    parsed_name: Vec<u8>,
    parsed_key: Option<ArrayKey>,
    candidate: Vec<u8>,
) -> CommandResult {
    let check_path = clients::c_string_prefix(&candidate).to_vec();
    CommandResult::Wait {
        request: RequestKind::CheckExecutable { path: check_path },
        on_complete: Box::new(move |ctx, outcome| match outcome {
            CompletionOutcome::Failed { reason } => CommandResult::Error(reason.to_vec()),
            CompletionOutcome::ExecutableChecked { executable } => {
                let valid_shells = match executable {
                    ExecutableCheck::Executable => vec![candidate],
                    ExecutableCheck::NotExecutable => Vec::new(),
                };
                finish_exec_set(
                    ctx,
                    &command,
                    target,
                    &argument,
                    expanded_value.as_deref(),
                    resolved_node,
                    &parsed_name,
                    parsed_key.as_ref(),
                    valid_shells,
                )
            }
            CompletionOutcome::Started { .. }
            | CompletionOutcome::JobFinished { .. }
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
            | CompletionOutcome::JobsReport { .. } => {
                CommandResult::Error(b"unexpected completion for executable check".to_vec())
            }
        }),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "completes option set after optional async default-shell check"
)]
fn finish_exec_set(
    ctx: &mut CommandContext<'_>,
    command: &Command,
    target: Target,
    argument: &[u8],
    expanded_value: Option<&[u8]>,
    resolved_node: Option<Node>,
    parsed_name: &[u8],
    parsed_key: Option<&ArrayKey>,
    valid_shells: Vec<Vec<u8>>,
) -> CommandResult {
    let should_push = should_push_after_set(ctx, resolved_node, parsed_name, parsed_key);
    let unsetting_whole = (ctx.has_flag(b'u') || ctx.has_flag(b'U')) && parsed_key.is_none();
    let outcome = run_options_execute(ctx, command, target, argument, expanded_value, valid_shells);
    for fix in &outcome.fixes {
        ctx.record_difference(fix.quirk_id());
    }
    match outcome.result {
        ResolvedSetResult::Ok { lines } => {
            for line in lines {
                ctx.print_line(line);
            }
            if unsetting_whole && let Some(node) = resolved_node {
                reset_unset_fire_records(ctx, node, parsed_name);
            }
            if should_push {
                push_option_changes(ctx, parsed_name);
            }
            CommandResult::Done
        }
        ResolvedSetResult::Error { message } => CommandResult::Error(message),
    }
}

fn reset_unset_fire_records(ctx: &mut CommandContext<'_>, node: Node, name: &[u8]) {
    ctx.hooks_mut().reset_fire_record(node, name);
    if ctx.has_flag(b'U')
        && let Node::Window(win_id) = node
    {
        for pane_id in ctx.collect_window_panes_scratch(WindowId::new(win_id.0)) {
            ctx.hooks_mut()
                .reset_fire_record(Node::Pane(OptPaneId(pane_id.raw())), name);
        }
    }
    let stores = ctx.stores_mut();
    stores
        .hooks
        .prune_unset_options(&stores.options, &mut stores.deadlines);
}

fn expand_set_value(
    ctx: &mut CommandContext<'_>,
    format_target: FormatTarget<'_>,
) -> Result<Option<Vec<u8>>, CommandResult> {
    let Some(raw) = ctx.positionals().get(1).map(positional_bytes) else {
        return Ok(None);
    };
    if !ctx.has_flag(b'F') {
        return Ok(Some(raw));
    }
    ctx.expand_format(&raw, format_target)
        .map(Some)
        .map_err(expand_error_result)
}

fn default_shell_check_candidate(
    ctx: &CommandContext<'_>,
    resolved_node: Option<Node>,
    name: &[u8],
    key: Option<&ArrayKey>,
    value: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let unsetting = ctx.has_flag(b'u') || ctx.has_flag(b'U');
    if unsetting || name != b"default-shell" || key.is_some() {
        return None;
    }
    let node = resolved_node?;
    if ctx.has_flag(b'o') && ctx.options().get_only(node, b"default-shell").is_some() {
        return None;
    }
    let raw = value?;
    let candidate = build_append_candidate(ctx, node, b"default-shell", raw);
    if u64::try_from(candidate.len()).unwrap_or(u64::MAX) > u64::from(VALUE_BYTES_MAX) {
        return None;
    }
    if !checkshell_local(ctx.stores().paths, &candidate) {
        return None;
    }
    Some(candidate)
}

fn build_append_candidate(
    ctx: &CommandContext<'_>,
    node: Node,
    name: &[u8],
    raw: &[u8],
) -> Vec<u8> {
    if ctx.has_flag(b'a')
        && let Some(entry) = ctx.options().get_only(node, name)
        && let OptionValue::Scalar(ScalarValue::String(old)) = &entry.value
    {
        let mut combined = Vec::with_capacity(old.len().saturating_add(raw.len()));
        combined.extend_from_slice(old);
        combined.extend_from_slice(raw);
        return combined;
    }
    raw.to_vec()
}

fn should_push_after_set(
    ctx: &CommandContext<'_>,
    resolved_node: Option<Node>,
    name: &[u8],
    key: Option<&ArrayKey>,
) -> bool {
    let Some(node) = resolved_node else {
        return false;
    };
    let local = ctx.options().get_only(node, name);
    let already_set = match (local, key) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(entry), Some(target_key)) => entry.array_get(target_key).is_some(),
    };
    if !ctx.has_flag(b'u') && ctx.has_flag(b'o') && already_set {
        return false;
    }
    if (ctx.has_flag(b'u') || ctx.has_flag(b'U')) && local.is_none() {
        return false;
    }
    true
}

fn run_options_execute(
    ctx: &mut CommandContext<'_>,
    command: &Command,
    target: Target,
    argument: &[u8],
    value: Option<&[u8]>,
    valid_shells: Vec<Vec<u8>>,
) -> ResolvedSetOutcome {
    let base_env = mem::replace(ctx.parse_env_mut(), ParseEnv::new());
    let mut seeded_env = base_env.clone();
    for entry in ctx.environment().global().iter() {
        if let Some(value) = entry.value {
            let visibility = match entry.visibility {
                Visibility::Visible => EnvVisibility::Public,
                Visibility::Hidden => EnvVisibility::Hidden,
            };
            if seeded_env
                .put(entry.name.to_vec(), value.to_vec(), visibility)
                .is_err()
            {
                break;
            }
        }
    }
    let seeded_snapshot = seeded_env.clone();
    let mut host = EngineOptionsHost {
        valid_shells,
        parse_env: seeded_env,
    };
    let outcome = execute_resolved_set(
        ctx.options_mut(),
        command,
        target,
        argument,
        value,
        &mut host,
    );
    if host.parse_env == seeded_snapshot {
        *ctx.parse_env_mut() = base_env;
    } else {
        *ctx.parse_env_mut() = host.parse_env;
    }
    outcome
}

struct ShowConfig<'a> {
    mode: ShowMode,
    command_scope: CommandScopeKind,
    target: Target,
    quiet: QuietMode,
    inherit: InheritMode,
    value_display: ValueDisplay,
    template: Option<&'a [u8]>,
}

fn exec_show(
    ctx: &mut CommandContext<'_>,
    mode: ShowMode,
    command_scope: CommandScopeKind,
) -> CommandResult {
    let target = option_target(ctx.state(), ctx.target(), TargetWindowMode::LinkOnly);
    let quiet = if ctx.has_flag(b'q') {
        QuietMode::Quiet
    } else {
        QuietMode::Report
    };
    let inherit = if ctx.has_flag(b'A') {
        InheritMode::IncludeInherited
    } else {
        InheritMode::LocalOnly
    };
    let value_display = if ctx.has_flag(b'v') {
        ValueDisplay::ValueOnly
    } else {
        ValueDisplay::NameAndValue
    };
    let template = ctx.flag_value(b'F').map(<[u8]>::to_vec);
    let config = ShowConfig {
        mode,
        command_scope,
        target,
        quiet,
        inherit,
        value_display,
        template: template.as_deref(),
    };
    let format_target =
        FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let Some(first_raw) = ctx.positionals().first().map(positional_bytes) else {
        return exec_show_all(ctx, &config, format_target);
    };
    let argument = match ctx.expand_format(&first_raw, format_target) {
        Ok(expanded) => expanded,
        Err(error) => return expand_error_result(error),
    };
    exec_show_named(ctx, &config, &argument, format_target)
}

fn exec_show_all(
    ctx: &mut CommandContext<'_>,
    config: &ShowConfig<'_>,
    format_target: FormatTarget<'_>,
) -> CommandResult {
    let flags = scope_flags(ctx, config.command_scope);
    let node = match scope_from_flags(flags, config.target) {
        Ok(node) => node,
        Err(error) => return scope_error_result(error, config.quiet, None),
    };
    if config.mode == ShowMode::Hooks && ctx.has_flag(b'B') {
        return exec_show_all_monitors(ctx, node, config.template, format_target);
    }
    let hook_visibility = if ctx.has_flag(b'H') {
        HookVisibility::IncludeHooks
    } else {
        HookVisibility::ExcludeHooks
    };
    let rendered = {
        let rows = collect_all_rows(
            ctx.options(),
            ctx.hooks(),
            node,
            config.mode,
            hook_visibility,
            config.inherit,
        );
        render_rows(
            ctx,
            &rows,
            config.mode,
            config.value_display,
            config.template,
            format_target,
        )
    };
    commit_rendered_show(ctx, rendered)
}

fn exec_show_all_monitors(
    ctx: &mut CommandContext<'_>,
    node: Node,
    template: Option<&[u8]>,
    format_target: FormatTarget<'_>,
) -> CommandResult {
    let tmpl = template.unwrap_or(SHOW_HOOKS_MONITOR_TEMPLATE);
    let mut lines = Vec::new();
    if let Some(tree) = ctx.options().tree(node) {
        for entry in tree.entries() {
            if let Some(spec) = ctx.hooks().monitor_spec(node, entry.name.as_bytes()) {
                match render_monitor_row(
                    ctx,
                    node,
                    entry.name.as_bytes(),
                    spec,
                    tmpl,
                    format_target,
                ) {
                    Ok(line) => lines.push(line),
                    Err(result) => return result,
                }
            }
        }
    }
    for line in lines {
        ctx.print_line(line);
    }
    CommandResult::Done
}

fn exec_show_named(
    ctx: &mut CommandContext<'_>,
    config: &ShowConfig<'_>,
    argument: &[u8],
    format_target: FormatTarget<'_>,
) -> CommandResult {
    let parsed = match match_option_name(argument) {
        Ok(parsed) => parsed,
        Err(error) => return match_error_result(ctx, error, argument),
    };
    let flags = scope_flags(ctx, config.command_scope);
    let node = match scope_from_name(flags, config.target, &parsed.name) {
        Ok(node) => node,
        Err(error) => return scope_error_result(error, config.quiet, Some(argument)),
    };
    let Some((owner, entry, inheritance)) =
        pick_entry(ctx.options(), node, &parsed.name, config.inherit)
    else {
        if is_user_name(&parsed.name) && config.quiet == QuietMode::Report {
            return CommandResult::Error(prefixed(b"invalid option: ", argument));
        }
        return CommandResult::Done;
    };
    if config.mode == ShowMode::Hooks && ctx.has_flag(b'B') {
        let tmpl = config.template.unwrap_or(SHOW_HOOKS_MONITOR_TEMPLATE);
        let line = if let Some(spec) = ctx.hooks().monitor_spec(owner, entry.name.as_bytes()) {
            match render_monitor_row(ctx, owner, entry.name.as_bytes(), spec, tmpl, format_target) {
                Ok(line) => Some(line),
                Err(result) => return result,
            }
        } else {
            None
        };
        if let Some(line) = line {
            ctx.print_line(line);
        }
        return CommandResult::Done;
    }
    let empty_array = parsed.key.is_none() && entry.is_array() && entry.array_items().is_empty();
    let effective_inheritance = if empty_array {
        RowInheritance::Local
    } else {
        inheritance
    };
    let mut rows = Vec::new();
    collect_entry_rows(owner, entry, parsed.key, effective_inheritance, &mut rows);
    let rendered = render_rows(
        ctx,
        &rows,
        config.mode,
        config.value_display,
        config.template,
        format_target,
    );
    commit_rendered_show(ctx, rendered)
}

fn render_monitor_row(
    ctx: &CommandContext<'_>,
    owner: Node,
    name: &[u8],
    spec: &HookMonitorSpec,
    tmpl: &[u8],
    format_target: FormatTarget<'_>,
) -> Result<Vec<u8>, CommandResult> {
    let value = spec.to_option_value();
    let target = spec.subject.format_target();
    let record = ctx.hooks().monitor_record(owner, name).unwrap_or_default();
    let mut fire_count_buf = Vec::new();
    let mut fire_time_buf = Vec::new();
    push_display(&mut fire_count_buf, record.fires);
    let fire_secs = record.last_time_ms.div_euclid(1_000);
    let mut locals: Vec<(&[u8], &[u8])> = Vec::with_capacity(15);
    locals.push((b"option_name", name));
    locals.push((b"option_value", &value));
    locals.push((b"option_value_only", b"0"));
    locals.push((b"option_is_parent", b"0"));
    locals.push((b"option_is_array", b"0"));
    locals.push((b"option_is_string", b"1"));
    locals.push((b"option_is_hook", b"1"));
    locals.push((b"option_is_user", b"1"));
    locals.push((b"option_has_value", b"1"));
    locals.push((b"option_array_key", b""));
    locals.push((b"option_has_array_key", b"0"));
    locals.push((b"hook_monitor_target", &target));
    locals.push((b"hook_monitor_format", &spec.template));
    locals.push((b"hook_fire_count", &fire_count_buf));
    if fire_secs != 0 {
        push_display(&mut fire_time_buf, fire_secs);
        locals.push((b"hook_fire_time", &fire_time_buf));
    }
    let mut expanded = Vec::new();
    ctx.expand_format_into_with_locals(tmpl, format_target, &locals, &mut expanded)
        .map_err(expand_error_result)?;
    Ok(expanded)
}

fn collect_all_rows<'a>(
    store: &'a OptionStore,
    hooks: &HookState,
    node: Node,
    mode: ShowMode,
    hook_visibility: HookVisibility,
    inherit: InheritMode,
) -> Vec<ShowRow<'a>> {
    let mut rows = Vec::new();
    if let Some(tree) = store.tree(node) {
        for entry in tree.entries() {
            if !entry.name.is_user() {
                continue;
            }
            let name = entry.name.as_bytes();
            let is_event =
                store.is_user_hook_registered(name) || hooks.monitor_spec(node, name).is_some();
            let show = match mode {
                ShowMode::Hooks => is_event,
                ShowMode::Options => !is_event || hook_visibility == HookVisibility::IncludeHooks,
            };
            if show {
                collect_entry_rows(node, entry, None, RowInheritance::Local, &mut rows);
            }
        }
    }
    for spec in OPTION_TABLE {
        if !spec_in_scope(spec, node) {
            continue;
        }
        let is_hook = spec.flags.is_hook();
        let show = match mode {
            ShowMode::Hooks => is_hook,
            ShowMode::Options => !is_hook || hook_visibility == HookVisibility::IncludeHooks,
        };
        if !show {
            continue;
        }
        if let Some((owner, entry, inheritance)) = pick_entry(store, node, spec.name, inherit) {
            collect_entry_rows(owner, entry, None, inheritance, &mut rows);
        }
    }
    rows
}

fn collect_entry_rows<'a>(
    owner: Node,
    entry: &'a OptionEntry,
    key: Option<ArrayKey>,
    inheritance: RowInheritance,
    rows: &mut Vec<ShowRow<'a>>,
) {
    if key.is_some() {
        rows.push(ShowRow {
            owner,
            entry,
            key,
            inheritance,
            presence: RowValuePresence::Present,
        });
        return;
    }
    if entry.is_array() {
        let items = entry.array_items();
        if items.is_empty() {
            rows.push(ShowRow {
                owner,
                entry,
                key: None,
                inheritance,
                presence: RowValuePresence::Absent,
            });
            return;
        }
        for item in items {
            rows.push(ShowRow {
                owner,
                entry,
                key: Some(item.key.clone()),
                inheritance,
                presence: RowValuePresence::Present,
            });
        }
        return;
    }
    rows.push(ShowRow {
        owner,
        entry,
        key: None,
        inheritance,
        presence: RowValuePresence::Present,
    });
}

struct RenderedShow {
    lines: Vec<Vec<u8>>,
    user1000_fix: bool,
}

const fn bool_local(flag: bool) -> &'static [u8] {
    if flag { b"1" } else { b"0" }
}

fn render_rows(
    ctx: &CommandContext<'_>,
    rows: &[ShowRow<'_>],
    mode: ShowMode,
    value_display: ValueDisplay,
    template: Option<&[u8]>,
    format_target: FormatTarget<'_>,
) -> Result<RenderedShow, CommandResult> {
    let mut lines = Vec::with_capacity(rows.len());
    let mut user1000_fix = false;
    let mut raw_value = Vec::new();
    for row in rows {
        if template.is_none()
            && row.presence == RowValuePresence::Absent
            && value_display == ValueDisplay::ValueOnly
        {
            continue;
        }
        raw_value.clear();
        if row.presence == RowValuePresence::Present {
            match row
                .entry
                .format_into(row.key.as_ref(), false, &mut raw_value)
            {
                KeyFormat::Formatted => {}
                KeyFormat::TruncatedInTmux => user1000_fix = true,
            }
        }
        let line = match template {
            Some(tmpl) => render_row_template(
                ctx,
                row,
                mode,
                value_display,
                &raw_value,
                tmpl,
                format_target,
            )?,
            None => format_default_line(row, &raw_value, value_display),
        };
        lines.push(line);
    }
    Ok(RenderedShow {
        lines,
        user1000_fix,
    })
}

fn render_row_template(
    ctx: &CommandContext<'_>,
    row: &ShowRow<'_>,
    mode: ShowMode,
    value_display: ValueDisplay,
    raw_value: &[u8],
    tmpl: &[u8],
    format_target: FormatTarget<'_>,
) -> Result<Vec<u8>, CommandResult> {
    let mut key_buf = Vec::new();
    if let Some(array_key) = &row.key {
        array_key.write_into(&mut key_buf);
    }
    let is_hook = row.entry.spec().is_some_and(|spec| spec.flags.is_hook());
    let is_user = row.entry.spec().is_none();
    let mut fire_count_buf = Vec::new();
    let mut fire_time_buf = Vec::new();
    let mut locals: Vec<(&[u8], &[u8])> = Vec::with_capacity(13);
    locals.push((b"option_name", row.entry.name.as_bytes()));
    locals.push((b"option_value", raw_value));
    locals.push((
        b"option_value_only",
        bool_local(value_display == ValueDisplay::ValueOnly),
    ));
    locals.push((
        b"option_is_parent",
        bool_local(row.inheritance == RowInheritance::Inherited),
    ));
    locals.push((b"option_is_array", bool_local(row.entry.is_array())));
    locals.push((b"option_is_string", bool_local(row.entry.is_string())));
    locals.push((b"option_is_hook", bool_local(is_hook)));
    locals.push((b"option_is_user", bool_local(is_user)));
    locals.push((
        b"option_has_value",
        bool_local(row.presence == RowValuePresence::Present),
    ));
    locals.push((b"option_array_key", &key_buf));
    locals.push((b"option_has_array_key", bool_local(row.key.is_some())));
    if mode == ShowMode::Hooks {
        let record = ctx
            .hooks()
            .fire_record(row.owner, row.entry.name.as_bytes());
        push_display(&mut fire_count_buf, record.fires);
        locals.push((b"hook_fire_count", &fire_count_buf));
        let fire_secs = record.last_time_ms.div_euclid(1_000);
        if fire_secs != 0 {
            push_display(&mut fire_time_buf, fire_secs);
            locals.push((b"hook_fire_time", &fire_time_buf));
        }
    }
    let mut expanded = Vec::new();
    ctx.expand_format_into_with_locals(tmpl, format_target, &locals, &mut expanded)
        .map_err(expand_error_result)?;
    Ok(expanded)
}

fn format_default_line(
    row: &ShowRow<'_>,
    raw_value: &[u8],
    value_display: ValueDisplay,
) -> Vec<u8> {
    if value_display == ValueDisplay::ValueOnly {
        return raw_value.to_vec();
    }
    let mut line = Vec::new();
    line.extend_from_slice(row.entry.name.as_bytes());
    if let Some(array_key) = &row.key {
        line.push(b'[');
        array_key.write_into(&mut line);
        line.push(b']');
    }
    if row.inheritance == RowInheritance::Inherited {
        line.push(b'*');
    }
    if row.presence == RowValuePresence::Present {
        line.push(b' ');
        if row.entry.is_string() {
            vis::escape_into(raw_value, &mut line);
        } else {
            line.extend_from_slice(raw_value);
        }
    }
    line
}

fn commit_rendered_show(
    ctx: &mut CommandContext<'_>,
    rendered: Result<RenderedShow, CommandResult>,
) -> CommandResult {
    match rendered {
        Ok(show) => {
            if show.user1000_fix {
                ctx.record_difference(Fix::User1000Truncated.quirk_id());
            }
            for line in show.lines {
                ctx.print_line(line);
            }
            CommandResult::Done
        }
        Err(result) => result,
    }
}

fn positional_bytes(value: &CommandValue) -> Vec<u8> {
    match value {
        CommandValue::Text(bytes) => bytes.clone(),
        CommandValue::Block(commands) => print_list(commands),
    }
}

fn option_target(
    state: &multiplexer_state::State,
    fs: &FindState,
    window_mode: TargetWindowMode,
) -> Target {
    let link_window = fs.link.and_then(|link| {
        state
            .window_link(link.session, link.index)
            .map(|resolved| OptWindowId(resolved.window.raw()))
    });
    let window = match window_mode {
        TargetWindowMode::LinkOnly => link_window,
        TargetWindowMode::LinkOrRawWindow => {
            link_window.or_else(|| fs.window.map(|id| OptWindowId(id.raw())))
        }
    };
    let session = fs
        .link
        .map(|link| link.session)
        .or(fs.session)
        .map(|id| OptSessionId(id.raw()));
    let pane = fs.pane.map(|id| OptPaneId(id.raw()));
    Target {
        session,
        window,
        pane,
    }
}

fn scope_flags<'a>(ctx: &'a CommandContext<'_>, command_scope: CommandScopeKind) -> ScopeFlags<'a> {
    ScopeFlags {
        server: ctx.has_flag(b's'),
        pane: ctx.has_flag(b'p'),
        window: ctx.has_flag(b'w'),
        global: ctx.has_flag(b'g'),
        command_scope,
        target_text: ctx.flag_value(b't'),
    }
}

fn scope_from_flags(flags: ScopeFlags<'_>, target: Target) -> Result<Node, ScopeError> {
    if flags.server {
        return Ok(Node::Server);
    }
    if flags.pane {
        return local_pane(flags.target_text, target);
    }
    if flags.window || flags.command_scope == CommandScopeKind::WindowOnly {
        return window_scope(flags, target);
    }
    session_scope(flags, target)
}

fn scope_from_name(flags: ScopeFlags<'_>, target: Target, name: &[u8]) -> Result<Node, ScopeError> {
    if is_user_name(name) {
        return scope_from_flags(flags, target);
    }
    let Some(row) = search_builtin(name) else {
        return Err(ScopeError::Message(prefixed(b"unknown option: ", name)));
    };
    let scopes = row.spec().scopes;
    if scopes.is_server() && !scopes.is_session() && !scopes.is_window() && !scopes.is_pane() {
        return Ok(Node::Server);
    }
    if !scopes.is_server() && scopes.is_session() && !scopes.is_window() && !scopes.is_pane() {
        return session_scope(flags, target);
    }
    if !scopes.is_server() && !scopes.is_session() && scopes.is_window() {
        if scopes.is_pane() && flags.pane {
            return local_pane(flags.target_text, target);
        }
        return window_scope(flags, target);
    }
    Err(ScopeError::InvalidOption)
}

fn session_scope(flags: ScopeFlags<'_>, target: Target) -> Result<Node, ScopeError> {
    if flags.global {
        return Ok(Node::GlobalSession);
    }
    match target.session {
        Some(id) => Ok(Node::Session(id)),
        None => Err(ScopeError::Message(missing_target_message(
            b"session",
            flags.target_text,
        ))),
    }
}

fn window_scope(flags: ScopeFlags<'_>, target: Target) -> Result<Node, ScopeError> {
    if flags.global {
        return Ok(Node::GlobalWindow);
    }
    match target.window {
        Some(id) => Ok(Node::Window(id)),
        None => Err(ScopeError::Message(missing_target_message(
            b"window",
            flags.target_text,
        ))),
    }
}

fn local_pane(target_text: Option<&[u8]>, target: Target) -> Result<Node, ScopeError> {
    match target.pane {
        Some(id) => Ok(Node::Pane(id)),
        None => Err(ScopeError::Message(missing_target_message(
            b"pane",
            target_text,
        ))),
    }
}

fn missing_target_message(kind: &[u8], target_text: Option<&[u8]>) -> Vec<u8> {
    let mut message = Vec::new();
    if let Some(text) = target_text {
        message.extend_from_slice(b"no such ");
        message.extend_from_slice(kind);
        message.extend_from_slice(b": ");
        message.extend_from_slice(text);
    } else {
        message.extend_from_slice(b"no current ");
        message.extend_from_slice(kind);
    }
    message
}

fn spec_in_scope(spec: &OptionSpec, node: Node) -> bool {
    match node {
        Node::Server => spec.scopes.is_server(),
        Node::GlobalSession | Node::Session(_) => spec.scopes.is_session(),
        Node::GlobalWindow | Node::Window(_) => spec.scopes.is_window(),
        Node::Pane(_) => spec.scopes.is_pane(),
    }
}

fn pick_entry<'a>(
    store: &'a OptionStore,
    node: Node,
    name: &[u8],
    inherit: InheritMode,
) -> Option<(Node, &'a OptionEntry, RowInheritance)> {
    if let Some(entry) = store.get_only(node, name) {
        return Some((node, entry, RowInheritance::Local));
    }
    match inherit {
        InheritMode::IncludeInherited => store
            .get(node, name)
            .map(|(owner, entry)| (owner, entry, RowInheritance::Inherited)),
        InheritMode::LocalOnly => None,
    }
}

fn match_error_result(
    ctx: &mut CommandContext<'_>,
    error: MatchError,
    argument: &[u8],
) -> CommandResult {
    if ctx.has_flag(b'q') {
        return CommandResult::Done;
    }
    if error == MatchError::Malformed {
        ctx.record_difference(Fix::MalformedKeyUninit.quirk_id());
    }
    let prefix: &[u8] = match error {
        MatchError::Ambiguous => b"ambiguous option: ",
        MatchError::Unknown | MatchError::Malformed => b"invalid option: ",
    };
    CommandResult::Error(prefixed(prefix, argument))
}

fn scope_error_result(
    error: ScopeError,
    quiet: QuietMode,
    argument: Option<&[u8]>,
) -> CommandResult {
    if quiet == QuietMode::Quiet {
        return CommandResult::Done;
    }
    match error {
        ScopeError::Message(message) => CommandResult::Error(message),
        ScopeError::InvalidOption => match argument {
            Some(arg) => CommandResult::Error(prefixed(b"invalid option: ", arg)),
            None => CommandResult::Error(b"invalid scope".to_vec()),
        },
    }
}

fn push_option_changes(ctx: &mut CommandContext<'_>, name: &[u8]) {
    if name == b"theme" || name.starts_with(b"dark-theme-") || name.starts_with(b"light-theme-") {
        effect_update_client_theme(ctx);
    }
    if name == b"automatic-rename" {
        effect_mark_automatic_rename(ctx);
    }
    if name == b"cursor-colour" || name == b"cursor-style" {
        effect_update_pane_default_cursor(ctx);
    }
    if name == b"fill-character" {
        effect_update_window_fill_cells(ctx);
    }
    if name == b"key-table" {
        effect_reset_client_key_tables(ctx);
    }
    if name == b"user-keys" {
        effect_rebuild_client_user_keys(ctx);
    }
    if name == b"status" || name == b"status-interval" {
        effect_restart_status_timers(ctx);
    }
    if is_scene_invalidation_option(name) {
        effect_invalidate_redraw_scenes(ctx);
    }
    if name == b"monitor-silence" {
        effect_reset_alerts(ctx);
    }
    if name == b"window-style" || name == b"window-active-style" {
        effect_mark_pane_style_and_theme_changed(ctx);
    }
    if is_user_name(name) {
        effect_mark_pane_style_changed(ctx);
    }
    if name == b"pane-colours" {
        effect_update_pane_palettes(ctx);
    }
    push_layout_and_tail_option_changes(ctx, name);
}

fn push_layout_and_tail_option_changes(ctx: &mut CommandContext<'_>, name: &[u8]) {
    let old_borders = if name == b"pane-border-status" {
        let mut windows = Vec::new();
        ctx.state().collect_windows(&mut windows);
        crate::small_sort::sort_unstable(&mut windows);
        windows
            .into_iter()
            .filter_map(|wid| Some((wid, ctx.state().window_border_status(wid)?)))
            .collect()
    } else {
        Vec::new()
    };
    if name == b"pane-base-index" || name == b"pane-border-status" {
        ctx.stores_mut().sync_all_window_layout_options();
    }
    if name == b"pane-border-lines" {
        ctx.stores_mut().sync_all_pane_layout_borders();
    }
    if name == b"pane-border-status"
        || name == b"pane-scrollbars"
        || name == b"pane-scrollbars-position"
    {
        effect_fix_pane_borders_and_scrollbars(ctx, &old_borders);
    }
    if name == b"pane-scrollbars" {
        effect_hide_pane_scrollbars(ctx);
    }
    if name == b"pane-scrollbars-style" {
        effect_update_pane_scrollbar_styles(ctx);
    }
    if name == b"codepoint-widths" {
        effect_update_codepoint_width_cache(ctx);
    }
    if name == b"input-buffer-size" {
        effect_update_input_buffer_size(ctx);
    }
    if name == b"history-limit" {
        effect_update_session_history_limit(ctx);
    }
    effect_update_status_cache(ctx);
    effect_recalculate_sizes(ctx);
    effect_redraw_clients(ctx);
}

fn is_scene_invalidation_option(name: &[u8]) -> bool {
    matches!(
        name,
        b"status"
            | b"status-position"
            | b"pane-border-indicators"
            | b"pane-border-lines"
            | b"pane-border-status"
            | b"pane-scrollbars"
            | b"pane-scrollbars-timeout"
            | b"pane-scrollbars-position"
            | b"pane-scrollbars-style"
    )
}

fn effect_update_client_theme(_ctx: &mut CommandContext<'_>) {}

fn effect_mark_automatic_rename(ctx: &mut CommandContext<'_>) {
    ctx.stores_mut().pending_automatic_rename = true;
}

pub(crate) fn apply_pending_automatic_rename(
    stores: &mut Stores,
    now_ms: u64,
) -> Vec<(WindowId, Vec<crate::io::PaneFactQuery>)> {
    if !stores.pending_automatic_rename {
        return Vec::new();
    }
    stores.pending_automatic_rename = false;
    let mut windows = Vec::new();
    stores.state.collect_windows(&mut windows);
    crate::small_sort::sort_unstable(&mut windows);
    let mut needed = Vec::new();
    for wid in windows {
        if let Err(queries) = try_automatic_rename_window(stores, wid, now_ms, &[]) {
            needed.push((wid, queries));
        }
    }
    needed
}

pub(crate) fn try_automatic_rename_window(
    stores: &mut Stores,
    wid: WindowId,
    now_ms: u64,
    resolved_facts: &[(crate::io::PaneFactQuery, crate::io::ResolvedFactValue)],
) -> Result<(), Vec<crate::io::PaneFactQuery>> {
    let Some((pane, renamed)) = expand_window_name(stores, wid, now_ms, resolved_facts)? else {
        return Ok(());
    };
    record_name_check(stores, wid, pane, now_ms);
    if let Some(raw) = renamed
        && let Some(cleaned) = names::clean_untrusted_name(&raw)
        && cleaned.len() <= multiplexer_state::NAME_BYTES_MAX
    {
        stores
            .state
            .rename_window(wid, cleaned)
            .expect("window exists and name is within limit");
    }
    Ok(())
}

fn automatic_rename_enabled(stores: &Stores, wid: WindowId) -> bool {
    stores
        .options
        .get(Node::Window(OptWindowId(wid.raw())), b"automatic-rename")
        .is_some_and(|(_, entry)| match entry.value {
            OptionValue::Scalar(ScalarValue::Flag(flag)) => flag,
            OptionValue::Scalar(ScalarValue::Number(num)) => num != 0,
            _ => false,
        })
}

fn expand_window_name(
    stores: &Stores,
    wid: WindowId,
    now_ms: u64,
    resolved_facts: &[(crate::io::PaneFactQuery, crate::io::ResolvedFactValue)],
) -> Result<Option<(PaneId, Option<Vec<u8>>)>, Vec<crate::io::PaneFactQuery>> {
    if !automatic_rename_enabled(stores, wid) {
        return Ok(None);
    }
    let Some(window) = stores.state.window(wid) else {
        return Ok(None);
    };
    let active_pane = window.active_pane;
    let node = Node::Window(OptWindowId(wid.raw()));
    let template = match stores.options.get(node, b"automatic-rename-format") {
        Some((_, entry)) => match &entry.value {
            OptionValue::Scalar(ScalarValue::String(bytes)) => bytes.clone(),
            _ => return Ok(None),
        },
        None => return Ok(None),
    };
    let mut target = FormatTarget::empty();
    target.window = Some(wid);
    target.pane = Some(active_pane);
    let mut expanded = Vec::new();
    let mut refs = stores.store_refs();
    refs.resolved_facts = resolved_facts;
    match stores.format.borrow_mut().expand_into_with_locals(
        &template,
        refs,
        target,
        &[],
        &[],
        now_ms,
        &mut expanded,
    ) {
        Ok(_) => {}
        Err(crate::expand::ExpandError::NeedFacts(queries)) => return Err(queries),
        Err(_) => return Ok(None),
    }
    if let Some(pos) = expanded.iter().position(|&b| b == 0) {
        expanded.truncate(pos);
    }
    if expanded.as_slice() == window.name {
        return Ok(Some((active_pane, None)));
    }
    Ok(Some((active_pane, Some(expanded))))
}

fn record_name_check(stores: &mut Stores, window: WindowId, pane: PaneId, now_ms: u64) {
    let Some(active_point) = stores.state.pane_detail(pane).map(|p| p.active_point) else {
        return;
    };
    let check = NameCheck {
        window,
        pane,
        active_point,
        checked_ms: now_ms,
    };
    stores
        .deadlines
        .cancel_matching(DeadlineTag::WindowNameCheck, window.raw());
    match stores.name_checks.iter_mut().find(|c| c.window == window) {
        Some(existing) => *existing = check,
        None => stores.name_checks.push(check),
    }
}

fn name_check_due_ms(stores: &Stores, check: &NameCheck) -> Option<u64> {
    let window = stores.state.window(check.window)?;
    let active_point = stores.state.pane_detail(window.active_pane)?.active_point;
    if (window.active_pane, active_point) == (check.pane, check.active_point)
        || !automatic_rename_enabled(stores, check.window)
    {
        return None;
    }
    Some(check.checked_ms.saturating_add(NAME_CHECK_INTERVAL_MS))
}

pub(crate) fn apply_due_name_checks(
    stores: &mut Stores,
    now_ms: u64,
) -> Vec<(WindowId, Vec<crate::io::PaneFactQuery>)> {
    stores
        .name_checks
        .retain(|check| stores.state.window(check.window).is_some());
    let mut needed = Vec::new();
    let mut index = 0;
    while let Some(check) = stores.name_checks.get(index).copied() {
        index += 1;
        let Some(due_ms) = name_check_due_ms(stores, &check) else {
            continue;
        };
        let tag = DeadlineTag::WindowNameCheck;
        stores.deadlines.cancel_matching(tag, check.window.raw());
        if now_ms < due_ms {
            let _ = stores.deadlines.arm(due_ms, tag, check.window.raw()).ok();
        } else if let Err(queries) = try_automatic_rename_window(stores, check.window, now_ms, &[])
        {
            needed.push((check.window, queries));
        }
    }
    needed
}

pub(crate) fn has_unsettled_name_check(stores: &Stores) -> bool {
    stores
        .name_checks
        .iter()
        .any(|check| name_check_due_ms(stores, check).is_some())
}

pub(crate) fn rename_waits_for_name_check(stores: &Stores, now_ms: u64) -> bool {
    stores.name_checks.iter().any(|check| {
        name_check_due_ms(stores, check).is_some_and(|due_ms| now_ms < due_ms)
            && !matches!(
                expand_window_name(stores, check.window, now_ms, &[]),
                Ok(None | Some((_, None)))
            )
    })
}

fn effect_update_pane_default_cursor(_ctx: &mut CommandContext<'_>) {}

fn effect_update_window_fill_cells(_ctx: &mut CommandContext<'_>) {}

fn effect_reset_client_key_tables(ctx: &mut CommandContext<'_>) {
    let now_ms = ctx.now_ms();
    let mut client_ids = Vec::new();
    ctx.state().collect_clients(&mut client_ids);
    let stores = ctx.stores_mut();
    for cid in client_ids {
        let session = stores.state.client(cid).and_then(|c| c.session);
        let table = clients::default_key_table(stores, session);
        if let Some(meta) = stores.client_meta_mut(cid) {
            meta.key_table.clone_from(&table);
            meta.repeating = false;
        }
        stores
            .modes
            .reset_client_key_table(cid, &table, now_ms, &mut stores.deadlines);
        let _ = stores.keys.ensure_empty_table(&table).ok();
    }
}

fn effect_rebuild_client_user_keys(_ctx: &mut CommandContext<'_>) {}

fn effect_restart_status_timers(ctx: &mut CommandContext<'_>) {
    let now_ms = ctx.now_ms();
    ctx.stores_mut().start_all_status_timers(now_ms);
}

fn effect_invalidate_redraw_scenes(_ctx: &mut CommandContext<'_>) {}

fn effect_reset_alerts(ctx: &mut CommandContext<'_>) {
    let now_ms = ctx.now_ms();
    alerts::reset_all_timers(ctx.stores_mut(), now_ms);
}

fn effect_mark_pane_style_and_theme_changed(_ctx: &mut CommandContext<'_>) {}

fn effect_mark_pane_style_changed(_ctx: &mut CommandContext<'_>) {}

fn effect_update_pane_palettes(_ctx: &mut CommandContext<'_>) {}

fn effect_fix_pane_borders_and_scrollbars(
    ctx: &mut CommandContext<'_>,
    old_borders: &[(WindowId, BorderStatus)],
) {
    let mut zoomed = crate::view::zoomed_window_reserves(ctx.stores());
    for (window, reserve) in &mut zoomed {
        if let Some(&(_, old_border)) = old_borders.iter().find(|&&(id, _)| id == *window) {
            reserve.status_row = crate::stores::status_row(old_border);
        }
    }
    let kept = crate::view::hidden_pane_rects(ctx.stores(), &zoomed);
    ctx.stores_mut().sync_all_window_layout_options();
    let zoomed = crate::view::zoomed_window_reserves(ctx.stores());
    if kept != crate::view::hidden_pane_rects(ctx.stores(), &zoomed) {
        ctx.record_difference(DIFF_ZOOMED_OPTION_SKIPS_HIDDEN_PANES);
    }
    for &(wid, old_border) in old_borders {
        let Some(new_border) = ctx.state().window_border_status(wid) else {
            continue;
        };
        let Ok(resized) = ctx
            .state_mut()
            .fix_window_panes_border_change(wid, old_border, new_border)
        else {
            continue;
        };
        for (pid, width, height) in resized {
            if ctx
                .emit_request(RequestKind::ResizePane {
                    pane: pid,
                    width,
                    height,
                })
                .is_err()
            {
                break;
            }
        }
    }
    fit_all_window_panes(ctx);
}

fn fit_all_window_panes(ctx: &mut CommandContext<'_>) {
    let mut windows = Vec::new();
    ctx.state().collect_windows(&mut windows);
    for window in windows {
        ctx.snapshot_window_pane_sizes(window);
        if ctx.state_mut().fit_window_panes(window).is_ok() {
            ctx.emit_resized_panes_live();
        }
    }
}

fn effect_hide_pane_scrollbars(_ctx: &mut CommandContext<'_>) {}

fn effect_update_pane_scrollbar_styles(ctx: &mut CommandContext<'_>) {
    let now_ms = ctx.now_ms();
    let zoomed = crate::view::zoomed_window_reserves(ctx.stores());
    let kept = crate::view::hidden_pane_rects(ctx.stores(), &zoomed);
    let mut panes = Vec::new();
    ctx.state().collect_pane_windows(&mut panes);
    for (pane, _) in panes {
        ctx.stores_mut().refresh_pane_scrollbar_size(now_ms, pane);
    }
    if kept != crate::view::hidden_pane_rects(ctx.stores(), &zoomed) {
        ctx.record_difference(DIFF_ZOOMED_OPTION_SKIPS_HIDDEN_PANES);
    }
    fit_all_window_panes(ctx);
}

fn effect_update_codepoint_width_cache(ctx: &mut CommandContext<'_>) {
    ctx.stores_mut().rebuild_codepoint_widths();
}

fn effect_update_input_buffer_size(_ctx: &mut CommandContext<'_>) {}

fn effect_update_session_history_limit(_ctx: &mut CommandContext<'_>) {}

fn effect_update_status_cache(_ctx: &mut CommandContext<'_>) {}

fn effect_recalculate_sizes(ctx: &mut CommandContext<'_>) {
    let (stores, output, next_req) = ctx.client_parts();
    clients::recalculate_sizes_now(stores, output, next_req, false);
}

fn effect_redraw_clients(ctx: &mut CommandContext<'_>) {
    ctx.stores_mut().mark_status_all_attached();
}
