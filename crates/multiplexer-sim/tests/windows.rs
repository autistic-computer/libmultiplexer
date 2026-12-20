use multiplexer_engine::{
    Caller, ClientBytesKind, ClientExitReason, ClientKind, ClientPeer, Difference, Input,
    PaneStartMode, ReplyKind, TerminalFeatures,
};
use multiplexer_sim::{ClientAction, Sim};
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

fn ok_lines(sim: &mut Sim, args: &[&str]) -> Vec<Vec<u8>> {
    let outcome = sim.run_strs(args);
    assert_eq!(outcome.differences, Vec::new());
    match outcome.reply.kind {
        ReplyKind::Ok { lines } => lines,
        other => panic!("expected ok for {args:?}, got {other:?}"),
    }
}

fn assert_ok_empty(sim: &mut Sim, args: &[&str]) {
    assert_eq!(ok_lines(sim, args), Vec::<Vec<u8>>::new());
}

fn assert_err(sim: &mut Sim, args: &[&str], expected: &[u8]) {
    let outcome = sim.run_strs(args);
    assert_eq!(outcome.differences, Vec::new());
    assert_eq!(
        outcome.reply.kind,
        ReplyKind::Error {
            message: expected.to_vec(),
        }
    );
}

fn connect_control_client(sim: &mut Sim, name: &[u8]) -> ClientId {
    let step = sim.submit_input(Input::ClientConnected {
        name,
        tty: b"",
        kind: ClientKind::Control,
        session: None,
        width: 100,
        height: 30,
        features: TerminalFeatures::NONE,
        peer: ClientPeer::ServerOwner,
    });
    assert_eq!(step.replies.len(), 1);
    match step.replies[0].kind {
        ReplyKind::ClientConnected { client } => client,
        ref other => panic!("expected ClientConnected, got {other:?}"),
    }
}

#[test]
fn windows_host_keeps_drives_and_shares_out_of_the_current_directory() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    sim.engine_mut().set_windows_paths(true);
    sim.set_executable(
        br"D:\bin\shell.exe",
        multiplexer_engine::ExecutableCheck::Executable,
    );
    assert_ok_empty(
        &mut sim,
        &["set", "-g", "default-shell", r"D:\bin\shell.exe"],
    );
    assert_ok_empty(
        &mut sim,
        &["new-session", "-d", "-c", r"C:\with space\work"],
    );
    assert_ok_empty(&mut sim, &["split-window", "-c", r"\\server\share\dir"]);
    assert_ok_empty(&mut sim, &["new-window", "-c", "D:/tmp"]);
    assert_ok_empty(&mut sim, &["new-window", "-c", "sub"]);
    assert_eq!(sim.started_panes()[0].shell, br"D:\bin\shell.exe");
    let directories = sim
        .started_panes()
        .iter()
        .map(|p| p.directory.as_deref().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        directories,
        [
            br"C:\with space\work".as_slice(),
            br"\\server\share\dir",
            b"D:/tmp",
            br"C:\with space\work/sub"
        ]
    );
    sim.set_file(b"E:/src/config".to_vec(), b"set-buffer abc\n".to_vec());
    sim.run_list(&[b"source-file", b"E:/src/config"]);
    assert_ok_empty(&mut sim, &["save-buffer", r"F:\out"]);
    assert_eq!(sim.file(br"F:\out"), Some(b"abc".as_slice()));
}

#[test]
fn kill_zoomed_window_notifies_unzoom_before_close() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(&mut sim, &["new-session", "-ds", "s0", "cat", "-"]);
    assert_ok_empty(&mut sim, &["new-window", "-dt", "s0:1", "cat", "-"]);
    assert_ok_empty(&mut sim, &["split-window", "-hdt", "%0", "cat", "-"]);
    let observer = connect_control_client(&mut sim, b"observer");
    let attached = sim.run_list_as(
        Some(observer),
        Caller::empty(),
        &[b"attach-session", b"-t", b"s0"],
    );
    assert_eq!(attached.replies[0].kind, ReplyKind::Ok { lines: vec![] });
    assert_ok_empty(&mut sim, &["resize-pane", "-Zt", "%0"]);

    let killed = sim.run_list(&[b"kill-window", b"-t", b"s0:0"]);
    assert_eq!(killed.replies[0].kind, ReplyKind::Ok { lines: vec![] });
    let notes: Vec<&[u8]> = killed
        .client_bytes
        .iter()
        .filter(|m| m.client == observer && m.kind == ClientBytesKind::Control)
        .map(|m| m.data.as_slice())
        .filter(|line| line.starts_with(b"%layout-change @0 ") || *line == b"%window-close @0")
        .collect();
    let [layout, close] = notes.as_slice() else {
        panic!("expected layout change and window close, got {notes:?}");
    };
    assert!(layout.starts_with(b"%layout-change @0 "), "{notes:?}");
    assert_eq!(*close, b"%window-close @0");
}

