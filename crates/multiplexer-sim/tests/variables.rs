use multiplexer_engine::{
    AlternateScreen, Caller, ClientBytesKind, ClientKind, ClientPeer, Colour, CursorShape,
    ExpandError, FORMAT_FACT_ROUNDS_MAX, FormatTarget, HostInfo, Input, MouseButton, MouseEncoding,
    MouseEventKind, MouseFactScreen, MouseModifiers, PANE_FACTS_TOTAL_BYTES_MAX, PaneColours,
    PaneCursor, PaneExitStatus, PaneFact, PaneFactAnswer, PaneFactAnswerValue, PaneFactQuery,
    PaneFactQueryKind, PaneFactQueryKindRef, PaneFactQueryRef, PaneHistory, PaneOutput,
    PaneProgressBar, PaneScrollRegion, PaneSearchCase, PaneSearchMatch, PaneTerminalModes,
    ProgressBarState, RawMouseEvent, ReplyKind, TerminalFeatures,
};
use multiplexer_sim::{OwnedPaneFactAnswer, OwnedPaneFactValue, Sim};
use multiplexer_state::{
    ClientId, Limits, PaneId, SessionId,
    keys::{BracketedPasteMode, CursorKeyMode, ExtendedKeysMode, KeypadMode, PaneKeyModes},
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

fn ok_lines(sim: &mut Sim, args: &[&str]) -> Vec<Vec<u8>> {
    let outcome = sim.run_strs(args);
    match outcome.reply.kind {
        ReplyKind::Ok { lines } => lines,
        other => panic!("expected Ok for {args:?}, got {other:?}"),
    }
}

fn ok_lines_as(sim: &mut Sim, client: ClientId, args: &[&str]) -> Vec<Vec<u8>> {
    let bytes: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
    let step = sim.run_list_as(Some(client), Caller::empty(), &bytes);
    assert_eq!(step.replies.len(), 1);
    match &step.replies[0].kind {
        ReplyKind::Ok { lines } => lines.clone(),
        other => panic!("expected Ok for {args:?}, got {other:?}"),
    }
}

fn error_bytes(sim: &mut Sim, args: &[&str]) -> Vec<u8> {
    let outcome = sim.run_strs(args);
    match outcome.reply.kind {
        ReplyKind::Error { message } => message,
        other => panic!("expected Error for {args:?}, got {other:?}"),
    }
}

fn not_built_reason(sim: &mut Sim, args: &[&str]) -> &'static str {
    let outcome = sim.run_strs(args);
    match outcome.reply.kind {
        ReplyKind::NotBuilt { reason } => reason,
        other => panic!("expected NotBuilt for {args:?}, got {other:?}"),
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
        tty: b"",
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

fn push_pane_facts(sim: &mut Sim, pane: PaneId) {
    let facts = [
        PaneFact::Title(b"editor"),
        PaneFact::WorkingDirectory(b"/work/app"),
        PaneFact::CurrentCommand(b"vim"),
        PaneFact::CurrentPid(4242),
        PaneFact::AlternateScreen(AlternateScreen::Alternate),
        PaneFact::KeyModes(PaneKeyModes {
            cursor_keys: CursorKeyMode::Application,
            keypad: KeypadMode::Application,
            bracketed_paste: BracketedPasteMode::Enabled,
            extended_keys: ExtendedKeysMode::Mode2,
            ..PaneKeyModes::standard()
        }),
    ];
    for fact in facts {
        let step = sim.submit_input(Input::PaneFact { pane, fact });
        assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    }
}

fn assert_display_vars(sim: &mut Sim, target: &str, cases: &[(&str, &[u8])]) {
    for &(name, expected) in cases {
        let tmpl = format!("#{{{name}}}");
        let lines = ok_lines(sim, &["display-message", "-p", "-t", target, &tmpl]);
        assert_eq!(
            lines,
            vec![expected.to_vec()],
            "variable {name} on {target}"
        );
    }
}

fn build_rich_sim() -> (Sim, ClientId, ClientId) {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.advance_ms(5_000);
    assert!(
        ok_lines(
            &mut sim,
            &[
                "new-session",
                "-d",
                "-s",
                "alpha",
                "-n",
                "main",
                "-x",
                "80",
                "-y",
                "24",
                "cat",
                "-"
            ]
        )
        .is_empty()
    );
    sim.advance_ms(1_000);
    assert!(
        ok_lines(
            &mut sim,
            &["new-window", "-t", "alpha:2", "-n", "aux", "cat", "-"]
        )
        .is_empty()
    );
    sim.advance_ms(1_000);
    assert!(
        ok_lines(
            &mut sim,
            &[
                "new-session",
                "-d",
                "-s",
                "beta",
                "-n",
                "other",
                "-x",
                "100",
                "-y",
                "30",
                "cat",
                "-"
            ]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["link-window", "-d", "-s", "alpha:0", "-t", "beta:5"]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["split-window", "-h", "-t", "alpha:0.0", "cat", "-"]
        )
        .is_empty()
    );
    let c0 = connect_client(
        &mut sim,
        b"ctrl0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    sim.advance_ms(1_000);
    let c1 = connect_client(
        &mut sim,
        b"ctrl1",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    push_pane_facts(&mut sim, PaneId::new(3));
    (sim, c0, c1)
}

#[test]
fn server_and_session_variables_return_exact_bytes() {
    let (mut sim, c0, _c1) = build_rich_sim();

    let server_cases: &[(&str, &[u8])] = &[
        ("buffer_mode_format", b"#{t/p:buffer_created}: #{buffer_sample}"),
        ("client_mode_format", b"#[fg=themelightgrey]#{t/p:client_activity}: session #[default]#{session_name}"),
        ("config_files", b""),
        ("host", b""),
        ("host_short", b""),
        ("line", b""),
        ("mouse_hyperlink", b""),
        ("mouse_line", b""),
        ("mouse_pane", b""),
        ("mouse_status_line", b""),
        ("mouse_status_range", b""),
        ("mouse_word", b""),
        ("mouse_x", b""),
        ("mouse_y", b""),
        ("next_session_id", b"$2"),
        ("pid", b""),
        ("server_sessions", b"2"),
        ("sixel_support", b"0"),
        ("socket_path", b""),
        ("start_time", b""),
        ("tree_mode_format", b"#{?pane_format,#{?pane_marked,#[fg=thememagenta],}#{?pane_floating_flag,#[underscore],}#{pane_current_command}#[fg=themelightgrey]#{pane_flags}#{?#{&&:#{pane_title},#{!=:#{pane_title},#{host_short}}},: \"#{pane_title}\",},window_format,#{?window_marked_flag,#[fg=thememagenta],}#{window_name}#[fg=themelightgrey]#{window_flags}#{?#{&&:#{==:#{window_panes},1},#{&&:#{pane_title},#{!=:#{pane_title},#{host_short}}}},: \"#{pane_title}\",},#[fg=themelightgrey]#{session_windows} windows#{?session_grouped, (group #{session_group}: #{session_group_list}),}#{?session_attached, (attached),}}"),
        ("uid", b""),
        ("user", b""),
        ("version", b"3.8a"),
    ];
    assert_display_vars(&mut sim, "alpha:0.1", server_cases);

    let session_cases: &[(&str, &[u8])] = &[
        ("active_window_index", b"2"),
        ("last_window_index", b"2"),
        ("session_active", b"1"),
        ("session_activity", b"5"),
        ("session_activity_flag", b"0"),
        ("session_alert", b""),
        ("session_alerts", b""),
        ("session_attached", b"2"),
        ("session_attached_list", b"ctrl0,ctrl1"),
        ("session_bell_flag", b"0"),
        ("session_created", b"5"),
        ("session_format", b"0"),
        ("session_group", b""),
        ("session_group_attached", b""),
        ("session_group_attached_list", b""),
        ("session_group_list", b""),
        ("session_group_many_attached", b""),
        ("session_group_size", b""),
        ("session_grouped", b"0"),
        ("session_id", b"$0"),
        ("session_last_attached", b"8"),
        ("session_many_attached", b"1"),
        ("session_marked", b"0"),
        ("session_name", b"alpha"),
        ("session_path", b""),
        ("session_silence_flag", b"0"),
        ("session_stack", b"2,0"),
        ("session_windows", b"2"),
    ];
    assert_display_vars(&mut sim, "alpha:0.1", session_cases);

    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "beta:", "#{session_active}"]
        ),
        vec![b"0".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-sessions",
                "-F",
                "#{line}:#{session_name}:#{session_active}:#{session_format}"
            ]
        ),
        vec![b"0:alpha:0:1".to_vec(), b"1:beta:0:1".to_vec()]
    );
    assert_eq!(
        ok_lines_as(
            &mut sim,
            c0,
            &["list-sessions", "-F", "#{session_name}:#{session_active}"]
        ),
        vec![b"alpha:1".to_vec(), b"beta:0".to_vec()]
    );
}

