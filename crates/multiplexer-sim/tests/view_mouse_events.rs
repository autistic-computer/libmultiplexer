use multiplexer_engine::{
    Caller, ClientBytesKind, ClientKind, ClientPeer, ClientTheme, ClientViewBuffer,
    ClientViewError, CompletionOutcome, CopyAction, EngineStartup, ExpandError, Input, MouseButton,
    MouseEncoding, MouseEventKind, MouseModifiers, PaneFactAnswer, PaneFactAnswerValue,
    PaneFactQuery, PaneFactQueryKind, PaneFactQueryKindRef, PaneFactQueryRef, PaneModeKind,
    PaneMouseModes, PaneSearchCase, PaneSearchMatch, PaneShellMark, PaneTerminalModes, RangeTarget,
    RawMouseEvent, RedrawScope, ReplyKind, RequestKind, StatusBarOverride, TerminalFeatures,
    VIEW_MESSAGE_BYTES_MAX,
};
use multiplexer_sim::{ClientAction, ScriptedCopyResult, Sim, StepOutcome};
use multiplexer_state::{ClientId, Limits, PaneId};

fn test_limits() -> Limits {
    Limits {
        sessions: 8,
        windows: 16,
        links: 32,
        panes: 32,
        panes_per_window: 16,
        queue_depth: 64,
    }
}

fn new_sim_with_client(features: TerminalFeatures) -> (Sim, ClientId) {
    let startup = EngineStartup {
        global_environment: vec![b"TZ=UTC".to_vec()],
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    sim.advance_ms(1_700_000_000_000);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "main", "-x", "80", "-y", "24"]);
    let step = sim.submit_input(Input::ClientConnected {
        name: b"c1",
        tty: b"/dev/pts/1",
        kind: ClientKind::Terminal,
        session: None,
        width: 80,
        height: 24,
        features,
        peer: ClientPeer::ServerOwner,
    });
    let client = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"attach-session", b"-t", b"main"],
    );
    (sim, client)
}

fn expand_line(sim: &mut Sim, client: ClientId, fmt: &[u8]) -> Vec<u8> {
    let name = sim.engine().state().client(client).unwrap().name.to_vec();
    let step = sim.run_list(&[b"display-message", b"-p", b"-c", &name, fmt]);
    match &step.replies[0].kind {
        ReplyKind::Ok { lines } => lines.first().cloned().unwrap_or_default(),
        other => panic!("expected Ok line, got {other:?}"),
    }
}

#[test]
fn client_view_reports_layout_borders_status_overrides_and_overlays() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "main"]);
    let _ = sim.run_strs(&["set-window-option", "pane-border-status", "top"]);
    let _ = sim.run_strs(&["select-pane", "-m", "-t", "%0"]);

    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    assert_eq!(view.client(), client);
    assert_eq!(view.client_width(), 80);
    assert_eq!(view.client_height(), 24);
    assert_eq!(view.window_width(), 80);
    assert_eq!(view.window_height(), 23);
    assert_eq!(view.status_lines().len(), 1);
    assert_eq!(view.panes().len(), 2);
    assert_eq!(view.pane_status_lines().len(), 2);
    assert_eq!(view.marked_pane(), Some(PaneId::new(0)));
    assert_eq!(view.active_pane(), Some(PaneId::new(1)));
    assert_eq!(view.status_override(), StatusBarOverride::None);
    assert_eq!(view.overlays().menu_client, None);
    assert_eq!(view.overlays().display_panes, None);
    assert!(!view.window_view().runs().is_empty());

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"display-message", b"hello-bar"],
    );
    sim.build_client_view(client, &mut view).unwrap();
    assert!(matches!(
        view.status_override(),
        StatusBarOverride::Message { row: 23, .. }
    ));
    assert_eq!(view.override_text(), b"hello-bar");

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"command-prompt", b"-p", b"go", b"display-message '%%'"],
    );
    sim.build_client_view(client, &mut view).unwrap();
    assert!(matches!(
        view.status_override(),
        StatusBarOverride::Prompt { row: 23, .. }
    ));

    let _ = sim.send_key(client, multiplexer_engine::KeyCode::from_raw(0x1b));
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"display-menu",
            b"-T",
            b"M",
            b"One",
            b"1",
            b"display-message ok",
        ],
    );
    sim.build_client_view(client, &mut view).unwrap();
    assert_eq!(view.overlays().menu_client, Some(client));
    let _ = sim.send_key(client, multiplexer_engine::KeyCode::from_raw(0x1b));

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"display-panes", b"-d", b"0", b"select-pane -t '%%'"],
    );
    sim.build_client_view(client, &mut view).unwrap();
    let overlay = view
        .overlays()
        .display_panes
        .expect("display-panes overlay");
    assert_eq!(overlay.pane, PaneId::new(1));
    assert_eq!(overlay.source_window, view.window().unwrap());
}

