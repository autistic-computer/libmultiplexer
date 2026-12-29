use multiplexer_engine::{
    Caller, ClientBytesKind, ClientExitReason, ClientFlags, ClientKind, ClientPeer,
    ClientViewBuffer, Colour, CompletionOutcome, CopyAction, Difference, EDITOR_FILE_BYTES_MAX,
    EngineStartup, ExecutableCheck, Input, KeyCode, KeyParse, MenuBorderLines, MouseButton,
    MouseEncoding, MouseEventKind, MouseModifiers, Output, POPUP_TITLE_BYTES_MAX, PaneExitStatus,
    PaneFactAnswer, PaneFactAnswerValue, PaneFactQuery, PaneFactQueryKind, PaneFactQueryKindRef,
    PaneFactQueryRef, PaneModeKind, PaneMouseModes, PaneSearchCase, PaneSearchMatch, PaneStartMode,
    PaneTerminalModes, PopupFact, PromptFreeze, RawMouseEvent, RedrawScope, ReplyKind, RequestKind,
    SpanKind, TEMP_FILE_PATH_BYTES_MAX, TerminalFeatures, TreeViewBuffer,
};
use multiplexer_sim::{
    ClientAction, CreatedTempFile, OpenedPopup, OwnedPaneFactValue, PaneWrite, PopupWrite,
    ResizedPopup, ScriptedCopyResult, Sim,
};
use multiplexer_state::{
    ClientId, Limits, PaneFlags, PaneId, SessionId, WindowId,
    keys::{CursorKeyMode, PaneKeyModes},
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

fn parse_key(name: &[u8]) -> KeyCode {
    let KeyParse::Key(code) = KeyCode::parse(name) else {
        panic!("invalid test key {:?}", String::from_utf8_lossy(name));
    };
    code
}

fn connect_client(sim: &mut Sim, name: &[u8], session: Option<SessionId>) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name,
        tty: name,
        kind: ClientKind::Terminal,
        session,
        width: 80,
        height: 24,
        features: TerminalFeatures::NONE,
        peer: ClientPeer::ServerOwner,
    });
    match step.replies.first().map(|reply| &reply.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected reply, got {other:?}"),
    }
}

fn send_keys(sim: &mut Sim, client: ClientId, names: &[&[u8]]) -> Vec<ReplyKind> {
    let mut last_replies = Vec::new();
    for name in names {
        let step = sim.send_key(client, parse_key(name));
        last_replies = step.replies.into_iter().map(|r| r.kind).collect();
    }
    last_replies
}

fn send_keys_view_lines(sim: &mut Sim, client: ClientId, names: &[&[u8]]) -> Vec<Vec<u8>> {
    let before = sim.pane_view_lines().len();
    let _ = send_keys(sim, client, names);
    sim.pane_view_lines()[before..]
        .iter()
        .map(|entry| entry.line.clone())
        .collect()
}

fn type_ascii(sim: &mut Sim, client: ClientId, text: &[u8]) {
    for &byte in text {
        let code = KeyCode::from_raw(u64::from(byte));
        let _ = sim.send_key(client, code);
    }
}

fn run_client_strs(
    sim: &mut Sim,
    client: ClientId,
    args: &[&str],
) -> multiplexer_sim::CommandOutcome {
    let bytes: Vec<&[u8]> = args.iter().map(|s| s.as_bytes()).collect();
    let step = sim.run_list_as(Some(client), Caller::empty(), &bytes);
    let reply = step
        .replies
        .into_iter()
        .next()
        .expect("client command produces a reply");
    multiplexer_sim::CommandOutcome {
        reply,
        differences: step.differences,
    }
}

fn setup_alpha_session() -> (Sim, ClientId) {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let created = sim.run_strs(&["new-session", "-d", "-s", "alpha", "-n", "win0", "cat", "-"]);
    assert_eq!(created.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let client = connect_client(&mut sim, b"/dev/ttys001", Some(SessionId::new(0)));
    (sim, client)
}

#[test]
fn chooser_ignores_wheel_and_clicks_below_its_list() {
    let (mut sim, client) = setup_alpha_session();
    for _ in 0..24 {
        let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "cat", "-"]);
    }
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "hello"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let pane = PaneId::new(0);
    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let snap = |sim: &Sim| sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap();
    let offset = |sim: &Sim| {
        let mut buf = TreeViewBuffer::new();
        let _ = sim
            .engine()
            .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut buf)
            .unwrap();
        buf.offset()
    };
    assert_eq!(snap(&sim).current, Some(1));

    let _ = sim.run_strs(&["bind-key", "-n", "C-MouseDown1Pane", "send-keys", "-M"]);
    let press = MouseEventKind::Down(MouseButton::Button1);
    let release = MouseEventKind::Up(Some(MouseButton::Button1));
    let plain = MouseModifiers::NONE;
    let steps = [
        (MouseEventKind::WheelDown, plain, 2, Some(1), 0),
        (MouseEventKind::WheelUp, plain, 2, Some(1), 0),
        (press, plain, 3, Some(3), 0),
        (release, plain, 3, Some(3), 0),
        (press, MouseModifiers::CTRL, 5, Some(3), 0),
        (release, MouseModifiers::CTRL, 5, Some(3), 0),
        (press, plain, 14, Some(14), 1),
        (release, plain, 14, Some(14), 1),
    ];
    for (kind, modifiers, y, expected_cur, expected_off) in steps {
        sim.advance_ms(1_000);
        let _ = sim.send_mouse(
            client,
            RawMouseEvent {
                x: 5,
                y,
                kind,
                modifiers,
                encoding: MouseEncoding::Sgr,
            },
        );
        let s = snap(&sim);
        assert_eq!(s.current, expected_cur);
        assert_eq!(offset(&sim), expected_off);
        assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));
    }
    let _ = sim.send_key(client, parse_key(b"Up"));
    assert_eq!(snap(&sim).current, Some(13));
    assert_eq!(offset(&sim), 1);

    let _ = sim.send_key(client, parse_key(b"q"));
    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w", "-K", "Down"]);
    sim.advance_ms(1_000);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 5,
            y: 4,
            kind: press,
            modifiers: plain,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(snap(&sim).current, Some(4));
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));

    let _ = sim.send_key(client, parse_key(b"q"));
    let _ = run_client_strs(&mut sim, client, &["choose-buffer"]);
    sim.advance_ms(1_000);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 5,
            y: 20,
            kind: press,
            modifiers: plain,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(snap(&sim).current, Some(0));
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Buffer));
}

#[test]
fn chooser_tree_preview_press_scrolls_and_picks_slots() {
    let (mut sim, client) = setup_alpha_session();
    for name in ["w1", "w2", "w3", "w4"] {
        let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", name, "cat", "-"]);
    }
    let _ = sim.run_strs(&["split-window", "-h", "-t", "alpha:1", "cat", "-"]);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "alpha:1", "cat", "-"]);
    let _ = sim.run_strs(&["select-pane", "-t", "alpha:1.0"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let pane = PaneId::new(0);
    let click = |sim: &mut Sim, x: u32, y: u32| {
        sim.advance_ms(1_000);
        let _ = sim.send_mouse(
            client,
            RawMouseEvent {
                x,
                y,
                kind: MouseEventKind::Down(MouseButton::Button1),
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        );
        let _ = sim.send_mouse(
            client,
            RawMouseEvent {
                x,
                y,
                kind: MouseEventKind::Up(Some(MouseButton::Button1)),
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        );
    };

    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-s", "set-option -g @picked '%%'"],
    );
    let mut tree_buf = TreeViewBuffer::new();
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut tree_buf)
        .unwrap();
    assert!(!tree_buf.preview_scroll_left());
    assert!(tree_buf.preview_scroll_right());

    click(&mut sim, 77, 16);
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut tree_buf)
        .unwrap();
    assert!(tree_buf.preview_scroll_left());
    assert!(tree_buf.preview_scroll_right());

    click(&mut sim, 2, 16);
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut tree_buf)
        .unwrap();
    assert!(!tree_buf.preview_scroll_left());
    assert!(tree_buf.preview_scroll_right());

    click(&mut sim, 30, 16);
    assert_eq!(sim.engine().pane_top_mode(pane), None);
    let picked = sim.run_strs(&["show-options", "-gv", "@picked"]);
    assert_eq!(
        picked.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"=alpha:1.".to_vec()],
        }
    );

    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-w", "set-option -g @picked '%%'"],
    );
    let _ = sim.send_key(client, parse_key(b"Down"));
    click(&mut sim, 35, 16);
    assert_eq!(sim.engine().pane_top_mode(pane), None);
    let picked_pane = sim.run_strs(&["show-options", "-gv", "@picked"]);
    assert_eq!(
        picked_pane.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"=alpha:1.%5".to_vec()],
        }
    );

    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "set-option -g @picked '%%'"],
    );
    let _ = sim.send_key(client, parse_key(b"Down"));
    let _ = sim.send_key(client, parse_key(b"Down"));
    let _ = sim.send_key(client, parse_key(b"Down"));
    click(&mut sim, 20, 16);
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));
}

#[test]
fn chooser_button3_menu_supports_keys_mouse_and_all_four_choosers() {
    let (mut sim, client) = setup_alpha_session_utc();
    for name in ["w1", "w2", "w3", "w4"] {
        let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", name, "cat", "-"]);
    }
    let _ = sim.run_strs(&["set-buffer", "-b", "buf0", "payload"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let pane = PaneId::new(0);
    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);

    sim.advance_ms(1_000);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 1,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let win = WindowId::new(0);
    let snap = sim.engine().window_menu_snapshot(win).unwrap();
    assert_eq!(snap.title, b"#[align=centre]0");
    assert_eq!(snap.rows.len(), 12);
    assert_eq!(snap.rows[0].name, b"Select");
    assert_eq!(snap.rows[5].name, b"Tag All");
    assert_eq!(snap.rows[5].key.as_deref(), Some(&b"[DC4]"[..]));
    assert_eq!(snap.choice, None);

    let _ = sim.send_key(client, parse_key(b"t"));
    assert!(sim.engine().window_menu_snapshot(win).is_none());
    let after_tag = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap();
    assert_eq!(after_tag.current, Some(1));
    assert_eq!(after_tag.tagged_count, 1);

    sim.advance_ms(1_000);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 1,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 8,
            kind: MouseEventKind::Drag(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(
        sim.engine().window_menu_snapshot(win).unwrap().choice,
        Some(6)
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 8,
            kind: MouseEventKind::Up(Some(MouseButton::Button3)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert!(sim.engine().window_menu_snapshot(win).is_none());
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(pane, 80, 23)
            .unwrap()
            .tagged_count,
        0
    );

    sim.advance_ms(1_000);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 10,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert!(sim.engine().window_menu_snapshot(win).is_some());
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 10,
            kind: MouseEventKind::Up(Some(MouseButton::Button3)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert!(sim.engine().window_menu_snapshot(win).is_none());
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));

    sim.advance_ms(1_000);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 0,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 0,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    sim.advance_ms(1_000);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 20,
            y: 16,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let out_menu = sim.engine().window_menu_snapshot(win).unwrap();
    assert_eq!(out_menu.title, b"");
    assert_eq!(out_menu.rows.len(), 4);
    assert_eq!(out_menu.rows[0].name, b"Scroll Left");
    assert_eq!(out_menu.rows[1].name, b"Scroll Right");
    let _ = sim.send_key(client, parse_key(b">"));
    assert!(sim.engine().window_menu_snapshot(win).is_none());
    let mut tree_buf = TreeViewBuffer::new();
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut tree_buf)
        .unwrap();
    assert!(tree_buf.preview_scroll_left());

    let _ = sim.send_key(client, parse_key(b"q"));
    for (cmd, expected_len, first_name) in [
        (&["choose-buffer"][..], 11usize, &b"Paste"[..]),
        (&["choose-client"][..], 8usize, &b"Detach"[..]),
        (&["customize-mode"][..], 11usize, &b"Select"[..]),
    ] {
        let _ = run_client_strs(&mut sim, client, cmd);
        sim.advance_ms(1_000);
        let _ = sim.send_mouse(
            client,
            RawMouseEvent {
                x: 10,
                y: 0,
                kind: MouseEventKind::Down(MouseButton::Button3),
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        );
        let msnap = sim.engine().window_menu_snapshot(win).unwrap();
        assert_eq!(msnap.rows.len(), expected_len);
        assert_eq!(msnap.rows[0].name, first_name);
        let _ = sim.send_key(client, parse_key(b"Escape"));
        assert!(sim.engine().window_menu_snapshot(win).is_none());
        let _ = sim.send_key(client, parse_key(b"q"));
        assert_eq!(sim.engine().pane_top_mode(pane), None);
    }
}

fn setup_alpha_session_utc() -> (Sim, ClientId) {
    let startup = EngineStartup {
        time_zone: Some(b"UTC".to_vec()),
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    let created = sim.run_strs(&["new-session", "-d", "-s", "alpha", "-n", "win0", "cat", "-"]);
    assert_eq!(created.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let client = connect_client(&mut sim, b"/dev/ttys001", Some(SessionId::new(0)));
    (sim, client)
}

#[test]
fn command_prompt_conformance_templates_and_history_lifecycle() {
    let (mut sim, client) = setup_alpha_session();

    let open = sim.run_strs(&[
        "command-prompt",
        "-b",
        "-p",
        "first,second",
        "-I",
        "one,two",
        "display-message -p \"%1/%2\"",
    ]);
    assert_eq!(open.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.engine()
            .client_prompt_snapshot(client)
            .unwrap()
            .rendered,
        b"first one"
    );
    let final_lines = send_keys_view_lines(
        &mut sim,
        client,
        &[b"-", b"a", b"Enter", b"BSpace", b"2", b"Enter"],
    );
    assert_eq!(final_lines, vec![b"one-a/tw2".to_vec()]);
    assert_eq!(sim.engine().client_prompt_snapshot(client), None);

    let esc = sim.run_strs(&[
        "command-prompt",
        "-b",
        "-p",
        "a,b",
        "display-message -p \"%1%|%2\"",
    ]);
    assert_eq!(esc.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let esc_lines = send_keys_view_lines(
        &mut sim,
        client,
        &[
            b"x", b"\"", b"\\", b"$", b";", b"~", b"Enter", b"y", b"$", b"Enter",
        ],
    );
    assert_eq!(esc_lines, vec![b"x\"\\$;~|y$".to_vec()]);

    let shown = sim.run_strs(&["show-prompt-history", "-T", "command"]);
    assert_eq!(
        shown.reply.kind,
        ReplyKind::Ok {
            lines: vec![
                b"History for command:".to_vec(),
                Vec::new(),
                b"1: one-a".to_vec(),
                b"2: tw2".to_vec(),
                b"3: x\"\\$;~".to_vec(),
                b"4: y$".to_vec(),
                Vec::new(),
            ],
        }
    );

    let cleared = sim.run_strs(&["clear-prompt-history", "-T", "command"]);
    assert_eq!(cleared.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let after_clear = sim.run_strs(&["show-prompt-history", "-T", "command"]);
    assert_eq!(
        after_clear.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"History for command:".to_vec(), Vec::new(), Vec::new()],
        }
    );
}

#[test]
fn command_prompt_single_numeric_key_bspace_and_errors() {
    let (mut sim, client) = setup_alpha_session();

    let single = sim.run_strs(&["command-prompt", "-b", "-1", "display-message -p \"k:%1\""]);
    assert_eq!(single.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"Up", b"Left", b"q"]),
        vec![b"k:q".to_vec()]
    );

    let numeric = sim.run_strs(&[
        "command-prompt",
        "-b",
        "-N",
        "-I",
        "5",
        "display-message -p \"n:%1\"",
    ]);
    assert_eq!(numeric.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"7", b"KP3", b"x"]),
        vec![b"n:573".to_vec()]
    );

    let key_prompt = sim.run_strs(&[
        "command-prompt",
        "-b",
        "-k",
        "display-message -p \"key:%1\"",
    ]);
    assert_eq!(key_prompt.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"C-Left"]),
        vec![b"key:C-Left".to_vec()]
    );

    let bspace = sim.run_strs(&[
        "command-prompt",
        "-b",
        "-e",
        "-I",
        "a",
        "display-message -p \"%1\"",
    ]);
    assert_eq!(bspace.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let _ = send_keys(&mut sim, client, &[b"BSpace", b"BSpace"]);
    assert_eq!(sim.engine().client_prompt_snapshot(client), None);

    assert_eq!(
        sim.run_strs(&["command-prompt", "-T", "bad"]).reply.kind,
        ReplyKind::Error {
            message: b"unknown type: bad".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["show-prompt-history", "-T", "bad"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"invalid type: bad".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["clear-prompt-history", "-T", "bad"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"invalid type: bad".to_vec(),
        }
    );
}

#[test]
fn command_prompt_format_pane_completion_and_blocking_order() {
    let (mut sim, client) = setup_alpha_session();

    let expanded = sim.run_strs(&[
        "command-prompt",
        "-b",
        "-F",
        "-l",
        "-p",
        "s,#{session_name}:",
        "-I",
        "#{window_name}",
        "display-message -p \"#{session_name}:%1\"",
    ]);
    assert_eq!(expanded.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let snap = sim.engine().client_prompt_snapshot(client).unwrap();
    assert_eq!(snap.label, b"s,alpha:");
    assert_eq!(snap.text, b"win0");
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"Enter"]),
        vec![b"alpha:win0".to_vec()]
    );

    let pane_prompt = sim.run_strs(&[
        "command-prompt",
        "-b",
        "-P",
        "-p",
        "pane:",
        "display-message -p \"p:%1\"",
    ]);
    assert_eq!(pane_prompt.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(sim.engine().pane_prompt_snapshot(PaneId::new(0)).is_some());
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"o", b"k", b"Enter"]),
        vec![b"p:ok".to_vec()]
    );
    assert!(sim.engine().pane_prompt_snapshot(PaneId::new(0)).is_none());

    let comp = sim.run_strs(&["command-prompt", "-b", "-I", "clock-m"]);
    assert_eq!(comp.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let _ = sim.send_key(client, parse_key(b"Tab"));
    assert_eq!(
        sim.engine().client_prompt_snapshot(client).unwrap().text,
        b"clock-mode "
    );
    let _ = sim.send_key(client, parse_key(b"Escape"));

    let blocking = sim
        .run_text(b"command-prompt -I hit 'display-message -p \"%1\"'; display-message -p after");
    assert!(blocking.replies.is_empty());
    let resumed = sim.send_key(client, parse_key(b"Enter"));
    let kinds: Vec<ReplyKind> = resumed.replies.into_iter().map(|rep| rep.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ReplyKind::Ok { lines: Vec::new() },
            ReplyKind::Ok {
                lines: vec![b"hit".to_vec()],
            },
            ReplyKind::Ok {
                lines: vec![b"after".to_vec()],
            },
        ]
    );
}

#[test]
fn command_prompt_incremental_and_confirm_before_cases() {
    let (mut sim, client) = setup_alpha_session();

    let inc = sim.run_list(&[
        b"command-prompt",
        b"-i",
        b"-I",
        b"prev",
        b"display-message -p \"inc:%1\"",
    ]);
    let inc_kinds: Vec<ReplyKind> = inc.replies.into_iter().map(|r| r.kind).collect();
    assert_eq!(
        inc_kinds,
        vec![
            ReplyKind::Ok { lines: Vec::new() },
            ReplyKind::Ok {
                lines: vec![b"inc:=".to_vec()],
            },
        ]
    );
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"C-r"]),
        vec![b"inc:=prev".to_vec()]
    );
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"C-r"]),
        vec![b"inc:-prev".to_vec()]
    );
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"C-s"]),
        vec![b"inc:+prev".to_vec()]
    );
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"!"]),
        vec![b"inc:=prev!".to_vec()]
    );
    let _ = sim.send_key(client, parse_key(b"Escape"));

    let _ = sim.run_strs(&["confirm-before", "-b", "display-message -p confirmed"]);
    assert_eq!(
        sim.engine().client_prompt_snapshot(client).unwrap().label,
        b"Confirm 'display-message'? (y/n) "
    );
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"Up", b"y"]),
        vec![b"confirmed".to_vec()]
    );

    let _ = sim.run_strs(&["confirm-before", "-b", "display-message -p nope"]);
    assert_eq!(
        send_keys(&mut sim, client, &[b"Up", b"n"]),
        vec![ReplyKind::Ok { lines: Vec::new() }]
    );

    let _ = sim.run_strs(&[
        "confirm-before",
        "-b",
        "-y",
        "-p",
        "go #{session_name}?",
        "display-message -p default-yes",
    ]);
    assert_eq!(
        sim.engine().client_prompt_snapshot(client).unwrap().label,
        b"go alpha? "
    );
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"Enter"]),
        vec![b"default-yes".to_vec()]
    );

    let _ = sim.run_strs(&[
        "confirm-before",
        "-b",
        "-c",
        "k",
        "display-message -p custom-k",
    ]);
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"k"]),
        vec![b"custom-k".to_vec()]
    );

    let _ = sim.run_strs(&[
        "confirm-before",
        "-b",
        "-c",
        "k",
        "display-message -p declined",
    ]);
    assert_eq!(
        send_keys(&mut sim, client, &[b"y"]),
        vec![ReplyKind::Ok { lines: Vec::new() }]
    );

    assert_eq!(
        sim.run_strs(&["confirm-before", "-c", "not-a-key", "display-message -p x"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"invalid confirm key".to_vec(),
        }
    );
}

#[test]
fn choose_tree_conformance_navigation_and_flag_errors() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["new-window", "-t", "alpha", "-n", "win1", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "-n", "bwin", "cat", "-"]);

    assert_eq!(
        run_client_strs(&mut sim, client, &["choose-tree", "-s"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let default_tree = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(1), 80, 24)
        .unwrap();
    assert_eq!(
        default_tree.rows,
        vec![
            b"(0) + alpha: 2 windows (attached)".to_vec(),
            b"(1) + beta: 1 windows".to_vec(),
        ]
    );
    let _ = send_keys(&mut sim, client, &[b"q"]);
    assert_eq!(
        run_client_strs(
            &mut sim,
            client,
            &["choose-tree", "-O", "bogus", "-F", "#{session_name}"]
        )
        .reply
        .kind,
        ReplyKind::Error {
            message: b"invalid sort order".to_vec(),
        }
    );
    assert_eq!(
        run_client_strs(
            &mut sim,
            client,
            &["choose-tree", "-Z", "-F", "#{session_name}"]
        )
        .reply
        .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let _ = send_keys(&mut sim, client, &[b"q"]);
    let split_k = run_client_strs(&mut sim, client, &["split-window", "-h", "cat"]);
    assert_eq!(split_k.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let k_pane = PaneId::new(3);
    assert_eq!(
        run_client_strs(
            &mut sim,
            client,
            &["choose-tree", "-k", "-F", "#{session_name}"]
        )
        .reply
        .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.engine().pane_top_mode(k_pane), Some(PaneModeKind::Tree));
    let _ = send_keys(&mut sim, client, &[b"q"]);
    assert!(sim.engine().state().pane(k_pane).is_none());
    assert!(sim.closed_panes().contains(&k_pane));

    let open = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-s",
            "-F",
            "#{session_name}",
            "display-message -p '%%'",
        ],
    );
    assert_eq!(open.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let active_pane = PaneId::new(1);
    assert_eq!(
        sim.engine().pane_top_mode(active_pane),
        Some(PaneModeKind::Tree)
    );
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(active_pane, 80, 24)
            .unwrap()
            .rows
            .len(),
        2
    );

    let _ = send_keys(&mut sim, client, &[b"Right", b"Down"]);
    let s1 = sim
        .engine()
        .pane_tree_snapshot(active_pane, 80, 24)
        .unwrap();
    assert_eq!(s1.rows.len(), 4);
    assert_eq!(s1.current, Some(1));

    let _ = send_keys(&mut sim, client, &[b"Left", b"M-+", b"M--", b"Down"]);
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"Enter"]),
        vec![b"=beta:".to_vec()]
    );
    assert_eq!(
        sim.engine().pane_top_mode(active_pane),
        Some(PaneModeKind::View)
    );
    let _ = sim.send_key(client, parse_key(b"q"));
    assert_eq!(sim.engine().pane_top_mode(active_pane), None);
}

#[test]
fn tree_tag_by_send_keys_stays_put_and_a_kill_runs_no_commands() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for name in ["alpha", "beta", "gamma"] {
        let _ = sim.run_strs(&["new-session", "-d", "-s", name, "cat", "-"]);
    }
    let ctrl = sim
        .submit_input(Input::ClientConnected {
            name: b"ctrl0",
            tty: b"ctrl0",
            kind: ClientKind::Control,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::NONE,
            peer: ClientPeer::ServerOwner,
        })
        .replies[0]
        .kind
        .clone();
    let ReplyKind::ClientConnected { client: ctrl } = ctrl else {
        panic!("expected control client");
    };
    let pane = PaneId::new(0);
    let tree = |sim: &Sim| {
        let snap = sim.engine().pane_tree_snapshot(pane, 80, 24).unwrap();
        (snap.current, snap.tagged_count)
    };
    let client_key = |sim: &mut Sim, key: &str| {
        let before = sim.client_bytes(ctrl).len();
        let _ = run_client_strs(sim, ctrl, &["send-keys", "-K", "-c", "ctrl0", key]);
        sim.client_bytes(ctrl)[before..]
            .iter()
            .map(|msg| msg.data.clone())
            .collect::<Vec<_>>()
    };

    let _ = sim.run_strs(&["choose-tree", "-s", "-t", "alpha:0.0"]);
    let _ = sim.run_strs(&["send-keys", "-t", "alpha:0.0", "t"]);
    assert_eq!(tree(&sim), (Some(0), 1));
    let _ = client_key(&mut sim, "t");
    assert_eq!(tree(&sim), (Some(1), 0));
    let _ = client_key(&mut sim, "j");
    let _ = client_key(&mut sim, "x");
    let lines = client_key(&mut sim, "y");
    assert_eq!(
        lines,
        vec![
            b"%begin 0 12 0".to_vec(),
            b"%end 0 12 0".to_vec(),
            b"%sessions-changed".to_vec(),
            b"%unlinked-window-close @2".to_vec(),
        ]
    );
    assert_eq!(
        sim.run_strs(&["list-sessions", "-F", "#{session_name}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"alpha".to_vec(), b"beta".to_vec()],
        }
    );
}

#[test]
fn choose_tree_tagging_kill_and_unbuilt_template_stop() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["new-window", "-t", "alpha", "-n", "win1", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "-n", "bwin", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "gamma", "-n", "gwin", "cat", "-"]);
    let active_pane = PaneId::new(1);

    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-s", "-F", "#{session_name}"],
    );
    let _ = send_keys(&mut sim, client, &[b"t", b"j", b"t"]);
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(active_pane, 80, 24)
            .unwrap()
            .tagged_count,
        2
    );
    let _ = send_keys(&mut sim, client, &[b":"]);
    type_ascii(&mut sim, client, b"display-message -p '%%|'");
    let before_tag = sim.pane_view_lines().len();
    let tag_cmd = sim.send_key(client, parse_key(b"Enter"));
    let tag_kinds: Vec<ReplyKind> = tag_cmd.replies.into_iter().map(|r| r.kind).collect();
    assert_eq!(
        tag_kinds,
        vec![
            ReplyKind::Ok { lines: Vec::new() },
            ReplyKind::Ok { lines: Vec::new() },
        ]
    );
    assert_eq!(
        sim.pane_view_lines()[before_tag..]
            .iter()
            .map(|entry| entry.line.clone())
            .collect::<Vec<_>>(),
        vec![b"=alpha:|".to_vec(), b"=gamma:|".to_vec()]
    );
    let _ = sim.send_key(client, parse_key(b"q"));
    let _ = send_keys(&mut sim, client, &[b"T"]);
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(active_pane, 80, 24)
            .unwrap()
            .tagged_count,
        0
    );
    let _ = send_keys(&mut sim, client, &[b"C-t"]);
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(active_pane, 80, 24)
            .unwrap()
            .tagged_count,
        3
    );
    let _ = send_keys(&mut sim, client, &[b"q"]);

    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-w", "-F", "#{window_name}"],
    );
    let _ = send_keys(&mut sim, client, &[b"g", b"j", b"x"]);
    assert!(sim.engine().pane_prompt_snapshot(active_pane).is_some());
    let _ = send_keys(&mut sim, client, &[b"y", b"q"]);
    assert_eq!(sim.closed_panes(), &[PaneId::new(0)]);

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-s",
            "-F",
            "#{session_name}",
            "set-option -g @result '%%'",
        ],
    );
    assert_eq!(
        send_keys(&mut sim, client, &[b"Down", b"Enter"]),
        vec![ReplyKind::Ok { lines: Vec::new() }]
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@result"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"=beta:".to_vec()],
        }
    );

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-s",
            "-F",
            "#{session_name}",
            "display-popup '%%'",
        ],
    );
    assert_eq!(
        send_keys(&mut sim, client, &[b"Down", b"Enter"]),
        vec![ReplyKind::Ok { lines: Vec::new() }]
    );
    assert_eq!(sim.opened_popups().len(), 1);
    assert_eq!(sim.opened_popups()[0].arguments, vec![b"=beta:".to_vec()]);
    let close_step = sim.send_key(client, parse_key(b"Escape"));
    assert_eq!(
        close_step.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.closed_popups(), &[client]);
}

