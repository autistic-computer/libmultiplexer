use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, CopyAction, Difference, Input, KeyCode, KeyParse, PaneFact,
    PaneModeKind, ReplyKind, TerminalFeatures,
};
use multiplexer_sim::{ClientAction, PaneViewLine, PaneWrite, Sim};
use multiplexer_state::{
    ClientId, Limits, PaneId, SessionId,
    keys::{
        BracketedPasteMode, CursorKeyMode, ExtendedKeysFormat, ExtendedKeysMode, KeypadMode,
        PaneKeyModes,
    },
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
) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name,
        tty: b"/dev/pts/0",
        kind,
        session,
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    match &step.replies[0].kind {
        ReplyKind::ClientConnected { client } => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    }
}

#[test]
fn bind_unbind_and_list_keys_default_and_formatted() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let created = sim.run_strs(&["new-session", "-d", "-s", "work", "cat", "-"]);
    assert_eq!(created.reply.kind, ReplyKind::Ok { lines: Vec::new() });

    let b1 = sim.run_strs(&[
        "bind-key",
        "-T",
        "demo",
        "-r",
        "-N",
        "say hi",
        "a",
        "display-message",
        "-p",
        "hi",
    ]);
    assert_eq!(b1.reply.kind, ReplyKind::Ok { lines: Vec::new() });

    let b2 =
        sim.run_text(b"bind-key -T demo b { display-message -p one ; display-message -p two }");
    assert_eq!(b2.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });

    let b3 = sim.run_strs(&["bind-key", "-T", "demo", "-N", "updated", "b"]);
    assert_eq!(b3.reply.kind, ReplyKind::Ok { lines: Vec::new() });

    let default_list = sim.run_strs(&["list-keys", "-T", "demo"]);
    assert_eq!(
        default_list.reply.kind,
        ReplyKind::Ok {
            lines: vec![
                b"bind-key -r -T demo a display-message -p hi".to_vec(),
                b"bind-key    -T demo b display-message -p one \\; display-message -p two".to_vec(),
            ],
        }
    );

    let client = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    let fmt_step = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"list-keys",
            b"-T",
            b"demo",
            b"-O",
            b"key",
            b"-r",
            b"-P",
            b"PRE",
            b"-F",
            b"#{session_name}|#{notes_only}|#{key_has_repeat}|#{key_string_width}|#{key_table_width}|#{key_repeat}|#{key_note}|#{key_prefix}|#{key_table}|#{key_string}|#{key_command}",
        ],
    );
    assert_eq!(
        fmt_step.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![
                b"work|0|1|1|4|0|updated|PRE|demo|b|display-message -p one \\; display-message -p two"
                    .to_vec(),
                b"work|0|1|1|4|1|say hi|PRE|demo|a|display-message -p hi".to_vec(),
            ],
        }
    );

    let single_notes = sim.run_strs(&[
        "list-keys",
        "-T",
        "demo",
        "-1",
        "-N",
        "-F",
        "#{notes_only}:#{key_string}:#{key_note}",
    ]);
    assert_eq!(
        single_notes.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"1:a:say hi".to_vec()],
        }
    );

    let term = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let status_step = sim.run_list_as(
        Some(term),
        Caller::empty(),
        &[b"list-keys", b"-T", b"demo", b"-1", b"-F", b"#{key_string}"],
    );
    assert_eq!(
        status_step.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        status_step.client_actions,
        vec![ClientAction::StatusMessage {
            client: term,
            message: b"a".to_vec(),
            delay_ms: 750,
            ignore_keys: false,
            ignore_styles: true,
        }]
    );
    assert_eq!(sim.engine().client_message(term), Some(b"a".as_slice()));

    let quiet_abort = sim.run_text(b"unbind-key -q -T missing a; display-message -p after");
    assert_eq!(quiet_abort.replies.len(), 1);
    assert_eq!(
        quiet_abort.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let unbind_a = sim.run_strs(&["unbind-key", "-T", "demo", "a"]);
    assert_eq!(unbind_a.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let after_unbind = sim.run_strs(&["list-keys", "-T", "demo", "-F", "#{key_string}"]);
    assert_eq!(
        after_unbind.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"b".to_vec()],
        }
    );

    let unbind_all = sim.run_strs(&["unbind-key", "-aT", "demo"]);
    assert_eq!(unbind_all.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let missing = sim.run_strs(&["list-keys", "-T", "demo"]);
    assert_eq!(
        missing.reply.kind,
        ReplyKind::Error {
            message: b"table demo doesn't exist".to_vec(),
        }
    );
}

