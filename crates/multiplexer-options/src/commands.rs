use std::borrow::Cow;
use std::mem;

use multiplexer_lang::{
    Command, CommandKind, CommandValue, ParseContext, ParseEnv, ParseFix, parse_string,
    parse_strtonum, print_list,
};
use multiplexer_text::colour::Colour;
use multiplexer_text::glob;
use multiplexer_text::key::{KeyCode, KeyFormat, KeyParse};
use multiplexer_text::style;
use multiplexer_text::vis;

use crate::spec::{
    MatchError, OptionSpec, OptionType, RowId, is_user_name, match_option_name_ref, search_builtin,
};
use crate::store::{
    ARRAY_ITEMS_MAX, ArrayItem, ArrayKey, ArrayKeyRef, EntryName, LimitError, Node, OptionEntry,
    OptionStore, OptionValue, REGISTERED_USER_HOOKS_MAX, ScalarValue, Target, check_name_len,
    check_value_len, check_value_len_bytes, contains_subslice, default_entry, first_numeric_gap,
    insert_array_item, split_nonempty_parts,
};
use crate::table::OPTION_TABLE;

/// A recorded way this crate diverges from tmux on an option command.
///
/// Returned in [`CommandOutcome::fixes`] and [`ResolvedSetOutcome::fixes`]
/// when execution takes a bug fix, enforces one of this crate's bounds
/// (matching [`LimitError`]), or forwards a [`ParseFix`] while parsing a
/// command-valued option. Empty when behavior matches tmux.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fix {
    /// Rejected string check left the child tree untouched (tmux writes a
    /// local copy).
    FailedStringLocal,
    /// Rejected array write left the prior array intact (tmux keeps the
    /// valid prefix).
    FailedArrayPrefix,
    /// Malformed `[key]` reported `invalid option` (tmux reads an
    /// uninitialized flag).
    MalformedKeyUninit,
    /// `-U` on a window scope without a window returned an error (tmux
    /// crashes).
    UnsetPanesExit,
    /// Printed `User1000` in full (tmux truncates it to `User100` in an
    /// 8-byte buffer).
    User1000Truncated,
    LimitSessions,
    LimitWindows,
    LimitPanes,
    LimitUserOptions,
    LimitArrayItems,
    LimitUserHooks,
    LimitNameBytes,
    LimitValueBytes,
    /// A parser fix reported while parsing a command-valued option or hook.
    Parse(ParseFix),
}

impl Fix {
    /// Returns the stable identifier for this fix.
    ///
    /// For example, `"options.failed-string-local"`.
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::FailedStringLocal => "options.failed-string-local",
            Self::FailedArrayPrefix => "options.failed-array-prefix",
            Self::MalformedKeyUninit => "options.malformed-key-uninit",
            Self::UnsetPanesExit => "options.unset-panes-exit",
            Self::User1000Truncated => "options.user1000-truncated",
            Self::LimitSessions => "limit.options.sessions",
            Self::LimitWindows => "limit.options.windows",
            Self::LimitPanes => "limit.options.panes",
            Self::LimitUserOptions => "limit.options.user-options",
            Self::LimitArrayItems => "limit.options.array-items",
            Self::LimitUserHooks => "limit.options.user-hooks",
            Self::LimitNameBytes => "limit.options.name-bytes",
            Self::LimitValueBytes => "limit.options.value-bytes",
            Self::Parse(parse_fix) => parse_fix.quirk_id(),
        }
    }
}

const fn limit_fix(limit: LimitError) -> Fix {
    match limit {
        LimitError::TooManySessions { .. } => Fix::LimitSessions,
        LimitError::TooManyWindows { .. } => Fix::LimitWindows,
        LimitError::TooManyPanes { .. } => Fix::LimitPanes,
        LimitError::TooManyUserOptions { .. } => Fix::LimitUserOptions,
        LimitError::TooManyArrayItems { .. } => Fix::LimitArrayItems,
        LimitError::TooManyUserHooks { .. } => Fix::LimitUserHooks,
        LimitError::NameTooLong { .. } => Fix::LimitNameBytes,
        LimitError::ValueTooLong { .. } => Fix::LimitValueBytes,
    }
}

fn limit_outcome(limit: LimitError) -> CommandOutcome {
    CommandOutcome::error(limit.to_bytes(), vec![limit_fix(limit)])
}

/// Why [`execute`] declined to handle a command.
///
/// This crate manages option storage on scopes you already resolved; it does
/// not expand `#{...}` formats, track monitor hooks, or run hooks. A full
/// server handles those cases itself and can call [`execute_resolved_set`]
/// after expanding formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NotCoveredReason {
    /// Command is not one of the six option or hook commands.
    UnsupportedCommand,
    /// Option name has `#`, `set-* -F` value has `#`, or `show-*` uses `-F`.
    FormatExpansion,
    /// `set-hook -B` or `show-hooks -B` monitor hook command.
    MonitorHook,
    /// `set-hook -E` (with a valid `@` name) or `set-hook -R` runs a hook.
    HookExecution,
    /// Store holds a non-empty hook this command could trigger (see
    /// [`OptionStore::has_armed_hook`]).
    ArmedHook,
}

impl NotCoveredReason {
    /// Returns the kebab-case name of this reason.
    ///
    /// For example, `"format-expansion"`.
    pub const fn label(self) -> &'static str {
        match self {
            Self::UnsupportedCommand => "unsupported-command",
            Self::FormatExpansion => "format-expansion",
            Self::MonitorHook => "monitor-hook",
            Self::HookExecution => "hook-execution",
            Self::ArmedHook => "armed-hook",
        }
    }
}

/// Host callbacks used while running option commands.
///
/// This crate does no I/O, so checking `default-shell` against the filesystem
/// and supplying the parser environment for command-valued options come from
/// you.
pub trait OptionsHost {
    /// Returns `true` if `path` is an acceptable shell for `default-shell`.
    ///
    /// Returning `false` rejects `set-option default-shell` with
    /// `not a suitable shell: <path>`.
    fn shell_valid(&self, path: &[u8]) -> bool;

    /// Returns the parser environment used to parse command-valued options and
    /// hooks.
    fn parse_env_mut(&mut self) -> &mut ParseEnv;
}

/// Outcome of [`execute`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandResult {
    /// Command succeeded; `lines` holds output lines without trailing
    /// newlines.
    Ok { lines: Vec<Vec<u8>> },
    /// Command failed with tmux's error message as raw bytes (no trailing
    /// newline).
    Error { message: Vec<u8> },
    /// Command requires behavior outside this crate.
    NotCovered(NotCoveredReason),
}

/// Result and recorded [`Fix`] list returned by [`execute`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome {
    pub result: CommandResult,
    /// Deduplicated fixes triggered during execution; empty when matching
    /// tmux.
    pub fixes: Vec<Fix>,
}

/// Outcome of [`execute_resolved_set`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedSetResult {
    /// Command succeeded (`lines` is empty for set and unset operations).
    Ok { lines: Vec<Vec<u8>> },
    /// Command failed with tmux's error message as raw bytes (no trailing
    /// newline).
    Error { message: Vec<u8> },
}

/// Result and recorded [`Fix`] list returned by [`execute_resolved_set`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSetOutcome {
    pub result: ResolvedSetResult,
    /// Deduplicated fixes triggered during execution; empty when matching
    /// tmux.
    pub fixes: Vec<Fix>,
}

impl CommandOutcome {
    fn ok(lines: Vec<Vec<u8>>, fixes: Vec<Fix>) -> Self {
        Self {
            result: CommandResult::Ok { lines },
            fixes,
        }
    }

    fn error(message: Vec<u8>, fixes: Vec<Fix>) -> Self {
        Self {
            result: CommandResult::Error { message },
            fixes,
        }
    }

