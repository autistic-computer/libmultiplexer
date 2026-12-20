use multiplexer_options::{Node, OptionValue, ScalarValue, SessionId as OptSessionId};
use multiplexer_text::push_display;

use super::{FormatVariable, VariableView};
use crate::{
    clients::{ClientFlags, ClientTheme, format_client_flags},
    io::TerminalFeatures,
    stores::ClientMeta,
};

pub(crate) const VARIABLES: &[FormatVariable] = &[
    FormatVariable {
        name: b"client_activity",
        eval: client_activity,
    },
    FormatVariable {
        name: b"client_cell_height",
        eval: client_cell_height,
    },
    FormatVariable {
        name: b"client_cell_width",
        eval: client_cell_width,
    },
    FormatVariable {
        name: b"client_colours",
        eval: client_colours,
    },
    FormatVariable {
        name: b"client_control_mode",
        eval: client_control_mode,
    },
    FormatVariable {
        name: b"client_created",
        eval: client_created,
    },
    FormatVariable {
        name: b"client_discarded",
        eval: client_discarded,
    },
    FormatVariable {
        name: b"client_flags",
        eval: client_flags,
    },
    FormatVariable {
        name: b"client_height",
        eval: client_height,
    },
    FormatVariable {
        name: b"client_key_table",
        eval: client_key_table,
    },
    FormatVariable {
        name: b"client_last_session",
        eval: client_last_session,
    },
    FormatVariable {
        name: b"client_name",
        eval: client_name,
    },
    FormatVariable {
        name: b"client_pid",
        eval: client_pid,
    },
    FormatVariable {
        name: b"client_prefix",
        eval: client_prefix,
    },
    FormatVariable {
        name: b"client_readonly",
        eval: client_readonly,
    },
    FormatVariable {
        name: b"client_session",
        eval: client_session,
    },
    FormatVariable {
        name: b"client_termfeatures",
        eval: client_termfeatures,
    },
    FormatVariable {
        name: b"client_termname",
        eval: client_termname,
    },
    FormatVariable {
        name: b"client_termtype",
        eval: client_termtype,
    },
    FormatVariable {
        name: b"client_theme",
        eval: client_theme,
    },
    FormatVariable {
        name: b"client_tty",
        eval: client_tty,
    },
    FormatVariable {
        name: b"client_uid",
        eval: client_uid,
    },
    FormatVariable {
        name: b"client_user",
        eval: client_user,
    },
    FormatVariable {
        name: b"client_utf8",
        eval: client_utf8,
    },
    FormatVariable {
        name: b"client_width",
        eval: client_width,
    },
    FormatVariable {
        name: b"client_written",
        eval: client_written,
    },
];

fn find_meta<'a>(view: &'a VariableView<'_>) -> Option<&'a ClientMeta> {
    let cid = view.target.client?;
    let index = view.clients.binary_search_by_key(&cid, |m| m.id).ok()?;
    Some(&view.clients[index])
}

fn client_name(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(client) = view.state.client(cid)
    {
        out.extend_from_slice(client.name);
    }
}

fn client_tty(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(client) = view.state.client(cid)
    {
        out.extend_from_slice(client.tty);
    }
}

fn client_session(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(sid) = view.state.client(cid).and_then(|c| c.session)
        && let Some(session) = view.state.session(sid)
    {
        out.extend_from_slice(session.name);
    }
}

fn client_last_session(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(meta) = find_meta(view)
        && let Some(last) = meta.last_session
        && let Some(session) = view.state.session(last)
    {
        out.extend_from_slice(session.name);
    }
}

fn client_flags(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        view.mark_present();
        format_client_flags(cs.flags, cs.pause_age_ms, out);
    }
}

fn client_readonly(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        out.push(if cs.flags.contains(ClientFlags::READONLY) {
            b'1'
        } else {
            b'0'
        });
    } else if view.target.client.is_none() && view.target.unattached_client {
        out.push(b'0');
    }
}

fn client_control_mode(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        out.push(if cs.flags.contains(ClientFlags::CONTROL) {
            b'1'
        } else {
            b'0'
        });
    } else if view.target.client.is_none() && view.target.unattached_client {
        out.push(b'0');
    }
}