#[test]
fn copy_mode_actions_host_requests_buffers_and_incremental_quirk() {
    let (mut sim, client) = setup_alpha_session();
    let pane = PaneId::new(0);

    let enter = sim.run_strs(&["copy-mode", "-e", "-H"]);
    let copy = sim.engine().pane_mode_id(pane, PaneModeKind::Copy).unwrap();
    assert_eq!(enter.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Copy));
    let settings = sim.engine().pane_copy_settings(pane).unwrap();
    assert!(settings.scroll_exit);
    assert!(settings.hide_position);

    let toggle_pos = sim.run_strs(&["send-keys", "-t", "%0", "-X", "toggle-position"]);
    assert_eq!(toggle_pos.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(!sim.engine().pane_copy_settings(pane).unwrap().hide_position);
    assert!(sim.copy_actions().is_empty());

    let quirk = sim.run_strs(&[
        "send-keys",
        "-t",
        "%0",
        "-X",
        "search-forward-incremental",
        "",
    ]);
    assert_eq!(
        quirk.reply.kind,
        ReplyKind::Error {
            message: b"command search-forward-incremental: empty incremental search argument"
                .to_vec(),
        }
    );
    assert_eq!(
        quirk.differences,
        vec![Difference::new("modes.copy-incremental-empty-argument")]
    );

    let up_step = sim.send_key(client, parse_key(b"Up"));
    assert_eq!(up_step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.copy_actions().len(), 1);
    assert_eq!(sim.copy_actions()[0].action, CopyAction::CursorUp);

    let drag = |sim: &Sim| sim.engine().pane_copy_settings(pane).unwrap().cursor_drag;
    let stopped = drag(&sim);
    sim.run_strs(&["send-keys", "-X", "begin-selection"]);
    let end = drag(&sim);
    assert_ne!(end, stopped);
    sim.run_strs(&["send-keys", "-X", "other-end"]);
    assert_ne!(drag(&sim), end);
    assert_ne!(drag(&sim), stopped);
    sim.run_strs(&["send-keys", "-X", "stop-selection"]);
    assert_eq!(drag(&sim), stopped);

    sim.set_job(b"cat".to_vec(), 0, Vec::new());
    sim.push_copy_result(ScriptedCopyResult {
        exited: true,
        copied: Some(b"copied-line".to_vec()),
        pipe_command: Some(b"cat".to_vec()),
    });
    let pipe_copy = sim.run_strs(&["send-keys", "-t", "%0", "-X", "copy-pipe-and-cancel", "cat"]);
    assert_eq!(pipe_copy.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.engine().pane_top_mode(pane), None);
    assert_eq!(sim.ran_jobs(), &[b"cat".to_vec()]);
    assert_eq!(sim.clipboard()[0].data, b"copied-line");
    assert_eq!(
        sim.engine().buffers().top().map(|b| (b.name, b.data)),
        Some((&b"buffer0"[..], &b"copied-line"[..]))
    );

    assert_eq!(sim.engine().pane_mode_id(pane, PaneModeKind::Copy), None);
    let _ = sim.run_strs(&["clock-mode"]);
    let clock = sim
        .engine()
        .pane_mode_id(pane, PaneModeKind::Clock)
        .unwrap();
    let _ = sim.run_strs(&["copy-mode", "-u"]);
    assert_ne!(
        sim.engine().pane_mode_id(pane, PaneModeKind::Copy).unwrap(),
        copy
    );
    assert_eq!(
        sim.engine().pane_mode_id(pane, PaneModeKind::Clock),
        Some(clock)
    );
    assert_eq!(sim.engine().pane_mode_depth(pane), 2);
    assert_eq!(
        sim.copy_actions().last().unwrap().action,
        CopyAction::PageUp
    );
    let _ = sim.run_strs(&["clock-mode"]);
    assert_eq!(
        sim.engine().pane_mode_id(pane, PaneModeKind::Clock),
        Some(clock)
    );
    let _ = sim.run_strs(&["copy-mode", "-q"]);
    assert_eq!(sim.engine().pane_mode_depth(pane), 0);
    assert_eq!(
        sim.run_strs(&["copy-mode", "-M"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
}

#[test]
fn choose_buffer_and_choose_client_flows() {
    let (mut sim, client0) = setup_alpha_session();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "-n", "bwin", "cat", "-"]);
    let client1 = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(1)));
    let pane = PaneId::new(0);

    let empty_buf = sim.run_strs(&["choose-buffer", "-t", "%0", "-F", "item"]);
    assert_eq!(empty_buf.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.engine().pane_top_mode(pane), None);

    for data in [&b"first-buf"[..], &b"second-buf"[..]] {
        assert_eq!(
            sim.run_strs(&["copy-mode", "-t", "%0"]).reply.kind,
            ReplyKind::Ok { lines: Vec::new() }
        );
        sim.push_copy_result(ScriptedCopyResult {
            exited: true,
            copied: Some(data.to_vec()),
            pipe_command: None,
        });
        assert_eq!(
            sim.run_strs(&["send-keys", "-t", "%0", "-X", "copy-selection-and-cancel"])
                .reply
                .kind,
            ReplyKind::Ok { lines: Vec::new() }
        );
    }
    assert_eq!(sim.engine().buffers().len(), 2);

    assert_eq!(
        sim.run_strs(&[
            "choose-buffer",
            "-t",
            "%0",
            "-F",
            "buf",
            "display-message -p '%%'",
        ])
        .reply
        .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Buffer));
    let _ = send_keys(&mut sim, client0, &[b"O", b"r", b"t", b"t"]);
    assert_eq!(
        send_keys_view_lines(&mut sim, client0, &[b"P"]),
        vec![b"buffer1".to_vec(), b"buffer0".to_vec()]
    );
    let _ = sim.send_key(client0, parse_key(b"q"));

    assert_eq!(
        sim.run_strs(&["choose-buffer", "-t", "%0", "-F", "buf"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let _ = send_keys(&mut sim, client0, &[b"d", b"q"]);
    assert_eq!(sim.engine().buffers().len(), 1);

    let client2 = connect_client(&mut sim, b"/dev/ttys003", Some(SessionId::new(1)));
    assert_eq!(
        sim.run_strs(&[
            "choose-client",
            "-t",
            "%0",
            "-h",
            "-F",
            "#{session_name}",
            "display-message -p '%%'",
        ])
        .reply
        .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Client));
    let csnap = sim.engine().pane_tree_snapshot(pane, 80, 24).unwrap();
    assert!(csnap.hide_preview_this_pane);
    assert_eq!(csnap.rows.len(), 3);
    let actions_before = sim.client_actions().len();
    let _ = send_keys(&mut sim, client0, &[b"Down", b"z", b"d"]);
    assert_eq!(
        &sim.client_actions()[actions_before..],
        &[
            ClientAction::Suspended { client: client1 },
            ClientAction::Detached {
                client: client2,
                reason: ClientExitReason::Detached,
                session: Some(b"beta".to_vec()),
            },
        ]
    );
    assert_eq!(
        send_keys_view_lines(&mut sim, client0, &[b"Up", b"Enter"]),
        vec![b"/dev/ttys001".to_vec()]
    );
}

#[test]
fn customize_mode_edits_options_and_triggers_prompt_history_limit_fix() {
    let (mut sim, client0) = setup_alpha_session();
    let pane = PaneId::new(0);

    let _ = sim.run_strs(&["customize-mode", "-F", "opt"]);
    assert_eq!(
        sim.engine().pane_top_mode(pane),
        Some(PaneModeKind::Customize)
    );
    let _ = send_keys(&mut sim, client0, &[b"j", b"j", b"Right", b"/"]);
    type_ascii(&mut sim, client0, b"mode-keys");
    let _ = send_keys(&mut sim, client0, &[b"Enter", b"S", b"q"]);
    assert_eq!(sim.engine().pane_top_mode(pane), None);

    let _ = sim.run_strs(&["copy-mode"]);
    let _ = sim.send_key(client0, parse_key(b"k"));
    assert_eq!(sim.copy_actions().len(), 1);
    assert_eq!(sim.copy_actions()[0].action, CopyAction::CursorUp);
    let _ = sim.run_strs(&["copy-mode", "-q"]);

    let _ = sim.run_strs(&["customize-mode", "-F", "opt"]);
    let _ = send_keys(&mut sim, client0, &[b"Right", b"/"]);
    type_ascii(&mut sim, client0, b"prompt-history-limit");
    let _ = send_keys(&mut sim, client0, &[b"Enter", b"Enter", b"C-u"]);
    type_ascii(&mut sim, client0, b"4097");
    let _ = send_keys(&mut sim, client0, &[b"Enter", b"q"]);

    let over_limit = sim.run_strs(&["command-prompt", "-b"]);
    assert_eq!(
        over_limit.reply.kind,
        ReplyKind::Error {
            message: b"prompt history entries 4097 exceeds maximum 4096".to_vec(),
        }
    );
    assert_eq!(
        over_limit.differences,
        vec![Difference::new("limit.modes.prompt-history-entries")]
    );
}

#[test]
fn switch_clock_display_panes_find_window_overlays_and_key_routing() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["split-window", "-t", "alpha:0", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "-n", "work", "cat", "-"]);
    let pane = PaneId::new(1);

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "switch-mode",
            "-F",
            "#{session_name}",
            "display-message -p 'sw:%%'",
        ],
    );
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Switch));
    type_ascii(&mut sim, client, b"bet");
    let sw_snap = sim.engine().pane_switch_snapshot(pane).unwrap();
    assert_eq!(sw_snap.filter, b"bet");
    assert_eq!(sw_snap.matches, vec![b"beta".to_vec()]);
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"Enter"]),
        vec![b"sw:=beta:".to_vec()]
    );
    let _ = sim.send_key(client, parse_key(b"q"));

    let _ = run_client_strs(&mut sim, client, &["clock-mode"]);
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Clock));
    let _ = sim.send_key(client, parse_key(b"a"));
    assert_eq!(sim.engine().pane_top_mode(pane), None);

    assert_eq!(
        run_client_strs(&mut sim, client, &["display-panes", "-d", "abc"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"delay invalid".to_vec(),
        }
    );
    let _ = run_client_strs(&mut sim, client, &["display-panes", "-d", "250"]);
    let expected_deadline = sim.now_ms().saturating_add(250) - 1;
    assert_eq!(sim.engine().deadline(), Some(expected_deadline));
    sim.advance_ms(250);
    assert_eq!(
        sim.submit_input(Input::Deadline).replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.engine().pane_top_mode(pane), None);

    let _ = run_client_strs(
        &mut sim,
        client,
        &["display-panes", "-d", "0", "copy-mode -t '%%'"],
    );
    assert_eq!(
        send_keys(&mut sim, client, &[b"0"]),
        vec![ReplyKind::Ok { lines: Vec::new() }]
    );
    assert_eq!(sim.engine().pane_top_mode(pane), None);
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Copy)
    );
    let _ = sim.run_strs(&["copy-mode", "-q", "-t", "%0"]);

    let _ = run_client_strs(&mut sim, client, &["display-panes", "-d", "0"]);
    assert_eq!(
        send_keys(&mut sim, client, &[b"0"]),
        vec![ReplyKind::Ok { lines: Vec::new() }]
    );
    assert_eq!(sim.engine().pane_top_mode(pane), None);
    let selected_pane = PaneId::new(0);
    assert_eq!(
        sim.engine()
            .state()
            .window(multiplexer_state::WindowId::new(0))
            .unwrap()
            .active_pane,
        selected_pane
    );

    let _ = run_client_strs(&mut sim, client, &["display-panes", "-N", "-d", "0"]);
    let _ = sim.send_key(client, parse_key(b"0"));
    assert_eq!(
        sim.engine().pane_top_mode(selected_pane),
        Some(PaneModeKind::DisplayPanes)
    );
    let _ = sim.send_key(client, parse_key(b"q"));
    assert_eq!(sim.engine().pane_top_mode(selected_pane), None);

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
            matched_row: Some(0),
        },
    );
    assert_eq!(
        run_client_strs(&mut sim, client, &["find-window", "-C", "needle"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.engine().pane_top_mode(selected_pane),
        Some(PaneModeKind::Tree)
    );
    let snap = sim
        .engine()
        .pane_tree_snapshot(selected_pane, 80, 24)
        .unwrap();
    assert!(!snap.rows.is_empty());
    assert!(!snap.filter_no_matches);
    let _ = sim.send_key(client, parse_key(b"q"));
    assert_eq!(
        run_client_strs(&mut sim, client, &["find-window", "needle"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.engine().pane_top_mode(selected_pane),
        Some(PaneModeKind::Tree)
    );
    let snap = sim
        .engine()
        .pane_tree_snapshot(selected_pane, 80, 24)
        .unwrap();
    assert!(!snap.rows.is_empty());
    assert!(!snap.filter_no_matches);
    let _ = sim.send_key(client, parse_key(b"q"));
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::PaneSearch {
                pattern: b"REG.*".to_vec(),
                matching: PaneSearchMatch::Regex,
                case: PaneSearchCase::Insensitive,
            },
        },
        OwnedPaneFactValue::Search {
            matched_row: Some(3),
        },
    );
    assert_eq!(
        run_client_strs(
            &mut sim,
            client,
            &["find-window", "-C", "-r", "-i", "REG.*"]
        )
        .reply
        .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.engine().pane_top_mode(selected_pane),
        Some(PaneModeKind::Tree)
    );
    let snap = sim
        .engine()
        .pane_tree_snapshot(selected_pane, 80, 24)
        .unwrap();
    assert!(!snap.rows.is_empty());
    assert!(!snap.filter_no_matches);
    let _ = sim.send_key(client, parse_key(b"q"));
    assert_eq!(
        run_client_strs(&mut sim, client, &["find-window", "-C", "absent-term"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert!(
        sim.engine()
            .pane_tree_snapshot(selected_pane, 80, 24)
            .unwrap()
            .filter_no_matches
    );
    let _ = sim.send_key(client, parse_key(b"q"));
    assert_eq!(
        run_client_strs(&mut sim, client, &["find-window", "-N", "work"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.engine().pane_top_mode(selected_pane),
        Some(PaneModeKind::Tree)
    );
    let snap = sim
        .engine()
        .pane_tree_snapshot(selected_pane, 80, 24)
        .unwrap();
    assert!(!snap.rows.is_empty());
    assert!(!snap.filter_no_matches);
    let _ = sim.send_key(client, parse_key(b"q"));
    assert_eq!(
        sim.run_strs(&["display-menu", "Item", "i", "display-message -p ok"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let menu_win = sim.engine().state().pane(selected_pane).unwrap().window;
    assert_eq!(
        sim.engine()
            .window_menu_snapshot(menu_win)
            .unwrap()
            .rows
            .len(),
        1
    );
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"i"]),
        vec![b"ok".to_vec()]
    );
    assert!(sim.engine().window_menu_snapshot(menu_win).is_none());
    let _ = sim.send_key(client, parse_key(b"q"));
    let popup_step = sim.run_list(&[b"display-popup"]);
    assert!(popup_step.replies.is_empty());
    assert_eq!(sim.opened_popups().len(), 1);
    let close_popup = sim.send_key(client, parse_key(b"Escape"));
    assert_eq!(
        close_popup.replies[0].kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 129,
        }
    );

    let _ = sim.send_key(client, parse_key(b"z"));
    assert_eq!(sim.pane_writes().last().unwrap().pane, selected_pane);
    assert_eq!(sim.pane_writes().last().unwrap().data, b"z");

    let _ = send_keys(&mut sim, client, &[b"C-b", b"["]);
    assert_eq!(
        sim.engine().pane_top_mode(selected_pane),
        Some(PaneModeKind::Copy)
    );
    let _ = sim.send_key(client, parse_key(b"q"));
    assert_eq!(sim.engine().pane_top_mode(selected_pane), None);
}

#[test]
fn prompts_wait_release_commas_incremental_freeze_and_visible_pane() {
    let (mut sim, client) = setup_alpha_session();

    let wait_step = sim.run_text_as(
        Some(client),
        Caller::empty(),
        b"command-prompt 'nonesuch %1'; display-message -p after",
    );
    assert!(wait_step.replies.is_empty());
    type_ascii(&mut sim, client, b"x");
    let before_finish = sim.pane_view_lines().len();
    let finish = sim.send_key(client, parse_key(b"Enter"));
    let kinds: Vec<ReplyKind> = finish.replies.into_iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ReplyKind::Ok { lines: Vec::new() },
            ReplyKind::Error {
                message: b"unknown command: nonesuch".to_vec(),
            },
            ReplyKind::Ok { lines: Vec::new() },
        ]
    );
    assert_eq!(
        sim.pane_view_lines()[before_finish..]
            .iter()
            .map(|entry| entry.line.clone())
            .collect::<Vec<_>>(),
        vec![b"after".to_vec()]
    );
    let _ = sim.send_key(client, parse_key(b"q"));

    let _ = sim.run_strs(&["set-option", "-g", "@v", "x,y"]);
    let _ = sim.run_strs(&["set-option", "-g", "@p", "a,b"]);
    let open_c = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"command-prompt",
            b"-b",
            b"-C",
            b"-I",
            b"#{@v}",
            b"-p",
            b"A,B",
            b"display-message -p '%1|%2'",
        ],
    );
    assert_eq!(
        open_c.client_actions,
        vec![ClientAction::PromptOpened {
            client: Some(client),
            pane: None,
            freeze: PromptFreeze::NoFreeze,
        }]
    );
    assert_eq!(
        sim.engine().client_prompt_snapshot(client).unwrap().text,
        b"x,y"
    );
    let _ = sim.send_key(client, parse_key(b"Enter"));
    assert_eq!(
        sim.engine().client_prompt_snapshot(client).unwrap().text,
        b""
    );
    type_ascii(&mut sim, client, b"z");
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"Enter"]),
        vec![b"x,y|z".to_vec()]
    );

    let open_p = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"command-prompt",
            b"-b",
            b"-p",
            b"#{@p}",
            b"display-message -p '%1'",
        ],
    );
    assert_eq!(
        open_p.client_actions,
        vec![ClientAction::PromptOpened {
            client: Some(client),
            pane: None,
            freeze: PromptFreeze::Freeze,
        }]
    );
    assert_eq!(
        sim.engine().client_prompt_snapshot(client).unwrap().label,
        b"a,b "
    );
    type_ascii(&mut sim, client, b"ok");
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"Enter"]),
        vec![b"ok".to_vec()]
    );

    let inc = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"command-prompt", b"-b", b"-i", b"nonesuch %1"],
    );
    assert!(sim.engine().client_prompt_snapshot(client).is_some());
    assert!(inc.replies.iter().any(|r| {
        r.kind
            == ReplyKind::Error {
                message: b"unknown command: nonesuch".to_vec(),
            }
    }));
    let _ = sim.send_key(client, parse_key(b"Escape"));

    let _ = sim.run_strs(&["split-window", "-t", "alpha:0", "cat", "-"]);
    let _ = sim.run_strs(&["select-pane", "-t", "%0"]);
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"command-prompt",
            b"-P",
            b"-b",
            b"display-message -p 'vis:%1'",
        ],
    );
    let _ = sim.run_strs(&["select-pane", "-t", "%1"]);
    let before_writes = sim.pane_writes().len();
    type_ascii(&mut sim, client, b"q");
    assert_eq!(sim.pane_writes().len(), before_writes);
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"Enter"]),
        vec![b"vis:q".to_vec()]
    );
}

#[test]
fn modes_activity_shortcuts_zoom_copy_dynamic_menu_and_find_window() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["new-window", "-t", "alpha", "-n", "w1", "cat", "-"]);
    let _ = sim.run_strs(&["split-window", "-t", "alpha:1", "cat", "-"]);
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "beta",
        "-n",
        "target",
        "cat",
        "-",
    ]);
    let _ = sim.submit_input(Input::PaneActivity {
        pane: PaneId::new(0),
        last_output_ms: 5000,
    });
    let _ = sim.submit_input(Input::PaneActivity {
        pane: PaneId::new(1),
        last_output_ms: 1000,
    });

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-w",
            "-O",
            "activity",
            "-F",
            "#{?#{==:#{window_format},1},W:#{window_name},S:#{session_name}}",
        ],
    );
    let active = PaneId::new(2);
    let snap = sim.engine().pane_tree_snapshot(active, 80, 24).unwrap();
    let win0_pos = snap
        .rows
        .iter()
        .position(|r| r.ends_with(b"W:win0"))
        .unwrap();
    let w1_pos = snap.rows.iter().position(|r| r.ends_with(b"W:w1")).unwrap();
    assert!(win0_pos < w1_pos);
    let _ = sim.send_key(client, parse_key(b"q"));

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-s",
            "-K",
            "#{line}",
            "-F",
            "#{session_name}",
            "display-message -p '%%'",
        ],
    );
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"0"]),
        vec![b"=alpha:".to_vec()]
    );
    let _ = sim.send_key(client, parse_key(b"q"));

    let win1 = WindowId::new(1);
    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-Z", "-s", "-F", "#{session_name}"],
    );
    assert!(sim.engine().state().window_is_zoomed(win1));
    let _ = sim.send_key(client, parse_key(b"q"));
    assert!(!sim.engine().state().window_is_zoomed(win1));

    let _ = run_client_strs(&mut sim, client, &["display-panes", "-d", "500"]);
    assert!(sim.engine().state().window_is_zoomed(win1));
    let first_deadline = sim.engine().deadline();
    let _ = run_client_strs(&mut sim, client, &["display-panes", "-d", "2000"]);
    assert_eq!(sim.engine().deadline(), first_deadline);
    let _ = sim.send_key(client, parse_key(b"q"));
    assert!(!sim.engine().state().window_is_zoomed(win1));

    let _ = run_client_strs(&mut sim, client, &["display-panes", "-Z", "-d", "0"]);
    assert!(!sim.engine().state().window_is_zoomed(win1));
    let _ = sim.send_key(client, parse_key(b"q"));

    let _ = sim.run_strs(&["copy-mode", "-t", "%2"]);
    let _ = sim.run_strs(&["set-window-option", "-t", "alpha:1", "mode-keys", "vi"]);
    let _ = sim.send_key(client, parse_key(b"k"));
    assert_eq!(
        sim.copy_actions().last().unwrap().action,
        CopyAction::CursorUp
    );
    let _ = sim.run_strs(&["copy-mode", "-t", "%2", "-s", "%1", "-u"]);
    assert_eq!(
        sim.copy_actions().last().unwrap().source_pane,
        PaneId::new(2)
    );
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"command-prompt", b"-P", b"-b", b"display-message -p '%1'"],
    );
    let _ = sim.run_strs(&["copy-mode", "-q", "-t", "%2"]);
    assert_eq!(sim.engine().pane_mode_depth(PaneId::new(2)), 0);
    assert!(sim.engine().pane_prompt_snapshot(PaneId::new(2)).is_some());
    let _ = sim.send_key(client, parse_key(b"Escape"));

    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "hi"]);
    let _ = sim.run_strs(&["choose-buffer", "-t", "%2", "-F", "#{buffer_name}"]);
    let ed = sim.send_key(client, parse_key(b"e"));
    assert_eq!(ed.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.created_temp_files().len(), 1);
    assert_eq!(sim.created_temp_files()[0].contents, b"hi");
    let ed_pane = sim.started_panes().last().unwrap().pane;
    let _ = sim.submit_input(Input::PaneExited {
        pane: ed_pane,
        status: multiplexer_engine::PaneExitStatus::Exited(1),
    });
    assert_eq!(
        sim.removed_files(),
        &[sim.created_temp_files()[0].path.clone()]
    );
    let mouse = sim.send_key(client, parse_key(b"MouseUp1Pane"));
    assert_eq!(mouse.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    let _ = sim.send_key(client, parse_key(b"q"));

    let _ = run_client_strs(
        &mut sim,
        client,
        &["find-window", "-N", "-r", "-Z", "targ.*"],
    );
    assert!(sim.engine().state().window_is_zoomed(win1));
    let fw_snap = sim.engine().pane_tree_snapshot(active, 80, 24).unwrap();
    assert!(!fw_snap.hide_preview_this_pane);
    assert!(!fw_snap.reversed);
    assert_eq!(fw_snap.rows.len(), 3);
    assert!(
        fw_snap
            .rows
            .iter()
            .all(|r| !r.windows(5).any(|w| w == b"alpha"))
    );
    assert!(
        fw_snap
            .rows
            .iter()
            .any(|r| r.windows(4).any(|w| w == b"beta"))
    );
    let _ = send_keys(&mut sim, client, &[b"Enter"]);
    assert!(!sim.engine().state().window_is_zoomed(win1));
    assert_eq!(
        sim.engine().state().client(client).unwrap().session,
        Some(SessionId::new(1))
    );

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"display-menu",
            b"-T",
            b"Actions",
            b"First",
            b"f",
            b"display-message -p one",
            b"",
            b"Second",
            b"s",
            b"display-message -p two",
        ],
    );
    let menu_sess = sim.engine().state().session(SessionId::new(1)).unwrap();
    let menu_win = sim
        .engine()
        .state()
        .window_link(SessionId::new(1), menu_sess.current_window_index)
        .unwrap()
        .window;
    let msnap = sim.engine().window_menu_snapshot(menu_win).unwrap();
    assert_eq!(msnap.title, b"Actions");
    assert_eq!(msnap.rows.len(), 3);
    assert_eq!(
        send_keys_view_lines(&mut sim, client, &[b"j", b"Enter"]),
        vec![b"two".to_vec()]
    );
    assert!(sim.engine().window_menu_snapshot(menu_win).is_none());
}

#[test]
fn mode_kill_on_exit_covers_all_mode_commands_and_single_pane_window() {
    let (mut sim, client) = setup_alpha_session();
    assert_eq!(
        sim.run_strs(&["set-buffer", "-b", "b0", "hi"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    for (enter_cmd, exit_kind) in [
        (&["copy-mode", "-k", "-t", "%1"][..], "cancel"),
        (&["copy-mode", "-k", "-t", "%2"][..], "quit"),
        (
            &["choose-buffer", "-k", "-F", "#{buffer_name}", "-t", "%3"][..],
            "key",
        ),
        (
            &["choose-client", "-k", "-F", "#{client_name}", "-t", "%4"][..],
            "key",
        ),
        (&["customize-mode", "-k", "-t", "%5"][..], "key"),
        (&["switch-mode", "-k", "-t", "%6"][..], "esc"),
        (&["display-panes", "-k", "-d", "10", "-t", "%7"][..], "tick"),
    ] {
        let split = run_client_strs(&mut sim, client, &["split-window", "-h", "-t", "%0", "cat"]);
        assert_eq!(split.reply.kind, ReplyKind::Ok { lines: Vec::new() });
        let target = enter_cmd[enter_cmd.len() - 1];
        let pane_id = PaneId::new(target[1..].parse::<u32>().unwrap());
        let enter = run_client_strs(&mut sim, client, enter_cmd);
        assert_eq!(enter.reply.kind, ReplyKind::Ok { lines: Vec::new() });
        assert_eq!(sim.engine().pane_mode_depth(pane_id), 1);
        match exit_kind {
            "cancel" => {
                let _ = sim.run_strs(&["send-keys", "-X", "-t", target, "cancel"]);
            }
            "quit" => {
                let _ = sim.run_strs(&["copy-mode", "-q", "-t", target]);
            }
            "key" => {
                let _ = send_keys(&mut sim, client, &[b"q"]);
            }
            "esc" => {
                let _ = send_keys(&mut sim, client, &[b"Escape"]);
            }
            "tick" => {
                sim.advance_ms(20);
                let _ = sim.submit_input(Input::Deadline);
            }
            _ => unreachable!(),
        }
        assert!(sim.engine().state().pane(pane_id).is_none());
        assert!(sim.closed_panes().contains(&pane_id));
    }
    let nw = sim.run_strs(&["new-window", "-d", "-t", "alpha:1", "-n", "solo", "cat"]);
    assert_eq!(nw.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let _ = sim.run_strs(&["copy-mode", "-k", "-t", "alpha:1.0"]);
    let _ = sim.run_strs(&["send-keys", "-X", "-t", "alpha:1.0", "cancel"]);
    assert_eq!(
        sim.run_strs(&[
            "list-windows",
            "-t",
            "alpha",
            "-F",
            "#{window_index}:#{window_name}"
        ])
        .reply
        .kind,
        ReplyKind::Ok {
            lines: vec![b"0:win0".to_vec()],
        }
    );
}

#[test]
fn switch_mode_runs_command_against_chosen_session_and_display_panes_bad_delay_continues() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["split-window", "-t", "alpha:0", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "-n", "bwin", "cat", "-"]);
    let pane = PaneId::new(1);

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "switch-mode",
            "-k",
            "-F",
            "#{session_name}",
            "set-option @hit yes",
        ],
    );
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Switch));
    type_ascii(&mut sim, client, b"beta");
    let _ = sim.send_key(client, parse_key(b"Enter"));
    assert!(sim.engine().state().pane(pane).is_none());
    assert_eq!(
        sim.run_strs(&["show-options", "-t", "beta", "-v", "@hit"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"yes".to_vec()],
        }
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-t", "alpha", "-v", "@hit"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"invalid option: @hit".to_vec(),
        }
    );

    let bad_delay = sim.run_text_as(
        Some(client),
        Caller::empty(),
        b"display-panes -k -d bad ; set-option @after_bad yes",
    );
    let kinds: Vec<ReplyKind> = bad_delay.replies.into_iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ReplyKind::Error {
                message: b"delay invalid".to_vec(),
            },
            ReplyKind::Ok { lines: Vec::new() },
        ]
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-t", "alpha", "-v", "@after_bad"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"yes".to_vec()],
        }
    );
}

#[test]
fn display_popup_lifecycle_view_forwarding_drag_modify_errors_and_limits() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-environment", "-g", "TZ", "UTC"]);
    let ctrl = sim
        .submit_input(Input::ClientConnected {
            name: b"ctrl0",
            tty: b"ctrl0",
            kind: ClientKind::Control,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::NONE,
            peer: ClientPeer::ServerOwner,
        })
        .replies[0]
        .kind
        .clone();
    let ReplyKind::ClientConnected { client: ctrl } = ctrl else {
        panic!("expected control client");
    };

    assert_eq!(
        run_client_strs(&mut sim, ctrl, &["display-popup", "echo hi"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert!(sim.opened_popups().is_empty());

    assert_eq!(
        run_client_strs(&mut sim, client, &["display-popup", "-w", "bad%"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"width invalid".to_vec(),
        }
    );
    assert_eq!(
        run_client_strs(&mut sim, client, &["display-popup", "-h", "bad%"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"height invalid".to_vec(),
        }
    );
    assert_eq!(
        run_client_strs(&mut sim, client, &["display-popup", "-b", "bogus"])
            .reply
            .kind,
        ReplyKind::Error {
            message: b"popup-border-lines unknown value: bogus".to_vec(),
        }
    );
    let half_title = "T".repeat(POPUP_TITLE_BYTES_MAX / 2);
    let _ = sim.run_strs(&["set-option", "-g", "@half_title", &half_title]);
    assert_eq!(
        run_client_strs(
            &mut sim,
            client,
            &["display-popup", "-T", "#{@half_title}#{@half_title}X"]
        )
        .reply
        .kind,
        ReplyKind::Error {
            message: format!("popup title too long (max {POPUP_TITLE_BYTES_MAX} bytes)")
                .into_bytes(),
        }
    );

    sim.fail_next_open_popup(b"no pty");
    assert_eq!(
        run_client_strs(&mut sim, client, &["display-popup", "cat"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.popup().is_none());

    let caller = Caller {
        directory: Some(b"/work"),
        home: None,
        environment: &[],
    };
    let open = sim.run_list_as(
        None,
        caller,
        &[
            b"display-popup",
            b"-c",
            b"/dev/ttys001",
            b"-w",
            b"40",
            b"-h",
            b"12",
            b"-x",
            b"10",
            b"-y",
            b"15",
            b"-b",
            b"double",
            b"-T",
            b"Box #{session_name}",
            b"-s",
            b"fg=red,bg=blue,bold",
            b"-S",
            b"fg=green,underscore",
            b"-d",
            b"/tmp",
            b"-e",
            b"FOO=bar",
            b"--",
            b"cat",
            b"-u",
        ],
    );
    assert!(open.replies.is_empty());
    assert_eq!(sim.opened_popups().len(), 2);
    let opened = &sim.opened_popups()[1];
    assert_eq!(
        opened,
        &OpenedPopup {
            client,
            arguments: vec![b"cat".to_vec(), b"-u".to_vec()],
            shell: b"/bin/sh".to_vec(),
            mode: PaneStartMode::Direct,
            directory: Some(b"/tmp".to_vec()),
            environment: opened.environment.clone(),
            width: 38,
            height: 10,
        }
    );
    assert!(
        opened
            .environment
            .iter()
            .any(|(k, v)| k == b"FOO" && v == b"bar")
    );

    sim.build_client_view(client, &mut view).unwrap();
    let popup = view.popup().expect("popup overlay present");
    assert_eq!(popup.x, 10);
    assert_eq!(popup.y, 3);
    assert_eq!(popup.width, 40);
    assert_eq!(popup.height, 12);
    assert_eq!(popup.border_lines, MenuBorderLines::Double);
    assert_eq!(popup.style.fg, Colour::parse(b"red").unwrap());
    assert_eq!(popup.style.bg, Colour::parse(b"blue").unwrap());
    assert_eq!(popup.style.attrs.bits(), 0);
    assert_eq!(popup.border_style.fg, Colour::parse(b"green").unwrap());
    assert_eq!(popup.border_style.attrs.bits(), 0);
    let title_text: Vec<u8> = popup
        .title()
        .span_views()
        .filter(|s| s.kind == SpanKind::Drawn)
        .flat_map(|s| s.text.iter().copied())
        .collect();
    assert_eq!(title_text, b"Box alpha");

    let _ = sim.send_popup_fact(
        client,
        PopupFact::KeyModes(PaneKeyModes {
            cursor_keys: CursorKeyMode::Application,
            ..PaneKeyModes::standard()
        }),
    );
    let _ = sim.send_popup_fact(
        client,
        PopupFact::MouseModes(PaneMouseModes::STANDARD.union(PaneMouseModes::SGR)),
    );
    let _ = sim.send_key(client, parse_key(b"Up"));
    assert_eq!(
        sim.popup_writes(),
        &[PopupWrite {
            client,
            data: b"\x1bOA".to_vec(),
        }]
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 15,
            y: 5,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(sim.popup_writes().len(), 2);
    assert_eq!(sim.popup_writes()[1].data, b"\x1b[<0;5;2M");

    let modify = run_client_strs(
        &mut sim,
        ctrl,
        &[
            "display-popup",
            "-c",
            "/dev/ttys001",
            "-B",
            "-T",
            "Plain",
            "-S",
            "fg=yellow",
        ],
    );
    assert_eq!(modify.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.resized_popups(),
        &[ResizedPopup {
            client,
            width: 40,
            height: 12,
        }]
    );
    sim.build_client_view(client, &mut view).unwrap();
    let popup = view.popup().unwrap();
    assert_eq!(popup.border_lines, MenuBorderLines::None);

    let _ = run_client_strs(
        &mut sim,
        ctrl,
        &["display-popup", "-c", "/dev/ttys001", "-b", "single"],
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 3,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 11,
            y: 3,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 14,
            y: 5,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 14,
            y: 5,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    sim.build_client_view(client, &mut view).unwrap();
    let popup = view.popup().unwrap();
    assert_eq!(popup.x, 14);
    assert_eq!(popup.y, 5);

    let _ = sim.submit_input(Input::ClientResized {
        client,
        width: 50,
        height: 20,
    });
    sim.build_client_view(client, &mut view).unwrap();
    let popup = view.popup().unwrap();
    assert_eq!(popup.x, 10);

    let close_step = sim.send_key(client, parse_key(b"Escape"));
    assert_eq!(
        close_step.replies[0].kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 129,
        }
    );
    assert_eq!(sim.closed_popups(), &[client]);
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.popup().is_none());

    let open_e = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b"-E", b"exit 7"]);
    assert!(open_e.replies.is_empty());
    let exited_e = sim.send_popup_exited(client, PaneExitStatus::Exited(7));
    assert_eq!(
        exited_e.replies[0].kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 7,
        }
    );

    let open_ee = sim.run_list(&[
        b"display-popup",
        b"-c",
        b"/dev/ttys001",
        b"-EE",
        b"-k",
        b"exit 3",
    ]);
    assert!(open_ee.replies.is_empty());
    let exited_nonzero = sim.send_popup_exited(client, PaneExitStatus::Exited(3));
    assert!(exited_nonzero.replies.is_empty());
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.popup().is_some());
    let any_key_close = sim.send_key(client, parse_key(b"x"));
    assert_eq!(
        any_key_close.replies[0].kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 3,
        }
    );

    let open_sig = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b"-E", b"sleep 1"]);
    assert!(open_sig.replies.is_empty());
    let exited_sig = sim.send_popup_exited(client, PaneExitStatus::Signaled(9));
    assert_eq!(
        exited_sig.replies[0].kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 9,
        }
    );

    let open_c = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b"cat"]);
    assert!(open_c.replies.is_empty());
    let close_c = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"display-popup", b"-c", b"/dev/ttys001", b"-C"],
    );
    assert_eq!(close_c.replies.len(), 2);
    assert_eq!(
        close_c.replies[0].kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 129,
        }
    );
    assert_eq!(close_c.replies[1].kind, ReplyKind::Ok { lines: Vec::new() });
}