    fn not_covered(reason: NotCoveredReason) -> Self {
        Self {
            result: CommandResult::NotCovered(reason),
            fixes: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
struct ScopeFlags<'a> {
    server: bool,
    pane: bool,
    window: bool,
    global: bool,
    window_command: bool,
    target_text: Option<&'a [u8]>,
}

enum ScopeError {
    Message(Vec<u8>),
    InvalidOption,
}

struct ResolvedOption<'a> {
    node: Node,
    name: &'a [u8],
    key: Option<ArrayKeyRef<'a>>,
}

#[derive(Clone, Copy)]
enum SetMode {
    Set,
    Append,
}

enum ConvertOutcome<T> {
    Value(T, Vec<Fix>),
    Error(Vec<u8>, Vec<Fix>),
    Limit(LimitError, Vec<Fix>),
}

/// Run one parsed option or hook command against `store`.
///
/// Handles `set-option`, `set-window-option`, `set-hook`, `show-options`,
/// `show-window-options` and `show-hooks`. Any other [`CommandKind`] returns
/// [`CommandResult::NotCovered`] with [`NotCoveredReason::UnsupportedCommand`].
///
/// Scope flags (`-s`, `-g`, `-w`, `-p`) combine with the caller-resolved
/// `target`. For built-in options, the option's [`ScopeMask`] decides its
/// scope as in tmux. Rejected writes validate before mutating, leaving
/// `store` unchanged on error.
///
/// [`ScopeMask`]: crate::ScopeMask
///
/// Commands needing format expansion (`-F` or `#` in the option name), monitor
/// hooks (`-B`) or hook execution (`set-hook -E`/`-R`) return `NotCovered`
/// without mutating `store`. If no [`Fix`] was recorded and
/// [`OptionStore::has_armed_hook`] is `true` after running the command, this
/// function returns [`NotCoveredReason::ArmedHook`] even though any write to
/// `store` has already taken effect.
///
/// # Example
///
/// ```
/// use multiplexer_lang::{ParseContext, ParseEnv, parse_arguments};
/// use multiplexer_options::{
///     CommandResult, OptionStore, OptionsHost, SessionId, Startup, Target,
///     execute,
/// };
///
/// # struct Host(ParseEnv);
/// # impl OptionsHost for Host {
/// #     fn shell_valid(&self, path: &[u8]) -> bool { path == b"/bin/sh" }
/// #     fn parse_env_mut(&mut self) -> &mut ParseEnv { &mut self.0 }
/// # }
/// let mut store = OptionStore::try_new(&Startup {
///     shell: b"/bin/sh".to_vec(),
///     editor: None,
/// })?;
/// store.add_session(SessionId(0))?;
/// let mut host = Host(ParseEnv::new());
/// let target = Target { session: Some(SessionId(0)), ..Target::default() };
///
/// let set = parse_arguments(
///     &ParseContext::empty(),
///     host.parse_env_mut(),
///     &[b"set-option", b"-g", b"base-index", b"1"],
/// ).result.unwrap();
/// assert_eq!(
///     execute(&mut store, &set[0], target, &mut host).result,
///     CommandResult::Ok { lines: Vec::new() },
/// );
///
/// let show = parse_arguments(
///     &ParseContext::empty(),
///     host.parse_env_mut(),
///     &[b"show-options", b"-g", b"base-index"],
/// ).result.unwrap();
/// assert_eq!(
///     execute(&mut store, &show[0], target, &mut host).result,
///     CommandResult::Ok { lines: vec![b"base-index 1".to_vec()] },
/// );
/// # Ok::<(), multiplexer_options::LimitError>(())
/// ```
pub fn execute(
    store: &mut OptionStore,
    command: &Command,
    target: Target,
    host: &mut impl OptionsHost,
) -> CommandOutcome {
    let outcome = match command.kind {
        CommandKind::SetOption | CommandKind::SetWindowOption | CommandKind::SetHook => {
            execute_set(store, command, target, host)
        }
        CommandKind::ShowOptions | CommandKind::ShowWindowOptions | CommandKind::ShowHooks => {
            execute_show(store, command, target)
        }
        _ => return CommandOutcome::not_covered(NotCoveredReason::UnsupportedCommand),
    };
    if outcome.fixes.is_empty() && store.has_armed_hook() {
        return CommandOutcome::not_covered(NotCoveredReason::ArmedHook);
    }
    outcome
}

/// Run a set or unset option command with pre-expanded `argument` and `value`.
///
/// Use this when you have already expanded `-F` or `#` formats and handled
/// `set-hook -E`, `-B` and `-R`. Reads the command's kind and flags (`-a`,
/// `-g`, `-o`, `-p`, `-q`, `-s`, `-t`, `-u`, `-U`, `-w`) from `command` while
/// taking the option name (with optional `[key]`) from `argument` and its
/// value from `value` instead of `command.positionals`.
///
/// Unlike [`execute`], this never returns `NotCovered` and does not check
/// [`OptionStore::has_armed_hook`]. Rejected writes leave `store` unchanged.
///
/// # Example
///
/// ```
/// use multiplexer_lang::{ParseContext, ParseEnv, parse_arguments};
/// use multiplexer_options::{
///     Node, OptionStore, OptionValue, OptionsHost, ResolvedSetResult,
///     ScalarValue, Startup, Target, execute_resolved_set,
/// };
///
/// # struct Host(ParseEnv);
/// # impl OptionsHost for Host {
/// #     fn shell_valid(&self, _: &[u8]) -> bool { true }
/// #     fn parse_env_mut(&mut self) -> &mut ParseEnv { &mut self.0 }
/// # }
/// let mut store = OptionStore::try_new(&Startup {
///     shell: b"/bin/sh".to_vec(),
///     editor: None,
/// })?;
/// let mut host = Host(ParseEnv::new());
/// let cmd = parse_arguments(
///     &ParseContext::empty(),
///     host.parse_env_mut(),
///     &[b"set-option", b"-gF", b"@label", b"#{session_name}"],
/// ).result.unwrap();
///
/// let out = execute_resolved_set(
///     &mut store,
///     &cmd[0],
///     Target::default(),
///     b"@label",
///     Some(b"work"),
///     &mut host,
/// );
/// assert_eq!(out.result, ResolvedSetResult::Ok { lines: Vec::new() });
/// assert_eq!(
///     store.get_only(Node::GlobalSession, b"@label").unwrap().value,
///     OptionValue::Scalar(ScalarValue::String(b"work".to_vec())),
/// );
/// # Ok::<(), multiplexer_options::LimitError>(())
/// ```
pub fn execute_resolved_set(
    store: &mut OptionStore,
    command: &Command,
    target: Target,
    argument: &[u8],
    value: Option<&[u8]>,
    host: &mut impl OptionsHost,
) -> ResolvedSetOutcome {
    let outcome = execute_set_at(store, command, target, argument, value, host);
    let result = match outcome.result {
        CommandResult::Ok { lines } => ResolvedSetResult::Ok { lines },
        CommandResult::Error { message } => ResolvedSetResult::Error { message },
        CommandResult::NotCovered(_) => {
            unreachable!("execute_set_at never returns NotCovered")
        }
    };
    ResolvedSetOutcome {
        result,
        fixes: outcome.fixes,
    }
}

fn has_flag(command: &Command, flag: u8) -> bool {
    command
        .flags
        .binary_search_by_key(&flag, |entry| entry.flag)
        .is_ok_and(|index| command.flags[index].count > 0)
}

fn flag_value(command: &Command, flag: u8) -> Option<&[u8]> {
    command
        .flags
        .binary_search_by_key(&flag, |entry| entry.flag)
        .ok()
        .and_then(|index| command.flags[index].values.last().map(Vec::as_slice))
}

fn positional_bytes(value: &CommandValue) -> Cow<'_, [u8]> {
    match value {
        CommandValue::Text(bytes) => Cow::Borrowed(bytes.as_slice()),
        CommandValue::Block(commands) => Cow::Owned(print_list(commands)),
    }
}

fn scope_flags(command: &Command) -> ScopeFlags<'_> {
    ScopeFlags {
        server: has_flag(command, b's'),
        pane: has_flag(command, b'p'),
        window: has_flag(command, b'w'),
        global: has_flag(command, b'g'),
        window_command: matches!(
            command.kind,
            CommandKind::SetWindowOption | CommandKind::ShowWindowOptions
        ),
        target_text: flag_value(command, b't'),
    }
}

fn uses_format(command: &Command) -> bool {
    if command
        .positionals
        .first()
        .is_some_and(|arg| positional_bytes(arg).contains(&b'#'))
    {
        return true;
    }
    has_flag(command, b'F')
        && command
            .positionals
            .iter()
            .skip(1)
            .any(|arg| positional_bytes(arg).contains(&b'#'))
}

fn execute_set(
    store: &mut OptionStore,
    command: &Command,
    target: Target,
    host: &mut impl OptionsHost,
) -> CommandOutcome {
    if uses_format(command) {
        return CommandOutcome::not_covered(NotCoveredReason::FormatExpansion);
    }
    let is_hook_cmd = command.kind == CommandKind::SetHook;
    let positionals = &command.positionals;
    if is_hook_cmd && has_flag(command, b'E') {
        return execute_set_hook_event(positionals);
    }
    if is_hook_cmd && has_flag(command, b'B') {
        return CommandOutcome::not_covered(NotCoveredReason::MonitorHook);
    }
    let Some(first) = positionals.first() else {
        return CommandOutcome::error(b"missing argument".to_vec(), Vec::new());
    };
    if is_hook_cmd && has_flag(command, b'R') {
        return CommandOutcome::not_covered(NotCoveredReason::HookExecution);
    }
    let argument = positional_bytes(first);
    let value = positionals.get(1).map(positional_bytes);
    execute_set_at(store, command, target, &argument, value.as_deref(), host)
}

fn execute_set_hook_event(positionals: &[CommandValue]) -> CommandOutcome {
    match positionals {
        [] => CommandOutcome::error(b"missing argument".to_vec(), Vec::new()),
        [name] => {
            if is_user_name(&positional_bytes(name)) {
                CommandOutcome::not_covered(NotCoveredReason::HookExecution)
            } else {
                CommandOutcome::error(b"event name must start with @".to_vec(), Vec::new())
            }
        }
        _ => CommandOutcome::error(b"too many arguments".to_vec(), Vec::new()),
    }
}

