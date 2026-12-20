use multiplexer_engine::{
    Caller, ClearHyperlinks, ClientBytesKind, ClientFlags, ClientKind, ClientPeer,
    CompletionOutcome, CopyAction, Difference, Engine, ExecutableCheck, Input, JobOutputMode,
    JobStderr, MESSAGE_LOG_MAX, OUTPUT_CLIENT_END_RESERVE_MAX, OUTPUT_REQUESTS_MAX, Output,
    PaneFact, PaneFactAnswer, PaneFactAnswerValue, PaneFactQueryKindRef, PaneFactQueryRef,
    PaneHistory, PaneModeInfo, PaneModeKind, RedrawScope, ReplyKind, Request, RequestId,
    RequestKind, SOURCE_DEPTH_MAX, TerminalFeatures,
};
use multiplexer_state::{ClientId, Limits, PaneId, SessionId, WindowId};

#[derive(Clone, Copy)]
struct LeftOutCommand {
    command: &'static str,
    reason: &'static str,
}

const LEFT_OUT_BY_DESIGN: &[LeftOutCommand] = &[
    LeftOutCommand {
        command: "detach-client",
        reason: "always detaches via client-end reserve and counts ordinary drops",
    },
    LeftOutCommand {
        command: "kill-server",
        reason: "teardown uses client-end and guard-end reserves and counts ordinary drops",
    },
    LeftOutCommand {
        command: "refresh-client",
        reason: "fire-and-forget redraw, resize, and control subscription emission",
    },
    LeftOutCommand {
        command: "suspend-client",
        reason: "fire-and-forget suspend request",
    },
    LeftOutCommand {
        command: "lock-server",
        reason: "fire-and-forget lock request",
    },
    LeftOutCommand {
        command: "lock-session",
        reason: "fire-and-forget lock request",
    },
    LeftOutCommand {
        command: "lock-client",
        reason: "fire-and-forget lock request",
    },
    LeftOutCommand {
        command: "set-option",
        reason: "option-driven deferred window resizes emit and count drops",
    },
    LeftOutCommand {
        command: "set-window-option",
        reason: "option-driven deferred window resizes emit and count drops",
    },
    LeftOutCommand {
        command: "server-access -d",
        reason: "async ACL revocation evicts denied clients and counts drops",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoomKind {
    Ordinary,
    ClientEnd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepHalf {
    Half1,
    Half2,
}

const DEFAULT_DISPLAY_TIME_MS: u32 = 750;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefusalException {
    None,
    AttachedTerminalStatusMessage,
    ControlGuard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Half2OwnEmission {
    EmitsOrdinary,
    ZeroOwn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Half2NextWait {
    OpenPopup { client: ClientId },
    StartPane,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Half2Cleanup {
    None,
    RemovePopupRedraw { client: ClientId },
    CloseOpenedPopup { client: ClientId },
}

#[derive(Clone, Copy)]
enum Half2Kind {
    None,
    StartPane {
        pid: u32,
        cleanup: Half2Cleanup,
    },
    StartPaneZoomedWhileWaiting {
        pid: u32,
        zoom_client: ClientId,
    },
    StartPaneWithHeldNotes {
        pid: u32,
        renames: &'static [&'static [u8]],
        emission: Half2OwnEmission,
    },
    CheckExecutableWithHeldNotes {
        renames: &'static [&'static [u8]],
        cleanup: Half2Cleanup,
        next_wait: Half2NextWait,
    },
    OpenPopup,
    OpenPopupWithHeldNotes {
        renames: &'static [&'static [u8]],
        popup_client: ClientId,
    },
    OpenPipe {
        pid: u32,
    },
    OpenPipeWithHeldNotes {
        pid: u32,
        renames: &'static [&'static [u8]],
    },
    ClearHistory,
    PaneFacts,
}

struct RoomTemplates {
    ord_engine: Engine,
    ord_now: u64,
    ord_base_64: Output,
    end_base_16: Output,
    end_step_engine: Engine,
    end_step_now: u64,
}

impl RoomTemplates {
    fn new() -> Self {
        let (mut ord_engine, controls, mut ord_now) = setup_filler_engine(64);
        let mut ord_base_64 = Output::new();
        run_s0_renames(&mut ord_engine, &mut ord_now, &mut ord_base_64, 1_023);
        assert_eq!(ord_base_64.requests().len(), OUTPUT_REQUESTS_MAX - 64);
        assert_eq!(ord_base_64.dropped_requests(), 0);
        disconnect_all(&mut ord_engine, &controls[1..], &mut ord_now);

        let max_clients = multiplexer_state::CLIENTS_MAX as usize;
        let (mut end_engine, _ctrls, mut end_now) = setup_filler_engine(max_clients);
        let mut end_base_16 = Output::new();
        let target_fill = OUTPUT_CLIENT_END_RESERVE_MAX - 16;
        let full_batches = target_fill / (max_clients * 3);
        for _ in 0..full_batches {
            end_now += 1;
            submit_cli(
                &mut end_engine,
                end_now,
                &[b"detach-client", b"-s", b"s0", b"-E", b"echo"],
                &mut end_base_16,
            );
        }
        let remaining = target_fill - end_base_16.requests().len();
        let mut end_step_engine = setup_single_session_engine(&mut end_now);
        let mut end_step_now = end_now;
        fill_client_end_requests(
            &mut end_step_engine,
            &mut end_step_now,
            &mut end_base_16,
            remaining,
        );
        assert_eq!(end_base_16.requests().len(), target_fill);
        assert_eq!(end_base_16.dropped_requests(), 0);

        Self {
            ord_engine,
            ord_now,
            ord_base_64,
            end_base_16,
            end_step_engine,
            end_step_now,
        }
    }

    fn ordinary_with_free(&mut self, free: usize) -> Output {
        assert!(free <= 64);
        let mut out = self.ord_base_64.clone();
        let add = 64 - free;
        run_s0_renames(&mut self.ord_engine, &mut self.ord_now, &mut out, add);
        assert_eq!(out.requests().len(), OUTPUT_REQUESTS_MAX - free);
        assert_eq!(out.dropped_requests(), 0);
        out
    }

    fn client_end_with_free(&mut self, free: usize) -> Output {
        assert!(free <= 16);
        let mut out = self.end_base_16.clone();
        let add = 16 - free;
        fill_client_end_requests(
            &mut self.end_step_engine,
            &mut self.end_step_now,
            &mut out,
            add,
        );
        assert_eq!(out.requests().len(), OUTPUT_CLIENT_END_RESERVE_MAX - free);
        assert_eq!(out.dropped_requests(), 0);
        out
    }

    fn probe_ordinary_remaining(
        &mut self,
        out: &mut Output,
        expected_free: usize,
    ) -> Result<(), String> {
        let drops_before = out.dropped_requests();
        if expected_free > 0 {
            run_s0_renames(&mut self.ord_engine, &mut self.ord_now, out, expected_free);
            if out.dropped_requests() != drops_before {
                return Err(format!(
                    "ordinary room dropped early while probing {expected_free} remaining slots (before={drops_before} after={})",
                    out.dropped_requests()
                ));
            }
        }
        run_s0_renames(&mut self.ord_engine, &mut self.ord_now, out, 1);
        if out.dropped_requests() != drops_before + 1 {
            return Err(format!(
                "ordinary room did not drop at boundary after {expected_free} slots (before={drops_before} after={})",
                out.dropped_requests()
            ));
        }
        Ok(())
    }

    fn probe_client_end_remaining(
        &mut self,
        out: &mut Output,
        expected_free: usize,
    ) -> Result<(), String> {
        let drops_before = out.dropped_requests();
        if expected_free > 0 {
            fill_client_end_requests(
                &mut self.end_step_engine,
                &mut self.end_step_now,
                out,
                expected_free,
            );
            if out.dropped_requests() != drops_before {
                return Err(format!(
                    "client-end room dropped early while probing {expected_free} remaining slots (before={drops_before} after={})",
                    out.dropped_requests()
                ));
            }
        }
        fill_client_end_requests(&mut self.end_step_engine, &mut self.end_step_now, out, 1);
        if out.dropped_requests() != drops_before + 1 {
            return Err(format!(
                "client-end room did not drop at boundary after {expected_free} slots (before={drops_before} after={})",
                out.dropped_requests()
            ));
        }
        Ok(())
    }
}

fn fill_client_end_requests(engine: &mut Engine, now: &mut u64, out: &mut Output, count: usize) {
    let mut scratch = Output::new();
    for idx in 0..count {
        let name = format!("ce{idx}_{}", *now);
        *now += 1;
        scratch.clear();
        engine.submit(
            *now,
            Input::ClientConnected {
                name: name.as_bytes(),
                tty: b"/dev/pts/9",
                kind: ClientKind::Terminal,
                session: Some(SessionId::new(0)),
                width: 80,
                height: 24,
                features: TerminalFeatures::UTF8,
                peer: ClientPeer::ServerOwner,
            },
            &mut scratch,
        );
        *now += 1;
        submit_cli(
            engine,
            *now,
            &[b"detach-client", b"-t", name.as_bytes()],
            out,
        );
    }
}

fn setup_single_session_engine(now: &mut u64) -> Engine {
    let mut engine = Engine::try_new(Limits {
        sessions: 16,
        windows: 32,
        links: 64,
        panes: 64,
        panes_per_window: 16,
        queue_depth: 128,
    })
    .unwrap();
    let _ = spawn_pane(
        &mut engine,
        now,
        10,
        &[b"new-session", b"-d", b"-s", b"s0", b"cat"],
    );
    let mut scratch = Output::new();
    *now += 1;
    submit_cli(
        &mut engine,
        *now,
        &[b"set-option", b"-g", b"status-interval", b"0"],
        &mut scratch,
    );
    engine
}

fn setup_filler_engine(control_count: usize) -> (Engine, Vec<ClientId>, u64) {
    let mut now = 1_000u64;
    let mut engine = setup_single_session_engine(&mut now);
    let mut controls = Vec::with_capacity(control_count);
    for idx in 0..control_count {
        now += 1;
        let name = format!("ctrl{idx}");
        let cid = connect_client(
            &mut engine,
            now,
            name.as_bytes(),
            b"",
            ClientKind::Control,
            Some(SessionId::new(0)),
            80,
            24,
        );
        controls.push(cid);
    }
    (engine, controls, now)
}

fn run_s0_renames(engine: &mut Engine, now: &mut u64, out: &mut Output, count: usize) {
    for idx in 0..count {
        *now += 1;
        let name = format!("w{idx}_{}", *now);
        submit_cli(
            engine,
            *now,
            &[b"rename-window", b"-t", b"s0:0", name.as_bytes()],
            out,
        );
    }
}

fn disconnect_all(engine: &mut Engine, clients: &[ClientId], now: &mut u64) {
    let mut scratch = Output::new();
    for &cid in clients {
        *now += 1;
        scratch.clear();
        engine.submit(
            *now,
            Input::ClientDisconnected { client: cid },
            &mut scratch,
        );
    }
}

fn submit_cli(engine: &mut Engine, now: u64, args: &[&[u8]], out: &mut Output) {
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: args,
        },
        out,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "connects one test client with dimensions"
)]
fn connect_client(
    engine: &mut Engine,
    now: u64,
    name: &[u8],
    tty: &[u8],
    kind: ClientKind,
    session: Option<SessionId>,
    width: u32,
    height: u32,
) -> ClientId {
    let mut out = Output::new();
    engine.submit(
        now,
        Input::ClientConnected {
            name,
            tty,
            kind,
            session,
            width,
            height,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    match out.replies().first().map(|r| &r.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    }
}

fn spawn_pane(engine: &mut Engine, now: &mut u64, pid: u32, args: &[&[u8]]) -> PaneId {
    let mut out = Output::new();
    *now += 1;
    submit_cli(engine, *now, args, &mut out);
    let (req_id, pane) = out
        .requests()
        .iter()
        .find_map(|r| match r.kind {
            RequestKind::StartPane { pane, .. } => Some((r.id, pane)),
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!(
                "expected StartPane for {args:?}, replies={:?}",
                out.replies()
            )
        });
    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Started { pid },
        },
        &mut out,
    );
    pane
}

fn open_popup(engine: &mut Engine, client: ClientId, now: &mut u64) {
    let mut out = Output::new();
    *now += 1;
    engine.submit(
        *now,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[b"display-popup", b"cat"],
        },
        &mut out,
    );
    let req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::OpenPopup { .. }).then_some(r.id))
        .unwrap();
    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: req,
            outcome: CompletionOutcome::PopupOpened,
        },
        &mut out,
    );
}

