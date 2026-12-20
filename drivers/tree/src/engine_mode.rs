use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, ClientViewBuffer, ClientViewError, CompletionOutcome,
    EngineStartup, ExpandError, HostInfo, Input, JobStderr, MenuBorderLines, MenuOverlay,
    MouseButton, MouseEncoding, MouseEventKind, MouseModifiers, Output, PaneFact, PaneFactAnswer,
    PaneFactAnswerValue, PaneFactQuery, PaneFactQueryKind, PaneModeKind, PromptViewBuffer,
    RawMouseEvent, ReplyKind, RequestId, RequestKind, TerminalFeatures, TreePreviewKind,
    TreeViewBuffer,
};
use multiplexer_sim::{ClientAction, OwnedPaneFactValue, Sim};
use multiplexer_state::{ClientId, Limits, PaneId};
use multiplexer_text::key::KeyCode;
use multiplexer_view::{Attributes, BorderCellType, RunKind, SpanKind, StatusSpanView};

use crate::encode_hex;
use crate::parse::{decode_hex, parse_key_name};

const DEFAULT_TIME_MS: u64 = 1_700_000_000_000;
const DEADLINE_STEPS_MAX: u32 = 64;
const FORMAT_FACT_ROUNDS_MAX: usize = 8;
const JOB_OUTPUT_BYTES_MAX: usize = 1024 * 1024;
const JOB_TIMEOUT: Duration = Duration::from_secs(5);
const JOB_POLL_SLEEP: Duration = Duration::from_millis(2);

struct EngineClientSpec {
    session: Vec<u8>,
    name: Vec<u8>,
    tty: Vec<u8>,
    width: u32,
    height: u32,
}

struct PaneFactSpec {
    pane: PaneId,
    title: Vec<u8>,
    command: Vec<u8>,
    tty: Vec<u8>,
    pid: u32,
    path: Vec<u8>,
}

enum EngineStep {
    Key(KeyCode),
    Mouse(RawMouseEvent),
    AdvanceMs(u64),
    Prompt(Vec<u8>),
    Confirm(KeyCode),
    PromptCancel,
    Resize(u32, u32),
    SetNow(u64),
    Snapshot,
    SnapshotPrompt,
    SyncPaneFact(PaneFactSpec),
    Command(Vec<Vec<u8>>),
    NextStartPid(u32),
}

struct EngineScenario {
    host: Vec<u8>,
    cwd: Vec<u8>,
    now_ms: u64,
    files: Vec<(Vec<u8>, Vec<u8>)>,
    setup: Vec<Vec<Vec<u8>>>,
    clients: Vec<EngineClientSpec>,
    pane_facts: Vec<PaneFactSpec>,
    pane_history_all_bytes: BTreeMap<PaneId, Vec<u8>>,
    target_pane: PaneId,
    open_cmd: Vec<Vec<u8>>,
    steps: Vec<EngineStep>,
    check_options: Vec<Vec<u8>>,
}

struct PendingFormatJob {
    id: RequestId,
    command: Vec<u8>,
    directory: Option<Vec<u8>>,
    environment: Vec<(Vec<u8>, Vec<u8>)>,
    stderr: JobStderr,
}

struct EngineDriverCtx<'a> {
    sim: Sim,
    client: ClientId,
    target_pane: PaneId,
    cwd: &'a [u8],
    pane_history_all_bytes: &'a BTreeMap<PaneId, Vec<u8>>,
    seen_actions: usize,
    step_fixes: Vec<&'static str>,
    tree_buf: TreeViewBuffer,
    client_buf: ClientViewBuffer,
    prompt_buf: PromptViewBuffer,
    pending_jobs: Vec<PendingFormatJob>,
    snapshots: Vec<EngineSnapshot>,
    prompt_capture: Option<PromptCapture>,
}

struct SnapshotRow {
    line_index: u32,
    selected: bool,
    tagged: bool,
    rendered: String,
}

struct EngineSnapshot {
    width: u32,
    height: u32,
    tree_height: u32,
    offset: u32,
    current_row: Option<u32>,
    preview_box: Option<(u32, u32, u32, u32)>,
    preview_inner: Option<(u32, u32, u32, u32)>,
    preview_title: Option<Vec<u8>>,
    preview_scroll: Option<(bool, bool)>,
    preview_kind: TreePreviewKind,
    help_visible: bool,
    help_box: Option<(u32, u32, u32, u32)>,
    fixes: Vec<&'static str>,
    rows: Vec<SnapshotRow>,
    screen_lines: Vec<String>,
}

struct PromptCapture {
    label: Vec<u8>,
    initial: Vec<u8>,
    rendered: Vec<u8>,
    span_text: String,
}

pub(crate) fn run_engine_mode(lines: &[String]) -> Result<(), String> {
    let scenario = parse_engine_scenario(lines)?;
    let mut sim = create_sim(&scenario)?;
    let primary_client = setup_engine(&mut sim, &scenario)?;
    let seen_actions = sim.client_actions().len();
    let mut ctx = EngineDriverCtx {
        sim,
        client: primary_client,
        target_pane: scenario.target_pane,
        cwd: &scenario.cwd,
        pane_history_all_bytes: &scenario.pane_history_all_bytes,
        seen_actions,
        step_fixes: Vec::new(),
        tree_buf: TreeViewBuffer::new(),
        client_buf: ClientViewBuffer::new(),
        prompt_buf: PromptViewBuffer::new(),
        pending_jobs: Vec::new(),
        snapshots: Vec::new(),
        prompt_capture: None,
    };
    let _ = build_tree_view_hosted(&mut ctx)?;
    refresh_client_view_for_timers(&mut ctx, primary_client)?;

    for step in &scenario.steps {
        run_engine_step(&mut ctx, step)?;
    }

    let top_mode = ctx
        .sim
        .engine()
        .pane_mode_info(ctx.target_pane)
        .and_then(|info| info.top);
    let closed = !matches!(
        top_mode,
        Some(
            PaneModeKind::Tree
                | PaneModeKind::Buffer
                | PaneModeKind::Client
                | PaneModeKind::Customize
        )
    );
    let final_view = if closed {
        None
    } else {
        Some(capture_tree_snapshot(&mut ctx)?)
    };
    let option_values = read_checked_options(&mut ctx.sim, &scenario.check_options);
    ctx.sim
        .engine()
        .check_invariants()
        .map_err(|err| format!("invariant failed: {err:?}"))?;

    let mut out = io::stdout().lock();
    write_engine_report(
        &mut out,
        closed,
        &ctx.step_fixes,
        &option_values,
        ctx.prompt_capture.as_ref(),
        &ctx.snapshots,
        final_view.as_ref(),
    )
    .map_err(|err| format!("writing stdout: {err}"))?;
    log_engine_fixes(&ctx.step_fixes, &ctx.snapshots, final_view.as_ref());
    Ok(())
}

fn create_sim(scenario: &EngineScenario) -> Result<Sim, String> {
    let limits = Limits {
        sessions: 64,
        windows: 128,
        links: 256,
        panes: 256,
        panes_per_window: 64,
        queue_depth: 512,
    };
    let startup = EngineStartup {
        global_environment: vec![b"TZ=UTC".to_vec()],
        ..EngineStartup::default()
    };
    let mut sim = Sim::try_new_with_startup(limits, &startup).map_err(|err| err.to_string())?;
    if !scenario.host.is_empty() {
        sim.set_host_info(HostInfo {
            host: scenario.host.clone(),
            ..HostInfo::default()
        });
    }
    sim.advance_ms(scenario.now_ms);
    Ok(sim)
}

