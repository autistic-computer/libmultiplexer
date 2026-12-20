mod scene;

use std::{
    env,
    ffi::OsString,
    fmt,
    fs::OpenOptions,
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    process,
};

use multiplexer_layout::{
    CellSpec, Change, FocusPolicy, LAYOUT_DEPTH_MAX, LAYOUT_INPUT_BYTES_MAX, Layout, LayoutError,
    PaneKey, Preset, PresetOptions, QuirkFix, RotateDirection, SizeSpec, SplitAxis, SplitSide,
    WINDOW_PANES_MAX, WINDOW_SIZE_MAX, is_json_layout_bytes,
};

const DRIVER_LINE_BYTES_MAX: usize = 1_048_576;
const LOAD_CELLS_MAX: usize = 8_192;

const _: () = assert!(DRIVER_LINE_BYTES_MAX >= LAYOUT_INPUT_BYTES_MAX + 64);

pub(crate) struct DriverState {
    pub(crate) layout: Layout,
    focus_policy: FocusPolicy,
    differences_log: Option<OsString>,
}

impl DriverState {
    fn new(differences_log: Option<OsString>) -> Self {
        let layout = Layout::try_new(PaneKey::new(0), 80, 24).expect("80x24 is valid");
        Self {
            layout,
            focus_policy: FocusPolicy::Detach,
            differences_log,
        }
    }

    pub(crate) fn log_differences(&self, raw: &[u8], fixes: &[QuirkFix]) {
        let Some(path) = &self.differences_log else {
            return;
        };
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
            return;
        };
        let mut line = String::from("{\"request\":\"");
        append_json_escaped(&mut line, raw);
        line.push_str("\",\"quirks\":[");
        for (idx, fix) in fixes.iter().enumerate() {
            if idx > 0 {
                line.push(',');
            }
            line.push('"');
            line.push_str(fix.id());
            line.push('"');
        }
        line.push_str("]}\n");
        let _ = file.write_all(line.as_bytes());
    }
}

pub(crate) fn append_json_escaped(out: &mut String, raw: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for &byte in raw {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(char::from(byte)),
            other => {
                out.push_str("\\u00");
                out.push(char::from(DIGITS[usize::from(other >> 4)]));
                out.push(char::from(DIGITS[usize::from(other & 0x0f)]));
            }
        }
    }
}

struct PaneGeometry<'a>(&'a Layout);

impl fmt::Display for PaneGeometry<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, entry) in self.0.panes().into_iter().enumerate() {
            let sx = i32::from_ne_bytes(entry.rect.x.to_ne_bytes());
            let sy = i32::from_ne_bytes(entry.rect.y.to_ne_bytes());
            write!(
                f,
                " {index}:{}:{sx}:{sy}:{}:{}",
                entry.pane.raw(),
                entry.rect.width,
                entry.rect.height
            )?;
        }
        Ok(())
    }
}

fn render_geometry(status: &str, layout: &Layout, error: Option<&[u8]>) -> Vec<u8> {
    let tiled = if layout.is_well_formed() {
        "tiled"
    } else {
        "broken"
    };
    let head = format!(
        "{status} {tiled} {}{}",
        layout.dump_v1(),
        PaneGeometry(layout)
    );
    let mut out = head.into_bytes();
    if let Some(err) = error
        && !err.is_empty()
    {
        out.push(b'\t');
        out.extend_from_slice(err);
    }
    out.push(b'\n');
    out
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

pub(crate) fn parse_axis(word: &str) -> Option<SplitAxis> {
    match word {
        "h" => Some(SplitAxis::LeftRight),
        "v" => Some(SplitAxis::TopBottom),
        _ => None,
    }
}

pub(crate) fn parse_side(word: &str) -> Option<SplitSide> {
    match word {
        "a" => Some(SplitSide::After),
        "b" => Some(SplitSide::Before),
        _ => None,
    }
}

fn is_ascii_digits(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit())
}

pub(crate) fn parse_u32(word: &str) -> Option<u32> {
    if !is_ascii_digits(word) {
        return None;
    }
    word.parse::<u32>().ok()
}

fn parse_usize(word: &str) -> Option<usize> {
    if !is_ascii_digits(word) {
        return None;
    }
    word.parse::<usize>().ok()
}

pub(crate) fn parse_i64_signed(word: &str) -> Option<i64> {
    let digits = word.strip_prefix('-').unwrap_or(word);
    if !is_ascii_digits(digits) {
        return None;
    }
    word.parse::<i64>().ok()
}

