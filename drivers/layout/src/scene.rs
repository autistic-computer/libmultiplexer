use std::fmt::Write as _;

use multiplexer_layout::{
    FloatPaneSpec, FloatingBorder, FloatingMoveSpec, FloatingPaneSpec, FloatingPlacement,
    FocusPolicy, Layout, LayoutError, ModalPolicy, OperationReport, OverZoomPolicy, PaneKey,
    PositionSpec, Preset, ResizeAnchor, RotateDirection, SplitAxis, SplitOptions, SplitScope,
    ZOrderMove, ZoomPolicy,
};

use crate::{
    DriverState, append_json_escaped, parse_axis, parse_i64_signed, parse_opt_size, parse_side,
    parse_u32,
};

fn parse_i32_signed(word: &str) -> Option<i32> {
    let digits = word.strip_prefix('-').unwrap_or(word);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    word.parse::<i32>().ok()
}

fn parse_target(layout: &Layout, word: &str) -> Option<PaneKey> {
    if word == "active" {
        return Some(layout.active_pane());
    }
    let clean = word.strip_prefix('%').unwrap_or(word);
    parse_u32(clean).map(PaneKey::new)
}

enum ParsedPosArg {
    Default,
    Explicit(PositionSpec),
}

impl ParsedPosArg {
    const fn into_option(self) -> Option<PositionSpec> {
        match self {
            Self::Default => None,
            Self::Explicit(spec) => Some(spec),
        }
    }
}

fn parse_opt_pos(word: &str) -> Option<ParsedPosArg> {
    if word == "-" {
        return Some(ParsedPosArg::Default);
    }
    if let Some(rest) = word.strip_prefix('c') {
        return parse_i32_signed(rest).map(|n| ParsedPosArg::Explicit(PositionSpec::Cells(n)));
    }
    if let Some(rest) = word.strip_prefix('p') {
        return parse_u32(rest).map(|n| ParsedPosArg::Explicit(PositionSpec::Percent(n)));
    }
    None
}

fn parse_border(word: &str) -> Option<FloatingBorder> {
    match word {
        "bordered" => Some(FloatingBorder::Bordered),
        "none" => Some(FloatingBorder::None),
        _ => None,
    }
}

fn parse_modal(word: &str) -> Option<ModalPolicy> {
    match word {
        "regular" => Some(ModalPolicy::Regular),
        "modal" => Some(ModalPolicy::Modal),
        _ => None,
    }
}

fn parse_over_zoom(word: &str) -> Option<OverZoomPolicy> {
    match word {
        "hide" => Some(OverZoomPolicy::HiddenWhenZoomed),
        "over" => Some(OverZoomPolicy::FloatOverZoom),
        _ => None,
    }
}

fn parse_focus(word: &str) -> Option<FocusPolicy> {
    match word {
        "attach" => Some(FocusPolicy::Attach),
        "detach" => Some(FocusPolicy::Detach),
        _ => None,
    }
}

fn parse_zoom(word: &str) -> Option<ZoomPolicy> {
    match word {
        "unzoom" => Some(ZoomPolicy::Unzoom),
        "preserve" => Some(ZoomPolicy::Preserve),
        _ => None,
    }
}

fn parse_scope(word: &str) -> Option<SplitScope> {
    match word {
        "target" => Some(SplitScope::Target),
        "full" => Some(SplitScope::Full),
        _ => None,
    }
}

fn parse_direction(word: &str) -> Option<RotateDirection> {
    match word {
        "U" => Some(RotateDirection::Up),
        "D" => Some(RotateDirection::Down),
        _ => None,
    }
}

