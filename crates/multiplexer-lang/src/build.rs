use std::mem;

use crate::{
    arguments::ARGUMENTS_MAX,
    cmd_args::parse_cmd_values,
    grammar::{c_prefix, parse_text},
    lex::StringNullMode,
    model::{
        ALIAS_DEPTH_MAX, AliasMode, BLOCK_DEPTH_MAX, COMMAND_BYTES_MAX, COMMANDS_MAX, Command,
        CommandValue, Diagnostic, EnvWriteMode, FILE_BYTES_MAX, GroupMode, ParseContext, ParseEnv,
        ParseFix, ParseFixes, ParseLimit, ParseLimitError, ParseListOutcome, RawArg, RawCommand,
        RunConfig, SourceEnvMode, SourceFileOutcome, SourceParseOutcome, SourceVerboseMode,
        TOTAL_BYTES_MAX, VerboseMode,
    },
    printer::print_list_into,
    table::lookup_command,
};

#[derive(Clone, Copy)]
struct Group {
    line: u32,
    id: u32,
}

enum ListTarget {
    Root,
    AliasExpansion { parent_group: u32 },
    BlockArg,
}

struct ListFrame {
    raw: Vec<RawCommand>,
    next_cmd: usize,
    alias_mode: AliasMode,
    alias_depth: u32,
    current_group: Option<Group>,
    pending_start: usize,
    pending_fixes: ParseFixes,
    built: Vec<Command>,
    built_fixes: ParseFixes,
    target: ListTarget,
}

struct ArgFrame {
    raw_args: Vec<RawArg>,
    next_arg: usize,
    values: Vec<CommandValue>,
    arg_fixes: Vec<ParseFixes>,
    quoted_hash_prefixes: Vec<Option<Vec<u8>>>,
    cmd_fixes: ParseFixes,
    group_id: u32,
    alias_mode: AliasMode,
    alias_depth: u32,
}

impl ArgFrame {
    fn all_fixes(&self) -> ParseFixes {
        let mut total = self.cmd_fixes;
        for &fixes in &self.arg_fixes {
            total.merge(fixes);
        }
        total
    }
}

enum AliasDecision {
    Empty,
    Expanded(ListFrame),
    Direct(RawCommand),
}

enum BuildFrame {
    List(ListFrame),
    Args(ArgFrame),
}

struct Builder<'src> {
    ctx: &'src ParseContext<'src>,
    config: RunConfig<'src>,
    cursor_line: u32,
    next_group: u32,
    trace_line: u32,
    verbose_lines: Vec<Vec<u8>>,
    grammar_fixes: ParseFixes,
    flushed_fixes: ParseFixes,
    final_fixes: ParseFixes,
    assigned_nul_vars: Vec<Vec<u8>>,
    total_commands: u32,
    total_bytes: u32,
    block_depth: u32,
}

enum SplitPiece<'a> {
    Borrowed(&'a [u8]),
    EscapedSemi(&'a [u8]),
}

impl SplitPiece<'_> {
    const fn len(&self) -> usize {
        match self {
            Self::Borrowed(bytes) => bytes.len(),
            Self::EscapedSemi(prefix) => prefix.len() + 1,
        }
    }

    fn into_vec(self) -> Vec<u8> {
        match self {
            Self::Borrowed(bytes) => bytes.to_vec(),
            Self::EscapedSemi(prefix) => {
                let mut unescaped = Vec::with_capacity(prefix.len() + 1);
                unescaped.extend_from_slice(prefix);
                unescaped.push(b';');
                unescaped
            }
        }
    }
}

/// Parse a tmux command string into a list of [`Command`]s.
///
/// Supports quoting, backslash escapes (`\000`..`\377`, `\uXXXX`,
/// `\UXXXXXXXX`, `\n`, `\t`, etc.), `$VAR` / `${VAR}`, `~` / `~user`,
/// `NAME=value` and `%hidden` assignments, `%if` / `%elif` / `%else` /
/// `%endif`, `{ ... }` blocks, and one level of `command-alias` expansion.
///
/// Every command produced shares one [`Command::group`] even across newlines,
/// matching tmux's `cmd_parse_from_string`. Line numbers start at `0` with
/// `file: None`. Assignments take effect in `env` as parsing runs and stay in
/// `env` if a later line fails.
///
/// Fails with [`ParseLimit::CommandBytes`] if `input` exceeds
/// [`COMMAND_BYTES_MAX`] bytes.
///
/// # Example
///
/// ```
/// use multiplexer_lang::{
///     ParseContext, ParseEnv, parse_string, print_list,
/// };
///
/// let mut env = ParseEnv::new();
/// let outcome = parse_string(
///     &ParseContext::empty(),
///     &mut env,
///     b"MSG=hello\ndisplay-message $MSG ; list-sessions",
/// );
/// let cmds = outcome.result?;
/// assert_eq!(cmds.len(), 2);
/// assert_eq!(cmds[0].group, cmds[1].group);
/// assert_eq!(
///     print_list(&cmds),
///     b"display-message hello ; list-sessions",
/// );
/// # Ok::<(), multiplexer_lang::Diagnostic>(())
/// ```
pub fn parse_string(ctx: &ParseContext<'_>, env: &mut ParseEnv, input: &[u8]) -> ParseListOutcome {
    parse_string_at(ctx, env, None, 0, input)
}

