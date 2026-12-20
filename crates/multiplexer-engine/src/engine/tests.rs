use super::*;
use crate::io::RequestKind;

use multiplexer_control::CommandSource;
use multiplexer_input::LastMouseState;
use multiplexer_state::{ClientId, Limits, PaneId, SessionId, environment};

use super::facts::{PaneFactLimitError, check_fact_batch_bounds, merge_host_fact_answers};
use crate::{
    clients::{self, ControlGuard},
    context::{QueueClient, QueueKey},
    deadline::DeadlineTag,
    format_jobs::FORMAT_JOB_TIDY_INTERVAL_MS,
    hooks,
    io::{
        Caller, ClientBytesKind, ClientKind, ClientPeer, CommandId, CompletionOutcome, Difference,
        Input, OUTPUT_REQUESTS_MAX, Output, PANE_FACTS_TOTAL_BYTES_MAX, PaneFactAnswer,
        PaneFactAnswerValue, PaneFactQuery, RawMouseEvent, Reply, ReplyKind, Request, RequestId,
        ResolvedFactValue, TerminalFeatures,
    },
    modes::{KeyDelivery, KeyStepResult},
};

fn small_limits() -> Limits {
    Limits {
        sessions: 4,
        windows: 4,
        links: 8,
        panes: 8,
        panes_per_window: 4,
        queue_depth: 8,
    }
}

fn cmd<'a>(arguments: &'a [&'a [u8]]) -> Input<'a> {
    Input::Command {
        client: None,
        caller: Caller::empty(),
        arguments,
    }
}

#[test]
fn queues_command_while_waiting_for_host_completion() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();
    assert_eq!(engine.command_cursor(), 0);
    assert!(engine.command_queue_idle(None));

    engine.submit(
        0,
        cmd(&[b"new-session", b"-d", b"-s", b"s0", b"cat", b"-"]),
        &mut output,
    );
    assert_eq!(engine.command_cursor(), 1);
    assert!(!engine.command_queue_idle(None));
    assert!(output.replies().is_empty());
    assert_eq!(output.requests().len(), 1);
    assert!(output.differences().is_empty());
    let req = output.requests()[0].clone();
    match &req.kind {
        RequestKind::StartPane {
            pane,
            arguments,
            width,
            height,
            ..
        } => {
            assert_eq!(pane.raw(), 0);
            assert_eq!(arguments, &[b"cat".to_vec(), b"-".to_vec()]);
            assert_eq!((*width, *height), (80, 24));
        }
        other => panic!("expected StartPane, got {other:?}"),
    }
    output.clear();

    engine.submit(
        1,
        cmd(&[b"list-sessions", b"-F", b"#{session_name}"]),
        &mut output,
    );
    assert!(output.replies().is_empty());
    assert!(output.requests().is_empty());
    assert!(output.differences().is_empty());
    assert_eq!(output.deadline(), Some(FORMAT_JOB_TIDY_INTERVAL_MS));

    assert_eq!(engine.command_cursor(), 2);
    assert!(!engine.command_queue_idle(None));
    engine.submit(
        2,
        Input::Completion {
            request: req.id,
            outcome: CompletionOutcome::Started { pid: 1000 },
        },
        &mut output,
    );
    assert_eq!(engine.command_cursor(), 2);
    assert!(engine.command_queue_idle(None));
    assert_eq!(
        output.replies(),
        &[
            Reply {
                command: Some(CommandId(0)),
                kind: ReplyKind::Ok { lines: Vec::new() },
            },
            Reply {
                command: Some(CommandId(1)),
                kind: ReplyKind::Ok {
                    lines: vec![b"s0".to_vec()],
                },
            },
        ]
    );
    assert!(output.differences().is_empty());
    engine.check_invariants().unwrap();
}

