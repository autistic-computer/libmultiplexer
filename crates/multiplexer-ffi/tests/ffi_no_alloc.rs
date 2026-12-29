#![expect(
    unsafe_code,
    reason = "measures allocations across the exported C ABI drawing-path functions"
)]

use std::{alloc::System, ptr, sync::Mutex};

use multiplexer_ffi::{
    MuxBytes, MuxCaller, MuxClientConnect, MuxClientDetails, MuxClientView, MuxControlPaneOutput,
    MuxEngine, MuxLimits, MuxOutputCounters, MuxPaneClockSettings, MuxPaneCopySettings,
    MuxPaneFact, MuxPaneFactAnswer, MuxPaneFactQuery, MuxPaneFacts, MuxPaneMode, MuxPromptView,
    MuxReply, MuxRequest, MuxRequestHeadroom, MuxSessionInfo, MuxStartup, MuxSwitchView,
    MuxSwitchViewRow, MuxTreePreviewSlot, MuxTreeView, MuxTreeViewRow, MuxViewDisplayPaneEntry,
    MuxViewDisplayPanes, MuxViewMenu, MuxViewMenuRow, MuxViewPane, MuxViewPaneStatus, MuxViewPopup,
    MuxViewRange, MuxViewRun, MuxViewSpan, MuxViewStatusLine, mux_build_client_prompt_view,
    mux_build_client_view, mux_build_client_view_with_facts, mux_build_pane_prompt_view,
    mux_build_pane_switch_view, mux_build_pane_tree_view, mux_build_pane_tree_view_with_facts,
    mux_complete_popup_opened, mux_complete_started, mux_engine_create_with_startup,
    mux_engine_free, mux_next_reply, mux_next_request, mux_parse_key, mux_prompt_view_label,
    mux_prompt_view_ranges, mux_prompt_view_rendered, mux_prompt_view_span_links,
    mux_prompt_view_span_text, mux_prompt_view_spans, mux_prompt_view_text,
    mux_read_client_details, mux_read_client_key_table, mux_read_client_message,
    mux_read_client_name, mux_read_client_tty, mux_read_control_pane_output,
    mux_read_output_counters, mux_read_pane_clock_settings, mux_read_pane_copy_bytes,
    mux_read_pane_copy_settings, mux_read_pane_fact_bytes, mux_read_pane_facts, mux_read_pane_mode,
    mux_read_pane_start_command, mux_read_pane_tabs, mux_read_request_headroom,
    mux_read_session_group, mux_read_session_info, mux_read_session_name, mux_read_window_name,
    mux_submit_client_connect, mux_submit_command, mux_submit_key, mux_submit_pane_fact,
    mux_switch_view_filter, mux_switch_view_row_links, mux_switch_view_row_ranges,
    mux_switch_view_row_spans, mux_switch_view_row_text, mux_switch_view_rows,
    mux_tree_view_filter, mux_tree_view_help_line_links, mux_tree_view_help_line_ranges,
    mux_tree_view_help_line_spans, mux_tree_view_help_line_text, mux_tree_view_help_lines,
    mux_tree_view_missing_facts, mux_tree_view_preview_line_links,
    mux_tree_view_preview_line_ranges, mux_tree_view_preview_line_spans,
    mux_tree_view_preview_line_text, mux_tree_view_preview_lines,
    mux_tree_view_preview_slot_label_links, mux_tree_view_preview_slot_label_ranges,
    mux_tree_view_preview_slot_label_spans, mux_tree_view_preview_slot_label_text,
    mux_tree_view_preview_slots, mux_tree_view_preview_title, mux_tree_view_row_links,
    mux_tree_view_row_ranges, mux_tree_view_row_spans, mux_tree_view_row_text, mux_tree_view_rows,
    mux_tree_view_search, mux_tree_view_waiting_text, mux_view_display_panes_entries,
    mux_view_display_panes_entry_format_links, mux_view_display_panes_entry_format_ranges,
    mux_view_display_panes_entry_format_spans, mux_view_display_panes_entry_format_text,
    mux_view_display_panes_info, mux_view_menu_info, mux_view_menu_row_links,
    mux_view_menu_row_ranges, mux_view_menu_row_spans, mux_view_menu_row_text, mux_view_menu_rows,
    mux_view_menu_title_links, mux_view_menu_title_ranges, mux_view_menu_title_spans,
    mux_view_menu_title_text, mux_view_missing_facts, mux_view_override_links,
    mux_view_override_ranges, mux_view_override_raw_text, mux_view_override_spans,
    mux_view_override_text, mux_view_pane_status_lines, mux_view_pane_status_links,
    mux_view_pane_status_ranges, mux_view_pane_status_spans, mux_view_pane_status_text,
    mux_view_panes, mux_view_popup_info, mux_view_popup_title_links, mux_view_popup_title_ranges,
    mux_view_popup_title_spans, mux_view_popup_title_text, mux_view_runs,
    mux_view_status_line_info, mux_view_status_line_links, mux_view_status_line_ranges,
    mux_view_status_line_spans, mux_view_status_line_text,
};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

