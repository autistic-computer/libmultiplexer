use multiplexer_text::vis;

use crate::model::{Command, CommandFlag, CommandValue};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeparatorStyle {
    Grouped,
    Escaped,
}

enum PrintTask<'cmd> {
    List {
        commands: &'cmd [Command],
        next: usize,
        style: SeparatorStyle,
    },
    Positionals {
        values: &'cmd [CommandValue],
        next: usize,
    },
    CloseBlock,
}

/// Format one parsed [`Command`] back into tmux command syntax.
///
/// Writes the full command name, bare flags clustered under one `-`, valued
/// flags as `-f value`, `--` if the last valued flag omitted an optional
/// argument, and escaped positionals or `{ ... }` command blocks.
///
/// ```
/// use multiplexer_lang::{
///     ParseContext, ParseEnv, parse_string, print_command,
/// };
///
/// let mut env = ParseEnv::new();
/// let cmds = parse_string(&ParseContext::empty(), &mut env, b"new -d -s work")
///     .result
///     .unwrap();
/// assert_eq!(print_command(&cmds[0]), b"new-session -d -s work");
/// ```
pub fn print_command(command: &Command) -> Vec<u8> {
    let mut output = Vec::new();
    print_command_into(command, &mut output);
    output
}

/// Same as [`print_command`], but appends to `output`.
pub fn print_command_into(command: &Command, output: &mut Vec<u8>) {
    print_slice_into(
        std::slice::from_ref(command),
        SeparatorStyle::Grouped,
        output,
    );
}

/// Format a command list back into tmux syntax, preserving command groups.
///
/// Adjacent commands with the same [`Command::group`] are separated by ` ; `,
/// and commands in different groups by ` ;; `.
///
/// ```
/// use multiplexer_lang::{ParseContext, ParseEnv, parse_file, print_list};
///
/// let mut env = ParseEnv::new();
/// let cmds = parse_file(
///     &ParseContext::empty(),
///     &mut env,
///     b"tmux.conf",
///     b"ls ; lsw\ndisplay-message 'hi there'\n",
/// )
/// .result
/// .unwrap();
/// assert_eq!(
///     print_list(&cmds),
///     b"list-sessions ; list-windows ;; display-message \"hi there\"",
/// );
/// ```
pub fn print_list(commands: &[Command]) -> Vec<u8> {
    let mut output = Vec::new();
    print_list_into(commands, &mut output);
    output
}

/// Same as [`print_list`], but appends to `output`.
pub fn print_list_into(commands: &[Command], output: &mut Vec<u8>) {
    print_slice_into(commands, SeparatorStyle::Grouped, output);
}

/// Format a command list with ` \; ` between top-level commands.
///
/// Matches tmux's escaped list printing (such as `list-keys`), ignoring
/// [`Command::group`] at the top level. Nested `{ ... }` blocks still use
/// ` ; ` and ` ;; ` based on their groups.
///
/// ```
/// use multiplexer_lang::{
///     ParseContext, ParseEnv, parse_arguments, print_escaped,
/// };
///
/// let mut env = ParseEnv::new();
/// let cmds = parse_arguments(
///     &ParseContext::empty(),
///     &mut env,
///     &[b"ls", b";", b"lsw"],
/// )
/// .result
/// .unwrap();
/// assert_eq!(print_escaped(&cmds), b"list-sessions \\; list-windows");
/// ```
pub fn print_escaped(commands: &[Command]) -> Vec<u8> {
    let mut output = Vec::new();
    print_escaped_into(commands, &mut output);
    output
}

/// Same as [`print_escaped`], but appends to `output`.
pub fn print_escaped_into(commands: &[Command], output: &mut Vec<u8>) {
    print_slice_into(commands, SeparatorStyle::Escaped, output);
}

fn print_slice_into(commands: &[Command], style: SeparatorStyle, output: &mut Vec<u8>) {
    let mut stack = vec![PrintTask::List {
        commands,
        next: 0,
        style,
    }];
    while let Some(task) = stack.last_mut() {
        match task {
            PrintTask::List {
                commands,
                next,
                style,
            } => {
                if *next >= commands.len() {
                    stack.pop();
                    continue;
                }
                let index = *next;
                *next += 1;
                if index > 0 {
                    let separator: &[u8] = match *style {
                        SeparatorStyle::Escaped => b" \\; ",
                        SeparatorStyle::Grouped => {
                            if commands[index - 1].group == commands[index].group {
                                b" ; "
                            } else {
                                b" ;; "
                            }
                        }
                    };
                    output.extend_from_slice(separator);
                }
                let cmd = &commands[index];
                output.extend_from_slice(cmd.name());
                print_flags_into(&cmd.flags, output);
                if !cmd.positionals.is_empty() {
                    stack.push(PrintTask::Positionals {
                        values: &cmd.positionals,
                        next: 0,
                    });
                }
            }
            PrintTask::Positionals { values, next } => {
                if *next >= values.len() {
                    stack.pop();
                    continue;
                }
                let value = &values[*next];
                *next += 1;
                output.push(b' ');
                match value {
                    CommandValue::Text(bytes) => vis::escape_into(bytes, output),
                    CommandValue::Block(block) => {
                        output.extend_from_slice(b"{ ");
                        stack.push(PrintTask::CloseBlock);
                        stack.push(PrintTask::List {
                            commands: block,
                            next: 0,
                            style: SeparatorStyle::Grouped,
                        });
                    }
                }
            }
            PrintTask::CloseBlock => {
                stack.pop();
                output.extend_from_slice(b" }");
            }
        }
    }
}

fn print_flags_into(flags: &[CommandFlag], output: &mut Vec<u8>) {
    let mut wrote_cluster = false;
    for entry in flags {
        if entry.missing_first || !entry.values.is_empty() {
            continue;
        }
        if !wrote_cluster {
            output.extend_from_slice(b" -");
            wrote_cluster = true;
        }
        for _ in 0..entry.count {
            output.push(entry.flag);
        }
    }
    let mut last_omitted = false;
    for entry in flags {
        if entry.missing_first {
            output.extend_from_slice(&[b' ', b'-', entry.flag]);
            last_omitted = true;
            continue;
        }
        if entry.values.is_empty() {
            continue;
        }
        for value in &entry.values {
            output.extend_from_slice(&[b' ', b'-', entry.flag, b' ']);
            vis::escape_into(value, output);
        }
        last_omitted = false;
    }
    if last_omitted {
        output.extend_from_slice(b" --");
    }
}