#[test]
fn window_lifecycle_navigation_and_renaming() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "new-session",
                "-d",
                "-s",
                "s0",
                "-n",
                "w0",
                "-x",
                "100",
                "-y",
                "30",
                "-e",
                "FOO=bar",
                "-c",
                "/work",
                "-P",
                "-F",
                "#{session_id}:#{session_name}:#{window_index}:#{window_name}:#{pane_width}x#{pane_height}",
                "cat",
                "-",
            ],
        ),
        vec![b"$0:s0:0:w0:100x30".to_vec()]
    );
    assert_eq!(sim.started_panes().len(), 1);
    assert_eq!(sim.started_panes()[0].pane, PaneId::new(0));
    assert_eq!(sim.started_panes()[0].width, 100);
    assert_eq!(sim.started_panes()[0].height, 30);
    assert_eq!(sim.started_panes()[0].directory, Some(b"/work".to_vec()));
    assert_eq!(
        sim.started_panes()[0].arguments,
        vec![b"cat".to_vec(), b"-".to_vec()]
    );
    assert!(
        sim.started_panes()[0]
            .environment
            .contains(&(b"FOO".to_vec(), b"bar".to_vec()))
    );

    assert_eq!(
        ok_lines(&mut sim, &["new-session", "-d", "-P", "cat", "-"]),
        vec![b"1:".to_vec()]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["new-session", "-d", "-A", "-s", "freshA", "-P", "cat", "-"],
        ),
        vec![b"freshA:".to_vec()]
    );
    assert_err(
        &mut sim,
        &["new-session", "-d", "-s", "s0"],
        b"duplicate session: s0",
    );
    assert_err(
        &mut sim,
        &["new-session", "-d", "-s", "bad\x01s"],
        b"invalid session name: bad\x01s",
    );

    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "new-window",
                "-d",
                "-t",
                "s0:2",
                "-n",
                "w2",
                "-P",
                "-F",
                "#{session_name}:#{window_index}:#{window_name}:#{pane_id}",
                "cat",
                "-",
            ],
        ),
        vec![b"s0:2:w2:%3".to_vec()]
    );
    assert_err(
        &mut sim,
        &["new-window", "-d", "-t", "s0:2", "cat", "-"],
        b"create window failed: index 2 in use",
    );
    let started_before_empty = sim.started_panes().len();
    assert_ok_empty(
        &mut sim,
        &["new-window", "-dE", "-t", "s0:4", "-n", "emptyE"],
    );
    assert_ok_empty(
        &mut sim,
        &["new-window", "-d", "-t", "s0:5", "-n", "emptyArg", ""],
    );
    assert_eq!(sim.started_panes().len(), started_before_empty);
    assert_err(
        &mut sim,
        &["new-window", "-dE", "-t", "s0:6", "cat", "-"],
        b"command cannot be given for empty pane",
    );
    assert_ok_empty(
        &mut sim,
        &[
            "new-window",
            "-d",
            "-k",
            "-t",
            "s0:2",
            "-n",
            "rep2",
            "cat",
            "-",
        ],
    );
    assert_eq!(sim.closed_panes(), &[PaneId::new(3)]);

    assert_ok_empty(
        &mut sim,
        &[
            "new-window",
            "-d",
            "-a",
            "-t",
            "s0:0",
            "-n",
            "after0",
            "cat",
            "-",
        ],
    );
    assert_ok_empty(
        &mut sim,
        &[
            "new-window",
            "-d",
            "-b",
            "-t",
            "s0:0",
            "-n",
            "before0",
            "cat",
            "-",
        ],
    );
    assert_ok_empty(
        &mut sim,
        &[
            "new-window",
            "-d",
            "-S",
            "-b",
            "-t",
            "s0",
            "-n",
            "freshSb",
            "cat",
            "-",
        ],
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-t",
                "s0",
                "-F",
                "#{window_index}:#{window_name}"
            ],
        ),
        vec![
            b"0:before0".to_vec(),
            b"1:w0".to_vec(),
            b"2:after0".to_vec(),
            b"3:rep2".to_vec(),
            b"4:emptyE".to_vec(),
            b"5:emptyArg".to_vec(),
            b"6:freshSb".to_vec(),
        ]
    );

    assert_ok_empty(&mut sim, &["new-window", "-S", "-t", "s0", "-n", "rep2"]);
    assert_eq!(
        sim.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .current_window_index,
        3
    );
    assert_ok_empty(&mut sim, &["select-window", "-T", "-t", "s0:3"]);
    assert_eq!(
        sim.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .current_window_index,
        1
    );
    assert_ok_empty(&mut sim, &["next-window", "-t", "s0"]);
    assert_eq!(
        sim.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .current_window_index,
        2
    );
    assert_ok_empty(&mut sim, &["previous-window", "-t", "s0"]);
    assert_eq!(
        sim.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .current_window_index,
        1
    );
    assert_ok_empty(&mut sim, &["last-window", "-t", "s0"]);
    assert_eq!(
        sim.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .current_window_index,
        2
    );
    assert_err(
        &mut sim,
        &["next-window", "-a", "-t", "s0"],
        b"no next window",
    );
    assert_err(
        &mut sim,
        &["previous-window", "-a", "-t", "s0"],
        b"no previous window",
    );

    assert_ok_empty(
        &mut sim,
        &["rename-window", "-t", "s0:0", "win-#{window_index}"],
    );
    assert_ok_empty(&mut sim, &["rename-session", "-t", "s0", "s0"]);
    assert_err(
        &mut sim,
        &["rename-session", "-t", "s0", "freshA"],
        b"duplicate session: freshA",
    );
    assert_ok_empty(&mut sim, &["rename-session", "-t", "s0", "main"]);

    assert_err(
        &mut sim,
        &["unlink-window", "-t", "main:0"],
        b"window only linked to one session",
    );
    assert_ok_empty(
        &mut sim,
        &["link-window", "-d", "-s", "main:0", "-t", "freshA:4"],
    );
    assert_ok_empty(&mut sim, &["unlink-window", "-t", "freshA:4"]);
    assert_ok_empty(&mut sim, &["unlink-window", "-k", "-t", "main:6"]);

    assert_ok_empty(&mut sim, &["select-window", "-t", "main:0"]);
    assert_ok_empty(
        &mut sim,
        &["swap-window", "-d", "-s", "main:2", "-t", "main:4"],
    );
    assert_eq!(
        sim.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .current_window_index,
        4
    );

    assert_ok_empty(
        &mut sim,
        &["move-window", "-d", "-s", "main:5", "-t", "main:9"],
    );
    assert_ok_empty(&mut sim, &["move-window", "-r", "-t", "main"]);
    let quiet_list = sim.run_text(b"move-window -r -t nosuch ; display-message -p AFTER");
    assert_eq!(quiet_list.replies.len(), 1);
    assert_eq!(
        quiet_list.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    assert_err(
        &mut sim,
        &["kill-window", "-f", "1", "-t", "main:0"],
        b"-f only valid with -a",
    );
    assert_ok_empty(&mut sim, &["kill-window", "-a", "-f", "0", "-t", "main:0"]);
    assert_eq!(
        sim.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .window_count,
        6
    );
    assert_ok_empty(&mut sim, &["kill-window", "-a", "-f", "1", "-t", "main:0"]);
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-t",
                "main",
                "-F",
                "#{window_index}:#{window_name}"
            ],
        ),
        vec![b"0:win-0".to_vec()]
    );

    assert_err(
        &mut sim,
        &["kill-session", "-f", "1", "-t", "main"],
        b"-f only valid with -a",
    );
    assert_err(
        &mut sim,
        &["kill-session", "-a", "-C", "-f", "1", "-t", "main"],
        b"-f only valid with -a",
    );
    assert_ok_empty(&mut sim, &["kill-session", "-C", "-t", "main"]);
    assert_ok_empty(&mut sim, &["kill-session", "-a", "-f", "0", "-t", "main"]);
    assert_eq!(
        ok_lines(&mut sim, &["list-sessions", "-F", "#{session_name}"]),
        vec![b"1".to_vec(), b"freshA".to_vec(), b"main".to_vec()]
    );
    assert_ok_empty(&mut sim, &["kill-session", "-a", "-f", "1", "-t", "main"]);
    assert_eq!(
        ok_lines(&mut sim, &["list-sessions", "-F", "#{session_name}"]),
        vec![b"main".to_vec()]
    );
}