/// Same as [`parse_string`], with a caller-supplied file name and starting
/// line number.
///
/// Each produced [`Command`] records `file` and line numbers counting from
/// `first_line`. When `file` is `Some(name)`, [`Diagnostic::message`] is
/// prefixed with `<name>:<line>: `.
pub fn parse_string_at(
    ctx: &ParseContext<'_>,
    env: &mut ParseEnv,
    file: Option<&[u8]>,
    first_line: u32,
    input: &[u8],
) -> ParseListOutcome {
    if input.len() > COMMAND_BYTES_MAX as usize {
        let limit = ParseLimitError::new(ParseLimit::CommandBytes);
        return ParseListOutcome {
            result: Err(at_line(file, first_line, &limit.to_bytes(), Some(limit))),
            fixes: ParseFixes::EMPTY,
        };
    }
    let config = RunConfig {
        file,
        first_line,
        env_write: EnvWriteMode::Apply,
        group_mode: GroupMode::SingleGroup,
        alias_mode: AliasMode::Expand,
        verbose: VerboseMode::Quiet,
    };
    let mut total_bytes: u32 = 0;
    let parsed = parse_text(
        ctx,
        config,
        env,
        input,
        StringNullMode::CStringSource,
        &mut total_bytes,
    );
    if let Some(error) = parsed.error {
        return ParseListOutcome {
            result: Err(at_line(
                config.file,
                error.line,
                &error.message,
                error.limit,
            )),
            fixes: parsed.fixes,
        };
    }
    let (result, fixes, _) = build_commands(
        ctx,
        config,
        env,
        parsed.commands,
        parsed.fixes,
        total_bytes,
        parsed.assigned_nul_vars,
    );
    ParseListOutcome { result, fixes }
}

/// Parse a pre-split argument vector into one or more [`Command`]s.
///
/// Splits commands on a standalone `;` argument or an argument ending in `;`
/// (stripping that `;`). An argument ending in `\;` does not split; its
/// trailing `\;` becomes a literal `;`.
///
/// Top-level arguments are not lexed for quotes, comments, `$VAR`, `~`, or
/// `%if`, but `ctx.aliases` are expanded one level (parsing each alias body
/// with the full text grammar using `env`). All produced commands start at
/// line `0` with `file: None` and share one [`Command::group`].
///
/// # Example
///
/// ```
/// use multiplexer_lang::{
///     ParseContext, ParseEnv, parse_arguments, print_list,
/// };
///
/// let mut env = ParseEnv::new();
/// let cmds = parse_arguments(
///     &ParseContext::empty(),
///     &mut env,
///     &[b"display-message", b"a\\;", b";", b"list-sessions"],
/// )
/// .result?;
/// assert_eq!(print_list(&cmds), b"display-message \"a;\" ; list-sessions");
/// # Ok::<(), multiplexer_lang::Diagnostic>(())
/// ```
pub fn parse_arguments(
    ctx: &ParseContext<'_>,
    env: &mut ParseEnv,
    argv: &[&[u8]],
) -> ParseListOutcome {
    parse_split_inputs(ctx, env, argv.iter().copied().map(ArgInput::Text))
}

/// Same as [`parse_arguments`], taking [`CommandValue`] items with pre-parsed
/// blocks.
///
/// [`CommandValue::Block`] entries pass through directly alongside text
/// arguments, and their nested commands count toward [`COMMANDS_MAX`].
pub fn parse_argument_values(
    ctx: &ParseContext<'_>,
    env: &mut ParseEnv,
    values: &[CommandValue],
) -> ParseListOutcome {
    parse_split_inputs(
        ctx,
        env,
        values.iter().map(|value| match value {
            CommandValue::Text(bytes) => ArgInput::Text(bytes.as_slice()),
            CommandValue::Block(block) => ArgInput::Block(block.as_slice()),
        }),
    )
}

fn parse_split_inputs<'a>(
    ctx: &ParseContext<'_>,
    env: &mut ParseEnv,
    inputs: impl IntoIterator<Item = ArgInput<'a>>,
) -> ParseListOutcome {
    let config = RunConfig {
        file: None,
        first_line: 0,
        env_write: EnvWriteMode::Apply,
        group_mode: GroupMode::PerLine,
        alias_mode: AliasMode::Expand,
        verbose: VerboseMode::Quiet,
    };
    let (raw, total_bytes) = match split_arg_inputs(config.first_line, inputs) {
        Ok(split) => split,
        Err(error) => {
            return ParseListOutcome {
                result: Err(error),
                fixes: ParseFixes::EMPTY,
            };
        }
    };
    let (result, fixes, _) = build_commands(
        ctx,
        config,
        env,
        raw,
        ParseFixes::EMPTY,
        total_bytes,
        Vec::new(),
    );
    ParseListOutcome { result, fixes }
}