#[test]
fn send_keys_encoding_modes_repeat_reset_and_prefix() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "s0", "cat", "-"]);
    let p0 = PaneId::new(0);
    let p1 = PaneId::new(1);

    let named = sim.run_list(&[b"send-keys", b"-t", b"%0", b"C-a", b"Enter", b"hi"]);
    assert_eq!(named.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        named.pane_writes,
        vec![PaneWrite {
            pane: p0,
            data: b"\x01\rhi".to_vec(),
        }]
    );

    let literal = sim.run_list(&[b"send-keys", b"-t", b"%0", b"-l", b"Enter"]);
    assert_eq!(literal.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        literal.pane_writes,
        vec![PaneWrite {
            pane: p0,
            data: b"Enter".to_vec(),
        }]
    );

    let hex = sim.run_list(&[b"send-keys", b"-t", b"%0", b"-H", b"41", b"zz", b"0a"]);
    assert_eq!(hex.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        hex.pane_writes,
        vec![PaneWrite {
            pane: p0,
            data: b"A\n".to_vec(),
        }]
    );

    let repeated = sim.run_list(&[
        b"send-keys",
        b"-t",
        b"%1",
        b"-N",
        b"#{session_windows}",
        b"x",
    ]);
    assert_eq!(
        repeated.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        repeated.pane_writes,
        vec![PaneWrite {
            pane: p1,
            data: b"xx".to_vec(),
        }]
    );

    let bad_repeat = sim.run_strs(&["send-keys", "-t", "%0", "-N", "0", "a"]);
    assert_eq!(
        bad_repeat.reply.kind,
        ReplyKind::Error {
            message: b"repeat count too small".to_vec(),
        }
    );

    let mouse = sim.run_strs(&["send-keys", "-t", "%0", "-M"]);
    assert_eq!(
        mouse.reply.kind,
        ReplyKind::Error {
            message: b"no mouse target".to_vec(),
        }
    );

    let modes = PaneKeyModes {
        cursor_keys: CursorKeyMode::Application,
        keypad: KeypadMode::Application,
        bracketed_paste: BracketedPasteMode::Enabled,
        extended_keys: ExtendedKeysMode::Mode1,
        extended_keys_format: ExtendedKeysFormat::CsiU,
        ..PaneKeyModes::standard()
    };
    let fact_step = sim.submit_input(Input::PaneFact {
        pane: p0,
        fact: PaneFact::KeyModes(modes),
    });
    assert_eq!(
        fact_step.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let app_up = sim.run_list(&[b"send-keys", b"-t", b"%0", b"Up", b"KP1"]);
    assert_eq!(
        app_up.pane_writes,
        vec![PaneWrite {
            pane: p0,
            data: b"\x1bOA\x1bOq".to_vec(),
        }]
    );

    let reset_step = sim.run_list(&[b"send-keys", b"-t", b"%0", b"-R", b"Up", b"KP1"]);
    assert_eq!(sim.reset_panes(), &[p0]);
    assert_eq!(
        reset_step.pane_writes,
        vec![PaneWrite {
            pane: p0,
            data: b"\x1b[A1".to_vec(),
        }]
    );

    let primary_prefix = sim.run_list(&[b"send-prefix", b"-t", b"%0"]);
    assert_eq!(
        primary_prefix.pane_writes,
        vec![PaneWrite {
            pane: p0,
            data: vec![0x02],
        }]
    );

    let secondary_prefix = sim.run_list(&[b"send-prefix", b"-2", b"-t", b"%0"]);
    assert!(secondary_prefix.pane_writes.is_empty());
}

#[test]
fn send_keys_client_key_table_dispatch_and_repeat() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let client = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );

    let _ = sim.run_strs(&["bind-key", "-r", "z", "display-message", "-p", "hit"]);
    let _ = sim.run_strs(&["bind-key", "-n", "F2", "send-keys"]);

    let dispatched = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"send-keys", b"-K", b"C-b", b"z", b"z"],
    );
    let begin_numbers: Vec<u32> = dispatched
        .client_bytes
        .iter()
        .filter_map(|message| message.data.strip_prefix(b"%begin "))
        .map(|guard| {
            let fields = str::from_utf8(guard).unwrap();
            fields
                .split_ascii_whitespace()
                .nth(1)
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    let [submission, binding, repeated] = begin_numbers.as_slice() else {
        panic!("expected three guards, got {begin_numbers:?}");
    };
    assert_eq!([binding - submission, repeated - submission], [3, 5]);
    let control: Vec<String> = dispatched
        .client_bytes
        .iter()
        .map(|message| String::from_utf8(message.data.clone()).unwrap())
        .collect();
    assert_eq!(
        control,
        vec![
            format!("%begin 0 {submission} 0"),
            format!("%end 0 {submission} 0"),
            format!("%begin 0 {binding} 0"),
            "hit".to_owned(),
            format!("%end 0 {binding} 0"),
            format!("%begin 0 {repeated} 0"),
            "hit".to_owned(),
            format!("%end 0 {repeated} 0"),
        ]
    );
    assert_eq!(dispatched.replies.len(), 3);
    assert_eq!(
        dispatched.replies[1].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        dispatched.replies[2].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.engine().client_key_table(client),
        Some(b"prefix".as_slice())
    );

    let _ = sim.run_strs(&["unbind-key", "-aT", "prefix"]);
    assert_eq!(
        sim.engine().client_key_table(client),
        Some(b"root".as_slice())
    );

    let forwarded = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"send-keys", b"-K", b"a", b"F2"],
    );
    assert_eq!(
        forwarded.pane_writes,
        vec![
            PaneWrite {
                pane: PaneId::new(0),
                data: b"a".to_vec(),
            },
            PaneWrite {
                pane: PaneId::new(0),
                data: b"\x1bOQ".to_vec(),
            },
        ]
    );
}

