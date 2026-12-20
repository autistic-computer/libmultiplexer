use multiplexer_engine::{
    CAPTURE_BYTES_MAX, Caller, CaptureContent, CaptureEmptyCells, CaptureEscape, CaptureLineBound,
    CaptureLineFlags, CaptureLineNumbers, CaptureLineTime, CaptureScreen, CaptureSequences,
    CaptureTrailingSpaces, CaptureWrappedLines, ClearHyperlinks, ClientBytesKind, ClientExitReason,
    ClientKind, ClientPeer, CompletionOutcome, Difference, Engine, EngineStartup, ExecutableCheck,
    HostInfo, Input, Output, PaneCaptureSource, PaneCursor, PaneExitStatus, PaneFact, PaneHistory,
    PaneModeKind, PipeDirection, RedrawScope, ReplyKind, RequestKind, TerminalFeatures,
};
use multiplexer_sim::{
    CapturePaneRequest, ClearedPaneHistory, ClientAction, FedPaneInput, OpenedPanePipe,
    OwnedPaneCaptureResult, Sim,
};
use multiplexer_state::{Limits, MarkedPane, PaneId, SessionId, WindowId};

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

fn ok_empty() -> ReplyKind {
    ReplyKind::Ok { lines: Vec::new() }
}

fn ok_lines(lines: &[&[u8]]) -> ReplyKind {
    ReplyKind::Ok {
        lines: lines.iter().map(|line| line.to_vec()).collect(),
    }
}

fn err_msg(msg: &[u8]) -> ReplyKind {
    ReplyKind::Error {
        message: msg.to_vec(),
    }
}

#[test]
fn floating_pane_before_target_is_first_for_window_respawn() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for command in [
        &[
            "new-session",
            "-ds",
            "a",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-",
        ][..],
        &[
            "new-pane", "-bd", "-x", "22", "-y", "8", "-t", "%0", "cat", "-",
        ][..],
    ] {
        assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
    }
    let format = ["list-panes", "-F", "#{pane_id}:#{pane_index}"];
    assert_eq!(
        sim.run_strs(&format).reply.kind,
        ok_lines(&[b"%1:0", b"%0:1"])
    );
    assert_eq!(
        sim.run_strs(&["respawn-window", "-k", "-t", "@0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(sim.run_strs(&format).reply.kind, ok_lines(&[b"%1:0"]));
}

#[test]
fn split_preserves_zoom_anchor_when_an_overlay_is_active() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for command in [
        &[
            "new-session",
            "-ds",
            "a",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-",
        ][..],
        &["split-window", "-dh", "-t", "%0", "cat", "-"][..],
        &["new-pane", "-A", "-t", "%0", "cat", "-"][..],
        &["resize-pane", "-Z", "-t", "%0"][..],
        &["split-window", "-Z", "-d", "-h", "-t", "%0", "cat", "-"][..],
    ] {
        assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
    }
    let layout = concat!(
        r#"{"V":2,"L":{"t":"v","w":80,"h":24,"x":0,"y":0,"c":["#,
        r#"{"t":"p","w":80,"h":24,"x":0,"y":0,"l":0,"i":0,"I":"%0"},"#,
        r#"{"t":"p","w":40,"h":6,"x":4,"y":2,"a":true,"i":3,"z":0,"I":"%2"}]}}"#,
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%2",
            "#{window_visible_layout}"
        ])
        .reply
        .kind,
        ok_lines(&[layout.as_bytes()])
    );
}

#[test]
fn floating_pane_made_with_z_leaves_the_window_zoomed() {
    let zoom = [
        "list-panes",
        "-F",
        "#{pane_id}:#{pane_zoomed_flag}:#{window_zoomed_flag}",
    ];
    let size = [
        "display-message",
        "-p",
        "-t",
        "%0",
        "#{pane_width}x#{pane_height}:#{pane_unzoomed_width}x#{pane_unzoomed_height}",
    ];
    for (flags, zoomed, rotated) in [
        ("-ZE", [b"%0:0:1", b"%1:1:1"], b"28x12:28x12"),
        ("-dZE", [b"%0:1:1", b"%1:0:1"], b"28x12:28x12"),
        ("-ZAE", [b"%0:0:0", b"%1:0:0"], b"80x24:28x12"),
    ] {
        let mut sim = Sim::try_new(test_limits()).unwrap();
        for command in [
            &[
                "new-session",
                "-ds",
                "z",
                "-x",
                "80",
                "-y",
                "24",
                "cat",
                "-",
            ][..],
            &[
                "new-pane", flags, "-x", "30", "-y", "14", "-B", "number", "-t", "%0",
            ][..],
        ] {
            assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
        }
        assert_eq!(
            sim.run_strs(&zoom).reply.kind,
            ok_lines(&[zoomed[0], zoomed[1]]),
            "{flags}"
        );
        assert_eq!(
            sim.run_strs(&["rotate-window", "-U", "-t", "z:0"])
                .reply
                .kind,
            ok_empty()
        );
        assert_eq!(
            sim.run_strs(&size).reply.kind,
            ok_lines(&[rotated]),
            "{flags}"
        );
    }
}

