use multiplexer_engine::{
    AlertFlags, Caller, ClientBytesKind, ClientKind, ClientPeer, CompletionOutcome,
    DIFF_WAIT_VERBOSE_LINES_MAX, Difference, HookScope, Input, KeyCode, MonitorSubject, Output,
    PaneExitStatus, PaneFact, PaneFactAnswer, PaneFactAnswerValue, PaneFactQuery,
    PaneFactQueryKind, PaneFactQueryKindRef, PaneFactQueryRef, PaneSearchCase, PaneSearchMatch,
    QUIRK_SET_HOOK_R_CYCLE, QueueHookContext, ReplyKind, RequestKind, TerminalFeatures,
    WAIT_CHANNELS_MAX, WAIT_VERBOSE_LINES_MAX, parse_monitor_subscription,
};
use multiplexer_sim::{OwnedPaneFactValue, ScriptedCopyResult, Sim, StepOutcome};
use multiplexer_state::{ClientId, Limits, PaneId, SessionId, WindowId, find::FindState};

fn new_sim() -> Sim {
    Sim::try_new(Limits {
        sessions: 8,
        windows: 16,
        links: 32,
        panes: 32,
        panes_per_window: 8,
        queue_depth: 64,
    })
    .unwrap()
}

fn opt(sim: &mut Sim, session: Option<SessionId>, window: Option<WindowId>, args: &[&str]) {
    let now = sim.now_ms();
    let raw: Vec<&[u8]> = args.iter().map(|s| s.as_bytes()).collect();
    sim.engine_mut()
        .apply_option_setup(now, session, window, None, &raw)
        .unwrap();
}

fn ok_lines(step: &StepOutcome) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    for reply in &step.replies {
        match &reply.kind {
            ReplyKind::Ok { lines: r } => lines.extend(r.iter().cloned()),
            other => panic!("expected Ok reply, got {other:?}"),
        }
    }
    lines
}

fn connect_client(
    sim: &mut Sim,
    name: &[u8],
    kind: ClientKind,
    session: Option<SessionId>,
) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name,
        tty: b"/dev/ttys0",
        kind,
        session,
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    }
}

fn drain_hook_log(sim: &mut Sim) -> Vec<Vec<u8>> {
    let shown = sim.run_strs(&["show-options", "-gv", "@hlog"]);
    let raw = match shown.reply.kind {
        ReplyKind::Ok { lines } => lines.into_iter().next().unwrap_or_default(),
        _ => Vec::new(),
    };
    let _ = sim.run_strs(&["set-option", "-gu", "@hlog"]);
    raw.split(|&b| b == b'|')
        .filter(|part| !part.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

fn log_cmd(fmt: &str) -> String {
    format!("set-option -gFa @hlog '{fmt}|'")
}

#[test]
fn after_hooks_order_formats_command_error_and_fire_counts() {
    let mut sim = new_sim();
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "after-new-session",
            &log_cmd("after:#{command}:#{hook}:#{hook_flag_s}:#{session_name}"),
        ],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "session-created",
            &log_cmd("created:#{hook}:#{hook_session}:#{hook_session_name}"),
        ],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "after-display-message",
            &log_cmd("dm:#{hook_argument_0}:#{hook_flag_p}"),
        ],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "command-error",
            "display-message -p 'err:#{command}:#{hook}'",
        ],
    );

    let _ = sim.run_list(&[b"new-session", b"-d", b"-s", b"work", b"-n", b"w0", b"cat"]);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"after:new-session:after-new-session:work:work".to_vec(),
            b"created:session-created:$0:work".to_vec(),
        ]
    );
    assert_eq!(
        sim.engine()
            .hooks()
            .fire_record_in(HookScope::GlobalSession, b"after-new-session")
            .fires,
        1
    );
    assert_eq!(
        sim.engine()
            .hooks()
            .fire_record_in(HookScope::GlobalSession, b"session-created")
            .fires,
        1
    );

    opt(
        &mut sim,
        None,
        None,
        &["set-hook", "-g", "after-new-window[4]", &log_cmd("arr4")],
    );
    opt(
        &mut sim,
        None,
        None,
        &["set-hook", "-g", "after-new-window[1]", &log_cmd("arr1")],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "window-created",
            &log_cmd("wcreated:#{hook_window}:#{hook_window_name}"),
        ],
    );
    let step = sim.run_text(b"new-window -d -t work:1 -n w1 cat; display-message -p 'tail'");
    assert_eq!(ok_lines(&step), vec![b"tail".to_vec()]);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"arr1".to_vec(),
            b"arr4".to_vec(),
            b"dm:tail:1".to_vec(),
            b"wcreated:@1:w1".to_vec(),
        ]
    );

    let err_step = sim.run_list(&[b"kill-window", b"-t", b"missing"]);
    assert_eq!(err_step.replies.len(), 2);
    assert_eq!(
        err_step.replies[0].kind,
        ReplyKind::Error {
            message: b"can't find window: missing".to_vec(),
        }
    );
    assert_eq!(
        err_step.replies[1].kind,
        ReplyKind::Ok {
            lines: vec![b"err:kill-window:command-error".to_vec()],
        }
    );
}

