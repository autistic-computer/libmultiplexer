use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, CompletionOutcome, Engine, EngineStartup, ExecutableCheck,
    Input, Output, PaneCaptureResult, PaneFactAnswer, PaneFactAnswerValue, PaneFactQueryKind,
    PaneFactQueryKindRef, PaneFactQueryRef, ReplyKind, RequestKind, TerminalFeatures,
};
use multiplexer_lang::{COMMAND_TABLE, CommandKind};
use multiplexer_state::{ClientId, Limits, SessionId};

fn test_limits() -> Limits {
    Limits {
        sessions: 16,
        windows: 32,
        links: 64,
        panes: 64,
        panes_per_window: 16,
        queue_depth: 64,
    }
}

#[derive(Clone, Copy, Debug)]
enum SetupKind {
    Zoomed,
    SecondWindow,
    InMode,
    TwoSessions,
}

const ALL_SETUPS: [SetupKind; 4] = [
    SetupKind::Zoomed,
    SetupKind::SecondWindow,
    SetupKind::InMode,
    SetupKind::TwoSessions,
];

struct Harness {
    engine: Engine,
    now_ms: u64,
    next_pid: u32,
    client_attached: ClientId,
    client_unattached: ClientId,
}

impl Harness {
    fn new(kind: SetupKind) -> Self {
        let startup = EngineStartup {
            time_zone: Some(b"UTC".to_vec()),
            ..EngineStartup::default()
        };
        let engine = Engine::try_new_with_startup(test_limits(), &startup).unwrap();
        let mut h = Self {
            engine,
            now_ms: 1_000,
            next_pid: 1_000,
            client_attached: ClientId::new(0),
            client_unattached: ClientId::new(0),
        };
        let _ = h.run(None, &[b"new-session", b"-d", b"-s", b"s0", b"cat", b"-"]);
        let _ = h.run(None, &[b"set-buffer", b"-b", b"b0", b"hello"]);
        let _ = h.run(
            None,
            &[b"split-window", b"-d", b"-t", b"s0:0", b"cat", b"-"],
        );
        let _ = h.run(
            None,
            &[b"split-window", b"-d", b"-t", b"s0:0", b"cat", b"-"],
        );
        let _ = h.run(None, &[b"new-window", b"-d", b"-t", b"s0", b"cat", b"-"]);
        let _ = h.run(None, &[b"new-window", b"-d", b"-t", b"s0", b"cat", b"-"]);
        let _ = h.run(None, &[b"pipe-pane", b"-t", b"s0:0.0", b"cat"]);
        match kind {
            SetupKind::Zoomed => {
                let _ = h.run(None, &[b"resize-pane", b"-Z", b"-t", b"s0:0.0"]);
            }
            SetupKind::SecondWindow => {
                let _ = h.run(None, &[b"select-window", b"-t", b"s0:1"]);
            }
            SetupKind::InMode => {
                let _ = h.run(None, &[b"copy-mode", b"-t", b"s0:0.0"]);
            }
            SetupKind::TwoSessions => {
                let _ = h.run(None, &[b"new-session", b"-d", b"-s", b"s1", b"cat", b"-"]);
                let _ = h.run(
                    None,
                    &[b"split-window", b"-d", b"-t", b"s1:0", b"cat", b"-"],
                );
                let _ = h.run(None, &[b"new-window", b"-d", b"-t", b"s1", b"cat", b"-"]);
                let _ = h.run(None, &[b"new-session", b"-d", b"-s", b"s2", b"cat", b"-"]);
                let _ = h.run(None, &[b"select-window", b"-t", b"s0:1"]);
            }
        }
        h.client_attached = h.connect(b"c0", Some(SessionId::new(0)));
        h.client_unattached = h.connect(b"c1", None);
        h
    }

