use std::{collections::VecDeque, fmt::Write as _};

use multiplexer_engine::{
    AccountKind, Caller, CaptureScreen, ClearHyperlinks, ClientBytesKind, ClientExitReason,
    ClientKind, ClientPeer, ClientTheme, ClientViewBuffer, ClientViewError, Colour,
    CompletionOutcome, Engine, EngineStartup, ExpandError, FormatTarget, HostInfo, Input,
    JobOutputMode, JobStderr, KeyCode, KeyParse, MenuBorderLines, MouseButton, MouseEncoding,
    MouseEventKind, MouseModifiers, Output, PaneCaptureResult, PaneCaptureSource, PaneColours,
    PaneExitStatus, PaneFact, PaneFactAnswer, PaneFactAnswerValue, PaneFactQueryKindRef,
    PaneFactQueryRef, PaneMouseModes, PaneSearchCase, PaneSearchMatch, PaneShellMark,
    PaneStartMode, PopupFact, RangeTarget, RawMouseEvent, RedrawScope, Reply, ReplyKind, Request,
    RequestKind, ResolvedAccount, SpanKind, TerminalFeatures,
};
use multiplexer_state::{ClientId, Limits, PaneDetail, PaneFlags, PaneId, SessionId, WindowId};

const EXPECTED_OUTPUT: &str = include_str!("engine.expected");
const FIRST_PID: u32 = 1000;

struct RustScenario {
    engine: Engine,
    output: Output,
    requests: VecDeque<Request>,
    replies: VecDeque<Reply>,
    now_ms: u64,
    next_pid: u32,
    refuse_next_start: bool,
    log: String,
}

impl RustScenario {
    fn new() -> Self {
        let limits = Limits {
            sessions: 16,
            windows: 32,
            links: 64,
            panes: 64,
            panes_per_window: 16,
            queue_depth: 64,
        };
        let startup = EngineStartup {
            shell: b"/bin/sh".to_vec(),
            editor: Some(b"vi".to_vec()),
            time_zone: None,
            global_environment: vec![b"MUX_BOOT=yes".to_vec()],
        };
        let mut engine = Engine::try_new_with_startup(limits, &startup).expect("valid scenario");
        engine.set_host_info(HostInfo {
            host: b"box.local".to_vec(),
            socket_path: b"/tmp/mux.sock".to_vec(),
            pid: Some(4321),
            start_time_sec: Some(1_700_000_000),
            uid: Some(1000),
            user: b"tester".to_vec(),
        });
        Self {
            engine,
            output: Output::new(),
            requests: VecDeque::new(),
            replies: VecDeque::new(),
            now_ms: 0,
            next_pid: FIRST_PID,
            refuse_next_start: false,
            log: String::new(),
        }
    }

    fn header(&mut self, title: &str) {
        let _ = writeln!(self.log, "== {title}");
    }

    fn submit(&mut self, input: Input<'_>) {
        self.output.clear();
        self.engine.submit(self.now_ms, input, &mut self.output);
        self.now_ms += 10;
        self.requests.extend(self.output.requests().iter().cloned());
        self.replies.extend(self.output.replies().iter().cloned());
    }

    fn drain(&mut self) {
        for _ in 0..128 {
            let Some(request) = self.requests.pop_front() else {
                break;
            };
            self.print_request(&request);
            self.handle_request(&request);
        }
        assert!(self.requests.is_empty(), "undrained requests");
        while let Some(reply) = self.replies.pop_front() {
            self.print_reply(&reply);
        }
    }

