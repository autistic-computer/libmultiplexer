use std::{alloc::System, sync::Mutex};

use multiplexer_engine::{
    Attributes, Caller, ClientKind, ClientPeer, ClientViewBuffer, ClientViewError, ClockModeStyle,
    Colour, CompletionOutcome, Difference, Engine, EngineStartup, ExecutableCheck, ExpandError,
    Input, JobOutputMode, JobStderr, KeyCode, MouseButton, MouseEncoding, MouseEventKind,
    MouseModifiers, Output, PANE_FACTS_TOTAL_BYTES_MAX, PaneFactAnswer, PaneFactAnswerValue,
    PaneFactQuery, PaneFactQueryKind, PaneFactQueryKindRef, PaneFactQueryRef, PaneModeKind,
    PromptViewBuffer, RawMouseEvent, ReplyKind, RequestKind, StyleScratch, SwitchViewBuffer,
    TerminalFeatures, TreePreviewKind, TreeViewBuffer,
};
use multiplexer_modes::copy::{CopySource, LineNumbers};
use multiplexer_state::{ClientId, Limits, PaneId, SessionId, WindowId};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

static SERIAL: Mutex<()> = Mutex::new(());

fn make_engine() -> (Engine, ClientId, SessionId, WindowId, PaneId, u64) {
    let limits = Limits {
        sessions: 8,
        windows: 16,
        links: 16,
        panes: 32,
        panes_per_window: 16,
        queue_depth: 64,
    };
    let startup = EngineStartup {
        global_environment: vec![b"TZ=UTC".to_vec()],
        ..EngineStartup::default()
    };
    let mut engine = Engine::try_new_with_startup(limits, &startup).unwrap();
    let mut out = Output::new();
    let mut now = 1_700_000_000_000u64;
    let mut next_pid = 100u32;
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"new-session",
            b"-d",
            b"-s",
            b"work",
            b"-n",
            b"ed",
            b"-x",
            b"100",
            b"-y",
            b"30",
            b"sh",
        ],
    );
    let sid = engine.state().session_by_name(b"work").unwrap();
    out.clear();
    engine.submit(
        now,
        Input::ClientConnected {
            name: b"/dev/pts/1",
            tty: b"/dev/pts/1",
            kind: ClientKind::Terminal,
            session: Some(sid),
            width: 100,
            height: 30,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    now += 1;
    let cid = out
        .replies()
        .iter()
        .find_map(|r| match r.kind {
            ReplyKind::ClientConnected { client } => Some(client),
            _ => None,
        })
        .unwrap();
    let sess = engine.state().session(sid).unwrap();
    let wid = engine
        .state()
        .window_link(sid, sess.current_window_index)
        .unwrap()
        .window;
    let pid = engine.state().window(wid).unwrap().active_pane;
    (engine, cid, sid, wid, pid, now)
}

fn run_cmd(
    engine: &mut Engine,
    out: &mut Output,
    now: &mut u64,
    next_pid: &mut u32,
    client: Option<ClientId>,
    args: &[&[u8]],
) {
    out.clear();
    engine.submit(
        *now,
        Input::Command {
            client,
            caller: Caller::empty(),
            arguments: args,
        },
        out,
    );
    *now += 1;
    while let Some(req) = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::StartPane { .. }))
        .cloned()
    {
        let pid = *next_pid;
        *next_pid += 1;
        out.clear();
        engine.submit(
            *now,
            Input::Completion {
                request: req.id,
                outcome: CompletionOutcome::Started { pid },
            },
            out,
        );
        *now += 1;
    }
}

fn send_key(engine: &mut Engine, cid: ClientId, now: &mut u64, raw: u64, out: &mut Output) {
    out.clear();
    engine.submit(
        *now,
        Input::KeyInput {
            client: cid,
            key: KeyCode::from_raw(raw),
        },
        out,
    );
    *now += 1;
}

fn type_bytes(engine: &mut Engine, cid: ClientId, now: &mut u64, bytes: &[u8], out: &mut Output) {
    for &b in bytes {
        send_key(engine, cid, now, u64::from(b), out);
    }
}

fn draw_text(buf: &multiplexer_engine::StatusDrawBuffer) -> Vec<u8> {
    let mut text = Vec::new();
    for sp in buf.span_views() {
        text.extend_from_slice(sp.text);
    }
    text
}

fn key_raw(name: &[u8]) -> u64 {
    match KeyCode::parse(name) {
        multiplexer_engine::KeyParse::Key(k) => k.raw(),
        multiplexer_engine::KeyParse::Unknown => panic!("bad key {name:?}"),
    }
}

#[test]
fn customize_prompt_default_shell_checks_host_and_reports_capitalized_error() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"customize-mode"],
    );
    assert_eq!(engine.pane_top_mode(pid), Some(PaneModeKind::Customize));

    send_key(&mut engine, cid, &mut now, key_raw(b"C-s"), &mut out);
    type_bytes(&mut engine, cid, &mut now, b"default-shell", &mut out);
    send_key(&mut engine, cid, &mut now, u64::from(b'\r'), &mut out);

    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, now, 100, 29, &mut tv)
            .unwrap()
    );
    let cur = tv.current().expect("current item");
    let row = tv
        .rows()
        .iter()
        .find(|r| r.line_index == cur)
        .expect("current row");
    assert!(
        draw_text(row.draw())
            .windows(13)
            .any(|w| w == b"default-shell"),
        "expected default-shell row, got {:?}",
        String::from_utf8_lossy(&draw_text(row.draw()))
    );

    send_key(&mut engine, cid, &mut now, u64::from(b'\r'), &mut out);
    assert!(engine.pane_prompt_snapshot(pid).is_some());
    send_key(&mut engine, cid, &mut now, key_raw(b"C-u"), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"C-a"), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"C-k"), &mut out);
    type_bytes(&mut engine, cid, &mut now, b"/tmp/no-such-shell", &mut out);
    send_key(&mut engine, cid, &mut now, u64::from(b'\r'), &mut out);

    let check_req = out
        .requests()
        .iter()
        .find(|r| {
            matches!(
                &r.kind,
                RequestKind::CheckExecutable { path } if path == b"/tmp/no-such-shell"
            )
        })
        .cloned()
        .expect("customize prompt must ask host via CheckExecutable");

    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: check_req.id,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::NotExecutable,
            },
        },
        &mut out,
    );
    now += 1;
    assert_eq!(
        engine.client_message(cid),
        Some(b"Not a suitable shell: /tmp/no-such-shell".as_slice())
    );
    assert!(out.requests().iter().any(|r| {
        matches!(
            &r.kind,
            RequestKind::ClientMessage { message, ignore_styles: true, .. }
                if message == b"Not a suitable shell: /tmp/no-such-shell"
        )
    }));

    send_key(&mut engine, cid, &mut now, u64::from(b'\r'), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"C-a"), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"C-k"), &mut out);
    type_bytes(&mut engine, cid, &mut now, b"relative/sh", &mut out);
    send_key(&mut engine, cid, &mut now, u64::from(b'\r'), &mut out);
    assert!(
        !out.requests()
            .iter()
            .any(|r| matches!(r.kind, RequestKind::CheckExecutable { .. }))
    );
    assert_eq!(
        engine.client_message(cid),
        Some(b"Not a suitable shell: relative/sh".as_slice())
    );

    send_key(&mut engine, cid, &mut now, u64::from(b'\r'), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"C-a"), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"C-k"), &mut out);
    type_bytes(&mut engine, cid, &mut now, b"/bin/zsh", &mut out);
    send_key(&mut engine, cid, &mut now, u64::from(b'\r'), &mut out);
    let ok_req = out
        .requests()
        .iter()
        .find(|r| {
            matches!(
                &r.kind,
                RequestKind::CheckExecutable { path } if path == b"/bin/zsh"
            )
        })
        .cloned()
        .expect("second prompt must check /bin/zsh");
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: ok_req.id,
            outcome: CompletionOutcome::ExecutableChecked {
                executable: ExecutableCheck::Executable,
            },
        },
        &mut out,
    );
    now += 1;

    let mut expanded = Vec::new();
    let _ = engine
        .expand_format_into(
            now,
            b"#{default-shell}",
            multiplexer_engine::FormatTarget::from_defaults(engine.state(), Some(_sid), None, None),
            &mut expanded,
        )
        .unwrap();
    assert_eq!(expanded, b"/bin/zsh");
}

