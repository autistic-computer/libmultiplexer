use multiplexer_engine::{
    ACCOUNT_NAME_BYTES_MAX, AccountIdQuery, AccountKind, Caller, ClientBytesKind, ClientExitReason,
    ClientKind, ClientPeer, ClientViewBuffer, CompletionOutcome, ControlPaneOutput, CopyAction,
    Difference, Engine, HOST_REPORT_BYTES_MAX, HostInfo, Input, JobOutputMode, KeyCode, KeyParse,
    Output, PaneCaptureResult, PaneFactAnswer, PaneFactAnswerValue, PaneFactQueryKindRef,
    PaneFactQueryRef, PaneModeKind, RedrawScope, ReplyKind, RequestKind, SERVER_ACL_ENTRIES_MAX,
    TerminalFeatures,
};
use multiplexer_sim::{
    AccountLookupRequest, ClientAction, PaneViewLine, PaneWrite, ResizedPane, Sim,
    TerminalsQueryRequest,
};
use multiplexer_state::{ClientId, Limits, PaneId, SessionId, WindowId};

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

fn connect_client(
    sim: &mut Sim,
    name: &[u8],
    kind: ClientKind,
    session: Option<SessionId>,
    width: u32,
    height: u32,
) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name,
        tty: b"/dev/pts/0",
        kind,
        session,
        width,
        height,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    match step.replies.first().map(|r| &r.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    }
}

fn control_lines(step: &multiplexer_sim::StepOutcome, client: ClientId) -> Vec<Vec<u8>> {
    step.client_bytes
        .iter()
        .filter(|msg| msg.client == client && msg.kind == ClientBytesKind::Control)
        .map(|msg| msg.data.clone())
        .collect()
}

#[test]
fn client_lifecycle_attach_switch_detach_list_and_formats() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["attach-session"]).reply.kind,
        ReplyKind::Error {
            message: b"no sessions".to_vec(),
        }
    );

    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s1", "cat", "-"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["attach-session", "-t", "s0"]).reply.kind,
        ReplyKind::Error {
            message: b"open terminal failed: not a terminal".to_vec(),
        }
    );

    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let c1 = connect_client(
        &mut sim,
        b"c1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        100,
        30,
    );

    let listed = sim.run_strs(&[
        "list-clients",
        "-F",
        "#{client_name}:#{client_session}:#{client_last_session}:#{client_width}x#{client_height}:#{client_control_mode}:#{client_termname}:#{client_utf8}",
    ]);
    assert_eq!(
        listed.reply.kind,
        ReplyKind::Ok {
            lines: vec![
                b"c0:s0::80x:1:unknown:1".to_vec(),
                b"c1:s0::100x30:0:unknown:1".to_vec(),
            ],
        }
    );

    let sw = sim.run_list_as(Some(c0), Caller::empty(), &[b"switch-client", b"-t", b"s1"]);
    assert_eq!(sw.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });

    let after_sw = sim.run_strs(&[
        "list-clients",
        "-t",
        "s1",
        "-F",
        "#{client_name}:#{client_session}:#{client_last_session}",
    ]);
    assert_eq!(
        after_sw.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"c0:s1:s0".to_vec()],
        }
    );

    let filtered = sim.run_strs(&[
        "list-clients",
        "-t",
        "s0",
        "-f",
        "#{==:#{line},1}",
        "-F",
        "#{line}:#{client_name}",
    ]);
    assert_eq!(
        filtered.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"1:c1".to_vec()],
        }
    );

    assert_eq!(
        sim.run_list_as(Some(c0), Caller::empty(), &[b"switch-client", b"-l"])
            .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_list_as(
            Some(c0),
            Caller::empty(),
            &[
                b"display-message",
                b"-p",
                b"#{client_session}:#{client_last_session}"
            ],
        )
        .replies[0]
            .kind,
        ReplyKind::Ok {
            lines: vec![b"s0:s1".to_vec()],
        }
    );

    assert_eq!(
        sim.run_list_as(
            Some(c0),
            Caller::empty(),
            &[b"switch-client", b"-n", b"-O", b"name"],
        )
        .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_list_as(Some(c0), Caller::empty(), &[b"switch-client", b"-p"])
            .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    assert_eq!(
        sim.run_list_as(
            Some(c0),
            Caller::empty(),
            &[b"switch-client", b"-T", b"nope"]
        )
        .replies[0]
            .kind,
        ReplyKind::Error {
            message: b"table nope doesn't exist".to_vec(),
        }
    );
    assert_eq!(
        sim.run_list_as(
            Some(c0),
            Caller::empty(),
            &[b"switch-client", b"-T", b"prefix"],
        )
        .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_list_as(
            Some(c0),
            Caller::empty(),
            &[
                b"display-message",
                b"-p",
                b"#{client_key_table}:#{client_prefix}"
            ],
        )
        .replies[0]
            .kind,
        ReplyKind::Ok {
            lines: vec![b"prefix:1".to_vec()],
        }
    );

    assert_eq!(
        sim.run_strs(&["switch-client", "-c", "bogus"]).reply.kind,
        ReplyKind::Error {
            message: b"can't find client: bogus".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["list-clients", "-O", "bad"]).reply.kind,
        ReplyKind::Error {
            message: b"invalid sort order".to_vec(),
        }
    );

    let attach_detach = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[b"attach-session", b"-d", b"-t", b"s0"],
    );
    assert_eq!(
        attach_detach.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        attach_detach.client_actions,
        vec![ClientAction::Detached {
            client: c1,
            reason: ClientExitReason::Detached,
            session: Some(b"s0".to_vec()),
        }]
    );

    let det_exec = sim.run_list(&[b"detach-client", b"-t", b"c0", b"-E", b"echo"]);
    assert_eq!(
        det_exec.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        det_exec.client_actions,
        vec![
            ClientAction::Exec {
                client: c0,
                command: b"echo".to_vec(),
                shell: b"/bin/sh".to_vec(),
            },
            ClientAction::Detached {
                client: c0,
                reason: ClientExitReason::Detached,
                session: Some(b"s0".to_vec()),
            },
        ]
    );
    assert_eq!(control_lines(&det_exec, c0), vec![b"%exit".to_vec()]);

    let c2 = connect_client(
        &mut sim,
        b"c2",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let det = sim.run_list(&[b"detach-client", b"-P", b"-t", b"c2"]);
    assert_eq!(det.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        det.client_actions,
        vec![ClientAction::Detached {
            client: c2,
            reason: ClientExitReason::DetachedHup,
            session: Some(b"s0".to_vec()),
        }]
    );
    assert_eq!(control_lines(&det, c2), vec![b"%exit".to_vec()]);
    assert_eq!(sim.engine().state().client_count(), 0);
}

#[test]
fn readonly_clients_block_writes_and_flag_clearing() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let t0 = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let _c1 = connect_client(
        &mut sim,
        b"c1",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );

    assert_eq!(
        sim.run_strs(&["refresh-client", "-t", "t0", "-f", "read-only"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_list_as(
            Some(t0),
            Caller::empty(),
            &[b"new-window", b"-d", b"-t", b"s0:1", b"cat", b"-"],
        )
        .replies[0]
            .kind,
        ReplyKind::Error {
            message: b"client is read-only".to_vec(),
        }
    );
    assert_eq!(
        sim.run_list_as(Some(t0), Caller::empty(), &[b"detach-client", b"-a"],)
            .replies[0]
            .kind,
        ReplyKind::Error {
            message: b"client is read-only".to_vec(),
        }
    );

    assert_eq!(
        sim.run_strs(&["refresh-client", "-t", "t0", "-f", "!read-only"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let before_view = sim.pane_view_lines().len();
    assert_eq!(
        sim.run_list_as(
            Some(t0),
            Caller::empty(),
            &[
                b"list-clients",
                b"-f",
                b"#{client_readonly}",
                b"-F",
                b"#{client_name}:#{client_readonly}"
            ],
        )
        .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        &sim.pane_view_lines()[before_view..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"t0:1".to_vec(),
        }]
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::View)
    );

    assert_eq!(
        sim.run_list_as(Some(t0), Caller::empty(), &[b"switch-client", b"-r"])
            .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_list_as(
            Some(t0),
            Caller::empty(),
            &[b"new-window", b"-d", b"-t", b"s0:1", b"cat", b"-"],
        )
        .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
}

#[test]
fn window_sizing_modes_resize_requests_and_overrides() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s0",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
        "-",
    ]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "s0:1", "cat", "-"]);
    assert_eq!(
        sim.engine().default_window_size(SessionId::new(0)),
        (80, 24)
    );

    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    assert!(sim.resized_panes().is_empty());

    assert_eq!(
        sim.run_strs(&["refresh-client", "-t", "c0", "-C", "bad"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"bad size argument".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["refresh-client", "-t", "c0", "-C", "0x24"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"size too small or too big".to_vec(),
        }
    );

    let step = sim.run_list(&[b"refresh-client", b"-t", b"c0", b"-C", b"100x30"]);
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.resized_panes(),
        &[
            ResizedPane {
                pane: PaneId::new(0),
                width: 100,
                height: 30,
            },
            ResizedPane {
                pane: PaneId::new(1),
                width: 100,
                height: 30,
            },
        ]
    );
    assert!(
        control_lines(&step, c0)
            .iter()
            .any(|line| line.starts_with(b"%layout-change @0 "))
    );

    let clamped = sim.run_list(&[b"refresh-client", b"-t", b"c0", b"-C", b"@0:60x20"]);
    assert_eq!(clamped.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.engine()
            .state()
            .pane(PaneId::new(0))
            .unwrap()
            .rect
            .width,
        60
    );
    assert_eq!(
        sim.engine()
            .state()
            .pane(PaneId::new(0))
            .unwrap()
            .rect
            .height,
        20
    );

    let cleared = sim.run_list(&[b"refresh-client", b"-t", b"c0", b"-C", b"@0:"]);
    assert_eq!(cleared.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.engine()
            .state()
            .pane(PaneId::new(0))
            .unwrap()
            .rect
            .width,
        100
    );
    assert_eq!(
        sim.engine()
            .state()
            .pane(PaneId::new(0))
            .unwrap()
            .rect
            .height,
        30
    );

    let t1 = connect_client(
        &mut sim,
        b"t1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        120,
        40,
    );
    assert_eq!(
        sim.engine()
            .state()
            .pane(PaneId::new(0))
            .unwrap()
            .rect
            .width,
        120
    );
    assert_eq!(
        sim.engine()
            .state()
            .pane(PaneId::new(0))
            .unwrap()
            .rect
            .height,
        39
    );

    let resized = sim.submit_input(Input::ClientResized {
        client: t1,
        width: 110,
        height: 35,
    });
    assert_eq!(resized.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.engine()
            .state()
            .pane(PaneId::new(0))
            .unwrap()
            .rect
            .width,
        110
    );
    assert_eq!(
        sim.engine()
            .state()
            .pane(PaneId::new(0))
            .unwrap()
            .rect
            .height,
        34
    );
}

#[test]
fn control_mode_guards_notifications_pause_and_subscriptions() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s1", "cat", "-"]);

    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let c1_attach_ms = sim.now_ms();
    let c1 = connect_client(
        &mut sim,
        b"c1",
        ClientKind::Control,
        Some(SessionId::new(1)),
        80,
        24,
    );
    let t0 = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );

    let sw = sim.run_text_as(Some(c0), Caller::empty(), b"switch-client -t s1");
    assert_eq!(sw.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        control_lines(&sw, c0),
        vec![
            b"%begin 0 3 1".to_vec(),
            b"%end 0 3 1".to_vec(),
            b"%session-changed $1 s1".to_vec(),
        ]
    );
    assert_eq!(
        control_lines(&sw, c1),
        vec![b"%client-session-changed c0 $1 s1".to_vec()]
    );

    let parse_err = sim.run_text_as(Some(c0), Caller::empty(), b"not-a-real-command");
    assert!(matches!(parse_err.replies[0].kind, ReplyKind::Error { .. }));
    let err_lines = control_lines(&parse_err, c0);
    assert_eq!(err_lines.len(), 3);
    assert_eq!(err_lines[0], b"%begin 0 4 1");
    assert!(err_lines[1].starts_with(b"parse error: "));
    assert_eq!(err_lines[2], b"%error 0 4 1");

    assert_eq!(
        sim.run_list_as(
            Some(t0),
            Caller::empty(),
            &[b"refresh-client", b"-A", b"%0:pause"]
        )
        .replies[0]
            .kind,
        ReplyKind::Error {
            message: b"not a control client".to_vec(),
        }
    );

    let pause = sim.run_list(&[
        b"refresh-client",
        b"-t",
        b"c0",
        b"-A",
        b"%0:pause",
        b"-A",
        b"%0:pause",
    ]);
    assert_eq!(pause.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(control_lines(&pause, c0), vec![b"%pause %0".to_vec()]);

    let cont = sim.run_list(&[b"refresh-client", b"-t", b"c0", b"-A", b"%0:continue"]);
    assert_eq!(cont.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(control_lines(&cont, c0), vec![b"%continue %0".to_vec()]);

    sim.advance_ms(750);
    let _ = sim.submit_input(Input::Deadline);
    assert_eq!(sim.engine().client_message(t0), None);

    let sub_time = sim.now_ms();
    assert_eq!(
        sim.run_strs(&["refresh-client", "-t", "c0", "-B", "sess::#{session_name}"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.engine().deadline(), Some(sub_time + 1_000));
    sim.advance_ms(1_000);
    let tick1 = sim.submit_input(Input::Deadline);
    assert_eq!(tick1.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        control_lines(&tick1, c0),
        vec![b"%subscription-changed sess $1 - - - : s1".to_vec()]
    );

    sim.advance_ms(1_000);
    let tick2 = sim.submit_input(Input::Deadline);
    assert!(control_lines(&tick2, c0).is_empty());

    assert_eq!(
        sim.run_strs(&["refresh-client", "-t", "c0", "-B", "sess"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.engine().deadline(), Some(c1_attach_ms + 15_000));

    for idx in 0..64_u32 {
        let spec = format!("sub{idx}::#{{session_name}}");
        assert_eq!(
            sim.run_strs(&["refresh-client", "-t", "c0", "-B", &spec])
                .reply
                .kind,
            ReplyKind::Ok { lines: Vec::new() }
        );
    }
    let overflow = sim.run_strs(&["refresh-client", "-t", "c0", "-B", "sub64::#{session_name}"]);
    assert_eq!(
        overflow.reply.kind,
        ReplyKind::Error {
            message: b"limit reached for control subscriptions (max 64)".to_vec(),
        }
    );
    assert_eq!(overflow.differences.len(), 1);
    assert_eq!(
        overflow.differences[0].quirk_id(),
        "limit.clients.control-subscriptions"
    );
}

#[test]
fn suspend_lock_start_kill_server_access_and_show_messages() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["start-server"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );

    assert_eq!(
        sim.run_strs(&["show-messages", "-T"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["show-messages", "-J"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["server-access"]).reply.kind,
        ReplyKind::Error {
            message: b"missing user or group argument".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["server-access", "-l"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let t0 = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let t1 = connect_client(
        &mut sim,
        b"t1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );

    let susp = sim.run_list(&[b"suspend-client", b"-t", b"t0"]);
    assert_eq!(susp.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        susp.client_actions,
        vec![ClientAction::Suspended { client: t0 }]
    );

    let locked = sim.run_list(&[b"lock-session", b"-t", b"s0"]);
    assert_eq!(locked.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        locked.client_actions,
        vec![ClientAction::Locked {
            client: t1,
            command: b"lock -np".to_vec(),
        }]
    );

    let lock_srv = sim.run_list(&[b"lock-server"]);
    assert_eq!(
        lock_srv.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert!(lock_srv.client_actions.is_empty());

    let killed = sim.run_list(&[b"kill-server"]);
    assert_eq!(killed.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(killed.server_stopped);
    assert_eq!(control_lines(&killed, c0), vec![b"%exit".to_vec()]);
    assert_eq!(
        killed.client_actions,
        vec![
            ClientAction::Ended {
                client: c0,
                reason: ClientExitReason::ServerExited,
                message: None,
            },
            ClientAction::Ended {
                client: t0,
                reason: ClientExitReason::LostServer,
                message: None,
            },
            ClientAction::Ended {
                client: t1,
                reason: ClientExitReason::LostServer,
                message: None,
            },
        ]
    );
    assert_eq!(sim.engine().state().session_count(), 0);
    assert_eq!(sim.engine().state().client_count(), 0);
    assert!(sim.run_list(&[b"list-sessions"]).replies.is_empty());
}

fn parse_key(name: &[u8]) -> KeyCode {
    let KeyParse::Key(code) = KeyCode::parse(name) else {
        panic!("invalid test key {:?}", String::from_utf8_lossy(name));
    };
    code
}

#[test]
fn one_key_table_per_client_prefix_switch_and_repeat() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let t0 = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let _ = sim.run_strs(&["bind-key", "x", "display-message", "-p", "pref"]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-T",
        "demo",
        "k",
        "display-message",
        "-p",
        "dem",
    ]);
    let _ = sim.run_strs(&["bind-key", "-r", "z", "display-message", "-p", "rep"]);

    let _ = sim.send_key(t0, parse_key(b"C-b"));
    assert_eq!(
        sim.engine().client_key_table(t0),
        Some(b"prefix".as_slice())
    );
    sim.advance_ms(20);
    let before_pref = sim.pane_view_lines().len();
    let hit = sim.send_key(t0, parse_key(b"x"));
    assert_eq!(hit.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        &sim.pane_view_lines()[before_pref..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"pref".to_vec(),
        }]
    );
    assert_eq!(sim.engine().client_key_table(t0), Some(b"root".as_slice()));

    let _ = sim.run_list_as(
        Some(t0),
        Caller::empty(),
        &[b"switch-client", b"-T", b"demo"],
    );
    assert_eq!(sim.engine().client_key_table(t0), Some(b"demo".as_slice()));
    let before_tbl = sim.pane_view_lines().len();
    assert_eq!(
        sim.run_list_as(
            Some(t0),
            Caller::empty(),
            &[b"display-message", b"-p", b"#{client_key_table}"],
        )
        .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        &sim.pane_view_lines()[before_tbl..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"demo".to_vec(),
        }]
    );
    sim.advance_ms(20);
    let before_dem = sim.pane_view_lines().len();
    let demo_hit = sim.send_key(t0, parse_key(b"k"));
    assert_eq!(
        demo_hit.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        &sim.pane_view_lines()[before_dem..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"dem".to_vec(),
        }]
    );
    assert_eq!(sim.engine().client_key_table(t0), Some(b"root".as_slice()));

    sim.advance_ms(20);
    let _ = sim.send_key(t0, parse_key(b"C-b"));
    sim.advance_ms(20);
    let before_rep1 = sim.pane_view_lines().len();
    let rep1 = sim.send_key(t0, parse_key(b"z"));
    assert_eq!(rep1.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        &sim.pane_view_lines()[before_rep1..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"rep".to_vec(),
        }]
    );
    assert_eq!(
        sim.engine().client_key_table(t0),
        Some(b"prefix".as_slice())
    );
    sim.advance_ms(100);
    let before_rep2 = sim.pane_view_lines().len();
    let rep2 = sim.send_key(t0, parse_key(b"z"));
    assert_eq!(rep2.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        &sim.pane_view_lines()[before_rep2..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"rep".to_vec(),
        }]
    );
    assert_eq!(
        sim.engine().client_key_table(t0),
        Some(b"prefix".as_slice())
    );
    sim.advance_ms(600);
    let _ = sim.submit_input(Input::Deadline);
    assert_eq!(sim.engine().client_key_table(t0), Some(b"root".as_slice()));
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::View)
    );
    let _ = sim.send_key(t0, parse_key(b"q"));
    assert_eq!(sim.engine().pane_top_mode(PaneId::new(0)), None);
    let after = sim.send_key(t0, parse_key(b"z"));
    assert_eq!(
        after.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"z".to_vec(),
        }]
    );
}

#[test]
fn control_resize_subscriptions_pan_and_refresh_actions() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s0",
        "-x",
        "100",
        "-y",
        "30",
        "cat",
        "-",
    ]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s1", "cat", "-"]);
    let _ = sim.run_strs(&["link-window", "-s", "s0:0", "-t", "s0:5"]);
    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
        100,
        30,
    );
    let _ = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[b"refresh-client", b"-C", b"90x28junk"],
    );
    assert_eq!(
        sim.run_list_as(
            Some(c0),
            Caller::empty(),
            &[b"display-message", b"-p", b"#{client_width}"],
        )
        .replies[0]
            .kind,
        ReplyKind::Ok {
            lines: vec![b"90".to_vec()],
        }
    );
    let win0 = sim.engine().state().window(WindowId::new(0)).unwrap();
    assert_eq!((win0.width, win0.height), (90, 28));
    let t0 = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let resizes_before = sim.resized_panes().len();
    let _ = sim.submit_input(Input::ClientResized {
        client: c0,
        width: 40,
        height: 10,
    });
    assert_eq!(sim.resized_panes().len(), resizes_before);

    let _ = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[
            b"refresh-client",
            b"-B",
            b"wsub:@0:#{session_name}:#{window_index}",
        ],
    );
    let first_deadline = sim.engine().deadline();
    sim.advance_ms(400);
    let _ = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[b"refresh-client", b"-B", b"ssub::#{session_name}"],
    );
    assert_eq!(sim.engine().deadline(), first_deadline);
    sim.advance_ms(600);
    let tick = sim.submit_input(Input::Deadline);
    let lines = control_lines(&tick, c0);
    assert!(lines.contains(&b"%subscription-changed wsub $0 @0 0 - : s0:0".to_vec()));
    assert!(lines.contains(&b"%subscription-changed wsub $0 @0 5 - : s0:5".to_vec()));

    let _ = sim.run_strs(&["set-option", "-w", "window-size", "manual"]);
    let _ = sim.run_strs(&["resize-window", "-t", "s0:0", "-x", "120", "-y", "40"]);
    let pan_r = sim.run_list_as(Some(t0), Caller::empty(), &[b"refresh-client", b"-R", b"5"]);
    assert_eq!(sim.engine().client_pan_state(t0).unwrap().pan_ox, 5);
    assert_eq!(
        pan_r.client_actions,
        vec![ClientAction::Redraw {
            client: t0,
            scope: RedrawScope::All,
        }]
    );
    let _ = sim.run_list_as(Some(t0), Caller::empty(), &[b"refresh-client", b"-c"]);
    assert_eq!(sim.engine().client_pan_state(t0).unwrap().pan_window, None);

    let clip = sim.run_list_as(Some(t0), Caller::empty(), &[b"refresh-client", b"-l"]);
    assert_eq!(
        clip.client_actions,
        vec![ClientAction::QueryClipboard { client: t0 }]
    );
    let col = sim.run_list_as(
        Some(t0),
        Caller::empty(),
        &[b"refresh-client", b"-r", b"%0:fg=red"],
    );
    assert_eq!(
        col.client_actions,
        vec![ClientAction::ReportPaneColours {
            client: t0,
            pane: PaneId::new(0),
            report: b"fg=red".to_vec(),
        }]
    );
    let status = sim.run_list_as(Some(t0), Caller::empty(), &[b"refresh-client", b"-S"]);
    assert_eq!(
        status.client_actions,
        vec![ClientAction::Redraw {
            client: t0,
            scope: RedrawScope::Status,
        }]
    );
}

