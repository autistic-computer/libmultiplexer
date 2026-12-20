use crate::{
    decimal::{U32_DECIMAL_LEN_MAX, format_u32, u32_decimal_len},
    ids::{PaneId, SessionId, WindowId},
    output::{BufferTooSmall, ESCAPE_TABLE, OUTPUT_ESCAPE_LEN_MAX},
    text::ControlText,
};

/// Whether a window is in the session of the client being told about it.
///
/// tmux names the line differently for the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowLink {
    /// The window is in the client's session: `%window-add`.
    Linked,
    /// It is only in other sessions: `%unlinked-window-add`.
    Unlinked,
}

/// Whether the window whose layout changed is in the client's session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayoutRecipient<'src> {
    /// It is. `flags` is the window's flags in that session, such as `*Z`.
    Linked { flags: ControlText<'src> },
    /// It is not, and tmux tells this client nothing.
    Unlinked,
}

/// Which client is told that a client moved to another session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionRecipient<'src> {
    /// The client that moved: `%session-changed`.
    SwitchedClient,
    /// Another client: `%client-session-changed`, with the name of the one
    /// that moved.
    OtherClient { client: ControlText<'src> },
}

/// What the value of a `refresh-client -B` subscription was worked out for.
///
/// The line names the session, the window with its index in that session,
/// and the pane, with a `-` for each part the target does not have:
/// `%subscription-changed name $1 @2 3 %4 : value`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SubscriptionTarget {
    Session {
        session: SessionId,
    },
    Window {
        session: SessionId,
        window: WindowId,
        window_index: u32,
    },
    Pane {
        session: SessionId,
        window: WindowId,
        window_index: u32,
        pane: PaneId,
    },
}

