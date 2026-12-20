use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, CompletionOutcome, Difference, Engine, Input, Output, PaneFact,
    PaneModeKind, ReplyKind, RequestKind, TerminalFeatures,
};
use multiplexer_sim::{ClipboardWrite, PaneViewLine, PaneWrite, Sim};
use multiplexer_state::{
    ClientId, Limits, PaneId, SessionId,
    keys::{BracketedPasteMode, PaneKeyModes},
};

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
    features: TerminalFeatures,
) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name,
        tty: name,
        kind,
        session,
        width: 80,
        height: 24,
        features,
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

fn ok_lines(lines: &[&[u8]]) -> ReplyKind {
    ReplyKind::Ok {
        lines: lines.iter().map(|line| line.to_vec()).collect(),
    }
}

#[test]
fn buffer_lifecycle_formats_sorting_show_and_clipboard() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let created = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"]);
    assert_eq!(created.reply.kind, ok_lines(&[]));

    let term_clip = connect_client(
        &mut sim,
        b"term-clip",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        TerminalFeatures::UTF8.union(TerminalFeatures::CLIPBOARD),
    );
    let term_noclip = connect_client(
        &mut sim,
        b"term-noclip",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        TerminalFeatures::UTF8,
    );
    let ctrl_utf8 = connect_client(
        &mut sim,
        b"ctrl-utf8",
        ClientKind::Control,
        Some(SessionId::new(0)),
        TerminalFeatures::UTF8,
    );
    let ctrl_ascii = connect_client(
        &mut sim,
        b"ctrl-ascii",
        ClientKind::Control,
        Some(SessionId::new(0)),
        TerminalFeatures::NONE,
    );

    sim.advance_ms(5_000);
    let set_auto = sim.run_list(&[b"set-buffer", b"-w", b"-t", b"term-clip", b"hi"]);
    assert_eq!(set_auto.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        set_auto.clipboard,
        vec![ClipboardWrite {
            client: Some(term_clip),
            selection: Vec::new(),
            data: b"hi".to_vec(),
        }]
    );

    let set_noclip = sim.run_list(&[
        b"set-buffer",
        b"-w",
        b"-t",
        b"term-noclip",
        b"-b",
        b"alpha",
        b"longer",
    ]);
    assert_eq!(set_noclip.replies[0].kind, ok_lines(&[]));
    assert!(set_noclip.clipboard.is_empty());
    let _ = term_noclip;

    let set_append = sim.run_list(&[
        b"set-buffer",
        b"-a",
        b"-w",
        b"-t",
        b"term-clip",
        b"-b",
        b"alpha",
        b"!",
    ]);
    assert_eq!(set_append.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        set_append.clipboard,
        vec![ClipboardWrite {
            client: Some(term_clip),
            selection: Vec::new(),
            data: b"longer!".to_vec(),
        }]
    );

    let default_list = sim.run_strs(&["list-buffers"]);
    assert_eq!(
        default_list.reply.kind,
        ok_lines(&[b"alpha: 7 bytes: \"longer!\"", b"buffer0: 2 bytes: \"hi\"",])
    );

    let r_inert = sim.run_strs(&["list-buffers", "-r", "-F", "#{buffer_name}"]);
    assert_eq!(r_inert.reply.kind, ok_lines(&[b"alpha", b"buffer0"]));

    let by_size = sim.run_strs(&[
        "list-buffers",
        "-O",
        "size",
        "-F",
        "#{buffer_name}:#{buffer_size}:#{buffer_created}:#{buffer_full}",
    ]);
    assert_eq!(
        by_size.reply.kind,
        ok_lines(&[b"buffer0:2:5:hi", b"alpha:7:5:longer!"])
    );

    let by_size_rev = sim.run_strs(&[
        "list-buffers",
        "-O",
        "size",
        "-r",
        "-f",
        "#{buffer_name}",
        "-F",
        "#{buffer_name}",
    ]);
    assert_eq!(by_size_rev.reply.kind, ok_lines(&[b"alpha", b"buffer0"]));

    let bad_sort = sim.run_strs(&["list-buffers", "-O", "bogus"]);
    assert_eq!(
        bad_sort.reply.kind,
        ReplyKind::Error {
            message: b"invalid sort order".to_vec(),
        }
    );

    let top_fmt = sim.run_strs(&[
        "display-message",
        "-p",
        "#{buffer_name}|#{buffer_size}|#{buffer_sample}|#{buffer_mode_format}",
    ]);
    assert_eq!(
        top_fmt.reply.kind,
        ok_lines(&[b"buffer0|2|hi|#{t/p:buffer_created}: #{buffer_sample}"])
    );

    let renamed = sim.run_strs(&["set-buffer", "-b", "alpha", "-n", "zeta"]);
    assert_eq!(renamed.reply.kind, ok_lines(&[]));

    let utf8_buf = sim.run_list(&[
        b"set-buffer",
        b"-b",
        b"utf",
        "a\x01\u{00e9}\u{4e2d}".as_bytes(),
    ]);
    assert_eq!(utf8_buf.replies[0].kind, ok_lines(&[]));

    let cli_show = sim.run_strs(&["show-buffer", "-b", "utf"]);
    assert_eq!(
        cli_show.reply.kind,
        ReplyKind::OkRaw {
            data: "a\x01\u{00e9}\u{4e2d}".as_bytes().to_vec(),
        }
    );

    let ctrl_show_utf8 = sim.run_list_as(
        Some(ctrl_utf8),
        Caller::empty(),
        &[b"show-buffer", b"-b", b"utf"],
    );
    assert_eq!(
        ctrl_show_utf8.replies[0].kind,
        ok_lines(&["a\x01\u{00e9}\u{4e2d}".as_bytes()])
    );

    let ctrl_show_ascii = sim.run_list_as(
        Some(ctrl_ascii),
        Caller::empty(),
        &[b"show-buffer", b"-b", b"utf"],
    );
    assert_eq!(ctrl_show_ascii.replies[0].kind, ok_lines(&[b"a____"]));

    let before_view_len = sim.pane_view_lines().len();
    let term_show = sim.run_list_as(
        Some(term_clip),
        Caller::empty(),
        &[b"show-buffer", b"-b", b"utf"],
    );
    assert_eq!(term_show.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        &sim.pane_view_lines()[before_view_len..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: "a\x01\u{00e9}\u{4e2d}".as_bytes().to_vec(),
        }]
    );
    let unattached = connect_client(
        &mut sim,
        b"unattached",
        ClientKind::Terminal,
        None,
        TerminalFeatures::UTF8,
    );
    let unattached_show = sim.run_list_as(
        Some(unattached),
        Caller::empty(),
        &[b"show-buffer", b"-b", b"utf"],
    );
    assert_eq!(
        unattached_show.replies[0].kind,
        ReplyKind::OkRaw {
            data: "a\x01\u{00e9}\u{4e2d}".as_bytes().to_vec(),
        }
    );

    let del_auto = sim.run_strs(&["delete-buffer"]);
    assert_eq!(del_auto.reply.kind, ok_lines(&[]));
    let del_no_auto = sim.run_strs(&["delete-buffer"]);
    assert_eq!(
        del_no_auto.reply.kind,
        ReplyKind::Error {
            message: b"no buffer".to_vec(),
        }
    );
    let show_no_auto = sim.run_strs(&["show-buffer"]);
    assert_eq!(
        show_no_auto.reply.kind,
        ReplyKind::Error {
            message: b"no buffers".to_vec(),
        }
    );
    let del_missing = sim.run_strs(&["delete-buffer", "-b", "missing"]);
    assert_eq!(
        del_missing.reply.kind,
        ReplyKind::Error {
            message: b"unknown buffer: missing".to_vec(),
        }
    );

    let overlong_name = vec![b'a'; 4_097];
    let limit_hit = sim.run_list(&[b"set-buffer", b"-b", &overlong_name, b"x"]);
    assert_eq!(
        limit_hit.replies[0].kind,
        ReplyKind::Error {
            message: b"limit reached for paste buffer name bytes (max 4096)".to_vec(),
        }
    );
    assert_eq!(
        limit_hit.differences,
        vec![Difference::new("limit.buffers.name-bytes")]
    );
}

