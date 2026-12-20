use std::io::Write as _;

use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, CompletionOutcome, DIFF_JOB_OUTPUT_TRUNCATED, Difference,
    Engine, Input, JOB_OUTPUT_BYTES_MAX, JOB_OUTPUT_LINES_MAX, JobStderr, Output, Reply, ReplyKind,
    RequestKind, TerminalFeatures,
};
use multiplexer_sim::{PaneViewLine, Sim};
use multiplexer_state::{ClientId, Limits, PaneId, SessionId};

fn test_limits() -> Limits {
    Limits {
        sessions: 16,
        windows: 32,
        links: 64,
        panes: 64,
        panes_per_window: 16,
        queue_depth: 256,
    }
}

fn ok_lines(lines: &[&[u8]]) -> ReplyKind {
    ReplyKind::Ok {
        lines: lines.iter().map(|line| line.to_vec()).collect(),
    }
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

fn connect_client(sim: &mut Sim, name: &[u8], session: Option<SessionId>) -> ClientId {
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
    match step.replies.as_slice() {
        [reply] => match reply.kind {
            ReplyKind::ClientConnected { client } => client,
            ref other => panic!("expected ClientConnected, got {other:?}"),
        },
        other => panic!("expected one reply, got {other:?}"),
    }
}

#[test]
fn source_file_glob_order_cwd_modes_stdio_replay_and_depth() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut output = Output::new();
    engine.submit(
        0,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"source-file", b"/dir/*.conf"],
        },
        &mut output,
    );
    assert_eq!(output.requests().len(), 1);
    let glob_req = output.requests()[0].id;
    assert!(matches!(
        output.requests()[0].kind,
        RequestKind::GlobPaths { .. }
    ));
    output.clear();
    engine.submit(
        1,
        Input::Completion {
            request: glob_req,
            outcome: CompletionOutcome::GlobMatched {
                paths: &[b"/dir/b.conf", b"/dir/a.conf"],
            },
        },
        &mut output,
    );
    let first_read = output.requests()[0].clone();
    assert_eq!(
        first_read.kind,
        RequestKind::ReadFile {
            path: b"/dir/a.conf".to_vec(),
        }
    );
    output.clear();
    engine.submit(
        2,
        Input::Completion {
            request: first_read.id,
            outcome: CompletionOutcome::FileRead {
                contents: b"display-message -p A\n",
            },
        },
        &mut output,
    );
    let second_read = output.requests()[0].clone();
    assert_eq!(
        second_read.kind,
        RequestKind::ReadFile {
            path: b"/dir/b.conf".to_vec(),
        }
    );
    let mut seen = collect_ok_lines(output.replies());
    output.clear();
    engine.submit(
        3,
        Input::Completion {
            request: second_read.id,
            outcome: CompletionOutcome::FileRead {
                contents: b"display-message -p B\n",
            },
        },
        &mut output,
    );
    seen.extend(collect_ok_lines(output.replies()));
    assert_eq!(seen, vec![b"A".to_vec(), b"B".to_vec()]);

    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&[
            "new-session",
            "-d",
            "-s",
            "s0",
            "-c",
            "/session-dir",
            "cat",
            "-",
        ])
        .reply
        .kind,
        ok_lines(&[])
    );
    let client = connect_client(&mut sim, b"c0", Some(SessionId::new(0)));
    let caller = Caller {
        directory: Some(b"/caller-dir"),
        home: Some(b"/home/u"),
        environment: &[],
    };
    sim.set_file(
        b"/session-dir/sub.conf".to_vec(),
        b"set-option -g @src session\n".to_vec(),
    );
    sim.set_file(
        b"/caller-dir/sub.conf".to_vec(),
        b"set-option -g @src caller\n".to_vec(),
    );
    let sourced_rel = sim.run_list_as(Some(client), caller, &[b"source-file", b"sub.conf"]);
    assert_eq!(sourced_rel.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@src"]).reply.kind,
        ok_lines(&[b"session"])
    );

    sim.set_file(
        b"/cond.conf".to_vec(),
        b"X=1\n%if \"$X\"\ndisplay-message -p TRUE\n%else\ndisplay-message -p FALSE\n%endif\n"
            .to_vec(),
    );
    let parse_only = sim.run_list(&[b"source-file", b"-nv", b"/cond.conf"]);
    assert_eq!(
        collect_ok_lines(&parse_only.replies),
        vec![b"/cond.conf:5: display-message -p FALSE".to_vec()]
    );
    assert!(collect_errors(&parse_only.replies).is_empty());

    sim.set_file(
        b"/partial.conf".to_vec(),
        b"display-message -p FIRST\nbogus\ndisplay-message -p SECOND\n".to_vec(),
    );
    let partial = sim.run_list(&[b"source-file", b"-v", b"/partial.conf"]);
    assert_eq!(
        collect_ok_lines(&partial.replies),
        vec![
            b"/partial.conf:1: display-message -p FIRST".to_vec(),
            b"/partial.conf:2: unknown command: bogus".to_vec(),
        ]
    );
    assert_eq!(collect_errors(&partial.replies), vec![Vec::new()]);

    sim.set_file(
        b"/replay.conf".to_vec(),
        b"if-shell -F 1 'set-option -g'\nrun-shell -C 'set-option -g'\n".to_vec(),
    );
    let replay = sim.run_list(&[b"source-file", b"/replay.conf"]);
    assert_eq!(
        collect_errors(&replay.replies),
        vec![
            b"/replay.conf:1: command set-option: too few arguments (need at least 1)".to_vec(),
            b"/replay.conf:2: command set-option: too few arguments (need at least 1)".to_vec(),
        ]
    );

    let mut boot = Sim::try_new(test_limits()).unwrap();
    boot.set_file(b"-".to_vec(), b"set-option -g @bad yes\n".to_vec());
    boot.set_file(b"/boot.conf".to_vec(), b"source-file -\n".to_vec());
    boot.begin_startup_config();
    let boot_step = boot.run_list(&[b"source-file", b"/boot.conf"]);
    assert_eq!(
        collect_errors(&boot_step.replies),
        vec![b"Bad file descriptor: -".to_vec()]
    );
    let _ = boot.finish_startup_config();

    let mut seq_outer = Vec::new();
    for i in 0..50usize {
        let path = format!("/seq/{i}.conf");
        sim.set_file(
            path.as_bytes().to_vec(),
            format!("set-option -g @seq {i}\n").into_bytes(),
        );
        writeln!(seq_outer, "source-file {path}").unwrap();
    }
    sim.set_file(b"/seq/outer.conf".to_vec(), seq_outer.clone());
    let seq_res = sim.run_list(&[b"source-file", b"/seq/outer.conf"]);
    assert!(collect_errors(&seq_res.replies).is_empty());
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@seq"]).reply.kind,
        ok_lines(&[b"49"])
    );

    let mut boot_seq = Sim::try_new(test_limits()).unwrap();
    for i in 0..50usize {
        let path = format!("/seq/{i}.conf");
        boot_seq.set_file(
            path.as_bytes().to_vec(),
            format!("set-option -g @seq {i}\n").into_bytes(),
        );
    }
    boot_seq.set_file(b"/seq/outer.conf".to_vec(), seq_outer);
    boot_seq.begin_startup_config();
    let boot_step = boot_seq.run_list(&[b"source-file", b"/seq/outer.conf"]);
    assert!(
        boot_step
            .differences
            .contains(&Difference::new("server.startup-source-file-depth-kept"))
    );
    let boot_seq_done = boot_seq.finish_startup_config();
    assert!(collect_ok_lines(&boot_seq_done.replies).is_empty());
    assert_eq!(
        boot_seq
            .run_strs(&["show-options", "-gv", "@seq"])
            .reply
            .kind,
        ok_lines(&[b"49"])
    );

    for i in 0..50usize {
        let path = format!("/nest/{i}.conf");
        let next = format!("source-file /nest/{}.conf\n", i + 1);
        sim.set_file(path.as_bytes().to_vec(), next.into_bytes());
    }
    sim.set_file(
        b"/nest/50.conf".to_vec(),
        b"set-option -g @deep yes\n".to_vec(),
    );
    let nest_res = sim.run_list(&[b"source-file", b"/nest/0.conf"]);
    assert_eq!(
        collect_errors(&nest_res.replies),
        vec![b"too many nested files".to_vec()]
    );
}