#[test]
fn chooser_external_editor_buffer_and_customize_flows_failures_and_limits() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "editor", "ed"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "buf0", "hello"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "buf1", "line\n"]);

    let _ = run_client_strs(&mut sim, client, &["choose-buffer"]);
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Buffer)
    );

    sim.fail_next_create_temp_file(b"no tmp");
    let fail_tmp = sim.send_key(client, parse_key(b"e"));
    assert!(fail_tmp.replies.iter().any(|r| {
        r.kind
            == ReplyKind::Error {
                message: b"no tmp".to_vec(),
            }
    }));

    let too_long_path = vec![b'a'; TEMP_FILE_PATH_BYTES_MAX + 1];
    sim.set_next_temp_file_path(too_long_path);
    let long_tmp = sim.send_key(client, parse_key(b"e"));
    assert!(long_tmp.replies.iter().any(|r| {
        r.kind
            == ReplyKind::Error {
                message: format!("temp file path too long (max {TEMP_FILE_PATH_BYTES_MAX} bytes)")
                    .into_bytes(),
            }
    }));

    sim.set_next_temp_file_path(b"/tmp/tmux-buf0".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    assert_eq!(
        sim.created_temp_files().last(),
        Some(&CreatedTempFile {
            path: b"/tmp/tmux-buf0".to_vec(),
            contents: b"line\n".to_vec(),
        })
    );
    let editor_pane = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .expect("modal editor pane opened");
    let detail = sim.engine().state().pane_detail(editor_pane).unwrap();
    assert!(detail.flags.contains(PaneFlags::FLOATING));
    let started = sim.started_panes().last().unwrap();
    assert_eq!(started.pane, editor_pane);
    assert_eq!(started.mode, PaneStartMode::ShellCommand);
    assert_eq!(started.directory.as_deref(), Some(b"/tmp".as_slice()));
    assert_eq!(started.arguments, vec![b"ed /tmp/tmux-buf0".to_vec()]);
    assert_eq!(started.width, 70);
    assert_eq!(started.height, 18);

    sim.set_file(b"/tmp/tmux-buf0".to_vec(), b"edited\n".to_vec());
    let _ = sim.submit_input(Input::PaneExited {
        pane: editor_pane,
        status: PaneExitStatus::Exited(0),
    });
    assert!(
        sim.engine()
            .state()
            .window_modal_pane(WindowId::new(0))
            .is_none()
    );
    assert_eq!(sim.removed_files(), &[b"/tmp/tmux-buf0".to_vec()]);
    assert_eq!(
        sim.run_strs(&["show-buffer", "-b", "buf1"]).reply.kind,
        ReplyKind::OkRaw {
            data: b"edited\n".to_vec(),
        }
    );

    let _ = sim.send_key(client, parse_key(b"Down"));
    sim.set_next_temp_file_path(b"/tmp/tmux-buf0-nonl".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    let editor_pane2 = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .unwrap();
    sim.set_file(b"/tmp/tmux-buf0-nonl".to_vec(), b"updated\n".to_vec());
    let _ = sim.submit_input(Input::PaneExited {
        pane: editor_pane2,
        status: PaneExitStatus::Exited(0),
    });
    assert_eq!(
        sim.run_strs(&["show-buffer", "-b", "buf0"]).reply.kind,
        ReplyKind::OkRaw {
            data: b"updated".to_vec(),
        }
    );

    sim.set_next_temp_file_path(b"/tmp/tmux-buf-nonzero".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    let editor_pane3 = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .unwrap();
    sim.set_file(b"/tmp/tmux-buf-nonzero".to_vec(), b"ignored".to_vec());
    let _ = sim.submit_input(Input::PaneExited {
        pane: editor_pane3,
        status: PaneExitStatus::Exited(1),
    });
    assert_eq!(
        sim.removed_files().last().map(Vec::as_slice),
        Some(b"/tmp/tmux-buf-nonzero".as_slice())
    );
    assert_eq!(
        sim.run_strs(&["show-buffer", "-b", "buf0"]).reply.kind,
        ReplyKind::OkRaw {
            data: b"updated".to_vec(),
        }
    );

    sim.set_next_temp_file_path(b"/tmp/tmux-buf-big".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    let editor_pane4 = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .unwrap();
    sim.set_file(
        b"/tmp/tmux-buf-big".to_vec(),
        vec![b'x'; EDITOR_FILE_BYTES_MAX + 1],
    );
    let big_step = sim.submit_input(Input::PaneExited {
        pane: editor_pane4,
        status: PaneExitStatus::Exited(0),
    });
    assert_eq!(
        big_step.replies[0].kind,
        ReplyKind::Error {
            message: format!("editor file too large (max {EDITOR_FILE_BYTES_MAX} bytes)")
                .into_bytes(),
        }
    );
    let _ = sim.send_key(client, parse_key(b"q"));

    let _ = sim.run_strs(&["set-option", "-g", "@note", "before"]);
    let _ = run_client_strs(&mut sim, client, &["customize-mode", "-F", "opt"]);
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Customize)
    );
    let _ = send_keys(&mut sim, client, &[b"j", b"Right", b"/"]);
    type_ascii(&mut sim, client, b"@note");
    let _ = sim.send_key(client, parse_key(b"Enter"));
    sim.set_next_temp_file_path(b"/tmp/tmux-opt".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    let opt_editor = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .expect("customize editor pane opened");
    sim.set_file(b"/tmp/tmux-opt".to_vec(), b"after\n".to_vec());
    let _ = sim.submit_input(Input::PaneExited {
        pane: opt_editor,
        status: PaneExitStatus::Exited(0),
    });
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@note"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"after".to_vec()],
        }
    );
}

#[test]
fn chooser_rebuild_outside_command_requests_pane_facts_and_drops_them_after() {
    let (mut sim, client) = setup_alpha_session();
    let pane = PaneId::new(0);
    let query = PaneFactQuery {
        pane,
        kind: PaneFactQueryKind::HistoryAllBytes,
    };
    sim.set_pane_fact_answer(
        query.clone(),
        multiplexer_sim::OwnedPaneFactValue::Bytes(b"A".to_vec()),
    );

    let open = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-F", "#{pane_id}:#{history_all_bytes}"],
    );
    assert_eq!(open.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let snap1 = sim
        .engine()
        .pane_tree_snapshot(pane, 80, 24)
        .expect("tree mode active");
    assert_eq!(snap1.rows[0], b"(0) - alpha: %0:A");
    let queries_after_open = sim.fact_queries().len();
    assert_eq!(queries_after_open, 1);

    sim.set_pane_fact_answer(
        query.clone(),
        multiplexer_sim::OwnedPaneFactValue::Bytes(b"B".to_vec()),
    );
    let mark_step = sim.send_key(client, parse_key(b"m"));
    assert_eq!(
        mark_step.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.fact_queries().len(), queries_after_open + 1);
    assert_eq!(
        sim.fact_queries().last().unwrap(),
        std::slice::from_ref(&query)
    );
    let snap2 = sim
        .engine()
        .pane_tree_snapshot(pane, 80, 24)
        .expect("tree mode rebuilt");
    assert_eq!(snap2.rows[0], b"(0) - alpha: %0:B");

    sim.set_pane_fact_answer(
        query.clone(),
        multiplexer_sim::OwnedPaneFactValue::Bytes(b"C".to_vec()),
    );
    let _ = sim.send_key(client, parse_key(b"f"));
    type_ascii(&mut sim, client, b"1");
    let _ = sim.send_key(client, parse_key(b"Enter"));
    assert_eq!(sim.fact_queries().len(), queries_after_open + 2);
    let snap3 = sim
        .engine()
        .pane_tree_snapshot(pane, 80, 24)
        .expect("tree mode rebuilt again with fresh facts");
    assert_eq!(snap3.rows[0], b"(0) - alpha: %0:C");

    sim.fail_next_facts(b"facts unavailable");
    let fail_step = sim.send_key(client, parse_key(b"c"));
    assert!(fail_step.replies.iter().any(|r| {
        matches!(
            &r.kind,
            ReplyKind::Error { message } if message == b"facts unavailable"
        )
    }));
    let snap4 = sim
        .engine()
        .pane_tree_snapshot(pane, 80, 24)
        .expect("previous rows preserved on rebuild failure");
    assert_eq!(snap4.rows[0], b"(0) - alpha: %0:C");
}

#[test]
fn find_window_early_return_when_in_tree_mode_and_zooms_before_filter() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["split-window", "-t", "alpha:0.0", "cat", "-"]);
    let _ = sim.run_strs(&["select-pane", "-t", "alpha:0.0"]);

    let _ = run_client_strs(&mut sim, client, &["choose-tree"]);
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Tree)
    );
    let queries_before = sim.fact_queries().len();
    let noop = run_client_strs(&mut sim, client, &["find-window", "-C", "needle"]);
    assert_eq!(noop.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.fact_queries().len(), queries_before);

    let _ = run_client_strs(&mut sim, client, &["copy-mode", "-q"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{window_zoomed_flag}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"0".to_vec()]
        }
    );

    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha:1", "-n", "w1", "cat", "-"]);
    let found = run_client_strs(&mut sim, client, &["find-window", "-Z", "-N", "main"]);
    assert_eq!(found.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{window_zoomed_flag}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()]
        }
    );
    let snap = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(0), 80, 24)
        .expect("find-window -Z opened tree mode");
    assert!(
        snap.rows
            .iter()
            .any(|row| row.windows(b"*Z".len()).any(|w| w == b"*Z")),
        "expected zoomed flag in rows built after -Z zoom, got {:?}",
        snap.rows
            .iter()
            .map(|r| String::from_utf8_lossy(r).into_owned())
            .collect::<Vec<_>>()
    );
}

#[test]
fn popup_narrow_border_noop_and_resize_avoids_underflow() {
    let (mut sim, client) = setup_alpha_session_utc();
    let opens_before = sim.opened_popups().len();
    let narrow = run_client_strs(
        &mut sim,
        client,
        &["display-popup", "-w", "1", "-h", "10", "cat"],
    );
    assert_eq!(narrow.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.opened_popups().len(), opens_before);
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.popup().is_none());

    let _ = sim.run_list(&[
        b"display-popup",
        b"-c",
        b"/dev/ttys001",
        b"-w",
        b"10",
        b"-h",
        b"6",
        b"cat",
    ]);
    let resizes_before = sim.resized_popups().len();
    let _ = sim.submit_input(Input::ClientResized {
        client,
        width: 1,
        height: 6,
    });
    assert_eq!(sim.resized_popups().len(), resizes_before);
    sim.build_client_view(client, &mut view).unwrap();
    let popup = view.popup().expect("popup stays open after 1-col resize");
    assert_eq!(popup.width, 1);
}

#[test]
fn popup_installed_immediately_and_failed_open_continues_list_silently() {
    let (mut sim, client) = setup_alpha_session_utc();
    sim.hold_popups(true);
    let _ = sim.run_list_as(
        None,
        Caller::empty(),
        &[b"display-popup", b"-c", b"/dev/ttys001", b"cat"],
    );
    assert_eq!(sim.opened_popups().len(), 1);
    assert_eq!(sim.held_requests().len(), 1);
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.popup().is_some());

    let modified = run_client_strs(&mut sim, client, &["display-popup", "-T", "Changed"]);
    assert_eq!(modified.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.opened_popups().len(), 1);
    sim.build_client_view(client, &mut view).unwrap();
    let title_text: Vec<u8> = view
        .popup()
        .unwrap()
        .title()
        .span_views()
        .filter(|s| s.kind == SpanKind::Drawn)
        .flat_map(|s| s.text.iter().copied())
        .collect();
    assert_eq!(title_text, b"Changed");

    let closes_before = sim.closed_popups().len();
    let closed = run_client_strs(&mut sim, client, &["display-popup", "-C"]);
    assert_eq!(closed.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.closed_popups().len(), closes_before + 1);
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.popup().is_none());

    let held_id = sim.held_requests()[0].id;
    let completed = sim.complete_held(held_id, CompletionOutcome::PopupOpened);
    assert_eq!(completed.replies.len(), 1);
    assert_eq!(
        completed.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.popup().is_none());

    sim.hold_popups(false);
    sim.fail_next_open_popup(b"pty failed");
    let after_fail = sim.run_text_as(
        None,
        Caller::empty(),
        b"display-popup -c /dev/ttys001 cat ; display-message -p after-fail",
    );
    assert_eq!(after_fail.replies.len(), 2);
    assert_eq!(
        after_fail.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        after_fail.replies[1].kind,
        ReplyKind::Ok {
            lines: vec![b"after-fail".to_vec()],
        }
    );
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.popup().is_none());
}

#[test]
fn popup_and_menu_are_separate_overlays_as_in_tmux() {
    let (mut sim, client) = setup_alpha_session_utc();
    let _ = run_client_strs(
        &mut sim,
        client,
        &["display-menu", "-T", "M", "Item", "i", "list-sessions"],
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.menu().is_some());

    let bad_w = run_client_strs(&mut sim, client, &["display-popup", "-w", "bogus", "cat"]);
    assert_eq!(
        bad_w.reply.kind,
        ReplyKind::Error {
            message: b"width invalid".to_vec(),
        }
    );
    let _ = run_client_strs(&mut sim, client, &["display-popup", "-C"]);
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.menu().is_some());
}

#[test]
fn popup_default_command_shell_direct_and_target_session_cwd() {
    let (mut sim, client) = setup_alpha_session();
    sim.set_executable(b"/bin/zsh", ExecutableCheck::Executable);
    let _ = sim.run_strs(&["set-option", "-g", "default-shell", "/bin/zsh"]);
    let _ = sim.run_strs(&["set-option", "-g", "default-command", ""]);

    let _ = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001"]);
    let opened = sim.opened_popups().last().unwrap();
    assert_eq!(opened.mode, PaneStartMode::Direct);
    assert_eq!(opened.shell, b"/bin/zsh");
    assert_eq!(opened.arguments, vec![b"/bin/zsh".to_vec()]);
    let _ = run_client_strs(&mut sim, client, &["display-popup", "-C"]);

    let _ = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b""]);
    let opened_empty = sim.opened_popups().last().unwrap();
    assert_eq!(opened_empty.mode, PaneStartMode::Direct);
    assert_eq!(opened_empty.arguments, vec![b"/bin/zsh".to_vec()]);
    let _ = run_client_strs(&mut sim, client, &["display-popup", "-C"]);

    let _ = sim.run_list_as(
        None,
        Caller {
            directory: Some(b"/session-dir"),
            home: None,
            environment: &[],
        },
        &[b"new-session", b"-d", b"-s", b"beta", b"cat"],
    );
    let beta_sid = sim.engine().state().session_by_name(b"beta").unwrap();
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"switch-client", b"-t", b"beta"],
    );
    assert_eq!(
        sim.engine().state().client(client).unwrap().session,
        Some(beta_sid)
    );

    let _ = sim.run_list_as(
        None,
        Caller {
            directory: Some(b"/caller-dir"),
            home: None,
            environment: &[],
        },
        &[b"display-popup", b"-c", b"/dev/ttys001", b"cat"],
    );
    assert_eq!(
        sim.opened_popups().last().unwrap().directory.as_deref(),
        Some(b"/session-dir".as_slice())
    );
}

#[test]
fn popup_narrow_title_limit_and_modify_differences() {
    let (mut sim, client) = setup_alpha_session_utc();
    let narrow_title = sim.run_list(&[
        b"display-popup",
        b"-c",
        b"/dev/ttys001",
        b"-w",
        b"3",
        b"-h",
        b"4",
        b"-T",
        b"X",
        b"cat",
    ]);
    assert!(
        narrow_title
            .differences
            .contains(&Difference::new("modes.popup-narrow-title-underflow"))
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    let popup = view.popup().unwrap();
    assert!(popup.title().spans().is_empty());
    let _ = run_client_strs(&mut sim, client, &["display-popup", "-C"]);

    let half = "t".repeat(POPUP_TITLE_BYTES_MAX / 2);
    let _ = sim.run_strs(&["set-option", "-g", "@half", &half]);
    let over = run_client_strs(
        &mut sim,
        client,
        &["display-popup", "-T", "#{@half}#{@half}Z"],
    );
    assert_eq!(
        over.reply.kind,
        ReplyKind::Error {
            message: format!("popup title too long (max {POPUP_TITLE_BYTES_MAX} bytes)")
                .into_bytes(),
        }
    );
    assert!(
        over.differences
            .contains(&Difference::new("limit.modes.popup-title-bytes"))
    );

    let _ = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b"true"]);
    let _ = sim.send_popup_exited(client, PaneExitStatus::Exited(0));
    let resizes_before = sim.resized_popups().len();
    let mod_exited = run_client_strs(&mut sim, client, &["display-popup", "-B"]);
    assert_eq!(mod_exited.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.resized_popups().len(), resizes_before);
    assert!(
        mod_exited
            .differences
            .contains(&Difference::new("modes.popup-modify-exited-border-crash"))
    );
    let _ = run_client_strs(&mut sim, client, &["display-popup", "-C"]);

    let _ = sim.run_list(&[
        b"display-popup",
        b"-c",
        b"/dev/ttys001",
        b"-B",
        b"-w",
        b"2",
        b"-h",
        b"4",
        b"cat",
    ]);
    let resizes_before2 = sim.resized_popups().len();
    let mod_zero = run_client_strs(&mut sim, client, &["display-popup", "-b", "single"]);
    assert_eq!(mod_zero.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.resized_popups().len(), resizes_before2);
    assert!(
        mod_zero
            .differences
            .contains(&Difference::new("modes.popup-modify-border-zero-size"))
    );
}

#[test]
fn popup_exit_status_preserved_on_disconnect_and_closed_on_detach_and_kill_session() {
    let (mut sim, client) = setup_alpha_session();
    let ctrl = connect_client(&mut sim, b"ctrl", Some(SessionId::new(0)));
    let open = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b"false"]);
    assert!(open.replies.is_empty());
    let exited = sim.send_popup_exited(client, PaneExitStatus::Exited(7));
    assert!(exited.replies.is_empty());
    let closes_before = sim.closed_popups().len();
    let disc = sim.submit_input(Input::ClientDisconnected { client });
    assert_eq!(sim.closed_popups().len(), closes_before + 1);
    assert_eq!(sim.closed_popups().last(), Some(&client));
    assert!(disc.replies.iter().any(|r| {
        r.kind
            == ReplyKind::ExitStatus {
                lines: Vec::new(),
                status: 7,
            }
    }));

    let c2 = connect_client(&mut sim, b"c2", Some(SessionId::new(0)));
    let _ = sim.run_list(&[b"display-popup", b"-c", b"c2", b"cat"]);
    let closes_before2 = sim.closed_popups().len();
    let det = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"detach-client", b"-t", b"c2"],
    );
    assert_eq!(sim.closed_popups().len(), closes_before2 + 1);
    assert_eq!(sim.closed_popups().last(), Some(&c2));
    assert!(det.replies.iter().any(|r| {
        r.kind
            == ReplyKind::ExitStatus {
                lines: Vec::new(),
                status: 129,
            }
    }));

    let c3 = connect_client(&mut sim, b"c3", Some(SessionId::new(0)));
    let _ = sim.run_list(&[b"display-popup", b"-c", b"c3", b"cat"]);
    let closes_before3 = sim.closed_popups().len();
    let ks = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"kill-session", b"-t", b"alpha"],
    );
    assert_eq!(sim.closed_popups().len(), closes_before3 + 1);
    assert_eq!(sim.closed_popups().last(), Some(&c3));
    assert!(ks.replies.iter().any(|r| {
        r.kind
            == ReplyKind::ExitStatus {
                lines: Vec::new(),
                status: 129,
            }
    }));
}

#[test]
fn popup_positions_mouse_format_target_window_last_and_underflows() {
    let (mut sim, client) = setup_alpha_session_utc();
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-n",
        "MouseDown3Pane",
        "display-popup -w 10 -h 6 -x '#{mouse_x}' -y '#{popup_mouse_bottom}' cat",
    ]);
    let click = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 17,
            y: 2,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert!(
        click
            .differences
            .contains(&Difference::new("modes.popup-mouse-bottom-underflow"))
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    let popup = view.popup().expect("popup opened from mouse binding");
    assert_eq!(popup.x, 17);
    assert_eq!(popup.y, 0);
    let _ = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b"-C"]);

    let _ = sim.run_strs(&["new-window", "-t", "alpha", "-n", "w1", "cat"]);
    let _ = sim.run_list(&[
        b"display-menu",
        b"-c",
        b"/dev/ttys001",
        b"-t",
        b"alpha:1",
        b"-x",
        b"12",
        b"-y",
        b"10",
        b"Item",
        b"i",
        b"list-sessions",
    ]);
    let _ = sim.send_key(client, parse_key(b"Escape"));
    let _ = sim.run_strs(&["select-window", "-t", "alpha:0"]);
    let _ = sim.run_list(&[
        b"display-popup",
        b"-c",
        b"/dev/ttys001",
        b"-t",
        b"alpha:1",
        b"-w",
        b"10",
        b"-h",
        b"6",
        b"-x",
        b"L",
        b"-y",
        b"L",
        b"cat",
    ]);
    sim.build_client_view(client, &mut view).unwrap();
    let popup_last = view.popup().unwrap();
    assert_eq!(popup_last.x, 12);
    assert_eq!(popup_last.y, 7);
    let _ = run_client_strs(&mut sim, client, &["display-popup", "-C"]);

    let _ = sim.run_strs(&[
        "set-window-option",
        "-t",
        "alpha:0",
        "window-size",
        "manual",
    ]);
    let _ = sim.run_strs(&["resize-window", "-t", "alpha:0", "-x", "200", "-y", "24"]);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "alpha:0.0", "cat"]);
    let _ = sim.run_strs(&["select-pane", "-t", "alpha:0.1"]);
    let pane_left = sim.run_list(&[
        b"display-popup",
        b"-c",
        b"/dev/ttys001",
        b"-t",
        b"alpha:0.0",
        b"-w",
        b"10",
        b"-h",
        b"6",
        b"-x",
        b"P",
        b"cat",
    ]);
    assert!(
        pane_left
            .differences
            .contains(&Difference::new("modes.popup-pane-left-underflow"))
    );
    sim.build_client_view(client, &mut view).unwrap();
    assert_eq!(view.popup().unwrap().x, 0);
}

#[test]
fn popup_mouse_border_legacy_encoding_and_dragging() {
    let (mut sim, client) = setup_alpha_session_utc();
    let _ = sim.run_list(&[
        b"display-popup",
        b"-c",
        b"/dev/ttys001",
        b"-w",
        b"20",
        b"-h",
        b"10",
        b"-x",
        b"10",
        b"-y",
        b"15",
        b"cat",
    ]);
    let _ = sim.send_popup_fact(
        client,
        PopupFact::MouseModes(
            PaneMouseModes::STANDARD
                .union(PaneMouseModes::BUTTON)
                .union(PaneMouseModes::SGR),
        ),
    );

    let writes_before = sim.popup_writes().len();
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 12,
            y: 7,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Legacy,
        },
    );
    assert_eq!(
        sim.popup_writes()[writes_before].data,
        vec![0x1b, b'[', b'M', 32, 32 + 2, 32 + 2]
    );

    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 11,
            y: 6,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let border_drag = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 5,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert!(
        border_drag
            .differences
            .contains(&Difference::new("modes.popup-mouse-border-underflow"))
    );
    assert_eq!(sim.popup_writes().last().unwrap().data, b"\x1b[<32;1;1M");
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 5,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );

    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 8,
            y: 7,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::META,
            encoding: MouseEncoding::Sgr,
        },
    );
    let outside_drag = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 12,
            y: 7,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::META,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert!(
        outside_drag
            .differences
            .contains(&Difference::new("modes.popup-drag-start-outside-underflow"))
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 14,
            y: 7,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::META,
            encoding: MouseEncoding::Sgr,
        },
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    assert_eq!(view.popup().unwrap().x, 14);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 14,
            y: 7,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::META,
            encoding: MouseEncoding::Sgr,
        },
    );

    let px = view.popup().unwrap().x;
    let py = view.popup().unwrap().y;
    let rx = px + view.popup().unwrap().width - 1;
    let by = py + view.popup().unwrap().height - 1;
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: rx,
            y: by,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: rx,
            y: by,
            kind: MouseEventKind::Drag(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 90,
            y: 30,
            kind: MouseEventKind::Drag(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    sim.build_client_view(client, &mut view).unwrap();
    assert_eq!(view.popup().unwrap().width, 90 - px);
    assert_eq!(view.popup().unwrap().height, 30 - py);
}

#[test]
fn popup_focus_extended_keys_snapshot_activity_and_resize_redraw() {
    let (mut sim, client) = setup_alpha_session_utc();
    let ctrl = connect_client(&mut sim, b"ctrl", None);
    let _ = sim.run_strs(&["set-option", "-s", "focus-events", "on"]);
    let _ = sim.set_pane_terminal_modes(
        PaneId::new(0),
        PaneTerminalModes {
            focus_events: true,
            ..PaneTerminalModes::default()
        },
    );
    let _ = sim.send_client_focus(client, true);

    let writes_before = sim.pane_writes().len();
    let _ = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b"-k", b"cat"]);
    assert_eq!(
        &sim.pane_writes()[writes_before..],
        &[PaneWrite {
            pane: PaneId::new(0),
            data: b"\x1b[O".to_vec(),
        }]
    );

    let _ = run_client_strs(
        &mut sim,
        ctrl,
        &["set-option", "-s", "extended-keys", "always"],
    );
    let p_writes_before = sim.popup_writes().len();
    let _ = sim.send_key(client, parse_key(b"C-;"));
    assert_eq!(sim.popup_writes()[p_writes_before].data, b";");

    sim.advance_ms(5_000);
    let client_act_before = run_client_strs(
        &mut sim,
        ctrl,
        &[
            "display-message",
            "-c",
            "/dev/ttys001",
            "-p",
            "#{client_activity}",
        ],
    )
    .reply
    .kind;
    let sess_act_before = run_client_strs(
        &mut sim,
        ctrl,
        &["display-message", "-p", "#{session_activity}"],
    )
    .reply
    .kind;
    let _ = sim.send_key(client, parse_key(b"x"));
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 1,
            y: 1,
            kind: MouseEventKind::Move,
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(
        run_client_strs(
            &mut sim,
            ctrl,
            &[
                "display-message",
                "-c",
                "/dev/ttys001",
                "-p",
                "#{client_activity}"
            ],
        )
        .reply
        .kind,
        client_act_before
    );
    assert_eq!(
        run_client_strs(
            &mut sim,
            ctrl,
            &["display-message", "-p", "#{session_activity}"]
        )
        .reply
        .kind,
        sess_act_before
    );

    let actions_before = sim.client_actions().len();
    let _ = sim.submit_input(Input::ClientResized {
        client,
        width: 70,
        height: 22,
    });
    assert!(
        sim.client_actions()[actions_before..].contains(&ClientAction::Redraw {
            client,
            scope: RedrawScope::All,
        })
    );

    let _ = sim.send_popup_exited(client, PaneExitStatus::Exited(0));
    let focus_step = sim.send_client_focus(client, false);
    assert!(
        focus_step
            .differences
            .contains(&Difference::new("modes.popup-focus-does-not-close-any-key"))
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    assert!(view.popup().is_some());

    let _ = sim.send_client_focus(client, true);
    let writes_before_close = sim.pane_writes().len();
    let _ = sim.send_key(client, parse_key(b"q"));
    assert_eq!(
        &sim.pane_writes()[writes_before_close..],
        &[PaneWrite {
            pane: PaneId::new(0),
            data: b"\x1b[I".to_vec(),
        }]
    );

    let _ = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b"cat"]);
    let p_writes_ext = sim.popup_writes().len();
    let _ = sim.send_key(client, parse_key(b"C-;"));
    assert_eq!(sim.popup_writes()[p_writes_ext].data, b"\x1b[27;5;59~");
}

#[test]
fn chooser_buffer_editor_replaces_in_place_and_skips_recreated_buffer() {
    let (mut sim, client) = setup_alpha_session_utc();
    let _ = sim.run_strs(&["set-option", "-g", "editor", "ed"]);
    sim.advance_ms(10_000);
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "first"]);
    sim.advance_ms(10_000);
    let _ = sim.run_strs(&["set-buffer", "-b", "b1", "second"]);
    let created_before = sim
        .run_strs(&["list-buffers", "-F", "#{buffer_name}=#{buffer_created}"])
        .reply
        .kind;

    let _ = run_client_strs(&mut sim, client, &["choose-buffer"]);
    sim.set_next_temp_file_path(b"/tmp/edit-b1".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    let editor_pane = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .unwrap();
    sim.set_file(b"/tmp/edit-b1".to_vec(), b"updated".to_vec());
    sim.advance_ms(20_000);
    let _ = sim.submit_input(Input::PaneExited {
        pane: editor_pane,
        status: PaneExitStatus::Exited(0),
    });
    assert_eq!(
        sim.run_strs(&["show-buffer", "-b", "b1"]).reply.kind,
        ReplyKind::OkRaw {
            data: b"updated".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["list-buffers", "-F", "#{buffer_name}=#{buffer_created}"])
            .reply
            .kind,
        created_before
    );

    sim.set_next_temp_file_path(b"/tmp/edit-b1-stale".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    let editor_pane2 = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .unwrap();
    let _ = sim.run_strs(&["delete-buffer", "-b", "b1"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b1", "brand-new"]);
    sim.set_file(b"/tmp/edit-b1-stale".to_vec(), b"stale-edit".to_vec());
    let _ = sim.submit_input(Input::PaneExited {
        pane: editor_pane2,
        status: PaneExitStatus::Exited(0),
    });
    assert_eq!(
        sim.run_strs(&["show-buffer", "-b", "b1"]).reply.kind,
        ReplyKind::OkRaw {
            data: b"brand-new".to_vec(),
        }
    );
}

#[test]
fn chooser_customize_editor_validates_default_shell_handles_empty_editor_missing_file_and_gone_client()
 {
    let (mut sim, client) = setup_alpha_session();
    sim.set_executable(b"/bin/zsh", ExecutableCheck::Executable);
    let _ = sim.run_strs(&["set-option", "-g", "editor", ""]);
    let _ = sim.run_strs(&["set-option", "-g", "default-shell", "/bin/sh"]);

    let _ = run_client_strs(&mut sim, client, &["customize-mode", "-F", "opt"]);
    let _ = send_keys(&mut sim, client, &[b"j", b"Right", b"/"]);
    type_ascii(&mut sim, client, b"default-shell");
    let _ = sim.send_key(client, parse_key(b"Enter"));

    sim.set_next_temp_file_path(b"/tmp/edit-shell-bad".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    assert_eq!(
        sim.started_panes().last().unwrap().arguments,
        vec![b" /tmp/edit-shell-bad".to_vec()]
    );
    let editor_pane = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .unwrap();
    sim.set_file(
        b"/tmp/edit-shell-bad".to_vec(),
        b"relative-shell\n".to_vec(),
    );
    let bad_exit = sim.submit_input(Input::PaneExited {
        pane: editor_pane,
        status: PaneExitStatus::Exited(0),
    });
    assert!(
        bad_exit
            .replies
            .iter()
            .all(|r| !matches!(r.kind, ReplyKind::Error { .. }))
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "default-shell"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"/bin/sh".to_vec()],
        }
    );

    sim.set_next_temp_file_path(b"/tmp/edit-shell-missing".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    let editor_pane2 = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .unwrap();
    sim.remove_file(b"/tmp/edit-shell-missing");
    let missing_exit = sim.submit_input(Input::PaneExited {
        pane: editor_pane2,
        status: PaneExitStatus::Exited(0),
    });
    assert!(
        missing_exit
            .replies
            .iter()
            .all(|r| !matches!(r.kind, ReplyKind::Error { .. }))
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "default-shell"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"/bin/sh".to_vec()],
        }
    );

    sim.set_next_temp_file_path(b"/tmp/edit-shell-gone".to_vec());
    let _ = sim.send_key(client, parse_key(b"e"));
    let editor_pane3 = sim
        .engine()
        .state()
        .window_modal_pane(WindowId::new(0))
        .unwrap();
    sim.set_file(b"/tmp/edit-shell-gone".to_vec(), b"/bin/zsh\n".to_vec());
    let _ = sim.submit_input(Input::ClientDisconnected { client });
    let gone_exit = sim.submit_input(Input::PaneExited {
        pane: editor_pane3,
        status: PaneExitStatus::Exited(0),
    });
    assert!(
        gone_exit
            .replies
            .iter()
            .all(|r| !matches!(r.kind, ReplyKind::Error { .. }))
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "default-shell"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"/bin/zsh".to_vec()],
        }
    );
}

