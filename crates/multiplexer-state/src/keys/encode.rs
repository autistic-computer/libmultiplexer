use multiplexer_text::key::{
    BSPACE, BTAB, CTRL, CURSOR, DC, DOWN, END, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    HOME, IC, IMPLIED_META, KEYPAD, KP_EIGHT, KP_ENTER, KP_FIVE, KP_FOUR, KP_MINUS, KP_NINE,
    KP_ONE, KP_PERIOD, KP_PLUS, KP_SEVEN, KP_SIX, KP_SLASH, KP_STAR, KP_THREE, KP_TWO, KP_ZERO,
    KeyCode, LEFT, LITERAL, MASK_FLAGS, MASK_KEY, MASK_MODIFIERS, META, NPAGE, PASTE_END,
    PASTE_START, PPAGE, RIGHT, SHIFT, UP,
};
use multiplexer_text::push_display;

use super::Difference;

const STD_MAP_SRC: &[u8; 22] = b"1!9(0)=+;:'\",<.>/-8? 2";
const STD_MAP_DST: &[u8; 22] = b"119900=+;;'',,..\x1f\x1f\x7f\x7f\x00\x00";

const _: () = assert!(STD_MAP_SRC.len() == STD_MAP_DST.len());

/// Terminal cursor-key mode (`DECCKM`) for arrow key encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CursorKeyMode {
    /// Arrow keys emit CSI sequences (`ESC[A` to `ESC[D`).
    Normal,
    /// Arrow keys emit SS3 sequences (`ESCOA` to `ESCOD`).
    Application,
}

/// Terminal numeric keypad mode (`DECKPAM`/`DECKPNM`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeypadMode {
    /// Keypad keys emit ASCII digits, operators and `\n`.
    Normal,
    /// Keypad keys emit SS3 sequences (`ESCOp`, `ESCOM`, ...).
    Application,
}

/// Whether the pane expects `ESC[200~` and `ESC[201~` around pasted text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BracketedPasteMode {
    Disabled,
    Enabled,
}

/// Terminal `modifyOtherKeys` / extended-keys encoding level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExtendedKeysMode {
    /// Legacy `VT10x` encoding (Ctrl remapping and `ESC` prefix for Meta).
    Standard,
    /// `modifyOtherKeys=1`: `VT10x` for plain Meta and common Ctrl keys,
    /// extended sequences for other modified keys.
    Mode1,
    /// `modifyOtherKeys=2`: extended sequence for every modified key, and
    /// `BTab` encoded as Shift+Tab.
    Mode2,
}

/// Escape-sequence syntax used when emitting extended keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExtendedKeysFormat {
    /// CSI u format: `ESC[<code>;<mod>u`.
    CsiU,
    /// xterm `modifyOtherKeys` format: `ESC[27;<mod>;<code>~`.
    Xterm,
}

/// Per-pane terminal modes and options that control [`encode_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneKeyModes {
    pub cursor_keys: CursorKeyMode,
    pub keypad: KeypadMode,
    pub bracketed_paste: BracketedPasteMode,
    pub extended_keys: ExtendedKeysMode,
    pub extended_keys_format: ExtendedKeysFormat,
    /// Key code emitted for `BSpace` (tmux `backspace` option; defaults to
    /// `0x7f`).
    pub backspace: KeyCode,
}

impl PaneKeyModes {
    /// Returns tmux's default modes: normal cursor and keypad, no bracketed
    /// paste, standard keys, xterm format and `0x7f` backspace.
    pub const fn standard() -> Self {
        Self {
            cursor_keys: CursorKeyMode::Normal,
            keypad: KeypadMode::Normal,
            bracketed_paste: BracketedPasteMode::Disabled,
            extended_keys: ExtendedKeysMode::Standard,
            extended_keys_format: ExtendedKeysFormat::Xterm,
            backspace: KeyCode::from_raw(0x7f),
        }
    }

