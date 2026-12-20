use std::{
    collections::BTreeMap,
    io::{BufRead, Write},
    str,
};

use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, ClientViewBuffer, EngineStartup, Input, MenuBorderLines,
    MouseButton, MouseEncoding, MouseEventKind, MouseModifiers, PaneCursor, PaneHistory,
    RawMouseEvent, ReplyKind, StatusBarOverride, TerminalFeatures,
};
use multiplexer_layout::PaneKey;
use multiplexer_sim::Sim;
use multiplexer_state::{ClientId, Limits, PaneId};
use multiplexer_text::key::{KeyCode, KeyParse};
use multiplexer_view::{ArrowDirection, CellStyle, RunKind};

use crate::{
    LineRead, SCENARIO_LINE_BYTES_MAX, border_char, border_lines_char, border_lines_name,
    colour_string, format_range_target, hex_decode, hex_encode, parse_u32, read_bounded_line,
    scrollbar_part_char, write_fill_meta, write_grid_rows, write_pane_meta_line, write_span_line,
};

const ENGINE_COMMANDS_MAX: usize = 512;
const ENGINE_ARGS_MAX: usize = 64;
const ENGINE_ARG_BYTES_MAX: usize = 65_536;

enum EngineAction {
    Cmd(Vec<Vec<u8>>),
    Key(KeyCode),
    Mouse(RawMouseEvent),
    FactCursor {
        pane: u32,
        x: u32,
        y: u32,
        visible: bool,
    },
    FactHistory {
        pane: u32,
        size: u32,
        copy_offset: u32,
        copy_size: u32,
        in_copy: bool,
    },
}

struct EngineScenario {
    width: u32,
    height: u32,
    base_commands: Vec<Vec<Vec<u8>>>,
    actions: Vec<EngineAction>,
}

pub(crate) fn run_engine_mode<R: BufRead, W: Write>(reader: R, out: &mut W) -> Result<(), String> {
    let scenario = read_engine_scenario(reader)?;
    let (sim, client) = execute_engine_scenario(&scenario)?;
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view)
        .map_err(|err| err.to_string())?;
    write_engine_output(out, &view)?;
    sim.engine()
        .check_invariants()
        .map_err(|err| format!("invariant failed: {err:?}"))?;
    Ok(())
}

fn read_engine_scenario<R: BufRead>(mut reader: R) -> Result<EngineScenario, String> {
    let mut scenario = EngineScenario {
        width: 80,
        height: 24,
        base_commands: Vec::new(),
        actions: Vec::new(),
    };
    let mut line_bytes = Vec::new();
    let mut line_count = 0usize;
    loop {
        match read_bounded_line(&mut reader, &mut line_bytes, SCENARIO_LINE_BYTES_MAX)
            .map_err(|err| err.to_string())?
        {
            LineRead::Eof => break,
            LineRead::TooLong => {
                return Err(format!(
                    "engine scenario line exceeds maximum {SCENARIO_LINE_BYTES_MAX} bytes"
                ));
            }
            LineRead::Line => {}
        }
        line_count += 1;
        if line_count > ENGINE_COMMANDS_MAX + 16 {
            return Err(format!(
                "engine scenario line count exceeds maximum {}",
                ENGINE_COMMANDS_MAX + 16
            ));
        }
        let line = str::from_utf8(&line_bytes).map_err(|err| err.to_string())?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        parse_engine_line(&mut scenario, trimmed)?;
    }
    Ok(scenario)
}