fn parse_adjustment(word: &str) -> Option<(SplitAxis, i64, ResizeAnchor)> {
    let mut parts = word.split(':');
    let axis = parse_axis(parts.next()?)?;
    let delta = parse_i64_signed(parts.next()?)?;
    let anchor = match parts.next()? {
        "s" => ResizeAnchor::Start,
        "e" => ResizeAnchor::End,
        _ => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((axis, delta, anchor))
}

fn render_scene_reply<T>(
    state: &DriverState,
    raw: &[u8],
    report: OperationReport<T>,
) -> Result<Vec<u8>, String> {
    if let Err(inv) = state.layout.check_invariants() {
        return Err(format!("layout invariant violated: {inv}"));
    }
    if !report.fixes().is_empty() {
        state.log_differences(raw, report.fixes());
        let id = report.fixes()[0].id();
        let detail = match report.result {
            Ok(_) => "ok".to_owned(),
            Err(err) => err.to_string(),
        };
        return Ok(format!("fix {id}\t{detail}\n").into_bytes());
    }
    match report.result {
        Ok(_) => Ok(b"ok\n".to_vec()),
        Err(LayoutError::InvalidLayoutMessage(bytes)) => {
            let mut out = b"err ".to_vec();
            out.extend_from_slice(&bytes);
            out.push(b'\n');
            Ok(out)
        }
        Err(err) => Ok(format!("err {err}\n").into_bytes()),
    }
}

fn render_scene_state(layout: &Layout) -> Result<Vec<u8>, String> {
    if let Err(inv) = layout.check_invariants() {
        return Err(format!("layout invariant violated: {inv}"));
    }
    let mut out = String::from("{\"window_zoomed_flag\":");
    out.push(if layout.is_zoomed() { '1' } else { '0' });
    out.push_str(",\"window_layout\":\"");
    let saved = layout.dump_v2(0).unwrap_or_default();
    append_json_escaped(&mut out, saved.as_bytes());
    out.push_str("\",\"window_visible_layout\":\"");
    let visible = layout.dump_visible_v2(0).unwrap_or_default();
    append_json_escaped(&mut out, visible.as_bytes());
    out.push_str("\",\"panes\":[");
    for (idx, pane) in layout.pane_states().into_iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write!(
            out,
            "{{\"pane_id\":\"%{}\",\"pane_left\":{},\"pane_top\":{},\"pane_width\":{},\"pane_height\":{},\"pane_unzoomed_width\":{},\"pane_unzoomed_height\":{},\"pane_floating_flag\":{},\"pane_modal_flag\":{},\"pane_z\":{},\"pane_active\":{}}}",
            pane.pane.raw(),
            pane.rect.x,
            pane.rect.y,
            pane.rect.width,
            pane.rect.height,
            pane.unzoomed_width,
            pane.unzoomed_height,
            u8::from(pane.floating),
            u8::from(pane.modal),
            pane.z_index,
            u8::from(pane.active),
        )
        .map_err(|err| err.to_string())?;
    }
    out.push_str("]}\n");
    Ok(out.into_bytes())
}