#[test]
fn view_mode_sets_view_source_and_copy_clock_details_work() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, sid, wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    let sd = engine.session_details(sid).unwrap();
    assert_eq!(sd.name, b"work");
    assert_eq!(sd.window_count, 1);
    assert_eq!(sd.attached_count, 1);
    assert_eq!(engine.window_name(wid), Some(b"ed".as_slice()));
    let cd = engine.client_details(cid).unwrap();
    assert_eq!(cd.name, b"/dev/pts/1");
    assert_eq!(cd.tty, b"/dev/pts/1");
    assert_eq!(cd.width, 100);
    assert_eq!(cd.height, 30);
    assert_eq!(cd.kind, ClientKind::Terminal);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-w", b"clock-mode-colour", b"red"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-option",
            b"-w",
            b"clock-mode-style",
            b"24-with-seconds",
        ],
    );
    let clock = engine.pane_clock_settings(pid, now).unwrap();
    assert_eq!(clock.colour, Colour::from_raw(1));
    assert_eq!(clock.style, ClockModeStyle::Hour24WithSeconds);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"list-keys"],
    );
    assert_eq!(engine.pane_top_mode(pid), Some(PaneModeKind::View));
    let copy_view = engine.pane_copy_view(pid, now).unwrap();
    assert_eq!(copy_view.settings.source, CopySource::View);
    assert_eq!(copy_view.settings.line_numbers, LineNumbers::Off);
    assert_eq!(copy_view.source_pane, pid);
    assert!(!copy_view.position_format.is_empty());
}

#[test]
fn mode_views_and_display_panes_allocate_nothing_when_warm() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"split-window", b"-h", b"sh"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-w", b"display-panes-colour", b"blue"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-w", b"display-panes-active-colour", b"red"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"display-panes", b"-d", b"0"],
    );

    let mut cv = ClientViewBuffer::new();
    engine.build_client_view(cid, now, &mut cv).unwrap();
    let dp = cv.display_panes().expect("display-panes view present");
    assert_eq!(dp.entries().len(), 2);
    assert_eq!(dp.colour, Colour::from_raw(4));
    assert_eq!(dp.active_colour, Colour::from_raw(1));
    assert_eq!(dp.entries()[0].number, 0);
    assert_eq!(dp.entries()[0].key, Some(b'0'));
    assert_eq!(dp.entries()[1].number, 1);
    assert_eq!(dp.entries()[1].key, Some(b'1'));
    assert!(dp.entries()[1].active);
    assert!(dp.entries()[0].has_format());

    let dp_allocs = {
        let reg = Region::new(GLOBAL);
        engine.build_client_view(cid, now, &mut cv).unwrap();
        reg.change()
    };
    assert_eq!(
        dp_allocs.allocations, 0,
        "warm display-panes view allocs: {dp_allocs:?}"
    );

    send_key(&mut engine, cid, &mut now, u64::from(b'q'), &mut out);
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"choose-tree"],
    );
    let active_pane = engine.state().window(_wid).unwrap().active_pane;
    send_key(&mut engine, cid, &mut now, key_raw(b"F1"), &mut out);
    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(active_pane, now, 100, 45, &mut tv)
            .unwrap()
    );
    assert!(tv.help_visible());
    assert!(!tv.rows().is_empty());
    assert!(tv.preview_visible());
    assert_eq!(tv.preview_kind(), TreePreviewKind::PaneSlots);
    assert!(!tv.preview_slots().is_empty());
    assert!(!tv.help_lines().is_empty());

    let tree_allocs = {
        let reg = Region::new(GLOBAL);
        assert!(
            engine
                .build_pane_tree_view(active_pane, now, 100, 45, &mut tv)
                .unwrap()
        );
        reg.change()
    };
    assert_eq!(
        tree_allocs.allocations, 0,
        "warm tree view allocs: {tree_allocs:?}"
    );

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-g", b"mouse", b"on"],
    );
    let chooser_rect = engine.state().pane(active_pane).unwrap().rect;
    for kind in [
        MouseEventKind::Down(MouseButton::Button1),
        MouseEventKind::WheelDown,
    ] {
        out.clear();
        engine.submit(
            now,
            Input::Mouse {
                client: cid,
                event: RawMouseEvent {
                    x: chooser_rect.x + 2,
                    y: chooser_rect.y + 1,
                    kind,
                    modifiers: MouseModifiers::NONE,
                    encoding: MouseEncoding::Sgr,
                },
            },
            &mut out,
        );
        now += 1;
        assert!(
            engine
                .build_pane_tree_view(active_pane, now, 100, 45, &mut tv)
                .unwrap()
        );
        assert!(tv.help_visible());
        assert_eq!(engine.pane_top_mode(active_pane), Some(PaneModeKind::Tree));
    }

    send_key(&mut engine, cid, &mut now, u64::from(b'q'), &mut out);
    send_key(&mut engine, cid, &mut now, u64::from(b'q'), &mut out);
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"switch-mode"],
    );
    type_bytes(&mut engine, cid, &mut now, b"w", &mut out);
    let mut sv = SwitchViewBuffer::new();
    let mut pv = PromptViewBuffer::new();
    assert!(
        engine
            .build_pane_switch_view(active_pane, now, 100, 29, &mut sv)
            .unwrap()
    );
    assert!(
        engine
            .build_pane_prompt_view(active_pane, now, 100, 29, &mut pv)
            .unwrap()
    );
    assert_eq!(sv.filter(), b"w");
    assert!(!sv.rows().is_empty());
    assert_eq!(pv.text(), b"w");

    let mut scratch = StyleScratch::new();
    let _ = engine
        .pane_clock_settings_with_scratch(pid, now, &mut scratch)
        .unwrap();

    let warm_allocs = {
        let reg = Region::new(GLOBAL);
        assert!(
            engine
                .build_pane_switch_view(active_pane, now, 100, 29, &mut sv)
                .unwrap()
        );
        assert!(
            engine
                .build_pane_prompt_view(active_pane, now, 100, 29, &mut pv)
                .unwrap()
        );
        let _ = engine
            .pane_clock_settings_with_scratch(pid, now, &mut scratch)
            .unwrap();
        reg.change()
    };
    assert_eq!(
        warm_allocs.allocations, 0,
        "warm switch/prompt/clock allocs: {warm_allocs:?}"
    );
}