fn parse_engine_line(scenario: &mut EngineScenario, line: &str) -> Result<(), String> {
    let mut parts = line.split_whitespace();
    let Some(tag) = parts.next() else {
        return Ok(());
    };
    match tag {
        "size" => {
            let w = parts
                .next()
                .ok_or_else(|| "missing width in size".to_owned())?;
            let h = parts
                .next()
                .ok_or_else(|| "missing height in size".to_owned())?;
            if parts.next().is_some() {
                return Err(format!("extra tokens in size line: {line}"));
            }
            scenario.width = parse_u32(w)?;
            scenario.height = parse_u32(h)?;
            Ok(())
        }
        "base" | "cmd" => {
            let mut argv = Vec::new();
            for hex_arg in parts {
                if argv.len() >= ENGINE_ARGS_MAX {
                    return Err(format!(
                        "command arg count exceeds maximum {ENGINE_ARGS_MAX}"
                    ));
                }
                argv.push(hex_decode(hex_arg, ENGINE_ARG_BYTES_MAX)?);
            }
            if argv.is_empty() {
                return Err(format!("empty command line: {line}"));
            }
            if tag == "base" {
                if scenario.base_commands.len() >= ENGINE_COMMANDS_MAX {
                    return Err(format!(
                        "command count exceeds maximum {ENGINE_COMMANDS_MAX}"
                    ));
                }
                scenario.base_commands.push(argv);
            } else {
                if scenario.actions.len() >= ENGINE_COMMANDS_MAX {
                    return Err(format!(
                        "command count exceeds maximum {ENGINE_COMMANDS_MAX}"
                    ));
                }
                scenario.actions.push(EngineAction::Cmd(argv));
            }
            Ok(())
        }
        "key" => {
            let raw = parts
                .next()
                .ok_or_else(|| "missing key name in key line".to_owned())?;
            if parts.next().is_some() {
                return Err(format!("extra tokens in key line: {line}"));
            }
            let key = match KeyCode::parse(raw.as_bytes()) {
                KeyParse::Key(k) => k,
                KeyParse::Unknown => return Err(format!("unknown key: {raw}")),
            };
            scenario.actions.push(EngineAction::Key(key));
            Ok(())
        }
        "mouse" => {
            let rest: Vec<&str> = parts.collect();
            scenario
                .actions
                .push(EngineAction::Mouse(parse_mouse_action(&rest)?));
            Ok(())
        }
        "fact-cursor" => {
            let pid = parse_u32(
                parts
                    .next()
                    .ok_or_else(|| "missing pane in fact-cursor".to_owned())?,
            )?;
            let x = parse_u32(
                parts
                    .next()
                    .ok_or_else(|| "missing x in fact-cursor".to_owned())?,
            )?;
            let y = parse_u32(
                parts
                    .next()
                    .ok_or_else(|| "missing y in fact-cursor".to_owned())?,
            )?;
            let vis_s = parts
                .next()
                .ok_or_else(|| "missing visible in fact-cursor".to_owned())?;
            let visible = match vis_s {
                "0" => false,
                "1" => true,
                other => return Err(format!("invalid visible flag '{other}'")),
            };
            scenario.actions.push(EngineAction::FactCursor {
                pane: pid,
                x,
                y,
                visible,
            });
            Ok(())
        }
        "fact-history" => {
            let pid = parse_u32(
                parts
                    .next()
                    .ok_or_else(|| "missing pane in fact-history".to_owned())?,
            )?;
            let size = parse_u32(
                parts
                    .next()
                    .ok_or_else(|| "missing size in fact-history".to_owned())?,
            )?;
            let copy_offset = parse_u32(
                parts
                    .next()
                    .ok_or_else(|| "missing copy_offset in fact-history".to_owned())?,
            )?;
            let copy_size = parse_u32(
                parts
                    .next()
                    .ok_or_else(|| "missing copy_size in fact-history".to_owned())?,
            )?;
            let in_copy = match parts
                .next()
                .ok_or_else(|| "missing in_copy in fact-history".to_owned())?
            {
                "0" => false,
                "1" => true,
                other => return Err(format!("invalid in_copy flag '{other}'")),
            };
            scenario.actions.push(EngineAction::FactHistory {
                pane: pid,
                size,
                copy_offset,
                copy_size,
                in_copy,
            });
            Ok(())
        }
        other => Err(format!("unknown engine scenario tag: {other}")),
    }
}