#[test]
fn switch_zoom_env_attach_cwd_latest_option_resize_notifications_and_vars() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"]);
    let _ = sim.run_strs(&["split-window", "-t", "s0:0", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s1", "-n", "w1", "cat", "-"]);
    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let t0 = sim
        .submit_input(Input::ClientConnected {
            name: b"t0",
            tty: b"/dev/pts/1",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8.union(TerminalFeatures::RGB),
            peer: ClientPeer::ServerOwner,
        })
        .replies[0]
        .kind
        .clone();
    let ReplyKind::ClientConnected { client: t0 } = t0 else {
        panic!("expected connected");
    };
    let t1 = connect_client(
        &mut sim,
        b"t1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        100,
        30,
    );
    let _ = sim.run_list_as(Some(t0), Caller::empty(), &[b"display-panes", b"-d", b"0"]);
    assert!(sim.engine().state().window_is_zoomed(WindowId::new(0)));
    let _ = sim.run_list_as(
        Some(t0),
        Caller::empty(),
        &[b"switch-client", b"-Z", b"-t", b"%0"],
    );
    assert_eq!(
        sim.engine().state().window_zoomed_pane(WindowId::new(0)),
        Some(PaneId::new(0))
    );
    let _ = sim.run_list_as(Some(t0), Caller::empty(), &[b"switch-client", b"-t", b"%1"]);
    assert!(!sim.engine().state().window_is_zoomed(WindowId::new(0)));
    let _ = sim.run_strs(&["copy-mode", "-q", "-t", "%1"]);

    let env_entries: &[(&[u8], &[u8])] = &[(b"DISPLAY", b":9")];
    let env_caller = Caller {
        environment: env_entries,
        ..Caller::empty()
    };
    let _ = sim.run_list_as(Some(t0), env_caller, &[b"list-sessions"]);
    let other_entries: &[(&[u8], &[u8])] = &[(b"DISPLAY", b":1")];
    let other_caller = Caller {
        environment: other_entries,
        ..Caller::empty()
    };
    let _ = sim.run_list_as(
        Some(t1),
        other_caller,
        &[b"switch-client", b"-c", b"t0", b"-t", b"s1"],
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-t", "s1", "DISPLAY"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"DISPLAY=:9".to_vec()],
        }
    );

    let _ = sim.run_list_as(
        Some(t0),
        Caller::empty(),
        &[
            b"attach-session",
            b"-t",
            b"s0:0.0",
            b"-c",
            b"#{pane_active}",
        ],
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-t", "s0", "-p", "#{session_path}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()],
        }
    );

    let resizes_before = sim.resized_panes().len();
    let _ = sim.run_list(&[
        b"set-option",
        b"-w",
        b"-t",
        b"s0:0",
        b"window-size",
        b"largest",
    ]);
    assert!(
        sim.resized_panes()[resizes_before..]
            .iter()
            .any(|p| p.width == 100)
    );

    let add_win = sim.run_list(&[
        b"new-window",
        b"-d",
        b"-t",
        b"s1",
        b"-n",
        b"extra",
        b"cat",
        b"-",
    ]);
    assert!(control_lines(&add_win, c0).contains(&b"%unlinked-window-add @2".to_vec()));
    let ren = sim.run_list(&[b"rename-window", b"-t", b"s0:0", b"renamed"]);
    assert!(control_lines(&ren, c0).contains(&b"%window-renamed @0 renamed".to_vec()));
    let buf_set = sim.run_list(&[b"set-buffer", b"-b", b"b0", b"hello"]);
    assert!(control_lines(&buf_set, c0).contains(&b"%paste-buffer-changed b0".to_vec()));
    let buf_del = sim.run_list(&[b"delete-buffer", b"-b", b"b0"]);
    assert!(control_lines(&buf_del, c0).contains(&b"%paste-buffer-deleted b0".to_vec()));

    const REPORT_DARK_THEME: u64 = 0x0000_0002_0000_002f;
    let _ = sim.send_key(t0, KeyCode::from_raw(REPORT_DARK_THEME));
    let before_theme = sim.pane_view_lines().len();
    assert_eq!(
        sim.run_list_as(
            Some(t0),
            Caller::empty(),
            &[
                b"display-message",
                b"-p",
                b"#{client_colours}|#{client_theme}|#{client_termfeatures}",
            ],
        )
        .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        &sim.pane_view_lines()[before_theme..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"16777216|dark|RGB,utf8".to_vec(),
        }]
    );
    let listed = sim.run_strs(&["list-clients"]).reply.kind;
    let ReplyKind::Ok { lines } = listed else {
        panic!("expected list-clients ok, got {listed:?}");
    };
    assert_eq!(lines.len(), 3);
    assert!(lines.iter().any(|l| l.starts_with(b"t0: s0 [80x24 ")));
}

#[test]
fn control_notifications_follow_recorded_events() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s0",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
    ]);
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s1",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
    ]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "s0:1", "cat"]);
    let _ = sim.run_strs(&["split-window", "-d", "-h", "-t", "s0:1", "cat"]);
    let ca = connect_client(
        &mut sim,
        b"ca",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let cb = connect_client(
        &mut sim,
        b"cb",
        ClientKind::Control,
        Some(SessionId::new(1)),
        80,
        24,
    );

    let kw = sim.run_list(&[b"kill-window", b"-t", b"$0:0"]);
    assert_eq!(
        control_lines(&kw, ca),
        vec![
            b"%session-window-changed $0 @2".to_vec(),
            b"%window-close @0".to_vec(),
        ]
    );
    assert_eq!(
        control_lines(&kw, cb),
        vec![
            b"%session-window-changed $0 @2".to_vec(),
            b"%unlinked-window-close @0".to_vec(),
        ]
    );

    let sl = sim.run_list(&[b"select-layout", b"-t", b"@2", b"even-horizontal"]);
    let a_layout = control_lines(&sl, ca);
    assert_eq!(a_layout.len(), 2);
    assert!(a_layout[0].starts_with(b"%layout-change @2 "));
    assert_eq!(a_layout[0], a_layout[1]);
    assert!(control_lines(&sl, cb).is_empty());

    let _ = sim.run_strs(&["set-buffer", "-b", "b", "x"]);
    let rep = sim.run_list(&[b"set-buffer", b"-b", b"b", b"y"]);
    assert_eq!(
        control_lines(&rep, ca),
        vec![
            b"%paste-buffer-deleted b".to_vec(),
            b"%paste-buffer-changed b".to_vec(),
        ]
    );

    let ns = sim.run_list_as(
        Some(ca),
        Caller::empty(),
        &[b"new-session", b"-s", b"s2", b"cat"],
    );
    let a_ns = control_lines(&ns, ca);
    let b_ns = control_lines(&ns, cb);
    assert!(a_ns.contains(&b"%session-changed $2 s2".to_vec()));
    assert!(b_ns.contains(&b"%client-session-changed ca $2 s2".to_vec()));
}