#[test]
fn send_keys_into_client_chooser_detaches_rebuilds_and_self_detach_runs_the_rest_of_its_list() {
    let mut sim_key = Sim::try_new(test_limits()).unwrap();
    let _ = sim_key.run_strs(&["new-session", "-d", "-s", "alpha", "cat"]);
    let k0 = connect_client(&mut sim_key, b"/dev/pts/1", Some(SessionId::new(0)));
    let k1 = connect_client(&mut sim_key, b"/dev/pts/2", Some(SessionId::new(0)));
    let _ = run_client_strs(&mut sim_key, k0, &["choose-client"]);
    let before_key = sim_key.client_actions().len();
    let _ = send_keys(&mut sim_key, k0, &[b"j", b"d"]);
    let expected_action = sim_key.client_actions()[before_key..].to_vec();
    assert_eq!(
        expected_action,
        vec![ClientAction::Detached {
            client: k1,
            reason: ClientExitReason::Detached,
            session: Some(b"alpha".to_vec()),
        }]
    );

    let (mut sim, c0) = setup_alpha_session_utc();
    let c1 = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(0)));
    let _ = run_client_strs(&mut sim, c0, &["choose-client"]);

    let _ = run_client_strs(&mut sim, c1, &["send-keys", "-t", "%0", "j"]);
    let before_send = sim.client_actions().len();
    let _ = run_client_strs(&mut sim, c1, &["send-keys", "-t", "%0", "d"]);
    assert_eq!(sim.client_actions()[before_send..], expected_action);
    assert!(sim.engine().state().client(c1).is_none());
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Client)
    );
    let mut tv = TreeViewBuffer::new();
    assert!(
        sim.engine()
            .build_pane_tree_view(PaneId::new(0), sim.now_ms(), 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(tv.rows().len(), 1);

    let before_self = sim.client_actions().len();
    let self_step = sim.run_list_as(
        Some(c0),
        Caller::empty(),
        &[
            b"send-keys",
            b"-t",
            b"%0",
            b"d",
            b";",
            b"set-option",
            b"-g",
            b"@after",
            b"1",
        ],
    );
    assert_eq!(
        &sim.client_actions()[before_self..],
        &[ClientAction::Detached {
            client: c0,
            reason: ClientExitReason::Detached,
            session: Some(b"alpha".to_vec()),
        }]
    );
    assert!(sim.engine().state().client(c0).is_none());
    assert!(
        self_step
            .replies
            .iter()
            .all(|r| matches!(&r.kind, ReplyKind::Ok { lines } if lines.is_empty()))
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@after"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()],
        }
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Client)
    );
    assert!(
        sim.engine()
            .build_pane_tree_view(PaneId::new(0), sim.now_ms(), 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(tv.rows().len(), 0);

    let _ = sim.run_strs(&["send-keys", "-t", "%0", "j"]);
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Client)
    );
}

#[test]
fn client_chooser_z_suspends_drops_from_list_and_ignores_second_z() {
    let (mut sim, c0) = setup_alpha_session_utc();
    let c1 = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(0)));
    let _ = run_client_strs(&mut sim, c0, &["choose-client"]);

    let before = sim.client_actions().len();
    let _ = send_keys(&mut sim, c0, &[b"j", b"z"]);
    assert_eq!(
        &sim.client_actions()[before..],
        &[ClientAction::Suspended { client: c1 }]
    );
    assert!(
        sim.engine()
            .client_details(c1)
            .unwrap()
            .flags
            .contains(ClientFlags::SUSPENDED)
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Client)
    );
    let mut tv = TreeViewBuffer::new();
    assert!(
        sim.engine()
            .build_pane_tree_view(PaneId::new(0), sim.now_ms(), 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(tv.rows().len(), 1);

    let before_dup = sim.client_actions().len();
    let _ = sim.run_strs(&["suspend-client", "-t", "/dev/ttys002"]);
    assert!(sim.client_actions()[before_dup..].is_empty());

    let before_last = sim.client_actions().len();
    let _ = run_client_strs(&mut sim, c0, &["send-keys", "-t", "%0", "z"]);
    assert_eq!(
        &sim.client_actions()[before_last..],
        &[ClientAction::Suspended { client: c0 }]
    );
    assert!(
        sim.engine()
            .client_details(c0)
            .unwrap()
            .flags
            .contains(ClientFlags::SUSPENDED)
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Client)
    );
    assert!(
        sim.engine()
            .build_pane_tree_view(PaneId::new(0), sim.now_ms(), 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(tv.rows().len(), 0);
    assert_eq!(tv.total_lines(), 0);
    assert_eq!(tv.current(), None);
    assert!(!tv.preview_visible());

    let before_again = sim.client_actions().len();
    let _ = sim.run_strs(&["suspend-client", "-t", "/dev/ttys001"]);
    assert!(sim.client_actions()[before_again..].is_empty());

    let _ = run_client_strs(&mut sim, c0, &["send-keys", "-t", "%0", "q"]);
    assert_eq!(sim.engine().pane_top_mode(PaneId::new(0)), None);
}

#[test]
fn chooser_kill_on_exit_destroying_session_ends_control_client_with_exit_line() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "alpha", "cat"]);
    let term = connect_client(&mut sim, b"/dev/pts/1", Some(SessionId::new(0)));
    let ctrl_step = sim.submit_input(Input::ClientConnected {
        name: b"ctrl0",
        tty: b"",
        kind: ClientKind::Control,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let ReplyKind::ClientConnected { client: ctrl } = ctrl_step.replies[0].kind else {
        panic!("expected control client connected");
    };

    let _ = run_client_strs(&mut sim, term, &["choose-tree", "-k"]);
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Tree)
    );
    let before_bytes = sim.client_bytes(ctrl).len();
    let before_actions = sim.client_actions().len();
    let _ = sim.send_key(term, parse_key(b"q"));

    let ctrl_lines: Vec<&[u8]> = sim.client_bytes(ctrl)[before_bytes..]
        .iter()
        .filter(|m| m.kind == ClientBytesKind::Control)
        .map(|m| m.data.as_slice())
        .collect();
    assert_eq!(
        ctrl_lines,
        vec![b"%pane-mode-changed %0".as_slice(), b"%exit".as_slice()]
    );
    let ctrl_actions: Vec<&ClientAction> = sim.client_actions()[before_actions..]
        .iter()
        .filter(|a| matches!(a, ClientAction::Ended { client, .. } if *client == ctrl))
        .collect();
    assert_eq!(
        ctrl_actions,
        vec![&ClientAction::Ended {
            client: ctrl,
            reason: ClientExitReason::Exited,
            message: Some(b"exited".to_vec()),
        }]
    );
    assert!(sim.engine().state().client(ctrl).is_none());
    assert!(sim.engine().client_details(ctrl).is_none());
}

fn setup_two_session_mode_exit_engine() -> (
    multiplexer_engine::Engine,
    ClientId,
    ClientId,
    ClientId,
    u64,
) {
    let mut engine = multiplexer_engine::Engine::try_new(test_limits()).unwrap();
    let mut out = multiplexer_engine::Output::new();
    let mut now = 1_000u64;

    for (pid, args) in (100u32..).zip([
        &[b"new-session".as_slice(), b"-d", b"-s", b"alpha", b"cat"][..],
        &[b"new-session".as_slice(), b"-d", b"-s", b"beta", b"cat"][..],
    ]) {
        out.clear();
        engine.submit(
            now,
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: args,
            },
            &mut out,
        );
        let start_req = out
            .requests()
            .iter()
            .find_map(|r| matches!(r.kind, RequestKind::StartPane { .. }).then_some(r.id))
            .unwrap();
        now += 10;
        out.clear();
        engine.submit(
            now,
            Input::Completion {
                request: start_req,
                outcome: multiplexer_engine::CompletionOutcome::Started { pid },
            },
            &mut out,
        );
        now += 10;
    }

    let connect = |engine: &mut multiplexer_engine::Engine,
                   now: &mut u64,
                   name: &[u8],
                   tty: &[u8],
                   kind: ClientKind,
                   session: SessionId| {
        let mut out = multiplexer_engine::Output::new();
        engine.submit(
            *now,
            Input::ClientConnected {
                name,
                tty,
                kind,
                session: Some(session),
                width: 80,
                height: 24,
                features: TerminalFeatures::UTF8,
                peer: ClientPeer::ServerOwner,
            },
            &mut out,
        );
        *now += 10;
        out.replies()
            .iter()
            .find_map(|r| match r.kind {
                ReplyKind::ClientConnected { client } => Some(client),
                _ => None,
            })
            .unwrap()
    };

    let term = connect(
        &mut engine,
        &mut now,
        b"/dev/pts/1",
        b"/dev/pts/1",
        ClientKind::Terminal,
        SessionId::new(0),
    );
    let ctrl = connect(
        &mut engine,
        &mut now,
        b"ctrl0",
        b"",
        ClientKind::Control,
        SessionId::new(0),
    );
    let peer = connect(
        &mut engine,
        &mut now,
        b"peer0",
        b"",
        ClientKind::Control,
        SessionId::new(1),
    );

    out.clear();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"choose-tree", b"-k"],
        },
        &mut out,
    );
    assert_eq!(
        engine.pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Tree)
    );
    (engine, term, ctrl, peer, now + 10)
}

#[test]
fn mode_exit_destroying_session_matches_kill_session_lines_and_requests() {
    let (mut kill_engine, kill_term, kill_ctrl, kill_peer, kill_now) =
        setup_two_session_mode_exit_engine();
    let mut kill_out = multiplexer_engine::Output::new();
    kill_engine.submit(
        kill_now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"kill-session", b"-t", b"alpha"],
        },
        &mut kill_out,
    );
    kill_engine.check_invariants().unwrap();
    let kill_reqs: Vec<RequestKind> = kill_out.requests().iter().map(|r| r.kind.clone()).collect();

    let (mut mode_engine, mode_term, mode_ctrl, mode_peer, mode_now) =
        setup_two_session_mode_exit_engine();
    let mut mode_out = multiplexer_engine::Output::new();
    mode_engine.submit(
        mode_now,
        Input::KeyInput {
            client: mode_term,
            key: parse_key(b"q"),
        },
        &mut mode_out,
    );
    mode_engine.check_invariants().unwrap();
    let mode_reqs: Vec<RequestKind> = mode_out.requests().iter().map(|r| r.kind.clone()).collect();

    assert_eq!(
        (kill_term, kill_ctrl, kill_peer),
        (mode_term, mode_ctrl, mode_peer)
    );
    let expected_destroy_reqs = vec![
        RequestKind::ClientBytes {
            client: kill_peer,
            kind: ClientBytesKind::Control,
            data: b"%sessions-changed".to_vec(),
        },
        RequestKind::ClientBytes {
            client: kill_peer,
            kind: ClientBytesKind::Control,
            data: b"%unlinked-window-close @0".to_vec(),
        },
        RequestKind::ClosePane {
            pane: PaneId::new(0),
        },
        RequestKind::EndClient {
            client: kill_term,
            reason: ClientExitReason::Exited,
            message: Some(b"exited".to_vec()),
        },
        RequestKind::ClientBytes {
            client: kill_peer,
            kind: ClientBytesKind::Control,
            data: b"%client-detached /dev/pts/1".to_vec(),
        },
        RequestKind::ClientBytes {
            client: kill_ctrl,
            kind: ClientBytesKind::Control,
            data: b"%exit".to_vec(),
        },
        RequestKind::EndClient {
            client: kill_ctrl,
            reason: ClientExitReason::Exited,
            message: Some(b"exited".to_vec()),
        },
        RequestKind::ClientBytes {
            client: kill_peer,
            kind: ClientBytesKind::Control,
            data: b"%client-detached ctrl0".to_vec(),
        },
    ];
    assert_eq!(kill_reqs, expected_destroy_reqs);

    let mut expected_mode_reqs = vec![
        RequestKind::ClientBytes {
            client: mode_ctrl,
            kind: ClientBytesKind::Control,
            data: b"%pane-mode-changed %0".to_vec(),
        },
        RequestKind::ClientBytes {
            client: mode_peer,
            kind: ClientBytesKind::Control,
            data: b"%pane-mode-changed %0".to_vec(),
        },
    ];
    expected_mode_reqs.extend(expected_destroy_reqs);
    assert_eq!(mode_reqs, expected_mode_reqs);
}

#[test]
fn mode_exit_destroying_session_counts_every_line_dropped_for_full_control_peer() {
    let (mut engine, term, ctrl, peer, mut now) = setup_two_session_mode_exit_engine();
    let mut out = multiplexer_engine::Output::new();
    engine.submit(
        now,
        Input::Command {
            client: Some(peer),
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
    for idx in 0..1_024u32 {
        now += 1;
        out.clear();
        let name = format!("w{idx}");
        engine.submit(
            now,
            Input::Command {
                client: Some(ctrl),
                caller: Caller::empty(),
                arguments: &[b"rename-window", b"-t", b"beta:0", name.as_bytes()],
            },
            &mut out,
        );
    }
    assert_eq!(out.differences(), &[]);

    now += 1;
    out.clear();
    engine.submit(
        now,
        Input::KeyInput {
            client: term,
            key: parse_key(b"q"),
        },
        &mut out,
    );
    assert_eq!(
        out.differences(),
        &[Difference::new("limit.clients.deferred-notifications"); 5]
    );
    assert!(engine.state().client(peer).is_some());
    engine.check_invariants().unwrap();
}

#[derive(Clone, Copy)]
enum ModeExitPath {
    CopyModeQuit,
    SendKeys,
    DisplayPanesExpiry,
    KeyStep,
}

fn connect_mode_client(
    engine: &mut multiplexer_engine::Engine,
    now: &mut u64,
    name: &[u8],
    tty: &[u8],
    kind: ClientKind,
    session: SessionId,
) -> ClientId {
    let mut out = multiplexer_engine::Output::new();
    engine.submit(
        *now,
        Input::ClientConnected {
            name,
            tty,
            kind,
            session: Some(session),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    *now += 1;
    out.replies()
        .iter()
        .find_map(|r| match r.kind {
            ReplyKind::ClientConnected { client } => Some(client),
            _ => None,
        })
        .unwrap()
}

fn start_named_session(
    engine: &mut multiplexer_engine::Engine,
    now: &mut u64,
    name: &[u8],
    pid: u32,
) {
    let mut out = multiplexer_engine::Output::new();
    engine.submit(
        *now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", name, b"cat"],
        },
        &mut out,
    );
    let start_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::StartPane { .. }).then_some(r.id))
        .unwrap();
    *now += 10;
    out.clear();
    engine.submit(
        *now,
        Input::Completion {
            request: start_req,
            outcome: multiplexer_engine::CompletionOutcome::Started { pid },
        },
        &mut out,
    );
    *now += 10;
}

fn setup_mode_exit_limit_engine(
    beta_controls: usize,
) -> (
    multiplexer_engine::Engine,
    ClientId,
    ClientId,
    Vec<ClientId>,
    u64,
) {
    let mut engine = multiplexer_engine::Engine::try_new(multiplexer_state::Limits {
        sessions: 16,
        windows: 32,
        links: 64,
        panes: 64,
        panes_per_window: 16,
        queue_depth: 128,
    })
    .unwrap();
    let mut now = 1_000u64;
    start_named_session(&mut engine, &mut now, b"alpha", 100);
    start_named_session(&mut engine, &mut now, b"beta", 101);
    let term = connect_mode_client(
        &mut engine,
        &mut now,
        b"/dev/pts/1",
        b"/dev/pts/1",
        ClientKind::Terminal,
        SessionId::new(0),
    );
    let ctrl = connect_mode_client(
        &mut engine,
        &mut now,
        b"ctrl0",
        b"",
        ClientKind::Control,
        SessionId::new(0),
    );
    let mut peers = Vec::with_capacity(beta_controls);
    for idx in 0..beta_controls {
        let name = format!("peer{idx}");
        peers.push(connect_mode_client(
            &mut engine,
            &mut now,
            name.as_bytes(),
            b"",
            ClientKind::Control,
            SessionId::new(1),
        ));
    }
    (engine, term, ctrl, peers, now + 10)
}

fn fill_output_to_ordinary_limit(
    engine: &mut multiplexer_engine::Engine,
    now: &mut u64,
    out: &mut multiplexer_engine::Output,
    total_controls: usize,
) {
    let renames = multiplexer_engine::OUTPUT_REQUESTS_MAX / total_controls;
    assert_eq!(
        renames * total_controls,
        multiplexer_engine::OUTPUT_REQUESTS_MAX
    );
    for idx in 0..renames {
        let name = format!("w{idx}");
        engine.submit(
            *now,
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: &[b"rename-window", b"-t", b"beta:0", name.as_bytes()],
            },
            out,
        );
        *now += 1;
    }
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX
    );
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
}

fn submit_mode_exit(
    engine: &mut multiplexer_engine::Engine,
    path: ModeExitPath,
    term: ClientId,
    now: u64,
    deadline_ms: u64,
    out: &mut multiplexer_engine::Output,
) {
    match path {
        ModeExitPath::CopyModeQuit => {
            engine.submit(
                now,
                Input::Command {
                    client: Some(term),
                    caller: Caller::empty(),
                    arguments: &[b"copy-mode", b"-q", b"-t", b"%0"],
                },
                out,
            );
        }
        ModeExitPath::SendKeys => {
            engine.submit(
                now,
                Input::Command {
                    client: Some(term),
                    caller: Caller::empty(),
                    arguments: &[b"send-keys", b"-t", b"%0", b"q"],
                },
                out,
            );
        }
        ModeExitPath::DisplayPanesExpiry => {
            engine.submit(deadline_ms.max(now), Input::Deadline, out);
        }
        ModeExitPath::KeyStep => {
            engine.submit(
                now,
                Input::KeyInput {
                    client: term,
                    key: parse_key(b"q"),
                },
                out,
            );
        }
    }
}

fn enter_and_exit_mode_at_output_limit(path: ModeExitPath) {
    let beta_controls = 63usize;
    let (mut engine, term, ctrl, _peers, mut now) = setup_mode_exit_limit_engine(beta_controls);
    let mut setup_out = multiplexer_engine::Output::new();
    let enter_args: &[&[u8]] = match path {
        ModeExitPath::DisplayPanesExpiry => &[b"display-panes", b"-k", b"-d", b"100"],
        ModeExitPath::CopyModeQuit | ModeExitPath::SendKeys | ModeExitPath::KeyStep => {
            &[b"choose-tree", b"-k"]
        }
    };
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: enter_args,
        },
        &mut setup_out,
    );
    let deadline_ms = now + 100;
    now += 1;

    let mut out = multiplexer_engine::Output::new();
    fill_output_to_ordinary_limit(&mut engine, &mut now, &mut out, beta_controls + 1);
    let replies_before = out.replies().len();
    submit_mode_exit(&mut engine, path, term, now, deadline_ms, &mut out);

    assert!(
        !out.replies()[replies_before..]
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
    let tail: Vec<&RequestKind> = out.requests()[multiplexer_engine::OUTPUT_REQUESTS_MAX..]
        .iter()
        .map(|r| &r.kind)
        .collect();
    assert_eq!(
        tail,
        vec![
            &RequestKind::EndClient {
                client: term,
                reason: ClientExitReason::Exited,
                message: Some(b"exited".to_vec()),
            },
            &RequestKind::ClientBytes {
                client: ctrl,
                kind: ClientBytesKind::Control,
                data: b"%exit".to_vec(),
            },
            &RequestKind::EndClient {
                client: ctrl,
                reason: ClientExitReason::Exited,
                message: Some(b"exited".to_vec()),
            },
        ]
    );
    assert_eq!(out.dropped_requests(), 317);
    assert_eq!(out.differences(), &[Difference::new("limit.engine.output")]);
    assert!(engine.state().client(ctrl).is_none());
    assert!(engine.state().client(term).is_none());
    engine.check_invariants().unwrap();
}

#[test]
fn mode_exit_paths_past_output_limit_deliver_exit_and_end_client() {
    for path in [
        ModeExitPath::CopyModeQuit,
        ModeExitPath::SendKeys,
        ModeExitPath::DisplayPanesExpiry,
        ModeExitPath::KeyStep,
    ] {
        enter_and_exit_mode_at_output_limit(path);
    }
}

fn create_grouped_session_with_control(
    engine: &mut multiplexer_engine::Engine,
    now: &mut u64,
    idx: u32,
) -> ClientId {
    let sname = format!("g{idx}");
    let mut setup_out = multiplexer_engine::Output::new();
    engine.submit(
        *now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[
                b"new-session",
                b"-d",
                b"-t",
                b"alpha",
                b"-s",
                sname.as_bytes(),
            ],
        },
        &mut setup_out,
    );
    loop {
        let next_req = setup_out.requests().iter().find_map(|r| match r.kind {
            RequestKind::CheckExecutable { .. } => Some((r.id, true)),
            RequestKind::StartPane { .. } => Some((r.id, false)),
            _ => None,
        });
        let Some((req_id, is_check)) = next_req else {
            break;
        };
        *now += 1;
        setup_out.clear();
        let outcome = if is_check {
            multiplexer_engine::CompletionOutcome::ExecutableChecked {
                executable: multiplexer_engine::ExecutableCheck::Executable,
            }
        } else {
            multiplexer_engine::CompletionOutcome::Started { pid: 200 + idx }
        };
        engine.submit(
            *now,
            Input::Completion {
                request: req_id,
                outcome,
            },
            &mut setup_out,
        );
    }
    assert!(
        !setup_out
            .replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
    *now += 1;
    let sid = engine
        .state()
        .session_by_name(sname.as_bytes())
        .expect("grouped session created");
    let cname = format!("gctrl{idx}");
    connect_mode_client(engine, now, cname.as_bytes(), b"", ClientKind::Control, sid)
}

fn assert_control_exit_before_end(
    out: &multiplexer_engine::Output,
    engine: &multiplexer_engine::Engine,
    controls: &[ClientId],
) {
    for &cid in controls {
        let exit_pos = out
            .requests()
            .iter()
            .position(|r| {
                r.kind
                    == RequestKind::ClientBytes {
                        client: cid,
                        kind: ClientBytesKind::Control,
                        data: b"%exit".to_vec(),
                    }
            })
            .unwrap();
        let end_pos = out
            .requests()
            .iter()
            .position(|r| {
                r.kind
                    == RequestKind::EndClient {
                        client: cid,
                        reason: ClientExitReason::Exited,
                        message: Some(b"exited".to_vec()),
                    }
            })
            .unwrap();
        assert!(exit_pos < end_pos);
        assert!(engine.state().client(cid).is_none());
    }
}

fn assert_peer_session_destroy_counts(
    out: &multiplexer_engine::Output,
    peers: &[ClientId],
    expected_sessions_changed: usize,
    expected_detached: usize,
) {
    for &peer in peers {
        let sessions_changed = out
            .requests()
            .iter()
            .filter(|r| {
                r.kind
                    == RequestKind::ClientBytes {
                        client: peer,
                        kind: ClientBytesKind::Control,
                        data: b"%sessions-changed".to_vec(),
                    }
            })
            .count();
        assert_eq!(sessions_changed, expected_sessions_changed);
        let detached = out
            .requests()
            .iter()
            .filter(|r| {
                matches!(
                    &r.kind,
                    RequestKind::ClientBytes {
                        client,
                        kind: ClientBytesKind::Control,
                        data,
                    } if *client == peer && data.starts_with(b"%client-detached ")
                )
            })
            .count();
        assert_eq!(detached, expected_detached);
    }
}

#[test]
fn mode_exit_destroying_session_past_1024_lines_delivers_all_lines_and_exits() {
    let (mut engine, term, first_ctrl, peers, mut now) = setup_mode_exit_limit_engine(100);
    let mut group_controls = vec![first_ctrl];
    for idx in 1..12u32 {
        group_controls.push(create_grouped_session_with_control(
            &mut engine,
            &mut now,
            idx,
        ));
    }
    let mut setup_out = multiplexer_engine::Output::new();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"choose-tree", b"-k"],
        },
        &mut setup_out,
    );
    now += 1;

    let mut out = multiplexer_engine::Output::new();
    engine.submit(
        now,
        Input::KeyInput {
            client: term,
            key: parse_key(b"q"),
        },
        &mut out,
    );

    assert!(
        !out.replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
    assert_eq!(out.differences(), &[]);
    assert_eq!(out.dropped_requests(), 0);
    assert_eq!(out.requests().len(), 3_970);
    assert!(out.requests().iter().any(|r| r.kind
        == RequestKind::ClosePane {
            pane: PaneId::new(0)
        }));
    assert!(out.requests().iter().any(|r| {
        r.kind
            == RequestKind::EndClient {
                client: term,
                reason: ClientExitReason::Exited,
                message: Some(b"exited".to_vec()),
            }
    }));
    assert_control_exit_before_end(&out, &engine, &group_controls);
    assert_peer_session_destroy_counts(&out, &peers, 12, 13);
    engine.check_invariants().unwrap();
}

fn send_mouse_ev(
    sim: &mut Sim,
    client: ClientId,
    x: u32,
    y: u32,
    kind: MouseEventKind,
) -> multiplexer_sim::StepOutcome {
    sim.send_mouse(
        client,
        RawMouseEvent {
            x,
            y,
            kind,
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    )
}

fn click_button1(sim: &mut Sim, client: ClientId, x: u32, y: u32) -> multiplexer_sim::StepOutcome {
    sim.advance_ms(500);
    let down = send_mouse_ev(
        sim,
        client,
        x,
        y,
        MouseEventKind::Down(MouseButton::Button1),
    );
    let _ = send_mouse_ev(
        sim,
        client,
        x,
        y,
        MouseEventKind::Up(Some(MouseButton::Button1)),
    );
    down
}

fn show_global_option(sim: &mut Sim, name: &str) -> Vec<Vec<u8>> {
    match sim.run_strs(&["show-options", "-gv", name]).reply.kind {
        ReplyKind::Ok { lines } => lines,
        _ => Vec::new(),
    }
}

#[test]
fn chooser_preview_mouse_past_end_reports_fix_only_when_scrolled() {
    let (mut sim, client) = setup_alpha_session();
    for name in ["w1", "w2", "w3", "w4"] {
        let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", name, "cat", "-"]);
    }
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);

    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-w", "set-option -g @picked '%%'"],
    );
    let _ = send_keys(&mut sim, client, &[b"Up"]);
    let un_scrolled = click_button1(&mut sim, client, 74, 16);
    assert_eq!(un_scrolled.differences, vec![]);
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"=alpha:2.".to_vec()]
    );

    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-w", "set-option -g @picked '%%'"],
    );
    let _ = send_keys(&mut sim, client, &[b"Up", b">"]);
    let scrolled = click_button1(&mut sim, client, 74, 16);
    assert_eq!(
        scrolled.differences,
        vec![Difference::new("modes.tree-preview-mouse-past-end")]
    );
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"=alpha:3.".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_preview_mouse_stale_slots_reports_fix_only_when_differing() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", "w1", "cat", "-"]);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "alpha:0", "cat", "-"]);
    let _ = sim.run_strs(&["select-pane", "-t", "alpha:0.0"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let pane = PaneId::new(0);

    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-w", "-Z", "set-option -g @picked '%%'"],
    );
    let _ = send_keys(&mut sim, client, &[b"Up", b"i"]);
    let info_click = click_button1(&mut sim, client, 20, 16);
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));
    assert_eq!(
        info_click.differences,
        vec![Difference::new("modes.tree-preview-mouse-stale-slots")]
    );
    assert!(show_global_option(&mut sim, "@picked").is_empty());

    let _ = send_keys(&mut sim, client, &[b"Down", b"Right", b"Down"]);
    let pane_click = click_button1(&mut sim, client, 20, 16);
    assert_eq!(
        pane_click.differences,
        vec![Difference::new("modes.tree-preview-mouse-stale-slots")]
    );

    let _ = send_keys(&mut sim, client, &[b"Up", b"Up", b"i"]);
    let _ = sim.submit_input(Input::ClientResized {
        client,
        width: 4,
        height: 24,
    });
    let narrow_click = click_button1(&mut sim, client, 2, 16);
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));
    assert_eq!(
        narrow_click.differences,
        vec![Difference::new("modes.tree-preview-mouse-stale-slots")]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_preview_mouse_hidden_pane_reports_fix_only_when_shifted() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["split-window", "-h", "-t", "alpha:0", "cat", "-"]);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "alpha:0", "cat", "-"]);
    let _ = sim.run_strs(&["select-layout", "-t", "alpha:0", "tiled"]);
    let _ = sim.run_strs(&["select-pane", "-t", "alpha:0.0"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-w",
            "-h",
            "-Z",
            "set-option -g @picked '%%'",
        ],
    );
    let shifted = click_button1(&mut sim, client, 55, 16);
    assert_eq!(
        shifted.differences,
        vec![Difference::new("modes.tree-preview-mouse-hidden-pane")]
    );
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"=alpha:0.%2".to_vec()]
    );

    let _ = sim.run_strs(&["select-pane", "-t", "alpha:0.2"]);
    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-w",
            "-h",
            "-Z",
            "set-option -g @picked '%%'",
        ],
    );
    let unshifted = click_button1(&mut sim, client, 10, 16);
    assert_eq!(unshifted.differences, vec![]);
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"=alpha:0.%0".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_hide_this_pane_active_aligns_draw_and_click() {
    let (mut sim, client) = setup_alpha_session();
    for _ in 0..4 {
        let _ = sim.run_strs(&["split-window", "-h", "-t", "alpha:0", "cat", "-"]);
        let _ = sim.run_strs(&["select-layout", "-t", "alpha:0", "tiled"]);
    }
    let _ = sim.run_strs(&["select-pane", "-t", "alpha:0.0"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let pane = PaneId::new(0);

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-w",
            "-h",
            "-Z",
            "set-option -g @picked '%%'",
        ],
    );
    let mut view = TreeViewBuffer::new();
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert!(view.preview_scroll_left());
    assert!(!view.preview_scroll_right());
    let slot_ids: Vec<Option<PaneId>> = view.preview_slots().iter().map(|s| s.pane).collect();
    assert_eq!(
        slot_ids,
        vec![
            Some(PaneId::new(2)),
            Some(PaneId::new(3)),
            Some(PaneId::new(4))
        ]
    );

    let _ = click_button1(&mut sim, client, 2, 16);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert!(!view.preview_scroll_left());
    assert!(view.preview_scroll_right());
    let scrolled_ids: Vec<Option<PaneId>> = view.preview_slots().iter().map(|s| s.pane).collect();
    assert_eq!(
        scrolled_ids,
        vec![
            Some(PaneId::new(1)),
            Some(PaneId::new(2)),
            Some(PaneId::new(3))
        ]
    );

    let _ = send_keys(&mut sim, client, &[b"q"]);
    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-w",
            "-h",
            "-Z",
            "set-option -g @picked '%%'",
        ],
    );
    let picked = click_button1(&mut sim, client, 10, 16);
    assert_eq!(
        picked.differences,
        vec![Difference::new("modes.tree-preview-mouse-hidden-pane")]
    );
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"=alpha:0.%2".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_menu_stays_open_and_ignores_replacement_chooser() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", "w1", "cat", "-"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let pane = PaneId::new(0);

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        10,
        1,
        MouseEventKind::Down(MouseButton::Button3),
    );
    let win = WindowId::new(0);
    assert!(sim.engine().window_menu_snapshot(win).is_some());

    let _ = sim.run_strs(&["send-keys", "-t", "%0", "q"]);
    assert_eq!(sim.engine().pane_top_mode(pane), None);
    assert!(sim.engine().window_menu_snapshot(win).is_some());

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));
    let _ = send_keys(&mut sim, client, &[b"t"]);
    assert!(sim.engine().window_menu_snapshot(win).is_none());
    let snap = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap();
    assert_eq!(snap.tagged_count, 0);
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_menu_key_routes_through_prompt_help_and_normal_path() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", "w1", "cat", "-"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let pane = PaneId::new(0);

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        10,
        1,
        MouseEventKind::Down(MouseButton::Button3),
    );
    let _ = sim.run_strs(&["send-keys", "-t", "%0", "f"]);
    let _ = send_keys(&mut sim, client, &[b"t"]);
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_none()
    );
    let mut prompt_buf = multiplexer_engine::PromptViewBuffer::new();
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut prompt_buf)
            .unwrap()
    );
    assert_eq!(prompt_buf.text(), b"t");
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(pane, 80, 23)
            .unwrap()
            .tagged_count,
        0
    );

    let _ = send_keys(&mut sim, client, &[b"C-c"]);
    sim.advance_ms(500);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        10,
        1,
        MouseEventKind::Down(MouseButton::Button3),
    );
    let _ = sim.run_strs(&["send-keys", "-t", "%0", "F1"]);
    let _ = send_keys(&mut sim, client, &[b"t"]);
    let mut help_view = TreeViewBuffer::new();
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut help_view)
        .unwrap();
    assert!(!help_view.help_visible());
    let after_help = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap();
    assert_eq!(after_help.tagged_count, 0);

    sim.advance_ms(500);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        10,
        1,
        MouseEventKind::Down(MouseButton::Button3),
    );
    let _ = send_keys(&mut sim, client, &[b"t"]);
    let after_tag = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap();
    assert_eq!(after_tag.tagged_count, 1);
    assert_eq!(after_tag.current, Some(1));
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_row_under_list_scrolls_only_for_bound_rebuilding_choosers() {
    let (mut sim, client) = setup_alpha_session();
    for idx in 1..20u32 {
        let name = format!("w{idx}");
        let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", &name, "cat", "-"]);
    }
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let pane = PaneId::new(0);
    let mut view = TreeViewBuffer::new();

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = click_button1(&mut sim, client, 5, 14);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.offset(), 1);
    assert_eq!(view.current(), Some(14));
    let _ = click_button1(&mut sim, client, 5, 2);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.offset(), 1);
    assert_eq!(view.current(), Some(3));
    let _ = send_keys(&mut sim, client, &[b"q"]);

    let _ = run_client_strs(&mut sim, client, &["customize-mode"]);
    let _ = click_button1(&mut sim, client, 5, 11);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.offset(), 0);
    assert_eq!(view.current(), Some(11));
    let _ = click_button1(&mut sim, client, 5, 2);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.offset(), 0);
    assert_eq!(view.current(), Some(2));
    let _ = send_keys(&mut sim, client, &[b"q"]);

    let _ = sim.run_strs(&["unbind-key", "-n", "MouseDown1Pane"]);
    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = click_button1(&mut sim, client, 5, 14);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.offset(), 0);
    assert_eq!(view.current(), Some(14));
    let _ = click_button1(&mut sim, client, 5, 2);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.offset(), 0);
    assert_eq!(view.current(), Some(2));
    sim.engine().check_invariants().unwrap();
}