fn trim_end_spaces(mut bytes: Vec<u8>) -> Vec<u8> {
    while bytes.last() == Some(&b' ') {
        bytes.pop();
    }
    bytes
}

fn preview_lines_text(tv: &TreeViewBuffer) -> Vec<Vec<u8>> {
    let mut lines: Vec<Vec<u8>> = tv
        .preview_lines()
        .iter()
        .map(|l| trim_end_spaces(draw_text(l)))
        .collect();
    while lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    lines
}

fn rows_text(tv: &TreeViewBuffer) -> Vec<Vec<u8>> {
    tv.rows()
        .iter()
        .map(|r| trim_end_spaces(draw_text(r.draw())))
        .collect()
}

#[test]
fn customize_hook_and_array_hook_previews_match_tmux() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-hook", b"-g", b"@myhook", b"display-message hi"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-hook", b"-g", b"-E", b"@myhook"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-hook",
            b"-g",
            b"-B",
            b"@mon::#{session_name}",
            b"display-message mon",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-hook",
            b"-g",
            b"alert-activity[0]",
            b"display-message act",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{||:#{==:#{option_name},@myhook},#{||:#{==:#{option_name},@mon},#{==:#{option_name},alert-activity}}}",
        ],
    );
    for key in [b"Down".as_slice(), b"Down", b"Down", b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }

    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(
        preview_lines_text(&tv),
        vec![
            b"This hook runs when a monitor changes.".to_vec(),
            Vec::new(),
            b"This is a monitor hook.".to_vec(),
            b"Monitor: @mon::#{session_name}".to_vec(),
            Vec::new(),
            b"Hook command: display-message mon".to_vec(),
            b"This hook has been fired 0 times.".to_vec(),
        ]
    );

    send_key(&mut engine, cid, &mut now, key_raw(b"Down"), &mut out);
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(
        preview_lines_text(&tv),
        vec![
            b"This hook doesn't have a description.".to_vec(),
            Vec::new(),
            b"This is a user hook.".to_vec(),
            Vec::new(),
            b"Hook command: display-message hi".to_vec(),
            b"This hook has been fired 1 times, last 22:13.".to_vec(),
        ]
    );

    send_key(&mut engine, cid, &mut now, key_raw(b"Down"), &mut out);
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    let parent_lines = preview_lines_text(&tv);
    assert_eq!(
        &parent_lines[parent_lines.len() - 2..],
        &[
            b"This is an array hook.".to_vec(),
            b"This hook has been fired 0 times.".to_vec(),
        ]
    );

    send_key(&mut engine, cid, &mut now, key_raw(b"Right"), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"Down"), &mut out);
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    let child_lines = preview_lines_text(&tv);
    assert!(
        child_lines
            .iter()
            .all(|l| !l.starts_with(b"This is an array option"))
    );
    assert_eq!(
        &child_lines[child_lines.len() - 2..],
        &[
            b"Hook command: display-message act".to_vec(),
            b"This hook has been fired 0 times.".to_vec(),
        ]
    );
}

#[test]
fn customize_parent_last_row_example_wrapping_colours_and_key_double_semicolon() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    let long_left = vec![b'a'; 160];
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-g", b"status-left", b"custom-global"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-t", b"work", b"status-left", &long_left],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{==:#{option_name},status-left}",
        ],
    );
    for key in [b"Down".as_slice(), b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    let parent_preview = preview_lines_text(&tv);
    assert_eq!(parent_preview.len(), 10);
    assert_eq!(parent_preview[8], b"");
    assert_eq!(parent_preview[9], b"Global value: custom-global");
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-option",
            b"-g",
            b"status-style",
            b"fg=red,bg=blue,bold",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{==:#{option_name},status-style}",
        ],
    );
    for key in [b"Down".as_slice(), b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    assert!(
        engine
            .build_pane_tree_view(pid, now, 31, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(tv.preview_inner().width, 27);
    let style_idx = tv
        .preview_lines()
        .iter()
        .position(|line| trim_end_spaces(draw_text(line)).starts_with(b"This is a style option:"))
        .expect("style sample row");
    let first_sample_line = trim_end_spaces(draw_text(&tv.preview_lines()[style_idx]));
    let second_sample_line = trim_end_spaces(draw_text(&tv.preview_lines()[style_idx + 1]));
    let mut combined_sample = first_sample_line.clone();
    combined_sample.extend_from_slice(&second_sample_line);
    assert!(
        combined_sample.ends_with(b"EXAMPLE") && !first_sample_line.ends_with(b"EXAMPLE"),
        "expected EXAMPLE wrapped across two rows, got {:?} and {:?}",
        String::from_utf8_lossy(&first_sample_line),
        String::from_utf8_lossy(&second_sample_line),
    );
    for row in [
        &tv.preview_lines()[style_idx],
        &tv.preview_lines()[style_idx + 1],
    ] {
        let styled_spans: Vec<_> = row
            .span_views()
            .filter(|sp| {
                sp.style.fg == Colour::from_raw(1)
                    && sp.style.bg == Colour::from_raw(4)
                    && sp.style.attrs.contains(Attributes::BOLD)
            })
            .collect();
        assert!(
            !styled_spans.is_empty(),
            "missing style on wrapped EXAMPLE row {:?}",
            String::from_utf8_lossy(&trim_end_spaces(draw_text(row)))
        );
    }
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-option",
            b"-w",
            b"cursor-colour",
            b"#{?session_attached,green,red}",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-s", b"dark-theme-black", b"#112233"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{||:#{==:#{option_name},cursor-colour},#{==:#{option_name},dark-theme-black}}",
        ],
    );
    send_key(&mut engine, cid, &mut now, key_raw(b"Right"), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"Down"), &mut out);
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    let theme_example = tv
        .preview_lines()
        .iter()
        .find(|l| trim_end_spaces(draw_text(l)).starts_with(b"This is a colour option:"))
        .expect("dark-theme-black example");
    let theme_span = theme_example
        .span_views()
        .find(|sp| sp.text == b"EXAMPLE")
        .expect("dark-theme-black EXAMPLE span");
    assert_eq!(theme_span.style.fg, Colour::parse(b"#112233").unwrap());
    assert_eq!(theme_span.style.bg, Colour::DEFAULT);

    for key in [b"Down".as_slice(), b"Down", b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    let cursor_example = tv
        .preview_lines()
        .iter()
        .find(|l| trim_end_spaces(draw_text(l)).starts_with(b"This is a colour option:"))
        .expect("cursor-colour example");
    let cursor_span = cursor_example
        .span_views()
        .find(|sp| sp.text == b"EXAMPLE")
        .expect("cursor-colour EXAMPLE span");
    assert_eq!(cursor_span.style.fg, Colour::from_raw(2));
    assert_eq!(cursor_span.style.bg, Colour::DEFAULT);
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);

    out.clear();
    engine.submit(
        now,
        Input::Command {
            client: Some(cid),
            caller: Caller::empty(),
            arguments: &[b"source-file", b"/tmp/b6.conf"],
        },
        &mut out,
    );
    now += 1;
    let b6_conf = b"bind-key -T prefix c {\n  new-window\n  display-message hi\n}\n";
    for _ in 0..4 {
        if let Some(req) = out
            .requests()
            .iter()
            .find(|r| matches!(r.kind, RequestKind::GlobPaths { .. }))
            .cloned()
        {
            out.clear();
            engine.submit(
                now,
                Input::Completion {
                    request: req.id,
                    outcome: CompletionOutcome::GlobMatched {
                        paths: &[b"/tmp/b6.conf"],
                    },
                },
                &mut out,
            );
            now += 1;
            continue;
        }
        if let Some(req) = out
            .requests()
            .iter()
            .find(|r| matches!(r.kind, RequestKind::ReadFile { .. }))
            .cloned()
        {
            out.clear();
            engine.submit(
                now,
                Input::Completion {
                    request: req.id,
                    outcome: CompletionOutcome::FileRead { contents: b6_conf },
                },
                &mut out,
            );
            now += 1;
            continue;
        }
        break;
    }
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"customize-mode", b"-f", b"#{==:#{key},c}"],
    );
    for key in [b"G".as_slice(), b"Up", b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    let key_preview = preview_lines_text(&tv);
    assert!(
        key_preview
            .iter()
            .any(|l| l == b"Command: new-window ;; display-message hi"),
        "key_preview={:?}",
        key_preview
            .iter()
            .map(|l| String::from_utf8_lossy(l).into_owned())
            .collect::<Vec<_>>()
    );
    assert!(
        key_preview
            .iter()
            .any(|l| l == b"The default is: new-window"),
        "key_preview={:?}",
        key_preview
            .iter()
            .map(|l| String::from_utf8_lossy(l).into_owned())
            .collect::<Vec<_>>()
    );
}

