use std::collections::BTreeMap;

use multiplexer_engine::{
    Caller, ClientBytesKind, ClientKind, ClientPeer, ClientViewBuffer, CompletionOutcome,
    Difference, Engine, EngineStartup, Input, JOB_OUTPUT_LINES_MAX, KeyCode, Output,
    PaneFactAnswer, PaneFactAnswerValue, PaneFactQuery, PaneFactQueryKind, PaneFactQueryKindRef,
    PaneFactQueryRef, PaneSearchCase, PaneSearchMatch, Reply, ReplyKind, RequestKind,
    TerminalFeatures,
};
use multiplexer_sim::{OwnedPaneFactValue, PaneViewLine, PaneWrite, Sim, read_virtual_file};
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

#[test]
fn semicolon_list_stops_group_on_second_command_error() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let created = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    assert_eq!(created.reply.kind, ReplyKind::Ok { lines: Vec::new() });

    let argv_step = sim.run_list(&[
        b"display-message",
        b"-p",
        b"first",
        b";",
        b"kill-window",
        b"-t",
        b"missing",
        b";",
        b"kill-window",
        b"-t",
        b"s0:0",
    ]);
    assert_eq!(argv_step.replies.len(), 2);
    assert_eq!(
        argv_step.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![b"first".to_vec()],
        }
    );
    assert_eq!(
        argv_step.replies[1].kind,
        ReplyKind::Error {
            message: b"can't find window: missing".to_vec(),
        }
    );

    let text_step =
        sim.run_text(b"display-message -p second; kill-window -t missing; kill-window -t s0:0");
    assert_eq!(text_step.replies.len(), 2);
    assert_eq!(
        text_step.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![b"second".to_vec()],
        }
    );
    assert_eq!(
        text_step.replies[1].kind,
        ReplyKind::Error {
            message: b"can't find window: missing".to_vec(),
        }
    );

    let still_alive = sim.run_strs(&["list-windows", "-t", "s0", "-F", "#{window_id}"]);
    assert_eq!(
        still_alive.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"@0".to_vec()],
        }
    );
}

#[test]
fn waiting_command_drains_two_queued_commands_in_order() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut output = Output::new();

    engine.submit(
        0,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"s0", b"cat", b"-"],
        },
        &mut output,
    );
    assert!(output.replies().is_empty());
    assert_eq!(output.requests().len(), 1);
    let req = output.requests()[0].clone();
    assert!(matches!(req.kind, RequestKind::StartPane { .. }));
    output.clear();

    engine.submit(
        1,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"#{session_name}"],
        },
        &mut output,
    );
    assert!(output.replies().is_empty());
    assert!(output.requests().is_empty());
    assert!(output.differences().is_empty());

    engine.submit(
        2,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"list-sessions", b"-F", b"#{session_id}:#{session_name}"],
        },
        &mut output,
    );
    assert!(output.replies().is_empty());
    assert!(output.requests().is_empty());
    assert!(output.differences().is_empty());

    engine.submit(
        3,
        Input::Completion {
            request: req.id,
            outcome: CompletionOutcome::Started { pid: 1000 },
        },
        &mut output,
    );
    assert_eq!(output.replies().len(), 3);
    assert_eq!(
        output.replies()[0],
        Reply {
            command: output.replies()[0].command,
            kind: ReplyKind::Ok { lines: Vec::new() },
        }
    );
    assert_eq!(output.replies()[0].command.unwrap().raw(), 0);
    assert_eq!(
        output.replies()[1].kind,
        ReplyKind::Ok {
            lines: vec![b"s0".to_vec()],
        }
    );
    assert_eq!(output.replies()[1].command.unwrap().raw(), 1);
    assert_eq!(
        output.replies()[2].kind,
        ReplyKind::Ok {
            lines: vec![b"$0:s0".to_vec()],
        }
    );
    assert_eq!(output.replies()[2].command.unwrap().raw(), 2);
    engine.check_invariants().unwrap();
}

#[test]
fn virtual_file_reads_match_lean_source_tree_errors() {
    let mut files = BTreeMap::new();
    files.insert(b"/etc/tmux.conf".to_vec(), b"set -g mouse on\n".to_vec());

    assert_eq!(
        read_virtual_file(&files, b"/etc/./a/../tmux.conf"),
        Ok(b"set -g mouse on\n".to_vec())
    );
    assert_eq!(
        read_virtual_file(&files, b"/etc"),
        Err(b"Is a directory".as_slice())
    );
    assert_eq!(
        read_virtual_file(&files, b"/etc/missing"),
        Err(b"No such file or directory".as_slice())
    );
    assert_eq!(
        read_virtual_file(&files, b"-"),
        Err(b"Bad file descriptor".as_slice())
    );
}

fn collect_ok_lines(replies: &[Reply]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for reply in replies {
        if let ReplyKind::Ok { lines } = &reply.kind {
            out.extend(lines.iter().cloned());
        }
    }
    out
}

fn collect_errors(replies: &[Reply]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for reply in replies {
        if let ReplyKind::Error { message } = &reply.kind {
            out.push(message.clone());
        }
    }
    out
}

fn connect_control_client(sim: &mut Sim, name: &[u8]) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name,
        tty: b"",
        kind: ClientKind::Control,
        session: None,
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    match step.replies.first().map(|r| &r.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    }
}

#[test]
fn source_file_verbose_glob_parse_only_target_and_stdin() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    sim.run_strs(&["new-session", "-d", "-s", "s1", "cat", "-"]);
    sim.set_file(
        b"/work/a.conf".to_vec(),
        b"display-message -p '#{session_name}:#{current_file}'\n".to_vec(),
    );
    sim.set_file(
        b"/work/b.conf".to_vec(),
        b"display-message -p B_OUT\n".to_vec(),
    );
    sim.set_file(
        b"/work/.hidden.conf".to_vec(),
        b"display-message -p HIDDEN\n".to_vec(),
    );
    sim.set_file(b"/work/assign.conf".to_vec(), b"SRC_VAR=1\n".to_vec());
    sim.set_file(
        b"/work/branch.conf".to_vec(),
        b"%if \"$SRC_VAR\"\ndisplay-message -p YES\n%else\ndisplay-message -p NO\n%endif\n"
            .to_vec(),
    );
    sim.set_file(b"-".to_vec(), b"display-message -p FROM_STDIN\n".to_vec());

    let caller = Caller {
        directory: Some(b"/work"),
        home: Some(b"/home/u"),
        environment: &[],
    };
    let glob_step = sim.run_list_as(
        None,
        caller,
        &[b"source-file", b"-v", b"-t", b"s1", b"[ab].conf"],
    );
    assert!(collect_errors(&glob_step.replies).is_empty());
    assert_eq!(
        collect_ok_lines(&glob_step.replies),
        vec![
            b"/work/a.conf:1: display-message -p \"#{session_name}:#{current_file}\"".to_vec(),
            b"/work/b.conf:1: display-message -p B_OUT".to_vec(),
            b"s1:/work/a.conf".to_vec(),
            b"B_OUT".to_vec(),
        ]
    );

    let parse_only = sim.run_list_as(
        None,
        caller,
        &[b"source-file", b"-nv", b"assign.conf", b"branch.conf"],
    );
    assert_eq!(
        collect_ok_lines(&parse_only.replies),
        vec![b"/work/branch.conf:4: display-message -p NO".to_vec()]
    );

    let live_assign = sim.run_list_as(
        None,
        caller,
        &[b"source-file", b"-v", b"assign.conf", b"branch.conf"],
    );
    assert_eq!(
        collect_ok_lines(&live_assign.replies),
        vec![
            b"/work/branch.conf:2: display-message -p YES".to_vec(),
            b"YES".to_vec(),
        ]
    );

    let fmt_step = sim.run_list_as(
        None,
        caller,
        &[b"source-file", b"-F", b"-t", b"s1", b"/work/b.conf"],
    );
    assert_eq!(collect_ok_lines(&fmt_step.replies), vec![b"B_OUT".to_vec()]);

    let quiet_miss = sim.run_list_as(None, caller, &[b"source-file", b"-q", b"nope.conf"]);
    assert!(collect_errors(&quiet_miss.replies).is_empty());

    let miss_prunes = sim.run_text_as(
        None,
        caller,
        b"source-file nope.conf; display-message -p SKIPPED",
    );
    assert!(collect_ok_lines(&miss_prunes.replies).is_empty());
    assert_eq!(
        collect_errors(&miss_prunes.replies),
        vec![b"No such file or directory: nope.conf".to_vec()]
    );

    let stdin_cli = sim.run_list_as(None, caller, &[b"source-file", b"-"]);
    assert_eq!(
        collect_ok_lines(&stdin_cli.replies),
        vec![b"FROM_STDIN".to_vec()]
    );
}