/// Parse a tmux configuration file into a list of [`Command`]s.
///
/// Shorthand for [`parse_file_with_modes`] with [`SourceEnvMode::Apply`] and
/// [`SourceVerboseMode::Quiet`]. Line numbers start at `1`, `Command::file` is
/// set to `Some(name.to_vec())`, commands on the same line share a
/// [`Command::group`], and each new line starts a new group.
///
/// Empty `input` returns an empty command list. Inputs over [`FILE_BYTES_MAX`]
/// fail at line `1` with [`ParseLimit::FileBytes`]. Variable assignments
/// before an error remain in `env`.
///
/// # Example
///
/// ```
/// use multiplexer_lang::{ParseContext, ParseEnv, parse_file, print_list};
///
/// let mut env = ParseEnv::new();
/// let cmds = parse_file(
///     &ParseContext::empty(),
///     &mut env,
///     b"tmux.conf",
///     b"FOO=bar\ndisplay-message $FOO ; ls\nlsw\n",
/// )
/// .result?;
/// assert_eq!(cmds[0].line, 2);
/// assert_eq!(cmds[0].group, cmds[1].group);
/// assert!(cmds[2].group > cmds[1].group);
/// assert_eq!(
///     print_list(&cmds),
///     b"display-message bar ; list-sessions ;; list-windows",
/// );
/// # Ok::<(), multiplexer_lang::Diagnostic>(())
/// ```
pub fn parse_file(
    ctx: &ParseContext<'_>,
    env: &mut ParseEnv,
    name: &[u8],
    input: &[u8],
) -> ParseListOutcome {
    let outcome = parse_file_with_modes(
        ctx,
        env,
        name,
        input,
        SourceEnvMode::Apply,
        SourceVerboseMode::Quiet,
    );
    ParseListOutcome {
        result: outcome.result,
        fixes: outcome.fixes,
    }
}

/// Same as [`parse_file`], with control over environment writes and verbose
/// tracing (`source-file -n` and `-v`).
///
/// Under [`SourceEnvMode::ParseOnly`], assignments are still checked against
/// [`ENVIRON_ASSIGN_BYTES_MAX`] without modifying `env`. Under
/// [`SourceVerboseMode::Trace`], [`SourceParseOutcome::verbose_lines`] holds
/// one `<name>:<line>: <commands>` line per parsed line group before any
/// error; the failing error itself is returned only in `result`.
///
/// [`ENVIRON_ASSIGN_BYTES_MAX`]: crate::ENVIRON_ASSIGN_BYTES_MAX
pub fn parse_file_with_modes(
    ctx: &ParseContext<'_>,
    env: &mut ParseEnv,
    name: &[u8],
    input: &[u8],
    env_mode: SourceEnvMode,
    verbose_mode: SourceVerboseMode,
) -> SourceParseOutcome {
    let config = source_run_config(name, env_mode, verbose_mode);
    if input.is_empty() {
        return empty_source_outcome(Ok(Vec::new()), ParseFixes::EMPTY);
    }
    if input.len() > FILE_BYTES_MAX as usize {
        let limit = ParseLimitError::new(ParseLimit::FileBytes);
        return empty_source_outcome(
            Err(at_line(config.file, 1, &limit.to_bytes(), Some(limit))),
            ParseFixes::EMPTY,
        );
    }
    let mut total_bytes: u32 = 0;
    let parsed = parse_text(
        ctx,
        config,
        env,
        input,
        StringNullMode::RawBytes,
        &mut total_bytes,
    );
    if let Some(error) = parsed.error {
        return empty_source_outcome(
            Err(at_line(
                config.file,
                error.line,
                &error.message,
                error.limit,
            )),
            parsed.fixes,
        );
    }
    let (result, fixes, mut verbose_lines) = build_commands(
        ctx,
        config,
        env,
        parsed.commands,
        parsed.fixes,
        total_bytes,
        parsed.assigned_nul_vars,
    );
    if let Err(diag) = &result
        && config.verbose == VerboseMode::Trace
        && verbose_lines.last() == Some(&diag.message)
    {
        let _ = verbose_lines.pop();
    }
    SourceParseOutcome {
        result,
        fixes,
        verbose_lines,
    }
}

const fn source_run_config(
    name: &[u8],
    env_mode: SourceEnvMode,
    verbose_mode: SourceVerboseMode,
) -> RunConfig<'_> {
    RunConfig {
        file: Some(name),
        first_line: 1,
        env_write: match env_mode {
            SourceEnvMode::Apply => EnvWriteMode::Apply,
            SourceEnvMode::ParseOnly => EnvWriteMode::ParseOnly,
        },
        group_mode: GroupMode::PerLine,
        alias_mode: AliasMode::Expand,
        verbose: match verbose_mode {
            SourceVerboseMode::Quiet => VerboseMode::Quiet,
            SourceVerboseMode::Trace => VerboseMode::Trace,
        },
    }
}

const fn empty_source_outcome(
    result: Result<Vec<Command>, Diagnostic>,
    fixes: ParseFixes,
) -> SourceParseOutcome {
    SourceParseOutcome {
        result,
        fixes,
        verbose_lines: Vec::new(),
    }
}