fn setup_engine(sim: &mut Sim, scenario: &EngineScenario) -> Result<ClientId, String> {
    for (path, data) in &scenario.files {
        sim.set_file(path.clone(), data.clone());
    }
    let caller = Caller {
        directory: (!scenario.cwd.is_empty()).then_some(scenario.cwd.as_slice()),
        ..Caller::empty()
    };
    for argv in &scenario.setup {
        run_checked_caller(sim, None, caller, argv)?;
    }
    let mut primary: Option<ClientId> = None;
    for spec in &scenario.clients {
        let step = sim.submit_input(Input::ClientConnected {
            name: &spec.name,
            tty: &spec.tty,
            kind: ClientKind::Terminal,
            session: None,
            width: spec.width,
            height: spec.height,
            features: TerminalFeatures::UTF8
                .union(TerminalFeatures::RGB)
                .union(TerminalFeatures::HYPERLINKS),
            peer: ClientPeer::ServerOwner,
        });
        let cid = match step.replies.first().map(|r| &r.kind) {
            Some(ReplyKind::ClientConnected { client }) => *client,
            other => return Err(format!("expected ClientConnected, got {other:?}")),
        };
        run_checked(
            sim,
            Some(cid),
            &[
                b"attach-session".to_vec(),
                b"-t".to_vec(),
                spec.session.clone(),
            ],
        )?;
        if primary.is_none() {
            primary = Some(cid);
        }
    }
    for fact in &scenario.pane_facts {
        apply_pane_fact(sim, fact);
    }
    let primary_client = primary.ok_or_else(|| "missing primary client".to_owned())?;
    if !scenario.open_cmd.is_empty() {
        run_checked(sim, Some(primary_client), &scenario.open_cmd)?;
    }
    Ok(primary_client)
}

fn apply_pane_fact(sim: &mut Sim, fact: &PaneFactSpec) {
    let _ = sim.set_pane_fact(fact.pane, PaneFact::Title(&fact.title));
    let _ = sim.set_pane_fact(fact.pane, PaneFact::CurrentCommand(&fact.command));
    let _ = sim.set_pane_fact(fact.pane, PaneFact::Tty(&fact.tty));
    let _ = sim.set_pane_fact(fact.pane, PaneFact::CurrentPid(fact.pid));
    let _ = sim.set_pane_fact(fact.pane, PaneFact::WorkingDirectory(&fact.path));
}

fn run_engine_step(ctx: &mut EngineDriverCtx<'_>, step: &EngineStep) -> Result<(), String> {
    match step {
        EngineStep::Key(code) | EngineStep::Confirm(code) => {
            let outcome = ctx.sim.send_key(ctx.client, *code);
            collect_step_differences(&outcome.differences, &mut ctx.step_fixes);
            disconnect_detached_clients(&mut ctx.sim, &mut ctx.seen_actions);
            let _ = build_tree_view_hosted(ctx)?;
        }
        EngineStep::Mouse(event) => {
            let outcome = ctx.sim.send_mouse(ctx.client, *event);
            collect_step_differences(&outcome.differences, &mut ctx.step_fixes);
            disconnect_detached_clients(&mut ctx.sim, &mut ctx.seen_actions);
            let _ = build_tree_view_hosted(ctx)?;
        }
        EngineStep::AdvanceMs(delta_ms) => {
            let target = ctx.sim.now_ms().saturating_add(*delta_ms);
            advance_to_ms(ctx, target)?;
            complete_pending_jobs(ctx)?;
        }
        EngineStep::Prompt(text) => {
            send_literal_prompt_keys(&mut ctx.sim, ctx.client, text, &mut ctx.step_fixes)?;
            disconnect_detached_clients(&mut ctx.sim, &mut ctx.seen_actions);
            let _ = build_tree_view_hosted(ctx)?;
        }
        EngineStep::PromptCancel => {
            let key = parse_key_name("C-c")?;
            let outcome = ctx.sim.send_key(ctx.client, key);
            collect_step_differences(&outcome.differences, &mut ctx.step_fixes);
            disconnect_detached_clients(&mut ctx.sim, &mut ctx.seen_actions);
            let _ = build_tree_view_hosted(ctx)?;
        }
        EngineStep::Resize(w, h) => {
            let outcome = ctx.sim.submit_input(Input::ClientResized {
                client: ctx.client,
                width: *w,
                height: *h,
            });
            collect_step_differences(&outcome.differences, &mut ctx.step_fixes);
            let _ = build_tree_view_hosted(ctx)?;
        }
        EngineStep::SetNow(ms) => {
            let delta = ms.saturating_sub(ctx.sim.now_ms());
            if delta > 0 {
                ctx.sim.advance_ms(delta);
            }
        }
        EngineStep::Snapshot => {
            let snap = capture_tree_snapshot(ctx)?;
            ctx.snapshots.push(snap);
        }
        EngineStep::SnapshotPrompt => {
            ctx.prompt_capture =
                capture_prompt_snapshot(&ctx.sim, ctx.target_pane, &mut ctx.prompt_buf)?;
        }
        EngineStep::SyncPaneFact(fact) => {
            apply_pane_fact(&mut ctx.sim, fact);
        }
        EngineStep::Command(argv) => {
            run_outside_command(ctx, argv)?;
        }
        EngineStep::NextStartPid(pid) => {
            ctx.sim.set_next_start_pid(*pid);
        }
    }
    Ok(())
}

fn run_outside_command(ctx: &mut EngineDriverCtx<'_>, argv: &[Vec<u8>]) -> Result<(), String> {
    let caller = Caller {
        directory: (!ctx.cwd.is_empty()).then_some(ctx.cwd),
        ..Caller::empty()
    };
    let refs: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
    let outcome = ctx.sim.run_list_as(None, caller, &refs);
    for reply in &outcome.replies {
        match &reply.kind {
            ReplyKind::Ok { .. } | ReplyKind::OkRaw { .. } | ReplyKind::ClientConnected { .. } => {}
            ReplyKind::Error { message } => {
                return Err(format!(
                    "command {:?} failed: {}",
                    argv.iter()
                        .map(|a| String::from_utf8_lossy(a).into_owned())
                        .collect::<Vec<_>>(),
                    String::from_utf8_lossy(message)
                ));
            }
            ReplyKind::ExitStatus { status, .. } => {
                return Err(format!("command exited with status {status}"));
            }
            ReplyKind::NotBuilt { reason } => {
                return Err(format!("command not built: {reason}"));
            }
        }
    }
    collect_step_differences(&outcome.differences, &mut ctx.step_fixes);
    disconnect_detached_clients(&mut ctx.sim, &mut ctx.seen_actions);
    Ok(())
}

fn build_tree_view_hosted(ctx: &mut EngineDriverCtx<'_>) -> Result<bool, String> {
    let mut answers: Vec<(PaneFactQuery, OwnedPaneFactValue)> = Vec::new();
    let mut output = Output::new();
    for _ in 0..FORMAT_FACT_ROUNDS_MAX {
        let borrowed: Vec<PaneFactAnswer<'_>> = answers
            .iter()
            .map(|(q, v)| PaneFactAnswer {
                query: q.as_ref(),
                value: match v {
                    OwnedPaneFactValue::Missing => PaneFactAnswerValue::Missing,
                    OwnedPaneFactValue::Bytes(b) => PaneFactAnswerValue::Bytes(b.as_slice()),
                    OwnedPaneFactValue::Search { matched_row } => PaneFactAnswerValue::Search {
                        matched_row: *matched_row,
                    },
                },
            })
            .collect();
        output.clear();
        let now_ms = ctx.sim.now_ms();
        match ctx
            .sim
            .engine_mut()
            .build_pane_tree_view_with_output_and_facts(
                ctx.target_pane,
                now_ms,
                0,
                0,
                &borrowed,
                &mut ctx.tree_buf,
                &mut output,
            ) {
            Ok(present) => {
                collect_pending_jobs(&output, &mut ctx.pending_jobs);
                return Ok(present);
            }
            Err(ClientViewError::Expand(ExpandError::NeedFacts(queries))) => {
                for query in queries {
                    let value = resolve_pane_fact_query(&query, ctx.pane_history_all_bytes);
                    if let Some(slot) = answers.iter_mut().find(|(existing, _)| existing == &query)
                    {
                        slot.1 = value;
                    } else {
                        answers.push((query, value));
                    }
                }
            }
            Err(err) => return Err(err.to_string()),
        }
    }
    Err("pane tree view exceeded fact query rounds".to_owned())
}

