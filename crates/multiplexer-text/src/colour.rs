//! Parsing, encoding and formatting of tmux colours.
//!
//! tmux encodes a colour in a single `i32`:
//!
//! - `-1` ([`Colour::NONE`]): unset or invalid;
//! - `0..=7` and `90..=97`: the 16 basic ANSI colours (`black`..`white`,
//!   `brightblack`..`brightwhite`);
//! - `8` ([`Colour::DEFAULT`]) and `9` ([`Colour::TERMINAL`]): default and
//!   terminal colours;
//! - [`FLAG_256`] `| 0..=255`: 256-colour palette index
//!   (`colour0`..`colour255`);
//! - [`FLAG_RGB`] `| 0xRRGGBB`: 24-bit RGB colour (`#rrggbb`, X11 names,
//!   `grey0`..`grey100`);
//! - [`FLAG_THEME`] `| 0..=9`: one of tmux's ten theme colour slots
//!   (`themeblack`..`thememagenta`).

mod table;

use table::NAMED_COLOURS;

use crate::push_display;

/// Bit marking a 256-colour palette index (`0..=255`) in the low byte.
pub const FLAG_256: u32 = 0x0100_0000;
/// Bit marking a 24-bit `0xRRGGBB` value in the low 24 bits.
pub const FLAG_RGB: u32 = 0x0200_0000;
/// Bit marking one of tmux's ten theme slots (`0..=9`) in the low byte.
pub const FLAG_THEME: u32 = 0x0400_0000;

const THEME_NAMES: [&[u8]; 10] = [
    b"themeblack",
    b"themewhite",
    b"themelightgrey",
    b"themedarkgrey",
    b"themegreen",
    b"themeyellow",
    b"themered",
    b"themeblue",
    b"themecyan",
    b"thememagenta",
];

const PLAIN_NAMES: [(&[u8], i32); 18] = [
    (b"black", 0),
    (b"red", 1),
    (b"green", 2),
    (b"yellow", 3),
    (b"blue", 4),
    (b"magenta", 5),
    (b"cyan", 6),
    (b"white", 7),
    (b"default", 8),
    (b"terminal", 9),
    (b"brightblack", 90),
    (b"brightred", 91),
    (b"brightgreen", 92),
    (b"brightyellow", 93),
    (b"brightblue", 94),
    (b"brightmagenta", 95),
    (b"brightcyan", 96),
    (b"brightwhite", 97),
];

#[rustfmt::skip]
const GRAY_CHANNELS: [u8; 101] = [
    0, 3, 5, 8, 10, 13, 15, 18, 20, 23, 26, 28, 31, 33, 36, 38, 41, 43, 46, 48,
    51, 54, 56, 59, 61, 64, 66, 69, 71, 74, 77, 79, 82, 84, 87, 89, 92, 94, 97, 99,
    102, 105, 107, 110, 112, 115, 117, 120, 122, 125, 127, 130, 133, 135, 138, 140, 143, 145, 148, 150,
    153, 156, 158, 161, 163, 166, 168, 171, 173, 176, 179, 181, 184, 186, 189, 191, 194, 196, 199, 201,
    204, 207, 209, 212, 214, 217, 219, 222, 224, 227, 229, 232, 235, 237, 240, 242, 245, 247, 250, 252,
    255,
];

const _: () = assert!(NAMED_COLOURS.len() == 578);

/// A tmux colour in its raw `i32` representation.
///
/// [`Colour::parse`] accepts case-insensitive ASCII forms: `#rrggbb`,
/// `colour0`..`colour255` (or `color0`..`color255`), `default`, `terminal`,
/// the 10 `theme*` slots, the 16 basic ANSI names (`black`..`brightwhite`) and
/// their numbers (`0`..`7` and `90`..`97`), `grey`/`gray` (`#bebebe`),
/// `grey0`..`grey100` (`gray0`..`gray100`), and 578 X11 colour names.
///
/// ```
/// use multiplexer_text::colour::{Colour, FLAG_256, FLAG_RGB};
///
/// let indexed = Colour::parse(b"colour42").unwrap();
/// assert_eq!(indexed.raw(), (FLAG_256 | 42) as i32);
/// assert_eq!(indexed.to_bytes(), b"colour42");
///
/// let rgb = Colour::parse(b"AliceBlue").unwrap();
/// assert_eq!(rgb.raw(), (FLAG_RGB | 0xf0_f8ff) as i32);
/// assert_eq!(rgb.to_bytes(), b"#f0f8ff");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Colour(i32);

impl Colour {
    /// Sentinel for no colour (`-1`), formatted as `none`.
    pub const NONE: Self = Self(-1);
    /// The `default` colour (`8`).
    pub const DEFAULT: Self = Self(8);
    /// The `terminal` colour (`9`).
    pub const TERMINAL: Self = Self(9);

