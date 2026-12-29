#![expect(
    unsafe_code,
    reason = "exercises the exported C ABI reader and mode-view functions directly"
)]

use std::ptr;

use multiplexer_engine::{
    AlternateScreen, ClientKind, ClientPeer, ClientTheme, ClientViewBuffer, Colour,
    CompletionOutcome, CursorShape, Engine, EngineStartup, HostInfo, Input, Output, PaneColours,
    PaneCursor, PaneFact, PaneHistory, PaneMouseModes, PaneOutput, PaneProgressBar,
    PaneScrollRegion, PaneTerminalModes, ProgressBarState, PromptViewBuffer, RequestKind,
    StatusDrawBuffer, StyleScratch, SwitchViewBuffer, TerminalFeatures, TreeViewBuffer,
};
use multiplexer_ffi::{
    MuxBytes, MuxClientConnect, MuxClientDetails, MuxClientView, MuxControlPaneOutput, MuxEngine,
    MuxHostInfo, MuxLimits, MuxPaneClockSettings, MuxPaneColours, MuxPaneCopySettings,
    MuxPaneCursor, MuxPaneFact, MuxPaneFacts, MuxPaneHistory, MuxPaneKeyModes, MuxPaneMode,
    MuxPaneOutput, MuxPaneProgressBar, MuxPaneScrollRegion, MuxPromptView, MuxRequest,
    MuxSessionInfo, MuxStartup, MuxSwitchView, MuxSwitchViewRow, MuxTreePreviewSlot, MuxTreeView,
    MuxTreeViewRow, MuxViewDisplayPaneEntry, MuxViewDisplayPanes, MuxViewSpan, MuxViewStatusLine,
    mux_build_client_prompt_view, mux_build_client_view, mux_build_pane_prompt_view,
    mux_build_pane_switch_view, mux_build_pane_tree_view, mux_complete_executable_checked,
    mux_complete_started, mux_engine_create_with_startup, mux_engine_free, mux_next_reply,
    mux_next_request, mux_parse_key, mux_prompt_view_label, mux_prompt_view_rendered,
    mux_prompt_view_span_links, mux_prompt_view_span_text, mux_prompt_view_spans,
    mux_prompt_view_text, mux_read_client_details, mux_read_client_key_table,
    mux_read_client_message, mux_read_client_name, mux_read_client_tty,
    mux_read_control_pane_output, mux_read_pane_clock_settings, mux_read_pane_copy_bytes,
    mux_read_pane_copy_settings, mux_read_pane_fact_bytes, mux_read_pane_facts, mux_read_pane_mode,
    mux_read_pane_tabs, mux_read_session_group, mux_read_session_info, mux_read_session_name,
    mux_read_window_name, mux_submit_client_connect, mux_submit_client_disconnect,
    mux_submit_client_focus, mux_submit_client_theme, mux_submit_command, mux_submit_key,
    mux_submit_pane_fact, mux_switch_view_filter, mux_switch_view_row_links,
    mux_switch_view_row_spans, mux_switch_view_row_text, mux_switch_view_rows,
    mux_tree_view_filter, mux_tree_view_help_line_links, mux_tree_view_help_line_spans,
    mux_tree_view_help_line_text, mux_tree_view_help_lines, mux_tree_view_preview_line_links,
    mux_tree_view_preview_line_spans, mux_tree_view_preview_line_text, mux_tree_view_preview_lines,
    mux_tree_view_preview_slot_label_links, mux_tree_view_preview_slot_label_spans,
    mux_tree_view_preview_slot_label_text, mux_tree_view_preview_slots,
    mux_tree_view_preview_title, mux_tree_view_row_links, mux_tree_view_row_spans,
    mux_tree_view_row_text, mux_tree_view_rows, mux_tree_view_search,
    mux_view_display_panes_entries, mux_view_display_panes_entry_format_links,
    mux_view_display_panes_entry_format_spans, mux_view_display_panes_entry_format_text,
    mux_view_display_panes_info,
};
use multiplexer_state::{
    ClientId, Limits, PaneId, SessionId, WindowId,
    keys::{
        BracketedPasteMode, CursorKeyMode, ExtendedKeysFormat, ExtendedKeysMode, KeypadMode,
        PaneKeyModes,
    },
};

const MUX_OK: i32 = 0;
const MUX_ABSENT: i32 = 1;
const MUX_BAD_ARGUMENT: i32 = -1;
const MUX_TOO_SMALL: i32 = -4;

const MUX_CLIENT_TERMINAL: u32 = 1;
const MUX_CLIENT_CONTROL: u32 = 2;
const MUX_CLIENT_PEER_SERVER_OWNER: u32 = 1;
const MUX_CLIENT_THEME_DARK: u32 = 2;
const MUX_CONTROL_PANE_SHOULD_WRITE: u32 = 1 << 0;
const MUX_CONTROL_PANE_IN_SESSION: u32 = 1 << 1;
const MUX_CONTROL_PANE_CLIENT_SUPPRESSED: u32 = 1 << 2;
const MUX_CONTROL_PANE_OFF: u32 = 1 << 3;
const MUX_CONTROL_PANE_PAUSED: u32 = 1 << 4;
const MUX_CONTROL_PANE_HAS_PAUSE_AFTER: u32 = 1 << 5;
const MUX_TERM_FEATURE_UTF8: u32 = 1 << 0;
const MUX_TERM_FEATURE_HYPERLINKS: u32 = 1 << 5;
const MUX_REQUEST_START_PANE: u32 = 1;
const MUX_REQUEST_COPY_MODE_ACTION: u32 = 17;
const MUX_REQUEST_CHECK_EXECUTABLE: u32 = 42;
const MUX_EXECUTABLE_YES: u32 = 1;

const MUX_PANE_FACT_TITLE: u32 = 1;
const MUX_PANE_FACT_WORKING_DIRECTORY: u32 = 2;
const MUX_PANE_FACT_CURRENT_COMMAND: u32 = 3;
const MUX_PANE_FACT_CURRENT_PID: u32 = 4;
const MUX_PANE_FACT_ALTERNATE_SCREEN: u32 = 5;
const MUX_PANE_FACT_KEY_MODES: u32 = 6;
const MUX_PANE_FACT_MOUSE_MODES: u32 = 7;
const MUX_PANE_FACT_CURSOR: u32 = 8;
const MUX_PANE_FACT_HISTORY: u32 = 9;
const MUX_PANE_FACT_TERMINAL_MODES: u32 = 10;
const MUX_PANE_FACT_PATH: u32 = 11;
const MUX_PANE_FACT_PROGRESS_BAR: u32 = 12;
const MUX_PANE_FACT_TTY: u32 = 13;
const MUX_PANE_FACT_CURSOR_CHARACTER: u32 = 14;
const MUX_PANE_FACT_COLOURS: u32 = 15;
const MUX_PANE_FACT_SCROLL_REGION: u32 = 16;
const MUX_PANE_FACT_OUTPUT: u32 = 17;
const MUX_PANE_FACT_SEARCH_STRING: u32 = 18;
const MUX_PANE_FACT_TABS: u32 = 19;

const MUX_PANE_BYTES_TITLE: u32 = 1;
const MUX_PANE_BYTES_WORKING_DIRECTORY: u32 = 2;
const MUX_PANE_BYTES_CURRENT_COMMAND: u32 = 3;
const MUX_PANE_BYTES_CURSOR_CHARACTER: u32 = 4;
const MUX_PANE_BYTES_SEARCH_STRING: u32 = 5;
const MUX_PANE_BYTES_PATH: u32 = 6;
const MUX_PANE_BYTES_TTY: u32 = 7;
const MUX_PANE_BYTES_START_PATH: u32 = 8;
const MUX_PANE_BYTES_SHELL: u32 = 9;

const MUX_PANE_COPY_BYTES_SEARCH_TEXT: u32 = 1;
const MUX_PANE_COPY_BYTES_JUMP_CHAR: u32 = 2;
const MUX_PANE_COPY_BYTES_WORD_SEPARATORS: u32 = 3;
const MUX_PANE_COPY_BYTES_POSITION_FORMAT: u32 = 4;

const MUX_DISPLAY_PANE_ACTIVE: u32 = 1 << 0;
const MUX_DISPLAY_PANE_FLOATING: u32 = 1 << 1;
const MUX_DISPLAY_PANE_HAS_KEY: u32 = 1 << 2;
const MUX_DISPLAY_PANE_HAS_FORMAT: u32 = 1 << 3;

const MUX_TREE_ROW_SELECTED: u32 = 1 << 0;
const MUX_TREE_ROW_TAGGED: u32 = 1 << 1;
const MUX_TREE_ROW_EXPANDED: u32 = 1 << 2;
const MUX_TREE_ROW_HAS_CHILDREN: u32 = 1 << 3;

fn zero_reply() -> multiplexer_ffi::MuxReply {
    multiplexer_ffi::MuxReply {
        command_id: 0,
        has_command_id: 0,
        kind: 0,
        line_count: 0,
        client_id: 0,
        exit_status: 0,
    }
}

fn zero_pane_fact() -> MuxPaneFact {
    MuxPaneFact {
        kind: 0,
        value: 0,
        bytes: MuxBytes {
            data: ptr::null(),
            len: 0,
        },
        tabs: ptr::null(),
        tabs_count: 0,
        key_modes: MuxPaneKeyModes::default(),
        cursor: MuxPaneCursor::default(),
        history: MuxPaneHistory::default(),
        progress_bar: MuxPaneProgressBar::default(),
        colours: MuxPaneColours::default(),
        scroll_region: MuxPaneScrollRegion::default(),
        output: MuxPaneOutput::default(),
    }
}

fn mux_bytes(bytes: &[u8]) -> MuxBytes {
    MuxBytes {
        data: bytes.as_ptr(),
        len: bytes.len(),
    }
}

struct DualRig {
    rust: Engine,
    rust_out: Output,
    rust_pid: u32,
    c: *mut MuxEngine,
    c_pid: u32,
    now_ms: u64,
}

impl Drop for DualRig {
    fn drop(&mut self) {
        // SAFETY: `self.c` is a live handle owned by `DualRig`.
        unsafe { mux_engine_free(self.c) };
    }
}