#[test]
fn cli_exit_removes_destroy_unattached_session_and_runs_its_hook() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "main", "cat", "-"]);
    sim.run_strs(&["new-session", "-d", "-s", "spare", "cat", "-"]);
    sim.run_strs(&[
        "set-hook",
        "-g",
        "session-closed",
        "set-option -g @closed yes",
    ]);
    let step = sim.run_list(&[b"set-option", b"-t", b"spare", b"destroy-unattached", b"on"]);
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });

    let remaining = sim.run_strs(&["list-sessions", "-F", "#{session_name}"]);
    assert_eq!(
        remaining.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"main".to_vec()]
        }
    );
    let closed = sim.run_strs(&["show-options", "-gv", "@closed"]);
    assert_eq!(
        closed.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"yes".to_vec()]
        }
    );
}

#[test]
fn source_file_config_error_on_cli_and_control_client() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_file(
        b"/work/bad.conf".to_vec(),
        b"display-message -p OK\nnot-a-cmd\n".to_vec(),
    );
    let cli_step = sim.run_list(&[b"source-file", b"/work/bad.conf"]);
    assert_eq!(
        collect_ok_lines(&cli_step.replies),
        vec![b"/work/bad.conf:2: unknown command: not-a-cmd".to_vec()]
    );
    assert_eq!(collect_errors(&cli_step.replies), vec![b"".to_vec()]);

    let client = connect_control_client(&mut sim, b"ctl");
    let ctl_step = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"source-file", b"-v", b"/work/bad.conf"],
    );
    assert!(collect_ok_lines(&ctl_step.replies).is_empty());
    assert!(collect_errors(&ctl_step.replies).is_empty());
    assert_eq!(ctl_step.client_bytes.len(), 3);
    assert!(
        ctl_step
            .client_bytes
            .iter()
            .all(|entry| entry.client == client && entry.kind == ClientBytesKind::Control)
    );
    let ctl_lines: Vec<&[u8]> = ctl_step
        .client_bytes
        .iter()
        .map(|entry| entry.data.as_slice())
        .collect();
    assert_eq!(
        ctl_lines,
        vec![
            b"%begin 0 3 0".as_slice(),
            b"%end 0 3 0".as_slice(),
            b"%config-error /work/bad.conf:2: unknown command: not-a-cmd".as_slice(),
        ]
    );

    let ctl_stdin = sim.run_list_as(Some(client), Caller::empty(), &[b"source-file", b"-"]);
    assert_eq!(
        collect_errors(&ctl_stdin.replies),
        vec![b"Bad file descriptor: -".to_vec()]
    );
}

#[test]
fn source_file_nesting_limit_and_startup_depth_fix() {
    let mut sim = Sim::try_new(Limits {
        queue_depth: 256,
        ..test_limits()
    })
    .unwrap();
    for idx in 0..50u32 {
        let path = format!("/nest/f{idx}.conf").into_bytes();
        let next = format!("source-file /nest/f{}.conf\n", idx + 1).into_bytes();
        sim.set_file(path, next);
    }
    sim.set_file(
        b"/nest/f50.conf".to_vec(),
        b"display-message -p DEEP\n".to_vec(),
    );

    let nested = sim.run_list(&[b"source-file", b"/nest/f0.conf"]);
    assert_eq!(
        collect_errors(&nested.replies),
        vec![b"too many nested files".to_vec()]
    );
    assert!(nested.differences.is_empty());

    let recovered = sim.run_list(&[b"source-file", b"/nest/f50.conf"]);
    assert_eq!(collect_ok_lines(&recovered.replies), vec![b"DEEP".to_vec()]);

    sim.begin_startup_config();
    for idx in 0..50u32 {
        let path = format!("/boot/s{idx}.conf").into_bytes();
        let body = format!("display-message -p {idx}\n").into_bytes();
        sim.set_file(path.clone(), body);
        let step = sim.run_list(&[b"source-file", &path]);
        assert!(step.differences.is_empty());
        assert_eq!(
            collect_ok_lines(&step.replies),
            vec![idx.to_string().into_bytes()]
        );
    }
    sim.set_file(
        b"/boot/s50.conf".to_vec(),
        b"display-message -p 50\n".to_vec(),
    );
    let step51 = sim.run_list(&[b"source-file", b"/boot/s50.conf"]);
    assert_eq!(collect_ok_lines(&step51.replies), vec![b"50".to_vec()]);
    assert_eq!(
        step51.differences,
        vec![Difference::new("server.startup-source-file-depth-kept")]
    );

    let startup_nested = sim.run_list(&[b"source-file", b"/nest/f0.conf"]);
    assert_eq!(
        collect_errors(&startup_nested.replies),
        vec![b"too many nested files".to_vec()]
    );

    sim.set_file(b"/boot/err.conf".to_vec(), b"bad-startup-cmd\n".to_vec());
    let deferred_err = sim.run_list(&[b"source-file", b"/boot/err.conf"]);
    assert!(collect_ok_lines(&deferred_err.replies).is_empty());
    let finished = sim.finish_startup_config();
    assert_eq!(
        collect_ok_lines(&finished.replies),
        vec![b"/boot/err.conf:1: unknown command: bad-startup-cmd".to_vec()]
    );
}

#[test]
fn run_shell_arguments_env_output_routing_and_errors() {
    let startup = EngineStartup {
        global_environment: vec![b"GLOBAL_KEY=hello".to_vec()],
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    sim.set_job(b"echo alpha beta".to_vec(), 0, b"line1\nline2\n".to_vec());
    sim.set_job(b"fail-job".to_vec(), 7, b"partial".to_vec());
    sim.set_job(b"sig-job".to_vec(), -9, b"".to_vec());
    sim.set_job(b"bg-job".to_vec(), 0, b"bg-line\n".to_vec());

    let fg = sim.run_list(&[
        b"run-shell",
        b"-c",
        b"/custom/#{session_name}",
        b"echo #{1} #{2}",
        b"alpha",
        b"beta",
    ]);
    assert_eq!(
        collect_ok_lines(&fg.replies),
        vec![b"line1".to_vec(), b"line2".to_vec()]
    );
    let job0 = &sim.started_jobs()[0];
    assert_eq!(job0.command, b"echo alpha beta");
    assert_eq!(job0.directory.as_deref(), Some(b"/custom/s0".as_slice()));
    assert!(
        job0.environment
            .contains(&(b"GLOBAL_KEY".to_vec(), b"hello".to_vec()))
    );
    assert!(
        job0.environment
            .contains(&(b"TERM_PROGRAM".to_vec(), b"tmux".to_vec()))
    );
    assert!(
        job0.environment
            .contains(&(b"COLORTERM".to_vec(), b"truecolor".to_vec()))
    );

    let nonzero = sim.run_text(b"run-shell fail-job; display-message -p AFTER");
    assert_eq!(
        nonzero.replies[0].kind,
        ReplyKind::ExitStatus {
            lines: vec![b"partial".to_vec(), b"'fail-job' returned 7".to_vec()],
            status: 7,
        }
    );
    assert_eq!(
        nonzero.replies[1].kind,
        ReplyKind::Ok {
            lines: vec![b"AFTER".to_vec()],
        }
    );
    assert!(collect_errors(&nonzero.replies).is_empty());

    let signaled = sim.run_strs(&["run-shell", "-t", "%0", "sig-job"]);
    assert_eq!(
        signaled.reply.kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 137,
        }
    );
    assert_eq!(
        sim.pane_view_lines(),
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"'sig-job' terminated by signal 9".to_vec(),
        }]
    );

    let bg = sim.run_text(b"run-shell -b bg-job; display-message -p FIRST");
    assert_eq!(collect_ok_lines(&bg.replies), vec![b"FIRST".to_vec()]);
    assert_eq!(
        sim.pane_view_lines().last(),
        Some(&PaneViewLine {
            pane: PaneId::new(0),
            line: b"bg-line".to_vec(),
        })
    );

    sim.fail_next_job(b"fork failed");
    let spawn_err = sim.run_text(b"run-shell bg-job; display-message -p STILL_RUNS");
    assert_eq!(
        collect_ok_lines(&spawn_err.replies),
        vec![b"STILL_RUNS".to_vec()]
    );
    assert_eq!(
        collect_errors(&spawn_err.replies),
        vec![b"failed to run command: bg-job".to_vec()]
    );
}

