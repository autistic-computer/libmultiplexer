#![expect(
    unsafe_code,
    reason = "exercises the exported C ABI functions and checks parity against the Rust engine"
)]

use std::ptr;

use multiplexer_engine::{
    CLIPBOARD_SELECTION_BYTES_MAX, ClientKind, ClientPeer, ClientViewBuffer, CompletionOutcome,
    Engine, EngineStartup, ExpandError, FORMAT_JOB_OUTPUT_BYTES_MAX, FormatTarget, Input,
    JobOutputMode, KeyCode, KeyParse, MouseEncoding, MouseEventKind, MouseModifiers, Output,
    PANE_FACTS_TOTAL_BYTES_MAX, PaneFact, PaneFactAnswer, PaneFactAnswerValue, PaneFactQueryKind,
    PaneFactQueryKindRef, PaneFactQueryRef, PaneHistory, PaneSearchCase, PaneSearchMatch,
    PromptViewBuffer, RawMouseEvent, ReplyKind, RequestId, RequestKind, StatusDrawBuffer,
    SwitchViewBuffer, TerminalFeatures, TreeViewBuffer,
};
use multiplexer_ffi::{
    MuxBytes, MuxCaller, MuxClientConnect, MuxClientDetails, MuxClientView, MuxEngine,
    MuxFormatTarget, MuxLimits, MuxMouseEvent, MuxOutputCounters, MuxPaneFact, MuxPaneFactAnswer,
    MuxPaneFactQuery, MuxPaneFacts, MuxPaneHistory, MuxPaneMode, MuxPaneRect, MuxPromptView,
    MuxReply, MuxRequest, MuxRequestHeadroom, MuxSessionInfo, MuxSessionLink, MuxStartup,
    MuxSwitchView, MuxSwitchViewRow, MuxTreePreviewSlot, MuxTreeView, MuxTreeViewRow,
    MuxViewDisplayPaneEntry, MuxViewDisplayPanes, MuxViewMenu, MuxViewMenuRow, MuxViewPane,
    MuxViewPopup, MuxViewRange, MuxViewSpan, MuxViewStatusLine, MuxWindowInfo,
    mux_build_client_prompt_view, mux_build_client_view, mux_build_client_view_with_facts,
    mux_build_pane_prompt_view, mux_build_pane_switch_view, mux_build_pane_tree_view,
    mux_build_pane_tree_view_with_facts, mux_complete_copy_mode, mux_complete_job,
    mux_complete_pane_facts, mux_complete_popup_opened, mux_complete_started,
    mux_engine_create_with_startup, mux_engine_free, mux_expand_format, mux_next_reply,
    mux_next_request, mux_parse_key, mux_prompt_view_label, mux_prompt_view_ranges,
    mux_read_client_details, mux_read_client_info, mux_read_client_key_table,
    mux_read_client_message, mux_read_client_name, mux_read_client_tty, mux_read_output_counters,
    mux_read_pane_clock_settings, mux_read_pane_copy_bytes, mux_read_pane_copy_settings,
    mux_read_pane_fact_bytes, mux_read_pane_facts, mux_read_pane_mode, mux_read_pane_start_command,
    mux_read_pane_tabs, mux_read_request_headroom, mux_read_session_group, mux_read_session_info,
    mux_read_session_links, mux_read_session_name, mux_read_window_info, mux_read_window_name,
    mux_read_window_panes, mux_submit_client_connect, mux_submit_client_disconnect,
    mux_submit_command, mux_submit_job_output, mux_submit_key, mux_submit_mouse,
    mux_submit_pane_activity, mux_submit_pane_bell, mux_submit_pane_fact,
    mux_submit_pane_set_clipboard_selection, mux_switch_view_row_links, mux_switch_view_row_ranges,
    mux_switch_view_row_spans, mux_switch_view_row_text, mux_switch_view_rows,
    mux_tree_view_help_line_links, mux_tree_view_help_line_ranges, mux_tree_view_help_line_spans,
    mux_tree_view_help_line_text, mux_tree_view_help_lines, mux_tree_view_missing_facts,
    mux_tree_view_preview_line_links, mux_tree_view_preview_line_ranges,
    mux_tree_view_preview_line_spans, mux_tree_view_preview_line_text, mux_tree_view_preview_lines,
    mux_tree_view_preview_slot_label_links, mux_tree_view_preview_slot_label_ranges,
    mux_tree_view_preview_slot_label_spans, mux_tree_view_preview_slot_label_text,
    mux_tree_view_preview_slots, mux_tree_view_row_links, mux_tree_view_row_ranges,
    mux_tree_view_row_spans, mux_tree_view_row_text, mux_tree_view_rows,
    mux_view_display_panes_entries, mux_view_display_panes_entry_format_links,
    mux_view_display_panes_entry_format_ranges, mux_view_display_panes_entry_format_spans,
    mux_view_display_panes_entry_format_text, mux_view_display_panes_info, mux_view_menu_info,
    mux_view_menu_row_links, mux_view_menu_row_ranges, mux_view_menu_row_spans,
    mux_view_menu_row_text, mux_view_menu_rows, mux_view_menu_title_ranges, mux_view_missing_facts,
    mux_view_override_ranges, mux_view_pane_status_links, mux_view_pane_status_ranges,
    mux_view_pane_status_spans, mux_view_pane_status_text, mux_view_panes, mux_view_popup_info,
    mux_view_popup_title_ranges, mux_view_status_line_info, mux_view_status_line_links,
    mux_view_status_line_ranges, mux_view_status_line_spans, mux_view_status_line_text,
};
use multiplexer_state::{ClientId, Limits, LinkAlertFlags, PaneFlags, PaneId, SessionId, WindowId};

const MUX_OK: i32 = 0;
const MUX_ABSENT: i32 = 1;
const MUX_BAD_ARGUMENT: i32 = -1;
const MUX_TOO_SMALL: i32 = -4;
const MUX_TOO_LARGE: i32 = -5;
const MUX_NEED_FACTS: i32 = -201;

const MUX_CLIENT_TERMINAL: u32 = 1;
const MUX_CLIENT_CONTROL: u32 = 2;
const MUX_CLIENT_PEER_SERVER_OWNER: u32 = 1;
const MUX_REQUEST_START_PANE: u32 = 1;
const MUX_REQUEST_RUN_JOB: u32 = 6;
const MUX_REQUEST_COPY_MODE_ACTION: u32 = 17;
const MUX_REQUEST_QUERY_PANE_FACTS: u32 = 32;
const MUX_REQUEST_OPEN_POPUP: u32 = 33;
const MUX_JOB_OUTPUT_STREAM: u32 = 2;
const MUX_REPLY_OK: u32 = 1;
const MUX_REPLY_ERROR: u32 = 3;
const MUX_REPLY_CLIENT_CONNECTED: u32 = 5;

const MUX_PANE_FACT_HISTORY: u32 = 9;
const MUX_PANE_FACT_FLAG_SB_AUTO_VISIBLE: u32 = 1 << 16;
const MUX_PANE_FACT_FLAG_SB_AUTO_HOVER: u32 = 1 << 17;

const MUX_FACT_QUERY_HISTORY_ALL_BYTES: u32 = 1;
const MUX_FACT_QUERY_PANE_SEARCH: u32 = 5;
const MUX_FACT_ANSWER_BYTES: u32 = 2;
const MUX_FACT_ANSWER_SEARCH: u32 = 3;
const MUX_SEARCH_MATCH_GLOB: u32 = 1;
const MUX_SEARCH_CASE_SENSITIVE: u32 = 1;

const MUX_MOUSE_EVENT_DOWN: u32 = 1;
const MUX_MOUSE_EVENT_UP: u32 = 2;
const MUX_MOUSE_EVENT_DRAG: u32 = 3;
const MUX_MOUSE_EVENT_MOVE: u32 = 4;
const MUX_MOUSE_BUTTON_1: u32 = 1;
const MUX_MOUSE_ENCODING_SGR: u32 = 1;

const MUX_COPY_CMD_MOUSE_DRAG_START: u32 = 100;
const MUX_COPY_CMD_MOUSE_DRAG_UPDATE: u32 = 101;
const MUX_COPY_CMD_MOUSE_DRAG_RELEASE: u32 = 102;

const MUX_LINK_FLAG_ACTIVITY: u32 = 1 << 0;
const MUX_LINK_FLAG_BELL: u32 = 1 << 1;

const MUX_PANE_FLAG_OVER_ZOOM: u32 = 1 << 6;
const MUX_PANE_FLAG_SAVED_FLOATING_GEOM: u32 = 1 << 7;

const MUX_TREE_FLAG_HIDE_PREVIEW_THIS_PANE: u32 = 1 << 12;
const MUX_TREE_FLAG_PREVIEW_STATUS_TOP: u32 = 1 << 13;

fn mux_bytes(bytes: &[u8]) -> MuxBytes {
    MuxBytes {
        data: bytes.as_ptr(),
        len: bytes.len(),
    }
}

fn zero_reply() -> MuxReply {
    MuxReply {
        command_id: 0,
        has_command_id: 0,
        kind: 0,
        line_count: 0,
        client_id: 0,
        exit_status: 0,
    }
}

fn zero_pane_rect() -> MuxPaneRect {
    MuxPaneRect {
        id: 0,
        window_id: 0,
        index: 0,
        x: 0,
        y: 0,
        width: 0,
        height: 0,
        pid: 0,
        flags: 0,
        full_x: 0,
        full_y: 0,
        full_width: 0,
        full_height: 0,
        active_point: 0,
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
        key_modes: multiplexer_ffi::MuxPaneKeyModes::default(),
        cursor: multiplexer_ffi::MuxPaneCursor::default(),
        history: MuxPaneHistory::default(),
        progress_bar: multiplexer_ffi::MuxPaneProgressBar::default(),
        colours: multiplexer_ffi::MuxPaneColours::default(),
        scroll_region: multiplexer_ffi::MuxPaneScrollRegion::default(),
        output: multiplexer_ffi::MuxPaneOutput::default(),
    }
}

fn decode_records(buf: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut off = 0_usize;
    while off < buf.len() {
        let len = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
        off += 4;
        out.push(buf[off..off + len].to_vec());
        off += len;
    }
    out
}

fn assert_ranges_match(label: &str, draw: &StatusDrawBuffer, actual: &[MuxViewRange]) {
    let expected = draw.ranges();
    assert_eq!(actual.len(), expected.len(), "{label}: range count");
    for (idx, (c_r, r_r)) in actual.iter().zip(expected.iter()).enumerate() {
        assert_eq!(c_r.start, r_r.start, "{label}[{idx}].start");
        assert_eq!(c_r.end, r_r.end, "{label}[{idx}].end");
    }
}

fn assert_fill_match(label: &str, draw: &StatusDrawBuffer, has_fill: u32, fill_colour: i32) {
    if let Some(colour) = draw.fill() {
        assert_eq!(has_fill, 1, "{label}: has_fill");
        assert_eq!(fill_colour, colour.raw(), "{label}: fill_colour");
    } else {
        assert_eq!(has_fill, 0, "{label}: has_fill");
        assert_eq!(fill_colour, 0, "{label}: fill_colour");
    }
}

struct Pair {
    c: *mut MuxEngine,
    r: Engine,
    out: Output,
    now_ms: u64,
    next_pid: u32,
}

impl Drop for Pair {
    fn drop(&mut self) {
        // SAFETY: `self.c` was created by `mux_engine_create_with_startup` and owned by `Pair`.
        unsafe { mux_engine_free(self.c) };
    }
}

impl Pair {
    fn new() -> Self {
        let limits = Limits {
            sessions: 8,
            windows: 16,
            links: 32,
            panes: 32,
            panes_per_window: 8,
            queue_depth: 32,
        };
        let c_limits = MuxLimits {
            sessions: limits.sessions,
            windows: limits.windows,
            links: limits.links,
            panes: limits.panes,
            panes_per_window: limits.panes_per_window,
            queue_depth: limits.queue_depth,
        };
        let startup = EngineStartup {
            shell: b"/bin/sh".to_vec(),
            editor: Some(b"vi".to_vec()),
            time_zone: Some(b"UTC0".to_vec()),
            global_environment: Vec::new(),
        };
        let c_startup = MuxStartup {
            shell: mux_bytes(&startup.shell),
            editor: mux_bytes(b"vi"),
            time_zone: mux_bytes(b"UTC0"),
            global_environment: ptr::null(),
            global_environment_count: 0,
            has_shell: 1,
            has_editor: 1,
            has_time_zone: 1,
            pad: 0,
        };
        let mut c = ptr::null_mut();
        // SAFETY: initialized structs and valid out pointer.
        let rc = unsafe {
            mux_engine_create_with_startup(
                &raw const c_limits,
                &raw const c_startup,
                ptr::null(),
                &raw mut c,
            )
        };
        assert_eq!(rc, MUX_OK);
        let r = Engine::try_new_with_startup(limits, &startup).unwrap();
        Self {
            c,
            r,
            out: Output::new(),
            now_ms: 1_700_000_000_000,
            next_pid: 1000,
        }
    }