#[test]
fn display_menu_release_chooses_highlighted_row_not_release_coords() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "status", "off"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "display-menu",
            "-M",
            "-x",
            "5",
            "-y",
            "5",
            "First",
            "a",
            "set-option -g @pick first",
            "Second",
            "b",
            "set-option -g @pick second",
        ],
    );
    let win = WindowId::new(0);
    assert_eq!(sim.engine().window_menu_snapshot(win).unwrap().choice, None);
    let mut client_buf = ClientViewBuffer::new();
    sim.build_client_view(client, &mut client_buf).unwrap();
    let menu = client_buf.menu().unwrap();
    let x = menu.x + 2;
    let first_row_y = menu.y + 1;
    let second_row_y = menu.y + 2;
    let _ = send_mouse_ev(
        &mut sim,
        client,
        x,
        first_row_y,
        MouseEventKind::Drag(MouseButton::Button1),
    );
    assert_eq!(
        sim.engine().window_menu_snapshot(win).unwrap().choice,
        Some(0)
    );
    let _ = send_mouse_ev(
        &mut sim,
        client,
        x,
        second_row_y,
        MouseEventKind::Up(Some(MouseButton::Button1)),
    );
    assert!(sim.engine().window_menu_snapshot(win).is_none());
    assert_eq!(
        show_global_option(&mut sim, "@pick"),
        vec![b"first".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn window_menu_shared_across_two_clients_and_driven_by_second() {
    let (mut sim, c1) = setup_alpha_session();
    let c2 = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(0)));
    let _ = sim.run_strs(&["set-option", "-g", "status", "off"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["set-option", "-g", "focus-events", "on"]);
    let _ = sim.submit_input(Input::PaneFact {
        pane: PaneId::new(0),
        fact: multiplexer_engine::PaneFact::TerminalModes(PaneTerminalModes {
            focus_events: true,
            ..PaneTerminalModes::default()
        }),
    });
    let _ = sim.send_client_focus(c1, true);
    let _ = sim.send_client_focus(c2, true);
    let writes_before = sim.pane_writes().len();

    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-T",
            "Actions",
            "-x",
            "5",
            "-y",
            "5",
            "First",
            "a",
            "set-option -g -F @pick '##{client_name}:##{window_id}:##{pane_id}'",
            "Second",
            "b",
            "set-option -g @pick second",
        ],
    );
    assert_eq!(
        sim.pane_writes()[writes_before..],
        [PaneWrite {
            pane: PaneId::new(0),
            data: b"\x1b[O".to_vec(),
        }]
    );

    let win = WindowId::new(0);
    let mut v1 = ClientViewBuffer::new();
    let mut v2 = ClientViewBuffer::new();
    sim.build_client_view(c1, &mut v1).unwrap();
    sim.build_client_view(c2, &mut v2).unwrap();
    let m1 = v1.menu().unwrap();
    let m2 = v2.menu().unwrap();
    assert_eq!(
        (m1.x, m1.y, m1.width, m1.height),
        (m2.x, m2.y, m2.width, m2.height)
    );
    assert_eq!(m1.selected, Some(0));
    assert_eq!(m2.selected, Some(0));
    assert_eq!(v1.overlays().menu_client, Some(c1));
    assert_eq!(v2.overlays().menu_client, Some(c2));
    assert!(sim.engine().client_details(c1).unwrap().has_menu);
    assert!(sim.engine().client_details(c2).unwrap().has_menu);

    let _ = send_keys(&mut sim, c2, &[b"j"]);
    sim.build_client_view(c1, &mut v1).unwrap();
    sim.build_client_view(c2, &mut v2).unwrap();
    assert_eq!(v1.menu().unwrap().selected, Some(1));
    assert_eq!(v2.menu().unwrap().selected, Some(1));

    let writes_before_close = sim.pane_writes().len();
    let _ = send_keys(&mut sim, c2, &[b"a"]);
    assert_eq!(
        show_global_option(&mut sim, "@pick"),
        vec![b"/dev/ttys002:@0:%0".to_vec()]
    );
    assert!(sim.engine().window_menu_snapshot(win).is_none());
    sim.build_client_view(c1, &mut v1).unwrap();
    sim.build_client_view(c2, &mut v2).unwrap();
    assert!(v1.menu().is_none());
    assert!(v2.menu().is_none());
    assert!(!sim.engine().client_details(c1).unwrap().has_menu);
    assert!(!sim.engine().client_details(c2).unwrap().has_menu);
    assert_eq!(
        sim.pane_writes()[writes_before_close..],
        [PaneWrite {
            pane: PaneId::new(0),
            data: b"\x1b[I".to_vec(),
        }]
    );

    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-M",
            "-x",
            "5",
            "-y",
            "5",
            "One",
            "1",
            "set-option -g @mpick one",
            "Two",
            "2",
            "set-option -g @mpick two",
        ],
    );
    sim.build_client_view(c2, &mut v2).unwrap();
    let menu = v2.menu().unwrap();
    let mx = menu.x + 2;
    let row1_y = menu.y + 2;
    let _ = send_mouse_ev(
        &mut sim,
        c2,
        mx,
        row1_y,
        MouseEventKind::Drag(MouseButton::Button1),
    );
    assert_eq!(
        sim.engine().window_menu_snapshot(win).unwrap().choice,
        Some(1)
    );
    let _ = send_mouse_ev(
        &mut sim,
        c2,
        mx,
        row1_y,
        MouseEventKind::Up(Some(MouseButton::Button1)),
    );
    assert!(sim.engine().window_menu_snapshot(win).is_none());
    assert_eq!(
        show_global_option(&mut sim, "@mpick"),
        vec![b"two".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn window_menu_follows_window_not_client_and_target_window_receives_menu() {
    let (mut sim, c1) = setup_alpha_session_utc();
    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", "winB", "cat", "-"]);
    let _ = sim.run_strs(&["new-session", "-d", "-t", "alpha", "-s", "beta"]);
    let _ = sim.run_strs(&["select-window", "-t", "beta:0"]);
    let c2 = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(1)));
    let win_a = WindowId::new(0);
    let win_b = WindowId::new(1);

    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-T",
            "OnA",
            "Go",
            "g",
            "set-option -g @a yes",
        ],
    );
    let mut v1 = ClientViewBuffer::new();
    let mut v2 = ClientViewBuffer::new();
    sim.build_client_view(c1, &mut v1).unwrap();
    sim.build_client_view(c2, &mut v2).unwrap();
    assert!(v1.menu().is_some());
    assert!(v2.menu().is_some());

    let _ = sim.run_strs(&["select-window", "-t", "alpha:1"]);
    sim.build_client_view(c1, &mut v1).unwrap();
    sim.build_client_view(c2, &mut v2).unwrap();
    assert!(v1.menu().is_none());
    assert!(!sim.engine().client_details(c1).unwrap().has_menu);
    assert!(v2.menu().is_some());
    assert!(sim.engine().client_details(c2).unwrap().has_menu);
    assert_eq!(
        sim.engine().window_menu_snapshot(win_a).unwrap().title,
        b"OnA"
    );

    let _ = run_client_strs(
        &mut sim,
        c2,
        &[
            "display-menu",
            "-t",
            "alpha:1",
            "-T",
            "OnB",
            "Run",
            "r",
            "rename-window renamed-b",
        ],
    );
    sim.build_client_view(c1, &mut v1).unwrap();
    sim.build_client_view(c2, &mut v2).unwrap();
    assert!(v1.menu().is_some());
    assert_eq!(
        sim.engine().window_menu_snapshot(win_b).unwrap().title,
        b"OnB"
    );
    assert_eq!(
        sim.engine().window_menu_snapshot(win_a).unwrap().title,
        b"OnA"
    );

    let _ = send_keys(&mut sim, c1, &[b"r"]);
    assert!(sim.engine().window_menu_snapshot(win_b).is_none());
    assert_eq!(sim.engine().window_name(win_b), Some(&b"renamed-b"[..]));
    assert_eq!(
        sim.engine().window_menu_snapshot(win_a).unwrap().title,
        b"OnA"
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn window_menu_replace_resize_and_destroy() {
    let (mut sim, c1) = setup_alpha_session_utc();
    let _ = sim.run_strs(&["set-option", "-g", "window-size", "manual"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", "win1", "cat", "-"]);
    let win0 = WindowId::new(0);
    let win1 = WindowId::new(1);

    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-T",
            "First",
            "Old",
            "a",
            "set-option -g @ran old",
        ],
    );
    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-T",
            "Second",
            "-x",
            "70",
            "-y",
            "20",
            "New",
            "b",
            "set-option -g @ran new",
        ],
    );
    assert!(show_global_option(&mut sim, "@ran").is_empty());
    let snap = sim.engine().window_menu_snapshot(win0).unwrap();
    assert_eq!(snap.title, b"Second");
    assert_eq!(snap.rows.len(), 1);
    assert_eq!(snap.rows[0].name, b"New");

    let mut view = ClientViewBuffer::new();
    sim.build_client_view(c1, &mut view).unwrap();
    let m = view.menu().unwrap();
    let mw = m.width;
    let mh = m.height;
    assert_eq!((m.x, m.y), (80 - mw, 20 - mh));

    let _ = sim.run_strs(&["resize-window", "-t", "@0", "-x", "20", "-y", "6"]);
    sim.build_client_view(c1, &mut view).unwrap();
    let m_small = view.menu().unwrap();
    assert_eq!((m_small.x, m_small.y), (20 - mw, 6 - mh));

    let _ = sim.run_strs(&["resize-window", "-t", "@0", "-x", "4", "-y", "2"]);
    sim.build_client_view(c1, &mut view).unwrap();
    let m_tiny = view.menu().unwrap();
    assert_eq!((m_tiny.x, m_tiny.y), (0, 0));

    let _ = run_client_strs(
        &mut sim,
        c1,
        &["display-menu", "-t", "@1", "-T", "Temp", "X", "x", ""],
    );
    assert!(sim.engine().window_menu_snapshot(win1).is_some());
    let _ = sim.run_strs(&["kill-window", "-t", "@1"]);
    assert!(sim.engine().window_menu_snapshot(win1).is_none());
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_button3_menu_two_clients_dispatches_to_opener_and_survives_disconnect() {
    let (mut sim, c1) = setup_alpha_session_utc();
    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", "w1", "cat", "-"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let c2 = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(0)));
    let win0 = WindowId::new(0);
    let pane = PaneId::new(0);
    let _ = run_client_strs(&mut sim, c1, &["choose-tree", "-w"]);

    sim.advance_ms(1_000);
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        10,
        1,
        MouseEventKind::Down(MouseButton::Button3),
    );
    let mut v1 = ClientViewBuffer::new();
    let mut v2 = ClientViewBuffer::new();
    sim.build_client_view(c1, &mut v1).unwrap();
    sim.build_client_view(c2, &mut v2).unwrap();
    assert!(v1.menu().is_some());
    assert!(v2.menu().is_some());

    let _ = send_keys(&mut sim, c2, &[b"t"]);
    assert!(sim.engine().window_menu_snapshot(win0).is_none());
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(pane, 80, 23)
            .unwrap()
            .tagged_count,
        1
    );

    sim.advance_ms(1_000);
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        10,
        1,
        MouseEventKind::Down(MouseButton::Button3),
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_some());
    let _ = sim.submit_input(Input::ClientDisconnected { client: c1 });
    sim.build_client_view(c2, &mut v2).unwrap();
    assert!(v2.menu().is_some());

    let _ = send_keys(&mut sim, c2, &[b"t"]);
    assert!(sim.engine().window_menu_snapshot(win0).is_none());
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(pane, 80, 23)
            .unwrap()
            .tagged_count,
        1
    );
    sim.engine().check_invariants().unwrap();
}

fn setup_multi_window_five_pane_pair(last_idx: u32) -> (Sim, ClientId, Vec<PaneId>) {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    for idx in 1..=last_idx {
        let name = format!("w{idx}");
        let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", &name, "cat", "-"]);
    }
    for widx in [1u32, last_idx] {
        let target = format!("alpha:{widx}");
        for _ in 0..4 {
            let _ = sim.run_strs(&["split-window", "-h", "-t", &target, "cat", "-"]);
            let _ = sim.run_strs(&["select-layout", "-t", &target, "tiled"]);
        }
        let first = format!("alpha:{widx}.0");
        let _ = sim.run_strs(&["select-pane", "-t", &first]);
    }
    let last_win = sim
        .engine()
        .state()
        .window_link(SessionId::new(0), last_idx)
        .unwrap()
        .window;
    let mut last_panes = Vec::new();
    sim.engine()
        .state()
        .collect_window_panes(last_win, &mut last_panes);
    (sim, client, last_panes)
}

#[test]
fn chooser_preview_mouse_pane_row_reports_stale_slots_and_keeps_offset() {
    let (mut sim, client, last_panes) = setup_multi_window_five_pane_pair(11);
    let pane = PaneId::new(0);
    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = send_keys(&mut sim, client, &[b"Down", b"Right", b"Down"]);
    for _ in 0..2 {
        let press = click_button1(&mut sim, client, 76, 16);
        assert_eq!(
            press.differences,
            vec![Difference::new("modes.tree-preview-mouse-stale-slots")]
        );
        assert_eq!(sim.engine().pane_top_mode(pane), Some(PaneModeKind::Tree));
    }
    sim.advance_ms(500);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        20,
        17,
        MouseEventKind::Down(MouseButton::Button3),
    );
    let _ = send_keys(&mut sim, client, &[b"<"]);
    let mut view = TreeViewBuffer::new();
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert!(!view.preview_scroll_left());
    assert!(view.preview_scroll_right());
    let slot_ids: Vec<Option<PaneId>> = view.preview_slots().iter().map(|s| s.pane).collect();
    assert_eq!(
        slot_ids,
        vec![
            Some(last_panes[0]),
            Some(last_panes[1]),
            Some(last_panes[2])
        ]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_preview_mouse_filtered_pane_falls_back_to_window_without_fix() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["split-window", "-h", "-t", "alpha:0", "cat", "-"]);
    let _ = sim.run_strs(&["select-pane", "-t", "alpha:0.0"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-w",
            "-Z",
            "-f",
            "#{==:#{pane_index},0}",
            "set-option -g @picked '%%'",
        ],
    );
    let plain = click_button1(&mut sim, client, 55, 16);
    assert_eq!(plain.differences, vec![]);
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"=alpha:0.".to_vec()]
    );

    let _ = sim.run_strs(&["split-window", "-h", "-t", "alpha:0", "cat", "-"]);
    let _ = sim.run_strs(&["select-layout", "-t", "alpha:0", "tiled"]);
    let _ = sim.run_strs(&["select-pane", "-t", "alpha:0.0"]);
    let _ = sim.run_strs(&["set-option", "-gu", "@picked"]);
    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-w",
            "-h",
            "-Z",
            "-f",
            "#{==:#{pane_index},0}",
            "set-option -g @picked '%%'",
        ],
    );
    let hidden = click_button1(&mut sim, client, 55, 16);
    assert_eq!(hidden.differences, vec![]);
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"=alpha:0.".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_bound_mouse_press_rebuilds_rows_for_updating_choosers() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "zero"]);
    let pane = PaneId::new(0);
    let mut view = TreeViewBuffer::new();

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = sim.run_strs(&[
        "new-window",
        "-d",
        "-t",
        "alpha",
        "-n",
        "w_added",
        "cat",
        "-",
    ]);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.total_lines(), 4);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "cat", "-"]);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.total_lines(), 4);
    let _ = click_button1(&mut sim, client, 5, 1);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.total_lines(), 7);
    let _ = send_keys(&mut sim, client, &[b"q"]);

    let _ = run_client_strs(&mut sim, client, &["choose-buffer"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b_added", "one"]);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.total_lines(), 1);
    let _ = click_button1(&mut sim, client, 5, 0);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.total_lines(), 2);
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_unbound_row_under_list_with_key_format_keeps_offset() {
    let (mut sim, client) = setup_alpha_session();
    for idx in 1..20u32 {
        let name = format!("w{idx}");
        let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", &name, "cat", "-"]);
    }
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["unbind-key", "-n", "MouseDown1Pane"]);
    let pane = PaneId::new(0);
    let mut view = TreeViewBuffer::new();

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w", "-K", "#{line}"]);
    let _ = click_button1(&mut sim, client, 5, 14);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.offset(), 0);
    assert_eq!(view.current(), Some(14));
    let _ = click_button1(&mut sim, client, 5, 2);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.offset(), 0);
    assert_eq!(view.current(), Some(2));
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_prompt_open_passes_non_prompt_mouse_events_through() {
    let (mut sim, client) = setup_alpha_session_utc();
    for name in ["w1", "w2"] {
        let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", name, "cat", "-"]);
    }
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let pane = PaneId::new(0);
    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-w", "set-option -g @picked '%%'"],
    );
    let _ = send_keys(&mut sim, client, &[b"f", b"a", b"b", b"c"]);
    let mut pbuf = multiplexer_engine::PromptViewBuffer::new();

    let _ = click_button1(&mut sim, client, 10, 22);
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );
    assert_eq!(pbuf.cursor(), 1);

    let _ = send_mouse_ev(
        &mut sim,
        client,
        11,
        22,
        MouseEventKind::Drag(MouseButton::Button1),
    );
    let _ = send_mouse_ev(
        &mut sim,
        client,
        11,
        22,
        MouseEventKind::Up(Some(MouseButton::Button1)),
    );
    let _ = send_mouse_ev(&mut sim, client, 5, 2, MouseEventKind::WheelUp);
    let _ = sim
        .engine()
        .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
        .unwrap();
    assert_eq!(pbuf.cursor(), 1);
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(pane, 80, 23)
            .unwrap()
            .current,
        Some(1)
    );

    let _ = click_button1(&mut sim, client, 5, 3);
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(pane, 80, 23)
            .unwrap()
            .current,
        Some(3)
    );
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );

    sim.advance_ms(500);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        10,
        2,
        MouseEventKind::Down(MouseButton::Button3),
    );
    let menu = sim.engine().window_menu_snapshot(WindowId::new(0)).unwrap();
    assert_eq!(menu.title, b"#[align=centre]1");
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );
    let _ = send_keys(&mut sim, client, &[b"Escape"]);

    sim.advance_ms(500);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        5,
        2,
        MouseEventKind::Down(MouseButton::Button1),
    );
    let _ = send_mouse_ev(
        &mut sim,
        client,
        5,
        2,
        MouseEventKind::Up(Some(MouseButton::Button1)),
    );
    sim.advance_ms(50);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        5,
        2,
        MouseEventKind::Down(MouseButton::Button1),
    );
    let _ = send_mouse_ev(
        &mut sim,
        client,
        5,
        2,
        MouseEventKind::Up(Some(MouseButton::Button1)),
    );
    sim.advance_ms(450);
    let _ = sim.submit_input(Input::Deadline);
    assert_eq!(sim.engine().pane_top_mode(pane), None);
    assert!(
        !sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"=alpha:1.".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_outside_menu_keeps_preview_offset_across_rows() {
    let (mut sim, client, last_panes) = setup_multi_window_five_pane_pair(15);
    let pane = PaneId::new(0);
    let mut view = TreeViewBuffer::new();

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = send_keys(&mut sim, client, &[b"Down", b">", b">"]);
    sim.advance_ms(500);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        20,
        16,
        MouseEventKind::Down(MouseButton::Button3),
    );
    let _ = send_keys(&mut sim, client, &[b"<"]);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.current(), Some(16));
    assert_eq!(view.offset(), 3);
    assert!(view.preview_scroll_left());
    assert!(view.preview_scroll_right());
    let left_ids: Vec<Option<PaneId>> = view.preview_slots().iter().map(|s| s.pane).collect();
    assert_eq!(
        left_ids,
        vec![
            Some(last_panes[1]),
            Some(last_panes[2]),
            Some(last_panes[3])
        ]
    );
    let _ = send_keys(&mut sim, client, &[b"q"]);

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = send_keys(&mut sim, client, &[b"Down", b">"]);
    sim.advance_ms(500);
    let _ = send_mouse_ev(
        &mut sim,
        client,
        20,
        16,
        MouseEventKind::Down(MouseButton::Button3),
    );
    let _ = send_keys(&mut sim, client, &[b">"]);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.current(), Some(16));
    assert_eq!(view.offset(), 3);
    assert!(view.preview_scroll_left());
    assert!(!view.preview_scroll_right());
    let right_ids: Vec<Option<PaneId>> = view.preview_slots().iter().map(|s| s.pane).collect();
    assert_eq!(
        right_ids,
        vec![
            Some(last_panes[2]),
            Some(last_panes[3]),
            Some(last_panes[4])
        ]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn window_menu_replace_fires_focus_in_then_focus_out_requests_and_hooks() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "focus-events", "on"]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "pane-focus-in",
        "set-option -g -a @focus_log in,",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "pane-focus-out",
        "set-option -g -a @focus_log out,",
    ]);
    let _ = sim.submit_input(Input::PaneFact {
        pane: PaneId::new(0),
        fact: multiplexer_engine::PaneFact::TerminalModes(PaneTerminalModes {
            focus_events: true,
            ..PaneTerminalModes::default()
        }),
    });
    let _ = sim.send_client_focus(c1, true);
    let _ = sim.run_strs(&["set-option", "-g", "@focus_log", ""]);

    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-T",
            "First",
            "Old",
            "a",
            "set-option -g @ran old",
        ],
    );
    assert_eq!(
        show_global_option(&mut sim, "@focus_log"),
        vec![b"out,".to_vec()]
    );

    let writes_before = sim.pane_writes().len();
    let actions_before = sim.client_actions().len();
    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-T",
            "Second",
            "New",
            "b",
            "set-option -g @ran new",
        ],
    );
    assert_eq!(
        sim.pane_writes()[writes_before..],
        [
            PaneWrite {
                pane: PaneId::new(0),
                data: b"\x1b[I".to_vec(),
            },
            PaneWrite {
                pane: PaneId::new(0),
                data: b"\x1b[O".to_vec(),
            },
        ]
    );
    assert!(
        sim.client_actions()[actions_before..].contains(&ClientAction::Redraw {
            client: c1,
            scope: RedrawScope::All,
        })
    );
    assert_eq!(
        show_global_option(&mut sim, "@focus_log"),
        vec![b"out,in,out,".to_vec()]
    );
    assert!(show_global_option(&mut sim, "@ran").is_empty());
    assert_eq!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .unwrap()
            .title,
        b"Second"
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn window_menu_missing_window_and_client_answers_match_tmux() {
    let mut empty = Sim::try_new(test_limits()).unwrap();
    let no_client = empty.run_strs(&["display-menu", "A", "a", ""]);
    assert_eq!(
        no_client.reply.kind,
        ReplyKind::Error {
            message: b"no current client".to_vec(),
        }
    );

    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", "w1", "cat", "-"]);
    let bad_client = run_client_strs(
        &mut sim,
        c1,
        &["display-menu", "-c", "/dev/missing", "A", "a", ""],
    );
    assert_eq!(
        bad_client.reply.kind,
        ReplyKind::Error {
            message: b"can't find client: /dev/missing".to_vec(),
        }
    );
    let bad_target = run_client_strs(&mut sim, c1, &["display-menu", "-t", "@99", "A", "a", ""]);
    assert_eq!(
        bad_target.reply.kind,
        ReplyKind::Error {
            message: b"can't find window: @99".to_vec(),
        }
    );

    let mut out = Output::new();
    let now = sim.now_ms();
    let menu_argv: [&[u8]; 8] = [
        b"display-menu",
        b"-t",
        b"@1",
        b"-T",
        b"#{history_all_bytes}",
        b"Item",
        b"a",
        b"",
    ];
    sim.engine_mut().submit(
        now,
        Input::Command {
            client: Some(c1),
            caller: Caller::empty(),
            arguments: &menu_argv,
        },
        &mut out,
    );
    let fact_req = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }))
        .expect("display-menu requests on-demand pane fact")
        .id;
    let _ = sim.run_strs(&["kill-window", "-t", "@1"]);
    out.clear();
    let answers = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(1),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"42"),
    }];
    let resume_now = sim.now_ms();
    sim.engine_mut().submit(
        resume_now,
        Input::Completion {
            request: fact_req,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        &mut out,
    );
    assert_eq!(
        out.replies().last().map(|r| &r.kind),
        Some(&ReplyKind::Ok { lines: Vec::new() })
    );
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_none()
    );
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(1))
            .is_none()
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn window_menu_precedence_readonly_message_and_popup() {
    let (mut sim, c1) = setup_alpha_session();
    let c_ro = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(0)));
    let _ = sim.run_strs(&["set-option", "-g", "status", "off"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["switch-client", "-c", "/dev/ttys002", "-r"]);
    let win0 = WindowId::new(0);
    let open = |sim: &mut Sim| {
        let _ = run_client_strs(
            sim,
            c1,
            &[
                "display-menu",
                "-M",
                "-O",
                "-x",
                "5",
                "-y",
                "5",
                "One",
                "a",
                "set-option -g @pick one",
            ],
        );
    };
    open(&mut sim);
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(c1, &mut view).unwrap();
    let (mx, my) = {
        let m = view.menu().unwrap();
        (m.x + 2, m.y + 1)
    };
    let _ = send_keys(&mut sim, c_ro, &[b"a"]);
    let _ = send_mouse_ev(
        &mut sim,
        c_ro,
        mx,
        my,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_some());
    assert!(show_global_option(&mut sim, "@pick").is_empty());

    let _ = run_client_strs(
        &mut sim,
        c1,
        &["display-message", "-N", "-d", "1000", "hold"],
    );
    let _ = send_keys(&mut sim, c1, &[b"a"]);
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        mx,
        my,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_some());
    assert!(show_global_option(&mut sim, "@pick").is_empty());

    let _ = run_client_strs(&mut sim, c1, &["display-message", "-d", "1000", "clear"]);
    let _ = send_mouse_ev(&mut sim, c1, mx, my, MouseEventKind::Move);
    assert_eq!(
        sim.engine().window_menu_snapshot(win0).unwrap().choice,
        Some(0)
    );
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        mx,
        my,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_none());
    assert_eq!(show_global_option(&mut sim, "@pick"), vec![b"one".to_vec()]);

    let _ = sim.run_strs(&["set-option", "-gu", "@pick"]);
    open(&mut sim);
    let _ = sim.run_list_as(
        Some(c1),
        Caller::empty(),
        &[
            b"display-popup",
            b"-x",
            b"1",
            b"-y",
            b"1",
            b"-w",
            b"10",
            b"-h",
            b"5",
            b"cat",
        ],
    );
    let _ = send_keys(&mut sim, c1, &[b"a"]);
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        mx,
        my,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_some());
    assert!(show_global_option(&mut sim, "@pick").is_empty());
    let _ = sim.run_list(&[b"display-popup", b"-c", b"/dev/ttys001", b"-C"]);
    assert!(sim.engine().window_menu_snapshot(win0).is_some());
    sim.engine().check_invariants().unwrap();
}

#[test]
fn window_menu_precedence_dead_modal_and_capture_all_keys() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "status", "off"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let win0 = WindowId::new(0);
    let open_menu = |sim: &mut Sim| {
        let _ = run_client_strs(
            sim,
            c1,
            &[
                "display-menu",
                "-M",
                "-O",
                "-x",
                "5",
                "-y",
                "5",
                "One",
                "a",
                "set-option -g @pick hit",
            ],
        );
    };

    let _ = sim.run_strs(&["split-window", "-t", "%0", "-k", "cat", "-"]);
    let dead_pane = PaneId::new(1);
    let _ = sim.submit_input(Input::PaneExited {
        pane: dead_pane,
        status: PaneExitStatus::Exited(0),
    });
    open_menu(&mut sim);
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(c1, &mut view).unwrap();
    let (mx, my) = {
        let m = view.menu().unwrap();
        (m.x + 2, m.y + 1)
    };
    let _ = send_mouse_ev(&mut sim, c1, mx, my, MouseEventKind::Move);
    assert_eq!(
        sim.engine().window_menu_snapshot(win0).unwrap().choice,
        Some(0)
    );
    assert!(sim.engine().pane_meta(dead_pane).is_some());
    let _ = send_keys(&mut sim, c1, &[b"a"]);
    assert!(sim.engine().pane_meta(dead_pane).is_none());
    assert!(sim.engine().window_menu_snapshot(win0).is_some());
    assert!(show_global_option(&mut sim, "@pick").is_empty());

    let _ = sim.run_strs(&[
        "new-pane", "-O", "-D", "-t", "%0", "-x", "20", "-y", "6", "-X", "5", "-Y", "2", "cat", "-",
    ]);
    let modal_cancel = PaneId::new(2);
    let _ = send_keys(&mut sim, c1, &[b"Escape"]);
    assert!(sim.engine().pane_meta(modal_cancel).is_none());
    assert!(sim.engine().window_menu_snapshot(win0).is_some());

    let _ = sim.run_strs(&[
        "new-pane", "-O", "-K", "-t", "%0", "-x", "20", "-y", "6", "-X", "5", "-Y", "2", "cat", "-",
    ]);
    let cap_pane = PaneId::new(3);
    let writes_before = sim.pane_writes().len();
    let _ = send_keys(&mut sim, c1, &[b"a"]);
    assert_eq!(
        sim.pane_writes()[writes_before..],
        [PaneWrite {
            pane: cap_pane,
            data: b"a".to_vec(),
        }]
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_some());
    assert!(show_global_option(&mut sim, "@pick").is_empty());

    let _ = send_mouse_ev(
        &mut sim,
        c1,
        mx,
        my,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_none());
    assert_eq!(show_global_option(&mut sim, "@pick"), vec![b"hit".to_vec()]);
    sim.engine().check_invariants().unwrap();
}