impl DualRig {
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
            global_environment: Vec::new(),
        };
        let mut rust = Engine::try_new_with_startup(limits, &startup).unwrap();
        rust.set_host_info(HostInfo {
            host: b"box".to_vec(),
            socket_path: b"/tmp/s".to_vec(),
            pid: Some(123),
            start_time_sec: Some(1_700_000_000),
            uid: Some(1000),
            user: b"tester".to_vec(),
        });

        let c_limits = MuxLimits {
            sessions: limits.sessions,
            windows: limits.windows,
            links: limits.links,
            panes: limits.panes,
            panes_per_window: limits.panes_per_window,
            queue_depth: limits.queue_depth,
        };
        let c_startup = MuxStartup {
            shell: mux_bytes(b"/bin/sh"),
            editor: mux_bytes(b"vi"),
            time_zone: mux_bytes(b"UTC0"),
            global_environment: ptr::null(),
            global_environment_count: 0,
            has_shell: 1,
            has_editor: 1,
            has_time_zone: 1,
            pad: 0,
        };
        let c_host = MuxHostInfo {
            host: mux_bytes(b"box"),
            socket_path: mux_bytes(b"/tmp/s"),
            user: mux_bytes(b"tester"),
            start_time_sec: 1_700_000_000,
            pid: 123,
            has_pid: 1,
            uid: 1000,
            has_uid: 1,
            has_start_time: 1,
            pad: 0,
        };
        let mut c = ptr::null_mut();
        // SAFETY: all input structs are initialized and `c` is a valid out pointer.
        let rc = unsafe {
            mux_engine_create_with_startup(
                &raw const c_limits,
                &raw const c_startup,
                &raw const c_host,
                &raw mut c,
            )
        };
        assert_eq!(rc, MUX_OK);
        assert!(!c.is_null());

        Self {
            rust,
            rust_out: Output::new(),
            rust_pid: 1000,
            c,
            c_pid: 1000,
            now_ms: 1_700_000_000_000,
        }
    }

    fn drain(&mut self) {
        for _ in 0..64 {
            let mut rust_progressed = false;
            let reqs: Vec<_> = self.rust_out.requests().to_vec();
            self.rust_out.clear();
            for req in reqs {
                match req.kind {
                    RequestKind::StartPane { .. } => {
                        let pid = self.rust_pid;
                        self.rust_pid += 1;
                        self.rust.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::Started { pid },
                            },
                            &mut self.rust_out,
                        );
                        rust_progressed = true;
                    }
                    RequestKind::CopyModeAction { .. } => {
                        self.rust.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::CopyModeDone {
                                    exited: false,
                                    copied: None,
                                    pipe_command: None,
                                },
                            },
                            &mut self.rust_out,
                        );
                        rust_progressed = true;
                    }
                    RequestKind::CheckExecutable { .. } => {
                        self.rust.submit(
                            self.now_ms,
                            Input::Completion {
                                request: req.id,
                                outcome: CompletionOutcome::ExecutableChecked {
                                    executable: multiplexer_engine::ExecutableCheck::Executable,
                                },
                            },
                            &mut self.rust_out,
                        );
                        rust_progressed = true;
                    }
                    _ => {}
                }
            }
            if !rust_progressed {
                break;
            }
        }
        let mut req = MuxRequest::default();
        let mut buf = [0u8; 4096];
        let mut len = 0usize;
        for _ in 0..64 {
            // SAFETY: `self.c` is live and buffers are valid disjoint slices.
            let rc = unsafe {
                mux_next_request(
                    self.c,
                    &raw mut req,
                    buf.as_mut_ptr(),
                    buf.len(),
                    &raw mut len,
                )
            };
            if rc == MUX_ABSENT {
                break;
            }
            assert_eq!(rc, MUX_OK);
            if req.kind == MUX_REQUEST_START_PANE {
                let pid = self.c_pid;
                self.c_pid += 1;
                // SAFETY: `self.c` is live.
                assert_eq!(
                    unsafe { mux_complete_started(self.c, self.now_ms, req.id, pid) },
                    MUX_OK
                );
            } else if req.kind == MUX_REQUEST_COPY_MODE_ACTION {
                let done = multiplexer_ffi::MuxCopyDone {
                    exited: 0,
                    has_copied: 0,
                    has_pipe_command: 0,
                    pad: 0,
                    copied: MuxBytes {
                        data: ptr::null(),
                        len: 0,
                    },
                    pipe_command: MuxBytes {
                        data: ptr::null(),
                        len: 0,
                    },
                };
                // SAFETY: `self.c` is live.
                assert_eq!(
                    unsafe {
                        multiplexer_ffi::mux_complete_copy_mode(
                            self.c,
                            self.now_ms,
                            req.id,
                            &raw const done,
                        )
                    },
                    MUX_OK
                );
            } else if req.kind == MUX_REQUEST_CHECK_EXECUTABLE {
                // SAFETY: `self.c` is live.
                assert_eq!(
                    unsafe {
                        mux_complete_executable_checked(
                            self.c,
                            self.now_ms,
                            req.id,
                            MUX_EXECUTABLE_YES,
                        )
                    },
                    MUX_OK
                );
            }
        }
        let mut reply = zero_reply();
        for _ in 0..64 {
            // SAFETY: `self.c` is live and buffers are valid disjoint slices.
            let rc = unsafe {
                mux_next_reply(
                    self.c,
                    &raw mut reply,
                    buf.as_mut_ptr(),
                    buf.len(),
                    &raw mut len,
                )
            };
            if rc == MUX_ABSENT {
                break;
            }
            assert_eq!(rc, MUX_OK);
        }
    }

    fn cmd(&mut self, client: Option<u32>, argv: &[&[u8]]) {
        self.now_ms += 10;
        self.rust.submit(
            self.now_ms,
            Input::Command {
                client: client.map(ClientId::new),
                caller: multiplexer_engine::Caller::empty(),
                arguments: argv,
            },
            &mut self.rust_out,
        );
        let c_args: Vec<MuxBytes> = argv.iter().map(|s| mux_bytes(s)).collect();
        let caller = multiplexer_ffi::MuxCaller {
            directory: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
            home: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
            environment: ptr::null(),
            environment_count: 0,
            client_id: client.unwrap_or(0),
            has_client: u32::from(client.is_some()),
            has_directory: 0,
            has_home: 0,
        };
        let caller_ptr = if client.is_some() {
            &raw const caller
        } else {
            ptr::null()
        };
        // SAFETY: `self.c` is live and `c_args` lives through the call.
        assert_eq!(
            unsafe {
                mux_submit_command(
                    self.c,
                    self.now_ms,
                    caller_ptr,
                    c_args.as_ptr(),
                    c_args.len(),
                )
            },
            MUX_OK
        );
        self.drain();
    }

    fn connect(&mut self, name: &[u8], tty: &[u8], session: u32, w: u32, h: u32) {
        self.now_ms += 10;
        let feats = TerminalFeatures::UTF8.union(TerminalFeatures::HYPERLINKS);
        self.rust.submit(
            self.now_ms,
            Input::ClientConnected {
                name,
                tty,
                kind: ClientKind::Terminal,
                session: Some(SessionId::new(session)),
                width: w,
                height: h,
                features: feats,
                peer: ClientPeer::ServerOwner,
            },
            &mut self.rust_out,
        );
        let spec = MuxClientConnect {
            name: mux_bytes(name),
            tty: mux_bytes(tty),
            peer_user: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
            kind: MUX_CLIENT_TERMINAL,
            has_session: 1,
            session_id: session,
            width: w,
            height: h,
            features: MUX_TERM_FEATURE_UTF8 | MUX_TERM_FEATURE_HYPERLINKS,
            peer_kind: MUX_CLIENT_PEER_SERVER_OWNER,
            peer_uid: 0,
            has_peer_gid: 0,
            peer_gid: 0,
            has_peer_user: 0,
            pad: 0,
        };
        // SAFETY: `self.c` is live and `spec` is initialized.
        assert_eq!(
            unsafe { mux_submit_client_connect(self.c, self.now_ms, &raw const spec) },
            MUX_OK
        );
        self.drain();
    }

    fn connect_control(&mut self, name: &[u8], tty: &[u8], session: u32, w: u32, h: u32) {
        self.now_ms += 10;
        let feats = TerminalFeatures::UTF8;
        self.rust.submit(
            self.now_ms,
            Input::ClientConnected {
                name,
                tty,
                kind: ClientKind::Control,
                session: Some(SessionId::new(session)),
                width: w,
                height: h,
                features: feats,
                peer: ClientPeer::ServerOwner,
            },
            &mut self.rust_out,
        );
        let spec = MuxClientConnect {
            name: mux_bytes(name),
            tty: mux_bytes(tty),
            peer_user: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
            kind: MUX_CLIENT_CONTROL,
            has_session: 1,
            session_id: session,
            width: w,
            height: h,
            features: MUX_TERM_FEATURE_UTF8,
            peer_kind: MUX_CLIENT_PEER_SERVER_OWNER,
            peer_uid: 0,
            has_peer_gid: 0,
            peer_gid: 0,
            has_peer_user: 0,
            pad: 0,
        };
        // SAFETY: `self.c` is live and `spec` is initialized.
        assert_eq!(
            unsafe { mux_submit_client_connect(self.c, self.now_ms, &raw const spec) },
            MUX_OK
        );
        self.drain();
    }

    fn key(&mut self, client: u32, name: &[u8]) {
        self.now_ms += 10;
        let mut raw = 0u64;
        // SAFETY: `name` is valid for `name.len()` bytes and `raw` is writable.
        assert_eq!(
            unsafe { mux_parse_key(name.as_ptr(), name.len(), &raw mut raw) },
            MUX_OK
        );
        self.rust.submit(
            self.now_ms,
            Input::KeyInput {
                client: ClientId::new(client),
                key: multiplexer_engine::KeyCode::from_raw(raw),
            },
            &mut self.rust_out,
        );
        // SAFETY: `self.c` is live.
        assert_eq!(
            unsafe { mux_submit_key(self.c, self.now_ms, client, raw) },
            MUX_OK
        );
        self.drain();
    }

    fn type_ascii(&mut self, client: u32, bytes: &[u8]) {
        for &b in bytes {
            self.now_ms += 10;
            self.rust.submit(
                self.now_ms,
                Input::KeyInput {
                    client: ClientId::new(client),
                    key: multiplexer_engine::KeyCode::from_raw(u64::from(b)),
                },
                &mut self.rust_out,
            );
            // SAFETY: `self.c` is live.
            assert_eq!(
                unsafe { mux_submit_key(self.c, self.now_ms, client, u64::from(b)) },
                MUX_OK
            );
            self.drain();
        }
    }

    fn setup_basic(&mut self) {
        self.cmd(
            None,
            &[b"new-session", b"-d", b"-s", b"work", b"-n", b"main"],
        );
        self.cmd(
            None,
            &[b"new-session", b"-d", b"-s", b"grouped", b"-t", b"work"],
        );
        self.connect(b"term0", b"/dev/pts/0", 0, 100, 45);
        self.now_ms += 10;
        self.rust.submit(
            self.now_ms,
            Input::ClientFocus {
                client: ClientId::new(0),
                focused: true,
            },
            &mut self.rust_out,
        );
        // SAFETY: `self.c` is live.
        assert_eq!(
            unsafe { mux_submit_client_focus(self.c, self.now_ms, 0, 1) },
            MUX_OK
        );
        self.now_ms += 10;
        self.rust.submit(
            self.now_ms,
            Input::ClientThemeChanged {
                client: ClientId::new(0),
                theme: ClientTheme::Dark,
            },
            &mut self.rust_out,
        );
        // SAFETY: `self.c` is live.
        assert_eq!(
            unsafe { mux_submit_client_theme(self.c, self.now_ms, 0, MUX_CLIENT_THEME_DARK) },
            MUX_OK
        );
        self.drain();
    }

    fn push_all_pane_facts(&mut self, pane: u32) {
        let pid = PaneId::new(pane);
        let facts: &[(PaneFact<'_>, MuxPaneFact)] = &[
            (
                PaneFact::Title(b"editor"),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_TITLE,
                    bytes: mux_bytes(b"editor"),
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::WorkingDirectory(b"/tmp/work"),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_WORKING_DIRECTORY,
                    bytes: mux_bytes(b"/tmp/work"),
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::CurrentCommand(b"vim"),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_CURRENT_COMMAND,
                    bytes: mux_bytes(b"vim"),
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::CurrentPid(4242),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_CURRENT_PID,
                    value: 4242,
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::AlternateScreen(AlternateScreen::Alternate),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_ALTERNATE_SCREEN,
                    value: 1,
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::KeyModes(PaneKeyModes {
                    cursor_keys: CursorKeyMode::Application,
                    keypad: KeypadMode::Application,
                    bracketed_paste: BracketedPasteMode::Enabled,
                    extended_keys: ExtendedKeysMode::Mode2,
                    extended_keys_format: ExtendedKeysFormat::Xterm,
                    backspace: multiplexer_engine::KeyCode::from_raw(0x7f),
                }),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_KEY_MODES,
                    key_modes: MuxPaneKeyModes {
                        cursor_keys: 1,
                        keypad: 1,
                        bracketed_paste: 1,
                        extended_keys: 2,
                        extended_keys_format: 2,
                        pad: 0,
                        backspace: 0x7f,
                    },
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::MouseModes(PaneMouseModes::STANDARD.union(PaneMouseModes::SGR)),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_MOUSE_MODES,
                    value: 0x0020 | 0x0200,
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::Cursor(PaneCursor {
                    x: 4,
                    y: 5,
                    visible: true,
                    saved_x: 1,
                    saved_y: 2,
                    blinking: true,
                    blinking_set: true,
                    very_visible: false,
                    shape: CursorShape::Bar,
                    colour: Some(Colour::from_raw(2)),
                }),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_CURSOR,
                    cursor: MuxPaneCursor {
                        x: 4,
                        y: 5,
                        visible: 1,
                        saved_x: 1,
                        saved_y: 2,
                        blinking: 1,
                        blinking_set: 1,
                        very_visible: 0,
                        shape: 3,
                        has_colour: 1,
                        colour: 2,
                        pad: 0,
                    },
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::History(PaneHistory {
                    size: 50,
                    bytes: 2048,
                    copy_offset: 3,
                    copy_size: 40,
                    in_copy: false,
                    added: 12,
                    collected: 1,
                    generation: 7,
                }),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_HISTORY,
                    history: MuxPaneHistory {
                        size: 50,
                        bytes: 2048,
                        copy_offset: 3,
                        copy_size: 40,
                        in_copy: 0,
                        added: 12,
                        collected: 1,
                        generation: 7,
                        pad: 0,
                    },
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::TerminalModes(PaneTerminalModes {
                    focus_events: true,
                    theme_updates: true,
                    insert: true,
                    origin: false,
                    wrap: true,
                    synchronized_output: true,
                }),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_TERMINAL_MODES,
                    value: (1 << 0) | (1 << 1) | (1 << 2) | (1 << 4) | (1 << 5),
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::Path(b"file://box/tmp"),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_PATH,
                    bytes: mux_bytes(b"file://box/tmp"),
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::ProgressBar(PaneProgressBar {
                    state: ProgressBarState::Normal,
                    progress: 75,
                }),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_PROGRESS_BAR,
                    progress_bar: MuxPaneProgressBar {
                        state: 1,
                        progress: 75,
                    },
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::Tty(b"/dev/pts/9"),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_TTY,
                    bytes: mux_bytes(b"/dev/pts/9"),
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::CursorCharacter(Some(b"Z")),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_CURSOR_CHARACTER,
                    value: 1,
                    bytes: mux_bytes(b"Z"),
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::Colours(PaneColours {
                    fg: Colour::from_raw(3),
                    bg: Colour::from_raw(4),
                }),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_COLOURS,
                    colours: MuxPaneColours { fg: 3, bg: 4 },
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::ScrollRegion(PaneScrollRegion {
                    upper: 2,
                    lower: 18,
                }),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_SCROLL_REGION,
                    scroll_region: MuxPaneScrollRegion {
                        upper: 2,
                        lower: 18,
                    },
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::Output(PaneOutput {
                    generation: 99,
                    unseen_changes: true,
                }),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_OUTPUT,
                    output: MuxPaneOutput {
                        generation: 99,
                        unseen_changes: 1,
                        pad: 0,
                    },
                    ..zero_pane_fact()
                },
            ),
            (
                PaneFact::SearchString(b"needle"),
                MuxPaneFact {
                    kind: MUX_PANE_FACT_SEARCH_STRING,
                    bytes: mux_bytes(b"needle"),
                    ..zero_pane_fact()
                },
            ),
        ];
        for (rf, cf) in facts {
            self.now_ms += 10;
            self.rust.submit(
                self.now_ms,
                Input::PaneFact {
                    pane: pid,
                    fact: *rf,
                },
                &mut self.rust_out,
            );
            // SAFETY: `self.c` is live and `cf` is initialized.
            assert_eq!(
                unsafe { mux_submit_pane_fact(self.c, self.now_ms, pane, cf) },
                MUX_OK
            );
        }
        let tabs = [8u32, 16, 24];
        self.now_ms += 10;
        self.rust.submit(
            self.now_ms,
            Input::PaneFact {
                pane: pid,
                fact: PaneFact::Tabs(&tabs),
            },
            &mut self.rust_out,
        );
        let cf_tabs = MuxPaneFact {
            kind: MUX_PANE_FACT_TABS,
            tabs: tabs.as_ptr(),
            tabs_count: tabs.len(),
            ..zero_pane_fact()
        };
        // SAFETY: `self.c` is live and `tabs` lives across the call.
        assert_eq!(
            unsafe { mux_submit_pane_fact(self.c, self.now_ms, pane, &raw const cf_tabs) },
            MUX_OK
        );
        self.drain();
    }

    fn setup_display_panes(&mut self) {
        self.setup_basic();
        self.cmd(None, &[b"split-window", b"-h"]);
        self.cmd(
            None,
            &[b"set-option", b"-g", b"display-panes-colour", b"blue"],
        );
        self.cmd(
            None,
            &[b"set-option", b"-g", b"display-panes-active-colour", b"red"],
        );
        self.cmd(
            None,
            &[
                b"set-option",
                b"-g",
                b"display-panes-format",
                b"#[range=user|dp]#[fg=green]P#{pane_index}#[norange]",
            ],
        );
        self.cmd(Some(0), &[b"display-panes"]);
    }

    fn setup_tree_with_links(&mut self) -> u32 {
        self.setup_basic();
        self.cmd(None, &[b"split-window", b"-h"]);
        self.cmd(
            None,
            &[b"set-option", b"-gw", b"pane-border-status", b"top"],
        );
        self.cmd(
            None,
            &[
                b"set-option",
                b"-gw",
                b"pane-border-format",
                b"#[push-default]#[fg=yellow]P#{pane_index}",
            ],
        );
        self.cmd(
            Some(0),
            &[
                b"choose-tree",
                b"-F",
                b"#[range=user|t]#{session_name}:#{window_index}",
            ],
        );
        self.key(0, b"f");
        self.type_ascii(0, b"1");
        self.key(0, b"Enter");
        self.key(0, b"C-s");
        self.type_ascii(0, b"w");
        self.key(0, b"Enter");
        self.key(0, b"F1");
        self.rust
            .state()
            .window(WindowId::new(0))
            .unwrap()
            .active_pane
            .raw()
    }

    fn setup_tree_info_lines(&mut self) {
        self.setup_basic();
        self.cmd(Some(0), &[b"choose-tree"]);
        self.key(0, b"i");
    }

    fn setup_switch(&mut self) {
        self.setup_basic();
        self.cmd(Some(0), &[b"switch-mode"]);
        self.type_ascii(0, b"w");
    }

    fn setup_copy_mode(&mut self) {
        self.setup_basic();
        self.cmd(Some(0), &[b"copy-mode"]);
        self.cmd(Some(0), &[b"send-keys", b"-X", b"search-forward", b"alpha"]);
        self.cmd(Some(0), &[b"send-keys", b"-X", b"jump-forward", b"k"]);
    }
}