#[test]
fn kill_window_sweeps_unattached_before_destroying_its_session() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for name in ["main", "other", "spare"] {
        assert_eq!(
            sim.run_strs(&["new-session", "-ds", name, "cat", "-"])
                .reply
                .kind,
            ReplyKind::Ok { lines: vec![] }
        );
    }
    let observer = connect_client(
        &mut sim,
        b"observer",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let victim = connect_client(
        &mut sim,
        b"victim",
        ClientKind::Control,
        Some(SessionId::new(1)),
        80,
        24,
    );
    let killed = sim.run_text_as(
        Some(observer),
        Caller::empty(),
        b"set-option -t spare destroy-unattached keep-group ; kill-window -t other:0",
    );
    assert_eq!(
        control_lines(&killed, victim),
        vec![b"%sessions-changed".to_vec(), b"%exit".to_vec()]
    );
    let notices: Vec<Vec<u8>> = control_lines(&killed, observer)
        .into_iter()
        .filter(|line| !line.starts_with(b"%begin ") && !line.starts_with(b"%end "))
        .collect();
    assert_eq!(
        notices,
        vec![
            b"%sessions-changed".to_vec(),
            b"%unlinked-window-close @2".to_vec(),
            b"%sessions-changed".to_vec(),
            b"%unlinked-window-close @1".to_vec(),
            b"%client-detached victim".to_vec(),
        ]
    );
    assert_eq!(
        sim.run_strs(&["list-sessions", "-F", "#{session_name}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"main".to_vec()]
        }
    );
}

fn guard_kinds(lines: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    lines
        .into_iter()
        .map(|line| {
            if line.starts_with(b"%begin ") {
                b"%begin".to_vec()
            } else if line.starts_with(b"%end ") {
                b"%end".to_vec()
            } else {
                line
            }
        })
        .collect()
}

fn two_sessions_with_control_clients() -> (Sim, ClientId, ClientId) {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for name in ["main", "other"] {
        assert_eq!(
            sim.run_strs(&["new-session", "-ds", name, "cat", "-"])
                .reply
                .kind,
            ReplyKind::Ok { lines: vec![] }
        );
    }
    let observer = connect_client(
        &mut sim,
        b"observer",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let leaver = connect_client(
        &mut sim,
        b"leaver",
        ClientKind::Control,
        Some(SessionId::new(1)),
        80,
        24,
    );
    (sim, observer, leaver)
}

#[test]
fn detached_control_client_runs_the_rest_of_its_list_then_exits() {
    let (mut sim, observer, leaver) = two_sessions_with_control_clients();
    let step = sim.run_text_as(
        Some(leaver),
        Caller::empty(),
        b"detach-client ; set-option -g @after 1 ; display-message -p after",
    );
    assert_eq!(
        guard_kinds(control_lines(&step, leaver)),
        vec![
            b"%begin".to_vec(),
            b"%end".to_vec(),
            b"%begin".to_vec(),
            b"%end".to_vec(),
            b"%begin".to_vec(),
            b"%end".to_vec(),
            b"%exit".to_vec(),
        ]
    );
    let printed: Vec<&ReplyKind> = step.replies.iter().map(|reply| &reply.kind).collect();
    assert_eq!(
        printed,
        vec![
            &ReplyKind::Ok { lines: vec![] },
            &ReplyKind::Ok { lines: vec![] },
            &ReplyKind::Ok {
                lines: vec![b"after".to_vec()]
            },
        ]
    );
    assert_eq!(
        control_lines(&step, observer),
        vec![b"%client-detached leaver".to_vec()]
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@after"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()]
        }
    );
}

#[test]
fn session_of_a_detached_client_is_swept_at_the_next_recount_or_when_the_list_ends() {
    for (tail, expected) in [
        (
            "set-option -g @x 1",
            vec![
                b"%begin".to_vec(),
                b"%end".to_vec(),
                b"%begin".to_vec(),
                b"%end".to_vec(),
                b"%sessions-changed".to_vec(),
                b"%unlinked-window-close @1".to_vec(),
                b"%client-detached leaver".to_vec(),
            ],
        ),
        (
            "display-message -p shown",
            vec![
                b"%begin".to_vec(),
                b"%end".to_vec(),
                b"%begin".to_vec(),
                b"%end".to_vec(),
                b"%client-detached leaver".to_vec(),
                b"%sessions-changed".to_vec(),
                b"%unlinked-window-close @1".to_vec(),
            ],
        ),
    ] {
        let (mut sim, observer, leaver) = two_sessions_with_control_clients();
        assert_eq!(
            sim.run_strs(&["set-option", "-t", "other", "destroy-unattached", "on"])
                .reply
                .kind,
            ReplyKind::Ok { lines: vec![] }
        );
        let text = format!("detach-client -s other ; {tail}");
        let step = sim.run_text_as(Some(observer), Caller::empty(), text.as_bytes());
        assert_eq!(
            guard_kinds(control_lines(&step, observer)),
            expected,
            "{tail}"
        );
        assert_eq!(
            control_lines(&step, leaver),
            vec![b"%exit".to_vec()],
            "{tail}"
        );
    }
}

#[test]
fn config_error_of_a_client_that_left_is_not_reported_to_the_next_source_file() {
    let (mut sim, observer, leaver) = two_sessions_with_control_clients();
    sim.set_file(
        b"/work/a.conf".to_vec(),
        b"wait-for x\nset-option -g @after 1\n".to_vec(),
    );
    sim.set_file(b"/work/b.conf".to_vec(), b"no-such-cmd\n".to_vec());
    sim.set_file(
        b"/work/c.conf".to_vec(),
        b"display-message -p sourced\n".to_vec(),
    );
    sim.run_text_as(
        Some(leaver),
        Caller::empty(),
        b"source-file /work/a.conf /work/b.conf",
    );
    sim.run_text_as(Some(observer), Caller::empty(), b"detach-client -s other");
    let step = sim.run_text_as(Some(observer), Caller::empty(), b"source-file /work/c.conf");
    assert_eq!(
        guard_kinds(control_lines(&step, observer)),
        vec![
            b"%begin".to_vec(),
            b"%end".to_vec(),
            b"%begin".to_vec(),
            b"%end".to_vec(),
        ]
    );
    assert_eq!(
        step.replies
            .iter()
            .map(|reply| reply.kind.clone())
            .collect::<Vec<_>>(),
        vec![
            ReplyKind::Ok { lines: vec![] },
            ReplyKind::Ok {
                lines: vec![b"sourced".to_vec()]
            },
        ]
    );
}

fn text_lines(lines: Vec<Vec<u8>>) -> Vec<String> {
    lines
        .into_iter()
        .map(|line| String::from_utf8(line).unwrap())
        .collect()
}

#[test]
fn after_hook_of_a_command_with_no_client_runs_for_the_client_it_found() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for name in ["main", "other"] {
        assert_eq!(
            sim.run_strs(&["new-session", "-ds", name, "cat", "-"])
                .reply
                .kind,
            ReplyKind::Ok { lines: vec![] }
        );
    }
    sim.run_strs(&[
        "set-hook",
        "-g",
        "after-set-option",
        "display-message -p 'after #{client_name}' ; switch-client -t other",
    ]);
    let late = connect_client(&mut sim, b"late", ClientKind::Control, None, 80, 24);
    let step = sim.run_list_as(
        Some(late),
        Caller::empty(),
        &[
            b"run-shell",
            b"-b",
            b"-C",
            b"set-option -g @x 1",
            b";",
            b"attach-session",
            b"-t",
            b"main",
        ],
    );
    assert_eq!(
        text_lines(control_lines(&step, late)),
        vec![
            "%begin 0 4 0",
            "%end 0 4 0",
            "%begin 0 5 0",
            "%end 0 5 0",
            "%session-changed $0 main",
            "%begin 0 8 0",
            "after late",
            "%end 0 8 0",
            "%begin 0 9 0",
            "%end 0 9 0",
            "%session-changed $1 other",
        ]
    );
    let printed: Vec<Vec<u8>> = step
        .replies
        .iter()
        .filter_map(|reply| match &reply.kind {
            ReplyKind::Ok { lines } => Some(lines.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(printed, Vec::<Vec<u8>>::new());
}

#[test]
fn command_line_waiter_is_not_woken_by_an_empty_name_and_cannot_be_listed() {
    let (mut sim, observer, _leaver) = two_sessions_with_control_clients();
    assert_eq!(
        sim.run_strs(&["wait-for", "-L", "lk"]).reply.kind,
        ReplyKind::Ok { lines: vec![] }
    );
    assert_eq!(sim.run_list(&[b"wait-for", b"-L", b"lk"]).replies, vec![]);
    let woken = sim.run_text_as(Some(observer), Caller::empty(), b"wait-for -w '' lk");
    assert_eq!(
        woken
            .replies
            .iter()
            .map(|reply| reply.kind.clone())
            .collect::<Vec<_>>(),
        vec![ReplyKind::Ok { lines: vec![] }]
    );
    for line in [b"wait-for -l lk".as_slice(), b"wait-for -w late lk"] {
        let step = sim.run_text_as(Some(observer), Caller::empty(), line);
        assert_eq!(
            step.replies
                .iter()
                .map(|reply| reply.kind.clone())
                .collect::<Vec<_>>(),
            vec![ReplyKind::NotBuilt {
                reason: "command-line waiter name unavailable"
            }]
        );
    }
    let handed = sim.run_list(&[b"wait-for", b"-U", b"lk"]);
    assert_eq!(
        handed
            .replies
            .iter()
            .map(|reply| reply.kind.clone())
            .collect::<Vec<_>>(),
        vec![
            ReplyKind::Ok { lines: vec![] },
            ReplyKind::Ok { lines: vec![] }
        ]
    );
    assert_eq!(
        sim.run_strs(&["wait-for", "-U", "lk"]).reply.kind,
        ReplyKind::Ok { lines: vec![] }
    );
    assert_eq!(
        sim.run_strs(&["wait-for", "-U", "lk"]).reply.kind,
        ReplyKind::Error {
            message: b"channel lk not locked".to_vec()
        }
    );
}

#[test]
fn unattached_sweep_destroys_the_session_upstream_skips_and_reports_it() {
    for (names, survivors, reported) in [
        (
            ["alpha", "bravo", "charlie", "zulu"],
            vec![b"alpha".to_vec(), b"zulu".to_vec()],
            vec![Difference::new(
                "server.destroy-unattached-walk-skips-session",
            )],
        ),
        (
            ["bravo", "charlie", "delta", "zulu"],
            vec![b"delta".to_vec(), b"zulu".to_vec()],
            vec![],
        ),
    ] {
        let mut sim = Sim::try_new(test_limits()).unwrap();
        for name in names {
            assert_eq!(
                sim.run_strs(&["new-session", "-ds", name, "cat", "-"])
                    .reply
                    .kind,
                ReplyKind::Ok { lines: vec![] }
            );
        }
        let swept = sim.run_text_as(
            None,
            Caller::empty(),
            b"set-option -t bravo destroy-unattached on ; \
              set-option -t charlie destroy-unattached on",
        );
        assert_eq!(swept.differences, reported, "{names:?}");
        assert_eq!(
            sim.run_strs(&["list-sessions", "-F", "#{session_name}"])
                .reply
                .kind,
            ReplyKind::Ok { lines: survivors },
            "{names:?}"
        );
    }
}

#[test]
fn control_message_with_a_newline_stays_on_one_line_and_is_reported() {
    let (mut sim, observer, _leaver) = two_sessions_with_control_clients();
    let step = sim.run_text_as(
        Some(observer),
        Caller::empty(),
        b"display-message -l \"first\\nsecond\"",
    );
    assert_eq!(
        step.replies.last().map(|reply| &reply.kind),
        Some(&ReplyKind::Ok {
            lines: vec![b"%message first\\nsecond".to_vec()]
        })
    );
    assert_eq!(
        step.differences,
        vec![Difference::new(
            "server.control-message-newline-splits-line"
        )]
    );
    let tab = sim.run_text_as(
        Some(observer),
        Caller::empty(),
        b"display-message -l \"a\\tb\"",
    );
    assert_eq!(
        tab.replies.last().map(|reply| &reply.kind),
        Some(&ReplyKind::Ok {
            lines: vec![b"%message a\tb".to_vec()]
        })
    );
    assert_eq!(tab.differences, vec![]);
}

#[test]
fn detach_hook_target_is_the_best_session_unless_the_client_was_dropped() {
    for (dropped, expected) in [(false, "main/%0"), (true, "other/%1")] {
        let mut sim = Sim::try_new(test_limits()).unwrap();
        for name in ["main", "other"] {
            assert_eq!(
                sim.run_strs(&["new-session", "-ds", name, "cat", "-"])
                    .reply
                    .kind,
                ReplyKind::Ok { lines: vec![] }
            );
        }
        let leaver = connect_client(&mut sim, b"leaver", ClientKind::Control, None, 80, 24);
        let observer = connect_client(&mut sim, b"observer", ClientKind::Control, None, 80, 24);
        sim.run_text_as(Some(leaver), Caller::empty(), b"attach-session -t other");
        sim.advance_ms(2_000);
        sim.run_text_as(Some(observer), Caller::empty(), b"attach-session -t main");
        assert_eq!(
            sim.run_strs(&[
                "set-hook",
                "-g",
                "client-detached",
                "set-option -gF @where '#{hook_session_name}/#{hook_pane}'",
            ])
            .reply
            .kind,
            ReplyKind::Ok { lines: vec![] }
        );
        if dropped {
            sim.submit_input(Input::ClientDisconnected { client: leaver });
        } else {
            sim.run_text_as(Some(leaver), Caller::empty(), b"detach-client");
        }
        assert_eq!(
            sim.run_strs(&["show-options", "-gv", "@where"]).reply.kind,
            ReplyKind::Ok {
                lines: vec![expected.as_bytes().to_vec()]
            },
            "dropped {dropped}"
        );
    }
}

#[test]
fn group_add_destroy_unattached_order_and_dangling_last_session() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s0",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
    ]);
    let _ = sim.run_strs(&["new-session", "-d", "-t", "s0", "-s", "s1"]);
    assert_eq!(
        sim.run_strs(&[
            "list-sessions",
            "-F",
            "#{client_control_mode}|#{client_width}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"0|80".to_vec(), b"0|80".to_vec()],
        }
    );
    let ca = connect_client(
        &mut sim,
        b"ca",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let cb = connect_client(
        &mut sim,
        b"cb",
        ClientKind::Control,
        Some(SessionId::new(1)),
        80,
        24,
    );

    let nw = sim.run_list(&[b"new-window", b"-d", b"-t", b"s0:1", b"-n", b"w1", b"cat"]);
    assert_eq!(
        control_lines(&nw, ca),
        vec![
            b"%window-add @2".to_vec(),
            b"%window-add @0".to_vec(),
            b"%window-add @2".to_vec(),
        ]
    );
    assert_eq!(
        control_lines(&nw, cb),
        vec![
            b"%unlinked-window-add @2".to_vec(),
            b"%window-add @0".to_vec(),
            b"%window-add @2".to_vec(),
        ]
    );

    let _ = sim.run_strs(&["set-option", "-t", "s1", "destroy-unattached", "on"]);
    let sw = sim.run_list(&[b"switch-client", b"-c", b"cb", b"-t", b"s0"]);
    let b_notes = control_lines(&sw, cb);
    let sc_pos = b_notes
        .iter()
        .position(|l| l == b"%sessions-changed")
        .unwrap();
    assert!(
        b_notes[sc_pos + 1..]
            .iter()
            .all(|l| !l.starts_with(b"%unlinked-window-close"))
    );

    let _ = sim.run_strs(&["new-session", "-d", "-s", "s2", "cat"]);
    let _cc = connect_client(
        &mut sim,
        b"cc",
        ClientKind::Control,
        Some(SessionId::new(2)),
        80,
        24,
    );
    let _ = sim.run_strs(&["set-option", "-t", "s2", "destroy-unattached", "on"]);
    let sw2 = sim.run_list(&[b"switch-client", b"-c", b"cc", b"-t", b"s0"]);
    let a_notes = control_lines(&sw2, ca);
    let sessions_idx = a_notes
        .iter()
        .position(|l| l == b"%sessions-changed")
        .unwrap();
    let unlinked_idx = a_notes
        .iter()
        .position(|l| l == b"%unlinked-window-close @3")
        .unwrap();
    assert!(sessions_idx < unlinked_idx);

    let _ = sim.run_strs(&["new-session", "-d", "-s", "s3", "cat"]);
    let _ = sim.run_strs(&["switch-client", "-c", "ca", "-t", "s3"]);
    let ks = sim.run_list(&[b"kill-session", b"-t", b"s0"]);
    assert!(ks.differences.contains(&Difference::new(
        "server.client-last-session-dangling-pointer"
    )));
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-c",
            "ca",
            "-p",
            "#{client_last_session}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![Vec::new()],
        }
    );
}

#[test]
fn attached_terminal_print_enters_view_mode_and_errors_follow_client_kind() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    let _ = sim.run_strs(&["split-window", "-t", "s0:0", "cat"]);
    let t0 = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let pane = PaneId::new(1);

    let before_view = sim.pane_view_lines().len();
    let step = sim.run_text_as(
        Some(t0),
        Caller::empty(),
        b"copy-mode -k ; display-message -p hello",
    );
    assert_eq!(step.replies.len(), 2);
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step.replies[1].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        &sim.pane_view_lines()[before_view..],
        &[PaneViewLine {
            pane,
            line: b"hello".to_vec(),
        }]
    );
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::View));
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%1",
            "#{pane_in_mode}|#{pane_mode}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"2|view-mode".to_vec()],
        }
    );

    let before_second = sim.pane_view_lines().len();
    let _ = sim.run_list_as(
        Some(t0),
        Caller::empty(),
        &[b"display-message", b"-p", b"world"],
    );
    assert_eq!(
        &sim.pane_view_lines()[before_second..],
        &[PaneViewLine {
            pane,
            line: b"world".to_vec(),
        }]
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%1",
            "#{pane_in_mode}|#{pane_mode}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"2|view-mode".to_vec()],
        }
    );

    let before_actions = sim.copy_actions().len();
    let _ = sim.send_key(t0, parse_key(b"Up"));
    assert_eq!(sim.copy_actions().len(), before_actions + 1);
    assert_eq!(
        sim.copy_actions()[before_actions].action,
        CopyAction::CursorUp
    );
    let _ = sim.send_key(t0, parse_key(b"q"));
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Copy));
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%1",
            "#{pane_in_mode}|#{pane_mode}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"1|copy-mode".to_vec()],
        }
    );
    assert!(sim.engine().state().pane(pane).is_some());

    let _ = sim.send_key(t0, parse_key(b"q"));
    assert!(sim.engine().state().pane(pane).is_none());

    let err_term = sim.run_list_as(Some(t0), Caller::empty(), &[b"has-session", b"-t", b"nope"]);
    assert_eq!(
        err_term.replies[0].kind,
        ReplyKind::Error {
            message: b"can't find session: nope".to_vec(),
        }
    );
    assert_eq!(
        sim.engine().client_message(t0),
        Some(b"Can't find session: nope".as_slice())
    );
    let msgs_after_term = sim.run_strs(&["show-messages"]).reply.kind;
    let ReplyKind::Ok { lines } = msgs_after_term else {
        panic!("expected Ok from show-messages");
    };
    assert!(
        lines
            .iter()
            .any(|line| line.ends_with(b"t0 message: Can't find session: nope"))
    );

    let err_ctrl = sim.run_list_as(Some(c0), Caller::empty(), &[b"has-session", b"-t", b"nope"]);
    assert_eq!(
        err_ctrl.replies[0].kind,
        ReplyKind::Error {
            message: b"can't find session: nope".to_vec(),
        }
    );
    let ctrl_lines = control_lines(&err_ctrl, c0);
    assert!(ctrl_lines[0].starts_with(b"%begin "));
    assert!(ctrl_lines[1].starts_with(b"%error "));
    let msgs_after_ctrl = sim.run_strs(&["show-messages"]).reply.kind;
    let ReplyKind::Ok { lines } = msgs_after_ctrl else {
        panic!("expected Ok from show-messages");
    };
    assert!(
        lines
            .iter()
            .any(|line| line.ends_with(b"c0 message: can't find session: nope"))
    );
}

