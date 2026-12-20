use multiplexer_options::{Node, OptionValue, ScalarValue, WindowId as OptWindowId};
use multiplexer_state::{SessionId, WindowId, WindowLinkSnapshot};
use multiplexer_text::push_display;

use crate::{alerts::AlertFlags, clients::ClientFlags, io::ClientKind};

use super::{FormatKind, FormatVariable, VariableView};

#[derive(Clone, Copy, PartialEq, Eq)]
enum FlagEscape {
    Escaped,
    Raw,
}

const DEFAULT_CELL_WIDTH: u32 = 16;
const DEFAULT_CELL_HEIGHT: u32 = 32;
const WINDOW_SIZE_MANUAL: u32 = 2;

pub(crate) const VARIABLES: &[FormatVariable] = &[
    FormatVariable {
        name: b"window_active",
        eval: window_active,
    },
    FormatVariable {
        name: b"window_active_clients",
        eval: window_active_clients,
    },
    FormatVariable {
        name: b"window_active_clients_list",
        eval: window_active_clients_list,
    },
    FormatVariable {
        name: b"window_active_sessions",
        eval: window_active_sessions,
    },
    FormatVariable {
        name: b"window_active_sessions_list",
        eval: window_active_sessions_list,
    },
    FormatVariable {
        name: b"window_activity",
        eval: window_activity,
    },
    FormatVariable {
        name: b"window_activity_flag",
        eval: window_activity_flag,
    },
    FormatVariable {
        name: b"window_bell_flag",
        eval: window_bell_flag,
    },
    FormatVariable {
        name: b"window_bigger",
        eval: window_bigger,
    },
    FormatVariable {
        name: b"window_cell_height",
        eval: window_cell_height,
    },
    FormatVariable {
        name: b"window_cell_width",
        eval: window_cell_width,
    },
    FormatVariable {
        name: b"window_end_flag",
        eval: window_end_flag,
    },
    FormatVariable {
        name: b"window_flags",
        eval: window_flags,
    },
    FormatVariable {
        name: b"window_format",
        eval: window_format,
    },
    FormatVariable {
        name: b"window_height",
        eval: window_height,
    },
    FormatVariable {
        name: b"window_id",
        eval: window_id,
    },
    FormatVariable {
        name: b"window_index",
        eval: window_index,
    },
    FormatVariable {
        name: b"window_last_flag",
        eval: window_last_flag,
    },
    FormatVariable {
        name: b"window_layout",
        eval: window_layout,
    },
    FormatVariable {
        name: b"window_linked",
        eval: window_linked,
    },
    FormatVariable {
        name: b"window_linked_sessions",
        eval: window_linked_sessions,
    },
    FormatVariable {
        name: b"window_linked_sessions_list",
        eval: window_linked_sessions_list,
    },
    FormatVariable {
        name: b"window_manual_height",
        eval: window_manual_height,
    },
    FormatVariable {
        name: b"window_manual_width",
        eval: window_manual_width,
    },
    FormatVariable {
        name: b"window_marked_flag",
        eval: window_marked_flag,
    },
    FormatVariable {
        name: b"window_modal_pane",
        eval: window_modal_pane,
    },
    FormatVariable {
        name: b"window_name",
        eval: window_name,
    },
    FormatVariable {
        name: b"window_offset_x",
        eval: window_offset_x,
    },
    FormatVariable {
        name: b"window_offset_y",
        eval: window_offset_y,
    },
    FormatVariable {
        name: b"window_panes",
        eval: window_panes,
    },
    FormatVariable {
        name: b"window_raw_flags",
        eval: window_raw_flags,
    },
    FormatVariable {
        name: b"window_silence_flag",
        eval: window_silence_flag,
    },
    FormatVariable {
        name: b"window_stack_index",
        eval: window_stack_index,
    },
    FormatVariable {
        name: b"window_start_flag",
        eval: window_start_flag,
    },
    FormatVariable {
        name: b"window_visible_layout",
        eval: window_visible_layout,
    },
    FormatVariable {
        name: b"window_width",
        eval: window_width,
    },
    FormatVariable {
        name: b"window_zoomed_flag",
        eval: window_zoomed_flag,
    },
];

