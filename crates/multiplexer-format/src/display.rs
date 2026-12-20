use crate::syntax::seek;
use crate::types::{Lookup, OutsideReason};

const FORCED_WIDE_POINTS: &[u32] = &[
    0x261d, 0x26f9, 0x270a, 0x270b, 0x270c, 0x270d, 0x1_f385, 0x1_f3c2, 0x1_f3c3, 0x1_f3c4,
    0x1_f3c7, 0x1_f3ca, 0x1_f3cb, 0x1_f3cc, 0x1_f3fb, 0x1_f3fc, 0x1_f3fd, 0x1_f3fe, 0x1_f3ff,
    0x1_f442, 0x1_f443, 0x1_f446, 0x1_f447, 0x1_f448, 0x1_f449, 0x1_f44a, 0x1_f44b, 0x1_f44c,
    0x1_f44d, 0x1_f44e, 0x1_f44f, 0x1_f450, 0x1_f466, 0x1_f467, 0x1_f468, 0x1_f469, 0x1_f46b,
    0x1_f46c, 0x1_f46d, 0x1_f46e, 0x1_f470, 0x1_f471, 0x1_f472, 0x1_f473, 0x1_f474, 0x1_f475,
    0x1_f476, 0x1_f477, 0x1_f478, 0x1_f47c, 0x1_f481, 0x1_f482, 0x1_f483, 0x1_f485, 0x1_f486,
    0x1_f487, 0x1_f48f, 0x1_f491, 0x1_f4aa, 0x1_f574, 0x1_f575, 0x1_f57a, 0x1_f590, 0x1_f595,
    0x1_f596, 0x1_f645, 0x1_f646, 0x1_f647, 0x1_f64b, 0x1_f64c, 0x1_f64d, 0x1_f64e, 0x1_f64f,
    0x1_f6a3, 0x1_f6b4, 0x1_f6b5, 0x1_f6b6, 0x1_f6c0, 0x1_f6cc, 0x1_f90c, 0x1_f90f, 0x1_f918,
    0x1_f919, 0x1_f91a, 0x1_f91b, 0x1_f91c, 0x1_f91d, 0x1_f91e, 0x1_f91f, 0x1_f926, 0x1_f930,
    0x1_f931, 0x1_f932, 0x1_f933, 0x1_f934, 0x1_f935, 0x1_f936, 0x1_f937, 0x1_f938, 0x1_f939,
    0x1_f93d, 0x1_f93e, 0x1_f977, 0x1_f9b5, 0x1_f9b6, 0x1_f9b8, 0x1_f9b9, 0x1_f9bb, 0x1_f9cd,
    0x1_f9ce, 0x1_f9cf, 0x1_f9d1, 0x1_f9d2, 0x1_f9d3, 0x1_f9d4, 0x1_f9d5, 0x1_f9d6, 0x1_f9d7,
    0x1_f9d8, 0x1_f9d9, 0x1_f9da, 0x1_f9db, 0x1_f9dc, 0x1_f9dd, 0x1_fac3, 0x1_fac4, 0x1_fac5,
    0x1_faf0, 0x1_faf1, 0x1_faf2, 0x1_faf3, 0x1_faf4, 0x1_faf5, 0x1_faf6, 0x1_faf7, 0x1_faf8,
];

const _: () = {
    let mut i = 1usize;
    while i < FORCED_WIDE_POINTS.len() {
        assert!(FORCED_WIDE_POINTS[i - 1] < FORCED_WIDE_POINTS[i]);
        i += 1;
    }
};

pub(crate) const fn utf8_size(first: u8) -> usize {
    match first {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 0,
    }
}

pub(crate) fn utf8_point(input: &[u8]) -> Option<(u32, usize)> {
    let first = *input.first()?;
    let size = utf8_size(first);
    if size == 0 || input.len() < size {
        return None;
    }
    let mask = (1u8 << (7 - size)) - 1;
    let mut point = u32::from(first & mask);
    for &byte in &input[1..size] {
        if !(0x80..=0xbf).contains(&byte) {
            return None;
        }
        point = (point << 6) | u32::from(byte - 0x80);
    }
    let minimum = match size {
        2 => 0x80,
        3 => 0x800,
        _ => 0x1_0000,
    };
    if point < minimum || (0xd800..=0xdfff).contains(&point) {
        return None;
    }
    Some((point, size))
}

