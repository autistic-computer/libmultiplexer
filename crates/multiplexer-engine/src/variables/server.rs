use multiplexer_format::PaneFact as FormatPaneFact;
use multiplexer_state::{PaneId, find};
use multiplexer_text::push_display;

use super::{FormatVariable, VariableView, pane::pane_effective_rect};
use crate::{
    io::MouseFactScreen,
    modes::{MouseEventData, PaneModeKind},
    upstream::TMUX_VERSION,
};

const BUFFER_MODE_FORMAT: &[u8] = b"#{t/p:buffer_created}: #{buffer_sample}";
const CLIENT_MODE_FORMAT: &[u8] =
    b"#[fg=themelightgrey]#{t/p:client_activity}: session #[default]#{session_name}";
const TREE_MODE_FORMAT: &[u8] = b"#{?pane_format,#{?pane_marked,#[fg=thememagenta],}#{?pane_floating_flag,#[underscore],}#{pane_current_command}#[fg=themelightgrey]#{pane_flags}#{?#{&&:#{pane_title},#{!=:#{pane_title},#{host_short}}},: \"#{pane_title}\",},window_format,#{?window_marked_flag,#[fg=thememagenta],}#{window_name}#[fg=themelightgrey]#{window_flags}#{?#{&&:#{==:#{window_panes},1},#{&&:#{pane_title},#{!=:#{pane_title},#{host_short}}}},: \"#{pane_title}\",},#[fg=themelightgrey]#{session_windows} windows#{?session_grouped, (group #{session_group}: #{session_group_list}),}#{?session_attached, (attached),}}";

pub(crate) const VARIABLES: &[FormatVariable] = &[
    FormatVariable {
        name: b"buffer_mode_format",
        eval: buffer_mode_format,
    },
    FormatVariable {
        name: b"client_mode_format",
        eval: client_mode_format,
    },
    FormatVariable {
        name: b"config_files",
        eval: config_files,
    },
    FormatVariable {
        name: b"host",
        eval: host,
    },
    FormatVariable {
        name: b"host_short",
        eval: host_short,
    },
    FormatVariable {
        name: b"mouse_hyperlink",
        eval: mouse_hyperlink,
    },
    FormatVariable {
        name: b"mouse_line",
        eval: mouse_line,
    },
    FormatVariable {
        name: b"mouse_pane",
        eval: mouse_pane,
    },
    FormatVariable {
        name: b"mouse_status_line",
        eval: mouse_status_line,
    },
    FormatVariable {
        name: b"mouse_status_range",
        eval: mouse_status_range,
    },
    FormatVariable {
        name: b"mouse_word",
        eval: mouse_word,
    },
    FormatVariable {
        name: b"mouse_x",
        eval: mouse_x,
    },
    FormatVariable {
        name: b"mouse_y",
        eval: mouse_y,
    },
    FormatVariable {
        name: b"next_session_id",
        eval: next_session_id,
    },
    FormatVariable {
        name: b"pid",
        eval: pid,
    },
    FormatVariable {
        name: b"server_sessions",
        eval: server_sessions,
    },
    FormatVariable {
        name: b"sixel_support",
        eval: sixel_support,
    },
    FormatVariable {
        name: b"socket_path",
        eval: socket_path,
    },
    FormatVariable {
        name: b"start_time",
        eval: start_time,
    },
    FormatVariable {
        name: b"tree_mode_format",
        eval: tree_mode_format,
    },
    FormatVariable {
        name: b"uid",
        eval: uid,
    },
    FormatVariable {
        name: b"user",
        eval: user,
    },
    FormatVariable {
        name: b"version",
        eval: version,
    },
];

fn buffer_mode_format(_view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.extend_from_slice(BUFFER_MODE_FORMAT);
}

fn client_mode_format(_view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.extend_from_slice(CLIENT_MODE_FORMAT);
}

fn config_files(view: &VariableView<'_>, _out: &mut Vec<u8>) {
    view.mark_present();
}

fn host(view: &VariableView<'_>, out: &mut Vec<u8>) {
    view.mark_present();
    out.extend_from_slice(&view.host_info.host);
}

fn host_short(view: &VariableView<'_>, out: &mut Vec<u8>) {
    view.mark_present();
    let raw = &view.host_info.host;
    let short = match raw.iter().position(|&b| b == b'.') {
        Some(pos) => &raw[..pos],
        None => raw.as_slice(),
    };
    out.extend_from_slice(short);
}

fn mouse_client_tty_started(view: &VariableView<'_>) -> bool {
    view.target
        .client
        .and_then(|cid| view.client_store.get(cid))
        .is_some_and(|cs| cs.tty_started)
}

fn mouse_status_line_value(m: MouseEventData) -> Option<u32> {
    match m.status_row {
        Some(0) if m.y < m.status_lines => Some(m.y),
        Some(at) if at > 0 && m.y >= at => Some(m.y - at),
        _ => None,
    }
}

