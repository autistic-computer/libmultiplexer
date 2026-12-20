use std::{hint::black_box, time::Instant};

use multiplexer_engine::{
    AlertFlags, Caller, CompletionOutcome, Engine, Input, Output, RequestKind,
};
use multiplexer_state::{Limits, PaneId, SessionId, WindowId};

const ITERATIONS: u64 = 5_000_000;

fn setup_engine() -> (Engine, Output) {
    let limits = Limits {
        sessions: 8,
        windows: 16,
        links: 32,
        panes: 32,
        panes_per_window: 8,
        queue_depth: 32,
    };
    let mut engine = Engine::try_new(limits).expect("limits valid");
    let mut output = Output::new();
    engine.submit(
        0,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"s0", b"cat", b"-"],
        },
        &mut output,
    );
    let req_id = output
        .requests()
        .iter()
        .find(|req| matches!(req.kind, RequestKind::StartPane { .. }))
        .expect("StartPane emitted")
        .id;
    output.clear();
    engine.submit(
        1,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Started { pid: 1_000 },
        },
        &mut output,
    );
    output.clear();
    (engine, output)
}

fn measure(engine: &mut Engine, output: &mut Output) -> f64 {
    let pane = PaneId::new(0);
    let start = Instant::now();
    for tick in 0..ITERATIONS {
        output.clear();
        engine.submit(
            black_box(100 + tick),
            Input::PaneActivity {
                pane: black_box(pane),
                last_output_ms: black_box(100 + tick),
            },
            output,
        );
    }
    let elapsed_ns = start.elapsed().as_nanos() as f64;
    black_box(output.deadline());
    elapsed_ns / (ITERATIONS as f64)
}

fn main() {
    let (mut off_engine, mut off_output) = setup_engine();
    let ns_off = measure(&mut off_engine, &mut off_output);

    let (mut on_engine, mut on_output) = setup_engine();
    on_engine
        .apply_option_setup(
            2,
            Some(SessionId::new(0)),
            Some(WindowId::new(0)),
            Some(PaneId::new(0)),
            &[b"set-window-option", b"-g", b"monitor-activity", b"on"],
        )
        .expect("monitor-activity option set");
    on_engine.submit(
        10,
        Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: 10,
        },
        &mut on_output,
    );
    assert_eq!(
        on_engine.alerts().window_alert_flags(SessionId::new(0), 0),
        AlertFlags::ACTIVITY
    );
    let ns_flagged = measure(&mut on_engine, &mut on_output);

    println!("monitors-off:    {ns_off:.2} ns/mark");
    println!("already-flagged: {ns_flagged:.2} ns/mark");
}
