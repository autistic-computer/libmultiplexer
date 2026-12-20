use std::{collections::VecDeque, fmt::Write as _};

use multiplexer_engine::{
    AccountKind, AlternateScreen, Caller, CaptureContent, CaptureEmptyCells, CaptureEscape,
    CaptureLineBound, CaptureLineFlags, CaptureLineNumbers, CaptureLineTime, CaptureScreen,
    CaptureSequences, CaptureTrailingSpaces, CaptureWrappedLines, ClearHyperlinks, ClientBytesKind,
    ClientExitReason, ClientKind, ClientPeer, ClientTheme, ClientViewBuffer, ClientViewError,
    ClockModeStyle, Colour, CompletionOutcome, CopyAction, CursorShape, Difference, Engine,
    EngineStartup, ExecutableCheck, ExpandError, FileWriteMode, FormatTarget, HostInfo, Input,
    JobOutputMode, JobStderr, KeyCode, KeyParse, MouseButton, MouseEncoding, MouseEventKind,
    MouseFactScreen, MouseModifiers, Output, PaneCaptureResult, PaneCaptureSource, PaneColours,
    PaneCursor, PaneExitStatus, PaneFact, PaneFactAnswer, PaneFactAnswerValue, PaneFactQuery,
    PaneFactQueryKind, PaneFactQueryKindRef, PaneFactQueryRef, PaneHistory, PaneModeKind,
    PaneMouseModes, PaneOutput, PaneProgressBar, PaneScrollRegion, PaneSearchCase, PaneSearchMatch,
    PaneShellMark, PaneStartMode, PaneTerminalModes, PipeDirection, PopupFact, ProgressBarState,
    PromptFreeze, PromptViewBuffer, RawMouseEvent, RedrawScope, Reply, ReplyKind, Request,
    RequestId, RequestKind, ResolvedAccount, StatusBarOverride, StatusDrawBuffer, SwitchViewBuffer,
    TerminalFeatures, TreeViewBuffer,
};
use multiplexer_modes::{
    copy::{
        CommandId as CopyCommandId, CopySource, FormatExpansion, IncrementalPrefix, JumpKind,
        LineNumberMode, LineNumbers, ModeKeys, PromptTarget, SearchDirection, SearchKind,
        SelectionMode,
    },
    prompt::PromptType,
};
use multiplexer_state::{
    ClientId, Limits, PaneId, SessionId, WindowId,
    keys::{
        BracketedPasteMode, CursorKeyMode, ExtendedKeysFormat, ExtendedKeysMode, KeypadMode,
        PaneKeyModes,
    },
};

const EXPECTED_OUTPUT: &str = include_str!("host.expected");
const FIRST_PID: u32 = 1000;
const REQUEST_KIND_COUNT: usize = 45;
const COMPLETION_COUNT: usize = 20;
const INPUT_COUNT: usize = 24;
const PANE_FACT_COUNT: usize = 19;
const POPUP_FACT_COUNT: usize = 2;
const IDS_CAP: usize = 64;

struct EnumCounts {
    client_kind: [u32; 3],
    peer_kind: [u32; 4],
    pane_exit: [u32; 3],
    alt_screen: [u32; 2],
    cursor_shape: [u32; 4],
    account_kind: [u32; 3],
    executable: [u32; 3],
    progress_bar: [u32; 5],
    capture_source: [u32; 4],
    capture_screen: [u32; 4],
    capture_content: [u32; 3],
    capture_bound: [u32; 5],
    capture_seq: [u32; 3],
    capture_escape: [u32; 3],
    capture_lnum: [u32; 3],
    capture_lflags: [u32; 3],
    capture_ltime: [u32; 3],
    capture_wrap: [u32; 3],
    capture_empty: [u32; 3],
    capture_trail: [u32; 3],
    capture_result: [u32; 3],
    clear_hl: [u32; 3],
    pipe_dir: [u32; 4],
    search_match: [u32; 3],
    search_case: [u32; 3],
    mouse_screen: [u32; 3],
    fact_query: [u32; 6],
    fact_answer: [u32; 4],
    mouse_event: [u32; 7],
    mouse_button: [u32; 12],
    mouse_encoding: [u32; 3],
    client_theme: [u32; 3],
    shell_mark: [u32; 4],
    cursor_keys: [u32; 2],
    keypad: [u32; 2],
    bpaste: [u32; 2],
    ext_keys: [u32; 3],
    ext_fmt: [u32; 3],
    pane_start: [u32; 4],
    job_stderr: [u32; 3],
    job_output: [u32; 3],
    file_write: [u32; 3],
    client_bytes: [u32; 3],
    redraw: [u32; 3],
    prompt_freeze: [u32; 3],
    client_exit: [u32; 9],
    copy_source: [u32; 4],
    mode_keys: [u32; 3],
    sel_mode: [u32; 4],
    line_numbers: [u32; 3],
    line_num_mode: [u32; 5],
    search_dir: [u32; 3],
    search_kind: [u32; 3],
    jump_kind: [u32; 5],
    copy_prompt_target: [u32; 3],
    copy_format: [u32; 3],
    copy_incr: [u32; 5],
}

impl EnumCounts {
    fn new() -> Self {
        Self {
            client_kind: [0; 3],
            peer_kind: [0; 4],
            pane_exit: [0; 3],
            alt_screen: [0; 2],
            cursor_shape: [0; 4],
            account_kind: [0; 3],
            executable: [0; 3],
            progress_bar: [0; 5],
            capture_source: [0; 4],
            capture_screen: [0; 4],
            capture_content: [0; 3],
            capture_bound: [0; 5],
            capture_seq: [0; 3],
            capture_escape: [0; 3],
            capture_lnum: [0; 3],
            capture_lflags: [0; 3],
            capture_ltime: [0; 3],
            capture_wrap: [0; 3],
            capture_empty: [0; 3],
            capture_trail: [0; 3],
            capture_result: [0; 3],
            clear_hl: [0; 3],
            pipe_dir: [0; 4],
            search_match: [0; 3],
            search_case: [0; 3],
            mouse_screen: [0; 3],
            fact_query: [0; 6],
            fact_answer: [0; 4],
            mouse_event: [0; 7],
            mouse_button: [0; 12],
            mouse_encoding: [0; 3],
            client_theme: [0; 3],
            shell_mark: [0; 4],
            cursor_keys: [0; 2],
            keypad: [0; 2],
            bpaste: [0; 2],
            ext_keys: [0; 3],
            ext_fmt: [0; 3],
            pane_start: [0; 4],
            job_stderr: [0; 3],
            job_output: [0; 3],
            file_write: [0; 3],
            client_bytes: [0; 3],
            redraw: [0; 3],
            prompt_freeze: [0; 3],
            client_exit: [0; 9],
            copy_source: [0; 4],
            mode_keys: [0; 3],
            sel_mode: [0; 4],
            line_numbers: [0; 3],
            line_num_mode: [0; 5],
            search_dir: [0; 3],
            search_kind: [0; 3],
            jump_kind: [0; 5],
            copy_prompt_target: [0; 3],
            copy_format: [0; 3],
            copy_incr: [0; 5],
        }
    }

