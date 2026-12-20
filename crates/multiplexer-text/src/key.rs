//! Parsing, encoding and formatting of tmux key codes and names.
//!
//! tmux packs every key event into a `u64` ([`KeyCode`]):
//!
//! - bits `0..=31`: payload (ASCII `0x00..=0x7f`, packed UTF-8 or Unicode
//!   scalar value, user key index, special/function key index, or mouse button
//!   and location);
//! - bits `32..=39` ([`MASK_TYPE`]): key kind (`0` ASCII/Unicode, `1`
//!   [`USER`] keys `User0`..=`User1000`, `2` special and function keys
//!   starting at [`NONE`], `3..=12` mouse events starting at
//!   [`MOUSEMOVE_PANE`]);
//! - bits `40..=47` ([`MASK_MODIFIERS`]): [`META`], [`CTRL`] and [`SHIFT`];
//! - bits `48..=55` ([`MASK_FLAGS`]): [`LITERAL`], [`KEYPAD`], [`CURSOR`] and
//!   [`IMPLIED_META`].
//!
//! The module-level key constants (`F1`..`F12`, `UP`..`RIGHT`, `KP_*`,
//! `FOCUS_*`, `PASTE_*`, `REPORT_*`, `MOUSEMOVE_*`) are raw base codes
//! matching tmux's `KEYC_*` values, with no modifiers or flags set. Pass one
//! to [`KeyCode::from_raw`] and attach modifiers with
//! [`KeyCode::with_modifiers`].

mod table;

use table::NAMED_KEYS;

use crate::{push_display, width};

/// Meta / Alt modifier bit (`M-`).
pub const META: u64 = 0x0000_1000_0000_0000;
/// Control modifier bit (`C-`).
pub const CTRL: u64 = 0x0000_2000_0000_0000;
/// Shift modifier bit (`S-`).
pub const SHIFT: u64 = 0x0000_4000_0000_0000;
/// Flag marking a literal single-byte key that bypasses modifier formatting.
pub const LITERAL: u64 = 0x0001_0000_0000_0000;
/// Flag marking a numeric keypad key (`KP0`..`KPEnter`).
pub const KEYPAD: u64 = 0x0002_0000_0000_0000;
/// Flag marking a cursor arrow key (`Up`, `Down`, `Left`, `Right`).
pub const CURSOR: u64 = 0x0004_0000_0000_0000;
/// Flag set on named keys whose `M-` form uses an implied Meta encoding.
pub const IMPLIED_META: u64 = 0x0008_0000_0000_0000;
/// Bitmask for the key kind field (bits `32..=39`).
pub const MASK_TYPE: u64 = 0x0000_00ff_0000_0000;
/// Bitmask for modifier bits (bits `40..=47`).
pub const MASK_MODIFIERS: u64 = 0x0000_ff00_0000_0000;
/// Bitmask for flag bits (bits `48..=55`).
pub const MASK_FLAGS: u64 = 0x00ff_0000_0000_0000;
/// Bitmask for the base key (type plus payload, bits `0..=39`).
pub const MASK_KEY: u64 = 0x0000_00ff_ffff_ffff;

