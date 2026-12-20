//! Copy-mode command table, argument decoding and host-independent settings.
//!
//! Copy mode operates on a pane's screen and scrollback, which the host owns.
//! This module implements the tmux copy-mode surface that does not depend
//! on pane contents: the table of 99 commands ([`COMMAND_TABLE`] and
//! [`lookup`]), decoding an argument vector into a typed [`Action`] via
//! [`decode`], selecting the active key table (`copy-mode` or `copy-mode-vi`),
//! and tracking mode settings in [`Settings`].
//!
//! [`Action::kind`] splits actions into two groups. Twelve actions
//! ([`ActionKind::Mode`]) change only [`Settings`] or exit copy mode, so
//! [`Settings::apply`] finishes them directly. The other 87 commands and three
//! mouse drag actions ([`ActionKind::NeedsPane`]) return `None` from
//! [`Settings::apply`] so you can execute them on your own grid.
//!
//! ```
//! use multiplexer_modes::copy::{
//!     Action, ActionKind, CopyPipeArgs, FormatExpansion, Settings,
//!     SettingsChange, decode,
//! };
//!
//! let mut settings = Settings::new();
//!
//! let toggle = decode(&[b"toggle-position"], FormatExpansion::Literal)
//!     .result
//!     .unwrap();
//! assert_eq!(toggle.action.kind(), ActionKind::Mode);
//! assert_eq!(
//!     settings.apply(&toggle.action),
//!     Some(SettingsChange::HidePosition(true)),
//! );
//!
//! let pipe = decode(
//!     &[b"copy-pipe-and-cancel", b"-P", b"pbcopy"],
//!     FormatExpansion::Literal,
//! )
//! .result
//! .unwrap();
//! assert_eq!(pipe.action.kind(), ActionKind::NeedsPane);
//! assert_eq!(settings.apply(&pipe.action), None);
//! assert_eq!(
//!     pipe.action,
//!     Action::CopyPipeAndCancel(CopyPipeArgs {
//!         set_paste: false,
//!         set_clipboard: true,
//!         command: Some(b"pbcopy".to_vec()),
//!         prefix: None,
//!     }),
//! );
//! ```
//!
//! Command arguments, search patterns and pipe commands are raw byte slices
//! with no UTF-8 requirement. Every public type in this module is `Send` and
//! `Sync`.

mod action;
mod decode;
mod settings;
mod table;

pub use action::{
    Action, ActionKind, CopyArgs, CopyPipeArgs, FormatExpansion, IncrementalPrefix,
    IncrementalSearch, JumpChar, PipeArgs, PromptTarget, SearchText, SelectionMode,
};
pub use decode::{
    ARGUMENTS_MAX, COMMAND_BYTES_MAX, DecodeError, DecodeOutcome, Decoded, Fix, decode,
};
pub use settings::{
    CopySource, CursorDrag, JumpKind, LineNumberMode, LineNumbers, LineSelection, ModeKeys,
    RecentreState, SavedJump, SavedSearch, SearchDirection, SearchKind, Settings, SettingsChange,
};
pub use table::{
    ArgsTemplate, COMMAND_COUNT, COMMAND_TABLE, ClearPolicy, CommandEntry, CommandId, lookup,
};

const _: () = {
    const fn assert_send_sync<T: Send + Sync + 'static>() {}
    assert_send_sync::<CommandEntry>();
    assert_send_sync::<FormatExpansion>();
    assert_send_sync::<SearchText>();
    assert_send_sync::<Action>();
    assert_send_sync::<Decoded>();
    assert_send_sync::<DecodeOutcome>();
    assert_send_sync::<DecodeError>();
    assert_send_sync::<Fix>();
    assert_send_sync::<Settings>();
    assert_send_sync::<SettingsChange>();
};