    fn drain_basic(&mut self) {
        let mut req = MuxRequest::default();
        let mut buf = vec![0u8; 128 * 1024];
        let mut len = 0usize;
        for _ in 0..64 {
            // SAFETY: valid buffers.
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
                let pid = self.next_pid;
                self.next_pid += 1;
                // SAFETY: `self.c` is live.
                assert_eq!(
                    unsafe { mux_complete_started(self.c, self.now_ms, req.id, pid) },
                    MUX_OK
                );
            } else if req.kind == MUX_REQUEST_OPEN_POPUP {
                // SAFETY: `self.c` is live.
                assert_eq!(
                    unsafe { mux_complete_popup_opened(self.c, self.now_ms, req.id) },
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
                    unsafe { mux_complete_copy_mode(self.c, self.now_ms, req.id, &raw const done) },
                    MUX_OK
                );
            }
        }
        let mut rep = zero_reply();
        for _ in 0..64 {
            // SAFETY: valid buffers.
            let rc = unsafe {
                mux_next_reply(
                    self.c,
                    &raw mut rep,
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

        let mut rust_pid = self.next_pid;
        for _ in 0..64 {
            let pending: Vec<_> = self.out.requests().to_vec();
            self.out.clear();
            if pending.is_empty() {
                break;
            }
            for item in pending {
                match item.kind {
                    RequestKind::StartPane { .. } => {
                        rust_pid += 1;
                        self.r.submit(
                            self.now_ms,
                            Input::Completion {
                                request: item.id,
                                outcome: CompletionOutcome::Started { pid: rust_pid },
                            },
                            &mut self.out,
                        );
                    }
                    RequestKind::OpenPopup { .. } => {
                        self.r.submit(
                            self.now_ms,
                            Input::Completion {
                                request: item.id,
                                outcome: CompletionOutcome::PopupOpened,
                            },
                            &mut self.out,
                        );
                    }
                    RequestKind::CopyModeAction { .. } => {
                        self.r.submit(
                            self.now_ms,
                            Input::Completion {
                                request: item.id,
                                outcome: CompletionOutcome::CopyModeDone {
                                    exited: false,
                                    copied: None,
                                    pipe_command: None,
                                },
                            },
                            &mut self.out,
                        );
                    }
                    _ => {}
                }
            }
        }
        self.out.clear();
    }

    fn cmd(&mut self, client: Option<u32>, argv: &[&[u8]]) {
        self.now_ms += 10;
        let c_args: Vec<MuxBytes> = argv.iter().map(|s| mux_bytes(s)).collect();
        let caller = MuxCaller {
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
        // SAFETY: `self.c` is live.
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
        self.r.submit(
            self.now_ms,
            Input::Command {
                client: client.map(ClientId::new),
                caller: multiplexer_engine::Caller::empty(),
                arguments: argv,
            },
            &mut self.out,
        );
        self.drain_basic();
    }

    fn connect(&mut self, name: &[u8], session: Option<u32>, width: u32, height: u32) {
        self.now_ms += 10;
        let spec = MuxClientConnect {
            name: mux_bytes(name),
            tty: mux_bytes(b"/dev/pts/0"),
            peer_user: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
            kind: MUX_CLIENT_TERMINAL,
            has_session: u32::from(session.is_some()),
            session_id: session.unwrap_or(0),
            width,
            height,
            features: 1 | (1 << 5),
            peer_kind: MUX_CLIENT_PEER_SERVER_OWNER,
            peer_uid: 0,
            has_peer_gid: 0,
            peer_gid: 0,
            has_peer_user: 0,
            pad: 0,
        };
        // SAFETY: `self.c` is live.
        assert_eq!(
            unsafe { mux_submit_client_connect(self.c, self.now_ms, &raw const spec) },
            MUX_OK
        );
        self.r.submit(
            self.now_ms,
            Input::ClientConnected {
                name,
                tty: b"/dev/pts/0",
                kind: ClientKind::Terminal,
                session: session.map(SessionId::new),
                width,
                height,
                features: TerminalFeatures::UTF8.union(TerminalFeatures::HYPERLINKS),
                peer: ClientPeer::ServerOwner,
            },
            &mut self.out,
        );
        self.drain_basic();
    }

    fn key(&mut self, client_id: u32, name: &[u8]) {
        self.now_ms += 10;
        let mut raw = 0u64;
        // SAFETY: valid slice.
        assert_eq!(
            unsafe { mux_parse_key(name.as_ptr(), name.len(), &raw mut raw) },
            MUX_OK
        );
        // SAFETY: `self.c` is live.
        assert_eq!(
            unsafe { mux_submit_key(self.c, self.now_ms, client_id, raw) },
            MUX_OK
        );
        let KeyParse::Key(rk) = KeyCode::parse(name) else {
            panic!("bad key name");
        };
        self.r.submit(
            self.now_ms,
            Input::KeyInput {
                client: ClientId::new(client_id),
                key: rk,
            },
            &mut self.out,
        );
        self.drain_basic();
    }
}

#[test]
fn pane_start_command_and_scrollbar_facts() {
    let mut p = Pair::new();
    p.cmd(
        None,
        &[
            b"new-session",
            b"-d",
            b"-s",
            b"work",
            b"-x",
            b"80",
            b"-y",
            b"24",
        ],
    );
    p.connect(b"term0", Some(0), 80, 24);
    p.cmd(
        None,
        &[
            b"split-window",
            b"-h",
            b"-t",
            b"work:0",
            b"/bin/echo",
            b"hello",
            b"world",
        ],
    );

    let mut pf = MuxPaneFacts::default();
    // SAFETY: `p.c` is live.
    assert_eq!(unsafe { mux_read_pane_facts(p.c, 1, &raw mut pf) }, MUX_OK);
    let r_meta = p.r.pane_meta(PaneId::new(1)).unwrap();
    assert_eq!(pf.start_command_count as usize, r_meta.start_command.len());
    assert_eq!(pf.start_command_count, 3);

    let mut needed = 0usize;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_read_pane_start_command(p.c, 1, ptr::null_mut(), 0, &raw mut needed) },
        MUX_TOO_SMALL
    );
    let mut buf = vec![0u8; needed];
    let mut got = 0usize;
    // SAFETY: valid buffer.
    assert_eq!(
        unsafe { mux_read_pane_start_command(p.c, 1, buf.as_mut_ptr(), buf.len(), &raw mut got) },
        MUX_OK
    );
    assert_eq!(got, needed);
    assert_eq!(
        decode_records(&buf),
        vec![b"/bin/echo".to_vec(), b"hello".to_vec(), b"world".to_vec()]
    );
    // SAFETY: missing pane id.
    assert_eq!(
        unsafe { mux_read_pane_start_command(p.c, 999, buf.as_mut_ptr(), buf.len(), &raw mut got) },
        MUX_ABSENT
    );
    // SAFETY: null len pointer.
    assert_eq!(
        unsafe {
            mux_read_pane_start_command(p.c, 1, buf.as_mut_ptr(), buf.len(), ptr::null_mut())
        },
        MUX_BAD_ARGUMENT
    );

    p.cmd(None, &[b"set-option", b"-g", b"mouse", b"on"]);
    p.cmd(
        None,
        &[b"set-option", b"-gw", b"pane-scrollbars", b"auto-hide"],
    );
    p.cmd(
        None,
        &[b"set-option", b"-gw", b"pane-scrollbars-position", b"right"],
    );
    p.now_ms += 10;
    let hist = MuxPaneFact {
        kind: MUX_PANE_FACT_HISTORY,
        history: MuxPaneHistory {
            size: 200,
            copy_offset: 50,
            copy_size: 200,
            in_copy: 1,
            bytes: 1000,
            added: 0,
            collected: 0,
            generation: 1,
            pad: 0,
        },
        ..zero_pane_fact()
    };
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_pane_fact(p.c, p.now_ms, 0, &raw const hist) },
        MUX_OK
    );
    p.r.submit(
        p.now_ms,
        Input::PaneFact {
            pane: PaneId::new(0),
            fact: PaneFact::History(PaneHistory {
                size: 200,
                copy_offset: 50,
                copy_size: 200,
                in_copy: true,
                bytes: 1000,
                added: 0,
                collected: 0,
                generation: 1,
            }),
        },
        &mut p.out,
    );
    p.drain_basic();
    p.cmd(Some(0), &[b"copy-mode", b"-t", b"%0"]);

    let mut cv = MuxClientView::default();
    let mut r_cv = ClientViewBuffer::new();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv) },
        MUX_OK
    );
    p.r.build_client_view(ClientId::new(0), p.now_ms, &mut r_cv)
        .unwrap();
    let mut wpanes = [zero_pane_rect(); 8];
    let mut wp_len = 0usize;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe {
            mux_read_window_panes(p.c, 0, wpanes.as_mut_ptr(), wpanes.len(), &raw mut wp_len)
        },
        MUX_OK
    );
    let pr = wpanes[..wp_len].iter().find(|r| r.id == 0).unwrap();
    let sb_x = u32::try_from(pr.x).unwrap() + pr.width - 1;
    let sb_y = u32::try_from(pr.y).unwrap() + 1;
    p.now_ms += 10;
    let ev = MuxMouseEvent {
        x: sb_x,
        y: sb_y,
        kind: MUX_MOUSE_EVENT_MOVE,
        button: 0,
        has_button: 0,
        modifiers: 0,
        encoding: MUX_MOUSE_ENCODING_SGR,
    };
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_mouse(p.c, p.now_ms, 0, &raw const ev) },
        MUX_OK
    );
    p.r.submit(
        p.now_ms,
        Input::Mouse {
            client: ClientId::new(0),
            event: RawMouseEvent {
                x: sb_x,
                y: sb_y,
                kind: MouseEventKind::Move,
                modifiers: MouseModifiers::NONE,
                encoding: MouseEncoding::Sgr,
            },
        },
        &mut p.out,
    );
    p.drain_basic();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv) },
        MUX_OK
    );
    p.r.build_client_view(ClientId::new(0), p.now_ms, &mut r_cv)
        .unwrap();

    // SAFETY: `p.c` is live.
    assert_eq!(unsafe { mux_read_pane_facts(p.c, 0, &raw mut pf) }, MUX_OK);
    let r_meta0 = p.r.pane_meta(PaneId::new(0)).unwrap();
    assert_eq!(
        (pf.flags & MUX_PANE_FACT_FLAG_SB_AUTO_VISIBLE) != 0,
        r_meta0.sb_auto_visible
    );
    assert_eq!(
        (pf.flags & MUX_PANE_FACT_FLAG_SB_AUTO_HOVER) != 0,
        r_meta0.sb_auto_hover
    );
    assert!(r_meta0.sb_auto_visible);
    assert!(r_meta0.sb_auto_hover);
    assert_eq!(pf.sb_slider_y, r_meta0.sb_slider_y);
    assert_eq!(pf.sb_slider_h, r_meta0.sb_slider_h);
}

#[test]
fn on_demand_fact_answer_limit_c_and_rust() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);

    let large_val = vec![b'A'; 70_000];
    let target = MuxFormatTarget {
        has_pane: 1,
        pane_id: 0,
        ..MuxFormatTarget::default()
    };
    let ans_large = MuxPaneFactAnswer {
        query: MuxPaneFactQuery {
            kind: MUX_FACT_QUERY_HISTORY_ALL_BYTES,
            pane_id: 0,
            param0: 0,
            param1: 0,
            param2: 0,
            pad: 0,
            pattern: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
        },
        value_kind: MUX_FACT_ANSWER_BYTES,
        has_matched_row: 0,
        matched_row: 0,
        pad: 0,
        bytes: mux_bytes(&large_val),
    };
    let fmt = b"#{history_all_bytes}";
    let mut c_out = vec![0u8; 80_000];
    let mut c_len = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_expand_format(
                p.c,
                p.now_ms,
                &raw const target,
                fmt.as_ptr(),
                fmt.len(),
                &raw const ans_large,
                1,
                c_out.as_mut_ptr(),
                c_out.len(),
                &raw mut c_len,
            )
        },
        MUX_OK
    );
    assert_eq!(c_len, 70_000);
    let r_target = FormatTarget::from_defaults(p.r.state(), None, None, Some(PaneId::new(0)));
    let r_ans_large = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(0),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(&large_val),
    }];
    let mut r_out = Vec::new();
    p.r.expand_format_with_facts(p.now_ms, fmt, r_target, &r_ans_large, &mut r_out)
        .unwrap();
    assert_eq!(r_out, large_val);

    let pat = vec![b'x'; 1_000];
    let exact_bytes = vec![b'B'; PANE_FACTS_TOTAL_BYTES_MAX - pat.len()];
    let over_bytes = vec![b'B'; PANE_FACTS_TOTAL_BYTES_MAX - pat.len() + 1];
    let make_c_pair = |bytes: &[u8]| {
        [
            MuxPaneFactAnswer {
                query: MuxPaneFactQuery {
                    kind: MUX_FACT_QUERY_PANE_SEARCH,
                    pane_id: 0,
                    param0: MUX_SEARCH_MATCH_GLOB,
                    param1: MUX_SEARCH_CASE_SENSITIVE,
                    param2: 0,
                    pad: 0,
                    pattern: mux_bytes(&pat),
                },
                value_kind: MUX_FACT_ANSWER_SEARCH,
                has_matched_row: 1,
                matched_row: 2,
                pad: 0,
                bytes: MuxBytes {
                    data: ptr::null(),
                    len: 0,
                },
            },
            MuxPaneFactAnswer {
                query: MuxPaneFactQuery {
                    kind: MUX_FACT_QUERY_HISTORY_ALL_BYTES,
                    pane_id: 0,
                    param0: 0,
                    param1: 0,
                    param2: 0,
                    pad: 0,
                    pattern: MuxBytes {
                        data: ptr::null(),
                        len: 0,
                    },
                },
                value_kind: MUX_FACT_ANSWER_BYTES,
                has_matched_row: 0,
                matched_row: 0,
                pad: 0,
                bytes: mux_bytes(bytes),
            },
        ]
    };

    let mut big_out = vec![0u8; PANE_FACTS_TOTAL_BYTES_MAX + 32];
    let c_exact = make_c_pair(&exact_bytes);
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_expand_format(
                p.c,
                p.now_ms,
                &raw const target,
                fmt.as_ptr(),
                fmt.len(),
                c_exact.as_ptr(),
                c_exact.len(),
                big_out.as_mut_ptr(),
                big_out.len(),
                &raw mut c_len,
            )
        },
        MUX_OK
    );
    assert_eq!(c_len, exact_bytes.len());

    let c_over = make_c_pair(&over_bytes);
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_expand_format(
                p.c,
                p.now_ms,
                &raw const target,
                fmt.as_ptr(),
                fmt.len(),
                c_over.as_ptr(),
                c_over.len(),
                big_out.as_mut_ptr(),
                big_out.len(),
                &raw mut c_len,
            )
        },
        MUX_TOO_LARGE
    );

    fn make_r_pair<'a>(pat: &'a [u8], bytes: &'a [u8]) -> [PaneFactAnswer<'a>; 2] {
        [
            PaneFactAnswer {
                query: PaneFactQueryRef {
                    pane: PaneId::new(0),
                    kind: PaneFactQueryKindRef::PaneSearch {
                        matching: PaneSearchMatch::Glob,
                        case: PaneSearchCase::Sensitive,
                        pattern: pat,
                    },
                },
                value: PaneFactAnswerValue::Search {
                    matched_row: Some(2),
                },
            },
            PaneFactAnswer {
                query: PaneFactQueryRef {
                    pane: PaneId::new(0),
                    kind: PaneFactQueryKindRef::HistoryAllBytes,
                },
                value: PaneFactAnswerValue::Bytes(bytes),
            },
        ]
    }
    let r_exact = make_r_pair(&pat, &exact_bytes);
    r_out.clear();
    p.r.expand_format_with_facts(p.now_ms, fmt, r_target, &r_exact, &mut r_out)
        .unwrap();
    assert_eq!(r_out.len(), exact_bytes.len());

    let r_over = make_r_pair(&pat, &over_bytes);
    r_out.clear();
    let r_err =
        p.r.expand_format_with_facts(p.now_ms, fmt, r_target, &r_over, &mut r_out)
            .unwrap_err();
    assert!(matches!(r_err, ExpandError::OutputLimit { .. }));

    let run_query_and_complete = |bytes: &[u8], expect_c_rc: i32, expect_r_err: bool| {
        let mut p2 = Pair::new();
        p2.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
        let q_fmt = format!("#{{history_all_bytes}} #{{C:{}}}", "x".repeat(pat.len()));
        let argv = [
            b"display-message".as_slice(),
            b"-p",
            b"-t",
            b"%0",
            q_fmt.as_bytes(),
        ];
        p2.now_ms += 10;
        let c_args: Vec<MuxBytes> = argv.iter().map(|s| mux_bytes(s)).collect();
        // SAFETY: `p2.c` is live.
        assert_eq!(
            unsafe {
                mux_submit_command(p2.c, p2.now_ms, ptr::null(), c_args.as_ptr(), c_args.len())
            },
            MUX_OK
        );
        p2.r.submit(
            p2.now_ms,
            Input::Command {
                client: None,
                caller: multiplexer_engine::Caller::empty(),
                arguments: &argv,
            },
            &mut p2.out,
        );
        let mut req = MuxRequest::default();
        let mut qbuf = vec![0u8; 8192];
        let mut qlen = 0usize;
        let mut c_req_id = 0u64;
        for _ in 0..8 {
            // SAFETY: valid buffers.
            let rc = unsafe {
                mux_next_request(
                    p2.c,
                    &raw mut req,
                    qbuf.as_mut_ptr(),
                    qbuf.len(),
                    &raw mut qlen,
                )
            };
            if rc == MUX_ABSENT {
                break;
            }
            assert_eq!(rc, MUX_OK);
            if req.kind == MUX_REQUEST_QUERY_PANE_FACTS {
                c_req_id = req.id;
                break;
            }
        }
        assert_ne!(c_req_id, 0);
        let r_req_id = p2
            .out
            .requests()
            .iter()
            .find_map(|rq| matches!(rq.kind, RequestKind::QueryPaneFacts { .. }).then_some(rq.id))
            .unwrap();
        p2.out.clear();

        let c_ans = make_c_pair(bytes);
        // SAFETY: `p2.c` is live.
        let c_rc = unsafe {
            mux_complete_pane_facts(p2.c, p2.now_ms, c_req_id, c_ans.as_ptr(), c_ans.len())
        };
        assert_eq!(c_rc, expect_c_rc);
        if c_rc == MUX_OK {
            let mut rep = zero_reply();
            let mut rbuf = vec![0u8; PANE_FACTS_TOTAL_BYTES_MAX + 64];
            let mut rlen = 0usize;
            // SAFETY: valid buffers.
            assert_eq!(
                unsafe {
                    mux_next_reply(
                        p2.c,
                        &raw mut rep,
                        rbuf.as_mut_ptr(),
                        rbuf.len(),
                        &raw mut rlen,
                    )
                },
                MUX_OK
            );
            assert_ne!(rep.kind, MUX_REPLY_ERROR);
        }

        let r_ans = make_r_pair(&pat, bytes);
        p2.r.submit(
            p2.now_ms,
            Input::Completion {
                request: r_req_id,
                outcome: CompletionOutcome::PaneFacts { answers: &r_ans },
            },
            &mut p2.out,
        );
        let has_err = p2
            .out
            .replies()
            .iter()
            .any(|rep| matches!(rep.kind, ReplyKind::Error { .. }));
        assert_eq!(has_err, expect_r_err);
    };

    run_query_and_complete(&exact_bytes, MUX_OK, false);
    run_query_and_complete(&over_bytes, MUX_TOO_LARGE, true);
}

