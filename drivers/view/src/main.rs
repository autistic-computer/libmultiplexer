mod engine_mode;

use std::{
    collections::BTreeMap,
    env,
    io::{self, BufRead, BufReader, BufWriter, Write},
    process, str,
};

use multiplexer_layout::PaneKey;
use multiplexer_text::colour::Colour;
use multiplexer_view::{
    ArrowDirection, BorderCellType, CellStyle, ColourMode, PaneBorderIndicators, PaneBorderLines,
    PaneBorderStatus, RangeTarget, RunKind, STATUS_INPUT_BYTES_MAX, STATUS_LINES_MAX,
    STYLE_INPUT_BYTES_MAX, ScenePane, SceneScrollbar, SceneWindowViewInput, ScrollbarPartKind,
    SpanKind, StatusBarLayout, StatusDrawBuffer, StatusDrawInput, StatusPosition, StatusSpanView,
    WINDOW_PANES_MAX, WindowViewBuffer, WindowViewOptions, build_scene_window_view,
    draw_status_line, parse_style, status_bar_layout, viewport_for_client,
};

pub(crate) const SCENARIO_LINE_BYTES_MAX: usize = (STATUS_INPUT_BYTES_MAX as usize) * 2 + 1_024;
const SCENARIO_LINES_MAX: usize =
    (WINDOW_PANES_MAX as usize) * 3 + (STATUS_LINES_MAX as usize) + 64;
const LINE_FIELDS_MAX: usize = 12;

pub(crate) enum LineRead {
    Eof,
    Line,
    TooLong,
}

struct PaneSpec {
    pane: PaneKey,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    index: u32,
    z_order: u32,
    active: bool,
    marked: bool,
    floating: bool,
    border_lines: Option<PaneBorderLines>,
    border_status: Option<PaneBorderStatus>,
    border_style: Option<CellStyle>,
    active_border_style: Option<CellStyle>,
    scrollbar: Option<SceneScrollbar>,
    scrollbar_style: CellStyle,
    status_format: Vec<u8>,
}

struct FillSpec {
    bytes: Vec<u8>,
    style: CellStyle,
}

struct Scenario {
    client_width: u32,
    client_height: u32,
    window_width: u32,
    window_height: u32,
    offset_x: u32,
    offset_y: u32,
    options: WindowViewOptions,
    status_lines: u32,
    status_position: StatusPosition,
    status_style: CellStyle,
    border_style: CellStyle,
    active_border_style: CellStyle,
    inside_fill: Option<FillSpec>,
    outside_fill: Option<FillSpec>,
    panes: Vec<PaneSpec>,
    status_formats: BTreeMap<u32, Vec<u8>>,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            client_width: 80,
            client_height: 24,
            window_width: 80,
            window_height: 23,
            offset_x: 0,
            offset_y: 0,
            options: WindowViewOptions::default(),
            status_lines: 1,
            status_position: StatusPosition::Bottom,
            status_style: CellStyle::DEFAULT,
            border_style: CellStyle::DEFAULT,
            active_border_style: CellStyle::DEFAULT,
            inside_fill: None,
            outside_fill: None,
            panes: Vec::new(),
            status_formats: BTreeMap::new(),
        }
    }
}

fn main() {
    let engine = env::args().nth(1).as_deref() == Some("--engine");
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let result = if engine {
        engine_mode::run_engine_mode(BufReader::new(stdin.lock()), &mut out)
    } else {
        run_with_io(BufReader::new(stdin.lock()), &mut out)
    };
    if let Err(err) = result {
        eprintln!("error: {err}");
        process::exit(1);
    }
    if let Err(err) = out.flush() {
        eprintln!("error: {err}");
        process::exit(1);
    }
}

fn run_with_io<R: BufRead, W: Write>(reader: R, out: &mut W) -> Result<(), String> {
    let scenario = read_scenario(reader)?;

    let bar = status_bar_layout(
        scenario.client_height,
        scenario.status_lines,
        scenario.status_position,
    )
    .map_err(|err| err.to_string())?;

    let scene_panes: Vec<ScenePane> = scenario
        .panes
        .iter()
        .map(|pane| ScenePane {
            pane: pane.pane,
            x: pane.x,
            y: pane.y,
            width: pane.width,
            height: pane.height,
            z_order: pane.z_order,
            floating: pane.floating,
            border_lines: pane.border_lines.unwrap_or(scenario.options.border_lines),
            border_status: pane.border_status.unwrap_or(scenario.options.border_status),
            scrollbar: pane.scrollbar,
        })
        .collect();
    let active = scenario
        .panes
        .iter()
        .find(|pane| pane.active)
        .map(|pane| pane.pane);
    let marked = scenario
        .panes
        .iter()
        .find(|pane| pane.marked)
        .map(|pane| pane.pane);
    let viewport = viewport_for_client(
        scenario.client_width,
        bar.window_height,
        scenario.offset_x,
        scenario.offset_y,
    );

    let view_input = SceneWindowViewInput {
        window_width: scenario.window_width,
        window_height: scenario.window_height,
        viewport,
        panes: &scene_panes,
        active,
        marked,
        options: scenario.options,
    };

    let mut view_buf = WindowViewBuffer::new();
    build_scene_window_view(&view_input, &mut view_buf).map_err(|err| err.to_string())?;

    write_output(out, &scenario, &bar, &view_buf)
}