fn collect_draw_text_rust(draw: &StatusDrawBuffer) -> Vec<u8> {
    let mut out = Vec::new();
    for s in draw.span_views() {
        out.extend_from_slice(s.text);
    }
    out
}

fn collect_draw_links_rust(draw: &StatusDrawBuffer) -> Vec<u8> {
    let mut out = Vec::new();
    for s in draw.span_views() {
        if let Some(l) = s.link {
            out.extend_from_slice(l);
        }
    }
    out
}

fn assert_spans_match(rust_draw: &StatusDrawBuffer, c_spans: &[MuxViewSpan]) {
    let rust_spans: Vec<_> = rust_draw.span_views().collect();
    assert_eq!(c_spans.len(), rust_spans.len());
    let mut text_off = 0u32;
    let mut link_off = 0u32;
    for (rs, cs) in rust_spans.iter().zip(c_spans.iter()) {
        assert_eq!(cs.col, rs.col);
        assert_eq!(cs.width, rs.width);
        assert_eq!(cs.text_offset, text_off);
        assert_eq!(cs.text_len as usize, rs.text.len());
        text_off += cs.text_len;
        if let Some(link) = rs.link {
            assert_eq!(cs.has_link, 1);
            assert_eq!(cs.link_offset, link_off);
            assert_eq!(cs.link_len as usize, link.len());
            link_off += cs.link_len;
        } else {
            assert_eq!(cs.has_link, 0);
            assert_eq!(cs.link_offset, 0);
            assert_eq!(cs.link_len, 0);
        }
        assert_eq!(cs.style.fg, rs.style.fg.raw());
        assert_eq!(cs.style.bg, rs.style.bg.raw());
        assert_eq!(cs.style.us, rs.style.us.raw());
        assert_eq!(cs.style.attrs, u32::from(rs.style.attrs.bits()));
    }
}

fn read_bytes_vec(call: impl Fn(*mut u8, usize, *mut usize) -> i32) -> Vec<u8> {
    let mut len = 0usize;
    let rc = call(ptr::null_mut(), 0, &raw mut len);
    if rc == MUX_OK {
        assert_eq!(len, 0);
        return Vec::new();
    }
    assert_eq!(rc, MUX_TOO_SMALL);
    let mut buf = vec![0xAAu8; len + 4];
    let mut got = 0usize;
    assert_eq!(call(buf.as_mut_ptr(), len, &raw mut got), MUX_OK);
    assert_eq!(got, len);
    assert!(buf[len..].iter().all(|&b| b == 0xAA));
    buf.truncate(len);
    buf
}