    /// Resets terminal modes to normal (`send-keys -R`) while keeping
    /// `extended_keys_format` and `backspace`.
    #[must_use]
    pub const fn after_reset(self) -> Self {
        Self {
            cursor_keys: CursorKeyMode::Normal,
            keypad: KeypadMode::Normal,
            bracketed_paste: BracketedPasteMode::Disabled,
            extended_keys: ExtendedKeysMode::Standard,
            extended_keys_format: self.extended_keys_format,
            backspace: self.backspace,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MetaPrefix {
    None,
    Escape,
}

/// Result of [`encode_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeOutcome {
    /// Key was handled (zero or more bytes appended to `out`).
    Accepted,
    /// Key could not be encoded in the active mode; `out` is untouched and
    /// `difference` records any tmux quirk avoided.
    Rejected { difference: Option<Difference> },
}

/// Encode `key` into terminal input bytes for a pane in `modes`, appending to
/// `out`.
///
/// Mouse, user and non-table special keys are accepted with no bytes written.
/// Literal keys emit their raw low byte; `BSpace` remaps through
/// `modes.backspace`; `BTab` becomes Shift+Tab under
/// [`ExtendedKeysMode::Mode2`]; plain 7-bit and Unicode keys emit directly;
/// function, arrow, keypad and paste markers use the terminal key table
/// (suppressing paste markers under [`BracketedPasteMode::Disabled`]);
/// remaining modified keys follow [`ExtendedKeysMode`].
///
/// On [`EncodeOutcome::Rejected`], `out` is left unchanged.
///
/// # Example
///
/// ```
/// use multiplexer_state::keys::{
///     CursorKeyMode, EncodeOutcome, ExtendedKeysFormat, ExtendedKeysMode,
///     PaneKeyModes, encode_key,
/// };
/// use multiplexer_text::key::{KeyCode, KeyParse};
///
/// let KeyParse::Key(up) = KeyCode::parse(b"Up") else {
///     unreachable!();
/// };
/// let KeyParse::Key(ctrl_a) = KeyCode::parse(b"C-a") else {
///     unreachable!();
/// };
/// let modes = PaneKeyModes {
///     cursor_keys: CursorKeyMode::Application,
///     extended_keys: ExtendedKeysMode::Mode2,
///     extended_keys_format: ExtendedKeysFormat::CsiU,
///     ..PaneKeyModes::standard()
/// };
///
/// let mut out = Vec::new();
/// assert_eq!(encode_key(up, modes, &mut out), EncodeOutcome::Accepted);
/// assert_eq!(out, b"\x1bOA");
///
/// out.clear();
/// assert_eq!(encode_key(ctrl_a, modes, &mut out), EncodeOutcome::Accepted);
/// assert_eq!(out, b"\x1b[97;5u");
/// ```
pub fn encode_key(key: KeyCode, modes: PaneKeyModes, out: &mut Vec<u8>) -> EncodeOutcome {
    if key.is_mouse() {
        return EncodeOutcome::Accepted;
    }
    let mut raw = key.raw();
    if (raw & LITERAL) != 0 {
        let byte = u8::try_from(raw & 0xff).expect("masked byte fits in u8");
        out.push(byte);
        return EncodeOutcome::Accepted;
    }
    if (raw & MASK_KEY) == BSPACE {
        if (raw & MASK_MODIFIERS) == 0 {
            if let Some(byte) = plain_backspace_byte(modes.backspace.raw()) {
                out.push(byte);
            }
            return EncodeOutcome::Accepted;
        }
        raw = modes.backspace.raw() | (raw & (MASK_FLAGS | MASK_MODIFIERS));
    }
    if (raw & MASK_KEY) == BTAB {
        if modes.extended_keys == ExtendedKeysMode::Mode2 {
            raw = 0x09 | (raw & !MASK_KEY) | SHIFT;
        } else {
            raw &= !MASK_MODIFIERS;
        }
    }
    if (raw & !MASK_KEY) == 0 {
        if matches!(raw, 0x09 | 0x0d | 0x1b) || (0x20..=0x7f).contains(&raw) {
            let byte = u8::try_from(raw).expect("7-bit key fits in u8");
            out.push(byte);
            return EncodeOutcome::Accepted;
        }
        let plain = KeyCode::from_raw(raw);
        if plain.is_unicode() {
            return encode_unicode_utf8(plain, MetaPrefix::None, out);
        }
    }
    if let Some(outcome) = encode_tree_key(raw, modes, out) {
        return outcome;
    }
    let remapped = KeyCode::from_raw(raw);
    if remapped.is_user() || remapped.is_special() || remapped.is_mouse() {
        return EncodeOutcome::Accepted;
    }
    encode_by_mode(raw, modes, out)
}

/// Encode literal text (`send-keys -l`) into pane input bytes, appending to
/// `out`.
///
/// Stops at the first NUL byte, copies valid multi-byte UTF-8 sequences and
/// raw non-ASCII bytes unchanged, and routes 7-bit bytes through
/// [`encode_key`] under `modes`.
///
/// ```
/// use multiplexer_state::keys::{PaneKeyModes, encode_literal_text};
///
/// let mut out = Vec::new();
/// encode_literal_text(b"hi\x00ignored", PaneKeyModes::standard(), &mut out);
/// assert_eq!(out, b"hi");
/// ```
pub fn encode_literal_text(text: &[u8], modes: PaneKeyModes, out: &mut Vec<u8>) {
    let trimmed = c_string(text);
    let mut index = 0usize;
    while index < trimmed.len() {
        let rest = &trimmed[index..];
        if let Some(len) = utf8_sequence_len(rest) {
            out.extend_from_slice(&rest[..len]);
            index += len;
        } else {
            let byte = rest[0];
            if byte <= 0x7f {
                match encode_key(KeyCode::from_raw(u64::from(byte)), modes, out) {
                    EncodeOutcome::Accepted | EncodeOutcome::Rejected { .. } => {}
                }
            } else {
                out.push(byte);
            }
            index += 1;
        }
    }
}

/// Parse one hex byte (`send-keys -H`) into a literal [`KeyCode`].
///
/// Stops at the first NUL, skips leading ASCII whitespace, accepts an optional
/// sign (`+`, or `-` only for zero) and optional `0x`/`0X` prefix, and
/// requires a hex value in `0x00..=0xff`.
///
/// ```
/// use multiplexer_state::keys::{
///     EncodeOutcome, PaneKeyModes, encode_key, parse_hex_literal,
/// };
///
/// let key = parse_hex_literal(b" 0x1b").unwrap();
/// let mut out = Vec::new();
/// assert_eq!(
///     encode_key(key, PaneKeyModes::standard(), &mut out),
///     EncodeOutcome::Accepted,
/// );
/// assert_eq!(out, b"\x1b");
/// assert_eq!(parse_hex_literal(b"100"), None);
/// ```
pub fn parse_hex_literal(input: &[u8]) -> Option<KeyCode> {
    let mut rest = c_string(input);
    while let Some(&byte) = rest.first() {
        if matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
            rest = &rest[1..];
        } else {
            break;
        }
    }
    let (negative, rest) = match rest.first() {
        Some(&b'-') => (true, &rest[1..]),
        Some(&b'+') => (false, &rest[1..]),
        _ => (false, rest),
    };
    let digits = match rest {
        [b'0', b'x' | b'X', tail @ ..] => tail,
        _ => rest,
    };
    if digits.is_empty() {
        return None;
    }
    let mut value = 0u32;
    for &byte in digits {
        let digit = hex_digit(byte)?;
        value = value.checked_mul(16)?.checked_add(u32::from(digit))?;
        if value > 0xff {
            return None;
        }
    }
    if negative && value != 0 {
        return None;
    }
    let byte = u8::try_from(value).expect("validated byte fits in u8");
    Some(KeyCode::from_literal(byte))
}

fn plain_backspace_byte(newkey: u64) -> Option<u8> {
    let mods = newkey & MASK_MODIFIERS;
    let byte = if mods == 0 {
        u8::try_from(newkey & 0xff).expect("masked byte fits in u8")
    } else if mods == CTRL {
        match newkey & MASK_KEY {
            0x3f => 0x7f,
            base @ 0x40..=0x5f => u8::try_from(base - 0x40).expect("control byte fits in u8"),
            base @ 0x61..=0x7a => u8::try_from(base - 0x60).expect("control byte fits in u8"),
            _ => 0xff,
        }
    } else {
        0xff
    };
    if byte == 0xff { None } else { Some(byte) }
}

fn encode_tree_key(mut raw: u64, modes: PaneKeyModes, out: &mut Vec<u8>) -> Option<EncodeOutcome> {
    if modes.keypad != KeypadMode::Application {
        raw &= !KEYPAD;
    }
    if modes.cursor_keys != CursorKeyMode::Application {
        raw &= !CURSOR;
    }
    let mut seq = lookup_input_key(raw);
    if seq.is_none() && (raw & META) != 0 && (raw & IMPLIED_META) == 0 {
        seq = lookup_input_key(raw & !META);
    }
    if seq.is_none() && (raw & CURSOR) != 0 {
        seq = lookup_input_key(raw & !CURSOR);
    }
    if seq.is_none() && (raw & KEYPAD) != 0 {
        seq = lookup_input_key(raw & !KEYPAD);
    }
    let seq = seq?;
    if KeyCode::from_raw(raw).is_paste() && modes.bracketed_paste != BracketedPasteMode::Enabled {
        return Some(EncodeOutcome::Accepted);
    }
    if (raw & META) != 0 && (raw & IMPLIED_META) == 0 {
        out.push(0x1b);
    }
    out.extend_from_slice(seq);
    Some(EncodeOutcome::Accepted)
}

fn encode_by_mode(raw: u64, modes: PaneKeyModes, out: &mut Vec<u8>) -> EncodeOutcome {
    match modes.extended_keys {
        ExtendedKeysMode::Mode2 => encode_extended(raw, modes.extended_keys_format, out),
        ExtendedKeysMode::Mode1 => match encode_mode1(raw, out) {
            EncodeOutcome::Accepted => EncodeOutcome::Accepted,
            EncodeOutcome::Rejected { .. } => encode_extended(raw, modes.extended_keys_format, out),
        },
        ExtendedKeysMode::Standard => encode_vt10x(raw, out),
    }
}

fn encode_mode1(raw: u64, out: &mut Vec<u8>) -> EncodeOutcome {
    if (raw & (CTRL | META)) == META {
        return encode_vt10x(raw, out);
    }
    let onlykey = raw & MASK_KEY;
    if (raw & CTRL) != 0
        && (matches!(onlykey, 0x20 | 0x2f | 0x40 | 0x5e)
            || (u64::from(b'2')..=u64::from(b'8')).contains(&onlykey)
            || (u64::from(b'@')..=u64::from(b'~')).contains(&onlykey))
    {
        return encode_vt10x(raw, out);
    }
    EncodeOutcome::Rejected { difference: None }
}

fn encode_extended(raw: u64, format: ExtendedKeysFormat, out: &mut Vec<u8>) -> EncodeOutcome {
    let modifier = match raw & MASK_MODIFIERS {
        m if m == SHIFT => '2',
        m if m == META => '3',
        m if m == (SHIFT | META) => '4',
        m if m == CTRL => '5',
        m if m == (SHIFT | CTRL) => '6',
        m if m == (META | CTRL) => '7',
        m if m == (SHIFT | META | CTRL) => '8',
        _ => return EncodeOutcome::Rejected { difference: None },
    };
    let key = KeyCode::from_raw(raw);
    let code = if key.is_unicode() {
        let Some(ch) = key.unicode_char() else {
            return EncodeOutcome::Rejected { difference: None };
        };
        u64::from(u32::from(ch))
    } else {
        raw & MASK_KEY
    };
    match format {
        ExtendedKeysFormat::Xterm => {
            push_display(out, format_args!("\x1b[27;{modifier};{code}~"));
        }
        ExtendedKeysFormat::CsiU => {
            push_display(out, format_args!("\x1b[{code};{modifier}u"));
        }
    }
    EncodeOutcome::Accepted
}

fn encode_vt10x(raw: u64, out: &mut Vec<u8>) -> EncodeOutcome {
    let key = KeyCode::from_raw(raw);
    let has_meta = (raw & META) != 0;
    if key.is_unicode() {
        let prefix = if has_meta {
            MetaPrefix::Escape
        } else {
            MetaPrefix::None
        };
        return encode_unicode_utf8(key, prefix, out);
    }
    let onlykey = raw & MASK_KEY;
    let effective_ctrl = (raw & CTRL) != 0 && !matches!(onlykey, 0x09 | 0x0a | 0x0d);
    let out_byte = if effective_ctrl {
        let Some(mapped) = map_ctrl_byte(onlykey) else {
            let difference = if onlykey == 0 {
                Some(Difference::CtrlNulStrchr)
            } else if has_meta {
                Some(Difference::MetaCtrlRejectPartial)
            } else {
                None
            };
            return EncodeOutcome::Rejected { difference };
        };
        mapped
    } else {
        u8::try_from(onlykey & 0x7f).expect("masked 7-bit key fits in u8")
    };
    if has_meta {
        out.push(0x1b);
    }
    out.push(out_byte);
    EncodeOutcome::Accepted
}

fn encode_unicode_utf8(key: KeyCode, meta: MetaPrefix, out: &mut Vec<u8>) -> EncodeOutcome {
    let mut buf = [0u8; 4];
    let Some(len) = key.unicode_bytes(&mut buf) else {
        return EncodeOutcome::Rejected { difference: None };
    };
    if meta == MetaPrefix::Escape {
        out.push(0x1b);
    }
    out.extend_from_slice(&buf[..len]);
    EncodeOutcome::Accepted
}

fn map_ctrl_byte(onlykey: u64) -> Option<u8> {
    if let Ok(byte) = u8::try_from(onlykey)
        && let Some(pos) = STD_MAP_SRC.iter().position(|&candidate| candidate == byte)
    {
        return Some(STD_MAP_DST[pos]);
    }
    if (u64::from(b'3')..=u64::from(b'7')).contains(&onlykey) {
        return Some(u8::try_from(onlykey - 0o30).expect("mapped ctrl digit fits in u8"));
    }
    if (u64::from(b'@')..=u64::from(b'~')).contains(&onlykey) {
        return Some(u8::try_from(onlykey & 0x1f).expect("masked ctrl char fits in u8"));
    }
    None
}

fn lookup_input_key(raw: u64) -> Option<&'static [u8]> {
    if let Some(seq) = lookup_plain_input_key(raw) {
        return Some(seq);
    }
    lookup_modified_input_key(raw)
}