#[test]
fn session_groups_and_control_client_lifecycle() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    assert_ok_empty(
        &mut sim,
        &["new-session", "-d", "-s", "a", "-n", "A0", "cat", "-"],
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "new-session",
                "-d",
                "-t",
                "a",
                "-P",
                "-F",
                "#{session_id}:#{session_name}"
            ],
        ),
        vec![b"$1:a-1".to_vec()]
    );
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "b", "-t", "a"]);
    assert_eq!(sim.closed_panes(), &[PaneId::new(1), PaneId::new(2)]);

    assert_ok_empty(&mut sim, &["new-window", "-dE", "-t", "a:2", "-n", "A2"]);
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-a",
                "-F",
                "#{session_name}:#{window_index}:#{window_id}"
            ],
        ),
        vec![
            b"a:0:@0".to_vec(),
            b"a:2:@3".to_vec(),
            b"a-1:0:@0".to_vec(),
            b"a-1:2:@3".to_vec(),
            b"b:0:@0".to_vec(),
            b"b:2:@3".to_vec(),
        ]
    );
    assert_err(
        &mut sim,
        &["link-window", "-s", "a:2", "-t", "b:4"],
        b"sessions are grouped",
    );
    assert_err(
        &mut sim,
        &["swap-window", "-s", "a:0", "-t", "b:2"],
        b"can't move window, sessions are grouped",
    );
    assert_err(
        &mut sim,
        &["unlink-window", "-t", "b:2"],
        b"window only linked to one session",
    );
    assert_ok_empty(&mut sim, &["unlink-window", "-k", "-t", "b:2"]);
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-a",
                "-F",
                "#{session_name}:#{window_index}:#{window_id}"
            ],
        ),
        vec![b"a:0:@0".to_vec(), b"a-1:0:@0".to_vec(), b"b:0:@0".to_vec()]
    );

    let c1 = connect_control_client(&mut sim, b"ctrl-1");
    let c2 = connect_control_client(&mut sim, b"ctrl-2");

    let step_c1 = sim.run_list_as(
        Some(c1),
        Caller::empty(),
        &[
            b"new-session",
            b"-s",
            b"c_sess",
            b"-f",
            b"no-detach-on-destroy",
            b"cat",
            b"-",
        ],
    );
    assert_eq!(step_c1.replies.len(), 1);
    assert_eq!(step_c1.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.engine().state().client(c1).unwrap().session,
        Some(SessionId::new(3))
    );

    let step_c2 = sim.run_list_as(
        Some(c2),
        Caller::empty(),
        &[b"new-session", b"-A", b"-s", b"c_sess"],
    );
    assert_eq!(step_c2.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        sim.engine().state().client(c2).unwrap().session,
        Some(SessionId::new(3))
    );

    let step_detach = sim.run_list_as(
        Some(c1),
        Caller::empty(),
        &[
            b"new-session",
            b"-A",
            b"-D",
            b"-s",
            b"c_sess",
            b"-c",
            b"/newcwd",
        ],
    );
    assert_eq!(
        step_detach.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        step_detach.client_actions,
        vec![ClientAction::Detached {
            client: c2,
            reason: ClientExitReason::Detached,
            session: Some(b"c_sess".to_vec()),
        }]
    );
    assert_eq!(
        sim.engine().state().session_cwd(SessionId::new(3)),
        Some(b"/newcwd".as_slice())
    );

    let c3 = connect_control_client(&mut sim, b"ctrl-3");
    let step_attach_c3 = sim.run_list_as(
        Some(c3),
        Caller::empty(),
        &[b"new-session", b"-A", b"-s", b"c_sess"],
    );
    assert_eq!(
        step_attach_c3.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let kill_c_sess = sim.run_list(&[b"kill-session", b"-t", b"c_sess"]);
    assert_eq!(
        kill_c_sess.replies[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        kill_c_sess.client_actions,
        vec![ClientAction::Ended {
            client: c3,
            reason: ClientExitReason::Exited,
            message: Some(b"exited".to_vec()),
        }]
    );
    assert!(sim.engine().state().client(c1).unwrap().session.is_some());
    assert!(sim.engine().state().client(c3).is_none());

    assert_ok_empty(&mut sim, &["kill-session", "-g", "-t", "a"]);
    assert_eq!(
        ok_lines(&mut sim, &["list-sessions", "-F", "#{session_name}"]),
        Vec::<Vec<u8>>::new()
    );
}

#[test]
fn fix_move_window_r_double_link_and_curw_in_lastw() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(
        &mut sim,
        &["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"],
    );
    assert_ok_empty(
        &mut sim,
        &["new-window", "-d", "-t", "$0:1", "-n", "w1", "cat", "-"],
    );
    assert_ok_empty(&mut sim, &["link-window", "-d", "-s", "$0:0", "-t", "$0:2"]);
    assert_ok_empty(&mut sim, &["select-window", "-t", "$0:2"]);
    assert_ok_empty(&mut sim, &["select-window", "-t", "$0:1"]);

    let renumber = sim.run_strs(&["move-window", "-r", "-t", "$0"]);
    assert_eq!(renumber.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        renumber.differences,
        vec![Difference::new("server.move-window-r-double-link-hang")]
    );
    let mut last_links = Vec::new();
    sim.engine()
        .state()
        .collect_session_last_links(SessionId::new(0), &mut last_links);
    assert_eq!(last_links, vec![2, 0]);
    assert_eq!(
        sim.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .current_window_index,
        1
    );

    let mut sim2 = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(
        &mut sim2,
        &["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"],
    );
    assert_ok_empty(
        &mut sim2,
        &["link-window", "-d", "-s", "$0:0", "-t", "$0:2"],
    );
    assert_ok_empty(&mut sim2, &["select-window", "-t", "$0:2"]);
    assert_ok_empty(&mut sim2, &["select-window", "-t", "$0:0"]);

    let renumber2 = sim2.run_strs(&["move-window", "-r", "-t", "$0"]);
    assert_eq!(renumber2.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        renumber2.differences,
        vec![Difference::new("server.move-window-r-curw-in-lastw")]
    );
    assert_ok_empty(&mut sim2, &["last-window", "-t", "$0"]);
    assert_eq!(
        sim2.engine()
            .state()
            .session(SessionId::new(0))
            .unwrap()
            .current_window_index,
        1
    );
}

