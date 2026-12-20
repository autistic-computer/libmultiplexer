use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    io::{BufRead, Write},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::Path,
};

use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, CompletionOutcome, CopyAction, Engine, EngineStartup,
    ExecutableCheck, Input, KeyCode, MouseEncoding, Output, PaneExitStatus, PaneFact,
    PaneMouseModes, RawMouseEvent, ReplyKind, Request, RequestId, RequestKind, TerminalFeatures,
};
use multiplexer_state::{ClientId, Limits, PaneId};

use crate::{
    encode_hex, hex_decode, parse_button, parse_flag, parse_key, parse_modifiers, parse_u32,
    parse_u64,
};

const BASE_TIME_MS: u64 = 1_700_000_000_000;
const HOST_SETTLE_MAX: u32 = 1_024;
const DEADLINE_STEPS_MAX: u32 = 1_024;

enum EngineEvent {
    Key { client: String, key: KeyCode },
    Mouse(RawMouseEvent),
    Cmd(Vec<Vec<u8>>),
    CheckTables,
}

struct TimedEngineEvent {
    time_ms: u64,
    payload: EngineEvent,
}

struct EngineScenario {
    width: u32,
    height: u32,
    pre_cmds: Vec<Vec<Vec<u8>>>,
    clients: BTreeMap<String, bool>,
    setup_cmds: Vec<Vec<Vec<u8>>>,
    bind_cmds: Vec<Vec<Vec<u8>>>,
    events: Vec<TimedEngineEvent>,
    finish_ms: u64,
}

struct Host {
    engine: Engine,
    output: Output,
    next_pid: u32,
    next_deadline: Option<u64>,
    pane_bytes: BTreeMap<u32, Vec<u8>>,
    popup_bytes: Vec<u8>,
    pending_mouse_modes: Vec<(PaneId, PaneMouseModes)>,
    pending_popup_exits: Vec<(ClientId, PaneExitStatus)>,
    copy_drags: BTreeMap<u32, (u32, u32, u32, u32)>,
}

enum PendingCompletion {
    Start(RequestId, u32),
    CopyDone(RequestId, bool),
    PopupOpened(RequestId),
    Executable(RequestId, ExecutableCheck),
}

impl Host {
    fn try_new() -> Result<Self, String> {
        let limits = Limits {
            sessions: 16,
            windows: 64,
            links: 128,
            panes: 128,
            panes_per_window: 64,
            queue_depth: 128,
        };
        let startup = EngineStartup {
            global_environment: vec![b"TZ=UTC".to_vec()],
            ..EngineStartup::default()
        };
        let engine =
            Engine::try_new_with_startup(limits, &startup).map_err(|err| err.to_string())?;
        Ok(Self {
            engine,
            output: Output::new(),
            next_pid: 1_000,
            next_deadline: None,
            pane_bytes: BTreeMap::new(),
            popup_bytes: Vec::new(),
            pending_mouse_modes: Vec::new(),
            pending_popup_exits: Vec::new(),
            copy_drags: BTreeMap::new(),
        })
    }