fn read_scenario<R: BufRead>(mut reader: R) -> Result<Scenario, String> {
    let mut scenario = Scenario::default();
    let mut line_bytes = Vec::new();
    let mut line_count = 0usize;
    loop {
        match read_bounded_line(&mut reader, &mut line_bytes, SCENARIO_LINE_BYTES_MAX)
            .map_err(|err| err.to_string())?
        {
            LineRead::Eof => break,
            LineRead::TooLong => {
                return Err(format!(
                    "scenario line exceeds maximum {SCENARIO_LINE_BYTES_MAX} bytes"
                ));
            }
            LineRead::Line => {}
        }
        line_count += 1;
        if line_count > SCENARIO_LINES_MAX {
            return Err(format!(
                "scenario line count exceeds maximum {SCENARIO_LINES_MAX}"
            ));
        }
        let line = str::from_utf8(&line_bytes).map_err(|err| err.to_string())?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        parse_line(&mut scenario, trimmed)?;
    }
    Ok(scenario)
}

pub(crate) fn read_bounded_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<LineRead> {
    buf.clear();
    let mut overflowed = false;
    let mut saw_any = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            if !saw_any {
                return Ok(LineRead::Eof);
            }
            return Ok(if overflowed {
                LineRead::TooLong
            } else {
                LineRead::Line
            });
        }
        saw_any = true;
        let (take, found_newline) = match chunk.iter().position(|&byte| byte == b'\n') {
            Some(pos) => (pos + 1, true),
            None => (chunk.len(), false),
        };
        if !overflowed {
            if buf.len().saturating_add(take) <= max_bytes {
                buf.extend_from_slice(&chunk[..take]);
            } else {
                buf.clear();
                overflowed = true;
            }
        }
        reader.consume(take);
        if found_newline {
            return Ok(if overflowed {
                LineRead::TooLong
            } else {
                LineRead::Line
            });
        }
    }
}

fn split_fields_bounded(line: &str) -> Result<([&str; LINE_FIELDS_MAX], usize), String> {
    let mut fields = [""; LINE_FIELDS_MAX];
    let mut count = 0usize;
    for part in line.split_whitespace() {
        if count >= LINE_FIELDS_MAX {
            return Err(format!(
                "scenario line field count exceeds maximum {LINE_FIELDS_MAX}"
            ));
        }
        fields[count] = part;
        count += 1;
    }
    Ok((fields, count))
}