fn resolve_pane_fact_query(
    query: &PaneFactQuery,
    pane_history_all_bytes: &BTreeMap<PaneId, Vec<u8>>,
) -> OwnedPaneFactValue {
    match query.kind {
        PaneFactQueryKind::HistoryAllBytes => pane_history_all_bytes
            .get(&query.pane)
            .map_or(OwnedPaneFactValue::Missing, |bytes| {
                OwnedPaneFactValue::Bytes(bytes.clone())
            }),
        _ => OwnedPaneFactValue::Missing,
    }
}

fn collect_pending_jobs(output: &Output, pending_jobs: &mut Vec<PendingFormatJob>) {
    for request in output.requests() {
        if let RequestKind::RunJob {
            command,
            directory,
            environment,
            stderr,
            ..
        } = &request.kind
        {
            pending_jobs.push(PendingFormatJob {
                id: request.id,
                command: command.clone(),
                directory: directory.clone(),
                environment: environment.clone(),
                stderr: *stderr,
            });
        }
    }
}

fn complete_pending_jobs(ctx: &mut EngineDriverCtx<'_>) -> Result<(), String> {
    let jobs = std::mem::take(&mut ctx.pending_jobs);
    for job in jobs {
        let (status, output) = run_shell_job(&job, ctx.cwd)?;
        let _ = ctx.sim.submit_input(Input::Completion {
            request: job.id,
            outcome: CompletionOutcome::JobFinished {
                status,
                output: &output,
            },
        });
    }
    Ok(())
}

fn run_shell_job(job: &PendingFormatJob, default_cwd: &[u8]) -> Result<(i32, Vec<u8>), String> {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(OsStr::from_bytes(&job.command))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(match job.stderr {
            JobStderr::Discard => Stdio::null(),
            JobStderr::Capture => Stdio::piped(),
        });
    let dir = job
        .directory
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(default_cwd);
    if !dir.is_empty() {
        let path = Path::new(OsStr::from_bytes(dir));
        if path.is_dir() {
            cmd.current_dir(path);
        }
    }
    for (k, v) in &job.environment {
        cmd.env(OsStr::from_bytes(k), OsStr::from_bytes(v));
    }
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("spawn format job failed: {err}"))?;
    let Some(stdout) = child.stdout.take() else {
        return Err("format job missing stdout pipe".to_owned());
    };
    let (tx, rx) = mpsc::channel();
    let _reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let limit = u64::try_from(JOB_OUTPUT_BYTES_MAX).unwrap_or(u64::MAX);
        let res = stdout.take(limit).read_to_end(&mut buf).map(|_| buf);
        drop(tx.send(res));
    });
    wait_shell_job(&mut child, &rx)
}