fn start_stream_job(p: &mut Pair) -> (u64, RequestId) {
    p.cmd(
        None,
        &[b"set-option", b"-g", b"status-format[0]", b"#(echo stream)"],
    );
    let mut cv = MuxClientView::default();
    let mut r_cv = ClientViewBuffer::new();
    p.out.clear();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv) },
        MUX_OK
    );
    p.r.build_client_view_with_output(ClientId::new(0), p.now_ms, &mut r_cv, &mut p.out)
        .unwrap();
    let mut req = MuxRequest::default();
    let mut buf = vec![0u8; 4096];
    let mut len = 0usize;
    let mut c_id = 0u64;
    for _ in 0..16 {
        // SAFETY: valid buffers.
        let rc = unsafe {
            mux_next_request(p.c, &raw mut req, buf.as_mut_ptr(), buf.len(), &raw mut len)
        };
        if rc == MUX_ABSENT {
            break;
        }
        assert_eq!(rc, MUX_OK);
        if req.kind == MUX_REQUEST_RUN_JOB {
            c_id = req.id;
            break;
        }
    }
    assert_ne!(c_id, 0);
    let r_id = p
        .out
        .requests()
        .iter()
        .find_map(|rq| {
            matches!(
                rq.kind,
                RequestKind::RunJob {
                    output_mode: JobOutputMode::Stream,
                    ..
                }
            )
            .then_some(rq.id)
        })
        .unwrap();
    p.out.clear();
    (c_id, r_id)
}

#[test]
fn format_job_output_and_completion_limits_c_and_rust() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.connect(b"term0", Some(0), 80, 24);

    let argv = [b"run-shell".as_slice(), b"echo onexit"];
    p.now_ms += 10;
    let c_args: Vec<MuxBytes> = argv.iter().map(|s| mux_bytes(s)).collect();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_command(p.c, p.now_ms, ptr::null(), c_args.as_ptr(), c_args.len()) },
        MUX_OK
    );
    p.r.submit(
        p.now_ms,
        Input::Command {
            client: None,
            caller: multiplexer_engine::Caller::empty(),
            arguments: &argv,
        },
        &mut p.out,
    );
    let mut req = MuxRequest::default();
    let mut buf = vec![0u8; 4096];
    let mut len = 0usize;
    let mut c_onexit = 0u64;
    for _ in 0..8 {
        // SAFETY: valid buffers.
        let rc = unsafe {
            mux_next_request(p.c, &raw mut req, buf.as_mut_ptr(), buf.len(), &raw mut len)
        };
        if rc == MUX_ABSENT {
            break;
        }
        assert_eq!(rc, MUX_OK);
        if req.kind == MUX_REQUEST_RUN_JOB {
            c_onexit = req.id;
            break;
        }
    }
    assert_ne!(c_onexit, 0);
    let r_onexit = p
        .out
        .requests()
        .iter()
        .find_map(|rq| {
            matches!(
                rq.kind,
                RequestKind::RunJob {
                    output_mode: JobOutputMode::OnExit,
                    ..
                }
            )
            .then_some(rq.id)
        })
        .unwrap();
    p.out.clear();

    let chunk_small = b"hi\n";
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe {
            mux_submit_job_output(
                p.c,
                p.now_ms,
                c_onexit,
                chunk_small.as_ptr(),
                chunk_small.len(),
            )
        },
        MUX_BAD_ARGUMENT
    );
    let big_onexit = vec![b'z'; 70_000];
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe {
            mux_complete_job(
                p.c,
                p.now_ms,
                c_onexit,
                0,
                big_onexit.as_ptr(),
                big_onexit.len(),
            )
        },
        MUX_OK
    );
    p.r.submit(
        p.now_ms,
        Input::Completion {
            request: r_onexit,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: &big_onexit,
            },
        },
        &mut p.out,
    );
    assert!(
        !p.out
            .replies()
            .iter()
            .any(|rep| matches!(rep.kind, ReplyKind::Error { .. }))
    );
    p.drain_basic();

    let mut exact = vec![b'a'; FORMAT_JOB_OUTPUT_BYTES_MAX];
    exact[FORMAT_JOB_OUTPUT_BYTES_MAX - 1] = b'\n';
    let over = vec![b'a'; FORMAT_JOB_OUTPUT_BYTES_MAX + 1];

    let (c_stream1, r_stream1) = start_stream_job(&mut p);
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_job_output(p.c, p.now_ms, c_stream1, over.as_ptr(), over.len()) },
        MUX_TOO_LARGE
    );
    p.r.submit(
        p.now_ms,
        Input::JobOutput {
            request: r_stream1,
            data: &over,
        },
        &mut p.out,
    );
    assert!(
        p.out
            .replies()
            .iter()
            .any(|rep| matches!(rep.kind, ReplyKind::Error { .. }))
    );
    p.out.clear();

    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_job_output(p.c, p.now_ms, c_stream1, exact.as_ptr(), exact.len()) },
        MUX_OK
    );
    let mut rep = zero_reply();
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe { mux_next_reply(p.c, &raw mut rep, buf.as_mut_ptr(), buf.len(), &raw mut len) },
        MUX_OK
    );
    assert_eq!(rep.kind, MUX_REPLY_OK);
    p.r.submit(
        p.now_ms,
        Input::JobOutput {
            request: r_stream1,
            data: &exact,
        },
        &mut p.out,
    );
    assert!(
        !p.out
            .replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
    p.out.clear();

    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_complete_job(p.c, p.now_ms, c_stream1, 0, exact.as_ptr(), exact.len()) },
        MUX_OK
    );
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe { mux_next_reply(p.c, &raw mut rep, buf.as_mut_ptr(), buf.len(), &raw mut len) },
        MUX_ABSENT
    );
    p.r.submit(
        p.now_ms,
        Input::Completion {
            request: r_stream1,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: &exact,
            },
        },
        &mut p.out,
    );
    assert!(
        !p.out
            .replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
    p.out.clear();

    p.cmd(Some(0), &[b"refresh-client", b"-S", b"-t", b"term0"]);
    let (c_stream2, r_stream2) = start_stream_job(&mut p);
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_complete_job(p.c, p.now_ms, c_stream2, 0, over.as_ptr(), over.len()) },
        MUX_TOO_LARGE
    );
    p.r.submit(
        p.now_ms,
        Input::Completion {
            request: r_stream2,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: &over,
            },
        },
        &mut p.out,
    );
    assert!(
        p.out
            .replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
}

#[test]
fn clipboard_selection_limit_c_and_rust() {
    let mut p = Pair::new();
    p.cmd(None, &[b"set-option", b"-s", b"set-clipboard", b"on"]);
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);

    let exact = vec![b'p'; CLIPBOARD_SELECTION_BYTES_MAX];
    let over = vec![b'p'; CLIPBOARD_SELECTION_BYTES_MAX + 1];
    let data = b"clip";

    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe {
            mux_submit_pane_set_clipboard_selection(
                p.c,
                p.now_ms,
                0,
                exact.as_ptr(),
                exact.len(),
                data.as_ptr(),
                data.len(),
            )
        },
        MUX_OK
    );
    let mut rep = zero_reply();
    let mut buf = [0u8; 256];
    let mut len = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe { mux_next_reply(p.c, &raw mut rep, buf.as_mut_ptr(), buf.len(), &raw mut len) },
        MUX_OK
    );
    assert_eq!(rep.kind, MUX_REPLY_OK);

    p.r.submit(
        p.now_ms,
        Input::PaneSetClipboard {
            pane: PaneId::new(0),
            selection: &exact,
            data,
        },
        &mut p.out,
    );
    assert!(
        !p.out
            .replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
    p.out.clear();

    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe {
            mux_submit_pane_set_clipboard_selection(
                p.c,
                p.now_ms,
                0,
                over.as_ptr(),
                over.len(),
                data.as_ptr(),
                data.len(),
            )
        },
        MUX_TOO_LARGE
    );
    p.r.submit(
        p.now_ms,
        Input::PaneSetClipboard {
            pane: PaneId::new(0),
            selection: &over,
            data,
        },
        &mut p.out,
    );
    assert!(
        p.out
            .replies()
            .iter()
            .any(|r| matches!(r.kind, ReplyKind::Error { .. }))
    );
}

#[test]
fn view_missing_facts_and_build_side_effects() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.connect(b"term0", Some(0), 80, 24);
    p.cmd(
        None,
        &[
            b"set-option",
            b"-g",
            b"status-format[0]",
            b"#(echo sidefx) #{C:needle}",
        ],
    );
    p.cmd(Some(0), &[b"refresh-client", b"-S", b"-t", b"term0"]);

    let mut cv = MuxClientView::default();
    let mut r_cv = ClientViewBuffer::new();
    p.out.clear();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv) },
        MUX_NEED_FACTS
    );
    let r_err =
        p.r.build_client_view_with_output_and_facts(
            ClientId::new(0),
            p.now_ms,
            &[],
            &mut r_cv,
            &mut p.out,
        )
        .unwrap_err();
    let multiplexer_engine::ClientViewError::Expand(ExpandError::NeedFacts(r_queries)) = r_err
    else {
        panic!("expected NeedFacts");
    };
    assert_eq!(r_queries.len(), 1);
    assert_eq!(r_queries[0].pane, PaneId::new(0));
    assert!(matches!(
        &r_queries[0].kind,
        PaneFactQueryKind::PaneSearch { pattern, .. } if pattern == b"needle"
    ));

    let mut needed = 0usize;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_view_missing_facts(p.c, ptr::null_mut(), 0, &raw mut needed) },
        MUX_TOO_SMALL
    );
    let mut qbuf = vec![0u8; needed];
    let mut got = 0usize;
    // SAFETY: valid buffer.
    assert_eq!(
        unsafe { mux_view_missing_facts(p.c, qbuf.as_mut_ptr(), qbuf.len(), &raw mut got) },
        MUX_OK
    );
    assert_eq!(got, needed);
    let q_count = u32::from_le_bytes(qbuf[0..4].try_into().unwrap());
    let q_kind = u32::from_le_bytes(qbuf[4..8].try_into().unwrap());
    let q_pane = u32::from_le_bytes(qbuf[8..12].try_into().unwrap());
    let q_pat_len = u32::from_le_bytes(qbuf[24..28].try_into().unwrap()) as usize;
    assert_eq!(q_count, 1);
    assert_eq!(q_kind, MUX_FACT_QUERY_PANE_SEARCH);
    assert_eq!(q_pane, 0);
    assert_eq!(&qbuf[28..28 + q_pat_len], b"needle");

    let mut req = MuxRequest::default();
    let mut rbuf = vec![0u8; 4096];
    let mut rlen = 0usize;
    // SAFETY: NeedFacts discards staged format jobs on both C and Rust.
    assert_eq!(
        unsafe {
            mux_next_request(
                p.c,
                &raw mut req,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        },
        MUX_ABSENT
    );
    assert!(p.out.requests().is_empty());
    p.out.clear();

    let mut absent_len = 0usize;
    // SAFETY: `p.c` is live; unknown client clears previously saved missing queries.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                999,
                ptr::null(),
                0,
                &raw mut cv,
                ptr::null_mut(),
                0,
                &raw mut absent_len,
            )
        },
        MUX_ABSENT
    );
    let mut cleared_len = 0usize;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_view_missing_facts(p.c, ptr::null_mut(), 0, &raw mut cleared_len) },
        MUX_ABSENT
    );

    let mut tiny_qbuf = vec![0u8; needed - 1];
    let mut small_len = 0usize;
    // SAFETY: valid too-small query buffer; `mux_build_client_view_with_facts` must still save
    // the missing query list for `mux_view_missing_facts`.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                0,
                ptr::null(),
                0,
                &raw mut cv,
                tiny_qbuf.as_mut_ptr(),
                tiny_qbuf.len(),
                &raw mut small_len,
            )
        },
        MUX_TOO_SMALL
    );
    assert_eq!(small_len, needed);
    assert!(tiny_qbuf.iter().all(|&b| b == 0));
    let mut panes_len = 0usize;
    // SAFETY: `p.c` is live; view readers other than `mux_view_missing_facts` return MUX_ABSENT.
    assert_eq!(
        unsafe { mux_view_panes(p.c, ptr::null_mut(), 0, &raw mut panes_len) },
        MUX_ABSENT
    );
    let mut saved_qbuf = vec![0u8; needed];
    let mut saved_len = 0usize;
    // SAFETY: valid buffer.
    assert_eq!(
        unsafe {
            mux_view_missing_facts(
                p.c,
                saved_qbuf.as_mut_ptr(),
                saved_qbuf.len(),
                &raw mut saved_len,
            )
        },
        MUX_OK
    );
    assert_eq!(saved_len, needed);
    assert_eq!(saved_qbuf, qbuf);

    let pat = b"needle";
    let ans = MuxPaneFactAnswer {
        query: MuxPaneFactQuery {
            kind: MUX_FACT_QUERY_PANE_SEARCH,
            pane_id: 0,
            param0: MUX_SEARCH_MATCH_GLOB,
            param1: MUX_SEARCH_CASE_SENSITIVE,
            param2: 0,
            pad: 0,
            pattern: mux_bytes(pat),
        },
        value_kind: MUX_FACT_ANSWER_SEARCH,
        has_matched_row: 1,
        matched_row: 4,
        pad: 0,
        bytes: MuxBytes {
            data: ptr::null(),
            len: 0,
        },
    };
    let r_ans = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(0),
            kind: PaneFactQueryKindRef::PaneSearch {
                matching: PaneSearchMatch::Glob,
                case: PaneSearchCase::Sensitive,
                pattern: pat,
            },
        },
        value: PaneFactAnswerValue::Search {
            matched_row: Some(4),
        },
    }];
    let mut missing_len = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                0,
                &raw const ans,
                1,
                &raw mut cv,
                ptr::null_mut(),
                0,
                &raw mut missing_len,
            )
        },
        MUX_OK
    );
    p.r.build_client_view_with_output_and_facts(
        ClientId::new(0),
        p.now_ms,
        &r_ans,
        &mut r_cv,
        &mut p.out,
    )
    .unwrap();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_view_missing_facts(p.c, qbuf.as_mut_ptr(), qbuf.len(), &raw mut got) },
        MUX_ABSENT
    );
    let mut saw_run_job_c = false;
    for _ in 0..8 {
        // SAFETY: valid buffers.
        let rc = unsafe {
            mux_next_request(
                p.c,
                &raw mut req,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        };
        if rc == MUX_ABSENT {
            break;
        }
        assert_eq!(rc, MUX_OK);
        if req.kind == MUX_REQUEST_RUN_JOB {
            saw_run_job_c = true;
        }
    }
    let saw_run_job_r = p
        .out
        .requests()
        .iter()
        .any(|rq| matches!(rq.kind, RequestKind::RunJob { .. }));
    assert!(saw_run_job_c);
    assert!(saw_run_job_r);
    let mut c_det = MuxClientDetails::default();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_read_client_details(p.c, 0, &raw mut c_det) },
        MUX_OK
    );
    let r_det = p.r.client_details(ClientId::new(0)).unwrap();
    assert_eq!(c_det.flags, r_det.flags.bits());
}