#[test]
fn client_loop_omits_suspended_clients() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    let _a = connect_client(
        &mut sim,
        b"A",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let _b = connect_client(
        &mut sim,
        b"B",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{L/r:#{client_name};}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"B;A;".to_vec()],
        }
    );
    let _ = sim.run_strs(&["suspend-client", "-t", "A"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{L/r:#{client_name};}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"B;".to_vec()],
        }
    );
}

#[test]
fn server_access_acl_connect_update_errors_failures_and_limits() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.engine_mut().set_host_info(HostInfo {
        host: b"box".to_vec(),
        socket_path: b"/tmp/s".to_vec(),
        pid: Some(10),
        start_time_sec: Some(100),
        uid: Some(1000),
        user: b"owner".to_vec(),
    });
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    sim.set_account(AccountKind::User, b"alice", 1001, b"alice");
    sim.set_account(AccountKind::User, b"bob", 1002, b"bob");
    sim.set_account(AccountKind::Group, b"staff", 2000, b"staff");
    sim.set_account(AccountKind::User, b"root", 0, b"root");
    sim.set_account(AccountKind::User, b"owner", 1000, b"owner");

    assert_eq!(
        sim.run_strs(&["server-access", "-l"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"owner (U,W)".to_vec()],
        }
    );

    assert_eq!(
        sim.run_strs(&["server-access", "-a", "ghost"]).reply.kind,
        ReplyKind::Error {
            message: b"unknown user: ghost".to_vec(),
        }
    );
    assert_eq!(
        sim.account_lookups(),
        &[AccountLookupRequest {
            kind: AccountKind::User,
            name: b"ghost".to_vec(),
        }]
    );
    assert_eq!(
        sim.run_strs(&["server-access", "-ag", "nogroup"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"unknown group: nogroup".to_vec(),
        }
    );

    sim.fail_next_lookup_account(b"nss down");
    assert_eq!(
        sim.run_strs(&["server-access", "-a", "alice"]).reply.kind,
        ReplyKind::Error {
            message: b"nss down".to_vec(),
        }
    );

    let long_name = vec![b'n'; ACCOUNT_NAME_BYTES_MAX + 1];
    sim.set_account(AccountKind::User, b"longuser", 1999, &long_name);
    assert_eq!(
        sim.run_strs(&["server-access", "-a", "longuser"])
            .reply
            .kind,
        ReplyKind::Error {
            message: format!("account name too long (max {ACCOUNT_NAME_BYTES_MAX} bytes)")
                .into_bytes(),
        }
    );

    assert_eq!(
        sim.run_strs(&["server-access", "-a", "owner"]).reply.kind,
        ReplyKind::Error {
            message: b"owner owns the server, can't change access".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["server-access", "-a", "root"]).reply.kind,
        ReplyKind::Error {
            message: b"root owns the server, can't change access".to_vec(),
        }
    );

    assert_eq!(
        sim.run_strs(&["server-access", "-ar", "alice"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["server-access", "-awg", "staff"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["server-access", "-l"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![
                b"owner (U,W)".to_vec(),
                b"alice (U,R)".to_vec(),
                b"staff (G,W)".to_vec(),
            ],
        }
    );

    let refused = sim.submit_input(Input::ClientConnected {
        name: b"stranger",
        tty: b"/dev/pts/9",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::Credentials {
            uid: 9999,
            gid: Some(9999),
            user: None,
        },
    });
    assert_eq!(
        refused.replies[0].kind,
        ReplyKind::Error {
            message: b"access not allowed".to_vec(),
        }
    );

    let alice_step = sim.submit_input(Input::ClientConnected {
        name: b"alice_c",
        tty: b"/dev/pts/2",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::Credentials {
            uid: 1001,
            gid: Some(2000),
            user: Some(b"alice"),
        },
    });
    let ReplyKind::ClientConnected { client: alice_id } = alice_step.replies[0].kind else {
        panic!("expected alice connected");
    };
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-t",
            "alice_c",
            "-p",
            "#{client_readonly}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()],
        }
    );

    assert_eq!(
        sim.run_strs(&["server-access", "-w", "alice"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-t",
            "alice_c",
            "-p",
            "#{client_readonly}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"0".to_vec()],
        }
    );

    let bob_step = sim.submit_input(Input::ClientConnected {
        name: b"bob_c",
        tty: b"/dev/pts/3",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::Credentials {
            uid: 1002,
            gid: Some(2000),
            user: Some(b"bob"),
        },
    });
    let ReplyKind::ClientConnected { client: bob_id } = bob_step.replies[0].kind else {
        panic!("expected bob connected");
    };
    let before_actions = sim.client_actions().len();
    assert_eq!(
        sim.run_strs(&["server-access", "-d", "alice"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert!(sim.client_actions()[before_actions..].is_empty());

    let before_deny = sim.client_actions().len();
    assert_eq!(
        sim.run_strs(&["server-access", "-dg", "staff"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        &sim.client_actions()[before_deny..],
        &[
            ClientAction::Ended {
                client: alice_id,
                reason: ClientExitReason::MessageProvided,
                message: Some(b"access not allowed".to_vec()),
            },
            ClientAction::Ended {
                client: bob_id,
                reason: ClientExitReason::MessageProvided,
                message: Some(b"access not allowed".to_vec()),
            },
        ]
    );

    let mut limit_sim = Sim::try_new(test_limits()).unwrap();
    limit_sim.engine_mut().set_host_info(HostInfo {
        host: b"box".to_vec(),
        socket_path: b"/tmp/s".to_vec(),
        pid: Some(10),
        start_time_sec: Some(100),
        uid: Some(1000),
        user: b"owner".to_vec(),
    });
    for i in 0..(SERVER_ACL_ENTRIES_MAX - 1) {
        let uid = 2000 + u32::try_from(i).unwrap();
        let name = format!("u{uid}");
        limit_sim.set_account(AccountKind::User, name.as_bytes(), uid, name.as_bytes());
        assert_eq!(
            limit_sim
                .run_strs(&["server-access", "-a", &name])
                .reply
                .kind,
            ReplyKind::Ok { lines: Vec::new() }
        );
    }
    limit_sim.set_account(AccountKind::User, b"overflow", 99999, b"overflow");
    let overflow = limit_sim.run_strs(&["server-access", "-a", "overflow"]);
    assert_eq!(
        overflow.reply.kind,
        ReplyKind::Error {
            message: b"limit reached for server ACL entries".to_vec(),
        }
    );
    assert_eq!(
        overflow.differences,
        vec![Difference::new("limit.clients.acl-entries")]
    );
}

#[test]
fn show_messages_terminals_and_jobs_reports_failures_and_limits() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    let term = connect_client(
        &mut sim,
        b"term0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );

    sim.set_terminals_report(b"Terminal 0, xterm-256color:\n  0: flag\n".to_vec());
    sim.set_jobs_report(b"Job 0: sleep 1 (pid 42)\n".to_vec());

    assert_eq!(
        sim.run_strs(&["show-messages", "-T", "-t", "term0"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![
                b"Terminal 0, xterm-256color:".to_vec(),
                b"  0: flag".to_vec(),
            ],
        }
    );
    assert_eq!(
        sim.terminals_queries(),
        &[TerminalsQueryRequest { client: Some(term) }]
    );

    assert_eq!(
        sim.run_strs(&["show-messages", "-J"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"Job 0: sleep 1 (pid 42)".to_vec()],
        }
    );
    assert_eq!(sim.jobs_queries_count(), 1);

    assert_eq!(
        sim.run_strs(&["show-messages", "-TJ"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![
                b"Terminal 0, xterm-256color:".to_vec(),
                b"  0: flag".to_vec(),
                Vec::new(),
                b"Job 0: sleep 1 (pid 42)".to_vec(),
            ],
        }
    );

    sim.fail_next_query_terminals(b"no term info");
    assert_eq!(
        sim.run_strs(&["show-messages", "-T"]).reply.kind,
        ReplyKind::Error {
            message: b"no term info".to_vec(),
        }
    );

    sim.fail_next_query_jobs(b"no job list");
    assert_eq!(
        sim.run_strs(&["show-messages", "-J"]).reply.kind,
        ReplyKind::Error {
            message: b"no job list".to_vec(),
        }
    );

    sim.set_terminals_report(vec![b'x'; HOST_REPORT_BYTES_MAX + 1]);
    assert_eq!(
        sim.run_strs(&["show-messages", "-T"]).reply.kind,
        ReplyKind::Error {
            message: format!("terminals report too large (max {HOST_REPORT_BYTES_MAX} bytes)")
                .into_bytes(),
        }
    );

    sim.set_jobs_report(vec![b'y'; HOST_REPORT_BYTES_MAX + 1]);
    assert_eq!(
        sim.run_strs(&["show-messages", "-J"]).reply.kind,
        ReplyKind::Error {
            message: format!("jobs report too large (max {HOST_REPORT_BYTES_MAX} bytes)")
                .into_bytes(),
        }
    );
}

#[test]
fn readonly_client_key_bindings_and_overlays_are_blocked() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    let _ = sim.run_strs(&["bind-key", "-n", "F2", "display-message -p ok"]);
    let _ = sim.run_strs(&["bind-key", "-n", "F3", "copy-mode"]);
    let term = connect_client(
        &mut sim,
        b"ro0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let _ = sim.run_list_as(Some(term), Caller::empty(), &[b"switch-client", b"-r"]);

    let blocked = sim.send_key(term, parse_key(b"F2"));
    assert_eq!(
        sim.engine().client_message(term),
        Some(b"Client is read-only".as_slice())
    );
    assert!(
        blocked
            .replies
            .iter()
            .all(|r| !matches!(&r.kind, ReplyKind::Ok { lines } if lines == &[b"ok".to_vec()]))
    );

    let _ = sim.send_key(term, parse_key(b"F3"));
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Copy)
    );
    let _ = sim.run_strs(&["send-keys", "-X", "-t", "%0", "cancel"]);

    let _ = sim.run_list(&[
        b"display-menu",
        b"-c",
        b"ro0",
        b"-T",
        b"M",
        b"Run",
        b"r",
        b"set-option -g @menu_hit 1",
    ]);
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(term, &mut view).unwrap();
    assert!(view.menu().is_some());
    let _ = sim.send_key(term, parse_key(b"r"));
    sim.build_client_view(term, &mut view).unwrap();
    assert!(view.menu().is_some());
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@menu_hit"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"invalid option: @menu_hit".to_vec(),
        }
    );

    let _ = sim.run_list(&[
        b"command-prompt",
        b"-c",
        b"ro0",
        b"-I",
        b"x",
        b"set-option -g @prompt_hit '%%'",
    ]);
    let _ = sim.send_key(term, parse_key(b"Enter"));
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@prompt_hit"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"invalid option: @prompt_hit".to_vec(),
        }
    );

    let _ = sim.run_list(&[b"display-popup", b"-c", b"ro0", b"cat"]);
    let writes_before = sim.popup_writes().len();
    let _ = sim.send_key(term, parse_key(b"a"));
    assert_eq!(sim.popup_writes().len(), writes_before);
}

#[test]
fn non_owner_readonly_cannot_regain_write_access_via_switch_or_attach() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_host_info(HostInfo {
        host: b"box".to_vec(),
        socket_path: b"/tmp/s".to_vec(),
        pid: Some(10),
        start_time_sec: Some(100),
        uid: Some(1000),
        user: b"owner".to_vec(),
    });
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    sim.set_account(AccountKind::User, b"alice", 1001, b"alice");
    let _ = sim.run_strs(&["server-access", "-ar", "alice"]);

    let alice_step = sim.submit_input(Input::ClientConnected {
        name: b"alice_c",
        tty: b"/dev/pts/2",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::Credentials {
            uid: 1001,
            gid: None,
            user: Some(b"alice"),
        },
    });
    let ReplyKind::ClientConnected { client: alice_id } = alice_step.replies[0].kind else {
        panic!("expected alice connected");
    };

    let sw = sim.run_list_as(Some(alice_id), Caller::empty(), &[b"switch-client", b"-r"]);
    assert_eq!(
        sim.engine().client_message(alice_id),
        Some(b"Client is read-only".as_slice())
    );
    assert_eq!(
        sw.replies[0].kind,
        ReplyKind::Error {
            message: b"client is read-only".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-t",
            "alice_c",
            "-p",
            "#{client_readonly}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()],
        }
    );

    let att = sim.run_list_as(
        Some(alice_id),
        Caller::empty(),
        &[b"attach-session", b"-r", b"-t", b"s0"],
    );
    assert_eq!(
        att.replies[0].kind,
        ReplyKind::Error {
            message: b"client is read-only".to_vec(),
        }
    );
    assert_eq!(
        sim.engine().client_message(alice_id),
        Some(b"Client is read-only".as_slice())
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-t",
            "alice_c",
            "-p",
            "#{client_readonly}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()],
        }
    );

    let root_step = sim.submit_input(Input::ClientConnected {
        name: b"root_c",
        tty: b"/dev/pts/3",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::Credentials {
            uid: 0,
            gid: Some(0),
            user: Some(b"root"),
        },
    });
    let ReplyKind::ClientConnected { client: root_id } = root_step.replies[0].kind else {
        panic!("expected root connected");
    };
    let _ = sim.run_list_as(Some(root_id), Caller::empty(), &[b"switch-client", b"-r"]);
    let _ = sim.run_list_as(Some(root_id), Caller::empty(), &[b"switch-client", b"-r"]);
    assert_eq!(
        sim.engine().client_message(root_id),
        Some(b"Client is read-only".as_slice())
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-t",
            "root_c",
            "-p",
            "#{client_readonly}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()],
        }
    );
}

#[test]
fn server_access_list_resolves_names_at_list_time_and_handles_errors() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_host_info(HostInfo {
        host: b"box".to_vec(),
        socket_path: b"/tmp/s".to_vec(),
        pid: Some(10),
        start_time_sec: Some(100),
        uid: Some(1000),
        user: b"owner".to_vec(),
    });
    sim.set_account(AccountKind::User, b"alice", 1001, b"alice");
    sim.set_account(AccountKind::Group, b"staff", 2000, b"staff");
    assert_eq!(
        sim.run_strs(&["server-access", "-ar", "alice"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["server-access", "-awg", "staff"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    sim.set_account_name_by_id(AccountKind::User, 1001, b"alice_renamed");
    sim.remove_account_name_by_id(AccountKind::Group, 2000);
    assert_eq!(
        sim.run_strs(&["server-access", "-l"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![
                b"owner (U,W)".to_vec(),
                b"alice_renamed (U,R)".to_vec(),
                b"unknown (G,W)".to_vec(),
            ],
        }
    );
    assert_eq!(
        sim.account_name_lookups(),
        &[vec![
            AccountIdQuery {
                kind: AccountKind::User,
                id: 1000,
            },
            AccountIdQuery {
                kind: AccountKind::User,
                id: 1001,
            },
            AccountIdQuery {
                kind: AccountKind::Group,
                id: 2000,
            },
        ]]
    );

    sim.fail_next_lookup_account_names(b"passwd busy");
    assert_eq!(
        sim.run_strs(&["server-access", "-l"]).reply.kind,
        ReplyKind::Error {
            message: b"passwd busy".to_vec(),
        }
    );

    sim.hold_account_name_lookups(true);
    let held_step = sim.run_list(&[b"server-access", b"-l"]);
    assert!(held_step.replies.is_empty());
    let req_id = sim.held_requests()[0].id;
    let bad_count = sim.complete_held(
        req_id,
        CompletionOutcome::AccountNamesResolved { names: &[None] },
    );
    assert_eq!(
        bad_count.replies[0].kind,
        ReplyKind::Error {
            message: b"account name count mismatch".to_vec(),
        }
    );

    let held_step2 = sim.run_list(&[b"server-access", b"-l"]);
    assert!(held_step2.replies.is_empty());
    let req_id2 = sim.held_requests()[0].id;
    let oversized = vec![b'a'; ACCOUNT_NAME_BYTES_MAX + 1];
    let bad_len = sim.complete_held(
        req_id2,
        CompletionOutcome::AccountNamesResolved {
            names: &[Some(oversized.as_slice()), None, None],
        },
    );
    assert_eq!(
        bad_len.replies[0].kind,
        ReplyKind::Error {
            message: format!("account name too long (max {ACCOUNT_NAME_BYTES_MAX} bytes)")
                .into_bytes(),
        }
    );
}

#[test]
fn server_access_delete_flushes_control_guard_before_exit_and_end_client() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_host_info(HostInfo {
        host: b"box".to_vec(),
        socket_path: b"/tmp/s".to_vec(),
        pid: Some(10),
        start_time_sec: Some(100),
        uid: Some(1000),
        user: b"owner".to_vec(),
    });
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    sim.set_account(AccountKind::User, b"alice", 1001, b"alice");
    let _ = sim.run_strs(&["server-access", "-aw", "alice"]);

    let alice_step = sim.submit_input(Input::ClientConnected {
        name: b"alice_ctrl",
        tty: b"",
        kind: ClientKind::Control,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::Credentials {
            uid: 1001,
            gid: None,
            user: Some(b"alice"),
        },
    });
    let ReplyKind::ClientConnected { client: alice_ctrl } = alice_step.replies[0].kind else {
        panic!("expected alice control connected");
    };
    let before_bytes = sim.client_bytes(alice_ctrl).len();
    let before_actions = sim.client_actions().len();
    let _ = sim.run_list_as(
        Some(alice_ctrl),
        Caller::empty(),
        &[b"server-access", b"-d", b"alice"],
    );
    let emitted: Vec<&[u8]> = sim.client_bytes(alice_ctrl)[before_bytes..]
        .iter()
        .map(|m| m.data.as_slice())
        .collect();
    let end_idx = emitted
        .iter()
        .position(|line| line.starts_with(b"%end "))
        .expect("expected %end guard");
    let exit_idx = emitted
        .iter()
        .position(|line| *line == b"%exit access not allowed")
        .expect("expected %exit access not allowed");
    assert!(
        end_idx < exit_idx,
        "expected %end before %exit: {emitted:?}"
    );
    assert_eq!(
        &sim.client_actions()[before_actions..],
        &[ClientAction::Ended {
            client: alice_ctrl,
            reason: ClientExitReason::MessageProvided,
            message: Some(b"access not allowed".to_vec()),
        }]
    );
}

#[test]
fn peer_unknown_refused_and_message_log_formats_key_and_peer_user() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_host_info(HostInfo {
        host: b"box".to_vec(),
        socket_path: b"/tmp/s".to_vec(),
        pid: Some(10),
        start_time_sec: Some(100),
        uid: Some(1000),
        user: b"owner".to_vec(),
    });
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    let _ = sim.run_strs(&["bind-key", "-n", "F4", "list-sessions"]);
    sim.set_account(AccountKind::User, b"alice", 1001, b"alice");
    sim.set_account(AccountKind::User, b"anon", 1002, b"anon");
    let _ = sim.run_strs(&["server-access", "-aw", "alice"]);
    let _ = sim.run_strs(&["server-access", "-aw", "anon"]);

    let unknown = sim.submit_input(Input::ClientConnected {
        name: b"u0",
        tty: b"/dev/pts/9",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::Unknown,
    });
    assert_eq!(
        unknown.replies[0].kind,
        ReplyKind::Error {
            message: b"access not allowed".to_vec(),
        }
    );

    let mut refused_out = Output::new();
    for (name, peer) in [
        (b"u_ctrl".as_slice(), ClientPeer::Unknown),
        (
            b"denied_ctrl".as_slice(),
            ClientPeer::Credentials {
                uid: 9999,
                gid: Some(9999),
                user: None,
            },
        ),
    ] {
        refused_out.clear();
        let now_ms = sim.now_ms();
        sim.engine_mut().submit(
            now_ms,
            Input::ClientConnected {
                name,
                tty: b"",
                kind: ClientKind::Control,
                session: Some(SessionId::new(0)),
                width: 80,
                height: 24,
                features: TerminalFeatures::UTF8,
                peer,
            },
            &mut refused_out,
        );
        assert_eq!(refused_out.replies().len(), 1);
        assert_eq!(refused_out.replies()[0].command, None);
        assert_eq!(
            refused_out.replies()[0].kind,
            ReplyKind::Error {
                message: b"access not allowed".to_vec(),
            }
        );
        assert!(refused_out.requests().is_empty());
    }

    let owner_c = connect_client(
        &mut sim,
        b"own0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let _ = sim.send_key(owner_c, parse_key(b"F4"));

    let alice_step = sim.submit_input(Input::ClientConnected {
        name: b"al0",
        tty: b"/dev/pts/2",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::Credentials {
            uid: 1001,
            gid: None,
            user: Some(b"alice"),
        },
    });
    let ReplyKind::ClientConnected { client: alice_id } = alice_step.replies[0].kind else {
        panic!("expected alice connected");
    };
    let key_step = sim.send_key(alice_id, parse_key(b"F4"));
    assert!(
        key_step
            .differences
            .contains(&Difference::new("clients.message-log-user-at-connect"))
    );
    let cmd_step = sim.run_list_as(Some(alice_id), Caller::empty(), &[b"list-sessions"]);
    assert!(
        cmd_step
            .differences
            .contains(&Difference::new("clients.message-log-user-at-connect"))
    );

    let anon_step = sim.submit_input(Input::ClientConnected {
        name: b"an0",
        tty: b"/dev/pts/3",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::Credentials {
            uid: 1002,
            gid: None,
            user: None,
        },
    });
    let ReplyKind::ClientConnected { client: anon_id } = anon_step.replies[0].kind else {
        panic!("expected anon connected");
    };
    let _ = sim.run_list_as(Some(anon_id), Caller::empty(), &[b"list-sessions"]);

    let ReplyKind::Ok { lines } = sim.run_strs(&["show-messages"]).reply.kind else {
        panic!("expected show-messages Ok");
    };
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with(b"own0 key F4: list-sessions"))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with(b"al0[alice] key F4: list-sessions"))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with(b"al0[alice] command: list-sessions"))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with(b"an0[unknown] command: list-sessions"))
    );
}

#[test]
fn show_messages_terminals_and_jobs_order_and_blank_line_cases() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    sim.set_terminals_report(Vec::new());
    sim.set_jobs_report(b"Job 0: sleep 1\n".to_vec());
    assert_eq!(
        sim.run_strs(&["show-messages", "-TJ"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"Job 0: sleep 1".to_vec()],
        }
    );

    sim.set_terminals_report(b"Terminal 0\n".to_vec());
    sim.set_jobs_report(Vec::new());
    assert_eq!(
        sim.run_strs(&["show-messages", "-TJ"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"Terminal 0".to_vec()],
        }
    );

    sim.set_terminals_report(b"Terminal 0\n".to_vec());
    sim.set_jobs_report(b"Job 0\n".to_vec());
    assert_eq!(
        sim.run_strs(&["show-messages", "-J", "-T"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"Terminal 0".to_vec(), Vec::new(), b"Job 0".to_vec()],
        }
    );
}

#[test]
fn detach_client_empty_exec_leaves_client_attached() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    let term = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let before = sim.client_actions().len();
    let step = sim.run_list_as(Some(term), Caller::empty(), &[b"detach-client", b"-E", b""]);
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(sim.client_actions()[before..].is_empty());
    assert!(sim.engine().state().client(term).is_some());
}