/// Parse a config file in dry-run verbose mode (`source-file -n -v`) and
/// format its trace or error into one byte buffer.
///
/// Clones `env` internally and uses parse-only mode, so neither `env` nor the
/// clone is modified by assignments inside `input`. Each parsed line group
/// becomes `<name>:<line>: <commands>\n` in [`SourceFileOutcome::output`]; on
/// failure, `<name>:<line>: <error>\n` is appended after earlier lines (or
/// emitted alone on lex, grammar, or file-size errors).
///
/// ```
/// use multiplexer_lang::{ParseContext, ParseEnv, source_file};
///
/// let env = ParseEnv::new();
/// let outcome = source_file(
///     &ParseContext::empty(),
///     &env,
///     b"tmux.conf",
///     b"ls\ndisplay-message hi\n",
/// );
/// assert_eq!(
///     outcome.output,
///     b"tmux.conf:1: list-sessions\ntmux.conf:2: display-message hi\n",
/// );
/// assert_eq!(outcome.limit, None);
/// ```
pub fn source_file(
    ctx: &ParseContext<'_>,
    env: &ParseEnv,
    name: &[u8],
    input: &[u8],
) -> SourceFileOutcome {
    let config = RunConfig {
        file: Some(name),
        first_line: 1,
        env_write: EnvWriteMode::ParseOnly,
        group_mode: GroupMode::PerLine,
        alias_mode: AliasMode::Expand,
        verbose: VerboseMode::Trace,
    };
    if input.is_empty() {
        return source_file_empty(ParseFixes::EMPTY);
    }
    if input.len() > FILE_BYTES_MAX as usize {
        let limit = ParseLimitError::new(ParseLimit::FileBytes);
        return source_file_error(
            config.file,
            1,
            &limit.to_bytes(),
            ParseFixes::EMPTY,
            Some(limit),
        );
    }
    let mut scratch_env = env.clone();
    let mut total_bytes: u32 = 0;
    let parsed = parse_text(
        ctx,
        config,
        &mut scratch_env,
        input,
        StringNullMode::RawBytes,
        &mut total_bytes,
    );
    if let Some(error) = parsed.error {
        return source_file_error(
            config.file,
            error.line,
            &error.message,
            parsed.fixes,
            error.limit,
        );
    }
    if parsed.commands.is_empty() {
        return source_file_empty(parsed.fixes);
    }
    let (result, fixes, lines) = build_commands(
        ctx,
        config,
        &mut scratch_env,
        parsed.commands,
        parsed.fixes,
        total_bytes,
        parsed.assigned_nul_vars,
    );
    SourceFileOutcome {
        output: join_lines(lines),
        fixes,
        limit: result.err().and_then(|error| error.limit),
    }
}

const fn source_file_empty(fixes: ParseFixes) -> SourceFileOutcome {
    SourceFileOutcome {
        output: Vec::new(),
        fixes,
        limit: None,
    }
}

fn join_lines(lines: Vec<Vec<u8>>) -> Vec<u8> {
    let mut output = Vec::new();
    for line in lines {
        output.extend_from_slice(&line);
        output.push(b'\n');
    }
    output
}

fn source_file_error(
    file: Option<&[u8]>,
    line: u32,
    message: &[u8],
    fixes: ParseFixes,
    limit: Option<ParseLimitError>,
) -> SourceFileOutcome {
    let mut output = at_line(file, line, message, limit).message;
    output.push(b'\n');
    SourceFileOutcome {
        output,
        fixes,
        limit,
    }
}

fn build_commands(
    ctx: &ParseContext<'_>,
    config: RunConfig<'_>,
    env: &mut ParseEnv,
    raw: Vec<RawCommand>,
    initial_fixes: ParseFixes,
    total_bytes: u32,
    assigned_nul_vars: Vec<Vec<u8>>,
) -> (Result<Vec<Command>, Diagnostic>, ParseFixes, Vec<Vec<u8>>) {
    let mut builder = Builder {
        ctx,
        config,
        cursor_line: config.first_line,
        next_group: 0,
        trace_line: config.first_line,
        verbose_lines: Vec::new(),
        grammar_fixes: initial_fixes,
        flushed_fixes: ParseFixes::EMPTY,
        final_fixes: ParseFixes::EMPTY,
        assigned_nul_vars,
        total_commands: 0,
        total_bytes,
        block_depth: 0,
    };
    let result = builder.run(env, raw);
    if result.is_ok()
        && config.env_write == EnvWriteMode::Apply
        && builder
            .assigned_nul_vars
            .iter()
            .any(|name| env.get(name).is_some_and(|value| value.contains(&0)))
    {
        builder.final_fixes.record(ParseFix::EscapedNulTruncates);
    }
    (result, builder.final_fixes, builder.verbose_lines)
}