#[test]
fn send_keys_copy_mode_commands_and_key_table() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "work", "cat", "-"]);
    let p0 = PaneId::new(0);

    let not_in_mode = sim.run_strs(&["send-keys", "-t", "%0", "-X", "cursor-down"]);
    assert_eq!(
        not_in_mode.reply.kind,
        ReplyKind::Error {
            message: b"not in a mode".to_vec(),
        }
    );

    let enter = sim.run_strs(&["copy-mode", "-t", "%0"]);
    assert_eq!(enter.reply.kind, ReplyKind::Ok { lines: Vec::new() });

    let toggle = sim.run_strs(&["send-keys", "-t", "%0", "-X", "line-numbers-toggle"]);
    assert_eq!(toggle.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(sim.copy_actions().is_empty());
    assert!(
        sim.engine()
            .pane_copy_settings(p0)
            .unwrap()
            .line_numbers_active()
    );

    let move_down = sim.run_strs(&["send-keys", "-t", "%0", "-N", "3", "-X", "cursor-down"]);
    assert_eq!(move_down.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.copy_actions().len(), 1);
    assert_eq!(sim.copy_actions()[0].pane, p0);
    assert_eq!(sim.copy_actions()[0].action, CopyAction::CursorDown);
    assert_eq!(sim.copy_actions()[0].repeat_count, 3);
    assert_eq!(sim.engine().pane_copy_repeat_prefix(p0), Some(1));

    let search_empty = sim.run_strs(&[
        "send-keys",
        "-t",
        "%0",
        "-F",
        "-X",
        "search-forward",
        "#{session_name}",
    ]);
    assert_eq!(search_empty.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(
        sim.engine()
            .pane_copy_settings(p0)
            .unwrap()
            .search
            .is_none()
    );

    let search = sim.run_strs(&[
        "send-keys",
        "-t",
        "%0",
        "-F",
        "-X",
        "search-forward",
        "#{pane_id}",
    ]);
    assert_eq!(search.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.engine()
            .pane_copy_settings(p0)
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .text,
        b"%0"
    );

    let empty_inc = sim.run_strs(&[
        "send-keys",
        "-t",
        "%0",
        "-X",
        "search-forward-incremental",
        "",
    ]);
    assert_eq!(
        empty_inc.reply.kind,
        ReplyKind::Error {
            message: b"command search-forward-incremental: empty incremental search argument"
                .to_vec(),
        }
    );
    assert_eq!(
        empty_inc.differences,
        vec![Difference::new("modes.copy-incremental-empty-argument")]
    );

    let quit_via_key = sim.run_list(&[b"send-keys", b"-t", b"%0", b"q"]);
    assert_eq!(
        quit_via_key.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert!(sim.engine().pane_copy_settings(p0).is_none());
}

#[test]
fn recorded_key_fixes_limits_and_unsupported_keys() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let client = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );

    let _ = sim.run_strs(&["unbind-key", "-aT", "prefix"]);
    let notes_default = sim.run_strs(&["list-keys", "-N"]);
    assert_eq!(
        notes_default.reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        notes_default.differences,
        vec![Difference::new("keys.list-notes-missing-table-exit")]
    );

    let notes_fmt = sim.run_strs(&["list-keys", "-N", "-F", "#{key_string}"]);
    assert_eq!(notes_fmt.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        notes_fmt.differences,
        vec![Difference::new("keys.list-notes-missing-table-exit")]
    );

    let ctrl_nul = sim.run_list(&[b"send-keys", b"-t", b"%0", b"C-[NUL]"]);
    assert_eq!(
        ctrl_nul.differences,
        vec![Difference::new("keys.ctrl-nul-strchr")]
    );
    assert_eq!(
        ctrl_nul.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"C-[NUL]".to_vec(),
        }]
    );

    let meta_ctrl = sim.run_list(&[b"send-keys", b"-t", b"%0", b"M-C-#"]);
    assert_eq!(
        meta_ctrl.differences,
        vec![Difference::new("keys.meta-ctrl-reject-partial")]
    );
    assert_eq!(
        meta_ctrl.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"M-C-#".to_vec(),
        }]
    );

    let write_cap = sim.run_strs(&["send-keys", "-t", "%0", "-N", "1048577", "-l", "a"]);
    assert_eq!(
        write_cap.reply.kind,
        ReplyKind::Error {
            message: b"pane write too large (max 1048576 bytes)".to_vec(),
        }
    );
    assert_eq!(
        write_cap.differences,
        vec![Difference::new("limit.keys.pane-write-bytes")]
    );

    let dispatch_cap = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"send-keys",
            b"-t",
            b"%0",
            b"-K",
            b"-N",
            b"65537",
            b"-l",
            b"a",
        ],
    );
    assert_eq!(
        dispatch_cap.replies[0].kind,
        ReplyKind::Error {
            message: b"too many keys dispatched in one command (max 65536)".to_vec(),
        }
    );
    assert_eq!(
        dispatch_cap.differences,
        vec![Difference::new("limit.keys.dispatch-count")]
    );

    let hex_key = sim.run_strs(&["bind-key", "0x41", "list-sessions"]);
    assert_eq!(hex_key.reply.kind, ReplyKind::Ok { lines: Vec::new() });
}