fn open_pipe(engine: &mut Engine, pane: PaneId, now: &mut u64, pid: u32) {
    let target = format!("%{}", pane.raw());
    let mut out = Output::new();
    *now += 1;
    submit_cli(
        engine,
        *now,
        &[b"pipe-pane", b"-t", target.as_bytes(), b"cat"],
        &mut out,
    );
    let req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::OpenPanePipe { .. }).then_some(r.id))
        .unwrap();
    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: req,
            outcome: CompletionOutcome::PipeOpened { pid },
        },
        &mut out,
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MessageLogSnapshot {
    number: u32,
    time_ms: u64,
    text: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClientSnapshot {
    id: ClientId,
    name: Vec<u8>,
    session: Option<SessionId>,
    has_prompt: bool,
    has_popup: bool,
    readonly: bool,
    frozen: bool,
    message: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PaneSnapshot {
    id: PaneId,
    window: WindowId,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    mode: Option<PaneModeInfo>,
    pipe_open: bool,
    pipe_pid: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StateSnapshot {
    sessions: Vec<(SessionId, Vec<u8>, u32, u32)>,
    windows: Vec<(WindowId, Vec<u8>, u32, u32, Option<PaneId>, PaneId, u32)>,
    panes: Vec<PaneSnapshot>,
    clients: Vec<ClientSnapshot>,
    menus: Vec<(WindowId, bool)>,
    tree_modes: Vec<(PaneId, bool)>,
    deadline: Option<u64>,
    message_log: Vec<MessageLogSnapshot>,
}

fn snapshot_state(engine: &Engine) -> StateSnapshot {
    let state = engine.state();
    let mut sids = Vec::new();
    state.collect_sessions(&mut sids);
    sids.sort_unstable();
    let sessions = sids
        .into_iter()
        .filter_map(|sid| {
            let s = state.session(sid)?;
            let attached = state.session_attached_count(sid).unwrap_or(0);
            Some((sid, s.name.to_vec(), s.current_window_index, attached))
        })
        .collect();

    let mut wids = Vec::new();
    state.collect_windows(&mut wids);
    wids.sort_unstable();
    let mut windows = Vec::new();
    let mut menus = Vec::new();
    for wid in wids {
        if let Some(w) = state.window(wid) {
            let zoomed = state.window_zoomed_pane(wid);
            windows.push((
                wid,
                w.name.to_vec(),
                w.width,
                w.height,
                zoomed,
                w.active_pane,
                w.pane_count,
            ));
            menus.push((wid, engine.window_menu_snapshot(wid).is_some()));
        }
    }

    let mut pane_windows = Vec::new();
    state.collect_pane_windows(&mut pane_windows);
    pane_windows.sort_unstable_by_key(|&(pid, _)| pid);
    let mut panes = Vec::new();
    let mut tree_modes = Vec::new();
    for (pid, wid) in pane_windows {
        if let Some(p) = state.pane(pid) {
            let meta = engine.pane_meta(pid);
            panes.push(PaneSnapshot {
                id: pid,
                window: wid,
                x: p.rect.x,
                y: p.rect.y,
                width: p.rect.width,
                height: p.rect.height,
                mode: engine.pane_mode_info(pid),
                pipe_open: meta.is_some_and(|m| m.pipe_open),
                pipe_pid: meta.and_then(|m| m.pipe_pid),
            });
            tree_modes.push((pid, engine.pane_tree_snapshot(pid, 80, 23).is_some()));
        }
    }

    let mut cids = Vec::new();
    state.collect_clients(&mut cids);
    cids.sort_unstable();
    let clients = cids
        .into_iter()
        .filter_map(|cid| {
            let c = state.client(cid)?;
            let has_prompt = engine.client_prompt_snapshot(cid).is_some();
            let details = engine.client_details(cid);
            let has_popup = details.as_ref().is_some_and(|d| d.has_popup);
            let readonly = details
                .as_ref()
                .is_some_and(|d| d.flags.contains(ClientFlags::READONLY));
            let frozen = details
                .as_ref()
                .is_some_and(|d| d.flags.contains(ClientFlags::FROZEN));
            let message = engine.client_message(cid).map(<[u8]>::to_vec);
            Some(ClientSnapshot {
                id: cid,
                name: c.name.to_vec(),
                session: c.session,
                has_prompt,
                has_popup,
                readonly,
                frozen,
                message,
            })
        })
        .collect();

    let message_log = engine
        .message_log()
        .map(|entry| MessageLogSnapshot {
            number: entry.number,
            time_ms: entry.time_ms,
            text: entry.text.to_vec(),
        })
        .collect();

    StateSnapshot {
        sessions,
        windows,
        panes,
        clients,
        menus,
        tree_modes,
        deadline: engine.deadline(),
        message_log,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetachedExitKind {
    Detach,
    End,
}

struct DetachedWaitingExpect {
    client: ClientId,
    begin_tail: Vec<u8>,
    held_lines: Vec<Vec<u8>>,
    exit_kind: DetachedExitKind,
}

struct SurvivingWaitingExpect {
    client: ClientId,
    session: SessionId,
    expected_client_end_free: usize,
}

struct PreparedCase {
    engine: Engine,
    now: u64,
    client: Option<ClientId>,
    args: Vec<Vec<u8>>,
    half2: Half2Kind,
    fact_pane: Option<PaneId>,
    detached_waiting: Option<DetachedWaitingExpect>,
    surviving_waiting: Option<SurvivingWaitingExpect>,
}

struct SweepCase {
    name: &'static str,
    refusal_exception: RefusalException,
    command_log: &'static [u8],
    error_log: &'static [u8],
    build: fn() -> PreparedCase,
}

struct RichMultiSession {
    engine: Engine,
    now: u64,
    ctrl0: ClientId,
    ctrl1: ClientId,
    term0: ClientId,
    term1: ClientId,
}

fn build_rich_multi_session_full() -> RichMultiSession {
    let mut now = 1_000u64;
    let mut engine = setup_single_session_engine(&mut now);
    let _p1 = spawn_pane(
        &mut engine,
        &mut now,
        11,
        &[b"split-window", b"-t", b"s0:0", b"cat"],
    );
    let _p2 = spawn_pane(
        &mut engine,
        &mut now,
        12,
        &[b"split-window", b"-t", b"s0:0", b"cat"],
    );
    let _p3 = spawn_pane(
        &mut engine,
        &mut now,
        13,
        &[b"new-window", b"-t", b"s0", b"cat"],
    );
    let _p4 = spawn_pane(
        &mut engine,
        &mut now,
        14,
        &[b"split-window", b"-t", b"s0:1", b"cat"],
    );
    let _p5 = spawn_pane(
        &mut engine,
        &mut now,
        15,
        &[b"new-window", b"-t", b"s0", b"cat"],
    );
    let _p6 = spawn_pane(
        &mut engine,
        &mut now,
        16,
        &[b"new-session", b"-d", b"-s", b"s1", b"cat"],
    );
    let _p7 = spawn_pane(
        &mut engine,
        &mut now,
        17,
        &[b"split-window", b"-t", b"s1:0", b"cat"],
    );
    let _p8 = spawn_pane(
        &mut engine,
        &mut now,
        18,
        &[b"new-window", b"-t", b"s1", b"cat"],
    );

    now += 1;
    let ctrl0 = connect_client(
        &mut engine,
        now,
        b"ctrl0",
        b"",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    now += 1;
    let _ctrl0b = connect_client(
        &mut engine,
        now,
        b"ctrl0b",
        b"",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    now += 1;
    let ctrl1 = connect_client(
        &mut engine,
        now,
        b"ctrl1",
        b"",
        ClientKind::Control,
        Some(SessionId::new(1)),
        80,
        24,
    );
    now += 1;
    let term0 = connect_client(
        &mut engine,
        now,
        b"term0",
        b"/dev/pts/1",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    now += 1;
    let term1 = connect_client(
        &mut engine,
        now,
        b"term1",
        b"/dev/pts/2",
        ClientKind::Terminal,
        Some(SessionId::new(1)),
        100,
        30,
    );
    let mut scratch = Output::new();
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"select-window", b"-t", b"s0:0"],
        &mut scratch,
    );
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"select-window", b"-t", b"s1:0"],
        &mut scratch,
    );
    RichMultiSession {
        engine,
        now,
        ctrl0,
        ctrl1,
        term0,
        term1,
    }
}

fn build_rich_multi_session() -> (Engine, u64, ClientId, ClientId, ClientId) {
    let rich = build_rich_multi_session_full();
    (rich.engine, rich.now, rich.ctrl0, rich.ctrl1, rich.term1)
}

fn zoom_window(engine: &mut Engine, now: &mut u64, target: &[u8]) {
    let mut scratch = Output::new();
    *now += 1;
    submit_cli(
        engine,
        *now,
        &[b"resize-pane", b"-Z", b"-t", target],
        &mut scratch,
    );
}

fn vec_args(args: &[&[u8]]) -> Vec<Vec<u8>> {
    args.iter().map(|a| a.to_vec()).collect()
}

fn case_split_plain() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"split-window", b"-t", b"s0:0.%0", b"cat"]),
        half2: Half2Kind::StartPane {
            pid: 500,
            cleanup: Half2Cleanup::None,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_split_zoomed_while_waiting() -> PreparedCase {
    let (engine, now, _, zoom_client, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"split-window", b"-t", b"s0:0.%0", b"cat"]),
        half2: Half2Kind::StartPaneZoomedWhileWaiting {
            pid: 501,
            zoom_client,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_split_z_target_zoomed() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%1");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"split-window", b"-Z", b"-t", b"s0:0.%1", b"cat"]),
        half2: Half2Kind::StartPane {
            pid: 502,
            cleanup: Half2Cleanup::None,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_split_b() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"split-window", b"-b", b"-t", b"s0:0.%0", b"cat"]),
        half2: Half2Kind::StartPane {
            pid: 503,
            cleanup: Half2Cleanup::None,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_split_f() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"split-window", b"-f", b"-t", b"s0:0.%0", b"cat"]),
        half2: Half2Kind::StartPane {
            pid: 504,
            cleanup: Half2Cleanup::None,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_kill_pane() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    open_pipe(&mut engine, PaneId::new(1), &mut now, 601);
    zoom_window(&mut engine, &mut now, b"s0:0.%1");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"kill-pane", b"-t", b"%1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_kill_pane_all() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    open_pipe(&mut engine, PaneId::new(1), &mut now, 602);
    open_pipe(&mut engine, PaneId::new(2), &mut now, 603);
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"kill-pane", b"-a", b"-t", b"%0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_kill_window() -> PreparedCase {
    let (mut engine, mut now, _, _, term1) = build_rich_multi_session();
    let mut scratch = Output::new();
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"kill-window", b"-t", b"s1:1"],
        &mut scratch,
    );
    open_popup(&mut engine, term1, &mut now);
    open_pipe(&mut engine, PaneId::new(6), &mut now, 604);
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"kill-window", b"-t", b"s1:0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_kill_window_all() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    open_pipe(&mut engine, PaneId::new(3), &mut now, 605);
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"kill-window", b"-a", b"-t", b"s0:0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_kill_session() -> PreparedCase {
    let (mut engine, mut now, _, _, term1) = build_rich_multi_session();
    open_popup(&mut engine, term1, &mut now);
    open_pipe(&mut engine, PaneId::new(6), &mut now, 606);
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"kill-session", b"-t", b"s1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn build_new_session_attach_detach(flag: &[u8]) -> PreparedCase {
    let (mut engine, mut now, _, _, term1) = build_rich_multi_session();
    open_popup(&mut engine, term1, &mut now);
    zoom_window(&mut engine, &mut now, b"s1:0.%6");
    now += 1;
    let caller = connect_client(
        &mut engine,
        now,
        b"caller",
        b"/dev/pts/3",
        ClientKind::Terminal,
        None,
        120,
        40,
    );
    PreparedCase {
        engine,
        now,
        client: Some(caller),
        args: vec_args(&[b"new-session", b"-A", flag, b"-s", b"s1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_new_session_a_d() -> PreparedCase {
    build_new_session_attach_detach(b"-D")
}

fn case_new_session_a_x() -> PreparedCase {
    build_new_session_attach_detach(b"-X")
}

fn case_new_session_a_destroy_unattached() -> PreparedCase {
    let (mut engine, mut now, _, _, term1) = build_rich_multi_session();
    let _p9 = spawn_pane(
        &mut engine,
        &mut now,
        19,
        &[b"new-session", b"-d", b"-s", b"s2", b"cat"],
    );
    let _p10 = spawn_pane(
        &mut engine,
        &mut now,
        20,
        &[b"split-window", b"-t", b"s2:0", b"cat"],
    );
    zoom_window(&mut engine, &mut now, b"s2:0.%9");
    let mut scratch = Output::new();
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"set-option", b"-t", b"s1", b"destroy-unattached", b"on"],
        &mut scratch,
    );
    PreparedCase {
        engine,
        now,
        client: Some(term1),
        args: vec_args(&[b"new-session", b"-A", b"-s", b"s2"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn build_attach_session_detach(flag: &[u8]) -> PreparedCase {
    let (mut engine, mut now, _, _, term1) = build_rich_multi_session();
    open_popup(&mut engine, term1, &mut now);
    zoom_window(&mut engine, &mut now, b"s1:0.%7");
    now += 1;
    let caller = connect_client(
        &mut engine,
        now,
        b"caller",
        b"/dev/pts/3",
        ClientKind::Terminal,
        None,
        120,
        40,
    );
    PreparedCase {
        engine,
        now,
        client: Some(caller),
        args: vec_args(&[b"attach-session", flag, b"-t", b"s1:0.%6"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_attach_session_d() -> PreparedCase {
    build_attach_session_detach(b"-d")
}

fn case_attach_session_x() -> PreparedCase {
    build_attach_session_detach(b"-x")
}

fn case_attach_session_destroy_unattached() -> PreparedCase {
    let (mut engine, mut now, _, _, term1) = build_rich_multi_session();
    let _p9 = spawn_pane(
        &mut engine,
        &mut now,
        19,
        &[b"new-session", b"-d", b"-s", b"s2", b"cat"],
    );
    let _p10 = spawn_pane(
        &mut engine,
        &mut now,
        20,
        &[b"split-window", b"-t", b"s2:0", b"cat"],
    );
    zoom_window(&mut engine, &mut now, b"s2:0.%10");
    let mut scratch = Output::new();
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"set-option", b"-t", b"s1", b"destroy-unattached", b"on"],
        &mut scratch,
    );
    PreparedCase {
        engine,
        now,
        client: Some(term1),
        args: vec_args(&[b"attach-session", b"-t", b"s2:0.%9"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_switch_client() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    let _p9 = spawn_pane(
        &mut engine,
        &mut now,
        19,
        &[b"new-session", b"-d", b"-s", b"s2", b"cat"],
    );
    let _p10 = spawn_pane(
        &mut engine,
        &mut now,
        20,
        &[b"split-window", b"-t", b"s2:0", b"cat"],
    );
    zoom_window(&mut engine, &mut now, b"s2:0.%10");
    let mut scratch = Output::new();
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"set-option", b"-t", b"s1", b"destroy-unattached", b"on"],
        &mut scratch,
    );
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"switch-client", b"-c", b"term1", b"-t", b"s2:0.%9"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_select_pane() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%2");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"select-pane", b"-t", b"%0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_select_window() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"select-window", b"-t", b"s0:1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_resize_pane() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"resize-pane", b"-t", b"%0", b"-D", b"3"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_resize_pane_z() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"resize-pane", b"-Z", b"-t", b"%0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_resize_window() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[
            b"resize-window",
            b"-t",
            b"s0:0",
            b"-x",
            b"110",
            b"-y",
            b"32",
        ]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_break_pane() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%1");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"break-pane", b"-s", b"%1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_join_pane() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    zoom_window(&mut engine, &mut now, b"s0:1.%3");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"join-pane", b"-s", b"s0:1.%3", b"-t", b"s0:0.%0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_move_pane() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    zoom_window(&mut engine, &mut now, b"s0:1.%3");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"move-pane", b"-s", b"s0:1.%3", b"-t", b"s0:0.%0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_swap_pane() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    zoom_window(&mut engine, &mut now, b"s0:1.%3");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"swap-pane", b"-s", b"s0:1.%3", b"-t", b"s0:0.%0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_move_window() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"move-window", b"-s", b"s0:1", b"-t", b"s1:5"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_unlink_window() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    open_pipe(&mut engine, PaneId::new(3), &mut now, 607);
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"unlink-window", b"-k", b"-t", b"s0:1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_link_window() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"link-window", b"-s", b"s0:0", b"-t", b"s1:5"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_swap_window() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"swap-window", b"-s", b"s0:0", b"-t", b"s1:0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_select_layout() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"select-layout", b"-t", b"s0:0", b"even-horizontal"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_next_layout() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"next-layout", b"-t", b"s0:0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_rotate_window() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%0");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"rotate-window", b"-t", b"s0:0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_respawn_pane() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    zoom_window(&mut engine, &mut now, b"s0:0.%1");
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"respawn-pane", b"-k", b"-t", b"%1", b"cat"]),
        half2: Half2Kind::StartPane {
            pid: 505,
            cleanup: Half2Cleanup::None,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_respawn_window() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    open_pipe(&mut engine, PaneId::new(1), &mut now, 608);
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"respawn-window", b"-k", b"-t", b"s0:0", b"cat"]),
        half2: Half2Kind::StartPane {
            pid: 506,
            cleanup: Half2Cleanup::None,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_display_popup() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"display-popup", b"-c", b"/dev/pts/1", b"cat"]),
        half2: Half2Kind::OpenPopup,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_display_panes() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"display-panes", b"-t", b"/dev/pts/1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_display_menu() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    now += 1;
    let _term0b = connect_client(
        &mut engine,
        now,
        b"term0b",
        b"/dev/pts/4",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[
            b"display-menu",
            b"-c",
            b"/dev/pts/1",
            b"-t",
            b"%0",
            b"Item",
            b"i",
            b"set-option -g @m 1",
        ]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_choose_tree() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    now += 1;
    let _term0b = connect_client(
        &mut engine,
        now,
        b"term0b",
        b"/dev/pts/4",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"choose-tree", b"-Z", b"-t", b"%0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_choose_tree_async() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    now += 1;
    let _term0b = connect_client(
        &mut engine,
        now,
        b"term0b",
        b"/dev/pts/4",
        ClientKind::Terminal,
        Some(SessionId::new(0)),
        80,
        24,
    );
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[
            b"choose-tree",
            b"-Z",
            b"-t",
            b"%0",
            b"-F",
            b"#{pane_id}:#{history_all_bytes}",
        ]),
        half2: Half2Kind::PaneFacts,
        fact_pane: Some(PaneId::new(0)),
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_clear_history_with_modes() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    let mut out = Output::new();
    now += 1;
    engine.submit(
        now,
        Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::History(PaneHistory {
                size: 120,
                bytes: 8_192,
                ..PaneHistory::default()
            }),
        },
        &mut out,
    );
    for args in [
        &[b"choose-tree".as_slice(), b"-Z", b"-t", b"%0"][..],
        &[b"copy-mode".as_slice(), b"-t", b"%0"][..],
    ] {
        out.clear();
        now += 1;
        submit_cli(&mut engine, now, args, &mut out);
    }
    assert_eq!(
        engine.pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Copy)
    );
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"clear-history", b"-t", b"%0"]),
        half2: Half2Kind::ClearHistory,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_pipe_pane_open() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"pipe-pane", b"-t", b"%0", b"cat"]),
        half2: Half2Kind::OpenPipe { pid: 610 },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_pipe_pane_close() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    open_pipe(&mut engine, PaneId::new(0), &mut now, 611);
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"pipe-pane", b"-t", b"%0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_kill_pane_last_in_session() -> PreparedCase {
    let (mut engine, mut now, _, _, term1) = build_rich_multi_session();
    let mut scratch = Output::new();
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"kill-window", b"-t", b"s1:1"],
        &mut scratch,
    );
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"kill-pane", b"-t", b"%7"],
        &mut scratch,
    );
    open_popup(&mut engine, term1, &mut now);
    open_pipe(&mut engine, PaneId::new(6), &mut now, 620);
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"kill-pane", b"-t", b"%6"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_select_pane_unzoomed() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"select-pane", b"-t", b"%0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_pipe_pane_replace() -> PreparedCase {
    let (mut engine, mut now, _, _, _) = build_rich_multi_session();
    open_pipe(&mut engine, PaneId::new(0), &mut now, 621);
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"pipe-pane", b"-t", b"%0", b"cat"]),
        half2: Half2Kind::OpenPipe { pid: 622 },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_send_keys() -> PreparedCase {
    let (engine, now, _, _, _) = build_rich_multi_session();
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"send-keys", b"-t", b"%0", b"a", b"b", b"c"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_new_session_a_control_client() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    open_popup(&mut rich.engine, rich.term1, &mut rich.now);
    zoom_window(&mut rich.engine, &mut rich.now, b"s1:0.%6");
    rich.now += 1;
    let caller = connect_client(
        &mut rich.engine,
        rich.now,
        b"ctrl_caller",
        b"",
        ClientKind::Control,
        None,
        120,
        40,
    );
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(caller),
        args: vec_args(&[b"new-session", b"-A", b"-D", b"-s", b"s1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_attach_session_control_client() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    open_popup(&mut rich.engine, rich.term1, &mut rich.now);
    zoom_window(&mut rich.engine, &mut rich.now, b"s1:0.%7");
    rich.now += 1;
    let caller = connect_client(
        &mut rich.engine,
        rich.now,
        b"ctrl_caller",
        b"",
        ClientKind::Control,
        None,
        120,
        40,
    );
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(caller),
        args: vec_args(&[b"attach-session", b"-d", b"-t", b"s1:0.%6"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_switch_client_control_client() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    disconnect_all(&mut rich.engine, &[rich.term1], &mut rich.now);
    let _p9 = spawn_pane(
        &mut rich.engine,
        &mut rich.now,
        19,
        &[b"new-session", b"-d", b"-s", b"s2", b"cat"],
    );
    let _p10 = spawn_pane(
        &mut rich.engine,
        &mut rich.now,
        20,
        &[b"split-window", b"-t", b"s2:0", b"cat"],
    );
    zoom_window(&mut rich.engine, &mut rich.now, b"s2:0.%10");
    let mut scratch = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"set-option", b"-t", b"s1", b"destroy-unattached", b"on"],
        &mut scratch,
    );
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl1),
        args: vec_args(&[b"switch-client", b"-t", b"s2:0.%9"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_split_control_client() -> PreparedCase {
    let rich = build_rich_multi_session_full();
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"split-window", b"-t", b"s0:0.%0", b"cat"]),
        half2: Half2Kind::StartPane {
            pid: 507,
            cleanup: Half2Cleanup::None,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_kill_pane_control_client() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    open_pipe(&mut rich.engine, PaneId::new(1), &mut rich.now, 630);
    zoom_window(&mut rich.engine, &mut rich.now, b"s0:0.%1");
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"kill-pane", b"-t", b"%1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

const HELD_RENAME_NAMES: &[&[u8]] = &[b"h1", b"h2", b"h3"];
const DETACHED_HELD_RENAME_NAMES: &[&[u8]] = &[
    b"d0", b"d1", b"d2", b"d3", b"d4", b"d5", b"d6", b"d7", b"d8", b"d9",
];

fn find_control_begin_tail(out: &Output, client: ClientId) -> Option<Vec<u8>> {
    out.requests()
        .iter()
        .find_map(|r| control_guard_suffix(r, client, b"%begin ").map(<[u8]>::to_vec))
}

fn collect_held_window_renames(
    engine: &mut Engine,
    now: &mut u64,
    held_client: ClientId,
    session_name: &[u8],
    rename_target: &[u8],
    names: &[&[u8]],
) -> Vec<Vec<u8>> {
    let sid = engine
        .state()
        .session_by_name(session_name)
        .expect("session exists");
    let wid = engine
        .state()
        .window_link(sid, 0)
        .expect("window 0 exists")
        .window;
    let mut held_lines = Vec::with_capacity(names.len());
    for &name in names {
        let mut out = Output::new();
        *now += 1;
        submit_cli(
            engine,
            *now,
            &[b"rename-window", b"-t", rename_target, name],
            &mut out,
        );
        assert!(
            !out.requests().iter().any(|r| matches!(
                r.kind,
                RequestKind::ClientBytes { client, .. } if client == held_client
            )),
            "rename notification must be held while control guard is open"
        );
        let mut line = format!("%window-renamed @{} ", wid.raw()).into_bytes();
        line.extend_from_slice(name);
        held_lines.push(line);
    }
    held_lines
}

fn park_waiting_control_client(
    engine: &mut Engine,
    now: &mut u64,
    ctrl: ClientId,
    session_name: &[u8],
    split_target: &[u8],
    rename_target: &[u8],
    exit_kind: DetachedExitKind,
) -> DetachedWaitingExpect {
    let mut setup_out = Output::new();
    *now += 1;
    engine.submit(
        *now,
        Input::Command {
            client: Some(ctrl),
            caller: Caller::empty(),
            arguments: &[b"split-window", b"-t", split_target, b"cat"],
        },
        &mut setup_out,
    );
    let begin_tail =
        find_control_begin_tail(&setup_out, ctrl).expect("waiting control client opened guard");
    let _ = find_half2_request(
        &setup_out,
        Half2Kind::StartPane {
            pid: 0,
            cleanup: Half2Cleanup::None,
        },
    );
    let held_lines = collect_held_window_renames(
        engine,
        now,
        ctrl,
        session_name,
        rename_target,
        DETACHED_HELD_RENAME_NAMES,
    );
    DetachedWaitingExpect {
        client: ctrl,
        begin_tail,
        held_lines,
        exit_kind,
    }
}

fn case_attach_session_d_waiting_ctrl() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    open_popup(&mut rich.engine, rich.term1, &mut rich.now);
    let expect = park_waiting_control_client(
        &mut rich.engine,
        &mut rich.now,
        rich.ctrl1,
        b"s1",
        b"s1:0.%6",
        b"s1:0",
        DetachedExitKind::Detach,
    );
    rich.now += 1;
    let caller = connect_client(
        &mut rich.engine,
        rich.now,
        b"caller_wait_d",
        b"/dev/pts/5",
        ClientKind::Terminal,
        None,
        120,
        40,
    );
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(caller),
        args: vec_args(&[b"attach-session", b"-d", b"-t", b"s1:0.%6"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: Some(expect),
        surviving_waiting: None,
    }
}

fn case_new_session_a_d_waiting_ctrl() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    open_popup(&mut rich.engine, rich.term1, &mut rich.now);
    let expect = park_waiting_control_client(
        &mut rich.engine,
        &mut rich.now,
        rich.ctrl1,
        b"s1",
        b"s1:0.%6",
        b"s1:0",
        DetachedExitKind::Detach,
    );
    rich.now += 1;
    let caller = connect_client(
        &mut rich.engine,
        rich.now,
        b"ctrl_caller_wait",
        b"",
        ClientKind::Control,
        None,
        120,
        40,
    );
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(caller),
        args: vec_args(&[b"new-session", b"-A", b"-D", b"-s", b"s1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: Some(expect),
        surviving_waiting: None,
    }
}

fn case_kill_session_waiting_ctrl() -> PreparedCase {
    let mut now = 1_000u64;
    let mut engine = setup_single_session_engine(&mut now);
    now += 1;
    let ctrl = connect_client(
        &mut engine,
        now,
        b"ctrl_kill_wait",
        b"",
        ClientKind::Control,
        Some(SessionId::new(0)),
        80,
        24,
    );
    let expect = park_waiting_control_client(
        &mut engine,
        &mut now,
        ctrl,
        b"s0",
        b"s0:0.%0",
        b"s0:0",
        DetachedExitKind::End,
    );
    PreparedCase {
        engine,
        now,
        client: None,
        args: vec_args(&[b"kill-session", b"-t", b"s0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: Some(expect),
        surviving_waiting: None,
    }
}

fn case_split_control_client_held_notes() -> PreparedCase {
    let rich = build_rich_multi_session_full();
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"split-window", b"-t", b"s0:0.%0", b"cat"]),
        half2: Half2Kind::StartPaneWithHeldNotes {
            pid: 508,
            renames: HELD_RENAME_NAMES,
            emission: Half2OwnEmission::EmitsOrdinary,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn set_default_shell_bash(engine: &mut Engine, now: &mut u64) {
    let mut out = Output::new();
    *now += 1;
    submit_cli(
        engine,
        *now,
        &[b"set-option", b"-g", b"default-shell", b"/bin/bash"],
        &mut out,
    );
    let req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CheckExecutable { .. }).then_some(r.id))
        .expect("set-option default-shell asks CheckExecutable");
    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: req,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut out,
    );
    assert!(
        !out.replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
}

fn case_display_popup_ctrl_check_exec_held_notes() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    set_default_shell_bash(&mut rich.engine, &mut rich.now);
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"display-popup", b"-c", b"/dev/pts/1", b"cat"]),
        half2: Half2Kind::CheckExecutableWithHeldNotes {
            renames: HELD_RENAME_NAMES,
            cleanup: Half2Cleanup::RemovePopupRedraw { client: rich.term0 },
            next_wait: Half2NextWait::OpenPopup { client: rich.term0 },
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_display_popup_ctrl_open_popup_held_notes() -> PreparedCase {
    let rich = build_rich_multi_session_full();
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"display-popup", b"-c", b"/dev/pts/1", b"cat"]),
        half2: Half2Kind::OpenPopupWithHeldNotes {
            renames: HELD_RENAME_NAMES,
            popup_client: rich.term0,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_new_window_ctrl_check_exec_held_notes() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    set_default_shell_bash(&mut rich.engine, &mut rich.now);
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"new-window", b"-t", b"s0", b"cat"]),
        half2: Half2Kind::CheckExecutableWithHeldNotes {
            renames: HELD_RENAME_NAMES,
            cleanup: Half2Cleanup::None,
            next_wait: Half2NextWait::StartPane,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_new_window_ctrl_start_pane_held_notes() -> PreparedCase {
    let rich = build_rich_multi_session_full();
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"new-window", b"-t", b"s0", b"cat"]),
        half2: Half2Kind::StartPaneWithHeldNotes {
            pid: 509,
            renames: HELD_RENAME_NAMES,
            emission: Half2OwnEmission::EmitsOrdinary,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_new_session_ctrl_check_exec_held_notes() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    set_default_shell_bash(&mut rich.engine, &mut rich.now);
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"new-session", b"-d", b"-s", b"s2", b"cat"]),
        half2: Half2Kind::CheckExecutableWithHeldNotes {
            renames: HELD_RENAME_NAMES,
            cleanup: Half2Cleanup::None,
            next_wait: Half2NextWait::StartPane,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_new_session_ctrl_start_pane_held_notes() -> PreparedCase {
    let rich = build_rich_multi_session_full();
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"new-session", b"-d", b"-s", b"s2", b"cat"]),
        half2: Half2Kind::StartPaneWithHeldNotes {
            pid: 510,
            renames: HELD_RENAME_NAMES,
            emission: Half2OwnEmission::EmitsOrdinary,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_respawn_pane_ctrl_held_notes() -> PreparedCase {
    let rich = build_rich_multi_session_full();
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"respawn-pane", b"-k", b"-t", b"%1", b"cat"]),
        half2: Half2Kind::StartPaneWithHeldNotes {
            pid: 511,
            renames: HELD_RENAME_NAMES,
            emission: Half2OwnEmission::ZeroOwn,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_respawn_window_ctrl_held_notes() -> PreparedCase {
    let rich = build_rich_multi_session_full();
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"respawn-window", b"-k", b"-t", b"s0:0", b"cat"]),
        half2: Half2Kind::StartPaneWithHeldNotes {
            pid: 512,
            renames: HELD_RENAME_NAMES,
            emission: Half2OwnEmission::ZeroOwn,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn case_pipe_pane_ctrl_held_notes() -> PreparedCase {
    let rich = build_rich_multi_session_full();
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"pipe-pane", b"-t", b"%0", b"cat"]),
        half2: Half2Kind::OpenPipeWithHeldNotes {
            pid: 625,
            renames: HELD_RENAME_NAMES,
        },
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

fn park_many_held_renames_on_s0(rich: &mut RichMultiSession, count: usize) {
    let mut setup_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl0),
            caller: Caller::empty(),
            arguments: &[b"split-window", b"-t", b"s0:0.%0", b"cat"],
        },
        &mut setup_out,
    );
    assert!(find_control_begin_tail(&setup_out, rich.ctrl0).is_some());
    let _ = find_half2_request(
        &setup_out,
        Half2Kind::StartPane {
            pid: 0,
            cleanup: Half2Cleanup::None,
        },
    );
    let owned: Vec<Vec<u8>> = (0..count)
        .map(|idx| format!("sv{idx}").into_bytes())
        .collect();
    let refs: Vec<&[u8]> = owned.iter().map(Vec::as_slice).collect();
    let held = collect_held_window_renames(
        &mut rich.engine,
        &mut rich.now,
        rich.ctrl0,
        b"s0",
        b"s0:0",
        &refs,
    );
    assert_eq!(held.len(), count);
}

fn case_kill_session_surviving_waiting_ctrl() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    park_many_held_renames_on_s0(&mut rich, 50);
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: None,
        args: vec_args(&[b"kill-session", b"-t", b"s1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: Some(SurvivingWaitingExpect {
            client: rich.ctrl0,
            session: SessionId::new(0),
            expected_client_end_free: 3,
        }),
    }
}

