use multiplexer_lang::{
    ARGUMENTS_MAX, BLOCK_DEPTH_MAX, COMMAND_ARGUMENT_BYTES_MAX, COMMAND_BYTES_MAX,
    CONDITION_DEPTH_MAX, CommandAlias, CommandValue, ENV_NAME_BYTES_MAX, ENV_TOTAL_BYTES_MAX,
    ENV_VALUE_BYTES_MAX, ENV_VARS_MAX, EnvLimitError, EnvLimitKind, EnvVisibility, FILE_BYTES_MAX,
    FORMAT_DEPTH_MAX, ParseContext, ParseEnv, ParseFix, ParseLimit, ParseLimitError, UserHome,
    parse_arguments, parse_command, parse_file, parse_string, print_escaped, print_list,
    source_file,
};

#[test]
fn fix_escaped_nul_truncates() {
    let mut env = ParseEnv::new();
    let outcome = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"send-keys \"a\\000\\377b\"",
    );
    let commands = outcome.result.unwrap();
    assert_eq!(print_list(&commands), b"send-keys a\\000\\377b");
    let fixes: Vec<ParseFix> = outcome.fixes.iter().collect();
    assert_eq!(fixes, vec![ParseFix::EscapedNulTruncates]);
}

#[test]
fn fix_byte_ff_as_eof() {
    let mut env = ParseEnv::new();
    let outcome = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"display-message a \xff\xff display-message b",
    );
    let error = outcome.result.unwrap_err();
    assert_eq!(
        error.message,
        b"command display-message: too many arguments (need at most 1)"
    );
    let fixes: Vec<ParseFix> = outcome.fixes.iter().collect();
    assert_eq!(fixes, vec![ParseFix::ByteFfAsEof]);
}

#[test]
fn fix_unicode_above_max() {
    let mut env = ParseEnv::new();
    let outcome = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"display-message \"\\U00110000\"",
    );
    let error = outcome.result.unwrap_err();
    assert_eq!(error.message, b"invalid \\U argument");
    let fixes: Vec<ParseFix> = outcome.fixes.iter().collect();
    assert_eq!(fixes, vec![ParseFix::UnicodeAboveMax]);
}

#[test]
fn fix_nul_ends_percent_keyword() {
    let env = ParseEnv::new();
    let outcome = source_file(
        &ParseContext::empty(),
        &env,
        b"-",
        b"list-sessions\n%if\x001\nlist-windows\n%endif\n",
    );
    assert_eq!(outcome.output, b"-:2: syntax error\n");
    let fixes: Vec<ParseFix> = outcome.fixes.iter().collect();
    assert_eq!(fixes, vec![ParseFix::NulEndsPercentKeyword]);
}

#[test]
fn fix_nul_protects_quoted_hash() {
    let env = ParseEnv::new();
    let outcome = source_file(
        &ParseContext::empty(),
        &env,
        b"-",
        b"display-message \"a\n  #\x00drop\n  b\"\n",
    );
    assert_eq!(outcome.output, b"-:3: display-message a\\n\\nb\n");
    let fixes: Vec<ParseFix> = outcome.fixes.iter().collect();
    assert_eq!(fixes, vec![ParseFix::NulProtectsQuotedHash]);
}