#[test]
fn bind_global_env_braces_unbind_recreate_format_and_user1000() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let _ = sim.run_strs(&["set-environment", "-g", "FOO", "hi"]);
    assert_eq!(
        sim.run_strs(&["bind-key", "-T", "demo", "a", "display-message -p \"$FOO\""])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["list-keys", "-T", "demo", "-F", "#{key_command}", "a"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"display-message -p hi".to_vec()],
        }
    );
    assert_eq!(
        sim.run_text(b"bind-key -r -T demo b if-shell true { display-message -p hi }")
            .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&[
            "list-keys",
            "-T",
            "demo",
            "-F",
            "#{key_string}:#{?key_repeat,yes,no}|#{unknown_var}",
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"a:no|".to_vec(), b"b:yes|".to_vec()],
        }
    );

    let _ = sim.run_strs(&["set-option", "-t", "s0", "key-table", "demo"]);
    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    assert_eq!(sim.engine().client_key_table(c0), Some(b"demo".as_slice()));
    let _ = sim.run_strs(&["unbind-key", "-aT", "demo"]);
    assert_eq!(
        sim.run_strs(&["list-keys", "-T", "demo"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let _ = sim.run_strs(&["bind-key", "-T", "other", "x", "list-sessions"]);
    let _ = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[b"switch-client", b"-T", b"other"],
    );
    let _ = sim.run_strs(&["unbind-key", "-aT", "other"]);
    assert_eq!(sim.engine().client_key_table(c0), Some(b"demo".as_slice()));
    assert_eq!(
        sim.run_strs(&["list-keys", "-T", "other"]).reply.kind,
        ReplyKind::Error {
            message: b"table other doesn't exist".to_vec(),
        }
    );

    let _ = sim.run_strs(&["bind-key", "-T", "demo", "User1000", "list-sessions"]);
    let u1000 = sim.run_strs(&["list-keys", "-T", "demo", "-F", "#{key_string}", "User1000"]);
    assert_eq!(
        u1000.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"User1000".to_vec()],
        }
    );
    assert_eq!(
        u1000.differences,
        vec![Difference::new("options.user1000-truncated")]
    );
}

