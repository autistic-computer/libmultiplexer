use std::env;
use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::fs::OpenOptions;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use multiplexer_state::{
    ActivityStamp, BorderStatus, ClientId, ClientSpec, LINKS_MAX, Limits, LinkRef, LinkSpec,
    MarkedSpec, PANES_MAX, PaneFlags, PaneId, PaneRect, PaneSpec, SESSIONS_MAX, SessionId,
    SessionSpec, SnapshotSpec, State, WINDOW_PANES_MAX, WINDOWS_MAX, WindowId, WindowSpec,
    find::{
        FindContext, FindFix, FindFlags, FindOutcome, FindState, FindType, NotCoveredReason,
        resolve,
    },
};
use multiplexer_text::{glob, push_display};

#[derive(Clone)]
struct RawSession {
    id: SessionId,
    name: Vec<u8>,
    attached: u32,
    activity: ActivityStamp,
    links: Vec<LinkSpec>,
    current: Option<u32>,
    last_windows: Vec<u32>,
}

#[derive(Clone)]
struct RawWindow {
    id: WindowId,
    name: Vec<u8>,
    width: u32,
    height: u32,
    pane_base_index: u32,
    border_status: BorderStatus,
    panes: Vec<PaneSpec>,
    active: Option<PaneId>,
    last_panes: Vec<PaneId>,
    z_order: Vec<PaneId>,
}

#[derive(Clone, Copy)]
struct RawMark {
    session: SessionId,
    index: u32,
    pane: PaneId,
    raw: i32,
}

#[derive(Default)]
struct Builder {
    sessions: Vec<RawSession>,
    windows: Vec<RawWindow>,
    clients: Vec<ClientSpec>,
    marked: Option<RawMark>,
    client: Option<ClientId>,
    current: Option<RawMark>,
}

impl Builder {
    fn reset(&mut self) {
        self.sessions.clear();
        self.windows.clear();
        self.clients.clear();
        self.marked = None;
        self.client = None;
        self.current = None;
    }

    fn build_state(&self) -> Result<State, String> {
        let mut sessions = Vec::with_capacity(self.sessions.len());
        let mut total_links = 0_usize;
        for s in &self.sessions {
            let current_index = s
                .current
                .or_else(|| s.links.first().map(|link| link.index))
                .ok_or_else(|| format!("session {} has no current window", s.id))?;
            total_links += s.links.len();
            sessions.push(SessionSpec {
                id: s.id,
                name: s.name.clone(),
                attached: s.attached,
                activity: s.activity,
                default_width: 80,
                default_height: 24,
                links: s.links.clone(),
                current_index,
                last_indices: s.last_windows.clone(),
            });
        }
        let mut windows = Vec::with_capacity(self.windows.len());
        let mut total_panes = 0_usize;
        let mut max_panes_in_window = 1_u32;
        for w in &self.windows {
            let active_pane = w
                .active
                .or_else(|| w.panes.first().map(|pane| pane.id))
                .ok_or_else(|| format!("window {} has no active pane", w.id))?;
            total_panes += w.panes.len();
            let count = u32::try_from(w.panes.len()).unwrap_or(u32::MAX);
            max_panes_in_window = max_panes_in_window.max(count);
            windows.push(WindowSpec {
                id: w.id,
                name: w.name.clone(),
                width: w.width,
                height: w.height,
                pane_base_index: w.pane_base_index,
                border_status: w.border_status,
                panes: w.panes.clone(),
                active_pane,
                last_panes: w.last_panes.clone(),
                z_order: w.z_order.clone(),
                modal_pane: None,
            });
        }
        let marked = self.marked.map(|m| MarkedSpec {
            session: m.session,
            link_index: m.index,
            pane: m.pane,
        });
        let limits = Limits {
            sessions: clamp_limit(sessions.len(), SESSIONS_MAX),
            windows: clamp_limit(windows.len(), WINDOWS_MAX),
            links: clamp_limit(total_links, LINKS_MAX),
            panes: clamp_limit(total_panes, PANES_MAX),
            panes_per_window: max_panes_in_window.clamp(1, WINDOW_PANES_MAX),
            queue_depth: 1,
        };
        let state = State::from_snapshot(
            limits,
            SnapshotSpec {
                sessions,
                session_groups: Vec::new(),
                windows,
                clients: self.clients.clone(),
                marked,
            },
        )
        .map_err(|error| error.to_string())?;
        state
            .check_invariants()
            .map_err(|error| error.to_string())?;
        Ok(state)
    }