fn wait_shell_job(
    child: &mut std::process::Child,
    rx: &mpsc::Receiver<io::Result<Vec<u8>>>,
) -> Result<(i32, Vec<u8>), String> {
    let deadline = Instant::now() + JOB_TIMEOUT;
    let mut status = None;
    let mut output = None;
    loop {
        if status.is_none() {
            status = child
                .try_wait()
                .map_err(|err| format!("wait format job failed: {err}"))?;
        }
        if output.is_none() {
            match rx.try_recv() {
                Ok(Ok(bytes)) => output = Some(bytes),
                Ok(Err(err)) => {
                    drop(child.kill());
                    drop(child.wait());
                    return Err(format!("read format job stdout failed: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => output = Some(Vec::new()),
            }
        }
        if let (Some(exit), Some(bytes)) = (status, &output) {
            let code = exit
                .code()
                .or_else(|| exit.signal().map(|sig| 128 + sig))
                .unwrap_or(1);
            return Ok((code, bytes.clone()));
        }
        if Instant::now() >= deadline {
            drop(child.kill());
            drop(child.wait());
            return Err("format job timed out".to_owned());
        }
        thread::sleep(JOB_POLL_SLEEP);
    }
}

fn collect_step_differences(
    differences: &[multiplexer_engine::Difference],
    out: &mut Vec<&'static str>,
) {
    for &diff in differences {
        let id = diff.quirk_id();
        if !out.contains(&id) {
            out.push(id);
        }
    }
}

fn refresh_client_view_for_timers(
    ctx: &mut EngineDriverCtx<'_>,
    cid: ClientId,
) -> Result<(), String> {
    match ctx
        .sim
        .build_client_view_with_requests(cid, &mut ctx.client_buf)
    {
        Ok(_)
        | Err(
            ClientViewError::Expand(ExpandError::NeedFacts(_)) | ClientViewError::ClientNotFound(_),
        ) => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

fn advance_to_ms(ctx: &mut EngineDriverCtx<'_>, target_ms: u64) -> Result<(), String> {
    for _ in 0..DEADLINE_STEPS_MAX {
        let Some(deadline) = ctx.sim.engine().deadline() else {
            break;
        };
        if deadline > target_ms {
            break;
        }
        let delta = deadline.saturating_sub(ctx.sim.now_ms());
        if delta > 0 {
            ctx.sim.advance_ms(delta);
        }
        let outcome = ctx.sim.submit_input(Input::Deadline);
        collect_step_differences(&outcome.differences, &mut ctx.step_fixes);
        let mut redraw_clients = Vec::new();
        for action in &outcome.client_actions {
            if let ClientAction::Redraw { client, .. } = action
                && !redraw_clients.contains(client)
            {
                redraw_clients.push(*client);
            }
        }
        disconnect_detached_clients(&mut ctx.sim, &mut ctx.seen_actions);
        for cid in redraw_clients {
            if ctx.sim.engine().state().client(cid).is_some() {
                refresh_client_view_for_timers(ctx, cid)?;
            }
        }
    }
    let rem = target_ms.saturating_sub(ctx.sim.now_ms());
    if rem > 0 {
        ctx.sim.advance_ms(rem);
    }
    Ok(())
}

fn disconnect_detached_clients(sim: &mut Sim, seen_actions: &mut usize) {
    let mut to_disconnect = Vec::new();
    for action in &sim.client_actions()[*seen_actions..] {
        match action {
            ClientAction::Detached { client, .. } | ClientAction::Ended { client, .. }
                if !to_disconnect.contains(client) =>
            {
                to_disconnect.push(*client);
            }
            _ => {}
        }
    }
    *seen_actions = sim.client_actions().len();
    for cid in to_disconnect {
        if sim.engine().state().client(cid).is_some() {
            let _ = sim.submit_input(Input::ClientDisconnected { client: cid });
        }
    }
}

fn send_literal_prompt_keys(
    sim: &mut Sim,
    client: ClientId,
    text: &[u8],
    step_fixes: &mut Vec<&'static str>,
) -> Result<(), String> {
    let as_str = std::str::from_utf8(text).map_err(|err| format!("prompt utf8: {err}"))?;
    for ch in as_str.chars() {
        let key = if ch == ' ' {
            parse_key_name("Space")?
        } else {
            KeyCode::from_unicode(ch)
        };
        let outcome = sim.send_key(client, key);
        collect_step_differences(&outcome.differences, step_fixes);
    }
    let enter = parse_key_name("Enter")?;
    let outcome = sim.send_key(client, enter);
    collect_step_differences(&outcome.differences, step_fixes);
    Ok(())
}

fn capture_tree_snapshot(ctx: &mut EngineDriverCtx<'_>) -> Result<EngineSnapshot, String> {
    let present = build_tree_view_hosted(ctx)?;
    if !present {
        return Err(format!(
            "pane %{} has no active tree mode",
            ctx.target_pane.raw()
        ));
    }
    let buf = &ctx.tree_buf;
    let rows = buf
        .rows()
        .iter()
        .map(|row| SnapshotRow {
            line_index: row.line_index,
            selected: row.selected,
            tagged: row.tagged,
            rendered: render_spans_line(row.spans(), buf.width()),
        })
        .collect::<Vec<_>>();
    let mut current_row = buf.current().map(|cur| cur.saturating_sub(buf.offset()));
    let mut grid = render_tree_grid(buf);
    if let Some(prompt_cy) = apply_pane_prompt_overlay(ctx, &mut grid) {
        current_row = Some(prompt_cy);
    }
    if let Some(overlay_cy) = apply_client_overlays(
        &ctx.sim,
        ctx.client,
        ctx.target_pane,
        &mut ctx.client_buf,
        &mut grid,
    ) {
        current_row = Some(overlay_cy);
    }
    let screen_lines = grid.into_lines();
    let buf = &ctx.tree_buf;
    let preview_box = buf
        .preview_visible()
        .then_some(buf.preview_box())
        .map(|r| (r.x, r.y, r.width, r.height));
    let preview_inner = buf
        .preview_visible()
        .then_some(buf.preview_inner())
        .map(|r| (r.x, r.y, r.width, r.height));
    let preview_title = if buf.preview_visible() && !buf.preview_title().is_empty() {
        Some(buf.preview_title().to_vec())
    } else {
        None
    };
    let preview_scroll = (buf.preview_visible()
        && buf.preview_kind() == TreePreviewKind::PaneSlots)
        .then_some((buf.preview_scroll_left(), buf.preview_scroll_right()));
    let help_box = (buf.help_visible() && buf.help_box().width > 0 && buf.help_box().height > 0)
        .then_some(buf.help_box())
        .map(|r| (r.x, r.y, r.width, r.height));
    Ok(EngineSnapshot {
        width: buf.width(),
        height: buf.height(),
        tree_height: buf.list_height(),
        offset: buf.offset(),
        current_row,
        preview_box,
        preview_inner,
        preview_title,
        preview_scroll,
        preview_kind: buf.preview_kind(),
        help_visible: buf.help_visible(),
        help_box,
        fixes: collect_snapshot_fixes(buf),
        rows,
        screen_lines,
    })
}

fn collect_snapshot_fixes(buf: &TreeViewBuffer) -> Vec<&'static str> {
    let mut fixes = Vec::new();
    if let Some(fix) = buf.fix() {
        fixes.push(fix.quirk_id());
    }
    for &fix in buf.customize_fixes() {
        if !fixes.contains(&fix) {
            fixes.push(fix);
        }
    }
    fixes
}

fn apply_pane_prompt_overlay(ctx: &mut EngineDriverCtx<'_>, grid: &mut ScreenGrid) -> Option<u32> {
    let present = ctx
        .sim
        .engine()
        .build_pane_prompt_view(ctx.target_pane, ctx.sim.now_ms(), 0, 0, &mut ctx.prompt_buf)
        .ok()?;
    if !present {
        return None;
    }
    let prompt_buf = &ctx.prompt_buf;
    let row = prompt_buf.row();
    let ax = prompt_buf.area_x();
    let aw = prompt_buf.area_width();
    if prompt_buf.draw().fill().is_some() {
        for dx in 0..aw {
            grid.put_char(ax.saturating_add(dx), row, ' ');
        }
    }
    grid.draw_spans(
        ax,
        row,
        aw,
        prompt_buf.spans().filter(|s| s.kind == SpanKind::Drawn),
    );
    Some(row)
}

fn apply_client_overlays(
    sim: &Sim,
    client: ClientId,
    pane: PaneId,
    client_buf: &mut ClientViewBuffer,
    grid: &mut ScreenGrid,
) -> Option<u32> {
    if sim.build_client_view(client, client_buf).is_err() {
        return None;
    }
    let (pane_x, pane_y) = sim
        .engine()
        .state()
        .pane(pane)
        .map_or((0, 0), |p| (p.rect.x, p.rect.y));
    let status_top = if client_buf.status_bar().status_row == Some(0) {
        client_buf.status_bar().status_lines
    } else {
        0
    };
    let mut overlay_cy =
        apply_floating_pane_overlay(sim, pane, pane_x, pane_y, status_top, client_buf, grid);
    if let Some(menu) = client_buf.menu() {
        render_menu_overlay(grid, menu, pane_x, pane_y);
        let menu_cy = match menu.selected {
            None => menu.y,
            Some(choice) => menu.y.saturating_add(1).saturating_add(choice),
        };
        overlay_cy = Some(menu_cy.saturating_add(status_top));
    }
    overlay_cy
}

fn apply_floating_pane_overlay(
    sim: &Sim,
    pane: PaneId,
    pane_x: u32,
    pane_y: u32,
    status_top: u32,
    client_buf: &ClientViewBuffer,
    grid: &mut ScreenGrid,
) -> Option<u32> {
    if !client_buf
        .panes()
        .iter()
        .any(|p| p.floating && p.pane != pane)
    {
        return None;
    }
    let pane_w = u32::try_from(grid.width).unwrap_or(0);
    let pane_h = u32::try_from(grid.height).unwrap_or(0);
    for run in client_buf.window_view().runs() {
        let Some(gy) = run.row.checked_sub(pane_y) else {
            continue;
        };
        if gy >= pane_h {
            continue;
        }
        let ch = match run.kind {
            RunKind::Border(cell) => border_cell_char(cell.cell_type),
            RunKind::Pane { pane: pkey, .. } if pkey.raw() != pane.raw() => ' ',
            _ => continue,
        };
        for dx in 0..run.len {
            let col = run.col.saturating_add(dx);
            if let Some(gx) = col.checked_sub(pane_x)
                && gx < pane_w
            {
                grid.put_char(gx, gy, ch);
            }
        }
    }
    let active_id = client_buf.active_pane()?;
    if active_id == pane {
        return None;
    }
    let active_view = client_buf.panes().iter().find(|p| p.pane == active_id)?;
    let cursor_y = sim
        .engine()
        .pane_meta(active_id)
        .map_or(0, |meta| meta.cursor.y);
    Some(
        active_view
            .rect
            .y
            .saturating_add(cursor_y)
            .saturating_add(status_top),
    )
}

const fn border_cell_char(cell_type: BorderCellType) -> char {
    match cell_type {
        BorderCellType::TopBottom => '\u{2502}',
        BorderCellType::LeftRight => '\u{2500}',
        BorderCellType::TopLeft => '\u{250c}',
        BorderCellType::TopRight => '\u{2510}',
        BorderCellType::BottomLeft => '\u{2514}',
        BorderCellType::BottomRight => '\u{2518}',
        BorderCellType::TopJoin => '\u{252c}',
        BorderCellType::BottomJoin => '\u{2534}',
        BorderCellType::LeftJoin => '\u{251c}',
        BorderCellType::RightJoin => '\u{2524}',
        BorderCellType::Join => '\u{253c}',
        BorderCellType::None => ' ',
    }
}

fn capture_prompt_snapshot(
    sim: &Sim,
    pane: PaneId,
    buf: &mut PromptViewBuffer,
) -> Result<Option<PromptCapture>, String> {
    let present = sim
        .engine()
        .build_pane_prompt_view(pane, sim.now_ms(), 0, 0, buf)
        .map_err(|err| err.to_string())?;
    if !present {
        return Ok(None);
    }
    let span_text = render_spans_line(buf.spans(), buf.area_width());
    Ok(Some(PromptCapture {
        label: buf.label().to_vec(),
        initial: buf.text().to_vec(),
        rendered: buf.rendered().to_vec(),
        span_text,
    }))
}

fn read_checked_options(sim: &mut Sim, names: &[Vec<u8>]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let step = sim.run_list_as(
            None,
            Caller::empty(),
            &[b"show-options", b"-gv", name.as_slice()],
        );
        let mut value = Vec::new();
        for reply in &step.replies {
            if let ReplyKind::Ok { lines } = &reply.kind
                && let Some(first) = lines.first()
            {
                value.clone_from(first);
            }
        }
        out.push((name.clone(), value));
    }
    out
}

fn run_checked(sim: &mut Sim, client: Option<ClientId>, argv: &[Vec<u8>]) -> Result<(), String> {
    run_checked_caller(sim, client, Caller::empty(), argv)
}

fn run_checked_caller(
    sim: &mut Sim,
    client: Option<ClientId>,
    caller: Caller<'_>,
    argv: &[Vec<u8>],
) -> Result<(), String> {
    let refs: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
    let step = sim.run_list_as(client, caller, &refs);
    for reply in &step.replies {
        match &reply.kind {
            ReplyKind::Ok { .. } | ReplyKind::OkRaw { .. } | ReplyKind::ClientConnected { .. } => {}
            ReplyKind::Error { message } => {
                return Err(format!(
                    "command {:?} failed: {}",
                    argv.iter()
                        .map(|a| String::from_utf8_lossy(a).into_owned())
                        .collect::<Vec<_>>(),
                    String::from_utf8_lossy(message)
                ));
            }
            ReplyKind::ExitStatus { status, .. } => {
                return Err(format!("command exited with status {status}"));
            }
            ReplyKind::NotBuilt { reason } => {
                return Err(format!("command not built: {reason}"));
            }
        }
    }
    Ok(())
}

struct ScreenGrid {
    width: usize,
    height: usize,
    cells: Vec<Vec<Option<String>>>,
}

impl ScreenGrid {
    fn new(width: u32, height: u32) -> Self {
        let w = width as usize;
        let h = height as usize;
        Self {
            width: w,
            height: h,
            cells: vec![vec![Some(" ".to_owned()); w]; h],
        }
    }

    fn put_char(&mut self, x: u32, y: u32, ch: char) {
        let xi = x as usize;
        let yi = y as usize;
        if yi < self.height && xi < self.width {
            self.cells[yi][xi] = Some(ch.to_string());
        }
    }

    fn draw_box(&mut self, x: u32, y: u32, w: u32, h: u32) {
        if w < 2 || h < 2 {
            return;
        }
        for dy in 0..h {
            for dx in 0..w {
                self.put_char(x + dx, y + dy, ' ');
            }
        }
        self.put_char(x, y, '\u{250c}');
        self.put_char(x + w - 1, y, '\u{2510}');
        self.put_char(x, y + h - 1, '\u{2514}');
        self.put_char(x + w - 1, y + h - 1, '\u{2518}');
        for dx in 1..w - 1 {
            self.put_char(x + dx, y, '\u{2500}');
            self.put_char(x + dx, y + h - 1, '\u{2500}');
        }
        for dy in 1..h - 1 {
            self.put_char(x, y + dy, '\u{2502}');
            self.put_char(x + w - 1, y + dy, '\u{2502}');
        }
    }

    fn draw_vline(&mut self, x: u32, y: u32, h: u32) {
        for dy in 0..h {
            self.put_char(x, y + dy, '\u{2502}');
        }
    }

    fn draw_hline(&mut self, x: u32, y: u32, w: u32) {
        for dx in 0..w {
            self.put_char(x + dx, y, '\u{2500}');
        }
    }

    fn draw_plain_text(&mut self, x: u32, y: u32, max_w: u32, text: &[u8]) {
        let yi = y as usize;
        if yi >= self.height {
            return;
        }
        let s = String::from_utf8_lossy(text);
        let mut col = 0u32;
        for ch in s.chars() {
            let w = char_cell_width(ch);
            if w == 0 {
                if col > 0 {
                    let prev = (x + col - 1) as usize;
                    if prev < self.width
                        && let Some(cell) = &mut self.cells[yi][prev]
                    {
                        cell.push(ch);
                    }
                }
                continue;
            }
            if col.saturating_add(w) > max_w {
                break;
            }
            let cx = (x + col) as usize;
            if cx < self.width {
                self.cells[yi][cx] = Some(ch.to_string());
                if w == 2 && cx + 1 < self.width {
                    self.cells[yi][cx + 1] = None;
                }
            }
            col = col.saturating_add(w);
        }
    }

    fn draw_spans<'a>(
        &mut self,
        x: u32,
        y: u32,
        max_w: u32,
        spans: impl Iterator<Item = StatusSpanView<'a>>,
    ) {
        let yi = y as usize;
        if yi >= self.height {
            return;
        }
        for span in spans {
            let is_acs = span.style.attrs.contains(Attributes::CHARSET);
            let mut col = span.col;
            if is_acs {
                for &byte in span.text {
                    if col >= max_w {
                        break;
                    }
                    self.put_char(x + col, y, acs_to_char(byte));
                    col = col.saturating_add(1);
                }
            } else {
                let s = String::from_utf8_lossy(span.text);
                for ch in s.chars() {
                    let w = char_cell_width(ch);
                    if w == 0 {
                        if col > 0 {
                            let prev = (x + col - 1) as usize;
                            if prev < self.width
                                && let Some(cell) = &mut self.cells[yi][prev]
                            {
                                cell.push(ch);
                            }
                        }
                        continue;
                    }
                    if col.saturating_add(w) > max_w {
                        break;
                    }
                    let cx = (x + col) as usize;
                    if cx < self.width {
                        self.cells[yi][cx] = Some(ch.to_string());
                        if w == 2 && cx + 1 < self.width {
                            self.cells[yi][cx + 1] = None;
                        }
                    }
                    col = col.saturating_add(w);
                }
            }
        }
    }

    fn into_lines(self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.height);
        for row in self.cells {
            let mut line = String::with_capacity(self.width);
            for cell in row.into_iter().flatten() {
                line.push_str(&cell);
            }
            let trimmed = line.trim_end_matches(' ').to_owned();
            out.push(trimmed);
        }
        out
    }
}

fn acs_to_char(byte: u8) -> char {
    match byte {
        b'+' => '\u{2192}',
        b',' => '\u{2190}',
        b'-' => '\u{2191}',
        b'.' => '\u{2193}',
        b'j' => '\u{2518}',
        b'k' => '\u{2510}',
        b'l' => '\u{250c}',
        b'm' => '\u{2514}',
        b'n' => '\u{253c}',
        b'q' => '\u{2500}',
        b't' => '\u{251c}',
        b'u' => '\u{2524}',
        b'v' => '\u{2534}',
        b'w' => '\u{252c}',
        b'x' => '\u{2502}',
        b'~' => '\u{00b7}',
        other => char::from(other),
    }
}

fn char_cell_width(ch: char) -> u32 {
    if ch == '\u{2066}' || ch == '\u{2069}' {
        return 0;
    }
    multiplexer_text::width::code_point(u32::from(ch))
}

fn render_spans_line<'a>(spans: impl Iterator<Item = StatusSpanView<'a>>, width: u32) -> String {
    let mut grid = ScreenGrid::new(width, 1);
    grid.draw_spans(0, 0, width, spans);
    grid.into_lines().into_iter().next().unwrap_or_default()
}