    fn connect(&mut self, name: &[u8], session: Option<SessionId>) -> ClientId {
        let mut out = Output::new();
        self.now_ms += 1;
        self.engine.submit(
            self.now_ms,
            Input::ClientConnected {
                name,
                tty: b"/dev/pts/0",
                kind: ClientKind::Terminal,
                session,
                width: 80,
                height: 24,
                features: TerminalFeatures::UTF8,
                peer: ClientPeer::ServerOwner,
            },
            &mut out,
        );
        self.engine.check_invariants().unwrap();
        for reply in out.replies() {
            if let ReplyKind::ClientConnected { client } = reply.kind {
                return client;
            }
        }
        panic!("ClientConnected reply missing");
    }

    fn run(&mut self, client: Option<ClientId>, argv: &[&[u8]]) -> (Vec<Vec<u8>>, usize) {
        let mut errors = Vec::new();
        let mut fact_queries = 0usize;
        let mut out = Output::new();
        self.now_ms += 1;
        self.engine.submit(
            self.now_ms,
            Input::Command {
                client,
                caller: Caller::empty(),
                arguments: argv,
            },
            &mut out,
        );
        self.engine.check_invariants().unwrap();
        let mut steps = 0usize;
        loop {
            for reply in out.replies() {
                if let ReplyKind::Error { message } = &reply.kind {
                    errors.push(message.clone());
                }
            }
            let pending: Vec<_> = out
                .requests()
                .iter()
                .filter(|req| req.kind.needs_completion())
                .cloned()
                .collect();
            if pending.is_empty() || steps >= 64 {
                break;
            }
            steps += 1;
            out.clear();
            for req in pending {
                self.now_ms += 1;
                match req.kind {
                    RequestKind::StartPane { .. } => {
                        let pid = self.next_pid;
                        self.next_pid += 1;
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::Started { pid },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::QueryPaneFacts { queries } => {
                        fact_queries += 1;
                        let answers: Vec<PaneFactAnswer<'_>> = queries
                            .iter()
                            .map(|q| {
                                let (kind_ref, value) = match &q.kind {
                                    PaneFactQueryKind::HistoryAllBytes => (
                                        PaneFactQueryKindRef::HistoryAllBytes,
                                        PaneFactAnswerValue::Bytes(b"0"),
                                    ),
                                    PaneFactQueryKind::MouseWord { x, y, screen } => (
                                        PaneFactQueryKindRef::MouseWord {
                                            x: *x,
                                            y: *y,
                                            screen: *screen,
                                        },
                                        PaneFactAnswerValue::Bytes(b"w"),
                                    ),
                                    PaneFactQueryKind::MouseLine { y, screen } => (
                                        PaneFactQueryKindRef::MouseLine {
                                            y: *y,
                                            screen: *screen,
                                        },
                                        PaneFactAnswerValue::Bytes(b"line"),
                                    ),
                                    PaneFactQueryKind::MouseHyperlink { x, y, screen } => (
                                        PaneFactQueryKindRef::MouseHyperlink {
                                            x: *x,
                                            y: *y,
                                            screen: *screen,
                                        },
                                        PaneFactAnswerValue::Bytes(b"http://x"),
                                    ),
                                    PaneFactQueryKind::PaneSearch {
                                        pattern,
                                        matching,
                                        case,
                                    } => (
                                        PaneFactQueryKindRef::PaneSearch {
                                            pattern: pattern.as_slice(),
                                            matching: *matching,
                                            case: *case,
                                        },
                                        PaneFactAnswerValue::Search {
                                            matched_row: Some(0),
                                        },
                                    ),
                                };
                                PaneFactAnswer {
                                    query: PaneFactQueryRef {
                                        pane: q.pane,
                                        kind: kind_ref,
                                    },
                                    value,
                                }
                            })
                            .collect();
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::PaneFacts { answers: &answers },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::CheckExecutable { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::ExecutableChecked {
                                    executable: ExecutableCheck::Executable,
                                },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::CapturePane { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::PaneCaptured {
                                    result: PaneCaptureResult::Bytes(b"row\n"),
                                },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::ClearPaneHistory { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::PaneHistoryCleared,
                            },
                            &mut out,
                        );
                    }
                    RequestKind::TrimPaneHistory { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::PaneHistoryTrimmed,
                            },
                            &mut out,
                        );
                    }
                    RequestKind::OpenPanePipe { .. } => {
                        let pid = self.next_pid;
                        self.next_pid += 1;
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::PipeOpened { pid },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::FeedPaneInput { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::PaneInputFinished,
                            },
                            &mut out,
                        );
                    }
                    RequestKind::RunJob { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::JobFinished {
                                    status: 0,
                                    output: b"ok\n",
                                },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::ReadFile { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::FileRead { contents: b"" },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::WriteFile { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::FileWritten,
                            },
                            &mut out,
                        );
                    }
                    RequestKind::GlobPaths { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::GlobMatched { paths: &[] },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::CopyModeAction { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::CopyModeDone {
                                    exited: false,
                                    copied: None,
                                    pipe_command: None,
                                },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::OpenPopup { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::PopupOpened,
                            },
                            &mut out,
                        );
                    }
                    RequestKind::CreateTempFile { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::TempFileCreated { path: b"/tmp/t" },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::LookupAccount { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::AccountResolved { account: None },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::LookupAccountNames { queries } => {
                        let answers = vec![None; queries.len()];
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::AccountNamesResolved {
                                    names: &answers,
                                },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::QueryTerminals { .. } => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::TerminalsReport { text: b"" },
                            },
                            &mut out,
                        );
                    }
                    RequestKind::QueryJobs => {
                        self.engine.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::JobsReport { text: b"" },
                            },
                            &mut out,
                        );
                    }
                    _ => {}
                }
                self.engine.check_invariants().unwrap();
            }
        }
        (errors, fact_queries)
    }
}