#[test]
fn window_menu_mouse_records_last_position() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "status", "off"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "%0", "cat", "-"]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-T",
        "root",
        "MouseDrag1Pane",
        "set-option -g -F @drag '#{pane_id}'",
    ]);
    let win0 = WindowId::new(0);
    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-M",
            "-O",
            "-x",
            "38",
            "-y",
            "5",
            "--",
            "-Sep",
            "",
            "",
            "Pick",
            "p",
            "set-option -g @picked yes",
        ],
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(c1, &mut view).unwrap();
    let (m_x, m_y) = {
        let m = view.menu().unwrap();
        (m.x, m.y)
    };
    let _ = send_mouse_ev(&mut sim, c1, m_x, m_y + 1, MouseEventKind::Move);
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        m_x,
        m_y + 1,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_some());
    let _ = send_mouse_ev(&mut sim, c1, m_x + 5, m_y + 2, MouseEventKind::Move);
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        m_x + 5,
        m_y + 2,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_none());
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"yes".to_vec()]
    );

    let _ = send_mouse_ev(
        &mut sim,
        c1,
        10,
        10,
        MouseEventKind::Drag(MouseButton::Button1),
    );
    assert_eq!(show_global_option(&mut sim, "@drag"), vec![b"%1".to_vec()]);

    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-M",
            "-O",
            "-x",
            "5",
            "-y",
            "8",
            "Popup",
            "p",
            "display-popup -x 5 -y 11 -w 12 -h 6 cat",
        ],
    );
    sim.build_client_view(c1, &mut view).unwrap();
    let (popup_menu_col, popup_menu_row) = {
        let m = view.menu().unwrap();
        (m.x, m.y + 1)
    };
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        popup_menu_col,
        popup_menu_row,
        MouseEventKind::Move,
    );
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        popup_menu_col,
        popup_menu_row,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_none());
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        popup_menu_col,
        popup_menu_row + 1,
        MouseEventKind::Drag(MouseButton::Button1),
    );
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        10,
        8,
        MouseEventKind::Drag(MouseButton::Button1),
    );
    sim.build_client_view(c1, &mut view).unwrap();
    let popup = view.popup().unwrap();
    assert_eq!((popup.x, popup.y), (10, 8 - (popup_menu_row - 5)));
    sim.engine().check_invariants().unwrap();
}

#[test]
fn window_menu_send_keys_k_runs_command_for_receiving_client() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "cat", "-"]);
    let c2 = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(0)));
    let win0 = WindowId::new(0);

    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "display-menu",
            "-T",
            "Who",
            "Check",
            "a",
            "set-option -g -F @who '##{client_name}' ; switch-client -t beta",
        ],
    );
    let _ = run_client_strs(
        &mut sim,
        c1,
        &["send-keys", "-K", "-c", "/dev/ttys002", "a"],
    );
    assert!(sim.engine().window_menu_snapshot(win0).is_none());
    assert_eq!(
        show_global_option(&mut sim, "@who"),
        vec![b"/dev/ttys002".to_vec()]
    );
    assert_eq!(
        sim.engine().client_details(c1).unwrap().session,
        Some(SessionId::new(0))
    );
    assert_eq!(
        sim.engine().client_details(c2).unwrap().session,
        Some(SessionId::new(1))
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_menu_style_formats_resolve_from_window_not_opener() {
    let (mut sim, c1) = setup_alpha_session_utc();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "cat", "-"]);
    let _ = sim.run_strs(&["link-window", "-s", "alpha:0", "-t", "beta:1"]);
    let _ = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(1)));
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&[
        "set-window-option",
        "-t",
        "@0",
        "menu-style",
        "#{?#{==:#{session_name},beta},fg=red,fg=blue}",
    ]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-T",
        "root",
        "MouseDown3Pane",
        "switch-client -c /dev/ttys002 -t beta ; send-keys -M",
    ]);
    let _ = run_client_strs(&mut sim, c1, &["choose-tree", "-w"]);
    sim.advance_ms(1_000);
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        10,
        1,
        MouseEventKind::Down(MouseButton::Button3),
    );

    let mut view = ClientViewBuffer::new();
    sim.build_client_view(c1, &mut view).unwrap();
    let menu = view.menu().unwrap();
    assert_eq!(menu.style.fg, Colour::parse(b"red").unwrap());

    let _ = run_client_strs(
        &mut sim,
        c1,
        &["display-menu", "-t", "alpha:0", "Item", "a", ""],
    );
    sim.build_client_view(c1, &mut view).unwrap();
    let dm = view.menu().unwrap();
    assert_eq!(dm.style.fg, Colour::parse(b"blue").unwrap());
    sim.engine().check_invariants().unwrap();
}

#[test]
fn status_interval_timer_fires_at_exact_time_emits_status_redraw_and_respects_overlays() {
    let (mut sim, client) = setup_alpha_session();
    let armed_at = sim.now_ms();
    let _ = sim.run_strs(&["set-option", "-t", "alpha", "status-interval", "2"]);
    assert_eq!(sim.engine().deadline(), Some(armed_at + 2_000));

    let early_delta = (armed_at + 1_999).saturating_sub(sim.now_ms());
    sim.advance_ms(early_delta);
    let early = sim.submit_input(Input::Deadline);
    assert!(early.client_actions.is_empty());
    assert_eq!(sim.engine().deadline(), Some(armed_at + 2_000));

    let exact_tick = sim.submit_input(Input::Deadline);
    assert_eq!(
        exact_tick.client_actions,
        vec![ClientAction::Redraw {
            client,
            scope: RedrawScope::Status,
        }]
    );
    assert_eq!(sim.engine().deadline(), Some(armed_at + 4_000));

    let _ = run_client_strs(&mut sim, client, &["display-message", "-d", "5000", "hold"]);
    let next_due = armed_at + 4_000;
    sim.advance_ms(next_due.saturating_sub(sim.now_ms()));
    let during_msg = sim.submit_input(Input::Deadline);
    assert!(
        !during_msg
            .client_actions
            .iter()
            .any(|action| matches!(action, ClientAction::Redraw { .. }))
    );

    let _ = sim.submit_input(Input::ClientDisconnected { client });
    assert_eq!(
        sim.engine().deadline(),
        Some(multiplexer_engine::FORMAT_JOB_TIDY_INTERVAL_MS)
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn status_interval_zero_and_status_off_do_not_fire() {
    let (mut sim, _client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-t", "alpha", "status-interval", "0"]);
    assert_eq!(
        sim.engine().deadline(),
        Some(multiplexer_engine::FORMAT_JOB_TIDY_INTERVAL_MS)
    );
    sim.advance_ms(30_000);
    let zero_tick = sim.submit_input(Input::Deadline);
    assert!(zero_tick.client_actions.is_empty());

    let armed_at = sim.now_ms();
    let _ = sim.run_strs(&["set-option", "-t", "alpha", "status-interval", "2"]);
    assert_eq!(sim.engine().deadline(), Some(armed_at + 2_000));

    let _ = sim.run_strs(&["set-option", "-t", "alpha", "status", "off"]);
    assert_eq!(
        sim.engine().deadline(),
        Some(multiplexer_engine::FORMAT_JOB_TIDY_INTERVAL_MS)
    );
    sim.advance_ms(5_000);
    let off_tick = sim.submit_input(Input::Deadline);
    assert!(off_tick.client_actions.is_empty());
    sim.engine().check_invariants().unwrap();
}

#[test]
fn open_chooser_updates_for_other_client_window_and_customize_keeps_rows() {
    let (mut sim, client1) = setup_alpha_session();
    let conn2 = sim.submit_input(Input::ClientConnected {
        name: b"c2",
        tty: b"/dev/pts/1",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let client2 = match conn2.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    let _ = sim.run_strs(&["set-option", "-g", "status-interval", "0"]);
    let pane = PaneId::new(0);
    let mut view = TreeViewBuffer::new();

    let _ = run_client_strs(&mut sim, client1, &["choose-tree", "-w"]);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.total_lines(), 2);

    let _ = run_client_strs(
        &mut sim,
        client2,
        &[
            "new-window",
            "-d",
            "-t",
            "alpha",
            "-n",
            "from_c2",
            "cat",
            "-",
        ],
    );
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.total_lines(), 4);
    let snap = sim
        .engine()
        .pane_tree_snapshot(pane, 80, 24)
        .expect("tree mode active");
    assert!(
        snap.rows
            .iter()
            .any(|row| row.windows(b"from_c2".len()).any(|w| w == b"from_c2"))
    );
    let _ = send_keys(&mut sim, client1, &[b"q"]);

    let _ = run_client_strs(&mut sim, client1, &["customize-mode"]);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    let customize_before = view.total_lines();
    let _ = sim.run_strs(&["set-option", "-g", "@added_custom_opt", "yes"]);
    let _ = run_client_strs(&mut sim, client1, &["refresh-client", "-S"]);
    let _ = sim
        .engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
        .unwrap();
    assert_eq!(view.total_lines(), customize_before);
    sim.engine().check_invariants().unwrap();
}

#[test]
fn resume_restores_the_same_client_after_a_suspend_or_lock() {
    let (mut sim, _) = setup_alpha_session();
    let client = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(0)));
    let _ = sim.run_strs(&["set-window-option", "window-size", "smallest"]);
    let _ = sim.submit_input(Input::ClientResized {
        client,
        width: 52,
        height: 16,
    });
    let width = |sim: &Sim| sim.engine().state().window(WindowId::new(0)).unwrap().width;
    assert_eq!(width(&sim), 52);
    for command in ["suspend-client", "lock-client"] {
        let _ = run_client_strs(&mut sim, client, &[command]);
        assert_eq!(width(&sim), 80);
        assert!(sim.send_key(client, parse_key(b"x")).pane_writes.is_empty());
        let step = sim.submit_input(Input::ClientResumed { client });
        assert_eq!(width(&sim), 52);
        assert!(step.client_actions.contains(&ClientAction::Redraw {
            client,
            scope: RedrawScope::All
        }));
        let repeat = sim.submit_input(Input::ClientResumed { client });
        assert!(repeat.client_actions.is_empty());
        assert_eq!(
            sim.send_key(client, parse_key(b"y")).pane_writes,
            vec![PaneWrite {
                pane: PaneId::new(0),
                data: b"y".to_vec()
            }]
        );
    }
    sim.engine().check_invariants().unwrap();
}

#[test]
fn theme_report_ignored_when_client_unattached_or_suspended() {
    const REPORT_DARK_THEME: u64 = 0x0000_0002_0000_002f;
    const REPORT_LIGHT_THEME: u64 = 0x0000_0002_0000_0030;
    let (mut sim, c1) = setup_alpha_session();
    let c_unattached = connect_client(&mut sim, b"/dev/ttys002", None);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "client-dark-theme",
        "set-option -g @theme_hook dark",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "client-light-theme",
        "set-option -g @theme_hook light",
    ]);
    let _ = sim.set_pane_terminal_modes(
        PaneId::new(0),
        PaneTerminalModes {
            theme_updates: true,
            ..PaneTerminalModes::default()
        },
    );

    for step in [
        sim.send_key(c_unattached, KeyCode::from_raw(REPORT_DARK_THEME)),
        sim.send_key(c_unattached, KeyCode::from_raw(REPORT_LIGHT_THEME)),
        sim.send_client_theme(c_unattached, multiplexer_engine::ClientTheme::Dark),
    ] {
        assert_eq!(step.replies.len(), 1);
        assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
        assert!(step.client_actions.is_empty() && step.pane_writes.is_empty());
    }
    assert_eq!(
        sim.engine().client_details(c_unattached).unwrap().theme,
        None
    );
    assert!(show_global_option(&mut sim, "@theme_hook").is_empty());

    assert_eq!(
        sim.run_strs(&["suspend-client", "-t", "/dev/ttys001"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    for step in [
        sim.send_key(c1, KeyCode::from_raw(REPORT_DARK_THEME)),
        sim.send_client_theme(c1, multiplexer_engine::ClientTheme::Light),
    ] {
        assert_eq!(step.replies.len(), 1);
        assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
        assert!(step.client_actions.is_empty() && step.pane_writes.is_empty());
    }
    assert_eq!(sim.engine().client_details(c1).unwrap().theme, None);
    assert!(show_global_option(&mut sim, "@theme_hook").is_empty());

    let _ = sim.submit_input(Input::ClientAttached {
        client: c_unattached,
        session: SessionId::new(0),
    });
    let attached = sim.send_key(c_unattached, KeyCode::from_raw(REPORT_DARK_THEME));
    assert_eq!(
        sim.engine().client_details(c_unattached).unwrap().theme,
        Some(multiplexer_engine::ClientTheme::Dark)
    );
    assert_eq!(
        show_global_option(&mut sim, "@theme_hook"),
        vec![b"dark".to_vec()]
    );
    assert!(attached.client_actions.contains(&ClientAction::Redraw {
        client: c_unattached,
        scope: RedrawScope::All,
    }));
    assert!(
        attached
            .client_actions
            .contains(&ClientAction::QueryTerminalColours {
                client: c_unattached,
            })
    );
    assert_eq!(
        attached.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"\x1b[?997;1n".to_vec(),
        }]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn display_menu_chosen_command_appends_to_client_queue_order() {
    let (mut sim, c1) = setup_alpha_session();
    let open_menu = |sim: &mut Sim| {
        let _ = run_client_strs(
            sim,
            c1,
            &[
                "display-menu",
                "-T",
                "Order",
                "One",
                "a",
                "set-option -gF @order '##{@order}menu,'",
            ],
        );
    };

    let _ = sim.run_strs(&["set-option", "-g", "@order", ""]);
    open_menu(&mut sim);
    let _ = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"send-keys -K -c /dev/ttys001 a ; set-option -gF @order '#{@order}after,'",
    );
    assert_eq!(
        show_global_option(&mut sim, "@order"),
        vec![b"after,menu,".to_vec()]
    );

    sim.hold_jobs(true);
    let _ = sim.run_strs(&["set-option", "-g", "@order", ""]);
    open_menu(&mut sim);
    let _ = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"run-shell 'echo wait' ; set-option -gF @order '#{@order}queued,'",
    );
    let job1 = sim.held_requests()[0].id;
    let _ = sim.run_strs(&["send-keys", "-K", "-c", "/dev/ttys001", "a"]);
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_none()
    );
    assert_eq!(show_global_option(&mut sim, "@order"), vec![b"".to_vec()]);
    let _ = sim.complete_held(
        job1,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        show_global_option(&mut sim, "@order"),
        vec![b"queued,menu,".to_vec()]
    );

    let _ = sim.run_strs(&["set-option", "-g", "@order", ""]);
    open_menu(&mut sim);
    let _ = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"run-shell 'echo wait' ; set-option -gF @order '#{@order}queued,'",
    );
    let job2 = sim.held_requests()[0].id;
    let _ = sim.send_key(c1, parse_key(b"a"));
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_none()
    );
    let _ = sim.complete_held(
        job2,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        show_global_option(&mut sim, "@order"),
        vec![b"queued,menu,".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_prompt_uses_saved_open_time_prompt_top() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "beta", "cat", "-"]);
    let _ = sim.run_strs(&["link-window", "-s", "alpha:0", "-t", "beta:1"]);
    let _ = sim.run_strs(&["select-window", "-t", "beta:1"]);
    let _ = sim.run_strs(&["set-option", "-t", "beta", "status-position", "top"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let c2 = connect_client(&mut sim, b"/dev/ttys002", Some(SessionId::new(1)));
    let _ = run_client_strs(&mut sim, c1, &["choose-tree", "-w"]);
    let _ = send_keys(&mut sim, c1, &[b"/", b"a", b"b", b"c", b"d"]);

    let pane = PaneId::new(0);
    let mut pbuf = multiplexer_engine::PromptViewBuffer::new();
    let mut tbuf = TreeViewBuffer::new();
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );
    assert_eq!(pbuf.row(), 22);
    assert_eq!(pbuf.cursor(), 4);
    sim.engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut tbuf)
        .unwrap();
    assert!(!tbuf.prompt_top());

    let _ = send_mouse_ev(
        &mut sim,
        c2,
        10,
        1,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );
    assert_eq!(pbuf.cursor(), 4);
    let _ = send_mouse_ev(
        &mut sim,
        c2,
        10,
        23,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );
    assert_eq!(pbuf.cursor(), 1);

    let _ = sim.run_strs(&["set-option", "-g", "status-position", "top"]);
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );
    assert_eq!(pbuf.row(), 22);
    sim.engine()
        .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut tbuf)
        .unwrap();
    assert!(!tbuf.prompt_top());

    let _ = send_mouse_ev(
        &mut sim,
        c1,
        11,
        1,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );
    assert_eq!(pbuf.cursor(), 1);
    let _ = send_mouse_ev(
        &mut sim,
        c1,
        11,
        23,
        MouseEventKind::Down(MouseButton::Button1),
    );
    assert!(
        sim.engine()
            .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, &mut pbuf)
            .unwrap()
    );
    assert_eq!(pbuf.cursor(), 2);
    sim.engine().check_invariants().unwrap();
}

#[test]
fn key_arriving_while_client_queue_waits_runs_in_queue_order() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["split-window", "-t", "%0", "cat", "-"]);
    let _ = sim.run_strs(&["select-pane", "-t", "%0"]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-n",
        "z",
        "set-option -gF @bound '#{pane_id}' ; select-pane -t %0",
    ]);
    sim.hold_jobs(true);

    let _ = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"run-shell 'echo wait' ; select-pane -t %1",
    );
    let job = sim.held_requests()[0].id;

    let first = sim.send_key(c1, parse_key(b"x"));
    assert_eq!(first.replies.len(), 1);
    assert_eq!(first.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(first.pane_writes.is_empty());

    let bound = sim.send_key(c1, parse_key(b"z"));
    assert_eq!(bound.replies.len(), 1);
    assert_eq!(bound.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(bound.pane_writes.is_empty());
    assert!(show_global_option(&mut sim, "@bound").is_empty());

    let second = sim.send_key(c1, parse_key(b"y"));
    assert_eq!(second.replies.len(), 1);
    assert!(second.pane_writes.is_empty());

    let done = sim.complete_held(
        job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        done.pane_writes,
        vec![
            PaneWrite {
                pane: PaneId::new(1),
                data: b"x".to_vec(),
            },
            PaneWrite {
                pane: PaneId::new(0),
                data: b"y".to_vec(),
            },
        ]
    );
    assert_eq!(show_global_option(&mut sim, "@bound"), vec![b"%1".to_vec()]);
    assert_eq!(
        sim.engine()
            .state()
            .window(WindowId::new(0))
            .unwrap()
            .active_pane,
        PaneId::new(0)
    );

    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait2'");
    let job2 = sim.held_requests()[0].id;
    let queued = sim.send_key(c1, parse_key(b"q"));
    assert!(queued.pane_writes.is_empty());
    let _ = sim.submit_input(Input::ClientDisconnected { client: c1 });
    let after_disconnect = sim.complete_held(
        job2,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert!(after_disconnect.pane_writes.is_empty());
    sim.engine().check_invariants().unwrap();
}

#[test]
fn key_and_mouse_refused_when_client_queue_is_full() {
    let limits = Limits {
        queue_depth: 2,
        ..test_limits()
    };
    let mut sim = Sim::try_new(limits).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "alpha", "-n", "win0", "cat", "-"]);
    let c1 = connect_client(&mut sim, b"/dev/ttys001", Some(SessionId::new(0)));
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "0",
        "holdmsg",
    ]);
    assert_eq!(sim.engine().client_message(c1), Some(b"holdmsg".as_slice()));

    sim.hold_jobs(true);
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait'");
    let job = sim.held_requests()[0].id;
    let _ = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"set-option -g @q1 a ; set-option -g @q2 b",
    );

    let key_step = sim.send_key(c1, parse_key(b"x"));
    assert_eq!(key_step.replies.len(), 1);
    assert_eq!(
        key_step.replies[0].kind,
        ReplyKind::Error {
            message: b"command queue full".to_vec(),
        }
    );
    assert!(key_step.pane_writes.is_empty());
    assert_eq!(sim.engine().client_message(c1), Some(b"holdmsg".as_slice()));

    let mouse_step = sim.submit_input(Input::Mouse {
        client: c1,
        event: RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    });
    assert_eq!(mouse_step.replies.len(), 1);
    assert_eq!(
        mouse_step.replies[0].kind,
        ReplyKind::Error {
            message: b"command queue full".to_vec(),
        }
    );
    assert!(mouse_step.pane_writes.is_empty());
    assert_eq!(sim.engine().client_message(c1), Some(b"holdmsg".as_slice()));

    let done = sim.complete_held(
        job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert!(done.pane_writes.is_empty());
    sim.engine().check_invariants().unwrap();
}

#[test]
fn mouse_press_queued_behind_layout_change_hits_post_change_pane() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "%0", "cat", "-"]);
    let _ = sim.run_strs(&["select-pane", "-t", "%0"]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-n",
        "MouseDown1Pane",
        "set-option -gFa @mouse '#{mouse_pane},'",
    ]);
    assert_eq!(sim.engine().state().pane(PaneId::new(0)).unwrap().rect.x, 0);
    assert!(sim.engine().state().pane(PaneId::new(1)).unwrap().rect.x > 0);

    sim.hold_jobs(true);
    let _ = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"run-shell 'echo wait' ; swap-pane -s %0 -t %1",
    );
    let job = sim.held_requests()[0].id;

    let down = sim.submit_input(Input::Mouse {
        client: c1,
        event: RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    });
    assert_eq!(down.replies.len(), 1);
    assert_eq!(down.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    let up = sim.submit_input(Input::Mouse {
        client: c1,
        event: RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    });
    assert_eq!(up.replies.len(), 1);
    assert!(show_global_option(&mut sim, "@mouse").is_empty());

    let _ = sim.complete_held(
        job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(sim.engine().state().pane(PaneId::new(1)).unwrap().rect.x, 0);
    assert_eq!(
        show_global_option(&mut sim, "@mouse"),
        vec![b"%1,".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn menu_client_prompt_and_status_message_handle_keys_at_arrival_while_queue_waits() {
    let (mut sim, c1) = setup_alpha_session();
    sim.hold_jobs(true);

    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait1'");
    let job1 = sim.held_requests()[0].id;
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "5000",
        "-N",
        "locked",
    ]);
    let ignored = sim.send_key(c1, parse_key(b"a"));
    assert!(ignored.pane_writes.is_empty());
    assert_eq!(sim.engine().client_message(c1), Some(b"locked".as_slice()));
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "0",
        "dismiss",
    ]);
    let clears = sim.send_key(c1, parse_key(b"b"));
    assert!(clears.pane_writes.is_empty());
    assert_eq!(sim.engine().client_message(c1), None);
    let done1 = sim.complete_held(
        job1,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        done1.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"b".to_vec(),
        }]
    );

    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait2'");
    let job2 = sim.held_requests()[0].id;
    let _ = sim.run_strs(&[
        "display-menu",
        "-c",
        "/dev/ttys001",
        "-t",
        "%0",
        "Item",
        "i",
        "set-option -g @picked yes",
    ]);
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_some()
    );
    let _ = sim.send_key(c1, parse_key(b"i"));
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_none()
    );
    assert!(show_global_option(&mut sim, "@picked").is_empty());
    let _ = sim.complete_held(
        job2,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        show_global_option(&mut sim, "@picked"),
        vec![b"yes".to_vec()]
    );

    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait3'");
    let job3 = sim.held_requests()[0].id;
    let _ = sim.run_strs(&[
        "command-prompt",
        "-b",
        "-t",
        "/dev/ttys001",
        "-p",
        "val:",
        "set-option -g @prompted %1",
    ]);
    assert!(sim.engine().client_prompt_snapshot(c1).is_some());
    type_ascii(&mut sim, c1, b"ok");
    let _ = sim.send_key(c1, parse_key(b"Enter"));
    assert!(sim.engine().client_prompt_snapshot(c1).is_none());
    assert!(show_global_option(&mut sim, "@prompted").is_empty());
    let _ = sim.complete_held(
        job3,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        show_global_option(&mut sim, "@prompted"),
        vec![b"ok".to_vec()]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn check_client_modes_chained_command_two_choosers_and_pending_rebuild() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "status-interval", "0"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "first"]);

    let _ = sim.run_text_as(
        Some(client),
        Caller::empty(),
        b"choose-buffer -F '#{buffer_name}: #{buffer_sample}' ; set-buffer -b b1 second",
    );
    let buf_snap = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(0), 80, 23)
        .unwrap();
    assert_eq!(
        buf_snap.rows,
        vec![
            b"(0) b1: b1: second".to_vec(),
            b"(1) b0: b0: first".to_vec()
        ]
    );
    let _ = send_keys(&mut sim, client, &[b"q"]);

    let _ = sim.run_strs(&["split-window", "-t", "%0", "cat", "-"]);
    let _ = sim.run_text_as(
        Some(client),
        Caller::empty(),
        b"choose-tree -t %0 -F '#{pane_id}:#{pane_mode}' ; choose-tree -t %1",
    );
    let p0_snap = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(0), 80, 23)
        .unwrap();
    assert!(p0_snap.rows.iter().any(|row| {
        row.windows(b"%1:tree-mode".len())
            .any(|w| w == b"%1:tree-mode")
    }));
    let _ = send_keys(&mut sim, client, &[b"q"]);
    let _ = sim.run_strs(&["select-pane", "-t", "%0"]);
    let _ = send_keys(&mut sim, client, &[b"q"]);
    let _ = sim.run_strs(&["kill-pane", "-t", "%1"]);

    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"111".to_vec()),
    );
    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-F", "#{session_name}:#{history_all_bytes}"],
    );
    let mut out = Output::new();
    let t1 = sim.now_ms() + 10;
    sim.engine_mut().submit(
        t1,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[b"refresh-client".as_slice(), b"-S".as_slice()],
        },
        &mut out,
    );
    let fact_req = out
        .requests()
        .iter()
        .find_map(|req| match req.kind {
            RequestKind::QueryPaneFacts { .. } => Some(req.id),
            _ => None,
        })
        .expect("first mark queries facts");

    out.clear();
    sim.engine_mut().submit(
        t1 + 1,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[
                b"rename-session".as_slice(),
                b"-t".as_slice(),
                b"alpha".as_slice(),
                b"beta".as_slice(),
            ],
        },
        &mut out,
    );
    assert!(
        !out.requests()
            .iter()
            .any(|req| matches!(req.kind, RequestKind::QueryPaneFacts { .. }))
    );

    out.clear();
    let answers = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(0),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"222"),
    }];
    sim.engine_mut().submit(
        t1 + 2,
        Input::Completion {
            request: fact_req,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        &mut out,
    );
    let final_snap = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(0), 80, 23)
        .unwrap();
    assert!(
        final_snap
            .rows
            .iter()
            .any(|row| row.windows(b"beta:222".len()).any(|w| w == b"beta:222"))
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_editor_waiting_box_matches_buffer_and_customize_state() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "status-interval", "0"]);
    let _ = sim.run_strs(&["set-option", "-s", "editor", "vi"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "hello"]);
    let pane = PaneId::new(0);
    let mut view = TreeViewBuffer::new();

    let _ = run_client_strs(&mut sim, client, &["choose-buffer"]);
    sim.hold_temp_files(true);
    let _ = send_keys(&mut sim, client, &[b"e"]);
    assert!(
        sim.engine()
            .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
            .unwrap()
    );
    let pre_pid = view.waiting_box().expect("waiting box before pid");
    assert_eq!(view.waiting_text(), b"WAITING FOR EDITOR");
    assert_eq!(
        (
            pre_pid.rect.x,
            pre_pid.rect.y,
            pre_pid.rect.width,
            pre_pid.rect.height
        ),
        (29, 10, 22, 3)
    );
    assert_eq!((pre_pid.text_x, pre_pid.text_y), (31, 11));
    assert_eq!(pre_pid.style, multiplexer_engine::CellStyle::DEFAULT);

    let temp_req = sim.held_requests()[0].id;
    sim.hold_temp_files(false);
    sim.set_next_start_pid(12_345);
    let _ = sim.complete_held(
        temp_req,
        CompletionOutcome::TempFileCreated {
            path: b"/tmp/tmux.edit1",
        },
    );
    assert!(
        sim.engine()
            .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
            .unwrap()
    );
    let with_pid = view.waiting_box().expect("waiting box with pid");
    assert_eq!(view.waiting_text(), b"WAITING FOR EDITOR (PID 12345)");
    assert_eq!(
        (
            with_pid.rect.x,
            with_pid.rect.y,
            with_pid.rect.width,
            with_pid.rect.height
        ),
        (23, 10, 34, 3)
    );
    assert_eq!((with_pid.text_x, with_pid.text_y), (25, 11));
    assert_eq!(with_pid.style, multiplexer_engine::CellStyle::DEFAULT);

    let _ = sim.submit_input(Input::ClientResized {
        client,
        width: 20,
        height: 5,
    });
    assert!(
        sim.engine()
            .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
            .unwrap()
    );
    assert_eq!(view.waiting_box(), None);
    assert!(view.waiting_text().is_empty());

    let _ = sim.submit_input(Input::ClientResized {
        client,
        width: 80,
        height: 24,
    });
    let _ = sim.run_strs(&["kill-pane", "-t", "%1"]);
    assert!(
        sim.engine()
            .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
            .unwrap()
    );
    assert_eq!(view.waiting_box(), None);
    let _ = send_keys(&mut sim, client, &[b"q"]);

    let _ = run_client_strs(
        &mut sim,
        client,
        &["customize-mode", "-f", "#{==:#{option_name},status-left}"],
    );
    let _ = send_keys(&mut sim, client, &[b"Down", b"Right", b"Down"]);
    sim.set_next_start_pid(23_456);
    let _ = send_keys(&mut sim, client, &[b"e"]);
    assert!(
        sim.engine()
            .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
            .unwrap()
    );
    let cust_box = view.waiting_box().expect("customize waiting box");
    assert_eq!(view.waiting_text(), b"WAITING FOR EDITOR (PID 23456)");
    assert_eq!(
        (
            cust_box.rect.x,
            cust_box.rect.y,
            cust_box.rect.width,
            cust_box.rect.height
        ),
        (23, 10, 34, 3)
    );
    assert_eq!((cust_box.text_x, cust_box.text_y), (25, 11));
    assert_eq!(cust_box.style, multiplexer_engine::CellStyle::DEFAULT);
    let _ = sim.run_strs(&["kill-pane", "-t", "%2"]);
    assert!(
        sim.engine()
            .build_pane_tree_view(pane, sim.now_ms(), 0, 0, &mut view)
            .unwrap()
    );
    assert_eq!(view.waiting_box(), None);
    sim.engine().check_invariants().unwrap();
}