#[test]
fn kill_window_all_single_link_reports_no_difference() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();

    let run = |engine: &mut Engine, output: &mut Output, args: &[&[u8]], pid: u32| {
        output.clear();
        engine.submit(0, cmd(args), output);
        if let Some(req) = output
            .requests()
            .iter()
            .find(|req| req.kind.needs_completion())
            .cloned()
        {
            output.clear();
            engine.submit(
                1,
                Input::Completion {
                    request: req.id,
                    outcome: CompletionOutcome::Started { pid },
                },
                output,
            );
        }
    };

    run(
        &mut engine,
        &mut output,
        &[b"new-session", b"-d", b"-s", b"s0"],
        1000,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    run(
        &mut engine,
        &mut output,
        &[b"new-window", b"-d", b"-t", b"s0:1"],
        1001,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    run(
        &mut engine,
        &mut output,
        &[b"kill-window", b"-a", b"-t", b"s0:0"],
        1002,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert!(output.differences().is_empty());

    run(
        &mut engine,
        &mut output,
        &[b"list-windows", b"-t", b"s0", b"-F", b"#{window_id}"],
        1002,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok {
            lines: vec![b"@0".to_vec()],
        }
    );
    engine.check_invariants().unwrap();
}

#[test]
fn unbuilt_commands_flags_targets_and_formats_report_not_built() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();

    engine.submit(
        1_000,
        cmd(&[b"new-session", b"-d", b"-s", b"s0"]),
        &mut output,
    );
    let req_id = output.requests()[0].id;
    output.clear();
    engine.submit(
        1_001,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Started { pid: 1000 },
        },
        &mut output,
    );

    let err_cases: &[(&[&[u8]], &[u8])] = &[
        (
            &[b"attach-session", b"-t", b"s0"],
            b"open terminal failed: not a terminal",
        ),
        (&[b"display-message", b"-I"], b"pane is not empty"),
        (
            &[b"list-panes", b"-t", b"{mouse}", b"-F", b"#{pane_id}"],
            b"no mouse target",
        ),
        (&[b"split-window", b"-t", b"="], b"no mouse target"),
    ];
    for (args, expected) in err_cases {
        assert_error_reply(&mut engine, &mut output, args, expected);
    }

    let cases: &[&[&[u8]]] = &[&[b"display-message", b"-p", b"%H"], &[b"list-sessions"]];
    assert_not_built_cases(&mut engine, &mut output, cases);
    assert_format_job_runs(
        &mut engine,
        &mut output,
        &[b"list-sessions", b"-F", b"#(true)"],
        b"true",
    );
    assert_built_commands_succeed(
        &mut engine,
        &mut output,
        &[&[b"set-environment", b"-g", b"TZ", b"UTC"]],
    );
    let expanded_cases: &[(&[&[u8]], &[u8])] = &[
        (
            &[b"list-sessions"],
            b"s0: 1 windows (created Thu Jan  1 00:00:01 1970)",
        ),
        (
            &[b"list-windows", b"-t", b"s0"],
            br#"0: sh* (1 panes) [80x24] [layout {"V":2,"L":{"t":"p","w":80,"h":24,"x":0,"y":0,"a":true,"i":0,"I":"%0"}}] @0 (active)"#,
        ),
        (
            &[b"list-panes", b"-t", b"s0:0"],
            b"0: [80x24] [history 0/2000, 0 bytes] %0 (active)",
        ),
    ];
    assert_expanded_lines(&mut engine, &mut output, expanded_cases);
    let built: &[&[&[u8]]] = &[
        &[b"display-message", b"hi"],
        &[b"kill-window", b"-a", b"-f", b"1"],
        &[b"link-window", b"-d", b"-s", b"s0:0"],
        &[b"new-session", b"-A", b"-d", b"-s", b"s1"],
        &[b"new-session", b"-s", b"s2"],
        &[b"new-session", b"-d"],
    ];
    assert_built_commands_succeed(&mut engine, &mut output, built);
}

fn assert_format_job_runs(
    engine: &mut Engine,
    output: &mut Output,
    arguments: &[&[u8]],
    expected_cmd: &[u8],
) {
    output.clear();
    engine.submit(2, cmd(arguments), output);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok {
            lines: vec![Vec::new()],
        }
    );
    assert!(matches!(
        output.requests(),
        [Request {
            kind: RequestKind::RunJob { command, .. },
            ..
        }] if command == expected_cmd
    ));
}

fn assert_not_built_cases(engine: &mut Engine, output: &mut Output, cases: &[&[&[u8]]]) {
    for arguments in cases {
        output.clear();
        engine.submit(2, cmd(arguments), output);
        assert_eq!(output.replies().len(), 1);
        assert!(
            matches!(output.replies()[0].kind, ReplyKind::NotBuilt { .. }),
            "expected NotBuilt for {arguments:?}, got {:?}",
            output.replies()[0].kind
        );
        assert!(output.differences().is_empty());
    }
}

fn assert_error_reply(
    engine: &mut Engine,
    output: &mut Output,
    arguments: &[&[u8]],
    expected: &[u8],
) {
    output.clear();
    engine.submit(2, cmd(arguments), output);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Error {
            message: expected.to_vec(),
        }
    );
}

fn assert_expanded_lines(engine: &mut Engine, output: &mut Output, cases: &[(&[&[u8]], &[u8])]) {
    for &(arguments, expected) in cases {
        output.clear();
        engine.submit(2, cmd(arguments), output);
        assert_eq!(
            output.replies()[0].kind,
            ReplyKind::Ok {
                lines: vec![expected.to_vec()],
            }
        );
        assert!(output.differences().is_empty());
    }
}

fn assert_built_commands_succeed(engine: &mut Engine, output: &mut Output, built: &[&[&[u8]]]) {
    for (idx, arguments) in built.iter().enumerate() {
        output.clear();
        engine.submit(3 + idx as u64, cmd(arguments), output);
        if let Some(req_id) = output.requests().first().map(|req| req.id) {
            output.clear();
            engine.submit(
                10 + idx as u64,
                Input::Completion {
                    request: req_id,
                    outcome: CompletionOutcome::Started {
                        pid: 1100 + u32::try_from(idx).unwrap(),
                    },
                },
                output,
            );
        }
        assert_eq!(output.replies().len(), 1);
        assert_eq!(
            output.replies()[0].kind,
            ReplyKind::Ok { lines: Vec::new() }
        );
    }
}

