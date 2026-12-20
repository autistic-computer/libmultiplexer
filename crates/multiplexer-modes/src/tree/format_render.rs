use multiplexer_text::{style, width};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cell {
    Space,
    Glyph(Vec<u8>),
    WideLead(Vec<u8>),
    WidePad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextAlign {
    Left,
    Centre,
    Right,
    AbsoluteCentre,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StyleState {
    acs: bool,
    ignore: bool,
    align: TextAlign,
}

impl StyleState {
    const fn default_state() -> Self {
        Self {
            acs: false,
            ignore: false,
            align: TextAlign::Left,
        }
    }
}

pub(crate) fn format_width(input: &[u8]) -> u32 {
    let mut total = 0u32;
    let mut index = 0usize;
    while index < input.len() {
        let byte = input[index];
        if byte == b'#' {
            let (_, leading_width, end) = leading_hashes(input, index);
            total = total.saturating_add(leading_width);
            index = end;
            if input.get(index) == Some(&b'#') {
                let Some(close) = format_skip(input, index + 2, b']') else {
                    return 0;
                };
                index = close + 1;
            }
        } else if byte >= 0x80 {
            if let Some((point, next)) = decode_utf8(input, index) {
                total = total.saturating_add(width::code_point(point));
                index = next;
            } else {
                index += 1;
            }
        } else {
            if (0x20..=0x7e).contains(&byte) {
                total = total.saturating_add(1);
            }
            index += 1;
        }
    }
    total
}

pub(crate) fn draw_into_row(row: &mut [Cell], start_col: u32, available: u32, input: &[u8]) {
    if available == 0 || start_col as usize >= row.len() {
        return;
    }
    let avail = (available as usize).min(row.len().saturating_sub(start_col as usize));
    if avail == 0 {
        return;
    }
    let mut left = Vec::new();
    let mut centre = Vec::new();
    let mut right = Vec::new();
    let mut abs_centre = Vec::new();
    if !collect_aligned(input, &mut left, &mut centre, &mut right, &mut abs_centre) {
        return;
    }
    let mut w_left = left.len();
    let mut w_centre = centre.len();
    let mut w_right = right.len();
    while w_left + w_centre + w_right > avail {
        if w_centre > 0 {
            w_centre -= 1;
        } else if w_right > 0 {
            w_right -= 1;
        } else {
            w_left -= 1;
        }
    }
    let base = start_col as usize;
    copy_cells(row, base, &left, 0, w_left);
    copy_cells(
        row,
        base + avail - w_right,
        &right,
        right.len() - w_right,
        w_right,
    );
    let mid_space = (avail - w_right).saturating_sub(w_left);
    let centre_dst = base + w_left + mid_space.div_euclid(2) - w_centre.div_euclid(2);
    let centre_src = centre.len().div_euclid(2) - w_centre.div_euclid(2);
    copy_cells(row, centre_dst, &centre, centre_src, w_centre);
    let w_abs = abs_centre.len().min(avail);
    let abs_dst = base + (avail - w_abs).div_euclid(2);
    copy_cells(row, abs_dst, &abs_centre, 0, w_abs);
}

pub(crate) fn render_trimmed_text(input: &[u8], available: u32) -> Vec<u8> {
    if available == 0 {
        return Vec::new();
    }
    let mut cells = vec![Cell::Space; available as usize];
    draw_into_row(&mut cells, 0, available, input);
    cells_to_trimmed_bytes(&cells)
}

pub(crate) fn cells_to_trimmed_bytes(cells: &[Cell]) -> Vec<u8> {
    let mut end = cells.len();
    while end > 0 {
        match &cells[end - 1] {
            Cell::Space => end -= 1,
            Cell::Glyph(bytes) if bytes == b" " => end -= 1,
            Cell::Glyph(_) | Cell::WideLead(_) | Cell::WidePad => break,
        }
    }
    let mut out = Vec::with_capacity(end);
    for cell in &cells[..end] {
        match cell {
            Cell::Space => out.push(b' '),
            Cell::Glyph(bytes) | Cell::WideLead(bytes) => out.extend_from_slice(bytes),
            Cell::WidePad => {}
        }
    }
    out
}

fn collect_aligned(
    input: &[u8],
    left: &mut Vec<Cell>,
    centre: &mut Vec<Cell>,
    right: &mut Vec<Cell>,
    abs_centre: &mut Vec<Cell>,
) -> bool {
    let mut sy = StyleState::default_state();
    let mut index = 0usize;
    while index < input.len() {
        let target = match sy.align {
            TextAlign::Left => &mut *left,
            TextAlign::Centre => &mut *centre,
            TextAlign::Right => &mut *right,
            TextAlign::AbsoluteCentre => &mut *abs_centre,
        };
        if input[index] == b'#'
            && let Some(&next) = input.get(index + 1)
            && next != b'['
        {
            index = handle_hash_run(input, index, sy, target);
            continue;
        }
        if input[index] == b'#' && input.get(index + 1) == Some(&b'[') && !sy.ignore {
            let Some(close) = format_skip(input, index + 2, b']') else {
                return false;
            };
            apply_style(&input[index + 2..close], &mut sy);
            index = close + 1;
            continue;
        }
        index = push_char(input, index, sy.acs, target);
    }
    true
}

fn handle_hash_run(input: &[u8], start: usize, sy: StyleState, target: &mut Vec<Cell>) -> usize {
    let mut count = 1usize;
    while input.get(start + count) == Some(&b'#') {
        count += 1;
    }
    let even = count.is_multiple_of(2);
    if input.get(start + count) != Some(&b'[') {
        let emit = if even {
            count.div_euclid(2)
        } else {
            count.div_euclid(2) + 1
        };
        push_repeated_ascii(target, b'#', emit, sy.acs);
        return start + count;
    }
    let next = if even {
        start + count + 1
    } else {
        start + count - 1
    };
    if sy.ignore {
        return next;
    }
    push_repeated_ascii(target, b'#', count.div_euclid(2), sy.acs);
    if even {
        push_ascii_cell(target, b'[', sy.acs);
    }
    next
}

fn push_char(input: &[u8], index: usize, acs: bool, target: &mut Vec<Cell>) -> usize {
    let byte = input[index];
    if byte >= 0x80 {
        if let Some((point, next)) = decode_utf8(input, index) {
            let glyph = &input[index..next];
            match width::code_point(point) {
                0 => append_combining(target, glyph),
                2 => {
                    target.push(Cell::WideLead(glyph.to_vec()));
                    target.push(Cell::WidePad);
                }
                _ => target.push(Cell::Glyph(glyph.to_vec())),
            }
            return next;
        }
        return index + 1;
    }
    if (0x20..=0x7e).contains(&byte) {
        push_ascii_cell(target, byte, acs);
    }
    index + 1
}

fn push_repeated_ascii(target: &mut Vec<Cell>, byte: u8, count: usize, acs: bool) {
    for _ in 0..count {
        push_ascii_cell(target, byte, acs);
    }
}

fn push_ascii_cell(target: &mut Vec<Cell>, byte: u8, acs: bool) {
    if acs && let Some(mapped) = acs_utf8(byte) {
        target.push(Cell::Glyph(mapped.to_vec()));
        return;
    }
    if byte == b' ' {
        target.push(Cell::Space);
    } else {
        target.push(Cell::Glyph(vec![byte]));
    }
}

fn append_combining(target: &mut [Cell], bytes: &[u8]) {
    let mut pos = target.len();
    while pos > 0 {
        pos -= 1;
        match &mut target[pos] {
            Cell::WidePad => {}
            Cell::Glyph(existing) | Cell::WideLead(existing) => {
                existing.extend_from_slice(bytes);
                return;
            }
            Cell::Space => {
                let mut combined = Vec::with_capacity(1 + bytes.len());
                combined.push(b' ');
                combined.extend_from_slice(bytes);
                target[pos] = Cell::Glyph(combined);
                return;
            }
        }
    }
}

fn copy_cells(dst: &mut [Cell], dst_start: usize, src: &[Cell], src_start: usize, count: usize) {
    if count == 0 {
        return;
    }
    for offset in 0..count {
        let Some(dst_slot) = dst.get_mut(dst_start + offset) else {
            break;
        };
        let Some(cell) = src.get(src_start + offset) else {
            break;
        };
        let clipped = (offset == 0 && matches!(cell, Cell::WidePad))
            || (offset + 1 == count && matches!(cell, Cell::WideLead(_)));
        if clipped {
            *dst_slot = Cell::Space;
        } else {
            *dst_slot = cell.clone();
        }
    }
}

fn apply_style(spec: &[u8], sy: &mut StyleState) {
    if !style::is_valid(spec) {
        return;
    }
    let mut next = *sy;
    for token in spec.split(|&byte| matches!(byte, b' ' | b',' | b'\n')) {
        if token.is_empty() {
            continue;
        }
        apply_style_token(token, &mut next);
    }
    *sy = next;
}

fn apply_style_token(token: &[u8], sy: &mut StyleState) {
    if token.eq_ignore_ascii_case(b"default") || token.eq_ignore_ascii_case(b"none") {
        sy.acs = false;
    } else if token.eq_ignore_ascii_case(b"ignore") {
        sy.ignore = true;
    } else if token.eq_ignore_ascii_case(b"noignore") {
        sy.ignore = false;
    } else if token.eq_ignore_ascii_case(b"noalign") {
        sy.align = TextAlign::Left;
    } else if token.eq_ignore_ascii_case(b"acs") {
        sy.acs = true;
    } else if token.eq_ignore_ascii_case(b"noacs") || token.eq_ignore_ascii_case(b"noattr") {
        sy.acs = false;
    } else if let Some(rest) = strip_prefix_icase(token, b"align=") {
        if rest.eq_ignore_ascii_case(b"left") {
            sy.align = TextAlign::Left;
        } else if rest.eq_ignore_ascii_case(b"centre") {
            sy.align = TextAlign::Centre;
        } else if rest.eq_ignore_ascii_case(b"right") {
            sy.align = TextAlign::Right;
        } else if rest.eq_ignore_ascii_case(b"absolute-centre") {
            sy.align = TextAlign::AbsoluteCentre;
        }
    }
}

fn strip_prefix_icase<'a>(input: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    if input.len() >= prefix.len() && input[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&input[prefix.len()..])
    } else {
        None
    }
}