impl Builder<'_> {
    fn run(
        &mut self,
        env: &mut ParseEnv,
        raw: Vec<RawCommand>,
    ) -> Result<Vec<Command>, Diagnostic> {
        let mut stack = vec![BuildFrame::List(ListFrame {
            raw,
            next_cmd: 0,
            alias_mode: self.config.alias_mode,
            alias_depth: 0,
            current_group: None,
            pending_start: 0,
            pending_fixes: ParseFixes::EMPTY,
            built: Vec::new(),
            built_fixes: ParseFixes::EMPTY,
            target: ListTarget::Root,
        })];
        while let Some(top) = stack.last_mut() {
            match top {
                BuildFrame::List(_) => {
                    if let Some((done, fixes)) = self.step_list(&mut stack, env)? {
                        self.final_fixes = self.grammar_fixes;
                        self.final_fixes.merge(fixes);
                        return Ok(done);
                    }
                }
                BuildFrame::Args(_) => self.step_args(&mut stack)?,
            }
        }
        self.final_fixes = self.grammar_fixes;
        Ok(Vec::new())
    }

    fn step_list(
        &mut self,
        stack: &mut Vec<BuildFrame>,
        env: &mut ParseEnv,
    ) -> Result<Option<(Vec<Command>, ParseFixes)>, Diagnostic> {
        let Some(BuildFrame::List(frame)) = stack.last_mut() else {
            unreachable!("step_list called without ListFrame on top");
        };
        if frame.next_cmd >= frame.raw.len() {
            let Some(BuildFrame::List(done)) = stack.pop() else {
                unreachable!("ListFrame disappeared");
            };
            return Ok(self.finish_list(done, stack));
        }
        let raw_cmd = mem::take(&mut frame.raw[frame.next_cmd]);
        frame.next_cmd += 1;
        let alias_mode = frame.alias_mode;
        let alias_depth = frame.alias_depth;
        let group_id = self.advance_group(frame, raw_cmd.line);
        self.cursor_line = raw_cmd.line;
        self.trace_line = raw_cmd.line;
        if alias_mode == AliasMode::Expand {
            match self.try_expand_alias(raw_cmd, group_id, alias_depth, env)? {
                AliasDecision::Empty => return Ok(None),
                AliasDecision::Expanded(alias_frame) => {
                    stack.push(BuildFrame::List(alias_frame));
                    return Ok(None);
                }
                AliasDecision::Direct(direct_cmd) => {
                    stack.push(BuildFrame::Args(make_arg_frame(
                        direct_cmd,
                        group_id,
                        alias_mode,
                        alias_depth,
                    )));
                    return Ok(None);
                }
            }
        }
        stack.push(BuildFrame::Args(make_arg_frame(
            raw_cmd,
            group_id,
            alias_mode,
            alias_depth,
        )));
        Ok(None)
    }

    fn finish_list(
        &mut self,
        mut done: ListFrame,
        stack: &mut [BuildFrame],
    ) -> Option<(Vec<Command>, ParseFixes)> {
        if done.current_group.is_some() {
            self.next_group = self.next_group.saturating_add(1);
            self.flush_verbose(&done.built[done.pending_start..], done.pending_fixes);
        }
        match done.target {
            ListTarget::Root => Some((done.built, done.built_fixes)),
            ListTarget::AliasExpansion { parent_group } => {
                for cmd in &mut done.built {
                    cmd.group = parent_group;
                }
                let Some(BuildFrame::List(parent)) = stack.last_mut() else {
                    unreachable!("alias expansion must sit above a ListFrame");
                };
                parent.built.extend(done.built);
                parent.pending_fixes.merge(done.built_fixes);
                parent.built_fixes.merge(done.built_fixes);
                None
            }
            ListTarget::BlockArg => {
                assert!(self.block_depth > 0, "block arg popped at depth zero");
                self.block_depth -= 1;
                let Some(BuildFrame::Args(parent)) = stack.last_mut() else {
                    unreachable!("block arg must sit above an ArgFrame");
                };
                parent.values.push(CommandValue::Block(done.built));
                parent.arg_fixes.push(done.built_fixes);
                parent.quoted_hash_prefixes.push(None);
                None
            }
        }
    }

    fn advance_group(&mut self, frame: &mut ListFrame, line: u32) -> u32 {
        if let Some(group) = frame.current_group {
            if self.config.group_mode == GroupMode::SingleGroup || group.line == line {
                return group.id;
            }
            self.flush_verbose(&frame.built[frame.pending_start..], frame.pending_fixes);
            frame.pending_start = frame.built.len();
            frame.pending_fixes = ParseFixes::EMPTY;
            self.next_group = self.next_group.saturating_add(1);
            let id = self.next_group;
            self.next_group = self.next_group.saturating_add(1);
            frame.current_group = Some(Group { line, id });
            id
        } else {
            let id = self.next_group;
            self.next_group = self.next_group.saturating_add(1);
            frame.current_group = Some(Group { line, id });
            id
        }
    }

    fn try_expand_alias(
        &mut self,
        mut raw_cmd: RawCommand,
        group_id: u32,
        alias_depth: u32,
        env: &mut ParseEnv,
    ) -> Result<AliasDecision, Diagnostic> {
        let Some(RawArg::Text {
            bytes: name,
            fixes: name_fixes,
            ..
        }) = raw_cmd.args.first()
        else {
            self.next_group = self.next_group.saturating_add(1);
            return Ok(AliasDecision::Empty);
        };
        let Some(rhs) = self.ctx.alias_for(name) else {
            return Ok(AliasDecision::Direct(raw_cmd));
        };
        let mut carried_fixes = raw_cmd.fixes;
        carried_fixes.merge(*name_fixes);
        assert!(
            alias_depth < ALIAS_DEPTH_MAX,
            "alias expansion exceeded ALIAS_DEPTH_MAX"
        );
        if rhs.len() > COMMAND_BYTES_MAX as usize {
            return Err(self.fail_limit(self.cursor_line, ParseLimit::CommandBytes, carried_fixes));
        }
        let parsed = parse_text(
            self.ctx,
            self.config,
            env,
            rhs,
            StringNullMode::CStringSource,
            &mut self.total_bytes,
        );
        carried_fixes.merge(parsed.fixes);
        if let Some(error) = parsed.error {
            let err_line = alias_line(self.config.first_line, self.cursor_line, error.line);
            self.trace_line = err_line;
            return Err(self.fail_at(err_line, &error.message, error.limit, carried_fixes));
        }
        self.assigned_nul_vars.extend(parsed.assigned_nul_vars);
        let mut expanded =
            rebase_commands(self.config.first_line, self.cursor_line, parsed.commands);
        let suffix: Vec<RawArg> = raw_cmd.args.drain(1..).collect();
        self.append_alias_suffix(&mut expanded, suffix, parsed.final_line, carried_fixes)?;
        self.next_group = self.next_group.saturating_add(1);
        Ok(AliasDecision::Expanded(ListFrame {
            raw: expanded,
            next_cmd: 0,
            alias_mode: AliasMode::Disabled,
            alias_depth: alias_depth + 1,
            current_group: None,
            pending_start: 0,
            pending_fixes: carried_fixes,
            built: Vec::new(),
            built_fixes: carried_fixes,
            target: ListTarget::AliasExpansion {
                parent_group: group_id,
            },
        }))
    }

    fn append_alias_suffix(
        &mut self,
        expanded: &mut [RawCommand],
        suffix: Vec<RawArg>,
        final_line: u32,
        carried_fixes: ParseFixes,
    ) -> Result<(), Diagnostic> {
        let Some(last) = expanded.last_mut() else {
            self.trace_line = alias_line(self.config.first_line, self.cursor_line, final_line);
            return Ok(());
        };
        if last.args.len().saturating_add(suffix.len()) > ARGUMENTS_MAX {
            return Err(self.fail_limit(self.cursor_line, ParseLimit::Arguments, carried_fixes));
        }
        let combined_bytes = raw_args_text_bytes(&last.args)
            .and_then(|lhs| raw_args_text_bytes(&suffix).and_then(|rhs| lhs.checked_add(rhs)));
        if combined_bytes.is_none_or(|total| total > COMMAND_BYTES_MAX) {
            return Err(self.fail_limit(self.cursor_line, ParseLimit::CommandBytes, carried_fixes));
        }
        last.args.extend(suffix);
        Ok(())
    }

    fn step_args(&mut self, stack: &mut Vec<BuildFrame>) -> Result<(), Diagnostic> {
        let Some(BuildFrame::Args(frame)) = stack.last_mut() else {
            unreachable!("step_args called without ArgFrame on top");
        };
        if frame.next_arg < frame.raw_args.len() {
            let arg = mem::replace(
                &mut frame.raw_args[frame.next_arg],
                RawArg::Text {
                    bytes: Vec::new(),
                    fixes: ParseFixes::EMPTY,
                    quoted_hash_prefix: None,
                },
            );
            frame.next_arg += 1;
            let alias_mode = frame.alias_mode;
            let alias_depth = frame.alias_depth;
            match arg {
                RawArg::Text {
                    bytes,
                    fixes,
                    quoted_hash_prefix,
                } => {
                    frame.values.push(CommandValue::Text(bytes));
                    frame.arg_fixes.push(fixes);
                    frame.quoted_hash_prefixes.push(quoted_hash_prefix);
                }
                RawArg::Block { commands, fixes } => {
                    if self.block_depth >= BLOCK_DEPTH_MAX {
                        return Err(self.fail_limit(
                            self.cursor_line,
                            ParseLimit::BlockDepth,
                            ParseFixes::EMPTY,
                        ));
                    }
                    self.block_depth += 1;
                    self.next_group = self.next_group.saturating_add(1);
                    stack.push(BuildFrame::List(ListFrame {
                        raw: commands,
                        next_cmd: 0,
                        alias_mode,
                        alias_depth,
                        current_group: None,
                        pending_start: 0,
                        pending_fixes: fixes,
                        built: Vec::new(),
                        built_fixes: fixes,
                        target: ListTarget::BlockArg,
                    }));
                }
                RawArg::ParsedBlock(commands) => {
                    self.push_parsed_block_arg(frame, commands)?;
                }
            }
            return Ok(());
        }
        let Some(BuildFrame::Args(done)) = stack.pop() else {
            unreachable!("ArgFrame disappeared");
        };
        self.finish_command(done, stack)
    }

    fn push_parsed_block_arg(
        &mut self,
        frame: &mut ArgFrame,
        commands: Vec<Command>,
    ) -> Result<(), Diagnostic> {
        let nested = count_parsed_commands(&commands);
        if self
            .total_commands
            .checked_add(nested)
            .is_none_or(|total| total > COMMANDS_MAX)
        {
            return Err(self.fail_limit(self.cursor_line, ParseLimit::Commands, ParseFixes::EMPTY));
        }
        self.total_commands += nested;
        frame.values.push(CommandValue::Block(commands));
        frame.arg_fixes.push(ParseFixes::EMPTY);
        frame.quoted_hash_prefixes.push(None);
        Ok(())
    }

    fn finish_command(
        &mut self,
        done: ArgFrame,
        stack: &mut [BuildFrame],
    ) -> Result<(), Diagnostic> {
        let all_fixes = done.all_fixes();
        let snapshot = (!all_fixes.is_empty()).then(|| done.values.clone());
        let mut cmd = match parse_cmd_values(
            self.config.file,
            self.cursor_line,
            done.group_id,
            done.values,
        ) {
            Ok(cmd) => cmd,
            Err((message, limit)) => {
                let fail_fixes = match snapshot {
                    Some(values) => failing_command_fixes(
                        self.config.file,
                        self.cursor_line,
                        done.group_id,
                        &values,
                        &done.arg_fixes,
                        &done.quoted_hash_prefixes,
                        done.cmd_fixes,
                        &message,
                        limit,
                    ),
                    None => ParseFixes::EMPTY,
                };
                return Err(self.fail_at(self.cursor_line, &message, limit, fail_fixes));
            }
        };
        if self.total_commands >= COMMANDS_MAX {
            return Err(self.fail_limit(self.cursor_line, ParseLimit::Commands, ParseFixes::EMPTY));
        }
        self.total_commands += 1;
        cmd.group = done.group_id;
        self.next_group = self.next_group.saturating_add(1);
        let Some(BuildFrame::List(parent)) = stack.last_mut() else {
            unreachable!("ArgFrame must sit above a ListFrame");
        };
        parent.built.push(cmd);
        parent.pending_fixes.merge(all_fixes);
        parent.built_fixes.merge(all_fixes);
        Ok(())
    }

    fn flush_verbose(&mut self, pending: &[Command], pending_fixes: ParseFixes) {
        if self.config.verbose != VerboseMode::Trace {
            return;
        }
        self.flushed_fixes.merge(pending_fixes);
        let mut text = Vec::new();
        print_list_into(pending, &mut text);
        let line = if let Some(file) = self.config.file {
            format_at_line(file, self.trace_line, &text)
        } else {
            let prefix = format!("{}: ", self.trace_line);
            let mut out = Vec::with_capacity(prefix.len() + text.len());
            out.extend_from_slice(prefix.as_bytes());
            out.extend_from_slice(&text);
            out
        };
        self.verbose_lines.push(line);
    }

    fn fail_limit(&mut self, line: u32, kind: ParseLimit, extra_fixes: ParseFixes) -> Diagnostic {
        let limit = ParseLimitError::new(kind);
        self.fail_at(line, &limit.to_bytes(), Some(limit), extra_fixes)
    }

    fn fail_at(
        &mut self,
        line: u32,
        message: &[u8],
        limit: Option<ParseLimitError>,
        extra_fixes: ParseFixes,
    ) -> Diagnostic {
        self.final_fixes = self.grammar_fixes;
        if self.config.verbose == VerboseMode::Trace {
            self.final_fixes.merge(self.flushed_fixes);
        }
        self.final_fixes.merge(extra_fixes);
        let diagnostic = at_line(self.config.file, line, message, limit);
        if self.config.verbose == VerboseMode::Trace {
            self.verbose_lines.push(diagnostic.message.clone());
        }
        diagnostic
    }
}