#[test]
fn customize_format_tree_leak_fixes_record_differences_and_clean_rows() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"bind-key",
            b"-N",
            b"my note",
            b"-T",
            b"root",
            b"F1",
            b"display-message",
            b"one",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"bind-key",
            b"-T",
            b"root",
            b"F2",
            b"display-message",
            b"two",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-environment", b"-g", b"MY_ENV", b"val"],
    );

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{||:#{==:#{key},F1},#{==:#{key},F2}}",
            b"-F",
            b"#{key}|#{key_note}",
        ],
    );
    assert!(out.differences().contains(&Difference::new(
        "modes.tree-customize-format-key-note-leaks"
    )));
    for key in [b"G".as_slice(), b"Right", b"Down", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(
        tv.customize_fixes(),
        &["modes.tree-customize-format-key-note-leaks"]
    );
    let key_rows = rows_text(&tv);
    assert!(key_rows.iter().any(|r| r.ends_with(b"F1|my note")));
    assert!(key_rows.iter().any(|r| r.ends_with(b"F2|")));
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{||:#{==:#{option_name},clear-on-attach},#{&&:#{==:#{option_name},codepoint-widths},#{==:#{option_value},on}}}",
        ],
    );
    assert!(out.differences().contains(&Difference::new(
        "modes.tree-customize-format-option-value-leaks"
    )));
    send_key(&mut engine, cid, &mut now, key_raw(b"Right"), &mut out);
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(
        tv.customize_fixes(),
        &["modes.tree-customize-format-option-value-leaks"]
    );
    let opt_rows = rows_text(&tv);
    assert!(opt_rows.iter().any(|r| r.ends_with(b"clear-on-attach: on")));
    assert!(
        opt_rows
            .iter()
            .all(|r| !r.windows(16).any(|w| w == b"codepoint-widths"))
    );
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{==:#{environment_name},MY_ENV}",
            b"-F",
            b"#{environment_name}|#{option_name}",
        ],
    );
    assert!(out.differences().contains(&Difference::new(
        "modes.tree-customize-format-options-leak-to-env"
    )));
    for key in [
        b"Down".as_slice(),
        b"Down",
        b"Down",
        b"Down",
        b"Down",
        b"Right",
    ] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(
        tv.customize_fixes(),
        &["modes.tree-customize-format-options-leak-to-env"]
    );
    let env_rows = rows_text(&tv);
    assert!(env_rows.iter().any(|r| r.ends_with(b"MY_ENV: MY_ENV|")));
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-g", b"@view", b"#{key_note}"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"customize-mode", b"-F", b"#{E:@view}"],
    );
    assert!(out.differences().contains(&Difference::new(
        "modes.tree-customize-format-key-note-leaks"
    )));
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(
        tv.customize_fixes(),
        &["modes.tree-customize-format-key-note-leaks"]
    );
}

#[test]
fn customize_monitor_removed_on_unset_parent_owner_and_customize_key() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-hook",
            b"-B",
            b"@mon::#{session_name}",
            b"display-message ok",
        ],
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Session(sid), b"@mon")
            .is_some()
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-u", b"@mon"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"@mon", b"plain"],
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Session(sid), b"@mon")
            .is_none()
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"customize-mode", b"-f", b"#{==:#{option_name},@mon}"],
    );
    for key in [b"Down".as_slice(), b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    let preview = preview_lines_text(&tv);
    assert_eq!(preview[0], b"This option doesn't have a description.");
    assert_eq!(preview[2], b"This is a user option.");
    assert_eq!(preview[4], b"Option value: plain");
    assert!(
        preview
            .iter()
            .all(|line| !line.starts_with(b"Monitor:") && !line.starts_with(b"Hook command:"))
    );
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-hook",
            b"-B",
            b"@smon::#{session_name}",
            b"display-message setup",
        ],
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Session(sid), b"@smon")
            .is_some()
    );
    assert_eq!(
        engine.apply_option_setup(
            now,
            Some(sid),
            None,
            None,
            &[
                b"set-option",
                b"-u",
                b"@smon",
                b";",
                b"set-option",
                b"@smon",
                b"plain",
            ],
        ),
        Ok(())
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Session(sid), b"@smon")
            .is_none()
    );

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-hook",
            b"-p",
            b"-B",
            b"@pmon:%*:#{pane_id}",
            b"display-message pane",
        ],
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Pane(pid), b"@pmon")
            .is_some()
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-w", b"-U", b"@pmon"],
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Pane(pid), b"@pmon")
            .is_none()
    );

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"new-window", b"-d", b"-n", b"extra", b"sh"],
    );
    let extra_win = engine.state().window_link(sid, 1).unwrap().window;
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-hook",
            b"-w",
            b"-t",
            b"work:1",
            b"-B",
            b"@wmon:@*:#{window_name}",
            b"display-message win",
        ],
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Window(extra_win), b"@wmon")
            .is_some()
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"kill-window", b"-t", b"work:1"],
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Window(extra_win), b"@wmon")
            .is_none()
    );

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-hook",
            b"-B",
            b"@cmon::#{session_name}",
            b"display-message custom",
        ],
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Session(sid), b"@cmon")
            .is_some()
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"customize-mode", b"-f", b"#{==:#{option_name},@cmon}"],
    );
    for key in [
        b"Down".as_slice(),
        b"Down",
        b"Down",
        b"Right",
        b"Down",
        b"u",
    ] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    send_key(&mut engine, cid, &mut now, key_raw(b"y"), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Session(sid), b"@cmon")
            .is_none()
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"@cmon", b"plain-after-customize"],
    );
    assert!(
        engine
            .hooks()
            .monitor_spec_in(multiplexer_engine::HookScope::Session(sid), b"@cmon")
            .is_none()
    );
}