#[test]
fn lifecycle_client_and_pane_exit_event_hooks() {
    let mut sim = new_sim();
    let hooks = [
        ("pane-created", "pc:#{hook_pane}:#{hook_pane_command}"),
        ("window-created", "wc:#{hook_window}:#{hook_window_name}"),
        (
            "window-linked",
            "wl:#{hook_session_name}:#{hook_window_index}:#{hook_window}",
        ),
        ("session-created", "sc:#{hook_session}:#{hook_session_name}"),
        (
            "window-unlinked",
            "wu:#{hook_session_name}:#{hook_window_name}",
        ),
        ("window-closed", "wcl:#{hook_window}:#{hook_window_name}"),
        ("session-closed", "scl:#{hook_session_name}"),
        (
            "pane-exited",
            "px:#{hook_pane}:#{hook_exit_status}:#{hook_exit_success}",
        ),
        (
            "pane-died",
            "pd:#{hook_pane}:#{hook_exit_status}:#{hook_exit_success}",
        ),
        ("pane-title-changed", "pt:#{hook_pane}:#{hook_new_title}"),
        ("client-created", "cc:#{hook_client}"),
        ("client-attached", "ca:#{hook_client}:#{hook_session}"),
        (
            "client-session-changed",
            "csc:#{hook_client}:#{hook_new_session}",
        ),
        (
            "client-resized",
            "cr:#{hook_client}:#{hook_old_width}x#{hook_old_height}->#{hook_width}x#{hook_height}",
        ),
        ("client-detached", "cd:#{hook_client}"),
        ("client-closed", "ccl:#{hook_client}"),
        ("@custom", "ext:#{hook}:#{hook_event}"),
    ];
    for (name, fmt) in hooks {
        let cmd = log_cmd(fmt);
        opt(&mut sim, None, None, &["set-hook", "-g", name, &cmd]);
    }

    let _ = sim.run_list(&[b"new-session", b"-d", b"-s", b"s0", b"-n", b"w0", b"cat"]);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"pc:%0:cat".to_vec(),
            b"wc:@0:w0".to_vec(),
            b"wl:s0:0:@0".to_vec(),
            b"sc:$0:s0".to_vec(),
        ]
    );

    let _ = sim.submit_input(Input::PaneFact {
        pane: PaneId::new(0),
        fact: PaneFact::Title(b"vim"),
    });
    assert_eq!(drain_hook_log(&mut sim), vec![b"pt:%0:vim".to_vec()]);

    let c0 = connect_client(&mut sim, b"c0", ClientKind::Terminal, None);
    let _ = drain_hook_log(&mut sim);
    let _ = sim.submit_input(Input::ClientAttached {
        client: c0,
        session: SessionId::new(0),
    });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"csc:c0:$0".to_vec(), b"ca:c0:$0".to_vec()]
    );

    let _ = sim.submit_input(Input::ClientResized {
        client: c0,
        width: 100,
        height: 40,
    });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"cr:c0:80x24->100x40".to_vec()]
    );

    let _ = sim.submit_input(Input::ClientDisconnected { client: c0 });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"cd:c0".to_vec(), b"ccl:c0".to_vec()]
    );

    let _ = sim.submit_input(Input::Event { name: b"@custom" });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"ext:@custom:@custom".to_vec()]
    );

    opt(
        &mut sim,
        None,
        None,
        &["set-window-option", "-g", "remain-on-exit", "on"],
    );
    let _ = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(0),
        status: PaneExitStatus::Exited(7),
    });
    assert_eq!(drain_hook_log(&mut sim), vec![b"pd:%0:7:0".to_vec()]);
    assert_eq!(sim.engine().state().session_count(), 1);

    opt(
        &mut sim,
        None,
        None,
        &["set-window-option", "-g", "remain-on-exit", "off"],
    );
    let _ = sim.run_list(&[b"new-window", b"-d", b"-t", b"s0", b"-n", b"w1", b"cat"]);
    let _ = drain_hook_log(&mut sim);
    let _ = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(1),
        status: PaneExitStatus::Exited(0),
    });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"px:%1:0:1".to_vec(),
            b"wu:s0:w1".to_vec(),
            b"wcl:@1:w1".to_vec(),
        ]
    );

    let _ = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(0),
        status: PaneExitStatus::Exited(0),
    });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"px:%0:0:1".to_vec(),
            b"scl:s0".to_vec(),
            b"wu:s0:w0".to_vec(),
        ]
    );
    assert_eq!(sim.engine().state().session_count(), 0);
}

#[test]
fn hook_monitors_tick_truth_filter_and_target_junk_quirk() {
    let parsed = parse_monitor_subscription(b"@mon:%0junk:#{pane_id}").unwrap();
    assert_eq!(parsed.name, b"@mon");
    assert_eq!(parsed.subject, MonitorSubject::Pane(0));
    assert_eq!(parsed.template, b"#{pane_id}");
    assert_eq!(parsed.to_option_value(), b"@mon:%0:#{pane_id}");

    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-option",
            "-g",
            "@watch",
            &log_cmd("mon:#{hook_last}:#{hook_value}:#{hook_session}"),
        ],
    );
    let spec = parse_monitor_subscription(b"@watch::#{window_name}").unwrap();
    let now = sim.now_ms();
    sim.engine_mut()
        .set_hook_monitor(
            HookScope::GlobalSession,
            spec,
            Some(SessionId::new(0)),
            false,
            now,
        )
        .unwrap();

    sim.advance_ms(1_000);
    let _ = sim.submit_input(Input::Deadline);
    assert!(drain_hook_log(&mut sim).is_empty());
    assert_eq!(
        sim.engine()
            .hooks()
            .monitor_record_in(HookScope::GlobalSession, b"@watch")
            .unwrap()
            .fires,
        0
    );

    let _ = sim.run_strs(&["new-window", "-t", "s0:1", "-n", "w1", "cat"]);
    sim.advance_ms(1_000);
    let _ = sim.submit_input(Input::Deadline);
    assert_eq!(drain_hook_log(&mut sim), vec![b"mon:w0:w1:$0".to_vec()]);
    assert_eq!(
        sim.engine()
            .hooks()
            .monitor_record_in(HookScope::GlobalSession, b"@watch")
            .unwrap()
            .fires,
        1
    );

    sim.advance_ms(1_000);
    let _ = sim.submit_input(Input::Deadline);
    assert!(drain_hook_log(&mut sim).is_empty());
}

#[test]
fn set_hook_r_cycle_fix_stops_recursion_and_records_difference() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    opt(
        &mut sim,
        None,
        None,
        &["set-hook", "-g", "@self", "display-message -p 'ran'"],
    );
    let parent_ctx = QueueHookContext {
        no_hooks: true,
        global_hook: true,
        detached_event: false,
        formats: Vec::new(),
        active_hooks: vec![b"@self".to_vec()],
    };
    let mut output = Output::new();
    let now = sim.now_ms();
    let err = sim
        .engine_mut()
        .run_hook_now(
            now,
            None,
            Caller::empty(),
            FindState::empty(),
            &parent_ctx,
            b"@self",
            &mut output,
        )
        .unwrap_err();
    assert_eq!(err, b"recursive hook: @self");
    assert_eq!(
        output.differences(),
        &[Difference::new(QUIRK_SET_HOOK_R_CYCLE)]
    );

    let after = sim.run_strs(&["display-message", "-p", "#{session_name}"]);
    assert_eq!(
        after.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"s0".to_vec()],
        }
    );
}