fn case_kill_session_all_surviving_waiting_ctrl() -> PreparedCase {
    let mut rich = build_rich_multi_session_full();
    park_many_held_renames_on_s0(&mut rich, 50);
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: None,
        args: vec_args(&[b"kill-session", b"-a", b"-t", b"s0"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: Some(SurvivingWaitingExpect {
            client: rich.ctrl0,
            session: SessionId::new(0),
            expected_client_end_free: 3,
        }),
    }
}

fn case_select_window_control_client() -> PreparedCase {
    let rich = build_rich_multi_session_full();
    PreparedCase {
        engine: rich.engine,
        now: rich.now,
        client: Some(rich.ctrl0),
        args: vec_args(&[b"select-window", b"-t", b"s0:1"]),
        half2: Half2Kind::None,
        fact_pane: None,
        detached_waiting: None,
        surviving_waiting: None,
    }
}

const CLI_LIMIT_ERROR_LOG: &[u8] = b"message: output request limit reached";
const CTRL0_LIMIT_ERROR_LOG: &[u8] = b"ctrl0 message: output request limit reached";

const SWEEP_CASES: &[SweepCase] = &[
    SweepCase {
        name: "split-window plain",
        refusal_exception: RefusalException::None,
        command_log: b"command: split-window -t \"s0:0.%0\" cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_split_plain,
    },
    SweepCase {
        name: "split-window zoomed-while-waiting",
        refusal_exception: RefusalException::None,
        command_log: b"command: split-window -t \"s0:0.%0\" cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_split_zoomed_while_waiting,
    },
    SweepCase {
        name: "split-window -Z target zoomed",
        refusal_exception: RefusalException::None,
        command_log: b"command: split-window -Z -t \"s0:0.%1\" cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_split_z_target_zoomed,
    },
    SweepCase {
        name: "split-window -b",
        refusal_exception: RefusalException::None,
        command_log: b"command: split-window -b -t \"s0:0.%0\" cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_split_b,
    },
    SweepCase {
        name: "split-window -f",
        refusal_exception: RefusalException::None,
        command_log: b"command: split-window -f -t \"s0:0.%0\" cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_split_f,
    },
    SweepCase {
        name: "kill-pane",
        refusal_exception: RefusalException::None,
        command_log: b"command: kill-pane -t \"%1\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_kill_pane,
    },
    SweepCase {
        name: "kill-pane last-in-session",
        refusal_exception: RefusalException::None,
        command_log: b"command: kill-pane -t \"%6\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_kill_pane_last_in_session,
    },
    SweepCase {
        name: "kill-pane -a",
        refusal_exception: RefusalException::None,
        command_log: b"command: kill-pane -a -t \"%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_kill_pane_all,
    },
    SweepCase {
        name: "kill-window",
        refusal_exception: RefusalException::None,
        command_log: b"command: kill-window -t s1:0",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_kill_window,
    },
    SweepCase {
        name: "kill-window -a",
        refusal_exception: RefusalException::None,
        command_log: b"command: kill-window -a -t s0:0",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_kill_window_all,
    },
    SweepCase {
        name: "kill-session",
        refusal_exception: RefusalException::None,
        command_log: b"command: kill-session -t s1",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_kill_session,
    },
    SweepCase {
        name: "new-session -A -D",
        refusal_exception: RefusalException::None,
        command_log: b"caller command: new-session -AD -s s1",
        error_log: b"caller message: output request limit reached",
        build: case_new_session_a_d,
    },
    SweepCase {
        name: "new-session -A -X",
        refusal_exception: RefusalException::None,
        command_log: b"caller command: new-session -AX -s s1",
        error_log: b"caller message: output request limit reached",
        build: case_new_session_a_x,
    },
    SweepCase {
        name: "new-session -A destroy-unattached",
        refusal_exception: RefusalException::AttachedTerminalStatusMessage,
        command_log: b"term1 command: new-session -A -s s2",
        error_log: b"term1 message: Output request limit reached",
        build: case_new_session_a_destroy_unattached,
    },
    SweepCase {
        name: "attach-session -d",
        refusal_exception: RefusalException::None,
        command_log: b"caller command: attach-session -d -t \"s1:0.%6\"",
        error_log: b"caller message: output request limit reached",
        build: case_attach_session_d,
    },
    SweepCase {
        name: "attach-session -x",
        refusal_exception: RefusalException::None,
        command_log: b"caller command: attach-session -x -t \"s1:0.%6\"",
        error_log: b"caller message: output request limit reached",
        build: case_attach_session_x,
    },
    SweepCase {
        name: "attach-session destroy-unattached",
        refusal_exception: RefusalException::AttachedTerminalStatusMessage,
        command_log: b"term1 command: attach-session -t \"s2:0.%9\"",
        error_log: b"term1 message: Output request limit reached",
        build: case_attach_session_destroy_unattached,
    },
    SweepCase {
        name: "switch-client",
        refusal_exception: RefusalException::None,
        command_log: b"command: switch-client -c term1 -t \"s2:0.%9\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_switch_client,
    },
    SweepCase {
        name: "select-pane",
        refusal_exception: RefusalException::None,
        command_log: b"command: select-pane -t \"%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_select_pane,
    },
    SweepCase {
        name: "select-pane unzoomed",
        refusal_exception: RefusalException::None,
        command_log: b"command: select-pane -t \"%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_select_pane_unzoomed,
    },
    SweepCase {
        name: "select-window",
        refusal_exception: RefusalException::None,
        command_log: b"command: select-window -t s0:1",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_select_window,
    },
    SweepCase {
        name: "resize-pane",
        refusal_exception: RefusalException::None,
        command_log: b"command: resize-pane -D 3 -t \"%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_resize_pane,
    },
    SweepCase {
        name: "resize-pane -Z",
        refusal_exception: RefusalException::None,
        command_log: b"command: resize-pane -Z -t \"%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_resize_pane_z,
    },
    SweepCase {
        name: "resize-window",
        refusal_exception: RefusalException::None,
        command_log: b"command: resize-window -t s0:0 -x 110 -y 32",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_resize_window,
    },
    SweepCase {
        name: "break-pane",
        refusal_exception: RefusalException::None,
        command_log: b"command: break-pane -s \"%1\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_break_pane,
    },
    SweepCase {
        name: "join-pane",
        refusal_exception: RefusalException::None,
        command_log: b"command: join-pane -s \"s0:1.%3\" -t \"s0:0.%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_join_pane,
    },
    SweepCase {
        name: "move-pane",
        refusal_exception: RefusalException::None,
        command_log: b"command: move-pane -s \"s0:1.%3\" -t \"s0:0.%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_move_pane,
    },
    SweepCase {
        name: "swap-pane",
        refusal_exception: RefusalException::None,
        command_log: b"command: swap-pane -s \"s0:1.%3\" -t \"s0:0.%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_swap_pane,
    },
    SweepCase {
        name: "move-window",
        refusal_exception: RefusalException::None,
        command_log: b"command: move-window -s s0:1 -t s1:5",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_move_window,
    },
    SweepCase {
        name: "unlink-window",
        refusal_exception: RefusalException::None,
        command_log: b"command: unlink-window -k -t s0:1",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_unlink_window,
    },
    SweepCase {
        name: "link-window",
        refusal_exception: RefusalException::None,
        command_log: b"command: link-window -s s0:0 -t s1:5",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_link_window,
    },
    SweepCase {
        name: "swap-window",
        refusal_exception: RefusalException::None,
        command_log: b"command: swap-window -s s0:0 -t s1:0",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_swap_window,
    },
    SweepCase {
        name: "select-layout",
        refusal_exception: RefusalException::None,
        command_log: b"command: select-layout -t s0:0 even-horizontal",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_select_layout,
    },
    SweepCase {
        name: "next-layout",
        refusal_exception: RefusalException::None,
        command_log: b"command: next-layout -t s0:0",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_next_layout,
    },
    SweepCase {
        name: "rotate-window",
        refusal_exception: RefusalException::None,
        command_log: b"command: rotate-window -t s0:0",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_rotate_window,
    },
    SweepCase {
        name: "respawn-pane",
        refusal_exception: RefusalException::None,
        command_log: b"command: respawn-pane -k -t \"%1\" cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_respawn_pane,
    },
    SweepCase {
        name: "respawn-window",
        refusal_exception: RefusalException::None,
        command_log: b"command: respawn-window -k -t s0:0 cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_respawn_window,
    },
    SweepCase {
        name: "display-popup",
        refusal_exception: RefusalException::None,
        command_log: b"command: display-popup -c /dev/pts/1 cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_display_popup,
    },
    SweepCase {
        name: "display-panes",
        refusal_exception: RefusalException::None,
        command_log: b"command: display-panes -t /dev/pts/1",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_display_panes,
    },
    SweepCase {
        name: "display-menu",
        refusal_exception: RefusalException::None,
        command_log: b"command: display-menu -c /dev/pts/1 -t \"%0\" Item i \"set-option -g @m 1\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_display_menu,
    },
    SweepCase {
        name: "choose-tree",
        refusal_exception: RefusalException::None,
        command_log: b"command: choose-tree -Z -t \"%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_choose_tree,
    },
    SweepCase {
        name: "choose-tree async",
        refusal_exception: RefusalException::None,
        command_log: b"command: choose-tree -Z -F \"#{pane_id}:#{history_all_bytes}\" -t \"%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_choose_tree_async,
    },
    SweepCase {
        name: "clear-history with modes",
        refusal_exception: RefusalException::None,
        command_log: b"command: clear-history -t \"%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_clear_history_with_modes,
    },
    SweepCase {
        name: "pipe-pane open",
        refusal_exception: RefusalException::None,
        command_log: b"command: pipe-pane -t \"%0\" cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_pipe_pane_open,
    },
    SweepCase {
        name: "pipe-pane replace",
        refusal_exception: RefusalException::None,
        command_log: b"command: pipe-pane -t \"%0\" cat",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_pipe_pane_replace,
    },
    SweepCase {
        name: "pipe-pane close",
        refusal_exception: RefusalException::None,
        command_log: b"command: pipe-pane -t \"%0\"",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_pipe_pane_close,
    },
    SweepCase {
        name: "send-keys",
        refusal_exception: RefusalException::None,
        command_log: b"command: send-keys -t \"%0\" a b c",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_send_keys,
    },
    SweepCase {
        name: "new-session -A control client",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl_caller command: new-session -AD -s s1",
        error_log: b"ctrl_caller message: output request limit reached",
        build: case_new_session_a_control_client,
    },
    SweepCase {
        name: "attach-session control client",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl_caller command: attach-session -d -t \"s1:0.%6\"",
        error_log: b"ctrl_caller message: output request limit reached",
        build: case_attach_session_control_client,
    },
    SweepCase {
        name: "switch-client control client",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl1 command: switch-client -t \"s2:0.%9\"",
        error_log: b"ctrl1 message: output request limit reached",
        build: case_switch_client_control_client,
    },
    SweepCase {
        name: "split-window control client",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: split-window -t \"s0:0.%0\" cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_split_control_client,
    },
    SweepCase {
        name: "split-window control client held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: split-window -t \"s0:0.%0\" cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_split_control_client_held_notes,
    },
    SweepCase {
        name: "kill-pane control client",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: kill-pane -t \"%1\"",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_kill_pane_control_client,
    },
    SweepCase {
        name: "select-window control client",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: select-window -t s0:1",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_select_window_control_client,
    },
    SweepCase {
        name: "attach-session -d detaches waiting control client",
        refusal_exception: RefusalException::None,
        command_log: b"caller_wait_d command: attach-session -d -t \"s1:0.%6\"",
        error_log: b"caller_wait_d message: output request limit reached",
        build: case_attach_session_d_waiting_ctrl,
    },
    SweepCase {
        name: "new-session -A -D detaches waiting control client",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl_caller_wait command: new-session -AD -s s1",
        error_log: b"ctrl_caller_wait message: output request limit reached",
        build: case_new_session_a_d_waiting_ctrl,
    },
    SweepCase {
        name: "kill-session ends waiting control client",
        refusal_exception: RefusalException::None,
        command_log: b"command: kill-session -t s0",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_kill_session_waiting_ctrl,
    },
    SweepCase {
        name: "display-popup control client check-executable held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: display-popup -c /dev/pts/1 cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_display_popup_ctrl_check_exec_held_notes,
    },
    SweepCase {
        name: "display-popup control client open-popup held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: display-popup -c /dev/pts/1 cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_display_popup_ctrl_open_popup_held_notes,
    },
    SweepCase {
        name: "new-window control client check-executable held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: new-window -t s0 cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_new_window_ctrl_check_exec_held_notes,
    },
    SweepCase {
        name: "new-window control client start-pane held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: new-window -t s0 cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_new_window_ctrl_start_pane_held_notes,
    },
    SweepCase {
        name: "new-session control client check-executable held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: new-session -d -s s2 cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_new_session_ctrl_check_exec_held_notes,
    },
    SweepCase {
        name: "new-session control client start-pane held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: new-session -d -s s2 cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_new_session_ctrl_start_pane_held_notes,
    },
    SweepCase {
        name: "respawn-pane control client held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: respawn-pane -k -t \"%1\" cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_respawn_pane_ctrl_held_notes,
    },
    SweepCase {
        name: "respawn-window control client held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: respawn-window -k -t s0:0 cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_respawn_window_ctrl_held_notes,
    },
    SweepCase {
        name: "pipe-pane control client held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: pipe-pane -t \"%0\" cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_pipe_pane_ctrl_held_notes,
    },
    SweepCase {
        name: "kill-session with waiting control client on surviving session",
        refusal_exception: RefusalException::None,
        command_log: b"command: kill-session -t s1",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_kill_session_surviving_waiting_ctrl,
    },
    SweepCase {
        name: "kill-session -a with waiting control client on kept session",
        refusal_exception: RefusalException::None,
        command_log: b"command: kill-session -a -t s0",
        error_log: CLI_LIMIT_ERROR_LOG,
        build: case_kill_session_all_surviving_waiting_ctrl,
    },
];

fn is_limit_reply(out: &Output, replies_before: usize) -> bool {
    let slice = &out.replies()[replies_before..];
    slice.len() == 1
        && matches!(
            &slice[0].kind,
            ReplyKind::Error { message } if message == b"output request limit reached"
        )
}

fn control_guard_suffix<'a>(
    req: &'a Request,
    expected_client: ClientId,
    prefix: &[u8],
) -> Option<&'a [u8]> {
    match &req.kind {
        RequestKind::ClientBytes {
            client,
            kind: ClientBytesKind::Control,
            data,
        } if *client == expected_client => data.strip_prefix(prefix),
        _ => None,
    }
}

struct StepCheckContext<'a> {
    label: &'a str,
    half: StepHalf,
    room_kind: RoomKind,
    free: usize,
    now_ms: u64,
    client: Option<ClientId>,
    command_log: &'a [u8],
    error_log: &'a [u8],
    exception: RefusalException,
    half2_cleanup: Half2Cleanup,
    before: &'a StateSnapshot,
    after: &'a StateSnapshot,
    reqs_before: usize,
    replies_before: usize,
    half2_begin_tail: Option<&'a [u8]>,
    half2_held_notes: &'a [Vec<u8>],
    half2_started_pane: Option<PaneId>,
}

fn is_pre_guard_control_refusal(ctx: &StepCheckContext<'_>) -> bool {
    ctx.half == StepHalf::Half1
        && ctx.exception == RefusalException::ControlGuard
        && ctx.room_kind == RoomKind::Ordinary
        && ctx.free < 2
}

fn append_expected_refusal_log(ctx: &StepCheckContext<'_>, expected: &mut StateSnapshot) {
    if is_pre_guard_control_refusal(ctx) {
        return;
    }
    let mut next_num = ctx
        .before
        .message_log
        .last()
        .map_or(0, |entry| entry.number.wrapping_add(1));
    if ctx.half == StepHalf::Half1 {
        expected.message_log.push(MessageLogSnapshot {
            number: next_num,
            time_ms: ctx.now_ms,
            text: ctx.command_log.to_vec(),
        });
        next_num = next_num.wrapping_add(1);
    }
    expected.message_log.push(MessageLogSnapshot {
        number: next_num,
        time_ms: ctx.now_ms,
        text: ctx.error_log.to_vec(),
    });
}

fn check_refusal_state(ctx: &StepCheckContext<'_>) -> Result<(), String> {
    let mut expected = ctx.before.clone();
    if ctx.exception == RefusalException::AttachedTerminalStatusMessage {
        let cid = ctx.client.expect("attached terminal has client id");
        let client_snap = expected
            .clients
            .iter_mut()
            .find(|c| c.id == cid)
            .ok_or_else(|| {
                format!(
                    "{} free={}: missing client {cid} in snapshot",
                    ctx.label, ctx.free
                )
            })?;
        client_snap.frozen = true;
        client_snap.message = Some(b"Output request limit reached".to_vec());
        let msg_deadline = ctx
            .now_ms
            .saturating_add(u64::from(DEFAULT_DISPLAY_TIME_MS));
        expected.deadline = Some(
            expected
                .deadline
                .map_or(msg_deadline, |prev| prev.min(msg_deadline)),
        );
    }
    match ctx.half2_cleanup {
        Half2Cleanup::None => {}
        Half2Cleanup::RemovePopupRedraw { client } | Half2Cleanup::CloseOpenedPopup { client } => {
            let client_snap = expected
                .clients
                .iter_mut()
                .find(|c| c.id == client)
                .ok_or_else(|| {
                    format!(
                        "{} free={}: missing popup client {client} in snapshot",
                        ctx.label, ctx.free
                    )
                })?;
            client_snap.has_popup = false;
        }
    }
    append_expected_refusal_log(ctx, &mut expected);
    if ctx.after != &expected {
        return Err(format!(
            "{} free={}: refusal mutated state unexpectedly (log_before={} log_after={} expected_log={})",
            ctx.label,
            ctx.free,
            ctx.before.message_log.len(),
            ctx.after.message_log.len(),
            expected.message_log.len(),
        ));
    }
    Ok(())
}

fn check_attached_terminal_refusal(
    ctx: &StepCheckContext<'_>,
    cid: ClientId,
    out: &mut Output,
    templates: &mut RoomTemplates,
) -> Result<(), String> {
    check_refusal_state(ctx)?;
    let added = &out.requests()[ctx.reqs_before..];
    if ctx.room_kind == RoomKind::Ordinary && ctx.free == 0 {
        if !added.is_empty()
            || out.dropped_requests() != 1
            || out.differences() != [Difference::new("limit.engine.output")]
        {
            return Err(format!(
                "{} free={}: expected 0 added, 1 drop, limit.engine.output; got added={} dropped={} diffs={:?}",
                ctx.label,
                ctx.free,
                added.len(),
                out.dropped_requests(),
                out.differences()
            ));
        }
        return templates
            .probe_ordinary_remaining(out, 0)
            .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free));
    }
    let one_message = added.len() == 1
        && matches!(
            &added[0].kind,
            RequestKind::ClientMessage {
                client,
                message,
                delay_ms: DEFAULT_DISPLAY_TIME_MS,
                ignore_keys: false,
                ignore_styles: true,
            } if *client == cid && message == b"Output request limit reached"
        );
    if !one_message || out.dropped_requests() != 0 || !out.differences().is_empty() {
        return Err(format!(
            "{} free={}: expected 1 ClientMessage(delay_ms={DEFAULT_DISPLAY_TIME_MS}) and 0 drops; got added={:?} dropped={} diffs={:?}",
            ctx.label,
            ctx.free,
            added,
            out.dropped_requests(),
            out.differences()
        ));
    }
    match ctx.room_kind {
        RoomKind::Ordinary => templates
            .probe_ordinary_remaining(out, ctx.free - 1)
            .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free)),
        RoomKind::ClientEnd => templates
            .probe_client_end_remaining(out, ctx.free)
            .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free)),
    }
}

fn check_half1_guard_tail(tail: &[u8], now_ms: u64) -> bool {
    let expected_prefix = format!("{} ", now_ms / 1_000);
    let Some(rest) = tail.strip_prefix(expected_prefix.as_bytes()) else {
        return false;
    };
    let Some(number) = rest.strip_suffix(b" 0") else {
        return false;
    };
    !number.is_empty() && number.iter().all(u8::is_ascii_digit)
}

fn check_control_half1_refusal(
    ctx: &StepCheckContext<'_>,
    cid: ClientId,
    out: &mut Output,
    templates: &mut RoomTemplates,
) -> Result<(), String> {
    let added = &out.requests()[ctx.reqs_before..];
    if ctx.room_kind == RoomKind::Ordinary && ctx.free < 2 {
        if !added.is_empty() || out.dropped_requests() != 0 || !out.differences().is_empty() {
            return Err(format!(
                "{} free={}: control half1 refusal before guard had added={:?} dropped={} diffs={:?}",
                ctx.label,
                ctx.free,
                added,
                out.dropped_requests(),
                out.differences()
            ));
        }
        return templates
            .probe_ordinary_remaining(out, ctx.free)
            .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free));
    }
    let ok_guard = added.len() == 2
        && control_guard_suffix(&added[0], cid, b"%begin ")
            .zip(control_guard_suffix(&added[1], cid, b"%error "))
            .is_some_and(|(begin_tail, err_tail)| {
                begin_tail == err_tail && check_half1_guard_tail(begin_tail, ctx.now_ms)
            });
    if !ok_guard || out.dropped_requests() != 0 || !out.differences().is_empty() {
        return Err(format!(
            "{} free={}: control half1 refusal had unexpected emissions added={:?} dropped={} diffs={:?}",
            ctx.label,
            ctx.free,
            added,
            out.dropped_requests(),
            out.differences()
        ));
    }
    match ctx.room_kind {
        RoomKind::Ordinary => templates
            .probe_ordinary_remaining(out, ctx.free - 2)
            .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free)),
        RoomKind::ClientEnd => templates
            .probe_client_end_remaining(out, ctx.free)
            .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free)),
    }
}

fn is_control_bytes(req: &Request, expected_client: ClientId, expected_data: &[u8]) -> bool {
    matches!(
        &req.kind,
        RequestKind::ClientBytes {
            client,
            kind: ClientBytesKind::Control,
            data,
        } if *client == expected_client && data.as_slice() == expected_data
    )
}

fn half2_cleanup_requests(ctx: &StepCheckContext<'_>) -> Vec<RequestKind> {
    let mut requests = match ctx.half2_cleanup {
        Half2Cleanup::None => Vec::new(),
        Half2Cleanup::RemovePopupRedraw { client } => vec![RequestKind::RedrawClient {
            client,
            scope: RedrawScope::All,
        }],
        Half2Cleanup::CloseOpenedPopup { client } => vec![
            RequestKind::ClosePopup { client },
            RequestKind::RedrawClient {
                client,
                scope: RedrawScope::All,
            },
        ],
    };
    if let Some(pane) = ctx.half2_started_pane
        && ctx.before.panes.iter().all(|snapshot| snapshot.id != pane)
    {
        requests.push(RequestKind::ClosePane { pane });
    }
    requests
}