#[test]
fn customize_array_child_plus_one_is_text_key() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, sid, wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-g", b"status-format[1]", b"numeric-one"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-g", b"status-format[+1]", b"plus-one"],
    );
    let target = multiplexer_engine::FormatTarget {
        session: Some(sid),
        window_index: Some(0),
        window: Some(wid),
        pane: Some(pid),
        client: Some(cid),
        ..multiplexer_engine::FormatTarget::empty()
    };
    let mut expanded = Vec::new();
    engine
        .expand_format_into(
            now,
            b"#{status-format[1]}|#{status-format[+1]}",
            target,
            &mut expanded,
        )
        .unwrap();
    assert_eq!(expanded, b"numeric-one|plus-one");

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{==:#{option_name},status-format}",
        ],
    );
    for key in [
        b"Down".as_slice(),
        b"Right",
        b"Down",
        b"Right",
        b"Down",
        b"Down",
    ] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    let preview_one = preview_lines_text(&tv);
    assert!(
        preview_one
            .iter()
            .any(|l| l == b"This is an array option, key 1."),
        "got {:?}",
        preview_one
            .iter()
            .map(|l| String::from_utf8_lossy(l))
            .collect::<Vec<_>>()
    );
    assert!(
        preview_one
            .iter()
            .any(|l| l == b"Option value: numeric-one")
    );

    send_key(&mut engine, cid, &mut now, key_raw(b"Down"), &mut out);
    send_key(&mut engine, cid, &mut now, key_raw(b"Down"), &mut out);
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    let preview_plus_one = preview_lines_text(&tv);
    assert!(
        preview_plus_one
            .iter()
            .any(|l| l == b"This is an array option, key +1."),
        "got {:?}",
        preview_plus_one
            .iter()
            .map(|l| String::from_utf8_lossy(l))
            .collect::<Vec<_>>()
    );
    assert!(
        preview_plus_one
            .iter()
            .any(|l| l == b"Option value: plus-one")
    );
}

#[test]
fn customize_style_option_sample_ignores_align_and_link() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-option",
            b"-g",
            b"status-style",
            b"fg=red,bg=blue,us=green,bold,align=right,link=https://example.com",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{==:#{option_name},status-style}",
        ],
    );
    for key in [b"Down".as_slice(), b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, now, 31, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(tv.preview_inner().width, 27);
    let style_idx = tv
        .preview_lines()
        .iter()
        .position(|line| trim_end_spaces(draw_text(line)).starts_with(b"This is a style option:"))
        .expect("style sample row");
    let first_row = &tv.preview_lines()[style_idx];
    let second_row = &tv.preview_lines()[style_idx + 1];
    assert_eq!(
        trim_end_spaces(draw_text(first_row)),
        b"This is a style option: EXA"
    );
    let second_text = draw_text(second_row);
    assert!(
        second_text.starts_with(b"MPLE"),
        "expected wrapped EXAMPLE tail at left edge, got {:?}",
        String::from_utf8_lossy(&second_text)
    );
    assert_eq!(trim_end_spaces(second_text), b"MPLE");
    let first_second_span = second_row.span_views().next().expect("second row span");
    assert_eq!(first_second_span.text, b"MPLE");
    assert_eq!(first_second_span.style.fg, Colour::from_raw(1));
    assert_eq!(first_second_span.style.bg, Colour::from_raw(4));
    assert_eq!(first_second_span.style.us, Colour::from_raw(2));
    assert!(first_second_span.style.attrs.contains(Attributes::BOLD));
    assert_eq!(first_second_span.link, None);
    for row in [first_row, second_row] {
        for sp in row.span_views() {
            assert_eq!(sp.link, None);
        }
    }
}

#[test]
fn customize_empty_colour_option_sample_records_fix() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{==:#{option_name},cursor-colour}",
        ],
    );
    for key in [b"Down".as_slice(), b"Down", b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(
        tv.customize_fixes(),
        &["modes.tree-customize-empty-colour-sample"]
    );
    let sample_row = tv
        .preview_lines()
        .iter()
        .find(|line| trim_end_spaces(draw_text(line)) == b"This is a colour option: EXAMPLE")
        .expect("colour sample row");
    let example_span = sample_row
        .span_views()
        .find(|sp| sp.text.contains(&b'E'))
        .expect("EXAMPLE span");
    assert_eq!(example_span.style.fg, Colour::DEFAULT);
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-gw", b"cursor-colour", b"#{?0,red,}"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{==:#{option_name},cursor-colour}",
        ],
    );
    for key in [b"Down".as_slice(), b"Down", b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert_eq!(
        tv.customize_fixes(),
        &["modes.tree-customize-empty-colour-sample"]
    );
    send_key(&mut engine, cid, &mut now, key_raw(b"q"), &mut out);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-gw", b"cursor-colour", b"red"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{==:#{option_name},cursor-colour}",
        ],
    );
    for key in [b"Down".as_slice(), b"Down", b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert!(tv.customize_fixes().is_empty());
    let sample_row = tv
        .preview_lines()
        .iter()
        .find(|line| trim_end_spaces(draw_text(line)) == b"This is a colour option: EXAMPLE")
        .expect("red colour sample row");
    let red_span = sample_row
        .span_views()
        .find(|sp| sp.text == b"EXAMPLE")
        .expect("red EXAMPLE span");
    assert_eq!(red_span.style.fg, Colour::from_raw(1));
}

#[test]
fn customize_key_bound_to_command_with_block_keeps_groups() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    out.clear();
    engine.submit(
        now,
        Input::Command {
            client: Some(cid),
            caller: Caller::empty(),
            arguments: &[b"source-file", b"/tmp/block.conf"],
        },
        &mut out,
    );
    now += 1;
    let glob_req = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::GlobPaths { .. }))
        .expect("glob request")
        .id;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: glob_req,
            outcome: CompletionOutcome::GlobMatched {
                paths: &[b"/tmp/block.conf"],
            },
        },
        &mut out,
    );
    now += 1;
    let read_req = out
        .requests()
        .iter()
        .find(|r| matches!(r.kind, RequestKind::ReadFile { .. }))
        .expect("read request")
        .id;
    out.clear();
    let conf =
        b"bind-key -T prefix F1 if-shell true {\n  display-message one\n  display-message two\n}\n";
    engine.submit(
        now,
        Input::Completion {
            request: read_req,
            outcome: CompletionOutcome::FileRead { contents: conf },
        },
        &mut out,
    );
    now += 1;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"customize-mode", b"-f", b"#{==:#{key},F1}"],
    );
    for key in [b"G".as_slice(), b"Up", b"Right", b"Down", b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, now, 100, 23, &mut tv)
            .unwrap()
    );
    let expected = b"if-shell true { display-message one ;; display-message two }";
    let preview = preview_lines_text(&tv);
    assert!(
        preview
            .iter()
            .any(|line| line.windows(expected.len()).any(|w| w == expected)),
        "expected block groups with ;; in preview, got {:?}",
        preview
            .iter()
            .map(|l| String::from_utf8_lossy(l))
            .collect::<Vec<_>>()
    );
    let rows = rows_text(&tv);
    assert!(
        rows.iter()
            .any(|row| row.windows(expected.len()).any(|w| w == expected)),
        "expected block groups with ;; in tree row, got {:?}",
        rows.iter()
            .map(|r| String::from_utf8_lossy(r))
            .collect::<Vec<_>>()
    );
}

