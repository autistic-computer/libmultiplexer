#![no_main]

use libfuzzer_sys::fuzz_target;
use multiplexer_lang::{
    ARGUMENTS_MAX, COMMAND_BYTES_MAX, Command, CommandAlias, CommandValue, EnvVisibility,
    ParseContext, ParseEnv, TOTAL_BYTES_MAX, UserHome, lookup_command, parse_arguments,
    parse_command, parse_file, parse_string, parse_strtonum, print_command, print_escaped,
    print_list, source_file,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum FlagMode {
    Bare,
    Required,
    Optional,
}

fn flag_mode(template: &[u8], flag: u8) -> Option<FlagMode> {
    let pos = template.iter().position(|&b| b == flag)?;
    if template.get(pos + 1) != Some(&b':') {
        return Some(FlagMode::Bare);
    }
    if template.get(pos + 2) == Some(&b':') {
        Some(FlagMode::Optional)
    } else {
        Some(FlagMode::Required)
    }
}

fn skips_optional(arg: &[u8]) -> bool {
    arg.len() >= 2 && arg[0] == b'-' && (arg[1] == b'-' || arg[1].is_ascii_alphabetic())
}

fn is_flag_word(arg: &[u8]) -> bool {
    arg.len() >= 2 && arg[0] == b'-'
}

fn is_continuation(byte: u8) -> bool {
    (0x80..=0xbf).contains(&byte)
}

fn utf8_seq_len(bytes: &[u8]) -> Option<usize> {
    match bytes {
        [a, b, ..] if (0xc2..=0xdf).contains(a) && is_continuation(*b) => Some(2),
        [a, b, c, ..]
            if (0xe0..=0xef).contains(a)
                && is_continuation(*b)
                && is_continuation(*c)
                && (*a != 0xe0 || *b >= 0xa0)
                && (*a != 0xed || *b < 0xa0) =>
        {
            Some(3)
        }
        [a, b, c, d, ..]
            if (0xf0..=0xf4).contains(a)
                && is_continuation(*b)
                && is_continuation(*c)
                && is_continuation(*d)
                && (*a != 0xf0 || *b >= 0x90) =>
        {
            Some(4)
        }
        _ => None,
    }
}

fn is_printable_word(word: &[u8]) -> bool {
    if word.len() <= 1 {
        return true;
    }
    if word.iter().any(|byte| b" #';${}%".contains(byte)) {
        return true;
    }
    if !word.contains(&b'"') {
        return true;
    }
    let mut index = 0usize;
    while index < word.len() {
        let rest = &word[index..];
        if let Some(len) = utf8_seq_len(rest) {
            index += len;
        } else {
            let b = rest[0];
            if !(b' '..=b'~').contains(&b) || b == b'\\' {
                return false;
            }
            index += 1;
        }
    }
    true
}

fn in_printable_domain(ctx: &ParseContext<'_>, commands: &[Command]) -> bool {
    let mut stack = vec![commands];
    let mut total_bytes: u32 = 0;
    while let Some(list) = stack.pop() {
        let Some(first) = list.first() else {
            continue;
        };
        let group = first.group;
        for cmd in list {
            if cmd.group != group {
                return false;
            }
            if ctx.aliases.iter().any(|alias| alias.name == cmd.name()) {
                return false;
            }
            let Ok(entry) = lookup_command(cmd.name()) else {
                return false;
            };
            let Some(template) = entry.template else {
                return false;
            };
            let mut printed_args: usize = 1;
            let Ok(mut cmd_bytes) = u32::try_from(cmd.name().len()) else {
                return false;
            };
            let mut bare_count: u32 = 0;
            let mut last_omitted = false;
            let mut prev_flag: Option<u8> = None;
            for (idx, flag) in cmd.flags.iter().enumerate() {
                if prev_flag.is_some_and(|prev| prev >= flag.flag) {
                    return false;
                }
                prev_flag = Some(flag.flag);
                let Some(mode) = flag_mode(template.flags, flag.flag) else {
                    return false;
                };
                match mode {
                    FlagMode::Bare => {
                        if flag.missing_first || !flag.values.is_empty() || flag.count == 0 {
                            return false;
                        }
                        let Some(next_bare) = bare_count.checked_add(flag.count) else {
                            return false;
                        };
                        bare_count = next_bare;
                    }
                    FlagMode::Required => {
                        if flag.missing_first
                            || flag.values.is_empty()
                            || flag.count as usize != flag.values.len()
                        {
                            return false;
                        }
                        for value in &flag.values {
                            if !is_printable_word(value) {
                                return false;
                            }
                            printed_args = printed_args.saturating_add(2);
                            let Ok(vlen) = u32::try_from(value.len()) else {
                                return false;
                            };
                            let Some(next) =
                                cmd_bytes.checked_add(2).and_then(|n| n.checked_add(vlen))
                            else {
                                return false;
                            };
                            cmd_bytes = next;
                        }
                        last_omitted = false;
                    }
                    FlagMode::Optional => {
                        if flag.missing_first {
                            if flag.count != 1 || !flag.values.is_empty() {
                                return false;
                            }
                            if let Some(next_flag) = cmd.flags[idx + 1..]
                                .iter()
                                .find(|f| f.missing_first || !f.values.is_empty())
                                && !next_flag.flag.is_ascii_alphabetic()
                            {
                                return false;
                            }
                            printed_args = printed_args.saturating_add(1);
                            let Some(next) = cmd_bytes.checked_add(2) else {
                                return false;
                            };
                            cmd_bytes = next;
                            last_omitted = true;
                        } else {
                            if flag.values.is_empty() || flag.count as usize != flag.values.len() {
                                return false;
                            }
                            for value in &flag.values {
                                if skips_optional(value) || !is_printable_word(value) {
                                    return false;
                                }
                                printed_args = printed_args.saturating_add(2);
                                let Ok(vlen) = u32::try_from(value.len()) else {
                                    return false;
                                };
                                let Some(next) =
                                    cmd_bytes.checked_add(2).and_then(|n| n.checked_add(vlen))
                                else {
                                    return false;
                                };
                                cmd_bytes = next;
                            }
                            last_omitted = false;
                        }
                    }
                }
            }
            if bare_count > 0 {
                printed_args = printed_args.saturating_add(1);
                let Some(cluster_len) = bare_count.checked_add(1) else {
                    return false;
                };
                if cluster_len > COMMAND_BYTES_MAX {
                    return false;
                }
                let Some(next) = cmd_bytes.checked_add(cluster_len) else {
                    return false;
                };
                cmd_bytes = next;
            }
            if last_omitted {
                printed_args = printed_args.saturating_add(1);
                let Some(next) = cmd_bytes.checked_add(2) else {
                    return false;
                };
                cmd_bytes = next;
            } else if matches!(cmd.positionals.first(), Some(CommandValue::Text(w)) if is_flag_word(w))
            {
                return false;
            }
            for pos in &cmd.positionals {
                printed_args = printed_args.saturating_add(1);
                match pos {
                    CommandValue::Text(word) => {
                        if !is_printable_word(word) {
                            return false;
                        }
                        let Ok(wlen) = u32::try_from(word.len()) else {
                            return false;
                        };
                        let Some(next) = cmd_bytes.checked_add(wlen) else {
                            return false;
                        };
                        cmd_bytes = next;
                    }
                    CommandValue::Block(inner) => stack.push(inner),
                }
            }
            if printed_args > ARGUMENTS_MAX || cmd_bytes > COMMAND_BYTES_MAX {
                return false;
            }
            let Some(next_total) = total_bytes.checked_add(cmd_bytes) else {
                return false;
            };
            if next_total > TOTAL_BYTES_MAX {
                return false;
            }
            total_bytes = next_total;
        }
    }
    true
}

fn same_commands(left: &[Command], right: &[Command]) -> bool {
    let mut stack = vec![(left, right)];
    while let Some((a, b)) = stack.pop() {
        if a.len() != b.len() {
            return false;
        }
        for (ca, cb) in a.iter().zip(b.iter()) {
            if ca.kind != cb.kind
                || ca.flags != cb.flags
                || ca.positionals.len() != cb.positionals.len()
            {
                return false;
            }
            for (pa, pb) in ca.positionals.iter().zip(cb.positionals.iter()) {
                match (pa, pb) {
                    (CommandValue::Text(ta), CommandValue::Text(tb)) => {
                        if ta != tb {
                            return false;
                        }
                    }
                    (CommandValue::Block(ba), CommandValue::Block(bb)) => {
                        stack.push((ba, bb));
                    }
                    _ => return false,
                }
            }
        }
    }
    true
}

fn assert_parse_invariants(
    ctx: &ParseContext<'_>,
    commands: &[Command],
    expected_file: Option<&[u8]>,
    min_line: u32,
    max_line: u32,
) {
    let mut stack = vec![commands];
    while let Some(list) = stack.pop() {
        let mut prev_group: Option<u32> = None;
        for cmd in list {
            if let Some(prev) = prev_group {
                assert!(
                    cmd.group >= prev,
                    "group id decreased: {} < {}",
                    cmd.group,
                    prev
                );
            }
            prev_group = Some(cmd.group);
            assert_eq!(cmd.file.as_deref(), expected_file);
            assert!(
                cmd.line >= min_line && cmd.line <= max_line,
                "command line {} outside {}..={}",
                cmd.line,
                min_line,
                max_line
            );
            for pos in &cmd.positionals {
                if let CommandValue::Block(inner) = pos {
                    stack.push(inner);
                }
            }
        }
    }

    let printed = print_list(commands);
    let _ = print_escaped(commands);
    for cmd in commands {
        let _ = print_command(cmd);
    }
    if in_printable_domain(ctx, commands) {
        let mut re_env = ParseEnv::new();
        let reparsed = parse_string(ctx, &mut re_env, &printed)
            .result
            .expect("printable commands must reparse");
        assert!(
            same_commands(commands, &reparsed),
            "round-trip commands differed for {:?}",
            String::from_utf8_lossy(&printed)
        );
        assert_eq!(print_list(&reparsed), printed);
    }
}

fuzz_target!(|data: &[u8]| {
    let user_homes = [UserHome {
        user: b"root".to_vec(),
        path: b"/root".to_vec(),
    }];
    let aliases = [
        CommandAlias {
            name: b"splitp".to_vec(),
            value: b"split-window".to_vec(),
        },
        CommandAlias {
            name: b"combo".to_vec(),
            value: b"list-sessions ; display-message".to_vec(),
        },
    ];
    let ctx = ParseContext {
        home: Some(b"/home/fuzz"),
        user_homes: &user_homes,
        aliases: &aliases,
        expand: None,
    };

    let mut base_env = ParseEnv::new();
    let _ = base_env.put(
        b"HOME".to_vec(),
        b"/home/fuzz".to_vec(),
        EnvVisibility::Public,
    );
    let _ = base_env.put(b"A".to_vec(), b"value".to_vec(), EnvVisibility::Public);

    let newlines = u32::try_from(data.iter().filter(|&&b| b == b'\n').count()).unwrap_or(u32::MAX);
    let cr_reconsume = u32::try_from(data.iter().filter(|&&b| b == b'\r').count())
        .unwrap_or(u32::MAX)
        .min(newlines);
    let max_str_line = newlines.saturating_add(cr_reconsume);
    let max_file_line = newlines.saturating_add(1).saturating_add(cr_reconsume);

    let mut str_env = base_env.clone();
    let str_outcome = parse_string(&ctx, &mut str_env, data);
    match str_outcome.result {
        Ok(commands) => assert_parse_invariants(&ctx, &commands, None, 0, max_str_line),
        Err(err) => assert!(err.line <= max_str_line),
    }

    let mut file_env = base_env.clone();
    let file_outcome = parse_file(&ctx, &mut file_env, b"-", data);
    match file_outcome.result {
        Ok(commands) => {
            assert_parse_invariants(&ctx, &commands, Some(b"-"), 1, max_file_line);
        }
        Err(err) => {
            assert!(err.line >= 1 && err.line <= max_file_line);
        }
    }

    let _ = source_file(&ctx, &base_env, b"-", data);

    let argv: Vec<&[u8]> = if data.is_empty() {
        Vec::new()
    } else {
        data.split(|&byte| byte == 0).collect()
    };
    let mut argv_env = base_env;
    let argv_outcome = parse_arguments(&ctx, &mut argv_env, &argv);
    if let Ok(commands) = argv_outcome.result {
        assert_parse_invariants(&ctx, &commands, None, 0, 0);
    }
    let _ = parse_command(&argv);
    let _ = parse_strtonum(data, i64::MIN, i64::MAX);
});