#[test]
fn alerts_activity_bell_silence_actions_visuals_and_linked_windows() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "s0:1", "-n", "w1", "cat"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s1", "-n", "other", "cat"]);
    let _ = sim.run_strs(&["link-window", "-d", "-s", "s0:1", "-t", "s1:5"]);

    opt(
        &mut sim,
        None,
        None,
        &["set-window-option", "-g", "monitor-activity", "on"],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "alert-activity",
            &log_cmd("act:#{hook_session}:#{hook_window}:#{hook_window_index}"),
        ],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "alert-bell",
            &log_cmd("bell:#{hook_session}:#{hook_window}:#{hook_window_index}"),
        ],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "alert-silence",
            &log_cmd("sil:#{hook_session}:#{hook_window}:#{hook_window_index}"),
        ],
    );
    opt(
        &mut sim,
        None,
        None,
        &["set-option", "-g", "visual-activity", "both"],
    );
    opt(
        &mut sim,
        None,
        None,
        &["set-option", "-g", "visual-bell", "on"],
    );

    let term_client = connect_client(
        &mut sim,
        b"term0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let _ctrl_client = connect_client(
        &mut sim,
        b"ctrl0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );

    let now = sim.now_ms();
    let act1 = sim.submit_input(Input::PaneActivity {
        pane: PaneId::new(1),
        last_output_ms: now,
    });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"act:$0:@1:1".to_vec(), b"act:$1:@1:5".to_vec()]
    );
    assert_eq!(
        sim.engine()
            .alerts()
            .window_alert_flags(SessionId::new(0), 1),
        AlertFlags::ACTIVITY
    );
    assert_eq!(
        sim.engine()
            .alerts()
            .window_alert_flags(SessionId::new(1), 5),
        AlertFlags::ACTIVITY
    );
    assert_eq!(
        sim.engine().alerts().client_message(term_client),
        Some(b"Activity in window 1".as_slice())
    );
    assert_eq!(act1.client_bytes.len(), 1);
    assert_eq!(act1.client_bytes[0].client, term_client);
    assert_eq!(act1.client_bytes[0].kind, ClientBytesKind::Reply);
    assert_eq!(act1.client_bytes[0].data, vec![0x07]);

    let _ = sim.submit_input(Input::PaneActivity {
        pane: PaneId::new(1),
        last_output_ms: now + 5,
    });
    assert!(drain_hook_log(&mut sim).is_empty());

    let bell1 = sim.submit_input(Input::PaneBell {
        pane: PaneId::new(1),
        last_output_ms: now + 6,
    });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"bell:$0:@1:1".to_vec(), b"bell:$1:@1:5".to_vec()]
    );
    assert!(bell1.client_bytes.is_empty());
    assert_eq!(
        sim.engine().alerts().client_message(term_client),
        Some(b"Bell in window 1".as_slice())
    );
    assert_eq!(
        sim.engine()
            .alerts()
            .format_session_alerts(SessionId::new(0)),
        b"1#!"
    );

    let _ = sim.submit_input(Input::PaneBell {
        pane: PaneId::new(1),
        last_output_ms: now + 7,
    });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"bell:$0:@1:1".to_vec(), b"bell:$1:@1:5".to_vec()]
    );

    opt(
        &mut sim,
        None,
        None,
        &["set-window-option", "-g", "monitor-silence", "2"],
    );
    sim.advance_ms(1_500);
    let _ = sim.submit_input(Input::Deadline);
    assert!(drain_hook_log(&mut sim).is_empty());

    let reset_now = sim.now_ms();
    let _ = sim.submit_input(Input::PaneActivity {
        pane: PaneId::new(1),
        last_output_ms: reset_now,
    });
    sim.advance_ms(1_500);
    let _ = sim.submit_input(Input::Deadline);
    assert!(drain_hook_log(&mut sim).is_empty());

    sim.advance_ms(1_000);
    let _ = sim.submit_input(Input::Deadline);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"sil:$0:@1:1".to_vec(), b"sil:$1:@1:5".to_vec()]
    );
    assert_eq!(
        sim.engine()
            .alerts()
            .format_session_alerts(SessionId::new(0)),
        b"1#!~"
    );

    opt(
        &mut sim,
        None,
        None,
        &["set-option", "-g", "bell-action", "none"],
    );
    let quiet_bell = sim.submit_input(Input::PaneBell {
        pane: PaneId::new(0),
        last_output_ms: sim.now_ms(),
    });
    assert!(ok_lines(&quiet_bell).is_empty());
    assert_eq!(
        sim.engine()
            .alerts()
            .window_alert_flags(SessionId::new(0), 0),
        AlertFlags::NONE
    );
    let _ = sim.run_strs(&["new-window", "-t", "s1:2", "-n", "detached-sel", "cat"]);
    assert_eq!(
        sim.engine()
            .alerts()
            .window_alert_flags(SessionId::new(1), 2),
        AlertFlags::ACTIVITY
    );
}