#[test]
fn detached_zoomed_float_reports_the_stacking_it_had_before_the_zoom() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-ds",
        "z",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
        "-",
    ]);
    let watcher = match sim
        .submit_input(Input::ClientConnected {
            name: b"c0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Control,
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
    let _ = sim.run_text_as(
        Some(watcher),
        Caller::empty(),
        b"refresh-client -f new-layouts,no-output",
    );
    let _ = sim.run_strs(&["new-pane", "-E", "-t", "%0"]);
    let made = sim.run_list(&[b"new-pane", b"-d", b"-Z", b"-E", b"-t", b"%0"]);
    let notes: Vec<String> = made
        .client_bytes
        .iter()
        .filter(|m| m.client == watcher && m.kind == ClientBytesKind::Control)
        .map(|m| String::from_utf8(m.data.clone()).unwrap())
        .collect();
    let tiled = r#"{"t":"p","w":80,"h":24,"x":0,"y":0,"l":0,"i":0,"I":"%0"}"#;
    let open = r#"{"V":2,"L":{"t":"v","w":80,"h":24,"x":0,"y":0,"c":["#;
    let spawned = format!(
        "{open}{tiled},{},{}]}}}}",
        r#"{"t":"p","w":40,"h":6,"x":8,"y":4,"i":2,"z":0,"I":"%2"}"#,
        r#"{"t":"p","w":40,"h":6,"x":4,"y":2,"a":true,"i":1,"z":1,"I":"%1"}"#,
    );
    let zoomed = format!(
        "{open}{tiled},{},{}]}}}}",
        r#"{"t":"p","w":40,"h":6,"x":8,"y":4,"i":2,"z":1,"I":"%2"}"#,
        r#"{"t":"p","w":40,"h":6,"x":4,"y":2,"a":true,"i":1,"z":0,"I":"%1"}"#,
    );
    let visible = r#"{"V":2,"L":{"t":"p","w":80,"h":24,"x":0,"y":0,"a":true,"i":1,"I":"%1"}}"#;
    assert_eq!(
        notes,
        vec![
            format!("%layout-change @0 {spawned} {spawned} *"),
            format!("%layout-change @0 {zoomed} {visible} *Z"),
        ]
    );
}

#[test]
fn tiled_new_pane_aimed_at_a_float_behind_zoom_is_refused() {
    for zoom_target in ["%0", "%1"] {
        let mut sim = Sim::try_new(test_limits()).unwrap();
        for command in [
            &[
                "new-session",
                "-ds",
                "z",
                "-x",
                "80",
                "-y",
                "24",
                "cat",
                "-",
            ][..],
            &["new-pane", "-E", "-t", "%0"][..],
            &["resize-pane", "-Z", "-t", zoom_target][..],
        ] {
            assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
        }
        let refused = sim.run_strs(&["new-pane", "-d", "-L", "-E", "-t", "%1"]);
        assert_eq!(refused.reply.kind, err_msg(b"can't split a floating pane"));
        assert_eq!(
            refused.differences,
            vec![Difference::new(
                "server.tiled-new-pane-on-zoomed-float-exit"
            )]
        );
        let zoomed = format!("{zoom_target}:1");
        assert_eq!(
            sim.run_strs(&[
                "list-panes",
                "-f",
                "#{pane_zoomed_flag}",
                "-F",
                "#{pane_id}:#{window_zoomed_flag}"
            ])
            .reply
            .kind,
            ok_lines(&[zoomed.as_bytes()])
        );
    }
}

#[test]
fn failed_pane_start_leaves_zoom_and_the_split_float_as_they_were() {
    let state = [
        "list-panes",
        "-F",
        "#{pane_id}:#{pane_width}x#{pane_height}:#{window_zoomed_flag}",
    ];
    for (setup, command, after, difference) in [
        (
            &["split-window", "-dhE", "-t", "%0"][..],
            &["new-pane", "-Z", "-t", "%0", "cat", "-"][..],
            [b"%0:40x24:0".as_slice(), b"%1:39x24:0"],
            true,
        ),
        (
            &["new-pane", "-dE", "-x", "40", "-y", "12", "-t", "%0"][..],
            &["split-window", "-t", "%1", "cat", "-"][..],
            [b"%0:80x24:0".as_slice(), b"%1:38x10:0"],
            true,
        ),
        (
            &[
                "new-pane", "-dE", "-x", "20", "-y", "6", "-X", "10", "-Y", "2", "-t", "%0",
            ][..],
            &["split-window", "-t", "%1", "cat", "-"][..],
            [b"%0:80x24:0".as_slice(), b"%1:18x4:0"],
            false,
        ),
        (
            &["split-window", "-dhE", "-t", "%0"][..],
            &["split-window", "-t", "%0", "cat", "-"][..],
            [b"%0:40x24:0".as_slice(), b"%1:39x24:0"],
            false,
        ),
    ] {
        let mut sim = Sim::try_new(test_limits()).unwrap();
        for command in [
            &[
                "new-session",
                "-ds",
                "z",
                "-x",
                "80",
                "-y",
                "24",
                "cat",
                "-",
            ][..],
            setup,
        ] {
            assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
        }
        sim.fail_next_start(b"boom");
        let failed = sim.run_strs(command);
        assert_eq!(failed.reply.kind, err_msg(b"create pane failed: boom"));
        let expected = if difference {
            vec![Difference::new(
                "server.split-window-failed-spawn-untouched",
            )]
        } else {
            Vec::new()
        };
        assert_eq!(failed.differences, expected, "{command:?}");
        assert_eq!(sim.run_strs(&state).reply.kind, ok_lines(&after));
    }
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for command in [
        &[
            "new-session",
            "-ds",
            "z",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-",
        ][..],
        &["split-window", "-dhE", "-t", "%0"][..],
        &["resize-pane", "-Z", "-t", "%1"][..],
    ] {
        assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
    }
    sim.fail_next_start(b"boom");
    let failed = sim.run_strs(&["split-window", "-Z", "-t", "%0", "cat", "-"]);
    assert_eq!(failed.reply.kind, err_msg(b"create pane failed: boom"));
    assert_eq!(failed.differences, Vec::new());
    assert_eq!(
        sim.run_strs(&state).reply.kind,
        ok_lines(&[b"%0:40x24:1", b"%1:80x24:1"])
    );
}

#[test]
fn failed_floating_resize_keeps_cell_edits_until_a_successful_fit() {
    for (before, flags, error, before_fit, after_fit, cell) in [
        (
            None,
            &["-x", "30", "-R", "bad"][..],
            b"adjustment invalid".as_slice(),
            "4:40",
            "4:28",
            (4, 28),
        ),
        (
            None,
            &["-L3", "-R", "bad"][..],
            b"adjustment invalid".as_slice(),
            "4:40",
            "1:43",
            (1, 43),
        ),
        (
            Some("-L3"),
            &["-x", "35", "-y", "bad"][..],
            b"height invalid".as_slice(),
            "1:43",
            "1:33",
            (1, 33),
        ),
    ] {
        let mut sim = Sim::try_new(test_limits()).unwrap();
        for command in [
            &[
                "new-session",
                "-ds",
                "a",
                "-x",
                "80",
                "-y",
                "24",
                "cat",
                "-",
            ][..],
            &["split-window", "-dE", "-t", "%0"][..],
            &["new-pane", "-AdE", "-t", "%0"][..],
            &["resize-pane", "-Z", "-t", "%0"][..],
        ] {
            assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
        }
        let resize = ["resize-pane", "-t", "%2"];
        if let Some(flag) = before {
            assert_eq!(
                sim.run_strs(&["resize-pane", "-t", "%2", flag]).reply.kind,
                ok_empty()
            );
        }
        let command: Vec<_> = resize.into_iter().chain(flags.iter().copied()).collect();
        assert_eq!(sim.run_strs(&command).reply.kind, err_msg(error));
        let observe = [
            "display-message",
            "-p",
            "-t",
            "%2",
            "#{pane_left}:#{pane_width}|#{window_visible_layout}",
        ];
        let (cell_left, cell_width) = cell;
        let layout = format!(
            concat!(
                r#"{{"V":2,"L":{{"t":"v","w":80,"h":24,"x":0,"y":0,"c":["#,
                r#"{{"t":"p","w":80,"h":24,"x":0,"y":0,"a":true,"i":0,"I":"%0"}},"#,
                r#"{{"t":"p","w":{0},"h":6,"x":{1},"y":2,"i":2,"z":0,"I":"%2"}}]}}}}"#,
            ),
            cell_width, cell_left,
        );
        assert_eq!(
            sim.run_strs(&observe).reply.kind,
            ok_lines(&[format!("{before_fit}|{layout}").as_bytes()])
        );
        assert_eq!(sim.run_strs(&resize).reply.kind, ok_empty());
        assert_eq!(
            sim.run_strs(&observe).reply.kind,
            ok_lines(&[format!("{after_fit}|{layout}").as_bytes()])
        );
    }
}

#[test]
fn nested_splits_options_empty_spawn_and_kill_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&[
            "new-session",
            "-d",
            "-s",
            "w",
            "-n",
            "main",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-"
        ])
        .reply
        .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-h", "-t", "w:0.0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-v", "-t", "w:0.1"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-h", "-t", "w:0.2"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "list-panes",
            "-t",
            "w:0",
            "-F",
            "#{pane_id}:#{pane_left},#{pane_top}:#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[
            b"%0:0,0:40x24",
            b"%1:41,0:39x12",
            b"%2:41,13:19x11",
            b"%3:61,13:19x11",
        ])
    );

    assert_eq!(
        sim.run_strs(&["kill-pane", "-t", "w:0.1"]).reply.kind,
        ok_empty()
    );
    assert_eq!(sim.closed_panes(), &[PaneId::new(1)]);
    assert_eq!(
        sim.run_strs(&[
            "list-panes",
            "-t",
            "w:0",
            "-F",
            "#{pane_id}:#{pane_left},#{pane_top}:#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"%0:0,0:40x24", b"%2:41,0:19x24", b"%3:61,0:19x24",])
    );

    let split_out = sim.run_list_as(
        None,
        Caller {
            directory: Some(b"/work"),
            home: Some(b"/home/u"),
            environment: &[],
        },
        &[
            b"split-window",
            b"-d",
            b"-b",
            b"-f",
            b"-v",
            b"-l",
            b"4",
            b"-c",
            b"sub",
            b"-e",
            b"FOO=bar",
            b"-s",
            b"bg=blue",
            b"-S",
            b"fg=red",
            b"-R",
            b"fg=white",
            b"-B",
            b"double",
            b"-k",
            b"-m",
            b"done",
            b"-T",
            b"hdr",
            b"-P",
            b"-F",
            b"#{session_name}:#{window_index}.#{pane_index}:#{pane_id}",
            b"-t",
            b"w:0.0",
            b"sh",
        ],
    );
    assert_eq!(split_out.replies.len(), 1);
    assert_eq!(split_out.replies[0].kind, ok_lines(&[b"w:0.0:%4"]));
    let last_started = sim.started_panes().last().unwrap();
    assert_eq!(last_started.pane, PaneId::new(4));
    assert_eq!(
        last_started.directory.as_deref(),
        Some(b"/work/sub".as_slice())
    );
    assert_eq!(last_started.arguments, vec![b"sh".to_vec()]);
    assert!(
        last_started
            .environment
            .contains(&(b"FOO".to_vec(), b"bar".to_vec()))
    );
    assert!(
        last_started
            .environment
            .contains(&(b"TMUX_PANE".to_vec(), b"%4".to_vec()))
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-g", "-t", "%4"]).reply.kind,
        ok_lines(&[b"bg=blue"])
    );

    let started_before_empty = sim.started_panes().len();
    assert_eq!(
        sim.run_strs(&[
            "new-pane", "-L", "-E", "-d", "-h", "-p", "25", "-t", "%0", "-P"
        ])
        .reply
        .kind,
        ok_lines(&[b"w:0.2"])
    );
    assert_eq!(sim.started_panes().len(), started_before_empty);
    assert_eq!(
        sim.run_strs(&["split-window", "-E", "-t", "%0", "sh"])
            .reply
            .kind,
        err_msg(b"command cannot be given for empty pane")
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-B", "bogus", "-t", "%0"])
            .reply
            .kind,
        err_msg(b"pane-border-lines unknown value: bogus")
    );

    sim.fail_next_start(b"fork failed");
    assert_eq!(
        sim.run_strs(&["split-window", "-h", "-t", "%0", "sh"])
            .reply
            .kind,
        err_msg(b"create pane failed: fork failed")
    );
    assert_eq!(
        sim.run_strs(&["list-panes", "-t", "w:0", "-F", "#{pane_id}"])
            .reply
            .kind,
        ok_lines(&[b"%4", b"%0", b"%5", b"%2", b"%3"])
    );
    assert_eq!(
        sim.run_strs(&["kill-pane", "-f", "1", "-t", "%0"])
            .reply
            .kind,
        err_msg(b"-f only valid with -a")
    );
    assert_eq!(
        sim.run_strs(&["kill-pane", "-a", "-f", "#{pane_index}", "-t", "%4"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["list-panes", "-t", "w:0", "-F", "#{pane_id}"])
            .reply
            .kind,
        ok_lines(&[b"%4"])
    );
    assert_eq!(
        sim.run_strs(&["kill-pane", "-t", "%4"]).reply.kind,
        ok_empty()
    );
    assert_eq!(sim.engine().state().session_count(), 0);
}

#[test]
fn select_last_swap_and_rotate_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-d", "-h", "-t", "$0:0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );

    assert_eq!(
        sim.run_strs(&["last-pane", "-t", "$0:0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{pane_id}"])
            .reply
            .kind,
        ok_lines(&[b"%1"])
    );

    assert_eq!(
        sim.run_strs(&["select-pane", "-L", "-t", "%1"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{pane_id}"])
            .reply
            .kind,
        ok_lines(&[b"%0"])
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-P", "bg=green", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-g", "-t", "%0"]).reply.kind,
        ok_lines(&[b"bg=green"])
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-d", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-e", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-T", "pane-zero", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );

    assert_eq!(
        sim.run_strs(&["swap-pane", "-d", "-s", "%0", "-t", "%1"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.engine()
            .state()
            .window(WindowId::new(0))
            .unwrap()
            .active_pane,
        PaneId::new(0)
    );
    assert_eq!(
        sim.run_strs(&["swap-pane", "-d", "-s", "%1", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.engine()
            .state()
            .window(WindowId::new(0))
            .unwrap()
            .active_pane,
        PaneId::new(1)
    );

    assert_eq!(
        sim.run_strs(&["new-window", "-d", "-t", "$0:1", "-n", "w1", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-d", "-h", "-t", "$0:1", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-d", "-v", "-t", "$0:1", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["last-pane", "-t", "$0:1"]).reply.kind,
        err_msg(b"no last pane")
    );
    assert_eq!(
        sim.run_strs(&["rotate-window", "-D", "-t", "$0:1"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["list-panes", "-t", "$0:1", "-F", "#{pane_id}"])
            .reply
            .kind,
        ok_lines(&[b"%3", b"%2", b"%4"])
    );
    assert_eq!(
        sim.run_strs(&["rotate-window", "-U", "-t", "$0:1"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["list-panes", "-t", "$0:1", "-F", "#{pane_id}"])
            .reply
            .kind,
        ok_lines(&[b"%2", b"%4", b"%3"])
    );
    assert_eq!(
        sim.run_strs(&["swap-pane", "-D", "-t", "%2"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["list-panes", "-t", "$0:1", "-F", "#{pane_id}"])
            .reply
            .kind,
        ok_lines(&[b"%4", b"%2", b"%3"])
    );
    assert_eq!(
        sim.run_strs(&["swap-pane", "-U", "-t", "%2"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["list-panes", "-t", "$0:1", "-F", "#{pane_id}"])
            .reply
            .kind,
        ok_lines(&[b"%2", b"%4", b"%3"])
    );

    assert_eq!(
        sim.run_strs(&["select-pane", "-m", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.engine().state().marked_pane(),
        Some(MarkedPane {
            session: SessionId::new(0),
            link_index: 0,
            window: WindowId::new(0),
            pane: PaneId::new(0),
        })
    );
    let swap_out = sim.run_strs(&["swap-pane", "-s", "%2", "-t", "%0"]);
    assert_eq!(swap_out.reply.kind, ok_empty());
    assert_eq!(
        swap_out.differences,
        vec![Difference::new(
            "server.swap-pane-cross-window-resurrects-mark"
        )]
    );
    assert_eq!(
        sim.engine().state().marked_pane(),
        Some(MarkedPane {
            session: SessionId::new(0),
            link_index: 1,
            window: WindowId::new(1),
            pane: PaneId::new(0),
        })
    );
    let swap_back = sim.run_strs(&["swap-pane", "-s", "%0", "-t", "%2"]);
    assert_eq!(swap_back.reply.kind, ok_empty());
    assert_eq!(
        swap_back.differences,
        vec![Difference::new(
            "server.swap-pane-cross-window-resurrects-mark"
        )]
    );
    assert_eq!(
        sim.engine().state().marked_pane(),
        Some(MarkedPane {
            session: SessionId::new(0),
            link_index: 0,
            window: WindowId::new(0),
            pane: PaneId::new(0),
        })
    );
    assert_eq!(sim.run_strs(&["select-pane", "-M"]).reply.kind, ok_empty());
    assert_eq!(sim.engine().state().marked_pane(), None);
}

#[test]
fn host_grid_limit_refuses_oversize_without_leaving_a_partial_resize() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.engine_mut().set_grid_limit(120, 60, 3600);
    let refused = err_msg(b"terminal grid too large");
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-x", "120", "-y", "31"])
            .reply
            .kind,
        refused
    );
    assert!(sim.started_panes().is_empty());
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-x", "80", "-y", "24"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(sim.run_strs(&["split-window", "-h"]).reply.kind, ok_empty());
    assert_eq!(sim.run_strs(&["resize-pane", "-Z"]).reply.kind, ok_empty());
    let changes = sim.resized_panes().len();
    for size in [["121", "12"], ["20", "61"], ["100", "37"]] {
        assert_eq!(
            sim.run_strs(&["resize-window", "-x", size[0], "-y", size[1]])
                .reply
                .kind,
            refused
        );
    }
    assert_eq!(sim.resized_panes().len(), changes);
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "#{window_width}x#{window_height} #{window_zoomed_flag}"
        ])
        .reply
        .kind,
        ok_lines(&[b"80x24 1"])
    );
    assert_eq!(
        sim.run_strs(&["resize-window", "-x", "120", "-y", "30"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{pane_width}x#{pane_height}"])
            .reply
            .kind,
        ok_lines(&[b"120x30"])
    );
}

#[test]
fn resize_and_layout_selection_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&[
            "new-session",
            "-d",
            "-s",
            "w",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-"
        ])
        .reply
        .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["resize-window", "-x", "81", "-y", "25"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-h", "-d", "-t", "%0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    let json_layout = "{\"V\":2,\"L\":{\"t\":\"h\",\"w\":81,\"h\":25,\"x\":0,\"y\":0,\"c\":[{\"t\":\"p\",\"w\":40,\"h\":25,\"x\":0,\"y\":0,\"l\":0,\"i\":0},{\"t\":\"p\",\"w\":40,\"h\":25,\"x\":41,\"y\":0,\"l\":2,\"i\":1}]}}";
    let sel = sim.run_strs(&["select-layout", json_layout]);
    assert_eq!(sel.reply.kind, ok_empty());
    assert_eq!(
        sel.differences,
        vec![Difference::new("layout.json-active-on-last-stack")]
    );
    assert_eq!(sim.run_strs(&["last-pane"]).reply.kind, ok_empty());
    assert_eq!(
        sim.engine()
            .state()
            .window(WindowId::new(0))
            .unwrap()
            .active_pane,
        PaneId::new(1)
    );

    assert_eq!(
        sim.run_strs(&["resize-pane", "-x", "20", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["resize-pane", "-R", "5", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "list-panes",
            "-t",
            "w:0",
            "-F",
            "#{pane_id}:#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"%0:25x25", b"%1:55x25"])
    );
    assert_eq!(
        sim.run_strs(&["select-layout", "even-vertical"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "list-panes",
            "-t",
            "w:0",
            "-F",
            "#{pane_id}:#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"%0:81x12", b"%1:81x12"])
    );
    assert_eq!(
        sim.run_strs(&["select-layout", "-o"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "list-panes",
            "-t",
            "w:0",
            "-F",
            "#{pane_id}:#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"%0:25x25", b"%1:55x25"])
    );
    assert_eq!(sim.run_strs(&["next-layout"]).reply.kind, ok_empty());
    assert_eq!(sim.run_strs(&["previous-layout"]).reply.kind, ok_empty());
    assert_eq!(
        sim.run_strs(&["select-layout", "-E", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["select-layout", "bad"]).reply.kind,
        err_msg(b"malformed layout header: bad")
    );
    assert_eq!(
        sim.run_strs(&["select-layout", "0000,80x24,0,0,0"])
            .reply
            .kind,
        err_msg(b"invalid layout checksum: 0000,80x24,0,0,0")
    );

    let _ = sim.submit_input(Input::ClientConnected {
        name: b"c1",
        tty: b"/dev/pts/1",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 100,
        height: 31,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let _ = sim.submit_input(Input::ClientConnected {
        name: b"c2",
        tty: b"/dev/pts/2",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 60,
        height: 21,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    assert_eq!(
        sim.run_strs(&["resize-window", "-a", "-t", "w:0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        (
            sim.engine().state().window(WindowId::new(0)).unwrap().width,
            sim.engine()
                .state()
                .window(WindowId::new(0))
                .unwrap()
                .height,
        ),
        (60, 20)
    );
    assert_eq!(
        sim.run_strs(&["resize-window", "-A", "-t", "w:0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        (
            sim.engine().state().window(WindowId::new(0)).unwrap().width,
            sim.engine()
                .state()
                .window(WindowId::new(0))
                .unwrap()
                .height,
        ),
        (100, 30)
    );
}

#[test]
fn break_join_and_move_pane_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["new-window", "-d", "-t", "$0:2", "-n", "w2", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["break-pane", "-d", "-s", "$0:0.%0", "-t", "$0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .current_window_index,
        2
    );

    assert_eq!(
        sim.run_strs(&["split-window", "-h", "-t", "$0:1.%0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "break-pane",
            "-d",
            "-n",
            "solo",
            "-P",
            "-F",
            "#{session_name}:#{window_index}.#{pane_index}:#{window_name}",
            "-s",
            "%2",
            "-t",
            "$0:5"
        ])
        .reply
        .kind,
        ok_lines(&[b"s0:5.0:solo"])
    );

    assert_eq!(
        sim.run_strs(&["join-pane", "-s", "%2", "-t", "%2"])
            .reply
            .kind,
        err_msg(b"source and target panes must be different")
    );
    assert_eq!(
        sim.run_strs(&["move-pane", "-P", "top-right", "-t", "%0"])
            .reply
            .kind,
        err_msg(b"pane is not floating")
    );
    assert_eq!(
        sim.run_strs(&["join-pane", "-h", "-b", "-l", "20", "-s", "%2", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "list-panes",
            "-t",
            "$0:1",
            "-F",
            "#{pane_id}:#{pane_left},#{pane_top}:#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"%2:0,0:20x24", b"%0:21,0:59x24"])
    );
    assert_eq!(
        sim.run_strs(&[
            "list-windows",
            "-t",
            "s0",
            "-F",
            "#{window_index}:#{window_name}"
        ])
        .reply
        .kind,
        ok_lines(&[b"1:w0", b"2:w2"])
    );
    assert_eq!(
        sim.run_strs(&["move-pane", "-v", "-s", "%2", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "list-panes",
            "-t",
            "$0:1",
            "-F",
            "#{pane_id}:#{pane_left},#{pane_top}:#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"%0:0,0:80x12", b"%2:0,13:80x11"])
    );
}

#[test]
fn respawn_pane_and_window_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-h", "-t", "%0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["respawn-pane", "-t", "%0"]).reply.kind,
        err_msg(b"respawn pane failed: pane s0:0.0 still active")
    );
    sim.fail_next_start(b"exec failed");
    assert_eq!(
        sim.run_strs(&["respawn-pane", "-k", "-t", "%0", "sh"])
            .reply
            .kind,
        err_msg(b"respawn pane failed: exec failed")
    );
    assert_eq!(sim.engine().state().pane(PaneId::new(0)).unwrap().pid, 0);
    assert!(sim.closed_panes().contains(&PaneId::new(0)));
    assert_eq!(
        sim.run_strs(&[
            "respawn-pane",
            "-k",
            "-c",
            "/tmp",
            "-e",
            "X=1",
            "-t",
            "%0",
            "sh"
        ])
        .reply
        .kind,
        ok_empty()
    );
    assert_eq!(
        sim.engine().state().pane(PaneId::new(0)).unwrap().pid,
        1_002
    );
    assert_eq!(
        sim.run_strs(&["respawn-pane", "-k", "-E", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(sim.engine().state().pane(PaneId::new(0)).unwrap().pid, 0);
    assert_eq!(
        sim.run_strs(&["respawn-pane", "-t", "%0", "sh"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.engine().state().pane(PaneId::new(0)).unwrap().pid,
        1_003
    );

    assert_eq!(
        sim.run_strs(&["respawn-window", "-t", "s0:0"]).reply.kind,
        err_msg(b"respawn window failed: window s0:0 still active")
    );
    sim.fail_next_start(b"no proc");
    assert_eq!(
        sim.run_strs(&["respawn-window", "-k", "-t", "s0:0", "sh"])
            .reply
            .kind,
        err_msg(b"respawn window failed: no proc")
    );
    assert_eq!(
        sim.engine()
            .state()
            .window(WindowId::new(0))
            .unwrap()
            .pane_count,
        1
    );
    assert_eq!(sim.engine().state().pane(PaneId::new(0)).unwrap().pid, 0);
    assert!(sim.closed_panes().contains(&PaneId::new(1)));
    assert_eq!(
        sim.run_strs(&["respawn-window", "-k", "-t", "s0:0", "sh"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "list-panes",
            "-t",
            "s0:0",
            "-F",
            "#{pane_id}:#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"%0:80x24"])
    );
    assert!(sim.closed_panes().contains(&PaneId::new(1)));
}

#[test]
fn empty_respawn_drops_the_process_id_and_the_tty_name() {
    let show = [
        "display-message",
        "-p",
        "-t",
        "%0",
        "#{pane_pid}|#{pane_tty}|#{pane_dead}",
    ];
    for respawn in [
        &["respawn-pane", "-k", "-E", "-t", "%0"][..],
        &["respawn-window", "-k", "-E", "-t", "s0:0"][..],
    ] {
        let mut sim = Sim::try_new(test_limits()).unwrap();
        let _ = sim.run_strs(&["new-session", "-ds", "s0", "cat", "-"]);
        let _ = sim.set_pane_tty(PaneId::new(0), b"/dev/pts/4");
        let _ = sim.set_pane_fact(PaneId::new(0), PaneFact::CurrentPid(4242));
        assert_eq!(
            sim.run_strs(&show).reply.kind,
            ok_lines(&[b"4242|/dev/pts/4|0"])
        );
        assert_eq!(sim.run_strs(respawn).reply.kind, ok_empty());
        assert_eq!(sim.run_strs(&show).reply.kind, ok_lines(&[b"||0"]));
        assert_eq!(
            sim.engine().pane_meta(PaneId::new(0)).unwrap().tty,
            Vec::<u8>::new()
        );
    }
}

#[test]
fn not_built_pane_commands_and_floating_or_zoom_flags() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );

    assert_eq!(
        sim.run_strs(&["new-pane", "-L", "-O", "-t", "%0"])
            .reply
            .kind,
        err_msg(b"modal pane must be floating")
    );
    assert_eq!(
        sim.run_strs(&["resize-pane", "-Z", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-Z", "-t", "%0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["resize-pane", "-Z", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-Z", "-t", "%1"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["last-pane", "-Z", "-t", "s0:0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["swap-pane", "-Z", "-s", "%0", "-t", "%1"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["rotate-window", "-Z", "-t", "s0:0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["new-pane", "-t", "%0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["new-pane", "-O", "-t", "%0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["break-pane", "-W", "-s", "%1", "-t", "s0:"])
            .reply
            .kind,
        ok_empty()
    );
}

#[test]
fn pane_target_order_size_env_filter_and_title_expansion() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_host_info(HostInfo {
        host: b"box.local".to_vec(),
        socket_path: b"/tmp/tmux-1000/default".to_vec(),
        pid: Some(4321),
        start_time_sec: Some(1_700_000_000),
        uid: Some(1000),
        user: b"dev".to_vec(),
    });
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "-c", "/sess", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["resize-pane", "-M", "-t", "%999"])
            .reply
            .kind,
        err_msg(b"can't find pane: %999")
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-l", "#{pane_title}", "-t", "%0"])
            .reply
            .kind,
        err_msg(b"invalid tiled geometry invalid")
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-t", "%0", "-T", "10%"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-l", "#{pane_title}", "-t", "%0"])
            .reply
            .kind,
        err_msg(b"invalid tiled geometry invalid")
    );
    let mut bad_env = vec![b'A'; multiplexer_state::environment::NAME_BYTES_MAX as usize + 1];
    bad_env.extend_from_slice(b"=1");
    let bad_split = sim.run_list(&[b"split-window", b"-e", &bad_env, b"-t", b"%0", b"cat", b"-"]);
    assert!(matches!(bad_split.replies[0].kind, ReplyKind::Error { .. }));
    let conn = sim.submit_input(Input::ClientConnected {
        kind: ClientKind::Control,
        name: b"c0",
        tty: b"",
        session: None,
        width: 100,
        height: 30,
        features: TerminalFeatures::NONE,
        peer: ClientPeer::ServerOwner,
    });
    let ReplyKind::ClientConnected { client } = conn.replies[0].kind else {
        panic!("expected ClientConnected");
    };
    let attach = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"attach-session", b"-t", b"s0"],
    );
    assert_eq!(attach.replies[0].kind, ok_empty());
    let caller = Caller {
        directory: Some(b"/other"),
        home: Some(b"/home/u"),
        environment: &[],
    };
    let split = sim.run_list_as(
        Some(client),
        caller,
        &[
            b"split-window",
            b"-h",
            b"-c",
            b"sub",
            b"-e",
            b"FOO=bar",
            b"-t",
            b"%0",
            b"cat",
            b"-",
        ],
    );
    assert_eq!(split.replies[0].kind, ok_empty());
    let started = sim.started_panes().last().unwrap();
    assert_eq!(started.pane, PaneId::new(1));
    assert_eq!(started.directory.as_deref(), Some(b"/sess/sub".as_slice()));
    assert!(
        started
            .environment
            .contains(&(b"TERM".to_vec(), b"tmux-256color".to_vec()))
    );
    assert!(
        started
            .environment
            .contains(&(b"FOO".to_vec(), b"bar".to_vec()))
    );
    assert!(
        started
            .environment
            .contains(&(b"TMUX".to_vec(), b"/tmp/tmux-1000/default,4321,0".to_vec()))
    );
    assert!(
        started
            .environment
            .contains(&(b"TMUX_PANE".to_vec(), b"%1".to_vec()))
    );
    assert!(started.environment.iter().any(|(k, _)| k == b"PATH"));
    assert!(started.environment.iter().any(|(k, _)| k == b"SHELL"));
    assert_eq!(
        sim.run_strs(&["select-pane", "-R", "-t", "%0", "-T", "#{pane_id}"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "%1", "#{pane_title}"])
            .reply
            .kind,
        ok_lines(&[b"%0"])
    );
}

#[test]
fn pane_kill_filter_detach_resize_break_respawn_and_request_order() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-h", "-t", "%0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-v", "-t", "%1", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-t", "%1"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["kill-pane", "-a", "-t", "%2", "-f", "#{pane_active}"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["list-panes", "-t", "s0:0", "-F", "#{pane_id}"])
            .reply
            .kind,
        ok_lines(&[b"%2"])
    );
    assert_eq!(
        sim.run_strs(&["break-pane", "-b", "-s", "s0:0.0", "-t", "s0:0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-h", "-t", "%2", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["resize-pane", "-t", "%2", "-x", "30", "-y", "bad"])
            .reply
            .kind,
        err_msg(b"height invalid")
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "%2", "#{pane_width}"])
            .reply
            .kind,
        ok_lines(&[b"30"])
    );
    assert_eq!(
        sim.run_strs(&["respawn-pane", "-k", "-E", "-t", "%2"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["respawn-pane", "-t", "%2"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.started_panes().last().unwrap().arguments,
        vec![b"cat".to_vec(), b"-".to_vec()]
    );
    let mut out = Output::new();
    sim.engine_mut().submit(
        99,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"kill-pane", b"-t", b"%3"],
        },
        &mut out,
    );
    assert!(matches!(
        out.requests()[0].kind,
        RequestKind::ResizePane { .. }
    ));
    assert!(
        matches!(out.requests()[1].kind, RequestKind::ClosePane { pane } if pane == PaneId::new(3))
    );
}

#[test]
fn pane_last_kill_detach_on_destroy_control_resize_and_swap_zoom_fix() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s1", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    let conn = sim.submit_input(Input::ClientConnected {
        kind: ClientKind::Control,
        name: b"c0",
        tty: b"",
        session: None,
        width: 111,
        height: 33,
        features: TerminalFeatures::NONE,
        peer: ClientPeer::ServerOwner,
    });
    let ReplyKind::ClientConnected { client } = conn.replies[0].kind else {
        panic!("expected ClientConnected");
    };
    assert_eq!(
        sim.run_list_as(
            Some(client),
            Caller::empty(),
            &[b"attach-session", b"-t", b"s0"]
        )
        .replies[0]
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_list_as(
            Some(client),
            Caller::empty(),
            &[b"refresh-client", b"-C", b"111x33"]
        )
        .replies[0]
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["resize-window", "-A", "-t", "s0:0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "s0:0",
            "#{window_width}x#{window_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"111x33"])
    );
    assert_eq!(
        sim.run_strs(&["set-option", "-g", "detach-on-destroy", "off"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["kill-pane", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.engine().state().client(client).unwrap().session,
        Some(SessionId::new(1))
    );
    assert_eq!(
        sim.run_strs(&["new-pane", "-t", "%1", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["resize-pane", "-Z", "-t", "%2"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["select-pane", "-m", "-t", "%1"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{pane_marked_set}"])
            .reply
            .kind,
        ok_lines(&[b"0"])
    );
    let bad_swap = sim.run_strs(&["swap-pane", "-D", "-t", "%2"]);
    assert_eq!(
        bad_swap.reply.kind,
        err_msg(b"cannot swap down on floating pane")
    );
    assert_eq!(
        bad_swap.differences,
        vec![Difference::new("server.swap-pane-direction-error-unzooms")]
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "s1:0",
            "#{window_zoomed_flag}"
        ])
        .reply
        .kind,
        ok_lines(&[b"1"])
    );
}

#[test]
fn zoom_split_swap_rotate_layout_and_host_title_match_tmux() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_host_info(HostInfo {
        host: b"box.local".to_vec(),
        ..HostInfo::default()
    });
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s0",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
    ]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "%0", "#{pane_title}"])
            .reply
            .kind,
        ok_lines(&[b"box.local"])
    );
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s1",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
    ]);
    let _ = sim.run_strs(&[
        "set-window-option",
        "-t",
        "s0:0",
        "pane-border-status",
        "top",
    ]);
    let _ = sim.run_strs(&[
        "new-pane", "-d", "-Z", "-x", "40", "-y", "6", "-X", "0", "-Y", "10", "-t", "s0:0.0", "cat",
    ]);
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%2",
            "#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"80x24"])
    );
    let _ = sim.run_strs(&["rotate-window", "-t", "s0:0"]);
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%0",
            "#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"38x4"])
    );
    let _ = sim.run_strs(&["swap-pane", "-s", "%1", "-t", "%0"]);
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%1",
            "#{pane_width}x#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"38x4"])
    );
    let _ = sim.run_strs(&["kill-pane", "-t", "%2"]);
    let _ = sim.run_strs(&["resize-pane", "-t", "%1", "-x", "30"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "%1", "#{pane_width}"])
            .reply
            .kind,
        ok_lines(&[b"28"])
    );
}

#[test]
fn break_last_pane_moves_the_source_client_to_the_surviving_session() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for name in ["destination", "source"] {
        assert_eq!(
            sim.run_strs(&["new-session", "-ds", name, "cat", "-"])
                .reply
                .kind,
            ok_empty()
        );
    }
    let connected = sim.submit_input(Input::ClientConnected {
        name: b"client",
        tty: b"",
        kind: ClientKind::Control,
        session: Some(SessionId::new(1)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    assert!(
        matches!(connected.replies[0].kind, ReplyKind::ClientConnected { .. }),
        "{connected:?}"
    );
    assert_eq!(
        sim.run_strs(&["set-option", "-t", "source", "detach-on-destroy", "off"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["break-pane", "-ds", "%1", "-t", "destination:1"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["list-clients", "-F", "#{client_session}"])
            .reply
            .kind,
        ok_lines(&[b"destination"])
    );
}

#[test]
fn retile_preserves_the_over_zoom_flag() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-ds", "s0", "cat", "-"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "new-pane", "-A", "-x", "20", "-y", "6", "-t", "%0", "cat", "-"
        ])
        .reply
        .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["join-pane", "-s", "%1", "-t", "%1"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%1",
            "#{pane_floating_flag}:#{pane_flags}"
        ])
        .reply
        .kind,
        ok_lines(&[b"0:*A"])
    );
}

#[test]
fn next_layout_unzoom_and_join_pane_exit_control_order() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s0",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
    ]);
    let _ = sim.run_strs(&["split-window", "-d", "-v", "-t", "s0:0", "cat"]);
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "s1",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
    ]);
    let c0 = match sim
        .submit_input(Input::ClientConnected {
            name: b"c0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Control,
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
    let c1 = match sim
        .submit_input(Input::ClientConnected {
            name: b"c1",
            tty: b"/dev/pts/1",
            kind: ClientKind::Control,
            session: Some(SessionId::new(1)),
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

    let _ = sim.run_strs(&["resize-pane", "-Z", "-t", "%0"]);
    let nl = sim.run_list(&[b"next-layout", b"-t", b"s0:0"]);
    let c0_notes: Vec<Vec<u8>> = nl
        .client_bytes
        .iter()
        .filter(|m| m.client == c0 && m.kind == ClientBytesKind::Control)
        .map(|m| m.data.clone())
        .collect();
    assert_eq!(c0_notes.len(), 3);
    assert_ne!(c0_notes[0], c0_notes[1]);
    assert_eq!(c0_notes[1], c0_notes[2]);

    let jp = sim.run_list(&[b"join-pane", b"-s", b"s1:0.0", b"-t", b"s0:0.0"]);
    let c0_notes: Vec<&[u8]> = jp
        .client_bytes
        .iter()
        .filter(|m| m.client == c0 && m.kind == ClientBytesKind::Control)
        .map(|m| m.data.as_slice())
        .filter(|line| line.starts_with(b"%layout-change @0 ") || *line == b"%client-detached c1")
        .collect();
    let [layout, detached] = c0_notes.as_slice() else {
        panic!("expected layout change and client detach, got {c0_notes:?}");
    };
    assert!(layout.starts_with(b"%layout-change @0 "), "{c0_notes:?}");
    assert_eq!(*detached, b"%client-detached c1");

    let c1_notes: Vec<Vec<u8>> = jp
        .client_bytes
        .iter()
        .filter(|m| m.client == c1 && m.kind == ClientBytesKind::Control)
        .map(|m| m.data.clone())
        .collect();
    assert_eq!(
        c1_notes,
        vec![b"%window-pane-changed @0 %2".to_vec(), b"%exit".to_vec()]
    );
}

#[test]
fn split_and_new_pane_stdin_input_and_display_message_i() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "sw",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
        "-",
    ]);
    assert_eq!(
        sim.run_strs(&["split-window", "-I", "-t", "sw:0.0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-I", "-t", "sw:0.1"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-I", "-t", "sw:0.0"])
            .reply
            .kind,
        err_msg(b"pane is not empty")
    );
    assert_eq!(
        sim.run_strs(&["new-pane", "-I", "-x", "20", "-y", "6", "-t", "sw:0.0"])
            .reply
            .kind,
        ok_empty()
    );
    assert!(sim.pane_writes().is_empty());
    assert_eq!(
        sim.fed_pane_inputs(),
        &[
            FedPaneInput {
                pane: PaneId::new(1),
                client: None,
            },
            FedPaneInput {
                pane: PaneId::new(1),
                client: None,
            },
            FedPaneInput {
                pane: PaneId::new(2),
                client: None,
            },
        ]
    );

    let step = sim.submit_input(Input::ClientConnected {
        name: b"ctrl",
        tty: b"",
        kind: ClientKind::Control,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::NONE,
        peer: ClientPeer::ServerOwner,
    });
    let ctrl = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    let step = sim.submit_input(Input::ClientConnected {
        name: b"term",
        tty: b"/dev/pts/0",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let term = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    let step = sim.submit_input(Input::ClientConnected {
        name: b"cli",
        tty: b"",
        kind: ClientKind::Terminal,
        session: None,
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let cli = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };

    let before_feeds = sim.fed_pane_inputs().len();
    let ctrl_step = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"display-message", b"-I", b"-t", b"%1"],
    );
    assert_eq!(ctrl_step.replies[0].kind, ok_empty());
    let term_step = sim.run_list_as(
        Some(term),
        Caller::empty(),
        &[b"display-message", b"-I", b"-t", b"%1"],
    );
    assert_eq!(term_step.replies[0].kind, ok_empty());
    assert_eq!(sim.fed_pane_inputs().len(), before_feeds);

    let two_in_one = sim.run_text_as(
        Some(cli),
        Caller::empty(),
        b"display-message -I -t %1 ; display-message -I -t %2",
    );
    assert_eq!(two_in_one.replies.len(), 2);
    assert_eq!(two_in_one.replies[0].kind, ok_empty());
    assert_eq!(two_in_one.replies[1].kind, ok_empty());
    assert_eq!(sim.fed_pane_inputs().len(), before_feeds + 1);
    assert_eq!(
        sim.fed_pane_inputs().last().copied(),
        Some(FedPaneInput {
            pane: PaneId::new(1),
            client: Some(cli),
        })
    );

    let step = sim.submit_input(Input::ClientConnected {
        name: b"cli2",
        tty: b"",
        kind: ClientKind::Terminal,
        session: None,
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let cli2 = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    sim.hold_feed_input(true);
    let held_step = sim.run_list_as(
        Some(cli2),
        Caller::empty(),
        &[b"display-message", b"-I", b"-t", b"%1"],
    );
    assert!(held_step.replies.is_empty());
    assert_eq!(sim.held_requests().len(), 1);
    let feed_req = sim.held_requests()[0].id;
    let kill_step = sim.run_list(&[b"kill-pane", b"-t", b"%1"]);
    assert!(
        kill_step
            .replies
            .iter()
            .any(|reply| { matches!(reply.kind, ReplyKind::ExitStatus { status: 1, .. }) })
    );
    assert!(kill_step.client_actions.iter().any(|action| {
        matches!(
            action,
            ClientAction::Ended {
                client,
                reason: ClientExitReason::Exited,
                ..
            } if *client == cli2
        )
    }));
    assert_eq!(sim.cancelled_pane_inputs(), &[feed_req]);
    let late_step = sim.complete_held(feed_req, CompletionOutcome::PaneInputFinished);
    assert!(late_step.replies.is_empty());

    let step = sim.submit_input(Input::ClientConnected {
        name: b"cli3",
        tty: b"",
        kind: ClientKind::Terminal,
        session: None,
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let cli3 = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    let _ = sim.run_list_as(
        Some(cli3),
        Caller::empty(),
        &[b"display-message", b"-I", b"-t", b"%2"],
    );
    let _ = sim.submit_input(Input::ClientDisconnected { client: cli3 });
    sim.hold_feed_input(false);

    sim.fail_next_feed_input(b"stdin closed");
    assert_eq!(
        sim.run_strs(&["display-message", "-I", "-t", "%2"])
            .reply
            .kind,
        ok_empty()
    );
}

#[test]
fn capture_pane_clear_history_pipe_pane_and_resize_trim() {
    let startup = EngineStartup {
        time_zone: Some(b"UTC".to_vec()),
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(test_limits(), &startup).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "cap",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
        "-",
    ]);
    let step = sim.submit_input(Input::ClientConnected {
        name: b"term",
        tty: b"/dev/pts/0",
        kind: ClientKind::Terminal,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let term = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    let step = sim.submit_input(Input::ClientConnected {
        name: b"ctrl",
        tty: b"",
        kind: ClientKind::Control,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let ctrl = match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };

    sim.set_pane_capture(
        PaneId::new(0),
        OwnedPaneCaptureResult::Bytes(b"grid-dump\n".to_vec()),
    );
    assert_eq!(
        sim.run_strs(&["capture-pane", "-R", "-p", "-t", "%0"])
            .reply
            .kind,
        ReplyKind::OkRaw {
            data: b"grid-dump\n".to_vec(),
        }
    );
    assert_eq!(
        sim.capture_requests().last().copied(),
        Some(CapturePaneRequest {
            pane: PaneId::new(0),
            source: PaneCaptureSource::Grid,
        })
    );

    assert_eq!(
        sim.run_strs(&["capture-pane", "-P", "-C", "-p", "-t", "%0"])
            .reply
            .kind,
        ReplyKind::OkRaw {
            data: b"grid-dump\n".to_vec(),
        }
    );
    assert_eq!(
        sim.capture_requests().last().copied(),
        Some(CapturePaneRequest {
            pane: PaneId::new(0),
            source: PaneCaptureSource::Pending {
                escape: CaptureEscape::Octal,
            },
        })
    );

    let _ = sim.run_strs(&["set-option", "-g", "@start", "-5"]);
    assert_eq!(
        sim.run_strs(&[
            "capture-pane",
            "-H",
            "-P",
            "-S",
            "#{@start}",
            "-E",
            "-",
            "-e",
            "-C",
            "-J",
            "-L",
            "-F",
            "-I",
            "-b",
            "capbuf",
            "-t",
            "%0",
        ])
        .reply
        .kind,
        ok_empty()
    );
    assert_eq!(
        sim.capture_requests().last().copied(),
        Some(CapturePaneRequest {
            pane: PaneId::new(0),
            source: PaneCaptureSource::History {
                screen: CaptureScreen::Main,
                content: CaptureContent::Hyperlinks,
                start: CaptureLineBound::Line(-5),
                end: CaptureLineBound::VisibleBottom,
                sequences: CaptureSequences::Include,
                escape: CaptureEscape::Octal,
                line_numbers: CaptureLineNumbers::Include,
                line_flags: CaptureLineFlags::Include,
                line_time: CaptureLineTime::Include,
                wrapped_lines: CaptureWrappedLines::Join,
                empty_cells: CaptureEmptyCells::Omit,
                trailing_spaces: CaptureTrailingSpaces::Preserve,
            },
        })
    );
    assert_eq!(
        sim.run_strs(&["show-buffer", "-b", "capbuf"]).reply.kind,
        ReplyKind::OkRaw {
            data: b"grid-dump\n".to_vec(),
        }
    );

    let _ = sim.run_strs(&["copy-mode", "-t", "%0"]);
    assert_eq!(
        sim.run_strs(&[
            "capture-pane",
            "-M",
            "-S",
            "-",
            "-N",
            "-T",
            "-p",
            "-t",
            "%0"
        ])
        .reply
        .kind,
        ReplyKind::OkRaw {
            data: b"grid-dump\n".to_vec(),
        }
    );
    assert_eq!(
        sim.capture_requests().last().copied(),
        Some(CapturePaneRequest {
            pane: PaneId::new(0),
            source: PaneCaptureSource::History {
                screen: CaptureScreen::Mode,
                content: CaptureContent::Text,
                start: CaptureLineBound::HistoryTop,
                end: CaptureLineBound::VisibleBottom,
                sequences: CaptureSequences::Plain,
                escape: CaptureEscape::Raw,
                line_numbers: CaptureLineNumbers::Omit,
                line_flags: CaptureLineFlags::Omit,
                line_time: CaptureLineTime::Omit,
                wrapped_lines: CaptureWrappedLines::Break,
                empty_cells: CaptureEmptyCells::Omit,
                trailing_spaces: CaptureTrailingSpaces::Preserve,
            },
        })
    );

    assert_eq!(
        sim.run_strs(&["resize-pane", "-T", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    assert!(sim.trimmed_pane_histories().is_empty());

    let _ = sim.set_pane_history(
        PaneId::new(0),
        PaneHistory {
            size: 120,
            copy_offset: 0,
            copy_size: 0,
            in_copy: true,
            bytes: 8_192,
            ..PaneHistory::default()
        },
    );
    let clear_step = sim.run_list(&[b"clear-history", b"-H", b"-t", b"%0"]);
    assert_eq!(clear_step.replies[0].kind, ok_empty());
    assert_eq!(sim.engine().pane_top_mode(PaneId::new(0)), None);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "%0", "#{history_size}"])
            .reply
            .kind,
        ok_lines(&[b"0"])
    );
    assert_eq!(
        sim.cleared_pane_histories(),
        &[ClearedPaneHistory {
            pane: PaneId::new(0),
            hyperlinks: ClearHyperlinks::Clear,
        }]
    );
    assert!(clear_step.client_actions.contains(&ClientAction::Redraw {
        client: term,
        scope: RedrawScope::All,
    }));

    assert_eq!(
        sim.run_strs(&["resize-pane", "-T", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    assert_eq!(sim.trimmed_pane_histories(), &[PaneId::new(0)]);

    sim.set_pane_capture(
        PaneId::new(0),
        OwnedPaneCaptureResult::Bytes(b"ctl\0hidden\n".to_vec()),
    );
    let ctrl_cap = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"capture-pane", b"-p", b"-t", b"%0"],
    );
    assert_eq!(ctrl_cap.replies[0].kind, ok_lines(&[b"ctl"]));
    let term_cap = sim.run_list_as(
        Some(term),
        Caller::empty(),
        &[b"capture-pane", b"-p", b"-t", b"%0"],
    );
    assert_eq!(term_cap.replies[0].kind, err_msg(b"can't write to client"));

    let captures_before_alt = sim.capture_requests().len();
    assert_eq!(
        sim.run_strs(&["capture-pane", "-a", "-p", "-t", "%0"])
            .reply
            .kind,
        err_msg(b"no alternate screen")
    );
    assert_eq!(
        sim.run_strs(&["capture-pane", "-a", "-q", "-p", "-t", "%0"])
            .reply
            .kind,
        ReplyKind::OkRaw {
            data: b"\n".to_vec(),
        }
    );
    assert_eq!(
        sim.run_strs(&["capture-pane", "-a", "-q", "-b", "emptyalt", "-t", "%0"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(sim.capture_requests().len(), captures_before_alt);
    sim.push_capture_result(OwnedPaneCaptureResult::Bytes(vec![
        b'a';
        CAPTURE_BYTES_MAX + 1
    ]));
    assert!(matches!(
        sim.run_strs(&["capture-pane", "-p", "-t", "%0"]).reply.kind,
        ReplyKind::Error { message } if message.starts_with(b"captured pane too large")
    ));
    sim.fail_next_capture(b"capture boom");
    assert_eq!(
        sim.run_strs(&["capture-pane", "-p", "-t", "%0"]).reply.kind,
        err_msg(b"capture boom")
    );

    assert_eq!(
        sim.run_strs(&[
            "pipe-pane",
            "-I",
            "-O",
            "-t",
            "%0",
            "cat #{session_name} %%"
        ])
        .reply
        .kind,
        ok_empty()
    );
    assert_eq!(sim.opened_pane_pipes().len(), 1);
    let first_pipe = sim.opened_pane_pipes()[0].clone();
    assert_eq!(
        first_pipe,
        OpenedPanePipe {
            pane: PaneId::new(0),
            command: b"cat cap %".to_vec(),
            direction: PipeDirection::InputOutput,
            pid: first_pipe.pid,
        }
    );
    let expected_pipe = format!("1:{}", first_pipe.pid);
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%0",
            "#{pane_pipe}:#{pane_pipe_pid}",
        ])
        .reply
        .kind,
        ok_lines(&[expected_pipe.as_bytes()])
    );

    assert_eq!(
        sim.run_strs(&["pipe-pane", "-o", "-t", "%0", "ignored"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(sim.closed_pane_pipes(), &[PaneId::new(0)]);
    assert_eq!(sim.opened_pane_pipes().len(), 1);
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%0",
            "#{pane_pipe}:#{pane_pipe_pid}",
        ])
        .reply
        .kind,
        ok_lines(&[b"0:"])
    );

    assert_eq!(
        sim.run_strs(&["pipe-pane", "-o", "-I", "-t", "%0", "cat in"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(sim.opened_pane_pipes().len(), 2);
    assert_eq!(sim.opened_pane_pipes()[1].direction, PipeDirection::Input);

    let _ = sim.set_pane_fact(PaneId::new(0), PaneFact::CursorCharacter(Some(b"K")));
    assert_eq!(
        sim.run_strs(&["pipe-pane", "-t", "%0", "cat #{cursor_character}"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(sim.closed_pane_pipes(), &[PaneId::new(0), PaneId::new(0)]);
    assert_eq!(sim.opened_pane_pipes().len(), 3);
    assert_eq!(sim.opened_pane_pipes()[2].command, b"cat K");
    assert_eq!(sim.opened_pane_pipes()[2].direction, PipeDirection::Output);

    let _ = sim.send_pane_pipe_closed(PaneId::new(0));
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "%0", "#{pane_pipe}"])
            .reply
            .kind,
        ok_lines(&[b"0"])
    );

    sim.fail_next_pipe(b"pipe err");
    assert_eq!(
        sim.run_strs(&["pipe-pane", "-t", "%0", "cat fail"])
            .reply
            .kind,
        err_msg(b"pipe err")
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "-t", "%0", "#{pane_pipe}"])
            .reply
            .kind,
        ok_lines(&[b"0"])
    );

    let _ = sim.run_strs(&["split-window", "-d", "-t", "%0", "cat", "-"]);
    assert_eq!(
        sim.run_strs(&["pipe-pane", "-t", "%1", "cat hold"])
            .reply
            .kind,
        ok_empty()
    );
    let closed_before = sim.closed_pane_pipes().len();
    let _ = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(1),
        status: PaneExitStatus::Exited(0),
    });
    assert!(sim.engine().state().pane(PaneId::new(1)).is_none());
    assert_eq!(&sim.closed_pane_pipes()[closed_before..], &[PaneId::new(1)]);
    let _ = PaneModeKind::Copy;
}

#[test]
fn split_and_new_pane_wait_exit_and_floating_layout() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&[
        "new-session",
        "-d",
        "-s",
        "sw",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
        "-",
    ]);
    let wait_split = sim.run_list(&[
        b"split-window",
        b"-W",
        b"-P",
        b"-F",
        b"#{pane_id}",
        b"-t",
        b"sw:0.0",
        b"sh",
    ]);
    assert_eq!(wait_split.replies.len(), 1);
    assert_eq!(wait_split.replies[0].kind, ok_lines(&[b"%1"]));
    let exited = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(1),
        status: PaneExitStatus::Exited(7),
    });
    assert_eq!(
        exited.replies[0].kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 7,
        }
    );
    let wait_np = sim.run_list(&[
        b"new-pane",
        b"-W",
        b"-P",
        b"-F",
        b"#{pane_id}",
        b"-t",
        b"sw:0.0",
        b"sh",
    ]);
    assert_eq!(wait_np.replies.len(), 1);
    assert_eq!(wait_np.replies[0].kind, ok_lines(&[b"%2"]));
    let signaled = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(2),
        status: PaneExitStatus::Signaled(2),
    });
    assert_eq!(
        signaled.replies[0].kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 130,
        }
    );
    let wait_kill = sim.run_list(&[b"split-window", b"-W", b"-t", b"sw:0.0", b"sh"]);
    assert!(wait_kill.replies.is_empty());
    let killed = sim.run_list(&[b"kill-pane", b"-t", b"%3"]);
    assert_eq!(
        killed.replies[1].kind,
        ReplyKind::ExitStatus {
            lines: Vec::new(),
            status: 129,
        }
    );
    let _ = sim.run_strs(&["new-pane", "-x", "20", "-y", "6", "-t", "sw:0.0", "cat"]);
    let _ = sim.run_strs(&["new-pane", "-x", "20", "-y", "6", "-t", "sw:0.0", "cat"]);
    let layout = r#"{"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":80,"h":24,"x":0,"y":0,"i":0},{"t":"p","w":20,"h":6,"x":2,"y":1,"i":1,"z":1},{"t":"p","w":20,"h":6,"x":4,"y":2,"i":2,"z":0,"a":true}]}}"#;
    assert_eq!(
        sim.run_strs(&["select-layout", "-t", "sw:0", layout])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "sw:0",
            "#{P/z:#{pane_id}:#{pane_left}:#{pane_top}}"
        ])
        .reply
        .kind,
        ok_lines(&[b"%5:4:2%4:2:1%0:0:0"])
    );
}

#[test]
fn pipe_pane_exit_destroys_immediately_and_remain_on_exit_closes_pipe_and_hides_cursor() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "c1", "cat", "-"]);
    let _ = sim.run_strs(&["split-window", "-t", "c1:0.0", "cat", "-"]);
    let _ = sim.run_strs(&["pipe-pane", "-t", "%1", "cat >/dev/null"]);

    let exited = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(1),
        status: PaneExitStatus::Exited(0),
    });
    assert!(
        exited
            .replies
            .iter()
            .all(|r| !matches!(r.kind, ReplyKind::Error { .. }))
    );
    assert!(sim.engine().state().pane(PaneId::new(1)).is_none());
    assert_eq!(sim.closed_pane_pipes(), &[PaneId::new(1)]);

    let _ = sim.run_strs(&["set-option", "-g", "remain-on-exit", "on"]);
    let _ = sim.run_strs(&["pipe-pane", "-t", "%0", "cat >/dev/null"]);
    let _ = sim.submit_input(Input::PaneExited {
        pane: PaneId::new(0),
        status: PaneExitStatus::Exited(7),
    });
    assert!(sim.engine().state().pane(PaneId::new(0)).is_some());
    assert_eq!(sim.closed_pane_pipes(), &[PaneId::new(1), PaneId::new(0)]);
    assert_eq!(
        sim.run_strs(&[
            "display-message",
            "-p",
            "-t",
            "%0",
            "#{pane_dead}|#{pane_pipe}|#{cursor_flag}"
        ])
        .reply
        .kind,
        ok_lines(&[b"1|0|0"])
    );
}

#[test]
fn feed_pane_input_failed_continues_silently_and_pane_close_cancels_input() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut out = Output::new();
    engine.submit(
        1,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"c2", b"cat", b"-"],
        },
        &mut out,
    );
    let start_id = out.requests()[0].id;
    out.clear();
    engine.submit(
        2,
        Input::Completion {
            request: start_id,
            outcome: CompletionOutcome::Started { pid: 100 },
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        3,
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
        10,
        Input::CommandText {
            client: None,
            caller: Caller::empty(),
            text: b"split-window -I ; display-message -p AFTER",
        },
        &mut out,
    );
    let feed_id = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::FeedPaneInput { .. }))
        .unwrap()
        .id;
    out.clear();
    engine.submit(
        11,
        Input::Completion {
            request: feed_id,
            outcome: CompletionOutcome::Failed {
                reason: b"read err",
            },
        },
        &mut out,
    );
    assert_eq!(out.replies().len(), 2);
    assert_eq!(out.replies()[0].kind, ok_empty());
    assert_eq!(out.replies()[1].kind, ok_lines(&[b"AFTER"]));
    out.clear();

    engine.submit(
        20,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"split-window", b"-I"],
        },
        &mut out,
    );
    let (cancel_feed_id, pane2) = out
        .requests()
        .iter()
        .find_map(|r| match r.kind {
            RequestKind::FeedPaneInput { pane, .. } => Some((r.id, pane)),
            _ => None,
        })
        .unwrap();
    out.clear();

    let target = format!("{pane2}");
    engine.submit(
        21,
        Input::Command {
            client: Some(c0),
            caller: Caller::empty(),
            arguments: &[b"kill-pane", b"-t", target.as_bytes()],
        },
        &mut out,
    );
    assert!(out.requests().iter().any(|r| {
        r.kind
            == RequestKind::CancelPaneInput {
                request: cancel_feed_id,
            }
    }));
    assert!(out.replies().iter().any(|r| {
        r.kind
            == ReplyKind::ExitStatus {
                lines: Vec::new(),
                status: 1,
            }
    }));
    out.clear();

    engine.submit(
        22,
        Input::Completion {
            request: cancel_feed_id,
            outcome: CompletionOutcome::PaneInputFinished,
        },
        &mut out,
    );
    assert!(out.requests().is_empty());
    assert!(out.replies().is_empty());
}