#[test]
fn mouse_default_bindings_select_pane_window_resize_border_and_enter_copy_mode() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "main"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "main", "-n", "two"]);
    assert_eq!(expand_line(&mut sim, client, b"#{pane_id}"), b"%1");

    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    let pane0_rect = view.panes()[0].rect;
    let border_x = pane0_rect.x + pane0_rect.width;

    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 2,
            y: 2,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 2,
            y: 2,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(expand_line(&mut sim, client, b"#{pane_id}"), b"%0");

    let status_row = view.status_bar().status_row.unwrap();
    let win1_x = view.status_lines()[0]
        .ranges()
        .iter()
        .find(|r| r.target == RangeTarget::Window(1))
        .expect("window 1 status range")
        .start;
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: win1_x,
            y: status_row,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: win1_x,
            y: status_row,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(expand_line(&mut sim, client, b"#{window_index}"), b"1");

    let _ = sim.run_strs(&["select-window", "-t", "main:0"]);
    let width_before = expand_line(&mut sim, client, b"#{pane_width}");
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: border_x,
            y: 5,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: border_x + 5,
            y: 5,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: border_x + 5,
            y: 5,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let width_after = expand_line(&mut sim, client, b"#{pane_width}");
    assert_ne!(width_before, width_after);

    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 2,
            y: 2,
            kind: MouseEventKind::WheelUp,
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Copy)
    );
}

#[test]
fn mouse_targets_formats_forwarding_commands_and_overlays() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "main"]);
    let _ = sim.set_pane_mouse_modes(
        PaneId::new(0),
        PaneMouseModes::STANDARD
            .union(PaneMouseModes::SGR)
            .union(PaneMouseModes::ALL),
    );
    assert_eq!(
        expand_line(
            &mut sim,
            client,
            b"#{mouse_any_flag}:#{mouse_standard_flag}:#{mouse_sgr_flag}:#{mouse_all_flag}:#{mouse_button_flag}:#{mouse_utf8_flag}"
        ),
        b"0:0:0:0:0:0"
    );
    let _ = sim.run_strs(&["select-pane", "-t", "%0"]);
    assert_eq!(
        expand_line(
            &mut sim,
            client,
            b"#{mouse_any_flag}:#{mouse_standard_flag}:#{mouse_sgr_flag}:#{mouse_all_flag}:#{mouse_button_flag}:#{mouse_utf8_flag}"
        ),
        b"1:1:1:1:0:0"
    );

    let bind_step = sim.run_text_as(
        Some(client),
        Caller::empty(),
        b"bind-key -n MouseDown3Pane { set-option -gF @seen '#{mouse_x},#{mouse_y},#{mouse_pane}' ; send-keys -t '{mouse}' -M }",
    );
    assert!(
        matches!(bind_step.replies[0].kind, ReplyKind::Ok { .. }),
        "bind_step={bind_step:?}"
    );
    let step = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 3,
            y: 4,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(expand_line(&mut sim, client, b"#{@seen}"), b"3,4,%0");
    assert_eq!(step.pane_writes.len(), 1);
    assert_eq!(step.pane_writes[0].pane, PaneId::new(0));
    assert_eq!(step.pane_writes[0].data, b"\x1b[<2;4;5M");

    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 3,
            y: 4,
            kind: MouseEventKind::Up(Some(MouseButton::Button3)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );

    sim.push_copy_result(ScriptedCopyResult::default());
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"bind-key", b"-n", b"MouseDown2Pane", b"copy-mode -M"],
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 3,
            y: 4,
            kind: MouseEventKind::Down(MouseButton::Button2),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Copy)
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 3,
            y: 4,
            kind: MouseEventKind::Up(Some(MouseButton::Button2)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.run_strs(&["send-keys", "-X", "-t", "%0", "cancel"]);

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"display-panes", b"-d", b"0", b"select-pane -t '%%'"],
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 50,
            y: 4,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(expand_line(&mut sim, client, b"#{pane_id}"), b"%1");

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"display-menu",
            b"-M",
            b"-T",
            b"Pick",
            b"Mark",
            b"m",
            b"set-option -g @menu_ran yes",
        ],
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 40,
            y: 10,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 40,
            y: 10,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(expand_line(&mut sim, client, b"#{@menu_ran}"), b"yes");
}

