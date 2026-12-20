//! The option table, typed values, inheritance trees and option commands of
//! tmux.
//!
//! This crate holds the configuration model of tmux without a server around
//! it:
//!
//! - [`OPTION_TABLE`] and [`OPTION_RENAMES`] define the 272 built-in options
//!   (including 89 built-in hooks) and 7 legacy `color` renames;
//! - [`OptionStore`] keeps typed scalars, keyed arrays, `@` user options and
//!   registered user hook names across six [`Node`] scopes, with inheritance
//!   from global defaults down to sessions, windows and panes;
//! - [`execute`] and [`execute_resolved_set`] run `set-option`,
//!   `set-window-option`, `set-hook`, `show-options`, `show-window-options`
//!   and `show-hooks` on scopes you have already resolved.
//!
//! It does no I/O. Checking `default-shell` on the host and supplying the
//! parser environment for command-valued options go through [`OptionsHost`].
//! Resolving `-t` target strings, expanding `#{...}` formats, managing monitor
//! hooks (`-B`) and running hooks belong to the program that embeds the crate.
//!
//! # Option trees and inheritance
//!
//! [`OptionStore::try_new`] populates the three root trees (`Server`,
//! `GlobalSession` and `GlobalWindow`) with tmux's defaults and applies
//! your [`Startup`] shell and optional editor. Child trees start empty and
//! inherit through their parents: `Session` from `GlobalSession`, and `Pane`
//! from its owning `Window` and then `GlobalWindow`:
//!
//! ```
//! use multiplexer_options::{
//!     Node, OptionStore, OptionValue, PaneId, ScalarValue, SessionId,
//!     Startup, WindowId,
//! };
//!
//! let mut store = OptionStore::try_new(&Startup {
//!     shell: b"/bin/sh".to_vec(),
//!     editor: None,
//! })?;
//! store.add_session(SessionId(0))?;
//! store.add_window(WindowId(0))?;
//! store.add_pane(PaneId(0), WindowId(0))?;
//!
//! let pane = Node::Pane(PaneId(0));
//! let (owner, entry) = store.get(pane, b"allow-rename").unwrap();
//! assert_eq!(owner, Node::GlobalWindow);
//! assert_eq!(entry.value, OptionValue::Scalar(ScalarValue::Flag(false)));
//!
//! store.set_builtin_scalar(
//!     Node::Window(WindowId(0)),
//!     b"allow-rename",
//!     ScalarValue::Flag(true),
//! )?;
//! let (owner, entry) = store.get(pane, b"allow-rename").unwrap();
//! assert_eq!(owner, Node::Window(WindowId(0)));
//! assert_eq!(entry.value, OptionValue::Scalar(ScalarValue::Flag(true)));
//! assert!(store.get_only(pane, b"allow-rename").is_none());
//! # Ok::<(), multiplexer_options::LimitError>(())
//! ```
//!
//! # Running option commands
//!
//! Parse commands with `multiplexer_lang`, resolve any target ids into a
//! [`Target`], and pass them to [`execute`]. Rejected writes validate before
//! mutating so `store` stays intact on error, and any departure from tmux
//! bugs or bounds is returned in [`CommandOutcome::fixes`]:
//!
//! ```
//! use multiplexer_lang::{ParseContext, ParseEnv, parse_arguments};
//! use multiplexer_options::{
//!     CommandResult, OptionStore, OptionsHost, SessionId, Startup, Target,
//!     execute,
//! };
//!
//! # struct Host(ParseEnv);
//! # impl OptionsHost for Host {
//! #     fn shell_valid(&self, path: &[u8]) -> bool { path == b"/bin/sh" }
//! #     fn parse_env_mut(&mut self) -> &mut ParseEnv { &mut self.0 }
//! # }
//! let mut store = OptionStore::try_new(&Startup {
//!     shell: b"/bin/sh".to_vec(),
//!     editor: None,
//! })?;
//! store.add_session(SessionId(0))?;
//! let mut host = Host(ParseEnv::new());
//! let target = Target { session: Some(SessionId(0)), ..Target::default() };
//!
//! let run = |store: &mut OptionStore, host: &mut Host, argv: &[&[u8]]| {
//!     let aliases = store.parsed_command_aliases();
//!     let ctx = ParseContext { aliases: &aliases, ..ParseContext::empty() };
//!     let parsed = parse_arguments(&ctx, host.parse_env_mut(), argv);
//!     execute(store, &parsed.result.unwrap()[0], target, host).result
//! };
//!
//! assert_eq!(
//!     run(&mut store, &mut host, &[b"set-option", b"-g", b"@note", b"hi"]),
//!     CommandResult::Ok { lines: Vec::new() },
//! );
//! assert_eq!(
//!     run(&mut store, &mut host, &[b"show-options", b"-gv", b"@note"]),
//!     CommandResult::Ok { lines: vec![b"hi".to_vec()] },
//! );
//! let hook_cmd: &[&[u8]] = &[
//!     b"set-hook", b"-g", b"after-bind-key", b"list-sessions",
//! ];
//! assert_eq!(
//!     run(&mut store, &mut host, hook_cmd),
//!     CommandResult::Ok { lines: Vec::new() },
//! );
//! assert_eq!(
//!     run(&mut store, &mut host, &[b"show-hooks", b"-g", b"after-bind-key"]),
//!     CommandResult::Ok {
//!         lines: vec![b"after-bind-key[0] list-sessions".to_vec()],
//!     },
//! );
//! # Ok::<(), multiplexer_options::LimitError>(())
//! ```
//!
//! # Text is bytes
//!
//! Option names, user values, array text keys, error messages and formatted
//! lines are raw byte slices (`&[u8]` and `Vec<u8>`) with no promise of UTF-8.
//!
//! # Limits, allocation and threads
//!
//! Every collection and byte length has an explicit bound exported at the
//! crate root: [`SESSIONS_MAX`], [`WINDOWS_MAX`], [`PANES_MAX`],
//! [`USER_OPTIONS_PER_TREE_MAX`], [`ARRAY_ITEMS_MAX`],
//! [`REGISTERED_USER_HOOKS_MAX`], [`NAME_BYTES_MAX`] and [`VALUE_BYTES_MAX`].
//! Crossing a bound returns [`LimitError`] (or a [`CommandResult::Error`] with
//! a `Fix::Limit*` entry) and leaves the store unchanged.
//!
//! Lookups through [`OptionStore::get`], [`OptionStore::get_only`],
//! [`search_builtin`] and [`parse_array_key_ref`] do not allocate. Creating a
//! store, writing entries and running commands allocate owned buffers;
//! [`ScalarValue::format_into`] and [`OptionEntry::format_into`] append into a
//! `Vec<u8>` you can reuse across calls.
//!
//! Requires a pointer width of at least 32 bits. Every concrete type in this
//! crate is `Send` and `Sync`.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());

mod commands;
mod spec;
mod store;
mod table;

pub use commands::{
    CommandOutcome, CommandResult, Fix, NotCoveredReason, OptionsHost, ResolvedSetOutcome,
    ResolvedSetResult, execute, execute_resolved_set,
};
pub use spec::{
    MatchError, OptionFlags, OptionRename, OptionSpec, OptionType, ParsedName, RowId, ScopeMask,
    is_user_name, map_name, match_option_name, option_spec, parse_array_key, parse_array_key_ref,
    parse_option_name, search_builtin,
};
pub use store::{
    ARRAY_ITEMS_MAX, ArrayItem, ArrayKey, ArrayKeyRef, EntryName, LimitError, NAME_BYTES_MAX, Node,
    OptionEntry, OptionStore, OptionTree, OptionValue, PANES_MAX, PaneId,
    REGISTERED_USER_HOOKS_MAX, SESSIONS_MAX, ScalarValue, SessionId, Startup, Target,
    USER_OPTIONS_PER_TREE_MAX, VALUE_BYTES_MAX, WINDOWS_MAX, WindowId,
};
pub use table::{OPTION_RENAMES, OPTION_TABLE};
