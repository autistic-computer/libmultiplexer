use multiplexer_state::SessionId;
use multiplexer_text::push_display;

use crate::alerts::AlertFlags;

use super::{FormatKind, FormatVariable, VariableView};

const SESSION_STACK_BYTES_MAX: usize = 1023;

pub(crate) const VARIABLES: &[FormatVariable] = &[
    FormatVariable {
        name: b"active_window_index",
        eval: active_window_index,
    },
    FormatVariable {
        name: b"last_window_index",
        eval: last_window_index,
    },
    FormatVariable {
        name: b"session_active",
        eval: session_active,
    },
    FormatVariable {
        name: b"session_activity",
        eval: session_activity,
    },
    FormatVariable {
        name: b"session_activity_flag",
        eval: session_activity_flag,
    },
    FormatVariable {
        name: b"session_alert",
        eval: session_alert,
    },
    FormatVariable {
        name: b"session_alerts",
        eval: session_alerts,
    },
    FormatVariable {
        name: b"session_attached",
        eval: session_attached,
    },
    FormatVariable {
        name: b"session_attached_list",
        eval: session_attached_list,
    },
    FormatVariable {
        name: b"session_bell_flag",
        eval: session_bell_flag,
    },
    FormatVariable {
        name: b"session_created",
        eval: session_created,
    },
    FormatVariable {
        name: b"session_format",
        eval: session_format,
    },
    FormatVariable {
        name: b"session_group",
        eval: session_group,
    },
    FormatVariable {
        name: b"session_group_attached",
        eval: session_group_attached,
    },
    FormatVariable {
        name: b"session_group_attached_list",
        eval: session_group_attached_list,
    },
    FormatVariable {
        name: b"session_group_list",
        eval: session_group_list,
    },
    FormatVariable {
        name: b"session_group_many_attached",
        eval: session_group_many_attached,
    },
    FormatVariable {
        name: b"session_group_size",
        eval: session_group_size,
    },
    FormatVariable {
        name: b"session_grouped",
        eval: session_grouped,
    },
    FormatVariable {
        name: b"session_id",
        eval: session_id,
    },
    FormatVariable {
        name: b"session_last_attached",
        eval: session_last_attached,
    },
    FormatVariable {
        name: b"session_many_attached",
        eval: session_many_attached,
    },
    FormatVariable {
        name: b"session_marked",
        eval: session_marked,
    },
    FormatVariable {
        name: b"session_name",
        eval: session_name,
    },
    FormatVariable {
        name: b"session_path",
        eval: session_path,
    },
    FormatVariable {
        name: b"session_silence_flag",
        eval: session_silence_flag,
    },
    FormatVariable {
        name: b"session_stack",
        eval: session_stack,
    },
    FormatVariable {
        name: b"session_windows",
        eval: session_windows,
    },
];

fn target_session_id(view: &VariableView<'_>) -> Option<SessionId> {
    let id = view.target.session?;
    view.state.session(id)?;
    Some(id)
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

fn group_attached_count(view: &VariableView<'_>, group: &[u8]) -> u32 {
    let mut total = 0_u32;
    view.state.for_each_session_group_member(group, |member| {
        if let Some(count) = view.state.session_attached_count(member) {
            total = total.saturating_add(count);
        }
    });
    total
}

fn active_window_index(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(session) = view.target.session.and_then(|id| view.state.session(id)) {
        push_display(out, session.current_window_index);
    }
}

fn last_window_index(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(index) = view
        .target
        .session
        .and_then(|id| view.state.session_last_window_index(id))
    {
        push_display(out, index);
    }
}

fn session_active(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(sid) = target_session_id(view) else {
        return;
    };
    if let Some(cid) = view.target.client {
        let Some(client) = view.state.client(cid) else {
            return;
        };
        out.push(if client.session == Some(sid) {
            b'1'
        } else {
            b'0'
        });
    } else if view.target.unattached_client {
        out.push(b'0');
    }
}

fn session_activity(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(stamp) = view
        .target
        .session
        .and_then(|id| view.state.session_activity(id))
        && stamp.sec > 0
    {
        push_display(out, stamp.sec);
    }
}

fn session_activity_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(sid) = target_session_id(view) {
        let active = view
            .alerts
            .session_alert_flags(sid)
            .contains(AlertFlags::ACTIVITY);
        out.push(if active { b'1' } else { b'0' });
    }
}

fn session_alert(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(sid) = target_session_id(view) {
        view.mark_present();
        view.alerts.write_session_alert_into(sid, out);
    }
}

fn session_alerts(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(sid) = target_session_id(view) {
        view.mark_present();
        view.alerts.write_session_alerts_into(sid, out);
    }
}

fn session_attached(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(count) = view
        .target
        .session
        .and_then(|id| view.state.session_attached_count(id))
    {
        push_display(out, count);
    }
}