#[test]
fn fix_group_current_replacement_failed_spawn() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(
        &mut sim,
        &["new-session", "-d", "-s", "a", "-n", "base", "cat", "-"],
    );
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "b", "-t", "a"]);

    sim.fail_next_start(b"fork failed: Resource temporarily unavailable");
    let failed = sim.run_strs(&[
        "new-window",
        "-k",
        "-t",
        "a:0",
        "-n",
        "replacement",
        "cat",
        "-",
    ]);
    assert_eq!(
        failed.reply.kind,
        ReplyKind::Error {
            message: b"create window failed: fork failed: Resource temporarily unavailable"
                .to_vec(),
        }
    );
    assert_eq!(
        failed.differences,
        vec![Difference::new(
            "server.group-current-replacement-failed-spawn"
        )]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-a",
                "-F",
                "#{session_name}:#{window_index}:#{window_id}"
            ],
        ),
        vec![b"a:0:@0".to_vec(), b"b:0:@0".to_vec()]
    );
}

#[test]
fn fix_group_new_session_t_collision_desync() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "a", "-t", "g"]);
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "g", "-n", "G0"]);

    let join = sim.run_strs(&["new-session", "-d", "-s", "b", "-t", "g"]);
    assert_eq!(join.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        join.differences,
        vec![Difference::new(
            "server.group-new-session-t-collision-desync"
        )]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-a",
                "-F",
                "#{session_name}:#{window_index}:#{window_id}"
            ],
        ),
        vec![b"a:0:@0".to_vec(), b"b:0:@0".to_vec(), b"g:0:@0".to_vec()]
    );
    assert_eq!(sim.closed_panes(), &[PaneId::new(1), PaneId::new(2)]);
}