#[test]
fn window_variables_and_layouts_return_exact_bytes() {
    let (mut sim, c0, _c1) = build_rich_sim();

    let v2_layout = br#"{"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":40,"h":24,"x":0,"y":0,"l":0,"i":0,"I":"%0"},{"t":"p","w":39,"h":24,"x":41,"y":0,"a":true,"i":1,"I":"%3"}]}}"#;
    let window_cases: &[(&str, &[u8])] = &[
        ("window_active", b"0"),
        ("window_active_clients", b"0"),
        ("window_active_clients_list", b""),
        ("window_active_sessions", b"0"),
        ("window_active_sessions_list", b""),
        ("window_activity", b"5"),
        ("window_activity_flag", b"0"),
        ("window_bell_flag", b"0"),
        ("window_bigger", b"0"),
        ("window_cell_height", b"32"),
        ("window_cell_width", b"16"),
        ("window_end_flag", b"0"),
        ("window_flags", b"-"),
        ("window_format", b"0"),
        ("window_height", b"24"),
        ("window_id", b"@0"),
        ("window_index", b"0"),
        ("window_last_flag", b"1"),
        ("window_layout", v2_layout),
        ("window_linked", b"1"),
        ("window_linked_sessions", b"2"),
        ("window_linked_sessions_list", b"alpha,beta"),
        ("window_manual_height", b""),
        ("window_manual_width", b""),
        ("window_marked_flag", b"0"),
        ("window_modal_pane", b""),
        ("window_name", b"main"),
        ("window_offset_x", b""),
        ("window_offset_y", b""),
        ("window_panes", b"2"),
        ("window_raw_flags", b"-"),
        ("window_silence_flag", b"0"),
        ("window_stack_index", b"1"),
        ("window_start_flag", b"1"),
        ("window_visible_layout", v2_layout),
        ("window_width", b"80"),
        ("window_zoomed_flag", b"0"),
    ];
    assert_display_vars(&mut sim, "alpha:0.1", window_cases);

    assert_display_vars(
        &mut sim,
        "alpha:2",
        &[
            ("window_active", b"1"),
            ("window_active_clients", b"2"),
            ("window_active_clients_list", b"ctrl0,ctrl1"),
            ("window_active_sessions", b"1"),
            ("window_active_sessions_list", b"alpha"),
            ("window_end_flag", b"1"),
            ("window_flags", b"*"),
            ("window_linked", b"0"),
            ("window_linked_sessions", b"1"),
            ("window_stack_index", b"0"),
            ("window_start_flag", b"0"),
        ],
    );

    assert_eq!(
        ok_lines_as(
            &mut sim,
            c0,
            &["display-message", "-p", "-t", "alpha:0", "#{window_layout}"]
        ),
        vec![b"8206,80x24,0,0{40x24,0,0,0,39x24,41,0,3}".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-t",
                "alpha",
                "-F",
                "#{window_index}:#{window_format}"
            ]
        ),
        vec![b"0:1".to_vec(), b"2:1".to_vec()]
    );
}

