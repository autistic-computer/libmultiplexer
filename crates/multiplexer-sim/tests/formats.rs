use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, ClientViewBuffer, CompletionOutcome, Difference, Engine,
    EngineStartup, FORMAT_JOB_LINE_BYTES_MAX, FORMAT_JOB_OUTPUT_BYTES_MAX,
    FORMAT_JOB_TIDY_INTERVAL_MS, FormatTarget, Input, JobOutputMode, KeyCode, Output, PaneFact,
    PaneFactQuery, PaneFactQueryKind, PaneSearchCase, PaneSearchMatch, RedrawScope, ReplyKind,
    RequestKind, TerminalFeatures,
};
use multiplexer_sim::{ClientAction, OwnedPaneFactValue, Sim};
use multiplexer_state::{ClientId, Limits, PaneId, SessionId};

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

fn ok_lines(sim: &mut Sim, args: &[&str]) -> Vec<Vec<u8>> {
    let outcome = sim.run_strs(args);
    match outcome.reply.kind {
        ReplyKind::Ok { lines } => lines,
        other => panic!("expected Ok for {args:?}, got {other:?}"),
    }
}

#[test]
fn conditional_and_comparison_formats_expand_exact_output() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert!(
        ok_lines(
            &mut sim,
            &["new-session", "-d", "-s", "work", "-n", "main", "cat", "-"]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["new-window", "-d", "-t", "work:1", "-n", "logs", "cat", "-"]
        )
        .is_empty()
    );

    let cond = ok_lines(
        &mut sim,
        &[
            "display-message",
            "-p",
            "#{?#{==:#{session_windows},2},two,other}|#{?#{==:#{session_windows},1},one,many}",
        ],
    );
    assert_eq!(cond, vec![b"two|many".to_vec()]);

    let cmp = ok_lines(
        &mut sim,
        &[
            "display-message",
            "-p",
            "#{==:3,3}|#{!=:3,4}|#{<:a,b}|#{>:b,a}|#{<=:a,a}|#{>=:b,a}|#{&&:1,#{!:#{l:0}}}|#{||:0,1}",
        ],
    );
    assert_eq!(cmp, vec![b"1|1|1|1|1|1|1|1".to_vec()]);
}

#[test]
fn nested_window_loop_inside_session_loop_expands_exact_output() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert!(
        ok_lines(
            &mut sim,
            &["new-session", "-d", "-s", "alpha", "-n", "main", "cat", "-"]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &[
                "new-window",
                "-d",
                "-t",
                "alpha:1",
                "-n",
                "logs",
                "cat",
                "-"
            ]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["new-session", "-d", "-s", "beta", "-n", "shell", "cat", "-"]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["new-window", "-d", "-t", "beta:2", "-n", "db", "cat", "-"]
        )
        .is_empty()
    );

    let nested = ok_lines(
        &mut sim,
        &[
            "display-message",
            "-p",
            "#{S:#{session_name}[#{W:#{window_index}:#{window_name};,+#{window_index}:#{window_name};}]}",
        ],
    );
    assert_eq!(
        nested,
        vec![b"alpha[+0:main;1:logs;]beta[+0:shell;2:db;]".to_vec()]
    );
}