    fn verify(&self) -> (usize, usize) {
        let mut hit = 0_usize;
        let mut total = 0_usize;
        let check = |label: &str,
                     counts: &[u32],
                     first: usize,
                     last: usize,
                     hit: &mut usize,
                     total: &mut usize| {
            for (k, &count) in counts.iter().enumerate().take(last + 1).skip(first) {
                *total += 1;
                assert!(count > 0, "missing {label} value {k}");
                *hit += 1;
            }
        };
        check("client_kind", &self.client_kind, 1, 2, &mut hit, &mut total);
        check("peer_kind", &self.peer_kind, 1, 3, &mut hit, &mut total);
        check("pane_exit", &self.pane_exit, 1, 2, &mut hit, &mut total);
        check("alt_screen", &self.alt_screen, 0, 1, &mut hit, &mut total);
        check(
            "cursor_shape",
            &self.cursor_shape,
            0,
            3,
            &mut hit,
            &mut total,
        );
        check(
            "account_kind",
            &self.account_kind,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check("executable", &self.executable, 1, 2, &mut hit, &mut total);
        check(
            "progress_bar",
            &self.progress_bar,
            0,
            4,
            &mut hit,
            &mut total,
        );
        check(
            "capture_source",
            &self.capture_source,
            1,
            3,
            &mut hit,
            &mut total,
        );
        check(
            "capture_screen",
            &self.capture_screen,
            1,
            3,
            &mut hit,
            &mut total,
        );
        check(
            "capture_content",
            &self.capture_content,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "capture_bound",
            &self.capture_bound,
            1,
            4,
            &mut hit,
            &mut total,
        );
        check("capture_seq", &self.capture_seq, 1, 2, &mut hit, &mut total);
        check(
            "capture_escape",
            &self.capture_escape,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "capture_lnum",
            &self.capture_lnum,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "capture_lflags",
            &self.capture_lflags,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "capture_ltime",
            &self.capture_ltime,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "capture_wrap",
            &self.capture_wrap,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "capture_empty",
            &self.capture_empty,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "capture_trail",
            &self.capture_trail,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "capture_result",
            &self.capture_result,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check("clear_hl", &self.clear_hl, 1, 2, &mut hit, &mut total);
        check("pipe_dir", &self.pipe_dir, 1, 3, &mut hit, &mut total);
        check(
            "search_match",
            &self.search_match,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check("search_case", &self.search_case, 1, 2, &mut hit, &mut total);
        check(
            "mouse_screen",
            &self.mouse_screen,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check("fact_query", &self.fact_query, 1, 5, &mut hit, &mut total);
        check("fact_answer", &self.fact_answer, 1, 3, &mut hit, &mut total);
        check("mouse_event", &self.mouse_event, 1, 6, &mut hit, &mut total);
        for btn in [1_usize, 2, 3, 6, 7, 8, 9, 10, 11] {
            total += 1;
            assert!(
                self.mouse_button[btn] > 0,
                "missing mouse_button value {btn}"
            );
            hit += 1;
        }
        check(
            "mouse_encoding",
            &self.mouse_encoding,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "client_theme",
            &self.client_theme,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check("shell_mark", &self.shell_mark, 1, 3, &mut hit, &mut total);
        check("cursor_keys", &self.cursor_keys, 0, 1, &mut hit, &mut total);
        check("keypad", &self.keypad, 0, 1, &mut hit, &mut total);
        check("bpaste", &self.bpaste, 0, 1, &mut hit, &mut total);
        check("ext_keys", &self.ext_keys, 0, 2, &mut hit, &mut total);
        check("ext_fmt", &self.ext_fmt, 1, 2, &mut hit, &mut total);
        check("pane_start", &self.pane_start, 1, 3, &mut hit, &mut total);
        check("job_stderr", &self.job_stderr, 1, 2, &mut hit, &mut total);
        check("job_output", &self.job_output, 1, 2, &mut hit, &mut total);
        check("file_write", &self.file_write, 1, 2, &mut hit, &mut total);
        check(
            "client_bytes",
            &self.client_bytes,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check("redraw", &self.redraw, 1, 2, &mut hit, &mut total);
        check(
            "prompt_freeze",
            &self.prompt_freeze,
            1,
            2,
            &mut hit,
            &mut total,
        );
        for reason in [1_usize, 2, 5, 6, 7, 8] {
            total += 1;
            assert!(
                self.client_exit[reason] > 0,
                "missing client_exit value {reason}"
            );
            hit += 1;
        }
        check("copy_source", &self.copy_source, 1, 3, &mut hit, &mut total);
        check("mode_keys", &self.mode_keys, 1, 2, &mut hit, &mut total);
        check("sel_mode", &self.sel_mode, 1, 3, &mut hit, &mut total);
        check(
            "line_numbers",
            &self.line_numbers,
            0,
            2,
            &mut hit,
            &mut total,
        );
        check(
            "line_num_mode",
            &self.line_num_mode,
            0,
            4,
            &mut hit,
            &mut total,
        );
        check("search_dir", &self.search_dir, 1, 2, &mut hit, &mut total);
        check("search_kind", &self.search_kind, 1, 2, &mut hit, &mut total);
        check("jump_kind", &self.jump_kind, 1, 4, &mut hit, &mut total);
        check(
            "copy_prompt_target",
            &self.copy_prompt_target,
            1,
            2,
            &mut hit,
            &mut total,
        );
        check("copy_format", &self.copy_format, 1, 1, &mut hit, &mut total);
        check("copy_incr", &self.copy_incr, 1, 4, &mut hit, &mut total);
        (hit, total)
    }
}

struct RustHost {
    engine: Engine,
    output: Output,
    requests: VecDeque<Request>,
    replies: VecDeque<Reply>,
    fixes: Vec<Difference>,
    now_ms: u64,
    next_pid: u32,
    next_temp_id: u32,
    refuse_next_start: bool,
    hold_next_pane_input: bool,
    hold_next_open_popup: bool,
    held_open_popup_id: Option<RequestId>,
    fail_next_alt_capture: bool,
    client_live: [bool; IDS_CAP],
    req_counts: [u32; REQUEST_KIND_COUNT + 1],
    comp_counts: [u32; COMPLETION_COUNT],
    input_counts: [u32; INPUT_COUNT],
    pane_fact_counts: [u32; PANE_FACT_COUNT + 1],
    popup_fact_counts: [u32; POPUP_FACT_COUNT + 1],
    enums: EnumCounts,
    clip_selection_count: u32,
    log: String,
}

impl RustHost {
    fn new() -> Self {
        let limits = Limits {
            sessions: 16,
            windows: 32,
            links: 64,
            panes: 64,
            panes_per_window: 16,
            queue_depth: 64,
        };
        let startup = EngineStartup {
            shell: b"/bin/sh".to_vec(),
            editor: Some(b"vi".to_vec()),
            time_zone: Some(b"UTC0".to_vec()),
            global_environment: vec![b"HOST_BOOT=1".to_vec()],
        };
        let _probe = Engine::try_new(limits).expect("valid default engine");
        let mut engine = Engine::try_new_with_startup(limits, &startup).expect("valid engine");
        engine.set_host_info(HostInfo {
            host: b"host.local".to_vec(),
            socket_path: b"/tmp/host.sock".to_vec(),
            pid: Some(4321),
            start_time_sec: Some(1_700_000_000),
            uid: Some(1000),
            user: b"tester".to_vec(),
        });
        Self {
            engine,
            output: Output::new(),
            requests: VecDeque::new(),
            replies: VecDeque::new(),
            fixes: Vec::new(),
            now_ms: 1_700_000_000_000,
            next_pid: FIRST_PID,
            next_temp_id: 0,
            refuse_next_start: false,
            hold_next_pane_input: false,
            hold_next_open_popup: false,
            held_open_popup_id: None,
            fail_next_alt_capture: false,
            client_live: [false; IDS_CAP],
            req_counts: [0; REQUEST_KIND_COUNT + 1],
            comp_counts: [0; COMPLETION_COUNT],
            input_counts: [0; INPUT_COUNT],
            pane_fact_counts: [0; PANE_FACT_COUNT + 1],
            popup_fact_counts: [0; POPUP_FACT_COUNT + 1],
            enums: EnumCounts::new(),
            clip_selection_count: 0,
            log: String::new(),
        }
    }

    fn section(&mut self, title: &str) {
        let _ = writeln!(self.log, "== {title}");
    }

    fn submit(&mut self, input: Input<'_>) {
        self.record_input(&input);
        self.output.clear();
        self.engine.submit(self.now_ms, input, &mut self.output);
        self.now_ms += 10;
        self.drain_output();
    }

    fn drain_output(&mut self) {
        self.requests.extend(self.output.requests().iter().cloned());
        self.replies.extend(self.output.replies().iter().cloned());
        self.fixes.extend_from_slice(self.output.differences());
        self.output.clear();
    }

    fn record_input(&mut self, input: &Input<'_>) {
        let idx = match input {
            Input::Command { .. } => 0,
            Input::CommandText { .. } => 1,
            Input::Completion { outcome, .. } => {
                self.comp_counts[completion_index(outcome)] += 1;
                2
            }
            Input::ClientConnected { kind, peer, .. } => {
                let k = match kind {
                    ClientKind::Terminal => 1,
                    ClientKind::Control => 2,
                };
                self.enums.client_kind[k] += 1;
                let p = match peer {
                    ClientPeer::ServerOwner => 1,
                    ClientPeer::Credentials { .. } => 2,
                    ClientPeer::Unknown => 3,
                };
                self.enums.peer_kind[p] += 1;
                3
            }
            Input::ClientAttached { .. } => 4,
            Input::ClientResized { .. } => 5,
            Input::ClientDisconnected { .. } => 6,
            Input::KeyInput { .. } => 7,
            Input::Mouse { event, .. } => {
                let (ev_k, btn) = match event.kind {
                    MouseEventKind::Down(b) => (1, Some(b)),
                    MouseEventKind::Up(b) => (2, b),
                    MouseEventKind::Drag(b) => (3, Some(b)),
                    MouseEventKind::Move => (4, None),
                    MouseEventKind::WheelUp => (5, None),
                    MouseEventKind::WheelDown => (6, None),
                };
                self.enums.mouse_event[ev_k] += 1;
                if let Some(b) = btn {
                    self.enums.mouse_button[mouse_button_code(b)] += 1;
                }
                let enc = match event.encoding {
                    MouseEncoding::Sgr => 1,
                    MouseEncoding::Legacy => 2,
                };
                self.enums.mouse_encoding[enc] += 1;
                8
            }
            Input::ClientFocus { .. } => 9,
            Input::ClientThemeChanged { theme, .. } => {
                let t = match theme {
                    ClientTheme::Light => 1,
                    ClientTheme::Dark => 2,
                };
                self.enums.client_theme[t] += 1;
                10
            }
            Input::PaneExited { status, .. } => {
                let s = match status {
                    PaneExitStatus::Exited(_) => 1,
                    PaneExitStatus::Signaled(_) => 2,
                };
                self.enums.pane_exit[s] += 1;
                11
            }
            Input::PaneActivity { .. } => 12,
            Input::PaneBell { .. } => 13,
            Input::PaneFact { fact, .. } => {
                self.pane_fact_counts[pane_fact_kind(fact)] += 1;
                match fact {
                    PaneFact::AlternateScreen(alt) => {
                        let v = match alt {
                            AlternateScreen::Normal => 0,
                            AlternateScreen::Alternate => 1,
                        };
                        self.enums.alt_screen[v] += 1;
                    }
                    PaneFact::Cursor(cur) => {
                        let s = match cur.shape {
                            CursorShape::Default => 0,
                            CursorShape::Block => 1,
                            CursorShape::Underline => 2,
                            CursorShape::Bar => 3,
                        };
                        self.enums.cursor_shape[s] += 1;
                    }
                    PaneFact::ProgressBar(pb) => {
                        let s = match pb.state {
                            ProgressBarState::Hidden => 0,
                            ProgressBarState::Normal => 1,
                            ProgressBarState::Error => 2,
                            ProgressBarState::Indeterminate => 3,
                            ProgressBarState::Paused => 4,
                        };
                        self.enums.progress_bar[s] += 1;
                    }
                    PaneFact::KeyModes(km) => {
                        self.enums.cursor_keys
                            [usize::from(matches!(km.cursor_keys, CursorKeyMode::Application))] +=
                            1;
                        self.enums.keypad
                            [usize::from(matches!(km.keypad, KeypadMode::Application))] += 1;
                        self.enums.bpaste[usize::from(matches!(
                            km.bracketed_paste,
                            BracketedPasteMode::Enabled
                        ))] += 1;
                        let ek = match km.extended_keys {
                            ExtendedKeysMode::Standard => 0,
                            ExtendedKeysMode::Mode1 => 1,
                            ExtendedKeysMode::Mode2 => 2,
                        };
                        self.enums.ext_keys[ek] += 1;
                        let ef = match km.extended_keys_format {
                            ExtendedKeysFormat::Xterm => 1,
                            ExtendedKeysFormat::CsiU => 2,
                        };
                        self.enums.ext_fmt[ef] += 1;
                    }
                    _ => {}
                }
                14
            }
            Input::PaneSetClipboard { selection, .. } => {
                if !selection.is_empty() {
                    self.clip_selection_count += 1;
                }
                15
            }
            Input::PaneShellMark { mark, .. } => {
                let m = match mark {
                    PaneShellMark::Prompt => 1,
                    PaneShellMark::CommandStarted => 2,
                    PaneShellMark::CommandFinished { .. } => 3,
                };
                self.enums.shell_mark[m] += 1;
                16
            }
            Input::PanePipeClosed { .. } => 17,
            Input::PopupExited { status, .. } => {
                let s = match status {
                    PaneExitStatus::Exited(_) => 1,
                    PaneExitStatus::Signaled(_) => 2,
                };
                self.enums.pane_exit[s] += 1;
                18
            }
            Input::PopupFact { fact, .. } => {
                self.popup_fact_counts[popup_fact_kind(fact)] += 1;
                19
            }
            Input::Event { .. } => 20,
            Input::JobOutput { .. } => 21,
            Input::Deadline => 22,
            Input::ClientResumed { .. } => 23,
        };
        self.input_counts[idx] += 1;
    }

    fn drain(&mut self) {
        for _ in 0..256 {
            let Some(request) = self.requests.pop_front() else {
                break;
            };
            self.handle_request(&request);
        }
        assert!(self.requests.is_empty(), "undrained requests");
        while let Some(reply) = self.replies.pop_front() {
            self.print_reply(&reply);
        }
    }

    fn submit_cmd(&mut self, client: Option<u32>, args: &[&[u8]]) {
        self.submit(Input::Command {
            client: client.map(ClientId::new),
            caller: Caller::empty(),
            arguments: args,
        });
        self.drain();
    }

    fn submit_text(&mut self, text: &[u8]) {
        self.submit(Input::CommandText {
            client: None,
            caller: Caller::empty(),
            text,
        });
        self.drain();
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors C connect_client helper parameters for parity"
    )]
    fn connect_client(
        &mut self,
        name: &[u8],
        tty: &[u8],
        kind: ClientKind,
        session: Option<u32>,
        width: u32,
        height: u32,
        peer: ClientPeer<'_>,
    ) {
        let features = TerminalFeatures::UTF8
            .union(TerminalFeatures::CLIPBOARD)
            .union(TerminalFeatures::EXTENDED_KEYS)
            .union(TerminalFeatures::FOCUS_EVENTS)
            .union(TerminalFeatures::RGB)
            .union(TerminalFeatures::HYPERLINKS)
            .union(TerminalFeatures::SYNC_OUTPUT);
        self.submit(Input::ClientConnected {
            name,
            tty,
            kind,
            session: session.map(SessionId::new),
            width,
            height,
            features,
            peer,
        });
        self.drain();
    }

    fn send_key_name(&mut self, client_id: u32, name: &[u8]) {
        let key = match KeyCode::parse(name) {
            KeyParse::Key(k) => k,
            KeyParse::Unknown => panic!("unexpected key parse for {name:?}"),
        };
        self.submit(Input::KeyInput {
            client: ClientId::new(client_id),
            key,
        });
        self.drain();
    }

    fn log_tree_waiting(
        &mut self,
        pane: PaneId,
        tag: &str,
        expect_text: Option<&[u8]>,
        tv: &mut TreeViewBuffer,
    ) {
        assert!(
            self.engine
                .build_pane_tree_view(pane, self.now_ms, 100, 45, tv)
                .expect("tree waiting view")
        );
        match (tv.waiting_box(), expect_text) {
            (None, None) => {
                assert!(tv.waiting_text().is_empty());
                let _ = writeln!(self.log, "TREE waiting {tag} visible=0");
            }
            (Some(wb), Some(expected)) => {
                if !expected.is_empty() {
                    assert_eq!(tv.waiting_text(), expected);
                }
                let _ = write!(
                    self.log,
                    "TREE waiting {tag} box={},{},{}x{} text={},{} style={},{},{},{} value=",
                    wb.rect.x,
                    wb.rect.y,
                    wb.rect.width,
                    wb.rect.height,
                    wb.text_x,
                    wb.text_y,
                    wb.style.fg.raw(),
                    wb.style.bg.raw(),
                    wb.style.us.raw(),
                    wb.style.attrs.bits()
                );
                write_escaped(&mut self.log, tv.waiting_text());
                self.log.push('\n');
            }
            (got, expected) => {
                panic!("tree waiting {tag} mismatch: got={got:?} expected={expected:?}")
            }
        }
    }

    fn type_ascii(&mut self, client_id: u32, bytes: &[u8]) {
        for &b in bytes {
            self.submit(Input::KeyInput {
                client: ClientId::new(client_id),
                key: KeyCode::from_raw(u64::from(b)),
            });
            self.drain();
        }
    }

    fn send_mouse(
        &mut self,
        client_id: u32,
        x: u32,
        y: u32,
        kind: MouseEventKind,
        encoding: MouseEncoding,
    ) {
        self.submit(Input::Mouse {
            client: ClientId::new(client_id),
            event: RawMouseEvent {
                x,
                y,
                kind,
                modifiers: MouseModifiers::NONE,
                encoding,
            },
        });
        self.drain();
    }

    fn handle_request(&mut self, request: &Request) {
        let kind_code = request_kind_code(&request.kind);
        self.req_counts[kind_code] += 1;
        let id = request.id.raw();
        match &request.kind {
            RequestKind::StartPane {
                pane,
                width,
                height,
                mode,
                ..
            } => {
                let m = start_mode_code(*mode);
                self.enums.pane_start[m as usize] += 1;
                let _ = writeln!(
                    self.log,
                    "REQ id={id} start_pane pane=%{} size={width}x{height} mode={m}",
                    pane.raw()
                );
                if self.refuse_next_start {
                    self.refuse_next_start = false;
                    self.submit(Input::Completion {
                        request: request.id,
                        outcome: CompletionOutcome::Failed {
                            reason: b"spawn refused",
                        },
                    });
                } else {
                    let pid = self.next_pid;
                    self.next_pid += 1;
                    self.submit(Input::Completion {
                        request: request.id,
                        outcome: CompletionOutcome::Started { pid },
                    });
                }
            }
            RequestKind::ResizePane {
                pane,
                width,
                height,
            } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} resize_pane pane=%{} size={width}x{height}",
                    pane.raw()
                );
            }
            RequestKind::WritePane { pane, data } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} write_pane pane=%{} data=",
                    pane.raw()
                );
                write_escaped(&mut self.log, data);
                self.log.push('\n');
            }
            RequestKind::ResetPane { pane } => {
                let _ = writeln!(self.log, "REQ id={id} reset_pane pane=%{}", pane.raw());
            }
            RequestKind::ClosePane { pane } => {
                let _ = writeln!(self.log, "REQ id={id} close_pane pane=%{}", pane.raw());
            }
            RequestKind::RunJob {
                command,
                stderr,
                output_mode,
                ..
            } => {
                let se_code = match stderr {
                    JobStderr::Discard => 1_usize,
                    JobStderr::Capture => 2,
                };
                self.enums.job_stderr[se_code] += 1;
                let out_code = match output_mode {
                    JobOutputMode::OnExit => 1_u32,
                    JobOutputMode::Stream => 2,
                };
                self.enums.job_output[out_code as usize] += 1;
                let _ = write!(self.log, "REQ id={id} run_job out={out_code} cmd=");
                write_escaped(&mut self.log, command);
                self.log.push('\n');
                if *output_mode == JobOutputMode::Stream {
                    self.submit(Input::JobOutput {
                        request: request.id,
                        data: b"stream-ok\n",
                    });
                    return;
                }
                let out_bytes: &[u8] = if command.as_slice() == b"echo hi" {
                    b"hi-out\n"
                } else if command.as_slice() == b"echo later" {
                    b"later-out\n"
                } else {
                    b"job-ok\n"
                };
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::JobFinished {
                        status: 0,
                        output: out_bytes,
                    },
                });
            }
            RequestKind::ReadFile { path } => {
                let _ = write!(self.log, "REQ id={id} read_file path=");
                write_escaped(&mut self.log, path);
                self.log.push('\n');
                let contents: &[u8] = if path.as_slice() == b"/etc/host.conf" {
                    concat!(
                        "set-option -g @from_conf ok\n",
                        "set-hook -g pane-exited 'set-option -g @dead_hook yes'\n",
                        "set-hook -g pane-focus-in 'set-option -g @ev_hook yes'\n"
                    )
                    .as_bytes()
                } else {
                    b"edited-buffer\n"
                };
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::FileRead { contents },
                });
            }
            RequestKind::WriteFile { path, data, mode } => {
                let m = match mode {
                    FileWriteMode::Truncate => 1_u32,
                    FileWriteMode::Append => 2,
                };
                self.enums.file_write[m as usize] += 1;
                let _ = write!(self.log, "REQ id={id} write_file mode={m} path=");
                write_escaped(&mut self.log, path);
                let _ = writeln!(self.log, " bytes={}", data.len());
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::FileWritten,
                });
            }
            RequestKind::GlobPaths { pattern } => {
                let _ = write!(self.log, "REQ id={id} glob_paths pattern=");
                write_escaped(&mut self.log, pattern);
                self.log.push('\n');
                let matched: &[&[u8]] = &[pattern.as_slice()];
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::GlobMatched { paths: matched },
                });
            }
            RequestKind::PaneViewLine { pane, line } => {
                if self.req_counts[10] <= 2 {
                    let _ = write!(
                        self.log,
                        "REQ id={id} pane_view_line pane=%{} line=",
                        pane.raw()
                    );
                    write_escaped(&mut self.log, line);
                    self.log.push('\n');
                }
            }
            RequestKind::ClientBytes { client, kind, data } => {
                let m = match kind {
                    ClientBytesKind::Control => 1_u32,
                    ClientBytesKind::Reply => 2,
                };
                self.enums.client_bytes[m as usize] += 1;
                if self.req_counts[11] <= 4 {
                    let _ = writeln!(
                        self.log,
                        "REQ id={id} client_bytes client={} mode={m} bytes={}",
                        client.raw(),
                        data.len()
                    );
                }
            }
            RequestKind::DetachClient { client, reason, .. } => {
                let r = exit_reason_code(*reason);
                self.enums.client_exit[r as usize] += 1;
                let cid = client.raw() as usize;
                assert!(
                    cid < IDS_CAP && self.client_live[cid],
                    "detach_client for non-live client {cid}"
                );
                self.client_live[cid] = false;
                let _ = writeln!(
                    self.log,
                    "REQ id={id} detach_client client={} reason={r}",
                    client.raw(),
                );
            }
            RequestKind::SuspendClient { client } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} suspend_client client={}",
                    client.raw()
                );
            }
            RequestKind::LockClient { client, command } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} lock_client client={} cmd=",
                    client.raw()
                );
                write_escaped(&mut self.log, command);
                self.log.push('\n');
            }
            RequestKind::EndClient { client, reason, .. } => {
                let r = exit_reason_code(*reason);
                self.enums.client_exit[r as usize] += 1;
                let cid = client.raw() as usize;
                assert!(
                    cid < IDS_CAP && self.client_live[cid],
                    "end_client for non-live client {cid}"
                );
                self.client_live[cid] = false;
                let _ = writeln!(
                    self.log,
                    "REQ id={id} end_client client={} reason={r}",
                    client.raw(),
                );
            }
            RequestKind::SetClipboard {
                client,
                selection,
                data,
            } => {
                let mut flags = 0_u32;
                if client.is_some() {
                    flags |= 1 << 1;
                }
                let byte_len = if selection.is_empty() {
                    data.len()
                } else {
                    flags |= 1 << 7;
                    4 + selection.len() + 4 + data.len()
                };
                let _ = writeln!(
                    self.log,
                    "REQ id={id} set_clipboard flags={flags} bytes={byte_len}"
                );
            }
            RequestKind::CopyModeAction {
                pane,
                action,
                settings,
                ..
            } => {
                self.record_copy_mode_enums(action, settings);
                let _ = writeln!(
                    self.log,
                    "REQ id={id} copy_mode_action pane=%{} cmd={}",
                    pane.raw(),
                    copy_command_code(action)
                );
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::CopyModeDone {
                        exited: false,
                        copied: None,
                        pipe_command: None,
                    },
                });
            }
            RequestKind::StopServer => {
                let _ = writeln!(self.log, "REQ id={id} stop_server");
            }
            RequestKind::ExecClient {
                client, command, ..
            } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} exec_client client={} cmd=",
                    client.raw()
                );
                write_escaped(&mut self.log, command);
                self.log.push('\n');
            }
            RequestKind::RedrawClient { scope, .. } => {
                let s = match scope {
                    RedrawScope::All => 1_usize,
                    RedrawScope::Status => 2,
                };
                self.enums.redraw[s] += 1;
            }
            RequestKind::QueryClipboard { client } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} query_clipboard client={}",
                    client.raw()
                );
            }
            RequestKind::ReportPaneColours {
                client,
                pane,
                report,
                ..
            } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} report_pane_colours client={} pane=%{} data=",
                    client.raw(),
                    pane.raw()
                );
                write_escaped(&mut self.log, report);
                self.log.push('\n');
            }
            RequestKind::ClientMessage {
                client, message, ..
            } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} client_message client={} msg=",
                    client.raw()
                );
                write_escaped(&mut self.log, message);
                self.log.push('\n');
            }
            RequestKind::PromptOpened {
                client,
                pane,
                freeze,
            } => {
                let mut flags = 0_u32;
                if client.is_some() {
                    flags |= 1 << 1;
                }
                if pane.is_some() {
                    flags |= 1 << 4;
                }
                let mode = match freeze {
                    PromptFreeze::Freeze => 1_u32,
                    PromptFreeze::NoFreeze => 2,
                };
                self.enums.prompt_freeze[mode as usize] += 1;
                let _ = writeln!(
                    self.log,
                    "REQ id={id} prompt_opened flags={flags} mode={mode}"
                );
            }
            RequestKind::QueryTerminalColours { client } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} query_terminal_colours client={}",
                    client.raw()
                );
            }
            RequestKind::CapturePane { pane, source } => {
                let src = match source {
                    PaneCaptureSource::Grid => 1_u32,
                    PaneCaptureSource::Pending { escape } => {
                        self.enums.capture_escape[capture_escape_code(*escape)] += 1;
                        2
                    }
                    PaneCaptureSource::History {
                        screen,
                        content,
                        start,
                        end,
                        sequences,
                        escape,
                        line_numbers,
                        line_flags,
                        line_time,
                        wrapped_lines,
                        empty_cells,
                        trailing_spaces,
                    } => {
                        let sc = match screen {
                            CaptureScreen::Main => 1,
                            CaptureScreen::Alternate => 2,
                            CaptureScreen::Mode => 3,
                        };
                        self.enums.capture_screen[sc] += 1;
                        let ct = match content {
                            CaptureContent::Text => 1,
                            CaptureContent::Hyperlinks => 2,
                        };
                        self.enums.capture_content[ct] += 1;
                        self.enums.capture_bound[capture_bound_code(*start)] += 1;
                        self.enums.capture_bound[capture_bound_code(*end)] += 1;
                        let sq = match sequences {
                            CaptureSequences::Plain => 1,
                            CaptureSequences::Include => 2,
                        };
                        self.enums.capture_seq[sq] += 1;
                        self.enums.capture_escape[capture_escape_code(*escape)] += 1;
                        let ln = match line_numbers {
                            CaptureLineNumbers::Omit => 1,
                            CaptureLineNumbers::Include => 2,
                        };
                        self.enums.capture_lnum[ln] += 1;
                        let lf = match line_flags {
                            CaptureLineFlags::Omit => 1,
                            CaptureLineFlags::Include => 2,
                        };
                        self.enums.capture_lflags[lf] += 1;
                        let lt = match line_time {
                            CaptureLineTime::Omit => 1,
                            CaptureLineTime::Include => 2,
                        };
                        self.enums.capture_ltime[lt] += 1;
                        let wl = match wrapped_lines {
                            CaptureWrappedLines::Break => 1,
                            CaptureWrappedLines::Join => 2,
                        };
                        self.enums.capture_wrap[wl] += 1;
                        let ec = match empty_cells {
                            CaptureEmptyCells::Include => 1,
                            CaptureEmptyCells::Omit => 2,
                        };
                        self.enums.capture_empty[ec] += 1;
                        let ts = match trailing_spaces {
                            CaptureTrailingSpaces::Trim => 1,
                            CaptureTrailingSpaces::Preserve => 2,
                        };
                        self.enums.capture_trail[ts] += 1;
                        3
                    }
                };
                self.enums.capture_source[src as usize] += 1;
                let _ = writeln!(
                    self.log,
                    "REQ id={id} capture_pane pane=%{} src={src}",
                    pane.raw()
                );
                if self.fail_next_alt_capture
                    && matches!(
                        source,
                        PaneCaptureSource::History {
                            screen: CaptureScreen::Alternate,
                            ..
                        }
                    )
                {
                    self.fail_next_alt_capture = false;
                    self.enums.capture_result[2] += 1;
                    self.submit(Input::Completion {
                        request: request.id,
                        outcome: CompletionOutcome::PaneCaptured {
                            result: PaneCaptureResult::NoAlternateScreen,
                        },
                    });
                    return;
                }
                self.enums.capture_result[1] += 1;
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PaneCaptured {
                        result: PaneCaptureResult::Bytes(b"cap-line\n"),
                    },
                });
            }
            RequestKind::ClearPaneHistory { pane, hyperlinks } => {
                let m = match hyperlinks {
                    ClearHyperlinks::Keep => 1_u32,
                    ClearHyperlinks::Clear => 2,
                };
                self.enums.clear_hl[m as usize] += 1;
                let _ = writeln!(
                    self.log,
                    "REQ id={id} clear_pane_history pane=%{} mode={m}",
                    pane.raw()
                );
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PaneHistoryCleared,
                });
            }
            RequestKind::OpenPanePipe {
                pane,
                direction,
                command,
            } => {
                let m = match direction {
                    PipeDirection::Output => 1_u32,
                    PipeDirection::Input => 2,
                    PipeDirection::InputOutput => 3,
                };
                self.enums.pipe_dir[m as usize] += 1;
                let _ = write!(
                    self.log,
                    "REQ id={id} open_pane_pipe pane=%{} mode={m} cmd=",
                    pane.raw()
                );
                write_escaped(&mut self.log, command);
                self.log.push('\n');
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PipeOpened { pid: 6666 },
                });
            }
            RequestKind::ClosePanePipe { pane } => {
                let _ = writeln!(self.log, "REQ id={id} close_pane_pipe pane=%{}", pane.raw());
            }
            RequestKind::TrimPaneHistory { pane } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} trim_pane_history pane=%{}",
                    pane.raw()
                );
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PaneHistoryTrimmed,
                });
            }
            RequestKind::FeedPaneInput { pane, .. } => {
                let hold = i32::from(self.hold_next_pane_input);
                let _ = writeln!(
                    self.log,
                    "REQ id={id} feed_pane_input pane=%{} hold={hold}",
                    pane.raw()
                );
                if self.hold_next_pane_input {
                    self.hold_next_pane_input = false;
                    return;
                }
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PaneInputFinished,
                });
            }
            RequestKind::QueryPaneFacts { queries } => {
                self.handle_query_pane_facts(request.id, queries);
            }
            RequestKind::OpenPopup {
                client,
                width,
                height,
                mode,
                ..
            } => {
                let m = start_mode_code(*mode);
                self.enums.pane_start[m as usize] += 1;
                let _ = writeln!(
                    self.log,
                    "REQ id={id} open_popup client={} size={width}x{height}",
                    client.raw()
                );
                if self.hold_next_open_popup {
                    self.hold_next_open_popup = false;
                    self.held_open_popup_id = Some(request.id);
                    return;
                }
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::PopupOpened,
                });
            }
            RequestKind::ResizePopup {
                client,
                width,
                height,
            } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} resize_popup client={} size={width}x{height}",
                    client.raw()
                );
            }
            RequestKind::WritePopup { client, data } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} write_popup client={} data=",
                    client.raw()
                );
                write_escaped(&mut self.log, data);
                self.log.push('\n');
            }
            RequestKind::ClosePopup { client } => {
                let _ = writeln!(self.log, "REQ id={id} close_popup client={}", client.raw());
            }
            RequestKind::CreateTempFile { contents } => {
                self.next_temp_id += 1;
                let path = format!("/tmp/mux-host-{}", self.next_temp_id);
                let _ = writeln!(
                    self.log,
                    "REQ id={id} create_temp_file bytes={} path={path}",
                    contents.len()
                );
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::TempFileCreated {
                        path: path.as_bytes(),
                    },
                });
            }
            RequestKind::RemoveFile { path } => {
                let _ = write!(self.log, "REQ id={id} remove_file path=");
                write_escaped(&mut self.log, path);
                self.log.push('\n');
            }
            RequestKind::LookupAccount { kind, name } => {
                let m = match kind {
                    AccountKind::User => 1_u32,
                    AccountKind::Group => 2,
                };
                self.enums.account_kind[m as usize] += 1;
                let _ = write!(self.log, "REQ id={id} lookup_account mode={m} name=");
                write_escaped(&mut self.log, name);
                self.log.push('\n');
                let account = if *kind == AccountKind::User && name.as_slice() == b"alice" {
                    Some(ResolvedAccount {
                        id: 2000,
                        name: b"alice",
                    })
                } else if *kind == AccountKind::User && name.as_slice() == b"bob" {
                    Some(ResolvedAccount {
                        id: 2001,
                        name: b"bob",
                    })
                } else if *kind == AccountKind::Group && name.as_slice() == b"devs" {
                    Some(ResolvedAccount {
                        id: 3000,
                        name: b"devs",
                    })
                } else {
                    None
                };
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::AccountResolved { account },
                });
            }
            RequestKind::LookupAccountNames { queries } => {
                let _ = write!(
                    self.log,
                    "REQ id={id} lookup_account_names count={}",
                    queries.len()
                );
                let answers: Vec<Option<&[u8]>> = queries
                    .iter()
                    .map(|q| {
                        let k = match q.kind {
                            AccountKind::User => 1_u32,
                            AccountKind::Group => 2,
                        };
                        self.enums.account_kind[k as usize] += 1;
                        let _ = write!(self.log, " ({k}:{})", q.id);
                        match (q.kind, q.id) {
                            (AccountKind::User, 1000) => Some(b"tester".as_slice()),
                            (AccountKind::User, 2000) => Some(b"alice".as_slice()),
                            (AccountKind::User, 2001) => Some(b"bob".as_slice()),
                            (AccountKind::Group, 3000) => Some(b"devs".as_slice()),
                            _ => None,
                        }
                    })
                    .collect();
                self.log.push('\n');
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::AccountNamesResolved { names: &answers },
                });
            }
            RequestKind::QueryTerminals { .. } => {
                let _ = writeln!(self.log, "REQ id={id} query_terminals");
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::TerminalsReport {
                        text: b"xterm-256color: RGB\n",
                    },
                });
            }
            RequestKind::QueryJobs => {
                let _ = writeln!(self.log, "REQ id={id} query_jobs");
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::JobsReport {
                        text: b"job 1: running\n",
                    },
                });
            }
            RequestKind::CheckExecutable { path } => {
                let _ = write!(self.log, "REQ id={id} check_executable path=");
                write_escaped(&mut self.log, path);
                self.log.push('\n');
                let executable = if path.as_slice() == b"/bin/zsh" {
                    self.enums.executable[1] += 1;
                    ExecutableCheck::Executable
                } else {
                    self.enums.executable[2] += 1;
                    ExecutableCheck::NotExecutable
                };
                self.submit(Input::Completion {
                    request: request.id,
                    outcome: CompletionOutcome::ExecutableChecked { executable },
                });
            }
            RequestKind::CancelJob { request: target } => {
                let _ = writeln!(self.log, "REQ id={id} cancel_job target={}", target.raw());
            }
            RequestKind::CancelPaneInput { request: target } => {
                let _ = writeln!(
                    self.log,
                    "REQ id={id} cancel_pane_input target={}",
                    target.raw()
                );
            }
        }
    }

    fn handle_query_pane_facts(
        &mut self,
        req_id: multiplexer_engine::RequestId,
        queries: &[PaneFactQuery],
    ) {
        let _ = write!(
            self.log,
            "REQ id={} query_pane_facts count={}",
            req_id.raw(),
            queries.len()
        );
        let answers: Vec<PaneFactAnswer<'_>> = queries
            .iter()
            .map(|q| {
                let (k_code, qref, val) = match &q.kind {
                    PaneFactQueryKind::HistoryAllBytes => (
                        1_u32,
                        PaneFactQueryKindRef::HistoryAllBytes,
                        PaneFactAnswerValue::Bytes(b"4096"),
                    ),
                    PaneFactQueryKind::MouseWord { x, y, screen } => {
                        self.enums.mouse_screen[mouse_screen_code(*screen)] += 1;
                        (
                            2,
                            PaneFactQueryKindRef::MouseWord {
                                x: *x,
                                y: *y,
                                screen: *screen,
                            },
                            PaneFactAnswerValue::Bytes(b"word"),
                        )
                    }
                    PaneFactQueryKind::MouseLine { y, screen } => {
                        self.enums.mouse_screen[mouse_screen_code(*screen)] += 1;
                        (
                            3,
                            PaneFactQueryKindRef::MouseLine {
                                y: *y,
                                screen: *screen,
                            },
                            PaneFactAnswerValue::Bytes(b"line"),
                        )
                    }
                    PaneFactQueryKind::MouseHyperlink { x, y, screen } => {
                        self.enums.mouse_screen[mouse_screen_code(*screen)] += 1;
                        (
                            4,
                            PaneFactQueryKindRef::MouseHyperlink {
                                x: *x,
                                y: *y,
                                screen: *screen,
                            },
                            PaneFactAnswerValue::Missing,
                        )
                    }
                    PaneFactQueryKind::PaneSearch {
                        matching,
                        case,
                        pattern,
                    } => {
                        let m = match matching {
                            PaneSearchMatch::Glob => 1,
                            PaneSearchMatch::Regex => 2,
                        };
                        let c = match case {
                            PaneSearchCase::Sensitive => 1,
                            PaneSearchCase::Insensitive => 2,
                        };
                        self.enums.search_match[m] += 1;
                        self.enums.search_case[c] += 1;
                        (
                            5,
                            PaneFactQueryKindRef::PaneSearch {
                                matching: *matching,
                                case: *case,
                                pattern: pattern.as_slice(),
                            },
                            PaneFactAnswerValue::Search {
                                matched_row: Some(7),
                            },
                        )
                    }
                };
                self.enums.fact_query[k_code as usize] += 1;
                let ans_code = match val {
                    PaneFactAnswerValue::Missing => 1,
                    PaneFactAnswerValue::Bytes(_) => 2,
                    PaneFactAnswerValue::Search { .. } => 3,
                };
                self.enums.fact_answer[ans_code] += 1;
                let _ = write!(self.log, " ({k_code}:%{})", q.pane.raw());
                PaneFactAnswer {
                    query: PaneFactQueryRef {
                        pane: q.pane,
                        kind: qref,
                    },
                    value: val,
                }
            })
            .collect();
        self.log.push('\n');
        self.submit(Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::PaneFacts { answers: &answers },
        });
    }

    fn print_reply(&mut self, reply: &Reply) {
        match &reply.kind {
            ReplyKind::ClientConnected { client } => {
                let cid = client.raw() as usize;
                if cid < IDS_CAP {
                    self.client_live[cid] = true;
                }
                let _ = writeln!(self.log, "REPLY client_connected={}", client.raw());
            }
            ReplyKind::Error { message } => {
                self.log.push_str("REPLY error=");
                write_escaped(&mut self.log, message);
                self.log.push('\n');
            }
            ReplyKind::Ok { lines } if !lines.is_empty() => {
                let _ = write!(self.log, "REPLY ok lines={}", lines.len());
                for line in lines.iter().take(2) {
                    self.log.push_str(" | ");
                    write_escaped(&mut self.log, line);
                }
                self.log.push('\n');
            }
            ReplyKind::ExitStatus { status, lines } => {
                let _ = writeln!(self.log, "REPLY exit_status={status} lines={}", lines.len());
            }
            ReplyKind::Ok { .. } | ReplyKind::OkRaw { .. } | ReplyKind::NotBuilt { .. } => {}
        }
    }

    fn push_all_pane_facts(&mut self, pane_id: u32) {
        let pane = PaneId::new(pane_id);
        let facts: [PaneFact<'_>; 19] = [
            PaneFact::Title(b"shell-title"),
            PaneFact::WorkingDirectory(b"/work/dir"),
            PaneFact::CurrentCommand(b"zsh"),
            PaneFact::CurrentPid(5555),
            PaneFact::AlternateScreen(AlternateScreen::Normal),
            PaneFact::KeyModes(PaneKeyModes {
                cursor_keys: CursorKeyMode::Application,
                keypad: KeypadMode::Normal,
                bracketed_paste: BracketedPasteMode::Enabled,
                extended_keys: ExtendedKeysMode::Mode1,
                extended_keys_format: ExtendedKeysFormat::CsiU,
                backspace: KeyCode::from_raw(0x7f),
            }),
            PaneFact::MouseModes(
                PaneMouseModes::STANDARD
                    .union(PaneMouseModes::BUTTON)
                    .union(PaneMouseModes::SGR),
            ),
            PaneFact::Cursor(PaneCursor {
                x: 4,
                y: 2,
                saved_x: 1,
                saved_y: 0,
                visible: true,
                blinking: false,
                blinking_set: false,
                very_visible: false,
                shape: CursorShape::Block,
                colour: None,
            }),
            PaneFact::History(PaneHistory {
                size: 120,
                copy_offset: 10,
                copy_size: 50,
                in_copy: false,
                bytes: 9000,
                added: 0,
                collected: 0,
                generation: 0,
            }),
            PaneFact::TerminalModes(PaneTerminalModes {
                focus_events: true,
                theme_updates: false,
                insert: false,
                origin: false,
                wrap: true,
                synchronized_output: false,
            }),
            PaneFact::Path(b"/tmp/pane0"),
            PaneFact::ProgressBar(PaneProgressBar {
                state: ProgressBarState::Normal,
                progress: 42,
            }),
            PaneFact::Tty(b"/dev/pts/10"),
            PaneFact::CursorCharacter(Some(b"X")),
            PaneFact::Colours(PaneColours {
                fg: Colour::from_raw(2),
                bg: Colour::from_raw(0),
            }),
            PaneFact::ScrollRegion(PaneScrollRegion {
                upper: 1,
                lower: 20,
            }),
            PaneFact::Output(PaneOutput {
                generation: 3,
                unseen_changes: true,
            }),
            PaneFact::SearchString(b"needle"),
            PaneFact::Tabs(&[8, 16, 24]),
        ];
        for fact in facts {
            self.submit(Input::PaneFact { pane, fact });
            self.drain();
        }
    }

    fn read_direct_state(&mut self, session_id: u32, window_id: u32, client_id: u32) {
        let state = self.engine.state();
        let mut sessions = Vec::new();
        state.collect_sessions(&mut sessions);
        let mut windows = Vec::new();
        state.collect_windows(&mut windows);
        let mut pane_wins = Vec::new();
        state.collect_pane_windows(&mut pane_wins);
        let mut clients = Vec::new();
        state.collect_clients(&mut clients);
        let _ = writeln!(
            self.log,
            "READ sessions={} windows={} panes={} clients={}",
            sessions.len(),
            windows.len(),
            pane_wins.len(),
            clients.len()
        );

        let sd = self
            .engine
            .session_details(SessionId::new(session_id))
            .expect("session exists");
        let _ = write!(self.log, "READ session id={} name=", sd.id.raw());
        write_escaped(&mut self.log, sd.name);
        self.log.push_str(" group=");
        write_escaped(&mut self.log, sd.group.expect("group exists"));
        let _ = writeln!(
            self.log,
            " wins={} attached={}",
            sd.window_count, sd.attached_count
        );

        let wid = WindowId::new(window_id);
        let winfo = state.window(wid).expect("window exists");
        let wname = self.engine.window_name(wid).expect("window name");
        let mut wpanes = Vec::new();
        state.collect_window_panes(wid, &mut wpanes);
        let _ = write!(self.log, "READ window id={} name=", winfo.id.raw());
        write_escaped(&mut self.log, wname);
        let _ = writeln!(
            self.log,
            " size={}x{} panes={}",
            winfo.width,
            winfo.height,
            wpanes.len()
        );

        let cid = ClientId::new(client_id);
        let cdet = self.engine.client_details(cid).expect("client details");
        let kind_code = match cdet.kind {
            ClientKind::Terminal => 1_u32,
            ClientKind::Control => 2,
        };
        let theme_code = match cdet.theme {
            None => 0_u32,
            Some(ClientTheme::Light) => 1,
            Some(ClientTheme::Dark) => 2,
        };
        let _ = write!(
            self.log,
            "READ client id={} kind={kind_code} size={}x{} theme={theme_code} name=",
            cdet.id.raw(),
            cdet.width,
            cdet.height
        );
        write_escaped(&mut self.log, cdet.name);
        self.log.push_str(" tty=");
        write_escaped(&mut self.log, cdet.tty);
        self.log.push_str(" table=");
        write_escaped(
            &mut self.log,
            self.engine.client_key_table(cid).expect("client key table"),
        );
        self.log.push_str(" msg=");
        write_escaped(
            &mut self.log,
            self.engine.client_message(cid).expect("client message"),
        );
        self.log.push('\n');
    }

    fn read_pane_facts_snapshot(&mut self, pane_id: u32) {
        let pf = self
            .engine
            .pane_meta(PaneId::new(pane_id))
            .expect("pane facts");
        let tabs = pf.tabs.as_deref().expect("pane tabs");
        let _ = write!(
            self.log,
            "READ pane_facts pane=%{} pid={} cur={},{} hist={}/{} tabs={},{},{}",
            pf.id.raw(),
            pf.current_pid,
            pf.cursor.x,
            pf.cursor.y,
            pf.history.size,
            pf.history.bytes,
            tabs[0],
            tabs[1],
            tabs[2]
        );
        let byte_fields: [&[u8]; 9] = [
            pf.title.as_slice(),
            pf.working_directory.as_slice(),
            pf.current_command.as_slice(),
            pf.cursor_character.as_deref().expect("cursor char"),
            pf.search_string.as_slice(),
            pf.path.as_slice(),
            pf.tty.as_slice(),
            pf.start_path.as_slice(),
            pf.shell.as_slice(),
        ];
        for (idx, bytes) in byte_fields.iter().enumerate() {
            let _ = write!(self.log, " b{}=", idx + 1);
            write_escaped(&mut self.log, bytes);
        }
        self.log.push('\n');
    }

    fn build_view(&mut self, client_id: u32) -> ClientViewBuffer {
        let mut view = ClientViewBuffer::new();
        self.output.clear();
        self.engine
            .build_client_view_with_output_and_facts(
                ClientId::new(client_id),
                self.now_ms,
                &[],
                &mut view,
                &mut self.output,
            )
            .expect("view builds");
        self.drain_output();
        view
    }

    fn read_base_client_view(&mut self, client_id: u32) {
        let view = self.build_view(client_id);
        let over_code = match view.status_override() {
            StatusBarOverride::None => 0_u32,
            StatusBarOverride::Message { .. } => 1,
            StatusBarOverride::Prompt { .. } => 2,
        };
        let _ = writeln!(
            self.log,
            "VIEW base client={} size={}x{} panes={} runs={} status={} psl={} over={over_code}",
            view.client().raw(),
            view.client_width(),
            view.client_height(),
            view.panes().len(),
            view.window_view().runs().len(),
            view.status_lines().len(),
            view.pane_status_lines().len()
        );
        let sl = &view.status_lines()[0];
        let (sl_tx, sl_lk) = draw_totals(sl);
        let _ = write!(
            self.log,
            "VIEW status0 spans={} ranges={} text_len={} links=",
            sl.spans().len(),
            sl.ranges().len(),
            sl_tx.len()
        );
        write_escaped(&mut self.log, &sl_lk);
        self.log.push('\n');

        let psl = &view.pane_status_lines()[0];
        let (_, psl_lk) = draw_totals(psl.draw());
        let _ = write!(
            self.log,
            "VIEW pane_status0 pane=%{} spans={} ranges={} links=",
            psl.pane.raw(),
            psl.draw().spans().len(),
            psl.ranges().len()
        );
        write_escaped(&mut self.log, &psl_lk);
        self.log.push('\n');

        let (_, ov_lk) = draw_totals(view.override_draw());
        let _ = write!(
            self.log,
            "VIEW override spans={} links=",
            view.override_draw().spans().len()
        );
        write_escaped(&mut self.log, &ov_lk);
        self.log.push_str(" raw=");
        write_escaped(&mut self.log, view.override_text());
        self.log.push('\n');
    }

    fn read_prompt_view(&mut self, tag: &str, pv: &PromptViewBuffer) {
        let pt = match pv.prompt_type() {
            PromptType::Command => 1_u32,
            PromptType::Search => 2,
        };
        let (_, lk) = draw_totals(pv.draw());
        let _ = write!(
            self.log,
            "PROMPT {tag} type={pt} cur={} label=",
            pv.cursor()
        );
        write_escaped(&mut self.log, pv.label());
        self.log.push_str(" text=");
        write_escaped(&mut self.log, pv.text());
        self.log.push_str(" rendered=");
        write_escaped(&mut self.log, pv.rendered());
        let _ = write!(self.log, " spans={} links=", pv.draw().spans().len());
        write_escaped(&mut self.log, &lk);
        self.log.push('\n');
    }

    fn run_startup(&mut self) {
        self.section("startup");
        self.engine.begin_startup_config();
        self.submit_cmd(None, &[b"set-option", b"-g", b"@boot", b"yes"]);
        self.submit_cmd(None, &[b"set-option", b"-s", b"set-clipboard", b"on"]);
        self.submit_cmd(None, &[b"set-option", b"-s", b"get-clipboard", b"request"]);
        self.submit_cmd(
            None,
            &[
                b"set-option",
                b"-g",
                b"status-left",
                b"#[range=window|0,link=https://st.example]S#[norange,nolink]",
            ],
        );
        self.submit_cmd(
            None,
            &[b"set-option", b"-gw", b"pane-border-status", b"top"],
        );
        self.submit_cmd(
            None,
            &[
                b"set-option",
                b"-gw",
                b"pane-border-format",
                b"#[range=pane|%0,link=https://pb.example]#{pane_index}:#{pane_title}#[norange,nolink]",
            ],
        );
        self.submit_cmd(
            None,
            &[
                b"set-option",
                b"-gw",
                b"display-panes-format",
                b"#[link=https://dp.example]#{pane_index}:#{pane_unzoomed_width}x#{pane_unzoomed_height}#[nolink]",
            ],
        );
        self.submit_cmd(
            None,
            &[
                b"set-option",
                b"-gw",
                b"tree-mode-preview-format",
                b"#[link=https://slot.example]#{window_name}#[nolink]",
            ],
        );
        self.output.clear();
        self.engine.finish_startup_config(&mut self.output);
        self.drain_output();
        self.drain();
        self.submit_text(b"source-file /etc/host.conf");
        self.submit(Input::Event {
            name: b"pane-focus-in",
        });
        self.drain();
    }

    fn run_layout_and_clients(&mut self) {
        self.section("sessions_and_clients");
        self.submit_cmd(
            None,
            &[
                b"new-session",
                b"-d",
                b"-s",
                b"work",
                b"-n",
                b"main",
                b"-c",
                b"/start/dir",
            ],
        );
        self.submit_cmd(
            None,
            &[b"new-session", b"-d", b"-s", b"grp", b"-t", b"work"],
        );
        self.submit_cmd(None, &[b"new-window", b"-t", b"work", b"-n", b"second"]);
        self.submit_cmd(None, &[b"select-window", b"-t", b"work:0"]);
        self.submit_cmd(None, &[b"split-window", b"-h", b"-t", b"work:0"]);
        self.submit_cmd(None, &[b"new-pane", b"-t", b"work:0"]);
        self.refuse_next_start = true;
        self.submit_cmd(None, &[b"split-window", b"-v", b"-t", b"work:0"]);
        self.submit_cmd(None, &[b"resize-pane", b"-Z", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"resize-pane", b"-Z", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"select-pane", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"server-access", b"-ar", b"alice"]);
        self.submit_cmd(None, &[b"server-access", b"-ar", b"bob"]);
        self.submit_cmd(None, &[b"server-access", b"-arg", b"devs"]);
        self.submit_cmd(None, &[b"server-access", b"-l"]);
        self.connect_client(
            b"term0",
            b"/dev/pts/0",
            ClientKind::Terminal,
            Some(0),
            100,
            45,
            ClientPeer::ServerOwner,
        );
        self.connect_client(
            b"ctrl1",
            b"/dev/pts/1",
            ClientKind::Control,
            None,
            80,
            24,
            ClientPeer::Credentials {
                uid: 2000,
                gid: None,
                user: Some(b"alice"),
            },
        );
        self.submit(Input::ClientAttached {
            client: ClientId::new(1),
            session: SessionId::new(0),
        });
        self.drain();
        self.connect_client(
            b"denied",
            b"/dev/pts/9",
            ClientKind::Terminal,
            Some(0),
            80,
            24,
            ClientPeer::Unknown,
        );
        self.connect_client(
            b"term2",
            b"/dev/pts/2",
            ClientKind::Terminal,
            Some(0),
            80,
            24,
            ClientPeer::ServerOwner,
        );
        self.connect_client(
            b"term3",
            b"/dev/pts/3",
            ClientKind::Terminal,
            Some(0),
            80,
            24,
            ClientPeer::ServerOwner,
        );
        self.submit_cmd(Some(0), &[b"suspend-client", b"-t", b"term2"]);
        self.submit_cmd(Some(0), &[b"detach-client", b"-t", b"term2"]);
        self.submit_cmd(Some(0), &[b"lock-client", b"-t", b"term3"]);
        self.submit_cmd(
            Some(0),
            &[b"detach-client", b"-E", b"echo bye", b"-t", b"term3"],
        );
        self.submit_cmd(Some(0), &[b"refresh-client", b"-l", b"-t", b"term0"]);
        self.submit_cmd(
            Some(0),
            &[
                b"refresh-client",
                b"-r",
                b"%0:rgb:ffff/0000/0000",
                b"-t",
                b"term0",
            ],
        );
        self.submit(Input::ClientResized {
            client: ClientId::new(0),
            width: 104,
            height: 46,
        });
        self.drain();
        self.submit(Input::ClientFocus {
            client: ClientId::new(0),
            focused: true,
        });
        self.drain();
        self.submit(Input::ClientThemeChanged {
            client: ClientId::new(0),
            theme: ClientTheme::Light,
        });
        self.drain();
        self.submit(Input::ClientThemeChanged {
            client: ClientId::new(0),
            theme: ClientTheme::Dark,
        });
        self.drain();
        self.submit_cmd(
            Some(0),
            &[
                b"display-message",
                b"-c",
                b"term0",
                b"#[link=https://msg.example]hello-msg#[nolink]",
            ],
        );
        self.read_direct_state(0, 0, 0);
    }

    fn run_pane_io(&mut self) {
        self.section("pane_facts_and_io");
        self.push_all_pane_facts(0);
        self.read_pane_facts_snapshot(0);
        for shape in [
            CursorShape::Default,
            CursorShape::Underline,
            CursorShape::Bar,
        ] {
            self.submit(Input::PaneFact {
                pane: PaneId::new(0),
                fact: PaneFact::Cursor(PaneCursor {
                    x: 4,
                    y: 2,
                    saved_x: 0,
                    saved_y: 0,
                    visible: true,
                    blinking: false,
                    blinking_set: false,
                    very_visible: false,
                    shape,
                    colour: None,
                }),
            });
            self.drain();
        }
        for state in [
            ProgressBarState::Hidden,
            ProgressBarState::Error,
            ProgressBarState::Indeterminate,
            ProgressBarState::Paused,
        ] {
            self.submit(Input::PaneFact {
                pane: PaneId::new(0),
                fact: PaneFact::ProgressBar(PaneProgressBar {
                    state,
                    progress: 50,
                }),
            });
            self.drain();
        }
        self.submit(Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::KeyModes(PaneKeyModes {
                cursor_keys: CursorKeyMode::Normal,
                keypad: KeypadMode::Application,
                bracketed_paste: BracketedPasteMode::Disabled,
                extended_keys: ExtendedKeysMode::Standard,
                extended_keys_format: ExtendedKeysFormat::Xterm,
                backspace: KeyCode::from_raw(0x7f),
            }),
        });
        self.drain();
        self.submit(Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::KeyModes(PaneKeyModes {
                cursor_keys: CursorKeyMode::Application,
                keypad: KeypadMode::Normal,
                bracketed_paste: BracketedPasteMode::Enabled,
                extended_keys: ExtendedKeysMode::Mode2,
                extended_keys_format: ExtendedKeysFormat::CsiU,
                backspace: KeyCode::from_raw(0x7f),
            }),
        });
        self.drain();
        self.submit(Input::PaneActivity {
            pane: PaneId::new(0),
            last_output_ms: self.now_ms,
        });
        self.drain();
        self.submit(Input::PaneBell {
            pane: PaneId::new(0),
            last_output_ms: self.now_ms,
        });
        self.drain();
        for mark in [
            PaneShellMark::Prompt,
            PaneShellMark::CommandStarted,
            PaneShellMark::CommandFinished {
                exit_status: Some(0),
            },
        ] {
            self.submit(Input::PaneShellMark {
                pane: PaneId::new(0),
                mark,
            });
            self.drain();
        }
        self.submit_cmd(Some(0), &[b"send-keys", b"-t", b"%0", b"hi"]);
        self.submit_cmd(Some(0), &[b"send-keys", b"-t", b"%0", b"-R"]);
        self.submit_cmd(None, &[b"capture-pane", b"-p", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"capture-pane", b"-p", b"-R", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"capture-pane", b"-p", b"-P", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"capture-pane", b"-p", b"-P", b"-C", b"-t", b"%0"]);
        self.submit(Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::AlternateScreen(AlternateScreen::Alternate),
        });
        self.drain();
        self.submit_cmd(
            None,
            &[
                b"capture-pane",
                b"-p",
                b"-a",
                b"-e",
                b"-C",
                b"-H",
                b"-J",
                b"-L",
                b"-F",
                b"-I",
                b"-S",
                b"-",
                b"-E",
                b"1",
                b"-t",
                b"%0",
            ],
        );
        self.fail_next_alt_capture = true;
        self.submit_cmd(None, &[b"capture-pane", b"-p", b"-a", b"-q", b"-t", b"%0"]);
        self.submit(Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::AlternateScreen(AlternateScreen::Normal),
        });
        self.drain();
        self.submit_cmd(None, &[b"clear-history", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"clear-history", b"-H", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"resize-pane", b"-T", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"pipe-pane", b"-t", b"%0", b"cat"]);
        self.submit(Input::PanePipeClosed {
            pane: PaneId::new(0),
        });
        self.drain();
        self.submit_cmd(None, &[b"pipe-pane", b"-I", b"-t", b"%0", b"cat"]);
        self.submit_cmd(None, &[b"pipe-pane", b"-t", b"%0"]);
        self.submit_cmd(None, &[b"pipe-pane", b"-IO", b"-t", b"%0", b"cat"]);
        self.submit_cmd(None, &[b"pipe-pane", b"-t", b"%0"]);
        self.submit_cmd(
            None,
            &[b"set-buffer", b"-b", b"b0", b"buf-line1\nbuf-line2"],
        );
        self.submit_cmd(None, &[b"save-buffer", b"-b", b"b0", b"/tmp/buf.out"]);
        self.submit_cmd(
            None,
            &[b"save-buffer", b"-a", b"-b", b"b0", b"/tmp/buf.out"],
        );
        self.submit_cmd(
            None,
            &[
                b"split-window",
                b"-d",
                b"-t",
                b"work:0",
                b"/bin/echo",
                b"direct",
            ],
        );
        let direct_pane = self.highest_pane_id();
        self.submit(Input::PaneExited {
            pane: direct_pane,
            status: PaneExitStatus::Signaled(15),
        });
        self.drain();
        self.connect_client(
            b"stdin1",
            b"/dev/pts/4",
            ClientKind::Terminal,
            None,
            80,
            24,
            ClientPeer::ServerOwner,
        );
        self.submit_cmd(Some(4), &[b"split-window", b"-I", b"-t", b"work:0"]);
        let empty_pane = self.highest_pane_id();
        self.submit(Input::PaneExited {
            pane: empty_pane,
            status: PaneExitStatus::Exited(0),
        });
        self.drain();
        self.connect_client(
            b"stdin2",
            b"/dev/pts/5",
            ClientKind::Terminal,
            None,
            80,
            24,
            ClientPeer::ServerOwner,
        );
        self.hold_next_pane_input = true;
        self.submit_cmd(Some(5), &[b"split-window", b"-I", b"-t", b"work:0"]);
        let held_pane = self.highest_pane_id();
        let target_str = format!("%{}", held_pane.raw());
        self.submit_cmd(Some(0), &[b"kill-pane", b"-t", target_str.as_bytes()]);
        self.submit_cmd(None, &[b"select-pane", b"-t", b"%0"]);
        self.submit_cmd(
            None,
            &[
                b"display-message",
                b"-p",
                b"-t",
                b"%0",
                b"#{history_all_bytes} #{C:needle} #{C/ri:needle}",
            ],
        );
        self.submit_cmd(None, &[b"show-messages", b"-T"]);
        self.submit_cmd(None, &[b"show-messages", b"-J"]);
        self.submit_cmd(None, &[b"run-shell", b"-E", b"echo hi"]);
        self.submit_cmd(None, &[b"if-shell", b"true", b"set-option -g @ifok yes"]);
        self.submit_cmd(None, &[b"run-shell", b"-d", b"1", b"echo later"]);
        let limit_ms = self.now_ms + 2000;
        let mut fired = 0_u32;
        for _ in 0..8 {
            let Some(at_ms) = self.engine.deadline() else {
                break;
            };
            if at_ms > limit_ms {
                break;
            }
            if fired == 0 {
                let _ = writeln!(self.log, "DEADLINE {at_ms}");
            }
            fired += 1;
            self.now_ms = at_ms;
            self.submit(Input::Deadline);
            self.drain();
        }
        assert!(fired > 0);
        self.submit(Input::PaneSetClipboard {
            pane: PaneId::new(0),
            selection: b"",
            data: b"osc52-a",
        });
        self.drain();
        self.submit(Input::PaneSetClipboard {
            pane: PaneId::new(0),
            selection: b"p",
            data: b"osc52-b",
        });
        self.drain();
    }

    fn highest_pane_id(&self) -> PaneId {
        let mut pws = Vec::new();
        self.engine.state().collect_pane_windows(&mut pws);
        pws.into_iter()
            .map(|(p, _)| p)
            .max()
            .expect("at least one pane")
    }

    fn run_views_and_streaming(&mut self) {
        self.section("views_and_streaming");
        self.submit_cmd(
            None,
            &[
                b"set-option",
                b"-g",
                b"status-format[0]",
                b"#(echo stream) #{C:viewneedle}",
            ],
        );
        let mut view = ClientViewBuffer::new();
        self.output.clear();
        let err = self
            .engine
            .build_client_view_with_output_and_facts(
                ClientId::new(0),
                self.now_ms,
                &[],
                &mut view,
                &mut self.output,
            )
            .expect_err("expected NeedFacts");
        let ClientViewError::Expand(ExpandError::NeedFacts(queries)) = err else {
            panic!("unexpected view error: {err:?}");
        };
        assert_eq!(queries.len(), 1);
        let ans = [PaneFactAnswer {
            query: PaneFactQueryRef {
                pane: queries[0].pane,
                kind: PaneFactQueryKindRef::PaneSearch {
                    matching: PaneSearchMatch::Glob,
                    case: PaneSearchCase::Sensitive,
                    pattern: b"viewneedle",
                },
            },
            value: PaneFactAnswerValue::Search {
                matched_row: Some(3),
            },
        }];
        self.output.clear();
        self.engine
            .build_client_view_with_output_and_facts(
                ClientId::new(0),
                self.now_ms,
                &ans,
                &mut view,
                &mut self.output,
            )
            .expect("answered view builds");
        self.drain_output();
        self.drain();
        self.submit_cmd(Some(0), &[b"refresh-client", b"-S", b"-t", b"term0"]);
        self.output.clear();
        self.engine
            .build_client_view_with_output_and_facts(
                ClientId::new(0),
                self.now_ms,
                &ans,
                &mut view,
                &mut self.output,
            )
            .expect("forced view builds");
        self.drain_output();
        self.drain();
        self.submit_cmd(
            None,
            &[
                b"set-option",
                b"-g",
                b"status-format[0]",
                b"#[range=window|0,link=https://st.example]S#[norange,nolink] #{session_name}",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"display-message",
                b"-c",
                b"term0",
                b"#[link=https://msg.example]hello-msg#[nolink]",
            ],
        );
        self.read_base_client_view(0);
        let target = FormatTarget::from_defaults(
            self.engine.state(),
            Some(SessionId::new(0)),
            Some(0),
            Some(PaneId::new(0)),
        )
        .with_client(Some(ClientId::new(0)));
        let hist_ans = [PaneFactAnswer {
            query: PaneFactQueryRef {
                pane: PaneId::new(0),
                kind: PaneFactQueryKindRef::HistoryAllBytes,
            },
            value: PaneFactAnswerValue::Bytes(b"4096"),
        }];
        let mut expanded = Vec::new();
        let _ = self
            .engine
            .expand_format_with_facts(
                self.now_ms,
                b"#{session_name}:#{history_all_bytes}",
                target,
                &hist_ans,
                &mut expanded,
            )
            .expect("expand with facts");
        self.log.push_str("EXPAND ");
        write_escaped(&mut self.log, &expanded);
        self.log.push('\n');
    }

    fn run_input_and_overlays(&mut self) {
        self.section("input_and_overlays");
        self.send_key_name(0, b"C-b");
        self.send_key_name(0, b":");
        self.type_ascii(0, b"set-option -g @via_prefix ok");
        self.send_key_name(0, b"Enter");

        self.submit_cmd(
            Some(0),
            &[
                b"command-prompt",
                b"-p",
                b"#[link=https://pr.example]go>#[nolink]",
                b"set-option -g @via_prompt %%",
            ],
        );
        self.type_ascii(0, b"val");
        let mut pv = PromptViewBuffer::new();
        assert!(
            self.engine
                .build_client_prompt_view(ClientId::new(0), self.now_ms, 100, &mut pv)
                .expect("client prompt view")
        );
        self.read_prompt_view("client", &pv);
        self.send_key_name(0, b"Enter");
        self.submit_cmd(
            Some(0),
            &[
                b"command-prompt",
                b"-C",
                b"-p",
                b"nf>",
                b"set-option -g @nf %%",
            ],
        );
        self.send_key_name(0, b"C-c");

        self.send_mouse(
            0,
            2,
            2,
            MouseEventKind::Down(MouseButton::Button1),
            MouseEncoding::Sgr,
        );
        self.send_mouse(
            0,
            4,
            2,
            MouseEventKind::Drag(MouseButton::Button1),
            MouseEncoding::Sgr,
        );
        self.send_mouse(
            0,
            4,
            2,
            MouseEventKind::Up(Some(MouseButton::Button1)),
            MouseEncoding::Sgr,
        );
        self.send_mouse(
            0,
            3,
            2,
            MouseEventKind::Down(MouseButton::Button1),
            MouseEncoding::Legacy,
        );
        self.send_mouse(
            0,
            3,
            2,
            MouseEventKind::Up(Some(MouseButton::Button1)),
            MouseEncoding::Legacy,
        );
        self.send_mouse(0, 3, 2, MouseEventKind::Move, MouseEncoding::Sgr);
        self.send_mouse(0, 3, 2, MouseEventKind::WheelUp, MouseEncoding::Sgr);
        self.send_mouse(0, 3, 2, MouseEventKind::WheelDown, MouseEncoding::Sgr);
        for btn in [
            MouseButton::Button2,
            MouseButton::Button3,
            MouseButton::Button6,
            MouseButton::Button7,
            MouseButton::Button8,
            MouseButton::Button9,
            MouseButton::Button10,
            MouseButton::Button11,
        ] {
            self.send_mouse(0, 3, 2, MouseEventKind::Down(btn), MouseEncoding::Sgr);
            self.send_mouse(0, 3, 2, MouseEventKind::Up(Some(btn)), MouseEncoding::Sgr);
        }
        self.submit_cmd(None, &[b"set-option", b"-g", b"mouse", b"on"]);
        self.submit_cmd(
            None,
            &[
                b"bind-key",
                b"-T",
                b"root",
                b"MouseDown2Pane",
                b"set-option -g -F @m '#{mouse_word}|#{mouse_line}|#{mouse_hyperlink}'",
            ],
        );
        self.submit_cmd(
            None,
            &[
                b"bind-key",
                b"-T",
                b"copy-mode",
                b"MouseDown2Pane",
                b"set-option -g -F @m2 '#{mouse_word}'",
            ],
        );
        self.submit_cmd(
            None,
            &[
                b"bind-key",
                b"-T",
                b"copy-mode-vi",
                b"MouseDown2Pane",
                b"set-option -g -F @m2 '#{mouse_word}'",
            ],
        );
        self.submit(Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::MouseModes(PaneMouseModes::NONE),
        });
        self.drain();
        self.submit_cmd(None, &[b"copy-mode", b"-q", b"-t", b"%0"]);
        self.send_mouse(
            0,
            3,
            20,
            MouseEventKind::Down(MouseButton::Button2),
            MouseEncoding::Sgr,
        );
        self.send_mouse(
            0,
            3,
            20,
            MouseEventKind::Up(Some(MouseButton::Button2)),
            MouseEncoding::Sgr,
        );
        self.now_ms += 1000;
        self.submit_cmd(Some(0), &[b"copy-mode", b"-t", b"%0"]);
        self.send_mouse(
            0,
            3,
            20,
            MouseEventKind::Down(MouseButton::Button2),
            MouseEncoding::Sgr,
        );
        self.send_mouse(
            0,
            3,
            20,
            MouseEventKind::Up(Some(MouseButton::Button2)),
            MouseEncoding::Sgr,
        );
        self.submit_cmd(None, &[b"copy-mode", b"-q", b"-t", b"%0"]);
        self.submit(Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::MouseModes(
                PaneMouseModes::STANDARD
                    .union(PaneMouseModes::BUTTON)
                    .union(PaneMouseModes::SGR),
            ),
        });
        self.drain();

        self.submit_cmd(
            Some(0),
            &[
                b"display-menu",
                b"-c",
                b"term0",
                b"-T",
                b"#[link=https://menu.example]Menu#[nolink]",
                b"#[link=https://row.example]Pick#[nolink]",
                b"p",
                b"set-option -g @picked yes",
                b"",
                b"Other",
                b"o",
                b"",
            ],
        );
        let mview = self.build_view(0);
        let menu = mview.menu().expect("menu view");
        let (_, mt_lk) = draw_totals(menu.title());
        let (_, mr0_lk) = draw_totals(menu.rows()[0].draw());
        let _ = write!(
            self.log,
            "VIEW menu size={}x{} rows={} title_links=",
            menu.width,
            menu.height,
            menu.rows().len()
        );
        write_escaped(&mut self.log, &mt_lk);
        let _ = write!(
            self.log,
            " row0_spans={} row0_links=",
            menu.rows()[0].draw().spans().len()
        );
        write_escaped(&mut self.log, &mr0_lk);
        self.log.push('\n');
        self.send_key_name(0, b"p");

        self.submit_cmd(Some(0), &[b"display-panes", b"-t", b"term0"]);
        let dview = self.build_view(0);
        let dp = dview.display_panes().expect("display-panes view");
        let (_, dp_lk) = draw_totals(dp.entries()[0].format_draw());
        let _ = write!(
            self.log,
            "VIEW display_panes pane=%{} entries={} e0=%{}:{} fmt_links=",
            dp.pane.raw(),
            dp.entries().len(),
            dp.entries()[0].pane.raw(),
            dp.entries()[0].number
        );
        write_escaped(&mut self.log, &dp_lk);
        self.log.push('\n');
        let dp_mode = self.engine.pane_top_mode(dp.pane).expect("dp mode");
        let dp_depth = self.engine.pane_mode_depth(dp.pane);
        let _ = writeln!(
            self.log,
            "MODE pane=%{} kind={} depth={dp_depth}",
            dp.pane.raw(),
            pane_mode_code(dp_mode)
        );
        self.send_key_name(0, b"0");

        self.submit_cmd(
            Some(0),
            &[
                b"display-popup",
                b"-c",
                b"term0",
                b"-w",
                b"36",
                b"-h",
                b"10",
                b"-T",
                b"#[link=https://pop.example]Pop#[nolink]",
                b"-E",
                b"cat",
            ],
        );
        self.submit(Input::PopupFact {
            client: ClientId::new(0),
            fact: PopupFact::KeyModes(PaneKeyModes {
                cursor_keys: CursorKeyMode::Normal,
                keypad: KeypadMode::Normal,
                bracketed_paste: BracketedPasteMode::Disabled,
                extended_keys: ExtendedKeysMode::Standard,
                extended_keys_format: ExtendedKeysFormat::CsiU,
                backspace: KeyCode::from_raw(0),
            }),
        });
        self.drain();
        self.submit(Input::PopupFact {
            client: ClientId::new(0),
            fact: PopupFact::MouseModes(PaneMouseModes::STANDARD.union(PaneMouseModes::SGR)),
        });
        self.drain();
        self.submit(Input::ClientResized {
            client: ClientId::new(0),
            width: 100,
            height: 45,
        });
        self.drain();
        self.send_key_name(0, b"a");
        let pview = self.build_view(0);
        let pop = pview.popup().expect("popup view");
        let (_, pop_lk) = draw_totals(pop.title());
        let _ = write!(
            self.log,
            "VIEW popup size={}x{} title_spans={} title_links=",
            pop.width,
            pop.height,
            pop.title().spans().len()
        );
        write_escaped(&mut self.log, &pop_lk);
        self.log.push('\n');
        self.submit_cmd(None, &[b"display-popup", b"-C", b"-c", b"term0"]);

        self.submit_cmd(
            None,
            &[
                b"display-popup",
                b"-c",
                b"term0",
                b"-k",
                b"-w",
                b"30",
                b"-h",
                b"8",
                b"cat",
            ],
        );
        self.submit(Input::PopupExited {
            client: ClientId::new(0),
            status: PaneExitStatus::Exited(0),
        });
        self.drain();
        self.fixes.clear();
        let _ = self.build_view(0);
        assert!(!self.fixes.is_empty());
        let _ = writeln!(self.log, "FIXES count={}", self.fixes.len());
        self.fixes.clear();
        self.send_key_name(0, b"q");

        self.hold_next_open_popup = true;
        self.held_open_popup_id = None;
        self.submit_cmd(
            Some(0),
            &[
                b"display-popup",
                b"-c",
                b"term0",
                b"-w",
                b"24",
                b"-h",
                b"6",
                b"cat",
            ],
        );
        let held_ok_id = self.held_open_popup_id.expect("held open_popup 1");
        self.submit_cmd(None, &[b"display-popup", b"-C", b"-c", b"term0"]);
        self.submit(Input::Completion {
            request: held_ok_id,
            outcome: CompletionOutcome::PopupOpened,
        });
        self.drain();

        self.hold_next_open_popup = true;
        self.held_open_popup_id = None;
        self.submit_cmd(
            Some(0),
            &[
                b"display-popup",
                b"-c",
                b"term0",
                b"-w",
                b"24",
                b"-h",
                b"6",
                b"cat",
            ],
        );
        let held_fail_id = self.held_open_popup_id.expect("held open_popup 2");
        self.submit_cmd(None, &[b"display-popup", b"-C", b"-c", b"term0"]);
        self.submit(Input::Completion {
            request: held_fail_id,
            outcome: CompletionOutcome::Failed {
                reason: b"popup dropped",
            },
        });
        self.drain();
    }

    fn run_modes(&mut self) {
        self.section("modes");
        self.submit_cmd(None, &[b"set-option", b"-gw", b"clock-mode-colour", b"red"]);
        self.submit_cmd(
            None,
            &[
                b"set-option",
                b"-gw",
                b"clock-mode-style",
                b"24-with-seconds",
            ],
        );
        self.submit_cmd(Some(0), &[b"clock-mode", b"-t", b"%0"]);
        let clk = self
            .engine
            .pane_clock_settings(PaneId::new(0), self.now_ms)
            .expect("clock settings");
        let clk_style = match clk.style {
            ClockModeStyle::Hour12 => 0_u32,
            ClockModeStyle::Hour24 => 1,
            ClockModeStyle::Hour12WithSeconds => 2,
            ClockModeStyle::Hour24WithSeconds => 3,
        };
        let _ = writeln!(
            self.log,
            "CLOCK colour={} style={clk_style}",
            clk.colour.raw()
        );
        self.send_key_name(0, b"q");

        self.submit_cmd(Some(0), &[b"list-keys", b"-T", b"prefix"]);
        assert_eq!(
            self.engine.pane_top_mode(PaneId::new(0)),
            Some(PaneModeKind::View)
        );
        let view_copy = self
            .engine
            .pane_copy_view(PaneId::new(0), self.now_ms)
            .expect("view mode copy view");
        let _ = writeln!(
            self.log,
            "VIEW_MODE pane=%0 source={}",
            copy_source_code(view_copy.settings.source)
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"cursor-down"],
        );
        self.send_key_name(0, b"q");

        self.submit_cmd(None, &[b"set-option", b"-gw", b"mode-keys", b"emacs"]);
        self.submit_cmd(Some(0), &[b"copy-mode", b"-t", b"%0"]);
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-t",
                b"%0",
                b"-X",
                b"search-forward",
                b"needle",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"jump-forward", b"z"],
        );
        let cv = self
            .engine
            .pane_copy_view(PaneId::new(0), self.now_ms)
            .expect("copy view");
        let mut flags = 0_u32;
        if cv.settings.rectangle {
            flags |= 1 << 0;
        }
        if cv.settings.scroll_exit {
            flags |= 1 << 1;
        }
        if cv.settings.hide_position {
            flags |= 1 << 2;
        }
        if cv.settings.show_mark {
            flags |= 1 << 3;
        }
        if cv.settings.refresh_active {
            flags |= 1 << 4;
        }
        if cv.settings.search.is_some() {
            flags |= 1 << 5;
        }
        if cv.settings.jump.is_some() {
            flags |= 1 << 6;
        }
        let _ = write!(
            self.log,
            "COPY source={} flags={flags}",
            copy_source_code(cv.settings.source)
        );
        let cbytes: [&[u8]; 4] = [
            cv.settings
                .search
                .as_ref()
                .expect("search text")
                .text
                .as_slice(),
            cv.settings
                .jump
                .as_ref()
                .expect("jump char")
                .character
                .as_bytes(),
            cv.word_separators,
            cv.position_format,
        ];
        for (idx, bytes) in cbytes.iter().enumerate() {
            let _ = write!(self.log, " c{}=", idx + 1);
            write_escaped(&mut self.log, bytes);
        }
        self.log.push('\n');
        self.submit_cmd(
            None,
            &[b"capture-pane", b"-p", b"-M", b"-T", b"-N", b"-t", b"%0"],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"next-prompt"],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"next-prompt", b"-o"],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-F",
                b"-t",
                b"%0",
                b"-X",
                b"search-forward",
                b"a",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-t",
                b"%0",
                b"-X",
                b"search-backward-text",
                b"b",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-t",
                b"%0",
                b"-X",
                b"search-forward-incremental",
                b"=a",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-t",
                b"%0",
                b"-X",
                b"search-forward-incremental",
                b"+a",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-t",
                b"%0",
                b"-X",
                b"--",
                b"search-forward-incremental",
                b"--",
                b"-a",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-t",
                b"%0",
                b"-X",
                b"search-forward-incremental",
                b"xa",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"jump-backward", b"y"],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"jump-to-forward", b"w"],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"jump-to-backward", b"v"],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-t",
                b"%0",
                b"-X",
                b"selection-mode",
                b"word",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-t",
                b"%0",
                b"-X",
                b"selection-mode",
                b"line",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"send-keys",
                b"-t",
                b"%0",
                b"-X",
                b"selection-mode",
                b"char",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"line-numbers-on"],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"cursor-down"],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"line-numbers-off"],
        );
        self.submit_cmd(
            Some(0),
            &[b"send-keys", b"-t", b"%0", b"-X", b"cursor-down"],
        );
        self.send_key_name(0, b"q");

        self.submit_cmd(None, &[b"set-option", b"-gw", b"mode-keys", b"vi"]);
        for mode in [b"default".as_slice(), b"absolute", b"relative", b"hybrid"] {
            self.submit_cmd(
                None,
                &[b"set-option", b"-gw", b"copy-mode-line-numbers", mode],
            );
            self.submit_cmd(Some(0), &[b"copy-mode", b"-t", b"%0", b"-s", b"%3"]);
            self.submit_cmd(
                Some(0),
                &[b"send-keys", b"-t", b"%0", b"-X", b"cursor-down"],
            );
            self.send_key_name(0, b"q");
        }
        self.submit_cmd(
            None,
            &[b"set-option", b"-gw", b"copy-mode-line-numbers", b"off"],
        );
        self.submit_cmd(None, &[b"set-option", b"-gw", b"mode-keys", b"emacs"]);
    }

    fn run_choosers(&mut self) {
        self.section("choosers");
        self.submit_cmd(
            Some(0),
            &[
                b"choose-tree",
                b"-t",
                b"%0",
                b"-F",
                b"#[link=https://tr.example]#{session_name}#[nolink]",
            ],
        );
        self.send_key_name(0, b"f");
        self.type_ascii(0, b"1");
        self.send_key_name(0, b"Enter");
        self.send_key_name(0, b"C-s");
        self.type_ascii(0, b"w");
        self.send_key_name(0, b"Enter");
        self.send_key_name(0, b"t");
        self.send_key_name(0, b"F1");
        let mut tv = TreeViewBuffer::new();
        assert!(
            self.engine
                .build_pane_tree_view(PaneId::new(0), self.now_ms, 100, 45, &mut tv)
                .expect("tree view")
        );
        let (_, r0_lk) = draw_totals(tv.rows()[0].draw());
        let (_, s0_lk) = draw_totals(tv.preview_slots()[0].label_draw());
        let _ = write!(
            self.log,
            "TREE slots mode={} rows={} tagged={} row0_links=",
            pane_mode_code(tv.mode()),
            tv.rows().len(),
            tv.tagged_count()
        );
        write_escaped(&mut self.log, &r0_lk);
        self.log.push_str(" filter=");
        write_escaped(&mut self.log, tv.filter());
        self.log.push_str(" search=");
        write_escaped(&mut self.log, tv.search());
        self.log.push_str(" title=");
        write_escaped(&mut self.log, tv.preview_title());
        let _ = write!(self.log, " slots={} slot0_links=", tv.preview_slots().len());
        write_escaped(&mut self.log, &s0_lk);
        let _ = writeln!(self.log, " help={}", tv.help_lines().len());

        self.send_key_name(0, b"F1");
        self.send_key_name(0, b"i");
        assert!(
            self.engine
                .build_pane_tree_view(PaneId::new(0), self.now_ms, 100, 45, &mut tv)
                .expect("tree info view")
        );
        let _ = writeln!(
            self.log,
            "TREE info mode={} lines={} line0_spans={}",
            pane_mode_code(tv.mode()),
            tv.preview_lines().len(),
            tv.preview_lines()[0].spans().len()
        );
        self.send_key_name(0, b"Enter");

        self.submit_cmd(Some(0), &[b"choose-buffer", b"-t", b"%0"]);
        assert!(
            self.engine
                .build_pane_tree_view(PaneId::new(0), self.now_ms, 100, 45, &mut tv)
                .expect("tree buffer view")
        );
        let _ = writeln!(
            self.log,
            "TREE buffer mode={} lines={} line0_spans={}",
            pane_mode_code(tv.mode()),
            tv.preview_lines().len(),
            tv.preview_lines()[0].spans().len()
        );
        self.log_tree_waiting(PaneId::new(0), "none", None, &mut tv);
        let key_e = match KeyCode::parse(b"e") {
            KeyParse::Key(k) => k,
            KeyParse::Unknown => panic!("unexpected key parse for e"),
        };
        self.submit(Input::KeyInput {
            client: ClientId::new(0),
            key: key_e,
        });
        self.log_tree_waiting(
            PaneId::new(0),
            "pending",
            Some(b"WAITING FOR EDITOR"),
            &mut tv,
        );
        self.drain();
        self.log_tree_waiting(PaneId::new(0), "running", Some(b""), &mut tv);
        let ed_pane = self.highest_pane_id();
        self.submit(Input::PaneExited {
            pane: ed_pane,
            status: PaneExitStatus::Exited(0),
        });
        self.drain();
        self.log_tree_waiting(PaneId::new(0), "closed", None, &mut tv);
        self.send_key_name(0, b"q");

        self.submit_cmd(Some(0), &[b"choose-client", b"-t", b"%0"]);
        self.send_key_name(0, b"q");

        self.submit_cmd(Some(0), &[b"customize-mode", b"-t", b"%0"]);
        self.send_key_name(0, b"C-s");
        self.type_ascii(0, b"default-shell");
        self.send_key_name(0, b"Enter");
        self.send_key_name(0, b"Enter");
        self.send_key_name(0, b"C-a");
        self.send_key_name(0, b"C-k");
        self.type_ascii(0, b"/tmp/bad-shell");
        self.send_key_name(0, b"Enter");
        self.send_key_name(0, b"Enter");
        self.send_key_name(0, b"C-a");
        self.send_key_name(0, b"C-k");
        self.type_ascii(0, b"/bin/zsh");
        self.send_key_name(0, b"Enter");
        self.send_key_name(0, b"q");

        self.submit_cmd(
            None,
            &[
                b"set-option",
                b"-g",
                b"@tvopt",
                b"#(echo tvjob) #{history_all_bytes}",
            ],
        );
        self.submit_cmd(
            Some(0),
            &[
                b"customize-mode",
                b"-t",
                b"%0",
                b"-f",
                b"#{==:#{option_name},@tvopt}",
            ],
        );
        self.send_key_name(0, b"Down");
        self.send_key_name(0, b"Right");
        self.send_key_name(0, b"Down");
        self.output.clear();
        let err = self
            .engine
            .build_pane_tree_view_with_output_and_facts(
                PaneId::new(0),
                self.now_ms,
                100,
                45,
                &[],
                &mut tv,
                &mut self.output,
            )
            .expect_err("expected NeedFacts");
        let ClientViewError::Expand(ExpandError::NeedFacts(queries)) = err else {
            panic!("unexpected tree view error: {err:?}");
        };
        assert_eq!(queries.len(), 1);
        assert_eq!(queries[0].pane, PaneId::new(0));
        assert_eq!(queries[0].kind, PaneFactQueryKind::HistoryAllBytes);
        let ans = [PaneFactAnswer {
            query: PaneFactQueryRef {
                pane: PaneId::new(0),
                kind: PaneFactQueryKindRef::HistoryAllBytes,
            },
            value: PaneFactAnswerValue::Bytes(b"0,0,1,2,3,4"),
        }];
        self.output.clear();
        assert!(
            self.engine
                .build_pane_tree_view_with_output_and_facts(
                    PaneId::new(0),
                    self.now_ms,
                    100,
                    45,
                    &ans,
                    &mut tv,
                    &mut self.output,
                )
                .expect("answered tree view builds")
        );
        self.drain_output();
        self.drain();
        self.output.clear();
        assert!(
            self.engine
                .build_pane_tree_view_with_output_and_facts(
                    PaneId::new(0),
                    self.now_ms,
                    100,
                    45,
                    &ans,
                    &mut tv,
                    &mut self.output,
                )
                .expect("rebuild tree view builds")
        );
        self.drain_output();
        self.drain();
        let expanded_line = tv
            .preview_lines()
            .iter()
            .map(|line| {
                let (mut text, _) = draw_totals(line);
                while text.last() == Some(&b' ') {
                    text.pop();
                }
                text
            })
            .find(|line| line.starts_with(b"This expands to: "))
            .expect("expanded preview line");
        let _ = write!(
            self.log,
            "TREE facts mode={} line=",
            pane_mode_code(tv.mode())
        );
        write_escaped(&mut self.log, &expanded_line);
        self.log.push('\n');
        self.send_key_name(0, b"q");
        self.submit_cmd(None, &[b"set-option", b"-gu", b"@tvopt"]);

        self.submit_cmd(Some(0), &[b"switch-mode", b"-t", b"%0"]);
        self.type_ascii(0, b"w");
        let mut sv = SwitchViewBuffer::new();
        assert!(
            self.engine
                .build_pane_switch_view(PaneId::new(0), self.now_ms, 100, 45, &mut sv)
                .expect("switch view")
        );
        let _ = writeln!(
            self.log,
            "SWITCH total={} rows={} row0_spans={}",
            sv.total_matches(),
            sv.rows().len(),
            sv.rows()[0].draw().spans().len()
        );
        let mut pv = PromptViewBuffer::new();
        assert!(
            self.engine
                .build_pane_prompt_view(PaneId::new(0), self.now_ms, 100, 45, &mut pv)
                .expect("pane prompt view")
        );
        self.read_prompt_view("pane", &pv);
        self.send_key_name(0, b"Escape");
    }

    fn run_teardown(&mut self) {
        self.section("teardown");
        self.connect_client(
            b"hup0",
            b"/dev/pts/6",
            ClientKind::Terminal,
            Some(0),
            80,
            24,
            ClientPeer::ServerOwner,
        );
        self.submit_cmd(Some(0), &[b"detach-client", b"-P", b"-t", b"hup0"]);
        self.connect_client(
            b"bob0",
            b"/dev/pts/7",
            ClientKind::Terminal,
            Some(0),
            80,
            24,
            ClientPeer::Credentials {
                uid: 2001,
                gid: None,
                user: Some(b"bob"),
            },
        );
        self.submit_cmd(None, &[b"server-access", b"-d", b"bob"]);
        self.connect_client(
            b"susp0",
            b"/dev/pts/8",
            ClientKind::Terminal,
            Some(0),
            80,
            24,
            ClientPeer::ServerOwner,
        );
        self.submit_cmd(Some(0), &[b"suspend-client", b"-t", b"susp0"]);
        self.submit(Input::ClientResumed {
            client: ClientId::new(8),
        });
        self.drain();
        self.submit_cmd(Some(0), &[b"suspend-client", b"-t", b"susp0"]);
        self.submit_cmd(None, &[b"new-session", b"-d", b"-s", b"solo"]);
        self.submit_cmd(
            None,
            &[b"set-option", b"-t", b"solo", b"detach-on-destroy", b"on"],
        );
        let mut sessions = Vec::new();
        self.engine.state().collect_sessions(&mut sessions);
        let solo_session_id = sessions.into_iter().max().expect("solo session").raw();
        let solo_pane_id = self.highest_pane_id().raw();
        self.connect_client(
            b"solo0",
            b"/dev/pts/11",
            ClientKind::Terminal,
            Some(solo_session_id),
            80,
            24,
            ClientPeer::ServerOwner,
        );
        let mut clients = Vec::new();
        self.engine.state().collect_clients(&mut clients);
        let solo_client_id = clients.into_iter().max().expect("solo client").raw();
        let pt = format!("%{solo_pane_id}");
        self.submit_cmd(
            Some(solo_client_id),
            &[b"switch-mode", b"-k", b"-t", pt.as_bytes()],
        );
        self.send_key_name(solo_client_id, b"Escape");

        assert!(self.client_live[1]);
        self.client_live[1] = false;
        self.submit(Input::ClientDisconnected {
            client: ClientId::new(1),
        });
        self.drain();
        assert!(self.client_live[0]);
        self.client_live[0] = false;
        self.submit(Input::ClientDisconnected {
            client: ClientId::new(0),
        });
        self.drain();
        self.submit_cmd(None, &[b"kill-server"]);

        let req_hit = self.req_counts[1..].iter().filter(|&&c| c > 0).count();
        let comp_hit = self.comp_counts.iter().filter(|&&c| c > 0).count();
        let in_hit = self.input_counts.iter().filter(|&&c| c > 0).count();
        let pf_hit = self.pane_fact_counts[1..]
            .iter()
            .filter(|&&c| c > 0)
            .count();
        let pop_hit = self.popup_fact_counts[1..]
            .iter()
            .filter(|&&c| c > 0)
            .count();
        let (enum_hit, enum_total) = self.enums.verify();
        assert_eq!(req_hit, REQUEST_KIND_COUNT);
        assert_eq!(comp_hit, COMPLETION_COUNT);
        assert_eq!(in_hit, INPUT_COUNT);
        assert_eq!(pf_hit, PANE_FACT_COUNT);
        assert_eq!(pop_hit, POPUP_FACT_COUNT);
        assert_eq!(enum_hit, enum_total);
        assert!(self.clip_selection_count > 0);
        let _ = writeln!(
            self.log,
            "COUNTS requests={req_hit}/{REQUEST_KIND_COUNT} completions={comp_hit}/{COMPLETION_COUNT} inputs={in_hit}/{INPUT_COUNT} pane_facts={pf_hit}/{PANE_FACT_COUNT} popup_facts={pop_hit}/{POPUP_FACT_COUNT} enums={enum_hit}/{enum_total}"
        );
    }

    fn record_copy_mode_enums(
        &mut self,
        action: &CopyAction,
        settings: &multiplexer_modes::copy::Settings,
    ) {
        self.enums.copy_source[copy_source_code(settings.source) as usize] += 1;
        let mk = match settings.mode_keys {
            ModeKeys::Emacs => 1,
            ModeKeys::Vi => 2,
        };
        self.enums.mode_keys[mk] += 1;
        let sm = match settings.selection_mode {
            SelectionMode::Char => 1,
            SelectionMode::Word => 2,
            SelectionMode::Line => 3,
        };
        self.enums.sel_mode[sm] += 1;
        let ln = match settings.line_numbers {
            LineNumbers::Off => 0,
            LineNumbers::FromOption => 1,
            LineNumbers::ForcedDefault => 2,
        };
        self.enums.line_numbers[ln] += 1;
        let lnm = match settings.line_numbers_option {
            LineNumberMode::Off => 0,
            LineNumberMode::Default => 1,
            LineNumberMode::Absolute => 2,
            LineNumberMode::Relative => 3,
            LineNumberMode::Hybrid => 4,
        };
        self.enums.line_num_mode[lnm] += 1;
        if let Some(search) = &settings.search {
            let sd = match search.direction {
                SearchDirection::Up => 1,
                SearchDirection::Down => 2,
            };
            self.enums.search_dir[sd] += 1;
            let sk = match search.kind {
                SearchKind::Literal => 1,
                SearchKind::Regex => 2,
            };
            self.enums.search_kind[sk] += 1;
        }
        if let Some(jump) = &settings.jump {
            let jk = match jump.kind {
                JumpKind::Forward => 1,
                JumpKind::Backward => 2,
                JumpKind::ToForward => 3,
                JumpKind::ToBackward => 4,
            };
            self.enums.jump_kind[jk] += 1;
        }
        match action {
            CopyAction::NextPrompt { target } | CopyAction::PreviousPrompt { target } => {
                let t = match target {
                    PromptTarget::Prompt => 1,
                    PromptTarget::Output => 2,
                };
                self.enums.copy_prompt_target[t] += 1;
            }
            CopyAction::SearchForward { text: Some(st) }
            | CopyAction::SearchBackward { text: Some(st) }
            | CopyAction::SearchForwardText { text: Some(st) }
            | CopyAction::SearchBackwardText { text: Some(st) } => {
                let fe = match st.expansion {
                    FormatExpansion::Literal => 1,
                    FormatExpansion::Expand => 2,
                };
                self.enums.copy_format[fe] += 1;
            }
            CopyAction::SearchForwardIncremental(inc)
            | CopyAction::SearchBackwardIncremental(inc) => {
                let p = match inc.prefix {
                    IncrementalPrefix::Current => 1,
                    IncrementalPrefix::Forward => 2,
                    IncrementalPrefix::Backward => 3,
                    IncrementalPrefix::Other(_) => 4,
                };
                self.enums.copy_incr[p] += 1;
            }
            CopyAction::SelectionMode { mode: Some(m) } => {
                let sm = match m {
                    SelectionMode::Char => 1,
                    SelectionMode::Word => 2,
                    SelectionMode::Line => 3,
                };
                self.enums.sel_mode[sm] += 1;
            }
            _ => {}
        }
    }

    fn run(mut self) -> String {
        self.run_startup();
        self.run_layout_and_clients();
        self.run_pane_io();
        self.run_views_and_streaming();
        self.run_input_and_overlays();
        self.run_modes();
        self.run_choosers();
        self.run_teardown();
        self.log
    }
}