#[test]
fn run_shell_commands_deadlines_and_not_built_flags() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);

    let fg_cmd = sim
        .run_text(b"run-shell -C 'display-message -p #{session_name}'; display-message -p AFTER");
    assert_eq!(
        collect_ok_lines(&fg_cmd.replies),
        vec![b"s0".to_vec(), b"AFTER".to_vec()]
    );

    let bg_cmd = sim.run_text(
        b"run-shell -b -C { set-option -ga @bg 'BG_BLOCK,' }; set-option -ga @bg 'FG_FIRST,'",
    );
    assert!(collect_errors(&bg_cmd.replies).is_empty());
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@bg"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"FG_FIRST,BG_BLOCK,".to_vec()],
        }
    );

    let fg_delay = sim
        .run_text(b"run-shell -d 0.5 -C 'display-message -p DELAYED'; display-message -p BLOCKED");
    assert!(fg_delay.replies.is_empty());
    assert!(sim.engine().deadline().is_some());

    sim.advance_ms(200);
    let early = sim.submit_input(Input::Deadline);
    assert!(early.replies.is_empty());

    sim.advance_ms(400);
    let fired = sim.submit_input(Input::Deadline);
    assert_eq!(
        collect_ok_lines(&fired.replies),
        vec![b"DELAYED".to_vec(), b"BLOCKED".to_vec()]
    );

    let bg_delay = sim.run_text(
        b"run-shell -b -d 0.25 -C 'set-option -ga @bg BG_LATE,'; set-option -ga @bg 'NOW,'",
    );
    assert!(collect_errors(&bg_delay.replies).is_empty());
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@bg"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"FG_FIRST,BG_BLOCK,NOW,".to_vec()],
        }
    );
    sim.advance_ms(300);
    let _ = sim.submit_input(Input::Deadline);
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@bg"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"FG_FIRST,BG_BLOCK,NOW,BG_LATE,".to_vec()],
        }
    );

    let bad_delay = sim.run_strs(&["run-shell", "-d", "1.2z", "true"]);
    assert_eq!(
        bad_delay.reply.kind,
        ReplyKind::Error {
            message: b"invalid delay time: 1.2z".to_vec(),
        }
    );
    sim.set_job(b"true".to_vec(), 0, b"".to_vec());
    let neg_delay = sim.run_strs(&["run-shell", "-d", "-1", "true"]);
    assert_eq!(neg_delay.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let d_c_empty = sim.run_strs(&["run-shell", "-d", "0", "-C"]);
    assert_eq!(
        d_c_empty.reply.kind,
        ReplyKind::Error {
            message: b"argument out of range".to_vec(),
        }
    );
    assert_eq!(
        d_c_empty.differences,
        vec![Difference::new("server.run-shell-d-C-no-command")]
    );
    assert_eq!(
        sim.run_strs(&["run-shell", "-E", "true"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["run-shell", "-s", "ignored", "true"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
}

#[test]
fn if_shell_format_and_foreground_vs_background_order() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    sim.set_job(b"ok".to_vec(), 0, b"".to_vec());
    sim.set_job(b"fail".to_vec(), 1, b"".to_vec());

    let fmt_truth = sim.run_text(
        b"if-shell -F '1' { display-message -p T1 } { display-message -p F1 }; \
          if-shell -F '0abc' 'display-message -p T2' 'display-message -p F2'; \
          if-shell -F '' 'display-message -p T3' 'display-message -p F3'",
    );
    assert_eq!(
        collect_ok_lines(&fmt_truth.replies),
        vec![b"T1".to_vec(), b"F2".to_vec(), b"F3".to_vec()]
    );

    let fmt_parse_err = sim.run_text(b"if-shell -F '1' 'bogus-cmd'; display-message -p SKIPPED");
    assert!(collect_ok_lines(&fmt_parse_err.replies).is_empty());
    assert_eq!(
        collect_errors(&fmt_parse_err.replies),
        vec![b"unknown command: bogus-cmd".to_vec()]
    );

    let fg = sim.run_text(b"if-shell ok 'display-message -p BRANCH'; display-message -p NEXT");
    assert_eq!(
        collect_ok_lines(&fg.replies),
        vec![b"BRANCH".to_vec(), b"NEXT".to_vec()]
    );

    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut output = Output::new();
    engine.submit(
        0,
        Input::CommandText {
            client: None,
            caller: Caller::empty(),
            text: b"if-shell -b slow 'set-option -ga @ord SLOW,'; \
                    if-shell -b fast 'set-option -ga @ord FAST,'; \
                    set-option -ga @ord INLINE,",
        },
        &mut output,
    );
    assert_eq!(output.requests().len(), 2);
    let slow_req = output.requests()[0].id;
    let fast_req = output.requests()[1].id;
    output.clear();
    engine.submit(
        0,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"show-options", b"-gv", b"@ord"],
        },
        &mut output,
    );
    assert_eq!(
        collect_ok_lines(output.replies()),
        vec![b"INLINE,".to_vec()]
    );
    output.clear();

    engine.submit(
        1,
        Input::Completion {
            request: fast_req,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"",
            },
        },
        &mut output,
    );
    output.clear();
    engine.submit(
        1,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"show-options", b"-gv", b"@ord"],
        },
        &mut output,
    );
    assert_eq!(
        collect_ok_lines(output.replies()),
        vec![b"INLINE,FAST,".to_vec()]
    );
    output.clear();

    engine.submit(
        2,
        Input::Completion {
            request: slow_req,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"",
            },
        },
        &mut output,
    );
    output.clear();
    engine.submit(
        2,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"show-options", b"-gv", b"@ord"],
        },
        &mut output,
    );
    assert_eq!(
        collect_ok_lines(output.replies()),
        vec![b"INLINE,FAST,SLOW,".to_vec()]
    );
    engine.check_invariants().unwrap();
}

#[test]
fn list_commands_and_interactive_prompt_not_built() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let all = sim.run_strs(&["list-commands"]);
    let ReplyKind::Ok { lines } = all.reply.kind else {
        panic!("expected Ok from list-commands");
    };
    assert_eq!(lines.len(), 92);
    assert!(lines.contains(&b"kill-server ".to_vec()));
    assert!(lines.contains(&b"start-server (start) ".to_vec()));
    assert!(lines.contains(&b"list-commands (lscm) [-F format] [command]".to_vec()));

    let by_alias = sim.run_strs(&["list-commands", "lscm"]);
    assert_eq!(
        by_alias.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"list-commands (lscm) [-F format] [command]".to_vec()],
        }
    );

    let formatted = sim.run_strs(&[
        "list-commands",
        "-F",
        "#{command_list_name}|#{command_list_alias}|#{command_list_usage}",
        "source-file",
    ]);
    assert_eq!(
        formatted.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"source-file|source|[-Fnqv] [-t target-pane] path ...".to_vec()],
        }
    );

    let skipped_empty = sim.run_strs(&[
        "list-commands",
        "-F",
        "#{command_list_alias}",
        "kill-server",
    ]);
    assert_eq!(
        skipped_empty.reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let unknown = sim.run_strs(&["list-commands", "nope"]);
    assert_eq!(
        unknown.reply.kind,
        ReplyKind::Error {
            message: b"unknown command: nope".to_vec(),
        }
    );
    let ambiguous = sim.run_strs(&["list-commands", "list-"]);
    assert_eq!(
        ambiguous.reply.kind,
        ReplyKind::Error {
            message: b"ambiguous command: list-, could be: list-buffers, list-clients, list-commands, list-keys, list-panes, list-sessions, list-windows".to_vec(),
        }
    );

    assert_eq!(
        sim.run_strs(&["confirm-before", "kill-server"]).reply.kind,
        ReplyKind::Error {
            message: b"no current client".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["command-prompt"]).reply.kind,
        ReplyKind::Error {
            message: b"no current client".to_vec(),
        }
    );
}