#[test]
fn pane_variables_and_pushed_facts_return_exact_bytes() {
    let (mut sim, _c0, _c1) = build_rich_sim();

    let _ = sim.set_pane_path(PaneId::new(3), b"file://box/work/app");
    let _ = sim.set_pane_progress_bar(
        PaneId::new(3),
        PaneProgressBar {
            state: ProgressBarState::Normal,
            progress: 75,
        },
    );
    let _ = sim.set_pane_tty(PaneId::new(3), b"/dev/pts/3");
    let _ = sim.set_pane_history(
        PaneId::new(3),
        PaneHistory {
            size: 10,
            copy_offset: 0,
            copy_size: 0,
            in_copy: false,
            bytes: 4096,
            ..PaneHistory::default()
        },
    );
    let _ = sim.set_pane_fact(PaneId::new(3), PaneFact::CursorCharacter(Some(b"X")));
    let _ = sim.set_pane_fact(PaneId::new(3), PaneFact::SearchString(b"pat"));
    let _ = sim.set_pane_fact(PaneId::new(3), PaneFact::Tabs(&[8, 16, 24, 32]));
    let _ = sim.set_pane_fact(PaneId::new(0), PaneFact::Tabs(&[8, 16, 24, 32]));
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(3),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"0,0,0,0,0,0".to_vec()),
    );

    let pane_cases: &[(&str, &[u8])] = &[
        ("alternate_on", b"1"),
        ("alternate_saved_x", b"4294967295"),
        ("alternate_saved_y", b"4294967295"),
        ("bracket_paste_flag", b"1"),
        ("cursor_blinking", b"0"),
        ("cursor_character", b"X"),
        ("cursor_colour", b"none"),
        ("cursor_flag", b"1"),
        ("cursor_shape", b"default"),
        ("cursor_very_visible", b"0"),
        ("cursor_x", b"0"),
        ("cursor_y", b"0"),
        ("history_added", b"0"),
        ("history_all_bytes", b"0,0,0,0,0,0"),
        ("history_bytes", b"4096"),
        ("history_collected", b"0"),
        ("history_generation", b"0"),
        ("history_limit", b"2000"),
        ("history_size", b"10"),
        ("insert_flag", b"0"),
        ("keypad_cursor_flag", b"1"),
        ("keypad_flag", b"1"),
        ("mouse_all_flag", b"0"),
        ("mouse_any_flag", b"0"),
        ("mouse_button_flag", b"0"),
        ("mouse_sgr_flag", b"0"),
        ("mouse_standard_flag", b"0"),
        ("origin_flag", b"0"),
        ("pane_active", b"1"),
        ("pane_at_bottom", b"1"),
        ("pane_at_left", b"0"),
        ("pane_at_right", b"1"),
        ("pane_at_top", b"1"),
        ("pane_bg", b"default"),
        ("pane_bottom", b"23"),
        ("pane_command_duration", b""),
        ("pane_command_end_time", b""),
        ("pane_command_running", b"0"),
        ("pane_command_start_time", b""),
        ("pane_command_status", b""),
        ("pane_current_command", b"vim"),
        ("pane_current_path", b"/work/app"),
        ("pane_dead", b"0"),
        ("pane_dead_signal", b""),
        ("pane_dead_status", b""),
        ("pane_dead_time", b""),
        ("pane_fg", b"default"),
        ("pane_flags", b"*"),
        ("pane_floating_flag", b"0"),
        ("pane_format", b"1"),
        ("pane_height", b"24"),
        ("pane_id", b"%3"),
        ("pane_in_mode", b"0"),
        ("pane_index", b"1"),
        ("pane_input_off", b"0"),
        ("pane_key_mode", b"Ext 2"),
        ("pane_last", b"0"),
        ("pane_last_output_time", b""),
        ("pane_last_prompt_time", b""),
        ("pane_left", b"41"),
        ("pane_marked", b"0"),
        ("pane_marked_set", b"0"),
        ("pane_modal_flag", b"0"),
        ("pane_mode", b""),
        ("pane_output_generation", b"0"),
        ("pane_path", b"file://box/work/app"),
        ("pane_pb_progress", b"75"),
        ("pane_pb_state", b"normal"),
        ("pane_pid", b"4242"),
        ("pane_pipe", b"0"),
        ("pane_pipe_pid", b""),
        ("pane_private_modes", b"1,7,25,2004"),
        ("pane_right", b"79"),
        ("pane_search_string", b"pat"),
        ("pane_start_command", b"cat -"),
        ("pane_start_command_list", b"'cat' '-'"),
        ("pane_start_path", b"/"),
        ("pane_synchronized", b"0"),
        ("pane_tabs", b"8,16,24,32"),
        ("pane_title", b"editor"),
        ("pane_top", b"0"),
        ("pane_tty", b"/dev/pts/3"),
        ("pane_unseen_changes", b"0"),
        ("pane_unzoomed_height", b"24"),
        ("pane_unzoomed_width", b"39"),
        ("pane_width", b"39"),
        ("pane_x", b"41"),
        ("pane_y", b"0"),
        ("pane_z", b"1"),
        ("pane_zoomed_flag", b"0"),
        ("scroll_region_lower", b"23"),
        ("scroll_region_upper", b"0"),
        ("synchronized_output_flag", b"0"),
        ("wrap_flag", b"1"),
    ];
    assert_display_vars(&mut sim, "alpha:0.1", pane_cases);

    assert_display_vars(
        &mut sim,
        "alpha:0.0",
        &[
            ("alternate_on", b"0"),
            ("bracket_paste_flag", b"0"),
            ("keypad_cursor_flag", b"0"),
            ("keypad_flag", b"0"),
            ("pane_active", b"0"),
            ("pane_at_left", b"1"),
            ("pane_at_right", b"0"),
            ("pane_flags", b"-"),
            ("pane_key_mode", b"VT10x"),
            ("pane_last", b"1"),
            ("pane_pid", b"1000"),
            ("pane_private_modes", b"7,25"),
            ("pane_right", b"39"),
            ("pane_tabs", b"8,16,24,32"),
            ("pane_title", b""),
            ("pane_width", b"40"),
        ],
    );

    let dumped = ok_lines(&mut sim, &["display-message", "-a", "-t", "alpha:0.1"]);
    assert!(dumped.contains(&b"mouse_utf8_flag=0".to_vec()));
    assert!(dumped.contains(&b"pane_key_mode=Ext 2".to_vec()));
    assert!(dumped.contains(&b"version=3.8a".to_vec()));
    assert!(!dumped.iter().any(|row| row.starts_with(b"line=")));
}