#[test]
fn wait_for_channels_locks_signal_order_events_disconnect_and_limits() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let _ = sim.run_strs(&["set-hook", "-g", "session-renamed", "wait-for hook_ch"]);
    let hook_wait = sim.run_list(&[b"rename-session", b"-t", b"s0", b"s0_wait"]);
    assert_eq!(
        hook_wait.replies.first().map(|r| &r.kind),
        Some(&ReplyKind::Ok { lines: Vec::new() })
    );
    let wait_msgs = sim.run_strs(&["show-messages"]);
    let ReplyKind::Ok { lines } = wait_msgs.reply.kind else {
        panic!("expected Ok from show-messages");
    };
    assert!(
        lines
            .iter()
            .any(|line| line.ends_with(b"message: not able to wait"))
    );
    let _ = sim.run_strs(&["set-hook", "-g", "session-renamed", "wait-for -L hook_lk"]);
    let hook_lock = sim.run_list(&[b"rename-session", b"-t", b"s0_wait", b"s0"]);
    assert_eq!(
        hook_lock.replies.first().map(|r| &r.kind),
        Some(&ReplyKind::Ok { lines: Vec::new() })
    );
    let lock_msgs = sim.run_strs(&["show-messages"]);
    let ReplyKind::Ok { lines } = lock_msgs.reply.kind else {
        panic!("expected Ok from show-messages");
    };
    assert!(
        lines
            .iter()
            .any(|line| line.ends_with(b"message: not able to lock"))
    );
    let _ = sim.run_strs(&["set-hook", "-gu", "session-renamed"]);

    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    let c1 = connect_client(
        &mut sim,
        b"c1",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );

    let cli_wait = sim.run_text(b"wait-for ch; display-message -p 'cli-woke'");
    assert!(cli_wait.replies.is_empty());
    let cli_signal = sim.run_list(&[b"wait-for", b"-S", b"ch"]);
    assert_eq!(ok_lines(&cli_signal), vec![b"cli-woke".to_vec()]);
    let cli_lock = sim.run_strs(&["wait-for", "-L", "lk"]);
    assert_eq!(cli_lock.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let cli_lock_wait = sim.run_text(b"wait-for -L lk; display-message -p 'cli-relocked'");
    assert!(cli_lock_wait.replies.is_empty());
    let cli_unlock = sim.run_list(&[b"wait-for", b"-U", b"lk"]);
    assert_eq!(ok_lines(&cli_unlock), vec![b"cli-relocked".to_vec()]);
    let cli_unlock2 = sim.run_strs(&["wait-for", "-U", "lk"]);
    assert_eq!(cli_unlock2.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let _ = sim.run_strs(&["wait-for", "-S", "cli_pre"]);
    let cli_fast_wait = sim.run_strs(&["wait-for", "cli_pre"]);
    assert_eq!(
        cli_fast_wait.reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let _ = sim.run_strs(&["wait-for", "-S", "pre"]);
    let fast_wait = sim.run_list_as(Some(c0), Caller::empty(), &[b"wait-for", b"pre"]);
    assert_eq!(fast_wait.replies.len(), 1);
    assert_eq!(
        fast_wait.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let _ = sim.run_strs(&["wait-for", "-S", "dbl"]);
    let _ = sim.run_strs(&["wait-for", "-S", "dbl"]);
    let parked_dbl = sim.run_list_as(Some(c0), Caller::empty(), &[b"wait-for", b"dbl"]);
    assert!(parked_dbl.replies.is_empty());
    let wake_dbl = sim.run_list(&[b"wait-for", b"-w", b"c0", b"dbl"]);
    assert_eq!(wake_dbl.replies.len(), 2);

    let p1 = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"wait-for race; display-message -p 'from-c1'",
    );
    assert!(p1.replies.is_empty());
    let p0 = sim.run_text_as(
        Some(c0),
        Caller::empty(),
        b"wait-for race; display-message -p 'from-c0'",
    );
    assert!(p0.replies.is_empty());

    let listed = sim.run_strs(&["wait-for", "-l", "race"]);
    assert_eq!(
        listed.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"c1".to_vec(), b"c0".to_vec()],
        }
    );

    let signaled = sim.run_list(&[b"wait-for", b"-S", b"race"]);
    assert_eq!(
        ok_lines(&signaled),
        vec![b"from-c0".to_vec(), b"from-c1".to_vec()]
    );

    let got_lock = sim.run_list_as(Some(c0), Caller::empty(), &[b"wait-for", b"-L", b"mx"]);
    assert_eq!(got_lock.replies.len(), 1);
    let wait_lock = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"wait-for -L mx; display-message -p 'c1-locked'",
    );
    assert!(wait_lock.replies.is_empty());
    let unlock1 = sim.run_list(&[b"wait-for", b"-U", b"mx"]);
    assert_eq!(ok_lines(&unlock1), vec![b"c1-locked".to_vec()]);
    let unlock2 = sim.run_list(&[b"wait-for", b"-U", b"mx"]);
    assert_eq!(unlock2.replies.len(), 1);
    let unlock3 = sim.run_strs(&["wait-for", "-U", "mx"]);
    assert_eq!(
        unlock3.reply.kind,
        ReplyKind::Error {
            message: b"channel mx not locked".to_vec(),
        }
    );

    let bad_ev = sim.run_strs(&["wait-for", "-E", "not-an-event"]);
    assert_eq!(
        bad_ev.reply.kind,
        ReplyKind::Error {
            message: b"invalid event: not-an-event".to_vec(),
        }
    );
    let ev_wait = sim.run_text_as(
        Some(c0),
        Caller::empty(),
        b"wait-for -E -v session-created; display-message -p 'ev-done'",
    );
    assert!(ev_wait.replies.is_empty());
    let ev_list = sim.run_strs(&["wait-for", "-E", "-l", "session-created"]);
    assert_eq!(
        ev_list.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"c0".to_vec()],
        }
    );
    let ev_miss = sim.run_strs(&["wait-for", "-E", "-w", "ghost", "session-created"]);
    assert_eq!(
        ev_miss.reply.kind,
        ReplyKind::Error {
            message: b"waiter ghost not found".to_vec(),
        }
    );
    let triggered = sim.run_list(&[b"new-session", b"-d", b"-s", b"s1", b"cat"]);
    assert_eq!(
        ok_lines(&triggered),
        vec![
            b"event=session-created".to_vec(),
            b"session=$1".to_vec(),
            b"ev-done".to_vec(),
        ]
    );

    let ev_filt = sim.run_text_as(
        Some(c0),
        Caller::empty(),
        b"wait-for -E -F '#{session}' session-created; display-message -p 'filt-ok'",
    );
    assert!(ev_filt.replies.is_empty());
    let filt_hit = sim.run_list(&[b"new-session", b"-d", b"-s", b"s2", b"cat"]);
    assert_eq!(ok_lines(&filt_hit), vec![b"filt-ok".to_vec()]);

    let park_before_disc = sim.run_list_as(Some(c1), Caller::empty(), &[b"wait-for", b"gone"]);
    assert!(park_before_disc.replies.is_empty());
    let _ = sim.submit_input(Input::ClientDisconnected { client: c1 });
    let after_disc = sim.run_strs(&["wait-for", "-l", "gone"]);
    assert_eq!(after_disc.reply.kind, ReplyKind::Ok { lines: Vec::new() });

    let mut limit_sim = new_sim();
    for idx in 0..WAIT_CHANNELS_MAX {
        let name = format!("ch{idx}");
        let res = limit_sim.run_strs(&["wait-for", "-S", &name]);
        assert_eq!(res.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    }
    let overflow = limit_sim.run_strs(&["wait-for", "-S", "overflow"]);
    assert_eq!(
        overflow.reply.kind,
        ReplyKind::Error {
            message: format!("too many wait channels (max {WAIT_CHANNELS_MAX})").into_bytes(),
        }
    );
}

#[test]
fn manual_after_hook_early_returns_and_text_key_array_order() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let _ = sim.run_strs(&["split-window", "-d", "-h", "-t", "%0", "cat"]);
    let c0 = connect_client(&mut sim, b"c0", ClientKind::Control, None);

    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "after-select-pane",
            "display-message -p 'sp:#{pane_id}'",
        ],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "after-new-session",
            "display-message -p 'ns:#{session_id}'",
        ],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "after-new-window",
            "display-message -p 'nw:#{window_id}'",
        ],
    );
    opt(
        &mut sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "after-select-window",
            "display-message -p 'sw:#{window_id}'",
        ],
    );

    assert!(ok_lines(&sim.run_list(&[b"select-pane", b"-t", b"%0"])).is_empty());
    assert!(ok_lines(&sim.run_list(&[b"select-pane", b"-t", b"%0", b"-T", b"t0"])).is_empty());
    assert!(ok_lines(&sim.run_list(&[b"select-pane", b"-t", b"%0", b"-m"])).is_empty());
    assert!(ok_lines(&sim.run_list(&[b"select-pane", b"-t", b"%0", b"-M"])).is_empty());
    assert!(ok_lines(&sim.run_list(&[b"select-pane", b"-t", b"%0", b"-d"])).is_empty());
    assert!(ok_lines(&sim.run_list(&[b"select-pane", b"-t", b"%0", b"-e"])).is_empty());
    let switched = sim.run_list(&[b"select-pane", b"-t", b"%1"]);
    assert_eq!(ok_lines(&switched), vec![b"sp:%1".to_vec()]);
    assert!(ok_lines(&sim.run_list(&[b"select-pane", b"-l"])).is_empty());

    let attach_existing = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[b"new-session", b"-A", b"-s", b"s0"],
    );
    assert!(ok_lines(&attach_existing).is_empty());

    let select_existing_win = sim.run_list(&[b"new-window", b"-S", b"-t", b"s0", b"-n", b"w0"]);
    assert!(ok_lines(&select_existing_win).is_empty());

    let same_win = sim.run_list(&[b"select-window", b"-t", b"s0:0"]);
    assert_eq!(ok_lines(&same_win), vec![b"sw:@0".to_vec()]);

    for (key, label) in [
        ("after-display-message[2]", "two"),
        ("after-display-message[z]", "zulu"),
        ("after-display-message[1]", "one"),
        ("after-display-message[a]", "alpha"),
    ] {
        let cmd = format!("display-message -p '{label}'");
        opt(&mut sim, None, None, &["set-hook", "-g", key, &cmd]);
    }
    let dm = sim.run_list(&[b"display-message", b"-p", b"main"]);
    assert_eq!(
        ok_lines(&dm),
        vec![
            b"main".to_vec(),
            b"one".to_vec(),
            b"two".to_vec(),
            b"alpha".to_vec(),
            b"zulu".to_vec(),
        ]
    );
}