#[test]
fn run_shell_delays_flags_routing_output_cap_and_list_commands() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&[
            "new-session",
            "-d",
            "-s",
            "s0",
            "-c",
            "/session-cwd",
            "cat",
            "-",
        ])
        .reply
        .kind,
        ok_lines(&[])
    );

    assert_eq!(
        sim.run_strs(&["list-commands", "-F", "<#{session_name}>", "list-commands",])
            .reply
            .kind,
        ok_lines(&[b"<>"])
    );

    let client = connect_client(&mut sim, b"term0", Some(SessionId::new(0)));
    let caller = Caller {
        directory: Some(b"/caller-cwd"),
        home: Some(b"/home/u"),
        environment: &[],
    };
    sim.set_job(b"echo hi".to_vec(), 0, b"hi\n".to_vec());
    let attached_fg = sim.run_list_as(Some(client), caller, &[b"run-shell", b"echo hi"]);
    assert_eq!(attached_fg.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        sim.pane_view_lines(),
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"hi".to_vec(),
        }]
    );
    assert_eq!(
        sim.started_jobs()[0].directory.as_deref(),
        Some(b"/session-cwd".as_slice())
    );
    assert_eq!(sim.started_jobs()[0].stderr, JobStderr::Discard);

    sim.set_job(b"capture-err".to_vec(), 0, b"both\n".to_vec());
    let with_e = sim.run_strs(&["run-shell", "-E", "-s", "ignored", "capture-err"]);
    assert_eq!(with_e.reply.kind, ok_lines(&[b"both"]));
    assert_eq!(sim.started_jobs()[1].stderr, JobStderr::Capture);

    let sci = sim.run_text(b"run-shell -d 1e-3 -C 'display-message -p SCI'");
    assert!(sci.replies.is_empty());
    assert!(sim.engine().deadline().is_some());
    sim.advance_ms(2);
    let sci_done = sim.submit_input(Input::Deadline);
    assert_eq!(collect_ok_lines(&sci_done.replies), vec![b"SCI".to_vec()]);

    let hex = sim.run_text(b"run-shell -d 0x1p-1 -C 'display-message -p HEX'");
    assert!(hex.replies.is_empty());
    sim.advance_ms(400);
    assert!(sim.submit_input(Input::Deadline).replies.is_empty());
    sim.advance_ms(150);
    let hex_done = sim.submit_input(Input::Deadline);
    assert_eq!(collect_ok_lines(&hex_done.replies), vec![b"HEX".to_vec()]);

    for bad in ["1.2z", "1e", "0x", "0x1p"] {
        assert_eq!(
            sim.run_strs(&["run-shell", "-d", bad, "echo hi"])
                .reply
                .kind,
            ReplyKind::Error {
                message: format!("invalid delay time: {bad}").into_bytes(),
            }
        );
    }
    for out_of_range in ["inf", "nan", "-1", "1e400"] {
        assert_eq!(
            sim.run_strs(&["run-shell", "-d", out_of_range, "echo hi"])
                .reply
                .kind,
            ReplyKind::Ok {
                lines: vec![b"hi".to_vec()],
            }
        );
    }

    let mut many_lines = Vec::new();
    for i in 0..=(JOB_OUTPUT_LINES_MAX + 3) {
        writeln!(many_lines, "L{i}").unwrap();
    }
    sim.set_job(b"many-lines".to_vec(), 0, many_lines);
    let capped_lines = sim.run_list(&[b"run-shell", b"many-lines"]);
    assert_eq!(
        capped_lines.differences,
        vec![Difference::new(DIFF_JOB_OUTPUT_TRUNCATED)]
    );
    let kept = collect_ok_lines(&capped_lines.replies);
    assert_eq!(kept.len(), JOB_OUTPUT_LINES_MAX);
    assert_eq!(kept[0], b"L4");
    assert_eq!(
        kept[JOB_OUTPUT_LINES_MAX - 1],
        format!("L{}", JOB_OUTPUT_LINES_MAX + 3).into_bytes()
    );
    assert_eq!(sim.engine().job_output_dropped().0, 4);

    let line_len = 1_024usize;
    let total_lines = (JOB_OUTPUT_BYTES_MAX / line_len) + 2;
    let mut big_bytes = Vec::with_capacity(total_lines * (line_len + 1));
    for i in 0..total_lines {
        let prefix = format!("{i:04}:");
        big_bytes.extend_from_slice(prefix.as_bytes());
        big_bytes.resize(big_bytes.len() + line_len - prefix.len(), b'x');
        big_bytes.push(b'\n');
    }
    sim.set_job(b"big-bytes".to_vec(), 0, big_bytes);
    let capped_bytes = sim.run_list(&[b"run-shell", b"big-bytes"]);
    assert_eq!(
        capped_bytes.differences,
        vec![Difference::new(DIFF_JOB_OUTPUT_TRUNCATED)]
    );
    let kept_big = collect_ok_lines(&capped_bytes.replies);
    let kept_total: usize = kept_big.iter().map(Vec::len).sum();
    assert!(kept_total <= JOB_OUTPUT_BYTES_MAX);
    assert!(kept_big[0].starts_with(b"0002:"));
    assert_eq!(sim.engine().job_output_dropped().0, 6);
    assert!(sim.engine().job_output_dropped().1 >= 2 * line_len as u64);
}

