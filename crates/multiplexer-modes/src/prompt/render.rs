use multiplexer_text::width;

use super::cell::{Cell, decode_utf8_char};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PromptLayout {
    pub label_width: u32,
    pub input_offset: u32,
    pub input_width: u32,
    pub cursor_column: u32,
    pub content_width: u32,
}

/// Cursor and completion positions returned by [`Prompt::render_into`].
///
/// [`Prompt::render_into`]: crate::prompt::Prompt::render_into
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderMetrics {
    /// 0-based terminal column of the prompt cursor.
    pub cursor_column: u32,
    /// Byte offset into the rendered output where inline completions begin.
    pub completion_start: Option<u32>,
}

/// Rendered single-line prompt bytes and positions returned by
/// [`Prompt::render`].
///
/// [`Prompt::render`]: crate::prompt::Prompt::render
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedPrompt {
    pub bytes: Vec<u8>,
    /// 0-based terminal column of the prompt cursor.
    pub cursor_column: u32,
    /// Byte offset into `bytes` where inline completions begin.
    pub completion_start: Option<u32>,
}

pub fn cells_width(cells: &[Cell], up_to: usize) -> u32 {
    let end = up_to.min(cells.len());
    let mut total = 0u32;
    for cell in &cells[..end] {
        total = total.saturating_add(u32::from(cell.width()));
    }
    total
}

pub fn compute_layout(
    label: &[u8],
    cells: &[Cell],
    cursor: u32,
    quote_next: bool,
    complete_display: Option<&[u8]>,
    area_width: u32,
) -> PromptLayout {
    if area_width == 0 {
        return PromptLayout {
            label_width: 0,
            input_offset: 0,
            input_width: 0,
            cursor_column: 0,
            content_width: 0,
        };
    }

    let label_width = width::bytes(label).min(area_width);
    let pcursor = cells_width(cells, cursor as usize);
    let pwidth = cells_width(cells, cells.len()).saturating_add(u32::from(quote_next));
    let avail = area_width - label_width;

    let (input_offset, input_width, cursor_column) = if avail == 0 {
        (0, 0, label_width)
    } else if pcursor >= avail {
        let offset = (pcursor - avail).saturating_add(1);
        (offset, avail, label_width.saturating_add(pcursor - offset))
    } else {
        (0, pwidth.min(avail), label_width.saturating_add(pcursor))
    };

    let mut content_width = label_width.saturating_add(input_width);
    if let Some(display) = complete_display
        && cursor as usize == cells.len()
        && cursor_column < area_width
    {
        let complete_avail = area_width - cursor_column;
        let complete_width = width::bytes(display).min(complete_avail);
        let end = cursor_column.saturating_add(complete_width);
        if end > content_width {
            content_width = end;
        }
    }
    content_width = content_width.min(area_width);

    PromptLayout {
        label_width,
        input_offset,
        input_width,
        cursor_column,
        content_width,
    }
}

pub fn render_into(
    label: &[u8],
    cells: &[Cell],
    cursor: u32,
    quote_next: bool,
    complete_display: Option<&[u8]>,
    area_width: u32,
    output: &mut Vec<u8>,
) -> RenderMetrics {
    output.clear();
    let layout = compute_layout(
        label,
        cells,
        cursor,
        quote_next,
        complete_display,
        area_width,
    );
    if area_width == 0 || layout.content_width == 0 {
        return RenderMetrics {
            cursor_column: layout.cursor_column,
            completion_start: None,
        };
    }

    append_trimmed_text(label, layout.label_width, output);
    emit_input_cells(cells, cursor, quote_next, layout, output);

    let completion_start = append_completion(
        complete_display,
        cells.len(),
        cursor,
        layout.cursor_column,
        area_width,
        output,
    );

    RenderMetrics {
        cursor_column: layout.cursor_column,
        completion_start,
    }
}

fn emit_input_cells(
    cells: &[Cell],
    cursor: u32,
    quote_next: bool,
    layout: PromptLayout,
    output: &mut Vec<u8>,
) {
    let pcursor = cells_width(cells, cursor as usize);
    let mut drawn_width = 0u32;
    let mut screen_x = layout.label_width;
    let quote_cell = Cell::from_byte(b'^', 1);
    let quote_x = layout
        .label_width
        .saturating_add(pcursor.saturating_sub(layout.input_offset));

    for &cell in cells {
        if quote_next
            && pcursor >= layout.input_offset
            && screen_x == quote_x
            && !emit_cell(
                output,
                layout.input_offset,
                layout.input_width,
                &mut drawn_width,
                &mut screen_x,
                quote_cell,
            )
        {
            break;
        }
        if !emit_cell(
            output,
            layout.input_offset,
            layout.input_width,
            &mut drawn_width,
            &mut screen_x,
            cell,
        ) {
            break;
        }
    }
    if quote_next && pcursor >= layout.input_offset && screen_x == quote_x {
        let _ = emit_cell(
            output,
            layout.input_offset,
            layout.input_width,
            &mut drawn_width,
            &mut screen_x,
            quote_cell,
        );
    }
}