fn lookup_plain_input_key(raw: u64) -> Option<&'static [u8]> {
    match raw {
        k if k == PASTE_START || k == (PASTE_START | IMPLIED_META) => Some(b"\x1b[200~"),
        k if k == PASTE_END || k == (PASTE_END | IMPLIED_META) => Some(b"\x1b[201~"),
        k if k == F1 => Some(b"\x1bOP"),
        k if k == F2 => Some(b"\x1bOQ"),
        k if k == F3 => Some(b"\x1bOR"),
        k if k == F4 => Some(b"\x1bOS"),
        k if k == F5 => Some(b"\x1b[15~"),
        k if k == F6 => Some(b"\x1b[17~"),
        k if k == F7 => Some(b"\x1b[18~"),
        k if k == F8 => Some(b"\x1b[19~"),
        k if k == F9 => Some(b"\x1b[20~"),
        k if k == F10 => Some(b"\x1b[21~"),
        k if k == F11 => Some(b"\x1b[23~"),
        k if k == F12 => Some(b"\x1b[24~"),
        k if k == IC => Some(b"\x1b[2~"),
        k if k == DC => Some(b"\x1b[3~"),
        k if k == HOME => Some(b"\x1b[1~"),
        k if k == END => Some(b"\x1b[4~"),
        k if k == NPAGE => Some(b"\x1b[6~"),
        k if k == PPAGE => Some(b"\x1b[5~"),
        k if k == BTAB => Some(b"\x1b[Z"),
        k if k == (UP | CURSOR) => Some(b"\x1bOA"),
        k if k == (DOWN | CURSOR) => Some(b"\x1bOB"),
        k if k == (RIGHT | CURSOR) => Some(b"\x1bOC"),
        k if k == (LEFT | CURSOR) => Some(b"\x1bOD"),
        k if k == UP => Some(b"\x1b[A"),
        k if k == DOWN => Some(b"\x1b[B"),
        k if k == RIGHT => Some(b"\x1b[C"),
        k if k == LEFT => Some(b"\x1b[D"),
        _ => lookup_keypad_input_key(raw),
    }
}