#[test]
fn customize_preview_takes_on_demand_pane_facts_for_string_and_style() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-option",
            b"-g",
            b"@factopt",
            b"bytes=#{history_all_bytes}",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-option",
            b"-gw",
            b"pane-border-style",
            b"#{?#{==:#{history_all_bytes},10,20},fg=red,fg=green}",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{||:#{==:#{option_name},@factopt},#{==:#{option_name},pane-border-style}}",
        ],
    );
    for key in [b"Down".as_slice(), b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }

    let expected_queries = vec![PaneFactQuery {
        pane: pid,
        kind: PaneFactQueryKind::HistoryAllBytes,
    }];
    let fact = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: pid,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"10,20"),
    }];
    let mut tv = TreeViewBuffer::new();
    assert_eq!(
        engine.build_pane_tree_view(pid, now, 80, 23, &mut tv),
        Err(ClientViewError::Expand(ExpandError::NeedFacts(
            expected_queries.clone()
        )))
    );
    assert!(tv.rows().is_empty());
    assert!(
        engine
            .build_pane_tree_view_with_facts(pid, now, 80, 23, &fact, &mut tv)
            .unwrap()
    );
    let preview: Vec<Vec<u8>> = tv
        .preview_lines()
        .iter()
        .map(|l| trim_end_spaces(draw_text(l)))
        .collect();
    assert!(
        preview.iter().any(|l| l == b"This expands to: bytes=10,20"),
        "missing expanded fact line in {preview:?}"
    );

    for key in [b"Down".as_slice(), b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }
    assert_eq!(
        engine.build_pane_tree_view(pid, now, 80, 23, &mut tv),
        Err(ClientViewError::Expand(ExpandError::NeedFacts(
            expected_queries
        )))
    );
    assert!(tv.rows().is_empty());
    assert!(
        engine
            .build_pane_tree_view_with_facts(pid, now, 80, 23, &fact, &mut tv)
            .unwrap()
    );
    let sample_row = tv
        .preview_lines()
        .iter()
        .find(|line| trim_end_spaces(draw_text(line)) == b"This is a style option: EXAMPLE")
        .expect("style sample row");
    let sample_span = sample_row
        .span_views()
        .find(|sp| sp.text == b"EXAMPLE")
        .expect("EXAMPLE span");
    assert_eq!(sample_span.style.fg, Colour::from_raw(1));

    out.clear();
    assert!(
        engine
            .build_pane_tree_view_with_output_and_facts(pid, now, 80, 23, &fact, &mut tv, &mut out)
            .unwrap()
    );
    let reg = Region::new(GLOBAL);
    assert!(
        engine
            .build_pane_tree_view_with_facts(pid, now, 80, 23, &fact, &mut tv)
            .unwrap()
    );
    out.clear();
    assert!(
        engine
            .build_pane_tree_view_with_output_and_facts(pid, now, 80, 23, &fact, &mut tv, &mut out)
            .unwrap()
    );
    let stats = reg.change();
    assert_eq!(
        stats.allocations, 0,
        "warm tree view with facts allocated: {stats:?}"
    );
}

#[test]
fn customize_preview_runs_format_jobs_and_readonly_reads_cached_output() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"set-option",
            b"-g",
            b"@bothopt",
            b"#(echo sidefx) #{history_all_bytes}",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"set-option", b"-g", b"@jobopt", b"#(echo hi)"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[
            b"customize-mode",
            b"-f",
            b"#{||:#{==:#{option_name},@bothopt},#{==:#{option_name},@jobopt}}",
        ],
    );
    for key in [b"Down".as_slice(), b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }

    let mut tv = TreeViewBuffer::new();
    out.clear();
    assert_eq!(
        engine.build_pane_tree_view_with_output(pid, now, 80, 23, &mut tv, &mut out),
        Err(ClientViewError::Expand(ExpandError::NeedFacts(vec![
            PaneFactQuery {
                pane: pid,
                kind: PaneFactQueryKind::HistoryAllBytes,
            }
        ])))
    );
    assert!(out.requests().is_empty());

    send_key(&mut engine, cid, &mut now, key_raw(b"Down"), &mut out);
    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert!(
        tv.preview_lines()
            .iter()
            .any(|l| trim_end_spaces(draw_text(l)) == b"This expands to:")
    );

    out.clear();
    assert!(
        engine
            .build_pane_tree_view_with_output(pid, now, 80, 23, &mut tv, &mut out)
            .unwrap()
    );
    assert!(out.deadline().is_some());
    assert_eq!(out.requests().len(), 1);
    let job_req = &out.requests()[0];
    let job_id = job_req.id;
    assert!(matches!(
        &job_req.kind,
        RequestKind::RunJob {
            command,
            stderr: JobStderr::Discard,
            output_mode: JobOutputMode::Stream,
            ..
        } if command == b"echo hi"
    ));

    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: job_id,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"hi\n",
            },
        },
        &mut out,
    );
    now += 10;
    out.clear();
    assert!(
        engine
            .build_pane_tree_view_with_output(pid, now, 80, 23, &mut tv, &mut out)
            .unwrap()
    );
    assert!(out.requests().is_empty());
    assert!(
        tv.preview_lines()
            .iter()
            .any(|l| trim_end_spaces(draw_text(l)) == b"This expands to: hi")
    );

    assert!(
        engine
            .build_pane_tree_view(pid, now, 80, 23, &mut tv)
            .unwrap()
    );
    assert!(
        tv.preview_lines()
            .iter()
            .any(|l| trim_end_spaces(draw_text(l)) == b"This expands to: hi")
    );
}

#[test]
fn theme_colour_facts_propagate_in_client_and_tree_views() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"set-option",
            b"-s",
            b"dark-theme-light-grey",
            b"#{?#{==:#{history_all_bytes},777},red,blue}",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"set-option",
            b"-g",
            b"status-format[0]",
            b"#[fg=themelightgrey]HI",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"choose-tree"],
    );

    let expected_err = ClientViewError::Expand(ExpandError::NeedFacts(vec![PaneFactQuery {
        pane: pid,
        kind: PaneFactQueryKind::HistoryAllBytes,
    }]));
    let fact = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: pid,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"777"),
    }];
    let mut cv = ClientViewBuffer::new();
    assert_eq!(
        engine.build_client_view_with_facts(cid, now, &[], &mut cv),
        Err(expected_err.clone())
    );
    engine
        .build_client_view_with_facts(cid, now, &fact, &mut cv)
        .unwrap();
    let status_span = cv.status_lines()[0]
        .span_views()
        .find(|sp| sp.text == b"HI")
        .expect("HI status span");
    assert_eq!(status_span.style.fg, Colour::from_raw(1));

    let mut tv = TreeViewBuffer::new();
    assert_eq!(
        engine.build_pane_tree_view_with_facts(pid, now, 80, 23, &[], &mut tv),
        Err(expected_err)
    );
    assert!(
        engine
            .build_pane_tree_view_with_facts(pid, now, 80, 23, &fact, &mut tv)
            .unwrap()
    );
    let prefix_span = tv.rows()[0]
        .draw()
        .span_views()
        .find(|sp| sp.text.starts_with(b"(0)"))
        .expect("tree prefix span");
    assert_eq!(prefix_span.style.fg, Colour::from_raw(1));
}