pub(crate) fn handle_scene_command(
    state: &mut DriverState,
    raw: &[u8],
    words: &[&str],
    line_text: &str,
) -> Result<Option<Vec<u8>>, String> {
    if let Some(arg) = raw.strip_prefix(b"scene-select-layout ") {
        let report = state.layout.select_layout(arg);
        return render_scene_reply(state, raw, report).map(Some);
    }
    match words {
        ["scene-state"] => render_scene_state(&state.layout).map(Some),
        ["scene-init", w_str, h_str] => {
            let w = parse_u32(w_str).ok_or_else(|| format!("bad scene-init: {line_text}"))?;
            let h = parse_u32(h_str).ok_or_else(|| format!("bad scene-init: {line_text}"))?;
            state.layout = Layout::try_new(PaneKey::new(0), w, h)
                .map_err(|err| format!("bad scene-init: {err}"))?;
            Ok(Some(b"ok\n".to_vec()))
        }
        ["scene-next-id", next_str] => {
            let next =
                parse_u32(next_str).ok_or_else(|| format!("bad scene-next-id: {line_text}"))?;
            state
                .layout
                .set_next_pane_key(Some(PaneKey::new(next)))
                .map_err(|err| format!("bad scene-next-id: {err}"))?;
            Ok(Some(b"ok\n".to_vec()))
        }
        [
            "scene-new-pane",
            tgt,
            w,
            h,
            x,
            y,
            border,
            modal,
            over,
            focus,
            zoom,
        ] => handle_scene_new_pane(
            state,
            raw,
            line_text,
            [tgt, w, h, x, y, border, modal, over, focus, zoom],
        ),
        [
            "scene-split",
            tgt,
            axis,
            side,
            scope,
            extent,
            focus,
            zoom,
            border,
        ] => handle_scene_split(
            state,
            raw,
            line_text,
            [tgt, axis, side, scope, extent, focus, zoom, border],
        ),
        ["scene-move", tgt, x, y, dx, dy] => {
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-move: {line_text}"))?;
            let px = parse_opt_pos(x)
                .ok_or_else(|| format!("bad scene-move: {line_text}"))?
                .into_option();
            let py = parse_opt_pos(y)
                .ok_or_else(|| format!("bad scene-move: {line_text}"))?
                .into_option();
            let ddx = parse_i32_signed(dx).ok_or_else(|| format!("bad scene-move: {line_text}"))?;
            let ddy = parse_i32_signed(dy).ok_or_else(|| format!("bad scene-move: {line_text}"))?;
            let report = state.layout.move_floating_pane(
                target,
                FloatingMoveSpec {
                    x: px,
                    y: py,
                    dx: ddx,
                    dy: ddy,
                },
            );
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-place", tgt, name] => {
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-place: {line_text}"))?;
            let report = if let Some(placement) = FloatingPlacement::lookup(name) {
                state.layout.place_floating_pane(target, placement)
            } else if let Some(movement) = ZOrderMove::lookup(name) {
                state.layout.reorder_floating_pane(target, movement)
            } else {
                OperationReport::err(LayoutError::InvalidPosition)
            };
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-z", tgt, rank_str] => {
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-z: {line_text}"))?;
            let rank = parse_u32(rank_str).ok_or_else(|| format!("bad scene-z: {line_text}"))?;
            let report = state.layout.set_floating_z_index(target, rank);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-resize", tgt, w, h, rest @ ..] => {
            handle_scene_resize(state, raw, line_text, tgt, w, h, rest)
        }
        ["scene-zoom-toggle", tgt] => {
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-zoom-toggle: {line_text}"))?;
            let report = state.layout.toggle_zoom(target);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-float", tgt, w, h, x, y, border, focus] => {
            handle_scene_float(state, raw, line_text, [tgt, w, h, x, y, border, focus])
        }
        ["scene-retile", tgt, focus] => {
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-retile: {line_text}"))?;
            let fpol =
                parse_focus(focus).ok_or_else(|| format!("bad scene-retile: {line_text}"))?;
            let report = state.layout.retile_pane(target, fpol);
            render_scene_reply(state, raw, report).map(Some)
        }
        _ => handle_scene_more(state, raw, words, line_text),
    }
}