#[test]
fn split_window_empty_with_command_unzooms_before_error() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "c3", "cat", "-"]);
    let _ = sim.run_strs(&["split-window", "-t", "c3:0.0", "cat", "-"]);
    let _ = sim.run_strs(&["resize-pane", "-Z", "-t", "c3:0.0"]);
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{window_zoomed_flag}"])
            .reply
            .kind,
        ok_lines(&[b"1"])
    );
    assert_eq!(
        sim.run_strs(&["split-window", "-I", "cat"]).reply.kind,
        err_msg(b"command cannot be given for empty pane")
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-p", "#{window_zoomed_flag}"])
            .reply
            .kind,
        ok_lines(&[b"0"])
    );
}

#[test]
fn capture_pane_alt_checks_before_bounds_and_control_client_keeps_newlines() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "c4", "cat", "-"]);
    let ctrl_step = sim.submit_input(Input::ClientConnected {
        name: b"ctrl-bytes",
        tty: b"/dev/pts/9",
        kind: ClientKind::Control,
        session: Some(SessionId::new(0)),
        width: 80,
        height: 24,
        features: TerminalFeatures::NONE,
        peer: ClientPeer::ServerOwner,
    });
    let ctrl = match ctrl_step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };

    let queries_before = sim.fact_queries().len();
    let captures_before = sim.capture_requests().len();
    assert_eq!(
        sim.run_strs(&["capture-pane", "-a", "-S", "#{C:x}", "-E", "#{C:y}", "-p"])
            .reply
            .kind,
        err_msg(b"no alternate screen")
    );
    assert_eq!(
        sim.run_strs(&["capture-pane", "-a", "-q", "-S", "#{C:x}", "-b", "altq"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(sim.fact_queries().len(), queries_before);
    assert_eq!(sim.capture_requests().len(), captures_before);

    sim.set_pane_capture(
        PaneId::new(0),
        OwnedPaneCaptureResult::Bytes(b"line1\nline2\n".to_vec()),
    );
    let step = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"capture-pane", b"-p", b"-t", b"%0"],
    );
    assert_eq!(step.replies[0].kind, ok_lines(&[b"line1\nline2"]));
    let display_step = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"display-message", b"-p", b"a\nb"],
    );
    assert_eq!(display_step.replies[0].kind, ok_lines(&[b"a_b"]));
}