#[test]
fn failed_client_view_build_invalidates_earlier_view() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.connect(b"term0", Some(0), 80, 24);

    let mut cv = MuxClientView::default();
    let mut panes = [MuxViewPane::default(); 8];
    let mut len = 0usize;
    let build_ok =
        |p: &mut Pair, cv: &mut MuxClientView, panes: &mut [MuxViewPane], len: &mut usize| {
            // SAFETY: `p.c` is live.
            assert_eq!(
                unsafe { mux_build_client_view(p.c, p.now_ms, 0, cv) },
                MUX_OK
            );
            // SAFETY: valid slice.
            assert_eq!(
                unsafe { mux_view_panes(p.c, panes.as_mut_ptr(), panes.len(), len) },
                MUX_OK
            );
        };
    let assert_cleared = |p: &mut Pair, panes: &mut [MuxViewPane], len: &mut usize| {
        // SAFETY: valid slice.
        assert_eq!(
            unsafe { mux_view_panes(p.c, panes.as_mut_ptr(), panes.len(), len) },
            MUX_ABSENT
        );
    };

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    // SAFETY: null out pointer.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, ptr::null_mut()) },
        MUX_BAD_ARGUMENT
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    let mut raw_bytes = [0u8; size_of::<MuxClientView>() + 16];
    #[expect(
        clippy::cast_ptr_alignment,
        reason = "intentionally constructs a misaligned pointer to verify MUX_BAD_ARGUMENT"
    )]
    let unaligned = raw_bytes
        .as_mut_ptr()
        .wrapping_add(1)
        .cast::<MuxClientView>();
    // SAFETY: intentionally misaligned pointer tested against API guard.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, unaligned) },
        MUX_BAD_ARGUMENT
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    let overlapping_engine = p.c.cast::<MuxClientView>();
    // SAFETY: intentionally overlapping pointer tested against API guard without writing.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, overlapping_engine) },
        MUX_BAD_ARGUMENT
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    let mut missing_len = 0usize;
    // SAFETY: null facts with nonzero count.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                0,
                ptr::null(),
                1,
                &raw mut cv,
                ptr::null_mut(),
                0,
                &raw mut missing_len,
            )
        },
        MUX_BAD_ARGUMENT
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    let bad_fact = MuxPaneFactAnswer {
        query: MuxPaneFactQuery {
            kind: 99,
            pane_id: 0,
            param0: 0,
            param1: 0,
            param2: 0,
            pad: 0,
            pattern: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
        },
        value_kind: 1,
        has_matched_row: 0,
        matched_row: 0,
        pad: 0,
        bytes: MuxBytes {
            data: ptr::null(),
            len: 0,
        },
    };
    // SAFETY: valid pointers with invalid fact kind.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                0,
                &raw const bad_fact,
                1,
                &raw mut cv,
                ptr::null_mut(),
                0,
                &raw mut missing_len,
            )
        },
        MUX_BAD_ARGUMENT
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    // SAFETY: null missing_len pointer.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                0,
                ptr::null(),
                0,
                &raw mut cv,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        },
        MUX_BAD_ARGUMENT
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    let overlap_out = (&raw mut cv).cast::<u8>();
    // SAFETY: missing_out overlaps out.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                0,
                ptr::null(),
                0,
                &raw mut cv,
                overlap_out,
                16,
                &raw mut missing_len,
            )
        },
        MUX_BAD_ARGUMENT
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    // SAFETY: null missing_out with nonzero cap.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                0,
                ptr::null(),
                0,
                &raw mut cv,
                ptr::null_mut(),
                16,
                &raw mut missing_len,
            )
        },
        MUX_BAD_ARGUMENT
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    // SAFETY: absent client id.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 999, &raw mut cv) },
        MUX_ABSENT
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    p.cmd(
        None,
        &[b"set-option", b"-g", b"status-format[0]", b"#{C:need}"],
    );
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv) },
        MUX_NEED_FACTS
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    p.cmd(None, &[b"set-option", b"-g", b"status-format[0]", b"ok"]);
    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    p.cmd(
        None,
        &[b"set-option", b"-g", b"status-format[0]", b"#{C:need}"],
    );
    let mut mbuf = [0u8; 256];
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                0,
                ptr::null(),
                0,
                &raw mut cv,
                mbuf.as_mut_ptr(),
                mbuf.len(),
                &raw mut missing_len,
            )
        },
        MUX_NEED_FACTS
    );
    assert_cleared(&mut p, &mut panes, &mut len);

    p.cmd(None, &[b"set-option", b"-g", b"status-format[0]", b"ok"]);
    build_ok(&mut p, &mut cv, &mut panes, &mut len);
    p.cmd(
        None,
        &[b"set-option", b"-g", b"status-format[0]", b"#{C:need}"],
    );
    // SAFETY: tiny missing_cap forces MUX_TOO_SMALL.
    assert_eq!(
        unsafe {
            mux_build_client_view_with_facts(
                p.c,
                p.now_ms,
                0,
                ptr::null(),
                0,
                &raw mut cv,
                mbuf.as_mut_ptr(),
                4,
                &raw mut missing_len,
            )
        },
        MUX_TOO_SMALL
    );
    assert_cleared(&mut p, &mut panes, &mut len);
}

#[test]
fn fill_and_clickable_ranges_parity() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.connect(b"term0", Some(0), 100, 40);
    p.cmd(
        None,
        &[
            b"set-option",
            b"-gw",
            b"display-panes-format",
            b"#[fill=red,range=user|dp]#{pane_index}#[norange]",
        ],
    );
    p.cmd(
        None,
        &[
            b"set-option",
            b"-gw",
            b"tree-mode-preview-format",
            b"#[fill=blue,range=user|sl]#{window_name}#[norange]",
        ],
    );

    let mut cv = MuxClientView::default();
    let mut r_cv = ClientViewBuffer::new();
    let mut ranges = [MuxViewRange::default(); 32];
    let mut rlen = 0usize;

    p.cmd(
        Some(0),
        &[
            b"display-message",
            b"-c",
            b"term0",
            b"#[fill=red,range=user|ov]msg#[norange]",
        ],
    );
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv) },
        MUX_OK
    );
    p.r.build_client_view(ClientId::new(0), p.now_ms, &mut r_cv)
        .unwrap();
    assert_fill_match(
        "override",
        r_cv.override_draw(),
        cv.override_has_fill,
        cv.override_fill_colour,
    );
    assert_eq!(
        cv.override_range_count as usize,
        r_cv.override_draw().ranges().len()
    );
    assert!(cv.override_range_count > 0);
    // SAFETY: valid slice.
    assert_eq!(
        unsafe { mux_view_override_ranges(p.c, ranges.as_mut_ptr(), ranges.len(), &raw mut rlen) },
        MUX_OK
    );
    assert_ranges_match("override", r_cv.override_draw(), &ranges[..rlen]);

    p.cmd(
        Some(0),
        &[
            b"display-menu",
            b"-c",
            b"term0",
            b"-T",
            b"#[fill=green,range=user|mt]Title#[norange]",
            b"#[fill=yellow,range=user|mr]Item#[norange]",
            b"i",
            b"",
        ],
    );
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv) },
        MUX_OK
    );
    p.r.build_client_view(ClientId::new(0), p.now_ms, &mut r_cv)
        .unwrap();
    let mut c_menu = MuxViewMenu::default();
    let mut c_mrows = [MuxViewMenuRow::default(); 8];
    let mut mrow_len = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(unsafe { mux_view_menu_info(p.c, &raw mut c_menu) }, MUX_OK);
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe { mux_view_menu_rows(p.c, c_mrows.as_mut_ptr(), c_mrows.len(), &raw mut mrow_len) },
        MUX_OK
    );
    let r_menu = r_cv.menu().unwrap();
    assert_fill_match(
        "menu_title",
        r_menu.title(),
        c_menu.title_has_fill,
        c_menu.title_fill_colour,
    );
    assert_eq!(
        c_menu.title_range_count as usize,
        r_menu.title().ranges().len()
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe {
            mux_view_menu_title_ranges(p.c, ranges.as_mut_ptr(), ranges.len(), &raw mut rlen)
        },
        MUX_OK
    );
    assert_ranges_match("menu_title", r_menu.title(), &ranges[..rlen]);
    assert_fill_match(
        "menu_row0",
        r_menu.rows()[0].draw(),
        c_mrows[0].has_fill,
        c_mrows[0].fill_colour,
    );
    assert_eq!(
        c_mrows[0].range_count as usize,
        r_menu.rows()[0].draw().ranges().len()
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe {
            mux_view_menu_row_ranges(p.c, 0, ranges.as_mut_ptr(), ranges.len(), &raw mut rlen)
        },
        MUX_OK
    );
    assert_ranges_match("menu_row0", r_menu.rows()[0].draw(), &ranges[..rlen]);
    p.key(0, b"Escape");

    p.cmd(
        Some(0),
        &[
            b"display-popup",
            b"-c",
            b"term0",
            b"-w",
            b"30",
            b"-h",
            b"8",
            b"-T",
            b"#[fill=cyan,range=user|pt]Pop#[norange]",
            b"cat",
        ],
    );
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv) },
        MUX_OK
    );
    p.r.build_client_view(ClientId::new(0), p.now_ms, &mut r_cv)
        .unwrap();
    let mut c_pop = MuxViewPopup::default();
    // SAFETY: valid pointer.
    assert_eq!(unsafe { mux_view_popup_info(p.c, &raw mut c_pop) }, MUX_OK);
    let r_pop = r_cv.popup().unwrap();
    assert_fill_match(
        "popup_title",
        r_pop.title(),
        c_pop.title_has_fill,
        c_pop.title_fill_colour,
    );
    assert_eq!(
        c_pop.title_range_count as usize,
        r_pop.title().ranges().len()
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe {
            mux_view_popup_title_ranges(p.c, ranges.as_mut_ptr(), ranges.len(), &raw mut rlen)
        },
        MUX_OK
    );
    assert_ranges_match("popup_title", r_pop.title(), &ranges[..rlen]);
    p.cmd(None, &[b"display-popup", b"-C", b"-c", b"term0"]);

    p.cmd(Some(0), &[b"display-panes", b"-t", b"term0"]);
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv) },
        MUX_OK
    );
    p.r.build_client_view(ClientId::new(0), p.now_ms, &mut r_cv)
        .unwrap();
    let mut c_dp = MuxViewDisplayPanes::default();
    let mut c_dpe = [MuxViewDisplayPaneEntry::default(); 8];
    let mut dpe_len = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe { mux_view_display_panes_info(p.c, &raw mut c_dp) },
        MUX_OK
    );
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_view_display_panes_entries(p.c, c_dpe.as_mut_ptr(), c_dpe.len(), &raw mut dpe_len)
        },
        MUX_OK
    );
    let r_dp = r_cv.display_panes().unwrap();
    assert_fill_match(
        "dp_fmt0",
        r_dp.entries()[0].format_draw(),
        c_dpe[0].format_has_fill,
        c_dpe[0].format_fill_colour,
    );
    assert_eq!(
        c_dpe[0].format_range_count as usize,
        r_dp.entries()[0].format_draw().ranges().len()
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe {
            mux_view_display_panes_entry_format_ranges(
                p.c,
                0,
                ranges.as_mut_ptr(),
                ranges.len(),
                &raw mut rlen,
            )
        },
        MUX_OK
    );
    assert_ranges_match("dp_fmt0", r_dp.entries()[0].format_draw(), &ranges[..rlen]);
    p.key(0, b"q");

    p.cmd(
        Some(0),
        &[
            b"command-prompt",
            b"-p",
            b"#[fill=magenta,range=user|pr]go>#[norange]",
            b"set-option -g @p %%",
        ],
    );
    let mut prompt_c = MuxPromptView::default();
    let mut prompt_r = PromptViewBuffer::new();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(p.c, p.now_ms, 0, 100, &raw mut prompt_c) },
        MUX_OK
    );
    assert!(
        p.r.build_client_prompt_view(ClientId::new(0), p.now_ms, 100, &mut prompt_r)
            .unwrap()
    );
    assert_fill_match(
        "prompt",
        prompt_r.draw(),
        prompt_c.has_fill,
        prompt_c.fill_colour,
    );
    assert_eq!(
        prompt_c.range_count as usize,
        prompt_r.draw().ranges().len()
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe { mux_prompt_view_ranges(p.c, ranges.as_mut_ptr(), ranges.len(), &raw mut rlen) },
        MUX_OK
    );
    assert_ranges_match("prompt", prompt_r.draw(), &ranges[..rlen]);
    p.key(0, b"C-c");

    p.cmd(
        Some(0),
        &[
            b"choose-tree",
            b"-t",
            b"%0",
            b"-F",
            b"#[fill=red,range=user|tr]#{session_name}#[norange]",
        ],
    );
    p.key(0, b"F1");
    let mut tree_c = MuxTreeView::default();
    let mut tree_r = TreeViewBuffer::new();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(p.c, p.now_ms, 0, 100, 40, &raw mut tree_c) },
        MUX_OK
    );
    assert!(
        p.r.build_pane_tree_view(PaneId::new(0), p.now_ms, 100, 40, &mut tree_r)
            .unwrap()
    );
    let mut tree_rows_c = [MuxTreeViewRow::default(); 32];
    let mut trows_len = 0usize;
    let mut c_slots = [MuxTreePreviewSlot::default(); 16];
    let mut slots_len = 0usize;
    let mut help_lines_c = [MuxViewStatusLine::default(); 64];
    let mut hlines_len = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_tree_view_rows(
                p.c,
                tree_rows_c.as_mut_ptr(),
                tree_rows_c.len(),
                &raw mut trows_len,
            )
        },
        MUX_OK
    );
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_tree_view_preview_slots(
                p.c,
                c_slots.as_mut_ptr(),
                c_slots.len(),
                &raw mut slots_len,
            )
        },
        MUX_OK
    );
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_tree_view_help_lines(
                p.c,
                help_lines_c.as_mut_ptr(),
                help_lines_c.len(),
                &raw mut hlines_len,
            )
        },
        MUX_OK
    );
    assert_fill_match(
        "tree_row0",
        tree_r.rows()[0].draw(),
        tree_rows_c[0].has_fill,
        tree_rows_c[0].fill_colour,
    );
    assert_eq!(
        tree_rows_c[0].range_count as usize,
        tree_r.rows()[0].draw().ranges().len()
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe {
            mux_tree_view_row_ranges(p.c, 0, ranges.as_mut_ptr(), ranges.len(), &raw mut rlen)
        },
        MUX_OK
    );
    assert_ranges_match("tree_row0", tree_r.rows()[0].draw(), &ranges[..rlen]);

    assert_fill_match(
        "tree_slot0",
        tree_r.preview_slots()[0].label_draw(),
        c_slots[0].label_has_fill,
        c_slots[0].label_fill_colour,
    );
    assert_eq!(
        c_slots[0].label_range_count as usize,
        tree_r.preview_slots()[0].label_draw().ranges().len()
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe {
            mux_tree_view_preview_slot_label_ranges(
                p.c,
                0,
                ranges.as_mut_ptr(),
                ranges.len(),
                &raw mut rlen,
            )
        },
        MUX_OK
    );
    assert_ranges_match(
        "tree_slot0",
        tree_r.preview_slots()[0].label_draw(),
        &ranges[..rlen],
    );

    assert_fill_match(
        "tree_help0",
        &tree_r.help_lines()[0],
        help_lines_c[0].has_fill,
        help_lines_c[0].fill_colour,
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe {
            mux_tree_view_help_line_ranges(p.c, 0, ranges.as_mut_ptr(), ranges.len(), &raw mut rlen)
        },
        MUX_OK
    );
    assert_ranges_match("tree_help0", &tree_r.help_lines()[0], &ranges[..rlen]);

    p.key(0, b"F1");
    p.key(0, b"i");
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(p.c, p.now_ms, 0, 100, 40, &raw mut tree_c) },
        MUX_OK
    );
    assert!(
        p.r.build_pane_tree_view(PaneId::new(0), p.now_ms, 100, 40, &mut tree_r)
            .unwrap()
    );
    let mut preview_lines_c = [MuxViewStatusLine::default(); 64];
    let mut plines_len = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_tree_view_preview_lines(
                p.c,
                preview_lines_c.as_mut_ptr(),
                preview_lines_c.len(),
                &raw mut plines_len,
            )
        },
        MUX_OK
    );
    assert_fill_match(
        "tree_pline0",
        &tree_r.preview_lines()[0],
        preview_lines_c[0].has_fill,
        preview_lines_c[0].fill_colour,
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe {
            mux_tree_view_preview_line_ranges(
                p.c,
                0,
                ranges.as_mut_ptr(),
                ranges.len(),
                &raw mut rlen,
            )
        },
        MUX_OK
    );
    assert_ranges_match("tree_pline0", &tree_r.preview_lines()[0], &ranges[..rlen]);
    p.key(0, b"q");

    p.cmd(Some(0), &[b"switch-mode", b"-t", b"%0"]);
    let mut switch_c = MuxSwitchView::default();
    let mut switch_r = SwitchViewBuffer::new();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(p.c, p.now_ms, 0, 100, 40, &raw mut switch_c) },
        MUX_OK
    );
    assert!(
        p.r.build_pane_switch_view(PaneId::new(0), p.now_ms, 100, 40, &mut switch_r)
            .unwrap()
    );
    let mut switch_rows_c = [MuxSwitchViewRow::default(); 16];
    let mut srows_len = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_switch_view_rows(
                p.c,
                switch_rows_c.as_mut_ptr(),
                switch_rows_c.len(),
                &raw mut srows_len,
            )
        },
        MUX_OK
    );
    assert_fill_match(
        "switch_row0",
        switch_r.rows()[0].draw(),
        switch_rows_c[0].has_fill,
        switch_rows_c[0].fill_colour,
    );
    // SAFETY: valid slice.
    assert_eq!(
        unsafe {
            mux_switch_view_row_ranges(p.c, 0, ranges.as_mut_ptr(), ranges.len(), &raw mut rlen)
        },
        MUX_OK
    );
    assert_ranges_match("switch_row0", switch_r.rows()[0].draw(), &ranges[..rlen]);
}