    fn build_context(&self, state: &State) -> FindContext {
        let current = match self.current {
            None => FindState::empty(),
            Some(m) => {
                let window = state
                    .window_link(m.session, m.index)
                    .map(|link| link.window);
                FindState {
                    session: Some(m.session),
                    link: Some(LinkRef {
                        session: m.session,
                        index: m.index,
                    }),
                    window,
                    pane: Some(m.pane),
                    index: m.raw,
                }
            }
        };
        FindContext {
            client: self.client,
            current,
            caller_pane: None,
        }
    }
}

struct Driver {
    builder: Builder,
    cached: Option<State>,
    state_ordinal: Option<u64>,
    differences_log: Option<OsString>,
    reply_buf: Vec<u8>,
}

struct LogProbe<'a> {
    kind: &'a str,
    flag_bits: u32,
    target_tok: &'a str,
    target: Option<&'a [u8]>,
    find_type: FindType,
    flags: FindFlags,
    raw_request: &'a str,
}

impl Driver {
    fn new(differences_log: Option<OsString>) -> Self {
        Self {
            builder: Builder::default(),
            cached: None,
            state_ordinal: None,
            differences_log,
            reply_buf: Vec::with_capacity(128),
        }
    }

    fn handle_line(&mut self, raw_line: &str) -> &[u8] {
        self.reply_buf.clear();
        let trimmed = raw_line.trim_end_matches(['\r', '\n']);
        let words: Vec<&str> = raw_line
            .trim_ascii()
            .split(' ')
            .filter(|word| !word.is_empty())
            .collect();
        let Some(&verb) = words.first() else {
            self.reply_buf.extend_from_slice(b"bad\n");
            return &self.reply_buf;
        };
        let args = &words[1..];
        let ok = match verb {
            "reset" => self.cmd_reset(args),
            "session" => self.cmd_session(args),
            "link" => self.cmd_link(args),
            "current" => self.cmd_current(args),
            "lastw" => self.cmd_lastw(args),
            "window" => self.cmd_window(args),
            "pane" => self.cmd_pane(args),
            "active" => self.cmd_active(args),
            "lastp" => self.cmd_lastp(args),
            "zorder" => self.cmd_zorder(args),
            "client" => self.cmd_client(args),
            "marked" => self.cmd_marked(args),
            "unmarked" => self.cmd_unmarked(args),
            "context" => self.cmd_context(args),
            "resolve" => self.cmd_resolve(args, trimmed),
            "fnmatch" => self.cmd_fnmatch(args),
            _ => false,
        };
        if !ok {
            self.reply_buf.clear();
            self.reply_buf.extend_from_slice(b"bad\n");
        }
        &self.reply_buf
    }