#[test]
fn attach_command_client_hooks_and_pane_title_respawn_activity_pass() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s1", "-n", "w1", "cat"]);
    let c0 = connect_client(&mut sim, b"c0", ClientKind::Terminal, None);
    let c1 = connect_client(&mut sim, b"c1", ClientKind::Control, None);

    for (name, fmt) in [
        ("client-attached", "ca:#{hook_client}:#{hook_session}"),
        ("client-detached", "cd:#{hook_client}:#{hook_session}"),
        ("client-closed", "cc:#{hook_client}"),
        (
            "client-session-changed",
            "csc:#{hook_client}:#{hook_old_session}->#{hook_new_session}",
        ),
        ("pane-title-changed", "pt:#{hook_pane}:#{hook_new_title}"),
        (
            "pane-created",
            "pc:#{hook_pane}:#{hook_created_respawn}:#{hook_pane_command}",
        ),
        ("pane-activity", "pa:#{hook_pane}"),
    ] {
        let cmd = log_cmd(fmt);
        opt(&mut sim, None, None, &["set-hook", "-g", name, &cmd]);
    }

    let unattached = connect_client(&mut sim, b"u0", ClientKind::Terminal, None);
    let _ = sim.submit_input(Input::ClientDisconnected { client: unattached });
    assert_eq!(drain_hook_log(&mut sim), vec![b"cc:u0".to_vec()]);

    let _ = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[b"attach-session", b"-t", b"s0"],
    );
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"csc:c0:->$0".to_vec(), b"ca:c0:$0".to_vec()]
    );

    let _ = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[b"attach-session", b"-t", b"s1"],
    );
    assert_eq!(drain_hook_log(&mut sim), vec![b"csc:c0:$0->$1".to_vec()]);

    let _ = sim.run_list_as(Some(c0), Caller::empty(), &[b"switch-client", b"-t", b"s0"]);
    assert_eq!(drain_hook_log(&mut sim), vec![b"csc:c0:$1->$0".to_vec()]);

    let _ = sim.run_list_as(
        Some(c1),
        Caller::empty(),
        &[b"new-session", b"-A", b"-s", b"s0"],
    );
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"csc:c1:->$0".to_vec(), b"ca:c1:$0".to_vec()]
    );

    let _ = sim.run_list(&[b"select-pane", b"-t", b"%0", b"-T", b"editor"]);
    assert_eq!(drain_hook_log(&mut sim), vec![b"pt:%0:editor".to_vec()]);

    let _ = sim.run_list(&[
        b"split-window",
        b"-d",
        b"-h",
        b"-t",
        b"%0",
        b"-T",
        b"sub",
        b"sh",
    ]);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"pc:%2:0:sh".to_vec(), b"pt:%2:sub".to_vec()]
    );

    let _ = sim.run_list(&[b"respawn-pane", b"-k", b"-t", b"%2", b"vim"]);
    assert_eq!(drain_hook_log(&mut sim), vec![b"pc:%2:1:vim".to_vec()]);

    let _ = sim.run_list(&[b"respawn-window", b"-k", b"-t", b"s1:0", b"top"]);
    assert_eq!(drain_hook_log(&mut sim), vec![b"pc:%1:1:top".to_vec()]);

    let now = sim.now_ms();
    let mut act_out = Output::new();
    sim.engine_mut().submit(
        now,
        Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: now,
        },
        &mut act_out,
    );
    assert_eq!(act_out.replies().len(), 1);
    act_out.clear();
    sim.engine_mut().submit(
        now,
        Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: now,
        },
        &mut act_out,
    );
    assert!(act_out.replies().is_empty());
    act_out.clear();
    sim.engine_mut().submit(now, Input::Deadline, &mut act_out);
    act_out.clear();
    sim.engine_mut().submit(
        now,
        Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: now,
        },
        &mut act_out,
    );
    assert_eq!(act_out.replies().len(), 1);
    act_out.clear();
    sim.engine_mut().submit(
        now + 1,
        Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: now + 1,
        },
        &mut act_out,
    );
    assert_eq!(act_out.replies().len(), 1);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"pa:%0".to_vec(), b"pa:%0".to_vec(), b"pa:%0".to_vec()]
    );
}

#[test]
fn multi_pane_exit_and_window_unlinked_pre_removal_target() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let _ = sim.run_strs(&["split-window", "-d", "-h", "-t", "%0", "cat"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "s0", "-n", "w1", "cat"]);
    sim.advance_ms(10);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s1", "-n", "w2", "cat"]);

    for (name, fmt) in [
        ("pane-exited", "px:#{hook_pane}:#{hook_exit_status}"),
        ("pane-died", "pd:#{hook_pane}:#{hook_exit_status}"),
        (
            "pane-resized",
            "pr:#{hook_pane}:#{hook_width}x#{hook_height}",
        ),
        ("window-layout-changed", "wlc:#{hook_window}"),
    ] {
        let cmd = log_cmd(fmt);
        opt(&mut sim, None, None, &["set-hook", "-g", name, &cmd]);
    }
    opt(
        &mut sim,
        Some(SessionId::new(0)),
        None,
        &[
            "set-hook",
            "window-unlinked",
            &log_cmd("s0-wu:#{hook_session}:#{hook_window}:#{hook_window_index}"),
        ],
    );

    opt(
        &mut sim,
        None,
        None,
        &["set-window-option", "-g", "remain-on-exit", "on"],
    );
    let _ = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(1),
        status: PaneExitStatus::Exited(3),
    });
    assert_eq!(drain_hook_log(&mut sim), vec![b"pd:%1:3".to_vec()]);
    assert!(sim.engine().state().pane(PaneId::new(1)).is_some());

    opt(
        &mut sim,
        None,
        None,
        &["set-window-option", "-g", "remain-on-exit", "off"],
    );
    let _ = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(1),
        status: PaneExitStatus::Exited(0),
    });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"px:%1:0".to_vec(),
            b"pr:%0:80x24".to_vec(),
            b"wlc:@0".to_vec(),
        ]
    );
    assert!(sim.engine().state().pane(PaneId::new(1)).is_none());
    assert_eq!(
        sim.engine()
            .state()
            .window(WindowId::new(0))
            .unwrap()
            .pane_count,
        1
    );

    let _ = sim.run_list(&[b"kill-window", b"-t", b"s0:1"]);
    assert_eq!(drain_hook_log(&mut sim), vec![b"s0-wu:$0:@1:1".to_vec()]);
}