#[test]
fn tree_view_hide_preview_and_status_top_flags() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.connect(b"term0", Some(0), 100, 40);
    p.cmd(None, &[b"set-option", b"-g", b"status-position", b"top"]);

    p.cmd(Some(0), &[b"choose-tree", b"-h", b"-t", b"%0"]);
    let mut c_tv = MuxTreeView::default();
    let mut r_tv = TreeViewBuffer::new();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(p.c, p.now_ms, 0, 100, 40, &raw mut c_tv) },
        MUX_OK
    );
    assert!(
        p.r.build_pane_tree_view(PaneId::new(0), p.now_ms, 100, 40, &mut r_tv)
            .unwrap()
    );
    assert_eq!(
        (c_tv.flags & MUX_TREE_FLAG_HIDE_PREVIEW_THIS_PANE) != 0,
        r_tv.hide_preview_this_pane()
    );
    assert!(r_tv.hide_preview_this_pane());
    p.key(0, b"q");

    p.cmd(Some(0), &[b"choose-client", b"-t", b"%0"]);
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(p.c, p.now_ms, 0, 100, 40, &raw mut c_tv) },
        MUX_OK
    );
    assert!(
        p.r.build_pane_tree_view(PaneId::new(0), p.now_ms, 100, 40, &mut r_tv)
            .unwrap()
    );
    assert_eq!(
        (c_tv.flags & MUX_TREE_FLAG_PREVIEW_STATUS_TOP) != 0,
        r_tv.preview_client_status_at_top()
    );
    assert!(r_tv.preview_client_status_at_top());
}

#[test]
fn session_links_window_panes_and_client_activity_usec() {
    let mut p = Pair::new();
    p.now_ms = 1_700_000_000_123;
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.cmd(None, &[b"set-option", b"-gw", b"monitor-activity", b"on"]);
    p.cmd(None, &[b"set-option", b"-gw", b"monitor-bell", b"on"]);
    p.cmd(None, &[b"new-window", b"-t", b"work", b"-n", b"bg"]);
    p.cmd(None, &[b"select-window", b"-t", b"work:0"]);
    p.now_ms = 1_700_000_005_345;
    p.connect(b"term0", Some(0), 100, 40);

    let act_ms = p.now_ms;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_pane_activity(p.c, act_ms, 1, act_ms) },
        MUX_OK
    );
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_pane_bell(p.c, act_ms, 1, act_ms) },
        MUX_OK
    );
    p.r.submit(
        act_ms,
        Input::PaneActivity {
            pane: PaneId::new(1),
            last_output_ms: act_ms,
        },
        &mut p.out,
    );
    p.r.submit(
        act_ms,
        Input::PaneBell {
            pane: PaneId::new(1),
            last_output_ms: act_ms,
        },
        &mut p.out,
    );
    p.drain_basic();

    let mut needed = 0usize;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_read_session_links(p.c, 0, ptr::null_mut(), 0, &raw mut needed) },
        MUX_TOO_SMALL
    );
    assert_eq!(needed, 2);
    let mut c_links = [MuxSessionLink {
        index: 0,
        window_id: 0,
        flags: 0,
    }; 4];
    let mut got = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_read_session_links(p.c, 0, c_links.as_mut_ptr(), c_links.len(), &raw mut got)
        },
        MUX_OK
    );
    assert_eq!(got, 2);
    let mut r_links = Vec::new();
    p.r.state()
        .collect_session_links(SessionId::new(0), &mut r_links);
    assert_eq!(r_links.len(), 2);
    for (c_l, r_l) in c_links[..got].iter().zip(r_links.iter()) {
        assert_eq!(c_l.index, r_l.index);
        assert_eq!(c_l.window_id, r_l.window.raw());
        let sf =
            p.r.state()
                .link_alert_flags(SessionId::new(0), r_l.index)
                .unwrap_or(LinkAlertFlags::NONE);
        let af =
            p.r.alerts()
                .window_alert_flags(SessionId::new(0), r_l.index);
        assert_eq!(
            (c_l.flags & MUX_LINK_FLAG_ACTIVITY) != 0,
            sf.contains(LinkAlertFlags::ACTIVITY)
                || af.contains(multiplexer_engine::AlertFlags::ACTIVITY)
        );
        assert_eq!(
            (c_l.flags & MUX_LINK_FLAG_BELL) != 0,
            sf.contains(LinkAlertFlags::BELL) || af.contains(multiplexer_engine::AlertFlags::BELL)
        );
    }
    assert_ne!(c_links[1].flags & MUX_LINK_FLAG_ACTIVITY, 0);
    assert_ne!(c_links[1].flags & MUX_LINK_FLAG_BELL, 0);
    // SAFETY: missing session.
    assert_eq!(
        unsafe {
            mux_read_session_links(p.c, 999, c_links.as_mut_ptr(), c_links.len(), &raw mut got)
        },
        MUX_ABSENT
    );

    p.cmd(None, &[b"split-window", b"-h", b"-t", b"work:0"]);
    p.cmd(
        None,
        &[b"new-pane", b"-t", b"work:0", b"-x", b"20", b"-y", b"6"],
    );
    p.cmd(None, &[b"resize-pane", b"-Z", b"-t", b"%0"]);
    let mut c_panes = [zero_pane_rect(); 8];
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe { mux_read_window_panes(p.c, 0, c_panes.as_mut_ptr(), c_panes.len(), &raw mut got) },
        MUX_OK
    );
    let mut r_pids = Vec::new();
    p.r.state()
        .collect_window_panes(WindowId::new(0), &mut r_pids);
    assert_eq!(got, r_pids.len());
    for (c_p, &r_pid) in c_panes[..got].iter().zip(r_pids.iter()) {
        let d = p.r.state().pane_detail(r_pid).unwrap();
        assert_eq!(c_p.id, d.id.raw());
        assert_eq!(c_p.x, d.raw.x);
        assert_eq!(c_p.y, d.raw.y);
        assert_eq!(c_p.width, d.raw.width);
        assert_eq!(c_p.height, d.raw.height);
        assert_eq!(c_p.full_x, d.full.x);
        assert_eq!(c_p.full_y, d.full.y);
        assert_eq!(c_p.full_width, d.full.width);
        assert_eq!(c_p.full_height, d.full.height);
        assert_eq!(c_p.active_point, d.active_point);
        assert_eq!(
            (c_p.flags & MUX_PANE_FLAG_OVER_ZOOM) != 0,
            d.flags.contains(PaneFlags::OVER_ZOOM)
        );
        assert_eq!(
            (c_p.flags & MUX_PANE_FLAG_SAVED_FLOATING_GEOM) != 0,
            d.flags.contains(PaneFlags::SAVED_FLOATING_GEOM)
        );
    }
    // SAFETY: missing window.
    assert_eq!(
        unsafe {
            mux_read_window_panes(p.c, 999, c_panes.as_mut_ptr(), c_panes.len(), &raw mut got)
        },
        MUX_ABSENT
    );

    let mut c_det = MuxClientDetails::default();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_read_client_details(p.c, 0, &raw mut c_det) },
        MUX_OK
    );
    let r_det = p.r.client_details(ClientId::new(0)).unwrap();
    assert_eq!(c_det.activity_sec, r_det.activity_sec);
    assert_eq!(c_det.activity_usec, r_det.activity_usec);
    assert_eq!(c_det.activity_usec, 355_000);
}

#[test]
fn format_target_buffer_key_table_key_line_and_defaults() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work", b"-n", b"w0"]);
    p.cmd(None, &[b"set-buffer", b"-b", b"buf1", b"payload-bytes"]);
    p.cmd(
        None,
        &[
            b"bind-key",
            b"-T",
            b"root",
            b"-N",
            b"note-a",
            b"a",
            b"list-sessions",
        ],
    );
    let key_raw = {
        let mut raw = 0u64;
        // SAFETY: valid slice.
        assert_eq!(
            unsafe { mux_parse_key(b"a".as_ptr(), 1, &raw mut raw) },
            MUX_OK
        );
        raw
    };
    let buf_name = b"buf1";
    let kt_name = b"root";
    let target = MuxFormatTarget {
        has_pane: 1,
        pane_id: 0,
        has_buffer: 1,
        buffer: mux_bytes(buf_name),
        has_key_table: 1,
        key_table: mux_bytes(kt_name),
        has_key: 1,
        key: key_raw,
        has_line: 1,
        line: 7,
        ..MuxFormatTarget::default()
    };
    let fmt = b"#{buffer_name}|#{buffer_size}|#{line}|#{window_name}|#{key_note}|#{key_table}|#{key_string}|#{key_command}";
    let mut c_out = [0u8; 256];
    let mut c_len = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_expand_format(
                p.c,
                p.now_ms,
                &raw const target,
                fmt.as_ptr(),
                fmt.len(),
                ptr::null(),
                0,
                c_out.as_mut_ptr(),
                c_out.len(),
                &raw mut c_len,
            )
        },
        MUX_OK
    );
    let key_ctx = multiplexer_engine::KeyFormatContext {
        notes_only: 0,
        has_repeat: false,
        key_string_width: 1,
        key_table_width: 4,
        repeat: false,
        note: b"note-a",
        prefix: b"",
        table: kt_name,
        key_string: b"a",
        command: b"list-sessions",
    };
    let r_target = FormatTarget::from_defaults(p.r.state(), None, None, Some(PaneId::new(0)))
        .with_buffer(Some(buf_name))
        .with_key_table(Some(kt_name))
        .with_key(Some(key_ctx))
        .with_line(Some(7));
    let mut r_out = Vec::new();
    p.r.expand_format_with_facts(p.now_ms, fmt, r_target, &[], &mut r_out)
        .unwrap();
    assert_eq!(&c_out[..c_len], r_out.as_slice());
    assert_eq!(&c_out[..c_len], b"buf1|13|7|w0|note-a|root|a|list-sessions");
}

#[test]
fn output_counters_and_request_headroom() {
    let p = Pair::new();
    let mut counters = MuxOutputCounters {
        dropped_requests: 0,
        dropped_replies: 0,
        dropped_differences: 0,
    };
    let mut headroom = MuxRequestHeadroom {
        free_room: 0,
        needed_room: 0,
        limit: 0,
        pending: 0,
    };
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_read_output_counters(p.c, &raw mut counters) },
        MUX_OK
    );
    assert_eq!(counters.dropped_requests, 0);
    assert_eq!(counters.dropped_replies, 0);
    assert_eq!(counters.dropped_differences, 0);

    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_read_request_headroom(p.c, &raw mut headroom) },
        MUX_OK
    );
    assert_eq!(headroom.needed_room, 32 + 8 + 1);
    assert_eq!(headroom.pending, 0);
    assert_eq!(headroom.free_room, headroom.limit);

    let argv = [b"new-session".as_slice(), b"-d", b"-s", b"work"];
    let c_args: Vec<MuxBytes> = argv.iter().map(|s| mux_bytes(s)).collect();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_command(p.c, p.now_ms, ptr::null(), c_args.as_ptr(), c_args.len()) },
        MUX_OK
    );
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_read_request_headroom(p.c, &raw mut headroom) },
        MUX_OK
    );
    assert!(headroom.pending > 0);
    assert_eq!(headroom.free_room, headroom.limit - headroom.pending);

    // SAFETY: null pointer guard.
    assert_eq!(
        unsafe { mux_read_output_counters(p.c, ptr::null_mut()) },
        MUX_BAD_ARGUMENT
    );
    // SAFETY: null pointer guard.
    assert_eq!(
        unsafe { mux_read_request_headroom(p.c, ptr::null_mut()) },
        MUX_BAD_ARGUMENT
    );
}

