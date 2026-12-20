use std::{error::Error, hint::black_box, time::Instant};

use multiplexer_engine::{
    Caller, CompletionOutcome, Engine, Input, Output, ReplyKind, RequestKind,
};
use multiplexer_state::Limits;

const SMALL_WINDOWS: u32 = 16;
const LARGE_WINDOWS: u32 = 8_192;
const WARMUP_ITERS: u32 = 2_000;
const BENCH_ITERS: u32 = 50_000;
const MAX_RATIO: f64 = 2.0;

fn run_command(
    engine: &mut Engine,
    output: &mut Output,
    now_ms: &mut u64,
    next_pid: &mut u32,
    args: &[&[u8]],
) {
    output.clear();
    engine.submit(
        *now_ms,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: args,
        },
        output,
    );
    *now_ms = now_ms.saturating_add(1);
    while let Some(req) = output
        .requests()
        .iter()
        .find(|req| matches!(req.kind, RequestKind::StartPane { .. }))
        .cloned()
    {
        let pid = *next_pid;
        *next_pid = next_pid.saturating_add(1);
        output.clear();
        engine.submit(
            *now_ms,
            Input::Completion {
                request: req.id,
                outcome: CompletionOutcome::Started { pid },
            },
            output,
        );
        *now_ms = now_ms.saturating_add(1);
    }
    if let Some(reply) = output.replies().first()
        && !matches!(reply.kind, ReplyKind::Ok { .. })
    {
        panic!("setup command failed: {:?}", reply.kind);
    }
}

fn build_engine(window_count: u32) -> Result<(Engine, Output, u64), Box<dyn Error>> {
    let pane_count = window_count * 2;
    let limits = Limits {
        sessions: 64,
        windows: window_count,
        links: window_count * 2,
        panes: pane_count,
        panes_per_window: 8,
        queue_depth: 1_024,
    };
    let mut engine = Engine::try_new(limits)?;
    let mut output = Output::new();
    let mut now_ms = 1_700_000_000_000_u64;
    let mut next_pid = 1_000_u32;

    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        &[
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
        ],
    );
    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        &[b"split-window", b"-d", b"-h", b"-t", b"@0", b"sh"],
    );

    for win in 1..window_count {
        let win_name = format!("w{win}");
        let target = format!("@{win}");
        run_command(
            &mut engine,
            &mut output,
            &mut now_ms,
            &mut next_pid,
            &[
                b"new-window",
                b"-d",
                b"-t",
                b"s0:",
                b"-n",
                win_name.as_bytes(),
                b"sh",
            ],
        );
        run_command(
            &mut engine,
            &mut output,
            &mut now_ms,
            &mut next_pid,
            &[
                b"split-window",
                b"-d",
                b"-h",
                b"-t",
                target.as_bytes(),
                b"sh",
            ],
        );
    }
    let mut windows = Vec::new();
    engine.state().collect_windows(&mut windows);
    let mut panes = Vec::new();
    engine.state().collect_pane_windows(&mut panes);
    assert_eq!(windows.len(), window_count as usize);
    assert_eq!(panes.len(), pane_count as usize);
    Ok((engine, output, now_ms))
}

fn measure_rename(engine: &mut Engine, output: &mut Output, start_ms: u64, target: &[u8]) -> f64 {
    let args_a: [&[u8]; 4] = [b"rename-window", b"-t", target, b"alpha"];
    let args_b: [&[u8]; 4] = [b"rename-window", b"-t", target, b"beta"];
    let mut now_ms = start_ms;

    for iter in 0..WARMUP_ITERS {
        output.clear();
        let args = if iter % 2 == 0 { &args_a } else { &args_b };
        engine.submit(
            now_ms,
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: args,
            },
            output,
        );
        now_ms += 1;
    }

    let start = Instant::now();
    for iter in 0..BENCH_ITERS {
        output.clear();
        let args = if iter % 2 == 0 { &args_a } else { &args_b };
        engine.submit(
            black_box(now_ms),
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: black_box(args),
            },
            output,
        );
        now_ms += 1;
    }
    let elapsed_ns = start.elapsed().as_secs_f64() * 1_000_000_000.0;
    black_box(output.replies().len());
    elapsed_ns / f64::from(BENCH_ITERS)
}

fn main() -> Result<(), Box<dyn Error>> {
    let (mut small_engine, mut small_output, small_clock) = build_engine(SMALL_WINDOWS)?;
    let small_target = format!("@{}", SMALL_WINDOWS - 1);
    let small_ns = measure_rename(
        &mut small_engine,
        &mut small_output,
        small_clock,
        small_target.as_bytes(),
    );

    let (mut large_engine, mut large_output, large_clock) = build_engine(LARGE_WINDOWS)?;
    let large_target = format!("@{}", LARGE_WINDOWS - 1);
    let large_ns = measure_rename(
        &mut large_engine,
        &mut large_output,
        large_clock,
        large_target.as_bytes(),
    );

    let ratio = large_ns / small_ns;
    println!(
        "{SMALL_WINDOWS} windows / {} panes: {small_ns:.1} ns/rename",
        SMALL_WINDOWS * 2
    );
    println!(
        "{LARGE_WINDOWS} windows / {} panes: {large_ns:.1} ns/rename",
        LARGE_WINDOWS * 2
    );
    println!("ratio (large / small): {ratio:.2}x (limit {MAX_RATIO:.2}x)");
    assert!(
        ratio <= MAX_RATIO,
        "rename-window scaling ratio {ratio:.2}x exceeded {MAX_RATIO:.2}x"
    );
    Ok(())
}