static SERIAL: Mutex<()> = Mutex::new(());

const MUX_OK: i32 = 0;
const MUX_ABSENT: i32 = 1;
const MUX_TOO_SMALL: i32 = -4;
const MUX_NEED_FACTS: i32 = -201;
const MUX_CLIENT_TERMINAL: u32 = 1;
const MUX_CLIENT_CONTROL: u32 = 2;
const MUX_CLIENT_PEER_SERVER_OWNER: u32 = 1;
const MUX_REQUEST_START_PANE: u32 = 1;
const MUX_REQUEST_COPY_MODE_ACTION: u32 = 17;
const MUX_REQUEST_OPEN_POPUP: u32 = 33;
const MUX_PANE_FACT_TITLE: u32 = 1;
const MUX_PANE_FACT_TABS: u32 = 19;
const MUX_PANE_BYTES_TITLE: u32 = 1;
const MUX_PANE_COPY_BYTES_SEARCH_TEXT: u32 = 1;
const MUX_FACT_QUERY_HISTORY_ALL_BYTES: u32 = 1;
const MUX_FACT_QUERY_PANE_SEARCH: u32 = 5;
const MUX_FACT_ANSWER_BYTES: u32 = 2;
const MUX_FACT_ANSWER_SEARCH: u32 = 3;
const MUX_SEARCH_MATCH_GLOB: u32 = 1;
const MUX_SEARCH_CASE_SENSITIVE: u32 = 1;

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
        history: multiplexer_ffi::MuxPaneHistory::default(),
        progress_bar: multiplexer_ffi::MuxPaneProgressBar::default(),
        colours: multiplexer_ffi::MuxPaneColours::default(),
        scroll_region: multiplexer_ffi::MuxPaneScrollRegion::default(),
        output: multiplexer_ffi::MuxPaneOutput::default(),
    }
}

fn mux_bytes(bytes: &[u8]) -> MuxBytes {
    MuxBytes {
        data: bytes.as_ptr(),
        len: bytes.len(),
    }
}

struct Rig {
    c: *mut MuxEngine,
    now_ms: u64,
    next_pid: u32,
}

impl Drop for Rig {
    fn drop(&mut self) {
        // SAFETY: `self.c` is owned by `Rig`.
        unsafe { mux_engine_free(self.c) };
    }
}

