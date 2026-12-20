use multiplexer_engine::{
    Caller, ClientExitReason, ClientKind, ClientPeer, Difference, ExecutableCheck, Input,
    PaneModeKind, PaneStartMode, ReplyKind, TerminalFeatures,
};
use multiplexer_sim::{ClientAction, PaneViewLine, Sim};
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

fn ok_lines(lines: &[&[u8]]) -> ReplyKind {
    ReplyKind::Ok {
        lines: lines.iter().map(|line| line.to_vec()).collect(),
    }
}

fn err(msg: &[u8]) -> ReplyKind {
    ReplyKind::Error {
        message: msg.to_vec(),
    }
}

#[test]
fn options_and_hooks_scope_inheritance_and_format_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "w", "-n", "main", "cat", "-"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-option", "-g", "base-index", "1"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-option", "-g", "@quoted", "one two"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-option", "-g", "@tag", "global"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-option", "@tag", "local"]).reply.kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-g", "base-index"])
            .reply
            .kind,
        ok_lines(&[b"base-index 1"])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-g", "@quoted"]).reply.kind,
        ok_lines(&[b"@quoted \"one two\""])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@tag"]).reply.kind,
        ok_lines(&[b"global"])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-v", "@tag"]).reply.kind,
        ok_lines(&[b"local"])
    );
    assert_eq!(
        sim.run_strs(&[
            "set-option",
            "-F",
            "-g",
            "@from_#{session_name}",
            "#{window_id}"
        ])
        .reply
        .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@from_#{session_name}"])
            .reply
            .kind,
        ok_lines(&[b"@0"])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-g", "-F", "#{session_name}", "@from_w"])
            .reply
            .kind,
        ok_lines(&[b"w"])
    );
    assert_eq!(
        sim.run_strs(&["set-window-option", "-t", "w:0", "aggressive-resize", "on"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-window-options", "-t", "w:0", "aggressive-resize"])
            .reply
            .kind,
        ok_lines(&[b"aggressive-resize on"])
    );
}

#[test]
fn hooks_inheritance_unset_and_visibility_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "w", "-n", "main", "cat", "-"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&[
            "set-hook",
            "-g",
            "after-bind-key[0]",
            "display-message global-zero",
        ])
        .reply
        .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&[
            "set-hook",
            "-g",
            "after-bind-key[named]",
            "display-message global-named",
        ])
        .reply
        .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-hooks", "-g", "after-bind-key"])
            .reply
            .kind,
        ok_lines(&[
            b"after-bind-key[0] display-message global-zero",
            b"after-bind-key[named] display-message global-named",
        ])
    );
    assert_eq!(
        sim.run_strs(&["show-hooks", "-t", "w"]).reply.kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "after-bind-key[local]", "display-message local"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-hooks", "-t", "w"]).reply.kind,
        ok_lines(&[b"after-bind-key[local] display-message local"])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-A", "after-bind-key"])
            .reply
            .kind,
        ok_lines(&[b"after-bind-key[local] display-message local"])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-A", "after-bind-key[named]"])
            .reply
            .kind,
        ok_lines(&[b"after-bind-key[named] "])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-u", "after-bind-key[local]"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-A", "after-bind-key"])
            .reply
            .kind,
        ok_lines(&[b"after-bind-key"])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-u", "after-bind-key"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-A", "after-bind-key"])
            .reply
            .kind,
        ok_lines(&[
            b"after-bind-key[0]* display-message global-zero",
            b"after-bind-key[named]* display-message global-named",
        ])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-g", "@evt", "list-sessions"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-hooks", "-g", "@evt"]).reply.kind,
        ok_lines(&[b"@evt list-sessions"])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-g", "@evt"]).reply.kind,
        ok_lines(&[b"@evt list-sessions"])
    );
}