fn setup_waiting_control_engine() -> (Engine, ClientId, ClientId, u64) {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut out = Output::new();
    let mut now = 1_000u64;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"s0", b"cat"],
        },
        &mut out,
    );
    let start_id = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::StartPane { .. }).then_some(r.id))
        .unwrap();
    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: start_id,
            outcome: CompletionOutcome::Started { pid: 100 },
        },
        &mut out,
    );
    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::ClientConnected {
            name: b"c0",
            tty: b"",
            kind: ClientKind::Control,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    let ctrl = out
        .replies()
        .iter()
        .find_map(|r| match r.kind {
            ReplyKind::ClientConnected { client } => Some(client),
            _ => None,
        })
        .unwrap();
    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::ClientConnected {
            name: b"t0",
            tty: b"/dev/pts/1",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    let term = out
        .replies()
        .iter()
        .find_map(|r| match r.kind {
            ReplyKind::ClientConnected { client } => Some(client),
            _ => None,
        })
        .unwrap();
    (engine, ctrl, term, now + 10)
}

fn output_control_lines(out: &Output, client: ClientId) -> Vec<&[u8]> {
    out.requests()
        .iter()
        .filter_map(|r| match &r.kind {
            RequestKind::ClientBytes {
                client: c,
                kind: ClientBytesKind::Control,
                data,
            } if *c == client => Some(data.as_slice()),
            _ => None,
        })
        .collect()
}

#[test]
fn waiting_control_client_detached_by_other_client_flushes_exit_and_ignores_late_capture() {
    let (mut engine, ctrl, term, mut now) = setup_waiting_control_engine();
    let mut out = Output::new();

    engine.submit(
        now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"capture-pane", b"-p"],
        },
        &mut out,
    );
    let cap_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CapturePane { .. }).then_some(r.id))
        .expect("capture-pane waits on CapturePane");
    assert_eq!(
        output_control_lines(&out, ctrl),
        vec![b"%begin 1 2 0".as_slice()]
    );

    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"detach-client", b"-t", b"c0"],
        },
        &mut out,
    );
    let ctrl_lines = output_control_lines(&out, ctrl);
    assert_eq!(
        ctrl_lines,
        vec![b"%error 1 2 0".as_slice(), b"%exit".as_slice()]
    );
    let error_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%error 1 2 0"
            )
        })
        .expect("control client receives %error");
    let exit_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%exit"
            )
        })
        .expect("control client receives %exit");
    let detach_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::DetachClient {
                    client,
                    reason: ClientExitReason::Detached,
                    session: Some(session),
                } if *client == ctrl && session.as_slice() == b"s0"
            )
        })
        .expect("control client receives DetachClient");
    assert_eq!((exit_pos, detach_pos), (error_pos + 1, error_pos + 2));
    let detaches: Vec<_> = out
        .requests()
        .iter()
        .filter_map(|r| match &r.kind {
            RequestKind::DetachClient {
                client,
                reason,
                session,
            } => Some((*client, *reason, session.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        detaches,
        vec![(ctrl, ClientExitReason::Detached, Some(b"s0".to_vec()))]
    );
    assert!(engine.state().client(ctrl).is_none());

    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: cap_req,
            outcome: CompletionOutcome::PaneCaptured {
                result: PaneCaptureResult::Bytes(b"stale\n"),
            },
        },
        &mut out,
    );
    assert!(out.requests().is_empty());
    assert!(out.replies().is_empty());
    assert!(out.differences().is_empty());
    assert!(engine.state().client(ctrl).is_none());
    assert!(engine.state().client(term).is_some());
    assert!(engine.state().session_by_name(b"s0").is_some());
    engine.check_invariants().unwrap();
}

#[test]
fn waiting_control_client_ended_by_kill_server_flushes_exit_and_end_client() {
    let (mut engine, ctrl, term, mut now) = setup_waiting_control_engine();
    let mut out = Output::new();

    engine.submit(
        now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"capture-pane", b"-p"],
        },
        &mut out,
    );
    let cap_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CapturePane { .. }).then_some(r.id))
        .expect("capture-pane waits on CapturePane");
    assert_eq!(
        output_control_lines(&out, ctrl),
        vec![b"%begin 1 2 0".as_slice()]
    );

    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"kill-server"],
        },
        &mut out,
    );
    let ctrl_lines = output_control_lines(&out, ctrl);
    assert_eq!(
        ctrl_lines,
        vec![b"%error 1 2 0".as_slice(), b"%exit".as_slice()]
    );
    let error_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%error 1 2 0"
            )
        })
        .expect("control client receives %error");
    let exit_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%exit"
            )
        })
        .expect("control client receives %exit");
    let end_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::EndClient {
                    client,
                    reason: ClientExitReason::ServerExited,
                    message: None,
                } if *client == ctrl
            )
        })
        .expect("control client receives EndClient");
    assert_eq!((exit_pos, end_pos), (error_pos + 1, error_pos + 2));
    let ctrl_ends: Vec<_> = out
        .requests()
        .iter()
        .filter_map(|r| match &r.kind {
            RequestKind::EndClient {
                client,
                reason,
                message,
            } if *client == ctrl => Some((*client, *reason, message.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        ctrl_ends,
        vec![(ctrl, ClientExitReason::ServerExited, None)]
    );

    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: cap_req,
            outcome: CompletionOutcome::PaneCaptured {
                result: PaneCaptureResult::Bytes(b"late\n"),
            },
        },
        &mut out,
    );
    assert!(out.requests().is_empty());
    assert!(out.replies().is_empty());
    engine.check_invariants().unwrap();
}

#[test]
fn waiting_control_client_on_pane_facts_detached_flushes_exit_and_ignores_late_facts() {
    let (mut engine, ctrl, term, mut now) = setup_waiting_control_engine();
    let mut out = Output::new();

    engine.submit(
        now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"#{history_all_bytes}"],
        },
        &mut out,
    );
    let facts_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }).then_some(r.id))
        .expect("display-message waits on QueryPaneFacts");
    assert_eq!(
        output_control_lines(&out, ctrl),
        vec![b"%begin 1 2 0".as_slice()]
    );

    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"detach-client", b"-t", b"c0"],
        },
        &mut out,
    );
    assert_eq!(
        output_control_lines(&out, ctrl),
        vec![b"%error 1 2 0".as_slice(), b"%exit".as_slice()]
    );
    let error_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%error 1 2 0"
            )
        })
        .expect("control client receives %error");
    let exit_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%exit"
            )
        })
        .expect("control client receives %exit");
    let detach_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::DetachClient {
                    client,
                    reason: ClientExitReason::Detached,
                    session: Some(session),
                } if *client == ctrl && session.as_slice() == b"s0"
            )
        })
        .expect("control client receives DetachClient");
    assert_eq!((exit_pos, detach_pos), (error_pos + 1, error_pos + 2));
    let detaches: Vec<_> = out
        .requests()
        .iter()
        .filter_map(|r| match &r.kind {
            RequestKind::DetachClient {
                client,
                reason,
                session,
            } => Some((*client, *reason, session.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        detaches,
        vec![(ctrl, ClientExitReason::Detached, Some(b"s0".to_vec()))]
    );

    now += 10;
    out.clear();
    let answers = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(0),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"42"),
    }];
    engine.submit(
        now,
        Input::Completion {
            request: facts_req,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        &mut out,
    );
    assert!(out.requests().is_empty());
    assert!(out.replies().is_empty());
    engine.check_invariants().unwrap();
}

#[test]
fn control_client_self_detach_emits_end_then_exit_then_detach() {
    let (mut engine, ctrl, _term, now) = setup_waiting_control_engine();
    let mut out = Output::new();

    engine.submit(
        now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"detach-client"],
        },
        &mut out,
    );
    let begin_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.starts_with(b"%begin ")
            )
        })
        .expect("control client receives %begin");
    let end_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.starts_with(b"%end ")
            )
        })
        .expect("control client receives %end");
    let exit_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%exit"
            )
        })
        .expect("control client receives %exit");
    let detach_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::DetachClient {
                    client,
                    reason: ClientExitReason::Detached,
                    session: Some(session),
                } if *client == ctrl && session.as_slice() == b"s0"
            )
        })
        .expect("control client receives DetachClient");
    assert_eq!((begin_pos, end_pos, exit_pos, detach_pos), (0, 1, 2, 3));
    assert!(engine.state().client(ctrl).is_none());
    engine.check_invariants().unwrap();
}

#[test]
fn waiting_control_client_session_killed_by_other_client_emits_exit_before_end_client() {
    let (mut engine, ctrl, term, mut now) = setup_waiting_control_engine();
    let mut out = Output::new();

    engine.submit(
        now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"capture-pane", b"-p"],
        },
        &mut out,
    );
    let cap_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CapturePane { .. }).then_some(r.id))
        .expect("capture-pane waits on CapturePane");
    assert_eq!(
        output_control_lines(&out, ctrl),
        vec![b"%begin 1 2 0".as_slice()]
    );

    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"kill-session", b"-t", b"s0"],
        },
        &mut out,
    );
    assert_eq!(
        output_control_lines(&out, ctrl),
        vec![b"%error 1 2 0".as_slice(), b"%exit".as_slice()]
    );
    let error_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%error 1 2 0"
            )
        })
        .expect("control client receives %error");
    let exit_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%exit"
            )
        })
        .expect("control client receives %exit");
    let end_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::EndClient {
                    client,
                    reason: ClientExitReason::Exited,
                    message: Some(message),
                } if *client == ctrl && message.as_slice() == b"exited"
            )
        })
        .expect("control client receives EndClient");
    assert_eq!((exit_pos, end_pos), (error_pos + 1, error_pos + 2));
    assert!(engine.state().client(ctrl).is_none());
    assert!(engine.state().client(term).is_none());

    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: cap_req,
            outcome: CompletionOutcome::PaneCaptured {
                result: PaneCaptureResult::Bytes(b"late\n"),
            },
        },
        &mut out,
    );
    assert!(out.requests().is_empty());
    assert!(out.replies().is_empty());
    engine.check_invariants().unwrap();
}

#[test]
fn waiting_control_client_disconnected_by_host_gets_no_bytes() {
    let (mut engine, ctrl, _term, mut now) = setup_waiting_control_engine();
    let mut out = Output::new();
    engine.submit(
        now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"capture-pane", b"-p"],
        },
        &mut out,
    );
    assert!(
        out.requests()
            .iter()
            .any(|r| matches!(r.kind, RequestKind::CapturePane { .. }))
    );

    now += 10;
    out.clear();
    engine.submit(now, Input::ClientDisconnected { client: ctrl }, &mut out);
    assert_eq!(output_control_lines(&out, ctrl), Vec::<&[u8]>::new());
    assert!(out.requests().iter().all(|r| !matches!(
        r.kind,
        RequestKind::EndClient { .. } | RequestKind::DetachClient { .. }
    )));
    assert!(engine.state().client(ctrl).is_none());
    engine.check_invariants().unwrap();
}

#[test]
fn control_client_at_deferred_notification_limit_still_receives_exit_last() {
    let (mut engine, ctrl, term, mut now) = setup_waiting_control_engine();
    let mut out = Output::new();

    engine.submit(
        now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"capture-pane", b"-p"],
        },
        &mut out,
    );
    assert!(
        out.requests()
            .iter()
            .any(|r| matches!(r.kind, RequestKind::CapturePane { .. }))
    );
    assert_eq!(
        output_control_lines(&out, ctrl),
        vec![b"%begin 1 2 0".as_slice()]
    );

    let mut hit_limit = false;
    for idx in 0..1_025u32 {
        now += 1;
        out.clear();
        let name = format!("w{idx}");
        engine.submit(
            now,
            Input::Command {
                client: Some(term),
                caller: Caller::empty(),
                arguments: &[b"rename-window", b"-t", b"s0:0", name.as_bytes()],
            },
            &mut out,
        );
        if out
            .differences()
            .contains(&Difference::new("limit.clients.deferred-notifications"))
        {
            hit_limit = true;
        }
    }
    assert!(hit_limit);

    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"detach-client", b"-t", b"c0"],
        },
        &mut out,
    );
    assert!(
        !out.differences()
            .contains(&Difference::new("limit.clients.deferred-notifications"))
    );
    let ctrl_lines = output_control_lines(&out, ctrl);
    assert_eq!(ctrl_lines.len(), 1_026);
    assert_eq!(ctrl_lines[0], b"%error 1 2 0".as_slice());
    assert_eq!(ctrl_lines[1], b"%window-renamed @0 w0".as_slice());
    assert_eq!(ctrl_lines[1_024], b"%window-renamed @0 w1023".as_slice());
    assert_eq!(ctrl_lines[1_025], b"%exit".as_slice());
    let error_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%error 1 2 0"
            )
        })
        .expect("control client receives %error");
    let first_held_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%window-renamed @0 w0"
            )
        })
        .expect("control client receives first held line");
    let exit_pos = out
        .requests()
        .iter()
        .rposition(|r| {
            matches!(
                &r.kind,
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.as_slice() == b"%exit"
            )
        })
        .expect("control client receives %exit");
    let detach_pos = out
        .requests()
        .iter()
        .position(|r| {
            matches!(
                &r.kind,
                RequestKind::DetachClient {
                    client,
                    reason: ClientExitReason::Detached,
                    session: Some(session),
                } if *client == ctrl && session.as_slice() == b"s0"
            )
        })
        .expect("control client receives DetachClient");
    assert_eq!(
        (first_held_pos, exit_pos, detach_pos),
        (error_pos + 1, error_pos + 1_025, error_pos + 1_026)
    );
    engine.check_invariants().unwrap();
}

fn connect_raw_client(
    engine: &mut Engine,
    now: u64,
    name: &[u8],
    tty: &[u8],
    kind: ClientKind,
    session: Option<SessionId>,
) -> ClientId {
    let mut out = Output::new();
    engine.submit(
        now,
        Input::ClientConnected {
            name,
            tty,
            kind,
            session,
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    out.replies()
        .iter()
        .find_map(|r| match r.kind {
            ReplyKind::ClientConnected { client } => Some(client),
            _ => None,
        })
        .unwrap()
}

fn setup_many_waiting_control_clients(
    control_count: usize,
    held_notifications: u32,
) -> (Engine, Vec<ClientId>, ClientId, u64) {
    let mut engine = Engine::try_new(Limits {
        sessions: 16,
        windows: 32,
        links: 64,
        panes: 64,
        panes_per_window: 16,
        queue_depth: 128,
    })
    .unwrap();
    let mut out = Output::new();
    let mut now = 1_000u64;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"s0", b"cat"],
        },
        &mut out,
    );
    let start_id = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::StartPane { .. }).then_some(r.id))
        .unwrap();
    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: start_id,
            outcome: CompletionOutcome::Started { pid: 100 },
        },
        &mut out,
    );
    let mut controls = Vec::with_capacity(control_count);
    for idx in 0..control_count {
        now += 1;
        let name = format!("c{idx}");
        let client = connect_raw_client(
            &mut engine,
            now,
            name.as_bytes(),
            b"",
            ClientKind::Control,
            Some(SessionId::new(0)),
        );
        controls.push(client);
    }
    now += 1;
    let term = connect_raw_client(
        &mut engine,
        now,
        b"t0",
        b"/dev/pts/1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    arm_waiting_control_clients(&mut engine, &controls, term, &mut now, held_notifications);
    (engine, controls, term, now + 10)
}

fn arm_waiting_control_clients(
    engine: &mut Engine,
    controls: &[ClientId],
    term: ClientId,
    now: &mut u64,
    held_notifications: u32,
) {
    let mut out = Output::new();
    for &ctrl in controls {
        *now += 1;
        out.clear();
        engine.submit(
            *now,
            Input::Command {
                client: Some(ctrl),
                caller: Caller::empty(),
                arguments: &[b"capture-pane", b"-p"],
            },
            &mut out,
        );
        assert!(
            out.requests()
                .iter()
                .any(|r| matches!(r.kind, RequestKind::CapturePane { .. }))
        );
    }
    for idx in 0..held_notifications {
        *now += 1;
        out.clear();
        let name = format!("w{idx}");
        engine.submit(
            *now,
            Input::Command {
                client: Some(term),
                caller: Caller::empty(),
                arguments: &[b"rename-window", b"-t", b"s0:0", name.as_bytes()],
            },
            &mut out,
        );
        assert!(out.differences().is_empty());
    }
}

struct ControlExitPositions {
    error_positions: Vec<Option<usize>>,
    exit_positions: Vec<Option<usize>>,
    end_positions: Vec<Option<usize>>,
    held_counts: Vec<usize>,
    term_ends: usize,
}

fn collect_kill_server_control_positions(
    out: &Output,
    controls: &[ClientId],
    term: ClientId,
) -> ControlExitPositions {
    let mut result = ControlExitPositions {
        error_positions: vec![None; controls.len()],
        exit_positions: vec![None; controls.len()],
        end_positions: vec![None; controls.len()],
        held_counts: vec![0usize; controls.len()],
        term_ends: 0,
    };
    for (pos, req) in out.requests().iter().enumerate() {
        match &req.kind {
            RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data,
            } => {
                let idx = controls
                    .iter()
                    .position(|&c| c == *client)
                    .expect("control bytes belong to one of the 64 control clients");
                if data.starts_with(b"%error ") {
                    assert!(result.error_positions[idx].replace(pos).is_none());
                } else if data.as_slice() == b"%exit" {
                    assert!(result.exit_positions[idx].replace(pos).is_none());
                } else {
                    assert!(data.starts_with(b"%window-renamed "));
                    result.held_counts[idx] += 1;
                }
            }
            RequestKind::EndClient {
                client,
                reason: ClientExitReason::ServerExited,
                message: None,
            } => {
                if *client == term {
                    result.term_ends += 1;
                } else {
                    let idx = controls
                        .iter()
                        .position(|&c| c == *client)
                        .expect("EndClient belongs to one of the 64 control clients");
                    assert!(result.end_positions[idx].replace(pos).is_none());
                }
            }
            _ => {}
        }
    }
    result
}

#[test]
fn kill_server_with_64_waiting_control_clients_preserves_every_exit_and_end_client() {
    let (mut engine, controls, term, now) = setup_many_waiting_control_clients(64, 1_024);
    let mut out = Output::new();

    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"kill-server"],
        },
        &mut out,
    );

    assert_eq!(out.requests().len(), 65_729);
    assert_eq!(out.dropped_requests(), 2);
    assert_eq!(out.differences(), &[Difference::new("limit.engine.output")]);

    let found = collect_kill_server_control_positions(&out, &controls, term);
    assert_eq!(found.term_ends, 1);
    for idx in 0..controls.len() {
        let error_pos = found.error_positions[idx].expect("every control client gets %error");
        let exit_pos = found.exit_positions[idx].expect("every control client gets %exit");
        let end_pos = found.end_positions[idx].expect("every control client gets EndClient");
        let expected_held = if idx < 63 { 1_024 } else { 1_022 };
        assert_eq!(found.held_counts[idx], expected_held);
        assert_eq!(exit_pos, error_pos + expected_held + 1);
        assert_eq!(end_pos, exit_pos + 1);
    }
    assert_eq!(engine.state().client_count(), 0);
    engine.check_invariants().unwrap();
}

fn assert_detach_exec_tail(tail: &[multiplexer_engine::Request], client: ClientId) {
    assert_eq!(tail.len(), 4);
    assert_eq!(
        tail[0].kind,
        RequestKind::ExecClient {
            client,
            command: b"echo".to_vec(),
            shell: b"/bin/sh".to_vec(),
        }
    );
    assert!(matches!(
        &tail[1].kind,
        RequestKind::ClientBytes {
            client: c,
            kind: ClientBytesKind::Control,
            data,
        } if *c == client && data.starts_with(b"%error ")
    ));
    assert_eq!(
        tail[2].kind,
        RequestKind::ClientBytes {
            client,
            kind: ClientBytesKind::Control,
            data: b"%exit".to_vec(),
        }
    );
    assert_eq!(
        tail[3].kind,
        RequestKind::DetachClient {
            client,
            reason: ClientExitReason::Detached,
            session: Some(b"s0".to_vec()),
        }
    );
}