const KEY_F2: KeyCode = KeyCode::from_raw(KeyCode::NONE.raw() + 9);
const KEY_F3: KeyCode = KeyCode::from_raw(KeyCode::NONE.raw() + 10);
const KEY_F12: KeyCode = KeyCode::from_raw(KeyCode::NONE.raw() + 19);

fn connect_interactive(sim: &mut Sim, name: &[u8], session: Option<SessionId>) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name,
        tty: name,
        kind: ClientKind::Terminal,
        session,
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    match step.replies.first().map(|r| &r.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    }
}

fn connect_engine_client(
    engine: &mut Engine,
    now_ms: u64,
    name: &[u8],
    kind: ClientKind,
    session: Option<SessionId>,
) -> ClientId {
    let mut out = Output::new();
    engine.submit(
        now_ms,
        Input::ClientConnected {
            name,
            tty: name,
            kind,
            session,
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    match out.replies().first().map(|r| &r.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    }
}

fn start_engine_session(engine: &mut Engine, now_ms: u64, name: &[u8]) {
    let mut out = Output::new();
    engine.submit(
        now_ms,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", name, b"cat", b"-"],
        },
        &mut out,
    );
    let req = out.requests()[0].id;
    out.clear();
    engine.submit(
        now_ms + 1,
        Input::Completion {
            request: req,
            outcome: CompletionOutcome::Started { pid: 1000 },
        },
        &mut out,
    );
    assert!(collect_errors(out.replies()).is_empty());
}

#[test]
fn dead_client_late_completions_do_not_commit() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    start_engine_session(&mut engine, 0, b"s0");
    let c0 = connect_engine_client(
        &mut engine,
        10,
        b"c0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let c1 = connect_engine_client(
        &mut engine,
        11,
        b"c1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let c2 = connect_engine_client(
        &mut engine,
        12,
        b"c2",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );

    let mut out = Output::new();
    engine.submit(
        20,
        Input::Command {
            client: Some(c0),
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"dead_sess", b"cat", b"-"],
        },
        &mut out,
    );
    let sess_req = out.requests()[0].id;
    out.clear();
    engine.submit(21, Input::ClientDisconnected { client: c0 }, &mut out);
    out.clear();
    engine.submit(
        22,
        Input::Completion {
            request: sess_req,
            outcome: CompletionOutcome::Started { pid: 1001 },
        },
        &mut out,
    );
    assert!(out.replies().is_empty());

    engine.submit(
        30,
        Input::Command {
            client: Some(c1),
            caller: Caller::empty(),
            arguments: &[b"load-buffer", b"/dead.txt"],
        },
        &mut out,
    );
    let file_req = out.requests()[0].id;
    out.clear();
    engine.submit(31, Input::ClientDisconnected { client: c1 }, &mut out);
    out.clear();
    engine.submit(
        32,
        Input::Completion {
            request: file_req,
            outcome: CompletionOutcome::FileRead {
                contents: b"should-not-load",
            },
        },
        &mut out,
    );
    assert!(out.replies().is_empty());

    engine.submit(
        40,
        Input::CommandText {
            client: Some(c2),
            caller: Caller::empty(),
            text: b"if-shell -b 'dead-bg' 'set-option -g @bg_flag yes'; \
                    run-shell -b -d 0.1 -C 'set-option -g @delay_flag yes'",
        },
        &mut out,
    );
    let bg_req = out.requests()[0].id;
    out.clear();
    engine.submit(41, Input::ClientDisconnected { client: c2 }, &mut out);
    out.clear();
    engine.submit(
        42,
        Input::Completion {
            request: bg_req,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"",
            },
        },
        &mut out,
    );
    engine.submit(200, Input::Deadline, &mut out);
    out.clear();

    engine.submit(
        210,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"list-sessions", b"-F", b"#{session_name}"],
        },
        &mut out,
    );
    assert_eq!(collect_ok_lines(out.replies()), vec![b"s0".to_vec()]);
    assert!(engine.buffers().is_empty());
    out.clear();

    engine.submit(
        220,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"#{@bg_flag}|#{@delay_flag}"],
        },
        &mut out,
    );
    assert_eq!(collect_ok_lines(out.replies()), vec![b"|".to_vec()]);
    engine.check_invariants().unwrap();
}

#[test]
fn per_client_queues_wait_for_depth_and_background_tail_order() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    start_engine_session(&mut engine, 0, b"s0");
    let c0 = connect_engine_client(
        &mut engine,
        10,
        b"c0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let c1 = connect_engine_client(
        &mut engine,
        11,
        b"c1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );

    let mut out = Output::new();
    engine.submit(
        20,
        Input::Command {
            client: Some(c0),
            caller: Caller::empty(),
            arguments: &[b"run-shell", b"sleep 10"],
        },
        &mut out,
    );
    let c0_job = out.requests()[0].id;
    assert!(matches!(out.requests()[0].kind, RequestKind::RunJob { .. }));
    out.clear();

    engine.submit(
        21,
        Input::Command {
            client: Some(c1),
            caller: Caller::empty(),
            arguments: &[b"rename-window", b"x"],
        },
        &mut out,
    );
    assert_eq!(
        out.replies().first().map(|r| &r.kind),
        Some(&ReplyKind::Ok { lines: Vec::new() })
    );
    out.clear();

    engine.submit(
        22,
        Input::Command {
            client: Some(c1),
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"#{window_name}"],
        },
        &mut out,
    );
    assert_eq!(
        out.requests().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![&RequestKind::PaneViewLine {
            pane: PaneId::new(0),
            line: b"x".to_vec(),
        }]
    );
    assert_eq!(
        out.replies().first().map(|r| &r.kind),
        Some(&ReplyKind::Ok { lines: Vec::new() })
    );
    out.clear();

    engine.submit(
        23,
        Input::Completion {
            request: c0_job,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"done\n",
            },
        },
        &mut out,
    );
    assert_eq!(
        out.requests().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![&RequestKind::PaneViewLine {
            pane: PaneId::new(0),
            line: b"done".to_vec(),
        }]
    );
    assert_eq!(
        out.replies().first().map(|r| &r.kind),
        Some(&ReplyKind::Ok { lines: Vec::new() })
    );
    out.clear();

    engine.submit(
        30,
        Input::CommandText {
            client: Some(c0),
            caller: Caller::empty(),
            text: b"if-shell -b true 'display-message -p B'",
        },
        &mut out,
    );
    let bg_job = out.requests()[0].id;
    out.clear();

    engine.submit(
        31,
        Input::CommandText {
            client: Some(c0),
            caller: Caller::empty(),
            text: b"wait-for gate; display-message -p A",
        },
        &mut out,
    );
    assert!(out.replies().is_empty());
    out.clear();

    engine.submit(
        32,
        Input::Completion {
            request: bg_job,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"",
            },
        },
        &mut out,
    );
    assert!(collect_ok_lines(out.replies()).is_empty());
    out.clear();

    engine.submit(
        33,
        Input::Command {
            client: Some(c1),
            caller: Caller::empty(),
            arguments: &[b"wait-for", b"-S", b"gate"],
        },
        &mut out,
    );
    assert_eq!(
        out.requests().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![
            &RequestKind::PaneViewLine {
                pane: PaneId::new(0),
                line: b"A".to_vec(),
            },
            &RequestKind::PaneViewLine {
                pane: PaneId::new(0),
                line: b"B".to_vec(),
            },
        ]
    );
    engine.check_invariants().unwrap();

    let mut tight = Engine::try_new(Limits {
        queue_depth: 4,
        ..test_limits()
    })
    .unwrap();
    start_engine_session(&mut tight, 0, b"s0");
    let p0 = connect_engine_client(
        &mut tight,
        10,
        b"p0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let p1 = connect_engine_client(
        &mut tight,
        11,
        b"p1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let p2 = connect_engine_client(
        &mut tight,
        12,
        b"p2",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let mut tout = Output::new();
    tight.submit(
        20,
        Input::CommandText {
            client: Some(p0),
            caller: Caller::empty(),
            text: b"wait-for ch; display-message -p P0",
        },
        &mut tout,
    );
    tight.submit(
        21,
        Input::CommandText {
            client: Some(p1),
            caller: Caller::empty(),
            text: b"wait-for ch; display-message -p P1",
        },
        &mut tout,
    );
    tout.clear();
    tight.submit(
        22,
        Input::Command {
            client: Some(p2),
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"FULL"],
        },
        &mut tout,
    );
    assert_eq!(
        collect_errors(tout.replies()),
        vec![b"command queue full".to_vec()]
    );
    tout.clear();

    tight.submit(23, Input::ClientDisconnected { client: p1 }, &mut tout);
    tout.clear();
    tight.submit(
        24,
        Input::Command {
            client: Some(p2),
            caller: Caller::empty(),
            arguments: &[b"wait-for", b"-S", b"ch"],
        },
        &mut tout,
    );
    assert_eq!(
        tout.requests().iter().map(|r| &r.kind).collect::<Vec<_>>(),
        vec![&RequestKind::PaneViewLine {
            pane: PaneId::new(0),
            line: b"P0".to_vec(),
        }]
    );
    tight.check_invariants().unwrap();
}