impl Rig {
    fn new() -> Self {
        let limits = MuxLimits {
            sessions: 8,
            windows: 16,
            links: 32,
            panes: 32,
            panes_per_window: 8,
            queue_depth: 32,
        };
        let startup = MuxStartup {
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
        let mut c = ptr::null_mut();
        // SAFETY: initialized structs and valid out pointer.
        assert_eq!(
            unsafe {
                mux_engine_create_with_startup(
                    &raw const limits,
                    &raw const startup,
                    ptr::null(),
                    &raw mut c,
                )
            },
            MUX_OK
        );
        Self {
            c,
            now_ms: 1_700_000_000_000,
            next_pid: 1000,
        }
    }

    fn drain(&mut self) {
        let mut req = MuxRequest::default();
        let mut buf = [0u8; 4096];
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
            } else if req.kind == MUX_REQUEST_OPEN_POPUP {
                // SAFETY: `self.c` is live.
                assert_eq!(
                    unsafe { mux_complete_popup_opened(self.c, self.now_ms, req.id) },
                    MUX_OK
                );
            }
        }
        let mut reply = zero_reply();
        for _ in 0..64 {
            // SAFETY: valid buffers.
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
        let cmd_args: Vec<MuxBytes> = argv.iter().map(|s| mux_bytes(s)).collect();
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
        let ptr = if client.is_some() {
            &raw const caller
        } else {
            ptr::null()
        };
        // SAFETY: `self.c` is live.
        assert_eq!(
            unsafe {
                mux_submit_command(self.c, self.now_ms, ptr, cmd_args.as_ptr(), cmd_args.len())
            },
            MUX_OK
        );
        self.drain();
    }