fn read_slice_vec<T: Copy + Default>(call: impl Fn(*mut T, usize, *mut usize) -> i32) -> Vec<T> {
    let mut len = 0usize;
    let rc = call(ptr::null_mut(), 0, &raw mut len);
    if rc == MUX_OK {
        assert_eq!(len, 0);
        return Vec::new();
    }
    assert_eq!(rc, MUX_TOO_SMALL);
    let mut buf = vec![T::default(); len];
    let mut got = 0usize;
    assert_eq!(call(buf.as_mut_ptr(), len, &raw mut got), MUX_OK);
    assert_eq!(got, len);
    buf
}

fn misaligned_ptr<T>() -> *mut T {
    let mut raw = [0u64; 4];
    let addr = (&raw mut raw as usize) + 1;
    ptr::with_exposed_provenance_mut::<T>(addr)
}

fn check_out_misuse<T: Copy + Default + PartialEq + std::fmt::Debug>(
    engine: *mut MuxEngine,
    call: impl Fn(*const MuxEngine, *mut T) -> i32,
) {
    let mut out = T::default();
    assert_eq!(call(ptr::null(), &raw mut out), MUX_BAD_ARGUMENT);
    assert_eq!(call(engine.cast_const(), ptr::null_mut()), MUX_BAD_ARGUMENT);
    if align_of::<T>() > 1 {
        assert_eq!(
            call(engine.cast_const(), misaligned_ptr::<T>()),
            MUX_BAD_ARGUMENT
        );
    }
    let overlap = engine.cast::<T>();
    assert_eq!(call(engine.cast_const(), overlap), MUX_BAD_ARGUMENT);
}

fn check_out_mut_misuse<T: Copy + Default + PartialEq + std::fmt::Debug>(
    engine: *mut MuxEngine,
    call: impl Fn(*mut MuxEngine, *mut T) -> i32,
) {
    let mut out = T::default();
    assert_eq!(call(ptr::null_mut(), &raw mut out), MUX_BAD_ARGUMENT);
    assert_eq!(call(engine, ptr::null_mut()), MUX_BAD_ARGUMENT);
    if align_of::<T>() > 1 {
        assert_eq!(call(engine, misaligned_ptr::<T>()), MUX_BAD_ARGUMENT);
    }
    let overlap = engine.cast::<T>();
    assert_eq!(call(engine, overlap), MUX_BAD_ARGUMENT);
}

fn check_bytes_misuse(
    engine: *mut MuxEngine,
    call: impl Fn(*const MuxEngine, *mut u8, usize, *mut usize) -> i32,
    expected_non_empty: bool,
) {
    let mut buf = [0x5Au8; 64];
    let mut len = 0xDEADusize;
    assert_eq!(
        call(ptr::null(), buf.as_mut_ptr(), buf.len(), &raw mut len),
        MUX_BAD_ARGUMENT
    );
    assert_eq!(
        call(
            engine.cast_const(),
            buf.as_mut_ptr(),
            buf.len(),
            ptr::null_mut()
        ),
        MUX_BAD_ARGUMENT
    );
    assert_eq!(
        call(engine.cast_const(), ptr::null_mut(), 4, &raw mut len),
        MUX_BAD_ARGUMENT
    );
    assert_eq!(
        call(
            engine.cast_const(),
            buf.as_mut_ptr(),
            buf.len(),
            misaligned_ptr::<usize>()
        ),
        MUX_BAD_ARGUMENT
    );
    assert_eq!(
        call(engine.cast_const(), engine.cast::<u8>(), 4, &raw mut len),
        MUX_BAD_ARGUMENT
    );
    if expected_non_empty {
        let mut needed = 0usize;
        assert_eq!(
            call(engine.cast_const(), ptr::null_mut(), 0, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert!(needed > 0);
        let mut short = vec![0x5Au8; needed];
        let mut short_len = 0usize;
        assert_eq!(
            call(
                engine.cast_const(),
                short.as_mut_ptr(),
                needed - 1,
                &raw mut short_len
            ),
            MUX_TOO_SMALL
        );
        assert_eq!(short_len, needed);
        assert!(short.iter().all(|&b| b == 0x5A));
    }
}

fn check_slice_misuse<T: Copy + Default>(
    engine: *mut MuxEngine,
    call: impl Fn(*const MuxEngine, *mut T, usize, *mut usize) -> i32,
    expected_non_empty: bool,
) {
    let mut buf = vec![T::default(); 8];
    let mut len = 0usize;
    assert_eq!(
        call(ptr::null(), buf.as_mut_ptr(), buf.len(), &raw mut len),
        MUX_BAD_ARGUMENT
    );
    assert_eq!(
        call(
            engine.cast_const(),
            buf.as_mut_ptr(),
            buf.len(),
            ptr::null_mut()
        ),
        MUX_BAD_ARGUMENT
    );
    assert_eq!(
        call(engine.cast_const(), ptr::null_mut(), 2, &raw mut len),
        MUX_BAD_ARGUMENT
    );
    if align_of::<T>() > 1 {
        assert_eq!(
            call(engine.cast_const(), misaligned_ptr::<T>(), 2, &raw mut len),
            MUX_BAD_ARGUMENT
        );
    }
    assert_eq!(
        call(engine.cast_const(), engine.cast::<T>(), 1, &raw mut len),
        MUX_BAD_ARGUMENT
    );
    if expected_non_empty {
        let mut needed = 0usize;
        assert_eq!(
            call(engine.cast_const(), ptr::null_mut(), 0, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert!(needed > 0);
        let mut short = vec![T::default(); needed];
        let mut short_len = 0usize;
        assert_eq!(
            call(
                engine.cast_const(),
                short.as_mut_ptr(),
                needed - 1,
                &raw mut short_len
            ),
            MUX_TOO_SMALL
        );
        assert_eq!(short_len, needed);
    }
}

#[test]
fn parity_view_display_panes_info() {
    let mut rig = DualRig::new();
    rig.setup_display_panes();
    let mut rview = ClientViewBuffer::new();
    rig.rust
        .build_client_view(ClientId::new(0), rig.now_ms, &mut rview)
        .unwrap();
    let rdp = rview.display_panes().unwrap();

    let mut cview = MuxClientView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cview) },
        MUX_OK
    );
    let mut cdp = MuxViewDisplayPanes::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_view_display_panes_info(rig.c, &raw mut cdp) },
        MUX_OK
    );
    assert_eq!(cdp.pane_id, rdp.pane.raw());
    assert_eq!(cdp.source_window, rdp.source_window.raw());
    assert_eq!(cdp.pane_count, rdp.pane_count);
    assert_eq!(cdp.base_index, rdp.base_index);
    assert_eq!(cdp.width, rdp.width);
    assert_eq!(cdp.height, rdp.height);
    assert_eq!(cdp.entry_count as usize, rdp.entries().len());
    assert_eq!(cdp.colour, rdp.colour.raw());
    assert_eq!(cdp.active_colour, rdp.active_colour.raw());
    assert_eq!(cdp.border_style.fg, rdp.border_style.fg.raw());
}

#[test]
fn parity_view_display_panes_entries() {
    let mut rig = DualRig::new();
    rig.setup_display_panes();
    let mut rview = ClientViewBuffer::new();
    rig.rust
        .build_client_view(ClientId::new(0), rig.now_ms, &mut rview)
        .unwrap();
    let rdp = rview.display_panes().unwrap();

    let mut cview = MuxClientView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cview) },
        MUX_OK
    );
    let entries = read_slice_vec::<MuxViewDisplayPaneEntry>(|o, c, l| {
        // SAFETY: caller provides valid slice and len pointers.
        unsafe { mux_view_display_panes_entries(rig.c, o, c, l) }
    });
    assert_eq!(entries.len(), rdp.entries().len());
    for (ce, re) in entries.iter().zip(rdp.entries().iter()) {
        assert_eq!(ce.pane_id, re.pane.raw());
        assert_eq!(ce.number, re.number);
        assert_eq!(ce.key_byte, re.key.map_or(0, u32::from));
        assert_eq!(ce.x, re.rect.x);
        assert_eq!(ce.y, re.rect.y);
        assert_eq!(ce.width, re.rect.width);
        assert_eq!(ce.height, re.rect.height);
        assert_eq!((ce.flags & MUX_DISPLAY_PANE_ACTIVE) != 0, re.active);
        assert_eq!((ce.flags & MUX_DISPLAY_PANE_FLOATING) != 0, re.floating);
        assert_eq!((ce.flags & MUX_DISPLAY_PANE_HAS_KEY) != 0, re.key.is_some());
        assert_eq!(
            (ce.flags & MUX_DISPLAY_PANE_HAS_FORMAT) != 0,
            re.has_format()
        );
        assert_eq!(ce.colour, re.colour.raw());
    }
}

#[test]
fn parity_view_display_panes_entry_format_spans() {
    let mut rig = DualRig::new();
    rig.setup_display_panes();
    let mut rview = ClientViewBuffer::new();
    rig.rust
        .build_client_view(ClientId::new(0), rig.now_ms, &mut rview)
        .unwrap();
    let mut cview = MuxClientView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cview) },
        MUX_OK
    );
    let spans = read_slice_vec::<MuxViewSpan>(|o, c, l| {
        // SAFETY: caller provides valid pointers.
        unsafe { mux_view_display_panes_entry_format_spans(rig.c, 0, o, c, l) }
    });
    assert_spans_match(
        rview.display_panes().unwrap().entries()[0].format_draw(),
        &spans,
    );
}

#[test]
fn parity_view_display_panes_entry_format_text() {
    let mut rig = DualRig::new();
    rig.setup_display_panes();
    let mut rview = ClientViewBuffer::new();
    rig.rust
        .build_client_view(ClientId::new(0), rig.now_ms, &mut rview)
        .unwrap();
    let mut cview = MuxClientView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cview) },
        MUX_OK
    );
    let text = read_bytes_vec(|o, c, l| {
        // SAFETY: caller provides valid pointers.
        unsafe { mux_view_display_panes_entry_format_text(rig.c, 0, o, c, l) }
    });
    assert_eq!(
        text,
        collect_draw_text_rust(rview.display_panes().unwrap().entries()[0].format_draw())
    );
}

#[test]
fn parity_view_display_panes_entry_format_links() {
    let mut rig = DualRig::new();
    rig.setup_display_panes();
    let mut rview = ClientViewBuffer::new();
    rig.rust
        .build_client_view(ClientId::new(0), rig.now_ms, &mut rview)
        .unwrap();
    let mut cview = MuxClientView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cview) },
        MUX_OK
    );
    let links = read_bytes_vec(|o, c, l| {
        // SAFETY: caller provides valid pointers.
        unsafe { mux_view_display_panes_entry_format_links(rig.c, 0, o, c, l) }
    });
    assert_eq!(
        links,
        collect_draw_links_rust(rview.display_panes().unwrap().entries()[0].format_draw())
    );
}