fn make_arg_frame(
    raw_cmd: RawCommand,
    group_id: u32,
    alias_mode: AliasMode,
    alias_depth: u32,
) -> ArgFrame {
    let cap = raw_cmd.args.len();
    ArgFrame {
        raw_args: raw_cmd.args,
        next_arg: 0,
        values: Vec::with_capacity(cap),
        arg_fixes: Vec::with_capacity(cap),
        quoted_hash_prefixes: Vec::with_capacity(cap),
        cmd_fixes: raw_cmd.fixes,
        group_id,
        alias_mode,
        alias_depth,
    }
}

fn failing_command_fixes(
    file: Option<&[u8]>,
    line: u32,
    group: u32,
    values: &[CommandValue],
    arg_fixes: &[ParseFixes],
    quoted_hash_prefixes: &[Option<Vec<u8>>],
    cmd_fixes: ParseFixes,
    message: &[u8],
    limit: Option<ParseLimitError>,
) -> ParseFixes {
    let mut out = cmd_fixes;
    if let Some(CommandValue::Text(name)) = values.first()
        && lookup_command(name).is_err()
    {
        let first_fixes = arg_fixes.first().copied().unwrap_or(ParseFixes::EMPTY);
        if first_fixes.contains(ParseFix::ByteFfAsEof) {
            out.record(ParseFix::ByteFfAsEof);
        }
        if first_fixes.contains(ParseFix::EscapedNulTruncates)
            && lookup_command(c_prefix(name)).err().as_deref() != Some(message)
        {
            out.record(ParseFix::EscapedNulTruncates);
        }
        if first_fixes.contains(ParseFix::NulProtectsQuotedHash)
            && let Some(Some(prefix)) = quoted_hash_prefixes.first()
            && lookup_command(prefix).err().as_deref() != Some(message)
        {
            out.record(ParseFix::NulProtectsQuotedHash);
        }
        return out;
    }
    let mut combined = ParseFixes::EMPTY;
    for &fixes in arg_fixes {
        combined.merge(fixes);
    }
    if combined.contains(ParseFix::ByteFfAsEof) {
        out.record(ParseFix::ByteFfAsEof);
    }
    if combined.contains(ParseFix::EscapedNulTruncates) {
        let truncated: Vec<CommandValue> = values
            .iter()
            .map(|value| match value {
                CommandValue::Text(bytes) => CommandValue::Text(c_prefix(bytes).to_vec()),
                CommandValue::Block(cmds) => CommandValue::Block(cmds.clone()),
            })
            .collect();
        if parse_cmd_values(file, line, group, truncated).err() != Some((message.to_vec(), limit)) {
            out.record(ParseFix::EscapedNulTruncates);
        }
    }
    if combined.contains(ParseFix::NulProtectsQuotedHash) {
        let rewritten: Vec<CommandValue> = values
            .iter()
            .zip(quoted_hash_prefixes)
            .map(|(value, prefix)| match (value, prefix) {
                (CommandValue::Text(_), Some(bytes)) => CommandValue::Text(bytes.clone()),
                _ => value.clone(),
            })
            .collect();
        if parse_cmd_values(file, line, group, rewritten).err() != Some((message.to_vec(), limit)) {
            out.record(ParseFix::NulProtectsQuotedHash);
        }
    }
    out
}