pub(crate) fn utf8_first(input: &[u8]) -> (usize, Option<u32>) {
    let first = input[0];
    if first < 128 {
        return (1, Some(u32::from(first)));
    }
    match utf8_point(input) {
        Some((point, size)) => (size, Some(point)),
        None => (1, None),
    }
}

pub(crate) fn point_width<L: Lookup>(lookup: &L, point: u32) -> Result<u32, OutsideReason> {
    if point < 128 {
        return Ok(1);
    }
    if let Some(width) = lookup.char_width_override(point) {
        return Ok(width);
    }
    if (0x80..=0x9f).contains(&point) {
        return Ok(0);
    }
    if (0x1_f1e6..=0x1_f1ff).contains(&point) {
        return Ok(1);
    }
    if FORCED_WIDE_POINTS.binary_search(&point).is_ok() {
        return Ok(2);
    }
    lookup.char_width(point).ok_or(OutsideReason::NonAsciiWidth)
}

pub(crate) fn unit_width<L: Lookup>(lookup: &L, point: Option<u32>) -> Result<u32, OutsideReason> {
    let Some(point) = point else {
        return Ok(0);
    };
    if point < 128 {
        return Ok(u32::from((32..127).contains(&point)));
    }
    point_width(lookup, point)
}

pub(crate) fn cstr_width<L: Lookup>(lookup: &L, input: &[u8]) -> Result<u32, OutsideReason> {
    let mut total = 0u32;
    let mut index = 0usize;
    while index < input.len() {
        let (len, point) = utf8_first(&input[index..]);
        let cells = unit_width(lookup, point)?;
        total = total.wrapping_add(cells);
        index += len;
    }
    Ok(total)
}

pub(crate) struct DrawPiece<'a> {
    pub(crate) cells: u32,
    pub(crate) hashes: u32,
    pub(crate) style: Option<&'a [u8]>,
    pub(crate) stop: bool,
    pub(crate) advance: usize,
}

impl DrawPiece<'_> {
    pub(crate) fn render(&self, first: u8, keep: u32, out: &mut Vec<u8>) {
        if keep > 0 {
            if self.hashes == 0 {
                out.push(first);
            } else {
                let count = if self.hashes == 1 {
                    1usize
                } else {
                    (keep as usize) * 2
                };
                out.resize(out.len() + count, b'#');
            }
        }
        if let Some(style) = self.style {
            out.extend_from_slice(b"#[");
            out.extend_from_slice(style);
            out.push(b']');
        }
    }
}

pub(crate) fn draw_piece(input: &[u8]) -> DrawPiece<'_> {
    let first = input[0];
    if first != b'#' {
        return DrawPiece {
            cells: u32::from((32..127).contains(&first)),
            hashes: 0,
            style: None,
            stop: false,
            advance: 1,
        };
    }
    let count = input.iter().take_while(|&&byte| byte == b'#').count();
    let count_u32 = u32::try_from(count).unwrap_or(u32::MAX);
    if input.get(count) == Some(&b'[') {
        if count.is_multiple_of(2) {
            return DrawPiece {
                cells: count_u32 / 2,
                hashes: count_u32,
                style: None,
                stop: false,
                advance: count,
            };
        }
        let style_slice = &input[count + 1..];
        match seek(b"]", 0, style_slice) {
            None => DrawPiece {
                cells: count_u32 / 2,
                hashes: count_u32,
                style: None,
                stop: true,
                advance: input.len(),
            },
            Some(pos) => DrawPiece {
                cells: count_u32 / 2,
                hashes: count_u32,
                style: Some(&style_slice[..pos]),
                stop: false,
                advance: count + 1 + pos + 1,
            },
        }
    } else {
        DrawPiece {
            cells: count_u32.div_ceil(2),
            hashes: count_u32,
            style: None,
            stop: false,
            advance: count,
        }
    }
}

