use std::{error::Error, hint::black_box, time::Instant};

use multiplexer_engine::{
    Caller, CompletionOutcome, Engine, Input, Output, ReplyKind, RequestKind,
};
use multiplexer_state::Limits;

const WINDOW_COUNTS: [u32; 3] = [16, 64, 256];
const CHURN_PAIRS: u32 = 5_000;
const MOVE_PAIRS: u32 = 2_500;
const PARKING_INDEX: &str = "5000";

struct Bench {
    engine: Engine,
    output: Output,
    now_ms: u64,
    next_pid: u32,
}

impl Bench {
    fn try_new(window_count: u32) -> Result<Self, Box<dyn Error>> {
        let limits = Limits {
            sessions: 2,
            windows: window_count + 2,
            links: window_count + 8,
            panes: window_count + 8,
            panes_per_window: 8,
            queue_depth: 1_024,
        };
        let mut bench = Self {
            engine: Engine::try_new(limits)?,
            output: Output::new(),
            now_ms: 1_700_000_000_000,
            next_pid: 1_000,
        };
        bench.run(&[
            b"new-session",
            b"-d",
            b"-s",
            b"s0",
            b"-n",
            b"w0",
            b"-x",
            b"80",
            b"-y",
            b"24",
            b"sh",
        ]);
        for win in 1..window_count {
            let name = format!("w{win}");
            bench.run(&[
                b"new-window",
                b"-d",
                b"-t",
                b"s0:",
                b"-n",
                name.as_bytes(),
                b"sh",
            ]);
        }
        bench.assert_window_count(window_count);
        Ok(bench)
    }

    fn run(&mut self, args: &[&[u8]]) {
        self.output.clear();
        self.engine.submit(
            black_box(self.now_ms),
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: black_box(args),
            },
            &mut self.output,
        );
        self.now_ms = self.now_ms.saturating_add(1);
        if let Some(reply) = self.output.replies().first()
            && !matches!(reply.kind, ReplyKind::Ok { .. })
        {
            panic!("command failed: {:?}", reply.kind);
        }
        while let Some(req) = self
            .output
            .requests()
            .iter()
            .find(|req| matches!(req.kind, RequestKind::StartPane { .. }))
            .cloned()
        {
            let pid = self.next_pid;
            self.next_pid = self.next_pid.saturating_add(1);
            self.output.clear();
            self.engine.submit(
                self.now_ms,
                Input::Completion {
                    request: req.id,
                    outcome: CompletionOutcome::Started { pid },
                },
                &mut self.output,
            );
            self.now_ms = self.now_ms.saturating_add(1);
        }
    }

    fn assert_window_count(&self, expected: u32) {
        let mut windows = Vec::new();
        self.engine.state().collect_windows(&mut windows);
        assert_eq!(windows.len(), expected as usize);
    }
}

fn churn_ns(window_count: u32) -> Result<f64, Box<dyn Error>> {
    let mut bench = Bench::try_new(window_count)?;
    let target = format!("s0:{window_count}");
    let start = Instant::now();
    for _ in 0..CHURN_PAIRS {
        bench.run(&[b"new-window", b"-d", b"-t", b"s0:", b"-n", b"tmp", b"sh"]);
        bench.run(&[b"kill-window", b"-t", target.as_bytes()]);
    }
    let elapsed_ns = start.elapsed().as_secs_f64() * 1_000_000_000.0;
    bench.assert_window_count(window_count);
    Ok(elapsed_ns / f64::from(CHURN_PAIRS * 2))
}

fn move_ns(window_count: u32) -> Result<f64, Box<dyn Error>> {
    let mut bench = Bench::try_new(window_count)?;
    let home = format!("s0:{}", window_count - 1);
    let parked = format!("s0:{PARKING_INDEX}");
    let start = Instant::now();
    for _ in 0..MOVE_PAIRS {
        bench.run(&[
            b"move-window",
            b"-d",
            b"-s",
            home.as_bytes(),
            b"-t",
            parked.as_bytes(),
        ]);
        bench.run(&[
            b"move-window",
            b"-d",
            b"-s",
            parked.as_bytes(),
            b"-t",
            home.as_bytes(),
        ]);
    }
    let elapsed_ns = start.elapsed().as_secs_f64() * 1_000_000_000.0;
    bench.assert_window_count(window_count);
    Ok(elapsed_ns / f64::from(MOVE_PAIRS * 2))
}

fn main() -> Result<(), Box<dyn Error>> {
    for window_count in WINDOW_COUNTS {
        let churn = churn_ns(window_count)?;
        let moved = move_ns(window_count)?;
        println!(
            "{window_count} windows: {churn:.0} ns per new-window or kill-window, {moved:.0} ns per move-window"
        );
    }
    Ok(())
}