#[test]
fn buffer_file_load_and_save_exact_bytes() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let created = sim.run_strs(&["new-session", "-d", "-s", "work", "cat", "-"]);
    assert_eq!(created.reply.kind, ok_lines(&[]));

    let term = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        TerminalFeatures::UTF8.union(TerminalFeatures::CLIPBOARD),
    );
    let ctrl = connect_client(
        &mut sim,
        b"ctl",
        ClientKind::Control,
        Some(SessionId::new(0)),
        TerminalFeatures::UTF8,
    );

    let caller = Caller {
        directory: Some(b"/work"),
        home: Some(b"/home/u"),
        environment: &[],
    };
    let payload: Vec<u8> = vec![0x61, 0x00, 0x0a, 0xff, 0x62];
    sim.set_file(b"/work/work.bin".to_vec(), payload.clone());
    sim.set_file(b"/home/u/tilde.bin".to_vec(), b"from-home".to_vec());
    sim.set_file(b"-".to_vec(), b"from-stdin".to_vec());

    let loaded_fmt = sim.run_list_as(
        None,
        caller,
        &[
            b"load-buffer",
            b"-w",
            b"-t",
            b"c0",
            b"-b",
            b"bin",
            b"#{session_name}.bin",
        ],
    );
    assert_eq!(loaded_fmt.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        loaded_fmt.clipboard,
        vec![ClipboardWrite {
            client: Some(term),
            selection: Vec::new(),
            data: payload.clone(),
        }]
    );

    let loaded_tilde = sim.run_list_as(
        None,
        caller,
        &[b"load-buffer", b"-b", b"home", b"~/tilde.bin"],
    );
    assert_eq!(loaded_tilde.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        sim.run_strs(&["show-buffer", "-b", "home"]).reply.kind,
        ReplyKind::OkRaw {
            data: b"from-home".to_vec(),
        }
    );

    let loaded_stdin = sim.run_list_as(None, caller, &[b"load-buffer", b"-b", b"in", b"-"]);
    assert_eq!(loaded_stdin.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        sim.run_strs(&["show-buffer", "-b", "in"]).reply.kind,
        ReplyKind::OkRaw {
            data: b"from-stdin".to_vec(),
        }
    );

    let ctrl_stdin = sim.run_list_as(Some(ctrl), caller, &[b"load-buffer", b"-"]);
    assert_eq!(
        ctrl_stdin.replies[0].kind,
        ReplyKind::Error {
            message: b"Bad file descriptor: -".to_vec(),
        }
    );

    let load_missing = sim.run_list_as(None, caller, &[b"load-buffer", b"missing.bin"]);
    assert_eq!(
        load_missing.replies[0].kind,
        ReplyKind::Error {
            message: b"No such file or directory: /work/missing.bin".to_vec(),
        }
    );

    let saved = sim.run_list_as(None, caller, &[b"save-buffer", b"-b", b"bin", b"out.bin"]);
    assert_eq!(saved.replies[0].kind, ok_lines(&[]));
    assert_eq!(sim.file(b"/work/out.bin"), Some(payload.as_slice()));

    let appended = sim.run_list_as(
        None,
        caller,
        &[b"save-buffer", b"-a", b"-b", b"home", b"out.bin"],
    );
    assert_eq!(appended.replies[0].kind, ok_lines(&[]));
    let mut expected_appended = payload.clone();
    expected_appended.extend_from_slice(b"from-home");
    assert_eq!(
        sim.file(b"/work/out.bin"),
        Some(expected_appended.as_slice())
    );

    let saved_stdout = sim.run_list_as(None, caller, &[b"save-buffer", b"-b", b"bin", b"-"]);
    assert_eq!(
        saved_stdout.replies[0].kind,
        ReplyKind::OkRaw { data: payload }
    );
    assert_eq!(sim.file(b"-"), Some(b"from-stdin".as_slice()));

    let ctrl_stdout = sim.run_list_as(Some(ctrl), caller, &[b"save-buffer", b"-b", b"bin", b"-"]);
    assert_eq!(
        ctrl_stdout.replies[0].kind,
        ReplyKind::Error {
            message: b"Bad file descriptor: -".to_vec(),
        }
    );

    let save_missing_buf = sim.run_list_as(None, caller, &[b"save-buffer", b"-b", b"nope", b"x"]);
    assert_eq!(
        save_missing_buf.replies[0].kind,
        ReplyKind::Error {
            message: b"no buffer nope".to_vec(),
        }
    );

    sim.fail_next_file_write(b"Permission denied");
    let save_failed = sim.run_list_as(
        None,
        caller,
        &[b"save-buffer", b"-b", b"home", b"denied.bin"],
    );
    assert_eq!(
        save_failed.replies[0].kind,
        ReplyKind::Error {
            message: b"Permission denied: /work/denied.bin".to_vec(),
        }
    );
}