#[test]
fn kept_parse_quirks_and_language_features() {
    let mut env = ParseEnv::new();
    let outcome = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"display-message a ; FOO=bar ; display-message $FOO",
    );
    assert!(outcome.fixes.is_empty());
    assert_eq!(print_list(&outcome.result.unwrap()), b"display-message bar");

    let mut env = ParseEnv::new();
    let outcome = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"%if 1 A=1 %elif 1 A=2 %endif ; display-message $A",
    );
    assert!(outcome.fixes.is_empty());
    assert_eq!(print_list(&outcome.result.unwrap()), b"display-message 2");

    let mut env = ParseEnv::new();
    let outcome = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"%hidden KEEP=1\n%hidden DROP=1\nDROP=2\ndisplay-message $DROP",
    );
    assert!(outcome.fixes.is_empty());
    assert_eq!(print_list(&outcome.result.unwrap()), b"display-message 2");
    assert_eq!(env.hidden_names(), vec![b"KEEP".to_vec()]);

    let aliases = [
        CommandAlias::from_definition(b"choose-window=choose-tree -w").unwrap(),
        CommandAlias::from_definition(b"splitp=split-window").unwrap(),
    ];
    let user_homes = [UserHome {
        user: b"alice".to_vec(),
        path: b"/home/alice".to_vec(),
    }];
    let ctx = ParseContext {
        home: Some(b"/home/me"),
        user_homes: &user_homes,
        aliases: &aliases,
        expand: None,
    };
    let mut env = ParseEnv::new();
    let blocked = parse_string(&ctx, &mut env, b"choose-window { splitp }");
    assert_eq!(
        blocked.result.unwrap_err().message,
        b"unknown command: splitp"
    );

    let tilde = parse_string(&ctx, &mut env, b"display-message ~alice/bin");
    assert_eq!(
        print_list(&tilde.result.unwrap()),
        b"display-message /home/alice/bin"
    );

    let argv = parse_arguments(
        &ParseContext::empty(),
        &mut env,
        &[
            b"resize-pane",
            b"-D",
            b"-D7",
            b";",
            b"display-message",
            b"--",
            b"-p",
        ],
    );
    assert!(argv.fixes.is_empty());
    assert_eq!(
        print_escaped(&argv.result.unwrap()),
        b"resize-pane -D -- \\; display-message -p"
    );

    let quoted_hash_nl = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"display-message 'line1\n  #\nDROP\n  line2'",
    );
    assert!(quoted_hash_nl.fixes.is_empty());
    assert_eq!(
        print_list(&quoted_hash_nl.result.unwrap()),
        b"display-message line1\\n\\nline2"
    );
}

#[test]
fn enforces_named_parser_limits() {
    let mut env = ParseEnv::new();
    let oversized = vec![b'a'; COMMAND_BYTES_MAX as usize + 1];
    let err = parse_string(&ParseContext::empty(), &mut env, &oversized)
        .result
        .unwrap_err();
    assert_eq!(err.message, b"command is too long");

    let mut deep = Vec::new();
    for _ in 0..=BLOCK_DEPTH_MAX {
        deep.extend_from_slice(b"bind-key x { ");
    }
    deep.extend_from_slice(b"list-sessions");
    for _ in 0..=BLOCK_DEPTH_MAX {
        deep.extend_from_slice(b" }");
    }
    let err = parse_string(&ParseContext::empty(), &mut env, &deep)
        .result
        .unwrap_err();
    assert_eq!(err.message, b"block nesting limit exceeded");

    let mut many_args: Vec<&[u8]> = vec![b"send-keys"];
    many_args.resize(ARGUMENTS_MAX + 1, b"x");
    let err = parse_arguments(&ParseContext::empty(), &mut env, &many_args)
        .result
        .unwrap_err();
    assert_eq!(
        err.message,
        format!("too many arguments (max {ARGUMENTS_MAX})").into_bytes()
    );

    let mut env = ParseEnv::new();
    env.put(b"A".to_vec(), vec![b'x'; 8_000], EnvVisibility::Public)
        .unwrap();
    let expanded = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"display-message $A$A$A$A$A$A$A$A$A",
    );
    assert_eq!(expanded.result.unwrap_err().message, b"command is too long");
}

#[test]
fn fix_triggers_match_observable_differences_and_tilde_stops_at_nul() {
    let mut env = ParseEnv::new();
    let comment_ff = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"display-message hi # comment \xff\n",
    );
    assert_eq!(
        print_list(&comment_ff.result.unwrap()),
        b"display-message hi"
    );
    assert!(comment_ff.fixes.is_empty());

    let bad_percent = source_file(&ParseContext::empty(), &env, b"-", b"%bad\x00word\n");
    assert_eq!(bad_percent.output, b"-:1: syntax error\n");
    assert!(bad_percent.fixes.is_empty());

    let dead_branch = parse_string(
        &ParseContext::empty(),
        &mut env,
        b"%if 0\ndisplay-message \"a\\000b\"\n%endif",
    );
    assert!(dead_branch.result.unwrap().is_empty());
    assert!(dead_branch.fixes.is_empty());

    let mut home_env = ParseEnv::new();
    home_env
        .put(b"HOME".to_vec(), b"/h".to_vec(), EnvVisibility::Public)
        .unwrap();
    let tilde_nul = source_file(
        &ParseContext::empty(),
        &home_env,
        b"-",
        b"display-message ~\x00x\n",
    );
    assert_eq!(tilde_nul.output, b"-:1: display-message /h\\000x\n");
    let fixes: Vec<ParseFix> = tilde_nul.fixes.iter().collect();
    assert_eq!(fixes, vec![ParseFix::EscapedNulTruncates]);
}