fn draw_totals(draw: &StatusDrawBuffer) -> (Vec<u8>, Vec<u8>) {
    let mut text = Vec::new();
    let mut links = Vec::new();
    for span in draw.span_views() {
        text.extend_from_slice(span.text);
        if let Some(link) = span.link {
            links.extend_from_slice(link);
        }
    }
    (text, links)
}

fn write_escaped(out: &mut String, bytes: &[u8]) {
    for &b in bytes {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(char::from(b)),
            other => {
                let _ = write!(out, "\\x{other:02x}");
            }
        }
    }
}

const fn start_mode_code(mode: PaneStartMode) -> u32 {
    match mode {
        PaneStartMode::LoginShell => 1,
        PaneStartMode::ShellCommand => 2,
        PaneStartMode::Direct => 3,
    }
}

const fn exit_reason_code(reason: ClientExitReason) -> u32 {
    match reason {
        ClientExitReason::None => 0,
        ClientExitReason::Detached => 1,
        ClientExitReason::DetachedHup => 2,
        ClientExitReason::LostTty => 3,
        ClientExitReason::Terminated => 4,
        ClientExitReason::LostServer => 5,
        ClientExitReason::Exited => 6,
        ClientExitReason::ServerExited => 7,
        ClientExitReason::MessageProvided => 8,
    }
}

