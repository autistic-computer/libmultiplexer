use std::{alloc::System, sync::Mutex};

use multiplexer_engine::{
    AlertFlags, Caller, ClientKind, ClientPeer, CommandContext, CompletionOutcome, Engine,
    EngineStartup, HookScope, Input, Output, ReplyKind, RequestKind, TerminalFeatures,
};
use multiplexer_layout::SplitAxis;
use multiplexer_state::{
    DetachMode, Limits, NewSessionSpec, NewWindowSpec, PaneId, SessionId, SplitPaneSpec, WindowId,
};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

static ALLOC_LOCK: Mutex<()> = Mutex::new(());

fn setup_engine() -> (Engine, Output) {
    let limits = Limits {
        sessions: 8,
        windows: 16,
        links: 32,
        panes: 32,
        panes_per_window: 8,
        queue_depth: 32,
    };
    let mut engine = Engine::try_new(limits).unwrap();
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
        .unwrap()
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

#[test]
fn pane_activity_allocates_nothing_with_monitors_off_and_when_already_flagged() {
    let _guard = ALLOC_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut off_engine, mut off_output) = setup_engine();

    let off_region = Region::new(GLOBAL);
    for tick in 0..100_u64 {
        off_output.clear();
        off_engine.submit(
            10 + tick,
            Input::PaneActivity {
                pane: PaneId::new(0),
                last_output_ms: 10 + tick,
            },
            &mut off_output,
        );
    }
    let off_stats = off_region.change();
    assert_eq!(off_stats.allocations, 0);
    assert_eq!(off_stats.reallocations, 0);
    assert_eq!(off_stats.deallocations, 0);
    assert!(off_output.replies().is_empty());
    assert_eq!(
        off_engine.alerts().window_alert_flags(SessionId::new(0), 0),
        AlertFlags::NONE
    );

    let (mut on_engine, mut on_output) = setup_engine();
    on_engine
        .apply_option_setup(
            2,
            Some(SessionId::new(0)),
            Some(WindowId::new(0)),
            Some(PaneId::new(0)),
            &[b"set-window-option", b"-g", b"monitor-activity", b"on"],
        )
        .unwrap();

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

    let flagged_region = Region::new(GLOBAL);
    for tick in 0..100_u64 {
        on_output.clear();
        on_engine.submit(
            20 + tick,
            Input::PaneActivity {
                pane: PaneId::new(0),
                last_output_ms: 20 + tick,
            },
            &mut on_output,
        );
    }
    let flagged_stats = flagged_region.change();
    assert_eq!(flagged_stats.allocations, 0);
    assert_eq!(flagged_stats.reallocations, 0);
    assert_eq!(flagged_stats.deallocations, 0);
    assert!(on_output.replies().is_empty());
    assert_eq!(
        on_engine.alerts().window_alert_flags(SessionId::new(0), 0),
        AlertFlags::ACTIVITY
    );
}

#[test]
fn pane_activity_allocates_nothing_with_monitoring_on_and_attached_clients() {
    let _guard = ALLOC_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut term_engine, mut term_output) = setup_engine();
    term_engine
        .apply_option_setup(
            2,
            Some(SessionId::new(0)),
            Some(WindowId::new(0)),
            Some(PaneId::new(0)),
            &[b"set-window-option", b"-g", b"monitor-activity", b"on"],
        )
        .unwrap();
    term_output.clear();
    term_engine.submit(
        3,
        Input::ClientConnected {
            name: b"term0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::default(),
            peer: ClientPeer::ServerOwner,
        },
        &mut term_output,
    );
    assert!(matches!(
        term_output.replies().first().map(|r| &r.kind),
        Some(ReplyKind::ClientConnected { .. })
    ));

    term_output.clear();
    term_engine.submit(
        10,
        Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: 10,
        },
        &mut term_output,
    );

    let term_region = Region::new(GLOBAL);
    for tick in 0..100_u64 {
        term_output.clear();
        term_engine.submit(
            20 + tick,
            Input::PaneActivity {
                pane: PaneId::new(0),
                last_output_ms: 20 + tick,
            },
            &mut term_output,
        );
    }
    let term_stats = term_region.change();
    assert_eq!(term_stats.allocations, 0);
    assert_eq!(term_stats.reallocations, 0);
    assert_eq!(term_stats.deallocations, 0);
    assert!(term_output.replies().is_empty());
    assert_eq!(
        term_engine
            .alerts()
            .window_alert_flags(SessionId::new(0), 0),
        AlertFlags::NONE
    );

    let (mut ctrl_engine, mut ctrl_output) = setup_engine();
    ctrl_engine
        .apply_option_setup(
            2,
            Some(SessionId::new(0)),
            Some(WindowId::new(0)),
            Some(PaneId::new(0)),
            &[b"set-window-option", b"-g", b"monitor-activity", b"on"],
        )
        .unwrap();
    ctrl_engine
        .apply_option_setup(
            3,
            Some(SessionId::new(0)),
            Some(WindowId::new(0)),
            Some(PaneId::new(0)),
            &[b"set-option", b"-g", b"activity-action", b"any"],
        )
        .unwrap();
    ctrl_engine
        .apply_option_setup(
            4,
            Some(SessionId::new(0)),
            Some(WindowId::new(0)),
            Some(PaneId::new(0)),
            &[b"set-option", b"-g", b"visual-activity", b"off"],
        )
        .unwrap();
    ctrl_output.clear();
    ctrl_engine.submit(
        5,
        Input::ClientConnected {
            name: b"ctrl0",
            tty: b"",
            kind: ClientKind::Control,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::default(),
            peer: ClientPeer::ServerOwner,
        },
        &mut ctrl_output,
    );
    ctrl_output.clear();
    ctrl_engine.submit(
        10,
        Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: 10,
        },
        &mut ctrl_output,
    );
    let fires_before = ctrl_engine
        .hooks()
        .fire_record_in(HookScope::GlobalSession, b"alert-activity")
        .fires;

    let ctrl_region = Region::new(GLOBAL);
    for tick in 0..100_u64 {
        ctrl_output.clear();
        ctrl_engine.submit(
            20 + tick,
            Input::PaneActivity {
                pane: PaneId::new(0),
                last_output_ms: 20 + tick,
            },
            &mut ctrl_output,
        );
    }
    let ctrl_stats = ctrl_region.change();
    assert_eq!(ctrl_stats.allocations, 0);
    assert_eq!(ctrl_stats.reallocations, 0);
    assert_eq!(ctrl_stats.deallocations, 0);
    assert!(ctrl_output.replies().is_empty());
    assert_eq!(
        ctrl_engine
            .hooks()
            .fire_record_in(HookScope::GlobalSession, b"alert-activity")
            .fires,
        fires_before + 100
    );
}