fn target_link(view: &VariableView<'_>) -> Option<(SessionId, WindowLinkSnapshot)> {
    let sid = view.target.session?;
    let idx = view.target.window_index?;
    let link = view.state.window_link(sid, idx)?;
    Some((sid, link))
}

fn c_string_prefix(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&b| b == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn push_comma_name(out: &mut Vec<u8>, start: usize, name: &[u8]) {
    let text = c_string_prefix(name);
    if out.len() > start {
        out.push(b',');
    }
    out.extend_from_slice(text);
}

fn window_option_u32(view: &VariableView<'_>, wid: WindowId, name: &[u8]) -> u32 {
    let node = Node::Window(OptWindowId(wid.raw()));
    let Some((_, entry)) = view.options.get(node, name) else {
        return 0;
    };
    match &entry.value {
        OptionValue::Scalar(ScalarValue::Number(value)) => u32::try_from(*value).unwrap_or(0),
        OptionValue::Scalar(ScalarValue::Choice(choice)) => *choice,
        OptionValue::Scalar(ScalarValue::Flag(flag)) => u32::from(*flag),
        OptionValue::Scalar(_) | OptionValue::Array(_) => 0,
    }
}

fn creator_uses_old_layout(view: &VariableView<'_>) -> bool {
    let Some(cid) = view.target.creator else {
        return false;
    };
    let is_control = view
        .clients
        .binary_search_by_key(&cid, |meta| meta.id)
        .is_ok_and(|idx| view.clients[idx].kind == ClientKind::Control);
    if !is_control {
        return false;
    }
    view.client_store
        .get(cid)
        .is_none_or(|cs| !cs.flags.contains(ClientFlags::CONTROL_NEWLAYOUTS))
}

fn write_window_flags(view: &VariableView<'_>, escape: FlagEscape, out: &mut Vec<u8>) {
    let Some((sid, link)) = target_link(view) else {
        return;
    };
    let Some(session) = view.state.session(sid) else {
        return;
    };
    view.mark_present();
    let alert_flags = view.alerts.window_alert_flags(sid, link.index);
    if alert_flags.contains(AlertFlags::ACTIVITY) {
        out.push(b'#');
        if escape == FlagEscape::Escaped {
            out.push(b'#');
        }
    }
    if alert_flags.contains(AlertFlags::BELL) {
        out.push(b'!');
    }
    if alert_flags.contains(AlertFlags::SILENCE) {
        out.push(b'~');
    }
    if link.index == session.current_window_index {
        out.push(b'*');
    }
    let mut last_links = Vec::new();
    view.state.collect_session_last_links(sid, &mut last_links);
    if last_links.first() == Some(&link.index) {
        out.push(b'-');
    }
    if view
        .state
        .marked_pane()
        .is_some_and(|mark| mark.session == sid && mark.link_index == link.index)
    {
        out.push(b'M');
    }
    if view.state.window_modal_pane(link.window).is_some() {
        out.push(b'O');
    }
    if view.state.window_is_zoomed(link.window) {
        out.push(b'Z');
    }
}

fn write_window_layout(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(wid) = view.target.window else {
        return;
    };
    if view.state.window(wid).is_none() {
        return;
    }
    let base = window_option_u32(view, wid, b"pane-base-index");
    let old_format = creator_uses_old_layout(view);
    if let Some(dumped) = view.state.dump_window_layout(wid, base, old_format) {
        out.extend_from_slice(dumped.as_bytes());
    }
}

fn window_active(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((sid, link)) = target_link(view) else {
        return;
    };
    let Some(session) = view.state.session(sid) else {
        return;
    };
    out.push(if link.index == session.current_window_index {
        b'1'
    } else {
        b'0'
    });
}

fn window_active_clients(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, link)) = target_link(view) else {
        return;
    };
    let mut clients = Vec::new();
    view.state.collect_clients(&mut clients);
    let mut count = 0_u32;
    for cid in clients {
        if let Some(client) = view.state.client(cid)
            && let Some(csid) = client.session
            && let Some(session) = view.state.session(csid)
            && let Some(cur) = view.state.window_link(csid, session.current_window_index)
            && cur.window == link.window
        {
            count = count.saturating_add(1);
        }
    }
    push_display(out, count);
}