#[test]
fn fix_group_move_window_r_desync() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "a", "-n", "A0"]);
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "b", "-t", "a"]);
    assert_ok_empty(&mut sim, &["new-window", "-dE", "-t", "a:2", "-n", "A2"]);
    assert_ok_empty(&mut sim, &["new-window", "-dE", "-t", "a:5", "-n", "A5"]);

    let renumber = sim.run_strs(&["move-window", "-r", "-t", "b"]);
    assert_eq!(renumber.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        renumber.differences,
        vec![Difference::new("server.group-move-window-r-desync")]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-a",
                "-F",
                "#{session_name}:#{window_index}:#{window_id}"
            ],
        ),
        vec![
            b"a:0:@0".to_vec(),
            b"a:1:@2".to_vec(),
            b"a:2:@3".to_vec(),
            b"b:0:@0".to_vec(),
            b"b:1:@2".to_vec(),
            b"b:2:@3".to_vec(),
        ]
    );
}

#[test]
fn fix_group_move_window_b_same_group_desync() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "a", "-n", "A0"]);
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "b", "-t", "a"]);
    assert_ok_empty(&mut sim, &["new-window", "-dE", "-t", "a:2", "-n", "A2"]);
    assert_ok_empty(&mut sim, &["new-window", "-dE", "-t", "a:5", "-n", "A5"]);

    let moved = sim.run_strs(&["move-window", "-b", "-s", "a:2", "-t", "b:2"]);
    assert_eq!(
        moved.reply.kind,
        ReplyKind::Error {
            message: b"sessions are grouped".to_vec(),
        }
    );
    assert_eq!(
        moved.differences,
        vec![Difference::new(
            "server.group-move-window-b-same-group-desync"
        )]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-a",
                "-F",
                "#{session_name}:#{window_index}:#{window_id}"
            ],
        ),
        vec![
            b"a:0:@0".to_vec(),
            b"a:2:@2".to_vec(),
            b"a:5:@3".to_vec(),
            b"b:0:@0".to_vec(),
            b"b:2:@2".to_vec(),
            b"b:5:@3".to_vec(),
        ]
    );
}