#[test]
fn paste_buffer_modes_encoding_and_exited_pane() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let created = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    assert_eq!(created.reply.kind, ok_lines(&[]));

    let no_auto_paste = sim.run_list(&[b"paste-buffer", b"-t", b"%0"]);
    assert_eq!(no_auto_paste.replies[0].kind, ok_lines(&[]));
    assert!(no_auto_paste.pane_writes.is_empty());

    let set_buf = sim.run_list(&[b"set-buffer", b"a\x01\nb"]);
    assert_eq!(set_buf.replies[0].kind, ok_lines(&[]));

    let safe_cr = sim.run_list(&[b"paste-buffer", b"-t", b"%0"]);
    assert_eq!(safe_cr.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        safe_cr.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"a^A\rb".to_vec(),
        }]
    );

    let raw_lf = sim.run_list(&[b"paste-buffer", b"-r", b"-S", b"-t", b"%0"]);
    assert_eq!(raw_lf.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        raw_lf.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"a\x01\nb".to_vec(),
        }]
    );

    let mut modes = PaneKeyModes::standard();
    modes.bracketed_paste = BracketedPasteMode::Enabled;
    let _ = sim.submit_input(Input::PaneFact {
        pane: PaneId::new(0),
        fact: PaneFact::KeyModes(modes),
    });

    let bracketed_del = sim.run_list(&[
        b"paste-buffer",
        b"-p",
        b"-d",
        b"-S",
        b"-s",
        b"::",
        b"-t",
        b"%0",
    ]);
    assert_eq!(bracketed_del.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        bracketed_del.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"\x1b[200~a\x01::b\x1b[201~".to_vec(),
        }]
    );
    assert_eq!(sim.run_strs(&["list-buffers"]).reply.kind, ok_lines(&[]));

    let missing_buf = sim.run_strs(&["paste-buffer", "-b", "missing", "-t", "%0"]);
    assert_eq!(
        missing_buf.reply.kind,
        ReplyKind::Error {
            message: b"no buffer missing".to_vec(),
        }
    );

    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut output = Output::new();
    engine.submit(
        0,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"dead", b"cat", b"-"],
        },
        &mut output,
    );
    let start_req = output.requests()[0].id;
    assert!(matches!(
        output.requests()[0].kind,
        RequestKind::StartPane { .. }
    ));
    output.clear();
    engine.submit(
        1,
        Input::Completion {
            request: start_req,
            outcome: CompletionOutcome::Started { pid: 0 },
        },
        &mut output,
    );
    output.clear();
    engine.submit(
        2,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"paste-buffer", b"-b", b"missing", b"-t", b"%0"],
        },
        &mut output,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Error {
            message: b"target pane has exited".to_vec(),
        }
    );
}