#[test]
fn check_client_modes_rebuild_failures_keep_rows_and_emit_reply() {
    let (mut sim, client) = setup_alpha_session();
    sim.advance_ms(1_700_000_000_000);
    let _ = sim.run_strs(&["set-option", "-g", "status-interval", "0"]);
    let _ = sim.run_strs(&["set-environment", "-g", "TZ", "UTC"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "first"]);
    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-buffer", "-F", "#{t:buffer_created}:#{buffer_name}"],
    );
    let before_sync = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(0), 80, 23)
        .unwrap()
        .rows;
    assert_eq!(before_sync.len(), 1);

    let _ = sim.run_strs(&["set-environment", "-gu", "TZ"]);
    let mut out = Output::new();
    let t1 = sim.now_ms() + 10;
    sim.engine_mut().submit(
        t1,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[b"refresh-client".as_slice(), b"-S".as_slice()],
        },
        &mut out,
    );
    assert!(
        out.replies().iter().any(
            |reply| reply.command.is_none() && matches!(reply.kind, ReplyKind::NotBuilt { .. })
        )
    );
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(PaneId::new(0), 80, 23)
            .unwrap()
            .rows,
        before_sync
    );
    let _ = send_keys(&mut sim, client, &[b"q"]);

    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"100".to_vec()),
    );
    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-F", "#{pane_id}:#{history_all_bytes}"],
    );
    let tree_rows_before = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(0), 80, 23)
        .unwrap()
        .rows;

    out.clear();
    sim.engine_mut().submit(
        t1 + 10,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[b"refresh-client".as_slice(), b"-S".as_slice()],
        },
        &mut out,
    );
    let fact_req = out
        .requests()
        .iter()
        .find_map(|req| match req.kind {
            RequestKind::QueryPaneFacts { .. } => Some(req.id),
            _ => None,
        })
        .expect("async rebuild requested facts");

    out.clear();
    sim.engine_mut().submit(
        t1 + 20,
        Input::Completion {
            request: fact_req,
            outcome: CompletionOutcome::Failed {
                reason: b"fact boom",
            },
        },
        &mut out,
    );
    assert!(out.replies().iter().any(|reply| {
        reply.command.is_none()
            && reply.kind
                == ReplyKind::Error {
                    message: b"fact boom".to_vec(),
                }
    }));
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(PaneId::new(0), 80, 23)
            .unwrap()
            .rows,
        tree_rows_before
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn format_cycle_timer_arms_fires_and_matches_tmux_frame_clock() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "status-interval", "0"]);
    let _ = sim.run_strs(&["set-option", "-g", "status-format[0]", "#{A/2:F0,F1,F2}"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "first"]);
    let mut cview = ClientViewBuffer::new();

    sim.build_client_view(client, &mut cview).unwrap();
    assert_eq!(
        sim.engine().deadline(),
        Some(multiplexer_engine::FORMAT_JOB_TIDY_INTERVAL_MS)
    );

    let _ = sim.run_strs(&["set-option", "-g", "status-format[0]", "#{A:ONLY}"]);
    let _ = sim
        .build_client_view_with_requests(client, &mut cview)
        .unwrap();
    assert_eq!(
        sim.engine().deadline(),
        Some(multiplexer_engine::FORMAT_JOB_TIDY_INTERVAL_MS)
    );

    let _ = sim.run_strs(&["set-option", "-g", "status-format[0]", "#{A/2:F0,F1,F2}"]);
    sim.advance_ms(1_000u64.saturating_sub(sim.now_ms()));
    let _ = sim
        .build_client_view_with_requests(client, &mut cview)
        .unwrap();
    let mut line = Vec::new();
    for span in cview.status_lines()[0].span_views() {
        line.extend_from_slice(span.text);
    }
    assert!(line.starts_with(b"F2"));
    assert_eq!(
        sim.engine().deadline(),
        Some(1_000 + multiplexer_engine::FORMAT_CYCLE_PERIOD_MS)
    );

    sim.advance_ms(50);
    let _ = sim
        .build_client_view_with_requests(client, &mut cview)
        .unwrap();
    assert_eq!(sim.engine().deadline(), Some(1_100));

    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-buffer", "-F", "#{buffer_name}: #{buffer_sample}"],
    );
    let _ = sim.run_strs(&["set-buffer", "-b", "b1", "second"]);
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(PaneId::new(0), 80, 23)
            .unwrap()
            .rows
            .len(),
        1
    );

    let early_delta = 1_099u64.saturating_sub(sim.now_ms());
    sim.advance_ms(early_delta);
    let early = sim.submit_input(Input::Deadline);
    assert!(early.client_actions.is_empty());
    assert_eq!(sim.engine().deadline(), Some(1_100));

    let tick = sim.submit_input(Input::Deadline);
    assert_eq!(
        tick.client_actions,
        vec![
            ClientAction::Redraw {
                client,
                scope: RedrawScope::Status,
            },
            ClientAction::Redraw {
                client,
                scope: RedrawScope::All,
            },
        ]
    );
    assert_eq!(
        sim.engine().deadline(),
        Some(multiplexer_engine::FORMAT_JOB_TIDY_INTERVAL_MS)
    );
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(PaneId::new(0), 80, 23)
            .unwrap()
            .rows,
        vec![
            b"(0) b1: b1: second".to_vec(),
            b"(1) b0: b0: first".to_vec()
        ]
    );

    sim.advance_ms(1_200u64.saturating_sub(sim.now_ms()));
    let _ = sim
        .build_client_view_with_requests(client, &mut cview)
        .unwrap();
    line.clear();
    for span in cview.status_lines()[0].span_views() {
        line.extend_from_slice(span.text);
    }
    assert!(line.starts_with(b"F0"));
    assert_eq!(sim.engine().deadline(), Some(1_300));

    let _ = run_client_strs(&mut sim, client, &["display-message", "-d", "5000", "hold"]);
    sim.advance_ms(1_300u64.saturating_sub(sim.now_ms()));
    let suppressed = sim.submit_input(Input::Deadline);
    assert!(
        !suppressed
            .client_actions
            .iter()
            .any(|action| matches!(action, ClientAction::Redraw { .. }))
    );

    let _ = sim.submit_input(Input::ClientDisconnected { client });
    assert_eq!(
        sim.engine().deadline(),
        Some(multiplexer_engine::FORMAT_JOB_TIDY_INTERVAL_MS)
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_update_emits_redraw_all_for_async_timer_and_state_event() {
    let (mut sim, client) = setup_alpha_session();
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"100".to_vec()),
    );
    let _ = run_client_strs(
        &mut sim,
        client,
        &["choose-tree", "-F", "#{pane_id}:#{history_all_bytes}"],
    );
    let armed_at = sim.now_ms();
    let _ = sim.run_strs(&["set-option", "-t", "alpha", "status-interval", "2"]);
    let due_ms = armed_at + 2_000;
    assert_eq!(sim.engine().deadline(), Some(due_ms));

    let mut out = Output::new();
    sim.engine_mut().submit(due_ms, Input::Deadline, &mut out);
    let step1_kinds: Vec<RequestKind> = out.requests().iter().map(|r| r.kind.clone()).collect();
    assert_eq!(
        step1_kinds,
        vec![
            RequestKind::RedrawClient {
                client,
                scope: RedrawScope::Status,
            },
            RequestKind::QueryPaneFacts {
                queries: vec![PaneFactQuery {
                    pane: PaneId::new(0),
                    kind: PaneFactQueryKind::HistoryAllBytes,
                }],
            },
        ]
    );
    let fact_req_id = out.requests()[1].id;
    let before_rows = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(0), 80, 23)
        .unwrap()
        .rows;
    assert!(
        before_rows
            .iter()
            .any(|row| row.windows(b"%0:100".len()).any(|w| w == b"%0:100"))
    );

    out.clear();
    let answers = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(0),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"999"),
    }];
    sim.engine_mut().submit(
        due_ms + 1,
        Input::Completion {
            request: fact_req_id,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        &mut out,
    );
    let step2_kinds: Vec<RequestKind> = out.requests().iter().map(|r| r.kind.clone()).collect();
    assert_eq!(
        step2_kinds,
        vec![RequestKind::RedrawClient {
            client,
            scope: RedrawScope::All,
        }]
    );
    let after_rows = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(0), 80, 23)
        .unwrap()
        .rows;
    assert!(
        after_rows
            .iter()
            .any(|row| row.windows(b"%0:999".len()).any(|w| w == b"%0:999"))
    );
    let _ = send_keys(&mut sim, client, &[b"q"]);

    let _ = sim.run_strs(&["set-option", "-t", "alpha", "status-interval", "0"]);
    let _ = run_client_strs(&mut sim, client, &["choose-tree"]);
    out.clear();
    sim.engine_mut().submit(
        due_ms + 2,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[
                b"rename-session".as_slice(),
                b"-t".as_slice(),
                b"alpha".as_slice(),
                b"gamma".as_slice(),
            ],
        },
        &mut out,
    );
    let rename_kinds: Vec<RequestKind> = out.requests().iter().map(|r| r.kind.clone()).collect();
    assert_eq!(
        rename_kinds,
        vec![RequestKind::RedrawClient {
            client,
            scope: RedrawScope::All,
        }]
    );
    let renamed_rows = sim
        .engine()
        .pane_tree_snapshot(PaneId::new(0), 80, 23)
        .unwrap()
        .rows;
    assert!(
        renamed_rows
            .iter()
            .any(|row| row.windows(b"gamma".len()).any(|w| w == b"gamma"))
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn full_queue_refuses_host_key_before_numeric_prompt_arrival_effects() {
    let limits = Limits {
        queue_depth: 2,
        ..test_limits()
    };
    let mut sim = Sim::try_new(limits).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "alpha", "-n", "win0", "cat", "-"]);
    let c1 = connect_client(&mut sim, b"/dev/ttys001", Some(SessionId::new(0)));
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "pane-prompt-closed",
        "set-option -g @pclosed yes",
    ]);
    let open_pane_prompt = run_client_strs(&mut sim, c1, &["command-prompt", "-P", "-N", "-b", ""]);
    assert_eq!(
        open_pane_prompt.reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "0",
        "holdmsg",
    ]);
    assert!(sim.engine().pane_prompt_snapshot(PaneId::new(0)).is_some());
    assert_eq!(sim.engine().client_message(c1), Some(b"holdmsg".as_slice()));

    sim.hold_jobs(true);
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait1'");
    let job1 = sim.held_requests()[0].id;
    let _ = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"set-option -g @q1 a ; set-option -g @q2 b",
    );

    let full_refused = sim.send_key(c1, parse_key(b"x"));
    assert_eq!(full_refused.replies.len(), 1);
    assert_eq!(
        full_refused.replies[0].kind,
        ReplyKind::Error {
            message: b"command queue full".to_vec(),
        }
    );
    assert!(full_refused.client_actions.is_empty());
    assert!(full_refused.pane_writes.is_empty());
    assert!(sim.engine().pane_prompt_snapshot(PaneId::new(0)).is_some());
    assert_eq!(sim.engine().client_message(c1), Some(b"holdmsg".as_slice()));
    let _ = sim.complete_held(
        job1,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    let check_hook = sim.run_strs(&["show-options", "-gqv", "@pclosed"]);
    assert_eq!(check_hook.reply.kind, ReplyKind::Ok { lines: vec![] });

    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait2'");
    let job2 = sim.held_requests()[0].id;
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"set-option -g @q3 c");
    let one_slot_ok = sim.send_key(c1, parse_key(b"x"));
    assert_eq!(one_slot_ok.replies.len(), 1);
    assert_eq!(
        one_slot_ok.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert!(sim.engine().pane_prompt_snapshot(PaneId::new(0)).is_none());
    assert_eq!(sim.engine().client_message(c1), None);
    assert_eq!(
        one_slot_ok.differences,
        vec![Difference::new("limit.engine.hook-queue-full")]
    );
    let after_job2 = sim.complete_held(
        job2,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        after_job2.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"x".to_vec(),
        }]
    );

    let _ = sim.run_strs(&[
        "command-prompt",
        "-N",
        "-b",
        "-t",
        "/dev/ttys001",
        "set-option -g @promptval %%",
    ]);
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "0",
        "holdmsg2",
    ]);
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait3'");
    let job3 = sim.held_requests()[0].id;
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"set-option -g @q4 d");

    let digit_step = sim.send_key(c1, parse_key(b"7"));
    assert_eq!(digit_step.replies.len(), 1);
    assert_eq!(
        digit_step.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.engine().client_prompt_snapshot(c1).unwrap().text, b"7");
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "0",
        "holdmsg3",
    ]);

    let partial_refused = sim.send_key(c1, parse_key(b"x"));
    assert_eq!(partial_refused.replies.len(), 1);
    assert_eq!(
        partial_refused.replies[0].kind,
        ReplyKind::Error {
            message: b"command queue full".to_vec(),
        }
    );
    assert!(partial_refused.client_actions.is_empty());
    assert!(partial_refused.pane_writes.is_empty());
    assert_eq!(sim.engine().client_prompt_snapshot(c1).unwrap().text, b"7");
    assert_eq!(
        sim.engine().client_message(c1),
        Some(b"holdmsg3".as_slice())
    );

    let after_job3 = sim.complete_held(
        job3,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert!(after_job3.pane_writes.is_empty());
    let before_accept = sim.run_strs(&["show-options", "-gqv", "@promptval"]);
    assert_eq!(
        before_accept.reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let accepted = sim.send_key(c1, parse_key(b"x"));
    assert_eq!(sim.engine().client_prompt_snapshot(c1), None);
    assert_eq!(sim.engine().client_message(c1), None);
    let after_accept = sim.run_strs(&["show-options", "-gqv", "@promptval"]);
    assert_eq!(
        after_accept.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"7".to_vec()],
        }
    );
    assert_eq!(
        accepted.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"x".to_vec(),
        }]
    );
    sim.engine().check_invariants().unwrap();
}

fn assert_client_prompt_clears_status_before_key(sim: &mut Sim, c1: ClientId) {
    let _ = run_client_strs(
        sim,
        c1,
        &[
            "command-prompt",
            "-b",
            "-t",
            "/dev/ttys001",
            "-p",
            "val:",
            "display-message -c /dev/ttys001 -d 10000 after-client",
        ],
    );
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "10000",
        "before-client",
    ]);

    let mut out = Output::new();
    let t1 = sim.now_ms() + 10;
    sim.engine_mut().submit(
        t1,
        Input::KeyInput {
            client: c1,
            key: parse_key(b"a"),
        },
        &mut out,
    );
    let key_reqs: Vec<RequestKind> = out.requests().iter().map(|r| r.kind.clone()).collect();
    assert_eq!(
        key_reqs,
        vec![RequestKind::RedrawClient {
            client: c1,
            scope: RedrawScope::All,
        }]
    );
    assert_eq!(sim.engine().client_message(c1), None);
    assert_eq!(sim.engine().client_prompt_snapshot(c1).unwrap().text, b"a");
    assert!(
        sim.engine()
            .client_details(c1)
            .unwrap()
            .flags
            .contains(ClientFlags::FROZEN)
    );

    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "10000",
        "before-enter",
    ]);
    out.clear();
    sim.engine_mut().submit(
        t1 + 10,
        Input::KeyInput {
            client: c1,
            key: parse_key(b"Enter"),
        },
        &mut out,
    );
    let enter_reqs: Vec<RequestKind> = out.requests().iter().map(|r| r.kind.clone()).collect();
    assert_eq!(
        enter_reqs,
        vec![
            RequestKind::RedrawClient {
                client: c1,
                scope: RedrawScope::All,
            },
            RequestKind::ClientMessage {
                client: c1,
                message: b"after-client".to_vec(),
                delay_ms: 10_000,
                ignore_keys: false,
                ignore_styles: false,
            },
        ]
    );
    assert_eq!(
        sim.engine().client_message(c1),
        Some(b"after-client".as_slice())
    );
}

#[test]
fn status_message_clears_before_client_and_pane_prompt_handle_key() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "status-interval", "0"]);
    assert_client_prompt_clears_status_before_key(&mut sim, c1);

    let _ = run_client_strs(
        &mut sim,
        c1,
        &[
            "command-prompt",
            "-P",
            "-b",
            "display-message -c /dev/ttys001 -d 10000 after-pane",
        ],
    );
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "10000",
        "before-pane",
    ]);
    let mut out = Output::new();
    let t2 = sim.now_ms() + 30;
    sim.engine_mut().submit(
        t2,
        Input::KeyInput {
            client: c1,
            key: parse_key(b"Enter"),
        },
        &mut out,
    );
    let pane_reqs: Vec<RequestKind> = out.requests().iter().map(|r| r.kind.clone()).collect();
    assert_eq!(
        pane_reqs,
        vec![
            RequestKind::RedrawClient {
                client: c1,
                scope: RedrawScope::All,
            },
            RequestKind::ClientMessage {
                client: c1,
                message: b"after-pane".to_vec(),
                delay_ms: 10_000,
                ignore_keys: false,
                ignore_styles: false,
            },
        ]
    );
    assert_eq!(
        sim.engine().client_message(c1),
        Some(b"after-pane".as_slice())
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn queued_key_behind_held_command_closes_pane_that_exited_with_remain_on_exit_key() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["split-window", "-t", "%0", "cat", "-"]);
    let _ = sim.run_strs(&["set-option", "-p", "-t", "%1", "remain-on-exit", "key"]);
    assert_eq!(
        sim.engine()
            .state()
            .window(WindowId::new(0))
            .unwrap()
            .active_pane,
        PaneId::new(1)
    );

    sim.hold_jobs(true);
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait'");
    let job = sim.held_requests()[0].id;

    let queued = sim.send_key(c1, parse_key(b"x"));
    assert_eq!(queued.replies.len(), 1);
    assert_eq!(queued.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(queued.pane_writes.is_empty());
    assert!(sim.engine().state().pane(PaneId::new(1)).is_some());

    let _ = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(1),
        status: PaneExitStatus::Exited(0),
    });
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "%1", "#{pane_dead}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()],
        }
    );

    let done = sim.complete_held(
        job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert!(done.pane_writes.is_empty());
    assert!(sim.engine().state().pane(PaneId::new(1)).is_none());
    assert_eq!(
        sim.engine()
            .state()
            .window(WindowId::new(0))
            .unwrap()
            .pane_count,
        1
    );
    sim.engine().check_invariants().unwrap();
}

fn setup_menu_queue_full_sim() -> (Sim, ClientId) {
    let limits = Limits {
        queue_depth: 2,
        ..test_limits()
    };
    let mut sim = Sim::try_new(limits).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "alpha", "-n", "win0", "cat", "-"]);
    let c1 = connect_client(&mut sim, b"/dev/ttys001", Some(SessionId::new(0)));
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let open = sim.run_strs(&[
        "display-menu",
        "-M",
        "-c",
        "/dev/ttys001",
        "-t",
        "%0",
        "-x",
        "0",
        "-y",
        "0",
        "Item",
        "i",
        "set-option -g @m1 a ; set-option -g @m2 b",
    ]);
    assert_eq!(open.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let _ = sim.submit_input(Input::Mouse {
        client: c1,
        event: RawMouseEvent {
            x: 2,
            y: 1,
            kind: MouseEventKind::Move,
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    });
    assert_eq!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .unwrap()
            .choice,
        Some(0)
    );
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "0",
        "holdmsg",
    ]);
    (sim, c1)
}

fn assert_menu_queue_full_unchanged(sim: &Sim, c1: ClientId, step: &multiplexer_sim::StepOutcome) {
    assert_eq!(step.replies.len(), 1);
    assert_eq!(
        step.replies[0].kind,
        ReplyKind::Error {
            message: b"command queue full".to_vec(),
        }
    );
    assert!(step.client_actions.is_empty());
    assert_eq!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .unwrap()
            .choice,
        Some(0)
    );
    assert_eq!(sim.engine().client_message(c1), Some(b"holdmsg".as_slice()));
}

#[test]
fn full_queue_refuses_menu_choice_via_key_mouse_and_send_keys_without_closing() {
    let (mut sim, c1) = setup_menu_queue_full_sim();
    sim.hold_jobs(true);
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait'");
    let job = sim.held_requests()[0].id;
    let _ = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"set-option -g @q1 a ; set-option -g @q2 b",
    );

    let key_step = sim.send_key(c1, parse_key(b"i"));
    assert_menu_queue_full_unchanged(&sim, c1, &key_step);
    let enter_step = sim.send_key(c1, parse_key(b"Enter"));
    assert_menu_queue_full_unchanged(&sim, c1, &enter_step);
    let mouse_step = sim.submit_input(Input::Mouse {
        client: c1,
        event: RawMouseEvent {
            x: 2,
            y: 1,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    });
    assert_menu_queue_full_unchanged(&sim, c1, &mouse_step);

    let _ = sim.complete_held(
        job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert!(show_global_option(&mut sim, "@m1").is_empty());
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_some()
    );

    let send_keys_step = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"send-keys -K -c /dev/ttys001 i ; set-option -g @filler 1",
    );
    assert!(send_keys_step.replies.iter().any(|r| {
        r.kind
            == ReplyKind::Error {
                message: b"command queue full".to_vec(),
            }
    }));
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_some()
    );
    assert_eq!(sim.engine().client_message(c1), Some(b"holdmsg".as_slice()));
    assert!(show_global_option(&mut sim, "@m1").is_empty());
    sim.engine().check_invariants().unwrap();
}

#[test]
fn numeric_prompt_while_client_waits_returns_empty_ok_on_passthrough() {
    let (mut sim, c1) = setup_alpha_session();
    sim.hold_jobs(true);
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait'");
    let job = sim.held_requests()[0].id;

    let _ = sim.run_strs(&[
        "command-prompt",
        "-N",
        "-b",
        "-t",
        "/dev/ttys001",
        "set-option -g @num %%",
    ]);
    let digit = sim.send_key(c1, parse_key(b"5"));
    assert_eq!(digit.replies.len(), 1);
    assert_eq!(digit.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(sim.engine().client_prompt_snapshot(c1).unwrap().text, b"5");

    let passthrough = sim.send_key(c1, parse_key(b"x"));
    assert_eq!(passthrough.replies.len(), 1);
    assert_eq!(
        passthrough.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.engine().client_prompt_snapshot(c1), None);
    assert!(passthrough.pane_writes.is_empty());
    assert!(show_global_option(&mut sim, "@num").is_empty());

    let done = sim.complete_held(
        job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(show_global_option(&mut sim, "@num"), vec![b"5".to_vec()]);
    assert_eq!(
        done.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"x".to_vec(),
        }]
    );
    sim.engine().check_invariants().unwrap();
}

fn tree_rows_contain(rows: &[Vec<u8>], needle: &[u8]) -> bool {
    rows.iter()
        .any(|row| row.windows(needle.len()).any(|w| w == needle))
}

#[test]
fn chooser_and_customize_first_build_see_pane_in_mode_and_related_vars() {
    let (mut sim, client) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "status-interval", "0"]);
    let _ = sim.run_strs(&["split-window", "-t", "%0", "cat", "-"]);
    let _ = sim.run_strs(&["set-buffer", "-b", "b0", "hello"]);
    let pane = PaneId::new(1);

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-Z",
            "-F",
            "#{pane_id}:#{pane_in_mode}:#{pane_mode}:#{window_zoomed_flag}",
        ],
    );
    let tree_rows = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap().rows;
    assert!(tree_rows_contain(&tree_rows, b"%1:1:tree-mode:1"));
    assert!(tree_rows_contain(&tree_rows, b"%0:0::1"));
    let _ = send_keys(&mut sim, client, &[b"q"]);

    let _ = sim.run_strs(&["copy-mode", "-t", "%0"]);
    let _ = sim.run_strs(&["copy-mode", "-t", "%1"]);
    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "choose-tree",
            "-t",
            "%1",
            "-F",
            "#{pane_id}:#{pane_in_mode}:#{pane_mode}",
        ],
    );
    let stacked = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap().rows;
    assert!(tree_rows_contain(&stacked, b"%1:2:tree-mode"));
    assert!(tree_rows_contain(&stacked, b"%0:1:copy-mode"));
    let _ = send_keys(&mut sim, client, &[b"q"]);
    let _ = sim.run_strs(&["send-keys", "-X", "-t", "%1", "cancel"]);
    let _ = sim.run_strs(&["send-keys", "-X", "-t", "%0", "cancel"]);

    for (cmd, expected) in [
        ("choose-buffer", b"1:buffer-mode:1".as_slice()),
        ("choose-client", b"1:client-mode:1".as_slice()),
    ] {
        let _ = run_client_strs(
            &mut sim,
            client,
            &[
                cmd,
                "-Z",
                "-F",
                "#{pane_in_mode}:#{pane_mode}:#{window_zoomed_flag}",
            ],
        );
        let rows = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap().rows;
        assert!(tree_rows_contain(&rows, expected));
        let _ = send_keys(&mut sim, client, &[b"q"]);
    }

    let _ = run_client_strs(
        &mut sim,
        client,
        &[
            "customize-mode",
            "-Z",
            "-F",
            "#{option_name}:#{pane_in_mode}:#{pane_mode}:#{window_zoomed_flag}",
            "-f",
            "#{==:#{option_name},status-interval}",
        ],
    );
    let _ = send_keys(&mut sim, client, &[b"Down", b"Right"]);
    let cust_rows = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap().rows;
    assert!(tree_rows_contain(
        &cust_rows,
        b"status-interval:1:options-mode:1"
    ));
    sim.engine().check_invariants().unwrap();
}

fn setup_chooser_redraw_bound_engine() -> (multiplexer_engine::Engine, ClientId, PaneId, u64) {
    let mut engine = multiplexer_engine::Engine::try_new(Limits {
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
    for (sess, pid) in [(b"s0".as_slice(), 100u32), (b"s1".as_slice(), 101u32)] {
        out.clear();
        engine.submit(
            now,
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: &[b"new-session", b"-d", b"-s", sess, b"cat"],
            },
            &mut out,
        );
        let req = out
            .requests()
            .iter()
            .find_map(|r| matches!(r.kind, RequestKind::StartPane { .. }).then_some(r.id))
            .unwrap();
        now += 1;
        out.clear();
        engine.submit(
            now,
            Input::Completion {
                request: req,
                outcome: CompletionOutcome::Started { pid },
            },
            &mut out,
        );
        now += 1;
    }
    out.clear();
    engine.submit(
        now,
        Input::ClientConnected {
            name: b"term",
            tty: b"/dev/pts/1",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(1)),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    let term = match out.replies().first().map(|r| &r.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    };
    now += 1;
    for args in [
        &[b"set-option".as_slice(), b"-g", b"status-interval", b"0"][..],
        &[b"set-buffer".as_slice(), b"-b", b"b0", b"first"][..],
    ] {
        out.clear();
        engine.submit(
            now,
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: args,
            },
            &mut out,
        );
        now += 1;
    }
    (engine, term, PaneId::new(1), now)
}

fn fill_output_and_drop_controls(
    engine: &mut multiplexer_engine::Engine,
    now: &mut u64,
    out: &mut Output,
) {
    let mut controls = Vec::with_capacity(64);
    let mut scratch = Output::new();
    for idx in 0..64usize {
        let name = format!("f{idx}");
        scratch.clear();
        *now += 1;
        engine.submit(
            *now,
            Input::ClientConnected {
                name: name.as_bytes(),
                tty: b"",
                kind: ClientKind::Control,
                session: Some(SessionId::new(0)),
                width: 80,
                height: 24,
                features: TerminalFeatures::UTF8,
                peer: ClientPeer::ServerOwner,
            },
            &mut scratch,
        );
        if let Some(ReplyKind::ClientConnected { client }) =
            scratch.replies().first().map(|r| &r.kind)
        {
            controls.push(*client);
        }
    }
    out.clear();
    for idx in 0..1_024usize {
        *now += 1;
        let name = format!("r{idx}");
        engine.submit(
            *now,
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: &[b"rename-window", b"-t", b"s0:0", name.as_bytes()],
            },
            out,
        );
    }
    assert_eq!(
        out.requests().len(),
        multiplexer_engine::OUTPUT_REQUESTS_MAX
    );
    assert_eq!(out.dropped_requests(), 0);
    for cid in controls {
        scratch.clear();
        *now += 1;
        engine.submit(
            *now,
            Input::ClientDisconnected { client: cid },
            &mut scratch,
        );
    }
}

fn assert_async_chooser_update_defers_and_runs_next_step(
    engine: &mut multiplexer_engine::Engine,
    term: ClientId,
    pane: PaneId,
    now: &mut u64,
) {
    let mut out = Output::new();
    *now += 1;
    engine.submit(
        *now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"choose-tree", b"-F", b"#{pane_id}:#{history_all_bytes}"],
        },
        &mut out,
    );
    let init_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }).then_some(r.id))
        .unwrap();
    let ans1 = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"100"),
    }];
    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: init_req,
            outcome: CompletionOutcome::PaneFacts { answers: &ans1 },
        },
        &mut out,
    );
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:100"
    ));

    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"refresh-client", b"-S"],
        },
        &mut out,
    );
    let rebuild_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }).then_some(r.id))
        .unwrap();
    fill_output_and_drop_controls(engine, now, &mut out);
    let ans2 = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"999"),
    }];
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: rebuild_req,
            outcome: CompletionOutcome::PaneFacts { answers: &ans2 },
        },
        &mut out,
    );
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:100"
    ));

    out.clear();
    *now += 1;
    engine.submit(*now, Input::Deadline, &mut out);
    assert_eq!(
        out.requests()
            .iter()
            .map(|r| r.kind.clone())
            .collect::<Vec<_>>(),
        vec![RequestKind::RedrawClient {
            client: term,
            scope: RedrawScope::All,
        }]
    );
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:999"
    ));
    out.clear();
    *now += 1;
    engine.submit(*now, Input::Deadline, &mut out);
    assert!(out.requests().is_empty());
}

#[test]
fn chooser_update_defers_when_ordinary_room_short_and_runs_next_step() {
    let (mut engine, term, pane, mut now) = setup_chooser_redraw_bound_engine();
    let mut out = Output::new();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"choose-buffer", b"-F", b"#{buffer_name}: #{buffer_sample}"],
        },
        &mut out,
    );

    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"set-buffer", b"-b", b"b1", b"second"],
        },
        &mut out,
    );
    assert_eq!(
        engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        vec![b"(0) b0: b0: first".to_vec()]
    );

    fill_output_and_drop_controls(&mut engine, &mut now, &mut out);
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"rename-session", b"-t", b"s1", b"s1_new"],
        },
        &mut out,
    );
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
    assert_eq!(
        engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        vec![b"(0) b0: b0: first".to_vec()]
    );

    out.clear();
    now += 1;
    engine.submit(now, Input::Deadline, &mut out);
    assert_eq!(
        out.requests()
            .iter()
            .map(|r| r.kind.clone())
            .collect::<Vec<_>>(),
        vec![RequestKind::RedrawClient {
            client: term,
            scope: RedrawScope::All,
        }]
    );
    assert_eq!(
        engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        vec![
            b"(0) b1: b1: second".to_vec(),
            b"(1) b0: b0: first".to_vec(),
        ]
    );
    out.clear();
    now += 1;
    engine.submit(now, Input::Deadline, &mut out);
    assert!(out.requests().is_empty());

    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::KeyInput {
            client: term,
            key: parse_key(b"q"),
        },
        &mut out,
    );
    assert_async_chooser_update_defers_and_runs_next_step(&mut engine, term, pane, &mut now);
    engine.check_invariants().unwrap();
}