fn render_tree_grid(view: &TreeViewBuffer) -> ScreenGrid {
    let mut grid = ScreenGrid::new(view.width(), view.height());
    for (idx, row) in view.rows().iter().enumerate() {
        let Ok(y) = u32::try_from(idx) else {
            break;
        };
        grid.draw_spans(0, y, view.width(), row.spans());
    }
    if view.preview_visible() {
        render_tree_preview(&mut grid, view);
    }
    if view.help_visible() {
        render_tree_help(&mut grid, view);
    }
    if let Some(wbox) = view.waiting_box() {
        grid.draw_box(wbox.rect.x, wbox.rect.y, wbox.rect.width, wbox.rect.height);
        let max_w = wbox
            .rect
            .x
            .saturating_add(wbox.rect.width)
            .saturating_sub(wbox.text_x);
        grid.draw_plain_text(wbox.text_x, wbox.text_y, max_w, view.waiting_text());
    }
    grid
}

const fn menu_box_chars(
    lines: MenuBorderLines,
) -> (char, char, char, char, char, char, char, char) {
    match lines {
        MenuBorderLines::Single => (
            '\u{250c}', '\u{2510}', '\u{2514}', '\u{2518}', '\u{2500}', '\u{2502}', '\u{251c}',
            '\u{2524}',
        ),
        MenuBorderLines::Double => (
            '\u{2554}', '\u{2557}', '\u{255a}', '\u{255d}', '\u{2550}', '\u{2551}', '\u{2560}',
            '\u{2563}',
        ),
        MenuBorderLines::Heavy => (
            '\u{250f}', '\u{2513}', '\u{2517}', '\u{251b}', '\u{2501}', '\u{2503}', '\u{2523}',
            '\u{252b}',
        ),
        MenuBorderLines::Simple => ('+', '+', '+', '+', '-', '|', '+', '+'),
        MenuBorderLines::Rounded => (
            '\u{256d}', '\u{256e}', '\u{2570}', '\u{256f}', '\u{2500}', '\u{2502}', '\u{251c}',
            '\u{2524}',
        ),
        MenuBorderLines::Padded | MenuBorderLines::None => (' ', ' ', ' ', ' ', ' ', ' ', ' ', ' '),
    }
}