#[test]
fn environment_scopes_visibility_format_and_shell_output() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["show-environment"]).reply.kind,
        ReplyKind::Error {
            message: b"no current session".to_vec(),
        }
    );

    let created = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    assert_eq!(created.reply.kind, ok_lines(&[]));

    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "G", "$`\"\\"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "-r", "GONE"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "-h", "SECRET", "v1"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "-r", "SECRET"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&[
            "set-environment",
            "-F",
            "-t",
            "s0",
            "SNAME",
            "#{session_name}"
        ])
        .reply
        .kind,
        ok_lines(&[])
    );

    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "-s"]).reply.kind,
        ok_lines(&[b"G=\"\\$\\`\\\"\\\\\"; export G;", b"unset GONE;",])
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "-h"]).reply.kind,
        ok_lines(&[b"-SECRET"])
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "SECRET"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-t", "s0", "SNAME"])
            .reply
            .kind,
        ok_lines(&[b"SNAME=s0"])
    );

    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "-u", "G"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "G"]).reply.kind,
        ReplyKind::Error {
            message: b"unknown variable: G".to_vec(),
        }
    );

    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "-t", "missing", "OK", "1"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "-t", "missing", "OK"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"no such session: missing".to_vec(),
        }
    );

    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "", "1"]).reply.kind,
        ReplyKind::Error {
            message: b"empty variable name".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "A=B", "1"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"variable name contains =".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "-u", "OK", "v"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"can't specify a value with -u".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "-r", "OK", "v"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"can't specify a value with -r".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "OK"]).reply.kind,
        ReplyKind::Error {
            message: b"no value specified".to_vec(),
        }
    );

    let overlong_env = vec![b'A'; 4_097];
    let limit_hit = sim.run_list(&[b"set-environment", b"-g", &overlong_env, b"1"]);
    assert_eq!(
        limit_hit.replies[0].kind,
        ReplyKind::Error {
            message: b"limit reached for environment name bytes (max 4096)".to_vec(),
        }
    );
    assert_eq!(
        limit_hit.differences,
        vec![Difference::new("limit.env.name-bytes")]
    );
}