#[test]
fn list_commands_sort_filter_line_and_has_session_match_tmux() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert!(ok_lines(&mut sim, &["list-sessions"]).is_empty());
    assert_eq!(
        error_bytes(&mut sim, &["list-sessions", "-O", "bogus"]),
        b"invalid sort order"
    );
    assert_eq!(
        error_bytes(&mut sim, &["list-windows", "-a"]),
        b"no current target"
    );
    assert_eq!(
        error_bytes(&mut sim, &["list-panes", "-a"]),
        b"no current target"
    );
    assert_eq!(
        error_bytes(&mut sim, &["has-session", "-t", "alpha"]),
        b"no current target"
    );

    sim.advance_ms(1_000);
    assert!(
        ok_lines(
            &mut sim,
            &[
                "new-session",
                "-d",
                "-s",
                "zeta",
                "-n",
                "w0",
                "-x",
                "80",
                "-y",
                "24",
                "cat",
                "-"
            ]
        )
        .is_empty()
    );
    sim.advance_ms(2_000);
    assert!(
        ok_lines(
            &mut sim,
            &[
                "new-session",
                "-d",
                "-s",
                "alpha",
                "-n",
                "big",
                "-x",
                "120",
                "-y",
                "30",
                "cat",
                "-"
            ]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["new-window", "-d", "-t", "zeta:5", "-n", "a5", "cat", "-"]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["split-window", "-v", "-t", "zeta:0.0", "cat", "-"]
        )
        .is_empty()
    );

    assert!(ok_lines(&mut sim, &["has-session", "-t", "alpha"]).is_empty());
    assert_eq!(
        error_bytes(&mut sim, &["has-session", "-t", "missing"]),
        b"can't find session: missing"
    );

    assert_eq!(
        ok_lines(
            &mut sim,
            &["list-sessions", "-r", "-F", "#{line}:#{session_name}"]
        ),
        vec![b"0:alpha".to_vec(), b"1:zeta".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-sessions",
                "-O",
                "order",
                "-r",
                "-F",
                "#{line}:#{session_name}"
            ]
        ),
        vec![b"0:zeta".to_vec(), b"1:alpha".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-sessions",
                "-O",
                "index",
                "-F",
                "#{session_id}:#{session_name}"
            ]
        ),
        vec![b"$0:zeta".to_vec(), b"$1:alpha".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["list-sessions", "-O", "activity", "-F", "#{session_name}"]
        ),
        vec![b"alpha".to_vec(), b"zeta".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-sessions",
                "-f",
                "#{session_windows}",
                "-F",
                "#{session_name}"
            ]
        ),
        vec![b"alpha".to_vec(), b"zeta".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-sessions",
                "-f",
                "#{session_grouped}",
                "-F",
                "#{session_name}"
            ]
        ),
        Vec::<Vec<u8>>::new()
    );

    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-t",
                "zeta",
                "-O",
                "name",
                "-F",
                "#{line}:#{window_index}:#{window_name}"
            ]
        ),
        vec![b"2:5:a5".to_vec(), b"2:0:w0".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-a",
                "-O",
                "size",
                "-r",
                "-F",
                "#{line}:#{session_name}:#{window_name}"
            ]
        ),
        vec![
            b"3:alpha:big".to_vec(),
            b"3:zeta:w0".to_vec(),
            b"3:zeta:a5".to_vec()
        ]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-a",
                "-f",
                "#{window_active}",
                "-F",
                "#{session_name}:#{window_index}"
            ]
        ),
        vec![b"alpha:0".to_vec(), b"zeta:0".to_vec()]
    );
    assert_eq!(
        error_bytes(&mut sim, &["list-windows", "-t", "zeta", "-O", "bogus"]),
        b"invalid sort order"
    );

    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-panes",
                "-t",
                "zeta:0",
                "-O",
                "index",
                "-r",
                "-F",
                "#{line}:#{pane_id}:#{pane_active}"
            ]
        ),
        vec![b"2:%3:1".to_vec(), b"2:%0:0".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-panes",
                "-s",
                "-t",
                "zeta",
                "-F",
                "#{line}:#{window_index}.#{pane_index}:#{pane_id}"
            ]
        ),
        vec![
            b"2:0.0:%0".to_vec(),
            b"2:0.1:%3".to_vec(),
            b"1:5.0:%2".to_vec()
        ]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-panes",
                "-a",
                "-f",
                "#{pane_active}",
                "-F",
                "#{session_name}:#{window_index}:#{pane_id}"
            ]
        ),
        vec![
            b"alpha:0:%1".to_vec(),
            b"zeta:0:%3".to_vec(),
            b"zeta:5:%2".to_vec()
        ]
    );
    assert_eq!(
        error_bytes(&mut sim, &["list-panes", "-t", "zeta:0", "-O", "bogus"]),
        b"invalid sort order"
    );
}

#[test]
fn display_message_flags_errors_and_control_output_match_tmux() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    assert!(ok_lines(&mut sim, &["display-message", "-I"]).is_empty());
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "#{next_session_id}:#{server_sessions}:#{pane_marked_set}"
            ]
        ),
        vec![b"$0:0:".to_vec()]
    );

    assert!(
        ok_lines(
            &mut sim,
            &["new-session", "-d", "-s", "alpha", "-n", "w0", "cat", "-"]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["new-session", "-d", "-s", "beta", "-n", "w1", "cat", "-"]
        )
        .is_empty()
    );

    assert_eq!(
        error_bytes(&mut sim, &["display-message", "-I"]),
        b"pane is not empty"
    );
    assert_eq!(
        error_bytes(&mut sim, &["display-message", "-p", "-F", "a", "b"]),
        b"only one of -F or argument must be given"
    );
    assert_eq!(
        error_bytes(&mut sim, &["display-message", "-p", "-d", "bad", "x"]),
        b"delay invalid"
    );
    assert_eq!(
        error_bytes(&mut sim, &["display-message", "-p", "-d", "-1", "x"]),
        b"delay too small"
    );
    assert_eq!(
        error_bytes(
            &mut sim,
            &["display-message", "-p", "-d", "4294967296", "x"]
        ),
        b"delay too large"
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-l", "#{session_name}%H"]
        ),
        vec![b"#{session_name}%H".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-d",
                "250",
                "-N",
                "-C",
                "-F",
                "#{session_name}"
            ]
        ),
        vec![b"beta".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-v", "#{session_name}"]
        ),
        vec![
            b"# expanding format: #{session_name}".to_vec(),
            b"# found #{}: session_name".to_vec(),
            b"# format 'session_name' found: beta".to_vec(),
            b"# replaced 'session_name' with 'beta'".to_vec(),
            b"# result is: beta".to_vec(),
            b"beta".to_vec(),
        ]
    );
    assert_eq!(
        error_bytes(&mut sim, &["display-message", "-p", "-j", "1"]),
        b"tokenization error: 1"
    );
    assert_eq!(
        ok_lines(&mut sim, &["display-message", "-p", "-j", r#"{"a":1}"#]),
        vec![br#"{"a":1}"#.to_vec()]
    );
    assert_eq!(
        not_built_reason(&mut sim, &["display-message", "-p", "%H"]),
        "strftime"
    );
    assert!(ok_lines(&mut sim, &["display-message", "silent-when-no-client"]).is_empty());

    let ctrl = connect_client(
        &mut sim,
        b"ctrl0",
        ClientKind::Control,
        Some(SessionId::new(0)),
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "missing",
                "#{session_name}|#{session_active}"
            ]
        ),
        vec![b"|".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "alpha:99",
                "#{session_name}|#{window_index}|#{session_format}"
            ]
        ),
        vec![b"alpha|0|1".to_vec()]
    );
    let step = sim.run_list(&[b"display-message", b"-c", b"ctrl0", b"hi\tthere\n"]);
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step.client_bytes.len(), 1);
    assert_eq!(step.client_bytes[0].client, ctrl);
    assert_eq!(step.client_bytes[0].kind, ClientBytesKind::Control);
    assert_eq!(step.client_bytes[0].data, b"%message hi\tthere\\n");

    let message: &[&[u8]] = &[b"display-message", b"-c", b"ctrl0", b"same client"];
    let step = sim.run_list_as(Some(ctrl), Caller::empty(), message);
    assert_eq!(
        step.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![b"%message same client".to_vec()]
        }
    );
    assert_eq!(step.client_bytes.len(), 2);
    assert!(step.client_bytes[0].data.starts_with(b"%begin "));
    assert!(step.client_bytes[1].data.starts_with(b"%end "));
    let step = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"display-message", b"-c", b"ctrl0", b"trailing\n"],
    );
    assert_eq!(
        step.replies[0].kind,
        ReplyKind::Ok {
            lines: vec![b"%message trailing\\n".to_vec()]
        }
    );

    let other = connect_client(
        &mut sim,
        b"ctrl1",
        ClientKind::Control,
        Some(SessionId::new(1)),
    );
    let step = sim.run_list_as(
        Some(other),
        Caller::empty(),
        &[b"display-message", b"-c", b"ctrl0", b"different client"],
    );
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step.client_bytes[1].client, ctrl);
    assert_eq!(step.client_bytes[1].data, b"%message different client");

    let term = connect_client(
        &mut sim,
        b"term0",
        ClientKind::Terminal,
        Some(SessionId::new(1)),
    );
    let step = sim.run_list(&[b"display-message", b"-c", b"term0", b"status"]);
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        step.client_actions,
        vec![multiplexer_sim::ClientAction::StatusMessage {
            client: term,
            message: b"status".to_vec(),
            delay_ms: 750,
            ignore_keys: false,
            ignore_styles: false,
        }]
    );
}