const fn copy_source_code(source: CopySource) -> u32 {
    match source {
        CopySource::SamePane => 1,
        CopySource::OtherPane => 2,
        CopySource::View => 3,
    }
}

fn copy_command_code(action: &CopyAction) -> u32 {
    match action.command_id() {
        Some(CopyCommandId::CursorDown) => 24,
        Some(CopyCommandId::JumpBackward) => 37,
        Some(CopyCommandId::JumpForward) => 38,
        Some(CopyCommandId::JumpToBackward) => 40,
        Some(CopyCommandId::JumpToForward) => 41,
        Some(CopyCommandId::LineNumbersOff) => 43,
        Some(CopyCommandId::LineNumbersOn) => 44,
        Some(CopyCommandId::NextPrompt) => 49,
        Some(CopyCommandId::SearchBackwardText) => 87,
        Some(CopyCommandId::SearchForward) => 88,
        Some(CopyCommandId::SearchForwardIncremental) => 89,
        Some(CopyCommandId::SelectionMode) => 94,
        other => panic!("unexpected copy action in host twin: {other:?}"),
    }
}

const fn mouse_button_code(button: MouseButton) -> usize {
    match button {
        MouseButton::Button1 => 1,
        MouseButton::Button2 => 2,
        MouseButton::Button3 => 3,
        MouseButton::Button6 => 6,
        MouseButton::Button7 => 7,
        MouseButton::Button8 => 8,
        MouseButton::Button9 => 9,
        MouseButton::Button10 => 10,
        MouseButton::Button11 => 11,
    }
}