#[test]
fn window_detached_attach_shell_mode_cwd_env_limits_and_failed_spawn() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    let home_caller = Caller {
        directory: None,
        home: Some(b"/home/u"),
        environment: &[],
    };
    let step = sim.run_list_as(
        None,
        home_caller,
        &[
            b"new-session",
            b"-s",
            b"d0",
            b"-c",
            b"sub",
            b"-e",
            b"TERM=vt100",
            b"echo hi",
        ],
    );
    assert_eq!(step.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    let first = &sim.started_panes()[0];
    assert_eq!(first.mode, PaneStartMode::ShellCommand);
    assert_eq!(first.shell, b"/bin/sh");
    assert_eq!(first.directory.as_deref(), Some(b"/home/u/sub".as_slice()));
    assert!(
        first
            .environment
            .contains(&(b"TERM".to_vec(), b"tmux-256color".to_vec()))
    );

    let cli_attach = sim.run_strs(&["new-session", "-A", "-s", "d0", "-c", "/updated"]);
    assert_eq!(
        cli_attach.reply.kind,
        ReplyKind::Error {
            message: b"open terminal failed: not a terminal".to_vec(),
        }
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "d0", "#{session_path}"]
        ),
        vec![b"/updated".to_vec()]
    );

    let connect_term = |sim: &mut Sim, name: &[u8]| -> ClientId {
        let conn = sim.submit_input(Input::ClientConnected {
            kind: ClientKind::Terminal,
            name,
            tty: b"",
            session: None,
            width: 80,
            height: 24,
            features: TerminalFeatures::NONE,
            peer: ClientPeer::ServerOwner,
        });
        match conn.replies[0].kind {
            ReplyKind::ClientConnected { client } => client,
            ref other => panic!("expected ClientConnected, got {other:?}"),
        }
    };
    let t1 = connect_term(&mut sim, b"term1");
    let t2 = connect_term(&mut sim, b"term2");
    let attach1 = sim.run_list_as(
        Some(t1),
        Caller::empty(),
        &[b"attach-session", b"-t", b"d0"],
    );
    assert_eq!(attach1.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    let ax = sim.run_list_as(
        Some(t2),
        Caller::empty(),
        &[b"new-session", b"-AX", b"-s", b"d0"],
    );
    assert_eq!(ax.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        ax.client_actions,
        vec![ClientAction::Detached {
            client: t1,
            reason: ClientExitReason::DetachedHup,
            session: Some(b"d0".to_vec()),
        }]
    );

    let nw = sim.run_list_as(
        Some(t2),
        Caller {
            directory: Some(b"/other"),
            home: Some(b"/home/u"),
            environment: &[],
        },
        &[
            b"new-window",
            b"-d",
            b"-t",
            b"d0:1",
            b"-c",
            b"rel",
            b"cat",
            b"-",
        ],
    );
    assert_eq!(nw.replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    let second = sim.started_panes().last().unwrap();
    assert_eq!(second.mode, PaneStartMode::Direct);
    assert_eq!(
        second.directory.as_deref(),
        Some(b"/updated/rel".as_slice())
    );

    let long_name = vec![b'x'; multiplexer_state::NAME_BYTES_MAX + 1];
    let rename = sim.run_list(&[b"rename-session", b"-t", b"d0", &long_name]);
    assert!(matches!(rename.replies[0].kind, ReplyKind::Error { .. }));
    assert_eq!(
        rename.differences,
        vec![Difference::new("limit.state.name-bytes")]
    );

    sim.fail_next_start(b"boom");
    let failed_k = sim.run_strs(&["new-window", "-k", "-t", "d0:0", "-n", "rep", "cat", "-"]);
    assert_eq!(
        failed_k.reply.kind,
        ReplyKind::Error {
            message: b"create window failed: boom".to_vec(),
        }
    );
    assert_eq!(
        failed_k.differences,
        vec![Difference::new("server.new-window-failed-spawn-untouched")]
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-t",
                "d0",
                "-F",
                "#{window_index}:#{window_id}"
            ]
        ),
        vec![b"0:@0".to_vec(), b"1:@1".to_vec()]
    );
}