#[test]
fn key_binding_group_bg_run_shell_ordering_and_empty_input() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let c0 = connect_interactive(&mut sim, b"c0", Some(SessionId::new(0)));
    let bind_step =
        sim.run_text(b"bind-key -n F1 { has-session -t missing ; display-message -p SKIP }");
    assert!(collect_errors(&bind_step.replies).is_empty());

    let key_step = sim.run_list(&[b"send-keys", b"-K", b"-c", b"c0", b"F1"]);
    assert_eq!(
        collect_errors(&key_step.replies),
        vec![b"can't find session: missing".to_vec()]
    );
    assert!(collect_ok_lines(&key_step.replies).is_empty());

    let prompt_open = sim.run_strs(&[
        "command-prompt",
        "-b",
        "-I",
        "missing",
        "has-session -t %1 ; display-message -p SKIP_PROMPT",
    ]);
    assert_eq!(prompt_open.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let prompt_step = sim.submit_input(Input::KeyInput {
        client: c0,
        key: KeyCode::from_raw(u64::from(b'\r')),
    });
    assert_eq!(
        collect_errors(&prompt_step.replies),
        vec![b"can't find session: missing".to_vec()]
    );
    assert!(collect_ok_lines(&prompt_step.replies).is_empty());

    let mut engine = Engine::try_new(test_limits()).unwrap();
    start_engine_session(&mut engine, 0, b"s0");
    let e0 = connect_engine_client(
        &mut engine,
        10,
        b"e0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let e1 = connect_engine_client(
        &mut engine,
        11,
        b"e1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );

    let mut out = Output::new();
    engine.submit(
        20,
        Input::CommandText {
            client: Some(e0),
            caller: Caller::empty(),
            text: b"run-shell -b 'echo bg'; run-shell 'sleep 1'",
        },
        &mut out,
    );
    let jobs: Vec<(multiplexer_engine::RequestId, Vec<u8>)> = out
        .requests()
        .iter()
        .filter_map(|req| match &req.kind {
            RequestKind::RunJob { command, .. } => Some((req.id, command.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(jobs.len(), 2);
    assert!(jobs.iter().any(|(_, cmd)| cmd == b"echo bg"));
    assert!(jobs.iter().any(|(_, cmd)| cmd == b"sleep 1"));
    out.clear();

    engine.submit(
        21,
        Input::CommandText {
            client: Some(e0),
            caller: Caller::empty(),
            text: b"   \t  ",
        },
        &mut out,
    );
    assert!(out.replies().is_empty());

    engine.submit(
        22,
        Input::KeyInput {
            client: e1,
            key: KEY_F12,
        },
        &mut out,
    );
    assert_eq!(
        out.replies(),
        &[Reply {
            command: None,
            kind: ReplyKind::Ok { lines: Vec::new() },
        }]
    );
    out.clear();

    for (req_id, _) in jobs {
        engine.submit(
            30,
            Input::Completion {
                request: req_id,
                outcome: CompletionOutcome::JobFinished {
                    status: 0,
                    output: b"",
                },
            },
            &mut out,
        );
    }
    assert_eq!(out.replies().len(), 2);
    assert!(
        out.replies()
            .iter()
            .all(|r| r.kind == ReplyKind::Ok { lines: Vec::new() })
    );
    engine.check_invariants().unwrap();
}

#[test]
fn mismatched_completion_refused_and_monotonic_clock_clamped() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    start_engine_session(&mut engine, 0, b"s0");
    let mut out = Output::new();

    engine.submit(
        10,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"run-shell", b"echo hi"],
        },
        &mut out,
    );
    let fg_req = out.requests()[0].id;
    out.clear();

    engine.submit(
        11,
        Input::Completion {
            request: fg_req,
            outcome: CompletionOutcome::FileWritten,
        },
        &mut out,
    );
    assert_eq!(
        collect_errors(out.replies()),
        vec![b"completion does not match waiting request".to_vec()]
    );
    out.clear();

    engine.submit(
        12,
        Input::Completion {
            request: fg_req,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"hi\n",
            },
        },
        &mut out,
    );
    assert_eq!(collect_ok_lines(out.replies()), vec![b"hi".to_vec()]);
    out.clear();

    engine.submit(
        20,
        Input::CommandText {
            client: None,
            caller: Caller::empty(),
            text: b"if-shell -b 'bg-check' 'set-option -g @bg_ok BG_OK'",
        },
        &mut out,
    );
    let bg_req = out.requests()[0].id;
    out.clear();

    engine.submit(
        21,
        Input::Completion {
            request: bg_req,
            outcome: CompletionOutcome::FileWritten,
        },
        &mut out,
    );
    assert_eq!(
        collect_errors(out.replies()),
        vec![b"completion does not match waiting request".to_vec()]
    );
    out.clear();

    engine.submit(
        22,
        Input::Completion {
            request: bg_req,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"",
            },
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        22,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"show-options", b"-gv", b"@bg_ok"],
        },
        &mut out,
    );
    assert_eq!(collect_ok_lines(out.replies()), vec![b"BG_OK".to_vec()]);
    out.clear();

    engine.submit(
        100,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"set-option", b"-g", b"monitor-silence", b"1"],
        },
        &mut out,
    );
    out.clear();

    engine.submit(
        10_000,
        Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: 10_000,
        },
        &mut out,
    );
    assert_eq!(engine.deadline(), Some(11_000));
    out.clear();

    engine.submit(
        5_000,
        Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: 5_000,
        },
        &mut out,
    );
    assert_eq!(engine.deadline(), Some(11_000));
    engine.check_invariants().unwrap();
}