#[test]
fn send_keys_readonly_input_off_pane_modes_and_per_key_queue() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let ro = connect_client(
        &mut sim,
        b"ro",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let _ = sim.run_strs(&["refresh-client", "-t", "ro", "-f", "read-only"]);
    assert_eq!(
        sim.run_strs(&["send-keys", "-c", "ro", "-N", "0", "a"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"client is read-only".to_vec(),
        }
    );
    let _ = sim.run_strs(&["copy-mode", "-t", "%0"]);
    assert_eq!(
        sim.run_strs(&["send-keys", "-c", "ro", "-t", "%0", "-X", "cursor-down"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let _ = sim.run_strs(&["copy-mode", "-q", "-t", "%0"]);
    let _ = sim.submit_input(Input::ClientDisconnected { client: ro });

    let _ = sim.run_strs(&["select-pane", "-d", "-t", "%0"]);
    let disabled = sim.run_list(&[b"send-keys", b"-t", b"%0", b"a"]);
    assert_eq!(
        disabled.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert!(disabled.pane_writes.is_empty());
    let _ = sim.run_strs(&["select-pane", "-e", "-t", "%0"]);

    let _ = sim.run_strs(&["clock-mode", "-t", "%0"]);
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Clock)
    );
    let _ = sim.run_strs(&["send-keys", "-t", "%0", "a"]);
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Clock)
    );

    let rw = connect_client(
        &mut sim,
        b"rw",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    let _ = sim.run_list_as(
        Some(rw),
        Caller::empty(),
        &[b"send-keys", b"-t", b"%0", b"a"],
    );
    assert_eq!(sim.engine().pane_top_mode(PaneId::new(0)), None);

    let _ = sim.run_strs(&["clock-mode", "-t", "%0"]);
    let mouse_name = sim.run_list_as(
        Some(rw),
        Caller::empty(),
        &[b"send-keys", b"-t", b"%0", b"MouseDown1Pane"],
    );
    assert_eq!(sim.engine().pane_top_mode(PaneId::new(0)), None);
    let typed: Vec<u8> = mouse_name
        .pane_writes
        .iter()
        .flat_map(|write| write.data.iter().copied())
        .collect();
    assert_eq!(typed, b"ouseDown1Pane");

    let repeated_mouse_name: [&[u8]; 6] = [
        b"send-keys",
        b"-t",
        b"%0",
        b"-N",
        b"5000",
        b"MouseDown1Pane",
    ];
    let _ = sim.run_strs(&["unbind-key", "-T", "copy-mode", "MouseDown1Pane"]);
    let _ = sim.run_strs(&["copy-mode", "-t", "%0"]);
    let in_table_mode = sim.run_list_as(Some(rw), Caller::empty(), &repeated_mouse_name);
    assert_eq!(
        in_table_mode.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(in_table_mode.differences, Vec::new());
    let _ = sim.run_strs(&["send-keys", "-t", "%0", "-X", "cancel"]);
    assert_eq!(sim.engine().pane_top_mode(PaneId::new(0)), None);
    let _ = sim.run_strs(&["clock-mode", "-t", "%0"]);
    let as_letters = sim.run_list_as(Some(rw), Caller::empty(), &repeated_mouse_name);
    assert_eq!(
        as_letters.replies[0].kind,
        ReplyKind::Error {
            message: b"too many keys dispatched in one command (max 65536)".to_vec(),
        }
    );
    assert_eq!(
        as_letters.differences,
        vec![Difference::new("limit.keys.dispatch-count")]
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Clock)
    );
    let _ = sim.run_list_as(
        Some(rw),
        Caller::empty(),
        &[b"send-keys", b"-t", b"%0", b"a"],
    );
    assert_eq!(sim.engine().pane_top_mode(PaneId::new(0)), None);
    let _ = sim.run_strs(&["bind-key", "-n", "a", "switch-client", "-T", "demo"]);
    let _ = sim.run_strs(&["bind-key", "-T", "demo", "b", "display-message", "-p", "ok"]);
    let chained = sim.run_list_as(
        Some(rw),
        Caller::empty(),
        &[b"send-keys", b"-K", b"a", b"b"],
    );
    assert!(
        chained
            .client_bytes
            .iter()
            .any(|message| message.client == rw && message.data == b"ok")
    );
}

fn parse_key(name: &[u8]) -> KeyCode {
    let KeyParse::Key(code) = KeyCode::parse(name) else {
        panic!("invalid test key {:?}", String::from_utf8_lossy(name));
    };
    code
}

#[test]
fn bound_multi_command_and_brace_block_run_on_typed_key_and_send_keys_k() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"]);
    let term = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    assert_eq!(
        sim.run_text(b"bind-key x 'display-message -p A ; display-message -p B'")
            .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_text(b"bind-key y display-message -p A \\; display-message -p B")
            .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_text(b"bind-key -n b if-shell -F 1 { display-message -p block }")
            .replies[0]
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let _ = sim.send_key(term, parse_key(b"C-b"));
    sim.advance_ms(20);
    let before_typed = sim.pane_view_lines().len();
    let typed = sim.send_key(term, parse_key(b"x"));
    let typed_kinds: Vec<ReplyKind> = typed.replies.into_iter().map(|r| r.kind).collect();
    assert_eq!(
        typed_kinds,
        vec![
            ReplyKind::Ok { lines: Vec::new() },
            ReplyKind::Ok { lines: Vec::new() },
        ]
    );
    assert_eq!(
        &sim.pane_view_lines()[before_typed..],
        &[
            PaneViewLine {
                pane: PaneId::new(0),
                line: b"A".to_vec(),
            },
            PaneViewLine {
                pane: PaneId::new(0),
                line: b"B".to_vec(),
            },
        ]
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::View)
    );
    let _ = sim.send_key(term, parse_key(b"q"));
    assert_eq!(sim.engine().pane_top_mode(PaneId::new(0)), None);

    sim.advance_ms(20);
    let _ = sim.send_key(term, parse_key(b"C-b"));
    sim.advance_ms(20);
    let before_multi = sim.pane_view_lines().len();
    let typed_multi = sim.send_key(term, parse_key(b"y"));
    let multi_kinds: Vec<ReplyKind> = typed_multi.replies.into_iter().map(|r| r.kind).collect();
    assert_eq!(
        multi_kinds,
        vec![
            ReplyKind::Ok { lines: Vec::new() },
            ReplyKind::Ok { lines: Vec::new() },
        ]
    );
    assert_eq!(
        &sim.pane_view_lines()[before_multi..],
        &[
            PaneViewLine {
                pane: PaneId::new(0),
                line: b"A".to_vec(),
            },
            PaneViewLine {
                pane: PaneId::new(0),
                line: b"B".to_vec(),
            },
        ]
    );
    let _ = sim.send_key(term, parse_key(b"q"));

    sim.advance_ms(20);
    let before_sent = sim.pane_view_lines().len();
    let sent = sim.run_list_as(
        Some(term),
        Caller::empty(),
        &[b"send-keys", b"-K", b"C-b", b"x"],
    );
    let sent_kinds: Vec<ReplyKind> = sent.replies.into_iter().map(|r| r.kind).collect();
    assert_eq!(
        sent_kinds,
        vec![
            ReplyKind::Ok { lines: Vec::new() },
            ReplyKind::Ok { lines: Vec::new() },
            ReplyKind::Ok { lines: Vec::new() },
        ]
    );
    assert_eq!(
        &sim.pane_view_lines()[before_sent..],
        &[
            PaneViewLine {
                pane: PaneId::new(0),
                line: b"A".to_vec(),
            },
            PaneViewLine {
                pane: PaneId::new(0),
                line: b"B".to_vec(),
            },
        ]
    );
    let _ = sim.send_key(term, parse_key(b"q"));

    sim.advance_ms(20);
    let before_block = sim.pane_view_lines().len();
    let block_typed = sim.send_key(term, parse_key(b"b"));
    let block_kinds: Vec<ReplyKind> = block_typed.replies.into_iter().map(|r| r.kind).collect();
    assert_eq!(
        block_kinds,
        vec![
            ReplyKind::Ok { lines: Vec::new() },
            ReplyKind::Ok { lines: Vec::new() },
        ]
    );
    assert_eq!(
        &sim.pane_view_lines()[before_block..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"block".to_vec(),
        }]
    );
}