#[test]
fn parity_read_session_info() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let rd = rig.rust.session_details(SessionId::new(0)).unwrap();
    let mut cd = MuxSessionInfo::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_read_session_info(rig.c, 0, &raw mut cd) },
        MUX_OK
    );
    assert_eq!(cd.id, rd.id.raw());
    assert_eq!(cd.window_count, rd.window_count);
    assert_eq!(cd.current_window_index, rd.current_window_index);
    assert_eq!(
        cd.has_last_window_index,
        u32::from(rd.last_window_index.is_some())
    );
    assert_eq!(cd.attached_count, rd.attached_count);
    assert_eq!(cd.default_width, rd.default_width);
    assert_eq!(cd.default_height, rd.default_height);
    assert_eq!(cd.name_len as usize, rd.name.len());
    assert_eq!(cd.has_group, u32::from(rd.group.is_some()));
    assert_eq!(cd.group_len as usize, rd.group.map_or(0, <[u8]>::len));
    assert_eq!(cd.created_sec, rd.created_sec);
    assert_eq!(cd.activity_sec, rd.activity_sec);
}

#[test]
fn parity_read_session_name() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let rd = rig.rust.session_details(SessionId::new(0)).unwrap();
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_session_name(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, rd.name);
}

#[test]
fn parity_read_session_group() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let rd = rig.rust.session_details(SessionId::new(0)).unwrap();
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_session_group(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, rd.group.unwrap());
}

#[test]
fn parity_read_window_name() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let rn = rig.rust.window_name(WindowId::new(0)).unwrap();
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_window_name(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, rn);
}

#[test]
fn parity_read_client_details() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"display-message", b"-c", b"term0", b"hello"]);
    let rd = rig.rust.client_details(ClientId::new(0)).unwrap();
    let mut cd = MuxClientDetails::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_read_client_details(rig.c, 0, &raw mut cd) },
        MUX_OK
    );
    assert_eq!(cd.id, rd.id.raw());
    assert_eq!(cd.width, rd.width);
    assert_eq!(cd.height, rd.height);
    assert_eq!(cd.flags, rd.flags.bits());
    assert_eq!(cd.features, rd.features.bits());
    assert_eq!(cd.has_theme, 1);
    assert_eq!(cd.theme, MUX_CLIENT_THEME_DARK);
    assert_eq!(cd.name_len as usize, rd.name.len());
    assert_eq!(cd.tty_len as usize, rd.tty.len());
    assert_eq!(cd.created_sec, rd.created_sec);
    assert_eq!(cd.activity_sec, rd.activity_sec);
}

#[test]
fn parity_read_client_name() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let rd = rig.rust.client_details(ClientId::new(0)).unwrap();
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_client_name(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, rd.name);
}

#[test]
fn parity_read_client_tty() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let rd = rig.rust.client_details(ClientId::new(0)).unwrap();
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_client_tty(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, rd.tty);
}

#[test]
fn parity_read_client_key_table() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let rt = rig.rust.client_key_table(ClientId::new(0)).unwrap();
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_client_key_table(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, rt);
}

#[test]
fn parity_read_client_message() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(
        Some(0),
        &[b"display-message", b"-c", b"term0", b"status-msg"],
    );
    let rm = rig.rust.client_message(ClientId::new(0)).unwrap();
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_client_message(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, rm);
}

#[test]
fn parity_read_control_pane_output() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(
        None,
        &[b"new-session", b"-d", b"-s", b"other", b"-n", b"o0"],
    );
    rig.connect_control(b"ctrl1", b"/dev/pts/1", 0, 80, 24);

    let assert_parity = |rig: &DualRig, cid: u32, pid: u32| {
        let rust = rig
            .rust
            .control_pane_output(ClientId::new(cid), PaneId::new(pid));
        let mut out = MuxControlPaneOutput::default();
        // SAFETY: `rig.c` is live and `out` is writable and disjoint.
        let rc = unsafe { mux_read_control_pane_output(rig.c, cid, pid, &raw mut out) };
        match rust {
            None => assert_eq!(rc, MUX_ABSENT),
            Some(state) => {
                assert_eq!(rc, MUX_OK);
                let mut expected_flags = 0u32;
                if state.should_write() {
                    expected_flags |= MUX_CONTROL_PANE_SHOULD_WRITE;
                }
                if state.in_session {
                    expected_flags |= MUX_CONTROL_PANE_IN_SESSION;
                }
                if state.client_suppressed {
                    expected_flags |= MUX_CONTROL_PANE_CLIENT_SUPPRESSED;
                }
                if state.off {
                    expected_flags |= MUX_CONTROL_PANE_OFF;
                }
                if state.paused {
                    expected_flags |= MUX_CONTROL_PANE_PAUSED;
                }
                let expected_pause = match state.pause_after_ms {
                    Some(ms) => {
                        expected_flags |= MUX_CONTROL_PANE_HAS_PAUSE_AFTER;
                        ms
                    }
                    None => 0,
                };
                assert_eq!(out.flags, expected_flags);
                assert_eq!(out.pause_after_ms, expected_pause);
            }
        }
    };

    assert_parity(&rig, 0, 0);
    assert_parity(&rig, 1, 0);
    assert_parity(&rig, 1, 1);

    rig.cmd(
        None,
        &[b"refresh-client", b"-t", b"ctrl1", b"-A", b"%0:off"],
    );
    assert_parity(&rig, 1, 0);
    rig.cmd(
        None,
        &[b"refresh-client", b"-t", b"ctrl1", b"-A", b"%0:pause"],
    );
    assert_parity(&rig, 1, 0);
    rig.cmd(None, &[b"refresh-client", b"-t", b"ctrl1", b"-A", b"%0:on"]);
    assert_parity(&rig, 1, 0);
    rig.cmd(
        None,
        &[b"refresh-client", b"-t", b"ctrl1", b"-A", b"%0:continue"],
    );
    assert_parity(&rig, 1, 0);
    rig.cmd(
        None,
        &[b"refresh-client", b"-t", b"ctrl1", b"-f", b"no-output"],
    );
    assert_parity(&rig, 1, 0);
    rig.cmd(
        None,
        &[
            b"refresh-client",
            b"-t",
            b"ctrl1",
            b"-f",
            b"!no-output,pause-after=5",
        ],
    );
    assert_parity(&rig, 1, 0);
}

#[test]
fn misuse_read_control_pane_output() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.connect_control(b"ctrl1", b"/dev/pts/1", 0, 80, 24);
    check_out_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_read_control_pane_output(e, 1, 0, o) }
    });
    let mut out = MuxControlPaneOutput::default();
    // SAFETY: terminal client returns MUX_ABSENT.
    assert_eq!(
        unsafe { mux_read_control_pane_output(rig.c, 0, 0, &raw mut out) },
        MUX_ABSENT
    );
    // SAFETY: unknown client returns MUX_ABSENT.
    assert_eq!(
        unsafe { mux_read_control_pane_output(rig.c, 99, 0, &raw mut out) },
        MUX_ABSENT
    );
    // SAFETY: unknown pane returns MUX_ABSENT.
    assert_eq!(
        unsafe { mux_read_control_pane_output(rig.c, 1, 99, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn parity_read_pane_facts() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.push_all_pane_facts(0);
    let rm = rig.rust.pane_meta(PaneId::new(0)).unwrap();
    let mut cf = MuxPaneFacts::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_read_pane_facts(rig.c, 0, &raw mut cf) },
        MUX_OK
    );
    assert_eq!(cf.pane_id, rm.id.raw());
    assert_eq!(cf.current_pid, rm.current_pid);
    assert_eq!(cf.alternate_screen, 1);
    assert_eq!(cf.mouse_modes, u32::from(rm.mouse_modes.bits()));
    assert_eq!(cf.tabs_count as usize, rm.tabs.as_ref().unwrap().len());
    assert_eq!(cf.title_len as usize, rm.title.len());
    assert_eq!(
        cf.working_directory_len as usize,
        rm.working_directory.len()
    );
    assert_eq!(cf.current_command_len as usize, rm.current_command.len());
    assert_eq!(cf.cursor.x, rm.cursor.x);
    assert_eq!(cf.cursor.y, rm.cursor.y);
    assert_eq!(cf.history.size, rm.history.size);
    assert_eq!(cf.history.bytes, rm.history.bytes);
    assert_eq!(cf.output.generation, rm.output.generation);
    assert_eq!(cf.colours.fg, rm.colours.fg.raw());
    assert_eq!(cf.scroll_region.upper, rm.scroll_region.unwrap().upper);
    assert_eq!(cf.progress_bar.progress, rm.progress_bar.progress);
}

#[test]
fn parity_read_pane_fact_bytes() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.push_all_pane_facts(0);
    let rm = rig.rust.pane_meta(PaneId::new(0)).unwrap();
    let checks: &[(u32, &[u8])] = &[
        (MUX_PANE_BYTES_TITLE, &rm.title),
        (MUX_PANE_BYTES_WORKING_DIRECTORY, &rm.working_directory),
        (MUX_PANE_BYTES_CURRENT_COMMAND, &rm.current_command),
        (
            MUX_PANE_BYTES_CURSOR_CHARACTER,
            rm.cursor_character.as_deref().unwrap(),
        ),
        (MUX_PANE_BYTES_SEARCH_STRING, &rm.search_string),
        (MUX_PANE_BYTES_PATH, &rm.path),
        (MUX_PANE_BYTES_TTY, &rm.tty),
        (MUX_PANE_BYTES_START_PATH, &rm.start_path),
        (MUX_PANE_BYTES_SHELL, &rm.shell),
    ];
    for &(field, expected) in checks {
        let got = read_bytes_vec(|o, c, l| {
            // SAFETY: valid buffers.
            unsafe { mux_read_pane_fact_bytes(rig.c, 0, field, o, c, l) }
        });
        assert_eq!(got, expected);
    }
}

#[test]
fn parity_read_pane_tabs() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.push_all_pane_facts(0);
    let rm = rig.rust.pane_meta(PaneId::new(0)).unwrap();
    let got = read_slice_vec::<u32>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_pane_tabs(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, rm.tabs.as_deref().unwrap());
}

#[test]
fn parity_read_pane_mode() {
    let mut rig = DualRig::new();
    rig.setup_copy_mode();
    let rm = rig.rust.pane_mode_info(PaneId::new(0)).unwrap();
    let mut cm = MuxPaneMode::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(unsafe { mux_read_pane_mode(rig.c, 0, &raw mut cm) }, MUX_OK);
    assert_eq!(cm.depth, rm.depth);
    assert_eq!(cm.top_mode, 1);
    assert_eq!(cm.has_prompt, u32::from(rm.has_prompt));
}

#[test]
fn parity_read_pane_clock_settings() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(
        None,
        &[b"set-option", b"-g", b"clock-mode-colour", b"green"],
    );
    rig.cmd(None, &[b"set-option", b"-g", b"clock-mode-style", b"12"]);
    let rc_settings = rig
        .rust
        .pane_clock_settings(PaneId::new(0), rig.now_ms)
        .unwrap();
    let mut cc = MuxPaneClockSettings::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_read_pane_clock_settings(rig.c, rig.now_ms, 0, &raw mut cc) },
        MUX_OK
    );
    assert_eq!(cc.colour, rc_settings.colour.raw());
    assert_eq!(cc.style, 0);
}