/// Base code for `User0`..=`User1000` keys (`USER + index`).
pub const USER: u64 = 0x0000_0001_0000_0000;
/// Highest `User` key index accepted by [`KeyCode::parse`] (`1000`).
pub const USER_MAX: u32 = 1_000;
/// No-key sentinel (`None`) and start of the special/function key range.
pub const NONE: u64 = 0x0000_0002_0000_0000;
/// Unknown-key sentinel (`Unknown`).
pub const UNKNOWN: u64 = NONE + 1;
pub const FOCUS_IN: u64 = NONE + 2;
pub const FOCUS_OUT: u64 = NONE + 3;
/// Wildcard sentinel matching any unbound key (`Any`).
pub const ANY: u64 = NONE + 4;
pub const PASTE_START: u64 = NONE + 5;
pub const PASTE_END: u64 = NONE + 6;
/// Backspace key (`BSpace`).
pub const BSPACE: u64 = NONE + 7;
pub const F1: u64 = NONE + 8;
pub const F2: u64 = NONE + 9;
pub const F3: u64 = NONE + 10;
pub const F4: u64 = NONE + 11;
pub const F5: u64 = NONE + 12;
pub const F6: u64 = NONE + 13;
pub const F7: u64 = NONE + 14;
pub const F8: u64 = NONE + 15;
pub const F9: u64 = NONE + 16;
pub const F10: u64 = NONE + 17;
pub const F11: u64 = NONE + 18;
pub const F12: u64 = NONE + 19;
/// Insert key (`IC` / `Insert`).
pub const IC: u64 = NONE + 20;
/// Delete key (`DC` / `Delete`).
pub const DC: u64 = NONE + 21;
pub const HOME: u64 = NONE + 22;
pub const END: u64 = NONE + 23;
/// Page Down key (`NPage` / `PageDown` / `PgDn`).
pub const NPAGE: u64 = NONE + 24;
/// Page Up key (`PPage` / `PageUp` / `PgUp`).
pub const PPAGE: u64 = NONE + 25;
/// Back-tab / Shift-Tab key (`BTab`).
pub const BTAB: u64 = NONE + 26;
pub const UP: u64 = NONE + 27;
pub const DOWN: u64 = NONE + 28;
pub const LEFT: u64 = NONE + 29;
pub const RIGHT: u64 = NONE + 30;
pub const KP_SLASH: u64 = NONE + 31;
pub const KP_STAR: u64 = NONE + 32;
pub const KP_MINUS: u64 = NONE + 33;
pub const KP_SEVEN: u64 = NONE + 34;
pub const KP_EIGHT: u64 = NONE + 35;
pub const KP_NINE: u64 = NONE + 36;
pub const KP_PLUS: u64 = NONE + 37;
pub const KP_FOUR: u64 = NONE + 38;
pub const KP_FIVE: u64 = NONE + 39;
pub const KP_SIX: u64 = NONE + 40;
pub const KP_ONE: u64 = NONE + 41;
pub const KP_TWO: u64 = NONE + 42;
pub const KP_THREE: u64 = NONE + 43;
pub const KP_ENTER: u64 = NONE + 44;
pub const KP_ZERO: u64 = NONE + 45;
pub const KP_PERIOD: u64 = NONE + 46;
pub const REPORT_DARK_THEME: u64 = NONE + 47;
pub const REPORT_LIGHT_THEME: u64 = NONE + 48;
/// Unclassified mouse event sentinel (`Mouse`).
pub const MOUSE: u64 = NONE + 49;
/// Mouse drag in progress sentinel (`Dragging`).
pub const DRAGGING: u64 = NONE + 50;
/// Start of the mouse-event range: pointer motion over a pane.
pub const MOUSEMOVE_PANE: u64 = 0x0000_0003_0000_0000;
pub const MOUSEMOVE_STATUS: u64 = MOUSEMOVE_PANE + 1;
pub const MOUSEMOVE_STATUS_LEFT: u64 = MOUSEMOVE_PANE + 2;
pub const MOUSEMOVE_STATUS_RIGHT: u64 = MOUSEMOVE_PANE + 3;
pub const MOUSEMOVE_BORDER: u64 = MOUSEMOVE_PANE + 5;

const MOUSE_TYPE_FIRST: u64 = 0x0000_0003_0000_0000;
const MOUSE_TYPE_LAST: u64 = 0x0000_000c_0000_0000;

const TMUX_USER_NAME_MAX: u32 = 999;
const OUTPUT_LEN_MAX: usize = 63;

const SPECIAL_NAMES: [(u64, &[u8]); 16] = [
    (NONE, b"None"),
    (UNKNOWN, b"Unknown"),
    (ANY, b"Any"),
    (FOCUS_IN, b"FocusIn"),
    (FOCUS_OUT, b"FocusOut"),
    (PASTE_START, b"PasteStart"),
    (PASTE_END, b"PasteEnd"),
    (REPORT_DARK_THEME, b"ReportDarkTheme"),
    (REPORT_LIGHT_THEME, b"ReportLightTheme"),
    (MOUSE, b"Mouse"),
    (DRAGGING, b"Dragging"),
    (MOUSEMOVE_PANE, b"MouseMovePane"),
    (MOUSEMOVE_STATUS, b"MouseMoveStatus"),
    (MOUSEMOVE_STATUS_LEFT, b"MouseMoveStatusLeft"),
    (MOUSEMOVE_STATUS_RIGHT, b"MouseMoveStatusRight"),
    (MOUSEMOVE_BORDER, b"MouseMoveBorder"),
];