#[test]
fn clear_and_trim_history_wait_for_completion_and_mode_reset_redraws_linked_sessions() {
    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut out = Output::new();
    engine.submit(
        1,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"s0", b"cat", b"-"],
        },
        &mut out,
    );
    let start0 = out.requests()[0].id;
    out.clear();
    engine.submit(
        2,
        Input::Completion {
            request: start0,
            outcome: CompletionOutcome::Started { pid: 10 },
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        3,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"s1", b"cat", b"-"],
        },
        &mut out,
    );
    let start1 = out.requests()[0].id;
    out.clear();
    engine.submit(
        4,
        Input::Completion {
            request: start1,
            outcome: CompletionOutcome::Started { pid: 11 },
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        5,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"link-window", b"-s", b"s0:0", b"-t", b"s1:1"],
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        6,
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
        7,
        Input::ClientConnected {
            name: b"c1",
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
    let c1 = match out.replies()[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    };
    out.clear();
    engine.submit(
        8,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"select-window", b"-t", b"s1:1"],
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        9,
        Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::History(PaneHistory {
                size: 100,
                bytes: 28_620,
                ..PaneHistory::default()
            }),
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        10,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"copy-mode", b"-t", b"%0"],
        },
        &mut out,
    );
    out.clear();

    engine.submit(
        11,
        Input::CommandText {
            client: None,
            caller: Caller::empty(),
            text: b"clear-history -t %0 ; display-message -p -t %0 '#{history_size} #{history_bytes}'",
        },
        &mut out,
    );
    let clear_id = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::ClearPaneHistory { pane, .. } if pane == PaneId::new(0)))
        .unwrap()
        .id;
    assert!(out.replies().is_empty());
    assert!(
        out.requests().iter().any(|r| {
            matches!(r.kind, RequestKind::RedrawClient { client, .. } if client == c0)
        })
    );
    assert!(
        out.requests().iter().any(|r| {
            matches!(r.kind, RequestKind::RedrawClient { client, .. } if client == c1)
        })
    );
    out.clear();

    engine.submit(
        12,
        Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::History(PaneHistory {
                size: 0,
                bytes: 1_780,
                ..PaneHistory::default()
            }),
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        13,
        Input::Completion {
            request: clear_id,
            outcome: CompletionOutcome::PaneHistoryCleared,
        },
        &mut out,
    );
    assert_eq!(out.replies().len(), 2);
    assert_eq!(out.replies()[0].kind, ok_empty());
    assert_eq!(out.replies()[1].kind, ok_lines(&[b"0 1780"]));
    out.clear();

    engine.submit(
        14,
        Input::CommandText {
            client: None,
            caller: Caller::empty(),
            text: b"resize-pane -T -t %0 ; display-message -p -t %0 '#{history_size} #{cursor_y}'",
        },
        &mut out,
    );
    let trim_id = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::TrimPaneHistory { pane } if pane == PaneId::new(0)))
        .unwrap()
        .id;
    assert!(out.replies().is_empty());
    out.clear();
    engine.submit(
        15,
        Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::History(PaneHistory {
                size: 3,
                bytes: 2_100,
                ..PaneHistory::default()
            }),
        },
        &mut out,
    );
    engine.submit(
        16,
        Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::Cursor(PaneCursor {
                y: 9,
                ..PaneCursor::default()
            }),
        },
        &mut out,
    );
    out.clear();
    engine.submit(
        17,
        Input::Completion {
            request: trim_id,
            outcome: CompletionOutcome::PaneHistoryTrimmed,
        },
        &mut out,
    );
    assert_eq!(out.replies().len(), 2);
    assert_eq!(out.replies()[0].kind, ok_empty());
    assert_eq!(out.replies()[1].kind, ok_lines(&[b"3 9"]));
}