fn execute_engine_scenario(scenario: &EngineScenario) -> Result<(Sim, ClientId), String> {
    let limits = Limits {
        sessions: 16,
        windows: 64,
        links: 128,
        panes: 256,
        panes_per_window: 128,
        queue_depth: 128,
    };
    let startup = EngineStartup {
        global_environment: vec![b"TZ=UTC".to_vec()],
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(limits, &startup).map_err(|err| err.to_string())?;
    sim.advance_ms(1_700_000_000_000);

    let width_s = scenario.width.to_string();
    let height_s = scenario.height.to_string();
    run_checked(
        &mut sim,
        None,
        &[
            b"new-session",
            b"-d",
            b"-s",
            b"s0",
            b"-n",
            b"w0",
            b"-x",
            width_s.as_bytes(),
            b"-y",
            height_s.as_bytes(),
            b"sleep 300",
        ],
    )?;

    for cmd in &scenario.base_commands {
        let refs: Vec<&[u8]> = cmd.iter().map(Vec::as_slice).collect();
        run_checked(&mut sim, None, &refs)?;
    }

    let connect = sim.submit_input(Input::ClientConnected {
        name: b"c0",
        tty: b"/dev/pts/0",
        kind: ClientKind::Terminal,
        session: None,
        width: scenario.width,
        height: scenario.height,
        features: TerminalFeatures::UTF8
            .union(TerminalFeatures::RGB)
            .union(TerminalFeatures::HYPERLINKS),
        peer: ClientPeer::ServerOwner,
    });
    let client = match connect.replies.first().map(|r| &r.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => return Err(format!("expected ClientConnected, got {other:?}")),
    };
    run_checked(&mut sim, Some(client), &[b"attach-session", b"-t", b"s0"])?;

    for action in &scenario.actions {
        match action {
            EngineAction::Cmd(cmd) => {
                let refs: Vec<&[u8]> = cmd.iter().map(Vec::as_slice).collect();
                run_checked(&mut sim, None, &refs)?;
            }
            EngineAction::Key(key) => {
                let _ = sim.send_key(client, *key);
            }
            EngineAction::Mouse(event) => {
                let _ = sim.submit_input(Input::Mouse {
                    client,
                    event: *event,
                });
            }
            EngineAction::FactCursor {
                pane,
                x,
                y,
                visible,
            } => {
                let _ = sim.set_pane_cursor(
                    PaneId::new(*pane),
                    PaneCursor {
                        x: *x,
                        y: *y,
                        visible: *visible,
                        ..PaneCursor::default()
                    },
                );
            }
            EngineAction::FactHistory {
                pane,
                size,
                copy_offset,
                copy_size,
                in_copy,
            } => {
                let _ = sim.set_pane_history(
                    PaneId::new(*pane),
                    PaneHistory {
                        size: *size,
                        copy_offset: *copy_offset,
                        copy_size: *copy_size,
                        in_copy: *in_copy,
                        bytes: 0,
                        ..PaneHistory::default()
                    },
                );
            }
        }
    }
    Ok((sim, client))
}

fn run_checked(sim: &mut Sim, client: Option<ClientId>, argv: &[&[u8]]) -> Result<(), String> {
    let step = sim.run_list_as(client, Caller::empty(), argv);
    for reply in &step.replies {
        match &reply.kind {
            ReplyKind::Ok { .. } | ReplyKind::OkRaw { .. } | ReplyKind::ClientConnected { .. } => {}
            ReplyKind::Error { message } => {
                return Err(format!(
                    "command {:?} failed: {}",
                    argv.iter()
                        .map(|a| String::from_utf8_lossy(a).into_owned())
                        .collect::<Vec<_>>(),
                    String::from_utf8_lossy(message)
                ));
            }
            ReplyKind::ExitStatus { status, .. } => {
                return Err(format!("command exited with status {status}"));
            }
            ReplyKind::NotBuilt { reason } => {
                return Err(format!("command not built: {reason}"));
            }
        }
    }
    Ok(())
}

fn write_engine_output<W: Write>(out: &mut W, view: &ClientViewBuffer) -> Result<(), String> {
    write_meta_lines(out, view)?;
    let bar = view.status_bar();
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

    let status_underlays = write_engine_view_grid(out, view)?;
    write_engine_pane_status_lines(out, view, &status_underlays)?;
    write_engine_status_bar_lines(out, view)?;
    write_engine_override(out, view)?;
    write_engine_menu(out, view)?;
    write_engine_popup(out, view)?;
    write_engine_display_panes(out, view)
}

fn write_meta_lines<W: Write>(out: &mut W, view: &ClientViewBuffer) -> Result<(), String> {
    writeln!(
        out,
        "META_CLIENT {} {}",
        view.client_width(),
        view.client_height()
    )
    .map_err(|err| err.to_string())?;
    let vp = view.viewport();
    writeln!(out, "META_OFFSET {} {}", vp.x, vp.y).map_err(|err| err.to_string())?;
    writeln!(
        out,
        "META_BORDER_LINES {}",
        border_lines_name(view.border_options().border_lines)
    )
    .map_err(|err| err.to_string())?;
    write_style_meta(out, "META_BORDER_STYLE", view.border_style())?;
    write_style_meta(out, "META_ACTIVE_BORDER_STYLE", view.active_border_style())?;
    let inside = view.inside_fill();
    write_fill_meta(out, "META_FILL_INSIDE", inside.bytes(), inside.style)?;
    let outside = view.outside_fill();
    write_fill_meta(out, "META_FILL_OUTSIDE", outside.bytes(), outside.style)?;
    for pane in view.panes() {
        write_pane_meta_line(
            out,
            pane.pane.raw(),
            pane.index,
            pane.border_lines,
            pane.border_style,
            pane.active_border_style,
            pane.scrollbar_style,
        )?;
    }
    Ok(())
}

fn write_style_meta<W: Write>(out: &mut W, tag: &str, style: CellStyle) -> Result<(), String> {
    writeln!(
        out,
        "{tag} {} {} {} {:04x}",
        colour_string(style.fg),
        colour_string(style.bg),
        colour_string(style.us),
        style.attrs.bits()
    )
    .map_err(|err| err.to_string())
}

const fn menu_border_lines_name(lines: MenuBorderLines) -> &'static str {
    match lines {
        MenuBorderLines::Single => "single",
        MenuBorderLines::Double => "double",
        MenuBorderLines::Heavy => "heavy",
        MenuBorderLines::Simple => "simple",
        MenuBorderLines::Rounded => "rounded",
        MenuBorderLines::Padded => "padded",
        MenuBorderLines::None => "none",
    }
}

