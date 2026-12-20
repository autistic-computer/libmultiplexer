use multiplexer_text::colour::Colour;

use crate::display::{display_width, draw_piece, unit_width, utf8_first};
use crate::scalar::{ascii_lower, push_decimal_u32, strtonum};
use crate::types::{
    ByteSpan, ExpandError, FORMAT_STEP_LIMIT, FUZZY_COLUMNS_MAX, FUZZY_GLYPHS_MAX,
    FUZZY_POSITIONS_MAX, Lookup, OUTPUT_BYTES_MAX,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alignment {
    Left,
    Centre,
    Right,
    AbsoluteCentre,
}

#[derive(Clone, Copy, Debug)]
struct Glyph {
    cells: u32,
    align: Alignment,
}

pub(crate) struct FuzzyScratch {
    glyphs: Vec<Glyph>,
    glyph_bytes: Vec<u8>,
    data_spans: Vec<ByteSpan>,
    pattern_buf: Vec<u8>,
    term_spans: Vec<ByteSpan>,
    term_positions: Vec<u32>,
    group_positions: Vec<u32>,
    best_positions: Vec<u32>,
    matched_glyphs: Vec<bool>,
    matched_cols: Vec<bool>,
}

impl FuzzyScratch {
    pub(crate) fn new() -> Self {
        Self {
            glyphs: Vec::new(),
            glyph_bytes: Vec::new(),
            data_spans: Vec::new(),
            pattern_buf: Vec::new(),
            term_spans: Vec::new(),
            term_positions: Vec::new(),
            group_positions: Vec::new(),
            best_positions: Vec::new(),
            matched_glyphs: Vec::new(),
            matched_cols: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.glyphs.clear();
        self.glyph_bytes.clear();
        self.data_spans.clear();
        self.pattern_buf.clear();
        self.term_spans.clear();
        self.term_positions.clear();
        self.group_positions.clear();
        self.best_positions.clear();
        self.matched_glyphs.clear();
        self.matched_cols.clear();
    }
}

fn charge_step(steps: &mut u32) -> Result<(), ExpandError> {
    if *steps >= FORMAT_STEP_LIMIT {
        return Err(ExpandError::StepLimitExceeded {
            limit: FORMAT_STEP_LIMIT,
        });
    }
    *steps += 1;
    Ok(())
}

fn is_attr_name(token: &[u8]) -> bool {
    matches!(
        token,
        b"acs"
            | b"bright"
            | b"bold"
            | b"dim"
            | b"underscore"
            | b"blink"
            | b"reverse"
            | b"hidden"
            | b"italics"
            | b"strikethrough"
            | b"double-underscore"
            | b"curly-underscore"
            | b"dotted-underscore"
            | b"dashed-underscore"
            | b"overline"
    )
}

fn valid_attributes(token: &[u8]) -> bool {
    let Some(&first) = token.first() else {
        return false;
    };
    let Some(&last) = token.last() else {
        return false;
    };
    if b" ,|".contains(&first) || b" ,|".contains(&last) {
        return false;
    }
    if token == b"default" || token == b"none" {
        return true;
    }
    token
        .split(|byte| b" ,|".contains(byte))
        .filter(|word| !word.is_empty())
        .all(is_attr_name)
}

fn valid_range(token: &[u8]) -> bool {
    let split = token.iter().position(|&byte| byte == b'|');
    let (kind, arg) = match split {
        Some(pos) => (&token[..pos], Some(&token[pos + 1..])),
        None => (token, None),
    };
    if let Some(arg) = arg
        && arg.is_empty()
    {
        return false;
    }
    if kind == b"left" || kind == b"right" {
        return arg.is_none();
    }
    let arg = arg.unwrap_or(&[]);
    if kind == b"control" {
        return strtonum(arg, 0, 9).is_some();
    }
    if kind == b"pane" {
        return arg.first() == Some(&b'%') && strtonum(&arg[1..], 0, 4_294_967_295).is_some();
    }
    if kind == b"window" {
        return strtonum(arg, 0, 4_294_967_295).is_some();
    }
    if kind == b"session" {
        return arg.first() == Some(&b'$') && strtonum(&arg[1..], 0, 4_294_967_295).is_some();
    }
    if kind == b"user" {
        return !arg.is_empty();
    }
    true
}

fn style_token(previous: Alignment, raw: &[u8]) -> Option<Alignment> {
    if raw.len() > 255 {
        return None;
    }
    let mut lower_buf = [0u8; 255];
    for (dst, &src) in lower_buf.iter_mut().zip(raw.iter()) {
        *dst = ascii_lower(src);
    }
    let token = &lower_buf[..raw.len()];
    let Some(eq_pos) = token.iter().position(|&byte| byte == b'=') else {
        return style_token_bare(previous, raw, token);
    };
    let field = &token[..eq_pos];
    let arg = &token[eq_pos + 1..];
    style_token_kv(previous, field, arg)
}

fn style_token_bare(previous: Alignment, raw: &[u8], token: &[u8]) -> Option<Alignment> {
    if token == b"noalign" {
        return Some(Alignment::Left);
    }
    if matches!(
        token,
        b"default"
            | b"ignore"
            | b"noignore"
            | b"push-default"
            | b"pop-default"
            | b"set-default"
            | b"nolist"
            | b"norange"
            | b"none"
    ) {
        return Some(previous);
    }
    if token.len() > 2 && &token[..2] == b"no" {
        let raw_rest = &raw[2..];
        if raw_rest == b"link" || raw_rest == b"attr" || valid_attributes(&token[2..]) {
            return Some(previous);
        }
        return None;
    }
    valid_attributes(token).then_some(previous)
}

fn style_token_kv(previous: Alignment, field: &[u8], arg: &[u8]) -> Option<Alignment> {
    if field == b"align" {
        return match arg {
            b"left" => Some(Alignment::Left),
            b"centre" => Some(Alignment::Centre),
            b"right" => Some(Alignment::Right),
            b"absolute-centre" => Some(Alignment::AbsoluteCentre),
            _ => None,
        };
    }
    if field == b"link" {
        return Some(previous);
    }
    if field == b"list" {
        return matches!(arg, b"on" | b"focus" | b"left-marker" | b"right-marker")
            .then_some(previous);
    }
    if arg.is_empty() {
        return None;
    }
    if field == b"range" {
        return valid_range(arg).then_some(previous);
    }
    if matches!(field, b"fg" | b"bg" | b"us" | b"fill") {
        return Colour::parse(arg).map(|_| previous);
    }
    if matches!(field, b"dim" | b"width" | b"pad") {
        let percent = arg.last() == Some(&b'%') && field != b"pad";
        let amount = if percent { &arg[..arg.len() - 1] } else { arg };
        let max = if percent || field == b"dim" {
            100
        } else {
            4_294_967_295
        };
        return strtonum(amount, 0, max).map(|_| previous);
    }
    None
}

fn align_style(previous: Alignment, input: &[u8]) -> Alignment {
    let mut current = previous;
    for word in input
        .split(|&byte| byte == b' ' || byte == b',' || byte == b'\n')
        .filter(|word| !word.is_empty())
    {
        let Some(next) = style_token(current, word) else {
            return previous;
        };
        current = next;
    }
    current
}

fn collect_glyphs<L: Lookup>(
    lookup: &L,
    input: &[u8],
    fold: bool,
    scratch: &mut FuzzyScratch,
    steps: &mut u32,
) -> Result<(), ExpandError> {
    let mut align = Alignment::Left;
    let mut index = 0usize;
    while index < input.len() {
        charge_step(steps)?;
        let first = input[index];
        if first >= 128 {
            let (len, point) = utf8_first(&input[index..]);
            let cells = unit_width(lookup, point).map_err(ExpandError::Outside)?;
            if point.is_some() {
                push_glyph(scratch, &input[index..index + len], cells, align, fold)?;
            }
            index += len;
        } else {
            let piece = draw_piece(&input[index..]);
            if piece.hashes != 0 {
                for _ in 0..piece.cells {
                    charge_step(steps)?;
                    push_glyph(scratch, b"#", 1, align, fold)?;
                }
            } else if piece.cells == 1 {
                push_glyph(scratch, &input[index..=index], 1, align, fold)?;
            }
            if piece.stop {
                return Ok(());
            }
            if let Some(style) = piece.style {
                align = align_style(align, style);
            }
            index += piece.advance;
        }
    }
    Ok(())
}

fn push_glyph(
    scratch: &mut FuzzyScratch,
    raw: &[u8],
    cells: u32,
    align: Alignment,
    fold: bool,
) -> Result<(), ExpandError> {
    if scratch.glyphs.len() >= FUZZY_GLYPHS_MAX as usize {
        return Err(ExpandError::OutputLimitExceeded {
            max: FUZZY_GLYPHS_MAX,
        });
    }
    let start =
        u32::try_from(scratch.glyph_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let len = u32::try_from(raw.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let end = start.checked_add(len).ok_or(ExpandError::BufferOverflow)?;
    if end > OUTPUT_BYTES_MAX {
        return Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        });
    }
    if fold {
        for &byte in raw {
            scratch.glyph_bytes.push(ascii_lower(byte));
        }
    } else {
        scratch.glyph_bytes.extend_from_slice(raw);
    }
    let span = ByteSpan { start, len };
    scratch.glyphs.push(Glyph { cells, align });
    scratch.data_spans.push(span);
    Ok(())
}

fn start_bonus(bytes: &[u8], data: &[ByteSpan], position: usize) -> i64 {
    if position == 0 {
        return 12;
    }
    let prev = data[position - 1].slice(bytes);
    let sep_bonus = if prev.len() == 1 && b" -_/.:".contains(&prev[0]) {
        8
    } else {
        0
    };
    let penalty = i64::try_from(position.min(10)).unwrap_or(10);
    sep_bonus - penalty
}

fn fuzzy_subsequence(
    glyph_bytes: &[u8],
    data: &[ByteSpan],
    pat_bytes: &[u8],
    needle: &[ByteSpan],
    out_pos: &mut Vec<u32>,
    steps: &mut u32,
) -> Result<Option<i64>, ExpandError> {
    if needle.is_empty() {
        return Ok(None);
    }
    let mut ni = 0usize;
    let mut last = 0usize;
    for (idx, span) in data.iter().enumerate() {
        charge_step(steps)?;
        if span.slice(glyph_bytes) == needle[ni].slice(pat_bytes) {
            ni += 1;
            if ni == needle.len() {
                last = idx;
                break;
            }
        }
    }
    if ni != needle.len() {
        return Ok(None);
    }
    let pos_start = out_pos.len();
    let mut rev_ni = needle.len();
    for idx in (0..=last).rev() {
        charge_step(steps)?;
        if data[idx].slice(glyph_bytes) == needle[rev_ni - 1].slice(pat_bytes) {
            if out_pos.len() >= FUZZY_POSITIONS_MAX as usize {
                return Err(ExpandError::OutputLimitExceeded {
                    max: FUZZY_POSITIONS_MAX,
                });
            }
            let idx_u32 = u32::try_from(idx).map_err(|_| ExpandError::BufferOverflow)?;
            out_pos.push(idx_u32);
            rev_ni -= 1;
            if rev_ni == 0 {
                break;
            }
        }
    }
    let positions = &mut out_pos[pos_start..];
    positions.reverse();
    let first = positions[0] as usize;
    let mut consecutive = 0i64;
    for pair in positions.windows(2) {
        let a = pair[0] as usize;
        let b = pair[1] as usize;
        if b == a + 1 {
            consecutive += 6;
        } else {
            let prev = data[b - 1].slice(glyph_bytes);
            if prev.len() == 1 && b" -_/.:".contains(&prev[0]) {
                consecutive += 8;
            }
        }
    }
    let gap = i64::try_from((last + 1) - first - positions.len()).unwrap_or(0);
    Ok(Some(
        start_bonus(glyph_bytes, data, first) + consecutive - gap,
    ))
}

fn fuzzy_exact(
    glyph_bytes: &[u8],
    data: &[ByteSpan],
    pat_bytes: &[u8],
    needle: &[ByteSpan],
    starts_at_zero: bool,
    suffix: bool,
    out_pos: &mut Vec<u32>,
    steps: &mut u32,
) -> Result<Option<i64>, ExpandError> {
    if needle.len() > data.len() {
        return Ok(None);
    }
    let last = data.len() - needle.len();
    let (start_off, end_off) = if starts_at_zero {
        if suffix && last != 0 {
            return Ok(None);
        }
        (0usize, 0usize)
    } else if suffix {
        (last, last)
    } else {
        (0usize, last)
    };
    let mut best: Option<(i64, usize)> = None;
    for position in start_off..=end_off {
        let mut matched = true;
        for (i, span) in needle.iter().enumerate() {
            charge_step(steps)?;
            if data[position + i].slice(glyph_bytes) != span.slice(pat_bytes) {
                matched = false;
                break;
            }
        }
        if matched {
            let nlen = i64::try_from(needle.len()).unwrap_or(0);
            let tail_penalty = if starts_at_zero || suffix {
                0
            } else {
                i64::try_from(last - position).unwrap_or(0)
            };
            let score = 1000
                + 6 * nlen
                + if starts_at_zero { 200 } else { 0 }
                + if suffix { 100 } else { 0 }
                + start_bonus(glyph_bytes, data, position)
                - tail_penalty;
            if best.is_none_or(|(old, _)| score > old) {
                best = Some((score, position));
            }
        }
    }
    let Some((score, position)) = best else {
        return Ok(None);
    };
    let end_len = out_pos
        .len()
        .checked_add(needle.len())
        .ok_or(ExpandError::BufferOverflow)?;
    if end_len > FUZZY_POSITIONS_MAX as usize {
        return Err(ExpandError::OutputLimitExceeded {
            max: FUZZY_POSITIONS_MAX,
        });
    }
    for i in 0..needle.len() {
        let pos_u32 = u32::try_from(position + i).map_err(|_| ExpandError::BufferOverflow)?;
        out_pos.push(pos_u32);
    }
    Ok(Some(score))
}

fn split_term_spans(
    scratch: &mut FuzzyScratch,
    term_start: usize,
    term_end: usize,
    steps: &mut u32,
) -> Result<(), ExpandError> {
    scratch.term_spans.clear();
    let term_slice_len = term_end - term_start;
    let mut idx = 0usize;
    while idx < term_slice_len {
        charge_step(steps)?;
        if scratch.term_spans.len() >= FUZZY_POSITIONS_MAX as usize {
            return Err(ExpandError::OutputLimitExceeded {
                max: FUZZY_POSITIONS_MAX,
            });
        }
        let (len, _) = utf8_first(&scratch.pattern_buf[term_start + idx..term_end]);
        let start_u32 = u32::try_from(term_start + idx).map_err(|_| ExpandError::BufferOverflow)?;
        let len_u32 = u32::try_from(len).map_err(|_| ExpandError::BufferOverflow)?;
        scratch.term_spans.push(ByteSpan {
            start: start_u32,
            len: len_u32,
        });
        idx += len;
    }
    Ok(())
}

fn eval_term(
    scratch: &mut FuzzyScratch,
    term_start: usize,
    term_end: usize,
    steps: &mut u32,
) -> Result<Option<i64>, ExpandError> {
    split_term_spans(scratch, term_start, term_end, steps)?;
    let mut tokens = scratch.term_spans.as_slice();
    let inverse = tokens
        .first()
        .is_some_and(|s| s.slice(&scratch.pattern_buf) == b"!");
    if inverse {
        tokens = &tokens[1..];
    }
    let starts_at_zero = tokens
        .first()
        .is_some_and(|s| s.slice(&scratch.pattern_buf) == b"^");
    let quoted = tokens
        .first()
        .is_some_and(|s| s.slice(&scratch.pattern_buf) == b"'");
    if starts_at_zero || quoted {
        tokens = &tokens[1..];
    }
    let suffix = tokens
        .last()
        .is_some_and(|s| s.slice(&scratch.pattern_buf) == b"$");
    if suffix {
        tokens = &tokens[..tokens.len() - 1];
    }
    if tokens.is_empty() {
        return Ok(None);
    }
    scratch.term_positions.clear();
    let hit = if starts_at_zero || quoted || suffix || inverse {
        fuzzy_exact(
            &scratch.glyph_bytes,
            &scratch.data_spans,
            &scratch.pattern_buf,
            tokens,
            starts_at_zero,
            suffix,
            &mut scratch.term_positions,
            steps,
        )?
    } else {
        fuzzy_subsequence(
            &scratch.glyph_bytes,
            &scratch.data_spans,
            &scratch.pattern_buf,
            tokens,
            &mut scratch.term_positions,
            steps,
        )?
    };
    if inverse {
        if hit.is_none() {
            scratch.term_positions.clear();
            Ok(Some(0))
        } else {
            Ok(None)
        }
    } else {
        Ok(hit)
    }
}

fn eval_group(
    scratch: &mut FuzzyScratch,
    group_start: usize,
    group_end: usize,
    steps: &mut u32,
) -> Result<Option<i64>, ExpandError> {
    scratch.group_positions.clear();
    let mut total_score = 0i64;
    let mut any_term = false;
    let mut pos = group_start;
    while pos < group_end {
        charge_step(steps)?;
        while pos < group_end && scratch.pattern_buf[pos] == b' ' {
            pos += 1;
        }
        if pos >= group_end {
            break;
        }
        let t_start = pos;
        while pos < group_end && scratch.pattern_buf[pos] != b' ' {
            pos += 1;
        }
        any_term = true;
        let Some(score) = eval_term(scratch, t_start, pos, steps)? else {
            return Ok(None);
        };
        total_score = total_score.saturating_add(score);
        let new_len = scratch
            .group_positions
            .len()
            .checked_add(scratch.term_positions.len())
            .ok_or(ExpandError::BufferOverflow)?;
        if new_len > FUZZY_POSITIONS_MAX as usize {
            return Err(ExpandError::OutputLimitExceeded {
                max: FUZZY_POSITIONS_MAX,
            });
        }
        scratch
            .group_positions
            .extend_from_slice(&scratch.term_positions);
    }
    Ok(any_term.then_some(total_score))
}

fn compute_alignment_columns(width: u32, glyphs: &[Glyph]) -> [(u32, u32, u32); 4] {
    let mut counts = [0u32; 4];
    for glyph in glyphs {
        let slot = align_index(glyph.align);
        counts[slot] = counts[slot].saturating_add(glyph.cells);
    }
    let left = counts[0];
    let centre = counts[1];
    let right = counts[2];
    let absolute = width.min(counts[3]);
    let excess = left
        .saturating_add(centre)
        .saturating_add(right)
        .saturating_sub(width);
    let kept_centre = centre.saturating_sub(excess);
    let kept_right = right.saturating_sub(excess.saturating_sub(centre));
    let kept_left = left.saturating_sub(excess.saturating_sub(centre).saturating_sub(right));
    let centre_dest = kept_left
        .saturating_add(width.saturating_sub(kept_right).saturating_sub(kept_left) / 2)
        .saturating_sub(kept_centre / 2);
    [
        (0u32, 0u32, kept_left),
        (
            (centre / 2).saturating_sub(kept_centre / 2),
            centre_dest,
            kept_centre,
        ),
        (
            right.saturating_sub(kept_right),
            width.saturating_sub(kept_right),
            kept_right,
        ),
        (0u32, width.saturating_sub(absolute) / 2, absolute),
    ]
}

fn render_positions(
    width: u32,
    scratch: &mut FuzzyScratch,
    out: &mut Vec<u8>,
    steps: &mut u32,
) -> Result<(), ExpandError> {
    if width > FUZZY_COLUMNS_MAX {
        return Err(ExpandError::OutputLimitExceeded {
            max: FUZZY_COLUMNS_MAX,
        });
    }
    let columns = compute_alignment_columns(width, &scratch.glyphs);
    scratch.matched_glyphs.clear();
    scratch.matched_glyphs.resize(scratch.glyphs.len(), false);
    for &idx in &scratch.best_positions {
        if let Some(slot) = scratch.matched_glyphs.get_mut(idx as usize) {
            *slot = true;
        }
    }
    scratch.matched_cols.clear();
    scratch.matched_cols.resize(width as usize, false);
    let mut offsets = [0u32; 4];
    for (idx, glyph) in scratch.glyphs.iter().enumerate() {
        charge_step(steps)?;
        let slot = align_index(glyph.align);
        let offset = offsets[slot];
        offsets[slot] = offset.saturating_add(glyph.cells);
        let (src, dest, visible) = columns[slot];
        if scratch.matched_glyphs[idx] && offset >= src && offset < src.saturating_add(visible) {
            let base = dest.saturating_add(offset - src);
            for i in 0..glyph.cells {
                if let Some(col) = scratch
                    .matched_cols
                    .get_mut(base.saturating_add(i) as usize)
                {
                    *col = true;
                }
            }
        }
    }
    let mut first = true;
    for (col, &is_hit) in scratch.matched_cols.iter().enumerate() {
        charge_step(steps)?;
        if is_hit {
            if out.len().saturating_add(12) > OUTPUT_BYTES_MAX as usize {
                return Err(ExpandError::OutputLimitExceeded {
                    max: OUTPUT_BYTES_MAX,
                });
            }
            if !first {
                out.push(b',');
            }
            first = false;
            let col_u32 = u32::try_from(col).map_err(|_| ExpandError::BufferOverflow)?;
            push_decimal_u32(col_u32, out);
        }
    }
    Ok(())
}

const fn align_index(align: Alignment) -> usize {
    match align {
        Alignment::Left => 0,
        Alignment::Centre => 1,
        Alignment::Right => 2,
        Alignment::AbsoluteCentre => 3,
    }
}

pub(crate) fn fuzzy_into<L: Lookup>(
    lookup: &L,
    positions: bool,
    pattern: &[u8],
    text: &[u8],
    scratch: &mut FuzzyScratch,
    out: &mut Vec<u8>,
    steps: &mut u32,
) -> Result<(), ExpandError> {
    let width = display_width(lookup, text).map_err(ExpandError::Outside)?;
    if pattern.iter().all(|&byte| byte == b' ' || byte == b'|') {
        if !positions {
            if out.len() >= OUTPUT_BYTES_MAX as usize {
                return Err(ExpandError::OutputLimitExceeded {
                    max: OUTPUT_BYTES_MAX,
                });
            }
            out.push(b'1');
        }
        return Ok(());
    }
    if pattern.len() > OUTPUT_BYTES_MAX as usize {
        return Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        });
    }
    scratch.clear();
    let fold = !pattern.iter().any(u8::is_ascii_uppercase);
    collect_glyphs(lookup, text, fold, scratch, steps)?;
    if fold {
        for &byte in pattern {
            scratch.pattern_buf.push(ascii_lower(byte));
        }
    } else {
        scratch.pattern_buf.extend_from_slice(pattern);
    }
    let pat_len = scratch.pattern_buf.len();
    let mut best_score: Option<i64> = None;
    let mut pos = 0usize;
    while pos < pat_len {
        charge_step(steps)?;
        while pos < pat_len && scratch.pattern_buf[pos] == b'|' {
            pos += 1;
        }
        if pos >= pat_len {
            break;
        }
        let g_start = pos;
        while pos < pat_len && scratch.pattern_buf[pos] != b'|' {
            pos += 1;
        }
        if let Some(score) = eval_group(scratch, g_start, pos, steps)?
            && best_score.is_none_or(|old| score > old)
        {
            best_score = Some(score);
            scratch.best_positions.clear();
            scratch
                .best_positions
                .extend_from_slice(&scratch.group_positions);
        }
    }
    if positions {
        if best_score.is_some() {
            render_positions(width.max(1), scratch, out, steps)?;
        }
    } else {
        if out.len() >= OUTPUT_BYTES_MAX as usize {
            return Err(ExpandError::OutputLimitExceeded {
                max: OUTPUT_BYTES_MAX,
            });
        }
        out.push(if best_score.is_some() { b'1' } else { b'0' });
    }
    Ok(())
}