fn window_active_clients_list(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, link)) = target_link(view) else {
        return;
    };
    let mut clients = Vec::new();
    view.state.collect_clients(&mut clients);
    let start = out.len();
    for cid in clients {
        if let Some(client) = view.state.client(cid)
            && let Some(csid) = client.session
            && let Some(session) = view.state.session(csid)
            && let Some(cur) = view.state.window_link(csid, session.current_window_index)
            && cur.window == link.window
        {
            push_comma_name(out, start, client.name);
        }
    }
}

fn window_active_sessions(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, link)) = target_link(view) else {
        return;
    };
    let mut links = Vec::new();
    view.state.collect_window_links(link.window, &mut links);
    let mut count = 0_u32;
    for item in links {
        if let Some(session) = view.state.session(item.session)
            && session.current_window_index == item.index
        {
            count = count.saturating_add(1);
        }
    }
    push_display(out, count);
}

fn window_active_sessions_list(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, link)) = target_link(view) else {
        return;
    };
    let mut links = Vec::new();
    view.state.collect_window_links(link.window, &mut links);
    let start = out.len();
    for item in links {
        if let Some(session) = view.state.session(item.session)
            && session.current_window_index == item.index
        {
            push_comma_name(out, start, session.name);
        }
    }
}

fn window_activity(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(stamp) = view
        .target
        .window
        .and_then(|id| view.state.window_activity(id))
        && stamp.sec > 0
    {
        push_display(out, stamp.sec);
    }
}

fn window_activity_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((sid, link)) = target_link(view) {
        let active = view
            .alerts
            .window_alert_flags(sid, link.index)
            .contains(AlertFlags::ACTIVITY);
        out.push(if active { b'1' } else { b'0' });
    }
}

fn window_bell_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((sid, link)) = target_link(view) {
        let bell = view
            .alerts
            .window_alert_flags(sid, link.index)
            .contains(AlertFlags::BELL);
        out.push(if bell { b'1' } else { b'0' });
    }
}

fn window_bigger(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let has_client = view
        .target
        .client
        .is_some_and(|cid| view.state.client(cid).is_some())
        || view.target.unattached_client;
    if has_client {
        out.push(b'0');
    }
}

fn window_cell_height(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if view
        .target
        .window
        .and_then(|id| view.state.window(id))
        .is_some()
    {
        push_display(out, DEFAULT_CELL_HEIGHT);
    }
}

fn window_cell_width(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if view
        .target
        .window
        .and_then(|id| view.state.window(id))
        .is_some()
    {
        push_display(out, DEFAULT_CELL_WIDTH);
    }
}

fn window_end_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((sid, link)) = target_link(view) else {
        return;
    };
    let is_end = view.state.session_last_window_index(sid) == Some(link.index);
    out.push(if is_end { b'1' } else { b'0' });
}

fn window_flags(view: &VariableView<'_>, out: &mut Vec<u8>) {
    write_window_flags(view, FlagEscape::Escaped, out);
}

fn window_format(view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.push(if view.target.kind == FormatKind::Window {
        b'1'
    } else {
        b'0'
    });
}

fn window_height(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(window) = view.target.window.and_then(|id| view.state.window(id)) {
        push_display(out, window.height);
    }
}

fn window_id(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(window) = view.target.window.and_then(|id| view.state.window(id)) {
        push_display(out, window.id);
    }
}

fn window_index(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((_, link)) = target_link(view) {
        push_display(out, link.index);
    }
}

fn window_last_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((sid, link)) = target_link(view) else {
        return;
    };
    let mut last_links = Vec::new();
    view.state.collect_session_last_links(sid, &mut last_links);
    out.push(if last_links.first() == Some(&link.index) {
        b'1'
    } else {
        b'0'
    });
}

fn window_layout(view: &VariableView<'_>, out: &mut Vec<u8>) {
    write_window_layout(view, out);
}

fn window_linked(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, link)) = target_link(view) else {
        return;
    };
    let mut links = Vec::new();
    view.state.collect_window_links(link.window, &mut links);
    out.push(if links.len() > 1 { b'1' } else { b'0' });
}