fn parse_line(scenario: &mut Scenario, line: &str) -> Result<(), String> {
    let (fields, count) = split_fields_bounded(line)?;
    match &fields[..count] {
        ["client", w, h] => {
            scenario.client_width = parse_u32(w)?;
            scenario.client_height = parse_u32(h)?;
        }
        ["window", w, h] => {
            scenario.window_width = parse_u32(w)?;
            scenario.window_height = parse_u32(h)?;
        }
        ["offset", ox, oy] => {
            scenario.offset_x = parse_u32(ox)?;
            scenario.offset_y = parse_u32(oy)?;
        }
        ["border-status", value] => {
            scenario.options.border_status = parse_border_status(value)?;
        }
        ["border-lines", value] => {
            scenario.options.border_lines = parse_border_lines(value)?;
        }
        ["border-indicators", value] => {
            scenario.options.border_indicators = parse_border_indicators(value)?;
        }
        ["status-lines", value] => {
            scenario.status_lines = parse_u32(value)?;
        }
        ["status-position", value] => {
            scenario.status_position = match *value {
                "top" => StatusPosition::Top,
                "bottom" => StatusPosition::Bottom,
                other => return Err(format!("unknown status-position: {other}")),
            };
        }
        ["status-style", hex] => {
            scenario.status_style = parse_hex_style(hex)?;
        }
        ["border-style", hex] => {
            scenario.border_style = parse_hex_style(hex)?;
        }
        ["active-border-style", hex] => {
            scenario.active_border_style = parse_hex_style(hex)?;
        }
        ["fill-inside", text_hex, style_hex] => {
            scenario.inside_fill = Some(FillSpec {
                bytes: hex_decode(text_hex, STYLE_INPUT_BYTES_MAX)?,
                style: parse_hex_style(style_hex)?,
            });
        }
        ["fill-outside", text_hex, style_hex] => {
            scenario.outside_fill = Some(FillSpec {
                bytes: hex_decode(text_hex, STYLE_INPUT_BYTES_MAX)?,
                style: parse_hex_style(style_hex)?,
            });
        }
        ["fill-inside-fmt", expanded_hex] => {
            scenario.inside_fill = Some(resolve_fill_fmt(
                &hex_decode(expanded_hex, STATUS_INPUT_BYTES_MAX as usize)?,
                scenario.border_style,
            )?);
        }
        ["fill-outside-fmt", expanded_hex] => {
            scenario.outside_fill = Some(resolve_fill_fmt(
                &hex_decode(expanded_hex, STATUS_INPUT_BYTES_MAX as usize)?,
                scenario.border_style,
            )?);
        }
        [
            "pane-extra",
            id,
            floating,
            blines,
            bstatus,
            bstyle,
            abstyle,
            sbstyle,
        ] => {
            apply_pane_extra(
                scenario, id, floating, blines, bstatus, bstyle, abstyle, sbstyle,
            )?;
        }
        [
            "pane-scrollbar",
            id,
            width,
            pad,
            slider_y,
            slider_h,
            left,
            overlay,
        ] => {
            apply_pane_scrollbar(scenario, id, width, pad, slider_y, slider_h, left, overlay)?;
        }
        ["pane", id, index, x, y, w, h, active, marked] => {
            push_pane(scenario, id, index, x, y, w, h, active, marked, None, None)?;
        }
        ["pane", id, index, x, y, w, h, active, marked, fmt_hex] => {
            push_pane(
                scenario,
                id,
                index,
                x,
                y,
                w,
                h,
                active,
                marked,
                Some(fmt_hex),
                None,
            )?;
        }
        [
            "pane",
            id,
            index,
            x,
            y,
            w,
            h,
            active,
            marked,
            fmt_hex,
            z_order,
        ] => {
            push_pane(
                scenario,
                id,
                index,
                x,
                y,
                w,
                h,
                active,
                marked,
                Some(fmt_hex),
                Some(z_order),
            )?;
        }
        ["status", idx, hex] => {
            let line_idx = parse_u32(idx)?;
            if line_idx >= STATUS_LINES_MAX {
                return Err(format!(
                    "status line index {line_idx} exceeds maximum {}",
                    STATUS_LINES_MAX - 1
                ));
            }
            let bytes = hex_decode(hex, STATUS_INPUT_BYTES_MAX as usize)?;
            scenario.status_formats.insert(line_idx, bytes);
        }
        ["status", idx] => {
            let line_idx = parse_u32(idx)?;
            if line_idx >= STATUS_LINES_MAX {
                return Err(format!(
                    "status line index {line_idx} exceeds maximum {}",
                    STATUS_LINES_MAX - 1
                ));
            }
            scenario.status_formats.insert(line_idx, Vec::new());
        }
        _ => return Err(format!("invalid scenario line: {line}")),
    }
    Ok(())
}

fn parse_border_status(value: &str) -> Result<PaneBorderStatus, String> {
    match value {
        "off" => Ok(PaneBorderStatus::Off),
        "top" => Ok(PaneBorderStatus::Top),
        "bottom" => Ok(PaneBorderStatus::Bottom),
        other => Err(format!("unknown border-status: {other}")),
    }
}

fn parse_border_lines(value: &str) -> Result<PaneBorderLines, String> {
    match value {
        "single" => Ok(PaneBorderLines::Single),
        "double" => Ok(PaneBorderLines::Double),
        "heavy" => Ok(PaneBorderLines::Heavy),
        "simple" => Ok(PaneBorderLines::Simple),
        "number" => Ok(PaneBorderLines::Number),
        "spaces" => Ok(PaneBorderLines::Spaces),
        "none" => Ok(PaneBorderLines::None),
        other => Err(format!("unknown border-lines: {other}")),
    }
}

fn parse_border_indicators(value: &str) -> Result<PaneBorderIndicators, String> {
    match value {
        "off" => Ok(PaneBorderIndicators::Off),
        "colour" => Ok(PaneBorderIndicators::Colour),
        "arrows" => Ok(PaneBorderIndicators::Arrows),
        "both" => Ok(PaneBorderIndicators::Both),
        other => Err(format!("unknown border-indicators: {other}")),
    }
}