fn render_menu_overlay(grid: &mut ScreenGrid, menu: &MenuOverlay, pane_x: u32, pane_y: u32) {
    let w = menu.width;
    let h = menu.height;
    if w < 2 || h < 2 {
        return;
    }
    let Some(mx) = menu.x.checked_sub(pane_x) else {
        return;
    };
    let Some(my) = menu.y.checked_sub(pane_y) else {
        return;
    };
    let (tl, tr, bl, br, horiz, vert, ltee, rtee) = menu_box_chars(menu.border_lines);
    for dy in 0..h {
        for dx in 0..w {
            grid.put_char(mx.saturating_add(dx), my.saturating_add(dy), ' ');
        }
    }
    if menu.border_lines != MenuBorderLines::None {
        grid.put_char(mx, my, tl);
        grid.put_char(mx.saturating_add(w - 1), my, tr);
        grid.put_char(mx, my.saturating_add(h - 1), bl);
        grid.put_char(mx.saturating_add(w - 1), my.saturating_add(h - 1), br);
        for dx in 1..w - 1 {
            grid.put_char(mx.saturating_add(dx), my, horiz);
            grid.put_char(mx.saturating_add(dx), my.saturating_add(h - 1), horiz);
        }
        for dy in 1..h - 1 {
            grid.put_char(mx, my.saturating_add(dy), vert);
            grid.put_char(mx.saturating_add(w - 1), my.saturating_add(dy), vert);
        }
        if w > 4 {
            draw_menu_title(grid, mx.saturating_add(2), my, w - 4, menu);
        }
    }
    let inner_w = w.saturating_sub(4);
    for (idx, row) in menu.rows().iter().enumerate() {
        let Ok(dy) = u32::try_from(idx) else {
            break;
        };
        let ry = my.saturating_add(1).saturating_add(dy);
        if row.is_separator {
            if menu.border_lines != MenuBorderLines::None {
                grid.put_char(mx, ry, ltee);
                for dx in 1..w - 1 {
                    grid.put_char(mx.saturating_add(dx), ry, horiz);
                }
                grid.put_char(mx.saturating_add(w - 1), ry, rtee);
            }
        } else if inner_w > 0 {
            grid.draw_spans(mx.saturating_add(2), ry, inner_w, row.spans());
        }
    }
}

fn draw_menu_title(grid: &mut ScreenGrid, x: u32, y: u32, max_w: u32, menu: &MenuOverlay) {
    let yi = y as usize;
    if yi >= grid.height || max_w == 0 {
        return;
    }
    let mut scratch = ScreenGrid::new(max_w, 1);
    scratch.draw_spans(0, 0, max_w, menu.title().span_views());
    let row = &scratch.cells[0];
    let Some(first) = row
        .iter()
        .position(|cell| cell.as_deref().is_some_and(|s| s != " "))
    else {
        return;
    };
    let Some(last) = row
        .iter()
        .rposition(|cell| cell.as_deref().is_some_and(|s| s != " "))
    else {
        return;
    };
    let mut end = last;
    if end + 1 < row.len() && row[end + 1].is_none() {
        end += 1;
    }
    for (offset, cell) in row[first..=end].iter().enumerate() {
        let col = (x as usize).saturating_add(first).saturating_add(offset);
        if col < grid.width {
            grid.cells[yi][col].clone_from(cell);
        }
    }
}

fn render_tree_preview(grid: &mut ScreenGrid, view: &TreeViewBuffer) {
    let pbox = view.preview_box();
    let inner = view.preview_inner();
    grid.draw_box(pbox.x, pbox.y, pbox.width, pbox.height);
    if !view.preview_title().is_empty() && pbox.width > 2 {
        grid.draw_plain_text(pbox.x + 1, pbox.y, pbox.width - 2, view.preview_title());
    }
    match view.preview_kind() {
        TreePreviewKind::None => {}
        TreePreviewKind::PaneSlots => render_preview_slots(grid, view),
        TreePreviewKind::Lines => {
            for (idx, line) in view.preview_lines().iter().enumerate() {
                let Ok(dy) = u32::try_from(idx) else {
                    break;
                };
                if dy >= inner.height {
                    break;
                }
                grid.draw_spans(inner.x, inner.y + dy, inner.width, line.span_views());
            }
        }
    }
}

