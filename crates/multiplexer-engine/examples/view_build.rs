use std::{collections::VecDeque, error::Error, hint::black_box, time::Instant};

use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, ClientViewBuffer, CompletionOutcome, Engine, EngineStartup,
    Input, Output, ReplyKind, RequestKind, TerminalFeatures,
};
use multiplexer_state::{ClientId, Limits};

const PANE_COUNT: u32 = 16;
const PASSES: u32 = 2_000;

fn run_command(
    engine: &mut Engine,
    output: &mut Output,
    now_ms: &mut u64,
    next_pid: &mut u32,
    client: Option<ClientId>,
    args: &[&[u8]],
) {
    output.clear();
    engine.submit(
        *now_ms,
        Input::Command {
            client,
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
        sessions: 8,
        windows: 16,
        links: 16,
        panes: 64,
        panes_per_window: 64,
        queue_depth: 64,
    };
    let startup = EngineStartup {
        global_environment: vec![b"TZ=UTC".to_vec()],
        ..EngineStartup::default()
    };
    let mut engine = Engine::try_new_with_startup(limits, &startup)?;
    let mut output = Output::new();
    let mut now_ms = 1_700_000_000_000u64;
    let mut next_pid = 1_000u32;

    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        None,
        &[
            b"new-session",
            b"-d",
            b"-s",
            b"main",
            b"-n",
            b"work",
            b"-x",
            b"160",
            b"-y",
            b"48",
            b"sh",
        ],
    );
    let session = engine
        .state()
        .session_by_name(b"main")
        .ok_or("missing session")?;
    output.clear();
    engine.submit(
        now_ms,
        Input::ClientConnected {
            name: b"/dev/pts/0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Terminal,
            session: Some(session),
            width: 160,
            height: 48,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut output,
    );
    now_ms = now_ms.saturating_add(1);
    let mut clients = Vec::new();
    engine.state().collect_clients(&mut clients);
    let client = *clients.first().ok_or("missing client")?;

    let mut queue = VecDeque::with_capacity(PANE_COUNT as usize);
    queue.push_back(0u32);
    for step in 1..PANE_COUNT {
        let target = queue.pop_front().unwrap();
        let target_arg = format!("%{target}");
        let flag: &[u8] = if step.ilog2().is_multiple_of(2) {
            b"-h"
        } else {
            b"-v"
        };
        run_command(
            &mut engine,
            &mut output,
            &mut now_ms,
            &mut next_pid,
            Some(client),
            &[b"split-window", flag, b"-t", target_arg.as_bytes(), b"sh"],
        );
        queue.push_back(target);
        queue.push_back(step);
    }

    let mut buf = ClientViewBuffer::new();
    for _ in 0..16 {
        engine.build_client_view(client, now_ms, &mut buf)?;
    }

    let start = Instant::now();
    let mut checksum = 0usize;
    for step in 0..PASSES {
        engine.build_client_view(client, now_ms + u64::from(step), &mut buf)?;
        checksum = checksum.wrapping_add(buf.window_view().runs().len());
        checksum = checksum.wrapping_add(buf.status_lines().first().map_or(0, |s| s.spans().len()));
    }
    let elapsed = start.elapsed();
    black_box(checksum);

    let per_build_us = elapsed.as_secs_f64() * 1_000_000.0 / f64::from(PASSES);
    println!(
        "view_build: panes={PANE_COUNT} passes={PASSES} total_ms={:.3} per_build_us={per_build_us:.2}",
        elapsed.as_secs_f64() * 1_000.0,
    );
    Ok(())
}