fn emit_cell(
    output: &mut Vec<u8>,
    offset: u32,
    input_width: u32,
    drawn_width: &mut u32,
    screen_x: &mut u32,
    cell: Cell,
) -> bool {
    let limit = offset.saturating_add(input_width);
    if *drawn_width < offset {
        *drawn_width = drawn_width.saturating_add(u32::from(cell.width()));
        return true;
    }
    if *drawn_width >= limit {
        return false;
    }
    *drawn_width = drawn_width.saturating_add(u32::from(cell.width()));
    if *drawn_width > limit {
        return false;
    }
    if let Some(ch) = cell.single_byte()
        && (ch <= 0x1f || ch == 0x7f)
    {
        output.push(b'^');
        output.push(if ch == 0x7f { b'?' } else { ch | 0x40 });
        *screen_x = screen_x.saturating_add(2);
    } else {
        output.extend_from_slice(cell.bytes());
        *screen_x = screen_x.saturating_add(u32::from(cell.width()));
    }
    true
}

fn append_trimmed_text(input: &[u8], max_width: u32, output: &mut Vec<u8>) {
    let mut col = 0u32;
    let mut index = 0usize;
    while index < input.len() {
        let lead = input[index];
        if lead < 0x80 {
            let char_width = u32::from((0x20..=0x7e).contains(&lead));
            if col.saturating_add(char_width) > max_width {
                break;
            }
            output.push(lead);
            col = col.saturating_add(char_width);
            index += 1;
        } else if let Some((ch, next)) = decode_utf8_char(input, index) {
            let char_width = width::code_point(u32::from(ch));
            if col.saturating_add(char_width) > max_width {
                break;
            }
            output.extend_from_slice(&input[index..next]);
            col = col.saturating_add(char_width);
            index = next;
        } else {
            index += 1;
        }
    }
}

fn append_completion(
    complete_display: Option<&[u8]>,
    cell_count: usize,
    cursor: u32,
    cursor_column: u32,
    area_width: u32,
    output: &mut Vec<u8>,
) -> Option<u32> {
    let display = complete_display?;
    if cursor as usize != cell_count || cursor_column >= area_width {
        return None;
    }
    let avail = area_width - cursor_column;
    let start = output.len();
    let mut col = 0u32;
    let mut index = 0usize;
    while index < display.len() {
        let (cell, next) = match decode_utf8_char(display, index) {
            Some((ch, next)) => (Cell::from_char(ch), next),
            None => (Cell::from_byte(display[index], 1), index + 1),
        };
        let next_col = col.saturating_add(u32::from(cell.width()));
        if next_col > avail {
            break;
        }
        output.extend_from_slice(cell.bytes());
        col = next_col;
        index = next;
    }
    if output.len() == start {
        None
    } else {
        Some(u32::try_from(start).expect("rendered prompt length fits in u32"))
    }
}

pub fn cursor_from_click(
    cells: &[Cell],
    layout: PromptLayout,
    quote_next: bool,
    column: u32,
) -> u32 {
    let pwidth = cells_width(cells, cells.len()).saturating_add(u32::from(quote_next));
    let target = if column <= layout.label_width {
        layout.input_offset
    } else {
        layout
            .input_offset
            .saturating_add(column - layout.label_width)
    }
    .min(pwidth);
    let mut width_acc = 0u32;
    let mut idx = 0usize;
    while idx < cells.len() {
        if width_acc >= target {
            break;
        }
        width_acc = width_acc.saturating_add(u32::from(cells[idx].width()));
        idx += 1;
    }
    u32::try_from(idx).expect("prompt length fits in u32")
}

pub fn completion_click_index(
    complete_list: &[Vec<u8>],
    complete_display: Option<&[u8]>,
    layout: PromptLayout,
    column: u32,
) -> Option<usize> {
    let display = complete_display?;
    if complete_list.is_empty()
        || layout.cursor_column >= layout.content_width
        || column < layout.cursor_column
    {
        return None;
    }
    let avail = layout.content_width - layout.cursor_column;
    let clicked = column - layout.cursor_column;
    let display_width = width::bytes(display).min(avail);
    if clicked >= display_width {
        return None;
    }
    let mut end = 0u32;
    for (index, item) in complete_list.iter().enumerate() {
        let start = end.saturating_add(1);
        end = start.saturating_add(width::bytes(item));
        if clicked >= start && clicked < end {
            return Some(index);
        }
    }
    None
}