#[test]
fn recorded_store_fixes_exact_values() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let created = sim.run_strs(&["new-session", "-d", "-s", "a", "-n", "w0", "cat", "-"]);
    assert_eq!(created.reply.kind, ok_lines(&[]));

    let setenv_at = sim.run_list(&[
        b"set-environment",
        b"-g",
        b"-t",
        b"@",
        b"X",
        b"1",
        b";",
        b"show-environment",
        b"-g",
        b"X",
    ]);
    assert_eq!(setenv_at.replies.len(), 1);
    assert_eq!(
        setenv_at.replies[0].kind,
        ReplyKind::Error {
            message: b"no current client".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "X"]).reply.kind,
        ReplyKind::Error {
            message: b"unknown variable: X".to_vec(),
        }
    );

    assert_eq!(
        sim.run_strs(&["set-buffer", "-b", "b", "yes"]).reply.kind,
        ok_lines(&[])
    );

    let show_then_print = sim.run_list(&[
        b"show-buffer",
        b"-b",
        b"b",
        b";",
        b"display-message",
        b"-p",
        b"AFTER",
    ]);
    assert_eq!(show_then_print.replies.len(), 2);
    assert_eq!(
        show_then_print.replies[0].kind,
        ReplyKind::OkRaw {
            data: b"yes".to_vec(),
        }
    );
    assert_eq!(show_then_print.replies[1].kind, ok_lines(&[b"AFTER"]));

    let save_then_print = sim.run_list(&[
        b"save-buffer",
        b"-b",
        b"b",
        b"-",
        b";",
        b"display-message",
        b"-p",
        b"AFTER",
    ]);
    assert_eq!(save_then_print.replies.len(), 2);
    assert_eq!(
        save_then_print.replies[0].kind,
        ReplyKind::OkRaw {
            data: b"yes".to_vec(),
        }
    );
    assert_eq!(save_then_print.replies[1].kind, ok_lines(&[b"AFTER"]));

    let print_show_print = sim.run_list(&[
        b"display-message",
        b"-p",
        b"BEFORE",
        b";",
        b"show-buffer",
        b"-b",
        b"b",
        b";",
        b"display-message",
        b"-p",
        b"AFTER",
    ]);
    assert_eq!(print_show_print.replies.len(), 3);
    assert_eq!(print_show_print.replies[0].kind, ok_lines(&[b"BEFORE"]));
    assert_eq!(
        print_show_print.replies[1].kind,
        ReplyKind::OkRaw {
            data: b"yes".to_vec(),
        }
    );
    assert_eq!(print_show_print.replies[2].kind, ok_lines(&[b"AFTER"]));
}