#[test]
fn recorded_differences_for_no_client_capture_feed_and_capture_byte_limit() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "c6", "cat", "-"]);
    sim.set_pane_capture(
        PaneId::new(0),
        OwnedPaneCaptureResult::Bytes(b"ok\n".to_vec()),
    );

    let _ = sim.run_strs(&["set-hook", "-g", "window-renamed", "capture-pane -p -t %0"]);
    let cap_hook = sim.run_list(&[b"rename-window", b"-t", b"c6:0", b"w1"]);
    assert!(
        cap_hook
            .differences
            .contains(&Difference::new("server.capture-pane-p-no-client"))
    );

    for (idx, hook_cmd) in [
        "split-window -I -t c6:0.0",
        "new-pane -I -x 10 -y 5 -t c6:0.0",
        "display-message -I -t %1",
    ]
    .iter()
    .enumerate()
    {
        let _ = sim.run_strs(&["set-hook", "-g", "window-renamed", hook_cmd]);
        let feeds_before = sim.fed_pane_inputs().len();
        let name = format!("w{}", idx + 2);
        let step = sim.run_list(&[b"rename-window", b"-t", b"c6:0", name.as_bytes()]);
        assert!(
            step.differences
                .contains(&Difference::new("server.pane-input-no-client")),
            "expected server.pane-input-no-client for {hook_cmd}"
        );
        assert_eq!(sim.fed_pane_inputs().len(), feeds_before);
    }

    let _ = sim.run_strs(&["set-hook", "-gu", "window-renamed"]);
    sim.push_capture_result(OwnedPaneCaptureResult::Bytes(vec![
        b'a';
        CAPTURE_BYTES_MAX + 1
    ]));
    let over = sim.run_list(&[b"capture-pane", b"-p", b"-t", b"%0"]);
    assert!(
        over.differences
            .contains(&Difference::new("limit.panes.capture-bytes"))
    );
    assert!(matches!(
        over.replies.first().map(|r| &r.kind),
        Some(ReplyKind::Error { message }) if message.starts_with(b"captured pane too large")
    ));
}