#[test]
fn unicode_ctrl_and_high_byte_keys_in_binds_send_keys_and_options() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "ks", "-n", "main", "cat", "-"]);
    let _ = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    for line in [
        "bind-key -T root 0x7f display-message -p del",
        "bind-key -T root 0x80 display-message -p high",
        "bind-key -T root é set-option -g @khit acute",
        "bind-key -T root 🚀 set-option -g @krocket yes",
    ] {
        assert_eq!(
            sim.run_text(line.as_bytes()).replies[0].kind,
            ReplyKind::Ok { lines: Vec::new() }
        );
    }
    for (key, expected) in [
        (
            "0x7f",
            b"bind-key  -T root \\177 display-message -p del".as_slice(),
        ),
        (
            "é",
            "bind-key  -T root é set-option -g @khit acute".as_bytes(),
        ),
        (
            "🚀",
            "bind-key  -T root 🚀 set-option -g @krocket yes".as_bytes(),
        ),
    ] {
        assert_eq!(
            sim.run_strs(&["list-keys", "-T", "root", key]).reply.kind,
            ReplyKind::Ok {
                lines: vec![expected.to_vec()],
            }
        );
    }
    let _ = sim.run_list(&[b"send-keys", b"-K", b"-t", b"ks:0.0", "é".as_bytes()]);
    let _ = sim.run_list(&[b"send-keys", b"-K", b"-t", b"ks:0.0", "🚀".as_bytes()]);
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@khit"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"acute".to_vec()],
        }
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@krocket"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"yes".to_vec()],
        }
    );
    for (val, expected) in [("é", "é".as_bytes()), ("0x80", &[0xc2, 0x80][..])] {
        let _ = sim.run_strs(&["set-option", "-g", "prefix", val]);
        assert_eq!(
            sim.run_strs(&["show-options", "-gv", "prefix"]).reply.kind,
            ReplyKind::Ok {
                lines: vec![expected.to_vec()],
            }
        );
    }
}