#[test]
fn empty_engine_reports_target_and_arg_errors() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();

    output.clear();
    engine.submit(0, cmd(&[b"server-access"]), &mut output);
    assert_eq!(output.replies().len(), 1);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Error {
            message: b"missing user or group argument".to_vec(),
        }
    );

    output.clear();
    engine.submit(0, cmd(&[b"show-messages", b"-J"]), &mut output);
    assert!(output.replies().is_empty());
    assert!(matches!(
        output.requests(),
        [Request {
            kind: RequestKind::QueryJobs,
            ..
        }]
    ));
    let jobs_req = output.requests()[0].id;
    output.clear();
    engine.submit(
        1,
        Input::Completion {
            request: jobs_req,
            outcome: CompletionOutcome::JobsReport { text: b"" },
        },
        &mut output,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    output.clear();
    engine.submit(0, cmd(&[b"display-popup"]), &mut output);
    assert_eq!(output.replies().len(), 1);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Error {
            message: b"no current client".to_vec(),
        }
    );

    for arguments in [
        &[b"list-windows".as_slice()][..],
        &[b"list-panes"],
        &[b"split-window", b"-Z"],
        &[b"split-window", b""],
        &[b"new-window", b""],
    ] {
        output.clear();
        engine.submit(0, cmd(arguments), &mut output);
        assert_eq!(output.replies().len(), 1);
        assert_eq!(
            output.replies()[0].kind,
            ReplyKind::Error {
                message: b"no current target".to_vec(),
            }
        );
    }
}

#[test]
fn rejects_oversized_queued_command() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();

    engine.submit(0, cmd(&[b"new-session", b"-d", b"-s", b"s0"]), &mut output);
    assert_eq!(output.requests().len(), 1);
    output.clear();

    let many_args = vec![b"x".as_slice(); COMMAND_ARGUMENTS_MAX + 1];
    engine.submit(1, cmd(&many_args), &mut output);
    assert_eq!(
        output.replies(),
        &[Reply {
            command: Some(CommandId(1)),
            kind: ReplyKind::Error {
                message: b"too many arguments (max 1024)".to_vec(),
            },
        }]
    );
    assert!(engine.queues.is_empty());
    output.clear();

    let huge_arg = vec![b'a'; COMMAND_BYTES_MAX + 1];
    engine.submit(2, cmd(&[b"display-message", b"-p", &huge_arg]), &mut output);
    assert_eq!(
        output.replies(),
        &[Reply {
            command: Some(CommandId(2)),
            kind: ReplyKind::Error {
                message: b"command too large (max 1048576 bytes)".to_vec(),
            },
        }]
    );
    assert!(engine.queues.is_empty());
}

#[test]
fn rejects_overlong_session_and_window_names() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();
    let long_name = vec![b'a'; multiplexer_state::NAME_BYTES_MAX + 1];

    engine.submit(
        0,
        cmd(&[b"new-session", b"-d", b"-s", &long_name]),
        &mut output,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Error {
            message: b"session name too long (1025 bytes, max 1024)".to_vec(),
        }
    );
    output.clear();

    engine.submit(
        1,
        cmd(&[b"new-session", b"-d", b"-s", b"ok", b"-n", &long_name]),
        &mut output,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Error {
            message: b"window name too long (1025 bytes, max 1024)".to_vec(),
        }
    );
}

#[test]
fn exhausted_command_ids_reply_has_no_id() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    engine.next_command_id = u32::MAX;
    let mut output = Output::new();

    engine.submit(
        0,
        cmd(&[b"list-sessions", b"-F", b"#{session_name}"]),
        &mut output,
    );
    assert_eq!(
        output.replies(),
        &[Reply {
            command: None,
            kind: ReplyKind::Error {
                message: b"command ids exhausted".to_vec(),
            },
        }]
    );
}

#[test]
fn stores_track_session_window_and_pane_lifecycle() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();

    engine.submit(0, cmd(&[b"new-session", b"-d", b"-s", b"s0"]), &mut output);
    let req = output.requests()[0].id;
    output.clear();
    engine.submit(
        1,
        Input::Completion {
            request: req,
            outcome: CompletionOutcome::Started { pid: 1000 },
        },
        &mut output,
    );
    assert!(
        engine
            .options()
            .tree(multiplexer_options::Node::Session(
                multiplexer_options::SessionId(0)
            ))
            .is_some()
    );
    assert!(
        engine
            .environment()
            .has_session(environment::SessionKey::new(0))
    );
    engine.check_invariants().unwrap();
    output.clear();

    engine.submit(2, cmd(&[b"kill-window", b"-t", b"s0:0"]), &mut output);
    assert!(
        engine
            .options()
            .tree(multiplexer_options::Node::Session(
                multiplexer_options::SessionId(0)
            ))
            .is_none()
    );
    assert!(
        !engine
            .environment()
            .has_session(environment::SessionKey::new(0))
    );
    engine.check_invariants().unwrap();
}