enum NatU32 {
    InRange(u32),
    Overflow,
}

fn parse_nat_u32(word: &str) -> Option<NatU32> {
    if !is_ascii_digits(word) {
        return None;
    }
    match word.parse::<u32>() {
        Ok(val) => Some(NatU32::InRange(val)),
        Err(_) => Some(NatU32::Overflow),
    }
}

enum TargetPane {
    Key(PaneKey),
    OutOfRange,
}

impl TargetPane {
    const fn into_option(self) -> Option<PaneKey> {
        match self {
            Self::Key(key) => Some(key),
            Self::OutOfRange => None,
        }
    }
}

fn parse_target_pane(word: &str) -> Option<TargetPane> {
    match parse_nat_u32(word)? {
        NatU32::InRange(id) => Some(TargetPane::Key(PaneKey::new(id))),
        NatU32::Overflow => Some(TargetPane::OutOfRange),
    }
}

fn parse_size(word: &str) -> Option<SizeSpec> {
    if let Some(rest) = word.strip_prefix('c') {
        Some(SizeSpec::Cells(parse_u32(rest)?))
    } else if let Some(rest) = word.strip_prefix('p') {
        Some(SizeSpec::Percent(parse_u32(rest)?))
    } else {
        None
    }
}

fn refit_manual(layout: &mut Layout) {
    if let Some((width, height)) = layout.manual_size() {
        let report = layout.resize_window(width, height);
        assert!(report.result.is_ok(), "stored manual size must be valid");
    }
}

fn resize_size_error(layout: &Layout, axis: SplitAxis, size: SizeSpec) -> Option<&'static [u8]> {
    let extent = match axis {
        SplitAxis::LeftRight => layout.width(),
        SplitAxis::TopBottom => layout.height(),
    };
    let too_large = match size {
        SizeSpec::Cells(n) => n > WINDOW_SIZE_MAX,
        SizeSpec::Percent(pct) => {
            pct > 1_000 || (u64::from(extent) * u64::from(pct)) / 100 > u64::from(WINDOW_SIZE_MAX)
        }
    };
    if !too_large {
        return None;
    }
    Some(match axis {
        SplitAxis::LeftRight => b"width too large",
        SplitAxis::TopBottom => b"height too large",
    })
}

pub(crate) enum ParsedSizeArg {
    Default,
    Explicit(SizeSpec),
}

pub(crate) fn parse_opt_size(word: &str) -> Option<ParsedSizeArg> {
    if word == "-" {
        Some(ParsedSizeArg::Default)
    } else {
        parse_size(word).map(ParsedSizeArg::Explicit)
    }
}

impl ParsedSizeArg {
    pub(crate) const fn into_option(self) -> Option<SizeSpec> {
        match self {
            Self::Default => None,
            Self::Explicit(spec) => Some(spec),
        }
    }
}

fn parse_cell_tokens(tokens: &[&str]) -> Option<(CellSpec, usize)> {
    enum Frame {
        Node {
            axis: SplitAxis,
            width: u32,
            height: u32,
            remaining: usize,
            children: Vec<CellSpec>,
        },
    }
    let mut cursor = 0_usize;
    let mut total_cells = 0_usize;
    let mut pending_children = 0_usize;
    let mut stack: Vec<Frame> = Vec::new();
    loop {
        if !stack.is_empty() {
            pending_children -= 1;
        }
        total_cells += 1;
        if total_cells > LOAD_CELLS_MAX {
            return None;
        }
        let tag = *tokens.get(cursor)?;
        let built = match tag {
            "p" => {
                let id = parse_u32(tokens.get(cursor + 1)?)?;
                let sx = parse_u32(tokens.get(cursor + 2)?)?;
                let sy = parse_u32(tokens.get(cursor + 3)?)?;
                cursor += 4;
                Some(CellSpec::Pane {
                    pane: PaneKey::new(id),
                    width: sx,
                    height: sy,
                })
            }
            "n" => {
                let axis = parse_axis(tokens.get(cursor + 1)?)?;
                let sx = parse_u32(tokens.get(cursor + 2)?)?;
                let sy = parse_u32(tokens.get(cursor + 3)?)?;
                let count = parse_usize(tokens.get(cursor + 4)?)?;
                cursor += 5;
                if count == 0 {
                    Some(CellSpec::Node {
                        axis,
                        width: sx,
                        height: sy,
                        children: Vec::new(),
                    })
                } else {
                    if stack.len() + 1 >= LAYOUT_DEPTH_MAX {
                        return None;
                    }
                    let new_pending = pending_children.checked_add(count)?;
                    if total_cells.checked_add(new_pending)? > LOAD_CELLS_MAX {
                        return None;
                    }
                    let remaining_tokens = tokens.len().checked_sub(cursor)?;
                    if new_pending > remaining_tokens / 4 {
                        return None;
                    }
                    pending_children = new_pending;
                    stack.push(Frame::Node {
                        axis,
                        width: sx,
                        height: sy,
                        remaining: count,
                        children: Vec::with_capacity(count),
                    });
                    None
                }
            }
            _ => return None,
        };
        let Some(mut node) = built else {
            continue;
        };
        loop {
            let Some(Frame::Node {
                remaining,
                children,
                ..
            }) = stack.last_mut()
            else {
                return Some((node, cursor));
            };
            children.push(node);
            *remaining -= 1;
            if *remaining > 0 {
                break;
            }
            let Some(Frame::Node {
                axis,
                width,
                height,
                children,
                ..
            }) = stack.pop()
            else {
                unreachable!();
            };
            node = CellSpec::Node {
                axis,
                width,
                height,
                children,
            };
        }
    }
}