#[test]
fn pane_moved_mode_prompt_clipboard_and_client_active_hooks() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let _ = sim.run_strs(&["split-window", "-d", "-h", "-t", "%0", "cat"]);
    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let c1 = connect_client(
        &mut sim,
        b"c1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );

    for (name, fmt) in [
        (
            "pane-moved",
            "pm:#{hook_pane}:#{hook_old_window}:#{hook_old_window_index}->#{hook_new_window}:#{hook_new_window_index}",
        ),
        (
            "pane-mode-entered",
            "pme:#{hook_pane}:#{hook_mode_entered}:#{hook_current_mode}:#{hook_previous_mode}",
        ),
        (
            "pane-mode-exited",
            "pmx:#{hook_pane}:#{hook_mode_entered}:#{hook_current_mode}:#{hook_previous_mode}",
        ),
        (
            "pane-mode-changed",
            "pmc:#{hook_pane}:#{hook_mode_entered}:#{hook_current_mode}:#{hook_previous_mode}",
        ),
        ("pane-prompt-opened", "ppo:#{hook_pane}:#{hook_prompt_type}"),
        ("pane-prompt-closed", "ppc:#{hook_pane}:#{hook_prompt_type}"),
        ("pane-set-clipboard", "psc:#{hook_pane}"),
        ("client-active", "cact:#{hook_client}"),
    ] {
        let cmd = log_cmd(fmt);
        opt(&mut sim, None, None, &["set-hook", "-g", name, &cmd]);
    }

    let _ = sim.run_list(&[b"break-pane", b"-d", b"-s", b"%1", b"-t", b"s0:"]);
    assert_eq!(drain_hook_log(&mut sim), vec![b"pm:%1:@0:0->@1:1".to_vec()]);

    let _ = sim.run_list(&[b"swap-pane", b"-d", b"-s", b"%0", b"-t", b"%1"]);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![b"pm:%0:@0:0->@1:1".to_vec(), b"pm:%1:@1:1->@0:0".to_vec()]
    );

    let _ = sim.run_list(&[b"join-pane", b"-d", b"-s", b"%0", b"-t", b"%1"]);
    assert_eq!(drain_hook_log(&mut sim), vec![b"pm:%0:@1:1->@0:0".to_vec()]);

    let _ = sim.run_list(&[b"copy-mode", b"-t", b"%1"]);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"pme:%1:1:copy-mode:".to_vec(),
            b"pmc:%1:1:copy-mode:".to_vec()
        ]
    );

    let _ = sim.run_strs(&["set-option", "-g", "set-clipboard", "on"]);
    sim.push_copy_result(ScriptedCopyResult {
        exited: true,
        copied: Some(b"hello".to_vec()),
        pipe_command: None,
    });
    let _ = sim.run_list(&[
        b"send-keys",
        b"-t",
        b"%1",
        b"-X",
        b"copy-selection-and-cancel",
    ]);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"psc:%1".to_vec(),
            b"pmx:%1:0::copy-mode".to_vec(),
            b"pmc:%1:0::copy-mode".to_vec(),
        ]
    );

    let _ = sim.run_list_as(Some(c1), Caller::empty(), &[b"choose-tree", b"-t", b"%1"]);
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"pme:%1:1:tree-mode:".to_vec(),
            b"pmc:%1:1:tree-mode:".to_vec()
        ]
    );
    let _ = sim.submit_input(Input::KeyInput {
        client: c1,
        key: KeyCode::from_literal(b'q'),
    });
    assert_eq!(
        drain_hook_log(&mut sim),
        vec![
            b"pmx:%1:0::tree-mode".to_vec(),
            b"pmc:%1:0::tree-mode".to_vec(),
        ]
    );
    let _ = sim.run_list_as(
        Some(c1),
        Caller::empty(),
        &[b"command-prompt", b"-b", b"-P", b"-p", b"(pane)"],
    );
    assert_eq!(drain_hook_log(&mut sim), vec![b"ppo:%1:command".to_vec()]);
    let _ = sim.submit_input(Input::KeyInput {
        client: c1,
        key: KeyCode::from_raw(0x1b),
    });
    assert_eq!(drain_hook_log(&mut sim), vec![b"ppc:%1:command".to_vec()]);

    let _ = sim.submit_input(Input::KeyInput {
        client: c0,
        key: KeyCode::from_literal(b'a'),
    });
    assert_eq!(drain_hook_log(&mut sim), vec![b"cact:c0".to_vec()]);
    let _ = sim.submit_input(Input::ClientResized {
        client: c1,
        width: 90,
        height: 30,
    });
    assert_eq!(drain_hook_log(&mut sim), vec![b"cact:c1".to_vec()]);
    let _ = sim.submit_input(Input::ClientDisconnected { client: c1 });
    assert_eq!(drain_hook_log(&mut sim), vec![b"cact:c0".to_vec()]);
}

