//! The byte format of tmux control mode: command guards, notifications and
//! pane output, written into buffers you own.
//!
//! In control mode (`tmux -C`) the server talks to a client in lines of text
//! instead of drawing a terminal. This crate writes those lines exactly as
//! tmux formats them:
//!
//! - [`write_output_line`] writes what a pane printed, with control bytes
//!   escaped;
//! - [`write_guard`] writes the `%begin`, `%end` and `%error` lines around the
//!   reply to a command;
//! - [`write_notification`] writes a [`Notification`], a line about something
//!   that changed.
//!
//! It keeps no state and does no I/O. Every writer takes a `&mut [u8]`,
//! returns how many bytes it wrote and never allocates, so you can call it on
//! the path that carries every byte a pane prints.
//!
//! # Pane output
//!
//! A pane's bytes go to a control client as `%output` lines. Bytes below
//! space and the backslash are written as `\ooo`, three octal digits, and the
//! rest pass through:
//!
//! ```
//! use multiplexer_control::{PaneId, write_output_line};
//!
//! let mut line = [0u8; 64];
//! let len = write_output_line(PaneId::new(7), b"ok\r\n", &mut line)?;
//! assert_eq!(&line[..len], b"%output %7 ok\\015\\012\n");
//! # Ok::<(), multiplexer_control::BufferTooSmall>(())
//! ```
//!
//! A read from a PTY can be larger than the buffer you build lines in.
//! [`encode_output`] escapes as much as fits and says how far it got, so one
//! read becomes several lines:
//!
//! ```
//! use multiplexer_control::{PaneId, encode_output, write_output_header};
//!
//! # let mut sent = Vec::new();
//! # let mut send = |line: &[u8]| sent.push(line.to_vec());
//! # let read = [b'\n'; 100];
//! let mut line = [0u8; 64];
//! let mut rest = &read[..];
//! while !rest.is_empty() {
//!     let start = write_output_header(PaneId::new(7), &mut line)?;
//!     let room = line.len() - 1;
//!     let counts = encode_output(rest, &mut line[start..room]);
//!     let end = start + counts.written;
//!     line[end] = b'\n';
//!     send(&line[..=end]);
//!     rest = &rest[counts.consumed..];
//! }
//! # assert_eq!(sent.len(), 8);
//! # assert_eq!(sent[7].len(), 11 + 9 * 4 + 1);
//! # assert!(sent[7].starts_with(b"%output %7 \\012"));
//! # assert!(sent[7].ends_with(b"\n"));
//! # Ok::<(), multiplexer_control::BufferTooSmall>(())
//! ```
//!
//! # Guards and notifications
//!
//! tmux puts the reply to every command a control client runs between a
//! `%begin` line and an `%end` or `%error` line, and reports what changed
//! without being asked in notification lines:
//!
//! ```
//! use multiplexer_control::{
//!     CommandNumber, CommandSource, GUARD_LINE_LEN_MAX, Guard, GuardKind,
//!     GuardTime, Notification, WindowId, WindowLink, write_guard,
//!     write_notification,
//! };
//!
//! let mut line = [0u8; GUARD_LINE_LEN_MAX];
//! let begin = Guard {
//!     kind: GuardKind::Begin,
//!     time: GuardTime::new(1_363_006_971),
//!     number: CommandNumber::new(2),
//!     source: CommandSource::Control,
//! };
//! let len = write_guard(&begin, &mut line)?;
//! assert_eq!(&line[..len], b"%begin 1363006971 2 1\n");
//!
//! let added = Notification::WindowAdd {
//!     window: WindowId::new(3),
//!     recipient: WindowLink::Linked,
//! };
//! let len = write_notification(&added, &mut line)?;
//! assert_eq!(len, Some(15));
//! assert_eq!(&line[..15], b"%window-add @3\n");
//! # Ok::<(), multiplexer_control::BufferTooSmall>(())
//! ```
//!
//! # Text is bytes
//!
//! tmux's names are bytes with no promise of UTF-8, so the text fields of a
//! notification take a [`ControlText`]: any bytes without a NUL. The writers
//! copy it as it is. Only [`Notification::Message`] escapes its text.
//!
//! # Sizes and threads
//!
//! When a line does not fit, a writer returns [`BufferTooSmall`] with the
//! size it needs and leaves the buffer untouched. [`GUARD_LINE_LEN_MAX`],
//! [`OUTPUT_HEADER_LEN_MAX`] and [`OUTPUT_ESCAPE_LEN_MAX`] give sizes that
//! always fit.
//!
//! Every type is `Send` and `Sync`. Only [`decode_output`] and
//! [`decode_output_into`] allocate, and they are the client's side of the
//! format.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

mod decimal;
mod guard;
mod ids;
mod notification;
mod output;
mod text;

pub use guard::{
    CommandNumber, CommandSource, GUARD_LINE_LEN_MAX, Guard, GuardKind, GuardTime, write_guard,
};
pub use ids::{PaneId, SessionId, WindowId};
pub use notification::{
    LayoutRecipient, Notification, SessionRecipient, SubscriptionTarget, WindowLink,
    write_notification,
};
pub use output::{
    BufferTooSmall, DecodeError, EXTENDED_OUTPUT_HEADER_LEN_MAX, EncodeCounts,
    OUTPUT_ESCAPE_LEN_MAX, OUTPUT_HEADER_LEN_MAX, decode_output, decode_output_into, encode_output,
    write_extended_output_header, write_extended_output_line, write_output_header,
    write_output_line,
};
pub use text::{ControlText, InteriorNulError};

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());
const _: () = assert!(size_of::<SessionId>() == 4);
const _: () = assert!(size_of::<WindowId>() == 4);
const _: () = assert!(size_of::<PaneId>() == 4);
const _: () = assert!(size_of::<CommandNumber>() == 4);
const _: () = assert!(size_of::<GuardTime>() == 8);
const _: () = assert!(size_of::<Guard>() == 16);
const _: () = assert!(size_of::<ControlText<'_>>() == 16);
const _: () = assert!(size_of::<LayoutRecipient<'_>>() == 16);
const _: () = assert!(size_of::<SessionRecipient<'_>>() == 16);

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<SessionId>();
    assert_send_sync::<WindowId>();
    assert_send_sync::<PaneId>();
    assert_send_sync::<GuardKind>();
    assert_send_sync::<GuardTime>();
    assert_send_sync::<CommandNumber>();
    assert_send_sync::<CommandSource>();
    assert_send_sync::<Guard>();
    assert_send_sync::<ControlText<'_>>();
    assert_send_sync::<InteriorNulError>();
    assert_send_sync::<WindowLink>();
    assert_send_sync::<LayoutRecipient<'_>>();
    assert_send_sync::<SessionRecipient<'_>>();
    assert_send_sync::<SubscriptionTarget>();
    assert_send_sync::<Notification<'_>>();
    assert_send_sync::<EncodeCounts>();
    assert_send_sync::<BufferTooSmall>();
    assert_send_sync::<DecodeError>();
};