#[test]
fn removed_ids_out_of_range_indices_and_pane_relative_drag() {
    let mut p = Pair::new();
    p.cmd(
        None,
        &[
            b"new-session",
            b"-d",
            b"-s",
            b"s0",
            b"-x",
            b"80",
            b"-y",
            b"24",
        ],
    );
    p.cmd(
        None,
        &[
            b"new-session",
            b"-d",
            b"-s",
            b"s1",
            b"-x",
            b"80",
            b"-y",
            b"24",
        ],
    );
    p.connect(b"term0", Some(0), 80, 24);
    p.connect(b"term1", Some(1), 80, 24);

    p.now_ms += 10;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_client_disconnect(p.c, p.now_ms, 1) },
        MUX_OK
    );
    p.r.submit(
        p.now_ms,
        Input::ClientDisconnected {
            client: ClientId::new(1),
        },
        &mut p.out,
    );
    p.drain_basic();
    p.cmd(None, &[b"kill-session", b"-t", b"s1"]);

    let mut b = [0u8; 64];
    let mut u = [0u32; 8];
    let mut len = 0usize;
    let mut sinfo = MuxSessionInfo::default();
    let mut winfo = MuxWindowInfo {
        id: 0,
        width: 0,
        height: 0,
        active_pane_id: 0,
        pane_count: 0,
    };
    let mut cinfo = multiplexer_ffi::MuxClientInfo {
        id: 0,
        has_session: 0,
        session_id: 0,
        has_window: 0,
        current_window_id: 0,
        current_window_index: 0,
    };
    let mut cdet = MuxClientDetails::default();
    let mut pfacts = MuxPaneFacts::default();
    let mut pmode = MuxPaneMode::default();
    let mut pclk = multiplexer_ffi::MuxPaneClockSettings::default();
    let mut pcopy = multiplexer_ffi::MuxPaneCopySettings::default();
    let mut links = [MuxSessionLink {
        index: 0,
        window_id: 0,
        flags: 0,
    }; 4];
    let mut wpanes = [zero_pane_rect(); 4];

    // SAFETY: removed ids return MUX_ABSENT across every id-taking reader.
    unsafe {
        assert_eq!(mux_read_session_info(p.c, 1, &raw mut sinfo), MUX_ABSENT);
        assert_eq!(
            mux_read_session_name(p.c, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_session_group(p.c, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_session_links(p.c, 1, links.as_mut_ptr(), links.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(mux_read_window_info(p.c, 1, &raw mut winfo), MUX_ABSENT);
        assert_eq!(
            mux_read_window_name(p.c, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_window_panes(p.c, 1, wpanes.as_mut_ptr(), wpanes.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(mux_read_pane_facts(p.c, 1, &raw mut pfacts), MUX_ABSENT);
        assert_eq!(
            mux_read_pane_fact_bytes(p.c, 1, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_pane_start_command(p.c, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_pane_tabs(p.c, 1, u.as_mut_ptr(), u.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(mux_read_pane_mode(p.c, 1, &raw mut pmode), MUX_ABSENT);
        assert_eq!(
            mux_read_pane_clock_settings(p.c, p.now_ms, 1, &raw mut pclk),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_pane_copy_settings(p.c, p.now_ms, 1, &raw mut pcopy),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_pane_copy_bytes(p.c, 1, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(mux_read_client_info(p.c, 1, &raw mut cinfo), MUX_ABSENT);
        assert_eq!(mux_read_client_details(p.c, 1, &raw mut cdet), MUX_ABSENT);
        assert_eq!(
            mux_read_client_name(p.c, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_client_tty(p.c, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_client_key_table(p.c, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_read_client_message(p.c, 1, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
    }

    p.cmd(
        None,
        &[b"set-option", b"-gw", b"pane-border-status", b"top"],
    );
    p.cmd(
        Some(0),
        &[
            b"display-menu",
            b"-c",
            b"term0",
            b"-T",
            b"M",
            b"A",
            b"a",
            b"",
        ],
    );
    let mut cv = MuxClientView::default();
    let mut sl = MuxViewStatusLine::default();
    let mut spans = [MuxViewSpan::default(); 8];
    let mut ranges = [MuxViewRange::default(); 8];
    // SAFETY: out-of-range index returns MUX_ABSENT for all client/menu/display-panes indexed readers.
    unsafe {
        assert_eq!(mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv), MUX_OK);
        assert_eq!(mux_view_status_line_info(p.c, 999, &raw mut sl), MUX_ABSENT);
        assert_eq!(
            mux_view_status_line_spans(p.c, 999, spans.as_mut_ptr(), spans.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_status_line_ranges(p.c, 999, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_status_line_text(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_status_line_links(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_pane_status_spans(p.c, 999, spans.as_mut_ptr(), spans.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_pane_status_ranges(p.c, 999, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_pane_status_text(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_pane_status_links(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_menu_row_spans(p.c, 999, spans.as_mut_ptr(), spans.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_menu_row_ranges(p.c, 999, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_menu_row_text(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_menu_row_links(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
    }
    p.key(0, b"Escape");

    p.cmd(Some(0), &[b"display-panes", b"-t", b"term0"]);
    // SAFETY: out-of-range display-panes entry index returns MUX_ABSENT.
    unsafe {
        assert_eq!(mux_build_client_view(p.c, p.now_ms, 0, &raw mut cv), MUX_OK);
        assert_eq!(
            mux_view_display_panes_entry_format_spans(
                p.c,
                999,
                spans.as_mut_ptr(),
                spans.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_display_panes_entry_format_ranges(
                p.c,
                999,
                ranges.as_mut_ptr(),
                ranges.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_display_panes_entry_format_text(
                p.c,
                999,
                b.as_mut_ptr(),
                b.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_display_panes_entry_format_links(
                p.c,
                999,
                b.as_mut_ptr(),
                b.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
    }
    p.key(0, b"q");

    p.cmd(Some(0), &[b"choose-tree", b"-h", b"-t", b"%0"]);
    p.key(0, b"F1");
    let mut tv = MuxTreeView::default();
    // SAFETY: out-of-range tree indices return MUX_ABSENT.
    unsafe {
        assert_eq!(
            mux_build_pane_tree_view(p.c, p.now_ms, 0, 80, 24, &raw mut tv),
            MUX_OK
        );
        assert_eq!(
            mux_tree_view_row_spans(p.c, 999, spans.as_mut_ptr(), spans.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_row_ranges(p.c, 999, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_row_text(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_row_links(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_preview_slot_label_spans(
                p.c,
                999,
                spans.as_mut_ptr(),
                spans.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_preview_slot_label_ranges(
                p.c,
                999,
                ranges.as_mut_ptr(),
                ranges.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_preview_slot_label_text(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_preview_slot_label_links(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_preview_line_spans(
                p.c,
                999,
                spans.as_mut_ptr(),
                spans.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_preview_line_ranges(
                p.c,
                999,
                ranges.as_mut_ptr(),
                ranges.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_preview_line_text(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_preview_line_links(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_help_line_spans(p.c, 999, spans.as_mut_ptr(), spans.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_help_line_ranges(
                p.c,
                999,
                ranges.as_mut_ptr(),
                ranges.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_help_line_text(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_tree_view_help_line_links(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
    }
    p.key(0, b"F1");
    p.key(0, b"q");

    p.cmd(Some(0), &[b"switch-mode", b"-t", b"%0"]);
    let mut sv = MuxSwitchView::default();
    // SAFETY: out-of-range switch indices return MUX_ABSENT.
    unsafe {
        assert_eq!(
            mux_build_pane_switch_view(p.c, p.now_ms, 0, 80, 24, &raw mut sv),
            MUX_OK
        );
        assert_eq!(
            mux_switch_view_row_spans(p.c, 999, spans.as_mut_ptr(), spans.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_switch_view_row_ranges(p.c, 999, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_switch_view_row_text(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
        assert_eq!(
            mux_switch_view_row_links(p.c, 999, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_ABSENT
        );
    }
    p.key(0, b"Escape");

    p.cmd(
        None,
        &[b"set-option", b"-gw", b"pane-border-status", b"off"],
    );
    p.cmd(None, &[b"set-option", b"-g", b"mouse", b"on"]);
    p.cmd(None, &[b"split-window", b"-h", b"-t", b"s0:0"]);
    p.cmd(None, &[b"split-window", b"-v", b"-t", b"%2"]);
    let mut drag_panes = [zero_pane_rect(); 8];
    let mut dp_len = 0usize;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe {
            mux_read_window_panes(
                p.c,
                0,
                drag_panes.as_mut_ptr(),
                drag_panes.len(),
                &raw mut dp_len,
            )
        },
        MUX_OK
    );
    let offset_pane = *drag_panes[..dp_len].iter().find(|r| r.id == 3).unwrap();
    assert!(offset_pane.x > 0 && offset_pane.y > 0);
    let ox = u32::try_from(offset_pane.x).unwrap();
    let oy = u32::try_from(offset_pane.y).unwrap();

    let send_m = |c: *mut MuxEngine, now_ms: u64, x: u32, y: u32, kind: u32| {
        let ev = MuxMouseEvent {
            x,
            y,
            kind,
            button: MUX_MOUSE_BUTTON_1,
            has_button: 1,
            modifiers: 0,
            encoding: MUX_MOUSE_ENCODING_SGR,
        };
        // SAFETY: `c` is live.
        assert_eq!(
            unsafe { mux_submit_mouse(c, now_ms, 0, &raw const ev) },
            MUX_OK
        );
    };

    p.now_ms += 1000;
    send_m(p.c, p.now_ms, ox + 2, oy + 1, MUX_MOUSE_EVENT_DOWN);
    p.now_ms += 10;
    send_m(p.c, p.now_ms, ox + 5, oy + 3, MUX_MOUSE_EVENT_DRAG);
    p.now_ms += 10;
    send_m(p.c, p.now_ms, ox + 6, oy + 4, MUX_MOUSE_EVENT_UP);

    let mut req = MuxRequest::default();
    let mut rbuf = [0u8; 4096];
    let mut rlen = 0usize;
    let mut drag_events = Vec::new();
    for _ in 0..32 {
        // SAFETY: valid buffers.
        let rc = unsafe {
            mux_next_request(
                p.c,
                &raw mut req,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        };
        if rc == MUX_ABSENT {
            break;
        }
        assert_eq!(rc, MUX_OK);
        if req.kind == MUX_REQUEST_COPY_MODE_ACTION {
            drag_events.push((
                req.pane_id,
                req.copy_mode.command,
                req.copy_mode.action_x,
                req.copy_mode.action_y,
            ));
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
            // SAFETY: `p.c` is live.
            assert_eq!(
                unsafe { mux_complete_copy_mode(p.c, p.now_ms, req.id, &raw const done) },
                MUX_OK
            );
        }
    }
    assert!(drag_events.len() >= 3);
    assert_eq!(
        &drag_events[..3],
        &[
            (3, MUX_COPY_CMD_MOUSE_DRAG_START, 2, 1),
            (3, MUX_COPY_CMD_MOUSE_DRAG_UPDATE, 5, 3),
            (3, MUX_COPY_CMD_MOUSE_DRAG_RELEASE, 6, 4),
        ]
    );
}

#[test]
fn invalid_selector_values_return_bad_argument() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.cmd(Some(0), &[b"copy-mode", b"-t", b"%0"]);
    let mut b = [0u8; 64];
    let mut len = 0usize;
    // SAFETY: valid buffers with unknown selector values.
    unsafe {
        assert_eq!(
            mux_read_pane_fact_bytes(p.c, 0, 0, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_read_pane_fact_bytes(p.c, 0, 10, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_read_pane_copy_bytes(p.c, 0, 0, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_read_pane_copy_bytes(p.c, 0, 5, b.as_mut_ptr(), b.len(), &raw mut len),
            MUX_BAD_ARGUMENT
        );
    }
}

#[test]
fn pane_facts_completion_counts_repeated_queries_against_total_limit_in_c_and_rust() {
    let half = PANE_FACTS_TOTAL_BYTES_MAX / 2;
    let first = vec![b'A'; half];
    let exact_second = vec![b'B'; PANE_FACTS_TOTAL_BYTES_MAX - half];
    let over_second = vec![b'B'; PANE_FACTS_TOTAL_BYTES_MAX - half + 1];

    let run = |second: &[u8], expect_c_rc: i32, expect_r_err: bool| {
        let mut p = Pair::new();
        p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
        let argv = [
            b"display-message".as_slice(),
            b"-p",
            b"-t",
            b"%0",
            b"#{history_all_bytes}",
        ];
        p.now_ms += 10;
        let c_args: Vec<MuxBytes> = argv.iter().map(|s| mux_bytes(s)).collect();
        // SAFETY: `p.c` is live.
        assert_eq!(
            unsafe {
                mux_submit_command(p.c, p.now_ms, ptr::null(), c_args.as_ptr(), c_args.len())
            },
            MUX_OK
        );
        p.r.submit(
            p.now_ms,
            Input::Command {
                client: None,
                caller: multiplexer_engine::Caller::empty(),
                arguments: &argv,
            },
            &mut p.out,
        );
        let mut req = MuxRequest::default();
        let mut qbuf = vec![0u8; 4096];
        let mut qlen = 0usize;
        let mut c_req_id = 0u64;
        for _ in 0..8 {
            // SAFETY: valid buffers.
            let rc = unsafe {
                mux_next_request(
                    p.c,
                    &raw mut req,
                    qbuf.as_mut_ptr(),
                    qbuf.len(),
                    &raw mut qlen,
                )
            };
            if rc == MUX_ABSENT {
                break;
            }
            assert_eq!(rc, MUX_OK);
            if req.kind == MUX_REQUEST_QUERY_PANE_FACTS {
                c_req_id = req.id;
                break;
            }
        }
        assert_ne!(c_req_id, 0);
        let r_req_id = p
            .out
            .requests()
            .iter()
            .find_map(|rq| matches!(rq.kind, RequestKind::QueryPaneFacts { .. }).then_some(rq.id))
            .unwrap();
        p.out.clear();

        let make_c_ans = |bytes: &[u8]| MuxPaneFactAnswer {
            query: MuxPaneFactQuery {
                kind: MUX_FACT_QUERY_HISTORY_ALL_BYTES,
                pane_id: 0,
                param0: 0,
                param1: 0,
                param2: 0,
                pad: 0,
                pattern: MuxBytes {
                    data: ptr::null(),
                    len: 0,
                },
            },
            value_kind: MUX_FACT_ANSWER_BYTES,
            has_matched_row: 0,
            matched_row: 0,
            pad: 0,
            bytes: mux_bytes(bytes),
        };
        let c_answers = [make_c_ans(&first), make_c_ans(second)];
        // SAFETY: `p.c` is live.
        let c_rc = unsafe {
            mux_complete_pane_facts(p.c, p.now_ms, c_req_id, c_answers.as_ptr(), c_answers.len())
        };
        assert_eq!(c_rc, expect_c_rc);
        if c_rc == MUX_OK {
            let mut rep = zero_reply();
            let mut rbuf = vec![0u8; PANE_FACTS_TOTAL_BYTES_MAX + 64];
            let mut rlen = 0usize;
            // SAFETY: valid buffers.
            assert_eq!(
                unsafe {
                    mux_next_reply(
                        p.c,
                        &raw mut rep,
                        rbuf.as_mut_ptr(),
                        rbuf.len(),
                        &raw mut rlen,
                    )
                },
                MUX_OK
            );
            assert_eq!(rep.kind, MUX_REPLY_OK);
        }

        let r_answers = [
            PaneFactAnswer {
                query: PaneFactQueryRef {
                    pane: PaneId::new(0),
                    kind: PaneFactQueryKindRef::HistoryAllBytes,
                },
                value: PaneFactAnswerValue::Bytes(&first),
            },
            PaneFactAnswer {
                query: PaneFactQueryRef {
                    pane: PaneId::new(0),
                    kind: PaneFactQueryKindRef::HistoryAllBytes,
                },
                value: PaneFactAnswerValue::Bytes(second),
            },
        ];
        p.r.submit(
            p.now_ms,
            Input::Completion {
                request: r_req_id,
                outcome: CompletionOutcome::PaneFacts {
                    answers: &r_answers,
                },
            },
            &mut p.out,
        );
        let has_err = p
            .out
            .replies()
            .iter()
            .any(|rep| matches!(rep.kind, ReplyKind::Error { .. }));
        assert_eq!(has_err, expect_r_err);
    };

    run(&exact_second, MUX_OK, false);
    run(&over_second, MUX_TOO_LARGE, true);
}

fn pop_fact_request_ids(p: &mut Pair) -> (u64, RequestId) {
    let mut req = MuxRequest::default();
    let mut qbuf = vec![0u8; 4096];
    let mut qlen = 0usize;
    let mut c_req_id = 0u64;
    for _ in 0..8 {
        // SAFETY: valid buffers.
        let rc = unsafe {
            mux_next_request(
                p.c,
                &raw mut req,
                qbuf.as_mut_ptr(),
                qbuf.len(),
                &raw mut qlen,
            )
        };
        if rc == MUX_ABSENT {
            break;
        }
        assert_eq!(rc, MUX_OK);
        if req.kind == MUX_REQUEST_QUERY_PANE_FACTS {
            c_req_id = req.id;
            break;
        }
    }
    assert_ne!(c_req_id, 0);
    let r_req_id = p
        .out
        .requests()
        .iter()
        .find_map(|rq| matches!(rq.kind, RequestKind::QueryPaneFacts { .. }).then_some(rq.id))
        .unwrap();
    p.out.clear();
    (c_req_id, r_req_id)
}

fn history_all_bytes_c_answer(pane_id: u32, bytes: &[u8]) -> MuxPaneFactAnswer {
    MuxPaneFactAnswer {
        query: MuxPaneFactQuery {
            kind: MUX_FACT_QUERY_HISTORY_ALL_BYTES,
            pane_id,
            param0: 0,
            param1: 0,
            param2: 0,
            pad: 0,
            pattern: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
        },
        value_kind: MUX_FACT_ANSWER_BYTES,
        has_matched_row: 0,
        matched_row: 0,
        pad: 0,
        bytes: mux_bytes(bytes),
    }
}

fn setup_two_round_fact_command(held: &[u8]) -> (Pair, u64, RequestId) {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.cmd(None, &[b"split-window", b"-t", b"work:0.0"]);
    let argv = [
        b"display-message".as_slice(),
        b"-p",
        b"-t",
        b"%0",
        b"#{?#{!=:#{history_all_bytes},},#{?#{!=:#{P:#{history_all_bytes}},},ok,},}",
    ];
    p.now_ms += 10;
    let c_args: Vec<MuxBytes> = argv.iter().map(|s| mux_bytes(s)).collect();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_submit_command(p.c, p.now_ms, ptr::null(), c_args.as_ptr(), c_args.len()) },
        MUX_OK
    );
    p.r.submit(
        p.now_ms,
        Input::Command {
            client: None,
            caller: multiplexer_engine::Caller::empty(),
            arguments: &argv,
        },
        &mut p.out,
    );
    let (c_req1, r_req1) = pop_fact_request_ids(&mut p);
    let c_ans1 = [history_all_bytes_c_answer(0, held)];
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_complete_pane_facts(p.c, p.now_ms, c_req1, c_ans1.as_ptr(), c_ans1.len()) },
        MUX_OK
    );
    let r_ans1 = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(0),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(held),
    }];
    p.r.submit(
        p.now_ms,
        Input::Completion {
            request: r_req1,
            outcome: CompletionOutcome::PaneFacts { answers: &r_ans1 },
        },
        &mut p.out,
    );
    let (c_req2, r_req2) = pop_fact_request_ids(&mut p);
    (p, c_req2, r_req2)
}

#[test]
fn pane_facts_completion_checks_held_bytes_at_and_past_limit_in_c_and_rust() {
    let held_len = 900 * 1024;
    let held = vec![b'A'; held_len];
    let exact_second = vec![b'B'; PANE_FACTS_TOTAL_BYTES_MAX - held_len];
    let over_second = vec![b'B'; PANE_FACTS_TOTAL_BYTES_MAX - held_len + 1];

    let (mut p_exact, c_req2, r_req2) = setup_two_round_fact_command(&held);
    let c_exact = [history_all_bytes_c_answer(1, &exact_second)];
    // SAFETY: `p_exact.c` is live.
    assert_eq!(
        unsafe {
            mux_complete_pane_facts(
                p_exact.c,
                p_exact.now_ms,
                c_req2,
                c_exact.as_ptr(),
                c_exact.len(),
            )
        },
        MUX_OK
    );
    let mut rep = zero_reply();
    let mut rbuf = vec![0u8; 64];
    let mut rlen = 0usize;
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_next_reply(
                p_exact.c,
                &raw mut rep,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        },
        MUX_OK
    );
    assert_eq!(rep.kind, MUX_REPLY_OK);
    assert_eq!(decode_records(&rbuf[..rlen]), vec![b"ok".to_vec()]);
    let r_exact = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(1),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(&exact_second),
    }];
    p_exact.r.submit(
        p_exact.now_ms,
        Input::Completion {
            request: r_req2,
            outcome: CompletionOutcome::PaneFacts { answers: &r_exact },
        },
        &mut p_exact.out,
    );
    assert!(matches!(
        p_exact.out.replies(),
        [reply] if matches!(&reply.kind, ReplyKind::Ok { lines, .. } if lines == &[b"ok".to_vec()])
    ));

    let (mut p_over, c_req2, r_req2) = setup_two_round_fact_command(&held);
    let c_over = [history_all_bytes_c_answer(1, &over_second)];
    // SAFETY: `p_over.c` is live; over-limit completion must fail with MUX_TOO_LARGE and keep the
    // request waiting so a smaller retry succeeds.
    assert_eq!(
        unsafe {
            mux_complete_pane_facts(
                p_over.c,
                p_over.now_ms,
                c_req2,
                c_over.as_ptr(),
                c_over.len(),
            )
        },
        MUX_TOO_LARGE
    );
    // SAFETY: `p_over.c` is live; no error reply was emitted for the waiting command.
    assert_eq!(
        unsafe {
            mux_next_reply(
                p_over.c,
                &raw mut rep,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        },
        MUX_ABSENT
    );
    // SAFETY: `p_over.c` is live; completing the same request with fitting bytes succeeds.
    assert_eq!(
        unsafe {
            mux_complete_pane_facts(
                p_over.c,
                p_over.now_ms,
                c_req2,
                c_exact.as_ptr(),
                c_exact.len(),
            )
        },
        MUX_OK
    );
    // SAFETY: valid buffers.
    assert_eq!(
        unsafe {
            mux_next_reply(
                p_over.c,
                &raw mut rep,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        },
        MUX_OK
    );
    assert_eq!(rep.kind, MUX_REPLY_OK);
    assert_eq!(decode_records(&rbuf[..rlen]), vec![b"ok".to_vec()]);

    let r_over = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(1),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(&over_second),
    }];
    p_over.r.submit(
        p_over.now_ms,
        Input::Completion {
            request: r_req2,
            outcome: CompletionOutcome::PaneFacts { answers: &r_over },
        },
        &mut p_over.out,
    );
    let expected_err = format!(
        "pane fact answers too large ({} bytes, max {PANE_FACTS_TOTAL_BYTES_MAX})",
        PANE_FACTS_TOTAL_BYTES_MAX + 1
    )
    .into_bytes();
    assert!(matches!(
        p_over.out.replies(),
        [reply] if matches!(&reply.kind, ReplyKind::Error { message } if message == &expected_err)
    ));
}

fn history_all_bytes_r_answer(pane: u32, bytes: &[u8]) -> PaneFactAnswer<'_> {
    PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(pane),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(bytes),
    }
}

fn assert_c_reply_ok_line(p: &mut Pair, expected: &[u8]) {
    let mut rep = zero_reply();
    let mut rbuf = vec![0u8; 64];
    let mut rlen = 0usize;
    // SAFETY: `p.c` and output buffers are valid.
    assert_eq!(
        unsafe {
            mux_next_reply(
                p.c,
                &raw mut rep,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        },
        MUX_OK
    );
    assert_eq!(rep.kind, MUX_REPLY_OK);
    assert_eq!(decode_records(&rbuf[..rlen]), vec![expected.to_vec()]);
}

fn assert_c_reply_absent(p: &mut Pair) {
    let mut rep = zero_reply();
    let mut rbuf = vec![0u8; 64];
    let mut rlen = 0usize;
    // SAFETY: `p.c` and output buffers are valid.
    assert_eq!(
        unsafe {
            mux_next_reply(
                p.c,
                &raw mut rep,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        },
        MUX_ABSENT
    );
}

#[test]
fn pane_facts_completion_accepts_shrinking_replacement_in_both_orders_in_c_and_rust() {
    let held = vec![b'A'; 900 * 1024];
    let b_200 = vec![b'B'; 200 * 1024];
    let a_100 = vec![b'a'; 100 * 1024];

    for pairs in [
        [(1_u32, b_200.as_slice()), (0_u32, a_100.as_slice())],
        [(0_u32, a_100.as_slice()), (1_u32, b_200.as_slice())],
    ] {
        let (mut p, c_req2, r_req2) = setup_two_round_fact_command(&held);
        let c_batch = [
            history_all_bytes_c_answer(pairs[0].0, pairs[0].1),
            history_all_bytes_c_answer(pairs[1].0, pairs[1].1),
        ];
        // SAFETY: `p.c` is live and `c_batch` holds valid answer slices.
        assert_eq!(
            unsafe {
                mux_complete_pane_facts(p.c, p.now_ms, c_req2, c_batch.as_ptr(), c_batch.len())
            },
            MUX_OK
        );
        assert_c_reply_ok_line(&mut p, b"ok");

        let r_batch = [
            history_all_bytes_r_answer(pairs[0].0, pairs[0].1),
            history_all_bytes_r_answer(pairs[1].0, pairs[1].1),
        ];
        assert_eq!(p.r.check_pane_fact_answers_fit(r_req2, &r_batch), Ok(()));
        p.r.submit(
            p.now_ms,
            Input::Completion {
                request: r_req2,
                outcome: CompletionOutcome::PaneFacts { answers: &r_batch },
            },
            &mut p.out,
        );
        assert!(matches!(
            p.out.replies(),
            [reply] if matches!(&reply.kind, ReplyKind::Ok { lines, .. } if lines == &[b"ok".to_vec()])
        ));
    }
}

#[test]
fn pane_facts_completion_refuses_one_byte_past_cap_in_both_orders_in_c_and_rust() {
    let held_len = 900 * 1024;
    let held = vec![b'A'; held_len];
    let b_100 = vec![b'B'; 100 * 1024];
    let c_over = vec![b'C'; PANE_FACTS_TOTAL_BYTES_MAX - held_len - b_100.len() + 1];
    let b_over = vec![b'B'; PANE_FACTS_TOTAL_BYTES_MAX - held_len + 1];
    let b_exact = vec![b'B'; PANE_FACTS_TOTAL_BYTES_MAX - held_len];
    let expected_err = format!(
        "pane fact answers too large ({} bytes, max {PANE_FACTS_TOTAL_BYTES_MAX})",
        PANE_FACTS_TOTAL_BYTES_MAX + 1
    )
    .into_bytes();

    for pairs in [
        [(1_u32, b_100.as_slice()), (2_u32, c_over.as_slice())],
        [(2_u32, c_over.as_slice()), (1_u32, b_100.as_slice())],
    ] {
        let (mut p, c_req2, r_req2) = setup_two_round_fact_command(&held);
        let c_batch = [
            history_all_bytes_c_answer(pairs[0].0, pairs[0].1),
            history_all_bytes_c_answer(pairs[1].0, pairs[1].1),
        ];
        // SAFETY: `p.c` is live and `c_batch` holds valid answer slices.
        assert_eq!(
            unsafe {
                mux_complete_pane_facts(p.c, p.now_ms, c_req2, c_batch.as_ptr(), c_batch.len())
            },
            MUX_TOO_LARGE
        );
        assert_c_reply_absent(&mut p);
        let c_probe_over = [history_all_bytes_c_answer(1, &b_over)];
        // SAFETY: `p.c` is live; held 900 KiB answer is unchanged so 124 KiB + 1 still fails.
        assert_eq!(
            unsafe {
                mux_complete_pane_facts(
                    p.c,
                    p.now_ms,
                    c_req2,
                    c_probe_over.as_ptr(),
                    c_probe_over.len(),
                )
            },
            MUX_TOO_LARGE
        );
        let c_fit = [history_all_bytes_c_answer(1, &b_exact)];
        // SAFETY: `p.c` is live; request still waits and completes on fitting retry.
        assert_eq!(
            unsafe { mux_complete_pane_facts(p.c, p.now_ms, c_req2, c_fit.as_ptr(), c_fit.len()) },
            MUX_OK
        );
        assert_c_reply_ok_line(&mut p, b"ok");

        let r_batch = [
            history_all_bytes_r_answer(pairs[0].0, pairs[0].1),
            history_all_bytes_r_answer(pairs[1].0, pairs[1].1),
        ];
        assert_eq!(
            p.r.check_pane_fact_answers_fit(r_req2, &r_batch),
            Err(multiplexer_engine::PaneFactLimitError::TotalBytesTooLarge {
                bytes: PANE_FACTS_TOTAL_BYTES_MAX + 1,
                max: PANE_FACTS_TOTAL_BYTES_MAX,
            })
        );
        p.r.submit(
            p.now_ms,
            Input::Completion {
                request: r_req2,
                outcome: CompletionOutcome::PaneFacts { answers: &r_batch },
            },
            &mut p.out,
        );
        assert!(matches!(
            p.out.replies(),
            [reply] if matches!(&reply.kind, ReplyKind::Error { message } if message == &expected_err)
        ));
    }
}

fn c_submit_cmd(engine: *mut MuxEngine, now_ms: u64, client: Option<u32>, argv: &[&[u8]]) -> i32 {
    let c_args: Vec<MuxBytes> = argv.iter().map(|part| mux_bytes(part)).collect();
    let caller = client.map(|client_id| MuxCaller {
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
        client_id,
        has_client: 1,
        has_directory: 0,
        has_home: 0,
    });
    let caller_ptr = caller.as_ref().map_or(ptr::null(), |c| &raw const *c);
    // SAFETY: `engine` is live and `c_args` / `caller_ptr` are valid for the call.
    unsafe { mux_submit_command(engine, now_ms, caller_ptr, c_args.as_ptr(), c_args.len()) }
}

fn c_drain_all_requests(engine: *mut MuxEngine) -> Vec<MuxRequest> {
    let mut out = Vec::new();
    let mut payload = vec![0u8; 65_536];
    loop {
        let mut req = MuxRequest::default();
        let mut len = 0usize;
        // SAFETY: `engine` is live and buffers are valid and disjoint.
        let rc = unsafe {
            mux_next_request(
                engine,
                &raw mut req,
                payload.as_mut_ptr(),
                payload.len(),
                &raw mut len,
            )
        };
        if rc == MUX_ABSENT {
            break;
        }
        assert_eq!(rc, MUX_OK);
        out.push(req);
    }
    out
}

fn c_pop_requests(engine: *mut MuxEngine, count: usize) {
    let mut payload = vec![0u8; 65_536];
    let mut req = MuxRequest::default();
    for _ in 0..count {
        let mut len = 0usize;
        // SAFETY: `engine` is live and buffers are valid and disjoint.
        assert_eq!(
            unsafe {
                mux_next_request(
                    engine,
                    &raw mut req,
                    payload.as_mut_ptr(),
                    payload.len(),
                    &raw mut len,
                )
            },
            MUX_OK
        );
    }
}

fn c_drain_all_replies(engine: *mut MuxEngine) -> Vec<MuxReply> {
    let mut out = Vec::new();
    let mut payload = vec![0u8; 65_536];
    loop {
        let mut reply = zero_reply();
        let mut len = 0usize;
        // SAFETY: `engine` is live and buffers are valid and disjoint.
        let rc = unsafe {
            mux_next_reply(
                engine,
                &raw mut reply,
                payload.as_mut_ptr(),
                payload.len(),
                &raw mut len,
            )
        };
        if rc == MUX_ABSENT {
            break;
        }
        assert_eq!(rc, MUX_OK);
        out.push(reply);
    }
    out
}

fn c_connect_client(
    engine: *mut MuxEngine,
    now_ms: u64,
    name: &[u8],
    kind: u32,
    session_id: u32,
) -> u32 {
    let connect = MuxClientConnect {
        name: mux_bytes(name),
        tty: MuxBytes {
            data: ptr::null(),
            len: 0,
        },
        peer_user: MuxBytes {
            data: ptr::null(),
            len: 0,
        },
        kind,
        has_session: 1,
        session_id,
        width: 80,
        height: 24,
        features: 1,
        peer_kind: MUX_CLIENT_PEER_SERVER_OWNER,
        peer_uid: 0,
        has_peer_gid: 0,
        peer_gid: 0,
        has_peer_user: 0,
        pad: 0,
    };
    // SAFETY: `engine` is live and `connect` holds valid slices.
    assert_eq!(
        unsafe { mux_submit_client_connect(engine, now_ms, &raw const connect) },
        MUX_OK
    );
    let replies = c_drain_all_replies(engine);
    let _ = c_drain_all_requests(engine);
    replies
        .iter()
        .find_map(|r| (r.kind == MUX_REPLY_CLIENT_CONNECTED).then_some(r.client_id))
        .unwrap()
}

fn create_c_engine_with_controls(control_count: usize) -> (*mut MuxEngine, u32, u64) {
    let limits = MuxLimits {
        sessions: 8,
        windows: 16,
        links: 32,
        panes: 16,
        panes_per_window: 8,
        queue_depth: 128,
    };
    let startup = MuxStartup {
        shell: mux_bytes(b"/bin/sh"),
        editor: MuxBytes {
            data: ptr::null(),
            len: 0,
        },
        time_zone: mux_bytes(b"UTC0"),
        global_environment: ptr::null(),
        global_environment_count: 0,
        has_shell: 1,
        has_editor: 0,
        has_time_zone: 1,
        pad: 0,
    };
    let mut engine = ptr::null_mut();
    // SAFETY: valid limits, startup, and out pointer.
    assert_eq!(
        unsafe {
            mux_engine_create_with_startup(
                &raw const limits,
                &raw const startup,
                ptr::null(),
                &raw mut engine,
            )
        },
        MUX_OK
    );
    let mut now = 1_000u64;
    assert_eq!(
        c_submit_cmd(
            engine,
            now,
            None,
            &[b"new-session", b"-d", b"-s", b"s0", b"cat"]
        ),
        MUX_OK
    );
    let start_req = c_drain_all_requests(engine)
        .into_iter()
        .find(|r| r.kind == MUX_REQUEST_START_PANE)
        .unwrap();
    let _ = c_drain_all_replies(engine);
    now += 10;
    // SAFETY: `engine` is live and `start_req.id` is in flight.
    assert_eq!(
        unsafe { mux_complete_started(engine, now, start_req.id, 100) },
        MUX_OK
    );
    let _ = c_drain_all_requests(engine);
    let _ = c_drain_all_replies(engine);
    for idx in 0..control_count {
        now += 1;
        let name = format!("c{idx}");
        let _ = c_connect_client(engine, now, name.as_bytes(), MUX_CLIENT_CONTROL, 0);
    }
    now += 1;
    let term = c_connect_client(engine, now, b"term", MUX_CLIENT_TERMINAL, 0);
    (engine, term, now + 1)
}

fn c_read_headroom(engine: *mut MuxEngine) -> MuxRequestHeadroom {
    let mut headroom = MuxRequestHeadroom {
        free_room: 0,
        needed_room: 0,
        limit: 0,
        pending: 0,
    };
    // SAFETY: `engine` is live.
    assert_eq!(
        unsafe { mux_read_request_headroom(engine, &raw mut headroom) },
        MUX_OK
    );
    headroom
}

#[test]
fn pending_request_queue_accepts_large_batch_past_threshold_without_drops() {
    let (engine, term, mut now) = create_c_engine_with_controls(80);
    assert_eq!(
        c_submit_cmd(
            engine,
            now,
            Some(term),
            &[b"rename-window", b"-t", b"s0:0", b"w0"],
        ),
        MUX_OK
    );
    let _ = c_drain_all_replies(engine);
    c_pop_requests(engine, 55);

    let before = c_read_headroom(engine);
    assert_eq!(before.needed_room, 25);
    assert_eq!(before.limit, 50);
    assert_eq!(before.pending, 25);
    assert_eq!(before.free_room, 25);

    now += 1;
    assert_eq!(
        c_submit_cmd(
            engine,
            now,
            Some(term),
            &[b"rename-window", b"-t", b"s0:0", b"w1"],
        ),
        MUX_OK
    );
    let after = c_read_headroom(engine);
    assert_eq!(after.limit, 50);
    assert_eq!(after.needed_room, 25);
    assert_eq!(after.pending, 105);
    assert_eq!(after.free_room, 0);

    let mut counters = MuxOutputCounters {
        dropped_requests: 0,
        dropped_replies: 0,
        dropped_differences: 0,
    };
    // SAFETY: `engine` is live.
    assert_eq!(
        unsafe { mux_read_output_counters(engine, &raw mut counters) },
        MUX_OK
    );
    assert_eq!(counters.dropped_requests, 0);

    now += 1;
    assert_eq!(
        c_submit_cmd(
            engine,
            now,
            Some(term),
            &[b"rename-window", b"-t", b"s0:0", b"w2"],
        ),
        MUX_TOO_LARGE
    );
    assert_eq!(c_drain_all_requests(engine).len(), 105);
    // SAFETY: `engine` is owned by this test.
    unsafe { mux_engine_free(engine) };
}

#[test]
fn tree_view_missing_facts_and_format_jobs() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.connect(b"term0", Some(0), 80, 24);
    p.cmd(
        None,
        &[
            b"set-option",
            b"-g",
            b"@tvcombo",
            b"#(echo sidefx) #{history_all_bytes}",
        ],
    );
    p.cmd(
        Some(0),
        &[b"customize-mode", b"-f", b"#{==:#{option_name},@tvcombo}"],
    );
    for key in [b"Down".as_slice(), b"Right", b"Down"] {
        p.key(0, key);
    }

    let mut tv = MuxTreeView::default();
    let mut r_tv = TreeViewBuffer::new();
    p.out.clear();
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(p.c, p.now_ms, 0, 80, 23, &raw mut tv) },
        MUX_NEED_FACTS
    );
    let r_err =
        p.r.build_pane_tree_view_with_output_and_facts(
            PaneId::new(0),
            p.now_ms,
            80,
            23,
            &[],
            &mut r_tv,
            &mut p.out,
        )
        .unwrap_err();
    let multiplexer_engine::ClientViewError::Expand(ExpandError::NeedFacts(r_queries)) = r_err
    else {
        panic!("expected NeedFacts");
    };
    assert_eq!(r_queries.len(), 1);
    assert_eq!(r_queries[0].pane, PaneId::new(0));
    assert_eq!(r_queries[0].kind, PaneFactQueryKind::HistoryAllBytes);

    let mut needed = 0usize;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_tree_view_missing_facts(p.c, ptr::null_mut(), 0, &raw mut needed) },
        MUX_TOO_SMALL
    );
    let mut qbuf = vec![0u8; needed];
    let mut got = 0usize;
    // SAFETY: valid buffer.
    assert_eq!(
        unsafe { mux_tree_view_missing_facts(p.c, qbuf.as_mut_ptr(), qbuf.len(), &raw mut got) },
        MUX_OK
    );
    assert_eq!(got, needed);
    assert_eq!(u32::from_le_bytes(qbuf[0..4].try_into().unwrap()), 1);
    assert_eq!(
        u32::from_le_bytes(qbuf[4..8].try_into().unwrap()),
        MUX_FACT_QUERY_HISTORY_ALL_BYTES
    );
    assert_eq!(u32::from_le_bytes(qbuf[8..12].try_into().unwrap()), 0);
    assert_eq!(u32::from_le_bytes(qbuf[24..28].try_into().unwrap()), 0);

    let mut req = MuxRequest::default();
    let mut rbuf = vec![0u8; 4096];
    let mut rlen = 0usize;
    // SAFETY: NeedFacts discards staged format jobs on both C and Rust.
    assert_eq!(
        unsafe {
            mux_next_request(
                p.c,
                &raw mut req,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        },
        MUX_ABSENT
    );
    assert!(p.out.requests().is_empty());
    p.out.clear();

    let mut rows_len = 0usize;
    // SAFETY: failed build invalidates the stored tree view.
    assert_eq!(
        unsafe { mux_tree_view_rows(p.c, ptr::null_mut(), 0, &raw mut rows_len) },
        MUX_ABSENT
    );

    let mut absent_len = 0usize;
    // SAFETY: unknown pane returns MUX_ABSENT and clears saved missing queries.
    assert_eq!(
        unsafe {
            mux_build_pane_tree_view_with_facts(
                p.c,
                p.now_ms,
                999,
                80,
                23,
                ptr::null(),
                0,
                &raw mut tv,
                ptr::null_mut(),
                0,
                &raw mut absent_len,
            )
        },
        MUX_ABSENT
    );
    let mut cleared_len = 0usize;
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_tree_view_missing_facts(p.c, ptr::null_mut(), 0, &raw mut cleared_len) },
        MUX_ABSENT
    );

    let mut tiny_qbuf = vec![0u8; needed - 1];
    let mut small_len = 0usize;
    // SAFETY: too-small query buffer still saves queries for mux_tree_view_missing_facts.
    assert_eq!(
        unsafe {
            mux_build_pane_tree_view_with_facts(
                p.c,
                p.now_ms,
                0,
                80,
                23,
                ptr::null(),
                0,
                &raw mut tv,
                tiny_qbuf.as_mut_ptr(),
                tiny_qbuf.len(),
                &raw mut small_len,
            )
        },
        MUX_TOO_SMALL
    );
    assert_eq!(small_len, needed);
    assert!(tiny_qbuf.iter().all(|&b| b == 0));
    let mut saved_qbuf = vec![0u8; needed];
    let mut saved_len = 0usize;
    // SAFETY: valid buffer.
    assert_eq!(
        unsafe {
            mux_tree_view_missing_facts(
                p.c,
                saved_qbuf.as_mut_ptr(),
                saved_qbuf.len(),
                &raw mut saved_len,
            )
        },
        MUX_OK
    );
    assert_eq!(saved_len, needed);
    assert_eq!(saved_qbuf, qbuf);

    let fact_bytes = b"1,2,3";
    let c_ans = MuxPaneFactAnswer {
        query: MuxPaneFactQuery {
            kind: MUX_FACT_QUERY_HISTORY_ALL_BYTES,
            pane_id: 0,
            param0: 0,
            param1: 0,
            param2: 0,
            pad: 0,
            pattern: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
        },
        value_kind: MUX_FACT_ANSWER_BYTES,
        has_matched_row: 0,
        matched_row: 0,
        pad: 0,
        bytes: MuxBytes {
            data: fact_bytes.as_ptr(),
            len: fact_bytes.len(),
        },
    };
    let r_ans = [PaneFactAnswer {
        query: PaneFactQueryRef {
            pane: PaneId::new(0),
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        },
        value: PaneFactAnswerValue::Bytes(fact_bytes),
    }];
    let mut mlen = 77usize;
    // SAFETY: valid answer and output buffers.
    assert_eq!(
        unsafe {
            mux_build_pane_tree_view_with_facts(
                p.c,
                p.now_ms,
                0,
                80,
                23,
                &raw const c_ans,
                1,
                &raw mut tv,
                qbuf.as_mut_ptr(),
                qbuf.len(),
                &raw mut mlen,
            )
        },
        MUX_OK
    );
    assert_eq!(mlen, 0);
    assert!(
        p.r.build_pane_tree_view_with_output_and_facts(
            PaneId::new(0),
            p.now_ms,
            80,
            23,
            &r_ans,
            &mut r_tv,
            &mut p.out,
        )
        .unwrap()
    );
    // SAFETY: `p.c` is live.
    assert_eq!(
        unsafe { mux_tree_view_missing_facts(p.c, ptr::null_mut(), 0, &raw mut cleared_len) },
        MUX_ABSENT
    );

    // SAFETY: valid request buffers.
    assert_eq!(
        unsafe {
            mux_next_request(
                p.c,
                &raw mut req,
                rbuf.as_mut_ptr(),
                rbuf.len(),
                &raw mut rlen,
            )
        },
        MUX_OK
    );
    assert_eq!(req.kind, MUX_REQUEST_RUN_JOB);
    assert_eq!(req.job_output_mode, MUX_JOB_OUTPUT_STREAM);
    assert_eq!(p.out.requests().len(), 1);
    let r_job_id = p.out.requests()[0].id;
    assert_eq!(req.id, r_job_id.raw());
    p.out.clear();

    p.now_ms += 10;
    let job_out = b"ran\n";
    // SAFETY: completes the popped streaming format job.
    assert_eq!(
        unsafe { mux_complete_job(p.c, p.now_ms, req.id, 0, job_out.as_ptr(), job_out.len()) },
        MUX_OK
    );
    p.r.submit(
        p.now_ms,
        Input::Completion {
            request: r_job_id,
            outcome: CompletionOutcome::JobFinished {
                status: 0,
                output: job_out,
            },
        },
        &mut p.out,
    );
    p.out.clear();

    // SAFETY: rebuild with the same fact sees cached job output.
    assert_eq!(
        unsafe {
            mux_build_pane_tree_view_with_facts(
                p.c,
                p.now_ms,
                0,
                80,
                23,
                &raw const c_ans,
                1,
                &raw mut tv,
                qbuf.as_mut_ptr(),
                qbuf.len(),
                &raw mut mlen,
            )
        },
        MUX_OK
    );
    assert!(
        p.r.build_pane_tree_view_with_output_and_facts(
            PaneId::new(0),
            p.now_ms,
            80,
            23,
            &r_ans,
            &mut r_tv,
            &mut p.out,
        )
        .unwrap()
    );
    assert_eq!(tv.preview_line_count as usize, r_tv.preview_lines().len());
    let mut found = false;
    let mut text = vec![0u8; 256];
    let mut tlen = 0usize;
    for idx in 0..tv.preview_line_count {
        // SAFETY: `idx` is in range.
        assert_eq!(
            unsafe {
                mux_tree_view_preview_line_text(
                    p.c,
                    idx,
                    text.as_mut_ptr(),
                    text.len(),
                    &raw mut tlen,
                )
            },
            MUX_OK
        );
        let line = &text[..tlen];
        let trimmed = line
            .iter()
            .rposition(|&b| b != b' ')
            .map_or(&[][..], |end| &line[..=end]);
        if trimmed == b"This expands to: ran 1,2,3" {
            found = true;
        }
    }
    assert!(found, "expected preview line with job output and fact");
}

fn assert_prompt_label_status(p: &Pair, expected: i32) {
    let mut label = [0u8; 64];
    let mut len = 0usize;
    // SAFETY: `p.c` is live and `label`/`len` are valid.
    assert_eq!(
        unsafe { mux_prompt_view_label(p.c, label.as_mut_ptr(), label.len(), &raw mut len) },
        expected
    );
}

fn assert_switch_rows_status(p: &Pair, expected: i32) {
    let mut rows = [MuxSwitchViewRow::default(); 8];
    let mut len = 0usize;
    // SAFETY: `p.c` is live and `rows`/`len` are valid.
    assert_eq!(
        unsafe { mux_switch_view_rows(p.c, rows.as_mut_ptr(), rows.len(), &raw mut len) },
        expected
    );
}

#[test]
fn failed_prompt_and_switch_view_build_invalidates_earlier_view() {
    let mut p = Pair::new();
    p.cmd(None, &[b"new-session", b"-d", b"-s", b"work"]);
    p.connect(b"term0", Some(0), 80, 24);
    p.cmd(Some(0), &[b"command-prompt", b"-I", b"hi"]);

    let mut pv = MuxPromptView::default();
    // SAFETY: `p.c` is live and `pv` is writable and disjoint.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(p.c, p.now_ms, 0, 80, &raw mut pv) },
        MUX_OK
    );
    assert_prompt_label_status(&p, MUX_OK);
    // SAFETY: null out pointer tested against API guard.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(p.c, p.now_ms, 0, 80, ptr::null_mut()) },
        MUX_BAD_ARGUMENT
    );
    assert_prompt_label_status(&p, MUX_ABSENT);

    // SAFETY: `p.c` is live and `pv` is writable and disjoint.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(p.c, p.now_ms, 0, 80, &raw mut pv) },
        MUX_OK
    );
    // SAFETY: overlapping pointer tested against API guard without writing.
    assert_eq!(
        unsafe { mux_build_client_prompt_view(p.c, p.now_ms, 0, 80, p.c.cast::<MuxPromptView>()) },
        MUX_BAD_ARGUMENT
    );
    assert_prompt_label_status(&p, MUX_ABSENT);

    p.key(0, b"C-c");
    p.cmd(Some(0), &[b"switch-mode", b"-t", b"%0"]);

    // SAFETY: `p.c` is live and `pv` is writable and disjoint.
    assert_eq!(
        unsafe { mux_build_pane_prompt_view(p.c, p.now_ms, 0, 80, 24, &raw mut pv) },
        MUX_OK
    );
    // SAFETY: null out pointer tested against API guard.
    assert_eq!(
        unsafe { mux_build_pane_prompt_view(p.c, p.now_ms, 0, 80, 24, ptr::null_mut()) },
        MUX_BAD_ARGUMENT
    );
    assert_prompt_label_status(&p, MUX_ABSENT);

    let mut sv = MuxSwitchView::default();
    // SAFETY: `p.c` is live and `sv` is writable and disjoint.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(p.c, p.now_ms, 0, 80, 24, &raw mut sv) },
        MUX_OK
    );
    assert_switch_rows_status(&p, MUX_OK);
    // SAFETY: null out pointer tested against API guard.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(p.c, p.now_ms, 0, 80, 24, ptr::null_mut()) },
        MUX_BAD_ARGUMENT
    );
    assert_switch_rows_status(&p, MUX_ABSENT);

    // SAFETY: `p.c` is live and `sv` is writable and disjoint.
    assert_eq!(
        unsafe { mux_build_pane_switch_view(p.c, p.now_ms, 0, 80, 24, &raw mut sv) },
        MUX_OK
    );
    // SAFETY: overlapping pointer tested against API guard without writing.
    assert_eq!(
        unsafe {
            mux_build_pane_switch_view(p.c, p.now_ms, 0, 80, 24, p.c.cast::<MuxSwitchView>())
        },
        MUX_BAD_ARGUMENT
    );
    assert_switch_rows_status(&p, MUX_ABSENT);
}
