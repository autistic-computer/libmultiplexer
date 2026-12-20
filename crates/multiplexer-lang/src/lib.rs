//! Command language parser, 92-command table, and printer for tmux.
//!
//! This crate parses tmux commands from strings, argument vectors, and config
//! files, validates flags and positional arguments against tmux's command
//! table, and prints parsed commands back into tmux syntax:
//!
//! - [`parse_string`], [`parse_arguments`] and [`parse_file`] parse full
//!   command lists into [`Command`]s, with quoting, backslash escapes,
//!   `$VAR` / `${VAR}`, `~` / `~user`, `NAME=value`, `%hidden`,
//!   `%if` / `%elif` / `%else` / `%endif`, `{ ... }` blocks, and one-level
//!   `command-alias` expansion;
//! - [`parse_command`] parses a single pre-split argument vector directly into
//!   a [`ParsedCommand`] without lexing or user aliases, and
//!   [`parse_strtonum`] parses bounded base-10 integers;
//! - [`COMMAND_TABLE`] and [`lookup_command`] describe all 92 tmux
//!   commands, built-in aliases, flag templates, and usage text;
//! - [`print_command`], [`print_list`] and [`print_escaped`] write parsed
//!   commands back into tmux syntax.
//!
//! It keeps no server state and does no I/O: it never reads files, queries the
//! user database, runs shell commands, or expands `#{...}` formats itself. You
//! supply home paths, user aliases, and an optional format expander through
//! [`ParseContext`], and variable state through [`ParseEnv`].
//!
//! # Parsing command strings and config files
//!
//! [`parse_string`] puts all commands in one group, while [`parse_file`] puts
//! commands on the same line in one group (` ; `) and each new line in a new
//! group (` ;; `):
//!
//! ```
//! use multiplexer_lang::{
//!     CommandAlias, ParseContext, ParseEnv, parse_file, print_list,
//! };
//!
//! let alias = CommandAlias::from_definition(b"splitp=split-window").unwrap();
//! let aliases = [alias];
//! let ctx = ParseContext {
//!     home: Some(b"/home/me"),
//!     user_homes: &[],
//!     aliases: &aliases,
//!     expand: None,
//! };
//! let mut env = ParseEnv::new();
//! let config = b"DIR=src\nsplitp -c ~/$DIR ; lsp\nif-shell -F 1 { ls }\n";
//! let cmds = parse_file(&ctx, &mut env, b"tmux.conf", config).result?;
//! assert_eq!(
//!     print_list(&cmds),
//!     concat!(
//!         "split-window -c /home/me/src ; list-panes ;; ",
//!         "if-shell -F 1 { list-sessions }",
//!     )
//!     .as_bytes(),
//! );
//! # Ok::<(), multiplexer_lang::Diagnostic>(())
//! ```
//!
//! # Single commands and the command table
//!
//! When you already have one command's split `argv` and do not need `;`
//! splitting, blocks, or user aliases, call [`parse_command`]. Use
//! [`lookup_command`] to inspect a command's [`CommandEntry`] directly:
//!
//! ```
//! use multiplexer_lang::{
//!     CommandKind, ParseOutcome, lookup_command, parse_command,
//! };
//!
//! let ParseOutcome::Parsed(cmd) = parse_command(&[
//!     b"new", b"-ds", b"work", b"-x80", b"sh",
//! ])? else {
//!     unreachable!();
//! };
//! assert_eq!(cmd.kind(), CommandKind::NewSession);
//! assert!(cmd.has_flag(b'd'));
//! assert_eq!(cmd.flag_value(b's'), Some(b"work".as_slice()));
//! assert_eq!(cmd.flag_value(b'x'), Some(b"80".as_slice()));
//! assert_eq!(cmd.positionals(), &[b"sh".to_vec()]);
//!
//! let entry = lookup_command(b"renamew").unwrap();
//! assert_eq!(entry.kind, CommandKind::RenameWindow);
//! assert_eq!(entry.name, b"rename-window");
//! # Ok::<(), multiplexer_lang::ParseError>(())
//! ```
//!
//! # Differences from tmux
//!
//! Where tmux's C parser has C-string or signed-`char` bugs (such as
//! truncating words at an escaped NUL, treating `0xff` as EOF, or encoding
//! `\U` values past `U+10FFFF`), this crate fixes them and records each
//! triggered fix in [`ParseFixes`]. When an input does not hit any of those
//! cases, `fixes` is empty.
//!
//! # Bytes, limits and threads
//!
//! All inputs, command names, flags, values, and diagnostics are raw bytes
//! with no assumption of UTF-8. `Display` on error types replaces invalid
//! UTF-8 lossily.
//!
//! Parsing and printing allocate `Vec`s for results and walk nested `{ ... }`
//! blocks and `%if` trees on explicit stacks rather than recursion. Every
//! size, count, and nesting depth is bounded by a named constant
//! ([`COMMAND_BYTES_MAX`], [`FILE_BYTES_MAX`], [`TOTAL_BYTES_MAX`],
//! [`ARGUMENTS_MAX`], [`COMMANDS_MAX`], [`BLOCK_DEPTH_MAX`],
//! [`CONDITION_DEPTH_MAX`], [`FORMAT_DEPTH_MAX`], [`ENV_VARS_MAX`]). Crossing
//! a cap returns a [`Diagnostic`] or [`ParseError`] carrying a
//! [`ParseLimitError`]. Variable assignments executed before a later parse
//! error remain in [`ParseEnv`]; [`ParseEnv::put`] itself leaves the
//! environment untouched on error.
//!
//! This crate requires a 32-bit or wider `usize`. Owned types ([`Command`],
//! [`ParseEnv`], [`ParseListOutcome`], [`SourceFileOutcome`], error types, and
//! table entries) are `Send` and `Sync`. [`ParseContext`] borrows a non-`Sync`
//! closure in [`ParseContext::expand`] and is neither `Send` nor `Sync`.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<Command>();
    assert_send::<ParseEnv>();
    assert_send::<ParseListOutcome>();
    assert_send::<SourceFileOutcome>();
};