#[test]
fn rename_window_event_pipeline_allocates_nothing_once_warm() {
    let _guard = ALLOC_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let window_count = 256_u32;
    let limits = Limits {
        sessions: 8,
        windows: window_count,
        links: window_count * 2,
        panes: window_count * 2,
        panes_per_window: 8,
        queue_depth: 64,
    };
    CommandContext::with_standalone(limits, &EngineStartup::default(), 1_000, |ctx| {
        let sid = ctx.state_mut().allocate_session_id().unwrap();
        let w0 = ctx.state_mut().allocate_window_id().unwrap();
        let p0 = ctx.state_mut().allocate_pane_id().unwrap();
        ctx.state_mut()
            .commit_new_session(NewSessionSpec {
                id: sid,
                name: b"s0".to_vec(),
                window_id: w0,
                window_name: b"w0".to_vec(),
                pane_id: p0,
                pid: 1_000,
                width: 80,
                height: 24,
                now_ms: 1_000,
            })
            .unwrap();
        let p0_split = ctx.state_mut().allocate_pane_id().unwrap();
        ctx.state_mut()
            .commit_split_pane(SplitPaneSpec {
                window: w0,
                target_pane: p0,
                axis: SplitAxis::LeftRight,
                new_pane: p0_split,
                pid: 1_001,
                detach: DetachMode::Detached,
            })
            .unwrap();
        let mut last_wid = w0;
        for idx in 1..window_count {
            let wid = ctx.state_mut().allocate_window_id().unwrap();
            let pid = ctx.state_mut().allocate_pane_id().unwrap();
            ctx.state_mut()
                .commit_new_window(NewWindowSpec {
                    session: sid,
                    index: idx,
                    window_id: wid,
                    window_name: format!("w{idx}").into_bytes(),
                    pane_id: pid,
                    pid: 2_000 + idx * 2,
                    width: 80,
                    height: 24,
                    detach: DetachMode::Detached,
                })
                .unwrap();
            let split_pid = ctx.state_mut().allocate_pane_id().unwrap();
            ctx.state_mut()
                .commit_split_pane(SplitPaneSpec {
                    window: wid,
                    target_pane: pid,
                    axis: SplitAxis::LeftRight,
                    new_pane: split_pid,
                    pid: 2_001 + idx * 2,
                    detach: DetachMode::Detached,
                })
                .unwrap();
            last_wid = wid;
        }
        ctx.sync_stores();

        ctx.state_mut()
            .rename_window_bytes(last_wid, b"alpha")
            .unwrap();
        ctx.sync_stores();

        let region = Region::new(GLOBAL);
        for iter in 0..200_u32 {
            let next_name: &[u8] = if iter % 2 == 0 { b"beta" } else { b"alpha" };
            ctx.state_mut()
                .rename_window_bytes(last_wid, next_name)
                .unwrap();
            ctx.sync_stores();
        }
        let stats = region.change();
        assert_eq!(stats.allocations, 0);
        assert_eq!(stats.reallocations, 0);
        assert_eq!(stats.deallocations, 0);
        assert_eq!(ctx.state().window(last_wid).unwrap().name, b"alpha");
    })
    .unwrap();
}