#[test]
fn session_path_and_pane_start_variables_return_exact_bytes() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let caller = Caller {
        directory: Some(b"/srv/work"),
        home: Some(b"/srv/home"),
        environment: &[],
    };
    let step = sim.run_list_as(
        None,
        caller,
        &[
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
    );
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });

    let step = sim.run_list_as(
        None,
        caller,
        &[
            b"new-window",
            b"-d",
            b"-t",
            b"w:1",
            b"-c",
            b"sub",
            b"-n",
            b"quoted",
            b"sh",
            b"-c",
            b"it's ok",
        ],
    );
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });

    let step = sim.run_list_as(
        None,
        caller,
        &[
            b"split-window",
            b"-d",
            b"-h",
            b"-t",
            b"w:0.0",
            b"-c",
            b"/tmp",
        ],
    );
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });

    assert_eq!(
        ok_lines(
            &mut sim,
            &["list-sessions", "-F", "#{session_name}|#{session_path}"]
        ),
        vec![b"w|/srv/work".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-panes",
                "-a",
                "-F",
                "#{pane_id}|#{pane_start_command}|#{pane_start_command_list}|#{pane_start_path}"
            ]
        ),
        vec![
            b"%0|cat -|'cat' '-'|/srv/work".to_vec(),
            b"%2|||/tmp".to_vec(),
            b"%1|sh -c \"it's ok\"|'sh' '-c' 'it'\\''s ok'|/srv/work/sub".to_vec(),
        ]
    );
}

#[test]
fn new_session_stores_relative_path_and_spawns_from_caller_directory() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let caller = Caller {
        directory: Some(b"/srv/work"),
        ..Caller::empty()
    };
    let step = sim.run_list_as(
        None,
        caller,
        &[b"new-session", b"-ds", b"a", b"-c", b".", b"cat", b"-"],
    );
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "a:", "#{session_path}"]
        ),
        vec![b".".to_vec()]
    );
    assert_eq!(
        sim.started_panes()[0].directory.as_deref(),
        Some(b"/srv/work/.".as_slice())
    );
}

#[test]
fn list_sort_creation_activity_host_info_and_display_message_extras() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_host_info(HostInfo {
        host: b"node.example.org".to_vec(),
        socket_path: b"/tmp/tmux-1000/sock".to_vec(),
        pid: Some(777),
        start_time_sec: Some(1_700_000_000),
        uid: Some(1000),
        user: b"alice".to_vec(),
    });
    assert!(
        ok_lines(
            &mut sim,
            &["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["new-window", "-d", "-t", "s0:1", "-n", "w1", "cat", "-"]
        )
        .is_empty()
    );
    assert!(ok_lines(&mut sim, &["select-window", "-t", "s0:1"]).is_empty());
    assert!(ok_lines(&mut sim, &["select-window", "-t", "s0:0"]).is_empty());
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-t",
                "s0",
                "-O",
                "creation",
                "-F",
                "#{window_name}"
            ]
        ),
        vec![b"w0".to_vec(), b"w1".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-t",
                "s0",
                "-O",
                "activity",
                "-F",
                "#{window_name}"
            ]
        ),
        vec![b"w0".to_vec(), b"w1".to_vec()]
    );
    assert!(ok_lines(&mut sim, &["set-environment", "-g", "TZ", "UTC"]).is_empty());
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "s0:0.0",
                "#{host}|#{host_short}|#{pid}|#{socket_path}|#{start_time}|#{uid}|#{user}|%H"
            ]
        ),
        vec![b"node.example.org|node|777|/tmp/tmux-1000/sock|1700000000|1000|alice|00".to_vec()]
    );
    let dumped = ok_lines(&mut sim, &["display-message", "-a", "-t", "s0:0.0"]);
    assert!(dumped.contains(&b"host=node.example.org".to_vec()));
    assert!(dumped.contains(&b"host_short=node".to_vec()));
    assert!(dumped.contains(&b"pid=777".to_vec()));
    assert!(dumped.contains(&b"socket_path=/tmp/tmux-1000/sock".to_vec()));
    assert!(dumped.contains(&b"start_time=1700000000".to_vec()));
    let term = connect_client(
        &mut sim,
        b"t0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let shown = sim.run_list(&[
        b"display-message",
        b"-c",
        b"t0",
        b"-d",
        b"1500",
        b"-N",
        b"hi",
    ]);
    assert_eq!(shown.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        shown.client_actions,
        vec![multiplexer_sim::ClientAction::StatusMessage {
            client: term,
            message: b"hi".to_vec(),
            delay_ms: 1500,
            ignore_keys: true,
            ignore_styles: false,
        }]
    );
}

#[test]
fn pane_current_path_tracks_host_fact_and_clears_for_dead_or_empty_panes() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert!(
        ok_lines(
            &mut sim,
            &[
                "new-session",
                "-d",
                "-s",
                "alpha",
                "-n",
                "main",
                "-x",
                "80",
                "-y",
                "24",
                "cat",
                "-"
            ]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["split-window", "-h", "-d", "-t", "alpha:0.0", "cat", "-"]
        )
        .is_empty()
    );
    assert!(
        ok_lines(
            &mut sim,
            &["set-option", "-w", "-t", "alpha:0", "remain-on-exit", "on"]
        )
        .is_empty()
    );

    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "alpha:0.0",
                "#{pane_current_path}"
            ]
        ),
        vec![b"".to_vec()]
    );

    for (pane, dir) in [
        (PaneId::new(0), b"/srv/one".as_slice()),
        (PaneId::new(1), b"/srv/two".as_slice()),
    ] {
        let step = sim.submit_input(Input::PaneFact {
            pane,
            fact: PaneFact::WorkingDirectory(dir),
        });
        assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    }
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "alpha:0.0",
                "#{pane_current_path}|#{P:#{pane_id}=#{pane_current_path};}"
            ]
        ),
        vec![b"/srv/one|%0=/srv/one;%1=/srv/two;".to_vec()]
    );

    let exit_step = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(1),
        status: PaneExitStatus::Exited(0),
    });
    assert!(exit_step.replies.is_empty());
    assert!(ok_lines(&mut sim, &["respawn-pane", "-k", "-E", "-t", "alpha:0.0"]).is_empty());
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "alpha:0.0",
                "#{P:#{pane_id}=#{pane_current_path};}"
            ]
        ),
        vec![b"%0=;%1=;".to_vec()]
    );
}