fn window_linked_sessions(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, link)) = target_link(view) else {
        return;
    };
    let mut links = Vec::new();
    view.state.collect_window_links(link.window, &mut links);
    let mut sessions = Vec::new();
    view.state.collect_sessions(&mut sessions);
    let mut seen_groups: Vec<&[u8]> = Vec::new();
    let mut count = 0_u32;
    for sid in sessions {
        if !links.iter().any(|item| item.session == sid) {
            continue;
        }
        if let Some(group) = view.state.session_group_of(sid) {
            if !seen_groups.contains(&group) {
                seen_groups.push(group);
                count = count.saturating_add(1);
            }
        } else {
            count = count.saturating_add(1);
        }
    }
    push_display(out, count);
}

fn window_linked_sessions_list(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, link)) = target_link(view) else {
        return;
    };
    let mut links = Vec::new();
    view.state.collect_window_links(link.window, &mut links);
    let start = out.len();
    for item in links {
        if let Some(session) = view.state.session(item.session) {
            push_comma_name(out, start, session.name);
        }
    }
}

fn window_manual_height(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(window) = view.target.window.and_then(|id| view.state.window(id)) else {
        return;
    };
    view.mark_present();
    if window_option_u32(view, window.id, b"window-size") != WINDOW_SIZE_MANUAL {
        return;
    }
    let height = view
        .state
        .window_manual_size(window.id)
        .map_or(window.height, |(_, h)| h);
    push_display(out, height);
}

fn window_manual_width(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(window) = view.target.window.and_then(|id| view.state.window(id)) else {
        return;
    };
    view.mark_present();
    if window_option_u32(view, window.id, b"window-size") != WINDOW_SIZE_MANUAL {
        return;
    }
    let width = view
        .state
        .window_manual_size(window.id)
        .map_or(window.width, |(w, _)| w);
    push_display(out, width);
}

fn window_marked_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((sid, link)) = target_link(view) else {
        return;
    };
    let marked = view
        .state
        .marked_pane()
        .is_some_and(|mark| mark.session == sid && mark.link_index == link.index);
    out.push(if marked { b'1' } else { b'0' });
}

fn window_modal_pane(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(pid) = view
        .target
        .window
        .and_then(|id| view.state.window_modal_pane(id))
    {
        push_display(out, pid);
    }
}

fn window_name(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(window) = view.target.window.and_then(|id| view.state.window(id)) {
        view.mark_present();
        out.extend_from_slice(c_string_prefix(window.name));
    }
}

fn window_offset_x(_view: &VariableView<'_>, _out: &mut Vec<u8>) {}

fn window_offset_y(_view: &VariableView<'_>, _out: &mut Vec<u8>) {}

fn window_panes(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(window) = view.target.window.and_then(|id| view.state.window(id)) {
        push_display(out, window.pane_count);
    }
}

fn window_raw_flags(view: &VariableView<'_>, out: &mut Vec<u8>) {
    write_window_flags(view, FlagEscape::Raw, out);
}

fn window_silence_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((sid, link)) = target_link(view) {
        let silence = view
            .alerts
            .window_alert_flags(sid, link.index)
            .contains(AlertFlags::SILENCE);
        out.push(if silence { b'1' } else { b'0' });
    }
}

fn window_stack_index(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((sid, link)) = target_link(view) else {
        return;
    };
    let mut last_links = Vec::new();
    view.state.collect_session_last_links(sid, &mut last_links);
    let position = last_links
        .iter()
        .position(|&idx| idx == link.index)
        .map_or(0, |pos| pos + 1);
    push_display(out, position);
}

fn window_start_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((sid, link)) = target_link(view) else {
        return;
    };
    let mut links = Vec::new();
    view.state.collect_session_links(sid, &mut links);
    let is_start = links.first().is_some_and(|first| first.index == link.index);
    out.push(if is_start { b'1' } else { b'0' });
}

fn window_visible_layout(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(wid) = view.target.window else {
        return;
    };
    if view.state.window(wid).is_none() {
        return;
    }
    let base = window_option_u32(view, wid, b"pane-base-index");
    let old_format = creator_uses_old_layout(view);
    if let Some(dumped) = view.state.dump_window_visible_layout(wid, base, old_format) {
        out.extend_from_slice(dumped.as_bytes());
    }
}

fn window_width(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(window) = view.target.window.and_then(|id| view.state.window(id)) {
        push_display(out, window.width);
    }
}

fn window_zoomed_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(wid) = view.target.window
        && view.state.window(wid).is_some()
    {
        out.push(if view.state.window_is_zoomed(wid) {
            b'1'
        } else {
            b'0'
        });
    }
}