fn check_control_half2_refusal(
    ctx: &StepCheckContext<'_>,
    cid: ClientId,
    out: &mut Output,
    templates: &mut RoomTemplates,
) -> Result<(), String> {
    let expected_tail = ctx
        .half2_begin_tail
        .ok_or_else(|| format!("{} free={}: missing half1 begin tail", ctx.label, ctx.free))?;
    let cleanup_reqs = half2_cleanup_requests(ctx);
    let held = ctx.half2_held_notes;
    let (emitted_cleanup, emitted_held, ordinary_used) = match ctx.room_kind {
        RoomKind::Ordinary if ctx.free == 0 => (0, 0, 0),
        RoomKind::Ordinary => {
            let avail = ctx.free - 1;
            let emit_clean = cleanup_reqs.len().min(avail);
            let emit_held = held.len().min(avail - emit_clean);
            (emit_clean, emit_held, 1 + emit_clean + emit_held)
        }
        RoomKind::ClientEnd => (cleanup_reqs.len(), held.len(), 0),
    };
    let dropped_total = (cleanup_reqs.len() - emitted_cleanup) + (held.len() - emitted_held);
    let expected_drops = u32::try_from(dropped_total).expect("drop count fits u32");
    let added = &out.requests()[ctx.reqs_before..];
    let guard_ok = added.len() == emitted_cleanup + 1 + emitted_held
        && cleanup_reqs[..emitted_cleanup]
            .iter()
            .enumerate()
            .all(|(idx, kind)| added[idx].kind == *kind)
        && control_guard_suffix(&added[emitted_cleanup], cid, b"%error ") == Some(expected_tail)
        && held[..emitted_held]
            .iter()
            .enumerate()
            .all(|(idx, line)| is_control_bytes(&added[emitted_cleanup + 1 + idx], cid, line));
    let expected_diffs: &[Difference] = if expected_drops > 0 {
        &[Difference::new("limit.engine.output")]
    } else {
        &[]
    };
    if !guard_ok || out.dropped_requests() != expected_drops || out.differences() != expected_diffs
    {
        return Err(format!(
            "{} free={}: control half2 refusal expected {} cleanup, {} held, {} drops; got added={:?} dropped={} diffs={:?}",
            ctx.label,
            ctx.free,
            emitted_cleanup,
            emitted_held,
            expected_drops,
            added,
            out.dropped_requests(),
            out.differences()
        ));
    }
    match ctx.room_kind {
        RoomKind::Ordinary => templates
            .probe_ordinary_remaining(out, ctx.free - ordinary_used)
            .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free)),
        RoomKind::ClientEnd => templates
            .probe_client_end_remaining(out, ctx.free)
            .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free)),
    }
}

fn check_control_client_refusal(
    ctx: &StepCheckContext<'_>,
    cid: ClientId,
    out: &mut Output,
    templates: &mut RoomTemplates,
) -> Result<(), String> {
    check_refusal_state(ctx)?;
    match ctx.half {
        StepHalf::Half1 => check_control_half1_refusal(ctx, cid, out, templates),
        StepHalf::Half2 => check_control_half2_refusal(ctx, cid, out, templates),
    }
}

fn check_refusal_outcome(
    ctx: &StepCheckContext<'_>,
    out: &mut Output,
    templates: &mut RoomTemplates,
) -> Result<(), String> {
    match ctx.exception {
        RefusalException::AttachedTerminalStatusMessage => {
            let cid = ctx.client.expect("attached terminal has client id");
            check_attached_terminal_refusal(ctx, cid, out, templates)
        }
        RefusalException::ControlGuard => {
            let cid = ctx.client.expect("control client has client id");
            check_control_client_refusal(ctx, cid, out, templates)
        }
        RefusalException::None => {
            check_refusal_state(ctx)?;
            let cleanup_reqs = half2_cleanup_requests(ctx);
            let emitted = match ctx.room_kind {
                RoomKind::Ordinary => cleanup_reqs.len().min(ctx.free),
                RoomKind::ClientEnd => cleanup_reqs.len(),
            };
            let expected_drops =
                u32::try_from(cleanup_reqs.len() - emitted).expect("drop count fits u32");
            let expected_diffs: &[Difference] = if expected_drops > 0 {
                &[Difference::new("limit.engine.output")]
            } else {
                &[]
            };
            let added = &out.requests()[ctx.reqs_before..];
            let added_matches = added.len() == emitted
                && cleanup_reqs[..emitted]
                    .iter()
                    .enumerate()
                    .all(|(idx, kind)| added[idx].kind == *kind);
            if !added_matches
                || out.dropped_requests() != expected_drops
                || out.differences() != expected_diffs
            {
                return Err(format!(
                    "{} free={}: refused with unexpected emissions added={:?} dropped={} diffs={:?} expected_cleanup={:?}",
                    ctx.label,
                    ctx.free,
                    added,
                    out.dropped_requests(),
                    out.differences(),
                    cleanup_reqs,
                ));
            }
            if !cleanup_reqs.is_empty() {
                match ctx.room_kind {
                    RoomKind::Ordinary => templates
                        .probe_ordinary_remaining(out, ctx.free - emitted)
                        .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free))?,
                    RoomKind::ClientEnd => templates
                        .probe_client_end_remaining(out, ctx.free)
                        .map_err(|err| format!("{} free={}: {err}", ctx.label, ctx.free))?,
                }
            }
            Ok(())
        }
    }
}

fn check_step_outcome(
    ctx: &StepCheckContext<'_>,
    out: &mut Output,
    engine: &Engine,
    templates: &mut RoomTemplates,
) -> Result<bool, String> {
    let is_control_client = ctx.client.is_some_and(|cid| {
        engine
            .client_details(cid)
            .is_some_and(|d| d.flags.contains(ClientFlags::CONTROL))
    });
    let is_attached_terminal = ctx.client.is_some_and(|cid| {
        !is_control_client
            && ctx
                .before
                .clients
                .iter()
                .find(|c| c.id == cid)
                .and_then(|c| c.session)
                .is_some()
    });
    assert_eq!(
        ctx.exception == RefusalException::AttachedTerminalStatusMessage,
        is_attached_terminal,
        "{}: refusal_exception table entry must match attached-terminal client state",
        ctx.label
    );
    assert_eq!(
        ctx.exception == RefusalException::ControlGuard,
        is_control_client,
        "{}: refusal_exception table entry must match control client state",
        ctx.label
    );
    if is_limit_reply(out, ctx.replies_before) {
        check_refusal_outcome(ctx, out, templates)?;
        engine.check_invariants().map_err(|e| {
            format!(
                "{} free={}: invariant failed on refusal: {e:?}",
                ctx.label, ctx.free
            )
        })?;
        return Ok(false);
    }
    if out.dropped_requests() != 0 {
        return Err(format!(
            "{} free={}: succeeded with dropped_requests={} added={} replies={:?}",
            ctx.label,
            ctx.free,
            out.dropped_requests(),
            out.requests().len() - ctx.reqs_before,
            &out.replies()[ctx.replies_before..],
        ));
    }
    engine.check_invariants().map_err(|e| {
        format!(
            "{} free={}: invariant failed on success: {e:?}",
            ctx.label, ctx.free
        )
    })?;
    Ok(true)
}

fn check_detached_waiting_success(
    tag: &str,
    free: usize,
    expect: &DetachedWaitingExpect,
    added: &[Request],
) -> Result<(), String> {
    let mut ctrl_lines = Vec::new();
    let mut exit_req_seen = false;
    for req in added {
        match &req.kind {
            RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data,
            } if *client == expect.client => {
                if exit_req_seen {
                    return Err(format!(
                        "{tag} free={free}: control line emitted after client exit request"
                    ));
                }
                ctrl_lines.push(data.as_slice());
            }
            RequestKind::DetachClient { client, .. }
                if *client == expect.client && expect.exit_kind == DetachedExitKind::Detach =>
            {
                exit_req_seen = true;
            }
            RequestKind::EndClient { client, .. }
                if *client == expect.client && expect.exit_kind == DetachedExitKind::End =>
            {
                exit_req_seen = true;
            }
            _ => {}
        }
    }
    let mut expected_lines: Vec<Vec<u8>> = Vec::with_capacity(expect.held_lines.len() + 2);
    let mut err_line = b"%error ".to_vec();
    err_line.extend_from_slice(&expect.begin_tail);
    expected_lines.push(err_line);
    expected_lines.extend(expect.held_lines.iter().cloned());
    expected_lines.push(b"%exit".to_vec());
    let expected_refs: Vec<&[u8]> = expected_lines.iter().map(Vec::as_slice).collect();
    if !exit_req_seen || ctrl_lines != expected_refs {
        return Err(format!(
            "{tag} free={free}: detached waiting client expected lines={expected_refs:?} exit_req=true; got lines={ctrl_lines:?} exit_req={exit_req_seen}"
        ));
    }
    Ok(())
}

fn check_surviving_waiting_success(
    tag: &str,
    room_kind: RoomKind,
    free: usize,
    expect: &SurvivingWaitingExpect,
    after: &StateSnapshot,
) -> Result<(), String> {
    let alive = after
        .clients
        .iter()
        .any(|c| c.id == expect.client && c.session == Some(expect.session));
    if !alive {
        return Err(format!(
            "{tag} free={free}: surviving waiting client {} missing from session {}",
            expect.client, expect.session
        ));
    }
    match room_kind {
        RoomKind::Ordinary if free >= 48 => Err(format!(
            "{tag} free={free}: ordinary room counted held notes of surviving session client"
        )),
        RoomKind::ClientEnd if free != expect.expected_client_end_free => Err(format!(
            "{tag} free={free}: client-end room expected {}; counted non-exiting clients",
            expect.expected_client_end_free
        )),
        _ => Ok(()),
    }
}

fn check_exec_half2_held_success(
    tag: &str,
    room_kind: RoomKind,
    free: usize,
    next_wait: Half2NextWait,
    held_count: usize,
    added: &[Request],
) -> Result<(), String> {
    if room_kind == RoomKind::Ordinary && free <= 1 + held_count {
        return Err(format!(
            "{tag} free={free}: check-executable half2 with {held_count} held notes succeeded too early"
        ));
    }
    let next_ok = added.len() == 1
        && match next_wait {
            Half2NextWait::OpenPopup { client: popup_cid } => {
                matches!(added[0].kind, RequestKind::OpenPopup { client, .. } if client == popup_cid)
            }
            Half2NextWait::StartPane => matches!(added[0].kind, RequestKind::StartPane { .. }),
        };
    if !next_ok {
        return Err(format!(
            "{tag} free={free}: check-executable half2 success expected 1 follow-up wait request; got {added:?}"
        ));
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "verifies held control notifications on half2 completion"
)]
fn check_half2_held_success(
    tag: &str,
    room_kind: RoomKind,
    free: usize,
    half2: Half2Kind,
    client: Option<ClientId>,
    begin_tail: Option<&[u8]>,
    held_notes: &[Vec<u8>],
    added: &[Request],
) -> Result<(), String> {
    if held_notes.is_empty() {
        return Ok(());
    }
    if let Half2Kind::CheckExecutableWithHeldNotes { next_wait, .. } = half2 {
        return check_exec_half2_held_success(
            tag,
            room_kind,
            free,
            next_wait,
            held_notes.len(),
            added,
        );
    }
    let min_ordinary = match half2 {
        Half2Kind::StartPaneWithHeldNotes {
            emission: Half2OwnEmission::EmitsOrdinary,
            ..
        } => 2 + held_notes.len(),
        _ => 1 + held_notes.len(),
    };
    if room_kind == RoomKind::Ordinary && free < min_ordinary {
        return Err(format!(
            "{tag} free={free}: half2 with {} held notifications succeeded too early (min={min_ordinary})",
            held_notes.len()
        ));
    }
    let cid = client.expect("held notifications require control client");
    let tail = begin_tail.expect("held notifications require half1 begin tail");
    let mut expected_suffix: Vec<Vec<u8>> = Vec::with_capacity(1 + held_notes.len());
    let mut end_line = b"%end ".to_vec();
    end_line.extend_from_slice(tail);
    expected_suffix.push(end_line);
    expected_suffix.extend(held_notes.iter().cloned());
    let ctrl_lines: Vec<&[u8]> = added
        .iter()
        .filter_map(|r| match &r.kind {
            RequestKind::ClientBytes {
                client,
                kind: ClientBytesKind::Control,
                data,
            } if *client == cid => Some(data.as_slice()),
            _ => None,
        })
        .collect();
    let expected_refs: Vec<&[u8]> = expected_suffix.iter().map(Vec::as_slice).collect();
    if ctrl_lines.len() < expected_refs.len()
        || ctrl_lines[..expected_refs.len()] != expected_refs[..]
    {
        return Err(format!(
            "{tag} free={free}: half2 success expected leading control lines {expected_refs:?}; got {ctrl_lines:?}"
        ));
    }
    Ok(())
}

fn max_free_for_room(room_kind: RoomKind) -> usize {
    match room_kind {
        RoomKind::Ordinary => 48,
        RoomKind::ClientEnd => 12,
    }
}

fn output_for_room(templates: &mut RoomTemplates, room_kind: RoomKind, free: usize) -> Output {
    match room_kind {
        RoomKind::Ordinary => templates.ordinary_with_free(free),
        RoomKind::ClientEnd => templates.client_end_with_free(free),
    }
}

fn sweep_half1(
    case: &SweepCase,
    templates: &mut RoomTemplates,
    room_kind: RoomKind,
    errors: &mut Vec<String>,
) -> usize {
    let max_free = max_free_for_room(room_kind);
    let mut swept = 0usize;
    let mut succeeded_at = None;
    let tag = format!("{} [h1 {:?}]", case.name, room_kind);
    for free in 0..=max_free {
        let mut prepared = (case.build)();
        let before = snapshot_state(&prepared.engine);
        let mut out = output_for_room(templates, room_kind, free);
        let reqs_before = out.requests().len();
        let replies_before = out.replies().len();
        let arg_refs: Vec<&[u8]> = prepared.args.iter().map(Vec::as_slice).collect();
        prepared.now += 1;
        prepared.engine.submit(
            prepared.now,
            Input::Command {
                client: prepared.client,
                caller: Caller::empty(),
                arguments: &arg_refs,
            },
            &mut out,
        );
        let after = snapshot_state(&prepared.engine);
        swept += 1;
        let check = StepCheckContext {
            label: &tag,
            half: StepHalf::Half1,
            room_kind,
            free,
            now_ms: prepared.now,
            client: prepared.client,
            command_log: case.command_log,
            error_log: case.error_log,
            exception: case.refusal_exception,
            half2_cleanup: Half2Cleanup::None,
            before: &before,
            after: &after,
            reqs_before,
            replies_before,
            half2_begin_tail: None,
            half2_held_notes: &[],
            half2_started_pane: None,
        };
        match check_step_outcome(&check, &mut out, &prepared.engine, templates) {
            Ok(true) => {
                let got_entry = after.message_log.get(before.message_log.len());
                let expected_num = before
                    .message_log
                    .last()
                    .map_or(0, |entry| entry.number.wrapping_add(1));
                let expected_entry = MessageLogSnapshot {
                    number: expected_num,
                    time_ms: prepared.now,
                    text: case.command_log.to_vec(),
                };
                if got_entry != Some(&expected_entry) {
                    errors.push(format!(
                        "{tag} free={free}: success command log expected {expected_entry:?}, got {got_entry:?}"
                    ));
                    break;
                }
                if let Some(ref expect) = prepared.detached_waiting
                    && let Err(msg) = check_detached_waiting_success(
                        &tag,
                        free,
                        expect,
                        &out.requests()[reqs_before..],
                    )
                {
                    errors.push(msg);
                    break;
                }
                if let Some(ref expect) = prepared.surviving_waiting
                    && let Err(msg) =
                        check_surviving_waiting_success(&tag, room_kind, free, expect, &after)
                {
                    errors.push(msg);
                    break;
                }
                succeeded_at = Some(free);
                break;
            }
            Ok(false) => {}
            Err(msg) => {
                errors.push(msg);
                break;
            }
        }
    }
    if succeeded_at.is_none() && !errors.iter().any(|e| e.starts_with(&tag)) {
        errors.push(format!("{tag}: never succeeded up to free={max_free}"));
    }
    swept
}

fn find_half2_request(out: &Output, kind: Half2Kind) -> RequestId {
    out.requests()
        .iter()
        .find_map(|r| match (&r.kind, kind) {
            (
                RequestKind::StartPane { .. },
                Half2Kind::StartPane { .. }
                | Half2Kind::StartPaneZoomedWhileWaiting { .. }
                | Half2Kind::StartPaneWithHeldNotes { .. },
            )
            | (
                RequestKind::CheckExecutable { .. },
                Half2Kind::CheckExecutableWithHeldNotes { .. },
            )
            | (
                RequestKind::OpenPopup { .. },
                Half2Kind::OpenPopup | Half2Kind::OpenPopupWithHeldNotes { .. },
            )
            | (
                RequestKind::OpenPanePipe { .. },
                Half2Kind::OpenPipe { .. } | Half2Kind::OpenPipeWithHeldNotes { .. },
            )
            | (RequestKind::ClearPaneHistory { .. }, Half2Kind::ClearHistory)
            | (RequestKind::QueryPaneFacts { .. }, Half2Kind::PaneFacts) => Some(r.id),
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!(
                "expected waited request for half2, got {:?}",
                out.requests()
            )
        })
}

fn submit_half2_completion(
    engine: &mut Engine,
    now: u64,
    req_id: RequestId,
    kind: Half2Kind,
    fact_pane: Option<PaneId>,
    out: &mut Output,
) {
    match kind {
        Half2Kind::StartPane { pid, .. }
        | Half2Kind::StartPaneZoomedWhileWaiting { pid, .. }
        | Half2Kind::StartPaneWithHeldNotes { pid, .. } => {
            engine.submit(
                now,
                Input::Completion {
                    request: req_id,
                    outcome: CompletionOutcome::Started { pid },
                },
                out,
            );
        }
        Half2Kind::CheckExecutableWithHeldNotes { .. } => {
            engine.submit(
                now,
                Input::Completion {
                    request: req_id,
                    outcome: CompletionOutcome::ExecutableChecked {
                        executable: ExecutableCheck::Executable,
                    },
                },
                out,
            );
        }
        Half2Kind::OpenPopup | Half2Kind::OpenPopupWithHeldNotes { .. } => {
            engine.submit(
                now,
                Input::Completion {
                    request: req_id,
                    outcome: CompletionOutcome::PopupOpened,
                },
                out,
            );
        }
        Half2Kind::OpenPipe { pid } | Half2Kind::OpenPipeWithHeldNotes { pid, .. } => {
            engine.submit(
                now,
                Input::Completion {
                    request: req_id,
                    outcome: CompletionOutcome::PipeOpened { pid },
                },
                out,
            );
        }
        Half2Kind::ClearHistory => {
            engine.submit(
                now,
                Input::Completion {
                    request: req_id,
                    outcome: CompletionOutcome::PaneHistoryCleared,
                },
                out,
            );
        }
        Half2Kind::PaneFacts => {
            let pane = fact_pane.unwrap();
            let answers = [PaneFactAnswer {
                query: PaneFactQueryRef {
                    pane,
                    kind: PaneFactQueryKindRef::HistoryAllBytes,
                },
                value: PaneFactAnswerValue::Bytes(b"42"),
            }];
            engine.submit(
                now,
                Input::Completion {
                    request: req_id,
                    outcome: CompletionOutcome::PaneFacts { answers: &answers },
                },
                out,
            );
        }
        Half2Kind::None => unreachable!(),
    }
}

const fn half2_cleanup_kind(kind: Half2Kind) -> Half2Cleanup {
    match kind {
        Half2Kind::StartPane { cleanup, .. }
        | Half2Kind::CheckExecutableWithHeldNotes { cleanup, .. } => cleanup,
        Half2Kind::OpenPopupWithHeldNotes { popup_client, .. } => Half2Cleanup::CloseOpenedPopup {
            client: popup_client,
        },
        Half2Kind::None
        | Half2Kind::StartPaneZoomedWhileWaiting { .. }
        | Half2Kind::StartPaneWithHeldNotes { .. }
        | Half2Kind::OpenPopup
        | Half2Kind::OpenPipe { .. }
        | Half2Kind::OpenPipeWithHeldNotes { .. }
        | Half2Kind::ClearHistory
        | Half2Kind::PaneFacts => Half2Cleanup::None,
    }
}

struct PreparedHalf2 {
    prepared: PreparedCase,
    req_id: RequestId,
    begin_tail: Option<Vec<u8>>,
    held_notes: Vec<Vec<u8>>,
    started_pane: Option<PaneId>,
}

fn prepare_half2(case: &SweepCase) -> PreparedHalf2 {
    let mut prepared = (case.build)();
    let mut setup_out = Output::new();
    let arg_refs: Vec<&[u8]> = prepared.args.iter().map(Vec::as_slice).collect();
    prepared.now += 1;
    prepared.engine.submit(
        prepared.now,
        Input::Command {
            client: prepared.client,
            caller: Caller::empty(),
            arguments: &arg_refs,
        },
        &mut setup_out,
    );
    let req_id = find_half2_request(&setup_out, prepared.half2);
    let started_pane = setup_out
        .requests()
        .iter()
        .find_map(|request| match request.kind {
            RequestKind::StartPane { pane, .. } if request.id == req_id => Some(pane),
            _ => None,
        });
    let begin_tail = prepared
        .client
        .and_then(|cid| find_control_begin_tail(&setup_out, cid));
    let mut held_notes = Vec::new();
    match prepared.half2 {
        Half2Kind::StartPaneZoomedWhileWaiting { zoom_client, .. } => {
            let mut scratch = Output::new();
            prepared.now += 1;
            prepared.engine.submit(
                prepared.now,
                Input::Command {
                    client: Some(zoom_client),
                    caller: Caller::empty(),
                    arguments: &[b"resize-pane", b"-Z", b"-t", b"s0:0.%0"],
                },
                &mut scratch,
            );
            assert!(prepared.engine.state().window_is_zoomed(WindowId::new(0)));
        }
        Half2Kind::StartPaneWithHeldNotes { renames, .. }
        | Half2Kind::CheckExecutableWithHeldNotes { renames, .. }
        | Half2Kind::OpenPopupWithHeldNotes { renames, .. }
        | Half2Kind::OpenPipeWithHeldNotes { renames, .. } => {
            let cid = prepared.client.expect("held notes case has control client");
            held_notes = collect_held_window_renames(
                &mut prepared.engine,
                &mut prepared.now,
                cid,
                b"s0",
                b"s0:0",
                renames,
            );
        }
        Half2Kind::None
        | Half2Kind::StartPane { .. }
        | Half2Kind::OpenPopup
        | Half2Kind::OpenPipe { .. }
        | Half2Kind::ClearHistory
        | Half2Kind::PaneFacts => {}
    }
    PreparedHalf2 {
        prepared,
        req_id,
        begin_tail,
        held_notes,
        started_pane,
    }
}