fn session_attached_list(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(sid) = target_session_id(view) else {
        return;
    };
    let start = out.len();
    view.state.for_each_client(|cid| {
        if let Some(client) = view.state.client(cid)
            && client.session == Some(sid)
        {
            push_comma_name(out, start, client.name);
        }
    });
}

fn session_bell_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(sid) = target_session_id(view) {
        let bell = view
            .alerts
            .session_alert_flags(sid)
            .contains(AlertFlags::BELL);
        out.push(if bell { b'1' } else { b'0' });
    }
}

fn session_created(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(stamp) = view
        .target
        .session
        .and_then(|id| view.state.session_created(id))
        && stamp.sec > 0
    {
        push_display(out, stamp.sec);
    }
}

fn session_format(view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.push(if view.target.kind == FormatKind::Session {
        b'1'
    } else {
        b'0'
    });
}

fn session_group(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(group) = view
        .target
        .session
        .and_then(|id| view.state.session_group_of(id))
    {
        out.extend_from_slice(c_string_prefix(group));
    }
}

fn session_group_attached(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(group) = view
        .target
        .session
        .and_then(|id| view.state.session_group_of(id))
    else {
        return;
    };
    let total = group_attached_count(view, group);
    push_display(out, total);
}

fn session_group_attached_list(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(group) = view
        .target
        .session
        .and_then(|id| view.state.session_group_of(id))
    else {
        return;
    };
    let start = out.len();
    view.state.for_each_client(|cid| {
        if let Some(client) = view.state.client(cid)
            && let Some(client_session) = client.session
            && view.state.session_group_of(client_session) == Some(group)
        {
            push_comma_name(out, start, client.name);
        }
    });
}

fn session_group_list(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(group) = view
        .target
        .session
        .and_then(|id| view.state.session_group_of(id))
    else {
        return;
    };
    let start = out.len();
    view.state.for_each_session_group_member(group, |member| {
        if let Some(session) = view.state.session(member) {
            push_comma_name(out, start, session.name);
        }
    });
}

fn session_group_many_attached(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(group) = view
        .target
        .session
        .and_then(|id| view.state.session_group_of(id))
    else {
        return;
    };
    let total = group_attached_count(view, group);
    out.push(if total > 1 { b'1' } else { b'0' });
}

fn session_group_size(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(group) = view
        .target
        .session
        .and_then(|id| view.state.session_group_of(id))
    else {
        return;
    };
    let count = view.state.session_group_member_count(group);
    push_display(out, count);
}

fn session_grouped(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(sid) = target_session_id(view) else {
        return;
    };
    out.push(if view.state.session_group_of(sid).is_some() {
        b'1'
    } else {
        b'0'
    });
}

fn session_id(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(session) = view.target.session.and_then(|id| view.state.session(id)) {
        push_display(out, session.id);
    }
}

fn session_last_attached(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(stamp) = view
        .target
        .session
        .and_then(|id| view.state.session_last_attached(id))
        && stamp.sec > 0
    {
        push_display(out, stamp.sec);
    }
}

fn session_many_attached(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(count) = view
        .target
        .session
        .and_then(|id| view.state.session_attached_count(id))
    {
        out.push(if count > 1 { b'1' } else { b'0' });
    }
}

fn session_marked(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(sid) = target_session_id(view) else {
        return;
    };
    let marked = view
        .state
        .marked_pane()
        .is_some_and(|mark| mark.session == sid);
    out.push(if marked { b'1' } else { b'0' });
}

fn session_name(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(session) = view.target.session.and_then(|id| view.state.session(id)) {
        out.extend_from_slice(c_string_prefix(session.name));
    }
}

fn session_path(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cwd) = view
        .target
        .session
        .and_then(|id| view.state.session_cwd(id))
    {
        out.extend_from_slice(c_string_prefix(cwd));
    }
}

fn session_silence_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(sid) = target_session_id(view) {
        let silence = view
            .alerts
            .session_alert_flags(sid)
            .contains(AlertFlags::SILENCE);
        out.push(if silence { b'1' } else { b'0' });
    }
}

fn session_stack(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(session) = view.target.session.and_then(|id| view.state.session(id)) else {
        return;
    };
    let mut last_links = Vec::new();
    view.state
        .collect_session_last_links(session.id, &mut last_links);
    let mut stack_buf = Vec::new();
    push_display(&mut stack_buf, session.current_window_index);
    for index in last_links {
        if stack_buf.len() >= SESSION_STACK_BYTES_MAX {
            break;
        }
        push_display(&mut stack_buf, format_args!(",{index}"));
    }
    let keep = stack_buf.len().min(SESSION_STACK_BYTES_MAX);
    out.extend_from_slice(&stack_buf[..keep]);
}

fn session_windows(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(session) = view.target.session.and_then(|id| view.state.session(id)) {
        push_display(out, session.window_count);
    }
}