fn write_engine_view_grid<W: Write>(
    out: &mut W,
    view: &ClientViewBuffer,
) -> Result<BTreeMap<u32, Vec<u8>>, String> {
    let width = view.client_width() as usize;
    let height = view.status_bar().window_height as usize;
    let mut grid = vec![vec![b'.'; width]; height];
    let mut border_flags = vec![vec![b'.'; width]; height];
    let mut border_owners = vec![vec![b'.'; width]; height];
    let mut border_owner_exact = vec![vec![crate::BorderOwnerCell::Empty; width]; height];
    let mut border_lines_grid = vec![vec![b'.'; width]; height];
    let mut cell_panes: Vec<Vec<Option<u32>>> = vec![vec![None; width]; height];
    let mut status_underlays: BTreeMap<u32, Vec<u8>> = BTreeMap::new();

    let pane_index_by_id: BTreeMap<u32, u32> = view
        .panes()
        .iter()
        .map(|pane| (pane.pane.raw(), pane.index))
        .collect();

    for run in view.window_view().runs() {
        let row = run.row as usize;
        let start = run.col as usize;
        let end = start + (run.len as usize);
        match &run.kind {
            RunKind::Pane { .. } => grid[row][start..end].fill(b'.'),
            RunKind::Empty => grid[row][start..end].fill(b'E'),
            RunKind::Outside => grid[row][start..end].fill(b'~'),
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
                    Some(idx) => crate::BorderOwnerCell::Pane(idx),
                    None => crate::BorderOwnerCell::Shared,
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

fn write_engine_pane_status_lines<W: Write>(
    out: &mut W,
    view: &ClientViewBuffer,
    status_underlays: &BTreeMap<u32, Vec<u8>>,
) -> Result<(), String> {
    for psv in view.pane_status_lines() {
        let line = &psv.line;
        let underlay = status_underlays
            .get(&psv.pane.raw())
            .map_or(&[][..], Vec::as_slice);
        write!(
            out,
            "PANE_STATUS {} {} {} {} {} {} {} ",
            psv.pane.raw(),
            line.row,
            line.col,
            line.width,
            line.offset,
            line.total_width,
            u8::from(psv.is_active),
        )
        .map_err(|err| err.to_string())?;
        out.write_all(underlay).map_err(|err| err.to_string())?;
        writeln!(out).map_err(|err| err.to_string())?;

        for span in psv.spans() {
            write_span_line(out, "PANE_STATUS_SPAN", psv.pane.raw(), span)
                .map_err(|err| err.to_string())?;
        }
        for range in psv.ranges() {
            writeln!(
                out,
                "PANE_STATUS_RANGE {} {} {} {}",
                psv.pane.raw(),
                range.start,
                range.end,
                format_range_target(&range.target)
            )
            .map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

fn write_engine_status_bar_lines<W: Write>(
    out: &mut W,
    view: &ClientViewBuffer,
) -> Result<(), String> {
    let Some(base_row) = view.status_bar().status_row else {
        return Ok(());
    };
    for (idx_usize, status_buf) in view.status_lines().iter().enumerate() {
        let idx = u32::try_from(idx_usize).expect("status line index fits in u32");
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

fn write_engine_override<W: Write>(out: &mut W, view: &ClientViewBuffer) -> Result<(), String> {
    let (kind_ch, row, area_x, area_width, style) = match view.status_override() {
        StatusBarOverride::None => return Ok(()),
        StatusBarOverride::Message {
            row,
            area_x,
            area_width,
            style,
        } => ('M', row, area_x, area_width, style),
        StatusBarOverride::Prompt {
            row,
            area_x,
            area_width,
            style,
        } => ('P', row, area_x, area_width, style),
    };
    let has_fill = u8::from(view.override_draw().fill().is_some());
    writeln!(
        out,
        "OVERRIDE {kind_ch} {row} {area_x} {area_width} {} {} {} {:04x} {has_fill}",
        colour_string(style.fg),
        colour_string(style.bg),
        colour_string(style.us),
        style.attrs.bits(),
    )
    .map_err(|err| err.to_string())?;
    for span in view.override_draw().span_views() {
        write_span_line(out, "OVERRIDE_SPAN", 0, span).map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn write_engine_menu<W: Write>(out: &mut W, view: &ClientViewBuffer) -> Result<(), String> {
    let Some(menu) = view.menu() else {
        return Ok(());
    };
    let (has_sel, sel) = match menu.selected {
        Some(idx) => (1u8, idx),
        None => (0u8, 0u32),
    };
    writeln!(
        out,
        "MENU {} {} {} {} {} {has_sel} {sel} {} {} {} {:04x} {} {} {} {:04x} {} {} {} {:04x}",
        menu.x,
        menu.y,
        menu.width,
        menu.height,
        menu_border_lines_name(menu.border_lines),
        colour_string(menu.style.fg),
        colour_string(menu.style.bg),
        colour_string(menu.style.us),
        menu.style.attrs.bits(),
        colour_string(menu.selected_style.fg),
        colour_string(menu.selected_style.bg),
        colour_string(menu.selected_style.us),
        menu.selected_style.attrs.bits(),
        colour_string(menu.border_style.fg),
        colour_string(menu.border_style.bg),
        colour_string(menu.border_style.us),
        menu.border_style.attrs.bits(),
    )
    .map_err(|err| err.to_string())?;
    for span in menu.title().span_views() {
        write_span_line(out, "MENU_TITLE_SPAN", 0, span).map_err(|err| err.to_string())?;
    }
    for (idx_usize, row) in menu.rows().iter().enumerate() {
        let idx = u32::try_from(idx_usize).expect("menu row index fits in u32");
        writeln!(
            out,
            "MENU_ROW {idx} {} {} {} {} {} {} {:04x}",
            u8::from(row.is_separator),
            u8::from(row.is_disabled),
            u8::from(row.is_selected),
            colour_string(row.style.fg),
            colour_string(row.style.bg),
            colour_string(row.style.us),
            row.style.attrs.bits(),
        )
        .map_err(|err| err.to_string())?;
        for span in row.spans() {
            write_span_line(out, "MENU_ROW_SPAN", idx, span).map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

fn write_engine_popup<W: Write>(out: &mut W, view: &ClientViewBuffer) -> Result<(), String> {
    let Some(popup) = view.popup() else {
        return Ok(());
    };
    writeln!(
        out,
        "POPUP {} {} {} {} {} {} {} {} {:04x} {} {} {} {:04x}",
        popup.x,
        popup.y,
        popup.width,
        popup.height,
        menu_border_lines_name(popup.border_lines),
        colour_string(popup.style.fg),
        colour_string(popup.style.bg),
        colour_string(popup.style.us),
        popup.style.attrs.bits(),
        colour_string(popup.border_style.fg),
        colour_string(popup.border_style.bg),
        colour_string(popup.border_style.us),
        popup.border_style.attrs.bits(),
    )
    .map_err(|err| err.to_string())?;
    for span in popup.title().span_views() {
        write_span_line(out, "POPUP_TITLE_SPAN", 0, span).map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn write_engine_display_panes<W: Write>(
    out: &mut W,
    view: &ClientViewBuffer,
) -> Result<(), String> {
    let Some(dp) = view.display_panes() else {
        return Ok(());
    };
    let host_pane = view.panes().iter().find(|p| p.pane == dp.pane);
    let (ox, oy) = host_pane.map_or((0i32, 0i32), |p| (p.signed_x, p.signed_y));
    writeln!(
        out,
        "DISPLAY_PANES {} {} {} {} {} {} {} {} {} {} {} {:04x} {} {}",
        dp.pane.raw(),
        dp.source_window.raw(),
        ox,
        oy,
        dp.width,
        dp.height,
        dp.pane_count,
        dp.base_index,
        colour_string(dp.border_style.fg),
        colour_string(dp.border_style.bg),
        colour_string(dp.border_style.us),
        dp.border_style.attrs.bits(),
        colour_string(dp.colour),
        colour_string(dp.active_colour),
    )
    .map_err(|err| err.to_string())?;
    for entry in dp.entries() {
        let key_s = match entry.key {
            Some(ch) => String::from(char::from(ch)),
            None => "-".to_owned(),
        };
        writeln!(
            out,
            "DISPLAY_PANE_ENTRY {} {} {} {} {} {} {} {} {} {} {}",
            entry.pane.raw(),
            entry.number,
            key_s,
            entry.rect.x,
            entry.rect.y,
            entry.rect.width,
            entry.rect.height,
            u8::from(entry.active),
            u8::from(entry.floating),
            colour_string(entry.colour),
            u8::from(entry.has_format()),
        )
        .map_err(|err| err.to_string())?;
        if entry.has_format() {
            for span in entry.format_spans() {
                write_span_line(out, "DISPLAY_PANE_FORMAT_SPAN", entry.number, span)
                    .map_err(|err| err.to_string())?;
            }
        }
    }
    Ok(())
}

fn parse_mouse_action(parts: &[&str]) -> Result<RawMouseEvent, String> {
    match parts {
        [kind, btn, x, y, mods] => {
            let button = parse_mouse_button(btn)?;
            let ev_kind = match *kind {
                "down" => MouseEventKind::Down(button),
                "up" => MouseEventKind::Up(Some(button)),
                "drag" => MouseEventKind::Drag(button),
                other => return Err(format!("unknown button mouse kind: {other}")),
            };
            Ok(RawMouseEvent {
                x: parse_u32(x)?,
                y: parse_u32(y)?,
                kind: ev_kind,
                modifiers: parse_mouse_modifiers(mods)?,
                encoding: MouseEncoding::Sgr,
            })
        }
        [kind, x, y, mods] => {
            let (ev_kind, encoding) = match *kind {
                "move" => (MouseEventKind::Move, MouseEncoding::Sgr),
                "wheel-up" => (MouseEventKind::WheelUp, MouseEncoding::Sgr),
                "wheel-down" => (MouseEventKind::WheelDown, MouseEncoding::Sgr),
                "up-x10" => (MouseEventKind::Up(None), MouseEncoding::Legacy),
                other => return Err(format!("unknown mouse kind: {other}")),
            };
            Ok(RawMouseEvent {
                x: parse_u32(x)?,
                y: parse_u32(y)?,
                kind: ev_kind,
                modifiers: parse_mouse_modifiers(mods)?,
                encoding,
            })
        }
        _ => Err(format!("invalid mouse line: {parts:?}")),
    }
}

fn parse_mouse_button(token: &str) -> Result<MouseButton, String> {
    match token {
        "1" => Ok(MouseButton::Button1),
        "2" => Ok(MouseButton::Button2),
        "3" => Ok(MouseButton::Button3),
        "6" => Ok(MouseButton::Button6),
        "7" => Ok(MouseButton::Button7),
        "8" => Ok(MouseButton::Button8),
        "9" => Ok(MouseButton::Button9),
        "10" => Ok(MouseButton::Button10),
        "11" => Ok(MouseButton::Button11),
        other => Err(format!("unknown mouse button: {other}")),
    }
}

fn parse_mouse_modifiers(token: &str) -> Result<MouseModifiers, String> {
    if token == "-" || token == "none" {
        return Ok(MouseModifiers::NONE);
    }
    let mut mods = MouseModifiers::NONE;
    for part in token.split('+') {
        match part {
            "shift" => mods = mods.union(MouseModifiers::SHIFT),
            "meta" => mods = mods.union(MouseModifiers::META),
            "ctrl" => mods = mods.union(MouseModifiers::CTRL),
            other => return Err(format!("unknown mouse modifier: {other}")),
        }
    }
    Ok(mods)
}