#[test]
fn host_events_update_state_fire_hooks_and_emit_requests() {
    let (mut sim, client) =
        new_sim_with_client(TerminalFeatures::UTF8.union(TerminalFeatures::CLIPBOARD));
    for args in [
        &["set-option", "-s", "focus-events", "on"][..],
        &["set-option", "-s", "set-clipboard", "on"][..],
        &["set-hook", "-g", "client-focus-in", "set-option -g @cf in"][..],
        &[
            "set-hook",
            "-g",
            "client-focus-out",
            "set-option -g @cf out",
        ][..],
        &["set-hook", "-g", "pane-focus-in", "set-option -g @pf in"][..],
        &["set-hook", "-g", "pane-focus-out", "set-option -g @pf out"][..],
        &[
            "set-hook",
            "-g",
            "client-light-theme",
            "set-option -g @th light",
        ][..],
        &[
            "set-hook",
            "-g",
            "client-dark-theme",
            "set-option -g @th dark",
        ][..],
        &[
            "set-hook",
            "-g",
            "pane-set-clipboard",
            "set-option -gF @cb '#{hook_pane}'",
        ][..],
        &[
            "set-hook",
            "-g",
            "pane-shell-prompt",
            "set-option -gF @prompt '#{hook_pane}'",
        ][..],
        &[
            "set-hook",
            "-g",
            "pane-command-started",
            "set-option -gF @cstart '#{hook_pane}:#{hook_command_start_time}'",
        ][..],
        &[
            "set-hook",
            "-g",
            "pane-command-finished",
            "set-option -gF @cdone '#{hook_command_status}:#{hook_command_duration}'",
        ][..],
    ] {
        let out = sim.run_strs(args);
        assert!(
            matches!(out.reply.kind, ReplyKind::Ok { .. }),
            "{args:?} -> {out:?}"
        );
    }

    let _ = sim.send_client_focus(client, false);
    assert_eq!(expand_line(&mut sim, client, b"#{@cf}:#{@pf}"), b"out:out");
    let _ = sim.send_client_focus(client, true);
    assert_eq!(expand_line(&mut sim, client, b"#{@cf}:#{@pf}"), b"in:in");

    let theme_step = sim.send_client_theme(client, ClientTheme::Light);
    assert_eq!(
        expand_line(&mut sim, client, b"#{client_theme}:#{@th}"),
        b"light:light"
    );
    assert!(theme_step.client_actions.contains(&ClientAction::Redraw {
        client,
        scope: RedrawScope::All,
    }));
    let same_theme_step = sim.send_client_theme(client, ClientTheme::Light);
    assert!(
        !same_theme_step
            .client_actions
            .contains(&ClientAction::Redraw {
                client,
                scope: RedrawScope::All,
            })
    );
    assert!(
        same_theme_step
            .client_actions
            .contains(&ClientAction::QueryTerminalColours { client })
    );
    let _ = sim.send_client_theme(client, ClientTheme::Dark);
    assert_eq!(
        expand_line(&mut sim, client, b"#{client_theme}:#{@th}"),
        b"dark:dark"
    );

    let clip_step = sim.send_pane_set_clipboard(PaneId::new(0), b"copied-text");
    assert_eq!(expand_line(&mut sim, client, b"#{@cb}"), b"%0");
    assert_eq!(clip_step.clipboard.len(), 1);
    assert_eq!(clip_step.clipboard[0].client, Some(client));
    assert_eq!(clip_step.clipboard[0].data, b"copied-text");
    let buf = sim.run_strs(&["show-buffer"]);
    assert_eq!(
        buf.reply.kind,
        ReplyKind::OkRaw {
            data: b"copied-text".to_vec(),
        }
    );

    let _ = sim.send_pane_shell_mark(PaneId::new(0), PaneShellMark::Prompt);
    assert_eq!(expand_line(&mut sim, client, b"#{@prompt}"), b"%0");
    let _ = sim.send_pane_shell_mark(PaneId::new(0), PaneShellMark::CommandStarted);
    assert_eq!(
        expand_line(&mut sim, client, b"#{@cstart}"),
        b"%0:1700000000"
    );
    sim.advance_ms(3_000);
    let _ = sim.send_pane_shell_mark(
        PaneId::new(0),
        PaneShellMark::CommandFinished {
            exit_status: Some(42),
        },
    );
    assert_eq!(expand_line(&mut sim, client, b"#{@cdone}"), b"42:3");
}

fn control_lines(step: &StepOutcome, ctrl: ClientId) -> Vec<Vec<u8>> {
    step.client_bytes
        .iter()
        .filter(|msg| msg.client == ctrl && msg.kind == ClientBytesKind::Control)
        .map(|msg| msg.data.clone())
        .collect()
}