/// One line tmux sends a control client about something that changed.
///
/// Each variant shows the line it becomes. An id is written with its sigil
/// (`$` session, `@` window, `%` pane) and text is copied as it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Notification<'src> {
    /// `%window-add @3`, or `%unlinked-window-add @3`.
    WindowAdd {
        window: WindowId,
        recipient: WindowLink,
    },
    /// `%window-close @3`, or `%unlinked-window-close @3`.
    WindowClose {
        window: WindowId,
        recipient: WindowLink,
    },
    /// `%window-renamed @3 name`, or `%unlinked-window-renamed @3 name`.
    WindowRenamed {
        window: WindowId,
        name: ControlText<'src>,
        recipient: WindowLink,
    },
    /// `%window-pane-changed @1 %9`: the window's active pane is now `%9`.
    WindowPaneChanged { window: WindowId, pane: PaneId },
    /// `%layout-change @2 layout visible-layout flags`.
    ///
    /// Not written for a [`LayoutRecipient::Unlinked`] client.
    LayoutChange {
        window: WindowId,
        layout: ControlText<'src>,
        visible_layout: ControlText<'src>,
        recipient: LayoutRecipient<'src>,
    },
    /// `%pane-mode-changed %11`: the pane entered or left a mode.
    PaneModeChanged { pane: PaneId },
    /// `%session-changed $0 name`, or
    /// `%client-session-changed client $0 name`.
    SessionChanged {
        session: SessionId,
        name: ControlText<'src>,
        recipient: SessionRecipient<'src>,
    },
    /// `%session-renamed $12 name`.
    SessionRenamed {
        session: SessionId,
        name: ControlText<'src>,
    },
    /// `%sessions-changed`: a session was created or destroyed.
    SessionsChanged,
    /// `%session-window-changed $1 @14`: the session's current window is now
    /// `@14`.
    SessionWindowChanged {
        session: SessionId,
        window: WindowId,
    },
    /// `%client-detached client`.
    ClientDetached { client: ControlText<'src> },
    /// `%paste-buffer-changed name`.
    PasteBufferChanged { name: ControlText<'src> },
    /// `%paste-buffer-deleted name`.
    PasteBufferDeleted { name: ControlText<'src> },
    /// `%subscription-changed name $1 @2 3 %4 : value`.
    SubscriptionChanged {
        name: ControlText<'src>,
        target: SubscriptionTarget,
        value: ControlText<'src>,
    },
    /// `%pause %7`: the pane's output is held back from this client.
    Pause { pane: PaneId },
    /// `%continue %7`: the pane's output reaches this client again.
    Continue { pane: PaneId },
    /// `%config-error message`.
    ConfigError { message: ControlText<'src> },
    /// `%message text`, the one line whose text is escaped.
    ///
    /// Control bytes and bytes that are not valid UTF-8 become `\ooo`, except
    /// that five of them have a short form: `\a`, `\b`, `\v`, `\f` and `\r`.
    /// Tab, newline and the backslash are copied.
    Message { text: ControlText<'src> },
    /// `%exit`, or `%exit reason`.
    Exit { reason: Option<ControlText<'src>> },
}

/// Write a notification line, newline included, and return its length.
///
/// Returns `Ok(None)` and writes nothing for the one notification tmux does
/// not send: a [`Notification::LayoutChange`] for a
/// [`LayoutRecipient::Unlinked`] client.
///
/// ```
/// use multiplexer_control::{
///     ControlText, Notification, SessionId, write_notification,
/// };
///
/// let renamed = Notification::SessionRenamed {
///     session: SessionId::new(12),
///     name: ControlText::try_new(b"work")?,
/// };
/// let mut line = [0u8; 64];
/// let len = write_notification(&renamed, &mut line)?;
/// assert_eq!(len, Some(26));
/// assert_eq!(&line[..26], b"%session-renamed $12 work\n");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// Returns [`BufferTooSmall`] and leaves `output` untouched when the line does
/// not fit. The error carries the length the line needs.
pub fn write_notification(
    notification: &Notification<'_>,
    output: &mut [u8],
) -> Result<Option<usize>, BufferTooSmall> {
    let Some(required) = notification_len(notification) else {
        return Ok(None);
    };
    let available = output.len();
    if available < required {
        return Err(BufferTooSmall {
            required,
            available,
        });
    }
    let mut writer = ByteWriter::new(&mut output[..required]);
    write_notification_body(notification, &mut writer);
    writer.write_byte(b'\n');
    let written = writer.finish(required);
    assert_eq!(output[written - 1], b'\n');
    Ok(Some(written))
}

struct WindowTags {
    linked: &'static [u8],
    unlinked: &'static [u8],
}

impl WindowTags {
    const fn prefix(&self, recipient: WindowLink) -> &'static [u8] {
        match recipient {
            WindowLink::Linked => self.linked,
            WindowLink::Unlinked => self.unlinked,
        }
    }
}

const WINDOW_ADD_TAGS: WindowTags = WindowTags {
    linked: b"%window-add @",
    unlinked: b"%unlinked-window-add @",
};
const WINDOW_CLOSE_TAGS: WindowTags = WindowTags {
    linked: b"%window-close @",
    unlinked: b"%unlinked-window-close @",
};
const WINDOW_RENAMED_TAGS: WindowTags = WindowTags {
    linked: b"%window-renamed @",
    unlinked: b"%unlinked-window-renamed @",
};

fn notification_len(notification: &Notification<'_>) -> Option<usize> {
    use Notification::*;
    let body = match notification {
        WindowAdd { window, recipient } => {
            tag_id_len(WINDOW_ADD_TAGS.prefix(*recipient), window.raw())
        }
        WindowClose { window, recipient } => {
            tag_id_len(WINDOW_CLOSE_TAGS.prefix(*recipient), window.raw())
        }
        WindowRenamed {
            window,
            name,
            recipient,
        } => tag_id_bytes_len(WINDOW_RENAMED_TAGS.prefix(*recipient), window.raw(), *name),
        WindowPaneChanged { window, pane } => {
            tag_two_ids_len(b"%window-pane-changed @", window.raw(), b" %", pane.raw())
        }
        LayoutChange {
            window,
            layout,
            visible_layout,
            recipient,
        } => layout_change_len(*window, *layout, *visible_layout, *recipient)?,
        PaneModeChanged { pane } => tag_id_len(b"%pane-mode-changed %", pane.raw()),
        SessionChanged {
            session,
            name,
            recipient,
        } => session_changed_len(*session, *name, *recipient),
        SessionRenamed { session, name } => {
            tag_id_bytes_len(b"%session-renamed $", session.raw(), *name)
        }
        SessionsChanged => b"%sessions-changed".len(),
        SessionWindowChanged { session, window } => tag_two_ids_len(
            b"%session-window-changed $",
            session.raw(),
            b" @",
            window.raw(),
        ),
        ClientDetached { client } => b"%client-detached ".len().saturating_add(client.len()),
        PasteBufferChanged { name } => b"%paste-buffer-changed ".len().saturating_add(name.len()),
        PasteBufferDeleted { name } => b"%paste-buffer-deleted ".len().saturating_add(name.len()),
        SubscriptionChanged {
            name,
            target,
            value,
        } => subscription_changed_len(*name, target, *value),
        Pause { pane } => tag_id_len(b"%pause %", pane.raw()),
        Continue { pane } => tag_id_len(b"%continue %", pane.raw()),
        ConfigError { message } => b"%config-error ".len().saturating_add(message.len()),
        Message { text } => b"%message "
            .len()
            .saturating_add(message_escaped_len(*text)),
        Exit { reason } => reason.map_or(b"%exit".len(), |text| {
            b"%exit ".len().saturating_add(text.len())
        }),
    };
    Some(body.saturating_add(1))
}

fn write_notification_body(notification: &Notification<'_>, writer: &mut ByteWriter<'_>) {
    use Notification::*;
    match notification {
        WindowAdd { window, recipient } => {
            write_tag_id(writer, WINDOW_ADD_TAGS.prefix(*recipient), window.raw());
        }
        WindowClose { window, recipient } => {
            write_tag_id(writer, WINDOW_CLOSE_TAGS.prefix(*recipient), window.raw());
        }
        WindowRenamed {
            window,
            name,
            recipient,
        } => write_tag_id_bytes(
            writer,
            WINDOW_RENAMED_TAGS.prefix(*recipient),
            window.raw(),
            *name,
        ),
        WindowPaneChanged { window, pane } => write_tag_two_ids(
            writer,
            b"%window-pane-changed @",
            window.raw(),
            b" %",
            pane.raw(),
        ),
        LayoutChange {
            window,
            layout,
            visible_layout,
            recipient,
        } => write_layout_change(writer, *window, *layout, *visible_layout, *recipient),
        PaneModeChanged { pane } => write_tag_id(writer, b"%pane-mode-changed %", pane.raw()),
        SessionChanged {
            session,
            name,
            recipient,
        } => write_session_changed(writer, *session, *name, *recipient),
        SessionRenamed { session, name } => {
            write_tag_id_bytes(writer, b"%session-renamed $", session.raw(), *name);
        }
        SessionsChanged => writer.write_bytes(b"%sessions-changed"),
        SessionWindowChanged { session, window } => write_tag_two_ids(
            writer,
            b"%session-window-changed $",
            session.raw(),
            b" @",
            window.raw(),
        ),
        ClientDetached { client } => write_tag_bytes(writer, b"%client-detached ", *client),
        PasteBufferChanged { name } => write_tag_bytes(writer, b"%paste-buffer-changed ", *name),
        PasteBufferDeleted { name } => write_tag_bytes(writer, b"%paste-buffer-deleted ", *name),
        SubscriptionChanged {
            name,
            target,
            value,
        } => write_subscription_changed(writer, *name, target, *value),
        Pause { pane } => write_tag_id(writer, b"%pause %", pane.raw()),
        Continue { pane } => write_tag_id(writer, b"%continue %", pane.raw()),
        ConfigError { message } => write_tag_bytes(writer, b"%config-error ", *message),
        Message { text } => write_message(writer, *text),
        Exit { reason } => write_exit(writer, *reason),
    }
}

fn write_message(writer: &mut ByteWriter<'_>, text: ControlText<'_>) {
    writer.write_bytes(b"%message ");
    write_message_escaped(text, writer);
}

fn write_exit(writer: &mut ByteWriter<'_>, reason: Option<ControlText<'_>>) {
    match reason {
        Some(text) => write_tag_bytes(writer, b"%exit ", text),
        None => writer.write_bytes(b"%exit"),
    }
}

fn sum_lens(parts: &[usize]) -> usize {
    let mut total = 0usize;
    for &part in parts {
        total = total.saturating_add(part);
    }
    total
}

fn tag_id_len(prefix: &[u8], id: u32) -> usize {
    prefix.len() + u32_decimal_len(id)
}

fn tag_id_bytes_len(prefix: &[u8], id: u32, text: ControlText<'_>) -> usize {
    sum_lens(&[prefix.len(), u32_decimal_len(id), 1, text.len()])
}

fn tag_two_ids_len(prefix: &[u8], first: u32, sep: &[u8], second: u32) -> usize {
    prefix.len() + u32_decimal_len(first) + sep.len() + u32_decimal_len(second)
}

fn layout_change_len(
    window: WindowId,
    layout: ControlText<'_>,
    visible_layout: ControlText<'_>,
    recipient: LayoutRecipient<'_>,
) -> Option<usize> {
    match recipient {
        LayoutRecipient::Linked { flags } => Some(sum_lens(&[
            b"%layout-change @".len(),
            u32_decimal_len(window.raw()),
            1,
            layout.len(),
            1,
            visible_layout.len(),
            1,
            flags.len(),
        ])),
        LayoutRecipient::Unlinked => None,
    }
}

fn session_changed_len(
    session: SessionId,
    name: ControlText<'_>,
    recipient: SessionRecipient<'_>,
) -> usize {
    match recipient {
        SessionRecipient::SwitchedClient => {
            tag_id_bytes_len(b"%session-changed $", session.raw(), name)
        }
        SessionRecipient::OtherClient { client } => sum_lens(&[
            b"%client-session-changed ".len(),
            client.len(),
            b" $".len(),
            u32_decimal_len(session.raw()),
            1,
            name.len(),
        ]),
    }
}

fn subscription_changed_len(
    name: ControlText<'_>,
    target: &SubscriptionTarget,
    value: ControlText<'_>,
) -> usize {
    let target_len = match target {
        SubscriptionTarget::Session { session } => {
            b" $".len() + u32_decimal_len(session.raw()) + b" - - - : ".len()
        }
        SubscriptionTarget::Window {
            session,
            window,
            window_index,
        } => {
            b" $".len()
                + u32_decimal_len(session.raw())
                + b" @".len()
                + u32_decimal_len(window.raw())
                + 1
                + u32_decimal_len(*window_index)
                + b" - : ".len()
        }
        SubscriptionTarget::Pane {
            session,
            window,
            window_index,
            pane,
        } => {
            b" $".len()
                + u32_decimal_len(session.raw())
                + b" @".len()
                + u32_decimal_len(window.raw())
                + 1
                + u32_decimal_len(*window_index)
                + b" %".len()
                + u32_decimal_len(pane.raw())
                + b" : ".len()
        }
    };
    sum_lens(&[
        b"%subscription-changed ".len(),
        name.len(),
        target_len,
        value.len(),
    ])
}

fn write_tag_id(writer: &mut ByteWriter<'_>, prefix: &[u8], id: u32) {
    writer.write_bytes(prefix);
    writer.write_u32(id);
}

fn write_tag_bytes(writer: &mut ByteWriter<'_>, prefix: &[u8], text: ControlText<'_>) {
    writer.write_bytes(prefix);
    writer.write_bytes(text.as_bytes());
}

fn write_tag_id_bytes(writer: &mut ByteWriter<'_>, prefix: &[u8], id: u32, text: ControlText<'_>) {
    writer.write_bytes(prefix);
    writer.write_u32(id);
    writer.write_byte(b' ');
    writer.write_bytes(text.as_bytes());
}

fn write_tag_two_ids(
    writer: &mut ByteWriter<'_>,
    prefix: &[u8],
    first: u32,
    sep: &[u8],
    second: u32,
) {
    writer.write_bytes(prefix);
    writer.write_u32(first);
    writer.write_bytes(sep);
    writer.write_u32(second);
}

fn write_layout_change(
    writer: &mut ByteWriter<'_>,
    window: WindowId,
    layout: ControlText<'_>,
    visible_layout: ControlText<'_>,
    recipient: LayoutRecipient<'_>,
) {
    let LayoutRecipient::Linked { flags } = recipient else {
        unreachable!("unlinked layout change returns None before writing");
    };
    writer.write_bytes(b"%layout-change @");
    writer.write_u32(window.raw());
    writer.write_byte(b' ');
    writer.write_bytes(layout.as_bytes());
    writer.write_byte(b' ');
    writer.write_bytes(visible_layout.as_bytes());
    writer.write_byte(b' ');
    writer.write_bytes(flags.as_bytes());
}

fn write_session_changed(
    writer: &mut ByteWriter<'_>,
    session: SessionId,
    name: ControlText<'_>,
    recipient: SessionRecipient<'_>,
) {
    match recipient {
        SessionRecipient::SwitchedClient => {
            write_tag_id_bytes(writer, b"%session-changed $", session.raw(), name);
        }
        SessionRecipient::OtherClient { client } => {
            writer.write_bytes(b"%client-session-changed ");
            writer.write_bytes(client.as_bytes());
            writer.write_bytes(b" $");
            writer.write_u32(session.raw());
            writer.write_byte(b' ');
            writer.write_bytes(name.as_bytes());
        }
    }
}

fn write_subscription_changed(
    writer: &mut ByteWriter<'_>,
    name: ControlText<'_>,
    target: &SubscriptionTarget,
    value: ControlText<'_>,
) {
    writer.write_bytes(b"%subscription-changed ");
    writer.write_bytes(name.as_bytes());
    match target {
        SubscriptionTarget::Session { session } => {
            writer.write_bytes(b" $");
            writer.write_u32(session.raw());
            writer.write_bytes(b" - - - : ");
        }
        SubscriptionTarget::Window {
            session,
            window,
            window_index,
        } => {
            writer.write_bytes(b" $");
            writer.write_u32(session.raw());
            writer.write_bytes(b" @");
            writer.write_u32(window.raw());
            writer.write_byte(b' ');
            writer.write_u32(*window_index);
            writer.write_bytes(b" - : ");
        }
        SubscriptionTarget::Pane {
            session,
            window,
            window_index,
            pane,
        } => {
            writer.write_bytes(b" $");
            writer.write_u32(session.raw());
            writer.write_bytes(b" @");
            writer.write_u32(window.raw());
            writer.write_byte(b' ');
            writer.write_u32(*window_index);
            writer.write_bytes(b" %");
            writer.write_u32(pane.raw());
            writer.write_bytes(b" : ");
        }
    }
    writer.write_bytes(value.as_bytes());
}

enum MessageEscape {
    Raw,
    Pair([u8; 2]),
    Octal,
}

const fn classify_message_ascii(byte: u8) -> MessageEscape {
    match byte {
        0x07 => MessageEscape::Pair(*b"\\a"),
        0x08 => MessageEscape::Pair(*b"\\b"),
        0x0b => MessageEscape::Pair(*b"\\v"),
        0x0c => MessageEscape::Pair(*b"\\f"),
        0x0d => MessageEscape::Pair(*b"\\r"),
        b'\t' | b'\n' | b' '..=b'~' => MessageEscape::Raw,
        _ => MessageEscape::Octal,
    }
}

fn message_escaped_len(text: ControlText<'_>) -> usize {
    let mut total = 0usize;
    for chunk in text.as_bytes().utf8_chunks() {
        for &byte in chunk.valid().as_bytes() {
            assert_ne!(byte, 0, "ControlText forbids NUL bytes");
            let add = if byte < 0x80 {
                match classify_message_ascii(byte) {
                    MessageEscape::Raw => 1,
                    MessageEscape::Pair(_) => 2,
                    MessageEscape::Octal => OUTPUT_ESCAPE_LEN_MAX,
                }
            } else {
                1
            };
            total = total.saturating_add(add);
        }
        total = total.saturating_add(chunk.invalid().len().saturating_mul(OUTPUT_ESCAPE_LEN_MAX));
    }
    total
}

fn write_message_escaped(text: ControlText<'_>, writer: &mut ByteWriter<'_>) {
    for chunk in text.as_bytes().utf8_chunks() {
        for &byte in chunk.valid().as_bytes() {
            assert_ne!(byte, 0, "ControlText forbids NUL bytes");
            if byte < 0x80 {
                match classify_message_ascii(byte) {
                    MessageEscape::Raw => writer.write_byte(byte),
                    MessageEscape::Pair(pair) => writer.write_bytes(&pair),
                    MessageEscape::Octal => writer.write_bytes(&ESCAPE_TABLE[usize::from(byte)]),
                }
            } else {
                writer.write_byte(byte);
            }
        }
        for &byte in chunk.invalid() {
            assert!(
                byte >= 0x80,
                "invalid UTF-8 byte {byte:#04x} must be >= 0x80"
            );
            writer.write_bytes(&ESCAPE_TABLE[usize::from(byte)]);
        }
    }
}

struct ByteWriter<'a> {
    output: &'a mut [u8],
    pos: usize,
}

impl<'a> ByteWriter<'a> {
    fn new(output: &'a mut [u8]) -> Self {
        Self { output, pos: 0 }
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        let end = self.pos + bytes.len();
        self.output[self.pos..end].copy_from_slice(bytes);
        self.pos = end;
    }

    fn write_byte(&mut self, byte: u8) {
        self.output[self.pos] = byte;
        self.pos += 1;
    }

    fn write_u32(&mut self, value: u32) {
        let mut digits = [0u8; U32_DECIMAL_LEN_MAX];
        self.write_bytes(format_u32(value, &mut digits));
    }

    fn finish(self, expected: usize) -> usize {
        assert_eq!(self.pos, expected);
        self.pos
    }
}