fn raw_args_text_bytes(args: &[RawArg]) -> Option<u32> {
    let mut total: u32 = 0;
    for arg in args {
        if let RawArg::Text { bytes, .. } = arg {
            let len = u32::try_from(bytes.len()).ok()?;
            total = total.checked_add(len)?;
        }
    }
    Some(total)
}

fn at_line(
    file: Option<&[u8]>,
    line: u32,
    message: &[u8],
    limit: Option<ParseLimitError>,
) -> Diagnostic {
    let formatted = match file {
        Some(name) => format_at_line(name, line, message),
        None => message.to_vec(),
    };
    Diagnostic {
        line,
        message: formatted,
        limit,
    }
}

fn format_at_line(file: &[u8], line: u32, message: &[u8]) -> Vec<u8> {
    let mid = format!(":{line}: ");
    let mut out = Vec::with_capacity(file.len() + mid.len() + message.len());
    out.extend_from_slice(file);
    out.extend_from_slice(mid.as_bytes());
    out.extend_from_slice(message);
    out
}

const fn alias_line(first_line: u32, start: u32, line: u32) -> u32 {
    start.saturating_add(line.saturating_sub(first_line))
}

fn rebase_commands(first_line: u32, start: u32, mut commands: Vec<RawCommand>) -> Vec<RawCommand> {
    let mut stack: Vec<&mut [RawCommand]> = vec![commands.as_mut_slice()];
    while let Some(slice) = stack.pop() {
        for cmd in slice {
            cmd.line = alias_line(first_line, start, cmd.line);
            for arg in &mut cmd.args {
                if let RawArg::Block {
                    commands: nested, ..
                } = arg
                {
                    stack.push(nested.as_mut_slice());
                }
            }
        }
    }
    commands
}