fn attach_control_client(sim: &mut Sim) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name: b"ctrl0",
        tty: b"",
        kind: ClientKind::Control,
        session: None,
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let ctrl = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    let _ = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"attach-session", b"-t", b"main"],
    );
    ctrl
}

fn mouse_event(x: u32, y: u32, kind: MouseEventKind) -> RawMouseEvent {
    RawMouseEvent {
        x,
        y,
        kind,
        modifiers: MouseModifiers::NONE,
        encoding: MouseEncoding::Sgr,
    }
}

#[test]
fn mouse_and_host_events_reach_control_clients_through_state_events() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["set-option", "-s", "set-clipboard", "on"]);
    let _ = sim.run_strs(&["split-window", "-h", "-t", "main"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "main", "-n", "two"]);
    let ctrl = attach_control_client(&mut sim);

    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    let border_x = view.panes()[0].rect.x + view.panes()[0].rect.width;
    let status_row = view.status_bar().status_row.unwrap();
    let win1_x = view.status_lines()[0]
        .ranges()
        .iter()
        .find(|r| r.target == RangeTarget::Window(1))
        .expect("window 1 status range")
        .start;

    let pane_click = sim.send_mouse(
        client,
        mouse_event(2, 2, MouseEventKind::Down(MouseButton::Button1)),
    );
    assert_eq!(
        control_lines(&pane_click, ctrl),
        vec![b"%window-pane-changed @0 %0".to_vec()]
    );
    let _ = sim.send_mouse(
        client,
        mouse_event(2, 2, MouseEventKind::Up(Some(MouseButton::Button1))),
    );

    let status_click = sim.send_mouse(
        client,
        mouse_event(
            win1_x,
            status_row,
            MouseEventKind::Down(MouseButton::Button1),
        ),
    );
    assert_eq!(
        control_lines(&status_click, ctrl),
        vec![
            b"%session-window-changed $0 @1".to_vec(),
            b"%client-session-changed c1 $0 main".to_vec(),
        ]
    );
    let _ = sim.send_mouse(
        client,
        mouse_event(
            win1_x,
            status_row,
            MouseEventKind::Up(Some(MouseButton::Button1)),
        ),
    );

    let _ = sim.run_strs(&["select-window", "-t", "main:0"]);
    let _ = sim.send_mouse(
        client,
        mouse_event(border_x, 5, MouseEventKind::Down(MouseButton::Button1)),
    );
    let drag = sim.send_mouse(
        client,
        mouse_event(border_x + 4, 5, MouseEventKind::Drag(MouseButton::Button1)),
    );
    let drag_lines = control_lines(&drag, ctrl);
    assert_eq!(drag_lines.len(), 1);
    assert!(drag_lines[0].starts_with(b"%layout-change @0 "));
    let _ = sim.send_mouse(
        client,
        mouse_event(
            border_x + 4,
            5,
            MouseEventKind::Up(Some(MouseButton::Button1)),
        ),
    );

    let _ = sim.run_strs(&["resize-pane", "-Z", "-t", "%0"]);
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"display-panes", b"-d", b"0", b"select-pane -t '%%'"],
    );
    let mode_click = sim.send_mouse(
        client,
        mouse_event(2, 2, MouseEventKind::Down(MouseButton::Button1)),
    );
    let mode_lines = control_lines(&mode_click, ctrl);
    assert!(
        mode_lines
            .iter()
            .any(|l| l.starts_with(b"%layout-change @0 "))
    );
    assert!(mode_lines.contains(&b"%pane-mode-changed %0".to_vec()));

    let clip = sim.send_pane_set_clipboard(PaneId::new(0), b"no-hook-clip");
    assert_eq!(
        control_lines(&clip, ctrl),
        vec![b"%paste-buffer-changed buffer0".to_vec()]
    );
}

#[test]
fn startup_timezone_expands_strftime_without_tz_env() {
    let startup = EngineStartup {
        time_zone: Some(b"UTC".to_vec()),
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    sim.advance_ms(3_600_000);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "tz"]);
    let step = sim.run_strs(&["display-message", "-p", "%H:%M"]);
    assert_eq!(
        step.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"01:00".to_vec()],
        }
    );
}

