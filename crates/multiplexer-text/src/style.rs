//! Validation of tmux style strings and attribute lists.
//!
//! tmux uses style strings in options such as `status-style` and inline
//! `#[...]` directives. Both validators inspect raw bytes without allocating.

use crate::colour::{Colour, parse_decimal_range, strip_prefix_ignore_case};

const TOKEN_LEN_MAX: usize = 255;
const UINT_MAX: i64 = 4_294_967_295;

const KEYWORDS: [&[u8]; 10] = [
    b"default",
    b"ignore",
    b"noignore",
    b"push-default",
    b"pop-default",
    b"set-default",
    b"nolist",
    b"norange",
    b"noalign",
    b"none",
];

const ATTRIBUTES: [&[u8]; 15] = [
    b"acs",
    b"bright",
    b"bold",
    b"dim",
    b"underscore",
    b"blink",
    b"reverse",
    b"hidden",
    b"italics",
    b"strikethrough",
    b"double-underscore",
    b"curly-underscore",
    b"dotted-underscore",
    b"dashed-underscore",
    b"overline",
];

const LIST_VALUES: [&[u8]; 4] = [b"on", b"focus", b"left-marker", b"right-marker"];

const ALIGN_VALUES: [&[u8]; 4] = [b"left", b"centre", b"right", b"absolute-centre"];

/// Return `true` if `input` is a valid tmux style string.
///
/// Splits `input` on `' '`, `','` and `'\n'`, skipping empty segments (so an
/// empty input is valid). Each token may be at most 255 bytes and must be one
/// of:
///
/// - keywords: `default`, `ignore`, `noignore`, `push-default`, `pop-default`,
///   `set-default`, `nolist`, `norange`, `noalign`, `none`;
/// - negations: `noattr`, `nolink`, or `no` followed by a valid attribute list
///   (matching tmux, the `no` prefix is case-insensitive while `attr` and
///   `link` must be lowercase);
/// - assignments: `fg=`, `bg=`, `us=`, `fill=` with a valid [`Colour`];
///   `list=` (`on`, `focus`, `left-marker`, `right-marker`); `align=` (`left`,
///   `centre`, `right`, `absolute-centre`); `range=` (`left`, `right`,
///   `control|0..=9`, `pane|%N`, `window|N`, `session|$N`, `user|<text>`, or
///   an unknown range kind whose optional `|` argument is non-empty); `dim=`
///   (`0..=100` or `0%..=100%`); `width=` (`0..=u32::MAX` or `0%..=100%`);
///   `pad=` (`0..=u32::MAX`); or `link=` with any value, including empty;
/// - bare attribute lists accepted by [`attributes_is_valid`].
///
/// [`Colour`]: crate::colour::Colour
///
/// ```
/// use multiplexer_text::style;
///
/// assert_eq!(style::is_valid(b""), true);
/// assert_eq!(style::is_valid(b"fg=red,bg=#112233,bold,noblink"), true);
/// assert_eq!(style::is_valid(b"NOattr,NOlink,link=,width=50%"), true);
/// assert_eq!(style::is_valid(b"noATTR"), false);
/// assert_eq!(style::is_valid(b"width=101%"), false);
/// ```
pub fn is_valid(input: &[u8]) -> bool {
    for token in input.split(|&byte| is_style_separator(byte)) {
        if token.is_empty() {
            continue;
        }
        if !token_is_valid(token) {
            return false;
        }
    }
    true
}

/// Return `true` if `input` is a valid tmux attribute list.
///
/// Unlike [`is_valid`], `input` must be non-empty and must not begin or end
/// with a separator (`' '`, `','`, `'|'`). Matches `default` or `none`, or one
/// or more case-insensitive attribute names separated by `' '`, `','` or
/// `'|'`: `acs`, `bright`, `bold`, `dim`, `underscore`, `blink`, `reverse`,
/// `hidden`, `italics`, `strikethrough`, `double-underscore`,
/// `curly-underscore`, `dotted-underscore`, `dashed-underscore` and
/// `overline`.
///
/// ```
/// use multiplexer_text::style;
///
/// assert_eq!(style::attributes_is_valid(b"bold|underscore"), true);
/// assert_eq!(style::attributes_is_valid(b"none"), true);
/// assert_eq!(style::attributes_is_valid(b""), false);
/// assert_eq!(style::attributes_is_valid(b",bold"), false);
/// ```
pub fn attributes_is_valid(input: &[u8]) -> bool {
    let Some((&first, _)) = input.split_first() else {
        return false;
    };
    let Some((&last, _)) = input.split_last() else {
        return false;
    };
    if is_attribute_separator(first) || is_attribute_separator(last) {
        return false;
    }
    if input.eq_ignore_ascii_case(b"default") || input.eq_ignore_ascii_case(b"none") {
        return true;
    }
    for word in input.split(|&byte| is_attribute_separator(byte)) {
        if word.is_empty() {
            continue;
        }
        if !matches_any_ignore_case(word, &ATTRIBUTES) {
            return false;
        }
    }
    true
}