fn execute_set_at(
    store: &mut OptionStore,
    command: &Command,
    target: Target,
    argument: &[u8],
    value: Option<&[u8]>,
    host: &mut impl OptionsHost,
) -> CommandOutcome {
    let quiet = has_flag(command, b'q');
    let resolved = match resolve_argument(command, target, argument) {
        Ok(resolved) => resolved,
        Err((message, fix)) => {
            if quiet {
                return CommandOutcome::ok(Vec::new(), Vec::new());
            }
            return CommandOutcome::error(message, fix.into_iter().collect());
        }
    };
    let effective_is_array = store
        .get(resolved.node, resolved.name)
        .is_some_and(|(_, entry)| entry.is_array());
    if resolved.key.is_some() && (is_user_name(resolved.name) || !effective_is_array) {
        return CommandOutcome::error(prefixed(b"not an array: ", argument), Vec::new());
    }
    if !has_flag(command, b'u') && has_flag(command, b'o') && is_already_set(store, &resolved) {
        if quiet {
            return CommandOutcome::ok(Vec::new(), Vec::new());
        }
        return CommandOutcome::error(prefixed(b"already set: ", argument), Vec::new());
    }
    if has_flag(command, b'u') || has_flag(command, b'U') {
        return execute_unset(store, command, target, &resolved, host);
    }
    let mode = if has_flag(command, b'a') {
        SetMode::Append
    } else {
        SetMode::Set
    };
    if is_user_name(resolved.name) {
        return execute_set_user(store, command, &resolved, value, mode);
    }
    let Some(row) = search_builtin(resolved.name) else {
        return CommandOutcome::error(prefixed(b"missing option ", resolved.name), Vec::new());
    };
    if effective_is_array {
        execute_set_array(store, resolved.node, row, resolved.key, value, mode, host)
    } else {
        execute_set_scalar(store, resolved.node, row, value, mode, host)
    }
}

fn is_already_set(store: &OptionStore, resolved: &ResolvedOption<'_>) -> bool {
    let Some(entry) = store.get_only(resolved.node, resolved.name) else {
        return false;
    };
    match resolved.key {
        None => true,
        Some(key) => entry.array_get_ref(key).is_some(),
    }
}

fn execute_unset(
    store: &mut OptionStore,
    command: &Command,
    target: Target,
    resolved: &ResolvedOption<'_>,
    host: &mut impl OptionsHost,
) -> CommandOutcome {
    let mut fixes = Vec::new();
    if has_flag(command, b'U') && is_window_scope(resolved.node) {
        let Some(window_id) = target.window else {
            let message = missing_target_message(b"window", flag_value(command, b't'));
            return CommandOutcome::error(message, vec![Fix::UnsetPanesExit]);
        };
        let panes = store.panes_in_window(window_id);
        for pane_id in panes {
            if let Err(limit) = unset_single(
                store,
                Node::Pane(pane_id),
                resolved.name,
                resolved.key,
                host,
                &mut fixes,
            ) {
                push_unique_fix(&mut fixes, limit_fix(limit));
                return CommandOutcome::error(limit.to_bytes(), fixes);
            }
        }
    }
    if let Err(limit) = unset_single(
        store,
        resolved.node,
        resolved.name,
        resolved.key,
        host,
        &mut fixes,
    ) {
        push_unique_fix(&mut fixes, limit_fix(limit));
        return CommandOutcome::error(limit.to_bytes(), fixes);
    }
    CommandOutcome::ok(Vec::new(), fixes)
}

fn unset_single(
    store: &mut OptionStore,
    node: Node,
    name: &[u8],
    key: Option<ArrayKeyRef<'_>>,
    host: &mut impl OptionsHost,
    fixes: &mut Vec<Fix>,
) -> Result<(), LimitError> {
    if let Some(target_key) = key {
        store.remove_array_item_ref(node, name, target_key);
        return Ok(());
    }
    let Some(row) = store.get_only(node, name).map(|entry| entry.name.row()) else {
        return Ok(());
    };
    if let (Node::Server | Node::GlobalSession | Node::GlobalWindow, Some(row_id)) = (node, row) {
        restore_root_default(store, node, row_id, host, fixes)
    } else {
        store.remove_entry(node, name);
        Ok(())
    }
}

fn restore_root_default(
    store: &mut OptionStore,
    node: Node,
    row: RowId,
    host: &mut impl OptionsHost,
    fixes: &mut Vec<Fix>,
) -> Result<(), LimitError> {
    let spec = row.spec();
    if spec.option_type == OptionType::Command && !spec.flags.is_array() {
        let text = spec.default_str.unwrap_or(b"");
        let commands = if text.is_empty() {
            Vec::new()
        } else {
            let aliases = store.parsed_command_aliases();
            let ctx = ParseContext {
                aliases: &aliases,
                ..ParseContext::empty()
            };
            let parsed = parse_string(&ctx, host.parse_env_mut(), text);
            for parse_fix in parsed.fixes.iter() {
                push_unique_fix(fixes, Fix::Parse(parse_fix));
            }
            let list = parsed.result.unwrap_or_default();
            let printed = print_list(&list);
            check_value_len(&printed)?;
            list
        };
        let entry = OptionEntry {
            name: EntryName::Builtin(row),
            value: OptionValue::Scalar(ScalarValue::Command(commands)),
        };
        store
            .upsert_entry(node, entry)
            .expect("restoring builtin default cannot exceed limit");
    } else {
        store
            .upsert_entry(node, default_entry(row))
            .expect("restoring builtin default cannot exceed limit");
    }
    Ok(())
}

fn execute_set_user(
    store: &mut OptionStore,
    command: &Command,
    resolved: &ResolvedOption<'_>,
    value: Option<&[u8]>,
    mode: SetMode,
) -> CommandOutcome {
    let Some(raw) = value else {
        return CommandOutcome::error(b"empty value".to_vec(), Vec::new());
    };
    if let Err(limit) = check_name_len(resolved.name.len()) {
        return limit_outcome(limit);
    }
    let old_slice = match (mode, store.get_only(resolved.node, resolved.name)) {
        (SetMode::Append, Some(existing)) => match &existing.value {
            OptionValue::Scalar(ScalarValue::String(old)) => old.as_slice(),
            _ => b"",
        },
        _ => b"",
    };
    let next_len = old_slice.len().saturating_add(raw.len());
    if let Err(limit) = check_value_len_bytes(next_len) {
        return limit_outcome(limit);
    }
    let register = command.kind == CommandKind::SetHook;
    if register && !store.can_register_user_hook(resolved.name) {
        return limit_outcome(LimitError::TooManyUserHooks {
            max: REGISTERED_USER_HOOKS_MAX,
        });
    }
    if let Err(limit) = store.can_upsert_user(resolved.node, resolved.name) {
        return limit_outcome(limit);
    }
    let next_text = if old_slice.is_empty() {
        raw.to_vec()
    } else {
        let mut combined = Vec::with_capacity(next_len);
        combined.extend_from_slice(old_slice);
        combined.extend_from_slice(raw);
        combined
    };
    let entry = OptionEntry {
        name: EntryName::User(resolved.name.to_vec()),
        value: OptionValue::Scalar(ScalarValue::String(next_text)),
    };
    store
        .upsert_entry(resolved.node, entry)
        .expect("user option capacity checked before upsert");
    if register {
        store
            .register_user_hook(resolved.name)
            .expect("user hook capacity checked before upsert");
    }
    CommandOutcome::ok(Vec::new(), Vec::new())
}

fn execute_set_scalar(
    store: &mut OptionStore,
    node: Node,
    row: RowId,
    value: Option<&[u8]>,
    mode: SetMode,
    host: &mut impl OptionsHost,
) -> CommandOutcome {
    let spec = row.spec();
    match spec.option_type {
        OptionType::String => execute_set_scalar_string(store, node, row, value, mode, host),
        OptionType::Flag => execute_set_flag(store, node, row, value),
        OptionType::Choice => execute_set_choice(store, node, row, value),
        OptionType::Number | OptionType::Key | OptionType::Colour | OptionType::Command => {
            execute_set_typed_scalar(store, node, row, value, host)
        }
    }
}

fn execute_set_scalar_string(
    store: &mut OptionStore,
    node: Node,
    row: RowId,
    value: Option<&[u8]>,
    mode: SetMode,
    host: &impl OptionsHost,
) -> CommandOutcome {
    let Some(raw) = value else {
        return CommandOutcome::error(b"empty value".to_vec(), Vec::new());
    };
    let spec = row.spec();
    let had_tree = store.tree(node).is_some();
    let local = store.get_only(node, spec.name);
    let had_local = local.is_some();
    let candidate = if let (SetMode::Append, Some(entry)) = (mode, local)
        && let OptionValue::Scalar(ScalarValue::String(old)) = &entry.value
    {
        let sep = spec.separator.unwrap_or(b"");
        let next_len = old
            .len()
            .saturating_add(sep.len())
            .saturating_add(raw.len());
        if let Err(limit) = check_value_len_bytes(next_len) {
            return limit_outcome(limit);
        }
        let mut combined = Vec::with_capacity(next_len);
        combined.extend_from_slice(old);
        combined.extend_from_slice(sep);
        combined.extend_from_slice(raw);
        Cow::Owned(combined)
    } else {
        if let Err(limit) = check_value_len_bytes(raw.len()) {
            return limit_outcome(limit);
        }
        Cow::Borrowed(raw)
    };
    if let Err(message) = check_string_value(spec, &candidate, host) {
        let fixes = if had_local || !had_tree {
            Vec::new()
        } else {
            vec![Fix::FailedStringLocal]
        };
        return CommandOutcome::error(message, fixes);
    }
    let entry = OptionEntry {
        name: EntryName::Builtin(row),
        value: OptionValue::Scalar(ScalarValue::String(candidate.into_owned())),
    };
    store
        .upsert_entry(node, entry)
        .expect("builtin scalar upsert cannot hit user limit");
    CommandOutcome::ok(Vec::new(), Vec::new())
}