#[test]
fn silence_deadline_drop_is_counted_and_recorded() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();

    engine.submit(0, cmd(&[b"new-session", b"-d", b"-s", b"s0"]), &mut output);
    let req = output.requests()[0].id;
    output.clear();
    engine.submit(
        1,
        Input::Completion {
            request: req,
            outcome: CompletionOutcome::Started { pid: 1000 },
        },
        &mut output,
    );
    output.clear();

    while engine.stores.deadlines.len() < crate::deadline::DEADLINES_MAX {
        let target = u32::try_from(engine.stores.deadlines.len()).unwrap();
        engine
            .stores
            .deadlines
            .arm(999_999, DeadlineTag::LockTimeout, target)
            .unwrap();
    }
    engine.submit(
        2,
        cmd(&[b"set-option", b"-g", b"monitor-silence", b"1"]),
        &mut output,
    );
    assert_eq!(engine.dropped_silence_timers(), 1);
    assert!(
        output
            .differences()
            .contains(&Difference::new(DIFF_SILENCE_DEADLINES))
    );
}

#[test]
fn merge_host_fact_answers_leaves_held_answers_unchanged_when_batch_refused() {
    let held_len = 900 * 1024;
    let q0 = PaneFactQuery {
        pane: PaneId::new(0),
        kind: crate::io::PaneFactQueryKind::HistoryAllBytes,
    };
    let mut cache = vec![(q0.clone(), ResolvedFactValue::Bytes(vec![b'A'; held_len]))];
    let mut total_bytes = held_len;
    let snapshot_cache = cache.clone();

    let q1 = PaneFactQuery {
        pane: PaneId::new(1),
        kind: crate::io::PaneFactQueryKind::HistoryAllBytes,
    };
    let q2 = PaneFactQuery {
        pane: PaneId::new(2),
        kind: crate::io::PaneFactQueryKind::HistoryAllBytes,
    };
    let first_bytes = vec![b'B'; 50 * 1024];
    let over_bytes = vec![b'C'; PANE_FACTS_TOTAL_BYTES_MAX - held_len - first_bytes.len() + 1];
    let refusing_batch = [
        PaneFactAnswer {
            query: q1.as_ref(),
            value: PaneFactAnswerValue::Bytes(&first_bytes),
        },
        PaneFactAnswer {
            query: q2.as_ref(),
            value: PaneFactAnswerValue::Bytes(&over_bytes),
        },
    ];
    let err = merge_host_fact_answers(
        &mut cache,
        &mut total_bytes,
        &[q1.clone(), q2.clone()],
        &refusing_batch,
    )
    .unwrap_err();
    assert_eq!(
        err,
        format!(
            "pane fact answers too large ({} bytes, max {PANE_FACTS_TOTAL_BYTES_MAX})",
            PANE_FACTS_TOTAL_BYTES_MAX + 1
        )
        .into_bytes()
    );
    assert_eq!(cache, snapshot_cache);
    assert_eq!(total_bytes, held_len);

    let exact_bytes = vec![b'C'; PANE_FACTS_TOTAL_BYTES_MAX - held_len - first_bytes.len()];
    let fitting_batch = [
        PaneFactAnswer {
            query: q1.as_ref(),
            value: PaneFactAnswerValue::Bytes(&first_bytes),
        },
        PaneFactAnswer {
            query: q2.as_ref(),
            value: PaneFactAnswerValue::Bytes(&exact_bytes),
        },
    ];
    merge_host_fact_answers(
        &mut cache,
        &mut total_bytes,
        &[q1.clone(), q2.clone()],
        &fitting_batch,
    )
    .unwrap();
    assert_eq!(total_bytes, PANE_FACTS_TOTAL_BYTES_MAX);
    assert_eq!(cache.len(), 3);
}

#[test]
fn merge_host_fact_answers_refuses_replacement_overflow_in_both_orders_unchanged() {
    let q0 = PaneFactQuery {
        pane: PaneId::new(0),
        kind: crate::io::PaneFactQueryKind::HistoryAllBytes,
    };
    let q1 = PaneFactQuery {
        pane: PaneId::new(1),
        kind: crate::io::PaneFactQueryKind::HistoryAllBytes,
    };
    let q3 = PaneFactQuery {
        pane: PaneId::new(3),
        kind: crate::io::PaneFactQueryKind::HistoryAllBytes,
    };
    let a_500 = vec![b'A'; 500 * 1024];
    let d_400 = vec![b'D'; 400 * 1024];
    let b_400 = vec![b'B'; 400 * 1024];
    let a_over = vec![b'a'; PANE_FACTS_TOTAL_BYTES_MAX - d_400.len() - b_400.len() + 1];
    let expected_err = format!(
        "pane fact answers too large ({} bytes, max {PANE_FACTS_TOTAL_BYTES_MAX})",
        PANE_FACTS_TOTAL_BYTES_MAX + 1
    )
    .into_bytes();

    for batch in [
        [
            PaneFactAnswer {
                query: q1.as_ref(),
                value: PaneFactAnswerValue::Bytes(&b_400),
            },
            PaneFactAnswer {
                query: q0.as_ref(),
                value: PaneFactAnswerValue::Bytes(&a_over),
            },
        ],
        [
            PaneFactAnswer {
                query: q0.as_ref(),
                value: PaneFactAnswerValue::Bytes(&a_over),
            },
            PaneFactAnswer {
                query: q1.as_ref(),
                value: PaneFactAnswerValue::Bytes(&b_400),
            },
        ],
    ] {
        let mut cache = vec![
            (q0.clone(), ResolvedFactValue::Bytes(a_500.clone())),
            (q3.clone(), ResolvedFactValue::Bytes(d_400.clone())),
        ];
        let mut total_bytes = a_500.len() + d_400.len();
        let snapshot = cache.clone();
        let err = merge_host_fact_answers(
            &mut cache,
            &mut total_bytes,
            std::slice::from_ref(&q1),
            &batch,
        )
        .unwrap_err();
        assert_eq!(err, expected_err);
        assert_eq!(cache, snapshot);
        assert_eq!(total_bytes, a_500.len() + d_400.len());
    }
}