fn is_style_separator(byte: u8) -> bool {
    matches!(byte, b' ' | b',' | b'\n')
}

fn is_attribute_separator(byte: u8) -> bool {
    matches!(byte, b' ' | b',' | b'|')
}

fn token_is_valid(token: &[u8]) -> bool {
    if token.len() > TOKEN_LEN_MAX {
        return false;
    }
    if matches_any_ignore_case(token, &KEYWORDS) {
        return true;
    }
    if let Some(arg) = strip_prefix_ignore_case(token, b"no") {
        if arg == b"attr" || arg == b"link" {
            return true;
        }
        return attributes_is_valid(arg);
    }
    let Some(eq_pos) = token.iter().position(|&byte| byte == b'=') else {
        return attributes_is_valid(token);
    };
    let key = &token[..eq_pos];
    let value = &token[eq_pos + 1..];
    assignment_is_valid(key, value)
}

fn assignment_is_valid(key: &[u8], value: &[u8]) -> bool {
    if key.eq_ignore_ascii_case(b"link") {
        return true;
    }
    if value.is_empty() {
        return false;
    }
    if key.eq_ignore_ascii_case(b"list") {
        return matches_any_ignore_case(value, &LIST_VALUES);
    }
    if key.eq_ignore_ascii_case(b"range") {
        return range_is_valid(value);
    }
    if key.eq_ignore_ascii_case(b"align") {
        return matches_any_ignore_case(value, &ALIGN_VALUES);
    }
    if key.eq_ignore_ascii_case(b"fill")
        || key.eq_ignore_ascii_case(b"fg")
        || key.eq_ignore_ascii_case(b"bg")
        || key.eq_ignore_ascii_case(b"us")
    {
        return Colour::parse(value).is_some();
    }
    if key.eq_ignore_ascii_case(b"dim") {
        return with_percent_is_valid(value, 100);
    }
    if key.eq_ignore_ascii_case(b"width") {
        return with_percent_is_valid(value, UINT_MAX);
    }
    if key.eq_ignore_ascii_case(b"pad") {
        return parse_decimal_range(value, 0, UINT_MAX).is_some();
    }
    false
}

fn with_percent_is_valid(value: &[u8], plain_max: i64) -> bool {
    if let Some(prefix) = value.strip_suffix(b"%") {
        parse_decimal_range(prefix, 0, 100).is_some()
    } else {
        parse_decimal_range(value, 0, plain_max).is_some()
    }
}

fn range_is_valid(value: &[u8]) -> bool {
    let (kind, arg) = match value.iter().position(|&byte| byte == b'|') {
        None => (value, None),
        Some(pos) => {
            let rest = &value[pos + 1..];
            if rest.is_empty() {
                return false;
            }
            (&value[..pos], Some(rest))
        }
    };
    if kind.eq_ignore_ascii_case(b"left") || kind.eq_ignore_ascii_case(b"right") {
        return arg.is_none();
    }
    if kind.eq_ignore_ascii_case(b"control") {
        return arg.is_some_and(|raw| parse_decimal_range(raw, 0, 9).is_some());
    }
    if kind.eq_ignore_ascii_case(b"pane") {
        return arg.is_some_and(|raw| {
            raw.strip_prefix(b"%")
                .is_some_and(|digits| parse_decimal_range(digits, 0, UINT_MAX).is_some())
        });
    }
    if kind.eq_ignore_ascii_case(b"window") {
        return arg.is_some_and(|raw| parse_decimal_range(raw, 0, UINT_MAX).is_some());
    }
    if kind.eq_ignore_ascii_case(b"session") {
        return arg.is_some_and(|raw| {
            raw.strip_prefix(b"$")
                .is_some_and(|digits| parse_decimal_range(digits, 0, UINT_MAX).is_some())
        });
    }
    if kind.eq_ignore_ascii_case(b"user") {
        return arg.is_some();
    }
    true
}

fn matches_any_ignore_case(value: &[u8], list: &[&[u8]]) -> bool {
    list.iter()
        .any(|candidate| value.eq_ignore_ascii_case(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_tmux_styles_and_quirks() {
        assert!(is_valid(b""));
        assert!(is_valid(b"fg=red,bg=#112233,bold,noblink,NOattr,NOlink"));
        assert!(!is_valid(b"noATTR"));
        assert!(!is_valid(b"noLINK"));
        assert!(is_valid(b"link="));
        assert!(is_valid(b"range=unknown|stuff"));
        assert!(!is_valid(b"range=left|1"));
        assert!(is_valid(b"range=pane|%0,range=session|$1,range=control|9"));
        assert!(!is_valid(b"range=control|10"));
        assert!(is_valid(b"width=50%,dim=100%,pad=2"));
        assert!(!is_valid(b"width=101%"));
        assert!(!is_valid(&[b'a'; 256]));
    }
}
