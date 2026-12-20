use std::{alloc::System, collections::VecDeque, sync::Mutex};

use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, ClientViewBuffer, CompletionOutcome, Engine, EngineStartup,
    Input, KeyCode, MouseButton, MouseEncoding, MouseEventKind, MouseModifiers, Output,
    RawMouseEvent, ReplyKind, RequestKind, StatusBarOverride, TerminalFeatures,
};
use multiplexer_state::{ClientId, Limits, WINDOW_PANES_MAX};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

static SERIAL: Mutex<()> = Mutex::new(());

const PANE_COUNT: u32 = 16;
const PASSES: u32 = 16;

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

fn setup_sixteen_pane_engine() -> (Engine, ClientId, u64) {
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
    let mut engine = Engine::try_new_with_startup(limits, &startup).unwrap();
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
    let session = engine.state().session_by_name(b"main").unwrap();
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
    let client = clients[0];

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

    (engine, client, now_ms)
}

#[test]
fn warm_build_client_view_performs_zero_allocations() {
    let _guard = SERIAL.lock().unwrap();
    let (mut engine, client, mut now_ms) = setup_sixteen_pane_engine();
    let mut output = Output::new();
    let mut next_pid = 2_000u32;
    let mut buf = ClientViewBuffer::new();

    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        Some(client),
        &[b"set-window-option", b"pane-border-status", b"top"],
    );
    engine.build_client_view(client, now_ms, &mut buf).unwrap();
    assert_eq!(buf.client(), client);
    assert_eq!(buf.client_width(), 160);
    assert_eq!(buf.client_height(), 48);
    assert_eq!(buf.panes().len(), PANE_COUNT as usize);
    assert_eq!(buf.status_lines().len(), 1);
    assert_eq!(buf.pane_status_lines().len(), PANE_COUNT as usize);
    assert_eq!(buf.status_override(), StatusBarOverride::None);

    let region = Region::new(GLOBAL);
    for step in 0..PASSES {
        engine
            .build_client_view(client, now_ms + u64::from(step), &mut buf)
            .unwrap();
        assert_eq!(buf.panes().len(), PANE_COUNT as usize);
        assert_eq!(buf.status_lines().len(), 1);
    }
    let stats = region.change();
    assert_eq!(stats.allocations, 0);
    assert_eq!(stats.reallocations, 0);
    assert_eq!(stats.deallocations, 0);
}

#[test]
fn warm_mouse_input_performs_zero_allocations() {
    let _guard = SERIAL.lock().unwrap();
    let (mut engine, client, mut now_ms) = setup_sixteen_pane_engine();
    let mut output = Output::new();
    let mut next_pid = 2_000u32;
    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        Some(client),
        &[b"set-option", b"-g", b"mouse", b"on"],
    );

    let warmup_events = [
        RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Move,
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    ];
    for event in warmup_events {
        output.clear();
        engine.submit(now_ms, Input::Mouse { client, event }, &mut output);
        now_ms = now_ms.saturating_add(10);
    }

    let region = Region::new(GLOBAL);
    for step in 0..PASSES {
        output.clear();
        engine.submit(
            now_ms + u64::from(step) * 10,
            Input::Mouse {
                client,
                event: RawMouseEvent {
                    x: 4 + step,
                    y: 5,
                    kind: MouseEventKind::Move,
                    modifiers: MouseModifiers::NONE,
                    encoding: MouseEncoding::Sgr,
                },
            },
            &mut output,
        );
    }
    let stats = region.change();
    assert_eq!(stats.allocations, 0);
    assert_eq!(stats.reallocations, 0);
    assert_eq!(stats.deallocations, 0);
}