    fn submit(&mut self, now_ms: u64, input: Input<'_>) -> Result<Vec<ReplyKind>, String> {
        let mut all_replies = Vec::new();
        self.output.clear();
        self.engine.submit(now_ms, input, &mut self.output);
        self.next_deadline = self.output.deadline();
        for _ in 0..HOST_SETTLE_MAX {
            for reply in self.output.replies() {
                all_replies.push(reply.kind.clone());
            }
            let requests: Vec<Request> = self.output.requests().to_vec();
            self.output.clear();
            let mut completions: Vec<PendingCompletion> = Vec::new();
            for req in requests {
                match req.kind {
                    RequestKind::StartPane {
                        pane, environment, ..
                    } => {
                        self.pane_bytes.entry(pane.raw()).or_default();
                        if let Some(modes) = parse_pane_init_modes(&environment) {
                            self.pending_mouse_modes.push((pane, modes));
                        }
                        let pid = self.next_pid;
                        self.next_pid = self.next_pid.saturating_add(1);
                        completions.push(PendingCompletion::Start(req.id, pid));
                    }
                    RequestKind::WritePane { pane, data } => {
                        self.pane_bytes
                            .entry(pane.raw())
                            .or_default()
                            .extend_from_slice(&data);
                    }
                    RequestKind::CopyModeAction { pane, action, .. } => {
                        let exit_mode = self.record_copy_action(pane, &action);
                        completions.push(PendingCompletion::CopyDone(req.id, exit_mode));
                    }
                    RequestKind::OpenPopup {
                        client, arguments, ..
                    } => {
                        completions.push(PendingCompletion::PopupOpened(req.id));
                        if let Some(status) = popup_immediate_exit(&arguments) {
                            self.pending_popup_exits.push((client, status));
                        }
                    }
                    RequestKind::WritePopup { data, .. } => {
                        self.popup_bytes.extend_from_slice(&data);
                    }
                    RequestKind::CheckExecutable { path } => {
                        completions.push(PendingCompletion::Executable(
                            req.id,
                            check_executable(&path),
                        ));
                    }
                    _ => {}
                }
            }
            if completions.is_empty() {
                if let Some((client, status)) = self.pending_popup_exits.pop() {
                    self.engine.submit(
                        now_ms,
                        Input::PopupExited { client, status },
                        &mut self.output,
                    );
                    self.next_deadline = self.output.deadline();
                    continue;
                }
                break;
            }
            for item in completions {
                let outcome = match item {
                    PendingCompletion::Start(req_id, pid) => {
                        (req_id, CompletionOutcome::Started { pid })
                    }
                    PendingCompletion::CopyDone(req_id, exited) => (
                        req_id,
                        CompletionOutcome::CopyModeDone {
                            exited,
                            copied: None,
                            pipe_command: None,
                        },
                    ),
                    PendingCompletion::PopupOpened(req_id) => {
                        (req_id, CompletionOutcome::PopupOpened)
                    }
                    PendingCompletion::Executable(req_id, executable) => {
                        (req_id, CompletionOutcome::ExecutableChecked { executable })
                    }
                };
                self.engine.submit(
                    now_ms,
                    Input::Completion {
                        request: outcome.0,
                        outcome: outcome.1,
                    },
                    &mut self.output,
                );
                self.next_deadline = self.output.deadline();
            }
        }
        while let Some((pane, modes)) = self.pending_mouse_modes.pop() {
            self.output.clear();
            self.engine.submit(
                now_ms,
                Input::PaneFact {
                    pane,
                    fact: PaneFact::MouseModes(modes),
                },
                &mut self.output,
            );
            self.next_deadline = self.output.deadline();
        }
        self.engine
            .check_invariants()
            .map_err(|err| format!("invariant failed: {err:?}"))?;
        Ok(all_replies)
    }