#[test]
fn respawn_pane_and_window_keep_original_shell_without_rechecking_default_shell() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_executable(b"/bin/zsh", ExecutableCheck::Executable);
    sim.set_executable(b"/bin/bash", ExecutableCheck::Executable);
    let _ = sim.run_strs(&["set-option", "-g", "default-shell", "/bin/zsh"]);
    let _ = sim.run_strs(&["new-session", "-d", "-s", "r1"]);
    assert_eq!(sim.started_panes().last().unwrap().shell, b"/bin/zsh");

    let _ = sim.run_strs(&["set-option", "-g", "default-shell", "/bin/bash"]);
    let checks_before_pane = sim.checked_executables().len();
    assert_eq!(
        sim.run_strs(&["respawn-pane", "-k", "-t", "%0"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.started_panes().last().unwrap().shell, b"/bin/zsh");
    assert_eq!(sim.checked_executables().len(), checks_before_pane);

    let checks_before_win = sim.checked_executables().len();
    assert_eq!(
        sim.run_strs(&["respawn-window", "-k", "-t", "r1:0"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.started_panes().last().unwrap().shell, b"/bin/zsh");
    assert_eq!(sim.checked_executables().len(), checks_before_win);
}

#[test]
fn scrollbar_width_is_read_when_the_pane_is_made_and_when_the_style_is_set() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for command in [
        &[
            "new-session",
            "-ds",
            "a",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-",
        ][..],
        &["set", "-g", "@w", "2"][..],
        &["set", "-gw", "pane-scrollbars-style", "width=#{@w}"][..],
        &["set", "-gw", "pane-scrollbars", "on"][..],
        &["set", "-g", "@w", "4"][..],
    ] {
        assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
    }
    let widths = ["list-panes", "-a", "-F", "#{pane_id}:#{pane_width}"];
    assert_eq!(sim.run_strs(&widths).reply.kind, ok_lines(&[b"%0:78"]));
    assert_eq!(
        sim.run_strs(&["new-window", "-d", "cat", "-"]).reply.kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&widths).reply.kind,
        ok_lines(&[b"%0:78", b"%1:76"])
    );
    assert_eq!(
        sim.run_strs(&["set", "-gw", "pane-scrollbars-position", "left"])
            .reply
            .kind,
        ok_empty()
    );
    let rects = [
        "list-panes",
        "-a",
        "-F",
        "#{pane_id}:#{pane_left}:#{pane_width}",
    ];
    assert_eq!(
        sim.run_strs(&rects).reply.kind,
        ok_lines(&[b"%0:2:78", b"%1:4:76"])
    );
    assert_eq!(
        sim.run_strs(&["set", "-gw", "pane-scrollbars-style", "width=#{@w}"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(
        sim.run_strs(&rects).reply.kind,
        ok_lines(&[b"%0:4:76", b"%1:4:76"])
    );
}

#[test]
fn join_fits_the_window_with_the_scrollbar_of_the_pane_active_before_it() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    for command in [
        &[
            "new-session",
            "-ds",
            "a",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-",
        ][..],
        &["split-window", "-dh", "cat", "-"][..],
        &["set", "-gw", "pane-scrollbars", "on"][..],
        &["set", "-p", "-t", "%0", "pane-scrollbars-style", "width=5"][..],
        &["set", "-p", "-t", "%1", "pane-scrollbars-style", "width=1"][..],
        &["resize-window", "-x", "3"][..],
    ] {
        assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
    }
    let joined = sim.run_list(&[
        b"join-pane",
        b"-v",
        b"-s",
        b"%1",
        b"-t",
        b"%0",
        b";",
        b"display-message",
        b"-p",
        b"#{window_width} #{pane_id}",
    ]);
    let kinds: Vec<ReplyKind> = joined.replies.into_iter().map(|reply| reply.kind).collect();
    assert_eq!(kinds, [ok_empty(), ok_lines(&[b"6 %1"])]);
    let width = ["display-message", "-p", "#{window_width} #{pane_id}"];
    assert_eq!(sim.run_strs(&width).reply.kind, ok_lines(&[b"3 %1"]));
}

fn run_all(sim: &mut Sim, commands: &[&[&str]]) {
    for command in commands {
        assert_eq!(sim.run_strs(command).reply.kind, ok_empty());
    }
}

const PANE_COLUMNS: [&str; 5] = [
    "list-panes",
    "-t",
    "s0:0",
    "-F",
    "#{pane_id}:#{pane_left},#{pane_width}",
];

#[test]
fn rotate_window_takes_each_pane_its_own_scrollbar() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    run_all(
        &mut sim,
        &[
            &[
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
                "-",
            ],
            &["split-window", "-d", "-h", "-t", "%0", "cat", "-"],
            &["set-option", "-w", "-t", "s0:0", "pane-scrollbars", "on"],
            &[
                "set-option",
                "-p",
                "-t",
                "%1",
                "pane-scrollbars-style",
                "width=4",
            ],
        ],
    );
    assert_eq!(
        sim.run_strs(&PANE_COLUMNS).reply.kind,
        ok_lines(&[b"%0:0,39", b"%1:41,35"])
    );
    let rotated = sim.run_strs(&["rotate-window", "-D", "-t", "s0:0"]);
    assert_eq!(rotated.reply.kind, ok_empty());
    assert_eq!(
        rotated.differences,
        vec![Difference::new("server.rotate-window-keeps-pane-sizes")]
    );
    assert_eq!(
        sim.run_strs(&PANE_COLUMNS).reply.kind,
        ok_lines(&[b"%1:0,36", b"%0:41,38"])
    );
    let back = sim.run_strs(&["rotate-window", "-U", "-t", "s0:0"]);
    assert_eq!(
        back.differences,
        vec![Difference::new("server.rotate-window-keeps-pane-sizes")]
    );
    assert_eq!(
        sim.run_strs(&[
            "set-option",
            "-p",
            "-t",
            "%1",
            "pane-scrollbars-style",
            "width=1"
        ])
        .reply
        .kind,
        ok_empty()
    );
    let even = sim.run_strs(&["rotate-window", "-D", "-t", "s0:0"]);
    assert_eq!(even.differences, vec![]);
}

#[test]
fn scrollbars_set_in_a_zoomed_window_reach_the_hidden_panes() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    run_all(
        &mut sim,
        &[
            &[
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
                "-",
            ],
            &["split-window", "-d", "-h", "-t", "%0", "cat", "-"],
            &["resize-pane", "-Z", "-t", "%0"],
        ],
    );
    let scrollbars = sim.run_strs(&["set-option", "-w", "-t", "s0:0", "pane-scrollbars", "on"]);
    assert_eq!(scrollbars.reply.kind, ok_empty());
    assert_eq!(
        scrollbars.differences,
        vec![Difference::new("server.zoomed-option-skips-hidden-panes")]
    );
    assert_eq!(
        sim.run_strs(&PANE_COLUMNS).reply.kind,
        ok_lines(&[b"%0:0,79", b"%1:41,38"])
    );
    let status = sim.run_strs(&[
        "set-option",
        "-w",
        "-t",
        "s0:0",
        "pane-border-status",
        "top",
    ]);
    assert_eq!(
        status.differences,
        vec![Difference::new("server.zoomed-option-skips-hidden-panes")]
    );
    assert_eq!(
        sim.run_strs(&[
            "list-panes",
            "-t",
            "s0:0",
            "-F",
            "#{pane_id}:#{pane_top},#{pane_height}"
        ])
        .reply
        .kind,
        ok_lines(&[b"%0:1,23", b"%1:1,23"])
    );
    assert_eq!(
        sim.run_strs(&["resize-pane", "-Z", "-t", "%0"]).reply.kind,
        ok_empty()
    );
    let unzoomed = sim.run_strs(&["set-option", "-w", "-t", "s0:0", "pane-scrollbars", "off"]);
    assert_eq!(unzoomed.differences, vec![]);
}

#[test]
fn pane_made_with_the_zoom_flag_gives_up_its_scrollbar() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    run_all(
        &mut sim,
        &[
            &[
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
                "-",
            ],
            &["set-option", "-w", "-t", "s0:0", "pane-scrollbars", "on"],
        ],
    );
    let split = sim.run_strs(&["split-window", "-d", "-h", "-Z", "-t", "%0", "cat", "-"]);
    assert_eq!(split.reply.kind, ok_empty());
    assert_eq!(
        split.differences,
        vec![Difference::new("server.split-zoom-skips-new-pane-fit")]
    );
    assert_eq!(
        sim.run_strs(&PANE_COLUMNS).reply.kind,
        ok_lines(&[b"%0:0,79", b"%1:0,79"])
    );
    assert_eq!(
        sim.run_strs(&["set-option", "-w", "-t", "s0:0", "pane-scrollbars", "off"])
            .differences,
        vec![Difference::new("server.zoomed-option-skips-hidden-panes")]
    );
    let plain = sim.run_strs(&["split-window", "-d", "-v", "-Z", "-t", "%0", "cat", "-"]);
    assert_eq!(plain.differences, vec![]);
}