#[test]
fn format_loops_use_their_own_row_values() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert!(ok_lines(&mut sim, &["new-session", "-ds", "a", "cat", "-"]).is_empty());
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-sessions",
                "-F",
                "outer[#{line}]inner[#{W:#{line}}]command[#{W:#{command}}]"
            ]
        ),
        vec![b"outer[0]inner[]command[list-sessions]".to_vec()]
    );
    assert!(ok_lines(&mut sim, &["set-option", "-g", "@probe", "value"]).is_empty());
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "show-options",
                "-g",
                "-F",
                "outer[#{option_name}=#{option_value}]inner[#{S:#{option_name}=#{option_value}}]",
                "@probe"
            ]
        ),
        vec![b"outer[@probe=value]inner[=]".to_vec()]
    );
    assert!(ok_lines(&mut sim, &["set-buffer", "auto"]).is_empty());
    assert!(ok_lines(&mut sim, &["set-buffer", "-b", "named", "value"]).is_empty());
    assert_eq!(
        ok_lines(
            &mut sim,
            &["list-buffers", "-F", "#{buffer_name}:#{S:#{buffer_name}}"]
        ),
        vec![b"named:buffer0".to_vec(), b"buffer0:buffer0".to_vec()]
    );
}

#[test]
fn line_falls_back_to_the_environment_outside_listing_rows() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert!(ok_lines(&mut sim, &["new-session", "-ds", "a", "cat", "-"]).is_empty());
    assert!(ok_lines(&mut sim, &["set-environment", "-g", "line", "SENTINEL"]).is_empty());
    assert_eq!(
        ok_lines(&mut sim, &["display-message", "-p", "[#{line}]"]),
        vec![b"[SENTINEL]".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["list-sessions", "-F", "[#{line}]:[#{W:#{line}}]"]
        ),
        vec![b"[0]:[SENTINEL]".to_vec()]
    );
}

#[test]
fn format_kind_flags_follow_loop_context() {
    let (mut sim, _c0, _c1) = build_rich_sim();
    assert!(ok_lines(&mut sim, &["set-option", "-t", "alpha", "@tag", "yes"]).is_empty());
    assert!(ok_lines(&mut sim, &["set-environment", "-t", "alpha", "K", "V"]).is_empty());

    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "alpha:0.0",
                "#{session_format}#{window_format}#{pane_format}|#{S:#{session_name}=#{session_format}#{window_format}#{pane_format};}|#{W:#{window_name}=#{session_format}#{window_format}#{pane_format};}|#{P:#{pane_index}=#{session_format}#{window_format}#{pane_format};}"
            ]
        ),
        vec![b"001|alpha=100;beta=100;|main=010;aux=010;|0=001;1=001;".to_vec()]
    );

    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "alpha:0.0",
                "#{S:#{session_name}:#{session_format}#{window_format}#{pane_format}[#{W:#{window_index}:#{session_format}#{window_format}#{pane_format}[#{P:#{pane_index}:#{session_format}#{window_format}#{pane_format};}]}];}"
            ]
        ),
        vec![b"alpha:100[0:010[0:001;1:001;]2:010[0:001;]];beta:100[0:010[0:001;]5:010[0:001;1:001;]];".to_vec()]
    );

    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-sessions",
                "-f",
                "#{==:#{session_name},alpha}",
                "-F",
                "#{session_format}#{window_format}#{pane_format}|#{O|s:#{?#{==:#{option_name},@tag},#{session_format}#{window_format}#{pane_format},}}|#{V|s:#{session_format}#{window_format}#{pane_format}}|#{L:#{session_format}#{window_format}#{pane_format};}"
            ]
        ),
        vec![b"100|001|001|001;001;".to_vec()]
    );

    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "missing",
                "#{session_format}#{window_format}#{pane_format}|#{L:#{session_format}#{window_format}#{pane_format};}"
            ]
        ),
        vec![b"000|000;000;".to_vec()]
    );
}