#[test]
fn byte_limits_apply_across_alias_expansion_and_argv() {
    let mut alias_val = b"display-message ".to_vec();
    alias_val.resize(60_000, b'a');
    let aliases = [CommandAlias {
        name: b"big".to_vec(),
        value: alias_val,
    }];
    let ctx = ParseContext {
        home: None,
        user_homes: &[],
        aliases: &aliases,
        expand: None,
    };

    let mut env = ParseEnv::new();
    let mut repeated = Vec::new();
    for i in 0..20 {
        if i > 0 {
            repeated.extend_from_slice(b" ; ");
        }
        repeated.extend_from_slice(b"big");
    }
    let err = parse_string(&ctx, &mut env, &repeated).result.unwrap_err();
    assert_eq!(err.message, b"input exceeds byte limit");
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::InputBytes))
    );

    let mut suffix_call = b"big ".to_vec();
    suffix_call.resize(10_000, b'b');
    let err = parse_string(&ctx, &mut env, &suffix_call)
        .result
        .unwrap_err();
    assert_eq!(err.message, b"command is too long");
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::CommandBytes))
    );

    let big_word = vec![b'x'; COMMAND_BYTES_MAX as usize + 1];
    let err = parse_arguments(
        &ParseContext::empty(),
        &mut env,
        &[b"display-message", &big_word],
    )
    .result
    .unwrap_err();
    assert_eq!(err.message, b"command is too long");
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::CommandBytes))
    );

    let huge_arg = vec![b'x'; COMMAND_ARGUMENT_BYTES_MAX as usize];
    let err = parse_command(&[b"display-message", &huge_arg]).unwrap_err();
    assert_eq!(err.as_bytes(), b"command is too long");
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::with_max(
            ParseLimit::CommandBytes,
            COMMAND_ARGUMENT_BYTES_MAX
        ))
    );
}

#[test]
fn parse_file_applies_env_groups_lines_and_reports_file_line() {
    let mut env = ParseEnv::new();
    let input = b"FOO=bar\n%hidden SEC=1\ndisplay-message $FOO ; list-sessions\nif-shell -F 1 {\nlist-windows\n}\n";
    let outcome = parse_file(&ParseContext::empty(), &mut env, b"cfg.conf", input);
    assert!(outcome.fixes.is_empty());
    let commands = outcome.result.unwrap();
    assert_eq!(commands.len(), 3);
    assert_eq!(env.get(b"FOO"), Some(b"bar".as_slice()));
    assert_eq!(env.hidden_names(), vec![b"SEC".to_vec()]);
    assert_eq!(commands[0].file.as_deref(), Some(b"cfg.conf".as_slice()));
    assert_eq!(commands[0].line, 3);
    assert_eq!(commands[1].line, 3);
    assert_eq!(commands[0].group, commands[1].group);
    assert_eq!(commands[2].file.as_deref(), Some(b"cfg.conf".as_slice()));
    assert_eq!(commands[2].line, 5);
    assert!(commands[2].group > commands[1].group);
    let CommandValue::Block(inner) = &commands[2].positionals[1] else {
        panic!("expected nested block positional");
    };
    assert_eq!(inner.len(), 1);
    assert_eq!(inner[0].file.as_deref(), Some(b"cfg.conf".as_slice()));
    assert_eq!(inner[0].line, 5);
    assert_eq!(
        print_list(&commands),
        b"display-message bar ; list-sessions ;; if-shell -F 1 { list-windows }"
    );

    let err = parse_file(
        &ParseContext::empty(),
        &mut env,
        b"cfg.conf",
        b"list-sessions\nbogus\n",
    )
    .result
    .unwrap_err();
    assert_eq!(err.line, 2);
    assert_eq!(err.message, b"cfg.conf:2: unknown command: bogus");
    assert_eq!(err.limit(), None);
}