    /// Wraps a raw tmux colour value without validating it.
    pub const fn from_raw(raw: i32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> i32 {
        self.0
    }

    /// Parses a tmux colour name or value, returning `None` if invalid.
    ///
    /// Matching is ASCII case-insensitive and never allocates. `none` is not
    /// accepted, and bare `8` or `9` are rejected (use `default` or
    /// `terminal`). Numeric suffixes on `colour`/`color` and `grey`/`gray`
    /// allow leading ASCII whitespace and an optional `+` sign, matching
    /// tmux's `strtonum`.
    ///
    /// ```
    /// use multiplexer_text::colour::Colour;
    ///
    /// assert_eq!(
    ///     Colour::parse(b"1").map(Colour::to_bytes),
    ///     Some(b"red".to_vec()),
    /// );
    /// assert_eq!(Colour::parse(b"8"), None);
    /// assert_eq!(Colour::parse(b"none"), None);
    /// assert_eq!(
    ///     Colour::parse(b"colour +05").map(Colour::to_bytes),
    ///     Some(b"colour5".to_vec()),
    /// );
    /// ```
    pub fn parse(input: &[u8]) -> Option<Self> {
        match parse_builtin(input) {
            BuiltinParse::Matched(colour) => Some(colour),
            BuiltinParse::Invalid => None,
            BuiltinParse::Fallthrough => parse_by_name(input),
        }
    }

    /// Returns `true` if `input` is empty or a valid tmux colour.
    ///
    /// tmux colour options accept an empty string to mean unset. Does not
    /// allocate.
    pub fn is_valid_option(input: &[u8]) -> bool {
        input.is_empty() || Self::parse(input).is_some()
    }

    /// Appends the tmux name of this colour to `output`.
    ///
    /// Does not clear `output`, and allocates only if `output` needs capacity.
    /// RGB colours format as lowercase `#rrggbb`, 256-colour values as
    /// `colour<n>`, [`Colour::NONE`] as `none`, and unrecognized raw values as
    /// `invalid`.
    ///
    /// ```
    /// use multiplexer_text::colour::Colour;
    ///
    /// let mut out = Vec::new();
    /// Colour::parse(b"ThemeRed").unwrap().write_into(&mut out);
    /// assert_eq!(out, b"themered");
    ///
    /// out.clear();
    /// Colour::from_raw(999).write_into(&mut out);
    /// assert_eq!(out, b"invalid");
    /// ```
    pub fn write_into(self, output: &mut Vec<u8>) {
        if self.0 == -1 {
            output.extend_from_slice(b"none");
            return;
        }
        let bits = u32::from_ne_bytes(self.0.to_ne_bytes());
        if (bits & FLAG_THEME) != 0 {
            let index = (bits & 0xff) as usize;
            let name = THEME_NAMES.get(index).copied().unwrap_or(b"invalid");
            output.extend_from_slice(name);
            return;
        }
        if (bits & FLAG_RGB) != 0 {
            write_rgb_into(bits & 0x00ff_ffff, output);
            return;
        }
        if (bits & FLAG_256) != 0 {
            let index = bits & 0xff;
            push_display(output, format_args!("colour{index}"));
            return;
        }
        for &(name, value) in &PLAIN_NAMES {
            if self.0 == value {
                output.extend_from_slice(name);
                return;
            }
        }
        output.extend_from_slice(b"invalid");
    }

    /// Returns the tmux name of this colour as a newly allocated `Vec<u8>`.
    ///
    /// Shorthand for [`Colour::write_into`] on an empty vector.
    pub fn to_bytes(self) -> Vec<u8> {
        let mut output = Vec::new();
        self.write_into(&mut output);
        output
    }
}

enum BuiltinParse {
    Matched(Colour),
    Invalid,
    Fallthrough,
}

fn parse_builtin(input: &[u8]) -> BuiltinParse {
    if input.len() == 7 && input[0] == b'#' {
        return match parse_hex_rgb(&input[1..]) {
            Some(colour) => BuiltinParse::Matched(colour),
            None => BuiltinParse::Invalid,
        };
    }
    if let Some(suffix) = strip_prefix_ignore_case(input, b"colour")
        .or_else(|| strip_prefix_ignore_case(input, b"color"))
    {
        let parsed = parse_decimal_range(suffix, 0, 255).and_then(|value| {
            let index = u32::try_from(value).ok()?;
            i32::try_from(FLAG_256 | index).ok().map(Colour)
        });
        return match parsed {
            Some(colour) => BuiltinParse::Matched(colour),
            None => BuiltinParse::Invalid,
        };
    }
    match parse_basic(input) {
        Some(colour) => BuiltinParse::Matched(colour),
        None => BuiltinParse::Fallthrough,
    }
}

fn parse_hex_rgb(digits: &[u8]) -> Option<Colour> {
    let mut rgb: u32 = 0;
    for &byte in digits {
        let nibble = hex_digit(byte)?;
        rgb = (rgb << 4) | u32::from(nibble);
    }
    i32::try_from(FLAG_RGB | rgb).ok().map(Colour)
}

fn parse_basic(input: &[u8]) -> Option<Colour> {
    for (index, &name) in THEME_NAMES.iter().enumerate() {
        if input.eq_ignore_ascii_case(name) {
            let index_u32 = u32::try_from(index).ok()?;
            return i32::try_from(FLAG_THEME | index_u32).ok().map(Colour);
        }
    }
    for &(name, value) in &PLAIN_NAMES {
        if input.eq_ignore_ascii_case(name) {
            return Some(Colour(value));
        }
        if value != 8 && value != 9 && matches_plain_number(input, value) {
            return Some(Colour(value));
        }
    }
    None
}

fn matches_plain_number(input: &[u8], value: i32) -> bool {
    match (input, value) {
        ([d], 0..=7) => i32::from(d.wrapping_sub(b'0')) == value,
        ([b'9', d], 90..=97) => 90 + i32::from(d.wrapping_sub(b'0')) == value,
        _ => false,
    }
}

fn parse_by_name(input: &[u8]) -> Option<Colour> {
    if let Some(suffix) = strip_prefix_ignore_case(input, b"grey")
        .or_else(|| strip_prefix_ignore_case(input, b"gray"))
    {
        if suffix.is_empty() {
            return i32::try_from(FLAG_RGB | 0xbe_bebe).ok().map(Colour);
        }
        let level = parse_decimal_range(suffix, 0, 100)?;
        let index = usize::try_from(level).ok()?;
        let channel = u32::from(*GRAY_CHANNELS.get(index)?);
        let rgb = (channel << 16) | (channel << 8) | channel;
        return i32::try_from(FLAG_RGB | rgb).ok().map(Colour);
    }
    for entry in NAMED_COLOURS {
        if input.eq_ignore_ascii_case(entry.name) {
            return i32::try_from(FLAG_RGB | entry.rgb).ok().map(Colour);
        }
    }
    None
}

fn write_rgb_into(rgb: u32, output: &mut Vec<u8>) {
    output.push(b'#');
    for shift in [20u32, 16, 12, 8, 4, 0] {
        let nibble = u8::try_from((rgb >> shift) & 0x0f).expect("nibble fits in u8");
        let digit = if nibble < 10 {
            b'0' + nibble
        } else {
            b'a' + (nibble - 10)
        };
        output.push(digit);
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

pub(crate) fn strip_prefix_ignore_case<'a>(input: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let head = input.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&input[prefix.len()..])
    } else {
        None
    }
}

pub(crate) fn parse_decimal_range(input: &[u8], min: i64, max: i64) -> Option<i64> {
    if min > max {
        return None;
    }
    let trimmed = trim_leading_space(input);
    let (negative, digits) = match trimmed.first() {
        Some(&b'-') => (true, &trimmed[1..]),
        Some(&b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut magnitude: u128 = 0;
    for &byte in digits {
        magnitude = magnitude
            .saturating_mul(10)
            .saturating_add(u128::from(byte - b'0'));
    }
    let clamped = magnitude.min(i128::MAX.unsigned_abs());
    let signed = i128::try_from(clamped).expect("clamped magnitude fits in i128");
    let value = if negative { -signed } else { signed };
    if value < i128::from(min) || value > i128::from(max) {
        return None;
    }
    i64::try_from(value).ok()
}

fn trim_leading_space(mut input: &[u8]) -> &[u8] {
    while let Some(&byte) = input.first() {
        if matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
            input = &input[1..];
        } else {
            break;
        }
    }
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints_tmux_colours() {
        assert_eq!(Colour::parse(b"red").unwrap().to_bytes(), b"red");
        assert_eq!(Colour::parse(b"1").unwrap().to_bytes(), b"red");
        assert_eq!(Colour::parse(b"8"), None);
        assert_eq!(Colour::parse(b"default").unwrap().to_bytes(), b"default");
        assert_eq!(Colour::parse(b"terminal").unwrap().to_bytes(), b"terminal");
        assert_eq!(Colour::parse(b"colour +05").unwrap().to_bytes(), b"colour5");
        assert_eq!(Colour::parse(b"color256"), None);
        assert_eq!(Colour::parse(b"#AbCdEf").unwrap().to_bytes(), b"#abcdef");
        assert_eq!(Colour::parse(b"gray50").unwrap().to_bytes(), b"#7f7f7f");
        assert_eq!(Colour::parse(b"grey").unwrap().to_bytes(), b"#bebebe");
        assert_eq!(Colour::parse(b"AliceBlue").unwrap().to_bytes(), b"#f0f8ff");
        assert_eq!(Colour::parse(b"ThemeRed").unwrap().to_bytes(), b"themered");
        assert_eq!(Colour::NONE.to_bytes(), b"none");
    }
}