fn render_preview_slots(grid: &mut ScreenGrid, view: &TreeViewBuffer) {
    let inner = view.preview_inner();
    if view.preview_scroll_left() && inner.width > 2 {
        grid.draw_vline(inner.x + 2, inner.y, inner.height);
        grid.put_char(inner.x, inner.y + inner.height.div_euclid(2), '<');
    }
    if view.preview_scroll_right() && inner.width > 2 {
        grid.draw_vline(inner.x + inner.width - 3, inner.y, inner.height);
        grid.put_char(
            inner.x + inner.width - 1,
            inner.y + inner.height.div_euclid(2),
            '>',
        );
    }
    let slots = view.preview_slots();
    for (idx, slot) in slots.iter().enumerate() {
        if slot.has_label() && slot.rect.width >= 5 && slot.rect.height >= 3 {
            let label_w: u32 = slot.label_spans().map(|s| s.width).sum();
            if label_w > 0 && label_w + 4 <= slot.rect.width {
                let ox = (slot.rect.width - label_w + 1).div_euclid(2);
                let oy = (slot.rect.height + 1).div_euclid(2);
                grid.draw_box(slot.rect.x + ox - 2, slot.rect.y + oy - 1, label_w + 4, 3);
                grid.draw_spans(
                    slot.rect.x + ox,
                    slot.rect.y + oy,
                    label_w,
                    slot.label_spans(),
                );
            }
        }
        if idx + 1 < slots.len() {
            grid.draw_vline(slot.rect.x + slot.rect.width, inner.y, inner.height);
        }
    }
    if view.mode() == PaneModeKind::Client && inner.height > 0 {
        let status_lines = view.preview_lines();
        let line_count = u32::try_from(status_lines.len()).unwrap_or(0);
        let at_top = view.preview_client_status_at_top();
        let div_y = if at_top {
            inner.y.saturating_add(2)
        } else {
            inner
                .y
                .saturating_add(inner.height.saturating_sub(line_count.saturating_add(1)))
        };
        if div_y < inner.y.saturating_add(inner.height) {
            grid.draw_hline(inner.x, div_y, inner.width);
        }
        let status_y = if at_top {
            inner.y
        } else {
            inner
                .y
                .saturating_add(inner.height.saturating_sub(line_count))
        };
        for (idx, line) in status_lines.iter().enumerate() {
            let Ok(dy) = u32::try_from(idx) else {
                break;
            };
            let row_y = status_y.saturating_add(dy);
            if row_y >= inner.y.saturating_add(inner.height) {
                break;
            }
            grid.draw_spans(inner.x, row_y, inner.width, line.span_views());
        }
    }
}

fn render_tree_help(grid: &mut ScreenGrid, view: &TreeViewBuffer) {
    let hbox = view.help_box();
    if hbox.width < 2 || hbox.height < 2 {
        return;
    }
    grid.draw_box(hbox.x, hbox.y, hbox.width, hbox.height);
    let inner_w = hbox.width - 2;
    for (idx, line) in view.help_lines().iter().enumerate() {
        let Ok(dy) = u32::try_from(idx) else {
            break;
        };
        if dy + 2 >= hbox.height {
            break;
        }
        grid.draw_spans(hbox.x + 1, hbox.y + 1 + dy, inner_w, line.span_views());
    }
}