#[test]
fn group_sync_mark_rb_root_link_dk_and_alert_navigation() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(
        &mut sim,
        &["new-session", "-d", "-s", "s0", "-n", "w0", "cat"],
    );
    assert_ok_empty(&mut sim, &["new-session", "-d", "-t", "s0", "-s", "s1"]);
    assert_ok_empty(&mut sim, &["select-pane", "-m", "-t", "s0:0.0"]);
    let synced = sim.run_strs(&["new-window", "-d", "-t", "s1:1", "-n", "w1", "cat"]);
    assert_eq!(
        synced.differences,
        vec![Difference::new("server.group-sync-breaks-mark")]
    );
    assert_eq!(
        ok_lines(&mut sim, &["display-message", "-p", "#{pane_marked_set}"]),
        vec![b"1".to_vec()]
    );

    let _ = sim.submit_input(Input::PaneBell {
        pane: PaneId::new(2),
        last_output_ms: 0,
    });
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "s0:1", "#{window_bell_flag}"]
        ),
        vec![b"1".to_vec()]
    );
    assert_ok_empty(&mut sim, &["next-window", "-a", "-t", "s0"]);
    assert_eq!(
        ok_lines(
            &mut sim,
            &["display-message", "-p", "-t", "s0", "#{window_index}"]
        ),
        vec![b"1".to_vec()]
    );

    let ctrl = connect_control_client(&mut sim, b"c0");
    let _ = sim.run_list_as(
        Some(ctrl),
        Caller::empty(),
        &[b"attach-session", b"-t", b"s0"],
    );
    assert_ok_empty(
        &mut sim,
        &["new-window", "-d", "-t", "s0:2", "-n", "w2", "cat"],
    );
    let relink = sim.run_list(&[b"link-window", b"-dk", b"-s", b"s0:2", b"-t", b"s0:1"]);
    let notes: Vec<Vec<u8>> = relink
        .client_bytes
        .iter()
        .filter(|m| m.client == ctrl && m.kind == ClientBytesKind::Control)
        .map(|m| m.data.clone())
        .collect();
    assert!(notes.contains(&b"%session-window-changed $0 @3".to_vec()));

    let _ = sim.run_strs(&["new-session", "-d", "-s", "killme", "cat"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "killme:1", "cat"]);
    let _ = sim.run_strs(&["new-window", "-d", "-t", "killme:2", "cat"]);
    let ks = sim.run_list(&[b"kill-session", b"-t", b"killme"]);
    assert_eq!(
        ks.differences,
        vec![Difference::new("server.session-destroy-rb-root-order")]
    );
    let close_notes: Vec<Vec<u8>> = ks
        .client_bytes
        .iter()
        .filter(|m| m.client == ctrl && m.kind == ClientBytesKind::Control)
        .filter(|m| m.data.starts_with(b"%unlinked-window-close "))
        .map(|m| m.data.clone())
        .collect();
    assert_eq!(
        close_notes,
        vec![
            b"%unlinked-window-close @4".to_vec(),
            b"%unlinked-window-close @5".to_vec(),
            b"%unlinked-window-close @6".to_vec(),
        ]
    );
}