#[test]
fn command_blocks_as_text_and_empty_run_shell_c() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "blk", "-n", "main", "cat", "-"]);
    assert_eq!(
        sim.run_text(b"display-message -p { display-message -p inner }")
            .replies[0]
            .kind,
        ReplyKind::Error {
            message: b"command display-message: argument 1 must be \"string\"".to_vec(),
        }
    );
    let _ = sim.run_text(b"set-option -g @blk { rename-window foo ; select-pane -t 0 }");
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@blk"]).reply.kind,
        ok_lines(&[b"rename-window foo ; select-pane -t 0"])
    );
    let _ = sim.run_text(b"set-hook -g @hblk { display-message -p hooked }");
    assert_eq!(
        sim.run_strs(&["show-hooks", "-g", "@hblk"]).reply.kind,
        ok_lines(&[b"@hblk \"display-message -p hooked\""])
    );
    let _ = sim.run_text(b"bind-key -T root M-z { display-message -p ok }");
    assert_eq!(
        sim.run_strs(&["list-keys", "-T", "root", "M-z"]).reply.kind,
        ok_lines(&[b"bind-key  -T root M-z display-message -p ok"])
    );
    assert_eq!(
        sim.run_text(b"bind-key -T root { display-message } display-message -p ok")
            .replies[0]
            .kind,
        ReplyKind::Error {
            message: b"unknown key: display-message".to_vec(),
        }
    );
    assert_eq!(sim.run_strs(&["run-shell", "-C"]).reply.kind, ok_lines(&[]));

    sim.set_file(
        b"/bad-display.conf".to_vec(),
        b"display-message -p { display-message -p inner }\n".to_vec(),
    );
    let bad_display = sim.run_list(&[b"source-file", b"/bad-display.conf"]);
    assert_eq!(
        collect_ok_lines(&bad_display.replies),
        vec![
            b"/bad-display.conf:1: command display-message: argument 1 must be \"string\"".to_vec()
        ]
    );
    assert_eq!(collect_errors(&bad_display.replies), vec![Vec::new()]);

    sim.set_file(
        b"/bad-rename.conf".to_vec(),
        b"rename-window { foo bar }\n".to_vec(),
    );
    let bad_rename = sim.run_list(&[b"source-file", b"/bad-rename.conf"]);
    assert_eq!(
        collect_ok_lines(&bad_rename.replies),
        vec![b"/bad-rename.conf:1: unknown command: foo".to_vec()]
    );
    assert_eq!(collect_errors(&bad_rename.replies), vec![Vec::new()]);

    sim.set_file(
        b"/bad-setbuf.conf".to_vec(),
        b"set-buffer -b b0 { display-message hi }\n".to_vec(),
    );
    let bad_setbuf = sim.run_list(&[b"source-file", b"/bad-setbuf.conf"]);
    assert_eq!(
        collect_ok_lines(&bad_setbuf.replies),
        vec![b"/bad-setbuf.conf:1: command set-buffer: argument 1 must be \"string\"".to_vec()]
    );
    assert_eq!(collect_errors(&bad_setbuf.replies), vec![Vec::new()]);

    sim.set_file(
        b"/ok-blocks.conf".to_vec(),
        concat!(
            "set-option -g @src_blk { rename-window foo ; select-pane -t 0 }\n",
            "if-shell -F 1 { display-message -p from-if }\n",
            "run-shell -C { display-message -p from-run }\n",
        )
        .as_bytes()
        .to_vec(),
    );
    let ok_blocks = sim.run_list(&[b"source-file", b"/ok-blocks.conf"]);
    assert!(collect_errors(&ok_blocks.replies).is_empty());
    assert_eq!(
        collect_ok_lines(&ok_blocks.replies),
        vec![b"from-if".to_vec(), b"from-run".to_vec()]
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@src_blk"])
            .reply
            .kind,
        ok_lines(&[b"rename-window foo ; select-pane -t 0"])
    );
}

#[test]
fn run_shell_empty_output_leaves_pane_mode_alone() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    let term = connect_client(&mut sim, b"t0", Some(SessionId::new(0)));
    sim.set_job(b"true".to_vec(), 0, Vec::new());
    let before_lines = sim.pane_view_lines().len();
    let step = sim.run_list_as(
        Some(term),
        Caller::empty(),
        &[b"run-shell", b"-t", b"%0", b"true"],
    );
    assert_eq!(step.replies[0].kind, ok_lines(&[]));
    assert_eq!(sim.engine().pane_top_mode(PaneId::new(0)), None);
    assert_eq!(sim.pane_view_lines().len(), before_lines);
}
