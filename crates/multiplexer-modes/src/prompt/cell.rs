use multiplexer_text::key::{
    BSPACE, KeyCode, KeyFormat, KeyParse, MASK_KEY, MASK_TYPE, MOUSE, NONE,
};
use multiplexer_text::width;

use super::error::{LimitKind, PromptError};

pub const MASK_MODIFIERS: u64 = 0x0000_ff00_0000_0000;
pub const MASK_FLAGS: u64 = 0x00ff_0000_0000_0000;
pub const VI: u64 = 0x0020_0000_0000_0000;

pub const KEY_DC: u64 = NONE + 0x15;
pub const KEY_HOME: u64 = NONE + 0x16;
pub const KEY_END: u64 = NONE + 0x17;
pub const KEY_NPAGE: u64 = NONE + 0x18;
pub const KEY_PPAGE: u64 = NONE + 0x19;
pub const KEY_UP: u64 = NONE + 0x1b;
pub const KEY_DOWN: u64 = NONE + 0x1c;
pub const KEY_LEFT: u64 = NONE + 0x1d;
pub const KEY_RIGHT: u64 = NONE + 0x1e;

const KEY_KP_SLASH: u64 = NONE + 0x1f;
const KEY_KP_STAR: u64 = NONE + 0x20;
const KEY_KP_MINUS: u64 = NONE + 0x21;
const KEY_KP_SEVEN: u64 = NONE + 0x22;
const KEY_KP_EIGHT: u64 = NONE + 0x23;
const KEY_KP_NINE: u64 = NONE + 0x24;
const KEY_KP_PLUS: u64 = NONE + 0x25;
const KEY_KP_FOUR: u64 = NONE + 0x26;
const KEY_KP_FIVE: u64 = NONE + 0x27;
const KEY_KP_SIX: u64 = NONE + 0x28;
const KEY_KP_ONE: u64 = NONE + 0x29;
const KEY_KP_TWO: u64 = NONE + 0x2a;
const KEY_KP_THREE: u64 = NONE + 0x2b;
const KEY_KP_ENTER: u64 = NONE + 0x2c;
const KEY_KP_ZERO: u64 = NONE + 0x2d;
const KEY_KP_PERIOD: u64 = NONE + 0x2e;

const MOUSE_TYPE_MIN: u64 = 0x0000_0003_0000_0000;
const MOUSE_TYPE_MAX: u64 = 0x0000_000c_0000_0000;

/// One character cell in a [`Prompt`] buffer, holding its bytes and width.
///
/// Valid UTF-8 characters carry up to 4 bytes and their terminal column width
/// (`0`, `1` or `2`). Non-UTF-8 bytes are stored one byte per cell with width
/// `1`, and ASCII control bytes typed into a prompt carry width `2` for their
/// `^X` display.
///
/// [`Prompt`]: crate::prompt::Prompt
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cell {
    data: [u8; 4],
    len: u8,
    width: u8,
}

const _: () = assert!(size_of::<Cell>() <= 16);

impl Cell {
    /// Creates a single-byte cell with an explicit terminal column `width`.
    pub const fn from_byte(byte: u8, width: u8) -> Self {
        Self {
            data: [byte, 0, 0, 0],
            len: 1,
            width,
        }
    }