#[test]
fn fact_batch_over_cap_reports_whole_batch_size_in_either_order() {
    let queries: Vec<PaneFactQuery> = (0..3)
        .map(|pane| PaneFactQuery {
            pane: PaneId::new(pane),
            kind: crate::io::PaneFactQueryKind::HistoryAllBytes,
        })
        .collect();
    let large = vec![b'L'; 600_000];
    let small = vec![b's'; 100_000];
    for sizes in [[&large, &large, &small], [&large, &small, &large]] {
        let batch: Vec<PaneFactAnswer<'_>> = queries
            .iter()
            .zip(sizes)
            .map(|(query, bytes)| PaneFactAnswer {
                query: query.as_ref(),
                value: PaneFactAnswerValue::Bytes(bytes),
            })
            .collect();
        assert_eq!(
            check_fact_batch_bounds(&batch),
            Err(PaneFactLimitError::TotalBytesTooLarge {
                bytes: 1_300_000,
                max: PANE_FACTS_TOTAL_BYTES_MAX,
            })
        );
    }
}

#[test]
fn dropped_nested_control_guards_close_innermost_first() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();
    let client = ClientId::new(0);
    let outer = ControlGuard {
        client,
        time: 10,
        number: 1,
        source: CommandSource::Other,
    };
    let inner = ControlGuard {
        client,
        time: 10,
        number: 2,
        source: CommandSource::Control,
    };

    engine.stores.client_store.stash_exiting_client(
        client,
        2,
        vec![b"%window-renamed @0 w0".to_vec()],
        Some(b"%exit".to_vec()),
        Some(RequestKind::DetachClient {
            client,
            reason: crate::io::ClientExitReason::Detached,
            session: Some(b"s0".to_vec()),
        }),
    );
    let mut guards = vec![outer, inner];
    engine.close_dropped_control_guards(&mut guards, &mut output);
    let kinds: Vec<&RequestKind> = output.requests().iter().map(|r| &r.kind).collect();
    assert_eq!(
        kinds,
        vec![
            &RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data: b"%error 10 2 1".to_vec(),
            },
            &RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data: b"%error 10 1 0".to_vec(),
            },
            &RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data: b"%window-renamed @0 w0".to_vec(),
            },
            &RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data: b"%exit".to_vec(),
            },
            &RequestKind::DetachClient {
                client,
                reason: crate::io::ClientExitReason::Detached,
                session: Some(b"s0".to_vec()),
            },
        ]
    );
    assert!(!engine.stores.client_store.has_exiting_client(client));
}

#[test]
fn dropped_guard_of_live_control_client_closes_with_error() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();
    engine.submit(
        1_000,
        Input::ClientConnected {
            name: b"c0",
            tty: b"",
            kind: crate::io::ClientKind::Control,
            session: None,
            width: 80,
            height: 24,
            features: crate::io::TerminalFeatures::UTF8,
            peer: crate::io::ClientPeer::ServerOwner,
        },
        &mut output,
    );
    let client = output
        .replies()
        .iter()
        .find_map(|reply| match reply.kind {
            ReplyKind::ClientConnected { client } => Some(client),
            _ => None,
        })
        .unwrap();
    output.clear();
    let guard = clients::begin_control_guard(
        &mut engine.stores,
        &mut output,
        &mut engine.next_request_id,
        Some(client),
        7_000,
        CommandSource::Control,
    )
    .unwrap();
    assert_eq!(
        engine.stores.client_store.get(client).unwrap().guard_depth,
        1
    );
    output.clear();

    engine.close_dropped_control_guard(Some(guard), &mut output);
    let kinds: Vec<&RequestKind> = output.requests().iter().map(|r| &r.kind).collect();
    let expected_line = format!("%error 7 {} 1", guard.number).into_bytes();
    assert_eq!(
        kinds,
        vec![&RequestKind::ClientBytes {
            client,
            kind: ClientBytesKind::Control,
            data: expected_line,
        }]
    );
    assert_eq!(
        engine.stores.client_store.get(client).unwrap().guard_depth,
        0
    );
}