#[test]
fn codepoint_widths_updates_format_width_and_records_key_code_difference() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "cw", "cat", "-"]);
    let fmt = "#{w;l:é}|#{=1;l:éX}|#{=-1;l:Xé}|#{p4;l:é}";

    assert_eq!(
        sim.run_strs(&["display-message", "-p", fmt]).reply.kind,
        ReplyKind::Ok {
            lines: vec!["1|é|é|é   ".as_bytes().to_vec()],
        }
    );

    let _ = sim.run_strs(&[
        "bind-key",
        "-T",
        "review",
        "é",
        "display-message",
        "-p",
        "hit",
    ]);
    let _ = sim.run_strs(&["set-option", "-s", "codepoint-widths[0]", "U+00E9=2"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", fmt]).reply.kind,
        ReplyKind::Ok {
            lines: vec!["2|||é  ".as_bytes().to_vec()],
        }
    );

    let listed = sim.run_strs(&["list-keys", "-T", "review", "é"]);
    assert_eq!(
        listed.reply.kind,
        ReplyKind::Ok {
            lines: vec![
                "bind-key  -T review é display-message -p hit"
                    .as_bytes()
                    .to_vec()
            ],
        }
    );
    assert_eq!(
        listed.differences,
        vec![Difference::new("keys.codepoint-width-key-code")]
    );

    let listed_fmt = sim.run_strs(&["list-keys", "-T", "review", "-F", "#{key_string}", "é"]);
    assert_eq!(
        listed_fmt.reply.kind,
        ReplyKind::Ok {
            lines: vec!["é".as_bytes().to_vec()],
        }
    );
    assert_eq!(
        listed_fmt.differences,
        vec![Difference::new("keys.codepoint-width-key-code")]
    );

    let unbound = sim.run_strs(&["unbind-key", "-T", "review", "é"]);
    assert_eq!(unbound.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        unbound.differences,
        vec![Difference::new("keys.codepoint-width-key-code")]
    );
    assert_eq!(
        sim.run_strs(&["list-keys", "-T", "review", "é"]).reply.kind,
        ReplyKind::Error {
            message: b"table review doesn't exist".to_vec(),
        }
    );

    let _ = sim.run_strs(&["set-option", "-s", "codepoint-widths[1]", "U+00E0-U+00FF=0"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{w;l:é}|#{w;l:à}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"0|0".to_vec()],
        }
    );
    let _ = sim.run_strs(&["set-option", "-s", "codepoint-widths[2]", "é=2"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{w;l:é}|#{w;l:à}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"2|0".to_vec()],
        }
    );
    let _ = sim.run_strs(&["set-option", "-su", "codepoint-widths"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", fmt]).reply.kind,
        ReplyKind::Ok {
            lines: vec!["1|é|é|é   ".as_bytes().to_vec()],
        }
    );
}

fn control_text(step: &multiplexer_sim::StepOutcome, client: ClientId) -> Vec<String> {
    step.client_bytes
        .iter()
        .filter(|msg| {
            msg.client == client && msg.kind == multiplexer_engine::ClientBytesKind::Control
        })
        .map(|msg| {
            let line = String::from_utf8(msg.data.clone()).unwrap();
            let mut words = line.split(' ');
            match words.next() {
                Some(guard @ ("%begin" | "%end" | "%error")) => {
                    let _ = words.next();
                    format!("{guard} {}", words.collect::<Vec<_>>().join(" "))
                }
                _ => line,
            }
        })
        .collect()
}

#[test]
fn keys_sent_behind_the_key_that_opens_a_prompt_are_typed_into_it() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-ds", "z", "cat", "-"]);
    let _ = sim.run_strs(&["new-window", "-dt", "z", "cat", "-"]);
    let watcher = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    let first = control_text(
        &sim.run_text_as(
            Some(watcher),
            Caller::empty(),
            b"refresh-client -f no-output",
        ),
        watcher,
    );
    let base: u32 = first[0].split(' ').nth(1).unwrap().parse().unwrap();
    let guard = |kind: &str, offset: u32, flags: u32| format!("{kind} {} {flags}", base + offset);

    let typed = sim.run_text_as(
        Some(watcher),
        Caller::empty(),
        b"send-keys -K C-b : s e t Space - g Space @ x Space 1 Enter",
    );
    assert_eq!(
        control_text(&typed, watcher),
        vec![
            guard("%begin", 1, 1),
            guard("%end", 1, 1),
            guard("%begin", 4, 0),
            guard("%end", 4, 0),
            guard("%begin", 17, 0),
            guard("%end", 17, 0),
        ]
    );
    let shown = sim.run_text_as(Some(watcher), Caller::empty(), b"show-options -gv @x");
    assert_eq!(
        control_text(&shown, watcher),
        vec![guard("%begin", 18, 1), guard("%end", 18, 1)]
    );
    assert_eq!(
        shown.replies[0].kind,
        multiplexer_engine::ReplyKind::Ok {
            lines: vec![b"1".to_vec()]
        }
    );

    let confirmed = sim.run_text_as(Some(watcher), Caller::empty(), b"send-keys -K C-b & y");
    assert_eq!(
        control_text(&confirmed, watcher),
        vec![
            guard("%begin", 19, 1),
            guard("%end", 19, 1),
            guard("%begin", 22, 0),
            guard("%end", 22, 0),
            guard("%begin", 24, 0),
            guard("%end", 24, 0),
            "%session-window-changed $0 @1".to_owned(),
            "%window-close @0".to_owned(),
        ]
    );

    let _ = connect_client(
        &mut sim,
        b"term",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let run = |sim: &mut Sim, text: &[u8]| {
        let step = sim.run_text_as(Some(watcher), Caller::empty(), text);
        (control_text(&step, watcher), step.pane_writes.len())
    };
    let (bound, _) = run(
        &mut sim,
        b"bind-key -n X display-message -c term -N -d 60000 hello",
    );
    assert_eq!(bound, vec![guard("%begin", 25, 1), guard("%end", 25, 1)]);
    let behind = run(&mut sim, b"send-keys -K -c term X a b");
    assert_eq!(
        behind,
        (
            vec![
                guard("%begin", 26, 1),
                guard("%end", 26, 1),
                guard("%begin", 28, 0),
                guard("%end", 28, 0),
            ],
            0
        )
    );
    let (after, _) = run(&mut sim, b"send-keys -K -c term c");
    assert_eq!(after, vec![guard("%begin", 31, 1), guard("%end", 31, 1)]);
    let (last, _) = run(&mut sim, b"kill-server");
    assert_eq!(last[0], guard("%begin", 32, 1));
}

#[test]
fn a_key_that_ends_a_prompt_without_being_taken_keeps_its_place_in_the_queue() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-ds", "z", "cat", "-"]);
    let _ = sim.run_strs(&["new-window", "-dt", "z", "cat", "-"]);
    let watcher = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    let first = control_text(
        &sim.run_text_as(
            Some(watcher),
            Caller::empty(),
            b"refresh-client -f no-output",
        ),
        watcher,
    );
    let base: u32 = first[0].split(' ').nth(1).unwrap().parse().unwrap();
    let guards = |items: &[(u32, u32)]| -> Vec<String> {
        items
            .iter()
            .flat_map(|&(offset, flags)| {
                let number = base + offset;
                [
                    format!("%begin {number} {flags}"),
                    format!("%end {number} {flags}"),
                ]
            })
            .collect()
    };
    let mut run = |text: &str| {
        let step = sim.run_text_as(Some(watcher), Caller::empty(), text.as_bytes());
        let shown = match step.replies.first().map(|reply| &reply.kind) {
            Some(ReplyKind::Ok { lines }) => String::from_utf8(lines.concat()).unwrap(),
            _ => String::new(),
        };
        (control_text(&step, watcher), shown)
    };
    for setup in [
        "set-option -g @order \"\"",
        "set-option -g @count none",
        "bind-key -n l \"set-option -gF @order '#{@order}[#{@count}]l'\"",
        "bind-key -n h \"set-option -gF @order '#{@order}h'\"",
        "bind-key -n C-w \"command-prompt -N 'set-option -g @count %%' ; \
         set-option -gF @order '#{@order}b#{@count}'\"",
    ] {
        let _ = run(setup);
    }

    assert_eq!(
        run("send-keys -K C-w 3 l h").0,
        guards(&[(6, 1), (8, 0), (10, 0), (11, 0), (13, 0), (15, 0)])
    );
    assert_eq!(
        run("show-options -gv @order"),
        (guards(&[(16, 1)]), "b3[3]lh".to_owned())
    );

    let _ = run("bind-key -n C-t command-prompt -b -N \"set-option -g @count 'T%%'\"");
    assert_eq!(
        run("send-keys -K C-t 4 l h").0,
        guards(&[(18, 1), (20, 0), (23, 0), (25, 0), (26, 0)])
    );
    assert_eq!(
        run("show-options -gv @order"),
        (guards(&[(27, 1)]), "b3[3]lh[3]lh".to_owned())
    );

    let _ = run("bind-key -n C-u command-prompt -b \"set-option -g @count 'U%%'\"");
    assert_eq!(run("send-keys -K C-u").0, guards(&[(29, 1), (31, 0)]));
    assert_eq!(
        run("send-keys -K 5 Enter l h").0,
        guards(&[(32, 1), (34, 0), (36, 0), (37, 0)])
    );
    assert_eq!(
        run("show-options -gv @order"),
        (guards(&[(38, 1)]), "b3[3]lh[3]lh[T4]lh".to_owned())
    );
    assert_eq!(
        run("show-options -gv @count"),
        (guards(&[(39, 1)]), "U5".to_owned())
    );
}

#[test]
fn tab_completes_option_and_layout_names_behind_the_first_word() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-ds", "z", "cat", "-"]);
    let watcher = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    let mut typed = |keys: &str, option: &str| {
        let send = format!("send-keys -K C-b : {keys} Tab Enter");
        let _ = sim.run_text_as(Some(watcher), Caller::empty(), send.as_bytes());
        let show = format!("show-options -gv {option}");
        let shown = sim.run_text_as(Some(watcher), Caller::empty(), show.as_bytes());
        match &shown.replies[0].kind {
            ReplyKind::Ok { lines } => String::from_utf8(lines.concat()).unwrap(),
            other => panic!("expected the option value, got {other:?}"),
        }
    };

    assert_eq!(
        typed("s e t Space - g Space @ c Space t i l e", "@c"),
        "tiled"
    );
    assert_eq!(
        typed("s e t - o Tab - g Space @ d Space m a i n - v", "@d"),
        "main-vertical"
    );
    assert_eq!(
        typed("s e t Space - g Space @ e Space s t a t u s - k", "@e"),
        "status-keys"
    );
    assert_eq!(typed("s e t Space - g Space @ f Space l s", "@f"), "ls");
}