    fn handle_request(&mut self, request: &Request) {
        match &request.kind {
            RequestKind::StartPane { .. } => {
                if self.refuse_next_start {
                    self.refuse_next_start = false;
                    self.submit(Input::Completion {
                        request: request.id,
                        outcome: CompletionOutcome::Failed {
                            reason: b"spawn refused",
                        },
                    });
                } else {
                    let pid = self.next_pid;
                    self.next_pid += 1;
                    self.submit(Input::Completion {
                        request: request.id,
                        outcome: CompletionOutcome::Started { pid },
                    });
                }
            }
            RequestKind::GlobPaths { pattern } => {
                let matched: &[&[u8]] = &[pattern.as_slice()];
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::GlobMatched { paths: matched },
                });
            }
            RequestKind::ReadFile { path } => {
                assert_eq!(path.as_slice(), b"/etc/mux.conf");
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::FileRead {
                        contents: concat!(
                            "set-option -g @from_file loaded\n",
                            "set-hook -g pane-exited 'set-option -g -F @exited \"#{hook_pane}:#{pane_dead_status}\"'\n"
                        )
                        .as_bytes(),
                    },
                });
            }
            RequestKind::RunJob {
                command,
                output_mode,
                ..
            } => {
                if *output_mode == JobOutputMode::Stream {
                    assert_eq!(command.as_slice(), b"echo stream");
                    self.submit(Input::JobOutput {
                        request: request.id,
                        data: b"live-line\n",
                    });
                    return;
                }
                let job_out: &[u8] = if command.as_slice() == b"echo hi" {
                    b"job-hi\n"
                } else if command.as_slice() == b"echo later" {
                    b"delayed-ok\n"
                } else {
                    panic!("unexpected job command: {command:?}");
                };
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::JobFinished {
                        status: 0,
                        output: job_out,
                    },
                });
            }
            RequestKind::ClearPaneHistory { .. } => {
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PaneHistoryCleared,
                });
            }
            RequestKind::TrimPaneHistory { .. } => {
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PaneHistoryTrimmed,
                });
            }
            RequestKind::CapturePane { .. } => {
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PaneCaptured {
                        result: PaneCaptureResult::Bytes(b"line1\nline2\n"),
                    },
                });
            }
            RequestKind::OpenPopup { .. } => {
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PopupOpened,
                });
            }
            RequestKind::LookupAccount { kind, name } => {
                let account = if *kind == AccountKind::User && name.as_slice() == b"alice" {
                    Some(ResolvedAccount {
                        id: 2000,
                        name: b"alice",
                    })
                } else {
                    None
                };
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::AccountResolved { account },
                });
            }
            RequestKind::LookupAccountNames { queries } => {
                let answers: Vec<Option<&[u8]>> = queries
                    .iter()
                    .map(|q| match (q.kind, q.id) {
                        (AccountKind::User, 1000) => Some(b"tester".as_slice()),
                        (AccountKind::User, 2000) => Some(b"alice".as_slice()),
                        _ => None,
                    })
                    .collect();
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::AccountNamesResolved { names: &answers },
                });
            }
            RequestKind::CancelJob { .. }
            | RequestKind::WritePopup { .. }
            | RequestKind::ClosePopup { .. }
            | RequestKind::ResizePane { .. }
            | RequestKind::WritePane { .. }
            | RequestKind::ResetPane { .. }
            | RequestKind::ClosePane { .. }
            | RequestKind::PaneViewLine { .. }
            | RequestKind::ClientBytes { .. }
            | RequestKind::DetachClient { .. }
            | RequestKind::SuspendClient { .. }
            | RequestKind::LockClient { .. }
            | RequestKind::ExecClient { .. }
            | RequestKind::RedrawClient { .. }
            | RequestKind::QueryClipboard { .. }
            | RequestKind::QueryTerminalColours { .. }
            | RequestKind::ReportPaneColours { .. }
            | RequestKind::ClientMessage { .. }
            | RequestKind::PromptOpened { .. }
            | RequestKind::EndClient { .. }
            | RequestKind::SetClipboard { .. }
            | RequestKind::StopServer => {}
            other => panic!("unexpected request kind in scenario: {other:?}"),
        }
    }

    fn print_request(&mut self, request: &Request) {
        let id = request.id.raw();
        match &request.kind {
            RequestKind::StartPane {
                pane,
                width,
                height,
                arguments,
                shell,
                mode,
                directory,
                environment,
            } => {
                let mode_name = match mode {
                    PaneStartMode::LoginShell => "login",
                    PaneStartMode::ShellCommand => "shell",
                    PaneStartMode::Direct => "direct",
                };
                let _ = write!(
                    self.log,
                    "REQ id={id} start_pane pane=%{} size={width}x{height} mode={mode_name} shell=",
                    pane.raw()
                );
                write_escaped(&mut self.log, shell);
                self.log.push_str(" dir=");
                write_opt_escaped(&mut self.log, directory.as_deref());
                self.log.push_str(" args=[");
                for (index, arg) in arguments.iter().enumerate() {
                    if index > 0 {
                        self.log.push(',');
                    }
                    write_escaped(&mut self.log, arg);
                }
                self.log.push_str("] env=[");
                for (index, (k, v)) in environment.iter().enumerate() {
                    if index > 0 {
                        self.log.push(',');
                    }
                    write_escaped(&mut self.log, k);
                    self.log.push('=');
                    write_escaped(&mut self.log, v);
                }
                self.log.push_str("]\n");
            }
            RequestKind::ResizePane {
                pane,
                width,
                height,
            } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} resize_pane pane=%{} size={width}x{height}",
                    pane.raw()
                );
            }
            RequestKind::WritePane { pane, data } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} write_pane pane=%{} data=",
                    pane.raw()
                );
                write_escaped(&mut self.log, data);
                self.log.push('\n');
            }
            RequestKind::ResetPane { pane } => {
                let _ = writeln!(self.log, "REQ id={id} reset_pane pane=%{}", pane.raw());
            }
            RequestKind::ClosePane { pane } => {
                let _ = writeln!(self.log, "REQ id={id} close_pane pane=%{}", pane.raw());
            }
            RequestKind::RunJob {
                command,
                directory,
                environment,
                stderr,
                output_mode,
            } => {
                let stderr_name = match stderr {
                    JobStderr::Discard => "discard",
                    JobStderr::Capture => "capture",
                };
                let out_mode_name = match output_mode {
                    JobOutputMode::OnExit => "on_exit",
                    JobOutputMode::Stream => "stream",
                };
                let _ = write!(self.log, "REQ id={id} run_job cmd=");
                write_escaped(&mut self.log, command);
                self.log.push_str(" dir=");
                write_opt_escaped(&mut self.log, directory.as_deref());
                let _ = writeln!(
                    self.log,
                    " env={} stderr={stderr_name} out={out_mode_name}",
                    environment.len()
                );
            }
            RequestKind::CancelJob { request: target } => {
                let _ = writeln!(self.log, "REQ id={id} cancel_job target={}", target.raw());
            }
            RequestKind::ClearPaneHistory { pane, hyperlinks } => {
                let mode = match hyperlinks {
                    ClearHyperlinks::Keep => 1_u32,
                    ClearHyperlinks::Clear => 2,
                };
                let _ = writeln!(
                    self.log,
                    "REQ id={id} clear_pane_history pane=%{} mode={mode}",
                    pane.raw()
                );
            }
            RequestKind::TrimPaneHistory { pane } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} trim_pane_history pane=%{}",
                    pane.raw()
                );
            }
            RequestKind::GlobPaths { pattern } => {
                let _ = write!(self.log, "REQ id={id} glob_paths pattern=");
                write_escaped(&mut self.log, pattern);
                self.log.push('\n');
            }
            RequestKind::ReadFile { path } => {
                let _ = write!(self.log, "REQ id={id} read_file path=");
                write_escaped(&mut self.log, path);
                self.log.push('\n');
            }
            RequestKind::ClientBytes { client, kind, data } => {
                let kind_name = match kind {
                    ClientBytesKind::Control => "control",
                    ClientBytesKind::Reply => "reply",
                };
                let _ = write!(
                    self.log,
                    "REQ id={id} client_bytes client={} kind={kind_name} data=",
                    client.raw()
                );
                write_escaped(&mut self.log, data);
                self.log.push('\n');
            }
            RequestKind::DetachClient {
                client,
                reason,
                session,
            } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} detach_client client={} reason={} session=",
                    client.raw(),
                    exit_reason_code(*reason)
                );
                write_opt_escaped(&mut self.log, session.as_deref());
                self.log.push('\n');
            }
            RequestKind::EndClient {
                client,
                reason,
                message,
            } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} end_client client={} reason={} msg=",
                    client.raw(),
                    exit_reason_code(*reason)
                );
                write_opt_escaped(&mut self.log, message.as_deref());
                self.log.push('\n');
            }
            RequestKind::SetClipboard {
                client,
                selection: _,
                data,
            } => {
                let _ = write!(self.log, "REQ id={id} set_clipboard ");
                match client {
                    Some(cid) => {
                        let _ = write!(self.log, "client={} data=", cid.raw());
                    }
                    None => self.log.push_str("client=- data="),
                }
                write_escaped(&mut self.log, data);
                self.log.push('\n');
            }
            RequestKind::RedrawClient { client, scope } => {
                let scope_code = match scope {
                    RedrawScope::All => 1_u32,
                    RedrawScope::Status => 2_u32,
                };
                let _ = writeln!(
                    self.log,
                    "REQ id={id} redraw_client client={} scope={scope_code}",
                    client.raw()
                );
            }
            RequestKind::QueryTerminalColours { client } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} query_terminal_colours client={}",
                    client.raw()
                );
            }
            RequestKind::CapturePane { pane, source } => {
                let (src, scr) = match source {
                    PaneCaptureSource::Grid => (1_u32, 0_u32),
                    PaneCaptureSource::Pending { .. } => (2, 0),
                    PaneCaptureSource::History { screen, .. } => (
                        3,
                        match screen {
                            CaptureScreen::Main => 1,
                            CaptureScreen::Alternate => 2,
                            CaptureScreen::Mode => 3,
                        },
                    ),
                };
                let _ = writeln!(
                    self.log,
                    "REQ id={id} capture_pane pane=%{} src={src} scr={scr}",
                    pane.raw()
                );
            }
            RequestKind::OpenPopup {
                client,
                arguments,
                mode,
                width,
                height,
                ..
            } => {
                let mode_code = match mode {
                    PaneStartMode::LoginShell => 1_u32,
                    PaneStartMode::ShellCommand => 2,
                    PaneStartMode::Direct => 3,
                };
                let _ = writeln!(
                    self.log,
                    "REQ id={id} open_popup client={} size={width}x{height} mode={mode_code} args={}",
                    client.raw(),
                    arguments.len()
                );
            }
            RequestKind::WritePopup { client, data } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} write_popup client={} data=",
                    client.raw()
                );
                write_escaped(&mut self.log, data);
                self.log.push('\n');
            }
            RequestKind::ClosePopup { client } => {
                let _ = writeln!(self.log, "REQ id={id} close_popup client={}", client.raw());
            }
            RequestKind::LookupAccount { kind, name } => {
                let mode = match kind {
                    AccountKind::User => 1_u32,
                    AccountKind::Group => 2,
                };
                let _ = write!(self.log, "REQ id={id} lookup_account mode={mode} name=");
                write_escaped(&mut self.log, name);
                self.log.push('\n');
            }
            RequestKind::LookupAccountNames { queries } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} lookup_account_names count={}",
                    queries.len()
                );
                for q in queries {
                    let kind_code = match q.kind {
                        AccountKind::User => 1_u32,
                        AccountKind::Group => 2,
                    };
                    let _ = write!(self.log, " ({kind_code}:{})", q.id);
                }
                self.log.push('\n');
            }
            other => panic!("unexpected request to print: {other:?}"),
        }
    }

    fn print_reply(&mut self, reply: &Reply) {
        self.log.push_str("REPLY cmd=");
        match reply.command {
            Some(cmd) => {
                let _ = write!(self.log, "{}", cmd.raw());
            }
            None => self.log.push('-'),
        }
        match &reply.kind {
            ReplyKind::Ok { lines } => {
                let _ = writeln!(self.log, " kind=ok lines={}", lines.len());
                for line in lines {
                    self.log.push_str("  LINE ");
                    write_escaped(&mut self.log, line);
                    self.log.push('\n');
                }
            }
            ReplyKind::ExitStatus { lines, status } => {
                let _ = writeln!(
                    self.log,
                    " kind=exit_status status={status} lines={}",
                    lines.len()
                );
                for line in lines {
                    self.log.push_str("  LINE ");
                    write_escaped(&mut self.log, line);
                    self.log.push('\n');
                }
            }
            ReplyKind::OkRaw { data } => {
                self.log.push_str(" kind=ok_raw data=");
                write_escaped(&mut self.log, data);
                self.log.push('\n');
            }
            ReplyKind::Error { message } => {
                self.log.push_str(" kind=error msg=");
                write_escaped(&mut self.log, message);
                self.log.push('\n');
            }
            ReplyKind::NotBuilt { reason } => {
                self.log.push_str(" kind=not_built msg=");
                write_escaped(&mut self.log, reason.as_bytes());
                self.log.push('\n');
            }
            ReplyKind::ClientConnected { client } => {
                let _ = writeln!(self.log, " kind=client_connected client={}", client.raw());
            }
        }
    }

    fn print_deadline(&mut self) -> Option<u64> {
        let deadline = self.engine.deadline();
        match deadline {
            Some(at_ms) => {
                let _ = writeln!(self.log, "DEADLINE {at_ms}");
            }
            None => self.log.push_str("DEADLINE none\n"),
        }
        deadline
    }

    fn print_read_snapshot(&mut self) {
        let state = self.engine.state();

        let mut sessions = Vec::new();
        state.collect_sessions(&mut sessions);
        write_id_list(&mut self.log, "sessions", sessions.iter().map(|s| s.raw()));

        let mut windows = Vec::new();
        state.collect_windows(&mut windows);
        windows.sort_unstable();
        write_id_list(&mut self.log, "windows", windows.iter().map(|w| w.raw()));

        let mut pane_windows = Vec::new();
        state.collect_pane_windows(&mut pane_windows);
        let mut panes: Vec<u32> = pane_windows.into_iter().map(|(p, _)| p.raw()).collect();
        panes.sort_unstable();
        write_id_list(&mut self.log, "panes", panes.into_iter());

        let mut clients = Vec::new();
        state.collect_clients(&mut clients);
        write_id_list(&mut self.log, "clients", clients.iter().map(|c| c.raw()));

        for cid in clients {
            let client = state.client(cid).expect("client exists");
            let _ = write!(self.log, "READ client id={}", client.id.raw());
            match client.session {
                Some(sid) => {
                    let _ = write!(self.log, " session={}", sid.raw());
                    let link = state
                        .session(sid)
                        .and_then(|s| state.window_link(sid, s.current_window_index));
                    match link {
                        Some(link) => {
                            let _ = writeln!(
                                self.log,
                                " window={} idx={}",
                                link.window.raw(),
                                link.index
                            );
                        }
                        None => self.log.push_str(" window=- idx=-\n"),
                    }
                }
                None => self.log.push_str(" session=- window=- idx=-\n"),
            }
        }
    }

    fn print_window_snapshot(&mut self, window_id: u32) {
        let state = self.engine.state();
        let wid = WindowId::new(window_id);
        let window = state.window(wid).expect("window exists");
        let _ = writeln!(
            self.log,
            "READ window id={} size={}x{} active=%{} count={}",
            window.id.raw(),
            window.width,
            window.height,
            window.active_pane.raw(),
            window.pane_count
        );
        let mut panes = Vec::new();
        state.collect_window_panes(wid, &mut panes);
        for pid in panes {
            let detail = state.pane_detail(pid).expect("pane exists");
            let flags = pane_flags(&detail, window.active_pane);
            let _ = writeln!(
                self.log,
                "  PANE id=%{} win=@{} idx={} rect={},{} {}x{} pid={} flags={flags}",
                detail.id.raw(),
                detail.window.raw(),
                detail.index,
                detail.raw.x,
                detail.raw.y,
                detail.raw.width,
                detail.raw.height,
                detail.pid
            );
        }
    }

    fn print_format(&mut self, pane_id: u32, template: &[u8]) {
        let state = self.engine.state();
        let target = FormatTarget::from_defaults(
            state,
            Some(SessionId::new(0)),
            Some(0),
            Some(PaneId::new(pane_id)),
        )
        .with_client(Some(ClientId::new(0)));
        let mut out = Vec::new();
        let _ = self
            .engine
            .expand_format_into(self.now_ms, template, target, &mut out)
            .expect("format expansion succeeds");
        self.log.push_str("EXPAND ");
        write_escaped(&mut self.log, &out);
        self.log.push('\n');
    }

    fn print_client_view(&mut self, client_id: u32, label: &str) {
        let mut view = ClientViewBuffer::new();
        self.engine
            .build_client_view(ClientId::new(client_id), self.now_ms, &mut view)
            .expect("client view builds");
        let _ = writeln!(
            self.log,
            "VIEW {label} client={} size={}x{} win=@{} idx={} active=%{} panes={} runs={} status={}",
            view.client().raw(),
            view.client_width(),
            view.client_height(),
            view.window().map_or(0, WindowId::raw),
            view.window_index().unwrap_or(0),
            view.active_pane().map_or(0, PaneId::raw),
            view.panes().len(),
            view.window_view().runs().len(),
            view.status_lines().len()
        );
        for pane in view.panes() {
            let _ = writeln!(
                self.log,
                "  VIEW_PANE id=%{} rect={},{} {}x{} active={}",
                pane.pane.raw(),
                pane.signed_x,
                pane.signed_y,
                pane.rect.width,
                pane.rect.height,
                u32::from(pane.active)
            );
        }
        if let Some(sl) = view.status_lines().first() {
            let mut text = Vec::new();
            for span in sl.span_views() {
                text.extend_from_slice(span.text);
            }
            let prefix = &text[..text.len().min(16)];
            self.log.push_str("  VIEW_STATUS text=");
            write_escaped(&mut self.log, prefix);
            self.log.push_str(" ranges=[");
            for (idx, range) in sl.ranges().iter().enumerate() {
                if idx > 0 {
                    self.log.push(',');
                }
                let (kind, id) = match &range.target {
                    RangeTarget::None => (0_u32, 0_u32),
                    RangeTarget::Left => (1, 0),
                    RangeTarget::Right => (2, 0),
                    RangeTarget::Pane(id) => (3, *id),
                    RangeTarget::Window(id) => (4, *id),
                    RangeTarget::Session(id) => (5, *id),
                    RangeTarget::User(_) => (6, 0),
                    RangeTarget::Control(byte) => (7, u32::from(*byte)),
                };
                let _ = write!(self.log, "{kind}:{id}@{}..{}", range.start, range.end);
            }
            self.log.push_str("]\n");
        }
        if let Some(pop) = view.popup() {
            let border = match pop.border_lines {
                MenuBorderLines::Single => 0_u32,
                MenuBorderLines::Double => 1,
                MenuBorderLines::Heavy => 2,
                MenuBorderLines::Simple => 3,
                MenuBorderLines::Rounded => 4,
                MenuBorderLines::Padded => 5,
                MenuBorderLines::None => 6,
            };
            let _ = write!(
                self.log,
                "  VIEW_POPUP rect={},{} {}x{} border={} spans={} title=",
                pop.x,
                pop.y,
                pop.width,
                pop.height,
                border,
                pop.title().spans().len()
            );
            for span in pop.title().span_views() {
                if span.kind == SpanKind::Drawn {
                    write_escaped(&mut self.log, span.text);
                }
            }
            self.log.push('\n');
        }
    }

    fn click_mouse(&mut self, client_id: u32, x: u32, y: u32) {
        self.submit(Input::Mouse {
            client: ClientId::new(client_id),
            event: RawMouseEvent {
                x,
                y,
                kind: MouseEventKind::Down(MouseButton::Button1),
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        });
        self.drain();
        self.submit(Input::Mouse {
            client: ClientId::new(client_id),
            event: RawMouseEvent {
                x,
                y,
                kind: MouseEventKind::Up(Some(MouseButton::Button1)),
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        });
        self.drain();
    }

    fn run(mut self) -> String {
        self.header("init");
        assert_eq!(self.print_deadline(), None);

        self.header("startup_config");
        self.engine.begin_startup_config();
        let boot_opt: &[&[u8]] = &[b"set-option", b"-g", b"@boot_cfg", b"ok"];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: boot_opt,
        });
        self.drain();
        self.output.clear();
        self.engine.finish_startup_config(&mut self.output);
        self.requests.extend(self.output.requests().iter().cloned());
        self.replies.extend(self.output.replies().iter().cloned());
        self.drain();

        self.header("spine_topology");
        let spine_cmds: &[&[&[u8]]] = &[
            &[
                b"new-session",
                b"-d",
                b"-s",
                b"w",
                b"-n",
                b"main",
                b"-x",
                b"80",
                b"-y",
                b"24",
                b"cat",
                b"-",
            ],
            &[b"new-session", b"-d", b"-s", b"b", b"cat", b"-"],
            &[b"new-window", b"-d", b"-t", b"w:1", b"cat", b"-"],
            &[b"link-window", b"-d", b"-s", b"w:1", b"-t", b"b:1"],
            &[b"split-window", b"-d", b"-t", b"w:1"],
            &[b"list-windows", b"-t", b"w", b"-F", b"#{window_id}"],
            &[b"list-windows", b"-t", b"b", b"-F", b"#{window_id}"],
            &[
                b"list-panes",
                b"-t",
                b"w:1",
                b"-F",
                b"#{pane_id} #{pane_width}x#{pane_height} #{pane_left},#{pane_top}",
            ],
            &[b"kill-window", b"-t", b"w:1"],
        ];
        for args in spine_cmds {
            self.submit(Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: args,
            });
            self.drain();
        }

        self.header("clients");
        self.submit(Input::ClientConnected {
            name: b"term0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Terminal,
            session: None,
            width: 80,
            height: 24,
            features: TerminalFeatures::from_bits_truncate(
                TerminalFeatures::UTF8.bits() | TerminalFeatures::CLIPBOARD.bits(),
            ),
            peer: ClientPeer::ServerOwner,
        });
        self.drain();
        self.submit(Input::ClientAttached {
            client: ClientId::new(0),
            session: SessionId::new(0),
        });
        self.drain();
        self.submit(Input::ClientConnected {
            name: b"ctrl0",
            tty: b"/dev/pts/1",
            kind: ClientKind::Control,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::NONE,
            peer: ClientPeer::ServerOwner,
        });
        self.drain();
        self.submit(Input::ClientResized {
            client: ClientId::new(0),
            width: 100,
            height: 30,
        });
        self.drain();

        self.header("command_text");
        let caller_env: &[(&[u8], &[u8])] = &[(b"FOO", b"bar")];
        let text_caller = Caller {
            directory: Some(b"/work"),
            home: Some(b"/home/u"),
            environment: caller_env,
        };
        let text = concat!(
            "bind-key -n F5 rename-window -t w:0 keyed ; ",
            "set-option -g @tag from-text ; ",
            "display-message -p \"text:#{session_name}:#{@tag}\""
        );
        self.submit(Input::CommandText {
            client: Some(ClientId::new(1)),
            caller: text_caller,
            text: text.as_bytes(),
        });
        self.drain();

        self.header("pane_start_refused");
        self.refuse_next_start = true;
        let split_args: &[&[u8]] = &[b"split-window", b"-d", b"-t", b"w:0"];
        self.submit(Input::Command {
            client: None,
            caller: Caller {
                directory: Some(b"/work"),
                home: None,
                environment: &[],
            },
            arguments: split_args,
        });
        self.drain();

        self.header("file_read");
        let source_args: &[&[u8]] = &[b"source-file", b"/etc/mux.conf"];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: source_args,
        });
        self.drain();

        self.header("job");
        let job_args: &[&[u8]] = &[b"run-shell", b"echo hi"];
        self.submit(Input::Command {
            client: None,
            caller: Caller {
                directory: Some(b"/work"),
                home: None,
                environment: &[],
            },
            arguments: job_args,
        });
        self.drain();

        self.header("keys");
        let f5 = match KeyCode::parse(b"F5") {
            KeyParse::Key(code) => code,
            KeyParse::Unknown => panic!("expected F5 key parse"),
        };
        self.submit(Input::KeyInput {
            client: ClientId::new(0),
            key: f5,
        });
        self.drain();
        let key_a = match KeyCode::parse(b"a") {
            KeyParse::Key(code) => code,
            KeyParse::Unknown => panic!("expected 'a' key parse"),
        };
        self.submit(Input::KeyInput {
            client: ClientId::new(0),
            key: key_a,
        });
        self.drain();

        self.header("deadline");
        let delay_args: &[&[u8]] = &[b"run-shell", b"-d", b"0.1", b"echo later"];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: delay_args,
        });
        self.drain();
        let due_ms = self.print_deadline().expect("delayed job arms deadline");
        self.now_ms = due_ms;
        self.submit(Input::Deadline);
        self.drain();
        assert!(self.print_deadline().is_some());

        self.header("split_read_format_exit");
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: split_args,
        });
        self.drain();
        self.print_read_snapshot();
        self.print_window_snapshot(0);
        self.print_format(
            0,
            b"#{session_name}|#{window_name}|#{@tag}|#{@from_file}|#{pane_id}|#{pane_width}x#{pane_height}",
        );
        self.submit(Input::PaneExited {
            pane: PaneId::new(5),
            status: PaneExitStatus::Exited(0),
        });
        self.drain();
        self.print_format(
            5,
            b"#{pane_id}|dead=#{pane_dead}|code=#{pane_dead_status}|hook=#{@exited}",
        );

        self.header("view_mouse_events");
        let setup_cmds: &[&[&[u8]]] = &[
            &[b"set-option", b"-g", b"mouse", b"on"],
            &[
                b"set-option",
                b"-g",
                b"status-format[0]",
                b"#[range=window|0]W0#[norange] #[range=window|1]W1#[norange]",
            ],
            &[b"new-window", b"-d", b"-t", b"w:1", b"-n", b"alt"],
            &[b"split-window", b"-d", b"-t", b"w:0"],
        ];
        for args in setup_cmds {
            self.submit(Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: args,
            });
            self.drain();
        }
        self.print_client_view(0, "before");
        self.click_mouse(0, 5, 20);
        self.print_client_view(0, "after_pane_click");
        self.click_mouse(0, 4, 29);
        self.print_client_view(0, "after_status_click");

        let hook_cmds: &[&[&[u8]]] = &[
            &[
                b"set-hook",
                b"-g",
                b"client-dark-theme",
                b"set-option -g @theme_hook dark",
            ],
            &[
                b"set-hook",
                b"-g",
                b"pane-command-finished",
                b"set-option -g @mark_hook done",
            ],
            &[
                b"set-hook",
                b"-g",
                b"pane-set-clipboard",
                b"set-option -g @clip_hook set",
            ],
            &[b"set-option", b"-s", b"set-clipboard", b"on"],
        ];
        for args in hook_cmds {
            self.submit(Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: args,
            });
            self.drain();
        }
        self.submit(Input::ClientFocus {
            client: ClientId::new(0),
            focused: false,
        });
        self.drain();
        self.submit(Input::ClientFocus {
            client: ClientId::new(0),
            focused: true,
        });
        self.drain();
        self.submit(Input::ClientThemeChanged {
            client: ClientId::new(0),
            theme: ClientTheme::Dark,
        });
        self.drain();
        self.submit(Input::PaneShellMark {
            pane: PaneId::new(6),
            mark: PaneShellMark::CommandFinished {
                exit_status: Some(7),
            },
        });
        self.drain();
        self.submit(Input::PaneSetClipboard {
            pane: PaneId::new(6),
            selection: b"",
            data: b"osc52-clip",
        });
        self.drain();
        self.print_format(
            6,
            b"#{host}|#{user}|#{socket_path}|#{pid}|#{client_theme}|#{@boot_cfg}|#{@theme_hook}|#{@mark_hook}|#{@clip_hook}",
        );

        self.header("content_requests");
        let capture_cmd: &[&[u8]] = &[b"capture-pane", b"-p", b"-t", b"%6"];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: capture_cmd,
        });
        self.drain();
        let clear_hist_cmd: &[&[u8]] = &[b"clear-history", b"-t", b"%6"];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: clear_hist_cmd,
        });
        self.drain();
        let trim_hist_cmd: &[&[u8]] = &[b"resize-pane", b"-T", b"-t", b"%6"];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: trim_hist_cmd,
        });
        self.drain();
        self.submit(Input::PaneFact {
            pane: PaneId::new(6),
            fact: PaneFact::CursorCharacter(Some(b"A")),
        });
        self.drain();
        self.submit(Input::PaneFact {
            pane: PaneId::new(6),
            fact: PaneFact::Colours(PaneColours {
                fg: Colour::from_raw(1),
                bg: Colour::from_raw(4),
            }),
        });
        self.drain();
        self.submit(Input::PaneFact {
            pane: PaneId::new(6),
            fact: PaneFact::Tabs(&[8, 16]),
        });
        self.drain();

        let state = self.engine.state();
        let fact_target = FormatTarget::from_defaults(
            state,
            Some(SessionId::new(0)),
            Some(0),
            Some(PaneId::new(6)),
        )
        .with_client(Some(ClientId::new(0)));
        let fact_fmt = b"#{cursor_character}|#{pane_fg}|#{pane_tabs}|#{history_all_bytes}|#{C:foo}";
        let mut fact_out = Vec::new();
        let Err(ExpandError::NeedFacts(queries)) = self.engine.expand_format_with_facts(
            self.now_ms,
            fact_fmt,
            fact_target,
            &[],
            &mut fact_out,
        ) else {
            panic!("expected NeedFacts");
        };
        let _ = writeln!(self.log, "NEED_FACTS count={}", queries.len());
        let answers = [
            PaneFactAnswer {
                query: PaneFactQueryRef {
                    pane: PaneId::new(6),
                    kind: PaneFactQueryKindRef::HistoryAllBytes,
                },
                value: PaneFactAnswerValue::Bytes(b"512"),
            },
            PaneFactAnswer {
                query: PaneFactQueryRef {
                    pane: PaneId::new(6),
                    kind: PaneFactQueryKindRef::PaneSearch {
                        pattern: b"foo",
                        matching: PaneSearchMatch::Glob,
                        case: PaneSearchCase::Sensitive,
                    },
                },
                value: PaneFactAnswerValue::Search {
                    matched_row: Some(2),
                },
            },
        ];
        fact_out.clear();
        let _ = self
            .engine
            .expand_format_with_facts(self.now_ms, fact_fmt, fact_target, &answers, &mut fact_out)
            .expect("expand with facts succeeds");
        self.log.push_str("EXPAND ");
        write_escaped(&mut self.log, &fact_out);
        self.log.push('\n');

        let sf_search: &[&[u8]] = &[
            b"set-option",
            b"-g",
            b"status-format[0]",
            b"F=#{C:foo} #(echo stream)",
        ];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: sf_search,
        });
        self.drain();
        let mut view_buf = ClientViewBuffer::new();
        self.output.clear();
        let Err(ClientViewError::Expand(ExpandError::NeedFacts(vqueries))) =
            self.engine.build_client_view_with_output_and_facts(
                ClientId::new(0),
                self.now_ms,
                &[],
                &mut view_buf,
                &mut self.output,
            )
        else {
            panic!("expected view NeedFacts");
        };
        let _ = writeln!(self.log, "VIEW_NEED_FACTS count={}", vqueries.len());
        let view_ans = [PaneFactAnswer {
            query: PaneFactQueryRef {
                pane: PaneId::new(6),
                kind: PaneFactQueryKindRef::PaneSearch {
                    pattern: b"foo",
                    matching: PaneSearchMatch::Glob,
                    case: PaneSearchCase::Sensitive,
                },
            },
            value: PaneFactAnswerValue::Search {
                matched_row: Some(0),
            },
        }];
        self.output.clear();
        self.engine
            .build_client_view_with_output_and_facts(
                ClientId::new(0),
                self.now_ms,
                &view_ans,
                &mut view_buf,
                &mut self.output,
            )
            .expect("view with facts succeeds");
        self.requests.extend(self.output.requests().iter().cloned());
        self.replies.extend(self.output.replies().iter().cloned());
        self.drain();

        let refresh_force: &[&[u8]] = &[b"refresh-client", b"-S", b"-t", b"term0"];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: refresh_force,
        });
        self.drain();
        self.output.clear();
        self.engine
            .build_client_view_with_output_and_facts(
                ClientId::new(0),
                self.now_ms,
                &view_ans,
                &mut view_buf,
                &mut self.output,
            )
            .expect("view with facts force succeeds");
        self.requests.extend(self.output.requests().iter().cloned());
        self.replies.extend(self.output.replies().iter().cloned());
        self.drain();

        let restore_sf: &[&[u8]] = &[
            b"set-option",
            b"-g",
            b"status-format[0]",
            b"#[range=window|0]W0#[norange] #[range=window|1]W1#[norange]",
        ];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: restore_sf,
        });
        self.drain();

        self.header("popup");
        let open_popup: &[&[u8]] = &[
            b"display-popup",
            b"-c",
            b"term0",
            b"-w",
            b"40",
            b"-h",
            b"10",
            b"-x",
            b"5",
            b"-y",
            b"15",
            b"-b",
            b"double",
            b"-T",
            b"Pop #{session_name}",
            b"-E",
            b"cat",
        ];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: open_popup,
        });
        self.drain();
        self.print_client_view(0, "popup_open");
        let pop_x = match KeyCode::parse(b"x") {
            KeyParse::Key(code) => code,
            KeyParse::Unknown => panic!("expected 'x' key parse"),
        };
        self.submit(Input::KeyInput {
            client: ClientId::new(0),
            key: pop_x,
        });
        self.drain();
        self.submit(Input::PopupFact {
            client: ClientId::new(0),
            fact: PopupFact::MouseModes(PaneMouseModes::STANDARD.union(PaneMouseModes::SGR)),
        });
        self.drain();
        self.submit(Input::Mouse {
            client: ClientId::new(0),
            event: RawMouseEvent {
                x: 7,
                y: 7,
                kind: MouseEventKind::Down(MouseButton::Button1),
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Legacy,
            },
        });
        self.drain();
        self.submit(Input::PopupExited {
            client: ClientId::new(0),
            status: PaneExitStatus::Exited(0),
        });
        self.drain();
        self.print_client_view(0, "popup_closed");

        self.log.push_str("== floating_offscreen\n");
        self.submit(Input::Command {
            client: Some(ClientId::new(0)),
            caller: Caller::empty(),
            arguments: &[
                b"new-pane",
                b"-d",
                b"-X",
                b"-3",
                b"-Y",
                b"-2",
                b"-x",
                b"16",
                b"-y",
                b"6",
            ],
        });
        self.drain();
        self.print_client_view(0, "floating_offscreen");

        self.header("access_list_and_peer");
        let acl_add: &[&[u8]] = &[b"server-access", b"-ar", b"alice"];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: acl_add,
        });
        self.drain();
        let acl_list: &[&[u8]] = &[b"server-access", b"-l"];
        self.submit(Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: acl_list,
        });
        self.drain();
        self.submit(Input::ClientConnected {
            name: b"unk0",
            tty: b"/dev/pts/8",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::NONE,
            peer: ClientPeer::Unknown,
        });
        self.drain();
        self.submit(Input::ClientConnected {
            name: b"alice0",
            tty: b"/dev/pts/9",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::NONE,
            peer: ClientPeer::Credentials {
                uid: 2000,
                gid: None,
                user: Some(b"alice"),
            },
        });
        self.drain();
        self.submit(Input::ClientDisconnected {
            client: ClientId::new(2),
        });
        self.drain();

        self.log
    }
}