#[test]
fn dead_client_wait_for_cleanup_bounds_and_abbreviated_monitor_silence() {
    let mut sim = Sim::try_new(Limits {
        sessions: 4,
        windows: 8,
        links: 16,
        panes: 16,
        panes_per_window: 8,
        queue_depth: 4,
    })
    .unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "s0", "-n", "w1", "cat"]);
    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let c1 = connect_client(
        &mut sim,
        b"c1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );

    let parked = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"wait-for gone; display-message -p 'never'",
    );
    assert!(parked.replies.is_empty());
    let disc = sim.submit_input(Input::ClientDisconnected { client: c1 });
    assert_eq!(disc.replies.len(), 1);
    assert_eq!(disc.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.engine().hooks().parked_count(), 0);
    assert!(sim.engine().hooks().wait_channel_names().is_empty());
    assert_eq!(
        sim.run_strs(&["wait-for", "-l", "gone"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let c2 = connect_client(
        &mut sim,
        b"c2",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let first_park = sim.run_text_as(
        Some(c0),
        Caller::empty(),
        b"wait-for cap; display-message -p a",
    );
    assert!(first_park.replies.is_empty());
    let second_park = sim.run_text_as(
        Some(c2),
        Caller::empty(),
        b"wait-for cap; display-message -p c",
    );
    assert!(second_park.replies.is_empty());
    let over = sim.run_list_as(
        Some(c2),
        Caller::empty(),
        &[b"display-message", b"-p", b"e"],
    );
    assert_eq!(
        over.replies[0].kind,
        ReplyKind::Error {
            message: b"command queue full".to_vec(),
        }
    );
    let _ = sim.run_list(&[b"wait-for", b"-S", b"cap"]);

    let mut verb_sim = new_sim();
    let _ = verb_sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let vc = connect_client(
        &mut verb_sim,
        b"vc",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let _ = verb_sim.run_list_as(
        Some(vc),
        Caller::empty(),
        &[b"wait-for", b"-E", b"-v", b"-F", b"0", b"window-renamed"],
    );
    let mut hit_overflow = false;
    for idx in 0..=WAIT_VERBOSE_LINES_MAX {
        let name = if idx % 2 == 0 {
            b"a".as_slice()
        } else {
            b"b".as_slice()
        };
        let step = verb_sim.run_list(&[b"rename-window", b"-t", b"s0:0", name]);
        if let Some(reply) = step
            .replies
            .iter()
            .find(|r| matches!(r.kind, ReplyKind::Error { .. }))
        {
            assert_eq!(
                reply.kind,
                ReplyKind::Error {
                    message: format!("too many verbose wait lines (max {WAIT_VERBOSE_LINES_MAX})")
                        .into_bytes(),
                }
            );
            assert!(
                step.differences
                    .contains(&Difference::new(DIFF_WAIT_VERBOSE_LINES_MAX))
            );
            hit_overflow = true;
            break;
        }
    }
    assert!(hit_overflow);

    let mut sil_sim = new_sim();
    let _ = sil_sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let _ = sil_sim.run_strs(&["new-window", "-d", "-t", "s0", "-n", "w1", "cat"]);
    let set_cmd = sil_sim.run_strs(&["set-option", "-gw", "monitor-s", "2"]);
    assert_eq!(set_cmd.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    opt(
        &mut sil_sim,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "alert-silence",
            &log_cmd("sil:#{hook_window}"),
        ],
    );
    sil_sim.advance_ms(2_500);
    let _ = sil_sim.submit_input(Input::Deadline);
    assert_eq!(drain_hook_log(&mut sil_sim), vec![b"sil:@1".to_vec()]);

    let mut sil_setup = new_sim();
    let _ = sil_setup.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat"]);
    let _ = sil_setup.run_strs(&["new-window", "-d", "-t", "s0", "-n", "w1", "cat"]);
    opt(
        &mut sil_setup,
        None,
        None,
        &[
            "set-hook",
            "-g",
            "alert-silence",
            &log_cmd("sil:#{hook_window}"),
        ],
    );
    opt(
        &mut sil_setup,
        None,
        None,
        &["set-window-option", "-g", "monitor-s", "2"],
    );
    sil_setup.advance_ms(2_500);
    let _ = sil_setup.submit_input(Input::Deadline);
    assert_eq!(drain_hook_log(&mut sil_setup), vec![b"sil:@1".to_vec()]);
}

#[test]
fn pane_resized_user_hook_target_and_temp_window_created_name() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s0",
        "-n",
        "w0",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "pane-resized",
        "set-option -gF @pr '#{hook_pane}:#{pane_width}x#{pane_height}'",
    ]);
    let _ = sim.run_list(&[b"split-window", b"-d", b"-v", b"-t", b"s0:0.0", b"cat"]);
    assert_eq!(
        ok_lines(&sim.run_list(&[b"show-options", b"-gv", b"@pr"])),
        vec![b"%1:80x11".to_vec()]
    );
    let _ = sim.run_list(&[
        b"new-pane",
        b"-d",
        b"-x",
        b"30",
        b"-y",
        b"8",
        b"-t",
        b"s0:0.0",
        b"cat",
    ]);
    assert_eq!(
        ok_lines(&sim.run_list(&[b"show-options", b"-gv", b"@pr"])),
        vec![b"%2:28x6".to_vec()]
    );
    let _ = sim.run_list(&[
        b"set-hook",
        b"-g",
        b"@ev_u",
        b"set-option -gF @u '#{hook}:#{hook_session_name}:#{hook_pane}'",
    ]);
    let _ = sim.run_list(&[b"set-hook", b"-E", b"-t", b"s0:0.0", b"@ev_u"]);
    assert_eq!(
        ok_lines(&sim.run_list(&[b"show-options", b"-gv", b"@u"])),
        vec![b"@ev_u:s0:%0".to_vec()]
    );
    let _ = sim.run_list(&[
        b"set-hook",
        b"-g",
        b"window-created",
        b"set-option -gF @wc '#{hook_window_name}'",
    ]);
    let _ = sim.run_list(&[b"new-session", b"-d", b"-t", b"s0", b"-s", b"s1"]);
    assert_eq!(
        ok_lines(&sim.run_list(&[b"show-options", b"-gv", b"@wc"])),
        vec![b"sh".to_vec()]
    );
}

#[test]
fn wait_for_event_filter_supports_full_format_expressions() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "init", "cat"]);
    let parked = sim.run_text(
        b"wait-for -E -F '#{==:#{window_name},target}' window-renamed; display-message -p woke",
    );
    assert!(parked.replies.is_empty());
    let miss = sim.run_list(&[b"rename-window", b"-t", b"s0:0", b"other"]);
    assert_eq!(ok_lines(&miss), Vec::<Vec<u8>>::new());
    let hit = sim.run_list(&[b"rename-window", b"-t", b"s0:0", b"target"]);
    assert_eq!(ok_lines(&hit), vec![b"woke".to_vec()]);
}

#[test]
fn wait_for_event_filter_loops_over_the_command_line_caller_environment() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    let filter: &[u8] =
        b"#{==:#{V/c:#{environ_name}=#{environ_value}#{?loop_last_flag,,+}},ALPHA=2+ZED=1}";
    let waiting: [&[u8]; 9] = [
        b"wait-for",
        b"-E",
        b"-F",
        filter,
        b"@ev",
        b";",
        b"display-message",
        b"-p",
        b"woke",
    ];
    let bare = sim.run_list_as(None, Caller::empty(), &waiting);
    assert!(bare.replies.is_empty());
    let environment: [(&[u8], &[u8]); 2] = [(b"ZED", b"1"), (b"ALPHA", b"2")];
    let caller = Caller {
        directory: None,
        home: None,
        environment: &environment,
    };
    let named = sim.run_list_as(None, caller, &waiting);
    assert!(named.replies.is_empty());
    let fired = sim.run_list(&[b"set-hook", b"-E", b"@ev"]);
    assert_eq!(ok_lines(&fired), vec![b"woke".to_vec()]);
}

#[test]
fn select_window_after_hook_comes_from_the_session_a_command_line_caller_would_use() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "dev", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s2", "cat", "-"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "s2:5", "cat", "-"]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-t",
        "s2",
        "-a",
        "after-select-window",
        "display-message -p \"S:#{hook}:#{session_name}:#{window_index}\"",
    ]);
    let selected = sim.run_list(&[b"select-window", b"-t", b"s2:5"]);
    assert_eq!(
        ok_lines(&selected),
        vec![b"S:after-select-window:s2:5".to_vec()]
    );
    let toggled = sim.run_list(&[b"select-window", b"-T", b"-t", b"s2:5"]);
    assert_eq!(
        ok_lines(&toggled),
        vec![b"S:after-select-window:s2:0".to_vec()]
    );
    let other = sim.run_list(&[
        b"select-window",
        b"-t",
        b"dev:0",
        b";",
        b"select-window",
        b"-T",
        b"-t",
        b"s2:0",
    ]);
    assert_eq!(
        ok_lines(&other),
        vec![
            b"S:after-select-window:s2:0".to_vec(),
            b"S:after-select-window:s2:5".to_vec(),
        ]
    );
}