#[test]
fn options_user_options_nested_option_format_and_truncation_with_padding() {
    let startup = EngineStartup {
        shell: b"/bin/zsh".to_vec(),
        editor: None,
        time_zone: None,
        global_environment: vec![b"TZ=UTC".to_vec(), b"GREETING=hi".to_vec()],
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    assert!(
        ok_lines(
            &mut sim,
            &[
                "new-session",
                "-d",
                "-s",
                "work",
                "-n",
                "abcdefgh",
                "cat",
                "-"
            ]
        )
        .is_empty()
    );

    let by_name = ok_lines(
        &mut sim,
        &[
            "display-message",
            "-p",
            "#{default-shell}|#{base-index}|#{escape-time}|#{exit-empty}|#{GREETING}",
        ],
    );
    assert_eq!(by_name, vec![b"/bin/zsh|0|10|1|hi".to_vec()]);

    let user_opt = ok_lines(
        &mut sim,
        &[
            "display-message",
            "-p",
            "[#{@unset_opt}]#{?@unset_opt,set,unset}",
        ],
    );
    assert_eq!(user_opt, vec![b"[]unset".to_vec()]);

    let trunc_pad = ok_lines(
        &mut sim,
        &[
            "display-message",
            "-p",
            "[#{=4;p6:window_name}][#{=/4/...;p9:window_name}][#{=-3;p-5:window_name}]",
        ],
    );
    assert_eq!(trunc_pad, vec![b"[abcd  ][abcd...  ][  fgh]".to_vec()]);

    let utf8_width = ok_lines(
        &mut sim,
        &[
            "list-windows",
            "-t",
            "work",
            "-F",
            "#{w;l:é界}|#{=2;l:é界}|#{p4;l:é界}",
        ],
    );
    assert_eq!(utf8_width, vec!["3|é|é界 ".as_bytes().to_vec()]);

    let stored_fmt = ok_lines(
        &mut sim,
        &[
            "display-message",
            "-p",
            "#{status-left}|#{E:status-left}|#{T:status-left}",
        ],
    );
    assert_eq!(
        stored_fmt,
        vec![b"[#{session_name}] |[work] |[work] ".to_vec()]
    );

    sim.set_job(b"echo nope".to_vec(), 0, b"first\nsecond\n".to_vec());
    assert_eq!(
        ok_lines(&mut sim, &["display-message", "-p", "#(echo nope)"]),
        vec![Vec::<u8>::new()]
    );
    assert_eq!(sim.ran_jobs(), &[b"echo nope".to_vec()]);
    assert_eq!(
        ok_lines(&mut sim, &["display-message", "-p", "#(echo nope)"]),
        vec![b"second".to_vec()]
    );

    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::PaneSearch {
                pattern: b"needle".to_vec(),
                matching: PaneSearchMatch::Glob,
                case: PaneSearchCase::Sensitive,
            },
        },
        OwnedPaneFactValue::Search {
            matched_row: Some(4),
        },
    );
    assert_eq!(
        ok_lines(&mut sim, &["display-message", "-p", "#{C:needle}"]),
        vec![b"5".to_vec()]
    );
    assert_eq!(
        ok_lines(&mut sim, &["display-message", "-p", "#{C:absent}"]),
        vec![b"0".to_vec()]
    );
}

#[test]
fn floating_point_arithmetic_and_activity_or_zindex_sorts() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = ok_lines(
        &mut sim,
        &[
            "new-session",
            "-d",
            "-s",
            "rl",
            "-n",
            "first",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-",
        ],
    );
    sim.advance_ms(2_000);
    let _ = ok_lines(
        &mut sim,
        &["new-window", "-d", "-t", "rl:1", "-n", "second", "cat", "-"],
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "rl:0",
                "#{e|+|f|2:1.5,2.25}|#{W/t:#{window_name};}"
            ]
        ),
        vec![b"3.75|second;first;".to_vec()]
    );
    let _ = ok_lines(
        &mut sim,
        &[
            "new-pane", "-t", "rl:0.0", "-x", "20", "-y", "6", "cat", "-",
        ],
    );
    let _ = ok_lines(
        &mut sim,
        &[
            "new-pane", "-t", "rl:0.0", "-x", "20", "-y", "6", "cat", "-",
        ],
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "rl:0",
                "#{P/z:#{pane_id}}|#{P/zr:#{pane_id}}"
            ]
        ),
        vec![b"%3%2%0|%0%2%3".to_vec()]
    );
}