#[test]
fn detach_client_exec_past_output_limit_preserves_exec_error_exit_and_detach() {
    let (mut engine, controls, term, mut now) = setup_many_waiting_control_clients(65, 1_024);
    let mut out = Output::new();

    for idx in 0..64 {
        let name = format!("c{idx}");
        engine.submit(
            now,
            Input::Command {
                client: Some(term),
                caller: Caller::empty(),
                arguments: &[b"detach-client", b"-t", name.as_bytes()],
            },
            &mut out,
        );
        now += 1;
    }
    assert_eq!(out.requests().len(), 65_728);
    assert_eq!(out.dropped_requests(), 0);

    let last = controls[64];
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"detach-client", b"-t", b"c64", b"-E", b"echo"],
        },
        &mut out,
    );
    assert_eq!(out.requests().len(), 65_732);
    assert_eq!(out.dropped_requests(), 1_024);
    let mut expected_diffs = vec![Difference::new("limit.clients.deferred-notifications"); 2_080];
    expected_diffs.push(Difference::new("limit.engine.output"));
    assert_eq!(out.differences(), expected_diffs.as_slice());

    assert_detach_exec_tail(&out.requests()[65_728..], last);
    assert!(engine.state().client(last).is_none());
    engine.check_invariants().unwrap();
}

fn setup_control_watchers_with_exit_line_hook() -> (Engine, ClientId, u64) {
    let mut engine = Engine::try_new(Limits {
        sessions: 16,
        windows: 32,
        links: 64,
        panes: 64,
        panes_per_window: 16,
        queue_depth: 128,
    })
    .unwrap();
    let mut out = Output::new();
    let mut now = 1_000u64;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"s0", b"cat"],
        },
        &mut out,
    );
    let start_id = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::StartPane { .. }).then_some(r.id))
        .unwrap();
    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: start_id,
            outcome: CompletionOutcome::Started { pid: 100 },
        },
        &mut out,
    );
    let mut last_watcher = ClientId::new(0);
    for idx in 0..64usize {
        now += 1;
        let name = format!("w{idx}");
        last_watcher = connect_raw_client(
            &mut engine,
            now,
            name.as_bytes(),
            b"",
            ClientKind::Control,
            Some(SessionId::new(0)),
        );
    }
    now += 1;
    out.clear();
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[
                b"set-hook",
                b"-g",
                b"session-renamed",
                b"display-message -pl '%exit fake'",
            ],
        },
        &mut out,
    );
    (engine, last_watcher, now + 1)
}

fn submit_cli_cmd(engine: &mut Engine, now: u64, arguments: &[&[u8]], out: &mut Output) {
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments,
        },
        out,
    );
}

fn fill_control_output_renames(engine: &mut Engine, now: &mut u64, out: &mut Output, count: usize) {
    for idx in 0..count {
        *now += 1;
        let name = format!("r{idx}");
        submit_cli_cmd(
            engine,
            *now,
            &[b"rename-window", b"-t", b"s1:0", name.as_bytes()],
            out,
        );
    }
}

#[test]
fn control_output_starting_with_exit_prefix_drops_as_ordinary_at_output_limit() {
    let (mut engine, last_watcher, mut now) = setup_control_watchers_with_exit_line_hook();
    let mut probe = Output::new();
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"rename-session", b"-t", b"s0", b"s1"],
        &mut probe,
    );
    assert_eq!(probe.requests().len(), 65);
    assert_eq!(
        probe.requests()[64].kind,
        RequestKind::ClientBytes {
            client: last_watcher,
            kind: ClientBytesKind::Control,
            data: b"%exit fake".to_vec(),
        }
    );

    let mut out = Output::new();
    fill_control_output_renames(&mut engine, &mut now, &mut out, 1_023);
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX - 64
    );
    assert_eq!(out.dropped_requests(), 0);

    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"rename-session", b"-t", b"s1", b"s2"],
        &mut out,
    );
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX
    );
    assert_eq!(out.dropped_requests(), 1);
    assert_eq!(out.differences(), &[Difference::new("limit.engine.output")]);
    assert!(!out.requests().iter().any(|r| matches!(
        &r.kind,
        RequestKind::ClientBytes {
            client,
            kind: ClientBytesKind::Control,
            data,
        } if *client == last_watcher && data.as_slice() == b"%exit fake"
    )));

    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"rename-window", b"-t", b"s2:0", b"%exit x"],
        &mut out,
    );
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX
    );
    assert_eq!(out.dropped_requests(), 65);
    assert_eq!(out.differences(), &[Difference::new("limit.engine.output")]);
    engine.check_invariants().unwrap();
}

fn setup_control_clients_on_s0(count: usize) -> (Engine, Vec<ClientId>, u64) {
    let mut engine = Engine::try_new(Limits {
        sessions: 16,
        windows: 32,
        links: 64,
        panes: 64,
        panes_per_window: 16,
        queue_depth: 128,
    })
    .unwrap();
    let mut out = Output::new();
    let mut now = 1_000u64;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"new-session", b"-d", b"-s", b"s0", b"cat"],
        &mut out,
    );
    let start_id = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::StartPane { .. }).then_some(r.id))
        .unwrap();
    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: start_id,
            outcome: CompletionOutcome::Started { pid: 100 },
        },
        &mut out,
    );
    let mut controls = Vec::with_capacity(count);
    for idx in 0..count {
        now += 1;
        let name = format!("c{idx}");
        let cid = connect_raw_client(
            &mut engine,
            now,
            name.as_bytes(),
            b"",
            ClientKind::Control,
            Some(SessionId::new(0)),
        );
        controls.push(cid);
    }
    (engine, controls, now + 1)
}

fn fill_s0_renames(engine: &mut Engine, now: &mut u64, out: &mut Output, count: usize) {
    for idx in 0..count {
        *now += 1;
        let name = format!("w{idx}");
        submit_cli_cmd(
            engine,
            *now,
            &[b"rename-window", b"-t", b"s0:0", name.as_bytes()],
            out,
        );
    }
}

fn assert_control_guard_pair(
    requests: &[multiplexer_engine::Request],
    ctrl: ClientId,
    close_prefix: &[u8],
) {
    assert_eq!(requests.len(), 2);
    assert!(matches!(
        &requests[0].kind,
        RequestKind::ClientBytes {
            client,
            kind: ClientBytesKind::Control,
            data,
        } if *client == ctrl && data.starts_with(b"%begin ")
    ));
    assert!(matches!(
        &requests[1].kind,
        RequestKind::ClientBytes {
            client,
            kind: ClientBytesKind::Control,
            data,
        } if *client == ctrl && data.starts_with(close_prefix)
    ));
}

#[test]
fn detach_all_max_clients_with_exec_fits_in_client_end_and_guard_end_rooms() {
    let max_clients = multiplexer_state::CLIENTS_MAX as usize;
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(max_clients);
    let mut setup_out = Output::new();
    for &ctrl in &controls {
        now += 1;
        setup_out.clear();
        engine.submit(
            now,
            Input::Command {
                client: Some(ctrl),
                caller: Caller::empty(),
                arguments: &[b"capture-pane", b"-p"],
            },
            &mut setup_out,
        );
    }

    let mut out = Output::new();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"detach-client", b"-s", b"s0", b"-E", b"echo"],
        &mut out,
    );
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());

    let mut per_client_end = vec![0usize; max_clients];
    let mut guard_ends = 0usize;
    for req in out.requests() {
        match &req.kind {
            RequestKind::ExecClient { client, .. } | RequestKind::DetachClient { client, .. } => {
                let idx = controls.iter().position(|&c| c == *client).unwrap();
                per_client_end[idx] += 1;
            }
            RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data,
            } if data.as_slice() == b"%exit" => {
                let idx = controls.iter().position(|&c| c == *client).unwrap();
                per_client_end[idx] += 1;
            }
            RequestKind::ClientBytes {
                client: _,
                kind: ClientBytesKind::Control,
                data,
            } if data.starts_with(b"%error ") => {
                guard_ends += 1;
            }
            _ => {}
        }
    }
    assert_eq!(guard_ends, multiplexer_engine::OUTPUT_GUARD_END_RESERVE_MAX);
    assert!(
        per_client_end
            .iter()
            .all(|&count| count == multiplexer_engine::OUTPUT_CLIENT_END_REQUESTS_PER_CLIENT)
    );
    assert_eq!(
        per_client_end.iter().sum::<usize>(),
        multiplexer_engine::OUTPUT_CLIENT_END_RESERVE_MAX
    );
    assert_eq!(engine.state().client_count(), 0);
    engine.check_invariants().unwrap();
}

fn fill_ordinary_room_leaving_two_slots(
    engine: &mut Engine,
    controls: &[ClientId],
    now: &mut u64,
    out: &mut Output,
) {
    fill_s0_renames(engine, now, out, 1_023);
    let mut disconnect_out = Output::new();
    for &watcher in &controls[2..] {
        *now += 1;
        engine.submit(
            *now,
            Input::ClientDisconnected { client: watcher },
            &mut disconnect_out,
        );
    }
    fill_s0_renames(engine, now, out, 31);
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX - 2
    );
    assert_eq!(out.dropped_requests(), 0);
}

#[test]
fn capture_pane_at_ordinary_output_limit_errors_without_waiting() {
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(64);
    let ctrl = controls[0];
    let mut out = Output::new();
    fill_ordinary_room_leaving_two_slots(&mut engine, &controls, &mut now, &mut out);

    let replies_before = out.replies().len();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"capture-pane", b"-p"],
        },
        &mut out,
    );
    assert!(
        !out.requests()
            .iter()
            .any(|r| matches!(r.kind, RequestKind::CapturePane { .. }))
    );
    assert_control_guard_pair(
        &out.requests()[multiplexer_engine::OUTPUT_REQUESTS_MAX - 2..],
        ctrl,
        b"%error ",
    );
    assert_eq!(out.dropped_requests(), 1);
    assert_eq!(out.differences(), &[Difference::new("limit.engine.output")]);
    assert_eq!(
        out.replies()[replies_before..]
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![&ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        }]
    );
    engine.check_invariants().unwrap();

    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"ok"],
        },
        &mut out,
    );
    assert_control_guard_pair(out.requests(), ctrl, b"%end ");
    assert_eq!(
        out.replies().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![&ReplyKind::Ok {
            lines: vec![b"ok".to_vec()],
        }]
    );
    engine.check_invariants().unwrap();
}

#[test]
fn format_job_launch_at_ordinary_output_limit_errors_without_tracking_wait() {
    let (mut engine, _controls, mut now) = setup_control_clients_on_s0(64);
    let mut out = Output::new();
    fill_s0_renames(&mut engine, &mut now, &mut out, 1_024);
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX
    );
    assert_eq!(out.dropped_requests(), 0);

    let replies_before = out.replies().len();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"display-message", b"-p", b"#(echo hi)"],
        &mut out,
    );
    assert!(
        !out.requests()
            .iter()
            .any(|r| matches!(r.kind, RequestKind::RunJob { .. }))
    );
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX
    );
    assert_eq!(out.dropped_requests(), 1);
    assert_eq!(out.differences(), &[Difference::new("limit.engine.output")]);
    assert_eq!(
        out.replies()[replies_before..]
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![
            &ReplyKind::Ok {
                lines: vec![Vec::new()],
            },
            &ReplyKind::Error {
                message: b"output request limit reached".to_vec(),
            },
        ]
    );
    engine.check_invariants().unwrap();

    out.clear();
    now += 2_000;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"display-message", b"-p", b"#(echo hi)"],
        &mut out,
    );
    assert!(out.requests().iter().any(|r| matches!(
        &r.kind,
        RequestKind::RunJob {
            command,
            output_mode: JobOutputMode::Stream,
            ..
        } if command.as_slice() == b"echo hi"
    )));
    assert_eq!(
        out.replies().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![&ReplyKind::Ok {
            lines: vec![b"<'echo hi' didn't start>".to_vec()],
        }]
    );
    engine.check_invariants().unwrap();
}

fn fill_ordinary_room_leaving_one_slot(
    engine: &mut Engine,
    controls: &[ClientId],
    now: &mut u64,
    out: &mut Output,
) {
    fill_s0_renames(engine, now, out, 1_023);
    let mut disconnect_out = Output::new();
    for &watcher in &controls[1..] {
        *now += 1;
        engine.submit(
            *now,
            Input::ClientDisconnected { client: watcher },
            &mut disconnect_out,
        );
    }
    fill_s0_renames(engine, now, out, 63);
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX - 1
    );
    assert_eq!(out.dropped_requests(), 0);
}

#[test]
fn split_window_refused_when_ordinary_room_lacks_one_slot() {
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(64);
    assert_eq!(
        engine.state().window(WindowId::new(0)).unwrap().pane_count,
        1
    );
    let mut out = Output::new();
    fill_ordinary_room_leaving_one_slot(&mut engine, &controls, &mut now, &mut out);

    let replies_before = out.replies().len();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"split-window", b"-t", b"s0:0", b"cat"],
        &mut out,
    );
    assert_eq!(
        out.replies()[replies_before..]
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![&ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        }]
    );
    assert_eq!(
        engine.state().window(WindowId::new(0)).unwrap().pane_count,
        1
    );
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX - 1
    );
    assert!(!out.requests().iter().any(|r| matches!(
        r.kind,
        RequestKind::StartPane { .. } | RequestKind::ResizePane { .. }
    )));
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
    engine.check_invariants().unwrap();
}

#[test]
fn kill_pane_refused_when_ordinary_room_lacks_one_slot() {
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(64);
    let win0 = WindowId::new(0);
    let mut setup_out = Output::new();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"split-window", b"-t", b"s0:0", b"cat"],
        &mut setup_out,
    );
    let (start_req, second_pane) = setup_out
        .requests()
        .iter()
        .find_map(|r| match r.kind {
            RequestKind::StartPane { pane, .. } => Some((r.id, pane)),
            _ => None,
        })
        .unwrap();
    setup_out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Completion {
            request: start_req,
            outcome: CompletionOutcome::Started { pid: 2002 },
        },
        &mut setup_out,
    );
    assert_eq!(engine.state().window(win0).unwrap().pane_count, 2);

    let mut out = Output::new();
    fill_ordinary_room_leaving_one_slot(&mut engine, &controls, &mut now, &mut out);

    let target = format!("%{}", second_pane.raw());
    let replies_before = out.replies().len();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"kill-pane", b"-t", target.as_bytes()],
        &mut out,
    );
    assert_eq!(
        out.replies()[replies_before..]
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![&ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        }]
    );
    assert_eq!(engine.state().window(win0).unwrap().pane_count, 2);
    assert!(engine.state().pane(second_pane).is_some());
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX - 1
    );
    assert!(!out.requests().iter().any(|r| matches!(
        r.kind,
        RequestKind::ClosePane { .. } | RequestKind::ResizePane { .. }
    )));
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
    engine.check_invariants().unwrap();
}

fn spawn_and_start_pane(engine: &mut Engine, now: &mut u64, pid: u32, args: &[&[u8]]) -> PaneId {
    let mut out = Output::new();
    *now += 1;
    submit_cli_cmd(engine, *now, args, &mut out);
    let (req_id, pane) = out
        .requests()
        .iter()
        .find_map(|r| match r.kind {
            RequestKind::StartPane { pane, .. } => Some((r.id, pane)),
            _ => None,
        })
        .unwrap();
    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Started { pid },
        },
        &mut out,
    );
    pane
}

fn setup_zoomed_destination_target() -> (Engine, Vec<ClientId>, WindowId, PaneId, PaneId, u64) {
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(64);
    let _ = spawn_and_start_pane(
        &mut engine,
        &mut now,
        200,
        &[b"new-session", b"-d", b"-s", b"s1", b"cat"],
    );
    let win1_pane0 = spawn_and_start_pane(
        &mut engine,
        &mut now,
        201,
        &[b"new-window", b"-d", b"-t", b"s1:1", b"cat"],
    );
    let win1_pane1 = spawn_and_start_pane(
        &mut engine,
        &mut now,
        202,
        &[b"split-window", b"-t", b"s1:1", b"cat"],
    );
    let win1_id = engine.state().pane(win1_pane1).unwrap().window;
    let mut out = Output::new();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"resize-pane", b"-Z", b"-t", b"s1:1"],
        &mut out,
    );
    assert_eq!(engine.state().window_zoomed_pane(win1_id), Some(win1_pane1));
    assert_eq!(
        engine
            .state()
            .session(SessionId::new(1))
            .unwrap()
            .current_window_index,
        0
    );
    (engine, controls, win1_id, win1_pane0, win1_pane1, now + 1)
}

fn assert_destination_unchanged(
    engine: &Engine,
    win1_id: WindowId,
    active_pane: PaneId,
    client: ClientId,
    expected_session: Option<SessionId>,
) {
    assert_eq!(
        engine.state().window(win1_id).unwrap().active_pane,
        active_pane
    );
    assert_eq!(
        engine.state().window_zoomed_pane(win1_id),
        Some(active_pane)
    );
    assert_eq!(
        engine
            .state()
            .session(SessionId::new(1))
            .unwrap()
            .current_window_index,
        0
    );
    assert_eq!(
        engine.state().client(client).unwrap().session,
        expected_session
    );
}

fn assert_output_limit_error(out: &Output, replies_before: usize) {
    assert_eq!(
        out.replies()[replies_before..]
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![&ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        }]
    );
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
}