fn sweep_half2(
    case: &SweepCase,
    templates: &mut RoomTemplates,
    room_kind: RoomKind,
    errors: &mut Vec<String>,
) -> usize {
    let max_free = max_free_for_room(room_kind);
    let mut swept = 0usize;
    let mut succeeded_at = None;
    let tag = format!("{} [h2 {:?}]", case.name, room_kind);
    for free in 0..=max_free {
        let mut h2 = prepare_half2(case);
        let before = snapshot_state(&h2.prepared.engine);
        let mut out = output_for_room(templates, room_kind, free);
        let reqs_before = out.requests().len();
        let replies_before = out.replies().len();
        h2.prepared.now += 1;
        submit_half2_completion(
            &mut h2.prepared.engine,
            h2.prepared.now,
            h2.req_id,
            h2.prepared.half2,
            h2.prepared.fact_pane,
            &mut out,
        );
        let after = snapshot_state(&h2.prepared.engine);
        swept += 1;
        let check = StepCheckContext {
            label: &tag,
            half: StepHalf::Half2,
            room_kind,
            free,
            now_ms: h2.prepared.now,
            client: h2.prepared.client,
            command_log: case.command_log,
            error_log: case.error_log,
            exception: case.refusal_exception,
            half2_cleanup: half2_cleanup_kind(h2.prepared.half2),
            before: &before,
            after: &after,
            reqs_before,
            replies_before,
            half2_begin_tail: h2.begin_tail.as_deref(),
            half2_held_notes: &h2.held_notes,
            half2_started_pane: h2.started_pane,
        };
        match check_step_outcome(&check, &mut out, &h2.prepared.engine, templates) {
            Ok(true) => {
                if let Err(msg) = check_half2_held_success(
                    &tag,
                    room_kind,
                    free,
                    h2.prepared.half2,
                    h2.prepared.client,
                    h2.begin_tail.as_deref(),
                    &h2.held_notes,
                    &out.requests()[reqs_before..],
                ) {
                    errors.push(msg);
                    break;
                }
                succeeded_at = Some(free);
                break;
            }
            Ok(false) => {}
            Err(msg) => {
                errors.push(msg);
                break;
            }
        }
    }
    if succeeded_at.is_none() && !errors.iter().any(|e| e.starts_with(&tag)) {
        errors.push(format!("{tag}: never succeeded up to free={max_free}"));
    }
    swept
}

#[test]
fn table_driven_room_sweep_covers_ordinary_and_client_end_rooms() {
    assert!(!LEFT_OUT_BY_DESIGN.is_empty());
    for entry in LEFT_OUT_BY_DESIGN {
        assert!(!entry.command.is_empty() && !entry.reason.is_empty());
    }
    let mut templates = RoomTemplates::new();
    let mut errors = Vec::new();
    let mut total_levels = 0usize;
    for case in SWEEP_CASES {
        let probe = (case.build)();
        let has_half2 = !matches!(probe.half2, Half2Kind::None);
        drop(probe);

        total_levels += sweep_half1(case, &mut templates, RoomKind::Ordinary, &mut errors);
        total_levels += sweep_half1(case, &mut templates, RoomKind::ClientEnd, &mut errors);
        if has_half2 {
            total_levels += sweep_half2(case, &mut templates, RoomKind::Ordinary, &mut errors);
            total_levels += sweep_half2(case, &mut templates, RoomKind::ClientEnd, &mut errors);
        }
    }
    assert!(total_levels > 100);
    assert!(
        errors.is_empty(),
        "room sweep failures ({} of {} cases, {} levels swept):\n{}",
        errors.len(),
        SWEEP_CASES.len(),
        total_levels,
        errors.join("\n")
    );
    println!(
        "room_sweep: {} cases, {} levels swept",
        SWEEP_CASES.len(),
        total_levels
    );
}

fn set_message_limit(engine: &mut Engine, now: &mut u64, value: &[u8]) {
    let mut out = Output::new();
    *now += 1;
    submit_cli(
        engine,
        *now,
        &[b"set-option", b"-s", b"message-limit", value],
        &mut out,
    );
    assert!(
        !out.replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
}

fn collect_log_entries(engine: &Engine) -> Vec<MessageLogSnapshot> {
    engine
        .message_log()
        .map(|entry| MessageLogSnapshot {
            number: entry.number,
            time_ms: entry.time_ms,
            text: entry.text.to_vec(),
        })
        .collect()
}

fn check_refusal_log_limit_two(templates: &mut RoomTemplates) {
    let mut rich = build_rich_multi_session_full();
    set_message_limit(&mut rich.engine, &mut rich.now, b"2");
    let last_before = collect_log_entries(&rich.engine).last().unwrap().number;
    let mut out = templates.ordinary_with_free(0);
    let replies_before = out.replies().len();
    rich.now += 1;
    let t_h1 = rich.now;
    submit_cli(
        &mut rich.engine,
        t_h1,
        &[b"kill-session", b"-t", b"s1"],
        &mut out,
    );
    assert!(is_limit_reply(&out, replies_before));
    assert_eq!(
        collect_log_entries(&rich.engine),
        vec![
            MessageLogSnapshot {
                number: last_before + 1,
                time_ms: t_h1,
                text: b"command: kill-session -t s1".to_vec(),
            },
            MessageLogSnapshot {
                number: last_before + 2,
                time_ms: t_h1,
                text: b"message: output request limit reached".to_vec(),
            },
        ]
    );

    let mut h2 = prepare_half2(&SweepCase {
        name: "split-window control client held notifications",
        refusal_exception: RefusalException::ControlGuard,
        command_log: b"ctrl0 command: split-window -t \"s0:0.%0\" cat",
        error_log: CTRL0_LIMIT_ERROR_LOG,
        build: case_split_control_client_held_notes,
    });
    set_message_limit(&mut h2.prepared.engine, &mut h2.prepared.now, b"2");
    let before_h2 = collect_log_entries(&h2.prepared.engine);
    let prev_entry = before_h2.last().unwrap().clone();
    let mut out = templates.ordinary_with_free(0);
    let replies_before = out.replies().len();
    h2.prepared.now += 1;
    let t_h2 = h2.prepared.now;
    submit_half2_completion(
        &mut h2.prepared.engine,
        t_h2,
        h2.req_id,
        h2.prepared.half2,
        h2.prepared.fact_pane,
        &mut out,
    );
    assert!(is_limit_reply(&out, replies_before));
    assert_eq!(
        collect_log_entries(&h2.prepared.engine),
        vec![
            prev_entry.clone(),
            MessageLogSnapshot {
                number: prev_entry.number + 1,
                time_ms: t_h2,
                text: b"ctrl0 message: output request limit reached".to_vec(),
            },
        ]
    );
}

fn check_refusal_log_limit_zero(templates: &mut RoomTemplates) {
    let mut rich = build_rich_multi_session_full();
    set_message_limit(&mut rich.engine, &mut rich.now, b"0");
    let mut out = templates.ordinary_with_free(0);
    let replies_before = out.replies().len();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"kill-session", b"-t", b"s1"],
        &mut out,
    );
    assert!(is_limit_reply(&out, replies_before));
    assert!(collect_log_entries(&rich.engine).is_empty());
    assert!(out.differences().is_empty());
}

fn check_refusal_log_max_bound(templates: &mut RoomTemplates) {
    let mut rich_max = build_rich_multi_session_full();
    set_message_limit(&mut rich_max.engine, &mut rich_max.now, b"2000");
    let mut scratch = Output::new();
    while rich_max.engine.message_log().count() < MESSAGE_LOG_MAX {
        scratch.clear();
        rich_max.now += 1;
        submit_cli(
            &mut rich_max.engine,
            rich_max.now,
            &[b"display-message", b"-p", b"fill"],
            &mut scratch,
        );
    }
    let before_max = collect_log_entries(&rich_max.engine);
    assert_eq!(before_max.len(), MESSAGE_LOG_MAX);
    let first_num = before_max[0].number;
    let last_num = before_max[MESSAGE_LOG_MAX - 1].number;
    let mut out = templates.ordinary_with_free(0);
    let replies_before = out.replies().len();
    rich_max.now += 1;
    let t_max = rich_max.now;
    submit_cli(
        &mut rich_max.engine,
        t_max,
        &[b"kill-session", b"-t", b"s1"],
        &mut out,
    );
    assert!(is_limit_reply(&out, replies_before));
    assert!(
        out.differences()
            .contains(&Difference::new("limit.clients.message-log"))
    );
    let after_max = collect_log_entries(&rich_max.engine);
    assert_eq!(after_max.len(), MESSAGE_LOG_MAX);
    assert_eq!(after_max[0].number, first_num + 2);
    assert_eq!(
        after_max[MESSAGE_LOG_MAX - 2..],
        [
            MessageLogSnapshot {
                number: last_num + 1,
                time_ms: t_max,
                text: b"command: kill-session -t s1".to_vec(),
            },
            MessageLogSnapshot {
                number: last_num + 2,
                time_ms: t_max,
                text: b"message: output request limit reached".to_vec(),
            },
        ]
    );
}

#[test]
fn refusal_message_log_respects_message_limit_and_max_bound() {
    let mut templates = RoomTemplates::new();
    check_refusal_log_limit_two(&mut templates);
    check_refusal_log_limit_zero(&mut templates);
    check_refusal_log_max_bound(&mut templates);
}

#[derive(Clone, Copy)]
enum ClosedPopupWaitKind {
    OpenPopup,
    CheckExecutable,
}

fn prepare_closed_popup_with_held_notes(
    kind: ClosedPopupWaitKind,
) -> (RichMultiSession, RequestId, Vec<u8>, Vec<Vec<u8>>) {
    let mut rich = build_rich_multi_session_full();
    if matches!(kind, ClosedPopupWaitKind::CheckExecutable) {
        set_default_shell_bash(&mut rich.engine, &mut rich.now);
    }
    let mut setup_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl0),
            caller: Caller::empty(),
            arguments: &[b"display-popup", b"-c", b"/dev/pts/1", b"cat"],
        },
        &mut setup_out,
    );
    let begin_tail = find_control_begin_tail(&setup_out, rich.ctrl0)
        .expect("control client opened guard for display-popup");
    let req_id = setup_out
        .requests()
        .iter()
        .find_map(|req| match (&req.kind, &kind) {
            (RequestKind::OpenPopup { client, .. }, ClosedPopupWaitKind::OpenPopup)
                if *client == rich.term0 =>
            {
                Some(req.id)
            }
            (RequestKind::CheckExecutable { .. }, ClosedPopupWaitKind::CheckExecutable) => {
                Some(req.id)
            }
            _ => None,
        })
        .expect("display-popup emitted waited request");
    let mut close_out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"display-popup", b"-C", b"-c", b"/dev/pts/1"],
        &mut close_out,
    );
    assert!(
        !rich
            .engine
            .client_details(rich.term0)
            .expect("term0 exists")
            .has_popup
    );
    let held_notes = collect_held_window_renames(
        &mut rich.engine,
        &mut rich.now,
        rich.ctrl0,
        b"s0",
        b"s0:0",
        HELD_RENAME_NAMES,
    );
    (rich, req_id, begin_tail, held_notes)
}

fn assert_closed_popup_release(
    templates: &mut RoomTemplates,
    kind: ClosedPopupWaitKind,
    free: usize,
) {
    let (mut rich, req_id, begin_tail, held_notes) = prepare_closed_popup_with_held_notes(kind);
    let before = snapshot_state(&rich.engine);
    let mut out = templates.ordinary_with_free(free);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    let outcome = match kind {
        ClosedPopupWaitKind::OpenPopup => CompletionOutcome::PopupOpened,
        ClosedPopupWaitKind::CheckExecutable => CompletionOutcome::ExecutableChecked {
            executable: ExecutableCheck::Executable,
        },
    };
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome,
        },
        &mut out,
    );
    let after = snapshot_state(&rich.engine);
    assert_eq!(after, before);
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(new_replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    let emitted_held = free.saturating_sub(1).min(held_notes.len());
    let expected_drops =
        u32::try_from(held_notes.len() - emitted_held).expect("drop count fits u32");
    let added = &out.requests()[reqs_before..];
    assert_eq!(added.len(), 1 + emitted_held);
    assert_eq!(
        control_guard_suffix(&added[0], rich.ctrl0, b"%end "),
        Some(begin_tail.as_slice())
    );
    for (idx, expected_line) in held_notes[..emitted_held].iter().enumerate() {
        assert!(is_control_bytes(&added[1 + idx], rich.ctrl0, expected_line));
    }
    assert_eq!(out.dropped_requests(), expected_drops);
    let expected_diffs: &[Difference] = if expected_drops > 0 {
        &[Difference::new("limit.engine.output")]
    } else {
        &[]
    };
    assert_eq!(out.differences(), expected_diffs);
    rich.engine.check_invariants().unwrap();
}

#[test]
fn closed_popup_late_open_releases_without_room_refusal() {
    let mut templates = RoomTemplates::new();
    for free in 0..=4 {
        assert_closed_popup_release(&mut templates, ClosedPopupWaitKind::OpenPopup, free);
    }
    assert_closed_popup_release(&mut templates, ClosedPopupWaitKind::CheckExecutable, 0);
    assert_closed_popup_release(&mut templates, ClosedPopupWaitKind::CheckExecutable, 4);
}

fn build_kill_session_filter_engine() -> (Engine, u64, ClientId, ClientId, ClientId) {
    let mut now = 1_000u64;
    let mut engine = setup_single_session_engine(&mut now);
    let _p1 = spawn_pane(
        &mut engine,
        &mut now,
        11,
        &[b"new-session", b"-d", b"-s", b"s1", b"cat"],
    );
    let _p2 = spawn_pane(
        &mut engine,
        &mut now,
        12,
        &[b"new-session", b"-d", b"-s", b"s2", b"cat"],
    );
    now += 1;
    let term1 = connect_client(
        &mut engine,
        now,
        b"term1",
        b"/dev/pts/1",
        ClientKind::Terminal,
        Some(SessionId::new(1)),
        80,
        24,
    );
    now += 1;
    let ctrl1 = connect_client(
        &mut engine,
        now,
        b"ctrl1",
        b"",
        ClientKind::Control,
        Some(SessionId::new(1)),
        80,
        24,
    );
    now += 1;
    let term2 = connect_client(
        &mut engine,
        now,
        b"term2",
        b"/dev/pts/2",
        ClientKind::Terminal,
        Some(SessionId::new(2)),
        80,
        24,
    );
    (engine, now, term1, ctrl1, term2)
}

fn build_kill_window_filter_engine() -> (Engine, u64, ClientId, ClientId, ClientId) {
    let mut now = 1_000u64;
    let mut engine = setup_single_session_engine(&mut now);
    let _p1 = spawn_pane(
        &mut engine,
        &mut now,
        11,
        &[b"new-window", b"-d", b"-t", b"s0", b"-n", b"w1", b"cat"],
    );
    let _p2 = spawn_pane(
        &mut engine,
        &mut now,
        12,
        &[b"new-window", b"-d", b"-t", b"s0", b"-n", b"w2", b"cat"],
    );
    let _p3 = spawn_pane(
        &mut engine,
        &mut now,
        13,
        &[b"new-session", b"-d", b"-s", b"s1", b"cat"],
    );
    let _p4 = spawn_pane(
        &mut engine,
        &mut now,
        14,
        &[b"new-session", b"-d", b"-s", b"s2", b"cat"],
    );
    let mut scratch = Output::new();
    for args in [
        &[b"link-window".as_slice(), b"-s", b"s0:1", b"-t", b"s1:1"][..],
        &[b"kill-window", b"-t", b"s1:0"],
        &[b"link-window", b"-s", b"s0:2", b"-t", b"s2:1"],
        &[b"kill-window", b"-t", b"s2:0"],
    ] {
        now += 1;
        submit_cli(&mut engine, now, args, &mut scratch);
    }
    now += 1;
    let term1 = connect_client(
        &mut engine,
        now,
        b"term1",
        b"/dev/pts/1",
        ClientKind::Terminal,
        Some(SessionId::new(1)),
        80,
        24,
    );
    now += 1;
    let ctrl1 = connect_client(
        &mut engine,
        now,
        b"ctrl1",
        b"",
        ClientKind::Control,
        Some(SessionId::new(1)),
        80,
        24,
    );
    now += 1;
    let term2 = connect_client(
        &mut engine,
        now,
        b"term2",
        b"/dev/pts/2",
        ClientKind::Terminal,
        Some(SessionId::new(2)),
        80,
        24,
    );
    (engine, now, term1, ctrl1, term2)
}

fn assert_filter_upper_bound(
    templates: &mut RoomTemplates,
    build: fn() -> (Engine, u64, ClientId, ClientId, ClientId),
    args: &[&[u8]],
    room_kind: RoomKind,
    exact_threshold: usize,
) {
    let (mut engine, mut now, term1, ctrl1, term2) = build();
    let mut out = output_for_room(templates, room_kind, exact_threshold - 1);
    let replies_before = out.replies().len();
    now += 1;
    submit_cli(&mut engine, now, args, &mut out);
    assert!(is_limit_reply(&out, replies_before));
    assert_eq!(out.dropped_requests(), 0);
    assert!(engine.state().session_by_name(b"s2").is_some());
    assert!(engine.state().client(term2).is_some());

    let (mut engine, mut now, _, _, _) = build();
    let mut out = output_for_room(templates, room_kind, exact_threshold);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    now += 1;
    submit_cli(&mut engine, now, args, &mut out);
    assert!(!is_limit_reply(&out, replies_before));
    assert_eq!(out.dropped_requests(), 0);
    assert!(engine.state().session_by_name(b"s0").is_some());
    assert!(engine.state().session_by_name(b"s1").is_some());
    assert!(engine.state().session_by_name(b"s2").is_none());
    assert!(engine.state().client(term1).is_some());
    assert!(engine.state().client(ctrl1).is_some());
    assert!(engine.state().client(term2).is_none());
    let ended: Vec<ClientId> = out.requests()[reqs_before..]
        .iter()
        .filter_map(|req| match req.kind {
            RequestKind::EndClient { client, .. } => Some(client),
            _ => None,
        })
        .collect();
    assert_eq!(ended, vec![term2]);
    engine.check_invariants().unwrap();
}

#[test]
fn kill_all_with_filter_uses_pre_filter_upper_bound() {
    let mut templates = RoomTemplates::new();
    let session_args: &[&[u8]] = &[
        b"kill-session",
        b"-a",
        b"-t",
        b"s0",
        b"-f",
        b"#{==:#{session_name},s2}",
    ];
    assert_filter_upper_bound(
        &mut templates,
        build_kill_session_filter_engine,
        session_args,
        RoomKind::ClientEnd,
        4,
    );
    assert_filter_upper_bound(
        &mut templates,
        build_kill_session_filter_engine,
        session_args,
        RoomKind::Ordinary,
        9,
    );
    let window_args: &[&[u8]] = &[
        b"kill-window",
        b"-a",
        b"-t",
        b"s0:0",
        b"-f",
        b"#{==:#{window_name},w2}",
    ];
    assert_filter_upper_bound(
        &mut templates,
        build_kill_window_filter_engine,
        window_args,
        RoomKind::ClientEnd,
        4,
    );
    assert_filter_upper_bound(
        &mut templates,
        build_kill_window_filter_engine,
        window_args,
        RoomKind::Ordinary,
        13,
    );
}

fn prepare_early_unzoom_split_killed_target() -> (RichMultiSession, RequestId, PaneId) {
    let mut rich = build_rich_multi_session_full();
    zoom_window(&mut rich.engine, &mut rich.now, b"s0:0.%0");
    let mut setup_out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"split-window", b"-t", b"s0:0.%1", b"cat"],
        &mut setup_out,
    );
    assert!(!rich.engine.state().window_is_zoomed(WindowId::new(0)));
    let resize_pos = setup_out
        .requests()
        .iter()
        .position(|req| {
            req.kind
                == RequestKind::ResizePane {
                    pane: PaneId::new(0),
                    width: 80,
                    height: 11,
                }
        })
        .expect("split-window emitted early-unzoom ResizePane before StartPane");
    let (start_pos, req_id, started) = setup_out
        .requests()
        .iter()
        .enumerate()
        .find_map(|(idx, req)| match req.kind {
            RequestKind::StartPane { pane, .. } => Some((idx, req.id, pane)),
            _ => None,
        })
        .expect("split-window emitted StartPane");
    assert!(resize_pos < start_pos);
    let mut kill_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl1),
            caller: Caller::empty(),
            arguments: &[b"kill-pane", b"-t", b"s0:0.%1"],
        },
        &mut kill_out,
    );
    assert!(rich.engine.state().pane(PaneId::new(1)).is_none());
    (rich, req_id, started)
}

fn assert_early_unzoom_split_missing_pane(templates: &mut RoomTemplates, free: usize) {
    let (mut rich, req_id, started) = prepare_early_unzoom_split_killed_target();
    let mut expected_state = snapshot_state(&rich.engine);
    let next_log_number = expected_state
        .message_log
        .last()
        .map_or(1, |entry| entry.number + 1);
    let mut out = templates.ordinary_with_free(free);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Started { pid: 505 },
        },
        &mut out,
    );
    expected_state.message_log.push(MessageLogSnapshot {
        number: next_log_number,
        time_ms: rich.now,
        text: b"message: can't find pane: %1".to_vec(),
    });
    assert_eq!(snapshot_state(&rich.engine), expected_state);
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(
        new_replies[0].kind,
        ReplyKind::Error {
            message: b"can't find pane: %1".to_vec(),
        }
    );
    let added: Vec<RequestKind> = out.requests()[reqs_before..]
        .iter()
        .map(|request| request.kind.clone())
        .collect();
    if free == 0 {
        assert_eq!(added, []);
        assert_eq!(out.dropped_requests(), 1);
        assert_eq!(out.differences(), [Difference::new("limit.engine.output")]);
    } else {
        assert_eq!(added, [RequestKind::ClosePane { pane: started }]);
        assert_eq!(out.dropped_requests(), 0);
        assert_eq!(out.differences(), []);
    }
    rich.engine.check_invariants().unwrap();
}

#[test]
fn split_window_early_unzoom_missing_pane_skips_room_refusal() {
    let mut templates = RoomTemplates::new();
    for free in 0..=2 {
        assert_early_unzoom_split_missing_pane(&mut templates, free);
    }
}

struct ControlHalf2Assertion<'a> {
    cid: ClientId,
    begin_tail: &'a [u8],
    guard_prefix: &'a [u8],
    cleanup: &'a [RequestKind],
    held: &'a [Vec<u8>],
    free: usize,
    reqs_before: usize,
}