#[test]
fn on_demand_facts_batching_two_rounds_limits_mouse_resumable_and_stateless() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = ok_lines(
        &mut sim,
        &[
            "new-session",
            "-d",
            "-s",
            "f",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-",
        ],
    );
    let _ = ok_lines(&mut sim, &["split-window", "-d", "-t", "f:0", "cat", "-"]);

    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"A".to_vec()),
    );
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(1),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"B".to_vec()),
    );
    let queries_before = sim.fact_queries().len();
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-panes",
                "-t",
                "f:0",
                "-F",
                "#{pane_id}=#{history_all_bytes}"
            ]
        ),
        vec![b"%0=A".to_vec(), b"%1=B".to_vec()]
    );
    assert_eq!(sim.fact_queries().len(), queries_before + 1);
    assert_eq!(
        sim.fact_queries().last().unwrap(),
        &vec![
            PaneFactQuery {
                pane: PaneId::new(0),
                kind: PaneFactQueryKind::HistoryAllBytes,
            },
            PaneFactQuery {
                pane: PaneId::new(1),
                kind: PaneFactQueryKind::HistoryAllBytes,
            },
        ]
    );

    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"#{C:second}".to_vec()),
    );
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::PaneSearch {
                pattern: b"second".to_vec(),
                matching: PaneSearchMatch::Glob,
                case: PaneSearchCase::Sensitive,
            },
        },
        OwnedPaneFactValue::Search {
            matched_row: Some(6),
        },
    );
    let before_two_rounds = sim.fact_queries().len();
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "%0",
                "#{E:#{history_all_bytes}}"
            ]
        ),
        vec![b"7".to_vec()]
    );
    assert_eq!(sim.fact_queries().len(), before_two_rounds + 2);

    for step in 0..=(FORMAT_FACT_ROUNDS_MAX as usize) {
        let query = PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::PaneSearch {
                pattern: format!("r{step}").into_bytes(),
                matching: PaneSearchMatch::Glob,
                case: PaneSearchCase::Sensitive,
            },
        };
        sim.set_pane_fact_answer(
            query,
            OwnedPaneFactValue::Search {
                matched_row: Some(0),
            },
        );
        let _ = sim.run_strs(&[
            "set-option",
            "-g",
            &format!("@step{step}"),
            &format!("#{{?#{{C:r{step}}},#{{E:#{{@step{}}}}},done}}", step + 1),
        ]);
    }
    let _ = sim.run_strs(&[
        "set-option",
        "-g",
        &format!("@step{}", FORMAT_FACT_ROUNDS_MAX as usize + 1),
        "done",
    ]);
    let round_err = error_bytes(
        &mut sim,
        &["display-message", "-p", "-t", "%0", "#{E:#{@step0}}"],
    );
    assert_eq!(
        round_err,
        format!("format expansion exceeded {FORMAT_FACT_ROUNDS_MAX} fact rounds").into_bytes()
    );
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"A".to_vec()),
    );

    sim.push_fact_answers(vec![OwnedPaneFactAnswer {
        query: PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        value: OwnedPaneFactValue::Bytes(vec![b'z'; PANE_FACTS_TOTAL_BYTES_MAX + 1]),
    }]);
    let over_err = error_bytes(
        &mut sim,
        &["display-message", "-p", "-t", "%0", "#{history_all_bytes}"],
    );
    assert_eq!(
        over_err,
        format!(
            "pane fact answers too large ({} bytes, max {PANE_FACTS_TOTAL_BYTES_MAX})",
            PANE_FACTS_TOTAL_BYTES_MAX + 1
        )
        .into_bytes()
    );

    sim.fail_next_facts(b"facts unavailable");
    assert_eq!(
        error_bytes(
            &mut sim,
            &["display-message", "-p", "-t", "%0", "#{history_all_bytes}"],
        ),
        b"facts unavailable"
    );

    let _ = ok_lines(
        &mut sim,
        &[
            "set-window-option",
            "-t",
            "f:0",
            "window-style",
            "fg=red,bg=blue",
        ],
    );
    let before_style_override = sim.fact_queries().len();
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "%0", "#{pane_fg}:#{pane_bg}"]
        ),
        vec![b"red:blue".to_vec()]
    );
    assert_eq!(sim.fact_queries().len(), before_style_override);

    let c0 = connect_client(
        &mut sim,
        b"m0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let _ = ok_lines(&mut sim, &["set-option", "-g", "mouse", "on"]);
    let _ = ok_lines(
        &mut sim,
        &[
            "bind-key",
            "-T",
            "root",
            "MouseDown1Pane",
            "set-option -g -F @m '#{mouse_word}|#{mouse_line}|#{mouse_hyperlink}'",
        ],
    );
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::MouseWord {
                x: 3,
                y: 2,
                screen: MouseFactScreen::Main,
            },
        },
        OwnedPaneFactValue::Bytes(b"hello".to_vec()),
    );
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::MouseLine {
                y: 2,
                screen: MouseFactScreen::Main,
            },
        },
        OwnedPaneFactValue::Bytes(b"hello world".to_vec()),
    );
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::MouseHyperlink {
                x: 3,
                y: 2,
                screen: MouseFactScreen::Main,
            },
        },
        OwnedPaneFactValue::Bytes(b"https://example.test".to_vec()),
    );
    let _ = sim.send_mouse(
        c0,
        RawMouseEvent {
            x: 3,
            y: 2,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(
        ok_lines(&mut sim, &["show-options", "-gv", "@m"]),
        vec![b"hello|hello world|https://example.test".to_vec()]
    );

    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(2),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"N".to_vec()),
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "new-session",
                "-d",
                "-P",
                "-F",
                "#{pane_id}:#{history_all_bytes}",
                "-s",
                "f2",
                "cat",
                "-",
            ]
        ),
        vec![b"%2:N".to_vec()]
    );
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(3),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"W".to_vec()),
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "new-window",
                "-d",
                "-P",
                "-F",
                "#{pane_id}:#{history_all_bytes}",
                "-t",
                "f2",
                "cat",
                "-",
            ]
        ),
        vec![b"%3:W".to_vec()]
    );
    sim.set_pane_fact_answer(
        PaneFactQuery {
            pane: PaneId::new(4),
            kind: PaneFactQueryKind::HistoryAllBytes,
        },
        OwnedPaneFactValue::Bytes(b"S".to_vec()),
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "split-window",
                "-d",
                "-P",
                "-F",
                "#{pane_id}:#{history_all_bytes}",
                "-t",
                "%3",
                "cat",
                "-",
            ]
        ),
        vec![b"%4:S".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "break-pane",
                "-d",
                "-P",
                "-F",
                "#{pane_id}:#{history_all_bytes}",
                "-s",
                "%4",
            ]
        ),
        vec![b"%4:S".to_vec()]
    );
    assert!(
        ok_lines(
            &mut sim,
            &[
                "select-pane",
                "-t",
                "%4",
                "-P",
                "bg=green",
                "-T",
                "T:#{history_all_bytes}"
            ]
        )
        .is_empty()
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "%4", "#{pane_title}"]
        ),
        vec![b"T:S".to_vec()]
    );
    assert!(
        ok_lines(
            &mut sim,
            &[
                "kill-pane",
                "-a",
                "-t",
                "%0",
                "-f",
                "#{==:#{history_all_bytes},B}"
            ]
        )
        .is_empty()
    );
    assert!(sim.engine().state().pane(PaneId::new(1)).is_none());
    assert!(
        ok_lines(
            &mut sim,
            &[
                "kill-window",
                "-a",
                "-t",
                "f2:0",
                "-f",
                "#{==:#{history_all_bytes},W}"
            ]
        )
        .is_empty()
    );
    assert!(sim.engine().state().pane(PaneId::new(3)).is_none());

    let state = sim.engine().state();
    let target = FormatTarget::from_defaults(
        state,
        Some(SessionId::new(0)),
        Some(0),
        Some(PaneId::new(0)),
    );
    let mut out = Vec::new();
    let missing = sim
        .engine()
        .expand_format_with_facts(
            sim.now_ms(),
            b"val=#{history_all_bytes}",
            target,
            &[],
            &mut out,
        )
        .unwrap_err();
    assert_eq!(
        missing,
        ExpandError::NeedFacts(vec![PaneFactQuery {
            pane: PaneId::new(0),
            kind: PaneFactQueryKind::HistoryAllBytes,
        }])
    );
    let answers = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(0),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"R"),
    }];
    out.clear();
    let _ = sim
        .engine()
        .expand_format_with_facts(
            sim.now_ms(),
            b"val=#{history_all_bytes}",
            target,
            &answers,
            &mut out,
        )
        .unwrap();
    assert_eq!(out, b"val=R");
}