pub(crate) fn display_width<L: Lookup>(lookup: &L, input: &[u8]) -> Result<u32, OutsideReason> {
    let mut width = 0u32;
    let mut index = 0usize;
    while index < input.len() {
        let first = input[index];
        if first >= 128 {
            let cells = match utf8_point(&input[index..]) {
                Some((point, _)) => point_width(lookup, point)?,
                None => 0,
            };
            width = width.wrapping_add(cells);
            let step = utf8_size(first).max(1);
            index = index.saturating_add(step).min(input.len());
        } else {
            let piece = draw_piece(&input[index..]);
            if piece.stop {
                return Ok(0);
            }
            width = width.wrapping_add(piece.cells);
            index += piece.advance;
        }
    }
    Ok(width)
}

fn trim_prefix<L: Lookup>(
    lookup: &L,
    mut remaining: u32,
    input: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), OutsideReason> {
    let mut index = 0usize;
    while remaining > 0 && index < input.len() {
        let first = input[index];
        if first >= 128 {
            let (len, point) = utf8_first(&input[index..]);
            let cells = unit_width(lookup, point)?;
            if point.is_some() && cells <= remaining {
                out.extend_from_slice(&input[index..index + len]);
            }
            remaining = remaining.saturating_sub(cells);
            index += len;
        } else {
            let piece = draw_piece(&input[index..]);
            piece.render(first, remaining.min(piece.cells), out);
            if piece.stop {
                return Ok(());
            }
            remaining = remaining.saturating_sub(piece.cells);
            index += piece.advance;
        }
    }
    Ok(())
}

fn trim_suffix<L: Lookup>(
    lookup: &L,
    mut skip_cells: u32,
    input: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), OutsideReason> {
    let mut index = 0usize;
    while index < input.len() {
        let first = input[index];
        if first >= 128 {
            let (len, point) = utf8_first(&input[index..]);
            let cells = unit_width(lookup, point)?;
            if point.is_some() && skip_cells == 0 {
                out.extend_from_slice(&input[index..index + len]);
            }
            skip_cells = skip_cells.saturating_sub(cells);
            index += len;
        } else {
            let piece = draw_piece(&input[index..]);
            piece.render(first, piece.cells.saturating_sub(skip_cells), out);
            if piece.stop {
                return Ok(());
            }
            skip_cells = skip_cells.saturating_sub(piece.cells);
            index += piece.advance;
        }
    }
    Ok(())
}

pub(crate) fn trim_into<L: Lookup>(
    lookup: &L,
    limit: i32,
    marker: &[u8],
    input: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), OutsideReason> {
    if limit == 0 {
        out.extend_from_slice(input);
        return Ok(());
    }
    let start = out.len();
    if limit > 0 {
        trim_prefix(lookup, limit.unsigned_abs(), input, out)?;
        if &out[start..] != input {
            out.extend_from_slice(marker);
        }
        return Ok(());
    }
    let width = display_width(lookup, input)?;
    let abs_limit = limit.unsigned_abs();
    if width <= abs_limit {
        out.extend_from_slice(input);
        return Ok(());
    }
    trim_suffix(lookup, width - abs_limit, input, out)?;
    if &out[start..] != input && !marker.is_empty() {
        out.splice(start..start, marker.iter().copied());
    }
    Ok(())
}

pub(crate) fn pad_into<L: Lookup>(
    lookup: &L,
    limit: i32,
    input: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), OutsideReason> {
    if limit == 0 {
        out.extend_from_slice(input);
        return Ok(());
    }
    let width = cstr_width(lookup, input)?;
    let pad_count = limit.unsigned_abs().saturating_sub(width) as usize;
    if limit > 0 {
        out.extend_from_slice(input);
        out.resize(out.len() + pad_count, b' ');
    } else {
        out.resize(out.len() + pad_count, b' ');
        out.extend_from_slice(input);
    }
    Ok(())
}