#[test]
fn wait_for_without_client_paths_match_tmux() {
    let mut boot = new_sim();
    boot.set_file(
        b"/boot-wait.conf".to_vec(),
        b"wait-for cfg_ch\nwait-for -L cfg_lk\nwait-for -E session-renamed\n".to_vec(),
    );
    boot.begin_startup_config();
    let boot_step = boot.run_list(&[b"source-file", b"/boot-wait.conf"]);
    let boot_errs: Vec<Vec<u8>> = boot_step
        .replies
        .iter()
        .filter_map(|reply| match &reply.kind {
            ReplyKind::Error { message } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        boot_errs,
        vec![
            b"not able to wait".to_vec(),
            b"not able to lock".to_vec(),
            b"not able to wait".to_vec(),
        ]
    );
    let _ = boot.finish_startup_config();

    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    sim.set_job(b"true".to_vec(), 0, Vec::new());

    let _ = sim.run_text(b"run-shell -b -C { wait-for bg_ch }");
    let _ = sim.run_text(b"run-shell -b -d 0.1 -C { wait-for -L bg_lk }");
    sim.advance_ms(150);
    let _ = sim.submit_input(Input::Deadline);
    let _ = sim.run_text(b"if-shell -b true { wait-for if_ch }");

    let msgs = sim.run_strs(&["show-messages"]).reply.kind;
    let ReplyKind::Ok { lines } = msgs else {
        panic!("expected Ok from show-messages");
    };
    let wait_count = lines
        .iter()
        .filter(|line| line.ends_with(b"message: not able to wait"))
        .count();
    let lock_count = lines
        .iter()
        .filter(|line| line.ends_with(b"message: not able to lock"))
        .count();
    assert_eq!(wait_count, 2);
    assert_eq!(lock_count, 1);

    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "after-rename-session",
        "wait-for after_ch; set-option -g @after_woke yes",
    ]);
    let parked_after = sim.run_list(&[b"rename-session", b"-t", b"s0", b"s1"]);
    assert_eq!(parked_after.replies.len(), 1);
    let _ = sim.run_list(&[b"wait-for", b"-S", b"after_ch"]);
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@after_woke"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"yes".to_vec()],
        }
    );
    let _ = sim.run_strs(&["set-hook", "-gu", "after-rename-session"]);

    let _c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "session-renamed",
        "wait-for attached_ch; set-option -g @attached_woke yes",
    ]);
    let _ = sim.run_list(&[b"rename-session", b"-t", b"s1", b"s2"]);
    assert_eq!(
        sim.run_strs(&["wait-for", "-l", "attached_ch"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![Vec::new()],
        }
    );
    let _ = sim.run_list(&[b"wait-for", b"-S", b"attached_ch"]);
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@attached_woke"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"yes".to_vec()],
        }
    );
}

#[test]
fn async_fact_eval_for_automatic_rename_monitor_and_control_subscription() {
    let mut sim = new_sim();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "init", "cat", "-"]);
    let ctrl = connect_client(
        &mut sim,
        b"ctrl",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    let q_auto = PaneFactQuery {
        pane: PaneId::new(0),
        kind: PaneFactQueryKind::PaneSearch {
            pattern: b"auto".to_vec(),
            matching: PaneSearchMatch::Glob,
            case: PaneSearchCase::Sensitive,
        },
    };
    let q_mon = PaneFactQuery {
        pane: PaneId::new(0),
        kind: PaneFactQueryKind::PaneSearch {
            pattern: b"mon".to_vec(),
            matching: PaneSearchMatch::Glob,
            case: PaneSearchCase::Sensitive,
        },
    };
    let q_sub = PaneFactQuery {
        pane: PaneId::new(0),
        kind: PaneFactQueryKind::PaneSearch {
            pattern: b"sub".to_vec(),
            matching: PaneSearchMatch::Glob,
            case: PaneSearchCase::Sensitive,
        },
    };

    let _ = sim.run_strs(&[
        "set-window-option",
        "-g",
        "automatic-rename-format",
        "ren-#{C:auto}",
    ]);

    let mut out = Output::new();
    let now_before_auto = sim.now_ms();
    sim.engine_mut().submit(
        now_before_auto,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[
                b"set-window-option",
                b"-t",
                b"s0:0",
                b"automatic-rename",
                b"on",
            ],
        },
        &mut out,
    );
    let auto_req = out
        .requests()
        .iter()
        .find(|r| {
            matches!(
                &r.kind,
                RequestKind::QueryPaneFacts { queries } if queries == std::slice::from_ref(&q_auto)
            )
        })
        .expect("automatic rename must query host for missing fact")
        .id;
    out.clear();
    assert_eq!(
        ok_lines(&sim.run_list(&[b"display-message", b"-p", b"-t", b"s0:0", b"#{window_name}"])),
        vec![b"init".to_vec()]
    );
    let ans_auto = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(0),
            kind: PaneFactQueryKindRef::PaneSearch {
                pattern: b"auto",
                matching: PaneSearchMatch::Glob,
                case: PaneSearchCase::Sensitive,
            },
        },
        value: PaneFactAnswerValue::Search {
            matched_row: Some(3),
        },
    }];
    let now_complete = sim.now_ms();
    sim.engine_mut().submit(
        now_complete,
        Input::Completion {
            request: auto_req,
            outcome: CompletionOutcome::PaneFacts { answers: &ans_auto },
        },
        &mut out,
    );
    out.clear();
    assert_eq!(
        ok_lines(&sim.run_list(&[b"display-message", b"-p", b"-t", b"s0:0", b"#{window_name}"])),
        vec![b"ren-4".to_vec()]
    );

    let queries_before_second = sim.fact_queries().len();
    sim.set_pane_fact_answer(
        q_auto.clone(),
        OwnedPaneFactValue::Search {
            matched_row: Some(8),
        },
    );
    let _ = sim.run_strs(&[
        "set-window-option",
        "-g",
        "automatic-rename-format",
        "ren2-#{C:auto}",
    ]);
    let _ = sim.run_strs(&["set-window-option", "-t", "s0:0", "automatic-rename", "on"]);
    assert!(sim.fact_queries().len() > queries_before_second);
    assert_eq!(
        ok_lines(&sim.run_list(&[b"display-message", b"-p", b"-t", b"s0:0", b"#{window_name}"])),
        vec![b"ren2-9".to_vec()]
    );

    opt(
        &mut sim,
        None,
        None,
        &[
            "set-option",
            "-g",
            "@watch",
            &log_cmd("mon:#{hook_last}:#{hook_value}"),
        ],
    );
    let spec = parse_monitor_subscription(b"@watch:%0:#{C:mon}").unwrap();
    let now = sim.now_ms();
    sim.engine_mut()
        .set_hook_monitor(
            HookScope::GlobalSession,
            spec,
            Some(SessionId::new(0)),
            false,
            now,
        )
        .unwrap();
    sim.set_pane_fact_answer(
        q_mon.clone(),
        OwnedPaneFactValue::Search {
            matched_row: Some(1),
        },
    );
    sim.advance_ms(1_000);
    let _ = sim.submit_input(Input::Deadline);
    assert!(drain_hook_log(&mut sim).is_empty());

    sim.set_pane_fact_answer(
        q_mon,
        OwnedPaneFactValue::Search {
            matched_row: Some(5),
        },
    );
    sim.advance_ms(1_000);
    let _ = sim.submit_input(Input::Deadline);
    assert_eq!(drain_hook_log(&mut sim), vec![b"mon:2:6".to_vec()]);

    sim.set_pane_fact_answer(
        q_sub,
        OwnedPaneFactValue::Search {
            matched_row: Some(2),
        },
    );
    let _ = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"refresh-client", b"-B", b"mywatch:%0:val=#{C:sub}"],
    );
    sim.advance_ms(1_000);
    let sub_step = sim.submit_input(Input::Deadline);
    let ctrl_notes: Vec<Vec<u8>> = sub_step
        .client_bytes
        .iter()
        .filter(|m| m.client == ctrl && m.kind == ClientBytesKind::Control)
        .map(|m| m.data.clone())
        .collect();
    assert!(
        ctrl_notes
            .iter()
            .any(|line| line == b"%subscription-changed mywatch $0 @0 0 %0 : val=3"),
        "expected subscription notification with answered fact, got {ctrl_notes:?}"
    );
}
