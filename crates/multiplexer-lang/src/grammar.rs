use std::mem;

use crate::{
    arguments::ARGUMENTS_MAX,
    lex::{Lexer, StringNullMode},
    model::{
        BLOCK_DEPTH_MAX, COMMAND_BYTES_MAX, COMMANDS_MAX, CONDITION_DEPTH_MAX, Diagnostic,
        ENVIRON_ASSIGN_BYTES_MAX, EnvLimitKind, EnvVisibility, EnvWriteMode, LexToken,
        ParseContext, ParseEnv, ParseFix, ParseFixes, ParseLimit, ParseLimitError, PercentNulKind,
        RawArg, RawCommand, RunConfig, Token,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BranchStyle {
    Inline,
    Multiline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BranchContinuation {
    Elif,
    Else,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MultilinePolicy {
    InlineOnly,
    AllowMultiline,
}

enum Frame {
    Block {
        outer_lines: Vec<RawCommand>,
        outer_has_line: bool,
        outer_fixes: ParseFixes,
        before: Vec<RawCommand>,
        args: Vec<RawArg>,
        cmd_bytes: u32,
    },
    Branches {
        outer_lines: Vec<RawCommand>,
        outer_has_line: bool,
        outer_fixes: ParseFixes,
        before: Vec<RawCommand>,
        style: BranchStyle,
        selected: Option<Vec<RawCommand>>,
        selected_fixes: ParseFixes,
        condition_fixes: ParseFixes,
        had_content: bool,
        in_else: bool,
    },
}

enum Phase {
    Begin,
    Named {
        before: Vec<RawCommand>,
        args: Vec<RawArg>,
        cmd_bytes: u32,
    },
    Assigned {
        before: Vec<RawCommand>,
    },
    AfterSemi {
        before: Vec<RawCommand>,
    },
    Commands(Vec<RawCommand>),
    Statement(Vec<RawCommand>),
    Hidden,
    IfTest {
        before: Vec<RawCommand>,
        multiline: MultilinePolicy,
    },
    IfBody {
        before: Vec<RawCommand>,
        multiline: MultilinePolicy,
        condition_fixes: ParseFixes,
    },
    ElifTest(BranchStyle),
    BranchNewline,
}

struct GrammarState {
    scopes: Vec<bool>,
    frames: Vec<Frame>,
    lines: Vec<RawCommand>,
    has_line: bool,
    phase: Phase,
    block_depth: u32,
    condition_depth: u32,
    total_commands: u32,
    fixes: ParseFixes,
    structural_fixes: ParseFixes,
    assigned_nul_vars: Vec<Vec<u8>>,
}

enum StepOutcome {
    Continue,
    Done(Vec<RawCommand>),
    Fail(Vec<u8>, Option<ParseLimitError>),
}

pub(crate) struct ParsedText {
    pub(crate) commands: Vec<RawCommand>,
    pub(crate) error: Option<Diagnostic>,
    pub(crate) fixes: ParseFixes,
    pub(crate) final_line: u32,
    pub(crate) assigned_nul_vars: Vec<Vec<u8>>,
}

pub(crate) fn parse_text(
    ctx: &ParseContext<'_>,
    config: RunConfig<'_>,
    env: &mut ParseEnv,
    input: &[u8],
    null_mode: StringNullMode,
    total_bytes: &mut u32,
) -> ParsedText {
    let mut lexer = Lexer::new(input, config.first_line, null_mode, total_bytes);
    let mut state = GrammarState {
        scopes: Vec::new(),
        frames: Vec::new(),
        lines: Vec::new(),
        has_line: false,
        phase: Phase::Begin,
        block_depth: 0,
        condition_depth: 0,
        total_commands: 0,
        fixes: ParseFixes::EMPTY,
        structural_fixes: ParseFixes::EMPTY,
        assigned_nul_vars: Vec::new(),
    };
    let token_budget = input.len().saturating_mul(2).saturating_add(16);
    for _ in 0..token_budget {
        let lex_token = lexer.next_token(ctx, env);
        let line = lexer.line();
        match state.step(ctx, config, env, line, lex_token) {
            StepOutcome::Continue => {}
            StepOutcome::Done(commands) => {
                let mut fixes = state.fixes;
                fixes.merge(state.structural_fixes);
                return ParsedText {
                    commands,
                    error: None,
                    fixes,
                    final_line: lexer.line(),
                    assigned_nul_vars: state.assigned_nul_vars,
                };
            }
            StepOutcome::Fail(message, limit) => {
                let (final_message, final_limit) =
                    lexer.take_diagnostic().unwrap_or((message, limit));
                let mut fixes = state.fixes;
                fixes.merge(state.structural_fixes);
                return ParsedText {
                    commands: Vec::new(),
                    error: Some(Diagnostic {
                        line,
                        message: final_message,
                        limit: final_limit,
                    }),
                    fixes,
                    final_line: lexer.line(),
                    assigned_nul_vars: Vec::new(),
                };
            }
        }
    }
    ParsedText {
        commands: Vec::new(),
        error: Some(Diagnostic {
            line: lexer.line(),
            message: b"token limit exceeded".to_vec(),
            limit: None,
        }),
        fixes: state.structural_fixes,
        final_line: lexer.line(),
        assigned_nul_vars: Vec::new(),
    }
}

fn fail_limit(kind: ParseLimit) -> StepOutcome {
    let error = ParseLimitError::new(kind);
    StepOutcome::Fail(error.to_bytes(), Some(error))
}

impl GrammarState {
    fn current_scope(&self) -> bool {
        self.scopes.last().copied().unwrap_or(true)
    }

    fn all_scopes_active(&self) -> bool {
        self.scopes.iter().all(|&flag| flag)
    }

    fn step(
        &mut self,
        ctx: &ParseContext<'_>,
        config: RunConfig<'_>,
        env: &mut ParseEnv,
        line: u32,
        lex_token: LexToken,
    ) -> StepOutcome {
        self.structural_fixes.merge(lex_token.structural_fixes);
        let phase = mem::replace(&mut self.phase, Phase::Begin);
        if lex_token.token == Token::Error {
            self.record_error_token_fixes(&lex_token, &phase);
            return StepOutcome::Fail(b"syntax error".to_vec(), None);
        }
        match phase {
            Phase::Begin => self.begin_statement(ctx, config, env, lex_token),
            Phase::Named {
                before,
                args,
                cmd_bytes,
            } => self.step_named(config, before, args, cmd_bytes, line, lex_token),
            Phase::Assigned { before } => self.step_assigned(before, lex_token),
            Phase::AfterSemi { before } => {
                self.step_after_semi(ctx, config, env, before, lex_token)
            }
            Phase::Commands(cmds) => self.finish_commands(cmds, &lex_token),
            Phase::Statement(cmds) => self.finish_statement(cmds, &lex_token),
            Phase::Hidden => self.step_hidden(config, env, lex_token),
            Phase::IfTest { before, multiline } => {
                self.step_if_test(ctx, before, multiline, &lex_token)
            }
            Phase::IfBody {
                before,
                multiline,
                condition_fixes,
            } => self.step_if_body(
                ctx,
                config,
                env,
                before,
                multiline,
                condition_fixes,
                lex_token,
            ),
            Phase::ElifTest(style) => self.step_elif_test(ctx, style, &lex_token),
            Phase::BranchNewline => match lex_token.token {
                Token::Newline => StepOutcome::Continue,
                _ => self.syntax_fail(&lex_token),
            },
        }
    }

    fn record_error_token_fixes(&mut self, lex_token: &LexToken, phase: &Phase) {
        if let Some(kind) = lex_token.percent_nul
            && percent_nul_differs(kind, phase, &self.frames, self.has_line)
        {
            self.structural_fixes
                .record(ParseFix::NulEndsPercentKeyword);
        }
        if lex_token.fixes.contains(ParseFix::UnicodeAboveMax) {
            self.structural_fixes.record(ParseFix::UnicodeAboveMax);
        }
        if lex_token.fixes.contains(ParseFix::ByteFfAsEof) {
            self.structural_fixes.record(ParseFix::ByteFfAsEof);
        }
    }

    fn syntax_fail(&mut self, lex_token: &LexToken) -> StepOutcome {
        if lex_token.fixes.contains(ParseFix::ByteFfAsEof) {
            self.structural_fixes.record(ParseFix::ByteFfAsEof);
        }
        StepOutcome::Fail(b"syntax error".to_vec(), None)
    }

    fn step_named(
        &mut self,
        config: RunConfig<'_>,
        mut before: Vec<RawCommand>,
        args: Vec<RawArg>,
        cmd_bytes: u32,
        line: u32,
        lex_token: LexToken,
    ) -> StepOutcome {
        match lex_token.token {
            Token::Word(text) | Token::Equals(text) => self.push_named_word(
                before,
                args,
                cmd_bytes,
                text,
                lex_token.fixes,
                lex_token.quoted_hash_prefix,
            ),
            Token::LBrace => self.open_named_block(before, args, cmd_bytes),
            _ => {
                let mut cmd_fixes = ParseFixes::EMPTY;
                if lex_token.comment_ff_eol && config.file.is_some() {
                    cmd_fixes.record(ParseFix::ByteFfAsEof);
                }
                let cmds = if self.current_scope() {
                    if self.total_commands >= COMMANDS_MAX {
                        return fail_limit(ParseLimit::Commands);
                    }
                    self.total_commands += 1;
                    before.push(RawCommand {
                        line,
                        args,
                        fixes: cmd_fixes,
                    });
                    before
                } else {
                    self.mark_branch_content();
                    Vec::new()
                };
                self.finish_commands(cmds, &lex_token)
            }
        }
    }

    fn push_named_word(
        &mut self,
        before: Vec<RawCommand>,
        mut args: Vec<RawArg>,
        cmd_bytes: u32,
        text: Vec<u8>,
        fixes: ParseFixes,
        quoted_hash_prefix: Option<Vec<u8>>,
    ) -> StepOutcome {
        if args.len() >= ARGUMENTS_MAX {
            return fail_limit(ParseLimit::Arguments);
        }
        let Ok(len) = u32::try_from(text.len()) else {
            return fail_limit(ParseLimit::CommandBytes);
        };
        let Some(next_bytes) = cmd_bytes.checked_add(len) else {
            return fail_limit(ParseLimit::CommandBytes);
        };
        if next_bytes > COMMAND_BYTES_MAX {
            return fail_limit(ParseLimit::CommandBytes);
        }
        args.push(RawArg::Text {
            bytes: text,
            fixes,
            quoted_hash_prefix,
        });
        self.phase = Phase::Named {
            before,
            args,
            cmd_bytes: next_bytes,
        };
        StepOutcome::Continue
    }

    fn open_named_block(
        &mut self,
        before: Vec<RawCommand>,
        args: Vec<RawArg>,
        cmd_bytes: u32,
    ) -> StepOutcome {
        if args.len() >= ARGUMENTS_MAX {
            return fail_limit(ParseLimit::Arguments);
        }
        if self.block_depth >= BLOCK_DEPTH_MAX {
            return fail_limit(ParseLimit::BlockDepth);
        }
        self.block_depth += 1;
        let outer_lines = mem::take(&mut self.lines);
        let outer_has_line = mem::replace(&mut self.has_line, false);
        let outer_fixes = mem::take(&mut self.fixes);
        self.frames.push(Frame::Block {
            outer_lines,
            outer_has_line,
            outer_fixes,
            before,
            args,
            cmd_bytes,
        });
        self.phase = Phase::Begin;
        StepOutcome::Continue
    }

    fn step_assigned(&mut self, before: Vec<RawCommand>, lex_token: LexToken) -> StepOutcome {
        match lex_token.token {
            Token::Word(name) => {
                let Ok(len) = u32::try_from(name.len()) else {
                    return fail_limit(ParseLimit::CommandBytes);
                };
                if len > COMMAND_BYTES_MAX {
                    return fail_limit(ParseLimit::CommandBytes);
                }
                self.phase = Phase::Named {
                    before,
                    args: vec![RawArg::Text {
                        bytes: name,
                        fixes: lex_token.fixes,
                        quoted_hash_prefix: lex_token.quoted_hash_prefix,
                    }],
                    cmd_bytes: len,
                };
                StepOutcome::Continue
            }
            _ => self.finish_commands(Vec::new(), &lex_token),
        }
    }

    fn step_after_semi(
        &mut self,
        ctx: &ParseContext<'_>,
        config: RunConfig<'_>,
        env: &mut ParseEnv,
        before: Vec<RawCommand>,
        lex_token: LexToken,
    ) -> StepOutcome {
        match lex_token.token {
            Token::Word(_) | Token::Equals(_) | Token::If => self.begin_command(
                ctx,
                config,
                env,
                before,
                MultilinePolicy::InlineOnly,
                lex_token,
            ),
            _ => self.finish_commands(before, &lex_token),
        }
    }

    fn step_hidden(
        &mut self,
        config: RunConfig<'_>,
        env: &mut ParseEnv,
        lex_token: LexToken,
    ) -> StepOutcome {
        match lex_token.token {
            Token::Equals(payload) => self.assign(
                config,
                env,
                &payload,
                lex_token.fixes,
                Phase::Statement(Vec::new()),
                EnvVisibility::Hidden,
            ),
            _ => self.syntax_fail(&lex_token),
        }
    }

    fn step_if_test(
        &mut self,
        ctx: &ParseContext<'_>,
        before: Vec<RawCommand>,
        multiline: MultilinePolicy,
        lex_token: &LexToken,
    ) -> StepOutcome {
        match lex_token.token {
            Token::Word(ref test) | Token::Format(ref test) => {
                if self.condition_depth >= CONDITION_DEPTH_MAX {
                    return fail_limit(ParseLimit::ConditionDepth);
                }
                let is_format = matches!(lex_token.token, Token::Format(_));
                let cond_fixes = condition_token_fixes(ctx, test, is_format, lex_token);
                self.scopes.push(eval_truth(ctx, test));
                self.phase = Phase::IfBody {
                    before,
                    multiline,
                    condition_fixes: cond_fixes,
                };
                StepOutcome::Continue
            }
            _ => self.syntax_fail(lex_token),
        }
    }

    fn step_if_body(
        &mut self,
        ctx: &ParseContext<'_>,
        config: RunConfig<'_>,
        env: &mut ParseEnv,
        before: Vec<RawCommand>,
        multiline: MultilinePolicy,
        condition_fixes: ParseFixes,
        lex_token: LexToken,
    ) -> StepOutcome {
        if multiline == MultilinePolicy::AllowMultiline && lex_token.token == Token::Newline {
            self.enter_branches(before, BranchStyle::Multiline, condition_fixes);
            return StepOutcome::Continue;
        }
        self.enter_branches(before, BranchStyle::Inline, condition_fixes);
        self.begin_command(
            ctx,
            config,
            env,
            Vec::new(),
            MultilinePolicy::InlineOnly,
            lex_token,
        )
    }

    fn step_elif_test(
        &mut self,
        ctx: &ParseContext<'_>,
        style: BranchStyle,
        lex_token: &LexToken,
    ) -> StepOutcome {
        match lex_token.token {
            Token::Word(ref test) | Token::Format(ref test) => {
                let is_format = matches!(lex_token.token, Token::Format(_));
                let cond_fixes = condition_token_fixes(ctx, test, is_format, lex_token);
                if let Some(Frame::Branches {
                    condition_fixes: frame_cond,
                    ..
                }) = self.frames.last_mut()
                {
                    frame_cond.merge(cond_fixes);
                }
                if let Some(top) = self.scopes.last_mut() {
                    *top = eval_truth(ctx, test);
                } else {
                    self.scopes.push(eval_truth(ctx, test));
                }
                self.phase = branch_start(style);
                StepOutcome::Continue
            }
            _ => self.syntax_fail(lex_token),
        }
    }

    fn begin_statement(
        &mut self,
        ctx: &ParseContext<'_>,
        config: RunConfig<'_>,
        env: &mut ParseEnv,
        lex_token: LexToken,
    ) -> StepOutcome {
        if matches!(
            self.frames.last(),
            Some(Frame::Branches {
                style: BranchStyle::Inline,
                ..
            })
        ) {
            return self.begin_command(
                ctx,
                config,
                env,
                Vec::new(),
                MultilinePolicy::InlineOnly,
                lex_token,
            );
        }
        match lex_token.token {
            Token::Eof if self.frames.is_empty() => StepOutcome::Done(mem::take(&mut self.lines)),
            Token::Hidden => {
                self.phase = Phase::Hidden;
                StepOutcome::Continue
            }
            Token::Newline | Token::RBrace => self.finish_statement(Vec::new(), &lex_token),
            Token::Elif | Token::Else | Token::Endif => {
                if self.has_line {
                    let lines = mem::take(&mut self.lines);
                    self.end_branch(lines, &lex_token)
                } else {
                    self.syntax_fail(&lex_token)
                }
            }
            _ => self.begin_command(
                ctx,
                config,
                env,
                Vec::new(),
                MultilinePolicy::AllowMultiline,
                lex_token,
            ),
        }
    }

    fn begin_command(
        &mut self,
        _ctx: &ParseContext<'_>,
        config: RunConfig<'_>,
        env: &mut ParseEnv,
        before: Vec<RawCommand>,
        multiline: MultilinePolicy,
        lex_token: LexToken,
    ) -> StepOutcome {
        match lex_token.token {
            Token::Word(name) => {
                let Ok(len) = u32::try_from(name.len()) else {
                    return fail_limit(ParseLimit::CommandBytes);
                };
                if len > COMMAND_BYTES_MAX {
                    return fail_limit(ParseLimit::CommandBytes);
                }
                self.phase = Phase::Named {
                    before,
                    args: vec![RawArg::Text {
                        bytes: name,
                        fixes: lex_token.fixes,
                        quoted_hash_prefix: lex_token.quoted_hash_prefix,
                    }],
                    cmd_bytes: len,
                };
                StepOutcome::Continue
            }
            Token::Equals(payload) => self.assign(
                config,
                env,
                &payload,
                lex_token.fixes,
                Phase::Assigned { before },
                EnvVisibility::Public,
            ),
            Token::If => {
                self.phase = Phase::IfTest { before, multiline };
                StepOutcome::Continue
            }
            _ => self.syntax_fail(&lex_token),
        }
    }

    fn assign(
        &mut self,
        config: RunConfig<'_>,
        env: &mut ParseEnv,
        payload: &[u8],
        token_fixes: ParseFixes,
        next_phase: Phase,
        visibility: EnvVisibility,
    ) -> StepOutcome {
        if payload.len() > ENVIRON_ASSIGN_BYTES_MAX as usize {
            if c_prefix(payload).len() <= ENVIRON_ASSIGN_BYTES_MAX as usize {
                self.structural_fixes.record(ParseFix::EscapedNulTruncates);
            }
            if token_fixes.contains(ParseFix::ByteFfAsEof) {
                self.structural_fixes.record(ParseFix::ByteFfAsEof);
            }
            return StepOutcome::Fail(b"environment variable is too long".to_vec(), None);
        }
        if config.env_write == EnvWriteMode::Apply
            && self.all_scopes_active()
            && let Some(pos) = payload.iter().position(|&byte| byte == b'=')
        {
            self.mark_branch_content();
            let name = payload[..pos].to_vec();
            let value = payload[pos + 1..].to_vec();
            let value_has_nul = value.contains(&0);
            if let Err(error) = env.put(name.clone(), value, visibility) {
                let limit = (error.kind == EnvLimitKind::Variables)
                    .then(|| ParseLimitError::new(ParseLimit::EnvVars));
                return StepOutcome::Fail(error.to_string().into_bytes(), limit);
            }
            if value_has_nul {
                self.assigned_nul_vars.push(name);
            }
            if token_fixes.contains(ParseFix::ByteFfAsEof) {
                self.fixes.record(ParseFix::ByteFfAsEof);
            }
            if token_fixes.contains(ParseFix::NulProtectsQuotedHash) {
                self.fixes.record(ParseFix::NulProtectsQuotedHash);
            }
        }
        self.phase = next_phase;
        StepOutcome::Continue
    }

    fn mark_branch_content(&mut self) {
        if let Some(Frame::Branches { had_content, .. }) = self.frames.last_mut() {
            *had_content = true;
        }
    }

    fn finish_commands(&mut self, cmds: Vec<RawCommand>, lex_token: &LexToken) -> StepOutcome {
        if lex_token.token == Token::Semicolon {
            self.phase = Phase::AfterSemi { before: cmds };
            return StepOutcome::Continue;
        }
        if matches!(
            self.frames.last(),
            Some(Frame::Branches {
                style: BranchStyle::Inline,
                ..
            })
        ) {
            return self.end_branch(cmds, lex_token);
        }
        self.finish_statement(cmds, lex_token)
    }

    fn finish_statement(&mut self, mut cmds: Vec<RawCommand>, lex_token: &LexToken) -> StepOutcome {
        if !self.current_scope() {
            if !cmds.is_empty() {
                self.mark_branch_content();
            }
            cmds.clear();
        }
        match lex_token.token {
            Token::Newline => {
                self.lines.extend(cmds);
                self.has_line = true;
                self.phase = Phase::Begin;
                StepOutcome::Continue
            }
            Token::RBrace => {
                let Some(Frame::Block {
                    outer_lines,
                    outer_has_line,
                    outer_fixes,
                    before,
                    mut args,
                    cmd_bytes,
                }) = self.frames.pop()
                else {
                    return self.syntax_fail(lex_token);
                };
                assert!(self.block_depth > 0, "block frame popped at depth zero");
                self.block_depth -= 1;
                let mut block_lines = mem::replace(&mut self.lines, outer_lines);
                block_lines.extend(cmds);
                let block_fixes = mem::replace(&mut self.fixes, outer_fixes);
                self.has_line = outer_has_line;
                args.push(RawArg::Block {
                    commands: block_lines,
                    fixes: block_fixes,
                });
                self.phase = Phase::Named {
                    before,
                    args,
                    cmd_bytes,
                };
                StepOutcome::Continue
            }
            _ => self.syntax_fail(lex_token),
        }
    }

    fn enter_branches(
        &mut self,
        before: Vec<RawCommand>,
        style: BranchStyle,
        condition_fixes: ParseFixes,
    ) {
        self.condition_depth += 1;
        let outer_lines = mem::take(&mut self.lines);
        let outer_has_line = mem::replace(&mut self.has_line, false);
        let outer_fixes = mem::take(&mut self.fixes);
        self.frames.push(Frame::Branches {
            outer_lines,
            outer_has_line,
            outer_fixes,
            before,
            style,
            selected: None,
            selected_fixes: ParseFixes::EMPTY,
            condition_fixes,
            had_content: false,
            in_else: false,
        });
        self.phase = Phase::Begin;
    }

    fn end_branch(&mut self, cmds: Vec<RawCommand>, lex_token: &LexToken) -> StepOutcome {
        let Some(Frame::Branches {
            outer_lines,
            outer_has_line,
            outer_fixes,
            before,
            style,
            mut selected,
            mut selected_fixes,
            condition_fixes,
            mut had_content,
            in_else,
        }) = self.frames.pop()
        else {
            return self.syntax_fail(lex_token);
        };
        let branch_fixes = mem::take(&mut self.fixes);
        if !cmds.is_empty() {
            had_content = true;
        }
        if selected.is_none() && self.current_scope() {
            selected = Some(cmds);
            selected_fixes = branch_fixes;
        }
        let carry = BranchFrameCarry {
            outer_lines,
            outer_has_line,
            outer_fixes,
            before,
            style,
            selected,
            selected_fixes,
            condition_fixes,
            had_content,
            in_else,
        };
        match lex_token.token {
            Token::Endif => self.close_branch(carry),
            Token::Elif => self.continue_branch(carry, BranchContinuation::Elif),
            Token::Else => self.continue_branch(carry, BranchContinuation::Else),
            _ => self.syntax_fail(lex_token),
        }
    }

    fn close_branch(&mut self, mut carry: BranchFrameCarry) -> StepOutcome {
        assert!(
            self.condition_depth > 0,
            "branch frame popped at depth zero"
        );
        self.condition_depth -= 1;
        let chosen = carry.selected.unwrap_or_default();
        self.lines = carry.outer_lines;
        self.has_line = carry.outer_has_line;
        self.fixes = carry.outer_fixes;
        self.fixes.merge(carry.selected_fixes);
        if carry.had_content {
            self.fixes.merge(carry.condition_fixes);
        }
        self.scopes.pop();
        self.phase = match carry.style {
            BranchStyle::Inline => {
                carry.before.extend(chosen);
                Phase::Commands(carry.before)
            }
            BranchStyle::Multiline => Phase::Statement(chosen),
        };
        StepOutcome::Continue
    }

    fn continue_branch(
        &mut self,
        carry: BranchFrameCarry,
        continuation: BranchContinuation,
    ) -> StepOutcome {
        if carry.in_else {
            return StepOutcome::Fail(b"syntax error".to_vec(), None);
        }
        self.lines.clear();
        self.has_line = false;
        let next_in_else = match continuation {
            BranchContinuation::Else => {
                self.phase = branch_start(carry.style);
                let next_scope = !self.current_scope();
                if let Some(top) = self.scopes.last_mut() {
                    *top = next_scope;
                } else {
                    self.scopes.push(next_scope);
                }
                true
            }
            BranchContinuation::Elif => {
                self.phase = Phase::ElifTest(carry.style);
                false
            }
        };
        self.frames.push(Frame::Branches {
            outer_lines: carry.outer_lines,
            outer_has_line: carry.outer_has_line,
            outer_fixes: carry.outer_fixes,
            before: carry.before,
            style: carry.style,
            selected: carry.selected,
            selected_fixes: carry.selected_fixes,
            condition_fixes: carry.condition_fixes,
            had_content: carry.had_content,
            in_else: next_in_else,
        });
        StepOutcome::Continue
    }
}

struct BranchFrameCarry {
    outer_lines: Vec<RawCommand>,
    outer_has_line: bool,
    outer_fixes: ParseFixes,
    before: Vec<RawCommand>,
    style: BranchStyle,
    selected: Option<Vec<RawCommand>>,
    selected_fixes: ParseFixes,
    condition_fixes: ParseFixes,
    had_content: bool,
    in_else: bool,
}

fn percent_nul_differs(
    kind: PercentNulKind,
    phase: &Phase,
    frames: &[Frame],
    has_line: bool,
) -> bool {
    let inline_branch = matches!(
        frames.last(),
        Some(Frame::Branches {
            style: BranchStyle::Inline,
            in_else: false,
            ..
        })
    );
    let multiline_branch = matches!(
        frames.last(),
        Some(Frame::Branches {
            style: BranchStyle::Multiline,
            in_else: false,
            ..
        })
    );
    match kind {
        PercentNulKind::Hidden | PercentNulKind::Endif => false,
        PercentNulKind::If => matches!(
            phase,
            Phase::Begin | Phase::AfterSemi { .. } | Phase::IfBody { .. }
        ),
        PercentNulKind::Elif => match phase {
            Phase::Begin => inline_branch || (multiline_branch && has_line),
            Phase::Named { .. }
            | Phase::Assigned { .. }
            | Phase::AfterSemi { .. }
            | Phase::Commands(_) => inline_branch,
            Phase::Statement(_)
            | Phase::Hidden
            | Phase::IfTest { .. }
            | Phase::IfBody { .. }
            | Phase::ElifTest(_)
            | Phase::BranchNewline => false,
        },
        PercentNulKind::Else => match phase {
            Phase::Begin
            | Phase::Named { .. }
            | Phase::Assigned { .. }
            | Phase::AfterSemi { .. }
            | Phase::Commands(_) => inline_branch,
            Phase::Statement(_)
            | Phase::Hidden
            | Phase::IfTest { .. }
            | Phase::IfBody { .. }
            | Phase::ElifTest(_)
            | Phase::BranchNewline => false,
        },
        PercentNulKind::Number => matches!(
            phase,
            Phase::Begin
                | Phase::Named { .. }
                | Phase::Assigned { .. }
                | Phase::AfterSemi { .. }
                | Phase::IfTest { .. }
                | Phase::IfBody { .. }
                | Phase::ElifTest(_)
        ),
    }
}

fn condition_token_fixes(
    ctx: &ParseContext<'_>,
    test: &[u8],
    is_format: bool,
    lex_token: &LexToken,
) -> ParseFixes {
    let mut out = ParseFixes::EMPTY;
    if lex_token.fixes.contains(ParseFix::ByteFfAsEof) {
        out.record(ParseFix::ByteFfAsEof);
    }
    let truth = eval_truth(ctx, test);
    if lex_token.fixes.contains(ParseFix::EscapedNulTruncates) {
        let tmux_truth = if is_format && ctx.expand.is_none() {
            false
        } else {
            eval_truth(ctx, c_prefix(test))
        };
        if truth != tmux_truth {
            out.record(ParseFix::EscapedNulTruncates);
        }
    }
    if lex_token.fixes.contains(ParseFix::NulProtectsQuotedHash)
        && let Some(ref prefix) = lex_token.quoted_hash_prefix
        && truth != eval_truth(ctx, prefix)
    {
        out.record(ParseFix::NulProtectsQuotedHash);
    }
    out
}

pub(crate) fn c_prefix(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

const fn branch_start(style: BranchStyle) -> Phase {
    match style {
        BranchStyle::Inline => Phase::Begin,
        BranchStyle::Multiline => Phase::BranchNewline,
    }
}

fn eval_truth(ctx: &ParseContext<'_>, test: &[u8]) -> bool {
    let expanded = match ctx.expand {
        Some(expand) => expand(test),
        None => test.to_vec(),
    };
    !expanded.is_empty() && expanded != b"0"
}