fn execute_set_flag(
    store: &mut OptionStore,
    node: Node,
    row: RowId,
    value: Option<&[u8]>,
) -> CommandOutcome {
    let spec = row.spec();
    let text = value.unwrap_or(b"");
    let enabled = if text.is_empty() {
        match store.get(node, spec.name) {
            Some((
                _,
                OptionEntry {
                    value: OptionValue::Scalar(ScalarValue::Flag(cur)),
                    ..
                },
            )) => !*cur,
            _ => return CommandOutcome::error(prefixed(b"missing option ", spec.name), Vec::new()),
        }
    } else if text == b"1" || text.eq_ignore_ascii_case(b"on") || text.eq_ignore_ascii_case(b"yes")
    {
        true
    } else if text == b"0" || text.eq_ignore_ascii_case(b"off") || text.eq_ignore_ascii_case(b"no")
    {
        false
    } else {
        return CommandOutcome::error(prefixed(b"bad value: ", text), Vec::new());
    };
    let entry = OptionEntry {
        name: EntryName::Builtin(row),
        value: OptionValue::Scalar(ScalarValue::Flag(enabled)),
    };
    store
        .upsert_entry(node, entry)
        .expect("builtin scalar upsert cannot hit user limit");
    CommandOutcome::ok(Vec::new(), Vec::new())
}

fn execute_set_choice(
    store: &mut OptionStore,
    node: Node,
    row: RowId,
    value: Option<&[u8]>,
) -> CommandOutcome {
    let spec = row.spec();
    let choice = match value {
        Some(text) => match find_choice(spec, text) {
            Ok(index) => index,
            Err(message) => return CommandOutcome::error(message, Vec::new()),
        },
        None => match store.get(node, spec.name) {
            Some((
                _,
                OptionEntry {
                    value: OptionValue::Scalar(ScalarValue::Choice(current)),
                    ..
                },
            )) => {
                if *current < 2 {
                    u32::from(*current == 0)
                } else {
                    *current
                }
            }
            _ => return CommandOutcome::error(prefixed(b"missing option ", spec.name), Vec::new()),
        },
    };
    let entry = OptionEntry {
        name: EntryName::Builtin(row),
        value: OptionValue::Scalar(ScalarValue::Choice(choice)),
    };
    store
        .upsert_entry(node, entry)
        .expect("builtin scalar upsert cannot hit user limit");
    CommandOutcome::ok(Vec::new(), Vec::new())
}

fn execute_set_typed_scalar(
    store: &mut OptionStore,
    node: Node,
    row: RowId,
    value: Option<&[u8]>,
    host: &mut impl OptionsHost,
) -> CommandOutcome {
    let Some(text) = value else {
        return CommandOutcome::error(b"empty value".to_vec(), Vec::new());
    };
    let spec = row.spec();
    let mut fixes = Vec::new();
    let scalar = match spec.option_type {
        OptionType::Number => {
            match parse_strtonum(text, i64::from(spec.minimum), i64::from(spec.maximum)) {
                Ok(number) => ScalarValue::Number(number),
                Err(err) => {
                    let mut message = Vec::new();
                    message.extend_from_slice(b"value is ");
                    message.extend_from_slice(err.as_bytes());
                    message.extend_from_slice(b": ");
                    message.extend_from_slice(text);
                    return CommandOutcome::error(message, Vec::new());
                }
            }
        }
        OptionType::Key => match KeyCode::parse(text) {
            KeyParse::Key(code) => ScalarValue::Key(code),
            KeyParse::Unknown => {
                return CommandOutcome::error(prefixed(b"bad key: ", text), Vec::new());
            }
        },
        OptionType::Colour => match Colour::parse(text) {
            Some(colour) => ScalarValue::Colour(colour),
            None => return CommandOutcome::error(prefixed(b"bad colour: ", text), Vec::new()),
        },
        OptionType::Command => match parse_command_value(store, text, host) {
            ConvertOutcome::Value(scalar, cmd_fixes) => {
                fixes = cmd_fixes;
                scalar
            }
            ConvertOutcome::Error(message, cmd_fixes) => {
                return CommandOutcome::error(message, cmd_fixes);
            }
            ConvertOutcome::Limit(limit, mut cmd_fixes) => {
                push_unique_fix(&mut cmd_fixes, limit_fix(limit));
                return CommandOutcome::error(limit.to_bytes(), cmd_fixes);
            }
        },
        OptionType::String | OptionType::Flag | OptionType::Choice => {
            unreachable!("handled before typed scalar dispatch")
        }
    };
    let entry = OptionEntry {
        name: EntryName::Builtin(row),
        value: OptionValue::Scalar(scalar),
    };
    store
        .upsert_entry(node, entry)
        .expect("builtin scalar upsert cannot hit user limit");
    CommandOutcome::ok(Vec::new(), fixes)
}

fn execute_set_array(
    store: &mut OptionStore,
    node: Node,
    row: RowId,
    key: Option<ArrayKeyRef<'_>>,
    value: Option<&[u8]>,
    mode: SetMode,
    host: &mut impl OptionsHost,
) -> CommandOutcome {
    let Some(text) = value else {
        return CommandOutcome::error(b"empty value".to_vec(), Vec::new());
    };
    match key {
        Some(target_key) => execute_set_array_keyed(store, node, row, target_key, text, mode, host),
        None => execute_set_array_whole(store, node, row, text, mode, host),
    }
}

fn execute_set_array_keyed(
    store: &mut OptionStore,
    node: Node,
    row: RowId,
    key: ArrayKeyRef<'_>,
    text: &[u8],
    mode: SetMode,
    host: &mut impl OptionsHost,
) -> CommandOutcome {
    if let Err(limit) = check_name_len(key.byte_len()) {
        return limit_outcome(limit);
    }
    let spec = row.spec();
    let had_tree = store.tree(node).is_some();
    let existing_entry = store.get_only(node, spec.name);
    let had_local = existing_entry.is_some();
    let existing_val = existing_entry.and_then(|entry| entry.array_get_ref(key));
    if existing_val.is_none()
        && existing_entry.is_some_and(|entry| entry.array_items().len() >= ARRAY_ITEMS_MAX as usize)
    {
        return limit_outcome(LimitError::TooManyArrayItems {
            max: ARRAY_ITEMS_MAX,
        });
    }
    let converted = convert_array_item(store, spec, existing_val, text, mode, host);
    let (scalar, fixes) = match converted {
        ConvertOutcome::Value(scalar, fixes) => (scalar, fixes),
        ConvertOutcome::Limit(limit, mut fixes) => {
            push_unique_fix(&mut fixes, limit_fix(limit));
            return CommandOutcome::error(limit.to_bytes(), fixes);
        }
        ConvertOutcome::Error(message, mut fixes) => {
            if fixes.is_empty() && had_tree && !had_local {
                fixes.push(Fix::FailedArrayPrefix);
            }
            return CommandOutcome::error(message, fixes);
        }
    };
    if let Err(limit) = store.set_array_item(node, row, key.to_owned_key(), scalar) {
        let mut all_fixes = fixes;
        push_unique_fix(&mut all_fixes, limit_fix(limit));
        return CommandOutcome::error(limit.to_bytes(), all_fixes);
    }
    CommandOutcome::ok(Vec::new(), fixes)
}

fn execute_set_array_whole(
    store: &mut OptionStore,
    node: Node,
    row: RowId,
    text: &[u8],
    mode: SetMode,
    host: &mut impl OptionsHost,
) -> CommandOutcome {
    let spec = row.spec();
    let separator = spec.separator.unwrap_or(b" ,");
    let had_tree = store.tree(node).is_some();
    let existing_slice = store
        .get_only(node, spec.name)
        .map(OptionEntry::array_items);
    if matches!(mode, SetMode::Append)
        && existing_slice.is_some_and(|items| items.len() >= ARRAY_ITEMS_MAX as usize)
        && has_nonempty_part(text, separator)
    {
        return limit_outcome(LimitError::TooManyArrayItems {
            max: ARRAY_ITEMS_MAX,
        });
    }
    let mut candidate = match mode {
        SetMode::Append => existing_slice.map_or_else(Vec::new, <[ArrayItem]>::to_vec),
        SetMode::Set => Vec::new(),
    };
    let mut fixes = Vec::new();
    if !text.is_empty() {
        let step_outcome = if separator.is_empty() {
            push_whole_array_part(
                store,
                spec,
                existing_slice,
                had_tree,
                &mut candidate,
                &mut fixes,
                text,
                false,
                host,
            )
        } else {
            let mut failed = None;
            for part in split_nonempty_parts(text, separator) {
                failed = push_whole_array_part(
                    store,
                    spec,
                    existing_slice,
                    had_tree,
                    &mut candidate,
                    &mut fixes,
                    part,
                    true,
                    host,
                );
                if failed.is_some() {
                    break;
                }
            }
            failed
        };
        if let Some(outcome) = step_outcome {
            return outcome;
        }
    }
    let entry = OptionEntry {
        name: EntryName::Builtin(row),
        value: OptionValue::Array(candidate),
    };
    store
        .upsert_entry(node, entry)
        .expect("builtin array upsert cannot hit user limit");
    CommandOutcome::ok(Vec::new(), fixes)
}