fn setup_max_panes_engine() -> (Engine, ClientId, u64) {
    let limits = Limits {
        sessions: 8,
        windows: 16,
        links: 16,
        panes: WINDOW_PANES_MAX,
        panes_per_window: WINDOW_PANES_MAX,
        queue_depth: 64,
    };
    let startup = EngineStartup {
        time_zone: Some(b"UTC".to_vec()),
        ..EngineStartup::default()
    };
    let mut engine = Engine::try_new_with_startup(limits, &startup).unwrap();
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
            b"max",
            b"-n",
            b"grid",
            b"-x",
            b"160",
            b"-y",
            b"160",
            b"sh",
        ],
    );
    let session = engine.state().session_by_name(b"max").unwrap();
    output.clear();
    engine.submit(
        now_ms,
        Input::ClientConnected {
            name: b"/dev/pts/0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Terminal,
            session: Some(session),
            width: 160,
            height: 160,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut output,
    );
    now_ms = now_ms.saturating_add(1);
    let mut clients = Vec::new();
    engine.state().collect_clients(&mut clients);
    let client = clients[0];

    let mut queue = VecDeque::with_capacity(WINDOW_PANES_MAX as usize);
    queue.push_back(0u32);
    for step in 1..WINDOW_PANES_MAX {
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

    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        Some(client),
        &[b"set-option", b"-g", b"mouse", b"on"],
    );
    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        Some(client),
        &[b"set-window-option", b"pane-border-status", b"top"],
    );
    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        Some(client),
        &[
            b"set-window-option",
            b"pane-border-format",
            b"#{pane_index}:#{pane_default_shell}:#{pane_current_command}",
        ],
    );
    for idx in 0..8u32 {
        let target = format!("%{idx}");
        let fmt = format!("#{{pane_index}}:{idx}:#{{pane_default_shell}}");
        run_command(
            &mut engine,
            &mut output,
            &mut now_ms,
            &mut next_pid,
            Some(client),
            &[
                b"set-option",
                b"-p",
                b"-t",
                target.as_bytes(),
                b"pane-border-format",
                fmt.as_bytes(),
            ],
        );
    }

    (engine, client, now_ms)
}

#[test]
fn warm_view_and_mouse_at_max_panes_perform_zero_allocations() {
    let _guard = SERIAL.lock().unwrap();
    let (mut engine, client, mut now_ms) = setup_max_panes_engine();
    let mut output = Output::new();
    let mut buf = ClientViewBuffer::new();

    engine.build_client_view(client, now_ms, &mut buf).unwrap();
    assert_eq!(buf.panes().len(), WINDOW_PANES_MAX as usize);
    assert_eq!(buf.pane_status_lines().len(), WINDOW_PANES_MAX as usize);

    for event in [
        RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Move,
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
    ] {
        output.clear();
        engine.submit(now_ms, Input::Mouse { client, event }, &mut output);
        now_ms = now_ms.saturating_add(10);
    }

    let view_region = Region::new(GLOBAL);
    for step in 0..4u64 {
        engine
            .build_client_view(client, now_ms + step, &mut buf)
            .unwrap();
        assert_eq!(buf.panes().len(), WINDOW_PANES_MAX as usize);
    }
    let view_stats = view_region.change();
    assert_eq!(view_stats.allocations, 0);
    assert_eq!(view_stats.reallocations, 0);
    assert_eq!(view_stats.deallocations, 0);

    let mouse_region = Region::new(GLOBAL);
    for step in 0..4u32 {
        output.clear();
        engine.submit(
            now_ms + u64::from(step) * 10,
            Input::Mouse {
                client,
                event: RawMouseEvent {
                    x: 4 + step,
                    y: 5,
                    kind: MouseEventKind::Move,
                    modifiers: MouseModifiers::NONE,
                    encoding: MouseEncoding::Sgr,
                },
            },
            &mut output,
        );
    }
    let mouse_stats = mouse_region.change();
    assert_eq!(mouse_stats.allocations, 0);
    assert_eq!(mouse_stats.reallocations, 0);
    assert_eq!(mouse_stats.deallocations, 0);
}