fn pane_flags(detail: &PaneDetail<'_>, active_pane: PaneId) -> u32 {
    let mut flags = 0_u32;
    if detail.flags.contains(PaneFlags::HAS_PTY) {
        flags |= 1 << 0;
    }
    if detail.flags.contains(PaneFlags::VISIBLE) {
        flags |= 1 << 1;
    }
    if detail.flags.contains(PaneFlags::FLOATING) {
        flags |= 1 << 2;
    }
    if detail.flags.contains(PaneFlags::BORDERLESS) {
        flags |= 1 << 3;
    }
    if detail.flags.contains(PaneFlags::EMPTY) {
        flags |= 1 << 4;
    }
    if detail.id == active_pane {
        flags |= 1 << 5;
    }
    flags
}

const fn exit_reason_code(reason: ClientExitReason) -> u32 {
    match reason {
        ClientExitReason::None => 0,
        ClientExitReason::Detached => 1,
        ClientExitReason::DetachedHup => 2,
        ClientExitReason::LostTty => 3,
        ClientExitReason::Terminated => 4,
        ClientExitReason::LostServer => 5,
        ClientExitReason::Exited => 6,
        ClientExitReason::ServerExited => 7,
        ClientExitReason::MessageProvided => 8,
    }
}

fn write_id_list(out: &mut String, label: &str, ids: impl Iterator<Item = u32>) {
    let _ = write!(out, "READ {label}=[");
    for (index, id) in ids.enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(out, "{id}");
    }
    out.push_str("]\n");
}

fn write_opt_escaped(out: &mut String, value: Option<&[u8]>) {
    match value {
        Some(bytes) => write_escaped(out, bytes),
        None => out.push('-'),
    }
}

fn write_escaped(out: &mut String, bytes: &[u8]) {
    for &byte in bytes {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(char::from(byte)),
            other => {
                let _ = write!(out, "\\x{other:02x}");
            }
        }
    }
}

#[test]
fn rust_engine_scenario_matches_c_expected() {
    let actual = RustScenario::new().run();
    assert_eq!(actual, EXPECTED_OUTPUT);
}