    fn cmd_reset(&mut self, args: &[&str]) -> bool {
        if !args.is_empty() {
            return false;
        }
        self.builder.reset();
        self.cached = None;
        self.state_ordinal = Some(match self.state_ordinal {
            None => 0,
            Some(prev) => prev.saturating_add(1),
        });
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_session(&mut self, args: &[&str]) -> bool {
        let [id, name, attached, sec, usec] = *args else {
            return false;
        };
        let (Some(id), Some(name), Some(attached), Some(sec), Some(usec)) = (
            parse_u32(id),
            decode_hex(name),
            parse_u32(attached),
            parse_i64(sec),
            parse_i64(usec),
        ) else {
            return false;
        };
        self.builder.sessions.push(RawSession {
            id: SessionId::new(id),
            name,
            attached,
            activity: ActivityStamp::new(sec, usec),
            links: Vec::new(),
            current: None,
            last_windows: Vec::new(),
        });
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_link(&mut self, args: &[&str]) -> bool {
        let [session, index, window] = *args else {
            return false;
        };
        let (Some(session), Some(index), Some(window)) =
            (parse_u32(session), parse_u32(index), parse_u32(window))
        else {
            return false;
        };
        let sid = SessionId::new(session);
        let link = LinkSpec {
            index,
            window: WindowId::new(window),
        };
        for item in &mut self.builder.sessions {
            if item.id == sid {
                item.links.push(link);
            }
        }
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_current(&mut self, args: &[&str]) -> bool {
        let [session, index] = *args else {
            return false;
        };
        let (Some(session), Some(index)) = (parse_u32(session), parse_u32(index)) else {
            return false;
        };
        let sid = SessionId::new(session);
        for item in &mut self.builder.sessions {
            if item.id == sid {
                item.current = Some(index);
            }
        }
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_lastw(&mut self, args: &[&str]) -> bool {
        let Some((&session_tok, rest)) = args.split_first() else {
            return false;
        };
        let Some(session) = parse_u32(session_tok) else {
            return false;
        };
        let Some(indices): Option<Vec<u32>> = rest.iter().map(|tok| parse_u32(tok)).collect()
        else {
            return false;
        };
        let sid = SessionId::new(session);
        for item in &mut self.builder.sessions {
            if item.id == sid {
                item.last_windows.clone_from(&indices);
            }
        }
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_window(&mut self, args: &[&str]) -> bool {
        let [id, name, sx, sy, base, status] = *args else {
            return false;
        };
        let (Some(id), Some(name), Some(sx), Some(sy), Some(base), Some(border_status)) = (
            parse_u32(id),
            decode_hex(name),
            parse_u32(sx),
            parse_u32(sy),
            parse_u32(base),
            parse_border(status),
        ) else {
            return false;
        };
        self.builder.windows.push(RawWindow {
            id: WindowId::new(id),
            name,
            width: sx,
            height: sy,
            pane_base_index: base,
            border_status,
            panes: Vec::new(),
            active: None,
            last_panes: Vec::new(),
            z_order: Vec::new(),
        });
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_pane(&mut self, args: &[&str]) -> bool {
        let [window, id, x, y, sx, sy, point, tty, pty] = *args else {
            return false;
        };
        let (
            Some(window),
            Some(id),
            Some(x),
            Some(y),
            Some(sx),
            Some(sy),
            Some(active_point),
            Some(tty),
        ) = (
            parse_u32(window),
            parse_u32(id),
            parse_i32(x),
            parse_i32(y),
            parse_u32(sx),
            parse_u32(sy),
            parse_u32(point),
            decode_hex(tty),
        )
        else {
            return false;
        };
        let rect = PaneRect {
            x,
            y,
            width: sx,
            height: sy,
        };
        let flags = if pty == "1" {
            PaneFlags::DEFAULT_TILED
        } else {
            PaneFlags::VISIBLE
        };
        let pane_id = PaneId::new(id);
        let pane = PaneSpec {
            id: pane_id,
            pid: 0,
            raw: rect,
            full: rect,
            active_point,
            tty,
            flags,
        };
        let wid = WindowId::new(window);
        for item in &mut self.builder.windows {
            if item.id == wid {
                item.panes.push(pane.clone());
                item.z_order.push(pane_id);
            }
        }
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_active(&mut self, args: &[&str]) -> bool {
        let [window, pane] = *args else {
            return false;
        };
        let (Some(window), Some(pane)) = (parse_u32(window), parse_u32(pane)) else {
            return false;
        };
        let wid = WindowId::new(window);
        let pid = PaneId::new(pane);
        for item in &mut self.builder.windows {
            if item.id == wid {
                item.active = Some(pid);
            }
        }
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_lastp(&mut self, args: &[&str]) -> bool {
        let Some((&window_tok, rest)) = args.split_first() else {
            return false;
        };
        let Some(window) = parse_u32(window_tok) else {
            return false;
        };
        let Some(panes): Option<Vec<PaneId>> = rest
            .iter()
            .map(|tok| parse_u32(tok).map(PaneId::new))
            .collect()
        else {
            return false;
        };
        let wid = WindowId::new(window);
        for item in &mut self.builder.windows {
            if item.id == wid {
                item.last_panes.clone_from(&panes);
            }
        }
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_zorder(&mut self, args: &[&str]) -> bool {
        let Some((&window_tok, rest)) = args.split_first() else {
            return false;
        };
        let Some(window) = parse_u32(window_tok) else {
            return false;
        };
        let Some(panes): Option<Vec<PaneId>> = rest
            .iter()
            .map(|tok| parse_u32(tok).map(PaneId::new))
            .collect()
        else {
            return false;
        };
        let wid = WindowId::new(window);
        for item in &mut self.builder.windows {
            if item.id == wid {
                item.z_order.clone_from(&panes);
            }
        }
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_client(&mut self, args: &[&str]) -> bool {
        let [name, tty, session, sec, usec, pane] = *args else {
            return false;
        };
        let (Some(name), Some(tty), Ok(session), Some(sec), Some(usec), Ok(tmux_pane)) = (
            decode_hex(name),
            decode_hex(tty),
            parse_opt_u32(session).map(|opt| opt.map(SessionId::new)),
            parse_i64(sec),
            parse_i64(usec),
            parse_none_or_hex(pane),
        ) else {
            return false;
        };
        self.builder.clients.push(ClientSpec {
            name,
            tty,
            session,
            activity: ActivityStamp::new(sec, usec),
            tmux_pane,
        });
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_marked(&mut self, args: &[&str]) -> bool {
        let [session, index, pane] = *args else {
            return false;
        };
        let (Some(session), Some(index), Some(pane)) =
            (parse_u32(session), parse_u32(index), parse_u32(pane))
        else {
            return false;
        };
        self.builder.marked = Some(RawMark {
            session: SessionId::new(session),
            index,
            pane: PaneId::new(pane),
            raw: -1,
        });
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_unmarked(&mut self, args: &[&str]) -> bool {
        if !args.is_empty() {
            return false;
        }
        self.builder.marked = None;
        self.cached = None;
        self.reply_buf.extend_from_slice(b"ok\n");
        true
    }

    fn cmd_context(&mut self, args: &[&str]) -> bool {
        match *args {
            [client] => {
                let Ok(client) = parse_opt_u32(client) else {
                    return false;
                };
                self.builder.client = client.map(ClientId::new);
                self.builder.current = None;
                self.reply_buf.extend_from_slice(b"ok\n");
                true
            }
            [client, session, index, pane, raw] => {
                let (Ok(client), Some(session), Some(index), Some(pane), Some(raw)) = (
                    parse_opt_u32(client),
                    parse_u32(session),
                    parse_u32(index),
                    parse_u32(pane),
                    parse_i32(raw),
                ) else {
                    return false;
                };
                self.builder.client = client.map(ClientId::new);
                self.builder.current = Some(RawMark {
                    session: SessionId::new(session),
                    index,
                    pane: PaneId::new(pane),
                    raw,
                });
                self.reply_buf.extend_from_slice(b"ok\n");
                true
            }
            _ => false,
        }
    }

    fn cmd_resolve(&mut self, args: &[&str], raw_request: &str) -> bool {
        let [kind_tok, flags_tok, target_tok] = *args else {
            return false;
        };
        let (Some(find_type), Some(flag_bits), Ok(target)) = (
            parse_find_type(kind_tok),
            parse_u32(flags_tok),
            parse_none_or_hex(target_tok),
        ) else {
            return false;
        };
        let flags = FindFlags::from_bits_truncate(flag_bits);
        if self.cached.is_none() {
            match self.builder.build_state() {
                Ok(state) => self.cached = Some(state),
                Err(error) => {
                    eprintln!("snapshot error: {error}");
                    return false;
                }
            }
        }
        let state = self.cached.as_ref().expect("cached state populated");
        let context = self.builder.build_context(state);
        let Ok(resolution) = resolve(state, &context, target.as_deref(), find_type, flags) else {
            return false;
        };
        if !resolution.fixes.is_empty() {
            let probe = LogProbe {
                kind: kind_tok,
                flag_bits,
                target_tok,
                target: target.as_deref(),
                find_type,
                flags,
                raw_request,
            };
            self.log_differences(
                state,
                &context,
                &probe,
                &resolution.outcome,
                resolution.fixes.as_slice(),
            );
        }
        format_outcome(&resolution.outcome, flags, &mut self.reply_buf);
        true
    }

    fn cmd_fnmatch(&mut self, args: &[&str]) -> bool {
        let [pattern_hex, name_hex] = *args else {
            return false;
        };
        let (Some(pattern), Some(name)) = (decode_hex(pattern_hex), decode_hex(name_hex)) else {
            return false;
        };
        match glob::matches(&pattern, &name) {
            Ok(true) => {
                self.reply_buf.extend_from_slice(b"match\n");
                true
            }
            Ok(false) => {
                self.reply_buf.extend_from_slice(b"nomatch\n");
                true
            }
            Err(_) => false,
        }
    }

    fn log_differences(
        &self,
        state: &State,
        context: &FindContext,
        probe: &LogProbe<'_>,
        outcome: &FindOutcome,
        fixes: &[FindFix],
    ) {
        let Some(path) = &self.differences_log else {
            return;
        };
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
            return;
        };
        let state_ord = self.state_ordinal.unwrap_or(0);
        let sig = StateSig { state, context }.to_string();
        let mut line = format!("{{\"state\":{state_ord},\"state_sig\":\"");
        append_json_escaped(&mut line, sig.as_bytes());
        line.push_str("\",\"kind\":\"");
        append_json_escaped(&mut line, probe.kind.as_bytes());
        line.push_str("\",\"flags\":");
        line.push_str(&probe.flag_bits.to_string());
        line.push_str(",\"target\":\"");
        append_json_escaped(&mut line, probe.target_tok.as_bytes());
        line.push_str("\",\"request\":\"");
        append_json_escaped(&mut line, probe.raw_request.as_bytes());
        line.push_str("\",\"quirks\":[");
        for (idx, fix) in fixes.iter().enumerate() {
            if idx > 0 {
                line.push(',');
            }
            line.push('"');
            line.push_str(fix.quirk_id());
            line.push('"');
        }
        line.push_str("],\"facts\":");
        let facts = FactsJson {
            state,
            context,
            probe,
            outcome,
            fixes,
        };
        line.push_str(&facts.to_string());
        line.push_str("}\n");
        let _ = file.write_all(line.as_bytes());
    }
}

fn main() -> ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut driver = Driver::new(env::var_os("MUX_DIFFERENCES_LOG"));
    let mut line = String::new();

    loop {
        line.clear();
        let read = match reader.read_line(&mut line) {
            Ok(count) => count,
            Err(error) => {
                eprintln!("stdin read error: {error}");
                return ExitCode::from(1);
            }
        };
        if read == 0 {
            return ExitCode::SUCCESS;
        }
        let reply = driver.handle_line(&line);
        if let Err(error) = writer.write_all(reply).and_then(|()| writer.flush()) {
            eprintln!("stdout write error: {error}");
            return ExitCode::from(1);
        }
    }
}

fn format_outcome(outcome: &FindOutcome, flags: FindFlags, out: &mut Vec<u8>) {
    match outcome {
        FindOutcome::Found(fs) => {
            out.extend_from_slice(b"found ");
            write_find_state(fs, out);
            out.push(b'\n');
        }
        FindOutcome::Failed {
            message,
            reported,
            state,
        } => {
            out.extend_from_slice(if *reported {
                b"failed 1 "
            } else {
                b"failed 0 "
            });
            write_hex(message, out);
            out.push(b' ');
            write_find_state(state, out);
            out.push(b'\n');
        }
        FindOutcome::NotCovered(NotCoveredReason::MouseTarget) => {
            out.extend_from_slice(if flags.is_silent() {
                b"failed 0 "
            } else {
                b"failed 1 "
            });
            write_hex(b"no mouse target", out);
            out.push(b' ');
            write_find_state(&FindState::empty(), out);
            out.push(b'\n');
        }
        FindOutcome::Fatal => {
            out.extend_from_slice(b"fatal\n");
        }
    }
}

fn write_find_state(state: &FindState, out: &mut Vec<u8>) {
    match state.session {
        Some(sid) => {
            push_display(out, format_args!("${}", sid.raw()));
        }
        None => out.push(b'-'),
    }
    out.push(b' ');
    match state.link {
        Some(link) => {
            push_display(out, format_args!("{}:{}", link.session.raw(), link.index));
        }
        None => out.push(b'-'),
    }
    out.push(b' ');
    match state.window {
        Some(wid) => {
            push_display(out, format_args!("@{}", wid.raw()));
        }
        None => out.push(b'-'),
    }
    out.push(b' ');
    match state.pane {
        Some(pid) => {
            push_display(out, format_args!("%{}", pid.raw()));
        }
        None => out.push(b'-'),
    }
    push_display(out, format_args!(" {}", state.index));
}

fn clamp_limit(count: usize, max: u32) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX).clamp(1, max)
}

fn parse_u32(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_i32(text: &str) -> Option<i32> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_i64(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_opt_u32(text: &str) -> Result<Option<u32>, ()> {
    if text == "-" {
        Ok(None)
    } else {
        parse_u32(text).map(Some).ok_or(())
    }
}

fn parse_none_or_hex(text: &str) -> Result<Option<Vec<u8>>, ()> {
    if text == "none" {
        Ok(None)
    } else {
        decode_hex(text).map(Some).ok_or(())
    }
}

fn parse_border(text: &str) -> Option<BorderStatus> {
    match text {
        "off" => Some(BorderStatus::Off),
        "top" => Some(BorderStatus::Top),
        "bottom" => Some(BorderStatus::Bottom),
        _ => None,
    }
}

fn parse_find_type(text: &str) -> Option<FindType> {
    match text {
        "pane" => Some(FindType::Pane),
        "window" => Some(FindType::Window),
        "session" => Some(FindType::Session),
        _ => None,
    }
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if text == "-" {
        return Some(Vec::new());
    }
    let bytes = text.as_bytes();
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(pairs.len());
    for &[high, low] in pairs {
        let hi = hex_value(high)?;
        let lo = hex_value(low)?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn write_hex(bytes: &[u8], out: &mut Vec<u8>) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    if bytes.is_empty() {
        out.push(b'-');
        return;
    }
    out.reserve(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)]);
        out.push(DIGITS[usize::from(byte & 0x0f)]);
    }
}

fn append_json_escaped(out: &mut String, raw: &[u8]) {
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

fn append_hex_str(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    for &byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

fn border_name(status: BorderStatus) -> &'static str {
    match status {
        BorderStatus::Off => "off",
        BorderStatus::Top => "top",
        BorderStatus::Bottom => "bottom",
    }
}

struct StateSig<'a> {
    state: &'a State,
    context: &'a FindContext,
}

impl fmt::Display for StateSig<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { state, context } = *self;
        f.write_str("c=")?;
        match context
            .client
            .and_then(|cid| state.client(cid))
            .and_then(|client| client.session)
        {
            Some(sid) => write!(f, "${}", sid.raw())?,
            None => f.write_char('-')?,
        }
        f.write_str("|m=")?;
        match state.marked_pane() {
            Some(mark) => write!(
                f,
                "${}:{}:%{}",
                mark.session.raw(),
                mark.link_index,
                mark.pane.raw()
            )?,
            None => f.write_char('-')?,
        }
        let mut sessions = Vec::new();
        state.collect_sessions(&mut sessions);
        sessions.sort_unstable_by_key(|sid| sid.raw());
        let mut windows = Vec::new();
        let mut links = Vec::new();
        f.write_str("|s=")?;
        for (s_idx, sid) in sessions.into_iter().enumerate() {
            if s_idx > 0 {
                f.write_char(',')?;
            }
            let Some(snap) = state.session(sid) else {
                continue;
            };
            write!(f, "${}:{}:[", sid.raw(), snap.current_window_index)?;
            state.collect_session_links(sid, &mut links);
            for (l_idx, link) in links.iter().enumerate() {
                if l_idx > 0 {
                    f.write_char(',')?;
                }
                write!(f, "{}@{}", link.index, link.window.raw())?;
                windows.push(link.window);
            }
            f.write_char(']')?;
        }
        windows.sort_unstable_by_key(|wid| wid.raw());
        windows.dedup();
        let mut panes = Vec::new();
        f.write_str("|w=")?;
        for (w_idx, wid) in windows.into_iter().enumerate() {
            if w_idx > 0 {
                f.write_char(',')?;
            }
            let Some(win) = state.window(wid) else {
                continue;
            };
            let base = state.window_pane_base_index(wid).unwrap_or(0);
            let border = state.window_border_status(wid).map_or("off", border_name);
            write!(
                f,
                "@{}:{}:{}:%{}:[",
                wid.raw(),
                base,
                border,
                win.active_pane.raw()
            )?;
            state.collect_window_panes(wid, &mut panes);
            panes.sort_unstable_by_key(|pid| pid.raw());
            for (p_idx, pid) in panes.iter().enumerate() {
                if p_idx > 0 {
                    f.write_char(',')?;
                }
                write!(f, "%{}", pid.raw())?;
            }
            f.write_char(']')?;
        }
        Ok(())
    }
}

struct FactsJson<'a> {
    state: &'a State,
    context: &'a FindContext,
    probe: &'a LogProbe<'a>,
    outcome: &'a FindOutcome,
    fixes: &'a [FindFix],
}

impl fmt::Display for FactsJson<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.fixes.contains(&FindFix::ActiveSessionUnset)
            && let FindOutcome::Found(fs) = self.outcome
            && let (Some(sid), Some(link), Some(wid), Some(pid)) =
                (fs.session, fs.link, fs.window, fs.pane)
        {
            return write!(
                f,
                "{{\"client_session\":\"${}\",\"current_index\":{},\"current_window\":\"@{}\",\"active_pane\":\"%{}\"}}",
                sid.raw(),
                link.index,
                wid.raw(),
                pid.raw()
            );
        }
        if self.fixes.contains(&FindFix::CanFailPartialState)
            && let FindOutcome::Failed {
                message,
                state: model_fs,
                ..
            } = self.outcome
        {
            return append_canfail_facts(
                f,
                self.state,
                self.context,
                self.probe,
                message,
                model_fs,
            );
        }
        f.write_str("{}")
    }
}

fn append_canfail_facts(
    f: &mut fmt::Formatter<'_>,
    state: &State,
    context: &FindContext,
    probe: &LogProbe<'_>,
    message: &[u8],
    model_fs: &FindState,
) -> fmt::Result {
    let Some(sid) = model_fs.session else {
        return f.write_str("{}");
    };
    let Some(sess) = state.session(sid) else {
        return f.write_str("{}");
    };
    let cur_idx = sess.current_window_index;
    let Some(cur_link) = state.window_link(sid, cur_idx) else {
        return f.write_str("{}");
    };
    let non_canfail =
        FindFlags::from_bits_truncate(probe.flags.bits() & !FindFlags::CANFAIL.bits());
    let Ok(raw_res) = resolve(state, context, probe.target, probe.find_type, non_canfail) else {
        return f.write_str("{}");
    };
    let FindOutcome::Failed { state: tmux_fs, .. } = raw_res.outcome else {
        return f.write_str("{}");
    };
    let Some(foreign_pane) = tmux_fs.pane else {
        return f.write_str("{}");
    };
    let Some(foreign_snap) = state.pane(foreign_pane) else {
        return f.write_str("{}");
    };
    let pane_part = message.strip_prefix(b"can't find pane: ").unwrap_or(b"");
    f.write_str("{\"scope\":\"")?;
    match (model_fs.link, model_fs.window) {
        (Some(link), Some(wid)) => {
            write!(
                f,
                "window\",\"session\":\"${}\",\"link_index\":{},\"window\":\"@{}\",",
                sid.raw(),
                link.index,
                wid.raw()
            )?;
        }
        _ => {
            write!(
                f,
                "session\",\"session\":\"${}\",\"link_index\":null,\"window\":null,",
                sid.raw()
            )?;
        }
    }
    write!(
        f,
        "\"session_current_index\":{},\"session_current_window\":\"@{}\",\"foreign_pane\":\"%{}\",\"foreign_window\":\"@{}\",\"pane_part_hex\":\"",
        cur_idx,
        cur_link.window.raw(),
        foreign_pane.raw(),
        foreign_snap.window.raw()
    )?;
    append_hex_str(f, pane_part)?;
    f.write_str("\"}")
}