const _: () = assert!(NAMED_KEYS.len() == 1_379);

/// A 64-bit tmux key code holding a base key, modifiers and flags.
///
/// Equality, ordering and hashing compare the full 64-bit value, flags
/// included. Call [`KeyCode::normalize`] to strip [`MASK_FLAGS`] before
/// looking up a key in a binding table.
///
/// ```
/// use multiplexer_text::key::{KeyCode, KeyFormat, KeyParse, META, UP};
///
/// let KeyParse::Key(parsed) = KeyCode::parse(b"M-Up") else {
///     unreachable!();
/// };
/// let plain = KeyCode::from_raw(UP).with_modifiers(META);
/// assert_ne!(parsed, plain);
/// assert_eq!(parsed.normalize(), plain);
///
/// let mut name = Vec::new();
/// assert_eq!(parsed.format_into(&mut name), KeyFormat::Formatted);
/// assert_eq!(name, b"M-Up");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyCode(u64);

/// Result of [`KeyCode::parse`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyParse {
    Key(KeyCode),
    Unknown,
}

/// Outcome of [`KeyCode::format_into`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyFormat {
    /// Output matches tmux verbatim.
    Formatted,
    /// Full name was written where tmux truncates it to 7 bytes.
    ///
    /// Happens for `User` keys with an index above `999` (such as `User1000`),
    /// where tmux's 8-byte temporary buffer cuts the name to `User100`.
    TruncatedInTmux,
}

impl KeyCode {
    /// No-key sentinel ([`NONE`]).
    ///
    /// [`NONE`]: crate::key::NONE
    pub const NONE: Self = Self(NONE);
    /// Unknown-key sentinel ([`UNKNOWN`]).
    ///
    /// [`UNKNOWN`]: crate::key::UNKNOWN
    pub const UNKNOWN: Self = Self(UNKNOWN);
    /// Wildcard sentinel matching any unbound key ([`ANY`]).
    ///
    /// [`ANY`]: crate::key::ANY
    pub const ANY: Self = Self(ANY);

    /// Wraps a raw 64-bit tmux key code without validating its bits.
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Builds a [`LITERAL`] key carrying a single raw `byte`.
    ///
    /// [`KeyCode::format_into`] writes `byte` verbatim (or nothing if `byte`
    /// is `0`) with no modifier prefix.
    pub fn from_literal(byte: u8) -> Self {
        Self(LITERAL | u64::from(byte))
    }

    /// Packs a single byte into a 1-byte, width-1 Unicode-slot key.
    ///
    /// Used to preserve a non-UTF-8 byte (`0x80..=0xff`) through key handling:
    /// [`KeyCode::unicode_bytes`] recovers the byte and
    /// [`KeyCode::format_into`] prints it, while [`KeyCode::unicode_char`]
    /// returns `None`.
    pub const fn from_raw_non_ascii_byte(byte: u8) -> Self {
        Self(0x4100_0000 | (byte as u64))
    }

    /// Encodes a Unicode scalar value in tmux's Unicode key representation.
    ///
    /// Characters of 1 to 3 UTF-8 bytes are packed with their display width
    /// (from [`width::code_point`]) and byte length; 4-byte characters
    /// (`U+10000..=U+10FFFF`) store their scalar value directly. For ASCII
    /// characters this packed value differs from a plain `0x00..=0x7f` code
    /// (`from_unicode('A').raw() == 0x4100_0041`).
    ///
    /// [`width::code_point`]: crate::width::code_point
    pub fn from_unicode(ch: char) -> Self {
        let mut buf = [0u8; 4];
        let bytes = ch.encode_utf8(&mut buf).as_bytes();
        let len = bytes.len();
        if len <= 3 {
            let point = u32::from(ch);
            let cell_width = width::code_point(point);
            assert!(
                cell_width <= 2,
                "unicode display width {cell_width} exceeds 2"
            );
            let mut packed = ((cell_width + 1) << 29)
                | (u32::try_from(len).expect("UTF-8 length fits in u32") << 24);
            for (index, &byte) in bytes.iter().enumerate() {
                let shift = u32::try_from(index * 8).expect("byte shift fits in u32");
                packed |= u32::from(byte) << shift;
            }
            Self(u64::from(packed))
        } else {
            Self(u64::from(u32::from(ch)))
        }
    }