fn push_pane(
    scenario: &mut Scenario,
    id: &str,
    index: &str,
    left: &str,
    top: &str,
    width: &str,
    height: &str,
    active: &str,
    marked: &str,
    fmt_hex: Option<&str>,
    z_order: Option<&str>,
) -> Result<(), String> {
    if scenario.panes.len() >= WINDOW_PANES_MAX as usize {
        return Err(format!("pane count exceeds maximum {WINDOW_PANES_MAX}"));
    }
    let pane_id = parse_u32(id.strip_prefix('%').unwrap_or(id))?;
    let status_format = match fmt_hex {
        Some(hex) => hex_decode(hex, STATUS_INPUT_BYTES_MAX as usize)?,
        None => Vec::new(),
    };
    let z_rank = match z_order {
        Some(raw) => parse_u32(raw)?,
        None => u32::try_from(scenario.panes.len()).expect("pane count fits in u32"),
    };
    scenario.panes.push(PaneSpec {
        pane: PaneKey::new(pane_id),
        x: parse_i32(left)?,
        y: parse_i32(top)?,
        width: parse_u32(width)?,
        height: parse_u32(height)?,
        index: parse_u32(index)?,
        z_order: z_rank,
        active: parse_flag(active)?,
        marked: parse_flag(marked)?,
        floating: false,
        border_lines: None,
        border_status: None,
        border_style: None,
        active_border_style: None,
        scrollbar: None,
        scrollbar_style: CellStyle::DEFAULT,
        status_format,
    });
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "parses the flat pane-extra scenario protocol fields"
)]
fn apply_pane_extra(
    scenario: &mut Scenario,
    id: &str,
    floating: &str,
    blines: &str,
    bstatus: &str,
    bstyle: &str,
    abstyle: &str,
    sbstyle: &str,
) -> Result<(), String> {
    let pane_id = parse_u32(id.strip_prefix('%').unwrap_or(id))?;
    let Some(pane) = scenario
        .panes
        .iter_mut()
        .find(|pane| pane.pane.raw() == pane_id)
    else {
        return Err(format!("pane-extra for unknown pane {pane_id}"));
    };
    pane.floating = parse_flag(floating)?;
    pane.border_lines = if blines == "-" {
        None
    } else {
        Some(parse_border_lines(blines)?)
    };
    pane.border_status = if bstatus == "-" {
        None
    } else {
        Some(parse_border_status(bstatus)?)
    };
    pane.border_style = if bstyle == "-" {
        None
    } else {
        Some(parse_hex_style(bstyle)?)
    };
    pane.active_border_style = if abstyle == "-" {
        None
    } else {
        Some(parse_hex_style(abstyle)?)
    };
    pane.scrollbar_style = parse_hex_style(sbstyle)?;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "parses the flat pane-scrollbar scenario protocol fields"
)]
fn apply_pane_scrollbar(
    scenario: &mut Scenario,
    id: &str,
    width: &str,
    pad: &str,
    slider_y: &str,
    slider_h: &str,
    left: &str,
    overlay: &str,
) -> Result<(), String> {
    let pane_id = parse_u32(id.strip_prefix('%').unwrap_or(id))?;
    let Some(pane) = scenario
        .panes
        .iter_mut()
        .find(|pane| pane.pane.raw() == pane_id)
    else {
        return Err(format!("pane-scrollbar for unknown pane {pane_id}"));
    };
    pane.scrollbar = Some(SceneScrollbar {
        width: parse_u32(width)?,
        pad: parse_u32(pad)?,
        slider_y: parse_u32(slider_y)?,
        slider_h: parse_u32(slider_h)?,
        left: parse_flag(left)?,
        overlay: parse_flag(overlay)?,
    });
    Ok(())
}

fn write_output<W: Write>(
    out: &mut W,
    scenario: &Scenario,
    bar: &StatusBarLayout,
    view_buf: &WindowViewBuffer,
) -> Result<(), String> {
    if let Some(fill) = &scenario.inside_fill {
        write_fill_meta(out, "META_FILL_INSIDE", &fill.bytes, fill.style)?;
    }
    if let Some(fill) = &scenario.outside_fill {
        write_fill_meta(out, "META_FILL_OUTSIDE", &fill.bytes, fill.style)?;
    }
    for pane in &scenario.panes {
        write_pane_meta_line(
            out,
            pane.pane.raw(),
            pane.index,
            pane.border_lines.unwrap_or(scenario.options.border_lines),
            pane.border_style.unwrap_or(scenario.border_style),
            pane.active_border_style
                .unwrap_or(scenario.active_border_style),
            pane.scrollbar_style,
        )?;
    }
    let status_row_str = match bar.status_row {
        Some(row) => row.to_string(),
        None => "-".to_owned(),
    };
    writeln!(
        out,
        "LAYOUT window_row={} window_height={} status_row={} status_lines={}",
        bar.window_row, bar.window_height, status_row_str, bar.status_lines
    )
    .map_err(|err| err.to_string())?;

    let status_underlays = write_view_grid(out, scenario, bar, view_buf)?;
    let mut status_buf = StatusDrawBuffer::new();
    write_pane_status_lines(out, scenario, view_buf, &status_underlays, &mut status_buf)?;
    write_status_bar_lines(out, scenario, bar, &mut status_buf)
}

pub(crate) fn write_fill_meta<W: Write>(
    out: &mut W,
    tag: &str,
    bytes: &[u8],
    style: CellStyle,
) -> Result<(), String> {
    writeln!(
        out,
        "{tag} {} {} {} {} {:04x}",
        hex_encode(bytes),
        colour_string(style.fg),
        colour_string(style.bg),
        colour_string(style.us),
        style.attrs.bits(),
    )
    .map_err(|err| err.to_string())
}