#[test]
fn failed_view_builds_and_readonly_builders_queue_no_format_jobs() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[b"set-option", b"-g", b"status-format[0]", b"#(echo cjob)"],
    );
    let mut cv = ClientViewBuffer::new();
    engine.build_client_view(cid, now, &mut cv).unwrap();
    out.clear();
    now += 10;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"ok"],
        },
        &mut out,
    );
    assert!(out.requests().is_empty());

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[b"set-option", b"-g", b"status", b"2"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"set-option",
            b"-g",
            b"status-format[1]",
            b"#{history_all_bytes}",
        ],
    );
    out.clear();
    assert_eq!(
        engine.build_client_view_with_output(cid, now, &mut cv, &mut out),
        Err(ClientViewError::Expand(ExpandError::NeedFacts(vec![
            PaneFactQuery {
                pane: pid,
                kind: PaneFactQueryKind::HistoryAllBytes,
            }
        ])))
    );
    assert!(out.requests().is_empty());
    out.clear();
    now += 10;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"ok"],
        },
        &mut out,
    );
    assert!(out.requests().is_empty());
}

#[test]
fn failed_tree_view_queues_no_jobs_and_small_slot_still_expands() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"new-window", b"-d", b"-n", b"w1"],
    );
    let w1_pane = PaneId::new(1);
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"set-option",
            b"-w",
            b"-t",
            b"work:0",
            b"tree-mode-preview-format",
            b"#(echo slot0)",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"set-option",
            b"-w",
            b"-t",
            b"work:1",
            b"tree-mode-preview-format",
            b"#{history_all_bytes}",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"choose-tree", b"-s"],
    );

    let mut tv = TreeViewBuffer::new();
    out.clear();
    assert_eq!(
        engine.build_pane_tree_view_with_output(pid, now, 80, 23, &mut tv, &mut out),
        Err(ClientViewError::Expand(ExpandError::NeedFacts(vec![
            PaneFactQuery {
                pane: w1_pane,
                kind: PaneFactQueryKind::HistoryAllBytes,
            }
        ])))
    );
    assert!(out.requests().is_empty());
    out.clear();
    now += 10;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"ok"],
        },
        &mut out,
    );
    assert!(out.requests().is_empty());

    let fact = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: w1_pane,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(b"0"),
    }];
    out.clear();
    assert!(
        engine
            .build_pane_tree_view_with_output_and_facts(pid, now, 8, 20, &fact, &mut tv, &mut out)
            .unwrap()
    );
    assert!(!tv.preview_slots().is_empty());
    assert!(tv.preview_slots().iter().all(|slot| slot.rect.width < 5));
    assert!(tv.preview_slots().iter().all(|slot| !slot.has_label()));
    assert_eq!(out.requests().len(), 1);
    assert!(matches!(
        &out.requests()[0].kind,
        RequestKind::RunJob { command, .. } if command == b"echo slot0"
    ));
}

#[test]
fn customize_preview_shares_global_format_none_job() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[b"set-option", b"-g", b"@sharedjob", b"#(echo shared)"],
    );
    out.clear();
    now += 10;
    engine.submit(
        now,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"display-message", b"-p", b"#(echo shared)"],
        },
        &mut out,
    );
    assert_eq!(out.requests().len(), 1);
    let job_id = out.requests()[0].id;
    assert!(matches!(
        &out.requests()[0].kind,
        RequestKind::RunJob { command, .. } if command == b"echo shared"
    ));
    now += 10;
    out.clear();
    engine.submit(
        now,
        Input::Completion {
            request: job_id,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: b"shared-ok\n",
            },
        },
        &mut out,
    );

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"customize-mode", b"-f", b"#{==:#{option_name},@sharedjob}"],
    );
    for key in [b"Down".as_slice(), b"Right", b"Down"] {
        send_key(&mut engine, cid, &mut now, key_raw(key), &mut out);
    }

    let mut tv = TreeViewBuffer::new();
    out.clear();
    assert!(
        engine
            .build_pane_tree_view_with_output(pid, now, 80, 23, &mut tv, &mut out)
            .unwrap()
    );
    assert!(out.requests().is_empty());
    assert!(
        tv.preview_lines()
            .iter()
            .any(|l| trim_end_spaces(draw_text(l)) == b"This expands to: shared-ok")
    );
}

#[test]
fn style_with_only_job_emits_no_run_job() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[b"set-option", b"-g", b"status-style", b"#(echo x)"],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"set-option",
            b"-gw",
            b"tree-mode-border-style",
            b"#(echo x)",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"set-option",
            b"-gw",
            b"tree-mode-preview-style",
            b"#(echo x)",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"choose-tree", b"-s"],
    );

    let mut cv = ClientViewBuffer::new();
    out.clear();
    engine
        .build_client_view_with_output(cid, now, &mut cv, &mut out)
        .unwrap();
    assert!(out.requests().is_empty());

    let mut tv = TreeViewBuffer::new();
    out.clear();
    assert!(
        engine
            .build_pane_tree_view_with_output(pid, now, 80, 23, &mut tv, &mut out)
            .unwrap()
    );
    assert!(out.requests().is_empty());
}

fn assert_choose_tree_null_styles(
    engine: &mut Engine,
    cid: ClientId,
    pid: PaneId,
    now: &mut u64,
    next_pid: &mut u32,
) {
    let mut out = Output::new();
    run_cmd(
        engine,
        &mut out,
        now,
        next_pid,
        None,
        &[
            b"set-option",
            b"-gw",
            b"tree-mode-selection-style",
            b"#{?pane_id,bg=red,bg=green}#{?#{==:a,a},,bg=yellow}#(echo bg=magenta)",
        ],
    );
    run_cmd(
        engine,
        &mut out,
        now,
        next_pid,
        None,
        &[
            b"set-option",
            b"-gw",
            b"tree-mode-border-style",
            b"#{?pane_id,fg=red,fg=blue}#{?#{==:a,a},,fg=yellow}",
        ],
    );
    run_cmd(
        engine,
        &mut out,
        now,
        next_pid,
        Some(cid),
        &[b"choose-tree"],
    );
    send_key(engine, cid, now, key_raw(b"i"), &mut out);

    let mut tv = TreeViewBuffer::new();
    out.clear();
    assert!(
        engine
            .build_pane_tree_view_with_output(pid, *now, 80, 40, &mut tv, &mut out)
            .unwrap()
    );
    assert!(out.requests().is_empty());
    assert_eq!(tv.selection_style().bg, Colour::from_raw(2));
    assert_eq!(tv.border_style().fg, Colour::from_raw(4));

    let sep_line = tv
        .preview_lines()
        .iter()
        .find(|l| draw_text(l).starts_with(b"qqqqqqqqqqqqqqn"))
        .unwrap();
    let sep_span = sep_line.span_views().next().unwrap();
    assert_eq!(sep_span.style.fg, Colour::from_raw(4));
    assert!(sep_span.style.attrs.contains(Attributes::CHARSET));

    let info_vline = tv.preview_lines()[0]
        .span_views()
        .find(|sp| sp.col == 14 && sp.text == b"x")
        .unwrap();
    assert_eq!(info_vline.style.fg, Colour::from_raw(1));

    let tail_vline = tv
        .preview_lines()
        .last()
        .unwrap()
        .span_views()
        .find(|sp| sp.col == 14 && sp.text == b"x")
        .unwrap();
    assert_eq!(tail_vline.style.fg, Colour::from_raw(4));
    assert!(tail_vline.style.attrs.contains(Attributes::CHARSET));
    send_key(engine, cid, now, key_raw(b"q"), &mut out);
}