#[test]
fn activity_time_loops_follow_pane_output_and_client_input() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = ok_lines(
        &mut sim,
        &["new-session", "-d", "-s", "a", "-n", "w0", "cat"],
    );
    sim.advance_ms(1_000);
    let _ = ok_lines(
        &mut sim,
        &["new-window", "-d", "-t", "a:1", "-n", "w1", "cat"],
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "a:0", "#{W/t:#I}"]
        ),
        vec![b"10".to_vec()]
    );

    sim.advance_ms(1_000);
    let output_ms = sim.now_ms();
    let _ = sim.submit_input(Input::PaneActivity {
        pane: PaneId::new(0),
        last_output_ms: output_ms,
    });
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "a:0", "#{W/t:#I}"]
        ),
        vec![b"01".to_vec()]
    );

    sim.advance_ms(1_000);
    let _ = ok_lines(
        &mut sim,
        &["new-session", "-d", "-s", "b", "-n", "bw0", "cat"],
    );
    let ca_step = sim.submit_input(Input::ClientConnected {
        name: b"ca",
        tty: b"/dev/ttys1",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let ReplyKind::ClientConnected { client: ca } = ca_step.replies[0].kind else {
        panic!("expected ClientConnected");
    };
    sim.advance_ms(1_000);
    let _ = sim.submit_input(Input::ClientConnected {
        name: b"cb",
        tty: b"/dev/ttys2",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(1)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "#{S/t:#S}|#{L/t:#{client_name}}"]
        ),
        vec![b"ba|cbca".to_vec()]
    );

    sim.advance_ms(1_000);
    let _ = sim.send_key(ca, KeyCode::from_literal(b'x'));
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "#{S/t:#S}|#{L/t:#{client_name}}"]
        ),
        vec![b"ab|cacb".to_vec()]
    );

    let _ = ok_lines(&mut sim, &["split-window", "-t", "a:0", "cat"]);
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-panes",
                "-t",
                "a:0",
                "-O",
                "activity",
                "-F",
                "#{pane_id}"
            ]
        ),
        vec![b"%0".to_vec(), b"%3".to_vec()]
    );
    let _ = ok_lines(&mut sim, &["select-pane", "-t", "%0"]);
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-panes",
                "-t",
                "a:0",
                "-O",
                "activity",
                "-F",
                "#{pane_id}"
            ]
        ),
        vec![b"%3".to_vec(), b"%0".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "a:0", "#{P/t:#{pane_id}}"]
        ),
        vec![b"%0%3".to_vec()]
    );
}