    /// Encodes `ch` as UTF-8 and computes its terminal column width.
    ///
    /// ASCII characters (`< 0x80`) get width `1`; other code points use tmux's
    /// Unicode width table.
    pub fn from_char(ch: char) -> Self {
        let mut data = [0u8; 4];
        let encoded = ch.encode_utf8(&mut data);
        let len = u8::try_from(encoded.len()).expect("UTF-8 char fits in 4 bytes");
        let point = u32::from(ch);
        let cell_width = if point < 0x80 {
            1
        } else {
            u8::try_from(width::code_point(point)).expect("display width fits in u8")
        };
        Self {
            data,
            len,
            width: cell_width,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data[..usize::from(self.len)]
    }

    pub const fn len_bytes(self) -> u8 {
        self.len
    }

    pub const fn width(self) -> u8 {
        self.width
    }

    /// Returns the sole byte if this cell is one byte long, or `None`.
    pub const fn single_byte(self) -> Option<u8> {
        if self.len == 1 {
            Some(self.data[0])
        } else {
            None
        }
    }
}

/// Build a [`KeyCode`] representing the Unicode character `ch`.
pub fn unicode_key(ch: char) -> KeyCode {
    KeyCode::from_unicode(ch)
}

/// Parse a tmux key name such as `Enter` or `C-Left` into a [`KeyCode`].
///
/// Returns `None` if `input` is not a recognised tmux key name.
///
/// ```
/// use multiplexer_modes::prompt::{format_key, parse_key};
///
/// let key = parse_key(b"C-Left").unwrap();
/// let mut out = Vec::new();
/// format_key(key, &mut out);
/// assert_eq!(out, b"C-Left");
/// assert_eq!(parse_key(b"NoSuchKey"), None);
/// ```
pub fn parse_key(input: &[u8]) -> Option<KeyCode> {
    match KeyCode::parse(input) {
        KeyParse::Key(code) => Some(code),
        KeyParse::Unknown => None,
    }
}

/// Append the tmux key name of `key` to `output`.
///
/// Does not clear `output` before appending.
pub fn format_key(key: KeyCode, output: &mut Vec<u8>) {
    match key.format_into(output) {
        KeyFormat::Formatted | KeyFormat::TruncatedInTmux => {}
    }
}

pub const fn is_unicode_raw(raw: u64) -> bool {
    (raw & MASK_TYPE) == 0 && (raw & MASK_KEY) > 0x7f
}

pub const fn is_mouse_raw(raw: u64) -> bool {
    let base = raw & MASK_KEY;
    let kind = raw & MASK_TYPE;
    base == MOUSE || (kind >= MOUSE_TYPE_MIN && kind <= MOUSE_TYPE_MAX)
}

pub fn decode_unicode_key(raw: u64) -> Option<Cell> {
    if !is_unicode_raw(raw) {
        return None;
    }
    let base = raw & MASK_KEY;
    if base <= 0x10_ffff {
        let point = u32::try_from(base).ok()?;
        let ch = char::from_u32(point)?;
        return Some(Cell::from_char(ch));
    }
    let packed = u32::try_from(base).ok()?;
    let size = ((packed >> 24) & 0x1f) as u8;
    let width_plus_one = (packed >> 29) as u8;
    if size == 0 || size > 3 || width_plus_one == 0 || width_plus_one > 3 {
        return None;
    }
    let data = [
        (packed & 0xff) as u8,
        ((packed >> 8) & 0xff) as u8,
        ((packed >> 16) & 0xff) as u8,
        0,
    ];
    Some(Cell {
        data,
        len: size,
        width: width_plus_one - 1,
    })
}

pub const fn translate_keypad(raw: u64) -> u64 {
    if (raw & MASK_MODIFIERS) != 0 {
        return raw;
    }
    match raw {
        KEY_KP_SLASH => b'/' as u64,
        KEY_KP_STAR => b'*' as u64,
        KEY_KP_MINUS => b'-' as u64,
        KEY_KP_SEVEN => b'7' as u64,
        KEY_KP_EIGHT => b'8' as u64,
        KEY_KP_NINE => b'9' as u64,
        KEY_KP_PLUS => b'+' as u64,
        KEY_KP_FOUR => b'4' as u64,
        KEY_KP_FIVE => b'5' as u64,
        KEY_KP_SIX => b'6' as u64,
        KEY_KP_ONE => b'1' as u64,
        KEY_KP_TWO => b'2' as u64,
        KEY_KP_THREE => b'3' as u64,
        KEY_KP_ENTER => b'\r' as u64,
        KEY_KP_ZERO => b'0' as u64,
        KEY_KP_PERIOD => b'.' as u64,
        _ => raw,
    }
}

pub const fn is_bspace(raw: u64) -> bool {
    (raw & MASK_KEY) == BSPACE
}

pub fn decode_utf8_char(input: &[u8], index: usize) -> Option<(char, usize)> {
    let &lead = input.get(index)?;
    let (extra, mask, minimum): (usize, u8, u32) = match lead {
        0xc2..=0xdf => (1, 0x1f, 0x80),
        0xe0..=0xef => (2, 0x0f, 0x800),
        0xf0..=0xf4 => (3, 0x07, 0x1_0000),
        _ => return None,
    };
    let next = index.checked_add(1)?.checked_add(extra)?;
    let tail = input.get(index + 1..next)?;
    let mut point = u32::from(lead & mask);
    for &byte in tail {
        if !(0x80..=0xbf).contains(&byte) {
            return None;
        }
        point = (point << 6) | u32::from(byte - 0x80);
    }
    if point < minimum {
        return None;
    }
    let ch = char::from_u32(point)?;
    Some((ch, next))
}

pub fn cells_from_bytes(input: &[u8], limit: u32) -> Result<(Vec<Cell>, u32), PromptError> {
    let byte_len = u32::try_from(input.len()).unwrap_or(u32::MAX);
    if byte_len > limit {
        return Err(PromptError::LimitExceeded {
            kind: LimitKind::PromptBytes,
            value: byte_len,
            max: limit,
        });
    }
    let mut cells = Vec::with_capacity(input.len());
    let mut index = 0usize;
    while index < input.len() {
        if let Some((ch, next)) = decode_utf8_char(input, index) {
            cells.push(Cell::from_char(ch));
            index = next;
        } else {
            cells.push(Cell::from_byte(input[index], 1));
            index += 1;
        }
    }
    Ok((cells, byte_len))
}

pub fn cells_from_paste(input: &[u8], max_bytes: u32) -> Result<(Vec<Cell>, u32), PromptError> {
    let mut cells = Vec::new();
    let mut total_bytes = 0u32;
    let mut index = 0usize;
    while index < input.len() {
        if let Some((ch, next)) = decode_utf8_char(input, index) {
            let cell = Cell::from_char(ch);
            let next_bytes = total_bytes.saturating_add(u32::from(cell.len_bytes()));
            if next_bytes > max_bytes {
                return Err(PromptError::LimitExceeded {
                    kind: LimitKind::PromptBytes,
                    value: next_bytes,
                    max: max_bytes,
                });
            }
            total_bytes = next_bytes;
            cells.push(cell);
            index = next;
            continue;
        }
        let byte = input[index];
        if byte <= 31 || byte >= 127 {
            break;
        }
        let next_bytes = total_bytes.saturating_add(1);
        if next_bytes > max_bytes {
            return Err(PromptError::LimitExceeded {
                kind: LimitKind::PromptBytes,
                value: next_bytes,
                max: max_bytes,
            });
        }
        total_bytes = next_bytes;
        cells.push(Cell::from_byte(byte, 1));
        index += 1;
    }
    Ok((cells, total_bytes))
}
