use multiplexer_engine::ReplyKind;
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
fn linked_window_sequence() {
    let mut sim = Sim::try_new(test_limits()).unwrap();
    assert_eq!(sim.engine().deadline(), None);

    let step1 = sim.run_strs(&[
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
        "-",
    ]);
    assert_eq!(step1.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step1.differences, Vec::new());

    let step2 = sim.run_strs(&["new-session", "-d", "-s", "b", "cat", "-"]);
    assert_eq!(step2.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step2.differences, Vec::new());

    let step3 = sim.run_strs(&["new-window", "-d", "-t", "w:1", "cat", "-"]);
    assert_eq!(step3.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step3.differences, Vec::new());

    let step4 = sim.run_strs(&["link-window", "-d", "-s", "w:1", "-t", "b:1"]);
    assert_eq!(step4.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step4.differences, Vec::new());

    let step5 = sim.run_strs(&["split-window", "-d", "-t", "w:1"]);
    assert_eq!(step5.reply.kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(step5.differences, Vec::new());

    let step6 = sim.run_strs(&["list-windows", "-t", "w", "-F", "#{window_id}"]);
    assert_eq!(
        step6.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"@0".to_vec(), b"@2".to_vec()],
        }
    );
    assert_eq!(step6.differences, Vec::new());

    let step7 = sim.run_strs(&["list-windows", "-t", "b", "-F", "#{window_id}"]);
    assert_eq!(
        step7.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"@1".to_vec(), b"@2".to_vec()],
        }
    );
    assert_eq!(step7.differences, Vec::new());

    let step8 = sim.run_strs(&[
        "list-panes",
        "-t",
        "w:1",
        "-F",
        "#{pane_id} #{pane_width}x#{pane_height} #{pane_left},#{pane_top}",
    ]);
    assert_eq!(
        step8.reply.kind,
        ReplyKind::Ok {
            lines: vec![b"%2 80x12 0,0".to_vec(), b"%3 80x11 0,13".to_vec()],
        }
    );
    assert_eq!(step8.differences, Vec::new());

    let mut reply_bytes = Vec::new();
    for outcome in [step1, step2, step3, step4, step5, step6, step7, step8] {
        let ReplyKind::Ok { lines } = outcome.reply.kind else {
            panic!("expected ok reply, got {:?}", outcome.reply.kind);
        };
        for line in lines {
            reply_bytes.extend_from_slice(&line);
            reply_bytes.push(b'\n');
        }
    }
    assert_eq!(
        reply_bytes.as_slice(),
        b"@0\n@2\n@1\n@2\n%2 80x12 0,0\n%3 80x11 0,13\n".as_slice()
    );
}