fn assert_control_half2_emissions(
    out: &mut Output,
    templates: &mut RoomTemplates,
    spec: &ControlHalf2Assertion<'_>,
) {
    let (emit_clean, emit_held, ordinary_used) = if spec.free == 0 {
        (0, 0, 0)
    } else {
        let avail = spec.free - 1;
        let clean = spec.cleanup.len().min(avail);
        let held = spec.held.len().min(avail - clean);
        (clean, held, 1 + clean + held)
    };
    let added = &out.requests()[spec.reqs_before..];
    assert_eq!(added.len(), emit_clean + 1 + emit_held);
    for (idx, kind) in spec.cleanup[..emit_clean].iter().enumerate() {
        assert_eq!(&added[idx].kind, kind);
    }
    assert_eq!(
        control_guard_suffix(&added[emit_clean], spec.cid, spec.guard_prefix),
        Some(spec.begin_tail),
    );
    for (idx, line) in spec.held[..emit_held].iter().enumerate() {
        assert_eq!(
            added[emit_clean + 1 + idx].kind,
            RequestKind::ClientBytes {
                client: spec.cid,
                kind: ClientBytesKind::Control,
                data: line.clone(),
            },
        );
    }
    let expected_drops =
        u32::try_from((spec.cleanup.len() - emit_clean) + (spec.held.len() - emit_held))
            .expect("drop count fits u32");
    assert_eq!(out.dropped_requests(), expected_drops);
    let expected_diffs: &[Difference] = if expected_drops > 0 {
        &[Difference::new("limit.engine.output")]
    } else {
        &[]
    };
    assert_eq!(out.differences(), expected_diffs);
    templates
        .probe_ordinary_remaining(out, spec.free - ordinary_used)
        .unwrap();
}

fn set_session_default_shell(engine: &mut Engine, now: &mut u64, target: &[u8], shell: &[u8]) {
    let mut out = Output::new();
    *now += 1;
    submit_cli(
        engine,
        *now,
        &[b"set-option", b"-t", target, b"default-shell", shell],
        &mut out,
    );
    let req = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CheckExecutable { .. }).then_some(r.id))
        .expect("set-option default-shell asks CheckExecutable");
    out.clear();
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: req,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut out,
    );
    assert!(
        !out.replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
}

fn prepare_split_check_exec_early_unzoom_ctrl(
    target_arg: &[u8],
) -> (RichMultiSession, RequestId, Vec<u8>) {
    let mut rich = build_rich_multi_session_full();
    set_default_shell_bash(&mut rich.engine, &mut rich.now);
    zoom_window(&mut rich.engine, &mut rich.now, b"s0:0.%0");
    let mut setup_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl0),
            caller: Caller::empty(),
            arguments: &[b"split-window", b"-t", target_arg, b"cat"],
        },
        &mut setup_out,
    );
    assert!(!rich.engine.state().window_is_zoomed(WindowId::new(0)));
    let resize_pos = setup_out
        .requests()
        .iter()
        .position(|req| {
            req.kind
                == RequestKind::ResizePane {
                    pane: PaneId::new(0),
                    width: 80,
                    height: 11,
                }
        })
        .expect("split-window emitted early-unzoom ResizePane before CheckExecutable");
    let (check_pos, req_id) = setup_out
        .requests()
        .iter()
        .enumerate()
        .find_map(|(idx, r)| {
            matches!(r.kind, RequestKind::CheckExecutable { .. }).then_some((idx, r.id))
        })
        .expect("split-window emitted CheckExecutable");
    assert!(resize_pos < check_pos);
    let begin_tail =
        find_control_begin_tail(&setup_out, rich.ctrl0).expect("control client opened guard");
    (rich, req_id, begin_tail)
}

const UNZOOM_THREE_PANE_LAYOUT_NOTE: &[u8] =
    b"%layout-change @0 d2e5,80x23,0,0[80x11,0,0,0,80x5,0,12,1,80x5,0,18,2] d2e5,80x23,0,0[80x11,0,0,0,80x5,0,12,1,80x5,0,18,2] *";
const TWO_PANE_LAYOUT_NOTE: &[u8] =
    b"%layout-change @0 1192,80x23,0,0[80x11,0,0,0,80x11,0,12,2] 1192,80x23,0,0[80x11,0,0,0,80x11,0,12,2] *";

fn kill_pane_1_and_collect_held(rich: &mut RichMultiSession) -> Vec<Vec<u8>> {
    let mut kill_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl1),
            caller: Caller::empty(),
            arguments: &[b"kill-pane", b"-t", b"s0:0.%1"],
        },
        &mut kill_out,
    );
    assert!(rich.engine.state().pane(PaneId::new(1)).is_none());
    let mut held = vec![TWO_PANE_LAYOUT_NOTE.to_vec()];
    held.extend(collect_held_window_renames(
        &mut rich.engine,
        &mut rich.now,
        rich.ctrl0,
        b"s0",
        b"s0:0",
        HELD_RENAME_NAMES,
    ));
    held
}

fn assert_split_check_exec_missing_pane(templates: &mut RoomTemplates, free: usize) {
    let (mut rich, req_id, begin_tail) = prepare_split_check_exec_early_unzoom_ctrl(b"s0:0.%1");
    let mut held = vec![UNZOOM_THREE_PANE_LAYOUT_NOTE.to_vec()];
    held.extend(kill_pane_1_and_collect_held(&mut rich));
    let mut expected_state = snapshot_state(&rich.engine);
    let next_log = expected_state
        .message_log
        .last()
        .map_or(1, |entry| entry.number + 1);
    let mut out = templates.ordinary_with_free(free);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut out,
    );
    expected_state.message_log.push(MessageLogSnapshot {
        number: next_log,
        time_ms: rich.now,
        text: b"ctrl0 message: can't find pane: %1".to_vec(),
    });
    assert_eq!(snapshot_state(&rich.engine), expected_state);
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(
        new_replies[0].kind,
        ReplyKind::Error {
            message: b"can't find pane: %1".to_vec(),
        },
    );
    assert_control_half2_emissions(
        &mut out,
        templates,
        &ControlHalf2Assertion {
            cid: rich.ctrl0,
            begin_tail: &begin_tail,
            guard_prefix: b"%error ",
            cleanup: &[],
            held: &held,
            free,
            reqs_before,
        },
    );
    rich.engine.check_invariants().unwrap();
}

#[test]
fn start_split_pane_wait_early_unzoom_missing_pane_skips_room_refusal() {
    let mut templates = RoomTemplates::new();
    for free in 0..=4 {
        assert_split_check_exec_missing_pane(&mut templates, free);
    }
}

#[test]
fn start_split_pane_wait_early_unzoom_room_refusal_emits_resizes() {
    let mut templates = RoomTemplates::new();
    for free in 0..=3 {
        let (mut rich, req_id, begin_tail) = prepare_split_check_exec_early_unzoom_ctrl(b"s0:0.%0");
        let mut held = vec![UNZOOM_THREE_PANE_LAYOUT_NOTE.to_vec()];
        held.extend(collect_held_window_renames(
            &mut rich.engine,
            &mut rich.now,
            rich.ctrl0,
            b"s0",
            b"s0:0",
            HELD_RENAME_NAMES,
        ));
        let mut expected_state = snapshot_state(&rich.engine);
        let next_log = expected_state
            .message_log
            .last()
            .map_or(1, |entry| entry.number + 1);
        let mut out = templates.ordinary_with_free(free);
        let reqs_before = out.requests().len();
        let replies_before = out.replies().len();
        rich.now += 1;
        rich.engine.submit(
            rich.now,
            Input::Completion {
                request: req_id,
                outcome: CompletionOutcome::ExecutableChecked {
                    executable: ExecutableCheck::Executable,
                },
            },
            &mut out,
        );
        expected_state.message_log.push(MessageLogSnapshot {
            number: next_log,
            time_ms: rich.now,
            text: b"ctrl0 message: output request limit reached".to_vec(),
        });
        assert_eq!(snapshot_state(&rich.engine), expected_state);
        let new_replies = &out.replies()[replies_before..];
        assert_eq!(new_replies.len(), 1);
        assert_eq!(
            new_replies[0].kind,
            ReplyKind::Error {
                message: b"output request limit reached".to_vec(),
            },
        );
        assert_control_half2_emissions(
            &mut out,
            &mut templates,
            &ControlHalf2Assertion {
                cid: rich.ctrl0,
                begin_tail: &begin_tail,
                guard_prefix: b"%error ",
                cleanup: &[],
                held: &held,
                free,
                reqs_before,
            },
        );
        rich.engine.check_invariants().unwrap();
    }
}

#[test]
fn with_checked_shell_failed_emits_early_unzoom_resizes() {
    let mut templates = RoomTemplates::new();
    for free in 0..=2 {
        let (mut rich, req_id, begin_tail) = prepare_split_check_exec_early_unzoom_ctrl(b"s0:0.%0");
        let mut expected_state = snapshot_state(&rich.engine);
        let next_log = expected_state
            .message_log
            .last()
            .map_or(1, |entry| entry.number + 1);
        let mut out = templates.ordinary_with_free(free);
        let reqs_before = out.requests().len();
        let replies_before = out.replies().len();
        rich.now += 1;
        rich.engine.submit(
            rich.now,
            Input::Completion {
                request: req_id,
                outcome: CompletionOutcome::Failed {
                    reason: b"shell check failed",
                },
            },
            &mut out,
        );
        expected_state.message_log.push(MessageLogSnapshot {
            number: next_log,
            time_ms: rich.now,
            text: b"ctrl0 message: shell check failed".to_vec(),
        });
        assert_eq!(snapshot_state(&rich.engine), expected_state);
        let new_replies = &out.replies()[replies_before..];
        assert_eq!(new_replies.len(), 1);
        assert_eq!(
            new_replies[0].kind,
            ReplyKind::Error {
                message: b"shell check failed".to_vec(),
            },
        );
        assert_control_half2_emissions(
            &mut out,
            &mut templates,
            &ControlHalf2Assertion {
                cid: rich.ctrl0,
                begin_tail: &begin_tail,
                guard_prefix: b"%error ",
                cleanup: &[],
                held: &[UNZOOM_THREE_PANE_LAYOUT_NOTE.to_vec()],
                free,
                reqs_before,
            },
        );
        rich.engine.check_invariants().unwrap();
    }
}

fn prepare_check_exec_killed_s1(
    args: &[&[u8]],
) -> (RichMultiSession, RequestId, Vec<u8>, Vec<Vec<u8>>) {
    let mut rich = build_rich_multi_session_full();
    set_default_shell_bash(&mut rich.engine, &mut rich.now);
    let mut setup_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl0),
            caller: Caller::empty(),
            arguments: args,
        },
        &mut setup_out,
    );
    let req_id = setup_out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CheckExecutable { .. }).then_some(r.id))
        .expect("command emitted CheckExecutable");
    let begin_tail =
        find_control_begin_tail(&setup_out, rich.ctrl0).expect("control client opened guard");
    let mut kill_out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"kill-session", b"-t", b"s1"],
        &mut kill_out,
    );
    assert!(rich.engine.state().session(SessionId::new(1)).is_none());
    let mut held = vec![
        b"%sessions-changed".to_vec(),
        b"%unlinked-window-close @3".to_vec(),
        b"%unlinked-window-close @4".to_vec(),
        b"%client-detached ctrl1".to_vec(),
        b"%client-detached term1".to_vec(),
    ];
    held.extend(collect_held_window_renames(
        &mut rich.engine,
        &mut rich.now,
        rich.ctrl0,
        b"s0",
        b"s0:0",
        HELD_RENAME_NAMES,
    ));
    (rich, req_id, begin_tail, held)
}

fn assert_check_exec_missing_session_skips_room(
    templates: &mut RoomTemplates,
    args: &[&[u8]],
    free: usize,
) {
    let (mut rich, req_id, begin_tail, held) = prepare_check_exec_killed_s1(args);
    let mut expected_state = snapshot_state(&rich.engine);
    let next_log = expected_state
        .message_log
        .last()
        .map_or(1, |entry| entry.number + 1);
    let mut out = templates.ordinary_with_free(free);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut out,
    );
    expected_state.message_log.push(MessageLogSnapshot {
        number: next_log,
        time_ms: rich.now,
        text: b"ctrl0 message: can't find session: $1".to_vec(),
    });
    assert_eq!(snapshot_state(&rich.engine), expected_state);
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(
        new_replies[0].kind,
        ReplyKind::Error {
            message: b"can't find session: $1".to_vec(),
        },
    );
    assert_control_half2_emissions(
        &mut out,
        templates,
        &ControlHalf2Assertion {
            cid: rich.ctrl0,
            begin_tail: &begin_tail,
            guard_prefix: b"%error ",
            cleanup: &[],
            held: &held,
            free,
            reqs_before,
        },
    );
    rich.engine.check_invariants().unwrap();
}

#[test]
fn new_session_check_exec_missing_group_skips_room_refusal() {
    let mut templates = RoomTemplates::new();
    for free in 0..=3 {
        assert_check_exec_missing_session_skips_room(
            &mut templates,
            &[b"new-session", b"-d", b"-t", b"s1"],
            free,
        );
    }
}

#[test]
fn new_window_check_exec_missing_session_skips_room_refusal() {
    let mut templates = RoomTemplates::new();
    for free in 0..=3 {
        assert_check_exec_missing_session_skips_room(
            &mut templates,
            &[b"new-window", b"-t", b"s1", b"cat"],
            free,
        );
    }
}

fn assert_pipe_pane_need_facts_missing_pane(templates: &mut RoomTemplates, free: usize) {
    let mut rich = build_rich_multi_session_full();
    let mut setup_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl0),
            caller: Caller::empty(),
            arguments: &[b"pipe-pane", b"-t", b"s0:0.%1", b"cat #{history_all_bytes}"],
        },
        &mut setup_out,
    );
    let req_id = setup_out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::QueryPaneFacts { .. }).then_some(r.id))
        .expect("pipe-pane emitted QueryPaneFacts");
    let begin_tail =
        find_control_begin_tail(&setup_out, rich.ctrl0).expect("control client opened guard");
    let held = kill_pane_1_and_collect_held(&mut rich);
    let expected_state = snapshot_state(&rich.engine);
    let mut out = templates.ordinary_with_free(free);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    let answers = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(1),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"42"),
    }];
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        &mut out,
    );
    assert_eq!(snapshot_state(&rich.engine), expected_state);
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(new_replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_control_half2_emissions(
        &mut out,
        templates,
        &ControlHalf2Assertion {
            cid: rich.ctrl0,
            begin_tail: &begin_tail,
            guard_prefix: b"%end ",
            cleanup: &[],
            held: &held,
            free,
            reqs_before,
        },
    );
    rich.engine.check_invariants().unwrap();
}

#[test]
fn pipe_pane_need_facts_missing_pane_skips_room_refusal() {
    let mut templates = RoomTemplates::new();
    for free in 0..=3 {
        assert_pipe_pane_need_facts_missing_pane(&mut templates, free);
    }
}

fn prepare_copy_mode_wait(
    client: Option<ClientId>,
) -> (RichMultiSession, RequestId, Option<Vec<u8>>) {
    let mut rich = build_rich_multi_session_full();
    let mut out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"set-option", b"-g", b"set-clipboard", b"on"],
        &mut out,
    );
    out.clear();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"copy-mode", b"-t", b"%1"],
        &mut out,
    );
    out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client,
            caller: Caller::empty(),
            arguments: &[
                b"send-keys",
                b"-t",
                b"%1",
                b"-X",
                b"copy-selection-and-cancel",
            ],
        },
        &mut out,
    );
    let req_id = out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CopyModeAction { .. }).then_some(r.id))
        .expect("send-keys -X emitted CopyModeAction");
    let begin_tail = client.and_then(|cid| find_control_begin_tail(&out, cid));
    (rich, req_id, begin_tail)
}

fn assert_copy_mode_missing_pane(templates: &mut RoomTemplates, free: usize) {
    let (mut rich, req_id, begin_tail) = prepare_copy_mode_wait(Some(ClientId::new(0)));
    let begin_tail = begin_tail.expect("ctrl0 opened guard");
    let held = kill_pane_1_and_collect_held(&mut rich);
    let expected_state = snapshot_state(&rich.engine);
    let mut out = templates.ordinary_with_free(free);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::CopyModeDone {
                exited: true,
                copied: Some(b"copied"),
                pipe_command: Some(b"cat"),
            },
        },
        &mut out,
    );
    assert_eq!(snapshot_state(&rich.engine), expected_state);
    assert!(rich.engine.buffers().top().is_none());
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(new_replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_control_half2_emissions(
        &mut out,
        templates,
        &ControlHalf2Assertion {
            cid: rich.ctrl0,
            begin_tail: &begin_tail,
            guard_prefix: b"%end ",
            cleanup: &[],
            held: &held,
            free,
            reqs_before,
        },
    );
    rich.engine.check_invariants().unwrap();
}

fn prepare_copy_mode_single_term_client() -> (RichMultiSession, RequestId) {
    let mut rich = build_rich_multi_session_full();
    let mut scratch = Output::new();
    let mut clients = Vec::new();
    rich.engine.state().collect_clients(&mut clients);
    for cid in clients {
        if cid != rich.term0 {
            rich.now += 1;
            rich.engine.submit(
                rich.now,
                Input::ClientDisconnected { client: cid },
                &mut scratch,
            );
        }
    }
    scratch.clear();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"set-option", b"-g", b"set-clipboard", b"on"],
        &mut scratch,
    );
    scratch.clear();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"copy-mode", b"-t", b"%1"],
        &mut scratch,
    );
    scratch.clear();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[
            b"send-keys",
            b"-t",
            b"%1",
            b"-X",
            b"copy-selection-and-cancel",
        ],
        &mut scratch,
    );
    let req_id = scratch
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CopyModeAction { .. }).then_some(r.id))
        .expect("send-keys -X emitted CopyModeAction");
    (rich, req_id)
}

fn assert_copy_mode_missing_client(templates: &mut RoomTemplates) {
    let (mut rich, req_id) = prepare_copy_mode_single_term_client();
    let mut disc_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::ClientDisconnected { client: rich.term0 },
        &mut disc_out,
    );
    let mut out = templates.ordinary_with_free(0);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::CopyModeDone {
                exited: true,
                copied: Some(b"copied"),
                pipe_command: None,
            },
        },
        &mut out,
    );
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(new_replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(out.requests()[reqs_before..].is_empty());
    assert_eq!(out.dropped_requests(), 0);
    assert_eq!(
        rich.engine.buffers().top().map(|b| (b.name, b.data)),
        Some((&b"buffer0"[..], &b"copied"[..])),
    );
    assert_eq!(rich.engine.pane_top_mode(PaneId::new(1)), None);
    rich.engine.check_invariants().unwrap();
}

#[test]
fn copy_mode_action_missing_pane_and_client_skip_room_refusal() {
    let mut templates = RoomTemplates::new();
    for free in 0..=2 {
        assert_copy_mode_missing_pane(&mut templates, free);
    }
    assert_copy_mode_missing_client(&mut templates);
}

#[test]
fn copy_mode_action_clipboard_room_refusal_preserves_buffers() {
    let mut templates = RoomTemplates::new();
    for free in 0..=2 {
        let (mut rich, req_id, begin_tail) = prepare_copy_mode_wait(Some(ClientId::new(0)));
        let begin_tail = begin_tail.expect("ctrl0 opened guard");
        let held = collect_held_window_renames(
            &mut rich.engine,
            &mut rich.now,
            rich.ctrl0,
            b"s0",
            b"s0:0",
            HELD_RENAME_NAMES,
        );
        let mut out = templates.ordinary_with_free(free);
        let reqs_before = out.requests().len();
        let replies_before = out.replies().len();
        rich.now += 1;
        rich.engine.submit(
            rich.now,
            Input::Completion {
                request: req_id,
                outcome: CompletionOutcome::CopyModeDone {
                    exited: false,
                    copied: Some(b"copied"),
                    pipe_command: None,
                },
            },
            &mut out,
        );
        assert!(rich.engine.buffers().top().is_none());
        let new_replies = &out.replies()[replies_before..];
        assert_eq!(new_replies.len(), 1);
        assert_eq!(
            new_replies[0].kind,
            ReplyKind::Error {
                message: b"output request limit reached".to_vec(),
            },
        );
        assert_control_half2_emissions(
            &mut out,
            &mut templates,
            &ControlHalf2Assertion {
                cid: rich.ctrl0,
                begin_tail: &begin_tail,
                guard_prefix: b"%error ",
                cleanup: &[],
                held: &held,
                free,
                reqs_before,
            },
        );
        rich.engine.check_invariants().unwrap();
    }
}