#[test]
fn parity_read_pane_copy_settings() {
    let mut rig = DualRig::new();
    rig.setup_copy_mode();
    let mut scratch = StyleScratch::new();
    let rc_view = rig
        .rust
        .pane_copy_view_with_scratch(PaneId::new(0), rig.now_ms, &mut scratch)
        .unwrap();
    let mut cs = MuxPaneCopySettings::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_read_pane_copy_settings(rig.c, rig.now_ms, 0, &raw mut cs) },
        MUX_OK
    );
    assert_eq!(cs.source_pane_id, rc_view.source_pane.raw());
    assert_eq!(cs.repeat_prefix, rc_view.repeat_prefix);
    assert_eq!(cs.wrap_search, u32::from(rc_view.wrap_search));
    assert_eq!(cs.search_text_len as usize, 5);
    assert_eq!(cs.jump_char_len as usize, 1);
    assert_eq!(
        cs.word_separators_len as usize,
        rc_view.word_separators.len()
    );
    assert_eq!(
        cs.position_format_len as usize,
        rc_view.position_format.len()
    );
    assert_eq!(cs.mode_style.fg, rc_view.mode_style.fg.raw());
    assert_eq!(cs.selection_style.bg, rc_view.selection_style.bg.raw());
}

#[test]
fn parity_read_pane_copy_bytes() {
    let mut rig = DualRig::new();
    rig.setup_copy_mode();
    let mut scratch = StyleScratch::new();
    let rc_view = rig
        .rust
        .pane_copy_view_with_scratch(PaneId::new(0), rig.now_ms, &mut scratch)
        .unwrap();
    let search = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_pane_copy_bytes(rig.c, 0, MUX_PANE_COPY_BYTES_SEARCH_TEXT, o, c, l) }
    });
    assert_eq!(search, rc_view.settings.search.as_ref().unwrap().text);
    let jump = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_pane_copy_bytes(rig.c, 0, MUX_PANE_COPY_BYTES_JUMP_CHAR, o, c, l) }
    });
    assert_eq!(
        jump,
        rc_view.settings.jump.as_ref().unwrap().character.as_bytes()
    );
    let seps = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_pane_copy_bytes(rig.c, 0, MUX_PANE_COPY_BYTES_WORD_SEPARATORS, o, c, l) }
    });
    assert_eq!(seps, rc_view.word_separators);
    let pos_fmt = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_read_pane_copy_bytes(rig.c, 0, MUX_PANE_COPY_BYTES_POSITION_FORMAT, o, c, l) }
    });
    assert_eq!(pos_fmt, rc_view.position_format);
}

#[test]
fn parity_build_client_prompt_view() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"run"]);
    rig.type_ascii(0, b"ls");
    let mut rpv = PromptViewBuffer::new();
    assert!(
        rig.rust
            .build_client_prompt_view(ClientId::new(0), rig.now_ms, 80, &mut rpv)
            .unwrap()
    );
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    assert_eq!(cpv.owner_is_pane, 0);
    assert_eq!(cpv.owner_id, rpv.owner_id());
    assert_eq!(cpv.row, rpv.row());
    assert_eq!(cpv.area_x, rpv.area_x());
    assert_eq!(cpv.area_width, rpv.area_width());
    assert_eq!(cpv.cursor, rpv.cursor());
    assert_eq!(cpv.cursor_column, rpv.cursor_column());
    assert_eq!(cpv.flags, rpv.flags().bits());
    assert_eq!(cpv.label_len as usize, rpv.label().len());
    assert_eq!(cpv.text_len as usize, rpv.text().len());
    assert_eq!(cpv.rendered_len as usize, rpv.rendered().len());
    assert_eq!(cpv.span_count as usize, rpv.draw().spans().len());
}

#[test]
fn parity_build_pane_prompt_view() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut rpv = PromptViewBuffer::new();
    assert!(
        rig.rust
            .build_pane_prompt_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rpv)
            .unwrap()
    );
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_prompt_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut cpv) },
        MUX_OK
    );
    assert_eq!(cpv.owner_is_pane, 1);
    assert_eq!(cpv.owner_id, rpv.owner_id());
    assert_eq!(cpv.row, rpv.row());
    assert_eq!(cpv.cursor, rpv.cursor());
    assert_eq!(cpv.text_len as usize, rpv.text().len());
}

#[test]
fn parity_prompt_view_label() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    rig.type_ascii(0, b"hi");
    let mut rpv = PromptViewBuffer::new();
    rig.rust
        .build_client_prompt_view(ClientId::new(0), rig.now_ms, 80, &mut rpv)
        .unwrap();
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_prompt_view_label(rig.c, o, c, l) }
    });
    assert_eq!(got, rpv.label());
}

#[test]
fn parity_prompt_view_text() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    rig.type_ascii(0, b"hello");
    let mut rpv = PromptViewBuffer::new();
    rig.rust
        .build_client_prompt_view(ClientId::new(0), rig.now_ms, 80, &mut rpv)
        .unwrap();
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_prompt_view_text(rig.c, o, c, l) }
    });
    assert_eq!(got, rpv.text());
}

#[test]
fn parity_prompt_view_rendered() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    rig.type_ascii(0, b"hello");
    let mut rpv = PromptViewBuffer::new();
    rig.rust
        .build_client_prompt_view(ClientId::new(0), rig.now_ms, 80, &mut rpv)
        .unwrap();
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_prompt_view_rendered(rig.c, o, c, l) }
    });
    assert_eq!(got, rpv.rendered());
}

#[test]
fn parity_prompt_view_spans() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    rig.type_ascii(0, b"hello");
    let mut rpv = PromptViewBuffer::new();
    rig.rust
        .build_client_prompt_view(ClientId::new(0), rig.now_ms, 80, &mut rpv)
        .unwrap();
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    let spans = read_slice_vec::<MuxViewSpan>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_prompt_view_spans(rig.c, o, c, l) }
    });
    assert_spans_match(rpv.draw(), &spans);
}

#[test]
fn parity_prompt_view_span_text() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    rig.type_ascii(0, b"hello");
    let mut rpv = PromptViewBuffer::new();
    rig.rust
        .build_client_prompt_view(ClientId::new(0), rig.now_ms, 80, &mut rpv)
        .unwrap();
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_prompt_view_span_text(rig.c, o, c, l) }
    });
    assert_eq!(got, collect_draw_text_rust(rpv.draw()));
}

#[test]
fn parity_prompt_view_span_links() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    rig.type_ascii(0, b"hello");
    let mut rpv = PromptViewBuffer::new();
    rig.rust
        .build_client_prompt_view(ClientId::new(0), rig.now_ms, 80, &mut rpv)
        .unwrap();
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_prompt_view_span_links(rig.c, o, c, l) }
    });
    assert_eq!(got, collect_draw_links_rust(rpv.draw()));
}

#[test]
fn parity_build_pane_tree_view() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    assert!(
        rig.rust
            .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
            .unwrap()
    );
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    assert_eq!(ctv.pane_id, rtv.pane().raw());
    assert_eq!(ctv.width, rtv.width());
    assert_eq!(ctv.height, rtv.height());
    assert_eq!(ctv.list_height, rtv.list_height());
    assert_eq!(ctv.total_lines, rtv.total_lines());
    assert_eq!(ctv.offset, rtv.offset());
    assert_eq!(ctv.has_current, u32::from(rtv.current().is_some()));
    assert_eq!(ctv.current, rtv.current().unwrap_or(0));
    assert_eq!(ctv.row_count as usize, rtv.rows().len());
    assert_eq!(ctv.preview_slot_count as usize, rtv.preview_slots().len());
    assert_eq!(ctv.help_line_count as usize, rtv.help_lines().len());
    assert_eq!(ctv.filter_len as usize, rtv.filter().len());
    assert_eq!(ctv.search_len as usize, rtv.search().len());
}

#[test]
fn parity_tree_view_rows() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let rows = read_slice_vec::<MuxTreeViewRow>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_rows(rig.c, o, c, l) }
    });
    assert_eq!(rows.len(), rtv.rows().len());
    for (cr, rr) in rows.iter().zip(rtv.rows().iter()) {
        assert_eq!(cr.line_index, rr.line_index);
        assert_eq!(cr.depth, rr.depth);
        assert_eq!((cr.flags & MUX_TREE_ROW_SELECTED) != 0, rr.selected);
        assert_eq!((cr.flags & MUX_TREE_ROW_TAGGED) != 0, rr.tagged);
        assert_eq!((cr.flags & MUX_TREE_ROW_EXPANDED) != 0, rr.expanded);
        assert_eq!((cr.flags & MUX_TREE_ROW_HAS_CHILDREN) != 0, rr.has_children);
    }
}

#[test]
fn parity_tree_view_row_spans() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let spans = read_slice_vec::<MuxViewSpan>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_row_spans(rig.c, 0, o, c, l) }
    });
    assert_spans_match(rtv.rows()[0].draw(), &spans);
}

#[test]
fn parity_tree_view_row_text() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_row_text(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, collect_draw_text_rust(rtv.rows()[0].draw()));
}

#[test]
fn parity_tree_view_row_links() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_row_links(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, collect_draw_links_rust(rtv.rows()[0].draw()));
}

#[test]
fn parity_tree_view_filter() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_filter(rig.c, o, c, l) }
    });
    assert_eq!(got, rtv.filter());
}

#[test]
fn parity_tree_view_search() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_search(rig.c, o, c, l) }
    });
    assert_eq!(got, rtv.search());
}

#[test]
fn parity_tree_view_preview_title() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_preview_title(rig.c, o, c, l) }
    });
    assert_eq!(got, rtv.preview_title());
}

#[test]
fn parity_tree_view_preview_slots() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let slots = read_slice_vec::<MuxTreePreviewSlot>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_preview_slots(rig.c, o, c, l) }
    });
    assert_eq!(slots.len(), rtv.preview_slots().len());
    for (cs, rs) in slots.iter().zip(rtv.preview_slots().iter()) {
        assert_eq!(cs.x, rs.rect.x);
        assert_eq!(cs.y, rs.rect.y);
        assert_eq!(cs.width, rs.rect.width);
        assert_eq!(cs.height, rs.rect.height);
        assert_eq!(cs.pane_id, rs.pane.map_or(0, PaneId::raw));
    }
}

#[test]
fn parity_tree_view_preview_slot_label_spans() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let spans = read_slice_vec::<MuxViewSpan>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_preview_slot_label_spans(rig.c, 0, o, c, l) }
    });
    assert_spans_match(rtv.preview_slots()[0].label_draw(), &spans);
}

#[test]
fn parity_tree_view_preview_slot_label_text() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_preview_slot_label_text(rig.c, 0, o, c, l) }
    });
    assert_eq!(
        got,
        collect_draw_text_rust(rtv.preview_slots()[0].label_draw())
    );
}

#[test]
fn parity_tree_view_preview_slot_label_links() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_preview_slot_label_links(rig.c, 0, o, c, l) }
    });
    assert_eq!(
        got,
        collect_draw_links_rust(rtv.preview_slots()[0].label_draw())
    );
}

#[test]
fn parity_tree_view_preview_lines() {
    let mut rig = DualRig::new();
    rig.setup_tree_info_lines();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let lines = read_slice_vec::<MuxViewStatusLine>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_preview_lines(rig.c, o, c, l) }
    });
    assert_eq!(lines.len(), rtv.preview_lines().len());
    assert!(!lines.is_empty());
}