#[test]
fn dropped_inner_guard_keeps_surviving_outer_guard_open_until_it_closes() {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();
    let client = ClientId::new(0);
    let outer = ControlGuard {
        client,
        time: 10,
        number: 1,
        source: CommandSource::Other,
    };
    let inner = ControlGuard {
        client,
        time: 10,
        number: 2,
        source: CommandSource::Control,
    };

    engine.stores.client_store.stash_exiting_client(
        client,
        2,
        Vec::new(),
        Some(b"%exit".to_vec()),
        Some(RequestKind::EndClient {
            client,
            reason: crate::io::ClientExitReason::Exited,
            message: None,
        }),
    );
    engine.close_dropped_control_guard(Some(inner), &mut output);
    let inner_kinds: Vec<&RequestKind> = output.requests().iter().map(|r| &r.kind).collect();
    assert_eq!(
        inner_kinds,
        vec![&RequestKind::ClientBytes {
            client,
            kind: ClientBytesKind::Control,
            data: b"%error 10 2 1".to_vec(),
        }]
    );
    assert!(engine.stores.client_store.has_exiting_client(client));
    output.clear();
    clients::finish_control_guard(
        &mut engine.stores,
        &mut output,
        &mut engine.next_request_id,
        Some(outer),
        false,
    );
    let outer_kinds: Vec<&RequestKind> = output.requests().iter().map(|r| &r.kind).collect();
    assert_eq!(
        outer_kinds,
        vec![
            &RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data: b"%end 10 1 0".to_vec(),
            },
            &RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data: b"%exit".to_vec(),
            },
            &RequestKind::EndClient {
                client,
                reason: crate::io::ClientExitReason::Exited,
                message: None,
            },
        ]
    );
    assert!(!engine.stores.client_store.has_exiting_client(client));
}

#[test]
fn staged_ordinary_control_line_starting_with_exit_drops_at_output_limit() {
    let mut engine = Engine::try_new(Limits {
        sessions: 4,
        windows: 4,
        links: 8,
        panes: 8,
        panes_per_window: 4,
        queue_depth: 16,
    })
    .unwrap();
    let mut output = Output::new();
    for idx in 0..crate::io::OUTPUT_REQUESTS_MAX {
        output.push_request(Request {
            id: RequestId(u64::try_from(idx).unwrap()),
            kind: RequestKind::StopServer,
        });
    }
    let mut step = KeyStepResult::default();
    step.push_request(RequestKind::ClientBytes {
        client: ClientId::new(0),
        kind: ClientBytesKind::Control,
        data: b"%exit fake".to_vec(),
    });
    engine.emit_key_step_requests(&mut step, &mut output);
    assert_eq!(output.requests().len(), crate::io::OUTPUT_REQUESTS_MAX);
    assert_eq!(output.dropped_requests(), 1);
    assert_eq!(
        output.differences(),
        &[Difference::new(crate::io::DIFF_OUTPUT_LIMIT)]
    );
}

fn setup_two_pane_session() -> (Engine, PaneId) {
    let mut engine = Engine::try_new(small_limits()).unwrap();
    let mut output = Output::new();
    engine.submit(
        1_000,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"s0", b"cat"],
        },
        &mut output,
    );
    let first_start = output.requests()[0].id;
    let pane0 = match output.requests()[0].kind {
        RequestKind::StartPane { pane, .. } => pane,
        ref other => panic!("expected StartPane, got {other:?}"),
    };
    output.clear();
    engine.submit(
        1_010,
        Input::Completion {
            request: first_start,
            outcome: CompletionOutcome::Started { pid: 100 },
        },
        &mut output,
    );
    output.clear();
    engine.submit(
        1_020,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"split-window", b"-t", b"s0:0", b"cat"],
        },
        &mut output,
    );
    let split_start = output
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::StartPane { .. }).then_some(r.id))
        .unwrap();
    output.clear();
    engine.submit(
        1_030,
        Input::Completion {
            request: split_start,
            outcome: CompletionOutcome::Started { pid: 101 },
        },
        &mut output,
    );
    (engine, pane0)
}

#[test]
fn request_ids_cross_u32_max_and_complete_above_it() {
    let (mut engine, pane0) = setup_two_pane_session();
    let mut output = Output::new();

    let start_counter = u64::from(u32::MAX) - 2;
    assert_eq!(start_counter, 4_294_967_293);
    engine.next_request_id = start_counter;
    engine.submit(
        1_040,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"respawn-window", b"-k", b"-t", b"s0:0", b"echo", b"ok"],
        },
        &mut output,
    );
    let ids: Vec<u64> = output.requests().iter().map(|r| r.id.raw()).collect();
    assert_eq!(
        ids,
        vec![4_294_967_293, 4_294_967_294, 4_294_967_295, 4_294_967_296]
    );
    assert!(matches!(
        output.requests()[3].kind,
        RequestKind::StartPane { pane, .. } if pane == pane0
    ));
    let waited_id = output.requests()[3].id;
    assert_eq!(waited_id, RequestId(4_294_967_296));

    output.clear();
    engine.submit(
        1_050,
        Input::Completion {
            request: waited_id,
            outcome: CompletionOutcome::Started { pid: 4321 },
        },
        &mut output,
    );
    assert_eq!(
        output.replies().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![&ReplyKind::Ok { lines: Vec::new() }]
    );
    assert_eq!(engine.state().pane(pane0).unwrap().pid, 4321);
    assert_eq!(engine.next_request_id, 4_294_967_297);
}

fn fill_ordinary_output(room: usize) -> Output {
    let mut out = Output::new();
    for idx in 0..OUTPUT_REQUESTS_MAX - room {
        out.push_request(Request {
            id: RequestId(u64::try_from(idx).unwrap()),
            kind: RequestKind::StopServer,
        });
    }
    assert_eq!(out.remaining_request_capacity(), room);
    out
}