#[test]
fn recorded_option_fixes_emit_exact_differences_and_preserve_state() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"])
            .reply
            .kind,
        ok_lines(&[])
    );

    let bad_style = sim.run_strs(&["set-option", "-t", "$0", "status-left-style", "notastyle"]);
    assert_eq!(bad_style.reply.kind, err(b"invalid style: notastyle"));
    assert_eq!(
        bad_style.differences,
        vec![Difference::new("options.failed-string-local")]
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-t", "$0", "status-left-style"])
            .reply
            .kind,
        ok_lines(&[])
    );

    assert_eq!(
        sim.run_strs(&["set-option", "-p", "-t", "%0", "pane-colours", "green"])
            .reply
            .kind,
        ok_lines(&[])
    );
    let bad_array = sim.run_strs(&[
        "set-option",
        "-p",
        "-t",
        "%0",
        "pane-colours",
        "red,bogus,cyan",
    ]);
    assert_eq!(bad_array.reply.kind, err(b"bad colour: bogus"));
    assert_eq!(
        bad_array.differences,
        vec![Difference::new("options.failed-array-prefix")]
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-p", "-t", "%0", "pane-colours"])
            .reply
            .kind,
        ok_lines(&[b"pane-colours[0] green"])
    );

    let bad_key = sim.run_strs(&["set-option", "-s", "user-keys[]", "a"]);
    assert_eq!(bad_key.reply.kind, err(b"invalid option: user-keys[]"));
    assert_eq!(
        bad_key.differences,
        vec![Difference::new("options.malformed-key-uninit")]
    );

    let bad_unset = sim.run_strs(&["set-option", "-gwU", "-t", "@999", "@ping"]);
    assert_eq!(bad_unset.reply.kind, err(b"no such window: @999"));
    assert_eq!(
        bad_unset.differences,
        vec![Difference::new("options.unset-panes-exit")]
    );

    assert_eq!(
        sim.run_strs(&["set-option", "-g", "prefix", "User1000"])
            .reply
            .kind,
        ok_lines(&[])
    );
    let user1000 = sim.run_strs(&["show-options", "-g", "prefix"]);
    assert_eq!(user1000.reply.kind, ok_lines(&[b"prefix User1000"]));
    assert_eq!(
        user1000.differences,
        vec![Difference::new("options.user1000-truncated")]
    );
}

#[test]
fn canfail_and_kept_quirks_match_tmux() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "dup", "cat", "-"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["new-window", "-d", "-t", "s0", "-n", "dup", "cat", "-"])
            .reply
            .kind,
        ok_lines(&[])
    );

    assert_eq!(
        sim.run_strs(&["set-option", "-t", "s0:99", "-F", "@seen", "#{window_id}"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-t", "s0", "-v", "@seen"])
            .reply
            .kind,
        ok_lines(&[b"@0"])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-w", "-t", "s0:99", "aggressive-resize"])
            .reply
            .kind,
        err(b"no such window: s0:99")
    );

    assert_eq!(
        sim.run_strs(&["set-window-option", "-t", "s0:dup", "@hit", "first"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-window-options", "-t", "@0", "-v", "@hit"])
            .reply
            .kind,
        ok_lines(&[b"first"])
    );
    assert_eq!(
        sim.run_strs(&["show-window-options", "-t", "@1", "-v", "@hit"])
            .reply
            .kind,
        err(b"invalid option: @hit")
    );

    assert_eq!(
        sim.run_strs(&["show-options", "-g", "base-index[0]"])
            .reply
            .kind,
        ok_lines(&[b"base-index[0] 0"])
    );
}

#[test]
fn unbuilt_hook_and_shell_forms_refuse_without_mutating_state() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0", "cat", "-"])
            .reply
            .kind,
        ok_lines(&[])
    );

    assert_eq!(
        sim.run_strs(&["set-hook", "-E", "@evt"]).reply.kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-B", "@m::#{session_name}", "list-sessions"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-hooks", "-B"]).reply.kind,
        ok_lines(&[b"@m::#{session_name}"])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-R", "after-new-session"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-T", "-g", "@t", "list-sessions"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-hooks", "-gB"]).reply.kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-g", "after-set-option", "list-sessions"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-hooks", "-g", "after-set-option"])
            .reply
            .kind,
        ok_lines(&[b"after-set-option[0] list-sessions"])
    );
    assert_eq!(
        sim.run_strs(&["set-option", "-g", "default-shell", "relative"])
            .reply
            .kind,
        err(b"not a suitable shell: relative")
    );
    assert_eq!(
        sim.run_strs(&["set-option", "-g", "default-shell", "/usr/bin/zsh"])
            .reply
            .kind,
        err(b"not a suitable shell: /usr/bin/zsh")
    );
    assert_eq!(sim.checked_executables(), &[b"/usr/bin/zsh".to_vec()]);
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "default-shell"])
            .reply
            .kind,
        ok_lines(&[b"/bin/sh"])
    );
}