fn client_key_table(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(table) = view.modes.client_key_table(view.state, view.options, cid)
    {
        out.extend_from_slice(table);
    }
}

fn client_prefix(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(cid) = view.target.client else {
        if view.target.unattached_client {
            out.push(b'0');
        }
        return;
    };
    let Some(table) = view.modes.client_key_table(view.state, view.options, cid) else {
        return;
    };
    let session = view.state.client(cid).and_then(|c| c.session);
    let node = match session {
        Some(sid) => Node::Session(OptSessionId(sid.raw())),
        None => Node::GlobalSession,
    };
    let default_table: &[u8] = match view.options.get(node, b"key-table") {
        Some((_, entry)) => match &entry.value {
            OptionValue::Scalar(ScalarValue::String(bytes)) if !bytes.is_empty() => {
                bytes.as_slice()
            }
            _ => b"root",
        },
        None => b"root",
    };
    out.push(if table == default_table { b'0' } else { b'1' });
}

fn client_colours(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(cid) = view.target.client else {
        return;
    };
    let Some(cs) = view.client_store.get(cid) else {
        return;
    };
    if !cs.tty_started {
        return;
    }
    if let Some(meta) = find_meta(view)
        && meta.features.contains(TerminalFeatures::RGB)
    {
        out.extend_from_slice(b"16777216");
    }
}

fn client_width(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(meta) = find_meta(view) {
        push_display(out, meta.width);
    } else if view.target.client.is_none() && view.target.unattached_client {
        out.extend_from_slice(b"80");
    }
}

fn client_height(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
        && cs.tty_started
        && let Some(meta) = find_meta(view)
    {
        push_display(out, meta.height);
    }
}

fn client_cell_width(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
        && cs.tty_started
    {
        push_display(out, cs.cell_width);
    }
}

fn client_cell_height(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
        && cs.tty_started
    {
        push_display(out, cs.cell_height);
    }
}

fn client_termname(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        out.extend_from_slice(&cs.termname);
    }
}

fn client_termtype(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        view.mark_present();
        out.extend_from_slice(&cs.termtype);
    }
}

fn client_termfeatures(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some(meta) = find_meta(view) else {
        return;
    };
    let start = out.len();
    let pairs: &[(TerminalFeatures, &[u8])] = &[
        (TerminalFeatures::CLIPBOARD, b"clipboard,"),
        (TerminalFeatures::HYPERLINKS, b"hyperlinks,"),
        (TerminalFeatures::EXTENDED_KEYS, b"extkeys,"),
        (TerminalFeatures::FOCUS_EVENTS, b"focus,"),
        (TerminalFeatures::RGB, b"RGB,"),
        (TerminalFeatures::SYNC_OUTPUT, b"sync,"),
        (TerminalFeatures::UTF8, b"utf8,"),
    ];
    for &(bit, text) in pairs {
        if meta.features.contains(bit) {
            out.extend_from_slice(text);
        }
    }
    if out.len() > start {
        let _ = out.pop();
    }
}

fn client_theme(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
        && let Some(theme) = cs.theme
    {
        match theme {
            ClientTheme::Dark => out.extend_from_slice(b"dark"),
            ClientTheme::Light => out.extend_from_slice(b"light"),
        }
    }
}

fn client_uid(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
        && let Some(uid) = cs.uid
    {
        push_display(out, uid);
    }
}

fn client_user(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        out.extend_from_slice(&cs.user);
    }
}

fn client_utf8(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        out.push(if cs.flags.contains(ClientFlags::UTF8) {
            b'1'
        } else {
            b'0'
        });
    }
}

fn client_pid(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        push_display(out, cs.pid);
    }
}

fn client_activity(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(client) = view.state.client(cid)
    {
        push_display(out, client.activity.sec);
    }
}

fn client_created(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        push_display(out, cs.created_ms / 1_000);
    }
}

fn client_discarded(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        push_display(out, cs.discarded);
    }
}

fn client_written(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(cid) = view.target.client
        && let Some(cs) = view.client_store.get(cid)
    {
        push_display(out, cs.written);
    }
}