#[test]
fn cli_sweep_retries_before_removing_panes_when_output_is_full() {
    let (mut engine, first) = setup_two_pane_session();
    let mut out = fill_ordinary_output(1);
    engine.submit(
        1_040,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"set-option", b"-t", b"s0", b"destroy-unattached", b"on"],
        },
        &mut out,
    );
    assert_eq!(out.replies()[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        engine.state().session_by_name(b"s0"),
        Some(SessionId::new(0))
    );
    assert_eq!(out.dropped_requests(), 0);
    assert_eq!(out.deadline(), Some(1_040));

    out.clear();
    engine.submit(1_040, Input::Deadline, &mut out);
    assert_eq!(engine.state().session_by_name(b"s0"), None);
    let closed: Vec<PaneId> = out
        .requests()
        .iter()
        .filter_map(|request| match request.kind {
            RequestKind::ClosePane { pane } => Some(pane),
            _ => None,
        })
        .collect();
    assert_eq!(closed, vec![first, PaneId::new(1)]);
    assert_ne!(out.deadline(), Some(1_040));
}

#[test]
fn guarded_display_message_needs_only_the_guard_request_slots() {
    let (mut engine, _) = setup_two_pane_session();
    let mut connect = Output::new();
    engine.submit(
        1_040,
        Input::ClientConnected {
            name: b"ctrl",
            tty: b"/dev/pts/1",
            kind: ClientKind::Control,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut connect,
    );
    let client = match connect.replies().first().map(|reply| &reply.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("control client did not connect: {other:?}"),
    };
    let mut out = fill_ordinary_output(2);
    engine.submit(
        1_050,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-c", b"ctrl", b"same client"],
        },
        &mut out,
    );
    assert_eq!(out.requests().len(), OUTPUT_REQUESTS_MAX);
    assert_eq!(out.dropped_requests(), 0);
    assert_eq!(
        out.replies()[0].kind,
        ReplyKind::Ok {
            lines: vec![b"%message same client".to_vec()]
        }
    );
}

fn connect_terminal_on_s0(engine: &mut Engine, now_ms: u64) {
    let mut out = Output::new();
    engine.submit(
        now_ms,
        Input::ClientConnected {
            name: b"term0",
            tty: b"/dev/pts/1",
            kind: crate::io::ClientKind::Terminal,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: crate::io::TerminalFeatures::UTF8,
            peer: crate::io::ClientPeer::ServerOwner,
        },
        &mut out,
    );
}

#[test]
fn refused_async_chooser_open_preserves_tree_mode_id() {
    let (mut engine, pane0) = setup_two_pane_session();
    connect_terminal_on_s0(&mut engine, 1_040);
    assert_eq!(engine.stores.modes.next_tree_mode_id(), 1);
    let mut output = Output::new();
    engine.submit(
        1_050,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[
                b"choose-tree",
                b"-Z",
                b"-t",
                b"%0",
                b"-F",
                b"#{pane_id}:#{history_all_bytes}",
            ],
        },
        &mut output,
    );
    let fact_req = output
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }).then_some(r.id))
        .unwrap();
    assert_eq!(engine.stores.modes.next_tree_mode_id(), 1);

    let mut full_out = fill_ordinary_output(0);
    let answers = [crate::io::PaneFactAnswer {
        query: crate::io::PaneFactQueryRef {
            pane: pane0,
            kind: crate::io::PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: crate::io::PaneFactAnswerValue::Bytes(b"42"),
    }];
    engine.submit(
        1_060,
        Input::Completion {
            request: fact_req,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        &mut full_out,
    );
    assert_eq!(
        full_out
            .replies()
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![&ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        }]
    );
    assert_eq!(full_out.dropped_requests(), 0);
    assert!(full_out.differences().is_empty());
    assert!(engine.pane_tree_snapshot(pane0, 80, 23).is_none());
    assert_eq!(engine.stores.modes.next_tree_mode_id(), 1);
    engine.check_invariants().unwrap();
}

fn start_client_source_file_to_read(
    engine: &mut Engine,
    now_ms: &mut u64,
    client: ClientId,
    path: &[u8],
    output: &mut Output,
) -> RequestId {
    output.clear();
    *now_ms += 10;
    engine.submit(
        *now_ms,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[b"source-file", path],
        },
        output,
    );
    let glob_req = output
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::GlobPaths { .. }).then_some(r.id))
        .unwrap();
    assert_eq!(engine.stores.source_depth(Some(client)), 0);
    output.clear();
    *now_ms += 10;
    engine.submit(
        *now_ms,
        Input::Completion {
            request: glob_req,
            outcome: CompletionOutcome::GlobMatched { paths: &[path] },
        },
        output,
    );
    let read_req = output
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::ReadFile { .. }).then_some(r.id))
        .unwrap();
    assert_eq!(engine.stores.source_depth(Some(client)), 0);
    read_req
}

fn drive_client_source_file(
    engine: &mut Engine,
    now_ms: &mut u64,
    client: ClientId,
    path: &[u8],
    contents: &[u8],
    output: &mut Output,
) {
    let read_req = start_client_source_file_to_read(engine, now_ms, client, path, output);
    output.clear();
    *now_ms += 10;
    engine.submit(
        *now_ms,
        Input::Completion {
            request: read_req,
            outcome: CompletionOutcome::FileRead { contents },
        },
        output,
    );
}