fn lookup_keypad_input_key(raw: u64) -> Option<&'static [u8]> {
    match raw {
        k if k == (KP_SLASH | KEYPAD) => Some(b"\x1bOo"),
        k if k == (KP_STAR | KEYPAD) => Some(b"\x1bOj"),
        k if k == (KP_MINUS | KEYPAD) => Some(b"\x1bOm"),
        k if k == (KP_SEVEN | KEYPAD) => Some(b"\x1bOw"),
        k if k == (KP_EIGHT | KEYPAD) => Some(b"\x1bOx"),
        k if k == (KP_NINE | KEYPAD) => Some(b"\x1bOy"),
        k if k == (KP_PLUS | KEYPAD) => Some(b"\x1bOk"),
        k if k == (KP_FOUR | KEYPAD) => Some(b"\x1bOt"),
        k if k == (KP_FIVE | KEYPAD) => Some(b"\x1bOu"),
        k if k == (KP_SIX | KEYPAD) => Some(b"\x1bOv"),
        k if k == (KP_ONE | KEYPAD) => Some(b"\x1bOq"),
        k if k == (KP_TWO | KEYPAD) => Some(b"\x1bOr"),
        k if k == (KP_THREE | KEYPAD) => Some(b"\x1bOs"),
        k if k == (KP_ENTER | KEYPAD) => Some(b"\x1bOM"),
        k if k == (KP_ZERO | KEYPAD) => Some(b"\x1bOp"),
        k if k == (KP_PERIOD | KEYPAD) => Some(b"\x1bOn"),
        k if k == KP_SLASH => Some(b"/"),
        k if k == KP_STAR => Some(b"*"),
        k if k == KP_MINUS => Some(b"-"),
        k if k == KP_SEVEN => Some(b"7"),
        k if k == KP_EIGHT => Some(b"8"),
        k if k == KP_NINE => Some(b"9"),
        k if k == KP_PLUS => Some(b"+"),
        k if k == KP_FOUR => Some(b"4"),
        k if k == KP_FIVE => Some(b"5"),
        k if k == KP_SIX => Some(b"6"),
        k if k == KP_ONE => Some(b"1"),
        k if k == KP_TWO => Some(b"2"),
        k if k == KP_THREE => Some(b"3"),
        k if k == KP_ENTER => Some(b"\n"),
        k if k == KP_ZERO => Some(b"0"),
        k if k == KP_PERIOD => Some(b"."),
        _ => None,
    }
}