#[test]
fn oversized_message_errors_and_clears_view_buffer() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    assert_eq!(view.panes().len(), 1);

    let tmpl = b"#{p10000:session_name}".repeat(27);
    let msg_out = sim.run_list_as(Some(client), Caller::empty(), &[b"display-message", &tmpl]);
    assert!(
        matches!(
            msg_out.replies.first().map(|r| &r.kind),
            Some(ReplyKind::Ok { .. })
        ),
        "display-message reply: {:?}",
        msg_out.replies
    );
    assert_eq!(
        sim.engine().client_message(client).map(<[u8]>::len),
        Some(270_000)
    );
    let err = sim.build_client_view(client, &mut view).unwrap_err();
    assert_eq!(
        err,
        ClientViewError::MessageTooLong {
            len: 270_000,
            max: VIEW_MESSAGE_BYTES_MAX,
        }
    );
    assert!(view.panes().is_empty());
    assert!(view.status_lines().is_empty());
    assert!(view.window_view().runs().is_empty());
}

#[test]
fn modal_click_outside_closes_and_prompt_click_moves_cursor() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let modal_out = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"new-pane",
            b"-O",
            b"-C",
            b"-X",
            b"20",
            b"-Y",
            b"5",
            b"-x",
            b"20",
            b"-y",
            b"6",
        ],
    );
    assert!(matches!(modal_out.replies[0].kind, ReplyKind::Ok { .. }));
    assert_eq!(expand_line(&mut sim, client, b"#{window_panes}"), b"2");
    let _ = sim.run_strs(&[
        "bind-key",
        "-n",
        "MouseDown1Pane",
        "set-option -g @leaked 1",
    ]);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 1,
            y: 1,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(expand_line(&mut sim, client, b"#{window_panes}"), b"1");
    assert_eq!(expand_line(&mut sim, client, b"#{@leaked}"), b"");

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"command-prompt",
            b"-I",
            b"abcdef",
            b"-p",
            b"p",
            b"display-message '%%'",
        ],
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 5,
            y: 23,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    assert_eq!(view.override_cursor_x(), Some(5));
}

#[test]
fn copy_mode_drag_delivers_typed_mouse_actions() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["bind-key", "-n", "MouseDrag1Pane", "copy-mode -M"]);

    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 4,
            y: 3,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 6,
            y: 3,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 10,
            y: 5,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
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

    let actions: Vec<CopyAction> = sim
        .copy_actions()
        .iter()
        .map(|r| r.action.clone())
        .collect();
    assert!(actions.contains(&CopyAction::MouseDragStart { x: 4, y: 3 }));
    assert!(actions.contains(&CopyAction::MouseDragUpdate { x: 6, y: 3 }));
    assert!(actions.contains(&CopyAction::MouseDragUpdate { x: 10, y: 5 }));
    assert!(actions.contains(&CopyAction::MouseDragRelease { x: 10, y: 5 }));
}

#[test]
fn host_events_focus_theme_clipboard_selection_and_bare_shell_mark() {
    let (mut sim, client) =
        new_sim_with_client(TerminalFeatures::UTF8.union(TerminalFeatures::CLIPBOARD));
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "pane-focus-in",
        "set-option -g @pfi fired",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "pane-focus-out",
        "set-option -g @pfo fired",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "client-dark-theme",
        "set-option -g @dt fired",
    ]);
    let _ = sim.run_strs(&["set-option", "-s", "set-clipboard", "on"]);
    let _ = sim.set_pane_terminal_modes(
        PaneId::new(0),
        PaneTerminalModes {
            focus_events: true,
            theme_updates: true,
            ..PaneTerminalModes::default()
        },
    );

    let off_step = sim.send_client_focus(client, false);
    assert_eq!(expand_line(&mut sim, client, b"#{@pfo}"), b"fired");
    assert_eq!(off_step.pane_writes.len(), 1);
    assert_eq!(off_step.pane_writes[0].data, b"\x1b[O");

    let _ = sim.run_strs(&["set-option", "-s", "focus-events", "on"]);
    let focus_in = sim.send_client_focus(client, true);
    assert_eq!(expand_line(&mut sim, client, b"#{@pfi}"), b"fired");
    assert_eq!(focus_in.pane_writes.len(), 1);
    assert_eq!(focus_in.pane_writes[0].data, b"\x1b[I");

    let window = sim.engine().state().pane(PaneId::new(0)).unwrap().window;
    assert_eq!(sim.engine().window_theme(window), None);
    let t1 = sim.send_client_theme(client, ClientTheme::Dark);
    assert_eq!(sim.engine().window_theme(window), Some(ClientTheme::Dark));
    assert_eq!(expand_line(&mut sim, client, b"#{@dt}"), b"fired");
    assert!(
        t1.client_actions
            .contains(&ClientAction::QueryTerminalColours { client })
    );
    assert_eq!(t1.pane_writes.len(), 1);
    assert_eq!(t1.pane_writes[0].data, b"\x1b[?997;1n");

    let _ = sim.run_strs(&["set-option", "-g", "@dt", "cleared"]);
    let t2 = sim.send_client_theme(client, ClientTheme::Dark);
    assert_eq!(expand_line(&mut sim, client, b"#{@dt}"), b"fired");
    assert!(!t2.client_actions.contains(&ClientAction::Redraw {
        client,
        scope: RedrawScope::All,
    }));
    assert!(
        t2.client_actions
            .contains(&ClientAction::QueryTerminalColours { client })
    );
    assert!(t2.pane_writes.is_empty());

    let clip_p = sim.send_pane_set_clipboard_selection(PaneId::new(0), b"p!x", b"sel-data");
    assert_eq!(clip_p.clipboard.len(), 1);
    assert_eq!(clip_p.clipboard[0].selection, b"p");
    assert_eq!(clip_p.clipboard[0].data, b"sel-data");

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"display-message", b"-d", b"0", b"freeze-client"],
    );
    let clip_frozen = sim.send_pane_set_clipboard_selection(PaneId::new(0), b"c", b"skipped");
    assert!(clip_frozen.clipboard.is_empty());

    let _ = sim.send_pane_shell_mark(PaneId::new(0), PaneShellMark::CommandStarted);
    assert_eq!(
        expand_line(&mut sim, client, b"#{pane_command_running}"),
        b"1"
    );
    let _ = sim.send_pane_shell_mark(
        PaneId::new(0),
        PaneShellMark::CommandFinished { exit_status: None },
    );
    assert_eq!(
        expand_line(&mut sim, client, b"#{pane_command_running}"),
        b"0"
    );
    assert_eq!(
        expand_line(&mut sim, client, b"#{pane_command_status}"),
        b"0"
    );
}