#[test]
fn store_command_parity_fixes() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let created = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s0",
        "-c",
        "/session-dir",
        "cat",
        "-",
    ]);
    assert_eq!(created.reply.kind, ok_lines(&[]));

    let term = connect_client(
        &mut sim,
        b"term0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        TerminalFeatures::UTF8.union(TerminalFeatures::CLIPBOARD),
    );

    assert_eq!(
        sim.run_strs(&["set-option", "-s", "set-clipboard", "off"])
            .reply
            .kind,
        ok_lines(&[])
    );
    let set_w = sim.run_list(&[b"set-buffer", b"-w", b"-t", b"term0", b"-b", b"clip", b"hi"]);
    assert_eq!(set_w.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        set_w.clipboard,
        vec![ClipboardWrite {
            client: Some(term),
            selection: Vec::new(),
            data: b"hi".to_vec(),
        }]
    );

    sim.set_file(b"/session-dir/rel.bin".to_vec(), b"from-session".to_vec());
    sim.set_file(b"/caller-dir/rel.bin".to_vec(), b"from-caller".to_vec());
    let caller = Caller {
        directory: Some(b"/caller-dir"),
        home: Some(b"/home/u"),
        environment: &[],
    };
    let load_w = sim.run_list_as(
        Some(term),
        caller,
        &[
            b"load-buffer",
            b"-w",
            b"-t",
            b"term0",
            b"-b",
            b"rel",
            b"rel.bin",
        ],
    );
    assert_eq!(load_w.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        load_w.clipboard,
        vec![ClipboardWrite {
            client: Some(term),
            selection: Vec::new(),
            data: b"from-session".to_vec(),
        }]
    );
    let save_rel = sim.run_list_as(
        Some(term),
        caller,
        &[b"save-buffer", b"-b", b"rel", b"out.bin"],
    );
    assert_eq!(save_rel.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        sim.file(b"/session-dir/out.bin"),
        Some(b"from-session".as_slice())
    );
    assert_eq!(sim.file(b"/caller-dir/out.bin"), None);

    assert_eq!(
        sim.run_strs(&["list-buffers", "-f", "#{zz_missing}"])
            .reply
            .kind,
        ok_lines(&[])
    );

    assert_eq!(
        sim.run_strs(&["select-pane", "-d", "-t", "%0"]).reply.kind,
        ok_lines(&[])
    );
    let paste_off = sim.run_list(&[b"paste-buffer", b"-d", b"-b", b"clip", b"-t", b"%0"]);
    assert_eq!(paste_off.replies[0].kind, ok_lines(&[]));
    assert!(paste_off.pane_writes.is_empty());
    assert_eq!(
        sim.run_strs(&["show-buffer", "-b", "clip"]).reply.kind,
        ReplyKind::Error {
            message: b"no buffer clip".to_vec(),
        }
    );

    let setenv_at = sim.run_list_as(
        Some(term),
        caller,
        &[b"set-environment", b"-t", b"@", b"X", b"1"],
    );
    assert_eq!(setenv_at.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        setenv_at.differences,
        vec![Difference::new("find.active-session-unset")]
    );
    let before_view = sim.pane_view_lines().len();
    let showenv_at = sim.run_list_as(
        Some(term),
        caller,
        &[b"show-environment", b"-t", b"@", b"X"],
    );
    assert_eq!(showenv_at.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        &sim.pane_view_lines()[before_view..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"X=1".to_vec(),
        }]
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::View)
    );
    assert_eq!(
        showenv_at.differences,
        vec![Difference::new("find.active-session-unset")]
    );

    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "LOAD_HOOK", "no"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "SAVE_HOOK", "no"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-environment", "-g", "ERR_HOOK", "no"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&[
            "set-hook",
            "-g",
            "after-load-buffer",
            "set-environment -g LOAD_HOOK yes",
        ])
        .reply
        .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&[
            "set-hook",
            "-g",
            "after-save-buffer",
            "set-environment -g SAVE_HOOK yes",
        ])
        .reply
        .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&[
            "set-hook",
            "-g",
            "command-error",
            "set-environment -g ERR_HOOK yes",
        ])
        .reply
        .kind,
        ok_lines(&[])
    );
    let load_fail_group = sim.run_list(&[
        b"load-buffer",
        b"/missing/file",
        b";",
        b"display-message",
        b"-p",
        b"AFTER",
    ]);
    assert_eq!(load_fail_group.replies.len(), 3);
    assert_eq!(
        load_fail_group.replies[0].kind,
        ReplyKind::Error {
            message: b"No such file or directory: /missing/file".to_vec(),
        }
    );
    assert_eq!(load_fail_group.replies[1].kind, ok_lines(&[]));
    assert_eq!(load_fail_group.replies[2].kind, ok_lines(&[b"AFTER"]));
    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "LOAD_HOOK"])
            .reply
            .kind,
        ok_lines(&[b"LOAD_HOOK=yes"])
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "ERR_HOOK"])
            .reply
            .kind,
        ok_lines(&[b"ERR_HOOK=no"])
    );

    sim.fail_next_file_write(b"No such file or directory");
    let save_fail = sim.run_list(&[b"save-buffer", b"-b", b"rel", b"/missing/out"]);
    assert_eq!(
        save_fail.replies[0].kind,
        ReplyKind::Error {
            message: b"No such file or directory: /missing/out".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "SAVE_HOOK"])
            .reply
            .kind,
        ok_lines(&[b"SAVE_HOOK=yes"])
    );
    assert_eq!(
        sim.run_strs(&["show-environment", "-g", "ERR_HOOK"])
            .reply
            .kind,
        ok_lines(&[b"ERR_HOOK=no"])
    );

    let mut boot = Sim::try_new(test_limits()).unwrap();
    boot.set_file(b"-".to_vec(), b"should-not-read".to_vec());
    boot.set_file(
        b"/boot.conf".to_vec(),
        b"set-buffer -b b data\nload-buffer -\nsave-buffer -b b -\n".to_vec(),
    );
    boot.begin_startup_config();
    let boot_step = boot.run_list(&[b"source-file", b"/boot.conf"]);
    let errors: Vec<Vec<u8>> = boot_step
        .replies
        .iter()
        .filter_map(|reply| match &reply.kind {
            ReplyKind::Error { message } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        errors,
        vec![
            b"Bad file descriptor: -".to_vec(),
            b"Bad file descriptor: -".to_vec(),
        ]
    );
    let _ = boot.finish_startup_config();
    assert_eq!(
        boot.run_strs(&["list-buffers", "-F", "#{buffer_name}"])
            .reply
            .kind,
        ok_lines(&[b"b"])
    );
}