fn assert_choose_client_null_styles(
    engine: &mut Engine,
    cid: ClientId,
    pid: PaneId,
    now: &mut u64,
    next_pid: &mut u32,
) {
    let mut out = Output::new();
    run_cmd(
        engine,
        &mut out,
        now,
        next_pid,
        None,
        &[b"new-session", b"-d", b"-s", b"other", b"cat"],
    );
    run_cmd(
        engine,
        &mut out,
        now,
        next_pid,
        None,
        &[
            b"set-option",
            b"-w",
            b"-t",
            b"other:0",
            b"tree-mode-border-style",
            b"#{?pane_id,fg=red,fg=cyan}",
        ],
    );
    *now += 1;
    out.clear();
    engine.submit(
        *now,
        Input::ClientConnected {
            name: b"c_other",
            tty: b"/dev/pts/9",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(1)),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut out,
    );
    run_cmd(
        engine,
        &mut out,
        now,
        next_pid,
        Some(cid),
        &[b"choose-client"],
    );
    send_key(engine, cid, now, key_raw(b"Down"), &mut out);
    let mut tv = TreeViewBuffer::new();
    assert!(
        engine
            .build_pane_tree_view(pid, *now, 80, 40, &mut tv)
            .unwrap()
    );
    assert_eq!(tv.preview_slots()[0].border_style.fg, Colour::from_raw(6));
    send_key(engine, cid, now, key_raw(b"i"), &mut out);
    assert!(
        engine
            .build_pane_tree_view(pid, *now, 80, 70, &mut tv)
            .unwrap()
    );
    assert!(tv.preview_lines().len() > 23);
    let client_tail = tv
        .preview_lines()
        .last()
        .unwrap()
        .span_views()
        .find(|sp| sp.col == 14 && sp.text == b"x")
        .unwrap();
    assert_eq!(client_tail.style.fg, Colour::from_raw(6));
    assert!(client_tail.style.attrs.contains(Attributes::CHARSET));
    send_key(engine, cid, now, key_raw(b"q"), &mut out);
}

#[test]
fn chooser_null_tree_styles_expand_against_empty_format_tree() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut next_pid = 200u32;
    assert_choose_tree_null_styles(&mut engine, cid, pid, &mut now, &mut next_pid);
    assert_choose_client_null_styles(&mut engine, cid, pid, &mut now, &mut next_pid);

    let mut out = Output::new();
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"set-option",
            b"-p",
            b"-t",
            b"%0",
            b"mode-style",
            b"#{?pane_id,bg=red,bg=magenta}",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        None,
        &[
            b"set-option",
            b"-p",
            b"-t",
            b"%0",
            b"switch-mode-match-style",
            b"#{?pane_id,fg=red,fg=cyan}",
        ],
    );
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"switch-mode"],
    );
    let mut sv = SwitchViewBuffer::new();
    assert!(
        engine
            .build_pane_switch_view(pid, now, 80, 24, &mut sv)
            .unwrap()
    );
    assert_eq!(sv.mode_style().bg, Colour::from_raw(5));
    assert_eq!(sv.match_style().fg, Colour::from_raw(6));
}

fn assert_client_view_clears_on_invalid_facts(
    engine: &mut Engine,
    cid: ClientId,
    pid: PaneId,
    now: u64,
    out: &mut Output,
) {
    let mut cv = ClientViewBuffer::new();
    engine.build_client_view(cid, now, &mut cv).unwrap();
    assert_eq!(cv.panes().len(), 1);
    let oversized = vec![b'x'; PANE_FACTS_TOTAL_BYTES_MAX + 1];
    let bad_facts = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: pid,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(&oversized),
    }];
    let expected_max = u32::try_from(PANE_FACTS_TOTAL_BYTES_MAX).unwrap();
    assert_eq!(
        engine.build_client_view_with_facts(cid, now, &bad_facts, &mut cv),
        Err(ClientViewError::Expand(ExpandError::OutputLimit {
            max: expected_max,
        }))
    );
    assert!(cv.panes().is_empty());
    assert!(cv.status_lines().is_empty());

    engine.build_client_view(cid, now, &mut cv).unwrap();
    assert_eq!(cv.panes().len(), 1);
    assert_eq!(
        engine.build_client_view_with_output_and_facts(cid, now, &bad_facts, &mut cv, out),
        Err(ClientViewError::Expand(ExpandError::OutputLimit {
            max: expected_max,
        }))
    );
    assert!(cv.panes().is_empty());
    assert!(cv.status_lines().is_empty());
}

#[test]
fn view_builders_clear_buffer_on_every_error() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut engine, cid, _sid, _wid, pid, mut now) = make_engine();
    let mut out = Output::new();
    let mut next_pid = 200u32;
    assert_client_view_clears_on_invalid_facts(&mut engine, cid, pid, now, &mut out);

    let too_wide = multiplexer_view::STATUS_WIDTH_MAX + 1;
    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"command-prompt", b"-I", b"hello"],
    );
    let mut pv = PromptViewBuffer::new();
    assert!(
        engine
            .build_client_prompt_view(cid, now, 80, &mut pv)
            .unwrap()
    );
    assert_eq!(pv.text(), b"hello");
    assert!(
        engine
            .build_client_prompt_view(cid, now, too_wide, &mut pv)
            .is_err()
    );
    assert!(pv.text().is_empty());
    assert!(pv.label().is_empty());
    assert!(pv.rendered().is_empty());
    assert!(pv.draw().spans().is_empty());
    send_key(&mut engine, cid, &mut now, key_raw(b"Escape"), &mut out);

    run_cmd(
        &mut engine,
        &mut out,
        &mut now,
        &mut next_pid,
        Some(cid),
        &[b"switch-mode"],
    );
    send_key(&mut engine, cid, &mut now, key_raw(b"w"), &mut out);
    assert!(
        engine
            .build_pane_prompt_view(pid, now, 80, 24, &mut pv)
            .unwrap()
    );
    assert_eq!(pv.text(), b"w");
    assert!(
        engine
            .build_pane_prompt_view(pid, now, too_wide, 24, &mut pv)
            .is_err()
    );
    assert!(pv.text().is_empty());
    assert!(pv.rendered().is_empty());

    let mut sv = SwitchViewBuffer::new();
    assert!(
        engine
            .build_pane_switch_view(pid, now, 80, 24, &mut sv)
            .unwrap()
    );
    assert_eq!(sv.filter(), b"w");
    assert!(!sv.rows().is_empty());
    assert!(
        engine
            .build_pane_switch_view(pid, now, too_wide, 24, &mut sv)
            .is_err()
    );
    assert!(sv.filter().is_empty());
    assert!(sv.rows().is_empty());
    assert_eq!(sv.width(), 0);
    assert_eq!(sv.total_matches(), 0);
}
