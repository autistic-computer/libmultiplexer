use std::{collections::VecDeque, error::Error, hint::black_box, time::Instant};

use multiplexer_engine::{
    Caller, CompletionOutcome, Engine, Input, Output, ReplyKind, RequestKind,
};
use multiplexer_state::Limits;

const LIST_PANES_DEFAULT_FORMAT: &[u8] = b"#{pane_index}: [#{pane_width}x#{pane_height}#{?pane_floating_flag, #{pane_x}#,#{pane_y}#,#{pane_z}}] [history #{history_size}/#{history_limit}, #{history_bytes} bytes] #{pane_id}#{?pane_active, (active),}#{?pane_dead, (dead),}";
const WINDOW_COUNT: u32 = 10;
const PANES_PER_WINDOW: u32 = 100;
const PANE_COUNT: u32 = WINDOW_COUNT * PANES_PER_WINDOW;
const PASSES: u32 = 200;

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

fn main() -> Result<(), Box<dyn Error>> {
    let limits = Limits {
        sessions: 16,
        windows: 16,
        links: 16,
        panes: 1_024,
        panes_per_window: 128,
        queue_depth: 1_024,
    };
    let mut engine = Engine::try_new(limits)?;
    let mut output = Output::new();
    let mut now_ms = 1_700_000_000_000u64;
    let mut next_pid = 1_000u32;
    let mut next_pane_id = 0u32;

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
            b"256",
            b"-y",
            b"256",
            b"sh",
        ],
    );
    let mut first_panes = Vec::with_capacity(WINDOW_COUNT as usize);
    first_panes.push(next_pane_id);
    next_pane_id += 1;

    for win in 1..WINDOW_COUNT {
        let win_name = format!("w{win}");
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
        first_panes.push(next_pane_id);
        next_pane_id += 1;
    }

    for &first_pane in &first_panes {
        let mut queue = VecDeque::with_capacity(PANES_PER_WINDOW as usize);
        queue.push_back(first_pane);
        for step in 1..PANES_PER_WINDOW {
            let target_id = queue.pop_front().expect("pane queue is non-empty");
            let target = format!("%{target_id}");
            let axis_flag: &[u8] = if step.ilog2().is_multiple_of(2) {
                b"-h"
            } else {
                b"-v"
            };
            run_command(
                &mut engine,
                &mut output,
                &mut now_ms,
                &mut next_pid,
                &[
                    b"split-window",
                    axis_flag,
                    b"-d",
                    b"-t",
                    target.as_bytes(),
                    b"sh",
                ],
            );
            let created = next_pane_id;
            next_pane_id += 1;
            queue.push_back(target_id);
            queue.push_back(created);
        }
    }

    let targets: Vec<Vec<u8>> = (0..WINDOW_COUNT)
        .map(|w| format!("s0:{w}").into_bytes())
        .collect();

    let mut warmup_rows = 0usize;
    for target in &targets {
        let list_args: [&[u8]; 5] = [
            b"list-panes",
            b"-t",
            target.as_slice(),
            b"-F",
            LIST_PANES_DEFAULT_FORMAT,
        ];
        output.clear();
        engine.submit(
            now_ms,
            Input::Command {
                client: None,
                caller: Caller::empty(),
                arguments: &list_args,
            },
            &mut output,
        );
        match &output.replies()[0].kind {
            ReplyKind::Ok { lines } => warmup_rows += lines.len(),
            other => panic!("unexpected warmup reply: {other:?}"),
        }
    }
    assert_eq!(warmup_rows, PANE_COUNT as usize);

    let start = Instant::now();
    let mut total_bytes = 0u64;
    let mut checksum = 0u8;
    for pass in 0..PASSES {
        for (win_idx, target) in targets.iter().enumerate() {
            let list_args: [&[u8]; 5] = [
                b"list-panes",
                b"-t",
                target.as_slice(),
                b"-F",
                LIST_PANES_DEFAULT_FORMAT,
            ];
            output.clear();
            engine.submit(
                now_ms + u64::from(pass) * u64::from(WINDOW_COUNT) + win_idx as u64,
                Input::Command {
                    client: None,
                    caller: Caller::empty(),
                    arguments: black_box(&list_args),
                },
                &mut output,
            );
            if let ReplyKind::Ok { lines } = &output.replies()[0].kind {
                debug_assert_eq!(lines.len(), PANES_PER_WINDOW as usize);
                for line in lines {
                    total_bytes += line.len() as u64;
                    if let Some(&last) = line.last() {
                        checksum ^= last;
                    }
                }
            }
        }
    }
    let elapsed = start.elapsed();
    black_box((total_bytes, checksum));

    let total_rows = f64::from(PASSES) * f64::from(PANE_COUNT);
    let ns_per_row = (elapsed.as_secs_f64() * 1_000_000_000.0) / total_rows;
    let us_per_row = ns_per_row / 1_000.0;
    println!(
        "rows: {} ({} passes x {} windows x {} panes)",
        PASSES * PANE_COUNT,
        PASSES,
        WINDOW_COUNT,
        PANES_PER_WINDOW
    );
    println!("time: {:.3} ms total", elapsed.as_secs_f64() * 1_000.0);
    println!("per row: {ns_per_row:.1} ns ({us_per_row:.3} us)");
    Ok(())
}