fn handle_scene_more(
    state: &mut DriverState,
    raw: &[u8],
    words: &[&str],
    line_text: &str,
) -> Result<Option<Vec<u8>>, String> {
    match words {
        ["scene-join", src, tgt, axis, side, scope, extent, focus] => {
            let source = parse_target(&state.layout, src)
                .ok_or_else(|| format!("bad scene-join: {line_text}"))?;
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-join: {line_text}"))?;
            let options = parse_join_options([axis, side, scope, extent, focus], line_text)?;
            let report = state.layout.join_pane(source, target, options);
            render_scene_reply(state, raw, report).map(Some)
        }
        [
            "scene-join-ext",
            new_str,
            tgt,
            axis,
            side,
            scope,
            extent,
            focus,
        ] => {
            let clean = new_str.strip_prefix('%').unwrap_or(new_str);
            let new_id =
                parse_u32(clean).ok_or_else(|| format!("bad scene-join-ext: {line_text}"))?;
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-join-ext: {line_text}"))?;
            let options = parse_join_options([axis, side, scope, extent, focus], line_text)?;
            let report = state
                .layout
                .join_external_pane(PaneKey::new(new_id), target, options);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-swap", src, tgt, focus, zoom] => {
            let source = parse_target(&state.layout, src)
                .ok_or_else(|| format!("bad scene-swap: {line_text}"))?;
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-swap: {line_text}"))?;
            let fpol = parse_focus(focus).ok_or_else(|| format!("bad scene-swap: {line_text}"))?;
            let zpol = parse_zoom(zoom).ok_or_else(|| format!("bad scene-swap: {line_text}"))?;
            let report = state
                .layout
                .swap_panes_with_zoom(source, target, fpol, zpol);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-swap-step", tgt, dir, focus, zoom] => {
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-swap-step: {line_text}"))?;
            let d =
                parse_direction(dir).ok_or_else(|| format!("bad scene-swap-step: {line_text}"))?;
            let fpol =
                parse_focus(focus).ok_or_else(|| format!("bad scene-swap-step: {line_text}"))?;
            let zpol =
                parse_zoom(zoom).ok_or_else(|| format!("bad scene-swap-step: {line_text}"))?;
            let report = state.layout.swap_pane_step(target, d, fpol, zpol);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-rotate", dir, zoom] => {
            let d = parse_direction(dir).ok_or_else(|| format!("bad scene-rotate: {line_text}"))?;
            let zpol = parse_zoom(zoom).ok_or_else(|| format!("bad scene-rotate: {line_text}"))?;
            let report = state.layout.rotate_with_zoom(d, zpol);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-kill", tgt] => {
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-kill: {line_text}"))?;
            let report = state.layout.kill_pane(target);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-window", w_str, h_str] => {
            let w = if *w_str == "-" {
                state.layout.width()
            } else {
                parse_u32(w_str).ok_or_else(|| format!("bad scene-window: {line_text}"))?
            };
            let h = if *h_str == "-" {
                state.layout.height()
            } else {
                parse_u32(h_str).ok_or_else(|| format!("bad scene-window: {line_text}"))?
            };
            let report = state.layout.resize_window(w, h);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-select-pane", tgt, zoom] => {
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-select-pane: {line_text}"))?;
            let zpol =
                parse_zoom(zoom).ok_or_else(|| format!("bad scene-select-pane: {line_text}"))?;
            let report = state.layout.select_pane_with_zoom(target, zpol);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-last-pane", zoom] => {
            let zpol =
                parse_zoom(zoom).ok_or_else(|| format!("bad scene-last-pane: {line_text}"))?;
            let report = state.layout.select_last_pane(zpol);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-preset", name] => {
            let preset =
                Preset::lookup(name).ok_or_else(|| format!("bad scene-preset: {line_text}"))?;
            let report = state.layout.select_preset(preset);
            render_scene_reply(state, raw, report).map(Some)
        }
        ["scene-spread", tgt] => {
            let target = parse_target(&state.layout, tgt)
                .ok_or_else(|| format!("bad scene-spread: {line_text}"))?;
            let report = state.layout.spread(target);
            render_scene_reply(state, raw, report).map(Some)
        }
        _ => Ok(None),
    }
}

fn parse_join_options(args: [&str; 5], line_text: &str) -> Result<SplitOptions, String> {
    Ok(SplitOptions {
        axis: parse_axis(args[0]).ok_or_else(|| format!("bad join axis: {line_text}"))?,
        side: parse_side(args[1]).ok_or_else(|| format!("bad join side: {line_text}"))?,
        scope: parse_scope(args[2]).ok_or_else(|| format!("bad join scope: {line_text}"))?,
        size: parse_opt_size(args[3])
            .ok_or_else(|| format!("bad join size: {line_text}"))?
            .into_option(),
        focus: parse_focus(args[4]).ok_or_else(|| format!("bad join focus: {line_text}"))?,
        zoom: ZoomPolicy::Unzoom,
        border: FloatingBorder::Bordered,
    })
}