const fn mouse_screen_code(screen: MouseFactScreen) -> usize {
    match screen {
        MouseFactScreen::Main => 1,
        MouseFactScreen::Mode => 2,
    }
}

const fn capture_escape_code(escape: CaptureEscape) -> usize {
    match escape {
        CaptureEscape::Raw => 1,
        CaptureEscape::Octal => 2,
    }
}

const fn capture_bound_code(bound: CaptureLineBound) -> usize {
    match bound {
        CaptureLineBound::VisibleTop => 1,
        CaptureLineBound::VisibleBottom => 2,
        CaptureLineBound::HistoryTop => 3,
        CaptureLineBound::Line(_) => 4,
    }
}

const fn pane_mode_code(kind: PaneModeKind) -> u32 {
    match kind {
        PaneModeKind::Copy => 1,
        PaneModeKind::Tree => 2,
        PaneModeKind::Buffer => 3,
        PaneModeKind::Client => 4,
        PaneModeKind::Customize => 5,
        PaneModeKind::Switch => 6,
        PaneModeKind::DisplayPanes => 7,
        PaneModeKind::Clock => 8,
        PaneModeKind::View => 9,
    }
}

const fn pane_fact_kind(fact: &PaneFact<'_>) -> usize {
    match fact {
        PaneFact::Title(_) => 1,
        PaneFact::WorkingDirectory(_) => 2,
        PaneFact::CurrentCommand(_) => 3,
        PaneFact::CurrentPid(_) => 4,
        PaneFact::AlternateScreen(_) => 5,
        PaneFact::KeyModes(_) => 6,
        PaneFact::MouseModes(_) => 7,
        PaneFact::Cursor(_) => 8,
        PaneFact::History(_) => 9,
        PaneFact::TerminalModes(_) => 10,
        PaneFact::Path(_) => 11,
        PaneFact::ProgressBar(_) => 12,
        PaneFact::Tty(_) => 13,
        PaneFact::CursorCharacter(_) => 14,
        PaneFact::Colours(_) => 15,
        PaneFact::ScrollRegion(_) => 16,
        PaneFact::Output(_) => 17,
        PaneFact::SearchString(_) => 18,
        PaneFact::Tabs(_) => 19,
    }
}

