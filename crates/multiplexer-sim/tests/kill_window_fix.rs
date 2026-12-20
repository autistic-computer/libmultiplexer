use multiplexer_engine::{Difference, ReplyKind};
use multiplexer_sim::Sim;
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
fn recorded_kill_window_fix_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();

    let step1 = sim.run_strs(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"]);
    assert_eq!(step1.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step1.differences, Vec::new());

    let step2 = sim.run_strs(&["link-window", "-d", "-s", "$0:0", "-t", "$0:1"]);
    assert_eq!(step2.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step2.differences, Vec::new());

    let step3 = sim.run_strs(&["kill-window", "-a", "-t", "$0:0"]);
    assert_eq!(step3.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        step3.differences,
        vec![Difference::new("server.kill-window-a-double-link-destroys")]
    );
    assert_eq!(
        step3.differences[0].quirk_id(),
        "server.kill-window-a-double-link-destroys"
    );

    let step4 = sim.run_strs(&[
        "list-windows",
        "-a",
        "-F",
        "#{session_name}:#{window_index}:#{window_id}",
    ]);
    assert_eq!(
        step4.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"s0:0:@0".to_vec()],
        }
    );
    assert_eq!(step4.differences, Vec::new());

    let step5 = sim.run_strs(&["display-message", "-p", "#{server_sessions}"]);
    assert_eq!(
        step5.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"1".to_vec()],
        }
    );
    assert_eq!(step5.differences, Vec::new());
}