enum ArgInput<'a> {
    Text(&'a [u8]),
    Block(&'a [Command]),
}

fn count_parsed_commands(commands: &[Command]) -> u32 {
    let mut stack: Vec<&[Command]> = vec![commands];
    let mut total: u32 = 0;
    while let Some(slice) = stack.pop() {
        for cmd in slice {
            total = total.saturating_add(1);
            if total > COMMANDS_MAX {
                return total;
            }
            for value in &cmd.positionals {
                if let CommandValue::Block(inner) = value {
                    stack.push(inner.as_slice());
                }
            }
        }
    }
    total
}

fn split_arg_inputs<'a>(
    line: u32,
    inputs: impl IntoIterator<Item = ArgInput<'a>>,
) -> Result<(Vec<RawCommand>, u32), Diagnostic> {
    let mut commands = Vec::new();
    let mut current: Vec<RawArg> = Vec::new();
    let mut cmd_bytes: u32 = 0;
    let mut total_bytes: u32 = 0;
    for input in inputs {
        match input {
            ArgInput::Text(arg) => {
                let (ends, piece) = split_argument_end(arg);
                if let Some(piece) = piece {
                    if current.len() >= ARGUMENTS_MAX {
                        return Err(split_limit(line, ParseLimit::Arguments));
                    }
                    let Ok(len) = u32::try_from(piece.len()) else {
                        return Err(split_limit(line, ParseLimit::CommandBytes));
                    };
                    let Some(next_cmd) = cmd_bytes.checked_add(len) else {
                        return Err(split_limit(line, ParseLimit::CommandBytes));
                    };
                    if next_cmd > COMMAND_BYTES_MAX {
                        return Err(split_limit(line, ParseLimit::CommandBytes));
                    }
                    let Some(next_total) = total_bytes.checked_add(len) else {
                        return Err(split_limit(line, ParseLimit::InputBytes));
                    };
                    if next_total > TOTAL_BYTES_MAX {
                        return Err(split_limit(line, ParseLimit::InputBytes));
                    }
                    cmd_bytes = next_cmd;
                    total_bytes = next_total;
                    current.push(RawArg::Text {
                        bytes: piece.into_vec(),
                        fixes: ParseFixes::EMPTY,
                        quoted_hash_prefix: None,
                    });
                }
                if ends {
                    if commands.len() >= COMMANDS_MAX as usize {
                        return Err(split_limit(line, ParseLimit::Commands));
                    }
                    commands.push(RawCommand {
                        line,
                        args: mem::take(&mut current),
                        fixes: ParseFixes::EMPTY,
                    });
                    cmd_bytes = 0;
                }
            }
            ArgInput::Block(block) => {
                if current.len() >= ARGUMENTS_MAX {
                    return Err(split_limit(line, ParseLimit::Arguments));
                }
                current.push(RawArg::ParsedBlock(block.to_vec()));
            }
        }
    }
    if !current.is_empty() {
        if commands.len() >= COMMANDS_MAX as usize {
            return Err(split_limit(line, ParseLimit::Commands));
        }
        commands.push(RawCommand {
            line,
            args: current,
            fixes: ParseFixes::EMPTY,
        });
    }
    Ok((commands, total_bytes))
}

fn split_limit(line: u32, kind: ParseLimit) -> Diagnostic {
    let limit = ParseLimitError::new(kind);
    Diagnostic {
        line,
        message: limit.to_bytes(),
        limit: Some(limit),
    }
}

fn split_argument_end(arg: &[u8]) -> (bool, Option<SplitPiece<'_>>) {
    if arg.len() >= 2 && arg[arg.len() - 2] == b'\\' && arg[arg.len() - 1] == b';' {
        return (false, Some(SplitPiece::EscapedSemi(&arg[..arg.len() - 2])));
    }
    if arg == b";" {
        return (true, None);
    }
    if let Some(prefix) = arg.strip_suffix(b";") {
        return (true, Some(SplitPiece::Borrowed(prefix)));
    }
    (false, Some(SplitPiece::Borrowed(arg)))
}
