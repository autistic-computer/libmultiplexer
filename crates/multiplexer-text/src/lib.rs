//! Text primitives of tmux on raw bytes: colours, styles, key names, glob
//! matching, print escaping and display widths.
//!
//! Each module handles one part of tmux's text layer as tmux behaves:
//!
//! - [`colour`] parses, encodes and formats colour names, 256-colour indices,
//!   24-bit RGB hex values and theme slots;
//! - [`style`] validates style strings (`fg=red,bold`) and attribute lists;
//! - [`key`] parses and formats key names (`C-b`, `M-Up`, `User0`) and their
//!   64-bit key codes;
//! - [`glob`] matches `fnmatch`-style wildcard patterns with a step budget and
//!   optional case folding;
//! - [`vis`] quotes and escapes byte strings as tmux prints command arguments;
//! - [`width`] measures terminal cell widths of code points and byte strings.
//!
//! [`push_display`] appends numbers and formatted text to a byte buffer, for
//! building byte strings with no `String` in between.
//!
//! This crate does no I/O, keeps no state and has no dependencies outside
//! `std`. It does not parse tmux commands, expand `#{...}` formats or draw
//! cells. Every entry point takes raw bytes (`&[u8]`) with no requirement that
//! the input be valid UTF-8.
//!
//! # Colours, styles and keys
//!
//! Parse option values, check styles and turn key names into 64-bit codes and
//! back:
//!
//! ```
//! use multiplexer_text::colour::Colour;
//! use multiplexer_text::key::{KeyCode, KeyFormat, KeyParse};
//! use multiplexer_text::style;
//!
//! assert_eq!(style::is_valid(b"fg=red,bg=#112233,bold"), true);
//! assert_eq!(
//!     Colour::parse(b"#AbCdEf").map(Colour::to_bytes),
//!     Some(b"#abcdef".to_vec()),
//! );
//!
//! let KeyParse::Key(key) = KeyCode::parse(b"C-b") else {
//!     unreachable!();
//! };
//! let mut name = Vec::new();
//! assert_eq!(key.format_into(&mut name), KeyFormat::Formatted);
//! assert_eq!(name, b"C-b");
//! ```
//!
//! # Globs, escaping and widths
//!
//! Match session or window names, print command arguments safely and measure
//! text width in terminal columns:
//!
//! ```
//! use multiplexer_text::{glob, vis, width};
//!
//! assert_eq!(glob::matches(b"work-*", b"work-1"), Ok(true));
//! assert_eq!(glob::matches_fold(b"Foo*", b"foobar"), Ok(true));
//!
//! let mut escaped = Vec::new();
//! vis::escape_into(b"hello world", &mut escaped);
//! assert_eq!(escaped, b"\"hello world\"");
//!
//! assert_eq!(width::bytes("A界é".as_bytes()), 4);
//! ```
//!
//! # Bytes, allocations, limits and threads
//!
//! - **Non-UTF-8 bytes**: every function accepts arbitrary `&[u8]` slices and
//!   never panics on invalid UTF-8. [`width::bytes`] skips invalid bytes with
//!   width 0, [`vis::escape_into`] writes them as `\ooo` octal escapes,
//!   [`glob`] falls back to a byte-by-byte pass, and [`key::KeyCode`] can hold
//!   a single raw byte via [`key::KeyCode::from_raw_non_ascii_byte`].
//! - **Allocations**: [`width`], [`style`], [`colour::Colour::parse`],
//!   [`colour::Colour::is_valid_option`], [`key::KeyCode::parse`] and
//!   case-sensitive [`glob`] matches do not allocate.
//!   [`colour::Colour::write_into`], [`key::KeyCode::format_into`] and
//!   [`vis::escape_into`] append to a `Vec` you own and reuse. Case-folding
//!   [`glob`] matches reuse a [`glob::FoldScratch`] and allocate nothing once
//!   warm.
//! - **Limits**: [`glob`] bounds work to [`glob::MATCH_STEPS_MAX`] steps by
//!   default (or your own [`glob::WorkBudget`]) and caps folding backtrack
//!   tables at [`glob::FOLD_STACK_MAX`] and [`glob::FOLD_VISITED_MAX`].
//!   [`style::is_valid`] rejects tokens longer than 255 bytes.
//!   [`key::KeyCode::parse`] accepts `User0` through `User1000`
//!   ([`key::USER_MAX`]), and [`key::KeyCode::format_into`] caps named-key
//!   output at 63 bytes.
//! - **Platform and threads**: requires at least a 32-bit pointer width
//!   (`size_of::<usize>() >= size_of::<u32>()`). Every public type is `Send`
//!   and `Sync`, and all lookup tables are immutable.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());

pub mod colour;
mod display;
pub mod glob;
pub mod key;
pub mod style;
pub mod vis;
pub mod width;
mod width_table;

pub use display::push_display;