pub(crate) fn write_pane_meta_line<W: Write>(
    out: &mut W,
    pane_id: u32,
    index: u32,
    lines: PaneBorderLines,
    border: CellStyle,
    active_border: CellStyle,
    scrollbar: CellStyle,
) -> Result<(), String> {
    writeln!(
        out,
        "META_PANE {pane_id} {index} {} {} {} {} {:04x} {} {} {} {:04x} {} {} {} {:04x}",
        border_lines_name(lines),
        colour_string(border.fg),
        colour_string(border.bg),
        colour_string(border.us),
        border.attrs.bits(),
        colour_string(active_border.fg),
        colour_string(active_border.bg),
        colour_string(active_border.us),
        active_border.attrs.bits(),
        colour_string(scrollbar.fg),
        colour_string(scrollbar.bg),
        colour_string(scrollbar.us),
        scrollbar.attrs.bits(),
    )
    .map_err(|err| err.to_string())
}

pub(crate) const fn border_lines_name(lines: PaneBorderLines) -> &'static str {
    match lines {
        PaneBorderLines::Single => "single",
        PaneBorderLines::Double => "double",
        PaneBorderLines::Heavy => "heavy",
        PaneBorderLines::Simple => "simple",
        PaneBorderLines::Number => "number",
        PaneBorderLines::Spaces => "spaces",
        PaneBorderLines::None => "none",
    }
}

pub(crate) const fn border_lines_char(lines: PaneBorderLines) -> u8 {
    match lines {
        PaneBorderLines::Single => b's',
        PaneBorderLines::Double => b'd',
        PaneBorderLines::Heavy => b'h',
        PaneBorderLines::Simple => b'p',
        PaneBorderLines::Number => b'n',
        PaneBorderLines::Spaces => b'_',
        PaneBorderLines::None => b'0',
    }
}

pub(crate) const fn scrollbar_part_char(part: ScrollbarPartKind) -> u8 {
    match part {
        ScrollbarPartKind::Track => b'T',
        ScrollbarPartKind::Slider => b'L',
        ScrollbarPartKind::Pad => b'P',
    }
}

fn write_view_grid<W: Write>(
    out: &mut W,
    scenario: &Scenario,
    bar: &StatusBarLayout,
    view_buf: &WindowViewBuffer,
) -> Result<BTreeMap<u32, Vec<u8>>, String> {
    let width = scenario.client_width as usize;
    let height = bar.window_height as usize;
    let mut grid = vec![vec![b'.'; width]; height];
    let mut border_flags = vec![vec![b'.'; width]; height];
    let mut border_owners = vec![vec![b'.'; width]; height];
    let mut border_owner_exact = vec![vec![BorderOwnerCell::Empty; width]; height];
    let mut border_lines_grid = vec![vec![b'.'; width]; height];
    let mut cell_panes: Vec<Vec<Option<u32>>> = vec![vec![None; width]; height];
    let mut status_underlays: BTreeMap<u32, Vec<u8>> = BTreeMap::new();

    let pane_index_by_id: BTreeMap<u32, u32> = scenario
        .panes
        .iter()
        .map(|pane| (pane.pane.raw(), pane.index))
        .collect();

    for run in view_buf.runs() {
        let row = run.row as usize;
        let start = run.col as usize;
        let end = start + (run.len as usize);
        match &run.kind {
            RunKind::Pane { .. } => {
                grid[row][start..end].fill(b'.');
            }
            RunKind::Empty => {
                grid[row][start..end].fill(b'E');
            }
            RunKind::Outside => {
                grid[row][start..end].fill(b'~');
            }
            RunKind::Border(cell) => {
                let ch = match cell.arrow {
                    Some(ArrowDirection::Left) => b'<',
                    Some(ArrowDirection::Right) => b'>',
                    Some(ArrowDirection::Up) => b'^',
                    Some(ArrowDirection::Down) => b'V',
                    None => border_char(cell.cell_type),
                };
                let flag = match (cell.is_active, cell.is_marked) {
                    (false, false) => b'i',
                    (true, false) => b'a',
                    (false, true) => b'I',
                    (true, true) => b'A',
                };
                let owner_idx = cell
                    .pane
                    .and_then(|key| pane_index_by_id.get(&key.raw()).copied());
                let owner_ch = owner_idx.map_or(b'*', |idx| {
                    b'0' + u8::try_from(idx % 10).expect("mod 10 fits in u8")
                });
                grid[row][start..end].fill(ch);
                border_flags[row][start..end].fill(flag);
                border_owners[row][start..end].fill(owner_ch);
                let owner_cell = match owner_idx {
                    Some(idx) => BorderOwnerCell::Pane(idx),
                    None => BorderOwnerCell::Shared,
                };
                border_owner_exact[row][start..end].fill(owner_cell);
                border_lines_grid[row][start..end].fill(border_lines_char(cell.lines));
                cell_panes[row][start..end].fill(cell.pane.map(PaneKey::raw));
            }
            RunKind::Scrollbar { pane, part, .. } => {
                grid[row][start..end].fill(scrollbar_part_char(*part));
                cell_panes[row][start..end].fill(Some(pane.raw()));
            }
            RunKind::PaneStatus {
                pane,
                offset,
                border_type,
                ..
            } => {
                grid[row][start..end].fill(b'S');
                cell_panes[row][start..end].fill(Some(pane.raw()));
                let entry = status_underlays.entry(pane.raw()).or_default();
                let needed = (*offset as usize) + (run.len as usize);
                if entry.len() < needed {
                    entry.resize(needed, b'q');
                }
                entry[*offset as usize..needed].fill(border_char(*border_type));
            }
        }
    }

    write_grid_rows(
        out,
        height,
        &grid,
        &border_flags,
        &border_owners,
        &border_owner_exact,
        &border_lines_grid,
        &cell_panes,
    )?;

    Ok(status_underlays)
}