    fn run_cmd(
        &mut self,
        now_ms: u64,
        client: Option<ClientId>,
        argv: &[&[u8]],
    ) -> Result<Vec<Vec<u8>>, String> {
        let replies = self.submit(
            now_ms,
            Input::Command {
                client,
                caller: Caller::empty(),
                arguments: argv,
            },
        )?;
        let mut lines = Vec::new();
        for kind in replies {
            match kind {
                ReplyKind::Ok { lines: mut l } => lines.append(&mut l),
                ReplyKind::OkRaw { data } => lines.push(data),
                ReplyKind::ClientConnected { .. } => {}
                ReplyKind::Error { message } => {
                    return Err(format!(
                        "command {:?} failed: {}",
                        argv.iter()
                            .map(|a| String::from_utf8_lossy(a).into_owned())
                            .collect::<Vec<_>>(),
                        String::from_utf8_lossy(&message)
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
        Ok(lines)
    }

    fn record_copy_action(&mut self, pane: PaneId, action: &CopyAction) -> bool {
        match action {
            CopyAction::MouseDragStart { x, y } => {
                self.copy_drags.insert(pane.raw(), (*x, *y, *x, *y));
                false
            }
            CopyAction::MouseDragUpdate { x, y } | CopyAction::MouseDragRelease { x, y } => {
                if let Some(entry) = self.copy_drags.get_mut(&pane.raw()) {
                    entry.2 = *x;
                    entry.3 = *y;
                }
                false
            }
            CopyAction::Cancel => {
                self.copy_drags.remove(&pane.raw());
                true
            }
            _ => false,
        }
    }

    fn drain_deadlines(&mut self, target_ms: u64) -> Result<(), String> {
        for _ in 0..DEADLINE_STEPS_MAX {
            let Some(deadline) = self.next_deadline else {
                break;
            };
            if deadline > target_ms {
                break;
            }
            let _ = self.submit(deadline, Input::Deadline)?;
        }
        Ok(())
    }
}

pub(crate) fn run_engine_mode<R: BufRead, W: Write>(reader: R, out: &mut W) -> Result<(), String> {
    let scenario = read_engine_scenario(reader)?;
    let mut host = Host::try_new()?;
    let client_ids = setup_engine(&mut host, &scenario)?;
    let mut tables_log = Vec::new();
    let mut last_ms = 0u64;

    for ev in &scenario.events {
        last_ms = last_ms.max(ev.time_ms);
        let now_ms = BASE_TIME_MS.saturating_add(ev.time_ms);
        host.drain_deadlines(now_ms)?;
        match &ev.payload {
            EngineEvent::Key { client, key } => {
                let cid = *client_ids
                    .get(client)
                    .ok_or_else(|| format!("unknown client '{client}'"))?;
                let _ = host.submit(
                    now_ms,
                    Input::KeyInput {
                        client: cid,
                        key: *key,
                    },
                )?;
            }
            EngineEvent::Mouse(raw) => {
                let cid = *client_ids
                    .get("A")
                    .ok_or_else(|| "missing default client A".to_owned())?;
                let _ = host.submit(
                    now_ms,
                    Input::Mouse {
                        client: cid,
                        event: *raw,
                    },
                )?;
            }
            EngineEvent::Cmd(argv) => {
                let refs: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
                let _ = host.run_cmd(now_ms, None, &refs)?;
            }
            EngineEvent::CheckTables => {
                for (name, &cid) in &client_ids {
                    let tty = format!("/dev/pts/{name}");
                    let lines = host.run_cmd(
                        now_ms,
                        None,
                        &[
                            b"display-message",
                            b"-p",
                            b"-c",
                            tty.as_bytes(),
                            b"#{client_key_table}",
                        ],
                    )?;
                    let tbl = lines
                        .first()
                        .map_or_else(String::new, |b| String::from_utf8_lossy(b).into_owned());
                    let _ = cid;
                    tables_log.push(format!("{name} {tbl}"));
                }
            }
        }
    }

    let final_ms = BASE_TIME_MS.saturating_add(scenario.finish_ms.max(last_ms));
    host.drain_deadlines(final_ms)?;

    let hits_lines = host.run_cmd(final_ms, None, &[b"show-options", b"-gqv", b"@hits"])?;
    let hits_raw = hits_lines
        .first()
        .map_or_else(String::new, |b| String::from_utf8_lossy(b).into_owned());
    if !hits_raw.is_empty() {
        let mut parts: Vec<&str> = hits_raw.split(',').collect();
        if parts.last() == Some(&"") {
            let _ = parts.pop();
        }
        for hit in parts {
            writeln!(out, "HIT {hit}").map_err(|err| err.to_string())?;
        }
    }
    for (pane_id, bytes) in &host.pane_bytes {
        if host
            .engine
            .state()
            .pane_detail(PaneId::new(*pane_id))
            .is_some()
        {
            writeln!(out, "PANE %{pane_id} {}", encode_hex(bytes))
                .map_err(|err| err.to_string())?;
        }
    }
    for table in &tables_log {
        writeln!(out, "TABLE {table}").map_err(|err| err.to_string())?;
    }
    let geom_lines = host.run_cmd(
        final_ms,
        None,
        &[
            b"list-panes",
            b"-s",
            b"-t",
            b"s0",
            b"-F",
            b"#{pane_id} #{pane_left} #{pane_top} #{pane_width} #{pane_height} #{pane_active} #{pane_in_mode}",
        ],
    )?;
    for line in &geom_lines {
        writeln!(out, "GEOM {}", String::from_utf8_lossy(line)).map_err(|err| err.to_string())?;
    }
    for (pane_id, (sx, sy, ex, ey)) in &host.copy_drags {
        if host
            .engine
            .state()
            .pane_detail(PaneId::new(*pane_id))
            .is_some()
        {
            writeln!(out, "COPY_DRAG %{pane_id} {sx} {sy} {ex} {ey}")
                .map_err(|err| err.to_string())?;
        }
    }
    writeln!(out, "POPUP {}", encode_hex(&host.popup_bytes)).map_err(|err| err.to_string())?;
    Ok(())
}

fn setup_engine(
    host: &mut Host,
    scenario: &EngineScenario,
) -> Result<BTreeMap<String, ClientId>, String> {
    let w_s = scenario.width.to_string();
    let h_s = scenario.height.to_string();
    let _ = host.run_cmd(
        BASE_TIME_MS,
        None,
        &[
            b"new-session",
            b"-d",
            b"-s",
            b"s0",
            b"-n",
            b"w0",
            b"-x",
            w_s.as_bytes(),
            b"-y",
            h_s.as_bytes(),
        ],
    )?;
    for cmd in &scenario.pre_cmds {
        let refs: Vec<&[u8]> = cmd.iter().map(Vec::as_slice).collect();
        let _ = host.run_cmd(BASE_TIME_MS, None, &refs)?;
    }

    let mut client_specs = scenario.clients.clone();
    client_specs.entry("A".to_owned()).or_insert(false);

    let mut client_ids = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    if client_specs.contains_key("A") {
        order.push("A".to_owned());
    }
    for name in client_specs.keys() {
        if name != "A" {
            order.push(name.clone());
        }
    }
    for name in order {
        let readonly = client_specs[&name];
        let tty = format!("/dev/pts/{name}");
        let replies = host.submit(
            BASE_TIME_MS,
            Input::ClientConnected {
                name: name.as_bytes(),
                tty: tty.as_bytes(),
                kind: ClientKind::Terminal,
                session: None,
                width: scenario.width,
                height: scenario.height,
                features: TerminalFeatures::UTF8
                    .union(TerminalFeatures::RGB)
                    .union(TerminalFeatures::HYPERLINKS),
                peer: ClientPeer::ServerOwner,
            },
        )?;
        let cid = match replies.first() {
            Some(ReplyKind::ClientConnected { client }) => *client,
            other => return Err(format!("expected ClientConnected, got {other:?}")),
        };
        if readonly {
            let _ = host.run_cmd(
                BASE_TIME_MS,
                Some(cid),
                &[b"attach-session", b"-r", b"-t", b"s0"],
            )?;
        } else {
            let _ = host.run_cmd(BASE_TIME_MS, Some(cid), &[b"attach-session", b"-t", b"s0"])?;
        }
        client_ids.insert(name, cid);
    }

    for cmd in &scenario.setup_cmds {
        let refs: Vec<&[u8]> = cmd.iter().map(Vec::as_slice).collect();
        let _ = host.run_cmd(BASE_TIME_MS, None, &refs)?;
    }
    for cmd in &scenario.bind_cmds {
        let refs: Vec<&[u8]> = cmd.iter().map(Vec::as_slice).collect();
        let _ = host.run_cmd(BASE_TIME_MS, None, &refs)?;
    }
    Ok(client_ids)
}

fn check_executable(raw_path: &[u8]) -> ExecutableCheck {
    let nul = raw_path
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(raw_path.len());
    let path = &raw_path[..nul];
    if !path.is_empty()
        && fs::metadata(Path::new(OsStr::from_bytes(path)))
            .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
    {
        ExecutableCheck::Executable
    } else {
        ExecutableCheck::NotExecutable
    }
}

fn popup_immediate_exit(arguments: &[Vec<u8>]) -> Option<PaneExitStatus> {
    let [cmd] = arguments else {
        return None;
    };
    match cmd.trim_ascii() {
        b"true" => Some(PaneExitStatus::Exited(0)),
        b"false" => Some(PaneExitStatus::Exited(1)),
        _ => None,
    }
}

fn parse_pane_init_modes(env: &[(Vec<u8>, Vec<u8>)]) -> Option<PaneMouseModes> {
    let val = env
        .iter()
        .find(|(k, _)| k == b"MUX_PANE_INIT")
        .map(|(_, v)| v.as_slice())?;
    let mut modes = PaneMouseModes::NONE;
    for tok in val.split(|&b| b == b',') {
        match tok {
            b"1000" => modes = modes.union(PaneMouseModes::STANDARD),
            b"1002" => modes = modes.union(PaneMouseModes::BUTTON),
            b"1003" => modes = modes.union(PaneMouseModes::ALL),
            b"1005" => modes = modes.union(PaneMouseModes::UTF8),
            b"1006" => modes = modes.union(PaneMouseModes::SGR),
            _ => {}
        }
    }
    (modes != PaneMouseModes::NONE).then_some(modes)
}

fn read_engine_scenario<R: BufRead>(mut reader: R) -> Result<EngineScenario, String> {
    let mut scenario = EngineScenario {
        width: 80,
        height: 24,
        pre_cmds: Vec::new(),
        clients: BTreeMap::new(),
        setup_cmds: Vec::new(),
        bind_cmds: Vec::new(),
        events: Vec::new(),
        finish_ms: 0,
    };
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).map_err(|err| err.to_string())?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        parse_engine_line(&mut scenario, trimmed)?;
    }
    Ok(scenario)
}

fn parse_engine_line(scenario: &mut EngineScenario, line: &str) -> Result<(), String> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    match parts.as_slice() {
        ["size", w, h] => {
            scenario.width = parse_u32(w)?;
            scenario.height = parse_u32(h)?;
        }
        ["client", name, ro] => {
            scenario.clients.insert((*name).to_owned(), parse_flag(ro)?);
        }
        ["pre-cmd", rest @ ..] => {
            scenario.pre_cmds.push(decode_hex_argv(rest)?);
        }
        ["setup-cmd", rest @ ..] => {
            scenario.setup_cmds.push(decode_hex_argv(rest)?);
        }
        ["bind-cmd", rest @ ..] => {
            scenario.bind_cmds.push(decode_hex_argv(rest)?);
        }
        ["event", rest @ ..] => {
            scenario.events.push(parse_engine_event(rest)?);
        }
        ["finish", ms] => {
            scenario.finish_ms = parse_u64(ms)?;
        }
        _ => return Err(format!("invalid engine scenario line: {line}")),
    }
    Ok(())
}

fn decode_hex_argv(tokens: &[&str]) -> Result<Vec<Vec<u8>>, String> {
    if tokens.is_empty() {
        return Err("empty command argv".to_owned());
    }
    let mut argv = Vec::with_capacity(tokens.len());
    for tok in tokens {
        argv.push(hex_decode(tok)?);
    }
    Ok(argv)
}

fn parse_engine_event(parts: &[&str]) -> Result<TimedEngineEvent, String> {
    if parts.len() < 2 {
        return Err(format!("short engine event: {parts:?}"));
    }
    let time_ms = parse_u64(parts[0])?;
    let payload = match &parts[1..] {
        ["key", key] => EngineEvent::Key {
            client: "A".to_owned(),
            key: parse_key(key)?,
        },
        ["client-key", cname, key] => EngineEvent::Key {
            client: (*cname).to_owned(),
            key: parse_key(key)?,
        },
        ["check-tables"] => EngineEvent::CheckTables,
        ["cmd", rest @ ..] => EngineEvent::Cmd(decode_hex_argv(rest)?),
        ["mouse", kind, btn, x, y, mods] => {
            let button = parse_button(btn)?;
            let ev_kind = match *kind {
                "down" => multiplexer_input::MouseEventKind::Down(button),
                "up" => multiplexer_input::MouseEventKind::Up(Some(button)),
                "drag" => multiplexer_input::MouseEventKind::Drag(button),
                other => return Err(format!("unknown button mouse kind: {other}")),
            };
            EngineEvent::Mouse(RawMouseEvent {
                x: parse_u32(x)?,
                y: parse_u32(y)?,
                kind: ev_kind,
                modifiers: parse_modifiers(mods)?,
                encoding: MouseEncoding::Sgr,
            })
        }
        ["mouse", kind, x, y, mods] => {
            let (ev_kind, encoding) = match *kind {
                "move" => (multiplexer_input::MouseEventKind::Move, MouseEncoding::Sgr),
                "wheel-up" => (
                    multiplexer_input::MouseEventKind::WheelUp,
                    MouseEncoding::Sgr,
                ),
                "wheel-down" => (
                    multiplexer_input::MouseEventKind::WheelDown,
                    MouseEncoding::Sgr,
                ),
                "up-x10" => (
                    multiplexer_input::MouseEventKind::Up(None),
                    MouseEncoding::Legacy,
                ),
                other => return Err(format!("unknown mouse kind: {other}")),
            };
            EngineEvent::Mouse(RawMouseEvent {
                x: parse_u32(x)?,
                y: parse_u32(y)?,
                kind: ev_kind,
                modifiers: parse_modifiers(mods)?,
                encoding,
            })
        }
        _ => return Err(format!("invalid engine event payload: {parts:?}")),
    };
    Ok(TimedEngineEvent { time_ms, payload })
}