#[test]
fn format_jobs_lifecycle_rate_limit_redraw_tidy_nojobs_and_limits() {
    let startup = EngineStartup {
        time_zone: Some(b"UTC".to_vec()),
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    let _ = ok_lines(&mut sim, &["new-session", "-d", "-s", "fj", "cat", "-"]);
    let attach_ms = sim.now_ms();
    let step = sim.submit_input(Input::ClientConnected {
        name: b"c0",
        tty: b"/dev/pts/0",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let client = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    assert_eq!(sim.engine().deadline(), Some(attach_ms + 15_000));

    sim.hold_jobs(true);
    let _ = ok_lines(&mut sim, &["set-option", "-g", "status-left-length", "40"]);
    let _ = ok_lines(
        &mut sim,
        &["set-option", "-g", "status-left", "#(echo status-job)"],
    );
    let mut view = ClientViewBuffer::new();
    let _ = sim
        .build_client_view_with_requests(client, &mut view)
        .unwrap();
    assert_eq!(sim.held_requests().len(), 1);
    let req_id = sim.held_requests()[0].id;
    assert!(matches!(
        &sim.held_requests()[0].kind,
        RequestKind::RunJob { command, .. } if command == b"echo status-job"
    ));
    let status_due = sim
        .engine()
        .deadline()
        .expect("status interval timer armed while client attached");
    assert_eq!(status_due, attach_ms + 15_000);

    let done = sim.complete_held(
        req_id,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"first\nready-now\n",
        },
    );
    assert!(done.client_actions.contains(&ClientAction::Redraw {
        client,
        scope: RedrawScope::Status,
    }));

    let before_jobs = sim.ran_jobs().len();
    let _ = sim
        .build_client_view_with_requests(client, &mut view)
        .unwrap();
    assert_eq!(sim.ran_jobs().len(), before_jobs);

    sim.advance_ms(1_500);
    let _ = sim
        .build_client_view_with_requests(client, &mut view)
        .unwrap();
    assert_eq!(sim.ran_jobs().len(), before_jobs + 1);
    let second_req = sim.held_requests()[0].id;
    let _ = sim.complete_held(
        second_req,
        CompletionOutcome::Failed {
            reason: b"spawn err",
        },
    );
    let _ = sim
        .build_client_view_with_requests(client, &mut view)
        .unwrap();
    let mut status_text = Vec::new();
    for span in view.status_lines()[0].span_views() {
        status_text.extend_from_slice(span.text);
    }
    assert!(
        status_text
            .windows(b"<'echo status-job' didn't start>".len())
            .any(|w| w == b"<'echo status-job' didn't start>"),
        "expected didn't start in status: {:?}",
        String::from_utf8_lossy(&status_text)
    );

    let _ = sim.submit_input(Input::ClientDisconnected { client });
    assert_eq!(sim.engine().deadline(), Some(FORMAT_JOB_TIDY_INTERVAL_MS));
    assert_eq!(sim.ran_jobs().len(), before_jobs + 1);

    let cli_step = sim.run_strs(&["display-message", "-p", "#(echo slow)"]);
    assert_eq!(
        cli_step.reply.kind,
        ReplyKind::Ok {
            lines: vec![Vec::new()]
        }
    );
    let slow_req = sim.held_requests().last().unwrap().id;
    sim.advance_ms(2_500);
    let not_ready = sim.run_strs(&["display-message", "-p", "#(echo slow)"]);
    assert_eq!(
        not_ready.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"<'echo slow' not ready>".to_vec()]
        }
    );
    let oversized = vec![b'x'; FORMAT_JOB_OUTPUT_BYTES_MAX + 1];
    let over_step = sim.complete_held(
        slow_req,
        CompletionOutcome::JobFinished {
            status: 0,
            output: &oversized,
        },
    );
    assert!(matches!(
        over_step.replies.first().map(|r| &r.kind),
        Some(ReplyKind::Error { message }) if message.starts_with(b"format job output too large")
    ));

    sim.hold_jobs(false);
    sim.set_job(b"echo fj".to_vec(), 0, b"val-fj\n".to_vec());
    sim.set_job(b"echo fj2".to_vec(), 0, b"val-fj2\n".to_vec());
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "#(echo #{session_name})"]
        ),
        vec![Vec::<u8>::new()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "#(echo #{session_name})"]
        ),
        vec![b"val-fj".to_vec()]
    );
    let _ = ok_lines(&mut sim, &["rename-session", "-t", "fj", "fj2"]);
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "#(echo #{session_name})"]
        ),
        vec![b"val-fj".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "#(echo #{session_name})"]
        ),
        vec![b"val-fj2".to_vec()]
    );

    let before_nojobs = sim.ran_jobs().len();
    let _ = sim.run_text(b"%if '#(echo blocked-if)'\nset-option -g @if_ran yes\n%endif\n");
    assert_eq!(sim.ran_jobs().len(), before_nojobs);
    let _ = ok_lines(
        &mut sim,
        &["display-message", "-p", "#(echo outer #(echo inner))"],
    );
    assert!(!sim.ran_jobs().iter().any(|cmd| cmd == b"echo inner"));
    let mut stateless_out = Vec::new();
    let _ = sim
        .engine()
        .expand_format_with_facts(
            sim.now_ms(),
            b"#(echo stateless)",
            FormatTarget::empty(),
            &[],
            &mut stateless_out,
        )
        .unwrap();
    assert_eq!(stateless_out, b"");
    assert!(!sim.ran_jobs().iter().any(|cmd| cmd == b"echo stateless"));

    let _ = sim.run_list_as(
        None,
        Caller::empty(),
        &[
            b"set-option",
            b"-g",
            b"-F",
            b"@stored_job",
            b"#(echo store)",
        ],
    );
    assert_eq!(
        ok_lines(&mut sim, &["show-options", "-gv", "@stored_job"]),
        vec![Vec::<u8>::new()]
    );

    sim.advance_ms(FORMAT_JOB_TIDY_INTERVAL_MS + 5_000);
    let tidy_time = sim.now_ms();
    let _ = sim.submit_input(Input::Deadline);
    assert_eq!(
        sim.engine().deadline(),
        Some(tidy_time + FORMAT_JOB_TIDY_INTERVAL_MS)
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "#(echo #{session_name})"]
        ),
        vec![Vec::<u8>::new()]
    );
}