    /// Returns a copy with the [`MASK_MODIFIERS`] bits from `modifiers` set.
    ///
    /// Non-modifier bits in `modifiers` are ignored, and existing modifiers on
    /// `self` stay set.
    #[must_use]
    pub const fn with_modifiers(self, modifiers: u64) -> Self {
        Self(self.0 | (modifiers & MASK_MODIFIERS))
    }

    pub const fn raw(self) -> u64 {
        self.0
    }

    /// Strips flag bits ([`MASK_FLAGS`]), keeping base key and modifiers.
    #[must_use]
    pub const fn normalize(self) -> Self {
        Self(self.0 & (MASK_KEY | MASK_MODIFIERS))
    }

    /// Returns the base key (type and payload) without modifiers or flags.
    pub const fn base(self) -> u64 {
        self.0 & MASK_KEY
    }

    /// Returns the modifier bitmask (`self.raw() & MASK_MODIFIERS`).
    pub const fn modifiers(self) -> u64 {
        self.0 & MASK_MODIFIERS
    }

    /// Returns `true` if this key is [`MOUSE`] or a typed mouse event.
    pub const fn is_mouse(self) -> bool {
        let kind = self.0 & MASK_TYPE;
        self.base() == MOUSE || (kind >= MOUSE_TYPE_FIRST && kind <= MOUSE_TYPE_LAST)
    }

    /// Returns `true` if this key's type bits mark a `User*` key.
    pub const fn is_user(self) -> bool {
        (self.0 & MASK_TYPE) == USER
    }

    /// Returns `true` if this key's type bits mark a special or function key.
    pub const fn is_special(self) -> bool {
        (self.0 & MASK_TYPE) == NONE
    }

    /// Returns `true` if the base key is [`PASTE_START`] or [`PASTE_END`].
    pub const fn is_paste(self) -> bool {
        self.is_special() && (self.base() == PASTE_START || self.base() == PASTE_END)
    }

    /// Returns `true` if this key is in the Unicode range (base above `0x7f`).
    pub const fn is_unicode(self) -> bool {
        (self.0 & MASK_TYPE) == 0 && self.base() > 0x7f
    }

    /// Writes a Unicode key's bytes into `out` and returns the byte count.
    ///
    /// Returns `None` if `!self.is_unicode()` or the packed length exceeds `3`.
    /// May return `Some(0)` for raw keys with a zero packed length (such as
    /// `^` followed by a byte `>= 0x80`). Does not allocate.
    ///
    /// ```
    /// use multiplexer_text::key::KeyCode;
    ///
    /// let mut buf = [0u8; 4];
    /// let len = KeyCode::from_unicode('🚀').unicode_bytes(&mut buf);
    /// assert_eq!(len, Some(4));
    /// assert_eq!(&buf[..4], "🚀".as_bytes());
    /// ```
    pub fn unicode_bytes(self, out: &mut [u8; 4]) -> Option<usize> {
        if !self.is_unicode() {
            return None;
        }
        let base = self.base();
        if (0x1_0000..=0x10_ffff).contains(&base) {
            let point = u32::try_from(base).ok()?;
            let ch = char::from_u32(point)?;
            let encoded = ch.encode_utf8(out);
            return Some(encoded.len());
        }
        let packed = u32::try_from(base).ok()?;
        let size = usize::try_from((packed >> 24) & 0x1f).expect("5-bit size fits in usize");
        if size == 0 {
            return Some(0);
        }
        if size > 3 {
            return None;
        }
        out[0] = u8::try_from(packed & 0xff).expect("masked byte fits in u8");
        out[1] = u8::try_from((packed >> 8) & 0xff).expect("masked byte fits in u8");
        out[2] = u8::try_from((packed >> 16) & 0xff).expect("masked byte fits in u8");
        Some(size)
    }