#[test]
fn detach_client_check_exec_skips_dead_victims() {
    let mut templates = RoomTemplates::new();
    let mut rich = build_rich_multi_session_full();
    set_session_default_shell(&mut rich.engine, &mut rich.now, b"s0", b"/bin/bash");
    set_session_default_shell(&mut rich.engine, &mut rich.now, b"s1", b"/bin/zsh");
    let mut setup_out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[
            b"detach-client",
            b"-a",
            b"-t",
            b"/dev/pts/1",
            b"-E",
            b"echo bye",
        ],
        &mut setup_out,
    );
    let req_id = setup_out
        .requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::CheckExecutable { .. }).then_some(r.id))
        .expect("detach-client -E emitted CheckExecutable");
    let mut live_clients = Vec::new();
    rich.engine.state().collect_clients(&mut live_clients);
    let mut disc_out = Output::new();
    for cid in live_clients {
        if cid != rich.term0 {
            rich.now += 1;
            rich.engine.submit(
                rich.now,
                Input::ClientDisconnected { client: cid },
                &mut disc_out,
            );
        }
    }
    let mut out = templates.ordinary_with_free(0);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut out,
    );
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(new_replies[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert!(out.requests()[reqs_before..].is_empty());
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
    rich.engine.check_invariants().unwrap();
}

#[test]
fn copy_mode_action_exited_pipe_room_refusal_pops_mode_preserves_buffers() {
    let mut templates = RoomTemplates::new();
    for free in [0usize, 1, 2, 5, 14] {
        let (mut rich, req_id, begin_tail) = prepare_copy_mode_wait(Some(ClientId::new(0)));
        let begin_tail = begin_tail.expect("ctrl0 opened guard");
        let mut held = collect_held_window_renames(
            &mut rich.engine,
            &mut rich.now,
            rich.ctrl0,
            b"s0",
            b"s0:0",
            HELD_RENAME_NAMES,
        );
        held.push(b"%pane-mode-changed %1".to_vec());
        let cleanup = [
            RequestKind::RedrawClient {
                client: rich.ctrl0,
                scope: RedrawScope::Status,
            },
            RequestKind::RedrawClient {
                client: ClientId::new(1),
                scope: RedrawScope::Status,
            },
            RequestKind::RedrawClient {
                client: rich.term0,
                scope: RedrawScope::Status,
            },
            RequestKind::ClientBytes {
                client: ClientId::new(1),
                kind: ClientBytesKind::Control,
                data: b"%pane-mode-changed %1".to_vec(),
            },
            RequestKind::ClientBytes {
                client: rich.ctrl1,
                kind: ClientBytesKind::Control,
                data: b"%pane-mode-changed %1".to_vec(),
            },
        ];
        let mut out = templates.ordinary_with_free(free);
        let reqs_before = out.requests().len();
        let replies_before = out.replies().len();
        rich.now += 1;
        rich.engine.submit(
            rich.now,
            Input::Completion {
                request: req_id,
                outcome: CompletionOutcome::CopyModeDone {
                    exited: true,
                    copied: Some(b"copied"),
                    pipe_command: Some(b"cat"),
                },
            },
            &mut out,
        );
        assert!(rich.engine.buffers().top().is_none());
        assert_eq!(rich.engine.pane_top_mode(PaneId::new(1)), None);
        let new_replies = &out.replies()[replies_before..];
        assert_eq!(new_replies.len(), 1);
        assert_eq!(
            new_replies[0].kind,
            ReplyKind::Error {
                message: b"output request limit reached".to_vec(),
            },
        );
        assert_control_half2_emissions(
            &mut out,
            &mut templates,
            &ControlHalf2Assertion {
                cid: rich.ctrl0,
                begin_tail: &begin_tail,
                guard_prefix: b"%error ",
                cleanup: &cleanup,
                held: &held,
                free,
                reqs_before,
            },
        );
        rich.engine.check_invariants().unwrap();
    }
    let (mut rich, req_id, begin_tail) = prepare_copy_mode_wait(Some(ClientId::new(0)));
    let begin_tail = begin_tail.expect("ctrl0 opened guard");
    let held = collect_held_window_renames(
        &mut rich.engine,
        &mut rich.now,
        rich.ctrl0,
        b"s0",
        b"s0:0",
        HELD_RENAME_NAMES,
    );
    let mut out = templates.ordinary_with_free(15);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::CopyModeDone {
                exited: true,
                copied: Some(b"copied"),
                pipe_command: Some(b"cat"),
            },
        },
        &mut out,
    );
    assert_eq!(
        rich.engine.buffers().top().map(|b| (b.name, b.data)),
        Some((&b"buffer0"[..], &b"copied"[..])),
    );
    assert_eq!(rich.engine.pane_top_mode(PaneId::new(1)), None);
    assert!(out.replies()[replies_before..].is_empty());
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
    let added = &out.requests()[reqs_before..];
    assert_eq!(added.len(), 15);
    assert_eq!(
        added[0].kind,
        RequestKind::SetClipboard {
            client: Some(rich.ctrl0),
            selection: Vec::new(),
            data: b"copied".to_vec(),
        },
    );
    assert_eq!(
        added[8].kind,
        RequestKind::RunJob {
            command: b"cat".to_vec(),
            directory: None,
            environment: Vec::new(),
            stderr: JobStderr::Discard,
            output_mode: JobOutputMode::OnExit,
        },
    );
    assert_eq!(
        control_guard_suffix(&added[9], rich.ctrl0, b"%end "),
        Some(begin_tail.as_slice()),
    );
    assert_eq!(
        added[10].kind,
        RequestKind::ClientBytes {
            client: rich.ctrl0,
            kind: ClientBytesKind::Control,
            data: held[0].clone(),
        },
    );
    assert_eq!(
        added[14].kind,
        RequestKind::ClientBytes {
            client: rich.ctrl0,
            kind: ClientBytesKind::Control,
            data: b"%paste-buffer-changed buffer0".to_vec(),
        },
    );
    rich.engine.check_invariants().unwrap();
}

#[test]
fn copy_mode_action_missing_client_with_pipe_command() {
    let mut templates = RoomTemplates::new();
    let (mut rich, req_id) = prepare_copy_mode_single_term_client();
    let mut disc_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::ClientDisconnected { client: rich.term0 },
        &mut disc_out,
    );
    let mut out = templates.ordinary_with_free(0);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::CopyModeDone {
                exited: true,
                copied: Some(b"copied"),
                pipe_command: Some(b"cat"),
            },
        },
        &mut out,
    );
    assert!(rich.engine.buffers().top().is_none());
    assert_eq!(rich.engine.pane_top_mode(PaneId::new(1)), None);
    assert!(out.requests()[reqs_before..].is_empty());
    assert_eq!(out.dropped_requests(), 0);
    assert_eq!(out.replies()[replies_before..].len(), 1,);
    assert_eq!(
        out.replies()[replies_before].kind,
        ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        },
    );
    rich.engine.check_invariants().unwrap();

    let (mut rich, req_id) = prepare_copy_mode_single_term_client();
    let mut disc_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::ClientDisconnected { client: rich.term0 },
        &mut disc_out,
    );
    let mut out = templates.ordinary_with_free(1);
    let reqs_before = out.requests().len();
    let replies_before = out.replies().len();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::CopyModeDone {
                exited: true,
                copied: Some(b"copied"),
                pipe_command: Some(b"cat"),
            },
        },
        &mut out,
    );
    assert_eq!(
        rich.engine.buffers().top().map(|b| (b.name, b.data)),
        Some((&b"buffer0"[..], &b"copied"[..])),
    );
    assert_eq!(rich.engine.pane_top_mode(PaneId::new(1)), None);
    assert!(out.replies()[replies_before..].is_empty());
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
    let added = &out.requests()[reqs_before..];
    assert_eq!(added.len(), 1);
    assert_eq!(
        added[0].kind,
        RequestKind::RunJob {
            command: b"cat".to_vec(),
            directory: None,
            environment: Vec::new(),
            stderr: JobStderr::Discard,
            output_mode: JobOutputMode::OnExit,
        },
    );
    let job_req = added[0].id;
    let mut finish_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: job_req,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"",
            },
        },
        &mut finish_out,
    );
    assert_eq!(finish_out.replies().len(), 1);
    assert_eq!(
        finish_out.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() },
    );
    rich.engine.check_invariants().unwrap();
}

#[test]
fn split_window_early_unzoom_failed_fact_answer_emits_resizes() {
    let mut rich = build_rich_multi_session_full();
    let unzoomed_p0 = rich.engine.state().pane(PaneId::new(0)).unwrap().rect;
    zoom_window(&mut rich.engine, &mut rich.now, b"s0:0.%0");
    let zoomed_p0 = rich.engine.state().pane(PaneId::new(0)).unwrap().rect;
    assert_ne!(zoomed_p0, unzoomed_p0);
    let mut half1 = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[
            b"split-window",
            b"-t",
            b"s0:0.%0",
            b"-c",
            b"#{history_all_bytes}",
            b"cat",
        ],
        &mut half1,
    );
    assert!(!rich.engine.state().window_is_zoomed(WindowId::new(0)));
    assert!(half1.replies().is_empty());
    let resizes: Vec<(PaneId, u32, u32)> = half1
        .requests()
        .iter()
        .filter_map(|req| match req.kind {
            RequestKind::ResizePane {
                pane,
                width,
                height,
            } => Some((pane, width, height)),
            _ => None,
        })
        .collect();
    assert_eq!(
        resizes,
        vec![(PaneId::new(0), unzoomed_p0.width, unzoomed_p0.height)],
    );
    let fact_req = half1
        .requests()
        .iter()
        .find_map(|req| match req.kind {
            RequestKind::QueryPaneFacts { .. } => Some(req.id),
            _ => None,
        })
        .expect("split-window emitted QueryPaneFacts");
    let mut half2 = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: fact_req,
            outcome: CompletionOutcome::Failed {
                reason: b"pane fact lookup failed",
            },
        },
        &mut half2,
    );
    assert_eq!(half2.replies().len(), 1);
    assert_eq!(
        half2.replies()[0].kind,
        ReplyKind::Error {
            message: b"pane fact lookup failed".to_vec(),
        },
    );
    assert!(
        half2
            .requests()
            .iter()
            .all(|req| !matches!(req.kind, RequestKind::ResizePane { .. })),
    );
    rich.engine.check_invariants().unwrap();
}

#[test]
fn other_resumed_fact_waits_emit_owed_effects_before_failed_facts() {
    let mut rich = build_rich_multi_session_full();
    let unzoomed_p0 = rich.engine.state().pane(PaneId::new(0)).unwrap().rect;
    zoom_window(&mut rich.engine, &mut rich.now, b"s0:0.%0");
    let mut out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[
            b"kill-pane",
            b"-a",
            b"-t",
            b"s0:0.%0",
            b"-f",
            b"#{history_all_bytes}",
        ],
        &mut out,
    );
    let resizes: Vec<(PaneId, u32, u32)> = out
        .requests()
        .iter()
        .filter_map(|req| match req.kind {
            RequestKind::ResizePane {
                pane,
                width,
                height,
            } => Some((pane, width, height)),
            _ => None,
        })
        .collect();
    assert_eq!(
        resizes,
        vec![(PaneId::new(0), unzoomed_p0.width, unzoomed_p0.height)],
    );
    let req_id = out
        .requests()
        .iter()
        .find_map(|req| matches!(req.kind, RequestKind::QueryPaneFacts { .. }).then_some(req.id))
        .expect("kill-pane -a -f emitted QueryPaneFacts");
    out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Failed {
                reason: b"fact failed",
            },
        },
        &mut out,
    );
    assert_eq!(
        out.replies()[0].kind,
        ReplyKind::Error {
            message: b"fact failed".to_vec(),
        },
    );
    rich.engine.check_invariants().unwrap();

    let mut rich = build_rich_multi_session_full();
    let unzoomed_p0 = rich.engine.state().pane(PaneId::new(0)).unwrap().rect;
    zoom_window(&mut rich.engine, &mut rich.now, b"s0:0.%0");
    let mut out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[
            b"join-pane",
            b"-s",
            b"s0:1.%3",
            b"-t",
            b"s0:0.%0",
            b"-l",
            b"#{history_all_bytes}",
        ],
        &mut out,
    );
    let resizes: Vec<(PaneId, u32, u32)> = out
        .requests()
        .iter()
        .filter_map(|req| match req.kind {
            RequestKind::ResizePane {
                pane,
                width,
                height,
            } => Some((pane, width, height)),
            _ => None,
        })
        .collect();
    assert_eq!(
        resizes,
        vec![(PaneId::new(0), unzoomed_p0.width, unzoomed_p0.height)],
    );
    let req_id = out
        .requests()
        .iter()
        .find_map(|req| matches!(req.kind, RequestKind::QueryPaneFacts { .. }).then_some(req.id))
        .expect("join-pane emitted QueryPaneFacts");
    out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Failed {
                reason: b"fact failed",
            },
        },
        &mut out,
    );
    assert_eq!(
        out.replies()[0].kind,
        ReplyKind::Error {
            message: b"fact failed".to_vec(),
        },
    );
    rich.engine.check_invariants().unwrap();

    let mut rich = build_rich_multi_session_full();
    let mut out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[
            b"kill-window",
            b"-a",
            b"-t",
            b"s0:0",
            b"-f",
            b"#{?#{==:#{window_index},1},1,#{history_all_bytes}}",
        ],
        &mut out,
    );
    let closed: Vec<PaneId> = out
        .requests()
        .iter()
        .filter_map(|req| match req.kind {
            RequestKind::ClosePane { pane } => Some(pane),
            _ => None,
        })
        .collect();
    assert_eq!(closed, vec![PaneId::new(3), PaneId::new(4)]);
    let req_id = out
        .requests()
        .iter()
        .find_map(|req| matches!(req.kind, RequestKind::QueryPaneFacts { .. }).then_some(req.id))
        .expect("kill-window -a -f emitted QueryPaneFacts");
    out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Failed {
                reason: b"fact failed",
            },
        },
        &mut out,
    );
    assert_eq!(
        out.replies()[0].kind,
        ReplyKind::Error {
            message: b"fact failed".to_vec(),
        },
    );
    rich.engine.check_invariants().unwrap();

    let mut rich = build_rich_multi_session_full();
    let _p9 = spawn_pane(
        &mut rich.engine,
        &mut rich.now,
        19,
        &[b"new-session", b"-d", b"-s", b"s2", b"cat"],
    );
    let mut out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[
            b"kill-session",
            b"-a",
            b"-t",
            b"s0",
            b"-f",
            b"#{?#{==:#{session_name},s1},1,#{history_all_bytes}}",
        ],
        &mut out,
    );
    let closed: Vec<PaneId> = out
        .requests()
        .iter()
        .filter_map(|req| match req.kind {
            RequestKind::ClosePane { pane } => Some(pane),
            _ => None,
        })
        .collect();
    assert_eq!(closed, vec![PaneId::new(6), PaneId::new(7), PaneId::new(8)]);
    let ended: Vec<ClientId> = out
        .requests()
        .iter()
        .filter_map(|req| match req.kind {
            RequestKind::EndClient { client, .. } => Some(client),
            _ => None,
        })
        .collect();
    assert_eq!(ended, vec![rich.ctrl1, rich.term1]);
    let req_id = out
        .requests()
        .iter()
        .find_map(|req| matches!(req.kind, RequestKind::QueryPaneFacts { .. }).then_some(req.id))
        .expect("kill-session -a -f emitted QueryPaneFacts");
    out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Failed {
                reason: b"fact failed",
            },
        },
        &mut out,
    );
    assert_eq!(
        out.replies()[0].kind,
        ReplyKind::Error {
            message: b"fact failed".to_vec(),
        },
    );
    rich.engine.check_invariants().unwrap();

    let mut rich = build_rich_multi_session_full();
    for _ in 0..52 {
        let mut out = Output::new();
        rich.now += 1;
        submit_cli(
            &mut rich.engine,
            rich.now,
            &[b"source-file", b"/f.conf"],
            &mut out,
        );
        let glob_req = out
            .requests()
            .iter()
            .find_map(|req| matches!(req.kind, RequestKind::GlobPaths { .. }).then_some(req.id))
            .expect("source-file emitted GlobPaths");
        out.clear();
        rich.now += 1;
        rich.engine.submit(
            rich.now,
            Input::Completion {
                request: glob_req,
                outcome: CompletionOutcome::GlobMatched {
                    paths: &[b"/f.conf"],
                },
            },
            &mut out,
        );
        let read_req = out
            .requests()
            .iter()
            .find_map(|req| matches!(req.kind, RequestKind::ReadFile { .. }).then_some(req.id))
            .expect("source-file emitted ReadFile");
        out.clear();
        rich.now += 1;
        rich.engine.submit(
            rich.now,
            Input::Completion {
                request: read_req,
                outcome: CompletionOutcome::FileRead {
                    contents: b"%if '#{history_all_bytes}'\n%endif\n",
                },
            },
            &mut out,
        );
        let fact_req = out
            .requests()
            .iter()
            .find_map(|req| {
                matches!(req.kind, RequestKind::QueryPaneFacts { .. }).then_some(req.id)
            })
            .expect("source-file emitted QueryPaneFacts");
        out.clear();
        rich.now += 1;
        rich.engine.submit(
            rich.now,
            Input::Completion {
                request: fact_req,
                outcome: CompletionOutcome::Failed {
                    reason: b"fact failed",
                },
            },
            &mut out,
        );
        assert_eq!(
            out.replies()[0].kind,
            ReplyKind::Error {
                message: b"fact failed".to_vec(),
            },
        );
    }
    rich.engine.check_invariants().unwrap();
}

fn prepare_copy_mode_append_one_ctrl() -> (Engine, u64, ClientId, RequestId) {
    let (mut engine, controls, mut now) = setup_filler_engine(1);
    let ctrl0 = controls[0];
    let mut scratch = Output::new();
    for args in [
        &[b"set-option".as_slice(), b"-g", b"set-clipboard", b"off"][..],
        &[b"set-buffer".as_slice(), b"hello"][..],
        &[b"copy-mode".as_slice(), b"-t", b"%0"][..],
    ] {
        scratch.clear();
        now += 1;
        submit_cli(&mut engine, now, args, &mut scratch);
    }
    scratch.clear();
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"send-keys", b"-t", b"%0", b"-X", b"append-selection"],
        &mut scratch,
    );
    let req_id = scratch
        .requests()
        .iter()
        .find_map(|req| matches!(req.kind, RequestKind::CopyModeAction { .. }).then_some(req.id))
        .expect("send-keys -X append-selection emitted CopyModeAction");
    (engine, now, ctrl0, req_id)
}

fn submit_copy_append_done(
    engine: &mut Engine,
    now: &mut u64,
    req_id: RequestId,
    out: &mut Output,
) {
    *now += 1;
    engine.submit(
        *now,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::CopyModeDone {
                exited: false,
                copied: Some(b" world"),
                pipe_command: Some(b"cat"),
            },
        },
        out,
    );
}

#[test]
fn copy_mode_action_append_room_counts_delete_and_change() {
    let mut templates = RoomTemplates::new();
    let (mut engine, mut now, _ctrl0, req_id) = prepare_copy_mode_append_one_ctrl();
    let mut out = templates.ordinary_with_free(2);
    let (reqs_before, replies_before) = (out.requests().len(), out.replies().len());
    submit_copy_append_done(&mut engine, &mut now, req_id, &mut out);
    assert_eq!(out.replies()[replies_before..].len(), 1);
    assert_eq!(
        out.replies()[replies_before].kind,
        ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        },
    );
    assert!(out.requests()[reqs_before..].is_empty());
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
    assert_eq!(engine.buffers().len(), 1);
    assert_eq!(
        engine.buffers().top().map(|buf| (buf.name, buf.data)),
        Some((&b"buffer0"[..], &b"hello"[..])),
    );
    engine.check_invariants().unwrap();

    let (mut engine, mut now, ctrl0, req_id) = prepare_copy_mode_append_one_ctrl();
    let mut out = templates.ordinary_with_free(3);
    let (reqs_before, replies_before) = (out.requests().len(), out.replies().len());
    submit_copy_append_done(&mut engine, &mut now, req_id, &mut out);
    assert!(out.replies()[replies_before..].is_empty());
    assert_eq!(out.dropped_requests(), 0);
    assert!(out.differences().is_empty());
    assert_eq!(engine.buffers().len(), 1);
    assert_eq!(
        engine.buffers().get_name(b"buffer0").map(|buf| buf.data),
        Some(&b"hello world"[..]),
    );
    let added: Vec<RequestKind> = out.requests()[reqs_before..]
        .iter()
        .map(|req| req.kind.clone())
        .collect();
    assert_eq!(
        added,
        vec![
            RequestKind::ClientBytes {
                client: ctrl0,
                kind: ClientBytesKind::Control,
                data: b"%paste-buffer-deleted buffer0".to_vec(),
            },
            RequestKind::ClientBytes {
                client: ctrl0,
                kind: ClientBytesKind::Control,
                data: b"%paste-buffer-changed buffer0".to_vec(),
            },
            RequestKind::RunJob {
                command: b"cat".to_vec(),
                directory: None,
                environment: Vec::new(),
                stderr: JobStderr::Discard,
                output_mode: JobOutputMode::OnExit,
            },
        ],
    );
    engine.check_invariants().unwrap();
}

fn find_unzoom_resize_before_shell_check(
    out: &Output,
    pane: PaneId,
    width: u32,
    height: u32,
) -> RequestId {
    let resizes: Vec<(usize, PaneId, u32, u32)> = out
        .requests()
        .iter()
        .enumerate()
        .filter_map(|(idx, req)| match req.kind {
            RequestKind::ResizePane {
                pane,
                width,
                height,
            } => Some((idx, pane, width, height)),
            _ => None,
        })
        .collect();
    assert_eq!(resizes.len(), 1);
    assert_eq!(
        (resizes[0].1, resizes[0].2, resizes[0].3),
        (pane, width, height)
    );
    let (check_idx, check_req) = out
        .requests()
        .iter()
        .enumerate()
        .find_map(|(idx, req)| match &req.kind {
            RequestKind::CheckExecutable { path } if path == b"/bin/bash" => Some((idx, req.id)),
            _ => None,
        })
        .expect("split-window emitted CheckExecutable");
    assert!(resizes[0].0 < check_idx);
    check_req
}

#[test]
fn split_window_early_unzoom_disconnect_during_shell_check_emits_before_wait() {
    let mut rich = build_rich_multi_session_full();
    set_default_shell_bash(&mut rich.engine, &mut rich.now);
    let unzoomed_p0 = rich.engine.state().pane(PaneId::new(0)).unwrap().rect;
    zoom_window(&mut rich.engine, &mut rich.now, b"s0:0.%0");
    let mut half1 = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.term0),
            caller: Caller::empty(),
            arguments: &[b"split-window", b"-t", b"s0:0.%0", b"cat"],
        },
        &mut half1,
    );
    assert!(!rich.engine.state().window_is_zoomed(WindowId::new(0)));
    assert!(half1.replies().is_empty());
    assert_eq!(half1.dropped_requests(), 0);
    let check_req = find_unzoom_resize_before_shell_check(
        &half1,
        PaneId::new(0),
        unzoomed_p0.width,
        unzoomed_p0.height,
    );
    let mut disc_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::ClientDisconnected { client: rich.term0 },
        &mut disc_out,
    );
    assert_eq!(disc_out.dropped_requests(), 0);
    assert!(
        disc_out
            .requests()
            .iter()
            .all(|req| !matches!(req.kind, RequestKind::ResizePane { .. })),
    );
    let before_answer = snapshot_state(&rich.engine);
    let mut answer_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: check_req,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut answer_out,
    );
    assert!(answer_out.replies().is_empty());
    assert!(answer_out.requests().is_empty());
    assert_eq!(answer_out.dropped_requests(), 0);
    assert!(answer_out.differences().is_empty());
    assert_eq!(snapshot_state(&rich.engine), before_answer);
    rich.engine.check_invariants().unwrap();
}

fn prepare_popup_wait_from_ctrl(kind: ClosedPopupWaitKind) -> (RichMultiSession, RequestId) {
    let mut rich = build_rich_multi_session_full();
    if matches!(kind, ClosedPopupWaitKind::CheckExecutable) {
        set_default_shell_bash(&mut rich.engine, &mut rich.now);
    }
    let mut half1 = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl0),
            caller: Caller::empty(),
            arguments: &[b"display-popup", b"-c", b"/dev/pts/1", b"cat"],
        },
        &mut half1,
    );
    assert!(rich.engine.client_details(rich.term0).unwrap().has_popup);
    let req_id = half1
        .requests()
        .iter()
        .find_map(|req| match (&req.kind, kind) {
            (RequestKind::CheckExecutable { .. }, ClosedPopupWaitKind::CheckExecutable) => {
                Some(req.id)
            }
            (RequestKind::OpenPopup { client, .. }, ClosedPopupWaitKind::OpenPopup)
                if *client == rich.term0 =>
            {
                Some(req.id)
            }
            _ => None,
        })
        .expect("display-popup emitted expected wait");
    (rich, req_id)
}