fn has_nonempty_part(text: &[u8], separator: &[u8]) -> bool {
    !text.is_empty()
        && (separator.is_empty() || split_nonempty_parts(text, separator).next().is_some())
}

fn push_whole_array_part(
    store: &OptionStore,
    spec: &OptionSpec,
    existing_slice: Option<&[ArrayItem]>,
    had_tree: bool,
    candidate: &mut Vec<ArrayItem>,
    fixes: &mut Vec<Fix>,
    part: &[u8],
    stop_at_u32_max: bool,
    host: &mut impl OptionsHost,
) -> Option<CommandOutcome> {
    let gap = first_numeric_gap(candidate);
    if stop_at_u32_max && gap == u32::MAX {
        return None;
    }
    if candidate.len() >= ARRAY_ITEMS_MAX as usize {
        let limit = LimitError::TooManyArrayItems {
            max: ARRAY_ITEMS_MAX,
        };
        push_unique_fix(fixes, limit_fix(limit));
        return Some(CommandOutcome::error(limit.to_bytes(), mem::take(fixes)));
    }
    match convert_array_item(store, spec, None, part, SetMode::Set, host) {
        ConvertOutcome::Value(scalar, item_fixes) => {
            merge_fixes(fixes, &item_fixes);
            insert_array_item(candidate, ArrayKey::Index(gap), scalar)
                .expect("array capacity checked before insert");
            None
        }
        ConvertOutcome::Limit(limit, item_fixes) => {
            merge_fixes(fixes, &item_fixes);
            push_unique_fix(fixes, limit_fix(limit));
            Some(CommandOutcome::error(limit.to_bytes(), mem::take(fixes)))
        }
        ConvertOutcome::Error(message, item_fixes) => {
            merge_fixes(fixes, &item_fixes);
            if fixes.is_empty() && had_tree && existing_slice != Some(candidate.as_slice()) {
                fixes.push(Fix::FailedArrayPrefix);
            }
            Some(CommandOutcome::error(message, mem::take(fixes)))
        }
    }
}

fn convert_array_item(
    store: &OptionStore,
    spec: &OptionSpec,
    existing: Option<&ScalarValue>,
    text: &[u8],
    mode: SetMode,
    host: &mut impl OptionsHost,
) -> ConvertOutcome<ScalarValue> {
    match spec.option_type {
        OptionType::String => {
            let old_slice = match (mode, existing) {
                (SetMode::Append, Some(ScalarValue::String(old))) => old.as_slice(),
                _ => b"",
            };
            let next_len = old_slice.len().saturating_add(text.len());
            if let Err(limit) = check_value_len_bytes(next_len) {
                return ConvertOutcome::Limit(limit, Vec::new());
            }
            let next = if old_slice.is_empty() {
                text.to_vec()
            } else {
                let mut combined = Vec::with_capacity(next_len);
                combined.extend_from_slice(old_slice);
                combined.extend_from_slice(text);
                combined
            };
            ConvertOutcome::Value(ScalarValue::String(next), Vec::new())
        }
        OptionType::Colour => match Colour::parse(text) {
            Some(colour) => ConvertOutcome::Value(ScalarValue::Colour(colour), Vec::new()),
            None => ConvertOutcome::Error(prefixed(b"bad colour: ", text), Vec::new()),
        },
        OptionType::Command => parse_command_value(store, text, host),
        OptionType::Number | OptionType::Key | OptionType::Flag | OptionType::Choice => {
            ConvertOutcome::Error(b"wrong array type".to_vec(), Vec::new())
        }
    }
}

fn parse_command_value(
    store: &OptionStore,
    text: &[u8],
    host: &mut impl OptionsHost,
) -> ConvertOutcome<ScalarValue> {
    if let Err(limit) = check_value_len_bytes(text.len()) {
        return ConvertOutcome::Limit(limit, Vec::new());
    }
    let aliases = store.parsed_command_aliases();
    let ctx = ParseContext {
        aliases: &aliases,
        ..ParseContext::empty()
    };
    let parsed = parse_string(&ctx, host.parse_env_mut(), text);
    let fixes: Vec<Fix> = parsed.fixes.iter().map(Fix::Parse).collect();
    match parsed.result {
        Ok(commands) => {
            let printed = print_list(&commands);
            match check_value_len(&printed) {
                Ok(()) => ConvertOutcome::Value(ScalarValue::Command(commands), fixes),
                Err(limit) => ConvertOutcome::Limit(limit, fixes),
            }
        }
        Err(diagnostic) => ConvertOutcome::Error(diagnostic.message, fixes),
    }
}

fn check_string_value(
    spec: &OptionSpec,
    value: &[u8],
    host: &impl OptionsHost,
) -> Result<(), Vec<u8>> {
    if spec.name == b"default-shell" && !host.shell_valid(value) {
        return Err(prefixed(b"not a suitable shell: ", value));
    }
    if let Some(pattern) = spec.pattern {
        match glob::matches(pattern, value) {
            Ok(true) => {}
            Ok(false) | Err(glob::MatchError::StepLimit { .. }) => {
                return Err(prefixed(b"value is invalid: ", value));
            }
        }
    }
    if !contains_subslice(value, b"#{") {
        if spec.flags.is_style() && !style::is_valid(value) {
            return Err(prefixed(b"invalid style: ", value));
        }
        if spec.flags.is_colour() && !Colour::is_valid_option(value) {
            return Err(prefixed(b"invalid colour: ", value));
        }
    }
    Ok(())
}

fn find_choice(spec: &OptionSpec, value: &[u8]) -> Result<u32, Vec<u8>> {
    let mut found: Option<u32> = None;
    for (index, &choice) in spec.choices.iter().enumerate() {
        if choice == value {
            found = Some(u32::try_from(index).expect("choice index fits in u32"));
        }
    }
    found.ok_or_else(|| prefixed(b"unknown value: ", value))
}

fn execute_show(store: &OptionStore, command: &Command, target: Target) -> CommandOutcome {
    if has_flag(command, b'F') {
        return CommandOutcome::not_covered(NotCoveredReason::FormatExpansion);
    }
    if command.kind == CommandKind::ShowHooks && has_flag(command, b'B') {
        return CommandOutcome::not_covered(NotCoveredReason::MonitorHook);
    }
    if uses_format(command) {
        return CommandOutcome::not_covered(NotCoveredReason::FormatExpansion);
    }
    let quiet = has_flag(command, b'q');
    let Some(first) = command.positionals.first() else {
        let flags = scope_flags(command);
        return match scope_from_flags(flags, target) {
            Ok(node) => show_all(store, command, node),
            Err(ScopeError::Message(message)) => {
                if quiet {
                    CommandOutcome::ok(Vec::new(), Vec::new())
                } else {
                    CommandOutcome::error(message, Vec::new())
                }
            }
            Err(ScopeError::InvalidOption) => {
                if quiet {
                    CommandOutcome::ok(Vec::new(), Vec::new())
                } else {
                    CommandOutcome::error(b"invalid scope".to_vec(), Vec::new())
                }
            }
        };
    };
    let argument = positional_bytes(first);
    match resolve_argument(command, target, &argument) {
        Ok(resolved) => show_named(store, command, &argument, &resolved),
        Err((message, fix)) => {
            if quiet {
                CommandOutcome::ok(Vec::new(), Vec::new())
            } else {
                CommandOutcome::error(message, fix.into_iter().collect())
            }
        }
    }
}

fn show_named(
    store: &OptionStore,
    command: &Command,
    argument: &[u8],
    resolved: &ResolvedOption<'_>,
) -> CommandOutcome {
    let inherit = has_flag(command, b'A');
    let Some((entry, inherited)) = pick_entry(store, resolved.node, resolved.name, inherit) else {
        if is_user_name(resolved.name) && !has_flag(command, b'q') {
            return CommandOutcome::error(prefixed(b"invalid option: ", argument), Vec::new());
        }
        return CommandOutcome::ok(Vec::new(), Vec::new());
    };
    let empty_array = resolved.key.is_none() && entry.is_array() && entry.array_items().is_empty();
    let mut lines = Vec::new();
    let mut fixes = Vec::new();
    format_entry(
        entry,
        resolved.key,
        has_flag(command, b'v'),
        inherited && !empty_array,
        &mut lines,
        &mut fixes,
    );
    CommandOutcome::ok(lines, fixes)
}