fn c_prefix(raw: &[u8]) -> &[u8] {
    match raw.iter().position(|&b| b == 0) {
        Some(end) => &raw[..end],
        None => raw,
    }
}

fn handle_select_layout(state: &mut DriverState, raw: &[u8], arg: &[u8]) -> Vec<u8> {
    let report = state.layout.select_layout_tiled(arg);
    if !report.fixes().is_empty() {
        state.log_differences(raw, report.fixes());
        return render_geometry("outside", &state.layout, None);
    }
    match report.result {
        Ok(Change::Applied) => render_geometry("ok", &state.layout, None),
        Err(LayoutError::UnsupportedFloating) => render_geometry("outside", &state.layout, None),
        Err(LayoutError::InvalidLayoutMessage(cause)) if is_json_layout_bytes(arg) => {
            let mut full = Vec::with_capacity(cause.len() + 2 + arg.len());
            full.extend_from_slice(&cause);
            full.extend_from_slice(b": ");
            full.extend_from_slice(c_prefix(arg));
            render_geometry("noop", &state.layout, Some(&full))
        }
        Ok(Change::Noop) | Err(_) => {
            if !is_json_layout_bytes(arg) {
                refit_manual(&mut state.layout);
            }
            render_geometry("noop", &state.layout, None)
        }
    }
}