#[test]
fn typed_limit_errors_cover_all_nine_recorded_limits() {
    let mut env = ParseEnv::new();
    let mut args_input = b"list-sessions".to_vec();
    for _ in 0..ARGUMENTS_MAX {
        args_input.extend_from_slice(b" x");
    }
    let err = parse_string(&ParseContext::empty(), &mut env, &args_input)
        .result
        .unwrap_err();
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::Arguments))
    );
    assert_eq!(err.limit().unwrap().quirk_id(), "limit.parse.arguments");

    let cmd_bytes = format!(
        "A={}\nB={}\nC={}\n%if 0\ndisplay-message {}{}{}{}\n%endif",
        "a".repeat(100),
        "${A}".repeat(10),
        "${B}".repeat(16),
        "${C}".repeat(4),
        "${B}",
        "${A}".repeat(5),
        "a".repeat(22),
    );
    let err = parse_string(
        &ParseContext::empty(),
        &mut ParseEnv::new(),
        cmd_bytes.as_bytes(),
    )
    .result
    .unwrap_err();
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::CommandBytes))
    );
    assert_eq!(err.limit().unwrap().quirk_id(), "limit.parse.command-bytes");

    let input_bytes = format!(
        "A={}\nB={}\nC={}\n%if 0\n{}display-message {}{}{}\n%endif",
        "a".repeat(100),
        "${A}".repeat(10),
        "${B}".repeat(16),
        "display-message ${C}\n".repeat(64),
        "${B}".repeat(6),
        "${A}".repeat(4),
        "a".repeat(86),
    );
    let err = parse_string(
        &ParseContext::empty(),
        &mut ParseEnv::new(),
        input_bytes.as_bytes(),
    )
    .result
    .unwrap_err();
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::InputBytes))
    );
    assert_eq!(err.limit().unwrap().quirk_id(), "limit.parse.input-bytes");

    let mut big_file = Vec::with_capacity(FILE_BYTES_MAX as usize + 1);
    big_file.push(b'#');
    big_file.resize(FILE_BYTES_MAX as usize, b'a');
    big_file.push(b'\n');
    let sf = source_file(&ParseContext::empty(), &ParseEnv::new(), b"-", &big_file);
    assert_eq!(sf.output, b"-:1: file is too large\n");
    assert_eq!(sf.limit, Some(ParseLimitError::new(ParseLimit::FileBytes)));
    assert_eq!(sf.limit.unwrap().quirk_id(), "limit.parse.file-bytes");
    let pf_err = parse_file(
        &ParseContext::empty(),
        &mut ParseEnv::new(),
        b"-",
        &big_file,
    )
    .result
    .unwrap_err();
    assert_eq!(
        pf_err.limit(),
        Some(ParseLimitError::new(ParseLimit::FileBytes))
    );
}

#[test]
fn typed_limit_errors_cover_commands_env_and_depths() {
    let mut alias_rhs = Vec::new();
    for i in 0..1024 {
        if i > 0 {
            alias_rhs.push(b';');
        }
        alias_rhs.extend_from_slice(b"ls");
    }
    let aliases = [CommandAlias {
        name: b"c".to_vec(),
        value: alias_rhs,
    }];
    let ctx = ParseContext {
        home: None,
        user_homes: &[],
        aliases: &aliases,
        expand: None,
    };
    let mut many_cmds = Vec::new();
    for _ in 0..64 {
        many_cmds.extend_from_slice(b"c;");
    }
    many_cmds.extend_from_slice(b"ls");
    let err = parse_string(&ctx, &mut ParseEnv::new(), &many_cmds)
        .result
        .unwrap_err();
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::Commands))
    );
    assert_eq!(err.limit().unwrap().quirk_id(), "limit.parse.commands");

    let mut many_vars = Vec::new();
    for i in 0..=ENV_VARS_MAX {
        many_vars.extend_from_slice(format!("V{i}=1\n").as_bytes());
    }
    let err = parse_file(
        &ParseContext::empty(),
        &mut ParseEnv::new(),
        b"-",
        &many_vars,
    )
    .result
    .unwrap_err();
    assert_eq!(err.line, ENV_VARS_MAX + 1);
    assert_eq!(err.limit(), Some(ParseLimitError::new(ParseLimit::EnvVars)));
    assert_eq!(err.limit().unwrap().quirk_id(), "limit.parse.env-vars");

    let blocks = format!(
        "{}list-sessions{}",
        "if-shell -F 1 { ".repeat(BLOCK_DEPTH_MAX as usize + 1),
        " }".repeat(BLOCK_DEPTH_MAX as usize + 1),
    );
    let err = parse_string(
        &ParseContext::empty(),
        &mut ParseEnv::new(),
        blocks.as_bytes(),
    )
    .result
    .unwrap_err();
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::BlockDepth))
    );
    assert_eq!(err.limit().unwrap().quirk_id(), "limit.parse.block-depth");

    let conds = format!(
        "{}list-sessions\n{}",
        "%if 1\n".repeat(CONDITION_DEPTH_MAX as usize + 1),
        "%endif\n".repeat(CONDITION_DEPTH_MAX as usize + 1),
    );
    let err = parse_string(
        &ParseContext::empty(),
        &mut ParseEnv::new(),
        conds.as_bytes(),
    )
    .result
    .unwrap_err();
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::ConditionDepth))
    );
    assert_eq!(
        err.limit().unwrap().quirk_id(),
        "limit.parse.condition-depth"
    );

    let fmts = format!(
        "%if {}1{}\nlist-sessions\n%endif",
        "#{".repeat(FORMAT_DEPTH_MAX as usize + 1),
        "}".repeat(FORMAT_DEPTH_MAX as usize + 1),
    );
    let err = parse_string(
        &ParseContext::empty(),
        &mut ParseEnv::new(),
        fmts.as_bytes(),
    )
    .result
    .unwrap_err();
    assert_eq!(
        err.limit(),
        Some(ParseLimitError::new(ParseLimit::FormatDepth))
    );
    assert_eq!(err.limit().unwrap().quirk_id(), "limit.parse.format-depth");
}