fn parse_template_flags(spec: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut value_flags = Vec::new();
    let mut bool_flags = Vec::new();
    let mut i = 0;
    while i < spec.len() {
        let ch = spec[i];
        if i + 1 < spec.len() && spec[i + 1] == b':' {
            value_flags.push(ch);
            i += 2;
        } else {
            bool_flags.push(ch);
            i += 1;
        }
    }
    (value_flags, bool_flags)
}

fn default_target_for(kind: CommandKind) -> &'static [u8] {
    match kind {
        CommandKind::KillSession | CommandKind::RenameSession | CommandKind::SwitchClient => b"s0",
        CommandKind::LinkWindow | CommandKind::MoveWindow | CommandKind::NewWindow => b"s0:0",
        CommandKind::SwapWindow => b"s0:1",
        CommandKind::SwapPane => b"s0:0.1",
        _ => b"s0:0.0",
    }
}

fn default_source_for(kind: CommandKind) -> &'static [u8] {
    match kind {
        CommandKind::JoinPane | CommandKind::MovePane => b"s0:1.0",
        CommandKind::LinkWindow | CommandKind::MoveWindow | CommandKind::SwapWindow => b"s0:0",
        _ => b"s0:0.0",
    }
}

fn default_positional_for(kind: CommandKind, index: usize) -> &'static [u8] {
    match (kind, index) {
        (CommandKind::SetOption | CommandKind::SetWindowOption, 0) => b"@opt",
        (CommandKind::SetHook, 0) => b"after-new-window",
        (CommandKind::SetEnvironment, 0) => b"MYVAR",
        (CommandKind::BindKey | CommandKind::UnbindKey, 0) => b"x",
        (CommandKind::BindKey | CommandKind::IfShell, 1) | (CommandKind::DisplayMenu, 2) => {
            b"display-message"
        }
        (CommandKind::DisplayMenu, 0) => b"item",
        (CommandKind::DisplayMenu, 1) => b"i",
        (CommandKind::IfShell, 0) => b"1",
        (CommandKind::DisplayPopup | CommandKind::RunShell | CommandKind::PipePane, 0) => b"true",
        (CommandKind::WaitFor, 0) => b"chan0",
        (CommandKind::FindWindow, 0) => b"cat",
        _ => b"arg",
    }
}