#[test]
fn patched_mouse_and_host_events_reach_hooks_and_control_clients() {
    let (mut sim, client) =
        new_sim_with_client(TerminalFeatures::UTF8.union(TerminalFeatures::CLIPBOARD));
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let _ = sim.run_strs(&["set-option", "-s", "set-clipboard", "on"]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "window-layout-changed",
        "set-option -g @wlc fired",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "window-pane-changed",
        "set-option -g @wpc fired",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "client-dark-theme",
        "rename-window -t main:0 themed",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "pane-focus-out",
        "rename-window -t main:0 pane-out",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "pane-focus-in",
        "rename-window -t main:0 pane-in",
    ]);
    let _ = sim.run_strs(&[
        "set-hook",
        "-g",
        "client-focus-out",
        "rename-window -t main:0 client-out",
    ]);
    let ctrl = attach_control_client(&mut sim);

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[
            b"new-pane",
            b"-O",
            b"-C",
            b"-X",
            b"20",
            b"-Y",
            b"5",
            b"-x",
            b"20",
            b"-y",
            b"6",
        ],
    );
    let _ = sim.run_strs(&["set-option", "-g", "@wlc", ""]);
    let _ = sim.run_strs(&["set-option", "-g", "@wpc", ""]);
    let modal_close = sim.send_mouse(
        client,
        mouse_event(1, 1, MouseEventKind::Down(MouseButton::Button1)),
    );
    let modal_lines = control_lines(&modal_close, ctrl);
    assert!(
        modal_lines
            .iter()
            .any(|l| l.starts_with(b"%layout-change @0 "))
    );
    assert!(modal_lines.contains(&b"%window-pane-changed @0 %0".to_vec()));
    assert_eq!(expand_line(&mut sim, client, b"#{@wlc}"), b"fired");
    assert_eq!(expand_line(&mut sim, client, b"#{@wpc}"), b"fired");

    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"split-window", b"-h", b"-t", b"%0"],
    );
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"split-window", b"-v", b"-t", b"%0"],
    );
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"split-window", b"-v", b"-t", b"%2"],
    );
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    let mid_x = view.panes()[0].rect.x + view.panes()[0].rect.width;
    let mid_y = view.panes()[0].rect.y + view.panes()[0].rect.height;
    let _ = sim.run_strs(&["set-option", "-g", "@wlc", ""]);
    let resized_before = sim.resized_panes().len();
    let _ = sim.send_mouse(
        client,
        mouse_event(mid_x, mid_y, MouseEventKind::Down(MouseButton::Button1)),
    );
    let drag = sim.send_mouse(
        client,
        mouse_event(
            mid_x + 3,
            mid_y + 2,
            MouseEventKind::Drag(MouseButton::Button1),
        ),
    );
    let drag_lines = control_lines(&drag, ctrl);
    assert_eq!(drag_lines.len(), 1);
    assert!(drag_lines[0].starts_with(b"%layout-change @0 "));
    assert!(sim.resized_panes().len() >= resized_before + 4);
    assert_eq!(expand_line(&mut sim, client, b"#{@wlc}"), b"fired");
    let _ = sim.send_mouse(
        client,
        mouse_event(
            mid_x + 3,
            mid_y + 2,
            MouseEventKind::Up(Some(MouseButton::Button1)),
        ),
    );

    let theme_step = sim.send_client_theme(client, ClientTheme::Dark);
    assert_eq!(
        control_lines(&theme_step, ctrl),
        vec![b"%window-renamed @0 themed".to_vec()]
    );

    let _ = sim.send_client_focus(ctrl, false);
    let focus_out_step = sim.send_client_focus(client, false);
    assert_eq!(
        control_lines(&focus_out_step, ctrl),
        vec![
            b"%window-renamed @0 pane-out".to_vec(),
            b"%window-renamed @0 client-out".to_vec(),
        ]
    );
    let focus_in_step = sim.send_client_focus(client, true);
    assert_eq!(
        control_lines(&focus_in_step, ctrl),
        vec![b"%window-renamed @0 pane-in".to_vec()]
    );

    let clip_step = sim.send_pane_set_clipboard_selection(PaneId::new(0), b"p", b"sel-ctrl");
    assert_eq!(
        control_lines(&clip_step, ctrl),
        vec![b"%paste-buffer-changed buffer0".to_vec()]
    );
}