fn mouse_at_pane_coords(
    view: &VariableView<'_>,
    pane: PaneId,
    m: MouseEventData,
) -> Option<(u32, u32)> {
    let detail = view.state.pane_detail(pane)?;
    let window = view.state.window(detail.window)?;
    let rect = pane_effective_rect(view, &window, &detail, false);
    let rx = i64::from(rect.x);
    let ry = i64::from(rect.y);
    let rw = rect.width;
    let rh = rect.height;
    let mut wy = i64::from(m.y) + i64::from(m.oy);
    if m.status_row == Some(0) && wy >= i64::from(m.status_lines) {
        wy -= i64::from(m.status_lines);
    }
    let wx = i64::from(m.x) + i64::from(m.ox);
    if wx < rx || wx >= rx + i64::from(rw) || wy < ry || wy >= ry + i64::from(rh) {
        return None;
    }
    Some((u32::try_from(wx - rx).ok()?, u32::try_from(wy - ry).ok()?))
}

fn mouse_pane_screen_coords(
    view: &VariableView<'_>,
) -> Option<(PaneId, u32, u32, MouseFactScreen)> {
    let m = view.mouse_event?;
    let fs = find::resolve_from_mouse(view.state, m.target)?;
    let pane = fs.pane?;
    let (x, y) = mouse_at_pane_coords(view, pane, m)?;
    let screen = if view.modes.pane_mode_depth(pane) > 0 {
        if matches!(
            view.modes.pane_top_mode(pane),
            Some(PaneModeKind::Copy | PaneModeKind::View)
        ) {
            MouseFactScreen::Mode
        } else {
            return None;
        }
    } else {
        MouseFactScreen::Main
    };
    Some((pane, x, y, screen))
}

fn mouse_hyperlink(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((pane, x, y, screen)) = mouse_pane_screen_coords(view) {
        view.query_mouse_fact(pane, FormatPaneFact::MouseHyperlink, x, y, screen, out);
    }
}

fn mouse_line(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((pane, x, y, screen)) = mouse_pane_screen_coords(view) {
        view.query_mouse_fact(pane, FormatPaneFact::MouseLine, x, y, screen, out);
    }
}

fn mouse_pane(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(m) = view.mouse_event else {
        return;
    };
    if let Some(fs) = find::resolve_from_mouse(view.state, m.target)
        && let Some(pane) = fs.pane
    {
        push_display(out, format_args!("%{}", pane.raw()));
    }
}

fn mouse_status_line(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(m) = view.mouse_event else {
        return;
    };
    if !mouse_client_tty_started(view) {
        return;
    }
    if let Some(line) = mouse_status_line_value(m) {
        push_display(out, line);
    }
}

fn mouse_status_range(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(m) = view.mouse_event else {
        return;
    };
    if !mouse_client_tty_started(view) || mouse_status_line_value(m).is_none() {
        return;
    }
    if let Some(range) = m.vars.mouse_status_range {
        out.extend_from_slice(range.as_bytes());
    }
}

fn mouse_word(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((pane, x, y, screen)) = mouse_pane_screen_coords(view) {
        view.query_mouse_fact(pane, FormatPaneFact::MouseWord, x, y, screen, out);
    }
}

fn mouse_x(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(m) = view.mouse_event else {
        return;
    };
    if let Some(fs) = find::resolve_from_mouse(view.state, m.target)
        && let Some(pane) = fs.pane
        && let Some((x, _)) = mouse_at_pane_coords(view, pane, m)
    {
        push_display(out, x);
        return;
    }
    if mouse_client_tty_started(view) && mouse_status_line_value(m).is_some() {
        push_display(out, m.x);
    }
}

fn mouse_y(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(m) = view.mouse_event else {
        return;
    };
    if let Some(fs) = find::resolve_from_mouse(view.state, m.target)
        && let Some(pane) = fs.pane
        && let Some((_, y)) = mouse_at_pane_coords(view, pane, m)
    {
        push_display(out, y);
        return;
    }
    if mouse_client_tty_started(view)
        && let Some(line) = mouse_status_line_value(m)
    {
        push_display(out, line);
    }
}

fn next_session_id(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(id) = view.state.next_session_id() {
        push_display(out, format_args!("${id}"));
    }
}

fn pid(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(value) = view.host_info.pid {
        push_display(out, value);
    }
}

fn server_sessions(view: &VariableView<'_>, out: &mut Vec<u8>) {
    push_display(out, view.state.session_count());
}

fn sixel_support(_view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.push(b'0');
}

fn socket_path(view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.extend_from_slice(&view.host_info.socket_path);
}

fn start_time(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(sec) = view.host_info.start_time_sec
        && sec > 0
    {
        push_display(out, sec);
    }
}

fn tree_mode_format(_view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.extend_from_slice(TREE_MODE_FORMAT);
}

fn uid(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(value) = view.host_info.uid {
        push_display(out, value);
    }
}

fn user(view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.extend_from_slice(&view.host_info.user);
}

fn version(_view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.extend_from_slice(TMUX_VERSION.as_bytes());
}
