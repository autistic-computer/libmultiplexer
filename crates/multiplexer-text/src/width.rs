//! Terminal cell display widths for code points and byte strings.
//!
//! Uses tmux's width rules and built-in table without locale lookups or
//! allocations.

use std::cmp::Ordering;

use crate::width_table::WIDTH_RANGES;

const _: () = {
    assert!(!WIDTH_RANGES.is_empty());
    let mut index = 0usize;
    while index < WIDTH_RANGES.len() {
        let entry = WIDTH_RANGES[index];
        assert!(entry.first >= 0x80);
        assert!(entry.first <= entry.last);
        assert!(entry.width == 0 || entry.width == 2);
        if index > 0 {
            assert!(WIDTH_RANGES[index - 1].last < entry.first);
        }
        index += 1;
    }
};

/// Return the terminal cell width (`0`, `1` or `2`) of `point`.
///
/// Every value below `0x80` returns `1`, ASCII control codes included (unlike
/// [`bytes`], which counts ASCII controls as `0`). C1 controls
/// (`0x80..=0x9f`) and zero-width marks return `0`, wide East Asian characters
/// and wide emoji return `2` (following tmux's built-in table, where
/// regional indicators `U+1F1E6..=U+1F1FF` have width `1`), and all other
/// values return `1`. Does not allocate.
///
/// ```
/// use multiplexer_text::width;
///
/// assert_eq!(width::code_point(u32::from('A')), 1);
/// assert_eq!(width::code_point(0x0000), 1);
/// assert_eq!(width::code_point(0x0080), 0);
/// assert_eq!(width::code_point(0x0300), 0);
/// assert_eq!(width::code_point(u32::from('界')), 2);
/// assert_eq!(width::code_point(0x1_f1e6), 1);
/// ```
pub fn code_point(point: u32) -> u32 {
    if point < 0x80 {
        return 1;
    }
    let result = WIDTH_RANGES.binary_search_by(|range| {
        if point < range.first {
            Ordering::Greater
        } else if point > range.last {
            Ordering::Less
        } else {
            Ordering::Equal
        }
    });
    match result {
        Ok(index) => u32::from(WIDTH_RANGES[index].width),
        Err(_) => 1,
    }
}

/// Return the terminal cell width of `input`, matching tmux's `utf8_cstrwidth`.
///
/// Printable ASCII (`0x20..=0x7e`) adds `1`; ASCII control bytes
/// (`0x00..=0x1f` and `0x7f`) add `0`. Valid 2- to 4-byte UTF-8 sequences are
/// measured with [`code_point`]. Invalid or truncated UTF-8 bytes add `0` and
/// advance by one byte, so a valid character right after a stray byte is still
/// counted. Wraps modulo `2^32` on overflow and never allocates.
///
/// ```
/// use multiplexer_text::width;
///
/// assert_eq!(width::bytes("A界éZ".as_bytes()), 5);
/// assert_eq!(width::bytes("e\u{0301}".as_bytes()), 1);
/// assert_eq!(width::bytes(&[0x01, 0x7f]), 0);
/// assert_eq!(width::bytes(&[0xc2, b'A']), 1);
/// ```
pub fn bytes(input: &[u8]) -> u32 {
    let mut total = 0u32;
    let mut index = 0usize;
    while index < input.len() {
        let lead = input[index];
        if lead < 0x80 {
            if (0x20..=0x7e).contains(&lead) {
                total = total.wrapping_add(1);
            }
            index += 1;
        } else if let Some((point, next_index)) = decode_tmux_utf8(input, index) {
            total = total.wrapping_add(code_point(point));
            index = next_index;
        } else {
            index += 1;
        }
    }
    total
}

fn decode_tmux_utf8(input: &[u8], index: usize) -> Option<(u32, usize)> {
    let lead = *input.get(index)?;
    let (extra, mask, minimum): (usize, u8, u32) = match lead {
        0xc2..=0xdf => (1, 0x1f, 0x80),
        0xe0..=0xef => (2, 0x0f, 0x800),
        0xf0..=0xf4 => (3, 0x07, 0x1_0000),
        _ => return None,
    };
    let next_index = index.checked_add(1)?.checked_add(extra)?;
    let tail = input.get(index + 1..next_index)?;
    let mut point = u32::from(lead & mask);
    for &byte in tail {
        if !(0x80..=0xbf).contains(&byte) {
            return None;
        }
        point = (point << 6) | u32::from(byte - 0x80);
    }
    if point < minimum || (0xd800..=0xdfff).contains(&point) {
        return None;
    }
    Some((point, next_index))
}