#[test]
fn all_92_commands_never_mutate_state_before_need_facts() {
    assert_eq!(COMMAND_TABLE.len(), 92);
    let mut violations: Vec<String> = Vec::new();
    let mut total_fact_queries = 0usize;
    let fact_expr: &[u8] = b"#{C:x}";

    for entry in COMMAND_TABLE {
        let Some(tmpl) = entry.template else {
            continue;
        };
        let (value_flags, bool_flags) = parse_template_flags(tmpl.flags);
        let has_t = value_flags.contains(&b't');
        let has_s = value_flags.contains(&b's');

        let mut extra_bools: Vec<Vec<u8>> = vec![Vec::new()];
        for &bf in b"kaZPIFLRUDE" {
            if bool_flags.contains(&bf) {
                extra_bools.push(vec![bf]);
            }
        }
        if bool_flags.contains(&b'k') && bool_flags.contains(&b'P') {
            extra_bools.push(vec![b'k', b'P']);
        }
        if bool_flags.contains(&b'I') && bool_flags.contains(&b'P') {
            extra_bools.push(vec![b'I', b'P']);
        }
        if bool_flags.contains(&b'k') && bool_flags.contains(&b'E') {
            extra_bools.push(vec![b'k', b'E']);
        }

        let mut cases: Vec<Vec<Vec<u8>>> = Vec::new();

        for &vf in &value_flags {
            for bset in &extra_bools {
                let mut argv: Vec<Vec<u8>> = vec![entry.name.to_vec()];
                for &b in bset {
                    argv.push(vec![b'-', b]);
                }
                if has_s && vf != b's' {
                    argv.push(b"-s".to_vec());
                    argv.push(default_source_for(entry.kind).to_vec());
                }
                if has_t && vf != b't' {
                    argv.push(b"-t".to_vec());
                    argv.push(default_target_for(entry.kind).to_vec());
                }
                argv.push(vec![b'-', vf]);
                argv.push(fact_expr.to_vec());
                let min_pos = tmpl.lower as usize;
                let extra_pos = if entry.kind == CommandKind::DisplayMenu {
                    3
                } else {
                    min_pos
                };
                for idx in 0..extra_pos {
                    argv.push(default_positional_for(entry.kind, idx).to_vec());
                }
                cases.push(argv);
            }
        }

        let max_pos = tmpl
            .upper
            .map_or(tmpl.lower.max(2), |u| u.min(3).max(tmpl.lower)) as usize;
        for target_pos in 0..max_pos {
            for bset in &extra_bools {
                let mut argv: Vec<Vec<u8>> = vec![entry.name.to_vec()];
                for &b in bset {
                    argv.push(vec![b'-', b]);
                }
                if has_s {
                    argv.push(b"-s".to_vec());
                    argv.push(default_source_for(entry.kind).to_vec());
                }
                if has_t {
                    argv.push(b"-t".to_vec());
                    argv.push(default_target_for(entry.kind).to_vec());
                }
                let pos_count = (target_pos + 1).max(tmpl.lower as usize);
                for idx in 0..pos_count {
                    if idx == target_pos {
                        argv.push(fact_expr.to_vec());
                    } else {
                        argv.push(default_positional_for(entry.kind, idx).to_vec());
                    }
                }
                cases.push(argv);
            }
        }

        for setup in ALL_SETUPS {
            for argv in &cases {
                let refs: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
                let mut h = Harness::new(setup);
                let client = if entry.kind == CommandKind::AttachSession {
                    Some(h.client_unattached)
                } else {
                    Some(h.client_attached)
                };
                let (errors, fq) = h.run(client, &refs);
                total_fact_queries += fq;
                for err in errors {
                    if err == b"command mutated state before facts"
                        || err.starts_with(b"format expansion exceeded ")
                    {
                        let cmd_str: Vec<String> = argv
                            .iter()
                            .map(|a| String::from_utf8_lossy(a).into_owned())
                            .collect();
                        violations.push(format!(
                            "{setup:?}: {} => {}",
                            cmd_str.join(" "),
                            String::from_utf8_lossy(&err)
                        ));
                    }
                }
            }
        }
    }

    assert!(
        total_fact_queries > 100,
        "expected sweep to exercise NeedFacts broadly, got only {total_fact_queries}"
    );
    assert!(
        violations.is_empty(),
        "found {} handlers that mutated state before NeedFacts:\n{}",
        violations.len(),
        violations.join("\n")
    );
}