fn show_all(store: &OptionStore, command: &Command, node: Node) -> CommandOutcome {
    let hooks_only = command.kind == CommandKind::ShowHooks;
    let include_hooks = has_flag(command, b'H');
    let value_only = has_flag(command, b'v');
    let inherit = has_flag(command, b'A');
    let mut lines = Vec::new();
    let mut fixes = Vec::new();
    if let Some(tree) = store.tree(node) {
        for entry in tree.entries() {
            if !entry.name.is_user() {
                continue;
            }
            let is_event = store.is_user_hook_registered(entry.name.as_bytes());
            let show = if hooks_only {
                is_event
            } else {
                !is_event || include_hooks
            };
            if show {
                format_entry(entry, None, value_only, false, &mut lines, &mut fixes);
            }
        }
    }
    for spec in OPTION_TABLE {
        if !spec_in_scope(spec, node) {
            continue;
        }
        let is_hook = spec.flags.is_hook();
        let show = if hooks_only {
            is_hook
        } else {
            !is_hook || include_hooks
        };
        if !show {
            continue;
        }
        if let Some((entry, inherited)) = pick_entry(store, node, spec.name, inherit) {
            format_entry(entry, None, value_only, inherited, &mut lines, &mut fixes);
        }
    }
    CommandOutcome::ok(lines, fixes)
}

fn pick_entry<'a>(
    store: &'a OptionStore,
    node: Node,
    name: &[u8],
    inherit: bool,
) -> Option<(&'a OptionEntry, bool)> {
    if let Some(entry) = store.get_only(node, name) {
        return Some((entry, false));
    }
    if inherit {
        store.get(node, name).map(|(_, entry)| (entry, true))
    } else {
        None
    }
}

fn format_entry(
    entry: &OptionEntry,
    key: Option<ArrayKeyRef<'_>>,
    value_only: bool,
    inherited: bool,
    lines: &mut Vec<Vec<u8>>,
    fixes: &mut Vec<Fix>,
) {
    if key.is_some() {
        let line = format_line(entry, key, value_only, inherited, true, fixes);
        lines.push(line);
        return;
    }
    if entry.is_array() {
        let items = entry.array_items();
        if items.is_empty() {
            if !value_only {
                let line = format_line(entry, None, false, inherited, false, fixes);
                lines.push(line);
            }
            return;
        }
        for item in items {
            let line = format_line(
                entry,
                Some(item.key.as_ref()),
                value_only,
                inherited,
                true,
                fixes,
            );
            lines.push(line);
        }
        return;
    }
    let line = format_line(entry, None, value_only, inherited, true, fixes);
    lines.push(line);
}

fn format_line(
    entry: &OptionEntry,
    key: Option<ArrayKeyRef<'_>>,
    value_only: bool,
    inherited: bool,
    has_value: bool,
    fixes: &mut Vec<Fix>,
) -> Vec<u8> {
    let mut raw_value = Vec::new();
    match entry.format_into_ref(key, false, &mut raw_value) {
        KeyFormat::Formatted => {}
        KeyFormat::TruncatedInTmux => push_unique_fix(fixes, Fix::User1000Truncated),
    }
    if value_only {
        return raw_value;
    }
    let mut line = Vec::new();
    line.extend_from_slice(entry.name.as_bytes());
    if let Some(array_key) = key {
        line.push(b'[');
        array_key.write_into(&mut line);
        line.push(b']');
    }
    if inherited {
        line.push(b'*');
    }
    if has_value {
        line.push(b' ');
        if entry.is_string() {
            vis::escape_into(&raw_value, &mut line);
        } else {
            line.extend_from_slice(&raw_value);
        }
    }
    line
}

fn push_unique_fix(fixes: &mut Vec<Fix>, fix: Fix) {
    if !fixes.contains(&fix) {
        fixes.push(fix);
    }
}

fn merge_fixes(target: &mut Vec<Fix>, source: &[Fix]) {
    for &fix in source {
        push_unique_fix(target, fix);
    }
}

fn resolve_argument<'a>(
    command: &Command,
    target: Target,
    argument: &'a [u8],
) -> Result<ResolvedOption<'a>, (Vec<u8>, Option<Fix>)> {
    let parsed = match match_option_name_ref(argument) {
        Ok(parsed) => parsed,
        Err(MatchError::Ambiguous) => {
            return Err((prefixed(b"ambiguous option: ", argument), None));
        }
        Err(MatchError::Unknown) => {
            return Err((prefixed(b"invalid option: ", argument), None));
        }
        Err(MatchError::Malformed) => {
            return Err((
                prefixed(b"invalid option: ", argument),
                Some(Fix::MalformedKeyUninit),
            ));
        }
    };
    let flags = scope_flags(command);
    let node = match scope_from_name(flags, target, parsed.name) {
        Ok(node) => node,
        Err(ScopeError::Message(message)) => return Err((message, None)),
        Err(ScopeError::InvalidOption) => {
            return Err((prefixed(b"invalid option: ", argument), None));
        }
    };
    Ok(ResolvedOption {
        node,
        name: parsed.name,
        key: parsed.key,
    })
}