    /// Decodes a Unicode key to its `char`, or `None` if not valid UTF-8.
    ///
    /// Returns `None` for non-Unicode keys, empty payloads and raw non-UTF-8
    /// bytes built with [`KeyCode::from_raw_non_ascii_byte`].
    pub fn unicode_char(self) -> Option<char> {
        let mut buf = [0u8; 4];
        let len = self.unicode_bytes(&mut buf)?;
        if len == 0 {
            return None;
        }
        let text = std::str::from_utf8(&buf[..len]).ok()?;
        let mut chars = text.chars();
        let ch = chars.next()?;
        if chars.next().is_some() || ch.len_utf8() != len {
            return None;
        }
        Some(ch)
    }

    /// Parses a tmux key name into a [`KeyCode`].
    ///
    /// Accepts `None`, `Any`, `0x<hex>` (codes below `32` as raw C0 bytes,
    /// `>= 32` via [`KeyCode::from_unicode`]), short Ctrl `^<byte>` or
    /// `^<key>`, and any sequence of `C-`, `M-` and `S-` prefixes before a
    /// single ASCII byte (`0x20..=0x7f`), a single UTF-8 character, a named
    /// key from tmux's 1,379-entry table, or `User0`..=`User1000` (the `User`
    /// prefix is case-sensitive). Named keys with [`IMPLIED_META`] keep that
    /// flag only when `M-` is present. Never allocates.
    ///
    /// ```
    /// use multiplexer_text::key::{CTRL, KeyCode, KeyParse, USER};
    ///
    /// assert_eq!(
    ///     KeyCode::parse(b"C-b"),
    ///     KeyParse::Key(KeyCode::from_raw(u64::from(b'b') | CTRL)),
    /// );
    /// assert_eq!(
    ///     KeyCode::parse(b"^A"),
    ///     KeyParse::Key(KeyCode::from_raw(u64::from(b'a') | CTRL)),
    /// );
    /// assert_eq!(
    ///     KeyCode::parse(b"User1000"),
    ///     KeyParse::Key(KeyCode::from_raw(USER + 1_000)),
    /// );
    /// assert_eq!(KeyCode::parse(b"0xd800"), KeyParse::Unknown);
    /// ```
    pub fn parse(input: &[u8]) -> KeyParse {
        match input {
            [] => KeyParse::Unknown,
            [single] => parse_key_body(&[*single], 0),
            [b'0', b'x', rest @ ..] => parse_hex(rest),
            [b'^', byte] => KeyParse::Key(Self(u64::from(byte.to_ascii_lowercase()) | CTRL)),
            [b'^', rest @ ..] => parse_modified(rest, CTRL),
            _ => {
                if input.eq_ignore_ascii_case(b"None") {
                    KeyParse::Key(Self::NONE)
                } else if input.eq_ignore_ascii_case(b"Any") {
                    KeyParse::Key(Self::ANY)
                } else {
                    parse_modified(input, 0)
                }
            }
        }
    }

    /// Appends the tmux name of this key to `output`.
    ///
    /// Does not clear `output` and does not emit flag suffixes (`[L]`, `[K]`).
    /// [`LITERAL`] keys write their low byte verbatim (or nothing for `0`).
    /// Otherwise writes modifiers as `C-`, `M-`, `S-` followed by the special
    /// name, `User<n>`, first matching table name, Unicode bytes, printable
    /// ASCII (`33..=126`) or `C-?` (`127`). Unrecognized base keys above `255`
    /// replace this key's prefix with `Invalid#<hex>`. Named, special and
    /// Unicode payloads are capped at 63 bytes for this call.
    ///
    /// Returns [`KeyFormat::TruncatedInTmux`] for `User` keys with index above
    /// `999` while still writing the full name.
    ///
    /// ```
    /// use multiplexer_text::key::{KeyCode, KeyFormat, KeyParse};
    ///
    /// let KeyParse::Key(key) = KeyCode::parse(b"User1000") else {
    ///     unreachable!();
    /// };
    /// let mut out = Vec::new();
    /// assert_eq!(key.format_into(&mut out), KeyFormat::TruncatedInTmux);
    /// assert_eq!(out, b"User1000");
    /// ```
    pub fn format_into(self, output: &mut Vec<u8>) -> KeyFormat {
        let saved = self.0;
        if (saved & LITERAL) != 0 {
            let byte = u8::try_from(saved & 0xff).expect("masked byte fits in u8");
            if byte != 0 {
                output.push(byte);
            }
            return KeyFormat::Formatted;
        }
        let base = saved & MASK_KEY;
        let start = output.len();
        write_modifiers(saved, output);
        if let Some(name) = special_name(base) {
            append_capped(output, start, name);
            return KeyFormat::Formatted;
        }
        if (base & MASK_TYPE) == USER {
            let index = u32::try_from(base - USER).expect("user key index fits in u32");
            push_display(output, format_args!("User{index}"));
            return if index > TMUX_USER_NAME_MAX {
                KeyFormat::TruncatedInTmux
            } else {
                KeyFormat::Formatted
            };
        }
        if let Some(name) = first_table_name(base) {
            append_capped(output, start, name);
            return KeyFormat::Formatted;
        }
        format_fallback(saved, base, start, output)
    }
}