mod arguments;
mod build;
mod cmd_args;
mod grammar;
mod lex;
mod model;
mod printer;
mod table;
mod table_data;

pub use arguments::{
    ARGUMENTS_MAX, COMMAND_ARGUMENT_BYTES_MAX, FlagEntry, ParseError, ParseOutcome, ParsedCommand,
    StrtonumError, parse_command, parse_strtonum,
};
pub use build::{
    parse_argument_values, parse_arguments, parse_file, parse_file_with_modes, parse_string,
    parse_string_at, source_file,
};
pub use model::{
    ALIAS_DEPTH_MAX, BLOCK_DEPTH_MAX, COMMAND_BYTES_MAX, COMMANDS_MAX, CONDITION_DEPTH_MAX,
    Command, CommandAlias, CommandFlag, CommandValue, Diagnostic, ENV_NAME_BYTES_MAX,
    ENV_TOTAL_BYTES_MAX, ENV_VALUE_BYTES_MAX, ENV_VARS_MAX, ENVIRON_ASSIGN_BYTES_MAX,
    EnvLimitError, EnvLimitKind, EnvVisibility, FILE_BYTES_MAX, FORMAT_DEPTH_MAX, ParseContext,
    ParseEnv, ParseFix, ParseFixes, ParseLimit, ParseLimitError, ParseListOutcome, SourceEnvMode,
    SourceFileOutcome, SourceParseOutcome, SourceVerboseMode, TOTAL_BYTES_MAX, USER_NAME_BYTES_MAX,
    UserHome, VAR_NAME_BYTES_MAX,
};
pub use printer::{
    print_command, print_command_into, print_escaped, print_escaped_into, print_list,
    print_list_into,
};
pub use table::{
    ArgsTemplate, COMMAND_POLICIES, COMMAND_TABLE, CommandEntry, CommandKind, PosKind, PosPolicy,
    PosRule, PosTest, lookup_command,
};