const MODIFIED_KEYS: [(u64, [&[u8]; 7]); 22] = [
    (
        F1,
        [
            b"\x1b[1;2P",
            b"\x1b[1;3P",
            b"\x1b[1;4P",
            b"\x1b[1;5P",
            b"\x1b[1;6P",
            b"\x1b[1;7P",
            b"\x1b[1;8P",
        ],
    ),
    (
        F2,
        [
            b"\x1b[1;2Q",
            b"\x1b[1;3Q",
            b"\x1b[1;4Q",
            b"\x1b[1;5Q",
            b"\x1b[1;6Q",
            b"\x1b[1;7Q",
            b"\x1b[1;8Q",
        ],
    ),
    (
        F3,
        [
            b"\x1b[1;2R",
            b"\x1b[1;3R",
            b"\x1b[1;4R",
            b"\x1b[1;5R",
            b"\x1b[1;6R",
            b"\x1b[1;7R",
            b"\x1b[1;8R",
        ],
    ),
    (
        F4,
        [
            b"\x1b[1;2S",
            b"\x1b[1;3S",
            b"\x1b[1;4S",
            b"\x1b[1;5S",
            b"\x1b[1;6S",
            b"\x1b[1;7S",
            b"\x1b[1;8S",
        ],
    ),
    (
        F5,
        [
            b"\x1b[15;2~",
            b"\x1b[15;3~",
            b"\x1b[15;4~",
            b"\x1b[15;5~",
            b"\x1b[15;6~",
            b"\x1b[15;7~",
            b"\x1b[15;8~",
        ],
    ),
    (
        F6,
        [
            b"\x1b[17;2~",
            b"\x1b[17;3~",
            b"\x1b[17;4~",
            b"\x1b[17;5~",
            b"\x1b[17;6~",
            b"\x1b[17;7~",
            b"\x1b[17;8~",
        ],
    ),
    (
        F7,
        [
            b"\x1b[18;2~",
            b"\x1b[18;3~",
            b"\x1b[18;4~",
            b"\x1b[18;5~",
            b"\x1b[18;6~",
            b"\x1b[18;7~",
            b"\x1b[18;8~",
        ],
    ),
    (
        F8,
        [
            b"\x1b[19;2~",
            b"\x1b[19;3~",
            b"\x1b[19;4~",
            b"\x1b[19;5~",
            b"\x1b[19;6~",
            b"\x1b[19;7~",
            b"\x1b[19;8~",
        ],
    ),
    (
        F9,
        [
            b"\x1b[20;2~",
            b"\x1b[20;3~",
            b"\x1b[20;4~",
            b"\x1b[20;5~",
            b"\x1b[20;6~",
            b"\x1b[20;7~",
            b"\x1b[20;8~",
        ],
    ),
    (
        F10,
        [
            b"\x1b[21;2~",
            b"\x1b[21;3~",
            b"\x1b[21;4~",
            b"\x1b[21;5~",
            b"\x1b[21;6~",
            b"\x1b[21;7~",
            b"\x1b[21;8~",
        ],
    ),
    (
        F11,
        [
            b"\x1b[23;2~",
            b"\x1b[23;3~",
            b"\x1b[23;4~",
            b"\x1b[23;5~",
            b"\x1b[23;6~",
            b"\x1b[23;7~",
            b"\x1b[23;8~",
        ],
    ),
    (
        F12,
        [
            b"\x1b[24;2~",
            b"\x1b[24;3~",
            b"\x1b[24;4~",
            b"\x1b[24;5~",
            b"\x1b[24;6~",
            b"\x1b[24;7~",
            b"\x1b[24;8~",
        ],
    ),
    (
        UP,
        [
            b"\x1b[1;2A",
            b"\x1b[1;3A",
            b"\x1b[1;4A",
            b"\x1b[1;5A",
            b"\x1b[1;6A",
            b"\x1b[1;7A",
            b"\x1b[1;8A",
        ],
    ),
    (
        DOWN,
        [
            b"\x1b[1;2B",
            b"\x1b[1;3B",
            b"\x1b[1;4B",
            b"\x1b[1;5B",
            b"\x1b[1;6B",
            b"\x1b[1;7B",
            b"\x1b[1;8B",
        ],
    ),
    (
        RIGHT,
        [
            b"\x1b[1;2C",
            b"\x1b[1;3C",
            b"\x1b[1;4C",
            b"\x1b[1;5C",
            b"\x1b[1;6C",
            b"\x1b[1;7C",
            b"\x1b[1;8C",
        ],
    ),
    (
        LEFT,
        [
            b"\x1b[1;2D",
            b"\x1b[1;3D",
            b"\x1b[1;4D",
            b"\x1b[1;5D",
            b"\x1b[1;6D",
            b"\x1b[1;7D",
            b"\x1b[1;8D",
        ],
    ),
    (
        HOME,
        [
            b"\x1b[1;2H",
            b"\x1b[1;3H",
            b"\x1b[1;4H",
            b"\x1b[1;5H",
            b"\x1b[1;6H",
            b"\x1b[1;7H",
            b"\x1b[1;8H",
        ],
    ),
    (
        END,
        [
            b"\x1b[1;2F",
            b"\x1b[1;3F",
            b"\x1b[1;4F",
            b"\x1b[1;5F",
            b"\x1b[1;6F",
            b"\x1b[1;7F",
            b"\x1b[1;8F",
        ],
    ),
    (
        PPAGE,
        [
            b"\x1b[5;2~",
            b"\x1b[5;3~",
            b"\x1b[5;4~",
            b"\x1b[5;5~",
            b"\x1b[5;6~",
            b"\x1b[5;7~",
            b"\x1b[5;8~",
        ],
    ),
    (
        NPAGE,
        [
            b"\x1b[6;2~",
            b"\x1b[6;3~",
            b"\x1b[6;4~",
            b"\x1b[6;5~",
            b"\x1b[6;6~",
            b"\x1b[6;7~",
            b"\x1b[6;8~",
        ],
    ),
    (
        IC,
        [
            b"\x1b[2;2~",
            b"\x1b[2;3~",
            b"\x1b[2;4~",
            b"\x1b[2;5~",
            b"\x1b[2;6~",
            b"\x1b[2;7~",
            b"\x1b[2;8~",
        ],
    ),
    (
        DC,
        [
            b"\x1b[3;2~",
            b"\x1b[3;3~",
            b"\x1b[3;4~",
            b"\x1b[3;5~",
            b"\x1b[3;6~",
            b"\x1b[3;7~",
            b"\x1b[3;8~",
        ],
    ),
];

fn lookup_modified_input_key(raw: u64) -> Option<&'static [u8]> {
    let base = raw & MASK_KEY;
    let extra = raw & !MASK_KEY;
    let slot = match extra {
        e if e == SHIFT => 0,
        e if e == (META | IMPLIED_META) => 1,
        e if e == (SHIFT | META | IMPLIED_META) => 2,
        e if e == CTRL => 3,
        e if e == (SHIFT | CTRL) => 4,
        e if e == (META | IMPLIED_META | CTRL) => 5,
        e if e == (SHIFT | META | IMPLIED_META | CTRL) => 6,
        _ => return None,
    };
    for &(entry_base, seqs) in &MODIFIED_KEYS {
        if entry_base == base {
            return Some(seqs[slot]);
        }
    }
    None
}

fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn utf8_sequence_len(bytes: &[u8]) -> Option<usize> {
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
                && (*a != 0xf0 || *b >= 0x90)
                && (*a != 0xf4 || *b <= 0x8f) =>
        {
            Some(4)
        }
        _ => None,
    }
}

fn is_continuation(byte: u8) -> bool {
    (0x80..=0xbf).contains(&byte)
}