fn setup_tree_menu_with_numeric_pane_prompt() -> (Sim, ClientId) {
    let limits = Limits {
        queue_depth: 2,
        ..test_limits()
    };
    let mut sim = Sim::try_new(limits).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "alpha", "-n", "win0", "cat", "-"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let c1 = connect_client(&mut sim, b"/dev/ttys001", Some(SessionId::new(0)));
    let _ = run_client_strs(&mut sim, c1, &["choose-tree"]);
    sim.advance_ms(1_000);
    let _ = sim.send_mouse(
        c1,
        RawMouseEvent {
            x: 10,
            y: 0,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let open_prompt = run_client_strs(
        &mut sim,
        c1,
        &[
            "command-prompt",
            "-P",
            "-N",
            "-b",
            "-I",
            "4",
            "set-option -g @mp1 %% ; set-option -g @mp2 ok",
        ],
    );
    assert_eq!(open_prompt.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.engine()
            .pane_prompt_snapshot(PaneId::new(0))
            .unwrap()
            .text,
        b"4"
    );
    (sim, c1)
}

fn assert_tree_menu_prompt_refused(sim: &Sim, c1: ClientId, step: &multiplexer_sim::StepOutcome) {
    assert_eq!(step.replies.len(), 1);
    assert_eq!(
        step.replies[0].kind,
        ReplyKind::Error {
            message: b"command queue full".to_vec(),
        }
    );
    assert!(step.client_actions.is_empty());
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_some()
    );
    assert_eq!(
        sim.engine()
            .pane_prompt_snapshot(PaneId::new(0))
            .unwrap()
            .text,
        b"4"
    );
    assert_eq!(sim.engine().client_message(c1), Some(b"holdmsg".as_slice()));
}

#[test]
fn chooser_menu_choice_into_numeric_pane_prompt_checks_queue_room() {
    let (mut sim, c1) = setup_tree_menu_with_numeric_pane_prompt();
    let _ = sim.send_mouse(
        c1,
        RawMouseEvent {
            x: 10,
            y: 1,
            kind: MouseEventKind::Drag(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .unwrap()
            .choice,
        Some(0)
    );
    let _ = sim.run_strs(&[
        "display-message",
        "-c",
        "/dev/ttys001",
        "-d",
        "0",
        "holdmsg",
    ]);
    sim.hold_jobs(true);
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"run-shell 'echo wait'");
    let job = sim.held_requests()[0].id;
    let _ = sim.run_text_as(Some(c1), Caller::empty(), b"set-option -g @q1 a");

    let key_step = sim.send_key(c1, parse_key(b"m"));
    assert_tree_menu_prompt_refused(&sim, c1, &key_step);
    let enter_step = sim.send_key(c1, parse_key(b"Enter"));
    assert_tree_menu_prompt_refused(&sim, c1, &enter_step);
    let mouse_step = sim.send_mouse(
        c1,
        RawMouseEvent {
            x: 10,
            y: 1,
            kind: MouseEventKind::Up(Some(MouseButton::Button3)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_tree_menu_prompt_refused(&sim, c1, &mouse_step);

    let _ = sim.complete_held(
        job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    let send_keys_step = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"send-keys -K -c /dev/ttys001 m ; set-option -g @filler 1",
    );
    assert!(send_keys_step.replies.iter().any(|r| {
        r.kind
            == ReplyKind::Error {
                message: b"command queue full".to_vec(),
            }
    }));
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_some()
    );
    assert!(show_global_option(&mut sim, "@mp1").is_empty());

    let accepted = sim.send_key(c1, parse_key(b"m"));
    assert_eq!(
        accepted
            .replies
            .iter()
            .map(|r| (r.command, r.kind.clone()))
            .collect::<Vec<_>>(),
        vec![
            (None, ReplyKind::Ok { lines: Vec::new() }),
            (None, ReplyKind::Ok { lines: Vec::new() }),
        ]
    );
    assert!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .is_none()
    );
    assert!(sim.engine().pane_prompt_snapshot(PaneId::new(0)).is_none());
    assert_eq!(show_global_option(&mut sim, "@mp1"), vec![b"4".to_vec()]);
    assert_eq!(show_global_option(&mut sim, "@mp2"), vec![b"ok".to_vec()]);
    sim.engine().check_invariants().unwrap();
}

fn assert_indexed_ok_then_unindexed_ok(step: &multiplexer_sim::StepOutcome) {
    assert_eq!(step.replies.len(), 2);
    assert!(step.replies[0].command.is_some());
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step.replies[1].command, None);
    assert_eq!(step.replies[1].kind, ReplyKind::Ok { lines: Vec::new() });
}

fn reply_pairs(
    step: &multiplexer_sim::StepOutcome,
) -> Vec<(Option<multiplexer_engine::CommandId>, ReplyKind)> {
    step.replies
        .iter()
        .map(|r| (r.command, r.kind.clone()))
        .collect()
}

#[test]
fn foreground_numeric_prompt_passthrough_replies_for_both_prompt_and_key() {
    let (mut sim, c1) = setup_alpha_session();
    let open_empty = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"command-prompt -N -t /dev/ttys001 ''",
    );
    assert!(open_empty.replies.is_empty());
    let pass_empty = sim.send_key(c1, parse_key(b"a"));
    assert_indexed_ok_then_unindexed_ok(&pass_empty);
    assert_eq!(
        pass_empty.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"a".to_vec(),
        }]
    );

    sim.hold_jobs(true);
    let open_wait = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"command-prompt -N -t /dev/ttys001 \"run-shell 'echo %%'\"",
    );
    assert!(open_wait.replies.is_empty());
    let _ = sim.send_key(c1, parse_key(b"7"));
    let pass_wait = sim.send_key(c1, parse_key(b"b"));
    assert_indexed_ok_then_unindexed_ok(&pass_wait);
    assert!(pass_wait.pane_writes.is_empty());
    let job = sim.held_requests()[0].id;
    let done = sim.complete_held(
        job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        reply_pairs(&done),
        vec![(None, ReplyKind::Ok { lines: Vec::new() })]
    );
    assert_eq!(
        done.pane_writes,
        vec![PaneWrite {
            pane: PaneId::new(0),
            data: b"b".to_vec(),
        }]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn waiting_key_and_mouse_bindings_emit_arrival_unindexed_ok() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["bind-key", "-n", "F1", "run-shell", "echo keywait"]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-n",
        "MouseDown1Pane",
        "run-shell",
        "echo mousewait",
    ]);
    sim.hold_jobs(true);

    let key_step = sim.send_key(c1, parse_key(b"F1"));
    assert_eq!(
        reply_pairs(&key_step),
        vec![(None, ReplyKind::Ok { lines: Vec::new() })]
    );
    let key_job = sim.held_requests()[0].id;
    let key_done = sim.complete_held(
        key_job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        reply_pairs(&key_done),
        vec![(None, ReplyKind::Ok { lines: Vec::new() })]
    );

    let mouse_step = sim.send_mouse(
        c1,
        RawMouseEvent {
            x: 2,
            y: 2,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(
        reply_pairs(&mouse_step),
        vec![(None, ReplyKind::Ok { lines: Vec::new() })]
    );
    let mouse_job = sim.held_requests()[0].id;
    let mouse_done = sim.complete_held(
        mouse_job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );
    assert_eq!(
        reply_pairs(&mouse_done),
        vec![(None, ReplyKind::Ok { lines: Vec::new() })]
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn waiting_menu_choice_and_foreground_popup_close_emit_arrival_unindexed_ok() {
    let (mut sim, c1) = setup_alpha_session();
    sim.hold_jobs(true);
    let _ = sim.run_strs(&[
        "display-menu",
        "-c",
        "/dev/ttys001",
        "-t",
        "%0",
        "Wait",
        "w",
        "run-shell 'echo menuwait'",
    ]);
    let menu_step = sim.send_key(c1, parse_key(b"w"));
    assert_eq!(
        reply_pairs(&menu_step),
        vec![(None, ReplyKind::Ok { lines: Vec::new() })]
    );
    let menu_job = sim.held_requests()[0].id;
    let _ = sim.complete_held(
        menu_job,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"",
        },
    );

    sim.hold_jobs(false);
    let popup_open = sim.run_text_as(
        Some(c1),
        Caller::empty(),
        b"display-popup -t /dev/ttys001 'cat -'",
    );
    assert!(popup_open.replies.is_empty());
    let popup_close = sim.send_key(c1, parse_key(b"Escape"));
    assert_indexed_ok_then_unindexed_ok(&popup_close);
    sim.engine().check_invariants().unwrap();
}

#[test]
fn double_click_deadline_menu_error_emits_no_trailing_ok() {
    let (mut sim, c1) = setup_alpha_session();
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-n",
        "DoubleClick1Pane",
        "display-message",
        "dc",
    ]);
    for _ in 0..2 {
        let _ = sim.send_mouse(
            c1,
            RawMouseEvent {
                x: 2,
                y: 1,
                kind: MouseEventKind::Down(MouseButton::Button1),
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        );
        let _ = sim.send_mouse(
            c1,
            RawMouseEvent {
                x: 2,
                y: 1,
                kind: MouseEventKind::Up(Some(MouseButton::Button1)),
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        );
    }
    let open = sim.run_strs(&[
        "display-menu",
        "-M",
        "-O",
        "-c",
        "/dev/ttys001",
        "-t",
        "%0",
        "-x",
        "0",
        "-y",
        "0",
        "Bad",
        "b",
        "{",
    ]);
    assert_eq!(open.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    let _ = sim.send_mouse(
        c1,
        RawMouseEvent {
            x: 2,
            y: 1,
            kind: MouseEventKind::Move,
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(
        sim.engine()
            .window_menu_snapshot(WindowId::new(0))
            .unwrap()
            .choice,
        Some(0)
    );
    sim.advance_ms(1_000);
    let expired = sim.submit_input(Input::Deadline);
    assert_eq!(
        reply_pairs(&expired),
        vec![(
            None,
            ReplyKind::Error {
                message: b"syntax error".to_vec(),
            }
        )]
    );
    sim.engine().check_invariants().unwrap();
}

fn trigger_deferred_chooser_facts(
    engine: &mut multiplexer_engine::Engine,
    term: ClientId,
    pane: PaneId,
    now: &mut u64,
    value: &[u8],
) {
    let mut out = Output::new();
    *now += 1;
    engine.submit(
        *now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"refresh-client", b"-S"],
        },
        &mut out,
    );
    let rebuild_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }).then_some(r.id))
        .unwrap();
    fill_output_and_drop_controls(engine, now, &mut out);
    let answers = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(value),
    }];
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: rebuild_req,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        &mut out,
    );
    assert_eq!(out.dropped_requests(), 0);
}

#[test]
fn deferred_chooser_facts_finish_after_viewer_switches_and_drop_when_mode_ends() {
    let (mut engine, term, pane, mut now) = setup_chooser_redraw_bound_engine();
    let mut out = Output::new();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"choose-tree", b"-F", b"#{pane_id}:#{history_all_bytes}"],
        },
        &mut out,
    );
    let init_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }).then_some(r.id))
        .unwrap();
    let ans1 = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"111"),
    }];
    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Completion {
            request: init_req,
            outcome: CompletionOutcome::PaneFacts { answers: &ans1 },
        },
        &mut out,
    );

    trigger_deferred_chooser_facts(&mut engine, term, pane, &mut now, b"222");
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:111"
    ));

    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"switch-client", b"-c", b"term", b"-t", b"s0"],
        },
        &mut out,
    );
    assert!(
        !out.requests()
            .iter()
            .any(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }))
    );
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:222"
    ));

    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"switch-client", b"-c", b"term", b"-t", b"s1"],
        },
        &mut out,
    );
    let rebuild_req2 = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }).then_some(r.id))
        .unwrap();
    fill_output_and_drop_controls(&mut engine, &mut now, &mut out);
    let ans3 = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"333"),
    }];
    now += 1;
    engine.submit(
        now,
        Input::Completion {
            request: rebuild_req2,
            outcome: CompletionOutcome::PaneFacts { answers: &ans3 },
        },
        &mut out,
    );
    assert_eq!(out.dropped_requests(), 0);
    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::KeyInput {
            client: term,
            key: parse_key(b"q"),
        },
        &mut out,
    );
    assert!(engine.pane_tree_snapshot(pane, 80, 23).is_none());
    out.clear();
    now += 1;
    engine.submit(now, Input::Deadline, &mut out);
    assert!(out.requests().is_empty());
    engine.check_invariants().unwrap();
}

fn find_pane_fact_request(out: &Output) -> (multiplexer_engine::RequestId, Vec<PaneFactQuery>) {
    out.requests()
        .iter()
        .find_map(|r| match &r.kind {
            RequestKind::QueryPaneFacts { queries } => Some((r.id, queries.clone())),
            _ => None,
        })
        .unwrap()
}

fn complete_history_facts(
    engine: &mut multiplexer_engine::Engine,
    now: &mut u64,
    req_id: multiplexer_engine::RequestId,
    queries: &[PaneFactQuery],
    value: &[u8],
    out: &mut Output,
) {
    let answers: Vec<PaneFactAnswer<'_>> = queries
        .iter()
        .map(|q| PaneFactAnswer {
            query: q.as_ref(),
            value: PaneFactAnswerValue::Bytes(value),
        })
        .collect();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        out,
    );
}

fn complete_search_facts(
    engine: &mut multiplexer_engine::Engine,
    now: &mut u64,
    req_id: multiplexer_engine::RequestId,
    queries: &[PaneFactQuery],
    matched_row: Option<u32>,
    out: &mut Output,
) {
    let answers: Vec<PaneFactAnswer<'_>> = queries
        .iter()
        .map(|q| PaneFactAnswer {
            query: q.as_ref(),
            value: PaneFactAnswerValue::Search { matched_row },
        })
        .collect();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        out,
    );
}

fn setup_two_round_deferred_chooser() -> (multiplexer_engine::Engine, ClientId, PaneId, u64, Output)
{
    let (mut engine, term, pane, mut now) = setup_chooser_redraw_bound_engine();
    let mut out = Output::new();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[
                b"choose-tree",
                b"-F",
                b"#{pane_id}:#{?#{==:#{history_all_bytes},2},#{?#{C:needle},hit,miss},init}",
            ],
        },
        &mut out,
    );
    let (init_req, init_queries) = find_pane_fact_request(&out);
    out.clear();
    complete_history_facts(
        &mut engine,
        &mut now,
        init_req,
        &init_queries,
        b"1",
        &mut out,
    );
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:init"
    ));
    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"refresh-client", b"-S"],
        },
        &mut out,
    );
    let (rebuild_req, rebuild_queries) = find_pane_fact_request(&out);
    fill_output_and_drop_controls(&mut engine, &mut now, &mut out);
    complete_history_facts(
        &mut engine,
        &mut now,
        rebuild_req,
        &rebuild_queries,
        b"2",
        &mut out,
    );
    assert_eq!(out.dropped_requests(), 0);
    (engine, term, pane, now, out)
}

#[test]
fn deferred_chooser_rebuild_needing_more_facts_stays_kept_when_output_full() {
    let (mut engine, term, pane, mut now, mut out) = setup_two_round_deferred_chooser();
    let replies_before = out.replies().len();
    now += 1;
    engine.submit(now, Input::ClientDisconnected { client: term }, &mut out);
    assert_eq!(out.dropped_requests(), 0);
    assert_eq!(
        out.replies()[replies_before..]
            .iter()
            .map(|r| &r.kind)
            .collect::<Vec<_>>(),
        vec![&ReplyKind::Ok { lines: Vec::new() }]
    );
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:init"
    ));

    out.clear();
    now += 1;
    engine.submit(now, Input::Deadline, &mut out);
    assert_eq!(out.dropped_requests(), 0);
    let (round2_req, round2_queries) = find_pane_fact_request(&out);
    assert!(!round2_queries.is_empty());
    assert!(round2_queries.iter().all(|q| matches!(
        &q.kind,
        PaneFactQueryKind::PaneSearch { pattern, .. } if pattern == b"needle"
    )));
    out.clear();
    complete_search_facts(
        &mut engine,
        &mut now,
        round2_req,
        &round2_queries,
        Some(1),
        &mut out,
    );
    assert_eq!(out.dropped_requests(), 0);
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:hit"
    ));
    engine.check_invariants().unwrap();
}

#[test]
fn async_chooser_fact_wrong_completion_keeps_request_pending() {
    let (mut engine, term, pane, mut now) = setup_chooser_redraw_bound_engine();
    let mut out = Output::new();
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"choose-tree", b"-F", b"#{pane_id}:#{history_all_bytes}"],
        },
        &mut out,
    );
    let (init_req, init_queries) = find_pane_fact_request(&out);
    out.clear();
    complete_history_facts(
        &mut engine,
        &mut now,
        init_req,
        &init_queries,
        b"1",
        &mut out,
    );
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:1"
    ));

    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Command {
            client: Some(term),
            caller: Caller::empty(),
            arguments: &[b"refresh-client", b"-S"],
        },
        &mut out,
    );
    let (rebuild_req, rebuild_queries) = find_pane_fact_request(&out);

    out.clear();
    now += 1;
    engine.submit(
        now,
        Input::Completion {
            request: rebuild_req,
            outcome: CompletionOutcome::FileWritten,
        },
        &mut out,
    );
    assert_eq!(
        out.replies(),
        &[multiplexer_engine::Reply {
            command: None,
            kind: ReplyKind::Error {
                message: b"completion does not match waiting request".to_vec(),
            },
        }]
    );
    assert!(out.requests().is_empty());
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:1"
    ));

    out.clear();
    complete_history_facts(
        &mut engine,
        &mut now,
        rebuild_req,
        &rebuild_queries,
        b"2",
        &mut out,
    );
    assert!(out.replies().is_empty());
    assert!(out.requests().iter().any(|r| matches!(
        r.kind,
        RequestKind::RedrawClient {
            client,
            scope: RedrawScope::All,
        } if client == term
    )));
    assert!(tree_rows_contain(
        &engine.pane_tree_snapshot(pane, 80, 23).unwrap().rows,
        b"%1:2"
    ));
    engine.check_invariants().unwrap();
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WrongCompletionSnapshot {
    sessions: Vec<(SessionId, Vec<u8>, u32, u32)>,
    windows: Vec<(
        WindowId,
        Vec<u8>,
        u32,
        u32,
        Option<PaneId>,
        Option<PaneId>,
        PaneId,
        u32,
    )>,
    panes: Vec<(
        PaneId,
        WindowId,
        u32,
        u32,
        u32,
        u32,
        Option<multiplexer_engine::PaneModeInfo>,
    )>,
    clients: Vec<(ClientId, Option<SessionId>, bool, bool, Option<Vec<u8>>)>,
    tree_rows: Option<Vec<Vec<u8>>>,
    waiting_text: Option<Vec<u8>>,
    default_shell: Vec<u8>,
    deadline: Option<u64>,
    message_log: Vec<(u32, Vec<u8>)>,
}

fn snapshot_wrong_completion_state(
    engine: &multiplexer_engine::Engine,
    now_ms: u64,
    chooser_pane: PaneId,
) -> WrongCompletionSnapshot {
    let state = engine.state();
    let mut sids = Vec::new();
    state.collect_sessions(&mut sids);
    sids.sort_unstable();
    let sessions = sids
        .into_iter()
        .filter_map(|sid| {
            let s = state.session(sid)?;
            let attached = state.session_attached_count(sid).unwrap_or(0);
            Some((sid, s.name.to_vec(), s.current_window_index, attached))
        })
        .collect();

    let mut wids = Vec::new();
    state.collect_windows(&mut wids);
    wids.sort_unstable();
    let windows = wids
        .into_iter()
        .filter_map(|wid| {
            let w = state.window(wid)?;
            Some((
                wid,
                w.name.to_vec(),
                w.width,
                w.height,
                state.window_zoomed_pane(wid),
                state.window_modal_pane(wid),
                w.active_pane,
                w.pane_count,
            ))
        })
        .collect();

    let mut pane_windows = Vec::new();
    state.collect_pane_windows(&mut pane_windows);
    pane_windows.sort_unstable_by_key(|&(pid, _)| pid);
    let panes = pane_windows
        .into_iter()
        .filter_map(|(pid, wid)| {
            let p = state.pane(pid)?;
            Some((
                pid,
                wid,
                p.rect.x,
                p.rect.y,
                p.rect.width,
                p.rect.height,
                engine.pane_mode_info(pid),
            ))
        })
        .collect();

    snapshot_wrong_completion_tail(engine, now_ms, chooser_pane, sessions, windows, panes)
}

fn snapshot_wrong_completion_tail(
    engine: &multiplexer_engine::Engine,
    now_ms: u64,
    chooser_pane: PaneId,
    sessions: Vec<(SessionId, Vec<u8>, u32, u32)>,
    windows: Vec<(
        WindowId,
        Vec<u8>,
        u32,
        u32,
        Option<PaneId>,
        Option<PaneId>,
        PaneId,
        u32,
    )>,
    panes: Vec<(
        PaneId,
        WindowId,
        u32,
        u32,
        u32,
        u32,
        Option<multiplexer_engine::PaneModeInfo>,
    )>,
) -> WrongCompletionSnapshot {
    let state = engine.state();
    let mut cids = Vec::new();
    state.collect_clients(&mut cids);
    cids.sort_unstable();
    let clients = cids
        .into_iter()
        .filter_map(|cid| {
            let c = state.client(cid)?;
            let details = engine.client_details(cid);
            Some((
                cid,
                c.session,
                engine.client_prompt_snapshot(cid).is_some(),
                details.as_ref().is_some_and(|d| d.has_popup),
                engine.client_message(cid).map(<[u8]>::to_vec),
            ))
        })
        .collect();
    let tree_rows = engine
        .pane_tree_snapshot(chooser_pane, 80, 23)
        .map(|snap| snap.rows);
    let mut view = TreeViewBuffer::new();
    let waiting_text = engine
        .build_pane_tree_view(chooser_pane, now_ms, 0, 0, &mut view)
        .ok()
        .filter(|&built| built)
        .and_then(|_| view.waiting_box().map(|_| view.waiting_text().to_vec()));
    let mut default_shell = Vec::new();
    let target = multiplexer_engine::FormatTarget {
        session: Some(SessionId::new(0)),
        ..multiplexer_engine::FormatTarget::empty()
    };
    engine
        .expand_format_into(now_ms, b"#{default-shell}", target, &mut default_shell)
        .unwrap();
    let message_log = engine
        .message_log()
        .map(|entry| (entry.number, entry.text.to_vec()))
        .collect();
    WrongCompletionSnapshot {
        sessions,
        windows,
        panes,
        clients,
        tree_rows,
        waiting_text,
        default_shell,
        deadline: engine.deadline(),
        message_log,
    }
}

fn assert_wrong_completion_unchanged(
    engine: &mut multiplexer_engine::Engine,
    now_ms: &mut u64,
    chooser_pane: PaneId,
    request: multiplexer_engine::RequestId,
    wrong: CompletionOutcome<'_>,
) {
    let snap_time = *now_ms;
    let before = snapshot_wrong_completion_state(engine, snap_time, chooser_pane);
    let mut out = Output::new();
    *now_ms += 1;
    engine.submit(
        *now_ms,
        Input::Completion {
            request,
            outcome: wrong,
        },
        &mut out,
    );
    assert_eq!(
        out.replies(),
        &[multiplexer_engine::Reply {
            command: None,
            kind: ReplyKind::Error {
                message: b"completion does not match waiting request".to_vec(),
            },
        }]
    );
    assert!(out.requests().is_empty());
    let after = snapshot_wrong_completion_state(engine, snap_time, chooser_pane);
    assert_eq!(after, before);
}

#[test]
fn customize_shell_check_wrong_completion_keeps_request_pending() {
    let (mut sim, client) = setup_alpha_session();
    let pane = PaneId::new(0);
    let _ = sim.run_strs(&["set-option", "-g", "status-interval", "0"]);
    let _ = sim.run_strs(&["set-option", "-g", "default-shell", "/bin/sh"]);
    let _ = run_client_strs(&mut sim, client, &["customize-mode", "-F", "opt"]);
    let _ = send_keys(&mut sim, client, &[b"j", b"Right", b"/"]);
    type_ascii(&mut sim, client, b"default-shell");
    let _ = send_keys(&mut sim, client, &[b"Enter", b"Enter", b"C-u"]);
    type_ascii(&mut sim, client, b"/bin/zsh");

    let mut now = sim.now_ms() + 1;
    let mut out = Output::new();
    sim.engine_mut().submit(
        now,
        Input::KeyInput {
            client,
            key: parse_key(b"Enter"),
        },
        &mut out,
    );
    let check_req = out
        .requests()
        .iter()
        .find_map(|r| match &r.kind {
            RequestKind::CheckExecutable { path } if path == b"/bin/zsh" => Some(r.id),
            _ => None,
        })
        .expect("customize prompt emits CheckExecutable for default-shell");

    assert_wrong_completion_unchanged(
        sim.engine_mut(),
        &mut now,
        pane,
        check_req,
        CompletionOutcome::FileWritten,
    );

    out.clear();
    now += 1;
    sim.engine_mut().submit(
        now,
        Input::Completion {
            request: check_req,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut out,
    );
    assert!(out.replies().is_empty());
    assert!(out.requests().iter().any(|r| matches!(
        r.kind,
        RequestKind::RedrawClient {
            client: c,
            scope: RedrawScope::All,
        } if c == client
    )));
    assert_eq!(
        snapshot_wrong_completion_state(sim.engine(), now, pane).default_shell,
        b"/bin/zsh"
    );
    sim.engine().check_invariants().unwrap();
}

#[test]
fn chooser_editor_wrong_completion_keeps_request_pending() {
    let (mut sim, client) = setup_alpha_session();
    let pane = PaneId::new(0);
    sim.set_executable(b"/bin/zsh", ExecutableCheck::Executable);
    let _ = sim.run_strs(&["set-option", "-g", "status-interval", "0"]);
    let _ = sim.run_strs(&["set-option", "-s", "editor", "vi"]);
    let _ = sim.run_strs(&["set-option", "-g", "default-shell", "/bin/zsh"]);
    let _ = run_client_strs(&mut sim, client, &["customize-mode", "-F", "opt"]);
    let _ = send_keys(&mut sim, client, &[b"j", b"Right", b"/"]);
    type_ascii(&mut sim, client, b"default-shell");
    let _ = sim.send_key(client, parse_key(b"Enter"));

    let mut now = sim.now_ms() + 1;
    let mut out = Output::new();
    sim.engine_mut().submit(
        now,
        Input::KeyInput {
            client,
            key: parse_key(b"e"),
        },
        &mut out,
    );
    let create_req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CreateTempFile { .. }).then_some(r.id))
        .expect("editor emits CreateTempFile");
    assert_wrong_completion_unchanged(
        sim.engine_mut(),
        &mut now,
        pane,
        create_req,
        CompletionOutcome::FileWritten,
    );

    out.clear();
    now += 1;
    sim.engine_mut().submit(
        now,
        Input::Completion {
            request: create_req,
            outcome: CompletionOutcome::TempFileCreated {
                path: b"/tmp/edit-shell",
            },
        },
        &mut out,
    );
    let shell_req = out
        .requests()
        .iter()
        .find_map(|r| match &r.kind {
            RequestKind::CheckExecutable { path } if path == b"/bin/zsh" => Some(r.id),
            _ => None,
        })
        .expect("editor emits CheckExecutable for default-shell");
    assert_wrong_completion_unchanged(
        sim.engine_mut(),
        &mut now,
        pane,
        shell_req,
        CompletionOutcome::FileWritten,
    );

    let read_req = advance_editor_start_and_exit(sim.engine_mut(), &mut now, pane, shell_req);
    advance_editor_read_and_apply(sim.engine_mut(), &mut now, pane, read_req);
    sim.engine().check_invariants().unwrap();
}

fn advance_editor_start_and_exit(
    engine: &mut multiplexer_engine::Engine,
    now: &mut u64,
    pane: PaneId,
    shell_req: multiplexer_engine::RequestId,
) -> multiplexer_engine::RequestId {
    let mut out = Output::new();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: shell_req,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut out,
    );
    let (start_req, editor_pane) = out
        .requests()
        .iter()
        .find_map(|r| match r.kind {
            RequestKind::StartPane { pane: p, .. } => Some((r.id, p)),
            _ => None,
        })
        .expect("editor emits StartPane");
    assert_wrong_completion_unchanged(engine, now, pane, start_req, CompletionOutcome::FileWritten);

    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: start_req,
            outcome: CompletionOutcome::Started { pid: 4242 },
        },
        &mut out,
    );
    assert_eq!(
        snapshot_wrong_completion_state(engine, *now, pane).waiting_text,
        Some(b"WAITING FOR EDITOR (PID 4242)".to_vec())
    );

    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::PaneExited {
            pane: editor_pane,
            status: PaneExitStatus::Exited(0),
        },
        &mut out,
    );
    out.requests()
        .iter()
        .find_map(|r| match &r.kind {
            RequestKind::ReadFile { path } if path == b"/tmp/edit-shell" => Some(r.id),
            _ => None,
        })
        .expect("editor emits ReadFile after pane exit")
}

fn advance_editor_read_and_apply(
    engine: &mut multiplexer_engine::Engine,
    now: &mut u64,
    pane: PaneId,
    read_req: multiplexer_engine::RequestId,
) {
    assert_wrong_completion_unchanged(engine, now, pane, read_req, CompletionOutcome::FileWritten);

    let mut out = Output::new();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: read_req,
            outcome: CompletionOutcome::FileRead {
                contents: b"/bin/ksh\n",
            },
        },
        &mut out,
    );
    assert!(out.requests().iter().any(|r| matches!(
        &r.kind,
        RequestKind::RemoveFile { path } if path == b"/tmp/edit-shell"
    )));
    let opt_shell_req = out
        .requests()
        .iter()
        .find_map(|r| match &r.kind {
            RequestKind::CheckExecutable { path } if path == b"/bin/ksh" => Some(r.id),
            _ => None,
        })
        .expect("editor emits CheckExecutable for edited default-shell");
    assert_wrong_completion_unchanged(
        engine,
        now,
        pane,
        opt_shell_req,
        CompletionOutcome::FileWritten,
    );

    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: opt_shell_req,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut out,
    );
    assert!(out.replies().is_empty());
    let final_snap = snapshot_wrong_completion_state(engine, *now, pane);
    assert_eq!(final_snap.waiting_text, None);
    assert_eq!(final_snap.default_shell, b"/bin/ksh");
}

#[test]
fn choose_tree_tag_key_keeps_cursor_for_send_keys_and_advances_for_client_key() {
    let (mut sim, client) = setup_alpha_session_utc();
    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", "w1", "cat", "-"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "alpha", "-n", "w2", "cat", "-"]);
    let pane = PaneId::new(0);

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    assert_eq!(
        sim.engine()
            .pane_tree_snapshot(pane, 80, 23)
            .unwrap()
            .current,
        Some(1)
    );
    let _ = sim.run_strs(&["send-keys", "-t", "alpha:0.0", "t"]);
    let after_send_keys = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap();
    assert_eq!(after_send_keys.tagged_count, 1);
    assert_eq!(after_send_keys.current, Some(1));
    let _ = sim.run_list(&[b"send-keys", b"-t", b"alpha:0.0", b"Enter"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "alpha", "#{window_name}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"win0".to_vec()],
        }
    );

    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = send_keys(&mut sim, client, &[b"t"]);
    let after_client_key = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap();
    assert_eq!(after_client_key.tagged_count, 1);
    assert_eq!(after_client_key.current, Some(2));
    let _ = send_keys(&mut sim, client, &[b"Enter"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "alpha", "#{window_name}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"w1".to_vec()],
        }
    );

    let _ = sim.run_strs(&["select-window", "-t", "alpha:0"]);
    let _ = run_client_strs(&mut sim, client, &["choose-tree", "-w"]);
    let _ = sim.run_list(&[b"send-keys", b"-K", b"-t", b"alpha:0.0", b"t"]);
    let after_send_keys_k = sim.engine().pane_tree_snapshot(pane, 80, 23).unwrap();
    assert_eq!(after_send_keys_k.tagged_count, 1);
    assert_eq!(after_send_keys_k.current, Some(2));
    let _ = sim.run_list(&[b"send-keys", b"-K", b"-t", b"alpha:0.0", b"Enter"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "alpha", "#{window_name}"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"w1".to_vec()],
        }
    );
}

#[test]
fn queued_terminal_key_batches_reach_waiting_prompt_and_run_trailing_keys() {
    let (mut sim, client) = setup_alpha_session_utc();
    let _ = sim.run_strs(&["bind-key", "-n", "F9", "set-option -g @after-f9 yes"]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-n",
        "F8",
        "command-prompt -N -p num \"set-option -g @num '%%'\"",
    ]);
    let _ = sim.run_strs(&[
        "bind-key",
        "-n",
        "F7",
        "command-prompt -1 -p k \"set-option -g @k1 '%%'\"",
    ]);

    let _ = sim.run_list_as(Some(client), Caller::empty(), &[b"wait-for", b"gate1"]);
    let _ = send_keys(&mut sim, client, &[b"C-b", b":"]);
    type_ascii(&mut sim, client, b"set-option -g @batch1 yes");
    let _ = send_keys(&mut sim, client, &[b"Enter"]);
    let _ = sim.run_list(&[b"wait-for", b"-S", b"gate1"]);
    assert_eq!(
        sim.run_strs(&["show-option", "-gqv", "@batch1"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"yes".to_vec()],
        }
    );

    let _ = sim.run_list_as(Some(client), Caller::empty(), &[b"wait-for", b"gate2"]);
    let _ = send_keys(&mut sim, client, &[b"F8", b"4", b"2", b"F9"]);
    let _ = sim.run_list(&[b"wait-for", b"-S", b"gate2"]);
    assert_eq!(
        sim.run_strs(&["show-option", "-gqv", "@num"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"42".to_vec()],
        }
    );
    assert_eq!(
        sim.run_strs(&["show-option", "-gqv", "@after-f9"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"yes".to_vec()],
        }
    );

    let _ = sim.run_strs(&["set-option", "-gu", "@after-f9"]);
    let _ = sim.run_list_as(Some(client), Caller::empty(), &[b"wait-for", b"gate3"]);
    let _ = send_keys(&mut sim, client, &[b"F7", b"q", b"F9"]);
    let _ = sim.run_list(&[b"wait-for", b"-S", b"gate3"]);
    assert_eq!(
        sim.run_strs(&["show-option", "-gqv", "@k1"]).reply.kind,
        ReplyKind::Ok {
            lines: vec![b"q".to_vec()],
        }
    );
    assert_eq!(
        sim.run_strs(&["show-option", "-gqv", "@after-f9"])
            .reply
            .kind,
        ReplyKind::Ok {
            lines: vec![b"yes".to_vec()],
        }
    );
}