#[test]
fn pushed_pane_facts_all_23_display_all_verbose_and_empty_pane_cursor() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = ok_lines(&mut sim, &["new-session", "-d", "-s", "a1", "cat", "-"]);
    let pane = PaneId::new(0);

    let all_lines = ok_lines(&mut sim, &["display-message", "-a", "-t", "%0"]);
    assert!(all_lines.iter().any(|l| l == b"pane_search_string="));

    let verbose = ok_lines(
        &mut sim,
        &[
            "display-message",
            "-v",
            "-p",
            "-t",
            "%0",
            "#{pane_search_string}|#{pane_dead_status}",
        ],
    );
    assert!(
        verbose
            .iter()
            .any(|l| l == b"# format 'pane_search_string' found: ")
    );
    assert!(
        verbose
            .iter()
            .any(|l| l == b"# replaced 'pane_search_string' with ''")
    );
    assert!(
        verbose
            .iter()
            .any(|l| l == b"# format 'pane_dead_status' not found")
    );
    assert_eq!(verbose.last().unwrap(), b"|");

    let split_step = sim.run_list(&[b"split-window", b"-I", b"-P", b"-F", b"#{cursor_flag}"]);
    let split_lines: Vec<Vec<u8>> = split_step
        .replies
        .iter()
        .flat_map(|r| match &r.kind {
            ReplyKind::Ok { lines } => lines.clone(),
            other => panic!("unexpected reply {other:?}"),
        })
        .collect();
    assert_eq!(split_lines, vec![b"0".to_vec()]);

    let queries_before = sim.fact_queries().len();
    let _ = sim.set_pane_fact(
        pane,
        PaneFact::Cursor(PaneCursor {
            x: 5,
            y: 2,
            saved_x: 11,
            saved_y: 7,
            visible: true,
            blinking: true,
            blinking_set: true,
            very_visible: true,
            shape: CursorShape::Underline,
            colour: Some(Colour::parse(b"green").unwrap()),
        }),
    );
    let _ = sim.set_pane_fact(pane, PaneFact::CursorCharacter(Some(b"Z")));
    let _ = sim.set_pane_fact(
        pane,
        PaneFact::History(PaneHistory {
            size: 12,
            copy_offset: 0,
            copy_size: 0,
            in_copy: false,
            bytes: 3456,
            added: 9,
            collected: 4,
            generation: 7,
        }),
    );
    let _ = sim.set_pane_fact(
        pane,
        PaneFact::TerminalModes(PaneTerminalModes {
            focus_events: true,
            theme_updates: true,
            insert: true,
            origin: true,
            wrap: false,
            synchronized_output: true,
        }),
    );
    let _ = sim.set_pane_fact(
        pane,
        PaneFact::Colours(PaneColours {
            fg: Colour::parse(b"cyan").unwrap(),
            bg: Colour::parse(b"black").unwrap(),
        }),
    );
    let _ = sim.set_pane_fact(
        pane,
        PaneFact::ScrollRegion(PaneScrollRegion {
            upper: 3,
            lower: 19,
        }),
    );
    let _ = sim.set_pane_fact(
        pane,
        PaneFact::Output(PaneOutput {
            generation: 42,
            unseen_changes: true,
        }),
    );
    let _ = sim.set_pane_fact(pane, PaneFact::SearchString(b"needle"));
    let _ = sim.set_pane_fact(pane, PaneFact::Tabs(&[4, 12, 20]));

    let fmt = concat!(
        "#{alternate_saved_x}|#{alternate_saved_y}|#{cursor_blinking}|",
        "#{cursor_character}|#{cursor_colour}|#{cursor_shape}|#{cursor_very_visible}|",
        "#{history_added}|#{history_collected}|#{history_generation}|",
        "#{insert_flag}|#{origin_flag}|#{pane_bg}|#{pane_fg}|",
        "#{pane_output_generation}|#{pane_private_modes}|#{pane_search_string}|",
        "#{pane_tabs}|#{pane_unseen_changes}|#{scroll_region_lower}|",
        "#{scroll_region_upper}|#{synchronized_output_flag}|#{wrap_flag}"
    );
    assert_eq!(
        ok_lines(&mut sim, &["display-message", "-p", "-t", "%0", fmt]),
        vec![
            b"11|7|1|Z|green|underline|1|9|4|7|1|1|black|cyan|42|6,12,25,1004,2026,2031|needle|4,12,20|1|19|3|1|0"
                .to_vec()
        ]
    );
    assert_eq!(sim.fact_queries().len(), queries_before);

    let _ = ok_lines(
        &mut sim,
        &["set-option", "-p", "-t", "%0", "cursor-colour", "yellow"],
    );
    let _ = sim.set_pane_fact(
        pane,
        PaneFact::Cursor(PaneCursor {
            shape: CursorShape::Bar,
            blinking: true,
            blinking_set: false,
            colour: None,
            ..PaneCursor::default()
        }),
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "display-message",
                "-p",
                "-t",
                "%0",
                "#{cursor_shape}|#{cursor_colour}|#{cursor_blinking}|#{pane_private_modes}"
            ]
        ),
        vec![b"bar|yellow|1|6,25,1004,2026,2031".to_vec()]
    );
}

#[test]
fn only_five_facts_stay_on_demand_with_struct_query() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = ok_lines(&mut sim, &["new-session", "-d", "-s", "a2", "cat", "-"]);
    let c0 = connect_client(
        &mut sim,
        b"c0",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
    );
    let pane = PaneId::new(0);
    let _ = ok_lines(&mut sim, &["set-option", "-g", "mouse", "on"]);
    let _ = ok_lines(
        &mut sim,
        &[
            "bind-key",
            "-T",
            "root",
            "MouseDown1Pane",
            "set-option -g -F @a2 '#{history_all_bytes}|#{C:pat}|#{mouse_word}|#{mouse_line}|#{mouse_hyperlink}'",
        ],
    );
    let q_hist = PaneFactQuery {
        pane,
        kind: PaneFactQueryKind::HistoryAllBytes,
    };
    let q_search = PaneFactQuery {
        pane,
        kind: PaneFactQueryKind::PaneSearch {
            pattern: b"pat".to_vec(),
            matching: PaneSearchMatch::Glob,
            case: PaneSearchCase::Sensitive,
        },
    };
    let q_word = PaneFactQuery {
        pane,
        kind: PaneFactQueryKind::MouseWord {
            x: 1,
            y: 1,
            screen: MouseFactScreen::Main,
        },
    };
    let q_line = PaneFactQuery {
        pane,
        kind: PaneFactQueryKind::MouseLine {
            y: 1,
            screen: MouseFactScreen::Main,
        },
    };
    let q_hyperlink = PaneFactQuery {
        pane,
        kind: PaneFactQueryKind::MouseHyperlink {
            x: 1,
            y: 1,
            screen: MouseFactScreen::Main,
        },
    };
    sim.set_pane_fact_answer(q_hist.clone(), OwnedPaneFactValue::Bytes(b"777".to_vec()));
    sim.set_pane_fact_answer(
        q_search.clone(),
        OwnedPaneFactValue::Search {
            matched_row: Some(0),
        },
    );
    sim.set_pane_fact_answer(q_word.clone(), OwnedPaneFactValue::Bytes(b"tok".to_vec()));
    sim.set_pane_fact_answer(
        q_line.clone(),
        OwnedPaneFactValue::Bytes(b"full line".to_vec()),
    );
    sim.set_pane_fact_answer(
        q_hyperlink.clone(),
        OwnedPaneFactValue::Bytes(b"https://a2".to_vec()),
    );

    let before = sim.fact_queries().len();
    let _ = sim.send_mouse(
        c0,
        RawMouseEvent {
            x: 1,
            y: 1,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    );
    assert_eq!(
        ok_lines(&mut sim, &["show-options", "-gv", "@a2"]),
        vec![b"777|1|tok|full line|https://a2".to_vec()]
    );
    let emitted: Vec<&PaneFactQuery> = sim.fact_queries()[before..].iter().flatten().collect();
    assert_eq!(
        emitted,
        vec![&q_hist, &q_search, &q_word, &q_line, &q_hyperlink]
    );
}