#[test]
fn pane_status_option_fits_a_floating_cell_left_by_a_failed_resize() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    run_all(
        &mut sim,
        &[
            &[
                "new-session",
                "-ds",
                "a",
                "-x",
                "80",
                "-y",
                "24",
                "cat",
                "-",
            ],
            &["split-window", "-dE", "-t", "%0"],
            &["new-pane", "-AdE", "-t", "%0"],
            &["resize-pane", "-Z", "-t", "%0"],
        ],
    );
    assert_eq!(
        sim.run_strs(&["resize-pane", "-L3", "-R", "bad", "-t", "%2"])
            .reply
            .kind,
        err_msg(b"adjustment invalid")
    );
    let place = [
        "display-message",
        "-p",
        "-t",
        "%2",
        "#{pane_left},#{pane_top},#{pane_width}x#{pane_height}",
    ];
    assert_eq!(sim.run_strs(&place).reply.kind, ok_lines(&[b"4,2,40x6"]));
    assert_eq!(
        sim.run_strs(&["set-window-option", "-t", "@0", "pane-border-status", "top"])
            .reply
            .kind,
        ok_empty()
    );
    assert_eq!(sim.run_strs(&place).reply.kind, ok_lines(&[b"1,2,43x6"]));
}

const RESIZE_LOG_HOOK: [&str; 4] = [
    "set-hook",
    "-g",
    "pane-resized",
    "set-option -gaF @log '#{hook_pane}:#{hook_old_width}>#{hook_width} '",
];