fn format_fallback(saved: u64, base: u64, start: usize, output: &mut Vec<u8>) -> KeyFormat {
    let mut buf = [0u8; 4];
    if let Some(len) = KeyCode(saved).unicode_bytes(&mut buf) {
        append_capped(output, start, &buf[..len]);
        return KeyFormat::Formatted;
    }
    if base > 255 {
        output.truncate(start);
        push_display(output, format_args!("Invalid#{saved:x}"));
        return KeyFormat::Formatted;
    }
    if (33..=126).contains(&base) {
        let byte = u8::try_from(base).expect("printable ASCII fits in u8");
        output.push(byte);
        return KeyFormat::Formatted;
    }
    if base == 127 {
        output.extend_from_slice(b"C-?");
        return KeyFormat::Formatted;
    }
    unreachable!("0..=32 are in NAMED_KEYS and 128..=255 are handled by unicode_bytes")
}

fn write_modifiers(code: u64, output: &mut Vec<u8>) {
    if (code & CTRL) != 0 {
        output.extend_from_slice(b"C-");
    }
    if (code & META) != 0 {
        output.extend_from_slice(b"M-");
    }
    if (code & SHIFT) != 0 {
        output.extend_from_slice(b"S-");
    }
}

fn append_capped(output: &mut Vec<u8>, start: usize, bytes: &[u8]) {
    let used = output.len().saturating_sub(start);
    let remaining = OUTPUT_LEN_MAX.saturating_sub(used);
    let take = bytes.len().min(remaining);
    output.extend_from_slice(&bytes[..take]);
}

fn special_name(base: u64) -> Option<&'static [u8]> {
    for &(code, name) in &SPECIAL_NAMES {
        if base == code {
            return Some(name);
        }
    }
    None
}

fn first_table_name(base: u64) -> Option<&'static [u8]> {
    for entry in NAMED_KEYS {
        if base == (entry.code & MASK_KEY) {
            return Some(entry.name);
        }
    }
    None
}

fn parse_modified(mut input: &[u8], mut modifiers: u64) -> KeyParse {
    while let [first, b'-', rest @ ..] = input {
        match first.to_ascii_lowercase() {
            b'c' => modifiers |= CTRL,
            b'm' => modifiers |= META,
            b's' => modifiers |= SHIFT,
            _ => return KeyParse::Unknown,
        }
        input = rest;
    }
    parse_key_body(input, modifiers)
}

fn parse_key_body(input: &[u8], modifiers: u64) -> KeyParse {
    let Some(&first) = input.first() else {
        return KeyParse::Unknown;
    };
    if input.len() == 1 && first <= 127 {
        if first < 32 {
            return KeyParse::Unknown;
        }
        return KeyParse::Key(KeyCode(u64::from(first) | modifiers));
    }
    if let Some(expected_len) = utf8_lead_len(first) {
        return parse_utf8_key(input, expected_len, modifiers);
    }
    let code = find_code(input);
    if code == UNKNOWN {
        return KeyParse::Unknown;
    }
    let base = if (modifiers & META) == 0 {
        code & !IMPLIED_META
    } else {
        code
    };
    let modified = base | modifiers;
    if modified == UNKNOWN {
        KeyParse::Unknown
    } else {
        KeyParse::Key(KeyCode(modified))
    }
}