fn handle_scene_new_pane(
    state: &mut DriverState,
    raw: &[u8],
    line_text: &str,
    args: [&str; 10],
) -> Result<Option<Vec<u8>>, String> {
    let target = parse_target(&state.layout, args[0])
        .ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?;
    let spec = FloatingPaneSpec {
        width: parse_opt_size(args[1])
            .ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?
            .into_option(),
        height: parse_opt_size(args[2])
            .ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?
            .into_option(),
        x: parse_opt_pos(args[3])
            .ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?
            .into_option(),
        y: parse_opt_pos(args[4])
            .ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?
            .into_option(),
        border: parse_border(args[5]).ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?,
        modal: parse_modal(args[6]).ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?,
        over_zoom: parse_over_zoom(args[7])
            .ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?,
        focus: parse_focus(args[8]).ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?,
        zoom: parse_zoom(args[9]).ok_or_else(|| format!("bad scene-new-pane: {line_text}"))?,
    };
    let report = state.layout.add_floating_pane(target, spec);
    render_scene_reply(state, raw, report).map(Some)
}

fn handle_scene_split(
    state: &mut DriverState,
    raw: &[u8],
    line_text: &str,
    args: [&str; 8],
) -> Result<Option<Vec<u8>>, String> {
    let target = parse_target(&state.layout, args[0])
        .ok_or_else(|| format!("bad scene-split: {line_text}"))?;
    let options = SplitOptions {
        axis: parse_axis(args[1]).ok_or_else(|| format!("bad scene-split: {line_text}"))?,
        side: parse_side(args[2]).ok_or_else(|| format!("bad scene-split: {line_text}"))?,
        scope: parse_scope(args[3]).ok_or_else(|| format!("bad scene-split: {line_text}"))?,
        size: parse_opt_size(args[4])
            .ok_or_else(|| format!("bad scene-split: {line_text}"))?
            .into_option(),
        focus: parse_focus(args[5]).ok_or_else(|| format!("bad scene-split: {line_text}"))?,
        zoom: parse_zoom(args[6]).ok_or_else(|| format!("bad scene-split: {line_text}"))?,
        border: parse_border(args[7]).ok_or_else(|| format!("bad scene-split: {line_text}"))?,
    };
    let report = state.layout.split_with(target, options);
    render_scene_reply(state, raw, report).map(Some)
}

fn handle_scene_resize(
    state: &mut DriverState,
    raw: &[u8],
    line_text: &str,
    tgt: &str,
    w: &str,
    h: &str,
    rest: &[&str],
) -> Result<Option<Vec<u8>>, String> {
    let target =
        parse_target(&state.layout, tgt).ok_or_else(|| format!("bad scene-resize: {line_text}"))?;
    let width = parse_opt_size(w)
        .ok_or_else(|| format!("bad scene-resize: {line_text}"))?
        .into_option();
    let height = parse_opt_size(h)
        .ok_or_else(|| format!("bad scene-resize: {line_text}"))?
        .into_option();
    let mut adjustments = Vec::with_capacity(rest.len());
    for word in rest {
        let adj = parse_adjustment(word).ok_or_else(|| format!("bad scene-resize: {line_text}"))?;
        adjustments.push(adj);
    }
    let report = state
        .layout
        .resize_pane_cmd(target, width, height, &adjustments);
    render_scene_reply(state, raw, report).map(Some)
}

fn handle_scene_float(
    state: &mut DriverState,
    raw: &[u8],
    line_text: &str,
    args: [&str; 7],
) -> Result<Option<Vec<u8>>, String> {
    let target = parse_target(&state.layout, args[0])
        .ok_or_else(|| format!("bad scene-float: {line_text}"))?;
    let spec = FloatPaneSpec {
        width: parse_opt_size(args[1])
            .ok_or_else(|| format!("bad scene-float: {line_text}"))?
            .into_option(),
        height: parse_opt_size(args[2])
            .ok_or_else(|| format!("bad scene-float: {line_text}"))?
            .into_option(),
        x: parse_opt_pos(args[3])
            .ok_or_else(|| format!("bad scene-float: {line_text}"))?
            .into_option(),
        y: parse_opt_pos(args[4])
            .ok_or_else(|| format!("bad scene-float: {line_text}"))?
            .into_option(),
        border: parse_border(args[5]).ok_or_else(|| format!("bad scene-float: {line_text}"))?,
        focus: parse_focus(args[6]).ok_or_else(|| format!("bad scene-float: {line_text}"))?,
    };
    let report = state.layout.float_pane(target, spec);
    render_scene_reply(state, raw, report).map(Some)
}