#[test]
fn display_message_verbose_preserves_trace_across_fact_resume_and_logs_search_and_job() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = ok_lines(&mut sim, &["new-session", "-d", "-s", "tr", "cat", "-"]);
    let _ = sim.set_pane_fact(PaneId::new(0), PaneFact::CursorCharacter(Some(b"Q")));
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::PaneSearch {
                pattern: b"hit".to_vec(),
                matching: PaneSearchMatch::Glob,
                case: PaneSearchCase::Sensitive,
            },
        },
        OwnedPaneFactValue::Search {
            matched_row: Some(1),
        },
    );
    sim.set_job(b"echo tr".to_vec(), 0, b"tr-out\n".to_vec());
    let _ = ok_lines(&mut sim, &["display-message", "-p", "#(echo tr)"]);

    let lines = ok_lines(
        &mut sim,
        &[
            "display-message",
            "-v",
            "-p",
            "#{session_name}|#{cursor_character}|#{C:hit}|#(echo tr)",
        ],
    );
    let session_hits = lines
        .iter()
        .filter(|line| line.as_slice() == b"# format 'session_name' found: tr")
        .count();
    assert_eq!(
        session_hits, 1,
        "trace must not duplicate pre-stop lines: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line == b"# search 'hit' pane %0"),
        "missing search trace line: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line == b"# #() result: tr-out"),
        "missing job trace line: {lines:?}"
    );
    assert_eq!(lines.last().unwrap(), b"tr|Q|2|tr-out");
    let _ = ClientId::new(0);
}

#[test]
fn pane_search_last_c_flag_wins_and_expand_format_with_facts_is_readonly_with_time() {
    let startup = EngineStartup {
        time_zone: Some(b"UTC-2".to_vec()),
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    sim.advance_ms(3_600_000);
    let _ = ok_lines(&mut sim, &["new-session", "-d", "-s", "a5", "cat", "-"]);

    let q_ci_cr = PaneFactQuery {
        pane: PaneId::new(0),
        kind: PaneFactQueryKind::PaneSearch {
            pattern: b"abc".to_vec(),
            matching: PaneSearchMatch::Regex,
            case: PaneSearchCase::Sensitive,
        },
    };
    let q_cr_ci = PaneFactQuery {
        pane: PaneId::new(0),
        kind: PaneFactQueryKind::PaneSearch {
            pattern: b"abc".to_vec(),
            matching: PaneSearchMatch::Glob,
            case: PaneSearchCase::Insensitive,
        },
    };
    sim.set_pane_fact_answer(
        q_ci_cr.clone(),
        OwnedPaneFactValue::Search { matched_row: None },
    );
    sim.set_pane_fact_answer(
        q_cr_ci.clone(),
        OwnedPaneFactValue::Search {
            matched_row: Some(0),
        },
    );

    let before = sim.fact_queries().len();
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "%0",
                "#{Ci;Cr:abc}|#{Cr;Ci:abc}|#{Ci:abc}"
            ]
        ),
        vec![b"0|1|1".to_vec()]
    );
    let queried: Vec<&PaneFactQuery> = sim.fact_queries()[before..].iter().flatten().collect();
    assert_eq!(queried, vec![&q_ci_cr, &q_cr_ci]);

    sim.set_job(b"echo cached".to_vec(), 0, b"saved-out\n".to_vec());
    let _ = ok_lines(&mut sim, &["display-message", "-p", "#(echo cached)"]);
    let jobs_before = sim.ran_jobs().len();
    let mut out = Vec::new();
    let target = FormatTarget::from_defaults(
        sim.engine().state(),
        Some(SessionId::new(0)),
        Some(0),
        Some(PaneId::new(0)),
    );
    let _ = sim
        .engine()
        .expand_format_with_facts(
            sim.now_ms(),
            b"#(echo cached)|#(echo never)|%H-%M",
            target,
            &[],
            &mut out,
        )
        .unwrap();
    assert_eq!(out, b"saved-out||03-00");
    assert_eq!(sim.ran_jobs().len(), jobs_before);
}