#[test]
fn control_guards_not_built_waiting_and_numbering() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    start_engine_session(&mut engine, 0, b"s0");
    let ctl = connect_engine_client(
        &mut engine,
        10,
        b"ctl",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    let mut out = Output::new();

    engine.submit(
        1_000,
        Input::Command {
            client: Some(ctl),
            caller: Caller::empty(),
            arguments: &[b"run-shell", b"echo done"],
        },
        &mut out,
    );
    let ctl_lines: Vec<Vec<u8>> = out
        .requests()
        .iter()
        .filter_map(|req| match &req.kind {
            RequestKind::ClientBytes {
                kind: ClientBytesKind::Control,
                data,
                ..
            } => Some(data.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        ctl_lines,
        vec![b"%begin 1 2 0".to_vec(), b"%end 1 2 0".to_vec()]
    );
    let job_req = out
        .requests()
        .iter()
        .find_map(|req| match req.kind {
            RequestKind::RunJob { .. } => Some(req.id),
            _ => None,
        })
        .unwrap();
    out.clear();

    engine.submit(
        2_000,
        Input::Completion {
            request: job_req,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"done\n",
            },
        },
        &mut out,
    );
    out.clear();

    engine.submit(
        3_000,
        Input::CommandText {
            client: None,
            caller: Caller::empty(),
            text: b"   ",
        },
        &mut out,
    );
    out.clear();

    engine.submit(
        4_000,
        Input::Command {
            client: Some(ctl),
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"%H"],
        },
        &mut out,
    );
    let not_built_lines: Vec<Vec<u8>> = out
        .requests()
        .iter()
        .filter_map(|req| match &req.kind {
            RequestKind::ClientBytes {
                kind: ClientBytesKind::Control,
                data,
                ..
            } => Some(data.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        not_built_lines,
        vec![b"%begin 4 4 0".to_vec(), b"%error 4 4 0".to_vec()]
    );
    assert!(matches!(
        out.replies().first().map(|r| &r.kind),
        Some(ReplyKind::NotBuilt { .. })
    ));

    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let sctl = connect_control_client(&mut sim, b"sctl");
    let _ = sim.run_list_as(Some(sctl), Caller::empty(), &[b"display-popup"]);
    let _ = sim.run_list_as(Some(sctl), Caller::empty(), &[b"capture-pane", b"-p"]);
    sim.engine().check_invariants().unwrap();
}

#[test]
fn hooks_wait_groups_event_key_and_current_target_propagation() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "a", "cat", "-"]);
    sim.run_strs(&["new-session", "-d", "-s", "b", "cat", "-"]);
    sim.run_strs(&["new-window", "-t", "b", "cat", "-"]);
    sim.run_strs(&["select-window", "-t", "b:0"]);
    let c0 = connect_interactive(&mut sim, b"c0", Some(SessionId::new(0)));

    let before_cur = sim.pane_view_lines().len();
    let cur_step = sim.run_text_as(
        Some(c0),
        Caller::empty(),
        b"select-window -t b:1; last-window; display-message -p '#{session_name}:#{window_index}'",
    );
    assert!(collect_errors(&cur_step.replies).is_empty());
    assert_eq!(
        &sim.pane_view_lines()[before_cur..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"b:0".to_vec(),
        }]
    );

    sim.run_strs(&[
        "set-hook",
        "-g",
        "after-load-buffer",
        "display-message -p LOAD_HOOK",
    ]);
    let load_step = sim.run_text(b"load-buffer /missing.txt; display-message -p AFTER_LOAD");
    assert_eq!(
        collect_errors(&load_step.replies),
        vec![b"No such file or directory: /missing.txt".to_vec()]
    );
    assert_eq!(
        collect_ok_lines(&load_step.replies),
        vec![b"LOAD_HOOK".to_vec(), b"AFTER_LOAD".to_vec()]
    );

    sim.run_strs(&["set-buffer", "payload"]);
    sim.fail_next_file_write(b"Permission denied");
    let save_step = sim.run_text(b"save-buffer /ro.txt; display-message -p AFTER_SAVE");
    assert_eq!(
        collect_errors(&save_step.replies),
        vec![b"Permission denied: /ro.txt".to_vec()]
    );
    assert_eq!(
        collect_ok_lines(&save_step.replies),
        vec![b"AFTER_SAVE".to_vec()]
    );

    sim.run_strs(&[
        "set-hook",
        "-g",
        "after-rename-window",
        "has-session -t missing; display-message -p HOOK_SKIP",
    ]);
    let before_hook = sim.pane_view_lines().len();
    let hook_group_step = sim.run_text_as(
        Some(c0),
        Caller::empty(),
        b"rename-window w1; display-message -p PARENT_OK",
    );
    assert_eq!(
        collect_errors(&hook_group_step.replies),
        vec![b"can't find session: missing".to_vec()]
    );
    assert_eq!(
        &sim.pane_view_lines()[before_hook..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"PARENT_OK".to_vec(),
        }]
    );

    sim.run_strs(&["split-window", "-h", "-t", "a:0", "cat", "-"]);
    sim.run_strs(&["select-pane", "-t", "a:0.0"]);
    sim.run_strs(&[
        "set-hook",
        "-g",
        "after-select-pane",
        "display-message -p 'pane:#{pane_index}'",
    ]);
    let pane_hook_right = sim.run_list(&[b"select-pane", b"-t", b"a:0.0", b"-R"]);
    assert_eq!(
        collect_ok_lines(&pane_hook_right.replies),
        vec![b"pane:1".to_vec()]
    );
    let pane_hook_same = sim.run_list(&[b"select-pane", b"-t", b"a:0.1"]);
    assert!(collect_ok_lines(&pane_hook_same.replies).is_empty());
    let pane_hook_left = sim.run_list(&[b"select-pane", b"-t", b"a:0.1", b"-L"]);
    assert_eq!(
        collect_ok_lines(&pane_hook_left.replies),
        vec![b"pane:0".to_vec()]
    );
    let pane_hook_right_again = sim.run_list(&[b"select-pane", b"-t", b"a:0.0", b"-R"]);
    assert_eq!(
        collect_ok_lines(&pane_hook_right_again.replies),
        vec![b"pane:1".to_vec()]
    );

    sim.run_strs(&["bind-key", "-n", "F2", "if-shell", "-F", "1", "send-keys"]);
    let f2_step = sim.submit_input(Input::KeyInput {
        client: c0,
        key: KEY_F2,
    });
    assert_eq!(
        f2_step.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(3),
            data: b"\x1bOQ".to_vec(),
        }]
    );

    let hook_set = sim.run_strs(&["set-hook", "-g", "after-rename-window", "send-keys"]);
    assert_eq!(hook_set.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let bind_f3 = sim.run_strs(&["bind-key", "-n", "F3", "rename-window", "hookkey"]);
    assert_eq!(bind_f3.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let f3_step = sim.submit_input(Input::KeyInput {
        client: c0,
        key: KEY_F3,
    });
    assert!(collect_errors(&f3_step.replies).is_empty());
    assert_eq!(
        f3_step.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(3),
            data: b"\x1bOR".to_vec(),
        }]
    );
}

#[test]
fn queue_limits_hook_drops_and_job_output_line_cap() {
    let mut engine = Engine::try_new(Limits {
        queue_depth: 3,
        ..test_limits()
    })
    .unwrap();
    start_engine_session(&mut engine, 0, b"s0");
    let c0 = connect_engine_client(
        &mut engine,
        10,
        b"c0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let mut out = Output::new();

    engine.submit(
        20,
        Input::Command {
            client: Some(c0),
            caller: Caller::empty(),
            arguments: &[
                b"set-hook",
                b"-g",
                b"after-rename-window",
                b"display-message -p h1; display-message -p h2; display-message -p h3",
            ],
        },
        &mut out,
    );
    out.clear();

    engine.submit(
        21,
        Input::CommandText {
            client: Some(c0),
            caller: Caller::empty(),
            text: b"rename-window x; display-message -p tail",
        },
        &mut out,
    );
    assert_eq!(engine.dropped_hooks(), 1);
    assert!(
        out.differences()
            .contains(&Difference::new("limit.engine.hook-queue-full"))
    );
    assert!(out.requests().iter().any(|req| {
        req.kind
            == RequestKind::PaneViewLine {
                pane: PaneId::new(0),
                line: b"tail".to_vec(),
            }
    }));
    out.clear();

    engine.submit(
        30,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"run-shell", b"many-lines"],
        },
        &mut out,
    );
    let req_id = out.requests()[0].id;
    out.clear();

    let huge = vec![b'\n'; JOB_OUTPUT_LINES_MAX + 1];
    engine.submit(
        31,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: &huge,
            },
        },
        &mut out,
    );
    assert_eq!(collect_ok_lines(out.replies()).len(), JOB_OUTPUT_LINES_MAX);
    assert_eq!(engine.job_output_dropped().0, 1);
    assert!(
        out.differences()
            .contains(&Difference::new("limit.engine.job-output"))
    );
    engine.check_invariants().unwrap();
}

