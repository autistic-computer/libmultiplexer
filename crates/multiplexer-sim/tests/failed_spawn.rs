use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, CompletionOutcome, Engine, Input, Output, PaneExitStatus,
    Reply, ReplyKind, RequestId, RequestKind, TerminalFeatures,
};
use multiplexer_sim::Sim;
use multiplexer_state::{ClientId, Limits, PaneId};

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

#[test]
fn failed_spawn_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    let step1 = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "w",
        "-n",
        "main",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
        "-",
    ]);
    assert_eq!(step1.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step1.differences, Vec::new());

    sim.fail_next_start(b"fork failed: Resource temporarily unavailable");
    let step2 = sim.run_strs(&["new-window", "-d", "-t", "w:1", "cat", "-"]);
    assert_eq!(
        step2.reply.kind,
        ReplyKind::Error {
            message: b"create window failed: fork failed: Resource temporarily unavailable"
                .to_vec(),
        }
    );
    assert_eq!(step2.differences, Vec::new());

    let step3 = sim.run_strs(&["list-windows", "-t", "w", "-F", "#{window_id}"]);
    assert_eq!(
        step3.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"@0".to_vec()],
        }
    );
    assert_eq!(step3.differences, Vec::new());
}

#[test]
fn failed_spawn_queues_list_windows_and_consumes_ids() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut output = Output::new();

    engine.submit(
        0,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[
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
        },
        &mut output,
    );
    let req0 = output.requests()[0].id;
    output.clear();
    engine.submit(
        1,
        Input::Completion {
            request: req0,
            outcome: CompletionOutcome::Started { pid: 1000 },
        },
        &mut output,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    engine.check_invariants().unwrap();
    output.clear();

    engine.submit(
        2,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-window", b"-d", b"-t", b"w:1", b"cat", b"-"],
        },
        &mut output,
    );
    assert!(output.replies().is_empty());
    assert_eq!(output.requests().len(), 1);
    let req1 = output.requests()[0].clone();
    assert!(matches!(req1.kind, RequestKind::StartPane { pane, .. } if pane.raw() == 1));
    output.clear();

    engine.submit(
        3,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"list-windows", b"-t", b"w", b"-F", b"#{window_id}"],
        },
        &mut output,
    );
    assert!(output.replies().is_empty());
    assert!(output.requests().is_empty());
    assert!(output.differences().is_empty());

    engine.submit(
        4,
        Input::Completion {
            request: req1.id,
            outcome: CompletionOutcome::Failed {
                reason: b"fork failed: Resource temporarily unavailable",
            },
        },
        &mut output,
    );
    assert_eq!(output.replies().len(), 2);
    assert_eq!(
        output.replies()[0],
        Reply {
            command: output.replies()[0].command,
            kind: ReplyKind::Error {
                message: b"create window failed: fork failed: Resource temporarily unavailable"
                    .to_vec(),
            },
        }
    );
    assert_eq!(output.replies()[0].command.unwrap().raw(), 1);
    assert_eq!(
        output.replies()[1],
        Reply {
            command: output.replies()[1].command,
            kind: ReplyKind::Ok {
                lines: vec![b"@0".to_vec()],
            },
        }
    );
    assert_eq!(output.replies()[1].command.unwrap().raw(), 2);
    engine.check_invariants().unwrap();
    output.clear();

    engine.submit(
        5,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-window", b"-d", b"-t", b"w:1", b"cat", b"-"],
        },
        &mut output,
    );
    assert_eq!(output.requests().len(), 1);
    let req2 = output.requests()[0].clone();
    assert!(matches!(req2.kind, RequestKind::StartPane { pane, .. } if pane.raw() == 2));
    output.clear();
    engine.submit(
        6,
        Input::Completion {
            request: req2.id,
            outcome: CompletionOutcome::Started { pid: 1001 },
        },
        &mut output,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    engine.check_invariants().unwrap();
    output.clear();

    engine.submit(
        7,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[
                b"list-panes",
                b"-t",
                b"w:1",
                b"-F",
                b"#{window_id} #{pane_id}",
            ],
        },
        &mut output,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok {
            lines: vec![b"@2 %2".to_vec()],
        }
    );
    engine.check_invariants().unwrap();
}

fn submit(engine: &mut Engine, now_ms: u64, input: Input<'_>) -> Output {
    let mut output = Output::new();
    engine.submit(now_ms, input, &mut output);
    engine.check_invariants().unwrap();
    output
}

fn command(engine: &mut Engine, now_ms: u64, client: Option<ClientId>, args: &[&[u8]]) -> Output {
    submit(
        engine,
        now_ms,
        Input::Command {
            client,
            caller: Caller::empty(),
            arguments: args,
        },
    )
}

fn started(engine: &mut Engine, now_ms: u64, request: RequestId, pid: u32) -> Output {
    submit(
        engine,
        now_ms,
        Input::Completion {
            request,
            outcome: CompletionOutcome::Started { pid },
        },
    )
}

fn engine_with_one_pane() -> Engine {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    let output = command(&mut engine, 0, None, &[b"new-session", b"-d", b"-s", b"w"]);
    let output = started(&mut engine, 1, output.requests()[0].id, 1000);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    engine
}

fn split_waiting_on_start(engine: &mut Engine, now_ms: u64, client: Option<ClientId>) -> RequestId {
    let output = command(engine, now_ms, client, &[b"split-window", b"-t", b"w:0.0"]);
    assert_eq!(output.requests().len(), 1);
    assert!(
        matches!(output.requests()[0].kind, RequestKind::StartPane { pane, .. } if pane == PaneId::new(1))
    );
    output.requests()[0].id
}

#[test]
fn split_started_after_its_window_closed_is_closed() {
    let mut engine = engine_with_one_pane();
    let start = split_waiting_on_start(&mut engine, 2, None);
    submit(
        &mut engine,
        3,
        Input::PaneExited {
            pane: PaneId::new(0),
            status: PaneExitStatus::Exited(0),
        },
    );

    let output = started(&mut engine, 4, start, 1001);

    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Error {
            message: b"can't find window: @0".to_vec(),
        }
    );
    let kinds: Vec<&RequestKind> = output.requests().iter().map(|req| &req.kind).collect();
    assert_eq!(
        kinds,
        [&RequestKind::ClosePane {
            pane: PaneId::new(1)
        }]
    );
}

#[test]
fn split_started_after_its_client_left_is_closed() {
    let mut engine = engine_with_one_pane();
    let session = engine.state().session_by_name(b"w");
    let output = submit(
        &mut engine,
        2,
        Input::ClientConnected {
            name: b"/dev/pts/0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Terminal,
            session,
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
    );
    let ReplyKind::ClientConnected { client } = output.replies()[0].kind else {
        panic!("expected ClientConnected, got {:?}", output.replies());
    };
    let start = split_waiting_on_start(&mut engine, 3, Some(client));
    submit(&mut engine, 4, Input::ClientDisconnected { client });

    let output = started(&mut engine, 5, start, 1001);

    let kinds: Vec<&RequestKind> = output.requests().iter().map(|req| &req.kind).collect();
    assert_eq!(
        kinds,
        [&RequestKind::ClosePane {
            pane: PaneId::new(1)
        }]
    );
    let output = command(
        &mut engine,
        6,
        None,
        &[b"list-panes", b"-a", b"-F", b"#{pane_id}"],
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok {
            lines: vec![b"%0".to_vec()],
        }
    );
}