#[test]
fn select_destination_refused_before_changing_state_when_ordinary_room_lacks_pane_count() {
    let (mut engine, controls, win1_id, win1_pane0, win1_pane1, mut now) =
        setup_zoomed_destination_target();
    let term = connect_raw_client(
        &mut engine,
        now,
        b"term0",
        b"/dev/pts/1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    now += 1;
    let term2 = connect_raw_client(
        &mut engine,
        now,
        b"term1",
        b"/dev/pts/2",
        ClientKind::Terminal,
        None,
    );
    let target_arg = format!("s1:1.%{}", win1_pane0.raw());
    let mut out = Output::new();
    fill_ordinary_room_leaving_one_slot(&mut engine, &controls, &mut now, &mut out);

    let replies_before = out.replies().len();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[
            b"switch-client",
            b"-c",
            b"term0",
            b"-r",
            b"-t",
            target_arg.as_bytes(),
        ],
        &mut out,
    );
    assert_output_limit_error(&out, replies_before);
    assert_destination_unchanged(&engine, win1_id, win1_pane1, term, Some(SessionId::new(0)));
    assert!(
        !engine
            .client_details(term)
            .unwrap()
            .flags
            .contains(multiplexer_engine::ClientFlags::READONLY)
    );

    let replies_before = out.replies().len();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(term2),
            caller: Caller::empty(),
            arguments: &[b"attach-session", b"-t", target_arg.as_bytes()],
        },
        &mut out,
    );
    assert_output_limit_error(&out, replies_before);
    assert_destination_unchanged(&engine, win1_id, win1_pane1, term2, None);
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX - 1
    );

    out.clear();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[
            b"switch-client",
            b"-c",
            b"term0",
            b"-r",
            b"-t",
            target_arg.as_bytes(),
        ],
        &mut out,
    );
    assert_eq!(
        engine.state().window(win1_id).unwrap().active_pane,
        win1_pane0
    );
    assert_eq!(engine.state().window_zoomed_pane(win1_id), None);
    assert_eq!(
        engine
            .state()
            .session(SessionId::new(1))
            .unwrap()
            .current_window_index,
        1
    );
    assert_eq!(
        engine.state().client(term).unwrap().session,
        Some(SessionId::new(1))
    );
    assert!(
        engine
            .client_details(term)
            .unwrap()
            .flags
            .contains(multiplexer_engine::ClientFlags::READONLY)
    );
    assert_eq!(
        out.requests()
            .iter()
            .filter_map(|r| match r.kind {
                RequestKind::ResizePane { pane, .. } => Some(pane),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec![win1_pane1]
    );
    engine.check_invariants().unwrap();
}

fn disconnect_clients_into_scratch(engine: &mut Engine, clients: &[ClientId], now: &mut u64) {
    let mut scratch = Output::new();
    for &cid in clients {
        *now += 1;
        scratch.clear();
        engine.submit(
            *now,
            Input::ClientDisconnected { client: cid },
            &mut scratch,
        );
    }
}

fn open_popup_for_client(engine: &mut Engine, client: ClientId, now: &mut u64) {
    let mut out = Output::new();
    *now += 1;
    engine.submit(
        *now,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[b"display-popup", b"-E", b"echo hi"],
        },
        &mut out,
    );
    if let Some(check_id) = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CheckExecutable { .. }).then_some(r.id))
    {
        out.clear();
        *now += 1;
        engine.submit(
            *now,
            Input::Completion {
                request: check_id,
                outcome: CompletionOutcome::ExecutableChecked {
                    executable: multiplexer_engine::ExecutableCheck::Executable,
                },
            },
            &mut out,
        );
    }
    let open_id = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::OpenPopup { .. }).then_some(r.id))
        .unwrap();
    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: open_id,
            outcome: CompletionOutcome::PopupOpened,
        },
        &mut out,
    );
}

#[test]
fn new_session_attach_detach_checks_client_end_and_ordinary_popup_rooms() {
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(64);
    let _ = spawn_and_start_pane(
        &mut engine,
        &mut now,
        300,
        &[b"new-session", b"-d", b"-s", b"s1", b"cat"],
    );
    let victim = connect_raw_client(
        &mut engine,
        now,
        b"victim",
        b"/dev/pts/1",
        ClientKind::Terminal,
        Some(SessionId::new(1)),
    );
    now += 1;
    let caller = connect_raw_client(
        &mut engine,
        now,
        b"caller",
        b"/dev/pts/2",
        ClientKind::Terminal,
        None,
    );
    let mut out = Output::new();
    fill_s0_renames(&mut engine, &mut now, &mut out, 1_024);
    disconnect_clients_into_scratch(&mut engine, &controls, &mut now);

    let replies_before = out.replies().len();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(caller),
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-A", b"-D", b"-s", b"s1"],
        },
        &mut out,
    );
    assert_eq!(
        out.replies()[replies_before..]
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![&ReplyKind::Ok { lines: Vec::new() }]
    );
    assert!(engine.state().client(victim).is_none());
    assert_eq!(
        engine.state().client(caller).unwrap().session,
        Some(SessionId::new(1))
    );
    assert_eq!(
        out.requests()[multiplexer_engine::OUTPUT_REQUESTS_MAX..]
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![&RequestKind::DetachClient {
            client: victim,
            reason: ClientExitReason::Detached,
            session: Some(b"s1".to_vec()),
        }]
    );
    assert_eq!(out.dropped_requests(), 0);
    engine.check_invariants().unwrap();
}

#[test]
fn new_session_attach_detach_refuses_when_victim_popup_lacks_ordinary_room() {
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(64);
    let _ = spawn_and_start_pane(
        &mut engine,
        &mut now,
        350,
        &[b"new-session", b"-d", b"-s", b"s1", b"cat"],
    );
    let victim = connect_raw_client(
        &mut engine,
        now,
        b"victim",
        b"/dev/pts/1",
        ClientKind::Terminal,
        Some(SessionId::new(1)),
    );
    open_popup_for_client(&mut engine, victim, &mut now);
    now += 1;
    let caller = connect_raw_client(
        &mut engine,
        now,
        b"caller",
        b"/dev/pts/2",
        ClientKind::Terminal,
        None,
    );
    let mut out = Output::new();
    fill_s0_renames(&mut engine, &mut now, &mut out, 1_024);
    disconnect_clients_into_scratch(&mut engine, &controls, &mut now);

    let replies_before = out.replies().len();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(caller),
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-A", b"-D", b"-s", b"s1"],
        },
        &mut out,
    );
    assert_output_limit_error(&out, replies_before);
    assert_eq!(
        engine.state().client(victim).unwrap().session,
        Some(SessionId::new(1))
    );
    assert_eq!(engine.state().client(caller).unwrap().session, None);
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX
    );
    engine.check_invariants().unwrap();
}

#[test]
fn new_session_attach_detach_refuses_when_client_end_room_is_full() {
    let max_clients = multiplexer_state::CLIENTS_MAX as usize;
    let (mut engine, _controls, mut now) = setup_control_clients_on_s0(max_clients);
    let _ = spawn_and_start_pane(
        &mut engine,
        &mut now,
        400,
        &[b"new-session", b"-d", b"-s", b"s1", b"cat"],
    );
    let mut out = Output::new();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"detach-client", b"-s", b"s0", b"-E", b"echo"],
        &mut out,
    );
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_CLIENT_END_RESERVE_MAX
    );

    now += 1;
    let victim = connect_raw_client(
        &mut engine,
        now,
        b"victim",
        b"/dev/pts/1",
        ClientKind::Terminal,
        Some(SessionId::new(1)),
    );
    now += 1;
    let caller = connect_raw_client(
        &mut engine,
        now,
        b"caller",
        b"/dev/pts/2",
        ClientKind::Terminal,
        None,
    );
    let replies_before = out.replies().len();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(caller),
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-A", b"-D", b"-s", b"s1"],
        },
        &mut out,
    );
    assert_output_limit_error(&out, replies_before);
    assert_eq!(
        engine.state().client(victim).unwrap().session,
        Some(SessionId::new(1))
    );
    assert_eq!(engine.state().client(caller).unwrap().session, None);
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_CLIENT_END_RESERVE_MAX
    );
    engine.check_invariants().unwrap();
}

#[test]
fn all_max_clients_close_open_control_guards_in_one_call_without_drops() {
    let max_clients = multiplexer_state::CLIENTS_MAX as usize;
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(max_clients);
    let mut expected_errors = Vec::with_capacity(max_clients);
    let mut setup_out = Output::new();
    for &ctrl in &controls {
        now += 1;
        setup_out.clear();
        engine.submit(
            now,
            Input::Command {
                client: Some(ctrl),
                caller: Caller::empty(),
                arguments: &[b"capture-pane", b"-p"],
            },
            &mut setup_out,
        );
        let begin = setup_out
            .requests()
            .iter()
            .find_map(|r| match &r.kind {
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } if *client == ctrl && data.starts_with(b"%begin ") => Some(data.as_slice()),
                _ => None,
            })
            .unwrap();
        let mut expected = b"%error ".to_vec();
        expected.extend_from_slice(&begin[b"%begin ".len()..]);
        expected_errors.push((ctrl, expected));
    }

    let mut out = Output::new();
    now += 1;
    submit_cli_cmd(&mut engine, now, &[b"kill-server"], &mut out);
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());

    let mut actual_errors: Vec<(ClientId, Vec<u8>)> = out
        .requests()
        .iter()
        .filter_map(|r| match &r.kind {
            RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data,
            } if data.starts_with(b"%error ") => Some((*client, data.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        actual_errors.len(),
        multiplexer_engine::OUTPUT_GUARD_END_RESERVE_MAX
    );
    actual_errors.sort_by_key(|(cid, _)| *cid);
    expected_errors.sort_by_key(|(cid, _)| *cid);
    assert_eq!(actual_errors, expected_errors);
    assert_eq!(engine.state().client_count(), 0);
    engine.check_invariants().unwrap();
}

fn setup_destroy_unattached_attach_scenario() -> (
    Engine,
    Vec<ClientId>,
    ClientId,
    SessionId,
    SessionId,
    PaneId,
    PaneId,
    u64,
) {
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(64);
    let s1_pane0 = spawn_and_start_pane(
        &mut engine,
        &mut now,
        500,
        &[b"new-session", b"-d", b"-s", b"s1", b"cat"],
    );
    let s1_pane1 = spawn_and_start_pane(
        &mut engine,
        &mut now,
        501,
        &[b"split-window", b"-t", b"s1:0", b"cat"],
    );
    let _ = spawn_and_start_pane(
        &mut engine,
        &mut now,
        502,
        &[b"new-session", b"-d", b"-s", b"s2", b"cat"],
    );
    let s1 = engine.state().session_by_name(b"s1").unwrap();
    let s2 = engine.state().session_by_name(b"s2").unwrap();
    now += 1;
    let caller = connect_raw_client(
        &mut engine,
        now,
        b"caller",
        b"/dev/pts/1",
        ClientKind::Terminal,
        Some(s1),
    );
    let mut setup_out = Output::new();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"set-option", b"-t", b"s1", b"destroy-unattached", b"on"],
        &mut setup_out,
    );
    (engine, controls, caller, s1, s2, s1_pane0, s1_pane1, now)
}

#[test]
fn new_session_attach_refuses_destroy_unattached_when_ordinary_room_short() {
    let (mut engine, controls, caller, s1, s2, s1_pane0, s1_pane1, mut now) =
        setup_destroy_unattached_attach_scenario();
    let mut out = Output::new();
    fill_ordinary_room_leaving_one_slot(&mut engine, &controls, &mut now, &mut out);
    disconnect_clients_into_scratch(&mut engine, &controls[..1], &mut now);

    let replies_before = out.replies().len();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(caller),
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-A", b"-s", b"s2"],
        },
        &mut out,
    );
    assert_output_limit_error(&out, replies_before);
    assert_eq!(engine.state().session_by_name(b"s1"), Some(s1));
    assert!(engine.state().pane(s1_pane0).is_some() && engine.state().pane(s1_pane1).is_some());
    assert_eq!(engine.state().client(caller).unwrap().session, Some(s1));
    assert_eq!(
        out.requests()[multiplexer_engine::OUTPUT_REQUESTS_MAX - 1..]
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![&RequestKind::ClientMessage {
            client: caller,
            message: b"Output request limit reached".to_vec(),
            delay_ms: 750,
            ignore_keys: false,
            ignore_styles: true,
        }]
    );

    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(caller),
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-A", b"-s", b"s2"],
        },
        &mut out,
    );
    assert_eq!(
        out.replies().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![&ReplyKind::Ok { lines: Vec::new() }]
    );
    assert_eq!(engine.state().session_by_name(b"s1"), None);
    assert!(engine.state().pane(s1_pane0).is_none() && engine.state().pane(s1_pane1).is_none());
    assert_eq!(engine.state().client(caller).unwrap().session, Some(s2));
    assert_eq!(
        out.requests()
            .iter()
            .filter_map(|r| match r.kind {
                RequestKind::ClosePane { pane } => Some(pane),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec![s1_pane0, s1_pane1]
    );
    assert_eq!(out.dropped_requests(), 0);
    engine.check_invariants().unwrap();
}

fn fill_ordinary_room_leaving_three_slots(
    engine: &mut Engine,
    controls: &[ClientId],
    now: &mut u64,
    out: &mut Output,
) {
    fill_s0_renames(engine, now, out, 1_023);
    disconnect_clients_into_scratch(engine, &controls[1..], now);
    fill_s0_renames(engine, now, out, 61);
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX - 3
    );
    assert_eq!(out.dropped_requests(), 0);
}

fn assert_zoomed_split_refused(
    engine: &mut Engine,
    now: &mut u64,
    out: &mut Output,
    win0: WindowId,
    pane1: PaneId,
    expected_reqs: usize,
) {
    let replies_before = out.replies().len();
    *now += 1;
    submit_cli_cmd(
        engine,
        *now,
        &[b"split-window", b"-t", b"s0:0", b"cat"],
        out,
    );
    assert_output_limit_error(out, replies_before);
    assert_eq!(engine.state().window_zoomed_pane(win0), Some(pane1));
    assert_eq!(engine.state().window(win0).unwrap().pane_count, 2);
    assert_eq!(out.requests().len(), expected_reqs);
}

#[test]
fn split_window_zoomed_with_no_room_keeps_zoom_and_emits_nothing() {
    let (mut engine, controls, mut now) = setup_control_clients_on_s0(64);
    let win0 = WindowId::new(0);
    let pane1 = spawn_and_start_pane(
        &mut engine,
        &mut now,
        600,
        &[b"split-window", b"-t", b"s0:0", b"cat"],
    );
    let mut setup_out = Output::new();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"resize-pane", b"-Z", b"-t", b"s0:0"],
        &mut setup_out,
    );
    assert_eq!(engine.state().window_zoomed_pane(win0), Some(pane1));

    let mut full_out = Output::new();
    fill_s0_renames(&mut engine, &mut now, &mut full_out, 1_024);
    assert_zoomed_split_refused(
        &mut engine,
        &mut now,
        &mut full_out,
        win0,
        pane1,
        multiplexer_engine::OUTPUT_REQUESTS_MAX,
    );

    let mut bound_out = Output::new();
    fill_ordinary_room_leaving_three_slots(&mut engine, &controls, &mut now, &mut bound_out);
    assert_zoomed_split_refused(
        &mut engine,
        &mut now,
        &mut bound_out,
        win0,
        pane1,
        multiplexer_engine::OUTPUT_REQUESTS_MAX - 3,
    );

    bound_out.clear();
    now += 1;
    submit_cli_cmd(
        &mut engine,
        now,
        &[b"split-window", b"-t", b"s0:0", b"cat"],
        &mut bound_out,
    );
    assert_eq!(engine.state().window_zoomed_pane(win0), None);
    assert!(
        bound_out
            .requests()
            .iter()
            .any(|r| matches!(r.kind, RequestKind::StartPane { .. }))
    );
    assert_eq!(bound_out.dropped_requests(), 0);
    engine.check_invariants().unwrap();
}

#[test]
fn new_session_that_attaches_to_an_existing_session_puts_the_client_in_its_root_table() {
    let (mut sim, observer, leaver) = two_sessions_with_control_clients();
    for name in ["observer", "leaver"] {
        sim.run_strs(&["switch-client", "-c", name, "-T", "prefix"]);
    }
    let listing = [
        "list-clients",
        "-F",
        "#{client_name}:#{client_session}:#{client_key_table}:#{client_prefix}",
    ];
    assert_eq!(
        sim.run_strs(&listing).reply.kind,
        ReplyKind::Ok {
            lines: vec![
                b"observer:main:prefix:1".to_vec(),
                b"leaver:other:prefix:1".to_vec(),
            ]
        }
    );
    sim.run_text_as(Some(observer), Caller::empty(), b"new-session -A -s other");
    sim.run_text_as(Some(leaver), Caller::empty(), b"new-session -d -A -t main");
    assert_eq!(
        sim.run_strs(&listing).reply.kind,
        ReplyKind::Ok {
            lines: vec![
                b"observer:other:root:0".to_vec(),
                b"leaver:main:root:0".to_vec(),
            ]
        }
    );
}

#[test]
fn new_session_from_an_attached_control_client_takes_its_window_size_from_that_client() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-ds", "main", "cat", "-"]);
    let owner = connect_client(
        &mut sim,
        b"owner",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    sim.run_text_as(Some(owner), Caller::empty(), b"refresh-client -C 90x28");
    let latest = sim.run_text_as(
        Some(owner),
        Caller::empty(),
        b"new-session -s latest -x 83 -y 27 -P -F '#{client_session}|#{window_width}x#{window_height}' cat",
    );
    assert_eq!(
        latest.replies.last().map(|reply| reply.kind.clone()),
        Some(ReplyKind::Ok {
            lines: vec![b"latest|90x28".to_vec()]
        })
    );
    sim.run_text_as(
        Some(owner),
        Caller::empty(),
        b"set-window-option -g window-size smallest",
    );
    let smallest = sim.run_text_as(
        Some(owner),
        Caller::empty(),
        b"new-session -s smallest -x 83 -y 27 -P -F '#{client_session}|#{window_width}x#{window_height}' cat",
    );
    assert_eq!(
        smallest.replies.last().map(|reply| reply.kind.clone()),
        Some(ReplyKind::Ok {
            lines: vec![b"smallest|83x27".to_vec()]
        })
    );
    assert_eq!(
        text_lines(guard_kinds(control_lines(&smallest, owner))),
        vec![
            "%begin",
            "%end",
            "%unlinked-window-add @2",
            "%sessions-changed",
            "%session-changed $2 smallest",
            "%layout-change @2 c29f,90x28,0,0,2 c29f,90x28,0,0,2 *",
        ]
    );
}

#[test]
fn new_window_leaves_other_windows_at_their_size_until_a_command_line_client_exits() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["set-option", "-g", "window-size", "smallest"]);
    sim.run_strs(&["set-option", "-gw", "aggressive-resize", "on"]);
    sim.run_strs(&[
        "new-session",
        "-ds",
        "dev1",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
        "-",
    ]);
    sim.run_strs(&["new-session", "-ds", "dev", "-t", "dev1"]);
    let sizes = [
        ("small", 0, "70x22"),
        ("large", 0, "120x36"),
        ("grouped", 1, "90x28"),
    ];
    let mut clients = Vec::new();
    for (name, session, size) in sizes {
        let client = connect_client(
            &mut sim,
            name.as_bytes(),
            ClientKind::Control,
            Some(SessionId::new(session)),
            80,
            24,
        );
        let resize = format!("refresh-client -C {size}");
        sim.run_text_as(Some(client), Caller::empty(), resize.as_bytes());
        clients.push(client);
    }
    let small = clients[0];
    let created = sim.run_text_as(Some(small), Caller::empty(), b"new-window -t dev1:10 cat -");
    assert_eq!(
        text_lines(guard_kinds(control_lines(&created, small))),
        vec![
            "%begin",
            "%end",
            "%session-window-changed $0 @2",
            "%window-add @2",
            "%window-add @0",
            "%window-add @2",
        ]
    );
    let listing: &[u8] =
        b"list-windows -a -F '#{session_name}:#{window_index} #{window_width}x#{window_height}'";
    let first = sim.run_text_as(None, Caller::empty(), listing);
    assert_eq!(
        first.replies.last().map(|reply| reply.kind.clone()),
        Some(ReplyKind::Ok {
            lines: vec![
                b"dev:0 70x22".to_vec(),
                b"dev:10 70x22".to_vec(),
                b"dev1:0 70x22".to_vec(),
                b"dev1:10 70x22".to_vec(),
            ]
        })
    );
    assert_eq!(
        text_lines(control_lines(&first, small)),
        vec!["%layout-change @0 c29d,90x28,0,0,0 c29d,90x28,0,0,0 -"]
    );
    let second = sim.run_text_as(None, Caller::empty(), listing);
    assert_eq!(
        second.replies.last().map(|reply| reply.kind.clone()),
        Some(ReplyKind::Ok {
            lines: vec![
                b"dev:0 90x28".to_vec(),
                b"dev:10 70x22".to_vec(),
                b"dev1:0 90x28".to_vec(),
                b"dev1:10 70x22".to_vec(),
            ]
        })
    );
}