const fn popup_fact_kind(fact: &PopupFact) -> usize {
    match fact {
        PopupFact::KeyModes(_) => 1,
        PopupFact::MouseModes(_) => 2,
    }
}

const fn completion_index(outcome: &CompletionOutcome<'_>) -> usize {
    match outcome {
        CompletionOutcome::Started { .. } => 0,
        CompletionOutcome::JobFinished { .. } => 1,
        CompletionOutcome::FileRead { .. } => 2,
        CompletionOutcome::FileWritten => 3,
        CompletionOutcome::GlobMatched { .. } => 4,
        CompletionOutcome::CopyModeDone { .. } => 5,
        CompletionOutcome::PaneCaptured { .. } => 6,
        CompletionOutcome::PaneHistoryCleared => 7,
        CompletionOutcome::PaneHistoryTrimmed => 8,
        CompletionOutcome::PipeOpened { .. } => 9,
        CompletionOutcome::PaneInputFinished => 10,
        CompletionOutcome::PaneFacts { .. } => 11,
        CompletionOutcome::PopupOpened => 12,
        CompletionOutcome::TempFileCreated { .. } => 13,
        CompletionOutcome::AccountResolved { .. } => 14,
        CompletionOutcome::AccountNamesResolved { .. } => 15,
        CompletionOutcome::TerminalsReport { .. } => 16,
        CompletionOutcome::JobsReport { .. } => 17,
        CompletionOutcome::ExecutableChecked { .. } => 18,
        CompletionOutcome::Failed { .. } => 19,
    }
}