fn fill_client_queue_to_limit(
    engine: &mut Engine,
    now_ms: &mut u64,
    client: ClientId,
    output: &mut Output,
) -> usize {
    let queue_limit = usize::try_from(engine.state().limits().queue_depth).unwrap();
    for _ in 0..queue_limit {
        output.clear();
        *now_ms += 1;
        engine.submit(
            *now_ms,
            Input::Command {
                client: Some(client),
                caller: Caller::empty(),
                arguments: &[b"set-option", b"-g", b"@fill", b"1"],
            },
            output,
        );
        assert!(output.replies().is_empty());
    }
    assert_eq!(engine.total_queued(), queue_limit);
    queue_limit
}

#[test]
fn source_file_rejected_insertion_restores_depth_and_recovers() {
    let (mut engine, _pane0) = setup_two_pane_session();
    connect_terminal_on_s0(&mut engine, 1_040);
    let client = ClientId::new(0);
    assert_eq!(engine.stores.source_depth(Some(client)), 0);

    let mut output = Output::new();
    let mut now_ms = 1_040;
    let read_req =
        start_client_source_file_to_read(&mut engine, &mut now_ms, client, b"/a.conf", &mut output);
    let queue_limit = fill_client_queue_to_limit(&mut engine, &mut now_ms, client, &mut output);

    output.clear();
    now_ms += 10;
    engine.submit(
        now_ms,
        Input::Completion {
            request: read_req,
            outcome: CompletionOutcome::FileRead {
                contents: b"set-option -g @sourced ok\n",
            },
        },
        &mut output,
    );
    assert_eq!(output.replies().len(), queue_limit + 1);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Error {
            message: b"command queue full".to_vec(),
        }
    );
    assert_eq!(engine.stores.source_depth(Some(client)), 0);
    let global_sess = multiplexer_options::Node::GlobalSession;
    assert!(engine.options().get(global_sess, b"@sourced").is_none());

    drive_client_source_file(
        &mut engine,
        &mut now_ms,
        client,
        b"/a.conf",
        b"set-option -g @sourced ok\n",
        &mut output,
    );
    assert_eq!(
        output.replies().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![
            &ReplyKind::Ok { lines: Vec::new() },
            &ReplyKind::Ok { lines: Vec::new() },
        ]
    );
    assert_eq!(engine.stores.source_depth(Some(client)), 0);
    let (_, entry) = engine.options().get(global_sess, b"@sourced").unwrap();
    assert_eq!(
        entry.value,
        multiplexer_options::OptionValue::Scalar(multiplexer_options::ScalarValue::String(
            b"ok".to_vec()
        ))
    );
    engine.check_invariants().unwrap();
}

#[test]
fn source_file_closing_callback_at_step_limit_restores_depth() {
    let (mut engine, _pane0) = setup_two_pane_session();
    connect_terminal_on_s0(&mut engine, 1_040);
    let client = ClientId::new(0);
    assert_eq!(engine.stores.source_depth(Some(client)), 0);

    let mut output = Output::new();
    let mut now_ms = 1_040;
    engine.submit(
        now_ms,
        cmd(&[b"wait-for", b"-L", b"exhaust_gate"]),
        &mut output,
    );
    assert_eq!(
        output.replies().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![&ReplyKind::Ok { lines: Vec::new() }]
    );

    drive_client_source_file(
        &mut engine,
        &mut now_ms,
        client,
        b"/a.conf",
        b"wait-for -L exhaust_gate\n",
        &mut output,
    );
    assert_eq!(engine.stores.source_depth(Some(client)), 1);
    assert_eq!(engine.total_queued(), 2);

    hooks::cancel_client_waits(&mut engine.stores.hooks, client);
    let key = QueueKey::Client(client);
    engine.queues.set_wait(key, QueueWait::Idle);
    for _ in 0..QUEUE_DRAIN_STEPS_MAX {
        engine.queues.push_back(
            QueueKey::Global,
            QueueItem {
                id: None,
                group: 0,
                queue_client: QueueClient::None,
                source: CommandSource::Other,
                body: QueueItemBody::MouseEvent {
                    event: RawMouseEvent {
                        x: 0,
                        y: 0,
                        kind: crate::io::MouseEventKind::Move,
                        modifiers: crate::io::MouseModifiers::NONE,
                        encoding: crate::io::MouseEncoding::Sgr,
                    },
                    last: LastMouseState {
                        x: 0,
                        y: 0,
                        buttons: 0,
                    },
                    delivery: KeyDelivery::NotOffered,
                },
            },
        );
    }
    assert_eq!(engine.total_queued(), QUEUE_DRAIN_STEPS_MAX + 1);

    output.clear();
    now_ms += 10;
    engine.drain_queues(now_ms, &mut output);
    assert_eq!(
        output.replies(),
        &[Reply {
            command: None,
            kind: ReplyKind::Error {
                message: b"command queue exhausted".to_vec(),
            },
        }]
    );
    assert_eq!(engine.stores.source_depth(Some(client)), 0);
    assert_eq!(engine.total_queued(), 0);
    engine.check_invariants().unwrap();
}