#[test]
fn send_keys_disconnect_and_wait_for_under_tight_queue() {
    let mut engine = Engine::try_new(Limits {
        sessions: 8,
        windows: 16,
        links: 32,
        panes: 32,
        panes_per_window: 8,
        queue_depth: 2,
    })
    .unwrap();
    let mut out = Output::new();
    start_engine_session(&mut engine, 1, b"s0");
    let ca = connect_engine_client(
        &mut engine,
        2,
        b"ca",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    let cb = connect_engine_client(
        &mut engine,
        3,
        b"cb",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    engine.submit(
        20,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"bind-key", b"-n", b"F1", b"display-message -p AKEY"],
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        21,
        Input::Command {
            client: Some(ca),
            caller: Caller::empty(),
            arguments: &[b"run-shell", b"-d", b"1", b"printf late"],
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        22,
        Input::CommandText {
            client: Some(cb),
            caller: Caller::empty(),
            text: b"send-keys -K -c ca F1; display-message -p BPRINT",
        },
        &mut out,
    );
    assert_eq!(collect_ok_lines(out.replies()), vec![b"BPRINT".to_vec()]);
    assert!(out.requests().iter().any(|request| matches!(
        &request.kind,
        RequestKind::ClientBytes { client, data, .. } if *client == cb && data == b"AKEY"
    )));
    out.clear();
    engine.submit(23, Input::ClientDisconnected { client: ca }, &mut out);
    assert_eq!(out.deadline(), Some(1_021));
    out.clear();
    engine.submit(1_021, Input::Deadline, &mut out);
    assert!(
        out.requests()
            .iter()
            .any(|r| matches!(r.kind, RequestKind::RunJob { .. }))
    );
    out.clear();
    let cc = connect_engine_client(
        &mut engine,
        1_021,
        b"cc",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    engine.submit(
        1_022,
        Input::CommandText {
            client: Some(cc),
            caller: Caller::empty(),
            text: b"wait-for g; display-message -p WOKEN",
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        1_023,
        Input::Command {
            client: Some(cb),
            caller: Caller::empty(),
            arguments: &[b"wait-for", b"-S", b"g"],
        },
        &mut out,
    );
    assert_eq!(collect_ok_lines(out.replies()), vec![b"WOKEN".to_vec()]);
}

#[test]
fn control_guards_wrap_not_built_failed_spawn_and_reused_output() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut out = Output::new();
    start_engine_session(&mut engine, 1, b"s0");
    let cb = connect_engine_client(
        &mut engine,
        2,
        b"cb",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    out.clear();
    engine.submit(
        20,
        Input::Command {
            client: Some(cb),
            caller: Caller::empty(),
            arguments: &[b"server-access"],
        },
        &mut out,
    );
    let sa = control_lines_for(&out, cb);
    assert_eq!(sa.len(), 2);
    assert!(sa[0].starts_with(b"%begin "));
    assert!(sa[1].starts_with(b"%error "));
    out.clear();

    engine.submit(
        21,
        Input::Command {
            client: Some(cb),
            caller: Caller::empty(),
            arguments: &[b"new-window", b"cat"],
        },
        &mut out,
    );
    let start_req = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::StartPane { .. }))
        .unwrap()
        .id;
    let open = control_lines_for(&out, cb);
    assert_eq!(open.len(), 1);
    assert!(open[0].starts_with(b"%begin "));
    out.clear();
    engine.submit(
        22,
        Input::Completion {
            request: start_req,
            outcome: CompletionOutcome::Failed { reason: b"nope" },
        },
        &mut out,
    );
    let close = control_lines_for(&out, cb);
    assert_eq!(close.len(), 1);
    assert!(close[0].starts_with(b"%error "));
    assert_eq!(
        collect_errors(out.replies()),
        vec![b"create window failed: nope".to_vec()]
    );
    out.clear();

    for step in 0..32_770_u64 {
        engine.submit(
            100 + step,
            Input::Command {
                client: Some(cb),
                caller: Caller::empty(),
                arguments: &[b"has-session"],
            },
            &mut out,
        );
    }
    let lines = control_lines_for(&out, cb);
    let begins = lines.iter().filter(|l| l.starts_with(b"%begin ")).count();
    let ends = lines.iter().filter(|l| l.starts_with(b"%end ")).count();
    assert!(begins > 0);
    assert_eq!(begins, ends);
}

fn control_lines_for(out: &Output, target: ClientId) -> Vec<Vec<u8>> {
    out.requests()
        .iter()
        .filter_map(|r| match &r.kind {
            RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data,
            } if *client == target => Some(data.clone()),
            _ => None,
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
struct CommandTrace {
    hooks: Vec<u8>,
    control_notifications: Vec<Vec<u8>>,
    printed_lines: Vec<Vec<u8>>,
    host_requests: Vec<RequestKind>,
}

fn run_command_and_trace(command_text: &[u8]) -> (CommandTrace, usize) {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut now = 1_000_u64;
    start_engine_session(&mut engine, now, b"s0");
    now += 10;
    let ctrl = connect_engine_client(
        &mut engine,
        now,
        b"ctrl",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    now += 10;
    let mut out = Output::new();
    for hook in [
        b"pane-title-changed".as_slice(),
        b"after-split-window",
        b"after-new-session",
        b"after-new-window",
        b"session-created",
        b"window-linked",
        b"window-pane-changed",
    ] {
        let mut cmd = b"set-buffer -a -b hlog \"".to_vec();
        cmd.extend_from_slice(hook);
        cmd.extend_from_slice(b":#{window_name}:#{pane_id};\"");
        engine.submit(
            now,
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: &[b"set-hook", b"-g", hook, &cmd],
            },
            &mut out,
        );
        out.clear();
        now += 1;
    }

    let mut control_notifications = Vec::new();
    let mut printed_lines = Vec::new();
    let mut host_requests = Vec::new();
    let mut fact_query_count = 0usize;
    let mut next_pid = 2_000_u32;

    engine.submit(
        now,
        Input::CommandText {
            client: None,
            caller: Caller::empty(),
            text: command_text,
        },
        &mut out,
    );
    for _ in 0..32 {
        for reply in out.replies() {
            match &reply.kind {
                ReplyKind::Ok { lines } | ReplyKind::ExitStatus { lines, .. } => {
                    printed_lines.extend(lines.iter().cloned());
                }
                ReplyKind::OkRaw { data } => printed_lines.push(data.clone()),
                ReplyKind::Error { message } => {
                    panic!(
                        "unexpected command error for {}: {}",
                        String::from_utf8_lossy(command_text),
                        String::from_utf8_lossy(message)
                    );
                }
                ReplyKind::NotBuilt { reason } => panic!("unexpected NotBuilt: {reason}"),
                ReplyKind::ClientConnected { .. } => {}
            }
        }
        let pending_reqs = out.requests().to_vec();
        out.clear();
        if pending_reqs.is_empty() {
            break;
        }
        let mut to_complete = Vec::new();
        for req in pending_reqs {
            match &req.kind {
                RequestKind::QueryPaneFacts { queries } => {
                    fact_query_count += queries.len();
                    to_complete.push(req);
                }
                RequestKind::ClientBytes {
                    client,
                    kind: ClientBytesKind::Control,
                    data,
                } => {
                    if *client == ctrl {
                        control_notifications.push(data.clone());
                    }
                    host_requests.push(req.kind.clone());
                }
                RequestKind::StartPane { .. } | RequestKind::FeedPaneInput { .. } => {
                    host_requests.push(req.kind.clone());
                    to_complete.push(req);
                }
                _ => {
                    host_requests.push(req.kind.clone());
                }
            }
        }
        if to_complete.is_empty() {
            break;
        }
        for req in to_complete {
            now += 1;
            match req.kind {
                RequestKind::StartPane { .. } => {
                    let pid = next_pid;
                    next_pid += 1;
                    engine.submit(
                        now,
                        Input::Completion {
                            request: req.id,
                            outcome: CompletionOutcome::Started { pid },
                        },
                        &mut out,
                    );
                }
                RequestKind::FeedPaneInput { .. } => {
                    engine.submit(
                        now,
                        Input::Completion {
                            request: req.id,
                            outcome: CompletionOutcome::PaneInputFinished,
                        },
                        &mut out,
                    );
                }
                RequestKind::QueryPaneFacts { queries } => {
                    let answers: Vec<PaneFactAnswer<'_>> = queries
                        .iter()
                        .map(|q| match &q.kind {
                            PaneFactQueryKind::PaneSearch {
                                pattern,
                                matching,
                                case,
                            } => PaneFactAnswer {
                                query: PaneFactQueryRef {
                                    pane: q.pane,
                                    kind: PaneFactQueryKindRef::PaneSearch {
                                        pattern,
                                        matching: *matching,
                                        case: *case,
                                    },
                                },
                                value: PaneFactAnswerValue::Search {
                                    matched_row: Some(0),
                                },
                            },
                            _ => panic!("unexpected fact query {q:?}"),
                        })
                        .collect();
                    engine.submit(
                        now,
                        Input::Completion {
                            request: req.id,
                            outcome: CompletionOutcome::PaneFacts { answers: &answers },
                        },
                        &mut out,
                    );
                }
                _ => {}
            }
        }
    }
    engine.check_invariants().unwrap();
    let hooks = engine
        .buffers()
        .get_name(b"hlog")
        .map(|buf| buf.data.to_vec())
        .unwrap_or_default();
    (
        CommandTrace {
            hooks,
            control_notifications,
            printed_lines,
            host_requests,
        },
        fact_query_count,
    )
}

fn assert_same_side_effects_with_and_without_facts(cmd_no_facts: &[u8], cmd_with_facts: &[u8]) {
    let (plain, plain_queries) = run_command_and_trace(cmd_no_facts);
    let (facts, fact_queries) = run_command_and_trace(cmd_with_facts);
    assert_eq!(plain_queries, 0);
    assert!(fact_queries > 0);
    assert_eq!(facts, plain);
}

#[test]
fn resumable_need_facts_matches_immediate_order_for_hooks_notes_prints_and_requests() {
    assert_same_side_effects_with_and_without_facts(
        b"split-window -t s0:0.0 -T label -P -F '1:#{pane_title}' cat -",
        b"split-window -t s0:0.0 -T label -P -F '#{C:x}:#{pane_title}' cat -",
    );
    assert_same_side_effects_with_and_without_facts(
        b"split-window -t s0:0.0 -I -P -F '1:#{pane_id}'",
        b"split-window -t s0:0.0 -I -P -F '#{C:x}:#{pane_id}'",
    );
    assert_same_side_effects_with_and_without_facts(
        b"new-session -d -s s1 -n w1 -P -F '1:#{session_name}' cat -",
        b"new-session -d -s s1 -n w1 -P -F '#{C:x}:#{session_name}' cat -",
    );
    assert_same_side_effects_with_and_without_facts(
        b"new-window -d -t s0:1 -n w2 -P -F '1:#{window_name}' cat - ; display-message -p '#{window_name}'",
        b"new-window -d -t s0:1 -n w2 -P -F '#{C:x}:#{window_name}' cat - ; display-message -p '#{window_name}'",
    );
}

#[test]
fn need_facts_handlers_avoid_premature_mutation_and_match_tmux_order() {
    let startup = EngineStartup {
        time_zone: Some(b"UTC".to_vec()),
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "s0:1", "-n", "w1", "cat", "-"]);
    for pane_raw in 0..8_u32 {
        sim.set_pane_fact_answer(
            PaneFactQuery {
                pane: PaneId::new(pane_raw),
                kind: PaneFactQueryKind::PaneSearch {
                    pattern: b"x".to_vec(),
                    matching: PaneSearchMatch::Glob,
                    case: PaneSearchCase::Sensitive,
                },
            },
            OwnedPaneFactValue::Search {
                matched_row: Some(4),
            },
        );
    }

    let c0 = match sim
        .submit_input(Input::ClientConnected {
            name: b"c0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        })
        .replies[0]
        .kind
    {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };

    let attach_step = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[b"attach-session", b"-t", b"s0:1.0", b"-c", b"/tmp/#{C:x}"],
    );
    assert_eq!(
        attach_step.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "s0",
            "#{window_name}|#{session_path}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"w1|/tmp/5".to_vec()]
        }
    );

    let _ = sim.run_strs(&["split-window", "-t", "s0:0.0", "cat", "-"]);
    let _ = sim.run_strs(&["resize-pane", "-Z", "-t", "s0:0.0"]);
    let join_step = sim.run_strs(&["join-pane", "-s", "s0:1.0", "-t", "s0:0.0", "-l", "#{C:x}"]);
    assert_eq!(join_step.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "s0:0",
            "#{window_zoomed_flag}|#{window_panes}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"0|3".to_vec()]
        }
    );

    let _ = sim.run_strs(&["new-window", "-d", "-t", "s0:2", "-n", "w2", "cat", "-"]);
    let _ = sim.run_strs(&["resize-pane", "-Z", "-t", "s0:0.0"]);
    let move_step = sim.run_strs(&["move-pane", "-s", "s0:2.0", "-t", "s0:0.0", "-l", "#{C:x}"]);
    assert_eq!(move_step.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "s0:0",
            "#{window_zoomed_flag}|#{window_panes}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"0|4".to_vec()]
        }
    );

    let menu_step = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[
            b"display-menu",
            b"-x",
            b"#{C:x}",
            b"-y",
            b"#{C:x}",
            b"Item",
            b"a",
            b"display-message ok",
        ],
    );
    assert_eq!(
        menu_step.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(c0, &mut view).unwrap();
    assert!(view.menu().is_some());
    let _ = sim.send_key(c0, KeyCode::from_raw(0x1b));

    let kill_replace = sim.run_strs(&[
        "new-window",
        "-k",
        "-t",
        "s0:0",
        "-n",
        "rep",
        "-c",
        "/tmp/panes-#{window_panes}-#{C:x}",
        "cat",
        "-",
    ]);
    assert_eq!(kill_replace.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.started_panes().last().unwrap().directory.as_deref(),
        Some(b"/tmp/panes-0-0".as_slice())
    );

    let _ = sim.run_strs(&["new-window", "-t", "s0:1", "-n", "active1", "cat", "-"]);
    let kill_replace_other = sim.run_strs(&[
        "new-window",
        "-k",
        "-d",
        "-t",
        "s0:0",
        "-n",
        "rep2",
        "-c",
        "/tmp/other-#{C:x}",
        "cat",
        "-",
    ]);
    assert_eq!(
        kill_replace_other.reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.started_panes().last().unwrap().directory.as_deref(),
        Some(b"/tmp/other-5".as_slice())
    );

    let switch_step = sim.run_strs(&["switch-mode", "-Z", "-t", "s0:0.0", "-F", "#{C:x}"]);
    assert_eq!(switch_step.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let _ = sim.run_strs(&["copy-mode", "-q", "-t", "s0:0.0"]);

    let _ = sim.run_strs(&["new-session", "-d", "-s", "s1", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s2", "cat", "-"]);
    let kill_sess = sim.run_strs(&[
        "kill-session",
        "-a",
        "-t",
        "s0",
        "-f",
        "#{&&:#{==:#{server_sessions},3},#{C:x}}",
    ]);
    assert_eq!(kill_sess.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.run_strs(&["list-sessions", "-F", "#{session_name}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"s0".to_vec(), b"s2".to_vec()]
        }
    );
}

#[test]
fn source_file_in_a_hook_of_a_command_with_no_client_is_not_read_from_the_caller_directory() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    sim.set_file(
        b"/work/h.conf".to_vec(),
        b"set-option -g @from work\n".to_vec(),
    );
    sim.set_file(b"/h.conf".to_vec(), b"set-option -g @from root\n".to_vec());
    let caller = Caller {
        directory: Some(b"/work"),
        home: Some(b"/home/u"),
        environment: &[],
    };
    sim.run_list_as(
        None,
        caller,
        &[
            b"set-hook",
            b"-g",
            b"after-set-option",
            b"source-file h.conf",
        ],
    );
    sim.run_list_as(
        None,
        caller,
        &[b"run-shell", b"-b", b"-C", b"set-option -g @x 1"],
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-g", "@x"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"@x 1".to_vec()]
        }
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@from"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"root".to_vec()]
        }
    );
}

#[test]
fn event_hook_runs_while_a_command_line_waits_for_its_file() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.run_strs(&["new-session", "-d", "-s", "main", "cat", "-"]);
    sim.run_strs(&["set-hook", "-g", "session-renamed", "set-option -g @h 1"]);
    sim.set_file(b"/work/f.conf".to_vec(), b"show-options -gv @h\n".to_vec());
    let caller = Caller {
        directory: Some(b"/work"),
        home: Some(b"/home/u"),
        environment: &[],
    };
    let step = sim.run_list_as(
        None,
        caller,
        &[
            b"rename-session",
            b"-t",
            b"main",
            b"renamed",
            b";",
            b"source-file",
            b"f.conf",
        ],
    );
    assert_eq!(collect_errors(&step.replies), Vec::<Vec<u8>>::new());
    assert_eq!(collect_ok_lines(&step.replies), vec![b"1".to_vec()]);
}