fn assert_popup_caller_disconnect_cleanup(kind: ClosedPopupWaitKind) {
    let (mut rich, req_id) = prepare_popup_wait_from_ctrl(kind);
    let mut disc_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::ClientDisconnected { client: rich.ctrl0 },
        &mut disc_out,
    );
    assert!(!rich.engine.client_details(rich.term0).unwrap().has_popup);
    let popup_reqs: Vec<RequestKind> = disc_out
        .requests()
        .iter()
        .filter(|req| {
            matches!(
                req.kind,
                RequestKind::ClosePopup { client } | RequestKind::RedrawClient { client, .. }
                    if client == rich.term0
            )
        })
        .map(|req| req.kind.clone())
        .collect();
    let expected = match kind {
        ClosedPopupWaitKind::CheckExecutable => vec![RequestKind::RedrawClient {
            client: rich.term0,
            scope: RedrawScope::All,
        }],
        ClosedPopupWaitKind::OpenPopup => vec![
            RequestKind::ClosePopup { client: rich.term0 },
            RequestKind::RedrawClient {
                client: rich.term0,
                scope: RedrawScope::All,
            },
        ],
    };
    assert_eq!(popup_reqs, expected);

    let before_answer = snapshot_state(&rich.engine);
    let mut answer_out = Output::new();
    rich.now += 1;
    let outcome = match kind {
        ClosedPopupWaitKind::CheckExecutable => CompletionOutcome::ExecutableChecked {
            executable: ExecutableCheck::Executable,
        },
        ClosedPopupWaitKind::OpenPopup => CompletionOutcome::PopupOpened,
    };
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: req_id,
            outcome,
        },
        &mut answer_out,
    );
    assert!(answer_out.replies().is_empty());
    assert!(answer_out.requests().is_empty());
    assert_eq!(snapshot_state(&rich.engine), before_answer);
    rich.engine.check_invariants().unwrap();
}

#[test]
fn display_popup_caller_disconnect_cleans_up_target_popup() {
    assert_popup_caller_disconnect_cleanup(ClosedPopupWaitKind::CheckExecutable);
    assert_popup_caller_disconnect_cleanup(ClosedPopupWaitKind::OpenPopup);
}

fn step_source_completion(
    rich: &mut RichMultiSession,
    out: &mut Output,
    request: RequestId,
    outcome: CompletionOutcome<'_>,
) {
    out.clear();
    rich.now += 1;
    rich.engine
        .submit(rich.now, Input::Completion { request, outcome }, out);
}

fn find_glob_req(out: &Output) -> RequestId {
    out.requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::GlobPaths { .. }).then_some(r.id))
        .expect("source-file emitted GlobPaths")
}

fn find_read_req(out: &Output) -> RequestId {
    out.requests()
        .iter()
        .find_map(|r| matches!(r.kind, RequestKind::ReadFile { .. }).then_some(r.id))
        .expect("source-file emitted ReadFile")
}

fn drive_source_file_single(
    rich: &mut RichMultiSession,
    path: &[u8],
    contents: &[u8],
    out: &mut Output,
) {
    out.clear();
    rich.now += 1;
    submit_cli(&mut rich.engine, rich.now, &[b"source-file", path], out);
    let glob = find_glob_req(out);
    step_source_completion(
        rich,
        out,
        glob,
        CompletionOutcome::GlobMatched { paths: &[path] },
    );
    let read = find_read_req(out);
    step_source_completion(rich, out, read, CompletionOutcome::FileRead { contents });
}

#[test]
fn source_file_disconnect_during_read_clears_parse_causes() {
    let mut rich = build_rich_multi_session_full();
    let mut out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.term0),
            caller: Caller::empty(),
            arguments: &[b"source-file", b"/bad.conf", b"/good.conf"],
        },
        &mut out,
    );
    let glob1 = find_glob_req(&out);
    step_source_completion(
        &mut rich,
        &mut out,
        glob1,
        CompletionOutcome::GlobMatched {
            paths: &[b"/bad.conf"],
        },
    );
    let glob2 = find_glob_req(&out);
    step_source_completion(
        &mut rich,
        &mut out,
        glob2,
        CompletionOutcome::GlobMatched {
            paths: &[b"/good.conf"],
        },
    );
    let read1 = find_read_req(&out);
    step_source_completion(
        &mut rich,
        &mut out,
        read1,
        CompletionOutcome::FileRead {
            contents: b"not-a-command\n",
        },
    );
    let read2 = find_read_req(&out);
    out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::ClientDisconnected { client: rich.term0 },
        &mut out,
    );
    step_source_completion(
        &mut rich,
        &mut out,
        read2,
        CompletionOutcome::FileRead { contents: b"\n" },
    );
    assert!(out.replies().is_empty());
    assert!(out.requests().is_empty());

    drive_source_file_single(&mut rich, b"/clean.conf", b"\n", &mut out);
    assert_eq!(out.replies().len(), 1);
    assert_eq!(out.replies()[0].kind, ReplyKind::Ok { lines: Vec::new() });
    rich.engine.check_invariants().unwrap();
}

fn refuse_source_file_glob_on_cli(rich: &mut RichMultiSession, templates: &mut RoomTemplates) {
    let mut out = templates.ordinary_with_free(0);
    let (reqs_before, replies_before) = (out.requests().len(), out.replies().len());
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"source-file", b"/a.conf"],
        &mut out,
    );
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(
        new_replies[0].kind,
        ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        },
    );
    assert!(out.requests()[reqs_before..].is_empty());
    assert_eq!(out.dropped_requests(), 1);
    assert_eq!(out.differences(), &[Difference::new("limit.engine.output")]);
}

fn refuse_source_file_read_on_ctrl(rich: &mut RichMultiSession, templates: &mut RoomTemplates) {
    let mut half1 = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl0),
            caller: Caller::empty(),
            arguments: &[b"source-file", b"/a.conf"],
        },
        &mut half1,
    );
    let glob_req = find_glob_req(&half1);
    let begin_tail =
        find_control_begin_tail(&half1, rich.ctrl0).expect("control client opened guard");
    let held = collect_held_window_renames(
        &mut rich.engine,
        &mut rich.now,
        rich.ctrl0,
        b"s0",
        b"s0:0",
        HELD_RENAME_NAMES,
    );
    let mut out = templates.ordinary_with_free(0);
    let (reqs_before, replies_before) = (out.requests().len(), out.replies().len());
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: glob_req,
            outcome: CompletionOutcome::GlobMatched {
                paths: &[b"/a.conf"],
            },
        },
        &mut out,
    );
    let new_replies = &out.replies()[replies_before..];
    assert_eq!(new_replies.len(), 1);
    assert_eq!(
        new_replies[0].kind,
        ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        },
    );
    let added = &out.requests()[reqs_before..];
    assert_eq!(added.len(), 1);
    assert_eq!(
        control_guard_suffix(&added[0], rich.ctrl0, b"%error "),
        Some(begin_tail.as_slice()),
    );
    assert_eq!(
        out.dropped_requests(),
        1 + u32::try_from(held.len()).unwrap(),
    );
    assert_eq!(out.differences(), &[Difference::new("limit.engine.output")]);
}

fn drive_source_file_on_ctrl(rich: &mut RichMultiSession, path: &[u8]) {
    let mut out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.ctrl0),
            caller: Caller::empty(),
            arguments: &[b"source-file", path],
        },
        &mut out,
    );
    let glob = find_glob_req(&out);
    step_source_completion(
        rich,
        &mut out,
        glob,
        CompletionOutcome::GlobMatched { paths: &[path] },
    );
    let read = find_read_req(&out);
    step_source_completion(
        rich,
        &mut out,
        read,
        CompletionOutcome::FileRead { contents: b"\n" },
    );
    assert_eq!(out.replies().len(), 1);
    assert_eq!(out.replies()[0].kind, ReplyKind::Ok { lines: Vec::new() });
}

#[test]
fn source_file_wait_entry_refusal_keeps_depth_restored() {
    let mut templates = RoomTemplates::new();
    let mut rich = build_rich_multi_session_full();
    for _ in 0..=SOURCE_DEPTH_MAX {
        refuse_source_file_glob_on_cli(&mut rich, &mut templates);
    }
    let mut out = Output::new();
    drive_source_file_single(&mut rich, b"/ok.conf", b"\n", &mut out);
    assert_eq!(out.replies().len(), 1);
    assert_eq!(out.replies()[0].kind, ReplyKind::Ok { lines: Vec::new() });

    for _ in 0..=SOURCE_DEPTH_MAX {
        refuse_source_file_read_on_ctrl(&mut rich, &mut templates);
    }
    drive_source_file_on_ctrl(&mut rich, b"/ok.conf");
    rich.engine.check_invariants().unwrap();
}

fn assert_display_message_stdin_succeeds(
    rich: &mut RichMultiSession,
    client: ClientId,
    pane_arg: &[u8],
    pane_id: PaneId,
) {
    let mut out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-I", b"-t", pane_arg],
        },
        &mut out,
    );
    let feed_req = out
        .requests()
        .iter()
        .find_map(|req| match req.kind {
            RequestKind::FeedPaneInput { pane, client: who }
                if pane == pane_id && who == Some(client) =>
            {
                Some(req.id)
            }
            _ => None,
        })
        .expect("display-message -I emitted FeedPaneInput");
    out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: feed_req,
            outcome: CompletionOutcome::PaneInputFinished,
        },
        &mut out,
    );
    assert_eq!(out.replies().len(), 1);
    assert_eq!(out.replies()[0].kind, ReplyKind::Ok { lines: Vec::new() });
}

fn assert_split_stdin_fact_resume_refusal(
    rich: &mut RichMultiSession,
    templates: &mut RoomTemplates,
    client: ClientId,
    free: usize,
    empty_pane_text: &[u8],
    empty_pane_id: PaneId,
) {
    let mut out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(client),
            caller: Caller::empty(),
            arguments: &[
                b"split-window",
                b"-I",
                b"-t",
                b"s0:0.%0",
                b"-P",
                b"-F",
                b"#{history_all_bytes}",
            ],
        },
        &mut out,
    );
    let (fact_req, query_pane) = out
        .requests()
        .iter()
        .find_map(|req| match &req.kind {
            RequestKind::QueryPaneFacts { queries } => Some((req.id, queries[0].pane)),
            _ => None,
        })
        .expect("split-window -I -P emitted QueryPaneFacts");
    let mut full = templates.ordinary_with_free(free);
    let (reqs_before, replies_before) = (full.requests().len(), full.replies().len());
    let answers = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: query_pane,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"0"),
    }];
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: fact_req,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        },
        &mut full,
    );
    let new_replies = &full.replies()[replies_before..];
    if free == 0 {
        assert_eq!(new_replies.len(), 2);
        assert_eq!(
            new_replies[0].kind,
            ReplyKind::Ok {
                lines: vec![b"0".to_vec()],
            },
        );
        assert_eq!(
            new_replies[1].kind,
            ReplyKind::Error {
                message: b"output request limit reached".to_vec(),
            },
        );
        assert!(full.requests()[reqs_before..].is_empty());
        assert_eq!(full.dropped_requests(), 5);
    } else {
        assert_eq!(new_replies.len(), 1);
        assert_eq!(
            new_replies[0].kind,
            ReplyKind::Error {
                message: b"output request limit reached".to_vec(),
            },
        );
        assert_eq!(full.requests()[reqs_before..].len(), free);
        assert!(
            full.requests()[reqs_before..]
                .iter()
                .all(|req| !matches!(req.kind, RequestKind::FeedPaneInput { .. })),
        );
        assert_eq!(full.dropped_requests(), 5);
    }
    assert_display_message_stdin_succeeds(rich, client, empty_pane_text, empty_pane_id);
}

#[test]
fn stdin_feed_wait_entry_refusal_leaves_stdin_unclaimed() {
    let mut templates = RoomTemplates::new();
    let mut rich = build_rich_multi_session_full();
    let mut out = Output::new();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[
            b"split-window",
            b"-E",
            b"-t",
            b"s0:0.%0",
            b"-P",
            b"-F",
            b"#{pane_id}",
        ],
        &mut out,
    );
    let empty_pane_text = match &out.replies()[0].kind {
        ReplyKind::Ok { lines } => lines[0].clone(),
        other => panic!("expected pane id, got {other:?}"),
    };
    let empty_pane_id = PaneId::new(
        std::str::from_utf8(&empty_pane_text[1..])
            .unwrap()
            .parse::<u32>()
            .unwrap(),
    );

    rich.now += 1;
    let client_a = connect_client(
        &mut rich.engine,
        rich.now,
        b"u_a",
        b"/dev/pts/10",
        ClientKind::Terminal,
        None,
        80,
        24,
    );
    let mut full = templates.ordinary_with_free(0);
    let (reqs_before, replies_before) = (full.requests().len(), full.replies().len());
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(client_a),
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-I", b"-t", &empty_pane_text],
        },
        &mut full,
    );
    assert_eq!(full.replies()[replies_before..].len(), 1);
    assert_eq!(
        full.replies()[replies_before].kind,
        ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        },
    );
    assert!(full.requests()[reqs_before..].is_empty());
    assert_eq!(full.dropped_requests(), 0);
    assert_display_message_stdin_succeeds(&mut rich, client_a, &empty_pane_text, empty_pane_id);

    for (free, name, tty) in [
        (0usize, b"u_b".as_slice(), b"/dev/pts/11".as_slice()),
        (1usize, b"u_c".as_slice(), b"/dev/pts/12".as_slice()),
    ] {
        let mut fresh = build_rich_multi_session_full();
        let mut scratch = Output::new();
        fresh.now += 1;
        submit_cli(
            &mut fresh.engine,
            fresh.now,
            &[
                b"split-window",
                b"-E",
                b"-t",
                b"s0:0.%1",
                b"-P",
                b"-F",
                b"#{pane_id}",
            ],
            &mut scratch,
        );
        let pane_text = match &scratch.replies()[0].kind {
            ReplyKind::Ok { lines } => lines[0].clone(),
            other => panic!("expected pane id, got {other:?}"),
        };
        let pane_id = PaneId::new(
            std::str::from_utf8(&pane_text[1..])
                .unwrap()
                .parse::<u32>()
                .unwrap(),
        );
        fresh.now += 1;
        let client = connect_client(
            &mut fresh.engine,
            fresh.now,
            name,
            tty,
            ClientKind::Terminal,
            None,
            80,
            24,
        );
        assert_split_stdin_fact_resume_refusal(
            &mut fresh,
            &mut templates,
            client,
            free,
            &pane_text,
            pane_id,
        );
        fresh.engine.check_invariants().unwrap();
    }
    rich.engine.check_invariants().unwrap();
}

#[test]
fn clear_history_wait_entry_refusal_preserves_history_size() {
    let mut templates = RoomTemplates::new();
    let mut rich = build_rich_multi_session_full();
    let mut out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::History(PaneHistory {
                size: 120,
                bytes: 8_192,
                ..PaneHistory::default()
            }),
        },
        &mut out,
    );
    assert_eq!(
        rich.engine.pane_meta(PaneId::new(0)).unwrap().history.size,
        120
    );

    let mut full = templates.ordinary_with_free(0);
    let (reqs_before, replies_before) = (full.requests().len(), full.replies().len());
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"clear-history", b"-t", b"%0"],
        &mut full,
    );
    assert_eq!(full.replies()[replies_before..].len(), 1);
    assert_eq!(
        full.replies()[replies_before].kind,
        ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        },
    );
    assert!(full.requests()[reqs_before..].is_empty());
    assert_eq!(full.dropped_requests(), 0);
    assert!(full.differences().is_empty());
    assert_eq!(
        rich.engine.pane_meta(PaneId::new(0)).unwrap().history.size,
        120
    );

    out.clear();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"clear-history", b"-t", b"%0"],
        &mut out,
    );
    let clear_req = out
        .requests()
        .iter()
        .find_map(|req| match req.kind {
            RequestKind::ClearPaneHistory {
                pane,
                hyperlinks: ClearHyperlinks::Keep,
            } if pane == PaneId::new(0) => Some(req.id),
            _ => None,
        })
        .expect("clear-history emitted ClearPaneHistory");
    out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: clear_req,
            outcome: CompletionOutcome::PaneHistoryCleared,
        },
        &mut out,
    );
    assert_eq!(out.replies().len(), 1);
    assert_eq!(out.replies()[0].kind, ReplyKind::Ok { lines: Vec::new() });
    assert_eq!(
        rich.engine.pane_meta(PaneId::new(0)).unwrap().history.size,
        0
    );
    rich.engine.check_invariants().unwrap();
}

#[test]
fn copy_mode_initial_scroll_refusal_leaves_pane_out_of_copy_mode() {
    let mut templates = RoomTemplates::new();
    let (mut engine, _controls, mut now) = setup_filler_engine(1);
    for args in [
        &[b"copy-mode".as_slice(), b"-u", b"-t", b"%0"][..],
        &[b"copy-mode".as_slice(), b"-u", b"-d", b"-t", b"%0"][..],
    ] {
        let mut out = templates.ordinary_with_free(1);
        let (reqs_before, replies_before) = (out.requests().len(), out.replies().len());
        now += 1;
        submit_cli(&mut engine, now, args, &mut out);
        assert_eq!(out.replies()[replies_before..].len(), 1);
        assert_eq!(
            out.replies()[replies_before].kind,
            ReplyKind::Error {
                message: b"output request limit reached".to_vec(),
            },
        );
        assert!(out.requests()[reqs_before..].is_empty());
        assert_eq!(out.dropped_requests(), 0);
        assert_eq!(engine.pane_top_mode(PaneId::new(0)), None);
    }

    let mut out = templates.ordinary_with_free(2);
    let (reqs_before, replies_before) = (out.requests().len(), out.replies().len());
    now += 1;
    submit_cli(
        &mut engine,
        now,
        &[b"copy-mode", b"-u", b"-t", b"%0"],
        &mut out,
    );
    assert!(out.replies()[replies_before..].is_empty());
    assert_eq!(out.dropped_requests(), 0);
    assert_eq!(
        engine.pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Copy)
    );
    let copy_req = out.requests()[reqs_before..]
        .iter()
        .find_map(|req| match &req.kind {
            RequestKind::CopyModeAction {
                pane,
                action: CopyAction::PageUp,
                ..
            } if *pane == PaneId::new(0) => Some(req.id),
            _ => None,
        })
        .expect("copy-mode -u emitted CopyModeAction::PageUp");
    let mut finish = Output::new();
    now += 1;
    engine.submit(
        now,
        Input::Completion {
            request: copy_req,
            outcome: CompletionOutcome::CopyModeDone {
                exited: false,
                copied: None,
                pipe_command: None,
            },
        },
        &mut finish,
    );
    assert_eq!(finish.replies().len(), 1);
    assert_eq!(
        finish.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    engine.check_invariants().unwrap();
}

#[test]
fn copy_mode_mouse_scroll_refusal_leaves_pane_out_of_copy_mode() {
    let mut templates = RoomTemplates::new();
    let mut rich = build_rich_multi_session_full();
    let mut out = templates.ordinary_with_free(3);
    let (reqs_before, replies_before) = (out.requests().len(), out.replies().len());
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.term0),
            caller: Caller::empty(),
            arguments: &[b"copy-mode", b"-S", b"-t", b"%0"],
        },
        &mut out,
    );
    assert_eq!(out.replies()[replies_before..].len(), 1);
    assert_eq!(
        out.replies()[replies_before].kind,
        ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        },
    );
    assert_eq!(out.dropped_requests(), 0);
    assert!(
        out.requests()[reqs_before..]
            .iter()
            .all(|req| matches!(req.kind, RequestKind::ClientMessage { .. })),
    );
    assert_eq!(rich.engine.pane_top_mode(PaneId::new(0)), None);

    let mut ok_out = Output::new();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Command {
            client: Some(rich.term0),
            caller: Caller::empty(),
            arguments: &[b"copy-mode", b"-S", b"-t", b"%0"],
        },
        &mut ok_out,
    );
    assert_eq!(
        rich.engine.pane_top_mode(PaneId::new(0)),
        Some(PaneModeKind::Copy)
    );
    let scroll_req = ok_out
        .requests()
        .iter()
        .find_map(|req| match &req.kind {
            RequestKind::CopyModeAction {
                pane,
                action: CopyAction::ScrollToMouse { scroll_exit: false },
                ..
            } if *pane == PaneId::new(0) => Some(req.id),
            _ => None,
        })
        .expect("copy-mode -S emitted CopyModeAction::ScrollToMouse");
    ok_out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: scroll_req,
            outcome: CompletionOutcome::CopyModeDone {
                exited: false,
                copied: None,
                pipe_command: None,
            },
        },
        &mut ok_out,
    );
    assert_eq!(ok_out.replies().len(), 1);
    assert_eq!(
        ok_out.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    rich.engine.check_invariants().unwrap();
}

#[test]
fn send_keys_copy_action_refusal_preserves_repeat_and_settings() {
    let mut templates = RoomTemplates::new();
    let mut rich = build_rich_multi_session_full();
    let mut out = Output::new();
    for args in [
        &[b"copy-mode".as_slice(), b"-t", b"%0"][..],
        &[b"send-keys".as_slice(), b"-t", b"%0", b"-N", b"5"][..],
    ] {
        out.clear();
        rich.now += 1;
        submit_cli(&mut rich.engine, rich.now, args, &mut out);
    }
    let view = rich
        .engine
        .pane_copy_view(PaneId::new(0), rich.now)
        .unwrap();
    assert_eq!(view.repeat_prefix, 5);
    assert!(view.settings.search.is_none());

    let mut full = templates.ordinary_with_free(0);
    let (reqs_before, replies_before) = (full.requests().len(), full.replies().len());
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[
            b"send-keys",
            b"-t",
            b"%0",
            b"-N",
            b"7",
            b"-X",
            b"search-forward",
            b"needle",
        ],
        &mut full,
    );
    assert_eq!(full.replies()[replies_before..].len(), 1);
    assert_eq!(
        full.replies()[replies_before].kind,
        ReplyKind::Error {
            message: b"output request limit reached".to_vec(),
        },
    );
    assert!(full.requests()[reqs_before..].is_empty());
    assert_eq!(full.dropped_requests(), 0);
    let view = rich
        .engine
        .pane_copy_view(PaneId::new(0), rich.now)
        .unwrap();
    assert_eq!(view.repeat_prefix, 5);
    assert!(view.settings.search.is_none());

    out.clear();
    rich.now += 1;
    submit_cli(
        &mut rich.engine,
        rich.now,
        &[b"send-keys", b"-t", b"%0", b"-X", b"cursor-down"],
        &mut out,
    );
    let down_req = out
        .requests()
        .iter()
        .find_map(|req| match &req.kind {
            RequestKind::CopyModeAction {
                pane,
                action: CopyAction::CursorDown,
                repeat_count: 5,
                ..
            } if *pane == PaneId::new(0) => Some(req.id),
            _ => None,
        })
        .expect("send-keys -X cursor-down kept repeat_count 5");
    out.clear();
    rich.now += 1;
    rich.engine.submit(
        rich.now,
        Input::Completion {
            request: down_req,
            outcome: CompletionOutcome::CopyModeDone {
                exited: false,
                copied: None,
                pipe_command: None,
            },
        },
        &mut out,
    );
    assert_eq!(out.replies().len(), 1);
    assert_eq!(out.replies()[0].kind, ReplyKind::Ok { lines: Vec::new() });
    rich.engine.check_invariants().unwrap();
}