#[test]
fn show_buffer_without_client_records_difference_instead_of_crashing() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "payload\n"]);
    let _ = sim.run_strs(&["set-hook", "-g", "session-renamed", "show-buffer -b b0"]);

    let hook_step = sim.run_list(&[b"rename-session", b"-t", b"s0", b"s1"]);
    assert_eq!(hook_step.replies[0].kind, ok_lines(&[]));
    assert!(
        hook_step
            .differences
            .contains(&Difference::new("server.show-buffer-no-client"))
    );

    let mut boot = Sim::try_new(test_limits()).unwrap();
    boot.set_file(
        b"/boot-show.conf".to_vec(),
        b"set-buffer -b bootbuf hello\nshow-buffer -b bootbuf\n".to_vec(),
    );
    boot.begin_startup_config();
    let boot_step = boot.run_list(&[b"source-file", b"/boot-show.conf"]);
    assert!(
        boot_step
            .differences
            .contains(&Difference::new("server.show-buffer-no-client"))
    );
    let _ = boot.finish_startup_config();

    let cli_step = sim.run_list(&[b"show-buffer", b"-b", b"b0"]);
    assert_eq!(
        cli_step.replies[0].kind,
        ReplyKind::OkRaw {
            data: b"payload\n".to_vec(),
        }
    );
    assert!(
        !cli_step
            .differences
            .contains(&Difference::new("server.show-buffer-no-client"))
    );
}

#[test]
fn list_buffers_format_has_no_pane_context() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "hi"]);
    let out = sim.run_strs(&[
        "list-buffers",
        "-F",
        "#{buffer_name}|#{cursor_shape}|#{cursor_x}|#{pane_id}",
    ]);
    assert_eq!(
        out.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"b0|||".to_vec()]
        }
    );
}

#[test]
fn show_buffer_attached_terminal_truncates_at_nul_and_adds_trailing_empty_line() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let term = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        TerminalFeatures::UTF8,
    );
    sim.set_file(b"/tmp/show-buf-r4".to_vec(), b"ab\0cd\nef\n".to_vec());
    let _ = sim.run_strs(&["load-buffer", "-b", "b0", "/tmp/show-buf-r4"]);
    let before = sim.pane_view_lines().len();
    let step = sim.run_list_as(Some(term), Caller::empty(), &[b"show-buffer", b"-b", b"b0"]);
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        &sim.pane_view_lines()[before..],
        &[
            PaneViewLine {
                pane: PaneId::new(0),
                line: b"ab".to_vec(),
            },
            PaneViewLine {
                pane: PaneId::new(0),
                line: b"ef".to_vec(),
            },
            PaneViewLine {
                pane: PaneId::new(0),
                line: Vec::new(),
            },
        ]
    );
}