#[test]
fn parity_tree_view_preview_line_spans() {
    let mut rig = DualRig::new();
    rig.setup_tree_info_lines();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let spans = read_slice_vec::<MuxViewSpan>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_preview_line_spans(rig.c, 0, o, c, l) }
    });
    assert_spans_match(&rtv.preview_lines()[0], &spans);
}

#[test]
fn parity_tree_view_preview_line_text() {
    let mut rig = DualRig::new();
    rig.setup_tree_info_lines();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_preview_line_text(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, collect_draw_text_rust(&rtv.preview_lines()[0]));
}

#[test]
fn parity_tree_view_preview_line_links() {
    let mut rig = DualRig::new();
    rig.setup_tree_info_lines();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_preview_line_links(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, collect_draw_links_rust(&rtv.preview_lines()[0]));
}

#[test]
fn parity_tree_view_help_lines() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let lines = read_slice_vec::<MuxViewStatusLine>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_help_lines(rig.c, o, c, l) }
    });
    assert_eq!(lines.len(), rtv.help_lines().len());
    assert!(!lines.is_empty());
}

#[test]
fn parity_tree_view_help_line_spans() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let spans = read_slice_vec::<MuxViewSpan>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_help_line_spans(rig.c, 0, o, c, l) }
    });
    assert_spans_match(&rtv.help_lines()[0], &spans);
}

#[test]
fn parity_tree_view_help_line_text() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_help_line_text(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, collect_draw_text_rust(&rtv.help_lines()[0]));
}

#[test]
fn parity_tree_view_help_line_links() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut rtv = TreeViewBuffer::new();
    rig.rust
        .build_pane_tree_view(PaneId::new(tp), rig.now_ms, 100, 45, &mut rtv)
        .unwrap();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_tree_view_help_line_links(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, collect_draw_links_rust(&rtv.help_lines()[0]));
}

#[test]
fn parity_build_pane_switch_view() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut rsv = SwitchViewBuffer::new();
    assert!(
        rig.rust
            .build_pane_switch_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rsv)
            .unwrap()
    );
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    assert_eq!(csv.pane_id, rsv.pane().raw());
    assert_eq!(csv.width, rsv.width());
    assert_eq!(csv.height, rsv.height());
    assert_eq!(csv.total_matches, rsv.total_matches());
    assert_eq!(csv.offset, rsv.offset());
    assert_eq!(csv.current, rsv.current());
    assert_eq!(csv.row_count as usize, rsv.rows().len());
    assert_eq!(csv.filter_len as usize, rsv.filter().len());
}

#[test]
fn parity_switch_view_filter() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut rsv = SwitchViewBuffer::new();
    rig.rust
        .build_pane_switch_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rsv)
        .unwrap();
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_switch_view_filter(rig.c, o, c, l) }
    });
    assert_eq!(got, rsv.filter());
}

#[test]
fn parity_switch_view_rows() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut rsv = SwitchViewBuffer::new();
    rig.rust
        .build_pane_switch_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rsv)
        .unwrap();
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    let rows = read_slice_vec::<MuxSwitchViewRow>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_switch_view_rows(rig.c, o, c, l) }
    });
    assert_eq!(rows.len(), rsv.rows().len());
    for (cr, rr) in rows.iter().zip(rsv.rows().iter()) {
        assert_eq!(cr.match_index, rr.match_index);
        assert_eq!(cr.session_id, rr.session.raw());
        assert_eq!(cr.has_window_index, u32::from(rr.window_index.is_some()));
        assert_eq!(cr.window_index, rr.window_index.unwrap_or(0));
        assert_eq!(cr.is_selected, u32::from(rr.selected));
    }
}

#[test]
fn parity_switch_view_row_spans() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut rsv = SwitchViewBuffer::new();
    rig.rust
        .build_pane_switch_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rsv)
        .unwrap();
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    let spans = read_slice_vec::<MuxViewSpan>(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_switch_view_row_spans(rig.c, 0, o, c, l) }
    });
    assert_spans_match(rsv.rows()[0].draw(), &spans);
}

#[test]
fn parity_switch_view_row_text() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut rsv = SwitchViewBuffer::new();
    rig.rust
        .build_pane_switch_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rsv)
        .unwrap();
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_switch_view_row_text(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, collect_draw_text_rust(rsv.rows()[0].draw()));
}

#[test]
fn parity_switch_view_row_links() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut rsv = SwitchViewBuffer::new();
    rig.rust
        .build_pane_switch_view(PaneId::new(0), rig.now_ms, 100, 45, &mut rsv)
        .unwrap();
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    let got = read_bytes_vec(|o, c, l| {
        // SAFETY: valid buffers.
        unsafe { mux_switch_view_row_links(rig.c, 0, o, c, l) }
    });
    assert_eq!(got, collect_draw_links_rust(rsv.rows()[0].draw()));
}

#[test]
fn misuse_view_display_panes_info() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let mut out = MuxViewDisplayPanes::default();
    // SAFETY: `rig.c` is live; no view built yet.
    assert_eq!(
        unsafe { mux_view_display_panes_info(rig.c, &raw mut out) },
        MUX_ABSENT
    );
    check_out_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_view_display_panes_info(e, o) }
    });
}