fn find_code(input: &[u8]) -> u64 {
    for entry in NAMED_KEYS {
        if input.eq_ignore_ascii_case(entry.name) {
            return entry.code;
        }
    }
    if let Some(rest) = input.strip_prefix(b"User")
        && let Some(number) = scan_unsigned(10, rest)
        && number <= USER_MAX
    {
        return USER + u64::from(number);
    }
    UNKNOWN
}

fn parse_hex(rest: &[u8]) -> KeyParse {
    let Some(code) = scan_unsigned(16, rest) else {
        return KeyParse::Unknown;
    };
    if code < 32 {
        return KeyParse::Key(KeyCode(u64::from(code)));
    }
    match char::from_u32(code) {
        Some(ch) => KeyParse::Key(KeyCode::from_unicode(ch)),
        None => KeyParse::Unknown,
    }
}

fn parse_utf8_key(input: &[u8], expected_len: usize, modifiers: u64) -> KeyParse {
    if input.len() != expected_len {
        return KeyParse::Unknown;
    }
    let Ok(text) = std::str::from_utf8(input) else {
        return KeyParse::Unknown;
    };
    let mut chars = text.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return KeyParse::Unknown;
    };
    KeyParse::Key(KeyCode::from_unicode(ch).with_modifiers(modifiers))
}

fn scan_unsigned(base: u32, mut input: &[u8]) -> Option<u32> {
    while let Some(&byte) = input.first() {
        if matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
            input = &input[1..];
        } else {
            break;
        }
    }
    let (negative, rest) = match input.first() {
        Some(&b'-') => (true, &input[1..]),
        Some(&b'+') => (false, &input[1..]),
        _ => (false, input),
    };
    let (digits, initial) = match rest {
        [b'0', marker, tail @ ..] if base == 16 && marker.eq_ignore_ascii_case(&b'x') => {
            (tail, Some(0u128))
        }
        _ => (rest, None),
    };
    let value = scan_digits(base, digits, initial)?;
    if value >= (1u128 << 64) {
        return Some(u32::MAX);
    }
    let low = u32::try_from(value & u128::from(u32::MAX)).expect("masked value fits in u32");
    if negative {
        Some(low.wrapping_neg())
    } else {
        Some(low)
    }
}

fn scan_digits(base: u32, digits: &[u8], mut value: Option<u128>) -> Option<u128> {
    let limit: u128 = 1u128 << 64;
    let base_u128 = u128::from(base);
    for &byte in digits {
        let Some(digit) = scan_digit(base, byte) else {
            break;
        };
        let current = value.unwrap_or(0);
        let next = current
            .saturating_mul(base_u128)
            .saturating_add(u128::from(digit))
            .min(limit);
        value = Some(next);
    }
    value
}

fn scan_digit(base: u32, byte: u8) -> Option<u8> {
    match byte.to_ascii_lowercase() {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' if base == 16 => Some(byte.to_ascii_lowercase() - b'a' + 10),
        _ => None,
    }
}