const RESIZE_LOG: [&str; 3] = ["show-options", "-gv", "@log"];

fn first_reply(sim: &mut Sim, command: &[&str]) -> ReplyKind {
    let arguments: Vec<&[u8]> = command.iter().map(|word| word.as_bytes()).collect();
    sim.run_list(&arguments).replies.remove(0).kind
}

fn zoomed_pane_beside_a_tiled_and_a_floating_pane() -> Sim {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    run_all(
        &mut sim,
        &[
            &[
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
                "-",
            ],
            &["split-window", "-d", "-h", "-t", "%0", "cat", "-"],
            &["new-pane", "-d", "-t", "%0", "cat", "-"],
            &["resize-pane", "-Z", "-t", "%0"],
        ],
    );
    sim
}

#[test]
fn swap_and_rotate_report_pane_sizes_in_the_order_the_panes_move() {
    let mut sim = zoomed_pane_beside_a_tiled_and_a_floating_pane();
    run_all(&mut sim, &[&RESIZE_LOG_HOOK]);
    let swapped = first_reply(&mut sim, &["swap-pane", "-Z", "-s", "%0", "-t", "%1"]);
    assert_eq!(swapped, ok_empty());
    assert_eq!(
        sim.run_strs(&RESIZE_LOG).reply.kind,
        ok_lines(&[b"%0:80>40 %0:40>39 %1:39>40 %1:40>80 "])
    );
    run_all(&mut sim, &[&["set-option", "-g", "@log", ""]]);
    let rotated = first_reply(&mut sim, &["rotate-window", "-Z", "-t", "s0:0"]);
    assert_eq!(rotated, ok_empty());
    assert_eq!(
        sim.run_strs(&RESIZE_LOG).reply.kind,
        ok_lines(&[b"%1:80>40 %1:40>40 %2:40>39 %0:39>40 %0:40>80 "])
    );
}

#[test]
fn split_with_the_zoom_flag_reports_the_unzoom_the_split_and_the_zoom() {
    let mut sim = zoomed_pane_beside_a_tiled_and_a_floating_pane();
    run_all(&mut sim, &[&RESIZE_LOG_HOOK]);
    let split = ["split-window", "-Z", "-d", "-h", "-t", "%0", "cat", "-"];
    assert_eq!(first_reply(&mut sim, &split), ok_empty());
    assert_eq!(
        sim.run_strs(&RESIZE_LOG).reply.kind,
        ok_lines(&[b"%0:80>40 %0:40>20 %0:20>80 "])
    );
}

#[test]
fn rejected_swap_with_the_zoom_flag_reports_its_unzoom_and_zoom() {
    let mut sim = zoomed_pane_beside_a_tiled_and_a_floating_pane();
    run_all(
        &mut sim,
        &[
            &RESIZE_LOG_HOOK,
            &[
                "set-hook",
                "-g",
                "window-unzoomed",
                "set-option -gaF @log 'U#{hook_window} '",
            ],
            &[
                "set-hook",
                "-g",
                "window-zoomed",
                "set-option -gaF @log 'Z#{hook_window} '",
            ],
        ],
    );
    assert_eq!(
        first_reply(&mut sim, &["swap-pane", "-Z", "-D", "-t", "%2"]),
        err_msg(b"cannot swap down on floating pane")
    );
    assert_eq!(
        sim.run_strs(&RESIZE_LOG).reply.kind,
        ok_lines(&[b"%0:80>40 U@0 %0:40>80 Z@0 "])
    );
}

#[test]
fn marking_a_floating_pane_brings_it_to_the_front() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    run_all(
        &mut sim,
        &[
            &[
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
                "-",
            ],
            &[
                "new-pane", "-d", "-x", "30", "-y", "10", "-t", "s0:0", "cat", "-",
            ],
            &[
                "new-pane", "-d", "-x", "20", "-y", "8", "-t", "s0:0", "cat", "-",
            ],
            &["select-pane", "-m", "-t", "%1"],
        ],
    );
    let layout = sim.run_strs(&["list-windows", "-t", "s0", "-F", "#{window_layout}"]);
    let expected = concat!(
        r#"{"V":2,"L":{"t":"v","w":80,"h":24,"x":0,"y":0,"c":["#,
        r#"{"t":"p","w":80,"h":24,"x":0,"y":0,"l":0,"i":0,"I":"%0"},"#,
        r#"{"t":"p","w":18,"h":6,"x":8,"y":4,"i":2,"z":1,"I":"%2"},"#,
        r#"{"t":"p","w":28,"h":8,"x":4,"y":2,"a":true,"i":1,"z":0,"I":"%1"}]}}"#,
    );
    assert_eq!(layout.reply.kind, ok_lines(&[expected.as_bytes()]));
}

#[test]
fn pane_resized_reports_widths_without_the_scrollbar_columns() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    run_all(
        &mut sim,
        &[
            &[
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
                "-",
            ],
            &["set-option", "-gw", "pane-scrollbars", "on"],
            &["split-window", "-d", "-h", "-t", "%0", "cat", "-"],
            &["resize-pane", "-Z", "-t", "%0"],
            &RESIZE_LOG_HOOK,
        ],
    );
    let split = ["split-window", "-Z", "-h", "-t", "%0", "cat", "-"];
    assert_eq!(first_reply(&mut sim, &split), ok_empty());
    assert_eq!(
        sim.run_strs(&RESIZE_LOG).reply.kind,
        ok_lines(&[b"%0:79>39 %0:39>19 %2:80>79 "])
    );
    run_all(&mut sim, &[&["set-option", "-g", "@log", ""]]);
    let unzoomed = first_reply(&mut sim, &["resize-pane", "-Z", "-t", "%2"]);
    assert_eq!(unzoomed, ok_empty());
    assert_eq!(
        sim.run_strs(&RESIZE_LOG).reply.kind,
        ok_lines(&[b"%2:79>18 "])
    );
}