fn leading_hashes(input: &[u8], start: usize) -> (u32, u32, usize) {
    let mut count = 0usize;
    while input.get(start + count) == Some(&b'#') {
        count += 1;
    }
    let count_u32 = u32::try_from(count).unwrap_or(u32::MAX);
    if count == 0 {
        return (0, 0, start);
    }
    if input.get(start + count) != Some(&b'[') {
        let width = if count.is_multiple_of(2) {
            count_u32.div_euclid(2)
        } else {
            count_u32.div_euclid(2).saturating_add(1)
        };
        return (count_u32, width, start + count);
    }
    let width = count_u32.div_euclid(2);
    if count.is_multiple_of(2) {
        (count_u32, width, start + count)
    } else {
        (count_u32, width, start + count - 1)
    }
}

fn format_skip(input: &[u8], start: usize, end_byte: u8) -> Option<usize> {
    let mut brackets = 0i32;
    let mut index = start;
    while index < input.len() {
        let byte = input[index];
        if byte == b'#' {
            if let Some(&next) = input.get(index + 1) {
                if next == b'{' {
                    brackets = brackets.saturating_add(1);
                }
                if matches!(next, b',' | b'#' | b'{' | b'}' | b':') {
                    index += 2;
                    continue;
                }
            }
        } else if byte == b'}' {
            brackets = brackets.saturating_sub(1);
        } else if byte == end_byte && brackets == 0 {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn decode_utf8(input: &[u8], index: usize) -> Option<(u32, usize)> {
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
    if point < minimum || (0xd800..=0xdfff).contains(&point) || point > 0x10_ffff {
        return None;
    }
    Some((point, next_index))
}

fn acs_utf8(byte: u8) -> Option<&'static [u8]> {
    match byte {
        b'+' => Some("\u{2192}".as_bytes()),
        b',' => Some("\u{2190}".as_bytes()),
        b'-' => Some("\u{2191}".as_bytes()),
        b'.' => Some("\u{2193}".as_bytes()),
        b'0' => Some("\u{25ae}".as_bytes()),
        b'`' => Some("\u{25c6}".as_bytes()),
        b'a' => Some("\u{2592}".as_bytes()),
        b'b' => Some("\u{2409}".as_bytes()),
        b'c' => Some("\u{240c}".as_bytes()),
        b'd' => Some("\u{240d}".as_bytes()),
        b'e' => Some("\u{240a}".as_bytes()),
        b'f' => Some("\u{00b0}".as_bytes()),
        b'g' => Some("\u{00b1}".as_bytes()),
        b'h' => Some("\u{2424}".as_bytes()),
        b'i' => Some("\u{240b}".as_bytes()),
        b'j' => Some("\u{2518}".as_bytes()),
        b'k' => Some("\u{2510}".as_bytes()),
        b'l' => Some("\u{250c}".as_bytes()),
        b'm' => Some("\u{2514}".as_bytes()),
        b'n' => Some("\u{253c}".as_bytes()),
        b'o' => Some("\u{23ba}".as_bytes()),
        b'p' => Some("\u{23bb}".as_bytes()),
        b'q' => Some("\u{2500}".as_bytes()),
        b'r' => Some("\u{23bc}".as_bytes()),
        b's' => Some("\u{23bd}".as_bytes()),
        b't' => Some("\u{251c}".as_bytes()),
        b'u' => Some("\u{2524}".as_bytes()),
        b'v' => Some("\u{2534}".as_bytes()),
        b'w' => Some("\u{252c}".as_bytes()),
        b'x' => Some("\u{2502}".as_bytes()),
        b'y' => Some("\u{2264}".as_bytes()),
        b'z' => Some("\u{2265}".as_bytes()),
        b'{' => Some("\u{03c0}".as_bytes()),
        b'|' => Some("\u{2260}".as_bytes()),
        b'}' => Some("\u{00a3}".as_bytes()),
        b'~' => Some("\u{00b7}".as_bytes()),
        _ => None,
    }
}