fn write_engine_report(
    out: &mut impl Write,
    closed: bool,
    step_fixes: &[&'static str],
    options: &[(Vec<u8>, Vec<u8>)],
    prompt: Option<&PromptCapture>,
    snapshots: &[EngineSnapshot],
    final_view: Option<&EngineSnapshot>,
) -> io::Result<()> {
    writeln!(out, "closed\t{}", u8::from(closed))?;
    if step_fixes.is_empty() {
        writeln!(out, "step_fixes\tnone")?;
    } else {
        writeln!(out, "step_fixes\t{}", step_fixes.join(","))?;
    }
    for (name, val) in options {
        writeln!(out, "option\t{}\t{}", encode_hex(name), encode_hex(val))?;
    }
    if let Some(p) = prompt {
        writeln!(
            out,
            "prompt\tengine\t{}\t{}\t{}\t{}",
            encode_hex(&p.label),
            encode_hex(&p.initial),
            encode_hex(&p.rendered),
            encode_hex(p.span_text.as_bytes()),
        )?;
    }
    writeln!(out, "snapshots\t{}", snapshots.len())?;
    for snap in snapshots {
        writeln!(out, "snapshot_begin")?;
        write_engine_snapshot(out, snap)?;
        writeln!(out, "snapshot_end")?;
    }
    if let Some(fv) = final_view {
        writeln!(out, "final_view_begin")?;
        write_engine_snapshot(out, fv)?;
        writeln!(out, "final_view_end")?;
    }
    Ok(())
}

fn write_engine_snapshot(out: &mut impl Write, snap: &EngineSnapshot) -> io::Result<()> {
    writeln!(out, "width\t{}", snap.width)?;
    writeln!(out, "height\t{}", snap.height)?;
    writeln!(out, "tree_height\t{}", snap.tree_height)?;
    writeln!(out, "offset\t{}", snap.offset)?;
    match snap.current_row {
        Some(pos) => writeln!(out, "current_row\t{pos}")?,
        None => writeln!(out, "current_row\t-")?,
    }
    match snap.preview_box {
        Some((x, y, w, h)) => writeln!(out, "preview_box\t{x}\t{y}\t{w}\t{h}")?,
        None => writeln!(out, "preview_box\tnone")?,
    }
    match snap.preview_inner {
        Some((x, y, w, h)) => writeln!(out, "preview_inner\t{x}\t{y}\t{w}\t{h}")?,
        None => writeln!(out, "preview_inner\tnone")?,
    }
    match &snap.preview_title {
        Some(title) => writeln!(out, "preview_title\t{}", encode_hex(title))?,
        None => writeln!(out, "preview_title\tnone")?,
    }
    match snap.preview_scroll {
        Some((l, r)) => writeln!(
            out,
            "preview_scroll\t0\t0\t0\t0\t{}\t{}",
            u8::from(l),
            u8::from(r)
        )?,
        None => writeln!(out, "preview_scroll\tnone")?,
    }
    let kind_name = match snap.preview_kind {
        TreePreviewKind::None => "none",
        TreePreviewKind::PaneSlots => "slots",
        TreePreviewKind::Lines => "lines",
    };
    writeln!(out, "preview_kind\t{kind_name}")?;
    writeln!(out, "help_visible\t{}", u8::from(snap.help_visible))?;
    match snap.help_box {
        Some((x, y, w, h)) => writeln!(out, "help_box\t{x}\t{y}\t{w}\t{h}")?,
        None => writeln!(out, "help_box\tnone")?,
    }
    if snap.fixes.is_empty() {
        writeln!(out, "fix\tnone")?;
    } else {
        writeln!(out, "fix\t{}", snap.fixes.join(","))?;
    }
    writeln!(out, "rows\t{}", snap.rows.len())?;
    for row in &snap.rows {
        writeln!(
            out,
            "row\t{}\t{}\t{}\t{}",
            row.line_index,
            u8::from(row.selected),
            u8::from(row.tagged),
            encode_hex(row.rendered.as_bytes())
        )?;
    }
    writeln!(out, "screen_lines\t{}", snap.screen_lines.len())?;
    for (idx, line) in snap.screen_lines.iter().enumerate() {
        writeln!(out, "screen_line\t{idx}\t{}", encode_hex(line.as_bytes()))?;
    }
    Ok(())
}

fn log_engine_fixes(
    step_fixes: &[&'static str],
    snapshots: &[EngineSnapshot],
    final_view: Option<&EngineSnapshot>,
) {
    let Some(path) = env::var_os("MUX_DIFFERENCES_LOG").filter(|val| !val.is_empty()) else {
        return;
    };
    let mut seen: Vec<&'static str> = Vec::new();
    for &fix in step_fixes {
        if !seen.contains(&fix) {
            seen.push(fix);
        }
    }
    for snap in snapshots.iter().chain(final_view) {
        for &fix in &snap.fixes {
            if !seen.contains(&fix) {
                seen.push(fix);
            }
        }
    }
    if seen.is_empty() {
        return;
    }
    let mut line = String::from("{\"quirks\":[");
    for (idx, fix) in seen.iter().enumerate() {
        if idx > 0 {
            line.push(',');
        }
        line.push('"');
        line.push_str(fix);
        line.push('"');
    }
    line.push_str("]}\n");
    match OpenOptions::new().create(true).append(true).open(path) {
        Ok(mut file) => {
            if let Err(err) = file.write_all(line.as_bytes()) {
                eprintln!("differences log write error: {err}");
            }
        }
        Err(err) => eprintln!("differences log open error: {err}"),
    }
}

fn parse_engine_scenario(lines: &[String]) -> Result<EngineScenario, String> {
    let mut scenario = EngineScenario {
        host: Vec::new(),
        cwd: Vec::new(),
        now_ms: DEFAULT_TIME_MS,
        files: Vec::new(),
        setup: Vec::new(),
        clients: Vec::new(),
        pane_facts: Vec::new(),
        pane_history_all_bytes: BTreeMap::new(),
        target_pane: PaneId::new(0),
        open_cmd: Vec::new(),
        steps: Vec::new(),
        check_options: Vec::new(),
    };
    for (idx, raw) in lines.iter().enumerate() {
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        parse_engine_line(&mut scenario, line).map_err(|err| format!("line {}: {err}", idx + 1))?;
    }
    Ok(scenario)
}

fn parse_engine_line(sc: &mut EngineScenario, line: &str) -> Result<(), String> {
    let fields: Vec<&str> = line.split('\t').collect();
    match fields.as_slice() {
        ["host", hex] => sc.host = decode_hex(hex)?,
        ["cwd", hex] => sc.cwd = decode_hex(hex)?,
        ["now", ms] => sc.now_ms = parse_u64(ms)?,
        ["file", path_hex, data_hex] => sc
            .files
            .push((decode_hex(path_hex)?, decode_hex(data_hex)?)),
        ["setup", rest @ ..] => sc.setup.push(decode_hex_list(rest)?),
        ["client", sess, name, tty, w, h] => sc.clients.push(EngineClientSpec {
            session: decode_hex(sess)?,
            name: decode_hex(name)?,
            tty: decode_hex(tty)?,
            width: parse_u32(w)?,
            height: parse_u32(h)?,
        }),
        ["pane_fact", pane_str, title, cmd, tty, proc_pid, path] => {
            sc.pane_facts
                .push(parse_pane_fact(pane_str, title, cmd, tty, proc_pid, path)?);
        }
        ["pane_history_all_bytes", pane_str, hex] => {
            sc.pane_history_all_bytes
                .insert(PaneId::new(parse_u32(pane_str)?), decode_hex(hex)?);
        }
        ["sync_pane_fact", pane_str, title, cmd, tty, proc_pid, path] => {
            sc.steps.push(EngineStep::SyncPaneFact(parse_pane_fact(
                pane_str, title, cmd, tty, proc_pid, path,
            )?));
        }
        ["target_pane", pid] => sc.target_pane = PaneId::new(parse_u32(pid)?),
        ["open", rest @ ..] => sc.open_cmd = decode_hex_list(rest)?,
        ["command", rest @ ..] => sc.steps.push(EngineStep::Command(decode_hex_list(rest)?)),
        ["next_start_pid", pid] => sc.steps.push(EngineStep::NextStartPid(parse_u32(pid)?)),
        ["key", key_name] => sc.steps.push(EngineStep::Key(parse_key_name(key_name)?)),
        ["mouse", action, button, x, y, mods] => {
            sc.steps.push(EngineStep::Mouse(parse_mouse_event(
                action, button, x, y, mods,
            )?));
        }
        ["advance_ms", ms] => sc.steps.push(EngineStep::AdvanceMs(parse_u64(ms)?)),
        ["prompt", text_hex] => sc.steps.push(EngineStep::Prompt(decode_hex(text_hex)?)),
        ["confirm", key_name] => sc
            .steps
            .push(EngineStep::Confirm(parse_key_name(key_name)?)),
        ["prompt_cancel"] => sc.steps.push(EngineStep::PromptCancel),
        ["resize", w, h] => sc
            .steps
            .push(EngineStep::Resize(parse_u32(w)?, parse_u32(h)?)),
        ["set_now", ms] => sc.steps.push(EngineStep::SetNow(parse_u64(ms)?)),
        ["snapshot"] => sc.steps.push(EngineStep::Snapshot),
        ["snapshot_prompt"] => sc.steps.push(EngineStep::SnapshotPrompt),
        ["check_option", name_hex] => sc.check_options.push(decode_hex(name_hex)?),
        _ => return Err(format!("unknown engine directive: {line}")),
    }
    Ok(())
}

fn parse_pane_fact(
    pane_str: &str,
    title: &str,
    cmd: &str,
    tty: &str,
    proc_pid: &str,
    path: &str,
) -> Result<PaneFactSpec, String> {
    Ok(PaneFactSpec {
        pane: PaneId::new(parse_u32(pane_str)?),
        title: decode_hex(title)?,
        command: decode_hex(cmd)?,
        tty: decode_hex(tty)?,
        pid: parse_u32(proc_pid)?,
        path: decode_hex(path)?,
    })
}

fn decode_hex_list(fields: &[&str]) -> Result<Vec<Vec<u8>>, String> {
    if fields.is_empty() {
        return Err("empty argv list".to_owned());
    }
    let mut out = Vec::with_capacity(fields.len());
    for field in fields {
        out.push(decode_hex(field)?);
    }
    Ok(out)
}

fn parse_u32(s: &str) -> Result<u32, String> {
    s.parse::<u32>()
        .map_err(|err| format!("invalid u32 {s}: {err}"))
}

fn parse_u64(s: &str) -> Result<u64, String> {
    s.parse::<u64>()
        .map_err(|err| format!("invalid u64 {s}: {err}"))
}

fn parse_mouse_button(s: &str) -> Result<MouseButton, String> {
    match s {
        "1" => Ok(MouseButton::Button1),
        "2" => Ok(MouseButton::Button2),
        "3" => Ok(MouseButton::Button3),
        "6" => Ok(MouseButton::Button6),
        "7" => Ok(MouseButton::Button7),
        "8" => Ok(MouseButton::Button8),
        "9" => Ok(MouseButton::Button9),
        "10" => Ok(MouseButton::Button10),
        "11" => Ok(MouseButton::Button11),
        _ => Err(format!("invalid mouse button: {s}")),
    }
}

fn parse_mouse_modifiers(s: &str) -> Result<MouseModifiers, String> {
    if s.is_empty() || s == "-" || s == "none" {
        return Ok(MouseModifiers::NONE);
    }
    let mut mods = MouseModifiers::NONE;
    for tok in s.split('+') {
        match tok {
            "shift" => mods = mods.union(MouseModifiers::SHIFT),
            "meta" => mods = mods.union(MouseModifiers::META),
            "ctrl" => mods = mods.union(MouseModifiers::CTRL),
            _ => return Err(format!("invalid mouse modifier: {tok}")),
        }
    }
    Ok(mods)
}

fn parse_mouse_event(
    action: &str,
    button: &str,
    x: &str,
    y: &str,
    mods: &str,
) -> Result<RawMouseEvent, String> {
    let kind = match action {
        "down" => MouseEventKind::Down(parse_mouse_button(button)?),
        "up" => {
            let btn = if button == "-" {
                None
            } else {
                Some(parse_mouse_button(button)?)
            };
            MouseEventKind::Up(btn)
        }
        "drag" => MouseEventKind::Drag(parse_mouse_button(button)?),
        "move" => MouseEventKind::Move,
        "wheel-up" => MouseEventKind::WheelUp,
        "wheel-down" => MouseEventKind::WheelDown,
        _ => return Err(format!("invalid mouse action: {action}")),
    };
    Ok(RawMouseEvent {
        x: parse_u32(x)?,
        y: parse_u32(y)?,
        kind,
        modifiers: parse_mouse_modifiers(mods)?,
        encoding: MouseEncoding::Sgr,
    })
}