#[test]
fn parse_env_ordered_lookup_and_byte_limits() {
    let mut env = ParseEnv::new();
    for i in (0..ENV_VARS_MAX).rev() {
        let name = format!("K{i:04}").into_bytes();
        env.put(name, b"v".to_vec(), EnvVisibility::Hidden).unwrap();
    }
    assert_eq!(env.len(), ENV_VARS_MAX as usize);
    assert_eq!(env.get(b"K0000"), Some(b"v".as_slice()));
    assert_eq!(env.hidden_names()[0], b"K0000");
    assert_eq!(env.hidden_names()[ENV_VARS_MAX as usize - 1], b"K4095");
    assert_eq!(
        env.put(b"EXTRA".to_vec(), b"1".to_vec(), EnvVisibility::Public),
        Err(EnvLimitError {
            kind: EnvLimitKind::Variables,
            max: ENV_VARS_MAX,
        })
    );

    let mut env = ParseEnv::new();
    assert_eq!(
        env.put(
            vec![b'a'; ENV_NAME_BYTES_MAX as usize + 1],
            b"1".to_vec(),
            EnvVisibility::Public,
        ),
        Err(EnvLimitError {
            kind: EnvLimitKind::NameBytes,
            max: ENV_NAME_BYTES_MAX,
        })
    );
    assert_eq!(
        env.put(
            b"V".to_vec(),
            vec![b'x'; ENV_VALUE_BYTES_MAX as usize + 1],
            EnvVisibility::Public,
        ),
        Err(EnvLimitError {
            kind: EnvLimitKind::ValueBytes,
            max: ENV_VALUE_BYTES_MAX,
        })
    );

    let chunk = vec![b'z'; ENV_VALUE_BYTES_MAX as usize];
    for i in 0..15 {
        env.put(
            format!("B{i:02}").into_bytes(),
            chunk.clone(),
            EnvVisibility::Public,
        )
        .unwrap();
    }
    env.put(b"KEEP".to_vec(), b"old".to_vec(), EnvVisibility::Public)
        .unwrap();
    env.put(b"FILL".to_vec(), vec![b'y'; 128_000], EnvVisibility::Public)
        .unwrap();
    assert_eq!(
        env.put(b"KEEP".to_vec(), chunk, EnvVisibility::Public),
        Err(EnvLimitError {
            kind: EnvLimitKind::TotalBytes,
            max: ENV_TOTAL_BYTES_MAX,
        })
    );
    assert_eq!(env.get(b"KEEP"), Some(b"old".as_slice()));
}

#[test]
fn printed_commands_round_trip_with_monotonic_groups_and_bounded_lines() {
    let mut env = ParseEnv::new();
    let input =
        b"display-message \"a 'b' $c\" ; if-shell -F 1 { list-sessions ; display-message 'x\"y' }";
    let commands = parse_string(&ParseContext::empty(), &mut env, input)
        .result
        .unwrap();
    assert_eq!(commands.len(), 2);
    assert!(commands[1].group >= commands[0].group);
    assert_eq!(commands[0].line, 0);
    assert_eq!(commands[1].line, 0);
    let printed = print_list(&commands);
    let reparsed = parse_string(&ParseContext::empty(), &mut ParseEnv::new(), &printed)
        .result
        .unwrap();
    assert_eq!(print_list(&reparsed), printed);
    assert_eq!(commands.len(), reparsed.len());
    assert_eq!(commands[0].kind, reparsed[0].kind);
    assert_eq!(commands[0].flags, reparsed[0].flags);
    assert_eq!(commands[0].positionals, reparsed[0].positionals);
    assert_eq!(commands[1].kind, reparsed[1].kind);
    assert_eq!(commands[1].flags, reparsed[1].flags);
    assert_eq!(commands[1].positionals.len(), reparsed[1].positionals.len());
}
