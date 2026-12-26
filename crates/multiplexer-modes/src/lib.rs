//! Interactive mode state, key handling and row layouts for tmux.
//!
//! This crate holds the pure state machines for tmux's interactive modes across
//! three modules:
//!
//! - [`prompt`]: the command prompt, confirm prompts, prompt history, template
//!   expansion and `display-panes` key selection, with emacs and vi editing,
//!   tab completion and scrolled rendering;
//! - [`copy`]: the backbone of copy mode, decoding all 99 `send-keys -X`
//!   commands into typed actions and tracking non-grid settings;
//! - [`tree`]: the choosers (`choose-tree`, `choose-buffer`, `choose-client`)
//!   and `customize-mode`, as filterable, sortable, collapsible trees with
//!   visible rows and preview geometry.
//!
//! It does no I/O, holds no pane contents or scrollback, expands no formats,
//! and draws nothing to a terminal. Your host passes keys, clicks, completion
//! candidates and pre-formatted rows in, renders the returned bytes and row
//! layouts, and carries out the pane or command actions that come back.
//!
//! # Command prompts
//!
//! [`prompt::CommandPromptSequence`] runs one or more `command-prompt` steps
//! with [`prompt::PromptHistory`] and expands the command template once the
//! final step is accepted:
//!
//! ```
//! use multiplexer_modes::prompt::{
//!     CommandPromptSequence, DEFAULT_HISTORY_LIMIT, DEFAULT_WORD_SEPARATORS,
//!     KeyMode, PromptFlags, PromptHistory, PromptSplit, PromptType,
//!     SequenceOutcome, build_prompt_steps, parse_key,
//! };
//!
//! let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT)?;
//! let steps = build_prompt_steps(
//!     None,
//!     Some(b"work"),
//!     Some(b"rename-window '%%'"),
//!     PromptSplit::Comma,
//! )?;
//! let mut seq = CommandPromptSequence::try_new(
//!     steps,
//!     Some(b"rename-window '%%'"),
//!     KeyMode::Emacs,
//!     PromptType::Command,
//!     PromptFlags::EMPTY,
//!     DEFAULT_WORD_SEPARATORS,
//! )?;
//!
//! assert_eq!(seq.prompt().render(40).bytes, b"(rename-window) work");
//! let enter = parse_key(b"Enter").unwrap();
//! let outcome = seq.handle_key(enter, &mut history, None)?;
//! assert_eq!(
//!     outcome,
//!     SequenceOutcome::Completed {
//!         answers: vec![b"work".to_vec()],
//!         command: b"rename-window 'work'".to_vec(),
//!         pass_through: false,
//!     },
//! );
//! assert_eq!(history.entries(PromptType::Command), &[b"work".to_vec()]);
//! # Ok::<(), multiplexer_modes::prompt::PromptError>(())
//! ```
//!
//! # Copy-mode commands
//!
//! [`copy::decode`] turns a `send-keys -X` argument list into a typed action.
//! Actions with [`copy::ActionKind::Mode`] update [`copy::Settings`] directly;
//! actions with [`copy::ActionKind::NeedsPane`] go to your terminal grid:
//!
//! ```
//! use multiplexer_modes::copy::{
//!     ActionKind, FormatExpansion, Settings, SettingsChange, decode,
//! };
//!
//! let mut settings = Settings::new();
//! let toggle =
//!     decode(&[b"toggle-position"], FormatExpansion::Literal).result?;
//! assert_eq!(toggle.action.kind(), ActionKind::Mode);
//! assert_eq!(
//!     settings.apply(&toggle.action),
//!     Some(SettingsChange::HidePosition(true)),
//! );
//! assert!(settings.hide_position);
//!
//! let pipe = decode(
//!     &[b"copy-pipe-and-cancel", b"pbcopy"],
//!     FormatExpansion::Literal,
//! )
//! .result?;
//! assert_eq!(pipe.action.kind(), ActionKind::NeedsPane);
//! assert_eq!(settings.apply(&pipe.action), None);
//! # Ok::<(), multiplexer_modes::copy::DecodeError>(())
//! ```
//!
//! # Text is bytes
//!
//! Labels, prompt buffers, templates, history entries, copy-mode arguments and
//! chooser rows are raw byte slices (`&[u8]`) with no promise of UTF-8. Valid
//! UTF-8 sequences are decoded for terminal display widths while invalid bytes
//! are kept as single-byte cells of width `1`.
//!
//! # Limits, allocation and threads
//!
//! Every buffer and collection is bounded by a named constant in its module
//! (such as [`prompt::PROMPT_BYTES_MAX`], [`copy::ARGUMENTS_MAX`] and
//! [`tree::ITEMS_MAX`]). Crossing a limit returns an error or limit outcome
//! instead of panicking or growing without bound.
//!
//! Mode state allocates on the heap. Writers that take `&mut Vec<u8>` (such as
//! [`prompt::Prompt::render_into`] and [`prompt::Prompt::write_text`]) let you
//! reuse buffers across redraws. Every public type is `Send` and `Sync`.
//! Targets must have `usize` at least 32 bits wide.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());

pub mod copy;
pub mod prompt;
mod small_sort;
pub mod tree;