#[test]
fn view_build_with_facts_asks_once_and_stores_nothing() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    let _ = sim.run_strs(&["set-option", "-g", "status-left-length", "20"]);
    let _ = sim.run_strs(&["set-option", "-g", "status-left", "S=#{C:needle}"]);
    let _ = sim.run_strs(&["set-option", "-gw", "pane-border-status", "top"]);
    let _ = sim.run_strs(&["set-option", "-gw", "pane-border-format", "B=#{C:edge}"]);

    let mut view = ClientViewBuffer::new();
    let missing = sim
        .engine()
        .build_client_view_with_facts(client, sim.now_ms(), &[], &mut view)
        .unwrap_err();
    let expected_queries = vec![
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::PaneSearch {
                pattern: b"edge".to_vec(),
                matching: PaneSearchMatch::Glob,
                case: PaneSearchCase::Sensitive,
            },
        },
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::PaneSearch {
                pattern: b"needle".to_vec(),
                matching: PaneSearchMatch::Glob,
                case: PaneSearchCase::Sensitive,
            },
        },
    ];
    let ClientViewError::Expand(ExpandError::NeedFacts(got_queries)) = missing else {
        panic!("expected NeedFacts, got {missing:?}");
    };
    assert_eq!(got_queries.len(), 2);
    for expected in &expected_queries {
        assert!(got_queries.contains(expected), "missing query {expected:?}");
    }

    let answers = [
        PaneFactAnswer {
            query: PaneFactQueryRef {
                pane: PaneId::new(0),
                kind: PaneFactQueryKindRef::PaneSearch {
                    pattern: b"needle",
                    matching: PaneSearchMatch::Glob,
                    case: PaneSearchCase::Sensitive,
                },
            },
            value: PaneFactAnswerValue::Search {
                matched_row: Some(2),
            },
        },
        PaneFactAnswer {
            query: PaneFactQueryRef {
                pane: PaneId::new(0),
                kind: PaneFactQueryKindRef::PaneSearch {
                    pattern: b"edge",
                    matching: PaneSearchMatch::Glob,
                    case: PaneSearchCase::Sensitive,
                },
            },
            value: PaneFactAnswerValue::Search {
                matched_row: Some(6),
            },
        },
    ];
    sim.engine()
        .build_client_view_with_facts(client, sim.now_ms(), &answers, &mut view)
        .unwrap();
    let mut status_text = Vec::new();
    for span in view.status_lines()[0].span_views() {
        status_text.extend_from_slice(span.text);
    }
    assert!(status_text.starts_with(b"S=3"));
    let mut border_text = Vec::new();
    for span in view.pane_status_lines()[0].spans() {
        border_text.extend_from_slice(span.text);
    }
    assert!(border_text.windows(b"B=7".len()).any(|w| w == b"B=7"));

    let second = sim
        .engine()
        .build_client_view_with_facts(client, sim.now_ms(), &[], &mut view)
        .unwrap_err();
    assert!(matches!(
        second,
        ClientViewError::Expand(ExpandError::NeedFacts(qs)) if qs.len() == 2
    ));
}