fn connect_terminal(sim: &mut Sim, name: &[u8], session: SessionId) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name,
        tty: name,
        kind: ClientKind::Terminal,
        session: Some(session),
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
fn option_and_hook_parity_fixes() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.advance_ms(1_700_000_000_000);
    assert_eq!(
        sim.run_strs(&[
            "new-session",
            "-d",
            "-s",
            "s0",
            "-x",
            "100",
            "-y",
            "30",
            "cat",
            "-"
        ])
        .reply
        .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-t", "s0", "-AH", "default-size"])
            .reply
            .kind,
        ok_lines(&[b"default-size 100x30"])
    );

    let client = connect_terminal(&mut sim, b"c0", SessionId::new(0));
    let set_at = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"set-option", b"-t", b"@", b"base-index", b"1"],
    );
    assert_eq!(set_at.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        set_at.differences,
        vec![Difference::new("find.active-session-unset")]
    );
    let before_view = sim.pane_view_lines().len();
    let show_at = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"show-options", b"-t", b"@", b"base-index"],
    );
    assert_eq!(show_at.replies[0].kind, ok_lines(&[]));
    assert_eq!(
        &sim.pane_view_lines()[before_view..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"base-index 1".to_vec(),
        }]
    );
    assert_eq!(
        sim.engine().pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::View)
    );
    assert_eq!(
        show_at.differences,
        vec![Difference::new("find.active-session-unset")]
    );

    assert_eq!(
        sim.run_strs(&[
            "show-options",
            "-g",
            "-F",
            "#{option_name}|#{option_value}|#{option_value_only}|#{option_is_parent}|#{option_is_array}|#{option_is_string}|#{option_is_hook}|#{option_is_user}|#{option_has_value}|#{option_array_key}|#{option_has_array_key}",
            "base-index",
        ])
        .reply
        .kind,
        ok_lines(&[b"base-index|0|0|0|0|0|0|0|1||0"])
    );
    assert_eq!(
        sim.run_strs(&[
            "show-hooks",
            "-g",
            "-F",
            "#{option_name}|#{option_is_hook}|#{hook_fire_count}|#{?hook_fire_time,set,unset}",
            "after-bind-key",
        ])
        .reply
        .kind,
        ok_lines(&[b"after-bind-key|1|0|unset"])
    );
    assert_eq!(
        sim.run_strs(&[
            "set-hook",
            "-g",
            "after-set-option",
            "set-option -g @seen yes",
        ])
        .reply
        .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&[
            "show-hooks",
            "-g",
            "-F",
            "#{option_name}|#{option_is_hook}|#{option_array_key}|#{option_has_array_key}|#{hook_fire_count}|#{?hook_fire_time,set,unset}",
            "after-set-option",
        ])
        .reply
        .kind,
        ok_lines(&[b"after-set-option|1|0|1|1|set"])
    );
    assert_eq!(
        sim.run_list(&[b"set-option", b"-g", b"base-index", b"2"])
            .replies[0]
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@seen"]).reply.kind,
        ok_lines(&[b"yes"])
    );
    assert_eq!(
        sim.run_strs(&[
            "show-hooks",
            "-g",
            "-F",
            "#{hook_fire_count}|#{?hook_fire_time,set,unset}",
            "after-set-option",
        ])
        .reply
        .kind,
        ok_lines(&[b"2|set"])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-gu", "after-set-option"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&[
            "show-hooks",
            "-g",
            "-F",
            "#{hook_fire_count}|#{?hook_fire_time,set,unset}",
            "after-set-option",
        ])
        .reply
        .kind,
        ok_lines(&[b"0|unset"])
    );

    assert_eq!(
        sim.run_strs(&["set-hook", "-g", "@rec", "set-hook -R @rec"])
            .reply
            .kind,
        ok_lines(&[])
    );
    let rec = sim.run_list(&[b"set-hook", b"-R", b"@rec"]);
    assert_eq!(rec.replies[1].kind, err(b"recursive hook: @rec"));
    assert_eq!(
        rec.differences,
        vec![Difference::new("server.set-hook-R-cycle-hangs")]
    );

    assert_eq!(
        sim.run_strs(&["set-hook", "-E"]).reply.kind,
        err(b"missing argument")
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-E", "@a", "@b"]).reply.kind,
        err(b"too many arguments")
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-E", "plain"]).reply.kind,
        err(b"event name must start with @")
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-g", "@ping", "set-option -g @pong fired"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_list(&[b"set-hook", b"-E", b"@ping"]).replies[0].kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "@pong"]).reply.kind,
        ok_lines(&[b"fired"])
    );

    assert_eq!(
        sim.run_strs(&["set-hook", "-gT", "-B", "@mon::#{@flag}", "set -g @mhit 1"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&[
            "show-hooks",
            "-gB",
            "-F",
            "#{option_name}|#{hook_monitor_target}|#{hook_monitor_format}|#{option_value}|#{hook_fire_count}",
        ])
        .reply
        .kind,
        ok_lines(&[b"@mon||#{@flag}|@mon::#{@flag}|0"])
    );
    assert_eq!(
        sim.run_strs(&["set-hook", "-gu", "-B", "@mon"]).reply.kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-hooks", "-gB"]).reply.kind,
        ok_lines(&[])
    );

    assert_eq!(
        sim.run_strs(&["set-option", "-t", "s0", "key-table", "custom"])
            .reply
            .kind,
        ok_lines(&[])
    );
    let before_kt = sim.pane_view_lines().len();
    assert_eq!(
        sim.run_list_as(
            Some(client),
            Caller::empty(),
            &[b"display-message", b"-p", b"#{client_key_table}"],
        )
        .replies[0]
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        &sim.pane_view_lines()[before_kt..],
        &[PaneViewLine {
            pane: PaneId::new(0),
            line: b"custom".to_vec(),
        }]
    );

    assert_eq!(
        sim.run_strs(&["set-window-option", "-t", "s0:0", "monitor-silence", "5"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert!(sim.engine().deadline().is_some());

    assert_eq!(
        sim.run_strs(&["display-message", "-t", "s0:0", "-p", "#{window_height}"])
            .reply
            .kind,
        ok_lines(&[b"23"])
    );
    assert_eq!(
        sim.run_strs(&["set-option", "-t", "s0", "status", "off"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["display-message", "-t", "s0:0", "-p", "#{window_height}"])
            .reply
            .kind,
        ok_lines(&[b"24"])
    );
}

#[test]
fn default_shell_host_check_set_option_spawn_fallback_and_failure() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.set_executable(b"/bin/bash", ExecutableCheck::Executable);
    assert_eq!(
        sim.run_strs(&["set-option", "-g", "default-shell", "/usr/bin/tmux"])
            .reply
            .kind,
        err(b"not a suitable shell: /usr/bin/tmux")
    );
    assert!(sim.checked_executables().is_empty());

    sim.fail_next_check_executable(b"stat failed");
    assert_eq!(
        sim.run_strs(&["set-option", "-g", "default-shell", "/bin/bash"])
            .reply
            .kind,
        err(b"stat failed")
    );

    assert_eq!(
        sim.run_strs(&["set-option", "-g", "default-shell", "/bin/bash"])
            .reply
            .kind,
        ok_lines(&[])
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-gv", "default-shell"])
            .reply
            .kind,
        ok_lines(&[b"/bin/bash"])
    );

    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "s0"]).reply.kind,
        ok_lines(&[])
    );
    assert_eq!(sim.started_panes()[0].shell, b"/bin/bash");
    assert_eq!(sim.started_panes()[0].mode, PaneStartMode::LoginShell);

    sim.set_executable(b"/bin/bash", ExecutableCheck::NotExecutable);
    assert_eq!(
        sim.run_strs(&["split-window", "-t", "s0:0"]).reply.kind,
        ok_lines(&[])
    );
    let split = sim.started_panes().last().unwrap();
    assert_eq!(split.shell, b"/bin/sh");
    assert_eq!(split.mode, PaneStartMode::LoginShell);

    assert_eq!(
        sim.run_strs(&["respawn-pane", "-k", "-t", "%1"]).reply.kind,
        ok_lines(&[])
    );
    assert_eq!(sim.started_panes().last().unwrap().shell, b"/bin/sh");

    let client = connect_terminal(&mut sim, b"c0", SessionId::new(0));
    let before_actions = sim.client_actions().len();
    let _ = sim.run_list_as(
        Some(client),
        Caller::empty(),
        &[b"detach-client", b"-E", b"id"],
    );
    assert_eq!(
        &sim.client_actions()[before_actions..],
        &[
            ClientAction::Exec {
                client,
                command: b"id".to_vec(),
                shell: b"/bin/sh".to_vec(),
            },
            ClientAction::Detached {
                client,
                reason: ClientExitReason::Detached,
                session: Some(b"s0".to_vec()),
            },
        ]
    );

    let client2 = connect_terminal(&mut sim, b"c1", SessionId::new(0));
    let _ = sim.run_list_as(Some(client2), Caller::empty(), &[b"display-popup"]);
    assert_eq!(sim.opened_popups().last().unwrap().shell, b"/bin/sh");
}

#[test]
fn set_option_default_shell_relative_leaves_session_inheritance_intact() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let _ = sim.run_strs(&["new-session", "-d", "-s", "s0", "cat"]);
    assert_eq!(
        sim.run_strs(&["show-options", "-t", "s0", "default-shell"])
            .reply
            .kind,
        ok_lines(&[])
    );

    let failed = sim.run_strs(&["set-option", "-t", "s0", "default-shell", "relative"]);
    assert_eq!(
        failed.reply.kind,
        ReplyKind::Error {
            message: b"not a suitable shell: relative".to_vec(),
        }
    );
    assert!(
        failed
            .differences
            .contains(&Difference::new("options.failed-string-local"))
    );
    assert_eq!(
        sim.run_strs(&["show-options", "-t", "s0", "default-shell"])
            .reply
            .kind,
        ok_lines(&[])
    );
}