#[test]
fn format_job_eol_any_matches_tmux_evbuffer_readline() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = ok_lines(&mut sim, &["new-session", "-d", "-s", "b1", "cat", "-"]);
    sim.set_job(b"j1".to_vec(), 0, b"one\n\n".to_vec());
    sim.set_job(b"j2".to_vec(), 0, b"a\r\nb\n\n\n".to_vec());
    sim.set_job(b"j3".to_vec(), 0, b"one\ntwo".to_vec());
    sim.set_job(b"j4".to_vec(), 0, b"\r\n\r".to_vec());

    let _ = ok_lines(
        &mut sim,
        &["display-message", "-p", "#(j1)|#(j2)|#(j3)|#(j4)"],
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "#(j1)|#(j2)|#(j3)|#(j4)"]
        ),
        vec![b"one|b|two|".to_vec()]
    );
}

#[test]
fn format_job_streaming_output_redraws_at_most_once_per_sec_and_handles_tail() {
    let startup = EngineStartup {
        time_zone: Some(b"UTC".to_vec()),
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    sim.advance_ms(10_000);
    let _ = ok_lines(&mut sim, &["new-session", "-d", "-s", "b2", "cat", "-"]);
    let step = sim.submit_input(Input::ClientConnected {
        name: b"c0",
        tty: b"/dev/pts/0",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let client = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    sim.hold_jobs(true);
    let _ = ok_lines(&mut sim, &["set-option", "-g", "status-left-length", "30"]);
    let _ = ok_lines(&mut sim, &["set-option", "-g", "status-left", "#(stream)"]);

    let mut view = ClientViewBuffer::new();
    let _ = sim
        .build_client_view_with_requests(client, &mut view)
        .unwrap();
    assert_eq!(sim.held_requests().len(), 1);
    let req_id = sim.held_requests()[0].id;
    assert!(matches!(
        &sim.held_requests()[0].kind,
        RequestKind::RunJob {
            command,
            output_mode: JobOutputMode::Stream,
            ..
        } if command == b"stream"
    ));

    let same_sec = sim.submit_input(Input::JobOutput {
        request: req_id,
        data: b"first\n",
    });
    assert!(!same_sec.client_actions.contains(&ClientAction::Redraw {
        client,
        scope: RedrawScope::Status,
    }));

    sim.advance_ms(1_500);
    let _ = sim
        .build_client_view_with_requests(client, &mut view)
        .unwrap();
    let mut status_text = Vec::new();
    for span in view.status_lines()[0].span_views() {
        status_text.extend_from_slice(span.text);
    }
    assert!(status_text.starts_with(b"first"));

    let next_sec = sim.submit_input(Input::JobOutput {
        request: req_id,
        data: b"second\n",
    });
    assert!(next_sec.client_actions.contains(&ClientAction::Redraw {
        client,
        scope: RedrawScope::Status,
    }));
    let same_sec_again = sim.submit_input(Input::JobOutput {
        request: req_id,
        data: b"third\n",
    });
    assert!(
        !same_sec_again
            .client_actions
            .contains(&ClientAction::Redraw {
                client,
                scope: RedrawScope::Status,
            })
    );

    let _ = sim.complete_held(
        req_id,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    let mut out = Vec::new();
    let target = FormatTarget {
        client: Some(client),
        ..FormatTarget::empty()
    };
    let _ = sim
        .engine()
        .expand_format_with_facts(sim.now_ms(), b"#(stream)", target, &[], &mut out)
        .unwrap();
    assert_eq!(out, b"third");

    sim.advance_ms(2_000);
    let _ = sim.run_strs(&["display-message", "-p", "#(tail)"]);
    let tail_id = sim.held_requests().last().unwrap().id;
    let _ = sim.submit_input(Input::JobOutput {
        request: tail_id,
        data: b"part",
    });
    let _ = sim.complete_held(
        tail_id,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"ial",
        },
    );
    assert_eq!(
        ok_lines(&mut sim, &["display-message", "-p", "#(tail)"]),
        vec![b"partial".to_vec()]
    );

    let _ = sim.run_strs(&["display-message", "-p", "#(over)"]);
    let over_id = sim.held_requests().last().unwrap().id;
    let half = vec![b'a'; (FORMAT_JOB_LINE_BYTES_MAX / 2) + 1];
    let first_half = sim.submit_input(Input::JobOutput {
        request: over_id,
        data: &half,
    });
    assert!(
        first_half
            .replies
            .iter()
            .all(|r| !matches!(r.kind, ReplyKind::Error { .. }))
    );
    let err_step = sim.submit_input(Input::JobOutput {
        request: over_id,
        data: &half,
    });
    assert!(
        err_step
            .differences
            .contains(&Difference::new("limit.engine.format-job-output"))
    );
    assert_eq!(
        err_step.replies.first().map(|r| &r.kind),
        Some(&ReplyKind::Error {
            message: format!(
                "format job line too large ({} bytes, max {FORMAT_JOB_LINE_BYTES_MAX})",
                half.len() * 2
            )
            .into_bytes(),
        })
    );
}

#[test]
fn format_job_cancels_running_jobs_and_arms_tidy_timer_from_start() {
    let startup = EngineStartup {
        time_zone: Some(b"UTC".to_vec()),
        ..EngineStartup::default()
    };
    let mut engine = Engine::try_new_with_startup(test_limits(), &startup).unwrap();
    let mut out = Output::new();
    engine.submit(
        5_000,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"b3", b"cat", b"-"],
        },
        &mut out,
    );
    let start_req = out.requests()[0].id;
    assert_eq!(out.deadline(), Some(5_000 + FORMAT_JOB_TIDY_INTERVAL_MS));
    out.clear();
    engine.submit(
        5_001,
        Input::Completion {
            request: start_req,
            outcome: CompletionOutcome::Started { pid: 100 },
        },
        &mut out,
    );
    out.clear();

    engine.submit(
        5_002,
        Input::ClientConnected {
            name: b"c0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    let c0 = match out.replies()[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    out.clear();

    engine.submit(
        5_010,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"#(echo #{session_name})"],
        },
        &mut out,
    );
    let job1 = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::RunJob { .. }))
        .unwrap()
        .id;
    out.clear();

    engine.submit(
        5_011,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"rename-session", b"-t", b"b3", b"b3new"],
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        5_012,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"#(echo #{session_name})"],
        },
        &mut out,
    );
    assert!(
        out.requests()
            .iter()
            .any(|r| { r.kind == RequestKind::CancelJob { request: job1 } })
    );
    let job2 = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::RunJob { .. }))
        .unwrap()
        .id;
    out.clear();

    engine.submit(
        5_013,
        Input::JobOutput {
            request: job1,
            data: b"stale\n",
        },
        &mut out,
    );
    engine.submit(
        5_014,
        Input::Completion {
            request: job1,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"stale-done\n",
            },
        },
        &mut out,
    );
    assert!(out.requests().is_empty());
    out.clear();

    engine.submit(
        5_015,
        Input::Command {
            client: Some(c0),
            caller: Caller::empty(),
            arguments: &[b"set-option", b"-g", b"status-left", b"#(echo client-job)"],
        },
        &mut out,
    );
    out.clear();
    let mut view = ClientViewBuffer::new();
    engine
        .build_client_view_with_output(c0, 5_020, &mut view, &mut out)
        .unwrap();
    let cjob = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::RunJob { .. }))
        .unwrap()
        .id;
    out.clear();

    engine.submit(5_025, Input::ClientDisconnected { client: c0 }, &mut out);
    assert!(
        out.requests()
            .iter()
            .any(|r| { r.kind == RequestKind::CancelJob { request: cjob } })
    );
    out.clear();

    let tidy_time = 5_000 + FORMAT_JOB_TIDY_INTERVAL_MS;
    engine.submit(tidy_time, Input::Deadline, &mut out);
    assert!(
        out.requests()
            .iter()
            .any(|r| { r.kind == RequestKind::CancelJob { request: job2 } })
    );
    assert_eq!(
        out.deadline(),
        Some(tidy_time + FORMAT_JOB_TIDY_INTERVAL_MS)
    );
}