#[test]
fn refresh_client_status_force_runs_once_and_skips_pane_borders() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    sim.hold_jobs(true);
    let _ = sim.run_strs(&["set-option", "-g", "status-left-length", "20"]);
    let _ = sim.run_strs(&["set-option", "-g", "status-left", "#(echo st)"]);
    let _ = sim.run_strs(&["set-option", "-gw", "pane-border-status", "top"]);
    let _ = sim.run_strs(&["set-option", "-gw", "pane-border-format", "#(echo bd)"]);

    let mut view = ClientViewBuffer::new();
    let _ = sim
        .build_client_view_with_requests(client, &mut view)
        .unwrap();
    let initial_reqs: Vec<_> = sim.held_requests().to_vec();
    assert_eq!(initial_reqs.len(), 2);
    for req in initial_reqs {
        let out = match &req.kind {
            RequestKind::RunJob { command, .. } if command == b"echo st" => b"s1\n".as_slice(),
            RequestKind::RunJob { command, .. } if command == b"echo bd" => b"b1\n".as_slice(),
            other => panic!("unexpected req {other:?}"),
        };
        let _ = sim.complete_held(
            req.id,
            CompletionOutcome::JobFinished {
                status: 0,
                output: out,
            },
        );
    }

    let jobs_before_refresh = sim.ran_jobs().len();
    let _ = sim.run_list_as(Some(client), Caller::empty(), &[b"refresh-client", b"-S"]);
    let _ = sim
        .build_client_view_with_requests(client, &mut view)
        .unwrap();
    let forced_jobs = &sim.ran_jobs()[jobs_before_refresh..];
    assert_eq!(forced_jobs, &[b"echo st".to_vec()]);
    assert!(!forced_jobs.iter().any(|cmd| cmd == b"echo bd"));
    let forced_id = sim.held_requests()[0].id;
    let _ = sim.complete_held(
        forced_id,
        CompletionOutcome::JobFinished {
            status: 0,
            output: b"s2\n",
        },
    );

    let jobs_after_redraw = sim.ran_jobs().len();
    let _ = sim
        .build_client_view_with_requests(client, &mut view)
        .unwrap();
    assert_eq!(sim.ran_jobs().len(), jobs_after_redraw);
}

#[test]
fn menu_opened_by_a_click_on_another_window_shows_in_the_current_one() {
    let (mut sim, client) = new_sim_with_client(TerminalFeatures::UTF8);
    let _ = sim.run_strs(&["rename-session", "-t", "main", "z"]);
    let _ = sim.run_strs(&["rename-window", "-t", "z:0", "bash"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "z", "-n", "bash"]);
    let _ = sim.run_strs(&["set-option", "-g", "mouse", "on"]);
    let window = |index: u32| {
        let state = sim.engine().state();
        let session = state.client(client).unwrap().session.unwrap();
        state.window_link(session, index).map(|link| link.window)
    };
    let (current, clicked) = (window(0).unwrap(), window(1).unwrap());

    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 12,
            y: 23,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert!(sim.engine().window_menu_snapshot(clicked).is_none());
    let menu = sim.engine().window_menu_snapshot(current).unwrap();
    assert_eq!(menu.title, b"#[align=centre]1:bash");
    let mut view = ClientViewBuffer::new();
    sim.build_client_view(client, &mut view).unwrap();
    let overlay = view.menu().unwrap();
    assert_eq!(
        (overlay.x, overlay.y, overlay.width, overlay.height),
        (12, 10, 18, 13)
    );

    let _ = sim.send_key(
        client,
        multiplexer_engine::KeyCode::from_raw(u64::from(b'X')),
    );
    let state = sim.engine().state();
    assert!(state.window(clicked).is_none());
    assert!(state.window(current).is_some());

    let _ = sim.run_strs(&["new-window", "-d", "-t", "z", "-n", "bash"]);
    sim.advance_ms(1_000);
    let _ = sim.submit_input(Input::Deadline);
    let _ = sim.send_mouse(
        client,
        RawMouseEvent {
            x: 12,
            y: 23,
            kind: MouseEventKind::Down(MouseButton::Button3),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    let _ = sim.run_strs(&["kill-window", "-t", "z:1"]);
    assert!(sim.engine().window_menu_snapshot(current).is_some());
    sim.build_client_view(client, &mut view).unwrap();
    let overlay = view.menu().unwrap();
    assert_eq!(
        (overlay.x, overlay.y, overlay.width, overlay.height),
        (12, 10, 18, 13)
    );
}