fn utf8_lead_len(byte: u8) -> Option<usize> {
    match byte {
        0xc2..=0xdf => Some(2),
        0xe0..=0xef => Some(3),
        0xf0..=0xf4 => Some(4),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints_keys_and_user1000_fix() {
        let KeyParse::Key(ctrl_b) = KeyCode::parse(b"C-b") else {
            panic!("expected C-b");
        };
        assert_eq!(ctrl_b.raw(), 0x0000_2000_0000_0062);
        let mut out = Vec::new();
        assert_eq!(ctrl_b.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, b"C-b");

        let KeyParse::Key(caret_a) = KeyCode::parse(b"^A") else {
            panic!("expected ^A");
        };
        out.clear();
        assert_eq!(caret_a.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, b"C-a");

        let KeyParse::Key(user1000) = KeyCode::parse(b"User1000") else {
            panic!("expected User1000");
        };
        assert_eq!(user1000.raw(), USER + 1_000);
        out.clear();
        assert_eq!(user1000.format_into(&mut out), KeyFormat::TruncatedInTmux);
        assert_eq!(out, b"User1000");

        assert_eq!(KeyCode::parse(b"0xd800"), KeyParse::Unknown);
        assert_eq!(KeyCode::parse(b"0x110000"), KeyParse::Unknown);
        assert_eq!(KeyCode::parse(b"0x09"), KeyParse::Key(KeyCode(9)));
        let KeyParse::Key(caret_80) = KeyCode::parse(&[b'^', 0x80]) else {
            panic!("expected ^0x80");
        };
        assert_eq!(caret_80.raw(), 0x80 | CTRL);
        assert_eq!(caret_80.unicode_char(), None);
        out.clear();
        assert_eq!(caret_80.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, b"C-");

        let raw_byte = KeyCode::from_raw_non_ascii_byte(0xfe);
        assert_eq!(raw_byte.unicode_char(), None);
        out.clear();
        assert_eq!(raw_byte.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, &[0xfe]);
    }

    #[test]
    fn parses_and_prints_unicode_and_hex_keys() {
        let KeyParse::Key(eacute) = KeyCode::parse("é".as_bytes()) else {
            panic!("expected é");
        };
        assert_eq!(eacute.raw(), 0x4200_a9c3);
        assert!(eacute.is_unicode());
        assert_eq!(eacute.unicode_char(), Some('é'));
        assert_eq!(KeyCode::parse(b"0xe9"), KeyParse::Key(eacute));

        let mut out = Vec::new();
        assert_eq!(eacute.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, "é".as_bytes());

        let KeyParse::Key(meta_eacute) = KeyCode::parse("M-é".as_bytes()) else {
            panic!("expected M-é");
        };
        assert_eq!(meta_eacute.raw(), 0x4200_a9c3 | META);
        assert_eq!(meta_eacute.unicode_char(), Some('é'));
        out.clear();
        assert_eq!(meta_eacute.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, "M-é".as_bytes());

        let KeyParse::Key(caret_eacute) = KeyCode::parse("^é".as_bytes()) else {
            panic!("expected ^é");
        };
        assert_eq!(caret_eacute.raw(), 0x4200_a9c3 | CTRL);

        let KeyParse::Key(cjk) = KeyCode::parse("中".as_bytes()) else {
            panic!("expected 中");
        };
        assert_eq!(cjk.raw(), 0x63ad_b8e4);
        assert_eq!(cjk.unicode_char(), Some('中'));
        assert_eq!(KeyCode::parse(b"0x4e2d"), KeyParse::Key(cjk));
        out.clear();
        assert_eq!(cjk.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, "中".as_bytes());

        let KeyParse::Key(rocket) = KeyCode::parse("🚀".as_bytes()) else {
            panic!("expected 🚀");
        };
        assert_eq!(rocket.raw(), 0x0001_f680);
        assert!(rocket.is_unicode());
        assert_eq!(rocket.unicode_char(), Some('🚀'));
        assert_eq!(KeyCode::parse(b"0x1f680"), KeyParse::Key(rocket));
        out.clear();
        assert_eq!(rocket.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, "🚀".as_bytes());

        let KeyParse::Key(hex_a) = KeyCode::parse(b"0x41") else {
            panic!("expected 0x41");
        };
        let KeyParse::Key(char_a) = KeyCode::parse(b"A") else {
            panic!("expected A");
        };
        assert_eq!(hex_a.raw(), 0x4100_0041);
        assert_ne!(hex_a, char_a);
        assert!(hex_a.is_unicode());
        assert_eq!(hex_a.unicode_char(), Some('A'));
        out.clear();
        assert_eq!(hex_a.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, b"A");

        let KeyParse::Key(hex_space) = KeyCode::parse(b"0x20") else {
            panic!("expected 0x20");
        };
        assert_eq!(hex_space.raw(), 0x4100_0020);
        out.clear();
        assert_eq!(hex_space.format_into(&mut out), KeyFormat::Formatted);
        assert_eq!(out, b" ");

        assert_eq!(KeyCode::parse("éa".as_bytes()), KeyParse::Unknown);
        assert_eq!(KeyCode::parse(&[0xc3]), KeyParse::Unknown);
        assert_eq!(KeyCode::parse(&[0xc3, 0x28]), KeyParse::Unknown);
        assert_eq!(KeyCode::parse(&[0xed, 0xa0, 0x80]), KeyParse::Unknown);
    }
}