#[derive(Clone, Copy)]
pub(crate) enum BorderOwnerCell {
    Empty,
    Shared,
    Pane(u32),
}

#[expect(
    clippy::too_many_arguments,
    reason = "emits the per-row view grid protocol lines"
)]
pub(crate) fn write_grid_rows<W: Write>(
    out: &mut W,
    height: usize,
    grid: &[Vec<u8>],
    border_flags: &[Vec<u8>],
    border_owners: &[Vec<u8>],
    border_owner_exact: &[Vec<BorderOwnerCell>],
    border_lines_grid: &[Vec<u8>],
    cell_panes: &[Vec<Option<u32>>],
) -> Result<(), String> {
    for y in 0..height {
        write!(out, "VIEW {y} ").map_err(|err| err.to_string())?;
        out.write_all(&grid[y]).map_err(|err| err.to_string())?;
        writeln!(out).map_err(|err| err.to_string())?;
        write!(out, "BSTYLE {y} ").map_err(|err| err.to_string())?;
        out.write_all(&border_flags[y])
            .map_err(|err| err.to_string())?;
        writeln!(out).map_err(|err| err.to_string())?;
        write!(out, "BOWNER {y} ").map_err(|err| err.to_string())?;
        out.write_all(&border_owners[y])
            .map_err(|err| err.to_string())?;
        writeln!(out).map_err(|err| err.to_string())?;
        write!(out, "BOWNER_IDX {y} ").map_err(|err| err.to_string())?;
        for (x, owner) in border_owner_exact[y].iter().enumerate() {
            if x > 0 {
                out.write_all(b",").map_err(|err| err.to_string())?;
            }
            match owner {
                BorderOwnerCell::Empty => out.write_all(b".").map_err(|err| err.to_string())?,
                BorderOwnerCell::Shared => out.write_all(b"*").map_err(|err| err.to_string())?,
                BorderOwnerCell::Pane(idx) => {
                    write!(out, "{idx}").map_err(|err| err.to_string())?;
                }
            }
        }
        writeln!(out).map_err(|err| err.to_string())?;
        write!(out, "BLINES {y} ").map_err(|err| err.to_string())?;
        out.write_all(&border_lines_grid[y])
            .map_err(|err| err.to_string())?;
        writeln!(out).map_err(|err| err.to_string())?;
        write!(out, "BPANE {y} ").map_err(|err| err.to_string())?;
        for (x, pane_id) in cell_panes[y].iter().enumerate() {
            if x > 0 {
                out.write_all(b",").map_err(|err| err.to_string())?;
            }
            match pane_id {
                None => out.write_all(b".").map_err(|err| err.to_string())?,
                Some(id) => write!(out, "{id}").map_err(|err| err.to_string())?,
            }
        }
        writeln!(out).map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn write_pane_status_lines<W: Write>(
    out: &mut W,
    scenario: &Scenario,
    view_buf: &WindowViewBuffer,
    status_underlays: &BTreeMap<u32, Vec<u8>>,
    status_buf: &mut StatusDrawBuffer,
) -> Result<(), String> {
    for line in view_buf.pane_status_lines() {
        let pane_spec = scenario.panes.iter().find(|pane| pane.pane == line.pane);
        let is_active = pane_spec.is_some_and(|pane| pane.active);
        let base_style = if is_active {
            pane_spec
                .and_then(|pane| pane.active_border_style)
                .unwrap_or(scenario.active_border_style)
        } else {
            pane_spec
                .and_then(|pane| pane.border_style)
                .unwrap_or(scenario.border_style)
        };
        let expanded = pane_spec.map_or(&[][..], |pane| pane.status_format.as_slice());
        let draw_input = StatusDrawInput {
            expanded,
            width: line.total_width,
            base_style,
            colour_mode: ColourMode::Normal,
        };
        draw_status_line(&draw_input, status_buf).map_err(|err| err.to_string())?;

        let underlay = status_underlays
            .get(&line.pane.raw())
            .map_or(&[][..], Vec::as_slice);
        write!(
            out,
            "PANE_STATUS {} {} {} {} {} {} {} ",
            line.pane.raw(),
            line.row,
            line.col,
            line.width,
            line.offset,
            line.total_width,
            u8::from(is_active),
        )
        .map_err(|err| err.to_string())?;
        out.write_all(underlay).map_err(|err| err.to_string())?;
        writeln!(out).map_err(|err| err.to_string())?;

        for span in status_buf.span_views() {
            write_span_line(out, "PANE_STATUS_SPAN", line.pane.raw(), span)
                .map_err(|err| err.to_string())?;
        }
        for range in status_buf.ranges() {
            writeln!(
                out,
                "PANE_STATUS_RANGE {} {} {} {}",
                line.pane.raw(),
                range.start,
                range.end,
                format_range_target(&range.target)
            )
            .map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

fn write_status_bar_lines<W: Write>(
    out: &mut W,
    scenario: &Scenario,
    bar: &StatusBarLayout,
    status_buf: &mut StatusDrawBuffer,
) -> Result<(), String> {
    let Some(base_row) = bar.status_row else {
        return Ok(());
    };
    for idx in 0..bar.status_lines {
        let expanded = scenario
            .status_formats
            .get(&idx)
            .map_or(&[][..], Vec::as_slice);
        let draw_input = StatusDrawInput {
            expanded,
            width: scenario.client_width,
            base_style: scenario.status_style,
            colour_mode: ColourMode::Normal,
        };
        draw_status_line(&draw_input, status_buf).map_err(|err| err.to_string())?;
        let mut full_text = Vec::new();
        for span in status_buf.span_views() {
            full_text.extend_from_slice(span.text);
        }
        writeln!(
            out,
            "STATUS_ROW {} {} {}",
            base_row + idx,
            idx,
            hex_encode(&full_text)
        )
        .map_err(|err| err.to_string())?;
        for span in status_buf.span_views() {
            write_span_line(out, "STATUS_SPAN", idx, span).map_err(|err| err.to_string())?;
        }
        for range in status_buf.ranges() {
            writeln!(
                out,
                "STATUS_RANGE {} {} {} {}",
                idx,
                range.start,
                range.end,
                format_range_target(&range.target)
            )
            .map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

pub(crate) fn write_span_line<W: Write>(
    out: &mut W,
    tag: &str,
    owner: u32,
    span: StatusSpanView<'_>,
) -> io::Result<()> {
    let kind_ch = match span.kind {
        SpanKind::Drawn => 'D',
        SpanKind::Background => 'B',
    };
    let fg = colour_string(span.style.fg);
    let bg = colour_string(span.style.bg);
    let us = colour_string(span.style.us);
    let text_hex = hex_encode(span.text);
    let link_hex = span.link.map_or_else(|| "-".to_owned(), hex_encode);
    writeln!(
        out,
        "{tag} {owner} {} {} {kind_ch} {fg} {bg} {us} {:04x} {text_hex} {link_hex}",
        span.col,
        span.width,
        span.style.attrs.bits(),
    )
}

pub(crate) fn colour_string(colour: Colour) -> String {
    String::from_utf8_lossy(&colour.to_bytes()).into_owned()
}

pub(crate) fn format_range_target(target: &RangeTarget) -> String {
    match target {
        RangeTarget::None => "none".to_owned(),
        RangeTarget::Left => "left".to_owned(),
        RangeTarget::Right => "right".to_owned(),
        RangeTarget::Pane(id) => format!("pane|%{id}"),
        RangeTarget::Window(id) => format!("window|{id}"),
        RangeTarget::Session(id) => format!("session|${id}"),
        RangeTarget::User(name) => format!("user|{}", String::from_utf8_lossy(name.as_bytes())),
        RangeTarget::Control(id) => format!("control|{id}"),
    }
}

pub(crate) const fn border_char(cell_type: BorderCellType) -> u8 {
    match cell_type {
        BorderCellType::TopBottom => b'x',
        BorderCellType::LeftRight => b'q',
        BorderCellType::TopLeft => b'l',
        BorderCellType::TopRight => b'k',
        BorderCellType::BottomLeft => b'm',
        BorderCellType::BottomRight => b'j',
        BorderCellType::TopJoin => b'w',
        BorderCellType::BottomJoin => b'v',
        BorderCellType::LeftJoin => b't',
        BorderCellType::RightJoin => b'u',
        BorderCellType::Join => b'n',
        BorderCellType::None => b'~',
    }
}

fn resolve_fill_fmt(expanded: &[u8], default_border_style: CellStyle) -> Result<FillSpec, String> {
    let mut draw_buf = StatusDrawBuffer::new();
    let draw_input = StatusDrawInput {
        expanded,
        width: 1,
        base_style: CellStyle::DEFAULT,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&draw_input, &mut draw_buf).map_err(|err| err.to_string())?;
    let mut bytes = b" ".to_vec();
    let mut cell_style = CellStyle::DEFAULT;
    if let Some(span) = draw_buf.span_views().next()
        && span.width == 1
        && !span.text.is_empty()
    {
        bytes = span.text.to_vec();
        cell_style = span.style;
    }
    let mut merged = default_border_style;
    merged.attrs = merged.attrs.union(cell_style.attrs);
    if cell_style.fg != Colour::DEFAULT {
        merged.fg = cell_style.fg;
    }
    if cell_style.bg != Colour::DEFAULT {
        merged.bg = cell_style.bg;
    }
    if cell_style.us != Colour::DEFAULT {
        merged.us = cell_style.us;
    }
    Ok(FillSpec {
        bytes,
        style: merged,
    })
}

fn parse_hex_style(hex: &str) -> Result<CellStyle, String> {
    if hex == "-" {
        return Ok(CellStyle::DEFAULT);
    }
    let bytes = hex_decode(hex, STYLE_INPUT_BYTES_MAX)?;
    match parse_style(CellStyle::DEFAULT, &bytes) {
        Ok(parsed) => Ok(parsed.cell),
        Err(err) => Err(format!("invalid style: {err}")),
    }
}

pub(crate) fn parse_i32(raw: &str) -> Result<i32, String> {
    raw.parse::<i32>()
        .map_err(|err| format!("invalid i32 '{raw}': {err}"))
}

pub(crate) fn parse_u32(raw: &str) -> Result<u32, String> {
    raw.parse::<u32>()
        .map_err(|err| format!("invalid u32 '{raw}': {err}"))
}

fn parse_flag(raw: &str) -> Result<bool, String> {
    match raw {
        "0" => Ok(false),
        "1" => Ok(true),
        other => Err(format!("invalid flag '{other}'")),
    }
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    if bytes.is_empty() {
        return "-".to_owned();
    }
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

pub(crate) fn hex_decode(raw: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if raw == "-" {
        return Ok(Vec::new());
    }
    let bytes = raw.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(format!("odd hex length in '{raw}'"));
    }
    let decoded_len = bytes.len() / 2;
    if decoded_len > max_bytes {
        return Err(format!(
            "hex payload length {decoded_len} exceeds maximum {max_bytes}"
        ));
    }
    let mut out = Vec::new();
    out.try_reserve_exact(decoded_len)
        .map_err(|err| format!("hex payload allocation failed: {err}"))?;
    let (pairs, _) = bytes.as_chunks::<2>();
    for pair in pairs {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(format!("invalid hex byte 0x{byte:02x}")),
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;
    use multiplexer_view::STATUS_RANGES_MAX;

    #[test]
    fn pane_status_draw_failure_is_not_hidden() {
        let mut bad_format = Vec::new();
        for i in 0..=STATUS_RANGES_MAX {
            write!(bad_format, "#[range=window|{i}]a#[norange]").unwrap();
        }
        let scenario = format!(
            "client 20 6\n\
             window 20 5\n\
             border-status top\n\
             status-lines 1\n\
             pane 0 0 0 1 20 4 1 0 {} 0\n\
             status 0 -\n",
            hex_encode(&bad_format)
        );
        let mut out = Vec::new();
        let err = run_with_io(scenario.as_bytes(), &mut out).unwrap_err();
        assert_eq!(
            err,
            format!("status clickable range count exceeds maximum {STATUS_RANGES_MAX}")
        );
    }

    #[test]
    fn driver_bounds_line_fields_panes_and_hex() {
        let long_line = format!("{}\n", "a".repeat(SCENARIO_LINE_BYTES_MAX + 1));
        assert_eq!(
            read_scenario(long_line.as_bytes()).err(),
            Some(format!(
                "scenario line exceeds maximum {SCENARIO_LINE_BYTES_MAX} bytes"
            ))
        );

        let too_many_fields = "a ".repeat(LINE_FIELDS_MAX + 1);
        assert_eq!(
            read_scenario(too_many_fields.as_bytes()).err(),
            Some(format!(
                "scenario line field count exceeds maximum {LINE_FIELDS_MAX}"
            ))
        );

        let mut too_many_panes = String::new();
        for i in 0..=WINDOW_PANES_MAX {
            writeln!(too_many_panes, "pane {i} {i} 0 0 1 1 0 0 - {i}").unwrap();
        }
        assert_eq!(
            read_scenario(too_many_panes.as_bytes()).err(),
            Some(format!("pane count exceeds maximum {WINDOW_PANES_MAX}"))
        );

        let too_long_hex = "41".repeat(STYLE_INPUT_BYTES_MAX + 1);
        assert_eq!(
            hex_decode(&too_long_hex, STYLE_INPUT_BYTES_MAX).err(),
            Some(format!(
                "hex payload length {} exceeds maximum {STYLE_INPUT_BYTES_MAX}",
                STYLE_INPUT_BYTES_MAX + 1
            ))
        );
    }
}