const fn request_kind_code(kind: &RequestKind) -> usize {
    match kind {
        RequestKind::StartPane { .. } => 1,
        RequestKind::ResizePane { .. } => 2,
        RequestKind::WritePane { .. } => 3,
        RequestKind::ResetPane { .. } => 4,
        RequestKind::ClosePane { .. } => 5,
        RequestKind::RunJob { .. } => 6,
        RequestKind::ReadFile { .. } => 7,
        RequestKind::WriteFile { .. } => 8,
        RequestKind::GlobPaths { .. } => 9,
        RequestKind::PaneViewLine { .. } => 10,
        RequestKind::ClientBytes { .. } => 11,
        RequestKind::DetachClient { .. } => 12,
        RequestKind::SuspendClient { .. } => 13,
        RequestKind::LockClient { .. } => 14,
        RequestKind::EndClient { .. } => 15,
        RequestKind::SetClipboard { .. } => 16,
        RequestKind::CopyModeAction { .. } => 17,
        RequestKind::StopServer => 18,
        RequestKind::ExecClient { .. } => 19,
        RequestKind::RedrawClient { .. } => 20,
        RequestKind::QueryClipboard { .. } => 21,
        RequestKind::ReportPaneColours { .. } => 22,
        RequestKind::ClientMessage { .. } => 23,
        RequestKind::PromptOpened { .. } => 24,
        RequestKind::QueryTerminalColours { .. } => 25,
        RequestKind::CapturePane { .. } => 26,
        RequestKind::ClearPaneHistory { .. } => 27,
        RequestKind::OpenPanePipe { .. } => 28,
        RequestKind::ClosePanePipe { .. } => 29,
        RequestKind::TrimPaneHistory { .. } => 30,
        RequestKind::FeedPaneInput { .. } => 31,
        RequestKind::QueryPaneFacts { .. } => 32,
        RequestKind::OpenPopup { .. } => 33,
        RequestKind::ResizePopup { .. } => 34,
        RequestKind::WritePopup { .. } => 35,
        RequestKind::ClosePopup { .. } => 36,
        RequestKind::CreateTempFile { .. } => 37,
        RequestKind::RemoveFile { .. } => 38,
        RequestKind::LookupAccount { .. } => 39,
        RequestKind::QueryTerminals { .. } => 40,
        RequestKind::QueryJobs => 41,
        RequestKind::CheckExecutable { .. } => 42,
        RequestKind::CancelJob { .. } => 43,
        RequestKind::CancelPaneInput { .. } => 44,
        RequestKind::LookupAccountNames { .. } => 45,
    }
}

#[test]
fn rust_host_twin_matches_c_host_expected() {
    let actual = RustHost::new().run();
    assert_eq!(actual, EXPECTED_OUTPUT);
}