    fn connect(&mut self) {
        self.now_ms += 10;
        let spec = MuxClientConnect {
            name: mux_bytes(b"term0"),
            tty: mux_bytes(b"/dev/pts/0"),
            peer_user: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
            kind: MUX_CLIENT_TERMINAL,
            has_session: 1,
            session_id: 0,
            width: 100,
            height: 45,
            features: 1,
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
        self.drain();
    }

    fn connect_control(&mut self) {
        self.now_ms += 10;
        let spec = MuxClientConnect {
            name: mux_bytes(b"ctrl1"),
            tty: mux_bytes(b"/dev/pts/1"),
            peer_user: MuxBytes {
                data: ptr::null(),
                len: 0,
            },
            kind: MUX_CLIENT_CONTROL,
            has_session: 1,
            session_id: 0,
            width: 100,
            height: 45,
            features: 1,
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
        self.drain();
    }

    fn key(&mut self, name: &[u8]) {
        self.now_ms += 10;
        let mut raw = 0u64;
        // SAFETY: valid key slice.
        assert_eq!(
            unsafe { mux_parse_key(name.as_ptr(), name.len(), &raw mut raw) },
            MUX_OK
        );
        // SAFETY: `self.c` is live.
        assert_eq!(
            unsafe { mux_submit_key(self.c, self.now_ms, 0, raw) },
            MUX_OK
        );
        self.drain();
    }

    fn type_ascii(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.now_ms += 10;
            // SAFETY: `self.c` is live.
            assert_eq!(
                unsafe { mux_submit_key(self.c, self.now_ms, 0, u64::from(b)) },
                MUX_OK
            );
            self.drain();
        }
    }
}

fn assert_zero_allocs(label: &str, f: impl FnOnce()) {
    let reg = Region::new(GLOBAL);
    f();
    let stats = reg.change();
    assert_eq!(stats.allocations, 0, "{label}: allocations={stats:?}");
    assert_eq!(stats.reallocations, 0, "{label}: reallocations={stats:?}");
    assert_eq!(stats.deallocations, 0, "{label}: deallocations={stats:?}");
}

#[test]
fn warm_ffi_client_view_and_overlays_allocate_nothing() {
    let _guard = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.cmd(
        None,
        &[b"new-session", b"-d", b"-s", b"work", b"-n", b"main"],
    );
    rig.cmd(
        None,
        &[b"new-session", b"-d", b"-s", b"grp", b"-t", b"work"],
    );
    rig.connect();
    rig.cmd(
        None,
        &[b"set-option", b"-gw", b"pane-border-status", b"top"],
    );
    rig.cmd(None, &[b"split-window", b"-h"]);
    rig.cmd(Some(0), &[b"display-message", b"-c", b"term0", b"hello"]);

    let mut cv = MuxClientView::default();
    let mut panes = [MuxViewPane::default(); 8];
    let mut runs = vec![MuxViewRun::default(); 4096];
    let mut sl = MuxViewStatusLine::default();
    let mut spans = [MuxViewSpan::default(); 256];
    let mut ranges = [MuxViewRange::default(); 64];
    let mut psl = [MuxViewPaneStatus::default(); 8];
    let mut dp = MuxViewDisplayPanes::default();
    let mut dpe = [MuxViewDisplayPaneEntry::default(); 8];
    let mut bytes = [0u8; 4096];
    let mut len = 0usize;

    let mut base_pass = || {
        // SAFETY: all buffers live and disjoint from `rig.c`.
        unsafe {
            assert_eq!(
                mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cv),
                MUX_OK
            );
            assert_eq!(
                mux_view_panes(rig.c, ptr::null_mut(), 0, &raw mut len),
                MUX_TOO_SMALL
            );
            assert_eq!(
                mux_view_panes(rig.c, panes.as_mut_ptr(), panes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_runs(rig.c, ptr::null_mut(), 0, &raw mut len),
                MUX_TOO_SMALL
            );
            assert_eq!(
                mux_view_runs(rig.c, runs.as_mut_ptr(), runs.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(mux_view_status_line_info(rig.c, 0, &raw mut sl), MUX_OK);
            assert_eq!(
                mux_view_status_line_spans(rig.c, 0, spans.as_mut_ptr(), spans.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_status_line_ranges(
                    rig.c,
                    0,
                    ranges.as_mut_ptr(),
                    ranges.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_view_status_line_text(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_status_line_links(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_pane_status_lines(rig.c, psl.as_mut_ptr(), psl.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_pane_status_spans(rig.c, 0, spans.as_mut_ptr(), spans.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_pane_status_ranges(
                    rig.c,
                    0,
                    ranges.as_mut_ptr(),
                    ranges.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_view_pane_status_text(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_pane_status_links(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_override_spans(rig.c, spans.as_mut_ptr(), spans.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_override_ranges(rig.c, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_override_text(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_override_links(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_override_raw_text(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
        }
    };
    base_pass();
    assert_zero_allocs("warm client view + pane status + override", base_pass);

    rig.cmd(Some(0), &[b"display-panes"]);
    let mut dp_pass = || {
        // SAFETY: all buffers live and disjoint from `rig.c`.
        unsafe {
            assert_eq!(
                mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cv),
                MUX_OK
            );
            assert_eq!(mux_view_display_panes_info(rig.c, &raw mut dp), MUX_OK);
            assert_eq!(
                mux_view_display_panes_entries(rig.c, ptr::null_mut(), 0, &raw mut len),
                MUX_TOO_SMALL
            );
            assert_eq!(
                mux_view_display_panes_entries(rig.c, dpe.as_mut_ptr(), dpe.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_display_panes_entry_format_spans(
                    rig.c,
                    0,
                    spans.as_mut_ptr(),
                    spans.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_view_display_panes_entry_format_ranges(
                    rig.c,
                    0,
                    ranges.as_mut_ptr(),
                    ranges.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_view_display_panes_entry_format_text(
                    rig.c,
                    0,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_view_display_panes_entry_format_links(
                    rig.c,
                    0,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
        }
    };
    dp_pass();
    assert_zero_allocs("warm display-panes view", dp_pass);

    rig.key(b"q");
    rig.cmd(
        Some(0),
        &[b"display-menu", b"-T", b"Menu", b"One", b"1", b""],
    );
    let mut menu = MuxViewMenu::default();
    let mut mrows = [MuxViewMenuRow::default(); 8];
    let mut menu_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(
                mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cv),
                MUX_OK
            );
            assert_eq!(mux_view_menu_info(rig.c, &raw mut menu), MUX_OK);
            assert_eq!(
                mux_view_menu_title_spans(rig.c, spans.as_mut_ptr(), spans.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_menu_title_ranges(rig.c, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_menu_title_text(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_menu_title_links(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_menu_rows(rig.c, mrows.as_mut_ptr(), mrows.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_menu_row_spans(rig.c, 0, spans.as_mut_ptr(), spans.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_menu_row_ranges(rig.c, 0, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_menu_row_text(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_menu_row_links(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
        }
    };
    menu_pass();
    assert_zero_allocs("warm menu view", menu_pass);

    rig.key(b"q");
    rig.cmd(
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
            b"Pop",
            b"-E",
            b"cat",
        ],
    );
    let mut pop = MuxViewPopup::default();
    let mut pop_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(
                mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cv),
                MUX_OK
            );
            assert_eq!(mux_view_popup_info(rig.c, &raw mut pop), MUX_OK);
            assert_eq!(
                mux_view_popup_title_spans(rig.c, spans.as_mut_ptr(), spans.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_popup_title_ranges(rig.c, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_popup_title_text(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_view_popup_title_links(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
        }
    };
    pop_pass();
    assert_zero_allocs("warm popup view", pop_pass);

    rig.cmd(None, &[b"display-popup", b"-C", b"-c", b"term0"]);
    rig.cmd(
        None,
        &[b"set-option", b"-g", b"status-format[0]", b"#{C:needle}"],
    );
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_client_view(rig.c, rig.now_ms, 0, &raw mut cv) },
        MUX_NEED_FACTS
    );
    let mut missing_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(
                mux_view_missing_facts(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
        }
    };
    missing_pass();
    assert_zero_allocs("warm view missing facts reader", missing_pass);

    let pat = b"needle";
    let client_answers = [MuxPaneFactAnswer {
        query: MuxPaneFactQuery {
            kind: MUX_FACT_QUERY_PANE_SEARCH,
            pane_id: 2,
            param0: MUX_SEARCH_MATCH_GLOB,
            param1: MUX_SEARCH_CASE_SENSITIVE,
            param2: 0,
            pad: 0,
            pattern: mux_bytes(pat),
        },
        value_kind: MUX_FACT_ANSWER_SEARCH,
        has_matched_row: 1,
        matched_row: 2,
        pad: 0,
        bytes: MuxBytes {
            data: ptr::null(),
            len: 0,
        },
    }];
    let mut client_with_facts_pass = || {
        // SAFETY: all buffers live and disjoint from `rig.c`.
        unsafe {
            assert_eq!(
                mux_build_client_view_with_facts(
                    rig.c,
                    rig.now_ms,
                    0,
                    client_answers.as_ptr(),
                    client_answers.len(),
                    &raw mut cv,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len,
                ),
                MUX_OK
            );
            assert_eq!(len, 0);
        }
    };
    client_with_facts_pass();
    assert_zero_allocs(
        "warm client view with non-empty facts",
        client_with_facts_pass,
    );
}

#[test]
fn warm_ffi_mode_views_and_readers_allocate_nothing() {
    let _guard = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.cmd(
        None,
        &[b"new-session", b"-d", b"-s", b"work", b"-n", b"main"],
    );
    rig.cmd(
        None,
        &[b"new-session", b"-d", b"-s", b"grp", b"-t", b"work"],
    );
    rig.connect();
    rig.connect_control();
    rig.cmd(None, &[b"split-window", b"-h"]);
    rig.cmd(
        None,
        &[b"set-option", b"-gw", b"pane-border-status", b"top"],
    );
    let tabs = [8u32, 16];
    let title_fact = MuxPaneFact {
        kind: MUX_PANE_FACT_TITLE,
        bytes: mux_bytes(b"shell"),
        ..zero_pane_fact()
    };
    let tabs_fact = MuxPaneFact {
        kind: MUX_PANE_FACT_TABS,
        tabs: tabs.as_ptr(),
        tabs_count: tabs.len(),
        ..zero_pane_fact()
    };
    // SAFETY: `rig.c` is live.
    unsafe {
        assert_eq!(
            mux_submit_pane_fact(rig.c, rig.now_ms, 0, &raw const title_fact),
            MUX_OK
        );
        assert_eq!(
            mux_submit_pane_fact(rig.c, rig.now_ms, 0, &raw const tabs_fact),
            MUX_OK
        );
    }
    rig.cmd(Some(0), &[b"display-message", b"-c", b"term0", b"msg"]);
    rig.cmd(Some(0), &[b"copy-mode", b"-t", b"%0"]);
    rig.cmd(
        Some(0),
        &[b"send-keys", b"-t", b"%0", b"-X", b"search-forward", b"foo"],
    );

    let mut sinfo = MuxSessionInfo::default();
    let mut cdet = MuxClientDetails::default();
    let mut cpo = MuxControlPaneOutput::default();
    let mut pfacts = MuxPaneFacts::default();
    let mut pmode = MuxPaneMode::default();
    let mut pclock = MuxPaneClockSettings::default();
    let mut pcopy = MuxPaneCopySettings::default();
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
    let mut tab_out = [0u32; 8];
    let mut bytes = [0u8; 4096];
    let mut len = 0usize;

    let mut read_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(mux_read_session_info(rig.c, 0, &raw mut sinfo), MUX_OK);
            assert_eq!(
                mux_read_session_name(rig.c, 0, ptr::null_mut(), 0, &raw mut len),
                MUX_TOO_SMALL
            );
            assert_eq!(
                mux_read_session_name(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_read_session_group(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_read_window_name(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(mux_read_client_details(rig.c, 0, &raw mut cdet), MUX_OK);
            assert_eq!(
                mux_read_client_name(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_read_client_tty(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_read_client_key_table(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_read_client_message(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_read_control_pane_output(rig.c, 1, 0, &raw mut cpo),
                MUX_OK
            );
            assert_eq!(mux_read_pane_facts(rig.c, 0, &raw mut pfacts), MUX_OK);
            assert_eq!(
                mux_read_pane_fact_bytes(
                    rig.c,
                    0,
                    MUX_PANE_BYTES_TITLE,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_read_pane_tabs(rig.c, 0, tab_out.as_mut_ptr(), tab_out.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(mux_read_pane_mode(rig.c, 0, &raw mut pmode), MUX_OK);
            assert_eq!(
                mux_read_pane_clock_settings(rig.c, rig.now_ms, 0, &raw mut pclock),
                MUX_OK
            );
            assert_eq!(
                mux_read_pane_copy_settings(rig.c, rig.now_ms, 0, &raw mut pcopy),
                MUX_OK
            );
            assert_eq!(
                mux_read_pane_copy_bytes(
                    rig.c,
                    0,
                    MUX_PANE_COPY_BYTES_SEARCH_TEXT,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_read_pane_start_command(
                    rig.c,
                    0,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(mux_read_output_counters(rig.c, &raw mut counters), MUX_OK);
            assert_eq!(mux_read_request_headroom(rig.c, &raw mut headroom), MUX_OK);
        }
    };
    read_pass();
    assert_zero_allocs("warm direct readers + copy/clock settings", read_pass);

    rig.cmd(Some(0), &[b"choose-tree", b"-t", b"%2"]);
    rig.key(b"f");
    rig.type_ascii(b"1");
    rig.key(b"Enter");
    rig.key(b"C-s");
    rig.type_ascii(b"w");
    rig.key(b"Enter");
    rig.key(b"g");
    rig.key(b"F1");

    let mut tv = MuxTreeView::default();
    let mut trows = [MuxTreeViewRow::default(); 64];
    let mut slots = [MuxTreePreviewSlot::default(); 16];
    let mut lines = [MuxViewStatusLine::default(); 64];
    let mut spans = [MuxViewSpan::default(); 256];
    let mut ranges = [MuxViewRange::default(); 64];
    let mut tree_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(
                mux_build_pane_tree_view(rig.c, rig.now_ms, 2, 100, 45, &raw mut tv),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_rows(rig.c, ptr::null_mut(), 0, &raw mut len),
                MUX_TOO_SMALL
            );
            assert_eq!(
                mux_tree_view_rows(rig.c, trows.as_mut_ptr(), trows.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_row_spans(rig.c, 0, spans.as_mut_ptr(), spans.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_row_ranges(rig.c, 0, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_row_text(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_row_links(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_filter(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_search(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_title(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_slots(rig.c, slots.as_mut_ptr(), slots.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_slot_label_spans(
                    rig.c,
                    0,
                    spans.as_mut_ptr(),
                    spans.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_slot_label_ranges(
                    rig.c,
                    0,
                    ranges.as_mut_ptr(),
                    ranges.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_slot_label_text(
                    rig.c,
                    0,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_slot_label_links(
                    rig.c,
                    0,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_help_lines(rig.c, lines.as_mut_ptr(), lines.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_help_line_spans(
                    rig.c,
                    0,
                    spans.as_mut_ptr(),
                    spans.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_help_line_ranges(
                    rig.c,
                    0,
                    ranges.as_mut_ptr(),
                    ranges.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_help_line_text(
                    rig.c,
                    0,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_help_line_links(
                    rig.c,
                    0,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
        }
    };
    tree_pass();
    assert_zero_allocs("warm tree view", tree_pass);

    rig.key(b"F1");
    rig.key(b"i");
    let mut info_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(
                mux_build_pane_tree_view(rig.c, rig.now_ms, 2, 100, 45, &raw mut tv),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_lines(rig.c, lines.as_mut_ptr(), lines.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_line_spans(
                    rig.c,
                    0,
                    spans.as_mut_ptr(),
                    spans.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_line_ranges(
                    rig.c,
                    0,
                    ranges.as_mut_ptr(),
                    ranges.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_line_text(
                    rig.c,
                    0,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_preview_line_links(
                    rig.c,
                    0,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len
                ),
                MUX_OK
            );
        }
    };
    info_pass();
    assert_zero_allocs("warm tree info preview", info_pass);

    let mut tree_with_facts_empty_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(
                mux_build_pane_tree_view_with_facts(
                    rig.c,
                    rig.now_ms,
                    2,
                    100,
                    45,
                    ptr::null(),
                    0,
                    &raw mut tv,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len,
                ),
                MUX_OK
            );
            assert_eq!(len, 0);
        }
    };
    tree_with_facts_empty_pass();
    assert_zero_allocs("warm tree view with facts", tree_with_facts_empty_pass);

    rig.key(b"q");
    rig.cmd(
        None,
        &[
            b"set-option",
            b"-g",
            b"@noallocfact",
            b"v=#{history_all_bytes}",
        ],
    );
    rig.cmd(
        Some(0),
        &[
            b"customize-mode",
            b"-t",
            b"%2",
            b"-f",
            b"#{==:#{option_name},@noallocfact}",
        ],
    );
    rig.key(b"Down");
    rig.key(b"Right");
    rig.key(b"Down");
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_build_pane_tree_view(rig.c, rig.now_ms, 2, 100, 45, &raw mut tv) },
        MUX_NEED_FACTS
    );
    let mut tree_missing_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(
                mux_tree_view_missing_facts(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
        }
    };
    tree_missing_pass();
    assert_zero_allocs("warm tree view missing facts reader", tree_missing_pass);

    let fact_bytes = b"42";
    let tree_answers = [MuxPaneFactAnswer {
        query: MuxPaneFactQuery {
            kind: MUX_FACT_QUERY_HISTORY_ALL_BYTES,
            pane_id: 2,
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
        bytes: mux_bytes(fact_bytes),
    }];
    let mut tree_with_facts_nonempty_pass = || {
        // SAFETY: all buffers live and disjoint from `rig.c`.
        unsafe {
            assert_eq!(
                mux_build_pane_tree_view_with_facts(
                    rig.c,
                    rig.now_ms,
                    2,
                    100,
                    45,
                    tree_answers.as_ptr(),
                    tree_answers.len(),
                    &raw mut tv,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &raw mut len,
                ),
                MUX_OK
            );
            assert_eq!(len, 0);
        }
    };
    tree_with_facts_nonempty_pass();
    assert_zero_allocs(
        "warm tree view with non-empty facts",
        tree_with_facts_nonempty_pass,
    );

    rig.key(b"q");
    rig.cmd(None, &[b"set-option", b"-gu", b"@noallocfact"]);
    rig.cmd(None, &[b"set-buffer", b"-b", b"nb0", b"hello"]);
    rig.cmd(Some(0), &[b"choose-buffer", b"-t", b"%2"]);
    rig.now_ms += 10;
    // SAFETY: `rig.c` is live.
    assert_eq!(
        unsafe { mux_submit_key(rig.c, rig.now_ms, 0, u64::from(b'e')) },
        MUX_OK
    );
    let mut wait_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(
                mux_build_pane_tree_view(rig.c, rig.now_ms, 2, 100, 45, &raw mut tv),
                MUX_OK
            );
            assert_eq!(
                mux_tree_view_waiting_text(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(&bytes[..len], b"WAITING FOR EDITOR");
        }
    };
    wait_pass();
    assert_zero_allocs("warm tree waiting box", wait_pass);
    rig.key(b"q");
    rig.cmd(Some(0), &[b"switch-mode", b"-t", b"%2"]);
    rig.type_ascii(b"w");
    rig.cmd(Some(0), &[b"command-prompt", b"-p", b"go"]);
    rig.type_ascii(b"hi");
    let mut sv = MuxSwitchView::default();
    let mut srows = [MuxSwitchViewRow::default(); 32];
    let mut pv = MuxPromptView::default();
    let mut sw_pass = || {
        // SAFETY: all buffers live and disjoint.
        unsafe {
            assert_eq!(
                mux_build_pane_switch_view(rig.c, rig.now_ms, 2, 100, 45, &raw mut sv),
                MUX_OK
            );
            assert_eq!(
                mux_switch_view_filter(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_switch_view_rows(rig.c, srows.as_mut_ptr(), srows.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_switch_view_row_spans(rig.c, 0, spans.as_mut_ptr(), spans.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_switch_view_row_ranges(
                    rig.c,
                    0,
                    ranges.as_mut_ptr(),
                    ranges.len(),
                    &raw mut len
                ),
                MUX_OK
            );
            assert_eq!(
                mux_switch_view_row_text(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_switch_view_row_links(rig.c, 0, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_build_pane_prompt_view(rig.c, rig.now_ms, 2, 100, 45, &raw mut pv),
                MUX_OK
            );
            assert_eq!(
                mux_prompt_view_label(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_prompt_view_text(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_prompt_view_rendered(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_prompt_view_spans(rig.c, spans.as_mut_ptr(), spans.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_prompt_view_ranges(rig.c, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_prompt_view_span_text(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_prompt_view_span_links(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_build_client_prompt_view(rig.c, rig.now_ms, 0, 100, &raw mut pv),
                MUX_OK
            );
            assert_eq!(
                mux_prompt_view_label(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
            assert_eq!(
                mux_prompt_view_text(rig.c, bytes.as_mut_ptr(), bytes.len(), &raw mut len),
                MUX_OK
            );
        }
    };
    sw_pass();
    assert_zero_allocs("warm switch + pane/client prompt views", sw_pass);
}