#[test]
fn automatic_rename_follows_the_active_pane_no_sooner_than_half_a_second_after_the_last_check() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&[
        "new-session",
        "-ds",
        "main",
        "-n",
        "log",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
        "-",
    ]);
    let watcher = connect_client(
        &mut sim,
        b"watcher",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let checked_ms = sim.now_ms();
    let pushed = sim.run_text_as(
        Some(watcher),
        Caller::empty(),
        b"set-option -w -t @0 automatic-rename-format 'named-#{pane_id}' ; set-option -w -t @0 automatic-rename on ; display-message -p -t @0 '#{window_name}'",
    );
    assert_eq!(
        text_lines(guard_kinds(control_lines(&pushed, watcher))),
        vec![
            "%begin",
            "%end",
            "%begin",
            "%end",
            "%begin",
            "%end",
            "%window-renamed @0 named-%0",
        ]
    );
    sim.advance_ms(95);
    let split = sim.run_text_as(Some(watcher), Caller::empty(), b"split-window -t @0 cat -");
    assert_eq!(
        text_lines(guard_kinds(control_lines(&split, watcher))),
        vec![
            "%begin",
            "%end",
            "%window-pane-changed @0 %1",
            "%layout-change @0 c195,80x24,0,0[80x12,0,0,0,80x11,0,13,1] c195,80x24,0,0[80x12,0,0,0,80x11,0,13,1] *",
        ]
    );
    assert_eq!(sim.engine().deadline(), Some(checked_ms + 500));
    sim.advance_ms(checked_ms + 499 - sim.now_ms());
    let early = sim.submit_input(Input::Deadline);
    assert_eq!(sim.now_ms(), checked_ms + 500);
    assert_eq!(
        text_lines(control_lines(&early, watcher)),
        Vec::<String>::new()
    );
    let due = sim.submit_input(Input::Deadline);
    assert_eq!(
        text_lines(control_lines(&due, watcher)),
        vec!["%window-renamed @0 named-%1"]
    );
    sim.advance_ms(700);
    let later = sim.run_text_as(Some(watcher), Caller::empty(), b"split-window -t @0 cat -");
    assert_eq!(
        text_lines(guard_kinds(control_lines(&later, watcher))),
        vec![
            "%begin",
            "%end",
            "%window-pane-changed @0 %2",
            "%layout-change @0 f369,80x24,0,0[80x12,0,0,0,80x5,0,13,1,80x5,0,19,2] f369,80x24,0,0[80x12,0,0,0,80x5,0,13,1,80x5,0,19,2] *",
            "%window-renamed @0 named-%2",
        ]
    );
}

#[test]
fn command_line_tmux_pane_picks_the_session_and_its_current_window() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "z0", "-n", "w0", "cat", "-"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "$0:1", "-n", "w1", "cat", "-"]);
    sim.advance_ms(10);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "a1", "-n", "w2", "cat", "-"]);
    let format: &[u8] = b"#{session_id}|#{window_index}|#{pane_id}";
    let run_in = |sim: &mut Sim, pane: Option<&[u8]>, arguments: &[&[u8]]| {
        let entries: Vec<(&[u8], &[u8])> = pane
            .map(|value| (b"TMUX_PANE".as_slice(), value))
            .into_iter()
            .collect();
        let caller = Caller {
            environment: &entries,
            ..Caller::empty()
        };
        let step = sim.run_list_as(None, caller, arguments);
        text_lines(
            step.replies
                .iter()
                .filter_map(|reply| match &reply.kind {
                    ReplyKind::Ok { lines } => Some(lines.clone()),
                    _ => None,
                })
                .flatten()
                .collect(),
        )
    };
    let display: &[&[u8]] = &[b"display-message", b"-p", b"-t", b"", format];
    assert_eq!(run_in(&mut sim, None, display), vec!["$1|0|%2"]);
    assert_eq!(run_in(&mut sim, Some(b"%1"), display), vec!["$0|0|%0"]);
    assert_eq!(run_in(&mut sim, Some(b"% 1"), display), vec!["$0|0|%0"]);
    assert_eq!(run_in(&mut sim, Some(b"%9"), display), vec!["$1|0|%2"]);
    assert_eq!(
        run_in(
            &mut sim,
            Some(b"%1"),
            &[
                b"new-window",
                b"-d",
                b"-n",
                b"nw",
                b"-P",
                b"-F",
                format,
                b"cat",
                b"-"
            ],
        ),
        vec!["$0|2|%3"]
    );
    let _ = sim.run_strs(&["select-window", "-t", "z0:1"]);
    assert_eq!(run_in(&mut sim, Some(b"%0"), display), vec!["$0|1|%1"]);
    let _ = sim.run_strs(&["link-window", "-d", "-s", "z0:0", "-t", "a1:5"]);
    assert_eq!(run_in(&mut sim, Some(b"%0"), display), vec!["$1|0|%2"]);
    for (name, session) in [(b"ca", b"a1"), (b"cz", b"z0")] {
        sim.advance_ms(10);
        let client = connect_client(&mut sim, name, ClientKind::Control, None, 80, 24);
        let _ = sim.run_list_as(
            Some(client),
            Caller::empty(),
            &[b"attach-session", b"-t", session],
        );
    }
    let current: &[&[u8]] = &[b"display-message", b"-p", b"#{client_name}"];
    assert_eq!(run_in(&mut sim, None, current), vec!["cz"]);
    assert_eq!(run_in(&mut sim, Some(b"%2"), current), vec!["ca"]);
}

#[test]
fn control_pane_output_tracks_off_on_pause_continue_flags_and_session() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s1", "-n", "w1", "cat", "-"]);
    let term = connect_client(
        &mut sim,
        b"term",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let ctrl = connect_client(
        &mut sim,
        b"ctrl",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let p0 = PaneId::new(0);
    let p1 = PaneId::new(1);

    assert_eq!(
        sim.engine().control_pane_output(ClientId::new(99), p0),
        None
    );
    assert_eq!(sim.engine().control_pane_output(term, p0), None);
    assert_eq!(
        sim.engine().control_pane_output(ctrl, PaneId::new(99)),
        None
    );

    let initial = sim.engine().control_pane_output(ctrl, p0).unwrap();
    assert_eq!(
        initial,
        ControlPaneOutput {
            in_session: true,
            client_suppressed: false,
            off: false,
            paused: false,
            pause_after_ms: None,
        }
    );
    assert!(initial.should_write());

    let other_session = sim.engine().control_pane_output(ctrl, p1).unwrap();
    assert_eq!(
        other_session,
        ControlPaneOutput {
            in_session: false,
            client_suppressed: false,
            off: false,
            paused: false,
            pause_after_ms: None,
        }
    );
    assert!(!other_session.should_write());

    let _ = sim.run_list(&[b"refresh-client", b"-t", b"ctrl", b"-A", b"%0:off"]);
    let off = sim.engine().control_pane_output(ctrl, p0).unwrap();
    assert!(off.off);
    assert!(!off.paused);
    assert!(!off.should_write());

    let paused = sim.run_list(&[b"refresh-client", b"-t", b"ctrl", b"-A", b"%0:pause"]);
    assert_eq!(control_lines(&paused, ctrl), vec![b"%pause %0".to_vec()]);
    let off_and_paused = sim.engine().control_pane_output(ctrl, p0).unwrap();
    assert!(off_and_paused.off);
    assert!(off_and_paused.paused);
    assert!(!off_and_paused.should_write());

    let _ = sim.run_list(&[b"refresh-client", b"-t", b"ctrl", b"-A", b"%0:on"]);
    let still_paused = sim.engine().control_pane_output(ctrl, p0).unwrap();
    assert!(!still_paused.off);
    assert!(still_paused.paused);
    assert!(!still_paused.should_write());

    let resumed = sim.run_list(&[b"refresh-client", b"-t", b"ctrl", b"-A", b"%0:continue"]);
    assert_eq!(
        control_lines(&resumed, ctrl),
        vec![b"%continue %0".to_vec()]
    );
    let active = sim.engine().control_pane_output(ctrl, p0).unwrap();
    assert!(!active.off);
    assert!(!active.paused);
    assert!(active.should_write());

    let _ = sim.run_list(&[
        b"refresh-client",
        b"-t",
        b"ctrl",
        b"-A",
        b"%0:pause",
        b"-A",
        b"%0:off",
    ]);
    let cont_while_off = sim.run_list(&[b"refresh-client", b"-t", b"ctrl", b"-A", b"%0:continue"]);
    assert_eq!(
        control_lines(&cont_while_off, ctrl),
        vec![b"%continue %0".to_vec()]
    );
    let still_off = sim.engine().control_pane_output(ctrl, p0).unwrap();
    assert!(still_off.off);
    assert!(!still_off.paused);
    assert!(!still_off.should_write());

    let _ = sim.run_list(&[b"refresh-client", b"-t", b"ctrl", b"-f", b"no-output"]);
    let no_output = sim.engine().control_pane_output(ctrl, p0).unwrap();
    assert_eq!(
        no_output,
        ControlPaneOutput {
            in_session: true,
            client_suppressed: true,
            off: false,
            paused: false,
            pause_after_ms: None,
        }
    );
    assert!(!no_output.should_write());

    let _ = sim.run_list(&[
        b"refresh-client",
        b"-t",
        b"ctrl",
        b"-f",
        b"!no-output,pause-after=5",
    ]);
    let pause_after = sim.engine().control_pane_output(ctrl, p0).unwrap();
    assert_eq!(
        pause_after,
        ControlPaneOutput {
            in_session: true,
            client_suppressed: false,
            off: false,
            paused: false,
            pause_after_ms: Some(5_000),
        }
    );
    assert!(pause_after.should_write());

    let _ = sim.run_list(&[b"refresh-client", b"-t", b"ctrl", b"-f", b"pause-after"]);
    assert_eq!(
        sim.engine()
            .control_pane_output(ctrl, p0)
            .unwrap()
            .pause_after_ms,
        Some(0)
    );

    let _ = sim.run_list(&[b"refresh-client", b"-t", b"ctrl", b"-f", b"!pause-after"]);
    assert_eq!(
        sim.engine()
            .control_pane_output(ctrl, p0)
            .unwrap()
            .pause_after_ms,
        None
    );

    let _ = sim.run_strs(&["link-window", "-d", "-s", "s1:0", "-t", "s0:1"]);
    assert!(
        sim.engine()
            .control_pane_output(ctrl, p1)
            .unwrap()
            .should_write()
    );

    let _ = sim.run_list(&[b"suspend-client", b"-t", b"ctrl"]);
    let suspended = sim.engine().control_pane_output(ctrl, p0).unwrap();
    assert!(suspended.client_suppressed);
    assert!(!suspended.should_write());

    let _ = sim.submit_input(Input::ClientResumed { client: ctrl });
    assert!(
        sim.engine()
            .control_pane_output(ctrl, p0)
            .unwrap()
            .should_write()
    );
}

#[test]
fn command_line_tmux_pane_targets_hooks_when_target_is_killed_or_missing() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "alpha", "-n", "wa", "cat", "-"]);
    sim.advance_ms(10);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "-n", "wb", "cat", "-"]);
    sim.advance_ms(10);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "gamma", "-n", "wg", "cat", "-"]);

    let _ = sim.run_strs(&[
        "set-hook",
        "-t",
        "alpha",
        "after-kill-pane",
        "set-option -gF @fired-alpha 'alpha:#{session_name}:#{hook_session_name}:#{pane_id}'",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-t",
        "gamma",
        "after-kill-pane",
        "set-option -gF @fired-gamma 'gamma:#{session_name}:#{hook_session_name}:#{pane_id}'",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-t",
        "alpha",
        "command-error",
        "set-option -gF @err-alpha 'alpha:#{session_name}:#{hook_session_name}'",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-t",
        "gamma",
        "command-error",
        "set-option -gF @err-gamma 'gamma:#{session_name}:#{hook_session_name}'",
    ]);

    let env = [(b"TMUX_PANE".as_slice(), b"%0".as_slice())];
    let caller = Caller {
        environment: &env,
        ..Caller::empty()
    };
    let kill = sim.run_list_as(None, caller, &[b"kill-pane", b"-t", b"%1"]);
    assert_eq!(kill.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.run_strs(&["show-option", "-gqv", "@fired-alpha"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"alpha:alpha::%0".to_vec()],
        }
    );
    assert_eq!(
        sim.run_strs(&["show-option", "-gqv", "@fired-gamma"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let err = sim.run_list_as(None, caller, &[b"select-pane", b"-t", b"%999"]);
    assert!(matches!(err.replies[0].kind, ReplyKind::Error { .. }));
    assert_eq!(
        sim.run_strs(&["show-option", "-gqv", "@err-alpha"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"alpha:alpha:".to_vec()],
        }
    );
    assert_eq!(
        sim.run_strs(&["show-option", "-gqv", "@err-gamma"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
}

#[test]
fn unattached_control_client_resolves_targets_from_tmux_pane_and_tty() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "alpha", "-n", "wa", "cat", "-"]);
    sim.advance_ms(10);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "-n", "wb", "cat", "-"]);
    sim.advance_ms(10);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "gamma", "-n", "wg", "cat", "-"]);

    let empty_tty_ctrl = match sim
        .submit_input(Input::ClientConnected {
            name: b"pipe-ctrl",
            tty: b"",
            kind: ClientKind::Control,
            session: None,
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        })
        .replies
        .first()
        .map(|r| &r.kind)
    {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    };
    let default_sess = sim.run_list_as(
        Some(empty_tty_ctrl),
        Caller::empty(),
        &[b"display-message", b"-p", b"#{session_name}"],
    );
    assert_eq!(
        default_sess.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![b"gamma".to_vec()],
        }
    );

    let alpha_env = [(b"TMUX_PANE".as_slice(), b"%0".as_slice())];
    let with_tmux_pane = sim.run_list_as(
        Some(empty_tty_ctrl),
        Caller {
            environment: &alpha_env,
            ..Caller::empty()
        },
        &[b"display-message", b"-p", b"#{session_name}"],
    );
    assert_eq!(
        with_tmux_pane.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![b"alpha".to_vec()],
        }
    );

    let persisted = sim.run_list_as(
        Some(empty_tty_ctrl),
        Caller::empty(),
        &[b"display-message", b"-p", b"#{session_name}"],
    );
    assert_eq!(
        persisted.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![b"alpha".to_vec()],
        }
    );

    let _ = sim.set_pane_tty(PaneId::new(1), b"/dev/pts/11");
    let tty_ctrl = match sim
        .submit_input(Input::ClientConnected {
            name: b"tty-ctrl",
            tty: b"/dev/pts/11",
            kind: ClientKind::Control,
            session: None,
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        })
        .replies
        .first()
        .map(|r| &r.kind)
    {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    };
    let by_tty = sim.run_list_as(
        Some(tty_ctrl),
        Caller {
            environment: &alpha_env,
            ..Caller::empty()
        },
        &[b"display-message", b"-p", b"#{session_name}"],
    );
    assert_eq!(
        by_tty.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![b"beta".to_vec()],
        }
    );

    let nested_env = [(b"TMUX".as_slice(), b"/tmp/tmux.sock,123,0".as_slice())];
    let nested = sim.run_list_as(
        Some(tty_ctrl),
        Caller {
            environment: &nested_env,
            ..Caller::empty()
        },
        &[b"attach-session", b"-t", b"gamma"],
    );
    assert_eq!(
        nested.replies[0].kind,
        ReplyKind::Error {
            message: b"sessions should be nested with care, unset $TMUX to force".to_vec(),
        }
    );

    let _ = sim.run_list_as(
        Some(empty_tty_ctrl),
        Caller::empty(),
        &[b"attach-session", b"-t", b"gamma"],
    );
    let attached = sim.run_list_as(
        Some(empty_tty_ctrl),
        Caller {
            environment: &alpha_env,
            ..Caller::empty()
        },
        &[b"display-message", b"-p", b"#{session_name}"],
    );
    assert_eq!(
        attached.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![b"gamma".to_vec()],
        }
    );
}

#[test]
fn control_client_interleaves_notifications_and_queued_replies_around_waits() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "main",
        "-n",
        "w0",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
        "-",
    ]);
    let ctrl = connect_client(
        &mut sim,
        b"ctrl",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );

    let mut transcript = Vec::new();
    let before_cmd = sim.engine().command_cursor();
    let wait_step = sim.run_text_as(
        Some(ctrl),
        Caller::empty(),
        b"wait-for ch\ndisplay-message -p 'after-wait'",
    );
    let display_cmd = before_cmd + 1;
    assert_eq!(sim.engine().command_cursor(), before_cmd + 2);
    transcript.extend(guard_kinds(control_lines(&wait_step, ctrl)));
    assert_eq!(text_lines(transcript.clone()), vec!["%begin", "%end"]);

    let rename_step = sim.run_list(&[b"rename-window", b"-t", b"main:0", b"renamed-during-wait"]);
    transcript.extend(guard_kinds(control_lines(&rename_step, ctrl)));
    let split_step = sim.run_list(&[b"split-window", b"-t", b"main:0", b"cat", b"-"]);
    transcript.extend(guard_kinds(control_lines(&split_step, ctrl)));

    let release = sim.run_list(&[b"wait-for", b"-S", b"ch"]);
    let display_reply = release
        .replies
        .iter()
        .find(|reply| reply.command.map(multiplexer_engine::CommandId::raw) == Some(display_cmd))
        .expect("display-message reply arrives when wait-for wakes");
    assert_eq!(
        display_reply.kind,
        ReplyKind::Ok {
            lines: vec![b"after-wait".to_vec()],
        }
    );
    transcript.extend(guard_kinds(control_lines(&release, ctrl)));
    assert_eq!(
        text_lines(transcript),
        vec![
            "%begin",
            "%end",
            "%window-renamed @0 renamed-during-wait",
            "%window-pane-changed @0 %1",
            "%layout-change @0 c195,80x24,0,0[80x12,0,0,0,80x11,0,13,1] c195,80x24,0,0[80x12,0,0,0,80x11,0,13,1] *",
            "%begin",
            "%end",
        ]
    );
}
