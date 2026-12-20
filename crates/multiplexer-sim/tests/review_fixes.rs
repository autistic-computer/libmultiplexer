use multiplexer_engine::{
    Caller, CompletionOutcome, Engine, Input, Output, ReplyKind, RequestKind,
};
use multiplexer_sim::{ResizedPane, Sim};
use multiplexer_state::Limits;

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
fn link_window_empty_target_uses_first_free_index() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    let create = sim.run_strs(&["new-session", "-d", "-s", "a", "cat", "-"]);
    assert_eq!(create.reply.kind, ReplyKind::Ok { lines: Vec::new() });

    let link = sim.run_strs(&["link-window", "-s", "a:0", "-t", ""]);
    assert_eq!(link.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(link.differences, Vec::new());

    let listed = sim.run_strs(&[
        "list-windows",
        "-t",
        "a",
        "-F",
        "#{window_index}:#{window_id}",
    ]);
    assert_eq!(
        listed.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"0:@0".to_vec(), b"1:@0".to_vec()],
        }
    );

    let current = sim.run_strs(&["display-message", "-p", "#{session_name}:#{window_index}"]);
    assert_eq!(
        current.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"a:1".to_vec()],
        }
    );
}

#[test]
fn kill_window_linked_twice_detaches_in_ascending_index_order() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "a", "cat", "-"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["new-window", "-d", "-t", "a:1", "cat", "-"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["link-window", "-s", "a:0", "-t", "a:2"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["new-window", "-d", "-t", "a:3", "cat", "-"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let kill = sim.run_strs(&["kill-window", "-t", "a:2"]);
    assert_eq!(kill.reply.kind, ReplyKind::Ok { lines: Vec::new() });

    let current = sim.run_strs(&["display-message", "-p", "#{window_index}:#{window_id}"]);
    assert_eq!(
        current.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"1:@1".to_vec()],
        }
    );
    let listed = sim.run_strs(&[
        "list-windows",
        "-t",
        "a",
        "-F",
        "#{window_index}:#{window_id}",
    ]);
    assert_eq!(
        listed.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"1:@1".to_vec(), b"3:@2".to_vec()],
        }
    );
}

#[test]
fn selecting_window_does_not_update_session_activity() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "a", "cat", "-"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["new-session", "-d", "-s", "b", "cat", "-"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        sim.run_strs(&["new-window", "-t", "a:1", "cat", "-"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let best = sim.run_strs(&["display-message", "-p", "#{session_name}"]);
    assert_eq!(
        best.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"b".to_vec()],
        }
    );
    let sessions = sim.run_strs(&["list-sessions", "-F", "#{session_name}:#{window_index}"]);
    assert_eq!(
        sessions.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"a:1".to_vec(), b"b:0".to_vec()],
        }
    );
}

#[test]
fn split_emits_resize_and_kill_emits_close_per_pane() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    assert_eq!(
        sim.run_strs(&[
            "new-session",
            "-d",
            "-s",
            "a",
            "-x",
            "80",
            "-y",
            "24",
            "cat",
            "-",
        ])
        .reply
        .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let pane0 = sim.started_panes()[0].pane;
    assert_eq!(sim.resized_panes(), &[]);
    assert_eq!(sim.closed_panes(), &[]);

    assert_eq!(
        sim.run_strs(&["split-window", "-d", "-t", "a:0", "cat", "-"])
            .reply
            .kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    let pane1 = sim.started_panes()[1].pane;
    assert_eq!(
        sim.resized_panes(),
        &[ResizedPane {
            pane: pane0,
            width: 80,
            height: 12,
        }]
    );
    assert_eq!(sim.closed_panes(), &[]);

    assert_eq!(
        sim.run_strs(&["kill-window", "-t", "a:0"]).reply.kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(sim.closed_panes(), &[pane0, pane1]);

    let mut engine = Engine::try_new(test_limits()).unwrap();
    let mut output = Output::new();
    engine.submit(
        0,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[
                b"new-session",
                b"-d",
                b"-s",
                b"a",
                b"-x",
                b"80",
                b"-y",
                b"24",
            ],
        },
        &mut output,
    );
    let start_req = output.requests()[0].clone();
    assert!(start_req.kind.needs_completion());
    output.clear();
    engine.submit(
        1,
        Input::Completion {
            request: start_req.id,
            outcome: CompletionOutcome::Started { pid: 1000 },
        },
        &mut output,
    );
    output.clear();
    engine.submit(
        2,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"split-window", b"-d", b"-t", b"a:0"],
        },
        &mut output,
    );
    let split_start_req = output.requests()[0].clone();
    assert!(split_start_req.kind.needs_completion());
    output.clear();
    engine.submit(
        3,
        Input::Completion {
            request: split_start_req.id,
            outcome: CompletionOutcome::Started { pid: 1001 },
        },
        &mut output,
    );
    assert_eq!(output.requests().len(), 1);
    let resize_req = output.requests()[0].clone();
    assert!(!resize_req.kind.needs_completion());
    assert_eq!(
        resize_req.kind,
        RequestKind::ResizePane {
            pane: pane0,
            width: 80,
            height: 12,
        }
    );
    output.clear();
    engine.submit(
        4,
        Input::Completion {
            request: resize_req.id,
            outcome: CompletionOutcome::Failed { reason: b"ignored" },
        },
        &mut output,
    );
    assert!(output.replies().is_empty());
    assert!(output.requests().is_empty());
    assert!(output.differences().is_empty());

    engine.submit(
        5,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"kill-window", b"-t", b"a:0"],
        },
        &mut output,
    );
    assert_eq!(output.requests().len(), 2);
    let close_req = output.requests()[0].clone();
    assert!(!close_req.kind.needs_completion());
    assert_eq!(close_req.kind, RequestKind::ClosePane { pane: pane0 });
    assert_eq!(
        output.requests()[1].kind,
        RequestKind::ClosePane { pane: pane1 }
    );
    output.clear();
    engine.submit(
        6,
        Input::Completion {
            request: close_req.id,
            outcome: CompletionOutcome::Started { pid: 9999 },
        },
        &mut output,
    );
    assert!(output.replies().is_empty());
    assert!(output.requests().is_empty());
    assert!(output.differences().is_empty());
    engine.check_invariants().unwrap();
}

#[test]
fn default_window_name_escapes_tab_in_command_argument() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    let create = sim.run(&[b"new-session", b"-d", b"-s", b"a", b"cat\t-"]);
    assert_eq!(create.reply.kind, ReplyKind::Ok { lines: Vec::new() });

    let listed = sim.run_strs(&["list-windows", "-t", "a", "-F", "#{window_name}"]);
    assert_eq!(
        listed.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"cat\\\\t-".to_vec()],
        }
    );
}