#[test]
fn join_pane_that_empties_a_grouped_window_renumbers_every_member() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "s1", "cat", "-"]);
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "s2", "-t", "s1"]);
    assert_ok_empty(&mut sim, &["new-window", "-d", "-t", "s1", "cat", "-"]);
    assert_ok_empty(&mut sim, &["link-window", "-d", "-s", "s1:0", "-t", "s1:5"]);
    assert_ok_empty(
        &mut sim,
        &["set-option", "-t", "s1", "renumber-windows", "on"],
    );
    assert_ok_empty(&mut sim, &["new-pane", "-d", "-t", "s1:1.0", "cat", "-"]);
    assert_ok_empty(&mut sim, &["kill-pane", "-t", "s1:1.0"]);

    assert_ok_empty(
        &mut sim,
        &["join-pane", "-d", "-s", "s1:1.0", "-t", "s1:0.0"],
    );
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-panes",
                "-a",
                "-F",
                "#{session_name}:#{window_index}.#{pane_index} #{pane_id} #{window_id} \
                 #{pane_floating_flag} #{window_active}",
            ],
        ),
        vec![
            b"s1:0.0 %0 @0 0 1".to_vec(),
            b"s1:0.1 %3 @0 0 1".to_vec(),
            b"s1:1.0 %0 @0 0 0".to_vec(),
            b"s1:1.1 %3 @0 0 0".to_vec(),
            b"s2:0.0 %0 @0 0 1".to_vec(),
            b"s2:0.1 %3 @0 0 1".to_vec(),
            b"s2:1.0 %0 @0 0 0".to_vec(),
            b"s2:1.1 %3 @0 0 0".to_vec(),
        ]
    );
}

#[test]
fn break_pane_of_a_whole_window_leaves_the_source_indexes() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "s1", "cat", "-"]);
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "s2", "-t", "s1"]);
    assert_ok_empty(&mut sim, &["new-session", "-d", "-s", "s3", "cat", "-"]);
    assert_ok_empty(&mut sim, &["new-window", "-d", "-t", "s1:4", "cat", "-"]);
    assert_ok_empty(&mut sim, &["new-window", "-d", "-t", "s1:7", "cat", "-"]);
    assert_ok_empty(
        &mut sim,
        &["set-option", "-t", "s1", "renumber-windows", "on"],
    );

    assert_ok_empty(&mut sim, &["break-pane", "-d", "-s", "s1:4.0", "-t", "s3:"]);
    assert_eq!(
        ok_lines(
            &mut sim,
            &[
                "list-windows",
                "-a",
                "-F",
                "#{session_name}:#{window_index} #{window_id}",
            ],
        ),
        vec![
            b"s1:0 @0".to_vec(),
            b"s1:7 @4".to_vec(),
            b"s2:0 @0".to_vec(),
            b"s2:7 @4".to_vec(),
            b"s3:0 @2".to_vec(),
            b"s3:1 @3".to_vec(),
        ]
    );
}