fn handle_command(
    state: &mut DriverState,
    raw: &[u8],
    words: &[&str],
) -> Result<Option<Vec<u8>>, String> {
    let line_text = String::from_utf8_lossy(raw);
    match words {
        ["detached", "on"] => {
            state.focus_policy = FocusPolicy::Detach;
            Ok(Some(render_geometry("ok", &state.layout, None)))
        }
        ["detached", "off"] => {
            state.focus_policy = FocusPolicy::Attach;
            Ok(Some(render_geometry("ok", &state.layout, None)))
        }
        ["select", id_str] => {
            let target =
                parse_target_pane(id_str).ok_or_else(|| format!("bad select: {line_text}"))?;
            let status = match target {
                TargetPane::Key(pane) => {
                    if state.layout.select_pane(pane).into_result() == Ok(Change::Applied) {
                        "ok"
                    } else {
                        "noop"
                    }
                }
                TargetPane::OutOfRange => "noop",
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        ["focus", active_str, rest @ ..] => {
            let active = parse_u32(active_str).ok_or_else(|| format!("bad focus: {line_text}"))?;
            let max_panes = usize::try_from(WINDOW_PANES_MAX).expect("WINDOW_PANES_MAX fits usize");
            if rest.len() >= max_panes {
                return Err(format!("bad focus: {line_text}"));
            }
            let mut last = Vec::with_capacity(rest.len());
            for item in rest {
                let pid = parse_u32(item).ok_or_else(|| format!("bad focus: {line_text}"))?;
                last.push(PaneKey::new(pid));
            }
            state
                .layout
                .set_focus(PaneKey::new(active), &last)
                .map_err(|err| format!("bad focus: {err}"))?;
            Ok(Some(render_geometry("ok", &state.layout, None)))
        }
        ["json", base_str] => {
            let base = parse_u32(base_str).ok_or_else(|| format!("bad json: {line_text}"))?;
            let reply = match state.layout.dump_v2(base) {
                Some(json) => format!("json {}\n", hex_encode(json.as_bytes())),
                None => "json none\n".to_owned(),
            };
            Ok(Some(reply.into_bytes()))
        }
        ["init", width_str, height_str] => {
            let width = parse_u32(width_str).ok_or_else(|| format!("bad init: {line_text}"))?;
            let height = parse_u32(height_str).ok_or_else(|| format!("bad init: {line_text}"))?;
            state.layout = Layout::try_new(PaneKey::new(0), width, height)
                .map_err(|err| format!("bad init: {err}"))?;
            Ok(Some(render_geometry("ok", &state.layout, None)))
        }
        ["next", next_str] => {
            let next = parse_target_pane(next_str)
                .ok_or_else(|| format!("bad next: {line_text}"))?
                .into_option();
            state
                .layout
                .set_next_pane_key(next)
                .map_err(|err| format!("bad next: {err}"))?;
            Ok(Some(render_geometry("ok", &state.layout, None)))
        }
        ["preset-options", mw, mh, ow, oh, max_cols_str] => {
            let max_columns = parse_u32(max_cols_str)
                .ok_or_else(|| format!("bad preset options: {line_text}"))?;
            let main_width = parse_opt_size(mw)
                .ok_or_else(|| format!("bad preset options: {line_text}"))?
                .into_option();
            let main_height = parse_opt_size(mh)
                .ok_or_else(|| format!("bad preset options: {line_text}"))?
                .into_option();
            let other_width = parse_opt_size(ow)
                .ok_or_else(|| format!("bad preset options: {line_text}"))?
                .into_option();
            let other_height = parse_opt_size(oh)
                .ok_or_else(|| format!("bad preset options: {line_text}"))?
                .into_option();
            state.layout.set_preset_options(PresetOptions {
                main_width,
                main_height,
                other_width,
                other_height,
                max_columns,
            });
            Ok(Some(render_geometry("ok", &state.layout, None)))
        }
        ["load", next_str, msx, msy, tokens @ ..] => {
            let next = parse_target_pane(next_str)
                .ok_or_else(|| format!("bad load: {line_text}"))?
                .into_option();
            let manual = match (*msx, *msy) {
                ("-", "-") => None,
                (w_str, h_str) => {
                    let w = parse_u32(w_str).ok_or_else(|| format!("bad load: {line_text}"))?;
                    let h = parse_u32(h_str).ok_or_else(|| format!("bad load: {line_text}"))?;
                    Some((w, h))
                }
            };
            let (root, used) =
                parse_cell_tokens(tokens).ok_or_else(|| format!("bad load: {line_text}"))?;
            let rest = &tokens[used..];
            let max_panes = usize::try_from(WINDOW_PANES_MAX).expect("WINDOW_PANES_MAX fits usize");
            let order = match rest {
                [] => None,
                ["order", ids @ ..] => {
                    if ids.len() > max_panes {
                        return Err(format!("bad pane order: {line_text}"));
                    }
                    let mut parsed = Vec::with_capacity(ids.len());
                    for id_str in ids {
                        let id = parse_u32(id_str)
                            .ok_or_else(|| format!("bad pane order: {line_text}"))?;
                        parsed.push(PaneKey::new(id));
                    }
                    Some(parsed)
                }
                _ => return Err(format!("bad load: {line_text}")),
            };
            state.layout = Layout::from_tree(&root, next, manual, order.as_deref())
                .map_err(|err| format!("bad load: {err}"))?;
            Ok(Some(render_geometry("ok", &state.layout, None)))
        }
        ["next-layout"] => {
            let report = state.layout.select_next_preset();
            if !report.fixes().is_empty() {
                state.log_differences(raw, report.fixes());
                return Ok(Some(render_geometry("outside", &state.layout, None)));
            }
            let status = if report.result.is_ok() {
                "ok"
            } else {
                refit_manual(&mut state.layout);
                "noop"
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        ["previous-layout"] => {
            let report = state.layout.select_previous_preset();
            if !report.fixes().is_empty() {
                state.log_differences(raw, report.fixes());
                return Ok(Some(render_geometry("outside", &state.layout, None)));
            }
            let status = if report.result.is_ok() {
                "ok"
            } else {
                refit_manual(&mut state.layout);
                "noop"
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        ["select-layout"] => {
            let had_preset = state.layout.last_preset().is_some();
            let report = state.layout.repeat_last_preset();
            if !report.fixes().is_empty() {
                state.log_differences(raw, report.fixes());
                return Ok(Some(render_geometry("outside", &state.layout, None)));
            }
            let status = if report.result == Ok(Change::Applied) {
                "ok"
            } else {
                if had_preset {
                    refit_manual(&mut state.layout);
                }
                "noop"
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        _ => {
            if raw.starts_with(b"scene-")
                && let Some(reply) = scene::handle_scene_command(state, raw, words, &line_text)?
            {
                return Ok(Some(reply));
            }
            if let Some(arg) = raw.strip_prefix(b"select-layout ") {
                return Ok(Some(handle_select_layout(state, raw, arg)));
            }
            handle_layout_cmd(state, raw, words, &line_text)
        }
    }
}

fn handle_layout_cmd(
    state: &mut DriverState,
    raw: &[u8],
    words: &[&str],
    line_text: &str,
) -> Result<Option<Vec<u8>>, String> {
    match words {
        ["split", id_str, dir_str, side_str, spec_str] => {
            let target =
                parse_target_pane(id_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let axis = parse_axis(dir_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let side = parse_side(side_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let spec = parse_opt_size(spec_str)
                .ok_or_else(|| format!("bad command: {line_text}"))?
                .into_option();
            let TargetPane::Key(pane) = target else {
                refit_manual(&mut state.layout);
                return Ok(Some(render_geometry("noop", &state.layout, None)));
            };
            let report = state
                .layout
                .split_pane(pane, axis, side, spec, state.focus_policy);
            if !report.fixes().is_empty() {
                state.log_differences(raw, report.fixes());
                return Ok(Some(render_geometry("outside", &state.layout, None)));
            }
            let status = if report.result.is_ok() {
                "ok"
            } else {
                refit_manual(&mut state.layout);
                "noop"
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        ["splitfull", dir_str, side_str, spec_str] => {
            let axis = parse_axis(dir_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let side = parse_side(side_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let spec = parse_opt_size(spec_str)
                .ok_or_else(|| format!("bad command: {line_text}"))?
                .into_option();
            let report = state
                .layout
                .split_full(axis, side, spec, state.focus_policy);
            if !report.fixes().is_empty() {
                state.log_differences(raw, report.fixes());
                return Ok(Some(render_geometry("outside", &state.layout, None)));
            }
            if report.result.is_ok() {
                Ok(Some(render_geometry("ok", &state.layout, None)))
            } else {
                refit_manual(&mut state.layout);
                Ok(Some(render_geometry(
                    "noop",
                    &state.layout,
                    Some(b"no space for a new pane"),
                )))
            }
        }
        ["resize", id_str, dir_str, delta_str] => {
            let target =
                parse_target_pane(id_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let axis = parse_axis(dir_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let delta =
                parse_i64_signed(delta_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let TargetPane::Key(pane) = target else {
                refit_manual(&mut state.layout);
                return Ok(Some(render_geometry("noop", &state.layout, None)));
            };
            let status = if state.layout.resize_pane(pane, axis, delta).into_result()
                == Ok(Change::Applied)
            {
                "ok"
            } else {
                refit_manual(&mut state.layout);
                "noop"
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        ["resizeto", id_str, dir_str, size_str] => {
            let target =
                parse_target_pane(id_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let axis = parse_axis(dir_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let size = parse_size(size_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let TargetPane::Key(pane) = target else {
                let err = resize_size_error(&state.layout, axis, size);
                refit_manual(&mut state.layout);
                return Ok(Some(render_geometry("noop", &state.layout, err)));
            };
            match state.layout.resize_pane_to(pane, axis, size).into_result() {
                Ok(Change::Applied) => Ok(Some(render_geometry("ok", &state.layout, None))),
                Err(LayoutError::WidthTooLarge) => {
                    refit_manual(&mut state.layout);
                    Ok(Some(render_geometry(
                        "noop",
                        &state.layout,
                        Some(b"width too large"),
                    )))
                }
                Err(LayoutError::HeightTooLarge) => {
                    refit_manual(&mut state.layout);
                    Ok(Some(render_geometry(
                        "noop",
                        &state.layout,
                        Some(b"height too large"),
                    )))
                }
                Ok(Change::Noop) | Err(_) => {
                    refit_manual(&mut state.layout);
                    Ok(Some(render_geometry("noop", &state.layout, None)))
                }
            }
        }
        ["kill", id_str] => {
            let target =
                parse_target_pane(id_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let TargetPane::Key(pane) = target else {
                refit_manual(&mut state.layout);
                return Ok(Some(render_geometry("noop", &state.layout, None)));
            };
            let status = if state.layout.kill_pane(pane).into_result() == Ok(Change::Applied) {
                "ok"
            } else {
                refit_manual(&mut state.layout);
                "noop"
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        ["window", width_str, height_str] => {
            let width =
                parse_nat_u32(width_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let height =
                parse_nat_u32(height_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let status = match (width, height) {
                (NatU32::InRange(w), NatU32::InRange(h))
                    if state.layout.resize_window(w, h).into_result() == Ok(Change::Applied) =>
                {
                    "ok"
                }
                _ => "noop",
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        ["swap", src_str, dst_str] => {
            let src =
                parse_target_pane(src_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let dst =
                parse_target_pane(dst_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let (TargetPane::Key(src_pane), TargetPane::Key(dst_pane)) = (src, dst) else {
                refit_manual(&mut state.layout);
                return Ok(Some(render_geometry("noop", &state.layout, None)));
            };
            let status = if state
                .layout
                .swap_panes(src_pane, dst_pane, state.focus_policy)
                .into_result()
                == Ok(Change::Applied)
            {
                "ok"
            } else {
                refit_manual(&mut state.layout);
                "noop"
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        ["rotate", dir_str] => {
            let dir = match *dir_str {
                "U" => RotateDirection::Up,
                "D" => RotateDirection::Down,
                _ => return Err(format!("bad command: {line_text}")),
            };
            let _ = state.layout.rotate(dir);
            Ok(Some(render_geometry("ok", &state.layout, None)))
        }
        ["preset", name] => {
            let preset = Preset::lookup(name).ok_or_else(|| format!("bad command: {line_text}"))?;
            let report = state.layout.select_preset(preset);
            if !report.fixes().is_empty() {
                state.log_differences(raw, report.fixes());
                return Ok(Some(render_geometry("outside", &state.layout, None)));
            }
            let status = if report.result.is_ok() {
                "ok"
            } else {
                refit_manual(&mut state.layout);
                "noop"
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        ["spread", id_str] => {
            let target =
                parse_target_pane(id_str).ok_or_else(|| format!("bad command: {line_text}"))?;
            let TargetPane::Key(pane) = target else {
                refit_manual(&mut state.layout);
                return Ok(Some(render_geometry("noop", &state.layout, None)));
            };
            let report = state.layout.spread(pane);
            if !report.fixes().is_empty() {
                state.log_differences(raw, report.fixes());
                return Ok(Some(render_geometry("outside", &state.layout, None)));
            }
            let status = if report.result == Ok(Change::Applied) {
                "ok"
            } else {
                refit_manual(&mut state.layout);
                "noop"
            };
            Ok(Some(render_geometry(status, &state.layout, None)))
        }
        _ => Err(format!("bad command: {line_text}")),
    }
}

fn step_line(state: &mut DriverState, raw: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let line_lossy = String::from_utf8_lossy(raw);
    let trimmed = line_lossy.trim_ascii();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let words: Vec<&str> = trimmed.split(' ').filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return Ok(Some(render_geometry("noop", &state.layout, None)));
    }
    handle_command(state, raw, &words)
}

fn main() {
    let differences_log = env::var_os("MUX_DIFFERENCES_LOG");
    let mut state = DriverState::new(differences_log);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    let mut buf = Vec::new();
    let max_read = u64::try_from(DRIVER_LINE_BYTES_MAX + 2).expect("line limit fits u64");
    loop {
        buf.clear();
        let read = match reader.by_ref().take(max_read).read_until(b'\n', &mut buf) {
            Ok(n) => n,
            Err(err) => {
                eprintln!("read error: {err}");
                process::exit(1);
            }
        };
        if read == 0 {
            break;
        }
        let had_newline = buf.last() == Some(&b'\n');
        if had_newline {
            buf.pop();
        }
        if buf.len() > DRIVER_LINE_BYTES_MAX {
            eprintln!("line exceeds maximum length of {DRIVER_LINE_BYTES_MAX} bytes");
            process::exit(1);
        }
        match step_line(&mut state, &buf) {
            Ok(Some(reply)) => {
                if let Err(err) = writer.write_all(&reply).and_then(|()| writer.flush()) {
                    eprintln!("write error: {err}");
                    process::exit(1);
                }
            }
            Ok(None) => {}
            Err(msg) => {
                eprintln!("{msg}");
                process::exit(1);
            }
        }
    }
}