fn scope_from_flags(flags: ScopeFlags<'_>, target: Target) -> Result<Node, ScopeError> {
    if flags.server {
        return Ok(Node::Server);
    }
    if flags.pane {
        return local_pane(flags.target_text, target);
    }
    if flags.window || flags.window_command {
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

fn is_window_scope(node: Node) -> bool {
    matches!(node, Node::GlobalWindow | Node::Window(_))
}

fn prefixed(prefix: &[u8], suffix: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(prefix.len().saturating_add(suffix.len()));
    message.extend_from_slice(prefix);
    message.extend_from_slice(suffix);
    message
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::path::Path;
    use std::process::{self, Command as ProcessCommand};

    use multiplexer_lang::{CommandFlag, parse_arguments};

    use super::*;
    use crate::store::{
        ARRAY_ITEMS_MAX, NAME_BYTES_MAX, PANES_MAX, PaneId, REGISTERED_USER_HOOKS_MAX,
        SESSIONS_MAX, SessionId, Startup, USER_OPTIONS_PER_TREE_MAX, VALUE_BYTES_MAX, WINDOWS_MAX,
        WindowId,
    };

    struct TestHost {
        shells: Vec<Vec<u8>>,
        env: ParseEnv,
    }

    impl OptionsHost for TestHost {
        fn shell_valid(&self, path: &[u8]) -> bool {
            self.shells.iter().any(|candidate| candidate == path)
        }

        fn parse_env_mut(&mut self) -> &mut ParseEnv {
            &mut self.env
        }
    }

    fn setup_world() -> (OptionStore, TestHost) {
        let mut store = OptionStore::try_new(&Startup {
            shell: b"/bin/sh".to_vec(),
            editor: None,
        })
        .unwrap();
        store.add_session(SessionId(0)).unwrap();
        store.add_window(WindowId(0)).unwrap();
        store.add_pane(PaneId(0), WindowId(0)).unwrap();
        let host = TestHost {
            shells: vec![b"/bin/sh".to_vec()],
            env: ParseEnv::new(),
        };
        (store, host)
    }

    fn run(
        store: &mut OptionStore,
        host: &mut TestHost,
        target: Target,
        argv: &[&[u8]],
    ) -> CommandOutcome {
        let aliases = store.parsed_command_aliases();
        let ctx = ParseContext {
            aliases: &aliases,
            ..ParseContext::empty()
        };
        let parsed = parse_arguments(&ctx, host.parse_env_mut(), argv);
        let commands = parsed.result.unwrap();
        assert_eq!(commands.len(), 1);
        execute(store, &commands[0], target, host)
    }

    fn make_set_command(flags: &[u8], positionals: &[&[u8]]) -> Command {
        let mut sorted: Vec<u8> = flags.to_vec();
        sorted.sort_unstable();
        let cmd_flags = sorted
            .into_iter()
            .map(|flag| CommandFlag {
                flag,
                count: 1,
                missing_first: false,
                values: Vec::new(),
            })
            .collect();
        let pos = positionals
            .iter()
            .map(|bytes| CommandValue::Text((*bytes).to_vec()))
            .collect();
        Command {
            kind: CommandKind::SetOption,
            file: None,
            line: 0,
            group: 0,
            flags: cmd_flags,
            positionals: pos,
        }
    }

    #[test]
    fn fix_failed_string_local_leaves_child_tree_unchanged() {
        let (mut store, mut host) = setup_world();
        let target = Target {
            session: Some(SessionId(0)),
            window: Some(WindowId(0)),
            pane: Some(PaneId(0)),
        };
        let outcome = run(
            &mut store,
            &mut host,
            target,
            &[
                b"set-option",
                b"-t",
                b"$0",
                b"status-left-style",
                b"notastyle",
            ],
        );
        assert_eq!(
            outcome.result,
            CommandResult::Error {
                message: b"invalid style: notastyle".to_vec()
            }
        );
        assert_eq!(outcome.fixes, vec![Fix::FailedStringLocal]);
        assert!(
            store
                .get_only(Node::Session(SessionId(0)), b"status-left-style")
                .is_none()
        );
        let show = run(
            &mut store,
            &mut host,
            target,
            &[b"show-options", b"-t", b"$0", b"status-left-style"],
        );
        assert_eq!(show.result, CommandResult::Ok { lines: Vec::new() });
    }

    #[test]
    fn fix_failed_array_prefix_preserves_original_array() {
        let (mut store, mut host) = setup_world();
        let target = Target {
            session: Some(SessionId(0)),
            window: Some(WindowId(0)),
            pane: Some(PaneId(0)),
        };
        let first = run(
            &mut store,
            &mut host,
            target,
            &[
                b"set-option",
                b"-p",
                b"-t",
                b"%0",
                b"pane-colours",
                b"green",
            ],
        );
        assert_eq!(first.result, CommandResult::Ok { lines: Vec::new() });
        assert!(first.fixes.is_empty());

        let failed = run(
            &mut store,
            &mut host,
            target,
            &[
                b"set-option",
                b"-p",
                b"-t",
                b"%0",
                b"pane-colours",
                b"red,bogus,cyan",
            ],
        );
        assert_eq!(
            failed.result,
            CommandResult::Error {
                message: b"bad colour: bogus".to_vec()
            }
        );
        assert_eq!(failed.fixes, vec![Fix::FailedArrayPrefix]);

        let show = run(
            &mut store,
            &mut host,
            target,
            &[b"show-options", b"-p", b"-t", b"%0", b"pane-colours"],
        );
        assert_eq!(
            show.result,
            CommandResult::Ok {
                lines: vec![b"pane-colours[0] green".to_vec()]
            }
        );
    }

    #[test]
    fn fix_malformed_key_uninit_reports_invalid_option() {
        let (mut store, mut host) = setup_world();
        let target = Target::default();
        let before = store.clone();
        let outcome = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-s", b"user-keys[]", b"a"],
        );
        assert_eq!(
            outcome.result,
            CommandResult::Error {
                message: b"invalid option: user-keys[]".to_vec()
            }
        );
        assert_eq!(outcome.fixes, vec![Fix::MalformedKeyUninit]);
        assert_eq!(store, before);
    }

    #[test]
    fn fix_unset_panes_exit_returns_missing_window_error() {
        let (mut store, mut host) = setup_world();
        let target = Target {
            session: Some(SessionId(0)),
            window: None,
            pane: None,
        };
        let set_pane = run(
            &mut store,
            &mut host,
            Target {
                session: Some(SessionId(0)),
                window: Some(WindowId(0)),
                pane: Some(PaneId(0)),
            },
            &[b"set-option", b"-p", b"-t", b"%0", b"@ping", b"1"],
        );
        assert_eq!(set_pane.result, CommandResult::Ok { lines: Vec::new() });
        let before = store.clone();

        let with_target = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-gwU", b"-t", b"@999", b"@ping"],
        );
        assert_eq!(
            with_target.result,
            CommandResult::Error {
                message: b"no such window: @999".to_vec()
            }
        );
        assert_eq!(with_target.fixes, vec![Fix::UnsetPanesExit]);
        assert_eq!(store, before);

        let without_target = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-gU", b"allow-rename"],
        );
        assert_eq!(
            without_target.result,
            CommandResult::Error {
                message: b"no current window".to_vec()
            }
        );
        assert_eq!(without_target.fixes, vec![Fix::UnsetPanesExit]);
        assert_eq!(store, before);
    }

    #[test]
    fn fix_user1000_truncated_prints_full_name() {
        let (mut store, mut host) = setup_world();
        let target = Target::default();
        let set = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-g", b"prefix", b"User1000"],
        );
        assert_eq!(set.result, CommandResult::Ok { lines: Vec::new() });
        assert!(set.fixes.is_empty());

        let show = run(
            &mut store,
            &mut host,
            target,
            &[b"show-options", b"-g", b"prefix"],
        );
        assert_eq!(
            show.result,
            CommandResult::Ok {
                lines: vec![b"prefix User1000".to_vec()]
            }
        );
        assert_eq!(show.fixes, vec![Fix::User1000Truncated]);
    }

    #[test]
    fn parses_command_options_and_hooks() {
        let (mut store, mut host) = setup_world();
        let target = Target {
            session: Some(SessionId(0)),
            window: Some(WindowId(0)),
            pane: Some(PaneId(0)),
        };
        let set_cmd = run(
            &mut store,
            &mut host,
            target,
            &[
                b"set-option",
                b"-s",
                b"default-client-command",
                b"set -g status on",
            ],
        );
        assert_eq!(set_cmd.result, CommandResult::Ok { lines: Vec::new() });
        assert!(set_cmd.fixes.is_empty());

        let show_cmd = run(
            &mut store,
            &mut host,
            target,
            &[b"show-options", b"-s", b"default-client-command"],
        );
        assert_eq!(
            show_cmd.result,
            CommandResult::Ok {
                lines: vec![b"default-client-command set-option -g status on".to_vec()]
            }
        );

        let bad_cmd = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-s", b"default-client-command", b"bogus"],
        );
        assert_eq!(
            bad_cmd.result,
            CommandResult::Error {
                message: b"unknown command: bogus".to_vec()
            }
        );
        assert!(bad_cmd.fixes.is_empty());

        let set_hook = run(
            &mut store,
            &mut host,
            target,
            &[
                b"set-hook",
                b"-g",
                b"after-new-session",
                b"display-message a ; display-message b",
            ],
        );
        assert_eq!(set_hook.result, CommandResult::Ok { lines: Vec::new() });
        let show_hook = run(
            &mut store,
            &mut host,
            target,
            &[b"show-hooks", b"-g", b"after-new-session"],
        );
        assert_eq!(
            show_hook.result,
            CommandResult::Ok {
                lines: vec![b"after-new-session[0] display-message a ; display-message b".to_vec()]
            }
        );
    }

    #[test]
    fn expands_command_alias_from_store() {
        let (mut store, mut host) = setup_world();
        let target = Target {
            session: Some(SessionId(0)),
            window: Some(WindowId(0)),
            pane: Some(PaneId(0)),
        };
        let add_alias = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-s", b"command-alias[99]", b"so=set-option"],
        );
        assert_eq!(add_alias.result, CommandResult::Ok { lines: Vec::new() });
        let via_alias = run(
            &mut store,
            &mut host,
            target,
            &[b"so", b"-g", b"status", b"3"],
        );
        assert_eq!(via_alias.result, CommandResult::Ok { lines: Vec::new() });
        let show_status = run(
            &mut store,
            &mut host,
            target,
            &[b"show-options", b"-gv", b"status"],
        );
        assert_eq!(
            show_status.result,
            CommandResult::Ok {
                lines: vec![b"3".to_vec()]
            }
        );
    }

    #[test]
    fn fix1_validates_startup_editor_and_lazy_array_parts_before_allocation() {
        let oversized_editor = vec![b'e'; VALUE_BYTES_MAX as usize + 1];
        assert_eq!(
            OptionStore::try_new(&Startup {
                shell: b"/bin/sh".to_vec(),
                editor: Some(oversized_editor),
            }),
            Err(LimitError::ValueTooLong {
                len: u64::from(VALUE_BYTES_MAX) + 1,
                max: VALUE_BYTES_MAX,
            })
        );

        let (mut store, mut host) = setup_world();
        let target = Target {
            session: Some(SessionId(0)),
            window: Some(WindowId(0)),
            pane: Some(PaneId(0)),
        };
        let mut many_colours = Vec::new();
        for idx in 0..2_000 {
            if idx > 0 {
                many_colours.push(b',');
            }
            many_colours.extend_from_slice(b"red");
        }
        let before = store.clone();
        let outcome = run(
            &mut store,
            &mut host,
            target,
            &[
                b"set-option",
                b"-p",
                b"-t",
                b"%0",
                b"pane-colours",
                &many_colours,
            ],
        );
        assert_eq!(
            outcome.result,
            CommandResult::Error {
                message: b"too many array items (max 1024)".to_vec()
            }
        );
        assert_eq!(outcome.fixes, vec![Fix::LimitArrayItems]);
        assert_eq!(store, before);

        let full = vec![b'a'; VALUE_BYTES_MAX as usize];
        let set_full = execute(
            &mut store,
            &make_set_command(b"g", &[b"@append-cap", &full]),
            target,
            &mut host,
        );
        assert_eq!(set_full.result, CommandResult::Ok { lines: Vec::new() });
        let over_append = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-ga", b"@append-cap", b"x"],
        );
        assert_eq!(
            over_append.result,
            CommandResult::Error {
                message: b"option value too long (65537 bytes, max 65536)".to_vec()
            }
        );
        assert_eq!(over_append.fixes, vec![Fix::LimitValueBytes]);
    }

    #[test]
    fn fix2_array_rollback_reported_only_when_tmux_differs_and_limits_apart() {
        let (mut store, mut host) = setup_world();
        let target = Target {
            session: Some(SessionId(0)),
            window: Some(WindowId(0)),
            pane: Some(PaneId(0)),
        };
        let init = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-p", b"-t", b"%0", b"pane-colours", b"red"],
        );
        assert_eq!(init.result, CommandResult::Ok { lines: Vec::new() });

        let same_prefix = run(
            &mut store,
            &mut host,
            target,
            &[
                b"set-option",
                b"-p",
                b"-t",
                b"%0",
                b"pane-colours",
                b"red,bogus",
            ],
        );
        assert_eq!(
            same_prefix.result,
            CommandResult::Error {
                message: b"bad colour: bogus".to_vec()
            }
        );
        assert!(same_prefix.fixes.is_empty());
        let show = run(
            &mut store,
            &mut host,
            target,
            &[b"show-options", b"-p", b"-t", b"%0", b"pane-colours"],
        );
        assert_eq!(
            show.result,
            CommandResult::Ok {
                lines: vec![b"pane-colours[0] red".to_vec()]
            }
        );

        let huge = vec![b'x'; VALUE_BYTES_MAX as usize + 1];
        let cmd = make_set_command(&[], &[b"status-format[0]", &huge]);
        let over_limit = execute(&mut store, &cmd, target, &mut host);
        assert_eq!(
            over_limit.result,
            CommandResult::Error {
                message: b"option value too long (65537 bytes, max 65536)".to_vec()
            }
        );
        assert_eq!(over_limit.fixes, vec![Fix::LimitValueBytes]);
        assert!(
            store
                .get_only(Node::Session(SessionId(0)), b"status-format")
                .is_none()
        );
    }

    #[test]
    fn fix3_all_limits_report_distinct_ids_without_mutating_store() {
        let (mut store, mut host) = setup_world();
        let target = Target::default();
        let before = store.clone();

        let huge = vec![b'x'; VALUE_BYTES_MAX as usize + 1];
        let over_val = execute(
            &mut store,
            &make_set_command(b"g", &[b"@big", &huge]),
            target,
            &mut host,
        );
        assert_eq!(over_val.fixes, vec![Fix::LimitValueBytes]);
        assert_eq!(over_val.fixes[0].quirk_id(), "limit.options.value-bytes");
        assert_eq!(store, before);

        let long_name = [b"@".as_slice(), &vec![b'a'; NAME_BYTES_MAX as usize]].concat();
        let over_name = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-g", &long_name, b"ok"],
        );
        assert_eq!(over_name.fixes, vec![Fix::LimitNameBytes]);
        assert_eq!(over_name.fixes[0].quirk_id(), "limit.options.name-bytes");
        assert_eq!(store, before);

        for idx in 0..USER_OPTIONS_PER_TREE_MAX {
            let name = format!("@u{idx}");
            assert_eq!(
                run(
                    &mut store,
                    &mut host,
                    target,
                    &[b"set-option", b"-g", name.as_bytes(), b"1"]
                )
                .result,
                CommandResult::Ok { lines: Vec::new() }
            );
        }
        let over_users = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-g", b"@u1024", b"1"],
        );
        assert_eq!(over_users.fixes, vec![Fix::LimitUserOptions]);
        assert_eq!(over_users.fixes[0].quirk_id(), "limit.options.user-options");

        assert_user_hooks_and_tree_limit_ids();
    }

    fn assert_user_hooks_and_tree_limit_ids() {
        let (mut store, mut host) = setup_world();
        let target = Target::default();
        for idx in 0..REGISTERED_USER_HOOKS_MAX {
            let name = format!("@h{idx}");
            assert_eq!(
                run(
                    &mut store,
                    &mut host,
                    target,
                    &[b"set-hook", b"-g", name.as_bytes(), b"list-sessions"]
                )
                .result,
                CommandResult::Ok { lines: Vec::new() }
            );
            assert_eq!(
                run(
                    &mut store,
                    &mut host,
                    target,
                    &[b"set-hook", b"-gu", name.as_bytes()]
                )
                .result,
                CommandResult::Ok { lines: Vec::new() }
            );
        }
        let over_hooks = run(
            &mut store,
            &mut host,
            target,
            &[b"set-hook", b"-g", b"@h1024", b"list-sessions"],
        );
        assert_eq!(over_hooks.fixes, vec![Fix::LimitUserHooks]);
        assert_eq!(over_hooks.fixes[0].quirk_id(), "limit.options.user-hooks");
        assert_eq!(
            LimitError::TooManySessions { max: SESSIONS_MAX }.quirk_id(),
            "limit.options.sessions"
        );
        assert_eq!(
            LimitError::TooManyWindows { max: WINDOWS_MAX }.quirk_id(),
            "limit.options.windows"
        );
        assert_eq!(
            LimitError::TooManyPanes { max: PANES_MAX }.quirk_id(),
            "limit.options.panes"
        );
        assert_eq!(
            LimitError::TooManyArrayItems {
                max: ARRAY_ITEMS_MAX
            }
            .quirk_id(),
            "limit.options.array-items"
        );
    }

    #[test]
    fn fix4_generators_reject_unparsed_rows_with_error_naming_row() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let tmp = env::temp_dir();
        let pid = process::id();

        let bad_key_src = tmp.join(format!("bad-key-names-{pid}.lean"));
        let bad_key_out = tmp.join(format!("bad-key-names-{pid}.rs"));
        fs::write(
            &bad_key_src,
            "private def keyNames1 : List (Bytes × Nat) := [\n  (bytes \"F1\", 1),\n  (bytes \"Space\", 0x20),\n]\n",
        )
        .unwrap();
        let key_out = ProcessCommand::new("python3")
            .arg(root.join("tools/generate/key_names.py"))
            .arg("--source")
            .arg(&bad_key_src)
            .arg("--output")
            .arg(&bad_key_out)
            .output()
            .unwrap();
        fs::remove_file(&bad_key_src).unwrap();
        assert!(!bad_key_out.exists());
        assert!(!key_out.status.success());
        let key_stderr = String::from_utf8_lossy(&key_out.stderr);
        assert!(
            key_stderr.contains("(bytes \"Space\", 0x20),"),
            "unexpected stderr: {key_stderr}"
        );

        let bad_colour_src = tmp.join(format!("bad-colour-names-{pid}.lean"));
        let bad_colour_out = tmp.join(format!("bad-colour-names-{pid}.rs"));
        fs::write(
            &bad_colour_src,
            "def colourNames : List (Bytes × Nat) := [\n  (bytes \"Red\", 0xff0000),\n  (bytes \"AliceBlue\", 15792383),\n]\n",
        )
        .unwrap();
        let colour_out = ProcessCommand::new("python3")
            .arg(root.join("tools/generate/colour_names.py"))
            .arg("--source")
            .arg(&bad_colour_src)
            .arg("--output")
            .arg(&bad_colour_out)
            .output()
            .unwrap();
        fs::remove_file(&bad_colour_src).unwrap();
        assert!(!bad_colour_out.exists());
        assert!(!colour_out.status.success());
        let colour_stderr = String::from_utf8_lossy(&colour_out.stderr);
        assert!(
            colour_stderr.contains("(bytes \"AliceBlue\", 15792383),"),
            "unexpected stderr: {colour_stderr}"
        );
    }

    #[test]
    fn fix5_keyed_edit_updates_slot_in_place_without_cloning_array() {
        let (mut store, mut host) = setup_world();
        let target = Target {
            session: Some(SessionId(0)),
            window: Some(WindowId(0)),
            pane: Some(PaneId(0)),
        };
        for idx in 0..ARRAY_ITEMS_MAX {
            let opt = format!("status-format[{idx}]");
            let val = format!("item-{idx}");
            let ok = run(
                &mut store,
                &mut host,
                target,
                &[b"set-option", b"-g", opt.as_bytes(), val.as_bytes()],
            );
            assert_eq!(ok.result, CommandResult::Ok { lines: Vec::new() });
        }
        let before_entry = store
            .get_only(Node::GlobalSession, b"status-format")
            .unwrap();
        let before_items = before_entry.array_items();
        assert_eq!(before_items.len(), ARRAY_ITEMS_MAX as usize);
        let before_vec_ptr = before_items.as_ptr();
        let ScalarValue::String(ref before_second) = before_items[1].value else {
            panic!("expected string scalar at slot 1");
        };
        let before_second_ptr = before_second.as_ptr();

        let replaced = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-g", b"status-format[0]", b"replaced"],
        );
        assert_eq!(replaced.result, CommandResult::Ok { lines: Vec::new() });
        let appended = run(
            &mut store,
            &mut host,
            target,
            &[b"set-option", b"-ga", b"status-format[0]", b"-tail"],
        );
        assert_eq!(appended.result, CommandResult::Ok { lines: Vec::new() });

        let after_entry = store
            .get_only(Node::GlobalSession, b"status-format")
            .unwrap();
        let after_items = after_entry.array_items();
        assert_eq!(after_items.as_ptr(), before_vec_ptr);
        assert_eq!(
            after_items[0].value,
            ScalarValue::String(b"replaced-tail".to_vec())
        );
        let ScalarValue::String(ref after_second) = after_items[1].value else {
            panic!("expected string scalar at slot 1");
        };
        assert_eq!(after_second.as_ptr(), before_second_ptr);
        assert_eq!(after_second.as_slice(), b"item-1");
        assert_eq!(
            after_items[ARRAY_ITEMS_MAX as usize - 1].value,
            ScalarValue::String(b"item-1023".to_vec())
        );
    }
}