fn connect_terminal_client(
    engine: &mut Engine,
    output: &mut Output,
    now_ms: &mut u64,
    name: &[u8],
    session: multiplexer_state::SessionId,
) -> ClientId {
    output.clear();
    engine.submit(
        *now_ms,
        Input::ClientConnected {
            name,
            tty: name,
            kind: ClientKind::Terminal,
            session: Some(session),
            width: 160,
            height: 48,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        output,
    );
    *now_ms = now_ms.saturating_add(1);
    match output.replies().first().map(|reply| &reply.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected reply, got {other:?}"),
    }
}

fn assert_zero_alloc_key_then_mouse(
    engine: &mut Engine,
    output: &mut Output,
    now_ms: &mut u64,
    client: ClientId,
) {
    output.clear();
    let key_region = Region::new(GLOBAL);
    engine.submit(
        *now_ms,
        Input::KeyInput {
            client,
            key: KeyCode::from_raw(u64::from(b'a')),
        },
        output,
    );
    let key_stats = key_region.change();
    assert_eq!(output.replies().len(), 1);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        (
            key_stats.allocations,
            key_stats.reallocations,
            key_stats.deallocations
        ),
        (0, 0, 0)
    );
    *now_ms = now_ms.saturating_add(10);

    output.clear();
    let mouse_region = Region::new(GLOBAL);
    engine.submit(
        *now_ms,
        Input::Mouse {
            client,
            event: RawMouseEvent {
                x: 6,
                y: 5,
                kind: MouseEventKind::Move,
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        },
        output,
    );
    let mouse_stats = mouse_region.change();
    assert_eq!(output.replies().len(), 1);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        (
            mouse_stats.allocations,
            mouse_stats.reallocations,
            mouse_stats.deallocations
        ),
        (0, 0, 0)
    );
    *now_ms = now_ms.saturating_add(10);
}

fn assert_zero_alloc_mouse_then_key(
    engine: &mut Engine,
    output: &mut Output,
    now_ms: &mut u64,
    client: ClientId,
) {
    output.clear();
    let mouse_region = Region::new(GLOBAL);
    engine.submit(
        *now_ms,
        Input::Mouse {
            client,
            event: RawMouseEvent {
                x: 5,
                y: 5,
                kind: MouseEventKind::Move,
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        },
        output,
    );
    let mouse_stats = mouse_region.change();
    assert_eq!(output.replies().len(), 1);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        (
            mouse_stats.allocations,
            mouse_stats.reallocations,
            mouse_stats.deallocations
        ),
        (0, 0, 0)
    );
    *now_ms = now_ms.saturating_add(10);

    output.clear();
    let key_region = Region::new(GLOBAL);
    engine.submit(
        *now_ms,
        Input::KeyInput {
            client,
            key: KeyCode::from_raw(u64::from(b'b')),
        },
        output,
    );
    let key_stats = key_region.change();
    assert_eq!(output.replies().len(), 1);
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    assert_eq!(
        (
            key_stats.allocations,
            key_stats.reallocations,
            key_stats.deallocations
        ),
        (0, 0, 0)
    );
    *now_ms = now_ms.saturating_add(10);
}

#[test]
fn first_key_and_first_mouse_after_connect_perform_zero_allocations() {
    let _guard = SERIAL.lock().unwrap();
    let (mut engine, warm_client, mut now_ms) = setup_sixteen_pane_engine();
    let mut output = Output::new();
    let mut next_pid = 2_000u32;
    let session = engine.state().session_by_name(b"main").unwrap();
    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        Some(warm_client),
        &[b"set-option", b"-g", b"mouse", b"on"],
    );
    run_command(
        &mut engine,
        &mut output,
        &mut now_ms,
        &mut next_pid,
        Some(warm_client),
        &[b"select-pane", b"-d"],
    );
    output.clear();
    engine.submit(
        now_ms,
        Input::KeyInput {
            client: warm_client,
            key: KeyCode::from_raw(u64::from(b'a')),
        },
        &mut output,
    );
    now_ms = now_ms.saturating_add(10);
    output.clear();
    engine.submit(
        now_ms,
        Input::Mouse {
            client: warm_client,
            event: RawMouseEvent {
                x: 5,
                y: 5,
                kind: MouseEventKind::Move,
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        },
        &mut output,
    );
    now_ms = now_ms.saturating_add(10);

    let key_first_client = connect_terminal_client(
        &mut engine,
        &mut output,
        &mut now_ms,
        b"/dev/pts/1",
        session,
    );
    assert_zero_alloc_key_then_mouse(&mut engine, &mut output, &mut now_ms, key_first_client);

    let mouse_first_client = connect_terminal_client(
        &mut engine,
        &mut output,
        &mut now_ms,
        b"/dev/pts/2",
        session,
    );
    assert_zero_alloc_mouse_then_key(&mut engine, &mut output, &mut now_ms, mouse_first_client);
}
