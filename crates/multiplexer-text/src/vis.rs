//! Escaping and quoting of byte strings for printing tmux commands.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    Bare,
    Single,
    Double,
}

fn quote_style(input: &[u8]) -> Quote {
    if input.iter().any(|byte| b" #';${}%".contains(byte)) {
        Quote::Double
    } else if input.contains(&b'"') {
        Quote::Single
    } else {
        Quote::Bare
    }
}

/// Escape and quote `input` as a tmux command argument, appending to `output`.
///
/// Matches tmux's `args_escape` and does not clear `output`:
///
/// - an empty slice writes `''`;
/// - a single byte other than `' '` that needs quoting or is `'~'` writes
///   `\<byte>` with no quotes;
/// - any slice containing `' '`, `'#'`, `'\''`, `';'`, `'$'`, `'{'`, `'}'` or
///   `'%'` is double-quoted (`"..."`), escaping `"` as `\"` and `$` as `\$`
///   when followed by an ASCII letter, `'_'` or `'{'`;
/// - else any slice containing `'"'` is single-quoted (`'...'`);
/// - otherwise it is written bare, and a leading `'~'` in bare or
///   double-quoted form is prefixed with `\`.
///
/// Valid 2- to 4-byte UTF-8 sequences and printable ASCII pass through (with
/// `\` doubled to `\\`), control bytes `0x07`..=`0x0d` become `\a`, `\b`,
/// `\t`, `\n`, `\v`, `\f` and `\r`, and all other bytes (including invalid
/// UTF-8) become three-digit octal `\ooo`.
///
/// Reuse `output` across calls to avoid repeated allocations.
///
/// ```
/// use multiplexer_text::vis;
///
/// let mut out = Vec::new();
/// vis::escape_into(b"", &mut out);
/// assert_eq!(out, b"''");
///
/// out.clear();
/// vis::escape_into(b"$HOME", &mut out);
/// assert_eq!(out, b"\"\\$HOME\"");
///
/// out.clear();
/// vis::escape_into(b"a\"b", &mut out);
/// assert_eq!(out, b"'a\"b'");
///
/// out.clear();
/// vis::escape_into(b"left\t\xff", &mut out);
/// assert_eq!(out, b"left\\t\\377");
/// ```
pub fn escape_into(input: &[u8], output: &mut Vec<u8>) {
    let Some((&first, rest)) = input.split_first() else {
        output.extend_from_slice(b"''");
        return;
    };
    let quote = quote_style(input);
    if rest.is_empty() && first != b' ' && (quote != Quote::Bare || first == b'~') {
        output.push(b'\\');
        output.push(first);
        return;
    }
    output.reserve(input.len());
    match quote {
        Quote::Single => {
            output.push(b'\'');
            vis_into(Quote::Single, input, output);
            output.push(b'\'');
        }
        Quote::Double => {
            output.push(b'"');
            if first == b'~' {
                output.push(b'\\');
            }
            vis_into(Quote::Double, input, output);
            output.push(b'"');
        }
        Quote::Bare => {
            if first == b'~' {
                output.push(b'\\');
            }
            vis_into(Quote::Bare, input, output);
        }
    }
}

fn vis_into(quote: Quote, input: &[u8], output: &mut Vec<u8>) {
    let mut index = 0usize;
    while index < input.len() {
        let remaining = &input[index..];
        if let Some(len) = utf8_sequence_len(remaining) {
            output.extend_from_slice(&remaining[..len]);
            index += len;
        } else {
            let next = remaining.get(1).copied();
            vis_byte_into(quote, remaining[0], next, output);
            index += 1;
        }
    }
}

fn utf8_sequence_len(bytes: &[u8]) -> Option<usize> {
    match bytes {
        [a, b, ..] if utf8_two(*a, *b) => Some(2),
        [a, b, c, ..] if utf8_three(*a, *b, *c) => Some(3),
        [a, b, c, d, ..] if utf8_four(*a, *b, *c, *d) => Some(4),
        _ => None,
    }
}

fn is_continuation(byte: u8) -> bool {
    (0x80..=0xbf).contains(&byte)
}

fn utf8_two(a: u8, b: u8) -> bool {
    (0xc2..=0xdf).contains(&a) && is_continuation(b)
}

fn utf8_three(a: u8, b: u8, c: u8) -> bool {
    (0xe0..=0xef).contains(&a)
        && is_continuation(b)
        && is_continuation(c)
        && (a != 0xe0 || b >= 0xa0)
        && (a != 0xed || b < 0xa0)
}

fn utf8_four(a: u8, b: u8, c: u8, d: u8) -> bool {
    (0xf0..=0xf4).contains(&a)
        && is_continuation(b)
        && is_continuation(c)
        && is_continuation(d)
        && (a != 0xf0 || b >= 0x90)
}

fn vis_byte_into(quote: Quote, byte: u8, next: Option<u8>, output: &mut Vec<u8>) {
    if quote == Quote::Single {
        assert_ne!(byte, b'\'');
    }
    if quote == Quote::Double
        && byte == b'$'
        && next.is_some_and(|b| b.is_ascii_alphabetic() || b == b'_' || b == b'{')
    {
        output.extend_from_slice(b"\\$");
        return;
    }
    if (b' '..=b'~').contains(&byte) {
        if byte == b'\\' || (quote == Quote::Double && byte == b'"') {
            output.push(b'\\');
        }
        output.push(byte);
        return;
    }
    match byte {
        7 => output.extend_from_slice(b"\\a"),
        8 => output.extend_from_slice(b"\\b"),
        9 => output.extend_from_slice(b"\\t"),
        10 => output.extend_from_slice(b"\\n"),
        11 => output.extend_from_slice(b"\\v"),
        12 => output.extend_from_slice(b"\\f"),
        13 => output.extend_from_slice(b"\\r"),
        other => {
            output.extend_from_slice(&[
                b'\\',
                b'0' + (other >> 6),
                b'0' + ((other >> 3) & 7),
                b'0' + (other & 7),
            ]);
        }
    }
}