#[test]
fn misuse_view_display_panes_entries() {
    let mut rig = DualRig::new();
    rig.setup_display_panes();
    let mut len = 0usize;
    // SAFETY: no view built yet -> absent.
    assert_eq!(
        unsafe { mux_view_display_panes_entries(rig.c, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    let mut cview = MuxClientView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cview) },
        MUX_OK
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_view_display_panes_entries(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_view_display_panes_entry_format_spans() {
    let mut rig = DualRig::new();
    rig.setup_display_panes();
    let mut cview = MuxClientView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cview) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index returns absent.
    assert_eq!(
        unsafe {
            mux_view_display_panes_entry_format_spans(rig.c, 99, ptr::null_mut(), 0, &raw mut len)
        },
        MUX_ABSENT
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_view_display_panes_entry_format_spans(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_view_display_panes_entry_format_text() {
    let mut rig = DualRig::new();
    rig.setup_display_panes();
    let mut cview = MuxClientView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cview) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index returns absent.
    assert_eq!(
        unsafe {
            mux_view_display_panes_entry_format_text(rig.c, 99, ptr::null_mut(), 0, &raw mut len)
        },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_view_display_panes_entry_format_text(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_view_display_panes_entry_format_links() {
    let mut rig = DualRig::new();
    rig.setup_display_panes();
    let mut cview = MuxClientView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cview) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index returns absent.
    assert_eq!(
        unsafe {
            mux_view_display_panes_entry_format_links(rig.c, 99, ptr::null_mut(), 0, &raw mut len)
        },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_view_display_panes_entry_format_links(e, 0, o, c, l) }
        },
        false,
    );
}

#[test]
fn misuse_read_session_info() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_out_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_read_session_info(e, 0, o) }
    });
    let mut out = MuxSessionInfo::default();
    // SAFETY: unknown session id.
    assert_eq!(
        unsafe { mux_read_session_info(rig.c, 999, &raw mut out) },
        MUX_ABSENT
    );
    rig.cmd(None, &[b"kill-session", b"-t", b"grouped"]);
    // SAFETY: stale session id after kill-session.
    assert_eq!(
        unsafe { mux_read_session_info(rig.c, 1, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_session_name() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_session_name(e, 0, o, c, l) }
        },
        true,
    );
    let mut len = 0usize;
    // SAFETY: unknown id.
    assert_eq!(
        unsafe { mux_read_session_name(rig.c, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    rig.cmd(None, &[b"kill-session", b"-t", b"grouped"]);
    // SAFETY: stale id.
    assert_eq!(
        unsafe { mux_read_session_name(rig.c, 1, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_session_group() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_session_group(e, 0, o, c, l) }
        },
        true,
    );
    rig.cmd(None, &[b"new-session", b"-d", b"-s", b"solo"]);
    let mut len = 0usize;
    // SAFETY: session without group returns absent.
    assert_eq!(
        unsafe { mux_read_session_group(rig.c, 2, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    // SAFETY: unknown id.
    assert_eq!(
        unsafe { mux_read_session_group(rig.c, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_window_name() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_window_name(e, 0, o, c, l) }
        },
        true,
    );
    let mut len = 0usize;
    // SAFETY: unknown window id.
    assert_eq!(
        unsafe { mux_read_window_name(rig.c, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    rig.cmd(None, &[b"new-window", b"-n", b"temp"]);
    rig.cmd(None, &[b"kill-window", b"-t", b"temp"]);
    // SAFETY: stale window id.
    assert_eq!(
        unsafe { mux_read_window_name(rig.c, 1, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_client_details() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_out_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_read_client_details(e, 0, o) }
    });
    let mut out = MuxClientDetails::default();
    // SAFETY: unknown client id.
    assert_eq!(
        unsafe { mux_read_client_details(rig.c, 99, &raw mut out) },
        MUX_ABSENT
    );
    // SAFETY: disconnect client 0 then probe stale id.
    assert_eq!(
        unsafe { mux_submit_client_disconnect(rig.c, rig.now_ms + 10, 0) },
        MUX_OK
    );
    // SAFETY: stale client id.
    assert_eq!(
        unsafe { mux_read_client_details(rig.c, 0, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_client_name() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_client_name(e, 0, o, c, l) }
        },
        true,
    );
    let mut len = 0usize;
    // SAFETY: unknown client id.
    assert_eq!(
        unsafe { mux_read_client_name(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    // SAFETY: disconnect then stale id.
    assert_eq!(
        unsafe { mux_submit_client_disconnect(rig.c, rig.now_ms + 10, 0) },
        MUX_OK
    );
    // SAFETY: stale client id.
    assert_eq!(
        unsafe { mux_read_client_name(rig.c, 0, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_client_tty() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_client_tty(e, 0, o, c, l) }
        },
        true,
    );
    let mut len = 0usize;
    // SAFETY: unknown client id.
    assert_eq!(
        unsafe { mux_read_client_tty(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_client_key_table() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_client_key_table(e, 0, o, c, l) }
        },
        true,
    );
    let mut len = 0usize;
    // SAFETY: unknown client id.
    assert_eq!(
        unsafe { mux_read_client_key_table(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_client_message() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let mut len = 0usize;
    // SAFETY: no active message returns absent.
    assert_eq!(
        unsafe { mux_read_client_message(rig.c, 0, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    rig.cmd(Some(0), &[b"display-message", b"-c", b"term0", b"ping"]);
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_client_message(e, 0, o, c, l) }
        },
        true,
    );
    // SAFETY: unknown client id.
    assert_eq!(
        unsafe { mux_read_client_message(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_pane_facts() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_out_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_read_pane_facts(e, 0, o) }
    });
    let mut out = MuxPaneFacts::default();
    // SAFETY: unknown pane id.
    assert_eq!(
        unsafe { mux_read_pane_facts(rig.c, 99, &raw mut out) },
        MUX_ABSENT
    );
    rig.cmd(None, &[b"split-window"]);
    rig.cmd(None, &[b"kill-pane", b"-t", b"%1"]);
    // SAFETY: stale pane id.
    assert_eq!(
        unsafe { mux_read_pane_facts(rig.c, 1, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_pane_fact_bytes() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.push_all_pane_facts(0);
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_pane_fact_bytes(e, 0, MUX_PANE_BYTES_TITLE, o, c, l) }
        },
        true,
    );
    let mut len = 0usize;
    // SAFETY: invalid field selector returns bad argument even on unknown pane.
    assert_eq!(
        unsafe { mux_read_pane_fact_bytes(rig.c, 99, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_BAD_ARGUMENT
    );
    // SAFETY: unknown pane with valid field returns absent.
    assert_eq!(
        unsafe {
            mux_read_pane_fact_bytes(
                rig.c,
                99,
                MUX_PANE_BYTES_TITLE,
                ptr::null_mut(),
                0,
                &raw mut len,
            )
        },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_pane_tabs() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let mut len = 0usize;
    // SAFETY: default tabs returns absent.
    assert_eq!(
        unsafe { mux_read_pane_tabs(rig.c, 0, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    rig.push_all_pane_facts(0);
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_pane_tabs(e, 0, o, c, l) }
        },
        true,
    );
    // SAFETY: unknown pane id.
    assert_eq!(
        unsafe { mux_read_pane_tabs(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_pane_mode() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_out_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_read_pane_mode(e, 0, o) }
    });
    let mut out = MuxPaneMode::default();
    // SAFETY: unknown pane id.
    assert_eq!(
        unsafe { mux_read_pane_mode(rig.c, 99, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_pane_clock_settings() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_out_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_read_pane_clock_settings(e, 100, 0, o) }
    });
    let mut out = MuxPaneClockSettings::default();
    // SAFETY: unknown pane id.
    assert_eq!(
        unsafe { mux_read_pane_clock_settings(rig.c, 100, 99, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_pane_copy_settings() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let mut out = MuxPaneCopySettings::default();
    // SAFETY: pane not in copy mode returns absent.
    assert_eq!(
        unsafe { mux_read_pane_copy_settings(rig.c, rig.now_ms, 0, &raw mut out) },
        MUX_ABSENT
    );
    check_out_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_read_pane_copy_settings(e, 100, 0, o) }
    });
    // SAFETY: unknown pane id.
    assert_eq!(
        unsafe { mux_read_pane_copy_settings(rig.c, rig.now_ms, 99, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_read_pane_copy_bytes() {
    let mut rig = DualRig::new();
    rig.setup_copy_mode();
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_read_pane_copy_bytes(e, 0, MUX_PANE_COPY_BYTES_SEARCH_TEXT, o, c, l) }
        },
        true,
    );
    let mut len = 0usize;
    // SAFETY: invalid field returns bad argument.
    assert_eq!(
        unsafe { mux_read_pane_copy_bytes(rig.c, 0, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_BAD_ARGUMENT
    );
    // SAFETY: unknown pane returns absent.
    assert_eq!(
        unsafe {
            mux_read_pane_copy_bytes(
                rig.c,
                99,
                MUX_PANE_COPY_BYTES_SEARCH_TEXT,
                ptr::null_mut(),
                0,
                &raw mut len,
            )
        },
        MUX_ABSENT
    );
}

#[test]
fn misuse_build_client_prompt_view() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_out_mut_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_build_client_prompt_view(e, 100, 0, 80, o) }
    });
    let mut out = MuxPromptView::default();
    // SAFETY: no active prompt returns absent.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut out) },
        MUX_ABSENT
    );
    // SAFETY: unknown client returns absent.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 99, 80, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_build_pane_prompt_view() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_out_mut_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_build_pane_prompt_view(e, 100, 0, 80, 24, o) }
    });
    let mut out = MuxPromptView::default();
    // SAFETY: no pane prompt returns absent.
    assert_eq!(
        unsafe { mux_build_pane_prompt_view(rig.c, rig.now_ms, 0, 80, 24, &raw mut out) },
        MUX_ABSENT
    );
    // SAFETY: unknown pane returns absent.
    assert_eq!(
        unsafe { mux_build_pane_prompt_view(rig.c, rig.now_ms, 99, 80, 24, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_prompt_view_label() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let mut len = 0usize;
    // SAFETY: no prompt view built yet.
    assert_eq!(
        unsafe { mux_prompt_view_label(rig.c, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_prompt_view_label(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_prompt_view_text() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    rig.type_ascii(0, b"abc");
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_prompt_view_text(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_prompt_view_rendered() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    rig.type_ascii(0, b"abc");
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_prompt_view_rendered(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_prompt_view_spans() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_prompt_view_spans(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_prompt_view_span_text() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_prompt_view_span_text(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_prompt_view_span_links() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    let mut len = 0usize;
    // SAFETY: absent before build.
    assert_eq!(
        unsafe { mux_prompt_view_span_links(rig.c, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    let mut cpv = MuxPromptView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 80, &raw mut cpv) },
        MUX_OK
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_prompt_view_span_links(e, o, c, l) }
        },
        false,
    );
}

#[test]
fn misuse_build_pane_tree_view() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_out_mut_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_build_pane_tree_view(e, 100, 0, 80, 24, o) }
    });
    let mut out = MuxTreeView::default();
    // SAFETY: pane not in tree mode -> absent.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 0, 80, 24, &raw mut out) },
        MUX_ABSENT
    );
    // SAFETY: unknown pane -> absent.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 99, 80, 24, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_tree_view_rows() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut len = 0usize;
    // SAFETY: absent before build.
    assert_eq!(
        unsafe { mux_tree_view_rows(rig.c, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_rows(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_row_spans() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range row index.
    assert_eq!(
        unsafe { mux_tree_view_row_spans(rig.c, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_row_spans(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_row_text() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range row index.
    assert_eq!(
        unsafe { mux_tree_view_row_text(rig.c, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_row_text(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_row_links() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range row index.
    assert_eq!(
        unsafe { mux_tree_view_row_links(rig.c, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_row_links(e, 0, o, c, l) }
        },
        false,
    );
}

#[test]
fn misuse_tree_view_filter() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut len = 0usize;
    // SAFETY: absent before build.
    assert_eq!(
        unsafe { mux_tree_view_filter(rig.c, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_filter(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_search() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut len = 0usize;
    // SAFETY: absent before build.
    assert_eq!(
        unsafe { mux_tree_view_search(rig.c, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_search(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_preview_title() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_preview_title(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_preview_slots() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_preview_slots(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_preview_slot_label_spans() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range slot index.
    assert_eq!(
        unsafe {
            mux_tree_view_preview_slot_label_spans(rig.c, 99, ptr::null_mut(), 0, &raw mut len)
        },
        MUX_ABSENT
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_preview_slot_label_spans(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_preview_slot_label_text() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range slot index.
    assert_eq!(
        unsafe {
            mux_tree_view_preview_slot_label_text(rig.c, 99, ptr::null_mut(), 0, &raw mut len)
        },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_preview_slot_label_text(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_preview_slot_label_links() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range slot index.
    assert_eq!(
        unsafe {
            mux_tree_view_preview_slot_label_links(rig.c, 99, ptr::null_mut(), 0, &raw mut len)
        },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_preview_slot_label_links(e, 0, o, c, l) }
        },
        false,
    );
}

#[test]
fn misuse_tree_view_preview_lines() {
    let mut rig = DualRig::new();
    rig.setup_tree_info_lines();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_preview_lines(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_preview_line_spans() {
    let mut rig = DualRig::new();
    rig.setup_tree_info_lines();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index.
    assert_eq!(
        unsafe { mux_tree_view_preview_line_spans(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_preview_line_spans(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_preview_line_text() {
    let mut rig = DualRig::new();
    rig.setup_tree_info_lines();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index.
    assert_eq!(
        unsafe { mux_tree_view_preview_line_text(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_preview_line_text(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_preview_line_links() {
    let mut rig = DualRig::new();
    rig.setup_tree_info_lines();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index.
    assert_eq!(
        unsafe { mux_tree_view_preview_line_links(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_preview_line_links(e, 0, o, c, l) }
        },
        false,
    );
}

#[test]
fn misuse_tree_view_help_lines() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut len = 0usize;
    // SAFETY: absent before build.
    assert_eq!(
        unsafe { mux_tree_view_help_lines(rig.c, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_help_lines(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_help_line_spans() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index.
    assert_eq!(
        unsafe { mux_tree_view_help_line_spans(rig.c, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_help_line_spans(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_help_line_text() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index.
    assert_eq!(
        unsafe { mux_tree_view_help_line_text(rig.c, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_help_line_text(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_tree_view_help_line_links() {
    let mut rig = DualRig::new();
    let tp = rig.setup_tree_with_links();
    let mut ctv = MuxTreeView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, tp, 100, 45, &raw mut ctv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index.
    assert_eq!(
        unsafe { mux_tree_view_help_line_links(rig.c, 999, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_tree_view_help_line_links(e, 0, o, c, l) }
        },
        false,
    );
}

#[test]
fn misuse_build_pane_switch_view() {
    let mut rig = DualRig::new();
    rig.setup_basic();
    check_out_mut_misuse(rig.c, |e, o| {
        // SAFETY: testing FFI error paths.
        unsafe { mux_build_pane_switch_view(e, 100, 0, 80, 24, o) }
    });
    let mut out = MuxSwitchView::default();
    // SAFETY: pane not in switch mode -> absent.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 80, 24, &raw mut out) },
        MUX_ABSENT
    );
    // SAFETY: unknown pane -> absent.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 99, 80, 24, &raw mut out) },
        MUX_ABSENT
    );
}

#[test]
fn misuse_switch_view_filter() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut len = 0usize;
    // SAFETY: absent before build.
    assert_eq!(
        unsafe { mux_switch_view_filter(rig.c, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_switch_view_filter(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_switch_view_rows() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_switch_view_rows(e, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_switch_view_row_spans() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index.
    assert_eq!(
        unsafe { mux_switch_view_row_spans(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_slice_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_switch_view_row_spans(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_switch_view_row_text() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index.
    assert_eq!(
        unsafe { mux_switch_view_row_text(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_switch_view_row_text(e, 0, o, c, l) }
        },
        true,
    );
}

#[test]
fn misuse_switch_view_row_links() {
    let mut rig = DualRig::new();
    rig.setup_switch();
    let mut csv = MuxSwitchView::default();
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(rig.c, rig.now_ms, 0, 100, 45, &raw mut csv) },
        MUX_OK
    );
    let mut len = 0usize;
    // SAFETY: out-of-range index.
    assert_eq!(
        unsafe { mux_switch_view_row_links(rig.c, 99, ptr::null_mut(), 0, &raw mut len) },
        MUX_ABSENT
    );
    check_bytes_misuse(
        rig.c,
        |e, o, c, l| {
            // SAFETY: testing FFI error paths.
            unsafe { mux_switch_view_row_links(e, 0, o, c, l) }
        },
        false,
    );
}
