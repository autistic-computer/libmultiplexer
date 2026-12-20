#![expect(
    unsafe_code,
    reason = "exercises the exported C ABI functions directly"
)]

use std::ptr;

use multiplexer_ffi::{
    MuxAccountNameAnswer, MuxBytes, MuxCaller, MuxCapturePaneRequest, MuxClientConnect,
    MuxClientInfo, MuxClientView, MuxCopyDone, MuxCopyModeRequest, MuxEngine, MuxEnvPair, MuxFixes,
    MuxFormatTarget, MuxHostInfo, MuxLimits, MuxMouseEvent, MuxPaneColours, MuxPaneCursor,
    MuxPaneFact, MuxPaneFactAnswer, MuxPaneFactQuery, MuxPaneHistory, MuxPaneKeyModes,
    MuxPaneOutput, MuxPaneProgressBar, MuxPaneRect, MuxPaneScrollRegion, MuxPaneShellMark,
    MuxPopupFact, MuxReply, MuxRequest, MuxStartup, MuxViewMenu, MuxViewMenuRow, MuxViewPane,
    MuxViewPaneStatus, MuxViewPopup, MuxViewRange, MuxViewRun, MuxViewSpan, MuxViewStatusLine,
    MuxWindowInfo, mux_begin_startup_config, mux_build_client_view,
    mux_build_client_view_with_facts, mux_complete_account_names_resolved,
    mux_complete_account_resolved, mux_complete_clear_pane_history, mux_complete_copy_mode,
    mux_complete_executable_checked, mux_complete_failed, mux_complete_file_read,
    mux_complete_file_written, mux_complete_glob, mux_complete_job, mux_complete_jobs_report,
    mux_complete_pane_captured, mux_complete_pane_facts, mux_complete_pane_input_finished,
    mux_complete_pipe_opened, mux_complete_popup_opened, mux_complete_started,
    mux_complete_temp_file_created, mux_complete_terminals_report, mux_complete_trim_pane_history,
    mux_deadline, mux_engine_create, mux_engine_create_with_startup, mux_engine_free,
    mux_expand_format, mux_finish_startup_config, mux_last_error, mux_next_reply, mux_next_request,
    mux_parse_key, mux_read_client_info, mux_read_clients, mux_read_panes, mux_read_sessions,
    mux_read_window_info, mux_read_window_panes, mux_read_windows, mux_set_host_info,
    mux_submit_client_attach, mux_submit_client_connect, mux_submit_client_disconnect,
    mux_submit_client_focus, mux_submit_client_resize, mux_submit_client_theme, mux_submit_command,
    mux_submit_command_text, mux_submit_deadline, mux_submit_event, mux_submit_job_output,
    mux_submit_key, mux_submit_mouse, mux_submit_pane_activity, mux_submit_pane_bell,
    mux_submit_pane_exited, mux_submit_pane_fact, mux_submit_pane_pipe_closed,
    mux_submit_pane_set_clipboard, mux_submit_pane_set_clipboard_selection,
    mux_submit_pane_shell_mark, mux_submit_popup_exited, mux_submit_popup_fact, mux_take_fixes,
    mux_view_menu_info, mux_view_menu_row_spans, mux_view_menu_row_text, mux_view_menu_rows,
    mux_view_menu_title_text, mux_view_override_raw_text, mux_view_override_spans,
    mux_view_override_text, mux_view_pane_status_lines, mux_view_pane_status_text, mux_view_panes,
    mux_view_popup_info, mux_view_popup_title_links, mux_view_popup_title_spans,
    mux_view_popup_title_text, mux_view_runs, mux_view_status_line_info,
    mux_view_status_line_ranges, mux_view_status_line_spans, mux_view_status_line_text,
};

const MUX_OK: i32 = 0;
const MUX_ABSENT: i32 = 1;
const MUX_BAD_ARGUMENT: i32 = -1;
const MUX_INVALID_LIMIT: i32 = -3;
const MUX_TOO_SMALL: i32 = -4;
const MUX_TOO_LARGE: i32 = -5;
const MUX_NEED_FACTS: i32 = -201;

const MUX_CLIENT_TERMINAL: u32 = 1;
const MUX_TERM_FEATURE_CLIPBOARD: u32 = 1 << 1;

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

const MUX_CURSOR_SHAPE_BAR: u32 = 3;

const MUX_PROGRESS_BAR_NORMAL: u32 = 1;
const MUX_CAPTURE_RESULT_BYTES: u32 = 1;
const MUX_CAPTURE_RESULT_NO_ALTERNATE_SCREEN: u32 = 2;
const MUX_CLEAR_HYPERLINKS_CLEAR: u32 = 2;
const MUX_PIPE_DIR_INPUT: u32 = 2;
const MUX_FACT_QUERY_HISTORY_ALL_BYTES: u32 = 1;
const MUX_FACT_QUERY_PANE_SEARCH: u32 = 5;
const MUX_SEARCH_MATCH_GLOB: u32 = 1;
const MUX_SEARCH_CASE_SENSITIVE: u32 = 1;
const MUX_FACT_ANSWER_BYTES: u32 = 2;
const MUX_FACT_ANSWER_SEARCH: u32 = 3;

const MUX_TERM_MODE_FOCUS_EVENTS: u32 = 1 << 0;
const MUX_TERM_MODE_THEME_UPDATES: u32 = 1 << 1;
const MUX_TERM_MODE_INSERT: u32 = 1 << 2;
const MUX_TERM_MODE_WRAP: u32 = 1 << 4;
const MUX_TERM_MODE_SYNCHRONIZED_OUTPUT: u32 = 1 << 5;

const MUX_MOUSE_MODE_STANDARD: u32 = 0x0020;
const MUX_MOUSE_MODE_SGR: u32 = 0x0200;

const MUX_MOUSE_EVENT_DOWN: u32 = 1;
const MUX_MOUSE_EVENT_UP: u32 = 2;
const MUX_MOUSE_EVENT_MOVE: u32 = 4;

const MUX_MOUSE_BUTTON_1: u32 = 1;
const MUX_MOUSE_ENCODING_SGR: u32 = 1;
const MUX_MOUSE_ENCODING_LEGACY: u32 = 2;

const MUX_CLIENT_PEER_SERVER_OWNER: u32 = 1;
const MUX_CLIENT_PEER_CREDENTIALS: u32 = 2;
const MUX_CLIENT_PEER_UNKNOWN: u32 = 3;

const MUX_CLIENT_THEME_DARK: u32 = 2;

const MUX_SHELL_MARK_PROMPT: u32 = 1;
const MUX_SHELL_MARK_COMMAND_FINISHED: u32 = 3;

const MUX_STATUS_OVERRIDE_MESSAGE: u32 = 1;
const MUX_VIEW_PANE_ACTIVE: u32 = 1 << 0;

const MUX_REQUEST_START_PANE: u32 = 1;
const MUX_REQUEST_RESIZE_PANE: u32 = 2;
const MUX_REQUEST_CLOSE_PANE: u32 = 5;
const MUX_REQUEST_RUN_JOB: u32 = 6;
const MUX_REQUEST_READ_FILE: u32 = 7;
const MUX_REQUEST_WRITE_FILE: u32 = 8;
const MUX_REQUEST_CLIENT_BYTES: u32 = 11;
const MUX_REQUEST_LOCK_CLIENT: u32 = 14;
const MUX_REQUEST_SET_CLIPBOARD: u32 = 16;
const MUX_REQUEST_COPY_MODE_ACTION: u32 = 17;
const MUX_REQUEST_STOP_SERVER: u32 = 18;
const MUX_REQUEST_EXEC_CLIENT: u32 = 19;
const MUX_REQUEST_REDRAW_CLIENT: u32 = 20;
const MUX_REQUEST_QUERY_CLIPBOARD: u32 = 21;
const MUX_REQUEST_REPORT_PANE_COLOURS: u32 = 22;
const MUX_REQUEST_CLIENT_MESSAGE: u32 = 23;
const MUX_REQUEST_PROMPT_OPENED: u32 = 24;
const MUX_REQUEST_QUERY_TERMINAL_COLOURS: u32 = 25;
const MUX_REQUEST_CAPTURE_PANE: u32 = 26;
const MUX_REQUEST_CLEAR_PANE_HISTORY: u32 = 27;
const MUX_REQUEST_OPEN_PANE_PIPE: u32 = 28;
const MUX_REQUEST_TRIM_PANE_HISTORY: u32 = 30;
const MUX_REQUEST_FEED_PANE_INPUT: u32 = 31;
const MUX_REQUEST_QUERY_PANE_FACTS: u32 = 32;
const MUX_REQUEST_OPEN_POPUP: u32 = 33;
const MUX_REQUEST_WRITE_POPUP: u32 = 35;
const MUX_REQUEST_CLOSE_POPUP: u32 = 36;
const MUX_REQUEST_CREATE_TEMP_FILE: u32 = 37;
const MUX_REQUEST_REMOVE_FILE: u32 = 38;
const MUX_REQUEST_LOOKUP_ACCOUNT: u32 = 39;
const MUX_REQUEST_QUERY_TERMINALS: u32 = 40;
const MUX_REQUEST_QUERY_JOBS: u32 = 41;
const MUX_REQUEST_CHECK_EXECUTABLE: u32 = 42;
const MUX_REQUEST_CANCEL_JOB: u32 = 43;
const MUX_REQUEST_CANCEL_PANE_INPUT: u32 = 44;
const MUX_REQUEST_LOOKUP_ACCOUNT_NAMES: u32 = 45;

const MUX_POPUP_FACT_KEY_MODES: u32 = 1;
const MUX_EXECUTABLE_OK: u32 = 1;
const MUX_EXIT_EXITED: u32 = 1;

const MUX_REQ_FLAG_HAS_CLIENT: u32 = 1 << 1;
const MUX_REQ_FLAG_HAS_PANE: u32 = 1 << 4;
const MUX_REQ_FLAG_IGNORE_KEYS: u32 = 1 << 5;
const MUX_REQ_FLAG_IGNORE_STYLES: u32 = 1 << 6;
const MUX_REQ_FLAG_HAS_SELECTION: u32 = 1 << 7;
const MUX_PANE_START_SHELL_COMMAND: u32 = 2;
const MUX_REDRAW_STATUS: u32 = 2;
const MUX_PROMPT_FREEZE: u32 = 1;
const MUX_PROMPT_NO_FREEZE: u32 = 2;

const MUX_JOB_STDERR_DISCARD: u32 = 1;
const MUX_JOB_STDERR_CAPTURE: u32 = 2;
const MUX_JOB_OUTPUT_ON_EXIT: u32 = 1;
const MUX_JOB_OUTPUT_STREAM: u32 = 2;

const MUX_FILE_WRITE_TRUNCATE: u32 = 1;
const MUX_FILE_WRITE_APPEND: u32 = 2;
const MUX_COPY_CMD_PAGE_UP: u32 = 57;

const MUX_REPLY_OK: u32 = 1;
const MUX_REPLY_OK_RAW: u32 = 2;
const MUX_REPLY_ERROR: u32 = 3;
const MUX_REPLY_NOT_BUILT: u32 = 4;
const MUX_REPLY_CLIENT_CONNECTED: u32 = 5;
const MUX_REPLY_EXIT_STATUS: u32 = 6;

const SENTINEL_BYTE: u8 = 0xA5;
const SENTINEL_U32: u32 = 0xDEAD_BEEF;
const SENTINEL_U64: u64 = 0xCAFE_BABE_1234_5678;
const SENTINEL_LEN: usize = 0x5555;

fn test_limits() -> MuxLimits {
    MuxLimits {
        sessions: 8,
        windows: 16,
        links: 32,
        panes: 32,
        panes_per_window: 8,
        queue_depth: 16,
    }
}

fn mux_bytes(slice: &[u8]) -> MuxBytes {
    MuxBytes {
        data: slice.as_ptr(),
        len: slice.len(),
    }
}

fn empty_bytes() -> MuxBytes {
    MuxBytes {
        data: ptr::null(),
        len: 0,
    }
}

fn empty_fact() -> MuxPaneFact {
    MuxPaneFact {
        kind: 0,
        value: 0,
        bytes: empty_bytes(),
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

fn empty_caller() -> MuxCaller {
    MuxCaller {
        directory: empty_bytes(),
        home: empty_bytes(),
        environment: ptr::null(),
        environment_count: 0,
        client_id: 0,
        has_client: 0,
        has_directory: 0,
        has_home: 0,
    }
}

fn to_mux_bytes(args: &[&[u8]]) -> Vec<MuxBytes> {
    args.iter().map(|arg| mux_bytes(arg)).collect()
}

fn sentinel_request() -> MuxRequest {
    MuxRequest {
        id: SENTINEL_U64,
        target_request_id: SENTINEL_U64,
        kind: SENTINEL_U32,
        needs_completion: SENTINEL_U32,
        flags: SENTINEL_U32,
        pane_id: SENTINEL_U32,
        source_pane_id: SENTINEL_U32,
        client_id: SENTINEL_U32,
        width: SENTINEL_U32,
        height: SENTINEL_U32,
        mode: SENTINEL_U32,
        delay_ms: SENTINEL_U32,
        argument_count: SENTINEL_U32,
        env_count: SENTINEL_U32,
        job_output_mode: SENTINEL_U32,
        copy_mode: MuxCopyModeRequest {
            command: SENTINEL_U32,
            repeat_count: SENTINEL_U32,
            action_flags: SENTINEL_U32,
            action_param: SENTINEL_U32,
            action_prefix_byte: SENTINEL_U32,
            settings_source: SENTINEL_U32,
            settings_mode_keys: SENTINEL_U32,
            settings_cursor_drag: SENTINEL_U32,
            settings_line_selection: SENTINEL_U32,
            settings_selection_mode: SENTINEL_U32,
            settings_flags: SENTINEL_U32,
            settings_line_numbers: SENTINEL_U32,
            settings_line_numbers_option: SENTINEL_U32,
            settings_recentre_state: SENTINEL_U32,
            search_direction: SENTINEL_U32,
            search_last_direction: SENTINEL_U32,
            search_kind: SENTINEL_U32,
            jump_kind: SENTINEL_U32,
            action_x: SENTINEL_U32,
            action_y: SENTINEL_U32,
        },
        capture: MuxCapturePaneRequest {
            source_kind: SENTINEL_U32,
            screen: SENTINEL_U32,
            content: SENTINEL_U32,
            start_kind: SENTINEL_U32,
            start_line: -1,
            end_kind: SENTINEL_U32,
            end_line: -1,
            sequences: SENTINEL_U32,
            escape: SENTINEL_U32,
            line_numbers: SENTINEL_U32,
            line_flags: SENTINEL_U32,
            line_time: SENTINEL_U32,
            wrapped_lines: SENTINEL_U32,
            empty_cells: SENTINEL_U32,
            trailing_spaces: SENTINEL_U32,
        },
    }
}

fn sentinel_reply() -> MuxReply {
    MuxReply {
        command_id: SENTINEL_U32,
        has_command_id: SENTINEL_U32,
        kind: SENTINEL_U32,
        line_count: SENTINEL_U32,
        client_id: SENTINEL_U32,
        exit_status: SENTINEL_U32,
    }
}

fn sentinel_fixes() -> MuxFixes {
    MuxFixes {
        count: SENTINEL_U32,
        dropped: SENTINEL_U32,
    }
}

fn sentinel_window_info() -> MuxWindowInfo {
    MuxWindowInfo {
        id: SENTINEL_U32,
        width: SENTINEL_U32,
        height: SENTINEL_U32,
        active_pane_id: SENTINEL_U32,
        pane_count: SENTINEL_U32,
    }
}

fn sentinel_pane_rect() -> MuxPaneRect {
    MuxPaneRect {
        id: SENTINEL_U32,
        window_id: SENTINEL_U32,
        index: SENTINEL_U32,
        x: -77,
        y: -88,
        width: SENTINEL_U32,
        height: SENTINEL_U32,
        pid: SENTINEL_U32,
        flags: SENTINEL_U32,
        full_x: -77,
        full_y: -88,
        full_width: SENTINEL_U32,
        full_height: SENTINEL_U32,
        active_point: SENTINEL_U32,
    }
}

fn sentinel_client_info() -> MuxClientInfo {
    MuxClientInfo {
        id: SENTINEL_U32,
        has_session: SENTINEL_U32,
        session_id: SENTINEL_U32,
        has_window: SENTINEL_U32,
        current_window_id: SENTINEL_U32,
        current_window_index: SENTINEL_U32,
    }
}

fn decode_records(bytes: &[u8], expected_count: u32) -> Vec<&[u8]> {
    let mut offset = 0_usize;
    let mut out = Vec::new();
    for _ in 0..expected_count {
        let len = u32::from_le_bytes(
            bytes[offset..offset + 4]
                .try_into()
                .expect("record length prefix"),
        ) as usize;
        offset += 4;
        out.push(&bytes[offset..offset + len]);
        offset += len;
    }
    assert_eq!(offset, bytes.len());
    out
}

unsafe fn create_started_session(engine: *mut MuxEngine, now_ms: &mut u64, name: &[u8]) {
    let args = to_mux_bytes(&[b"new-session", b"-d", b"-s", name, b"cat", b"-"]);
    // SAFETY: caller passes a valid live engine handle.
    unsafe {
        assert_eq!(
            mux_submit_command(engine, *now_ms, ptr::null(), args.as_ptr(), args.len()),
            MUX_OK
        );
        *now_ms += 1;
        let mut req = sentinel_request();
        let mut buf = [0_u8; 256];
        let mut len = 0_usize;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_START_PANE);
        assert_eq!(mux_complete_started(engine, *now_ms, req.id, 1000), MUX_OK);
        *now_ms += 1;
        let mut reply = sentinel_reply();
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
    }
}

#[test]
fn finding1_borrowing_overlap_alignment_and_no_pointer_retention() {
    let limits = test_limits();
    let mut engine: *mut MuxEngine = ptr::null_mut();

    // SAFETY: exercises explicit overlap, alignment, and caller-buffer reuse rules.
    unsafe {
        let mut create_storage = [0_u64; 8];
        let overlap_limits = create_storage.as_ptr().cast::<MuxLimits>();
        let overlap_out = create_storage.as_mut_ptr().cast::<*mut MuxEngine>();
        assert_eq!(
            mux_engine_create(overlap_limits, overlap_out),
            MUX_BAD_ARGUMENT
        );

        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );

        let mut arg_cmd = b"new-session".to_vec();
        let mut flag_d = b"-d".to_vec();
        let mut flag_s = b"-s".to_vec();
        let mut arg_name = b"owned".to_vec();
        let mut arg_prog = b"cat".to_vec();
        let mut dir_buf = b"/caller/dir".to_vec();
        let mut home_buf = b"/caller/home".to_vec();
        let mut env_name = b"KEY1".to_vec();
        let mut env_val = b"VAL1".to_vec();
        let env = MuxEnvPair {
            name: mux_bytes(&env_name),
            value: mux_bytes(&env_val),
        };
        let caller = MuxCaller {
            directory: mux_bytes(&dir_buf),
            home: mux_bytes(&home_buf),
            environment: &raw const env,
            environment_count: 1,
            client_id: 0,
            has_client: 0,
            has_directory: 1,
            has_home: 1,
        };
        let argv = [
            mux_bytes(&arg_cmd),
            mux_bytes(&flag_d),
            mux_bytes(&flag_s),
            mux_bytes(&arg_name),
            mux_bytes(&arg_prog),
        ];
        assert_eq!(
            mux_submit_command(engine, 1, &raw const caller, argv.as_ptr(), argv.len()),
            MUX_OK
        );

        arg_cmd.fill(0xCC);
        flag_d.fill(0xCC);
        flag_s.fill(0xCC);
        arg_name.fill(0xCC);
        arg_prog.fill(0xCC);
        dir_buf.fill(0xCC);
        home_buf.fill(0xCC);
        env_name.fill(0xCC);
        env_val.fill(0xCC);

        let mut req = sentinel_request();
        let mut req_buf = [SENTINEL_BYTE; 256];
        let mut needed = SENTINEL_LEN;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                req_buf.as_mut_ptr(),
                req_buf.len(),
                &raw mut needed
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_START_PANE);
        assert_eq!(req.mode, MUX_PANE_START_SHELL_COMMAND);
        assert_eq!(req.argument_count, 1);
        let records = decode_records(&req_buf[..needed], 1 + 1 + 1 + req.env_count * 2);
        assert_eq!(records[0], b"cat");
        assert_eq!(records[1], b"/bin/sh");
        assert_eq!(records[2], b"/caller/dir");
        assert!(req_buf[needed..].iter().all(|&b| b == SENTINEL_BYTE));

        assert_eq!(mux_complete_started(engine, 2, req.id, 1000), MUX_OK);

        let mut reply = sentinel_reply();
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                (&raw mut needed).cast::<u8>(),
                size_of::<usize>(),
                &raw mut needed
            ),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(reply, sentinel_reply());

        let mut shared = [0_u64; 24];
        let shared_reply = shared.as_mut_ptr().cast::<MuxReply>();
        let shared_bytes = shared.as_mut_ptr().cast::<u8>();
        assert_eq!(
            mux_next_reply(
                engine,
                shared_reply,
                shared_bytes,
                size_of::<MuxReply>(),
                &raw mut needed
            ),
            MUX_BAD_ARGUMENT
        );
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "deliberately testing an unaligned FFI pointer"
        )]
        let unaligned_reply = shared_bytes.add(1).cast::<MuxReply>();
        assert_eq!(
            mux_next_reply(engine, unaligned_reply, ptr::null_mut(), 0, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                engine.cast::<u8>(),
                1,
                &raw mut needed
            ),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_last_error(engine, engine.cast::<u8>(), 8, &raw mut needed),
            MUX_BAD_ARGUMENT
        );

        let mut key_overlap = [0_u64; 2];
        assert_eq!(
            mux_parse_key(
                key_overlap.as_ptr().cast::<u8>(),
                2,
                key_overlap.as_mut_ptr()
            ),
            MUX_BAD_ARGUMENT
        );

        let mut fmt_overlap = [0_u8; 64];
        fmt_overlap[..15].copy_from_slice(b"#{session_name}");
        assert_eq!(
            mux_expand_format(
                engine,
                3,
                ptr::null(),
                fmt_overlap.as_ptr(),
                15,
                ptr::null(),
                0,
                fmt_overlap.as_mut_ptr(),
                fmt_overlap.len(),
                &raw mut needed
            ),
            MUX_BAD_ARGUMENT
        );

        let mut target_buf = [0_u64; 16];
        let target_ptr = target_buf.as_mut_ptr().cast::<MuxFormatTarget>();
        let fmt_in = b"#{session_name}";
        assert_eq!(
            mux_expand_format(
                engine,
                3,
                target_ptr,
                fmt_in.as_ptr(),
                fmt_in.len(),
                ptr::null(),
                0,
                target_buf.as_mut_ptr().cast::<u8>(),
                size_of_val(&target_buf),
                &raw mut needed
            ),
            MUX_BAD_ARGUMENT
        );

        let mut ids_overlap = [0_u64; 4];
        assert_eq!(
            mux_read_sessions(
                engine,
                ids_overlap.as_mut_ptr().cast::<u32>(),
                4,
                ids_overlap.as_mut_ptr().cast::<usize>()
            ),
            MUX_BAD_ARGUMENT
        );

        let mut fixes_overlap = [0_u64; 4];
        assert_eq!(
            mux_take_fixes(
                engine,
                fixes_overlap.as_mut_ptr().cast::<MuxFixes>(),
                fixes_overlap.as_mut_ptr().cast::<u8>(),
                16,
                &raw mut needed
            ),
            MUX_BAD_ARGUMENT
        );

        assert_eq!(
            mux_next_reply(engine, &raw mut reply, ptr::null_mut(), 0, &raw mut needed),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        assert_eq!(needed, 0);

        let mut exp_buf = [SENTINEL_BYTE; 32];
        let mut exp_len = SENTINEL_LEN;
        let target = MuxFormatTarget {
            has_session: 1,
            session_id: 0,
            ..MuxFormatTarget::default()
        };
        assert_eq!(
            mux_expand_format(
                engine,
                4,
                &raw const target,
                fmt_in.as_ptr(),
                fmt_in.len(),
                ptr::null(),
                0,
                exp_buf.as_mut_ptr(),
                exp_buf.len(),
                &raw mut exp_len
            ),
            MUX_OK
        );
        assert_eq!(&exp_buf[..exp_len], b"owned");
        assert!(exp_buf[exp_len..].iter().all(|&b| b == SENTINEL_BYTE));

        mux_engine_free(engine);
    }
}

#[test]
fn finding3_unknown_completion_returns_absent_before_payload_validation() {
    let limits = test_limits();
    let mut engine: *mut MuxEngine = ptr::null_mut();

    // SAFETY: tests unknown request ids with deliberately invalid payloads.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );

        let mut err_buf = [SENTINEL_BYTE; 64];
        let mut err_len = SENTINEL_LEN;
        assert_eq!(
            mux_last_error(
                engine,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &raw mut err_len
            ),
            MUX_ABSENT
        );

        let cmd = to_mux_bytes(&[b"new-session", b"-d", b"-s", b"s0", b"cat", b"-"]);
        assert_eq!(
            mux_submit_command(engine, 1, ptr::null(), cmd.as_ptr(), cmd.len()),
            MUX_OK
        );

        let mut req = sentinel_request();
        let mut req_buf = [0_u8; 512];
        let mut req_len = 0_usize;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                req_buf.as_mut_ptr(),
                req_buf.len(),
                &raw mut req_len
            ),
            MUX_OK
        );
        assert_eq!(req.id, 0);
        assert_eq!(req.kind, MUX_REQUEST_START_PANE);

        let unknown = 999_u64;
        assert_eq!(mux_complete_started(engine, 2, unknown, 1234), MUX_ABSENT);
        assert_eq!(mux_complete_file_written(engine, 2, unknown), MUX_ABSENT);
        assert_eq!(
            mux_complete_failed(engine, 2, unknown, ptr::null(), 100),
            MUX_ABSENT
        );
        assert_eq!(
            mux_complete_failed(engine, 2, unknown, engine.cast::<u8>(), 1_000_000),
            MUX_ABSENT
        );
        assert_eq!(
            mux_complete_job(engine, 2, unknown, 0, ptr::null(), usize::MAX),
            MUX_ABSENT
        );
        assert_eq!(
            mux_complete_file_read(engine, 2, unknown, ptr::null(), usize::MAX),
            MUX_ABSENT
        );
        assert_eq!(
            mux_complete_glob(engine, 2, unknown, ptr::null(), 99_999),
            MUX_ABSENT
        );
        assert_eq!(
            mux_complete_copy_mode(engine, 2, unknown, ptr::null()),
            MUX_ABSENT
        );

        assert_eq!(
            mux_last_error(
                engine,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &raw mut err_len
            ),
            MUX_ABSENT
        );
        assert_eq!(err_len, SENTINEL_LEN);
        assert!(err_buf.iter().all(|&b| b == SENTINEL_BYTE));

        assert_eq!(
            mux_complete_failed(engine, 3, req.id, ptr::null(), 100),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_last_error(
                engine,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &raw mut err_len
            ),
            MUX_OK
        );
        assert_eq!(&err_buf[..err_len], b"reason is null");

        assert_eq!(mux_complete_started(engine, 4, req.id, 1000), MUX_OK);
        assert_eq!(
            mux_complete_failed(engine, 5, req.id, ptr::null(), 100),
            MUX_ABSENT
        );

        let split = to_mux_bytes(&[b"split-window", b"-d", b"-t", b"s0:0"]);
        assert_eq!(
            mux_submit_command(engine, 6, ptr::null(), split.as_ptr(), split.len()),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                req_buf.as_mut_ptr(),
                req_buf.len(),
                &raw mut req_len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_START_PANE);
        assert_eq!(mux_complete_started(engine, 7, req.id, 1001), MUX_OK);
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                req_buf.as_mut_ptr(),
                req_buf.len(),
                &raw mut req_len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_RESIZE_PANE);
        assert_eq!(
            mux_complete_failed(engine, 8, req.id, ptr::null(), 100),
            MUX_ABSENT
        );

        mux_engine_free(engine);
    }
}

#[test]
fn finding4_take_fixes_drains_deliberate_differences_and_preserves_on_too_small() {
    let limits = test_limits();
    let mut engine: *mut MuxEngine = ptr::null_mut();

    // SAFETY: valid pointers exercising deliberate-difference reporting.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );

        let mut fixes = sentinel_fixes();
        let mut buf = [SENTINEL_BYTE; 128];
        let mut len = SENTINEL_LEN;
        assert_eq!(
            mux_take_fixes(
                engine,
                &raw mut fixes,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(
            fixes,
            MuxFixes {
                count: 0,
                dropped: 0
            }
        );
        assert_eq!(len, 0);
        assert!(buf.iter().all(|&b| b == SENTINEL_BYTE));

        let bad_opt = to_mux_bytes(&[b"set-option", b"-s", b"user-keys[]", b"a"]);
        assert_eq!(
            mux_submit_command(engine, 1, ptr::null(), bad_opt.as_ptr(), bad_opt.len()),
            MUX_OK
        );

        let expected_id = b"options.malformed-key-uninit";
        let expected_len = 4 + expected_id.len();

        fixes = sentinel_fixes();
        buf.fill(SENTINEL_BYTE);
        len = SENTINEL_LEN;
        assert_eq!(
            mux_take_fixes(engine, &raw mut fixes, buf.as_mut_ptr(), 4, &raw mut len),
            MUX_TOO_SMALL
        );
        assert_eq!(len, expected_len);
        assert_eq!(fixes, sentinel_fixes());
        assert!(buf.iter().all(|&b| b == SENTINEL_BYTE));

        fixes = sentinel_fixes();
        buf.fill(SENTINEL_BYTE);
        len = SENTINEL_LEN;
        assert_eq!(
            mux_take_fixes(
                engine,
                &raw mut fixes,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(
            fixes,
            MuxFixes {
                count: 1,
                dropped: 0
            }
        );
        assert_eq!(len, expected_len);
        assert_eq!(decode_records(&buf[..len], fixes.count), vec![expected_id]);
        assert!(buf[len..].iter().all(|&b| b == SENTINEL_BYTE));

        fixes = sentinel_fixes();
        buf.fill(SENTINEL_BYTE);
        len = SENTINEL_LEN;
        assert_eq!(
            mux_take_fixes(
                engine,
                &raw mut fixes,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(
            fixes,
            MuxFixes {
                count: 0,
                dropped: 0
            }
        );
        assert_eq!(len, 0);
        assert!(buf.iter().all(|&b| b == SENTINEL_BYTE));

        mux_engine_free(engine);
    }
}

#[test]
fn finding6_sentinels_untouched_past_len_and_on_non_writing_statuses() {
    let mut engine: *mut MuxEngine = ptr::null_mut();
    let limits = test_limits();
    let bad_limits = MuxLimits {
        sessions: 0,
        ..limits
    };

    // SAFETY: verifies sentinel preservation across statuses and trailing buffer slots.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        let saved = engine;
        assert_eq!(
            mux_engine_create(ptr::null(), &raw mut engine),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(engine, saved);
        assert_eq!(
            mux_engine_create(&raw const bad_limits, &raw mut engine),
            MUX_INVALID_LIMIT
        );
        assert_eq!(engine, saved);

        let mut at_ms = SENTINEL_U64;
        assert_eq!(mux_deadline(engine, &raw mut at_ms), MUX_ABSENT);
        assert_eq!(at_ms, SENTINEL_U64);
        assert_eq!(mux_deadline(ptr::null(), &raw mut at_ms), MUX_BAD_ARGUMENT);
        assert_eq!(at_ms, SENTINEL_U64);

        let mut key_out = SENTINEL_U64;
        assert_eq!(
            mux_parse_key(b"NotARealKey".as_ptr(), 11, &raw mut key_out),
            MUX_ABSENT
        );
        assert_eq!(key_out, SENTINEL_U64);
        assert_eq!(
            mux_parse_key(ptr::null(), 5, &raw mut key_out),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(key_out, SENTINEL_U64);

        let mut err_buf = [SENTINEL_BYTE; 64];
        let mut err_len = SENTINEL_LEN;
        assert_eq!(mux_deadline(engine, ptr::null_mut()), MUX_BAD_ARGUMENT);
        assert_eq!(
            mux_last_error(engine, err_buf.as_mut_ptr(), 2, &raw mut err_len),
            MUX_TOO_SMALL
        );
        assert_eq!(err_len, b"at_ms is null".len());
        assert!(err_buf.iter().all(|&b| b == SENTINEL_BYTE));

        assert_eq!(
            mux_last_error(
                engine,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &raw mut err_len
            ),
            MUX_OK
        );
        assert_eq!(&err_buf[..err_len], b"at_ms is null");
        assert!(err_buf[err_len..].iter().all(|&b| b == SENTINEL_BYTE));

        let mut req = sentinel_request();
        let mut req_buf = [SENTINEL_BYTE; 128];
        let mut req_len = SENTINEL_LEN;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                req_buf.as_mut_ptr(),
                req_buf.len(),
                &raw mut req_len
            ),
            MUX_ABSENT
        );
        assert_eq!(req, sentinel_request());
        assert_eq!(req_len, SENTINEL_LEN);
        assert!(req_buf.iter().all(|&b| b == SENTINEL_BYTE));

        let mut reply = sentinel_reply();
        let mut reply_buf = [SENTINEL_BYTE; 128];
        let mut reply_len = SENTINEL_LEN;
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                reply_buf.as_mut_ptr(),
                reply_buf.len(),
                &raw mut reply_len
            ),
            MUX_ABSENT
        );
        assert_eq!(reply, sentinel_reply());
        assert_eq!(reply_len, SENTINEL_LEN);
        assert!(reply_buf.iter().all(|&b| b == SENTINEL_BYTE));

        let mut now_ms = 1_u64;
        create_started_session(engine, &mut now_ms, b"alpha");

        let mut win_info = sentinel_window_info();
        assert_eq!(
            mux_read_window_info(engine, 99, &raw mut win_info),
            MUX_ABSENT
        );
        assert_eq!(win_info, sentinel_window_info());

        let mut cli_info = sentinel_client_info();
        assert_eq!(
            mux_read_client_info(engine, 99, &raw mut cli_info),
            MUX_ABSENT
        );
        assert_eq!(cli_info, sentinel_client_info());

        let mut ids = [SENTINEL_U32; 4];
        let mut ids_len = SENTINEL_LEN;
        assert_eq!(
            mux_read_sessions(engine, ids.as_mut_ptr(), 0, &raw mut ids_len),
            MUX_TOO_SMALL
        );
        assert_eq!(ids_len, 1);
        assert!(ids.iter().all(|&v| v == SENTINEL_U32));
        assert_eq!(
            mux_read_sessions(engine, ids.as_mut_ptr(), ids.len(), &raw mut ids_len),
            MUX_OK
        );
        assert_eq!(ids_len, 1);
        assert_eq!(ids[0], 0);
        assert!(ids[1..].iter().all(|&v| v == SENTINEL_U32));

        let mut rects = [sentinel_pane_rect(); 3];
        let mut rect_len = SENTINEL_LEN;
        assert_eq!(
            mux_read_window_panes(
                engine,
                99,
                rects.as_mut_ptr(),
                rects.len(),
                &raw mut rect_len
            ),
            MUX_ABSENT
        );
        assert_eq!(rect_len, SENTINEL_LEN);
        assert!(rects.iter().all(|r| *r == sentinel_pane_rect()));

        assert_eq!(
            mux_read_window_panes(engine, 0, rects.as_mut_ptr(), 0, &raw mut rect_len),
            MUX_TOO_SMALL
        );
        assert_eq!(rect_len, 1);
        assert!(rects.iter().all(|r| *r == sentinel_pane_rect()));

        assert_eq!(
            mux_read_window_panes(
                engine,
                0,
                rects.as_mut_ptr(),
                rects.len(),
                &raw mut rect_len
            ),
            MUX_OK
        );
        assert_eq!(rect_len, 1);
        assert_eq!(rects[0].id, 0);
        assert!(rects[1..].iter().all(|r| *r == sentinel_pane_rect()));

        let mut fmt_out = [SENTINEL_BYTE; 32];
        let mut fmt_len = SENTINEL_LEN;
        let target = MuxFormatTarget {
            has_session: 1,
            session_id: 0,
            ..MuxFormatTarget::default()
        };
        let template = b"#{session_name}";
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                template.as_ptr(),
                template.len(),
                ptr::null(),
                0,
                fmt_out.as_mut_ptr(),
                2,
                &raw mut fmt_len
            ),
            MUX_TOO_SMALL
        );
        assert_eq!(fmt_len, b"alpha".len());
        assert!(fmt_out.iter().all(|&b| b == SENTINEL_BYTE));

        let bad_target = MuxFormatTarget {
            has_session: 2,
            session_id: 0,
            ..MuxFormatTarget::default()
        };
        fmt_len = SENTINEL_LEN;
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const bad_target,
                template.as_ptr(),
                template.len(),
                ptr::null(),
                0,
                fmt_out.as_mut_ptr(),
                fmt_out.len(),
                &raw mut fmt_len
            ),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(fmt_len, SENTINEL_LEN);
        assert!(fmt_out.iter().all(|&b| b == SENTINEL_BYTE));

        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                template.as_ptr(),
                template.len(),
                ptr::null(),
                0,
                fmt_out.as_mut_ptr(),
                fmt_out.len(),
                &raw mut fmt_len
            ),
            MUX_OK
        );
        assert_eq!(&fmt_out[..fmt_len], b"alpha");
        assert!(fmt_out[fmt_len..].iter().all(|&b| b == SENTINEL_BYTE));

        let unbuilt = to_mux_bytes(&[b"display-message", b"-p", b"%Y"]);
        let expected_reason = b"strftime";
        assert_eq!(
            mux_submit_command(engine, now_ms, ptr::null(), unbuilt.as_ptr(), unbuilt.len()),
            MUX_OK
        );
        reply = sentinel_reply();
        reply_buf.fill(SENTINEL_BYTE);
        reply_len = SENTINEL_LEN;
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                reply_buf.as_mut_ptr(),
                4,
                &raw mut reply_len
            ),
            MUX_TOO_SMALL
        );
        assert_eq!(reply, sentinel_reply());
        assert_eq!(reply_len, expected_reason.len());
        assert!(reply_buf.iter().all(|&b| b == SENTINEL_BYTE));

        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                reply_buf.as_mut_ptr(),
                reply_buf.len(),
                &raw mut reply_len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_NOT_BUILT);
        assert_eq!(&reply_buf[..reply_len], expected_reason);
        assert!(reply_buf[reply_len..].iter().all(|&b| b == SENTINEL_BYTE));

        mux_engine_free(engine);
    }
}

#[test]
fn covers_remaining_io_variants_copy_mode_facts_and_admission_limits() {
    let limits = test_limits();
    let mut engine: *mut MuxEngine = ptr::null_mut();

    // SAFETY: exercises all remaining FFI entry points with valid buffers.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        let mut now_ms = 1_u64;
        create_started_session(engine, &mut now_ms, b"main");

        let spec = MuxClientConnect {
            name: mux_bytes(b"c0"),
            tty: mux_bytes(b"/dev/pts/9"),
            peer_user: empty_bytes(),
            kind: MUX_CLIENT_TERMINAL,
            has_session: 1,
            session_id: 0,
            width: 80,
            height: 24,
            features: MUX_TERM_FEATURE_CLIPBOARD,
            peer_kind: MUX_CLIENT_PEER_SERVER_OWNER,
            peer_uid: 0,
            has_peer_gid: 0,
            peer_gid: 0,
            has_peer_user: 0,
            pad: 0,
        };
        assert_eq!(
            mux_submit_client_connect(engine, now_ms, &raw const spec),
            MUX_OK
        );
        now_ms += 1;

        let mut req = sentinel_request();
        let mut reply = sentinel_reply();
        let mut buf = [0_u8; 512];
        let mut len = 0_usize;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_CLIENT_CONNECTED);
        assert_eq!(reply.client_id, 0);

        assert_eq!(mux_submit_pane_activity(engine, now_ms, 0, now_ms), MUX_OK);
        now_ms += 1;
        assert_eq!(mux_submit_pane_bell(engine, now_ms, 0, now_ms), MUX_OK);
        now_ms += 1;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_CLIENT_BYTES);
        assert_eq!(&buf[..len], b"\x07");

        let facts = [
            MuxPaneFact {
                kind: MUX_PANE_FACT_TITLE,
                bytes: mux_bytes(b"my-title"),
                ..empty_fact()
            },
            MuxPaneFact {
                kind: MUX_PANE_FACT_WORKING_DIRECTORY,
                bytes: mux_bytes(b"/tmp"),
                ..empty_fact()
            },
            MuxPaneFact {
                kind: MUX_PANE_FACT_CURRENT_COMMAND,
                bytes: mux_bytes(b"zsh"),
                ..empty_fact()
            },
            MuxPaneFact {
                kind: MUX_PANE_FACT_CURRENT_PID,
                value: 4242,
                ..empty_fact()
            },
            MuxPaneFact {
                kind: MUX_PANE_FACT_ALTERNATE_SCREEN,
                value: 1,
                ..empty_fact()
            },
            MuxPaneFact {
                kind: MUX_PANE_FACT_KEY_MODES,
                key_modes: MuxPaneKeyModes {
                    cursor_keys: 1,
                    keypad: 1,
                    bracketed_paste: 1,
                    extended_keys: 2,
                    extended_keys_format: 1,
                    pad: 0,
                    backspace: 0x7f,
                },
                ..empty_fact()
            },
        ];
        for fact in &facts {
            assert_eq!(mux_submit_pane_fact(engine, now_ms, 0, fact), MUX_OK);
            now_ms += 1;
        }
        let bad_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_TITLE,
            value: 1,
            bytes: mux_bytes(b"bad"),
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const bad_fact),
            MUX_BAD_ARGUMENT
        );
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        let target = MuxFormatTarget {
            has_session: 1,
            session_id: 0,
            has_window_index: 1,
            window_index: 0,
            has_pane: 1,
            pane_id: 0,
            has_client: 1,
            client_id: 0,
            ..MuxFormatTarget::default()
        };
        let fmt = b"#{pane_title}|#{pane_current_path}|#{pane_current_command}|#{alternate_on}";
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                fmt.as_ptr(),
                fmt.len(),
                ptr::null(),
                0,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(&buf[..len], b"my-title|/tmp|zsh|1");

        let client_caller = MuxCaller {
            client_id: 0,
            has_client: 1,
            ..empty_caller()
        };
        let set_buf = to_mux_bytes(&[b"set-buffer", b"-w", b"clipdata"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                &raw const client_caller,
                set_buf.as_ptr(),
                set_buf.len()
            ),
            MUX_OK
        );
        now_ms += 1;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_SET_CLIPBOARD);
        assert_eq!(&buf[..len], b"clipdata");
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );

        let show_buf = to_mux_bytes(&[b"show-buffer"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                show_buf.as_ptr(),
                show_buf.len()
            ),
            MUX_OK
        );
        now_ms += 1;
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK_RAW);
        assert_eq!(&buf[..len], b"clipdata");

        let save_buf = to_mux_bytes(&[b"save-buffer", b"/tmp/out.txt"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                save_buf.as_ptr(),
                save_buf.len()
            ),
            MUX_OK
        );
        now_ms += 1;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_WRITE_FILE);
        assert_eq!(req.mode, MUX_FILE_WRITE_TRUNCATE);
        assert_eq!(
            decode_records(&buf[..len], 2),
            vec![b"/tmp/out.txt".as_slice(), b"clipdata".as_slice()]
        );
        assert_eq!(mux_complete_file_written(engine, now_ms, req.id), MUX_OK);
        now_ms += 1;
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        let save_append = to_mux_bytes(&[b"save-buffer", b"-a", b"/tmp/out.txt"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                save_append.as_ptr(),
                save_append.len()
            ),
            MUX_OK
        );
        now_ms += 1;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_WRITE_FILE);
        assert_eq!(req.mode, MUX_FILE_WRITE_APPEND);
        assert_eq!(mux_complete_file_written(engine, now_ms, req.id), MUX_OK);
        now_ms += 1;
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );

        let copy_cmd = to_mux_bytes(&[b"copy-mode", b"-u", b"-t", b"%0"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                &raw const client_caller,
                copy_cmd.as_ptr(),
                copy_cmd.len()
            ),
            MUX_OK
        );
        now_ms += 1;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_COPY_MODE_ACTION);
        assert_eq!(req.pane_id, 0);
        assert_eq!(req.source_pane_id, 0);
        assert_eq!(req.copy_mode.command, MUX_COPY_CMD_PAGE_UP);
        assert_eq!(req.copy_mode.repeat_count, 1);

        let done = MuxCopyDone {
            copied: mux_bytes(b"snipped"),
            pipe_command: empty_bytes(),
            exited: 1,
            has_copied: 1,
            has_pipe_command: 0,
            pad: 0,
        };
        assert_eq!(
            mux_complete_copy_mode(engine, now_ms, req.id, &raw const done),
            MUX_OK
        );
        now_ms += 1;
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        assert_eq!(
            mux_submit_event(engine, now_ms, b"custom-evt".as_ptr(), 10),
            MUX_OK
        );
        now_ms += 1;
        assert_eq!(mux_submit_client_disconnect(engine, now_ms, 0), MUX_OK);
        now_ms += 1;
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        let mut clients = [0_u32; 4];
        assert_eq!(
            mux_read_clients(engine, clients.as_mut_ptr(), clients.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(len, 0);

        let mut key_code = 0_u64;
        assert_eq!(mux_parse_key(b"C-a".as_ptr(), 3, &raw mut key_code), MUX_OK);
        assert_ne!(key_code, 0);
        assert_eq!(
            mux_parse_key([b'^', 0x80].as_ptr(), 2, &raw mut key_code),
            MUX_OK
        );
        assert_ne!(key_code, 0);
        let saved_key = key_code;
        assert_eq!(
            mux_parse_key(b"NoSuchKey".as_ptr(), 9, &raw mut key_code),
            MUX_ABSENT
        );
        assert_eq!(key_code, saved_key);
        assert_eq!(
            mux_parse_key(b"x".as_ptr(), 2048, &raw mut key_code),
            MUX_TOO_LARGE
        );

        let kill_server = to_mux_bytes(&[b"kill-server"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                kill_server.as_ptr(),
                kill_server.len()
            ),
            MUX_OK
        );
        let mut saw_close = false;
        let mut saw_stop = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_CLOSE_PANE {
                saw_close = true;
            }
            if req.kind == MUX_REQUEST_STOP_SERVER {
                saw_stop = true;
            }
        }
        assert!(saw_close);
        assert!(saw_stop);

        let oversized_slice = vec![b'z'; 600_000];
        let oversized = to_mux_bytes(&[&oversized_slice, &oversized_slice]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                oversized.as_ptr(),
                oversized.len()
            ),
            MUX_TOO_LARGE
        );
        let empty_text = b"";
        assert_eq!(
            mux_submit_command_text(engine, now_ms, ptr::null(), empty_text.as_ptr(), 0),
            MUX_OK
        );
        assert_eq!(mux_submit_client_attach(engine, now_ms, 99, 99), MUX_OK);
        assert_eq!(mux_submit_client_resize(engine, now_ms, 99, 80, 24), MUX_OK);
        assert_eq!(mux_submit_key(engine, now_ms, 99, key_code), MUX_OK);
        assert_eq!(mux_submit_pane_exited(engine, now_ms, 99, 1, 0), MUX_OK);
        assert_eq!(mux_submit_deadline(engine, now_ms), MUX_OK);

        let mut win_ids = [0_u32; 4];
        assert_eq!(
            mux_read_windows(engine, win_ids.as_mut_ptr(), win_ids.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(len, 0);
        assert_eq!(
            mux_read_panes(engine, win_ids.as_mut_ptr(), win_ids.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(len, 0);

        mux_engine_free(engine);
        mux_engine_free(ptr::null_mut());
    }
}

#[test]
fn run_job_stderr_mode_and_exit_status_reply_round_trip_through_c_abi() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let mut req = sentinel_request();
    let mut reply = sentinel_reply();
    let mut buf = [0_u8; 4096];
    let mut len = 0_usize;

    // SAFETY: all pointers are valid and non-overlapping for the duration of each call.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        let run_discard = to_mux_bytes(&[b"run-shell", b"false"]);
        assert_eq!(
            mux_submit_command(
                engine,
                10,
                ptr::null(),
                run_discard.as_ptr(),
                run_discard.len()
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_RUN_JOB);
        assert_eq!(req.mode, MUX_JOB_STDERR_DISCARD);
        assert_eq!(
            mux_complete_job(engine, 20, req.id, 3, ptr::null(), 0),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_EXIT_STATUS);
        assert_eq!(reply.exit_status, 3);
        assert_eq!(reply.line_count, 1);
        assert_eq!(
            decode_records(&buf[..len], reply.line_count),
            vec![b"'false' returned 3".to_vec()]
        );

        let run_capture = to_mux_bytes(&[b"run-shell", b"-E", b"echo err"]);
        assert_eq!(
            mux_submit_command(
                engine,
                30,
                ptr::null(),
                run_capture.as_ptr(),
                run_capture.len()
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_RUN_JOB);
        assert_eq!(req.mode, MUX_JOB_STDERR_CAPTURE);
        mux_engine_free(engine);
    }
}

#[test]
fn client_and_prompt_requests_round_trip_through_c_abi() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let mut now_ms = 1_u64;
    let mut req = sentinel_request();
    let mut reply = sentinel_reply();
    let mut buf = [0_u8; 4096];
    let mut len = 0_usize;

    // SAFETY: all pointers are valid and non-overlapping for the duration of each call.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        create_started_session(engine, &mut now_ms, b"s0");
        let spec = MuxClientConnect {
            name: mux_bytes(b"t0"),
            tty: mux_bytes(b"/dev/pts/0"),
            peer_user: empty_bytes(),
            kind: MUX_CLIENT_TERMINAL,
            has_session: 1,
            session_id: 0,
            width: 80,
            height: 24,
            features: MUX_TERM_FEATURE_CLIPBOARD,
            peer_kind: MUX_CLIENT_PEER_SERVER_OWNER,
            peer_uid: 0,
            has_peer_gid: 0,
            peer_gid: 0,
            has_peer_user: 0,
            pad: 0,
        };
        assert_eq!(
            mux_submit_client_connect(engine, now_ms, &raw const spec),
            MUX_OK
        );
        now_ms += 1;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        let bind_args = to_mux_bytes(&[b"bind-key", b"-T", b"demo", b"a", b"list-sessions"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                bind_args.as_ptr(),
                bind_args.len()
            ),
            MUX_OK
        );
        now_ms += 1;
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        let mut run_one =
            |caller: *const MuxCaller, args: &[&[u8]], time: &mut u64| -> (MuxRequest, Vec<u8>) {
                let argv = to_mux_bytes(args);
                assert_eq!(
                    mux_submit_command(engine, *time, caller, argv.as_ptr(), argv.len()),
                    MUX_OK
                );
                *time += 1;
                let mut out_req = sentinel_request();
                let mut out_buf = [0_u8; 4096];
                let mut out_len = 0_usize;
                assert_eq!(
                    mux_next_request(
                        engine,
                        &raw mut out_req,
                        out_buf.as_mut_ptr(),
                        out_buf.len(),
                        &raw mut out_len,
                    ),
                    MUX_OK
                );
                while mux_next_request(
                    engine,
                    &raw mut req,
                    buf.as_mut_ptr(),
                    buf.len(),
                    &raw mut len,
                ) == MUX_OK
                {}
                while mux_next_reply(
                    engine,
                    &raw mut reply,
                    buf.as_mut_ptr(),
                    buf.len(),
                    &raw mut len,
                ) == MUX_OK
                {}
                (out_req, out_buf[..out_len].to_vec())
            };

        let (lock_req, lock_bytes) =
            run_one(ptr::null(), &[b"lock-client", b"-t", b"t0"], &mut now_ms);
        assert_eq!(lock_req.kind, MUX_REQUEST_LOCK_CLIENT);
        assert_eq!(lock_req.client_id, 0);
        assert_eq!(lock_bytes, b"lock -np");

        let (redraw_req, redraw_bytes) = run_one(
            ptr::null(),
            &[b"refresh-client", b"-t", b"t0", b"-S"],
            &mut now_ms,
        );
        assert_eq!(redraw_req.kind, MUX_REQUEST_REDRAW_CLIENT);
        assert_eq!(redraw_req.client_id, 0);
        assert_eq!(redraw_req.mode, MUX_REDRAW_STATUS);
        assert!(redraw_bytes.is_empty());

        let (clip_req, clip_bytes) = run_one(
            ptr::null(),
            &[b"refresh-client", b"-t", b"t0", b"-l"],
            &mut now_ms,
        );
        assert_eq!(clip_req.kind, MUX_REQUEST_QUERY_CLIPBOARD);
        assert_eq!(clip_req.client_id, 0);
        assert!(clip_bytes.is_empty());

        let (col_req, col_bytes) = run_one(
            ptr::null(),
            &[b"refresh-client", b"-t", b"t0", b"-r", b"%0:fg=red"],
            &mut now_ms,
        );
        assert_eq!(col_req.kind, MUX_REQUEST_REPORT_PANE_COLOURS);
        assert_eq!(col_req.client_id, 0);
        assert_eq!(col_req.pane_id, 0);
        assert_eq!(col_bytes, b"fg=red");

        let mut client_caller = empty_caller();
        client_caller.has_client = 1;
        client_caller.client_id = 0;
        let (msg_req, msg_bytes) = run_one(
            &raw const client_caller,
            &[b"list-keys", b"-T", b"demo", b"-1", b"-F", b"#{key_string}"],
            &mut now_ms,
        );
        assert_eq!(msg_req.kind, MUX_REQUEST_CLIENT_MESSAGE);
        assert_eq!(msg_req.client_id, 0);
        assert_eq!(msg_req.delay_ms, 750);
        assert_eq!(msg_req.flags, MUX_REQ_FLAG_IGNORE_STYLES);
        assert_eq!(msg_bytes, b"a");

        let (disp_req, disp_bytes) = run_one(
            ptr::null(),
            &[
                b"display-message",
                b"-c",
                b"t0",
                b"-d",
                b"1500",
                b"-N",
                b"hi",
            ],
            &mut now_ms,
        );
        assert_eq!(disp_req.kind, MUX_REQUEST_CLIENT_MESSAGE);
        assert_eq!(disp_req.client_id, 0);
        assert_eq!(disp_req.delay_ms, 1500);
        assert_eq!(disp_req.flags, MUX_REQ_FLAG_IGNORE_KEYS);
        assert_eq!(disp_bytes, b"hi");

        let (prompt_req, prompt_bytes) = run_one(
            ptr::null(),
            &[b"command-prompt", b"-b", b"-C", b"-t", b"t0"],
            &mut now_ms,
        );
        assert_eq!(prompt_req.kind, MUX_REQUEST_PROMPT_OPENED);
        assert_eq!(prompt_req.flags, MUX_REQ_FLAG_HAS_CLIENT);
        assert_eq!(prompt_req.client_id, 0);
        assert_eq!(prompt_req.mode, MUX_PROMPT_NO_FREEZE);
        assert!(prompt_bytes.is_empty());

        let (pane_prompt_req, _) = run_one(
            ptr::null(),
            &[b"command-prompt", b"-b", b"-P", b"-t", b"t0"],
            &mut now_ms,
        );
        assert_eq!(pane_prompt_req.kind, MUX_REQUEST_PROMPT_OPENED);
        assert_eq!(
            pane_prompt_req.flags,
            MUX_REQ_FLAG_HAS_CLIENT | MUX_REQ_FLAG_HAS_PANE
        );
        assert_eq!(pane_prompt_req.client_id, 0);
        assert_eq!(pane_prompt_req.pane_id, 0);
        assert_eq!(pane_prompt_req.mode, MUX_PROMPT_FREEZE);

        let (exec_req, exec_bytes) = run_one(
            ptr::null(),
            &[b"detach-client", b"-t", b"t0", b"-E", b"echo hi"],
            &mut now_ms,
        );
        assert_eq!(exec_req.kind, MUX_REQUEST_EXEC_CLIENT);
        assert_eq!(exec_req.client_id, 0);
        assert_eq!(
            decode_records(&exec_bytes, 2),
            vec![b"echo hi".as_slice(), b"/bin/sh"]
        );

        mux_engine_free(engine);
    }
}

#[test]
fn fixlist_finding_1_completion_requires_popped_request_and_matching_kind() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let mut req = sentinel_request();
    let mut reply = sentinel_reply();
    let mut buf = [0_u8; 512];
    let mut len = 0_usize;

    // SAFETY: valid non-overlapping pointers testing completion gating.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        let cmd = to_mux_bytes(&[b"new-session", b"-d", b"-s", b"s0", b"cat", b"-"]);
        assert_eq!(
            mux_submit_command(engine, 1, ptr::null(), cmd.as_ptr(), cmd.len()),
            MUX_OK
        );

        assert_eq!(mux_complete_started(engine, 2, 0, 1000), MUX_ABSENT);
        assert_eq!(mux_complete_file_written(engine, 2, 0), MUX_ABSENT);
        assert_eq!(
            mux_complete_failed(engine, 2, 0, b"nope".as_ptr(), 4),
            MUX_ABSENT
        );

        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.id, 0);
        assert_eq!(req.kind, MUX_REQUEST_START_PANE);

        assert_eq!(mux_complete_file_written(engine, 3, req.id), MUX_ABSENT);
        assert_eq!(
            mux_complete_job(engine, 3, req.id, 0, ptr::null(), usize::MAX),
            MUX_ABSENT
        );
        assert_eq!(
            mux_complete_file_read(engine, 3, req.id, ptr::null(), usize::MAX),
            MUX_ABSENT
        );
        assert_eq!(
            mux_complete_glob(engine, 3, req.id, ptr::null(), 99_999),
            MUX_ABSENT
        );
        assert_eq!(
            mux_complete_copy_mode(engine, 3, req.id, ptr::null()),
            MUX_ABSENT
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_last_error(engine, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_ABSENT
        );

        assert_eq!(mux_complete_started(engine, 4, req.id, 1000), MUX_OK);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        mux_engine_free(engine);
    }
}

#[test]
fn fixlist_finding_2_unused_fields_must_be_zero_across_kind_structs() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let mut now_ms = 1_u64;
    let dummy = 0x42_u8;
    let non_null_empty = MuxBytes {
        data: &raw const dummy,
        len: 0,
    };

    // SAFETY: valid pointers testing strict zero-checks on unused fields.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        create_started_session(engine, &mut now_ms, b"s0");

        let bad_pid = MuxPaneFact {
            kind: MUX_PANE_FACT_CURRENT_PID,
            value: 123,
            bytes: non_null_empty,
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const bad_pid),
            MUX_BAD_ARGUMENT
        );

        let bad_alt = MuxPaneFact {
            kind: MUX_PANE_FACT_ALTERNATE_SCREEN,
            value: 1,
            bytes: non_null_empty,
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const bad_alt),
            MUX_BAD_ARGUMENT
        );

        let bad_key_modes = MuxPaneFact {
            kind: MUX_PANE_FACT_KEY_MODES,
            bytes: non_null_empty,
            key_modes: MuxPaneKeyModes {
                extended_keys_format: 1,
                ..MuxPaneKeyModes::default()
            },
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const bad_key_modes),
            MUX_BAD_ARGUMENT
        );

        let bad_mouse_modes = MuxPaneFact {
            kind: MUX_PANE_FACT_MOUSE_MODES,
            value: MUX_MOUSE_MODE_STANDARD,
            bytes: non_null_empty,
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const bad_mouse_modes),
            MUX_BAD_ARGUMENT
        );

        let good_mouse_modes = MuxPaneFact {
            kind: MUX_PANE_FACT_MOUSE_MODES,
            value: MUX_MOUSE_MODE_STANDARD | MUX_MOUSE_MODE_SGR,
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const good_mouse_modes),
            MUX_OK
        );

        let bad_caller = MuxCaller {
            directory: non_null_empty,
            has_directory: 0,
            ..empty_caller()
        };
        let cmd = to_mux_bytes(&[b"list-sessions"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                &raw const bad_caller,
                cmd.as_ptr(),
                cmd.len()
            ),
            MUX_BAD_ARGUMENT
        );

        let bad_move = MuxMouseEvent {
            x: 1,
            y: 1,
            kind: MUX_MOUSE_EVENT_MOVE,
            has_button: 0,
            button: MUX_MOUSE_BUTTON_1,
            modifiers: 0,
            encoding: MUX_MOUSE_ENCODING_SGR,
        };
        assert_eq!(
            mux_submit_mouse(engine, now_ms, 0, &raw const bad_move),
            MUX_BAD_ARGUMENT
        );

        let bad_down = MuxMouseEvent {
            x: 1,
            y: 1,
            kind: MUX_MOUSE_EVENT_DOWN,
            has_button: 0,
            button: 0,
            modifiers: 0,
            encoding: MUX_MOUSE_ENCODING_SGR,
        };
        assert_eq!(
            mux_submit_mouse(engine, now_ms, 0, &raw const bad_down),
            MUX_BAD_ARGUMENT
        );

        let bad_encoding = MuxMouseEvent {
            x: 1,
            y: 1,
            kind: MUX_MOUSE_EVENT_MOVE,
            has_button: 0,
            button: 0,
            modifiers: 0,
            encoding: 0,
        };
        assert_eq!(
            mux_submit_mouse(engine, now_ms, 0, &raw const bad_encoding),
            MUX_BAD_ARGUMENT
        );

        let bad_mark_prompt = MuxPaneShellMark {
            kind: MUX_SHELL_MARK_PROMPT,
            has_exit_status: 0,
            exit_status: 1,
        };
        assert_eq!(
            mux_submit_pane_shell_mark(engine, now_ms, 0, &raw const bad_mark_prompt),
            MUX_BAD_ARGUMENT
        );

        let bad_mark_fin = MuxPaneShellMark {
            kind: MUX_SHELL_MARK_COMMAND_FINISHED,
            has_exit_status: 0,
            exit_status: 9,
        };
        assert_eq!(
            mux_submit_pane_shell_mark(engine, now_ms, 0, &raw const bad_mark_fin),
            MUX_BAD_ARGUMENT
        );

        let bad_startup = MuxStartup {
            shell: non_null_empty,
            editor: empty_bytes(),
            time_zone: empty_bytes(),
            global_environment: ptr::null(),
            global_environment_count: 0,
            has_shell: 0,
            has_editor: 0,
            has_time_zone: 0,
            pad: 0,
        };
        let mut out_engine = ptr::null_mut();
        assert_eq!(
            mux_engine_create_with_startup(
                &raw const limits,
                &raw const bad_startup,
                ptr::null(),
                &raw mut out_engine
            ),
            MUX_BAD_ARGUMENT
        );
        assert!(out_engine.is_null());

        mux_engine_free(engine);
    }
}

#[test]
fn fixlist_finding_3_engine_overlap_records_no_last_error() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let mut reply = sentinel_reply();
    let mut len = SENTINEL_LEN;
    let mut err_buf = [SENTINEL_BYTE; 64];
    let mut err_len = SENTINEL_LEN;

    // SAFETY: deliberately tests output pointers overlapping `engine` storage.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        assert_eq!(
            mux_last_error(
                engine,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &raw mut err_len
            ),
            MUX_ABSENT
        );

        assert_eq!(
            mux_next_reply(engine, &raw mut reply, engine.cast::<u8>(), 1, &raw mut len),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_last_error(
                engine,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &raw mut err_len
            ),
            MUX_ABSENT
        );

        assert_eq!(mux_deadline(engine, ptr::null_mut()), MUX_BAD_ARGUMENT);
        assert_eq!(
            mux_last_error(
                engine,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &raw mut err_len
            ),
            MUX_OK
        );
        assert_eq!(&err_buf[..err_len], b"at_ms is null");

        assert_eq!(
            mux_read_sessions(engine, engine.cast::<u32>(), 1, &raw mut len),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_expand_format(
                engine,
                1,
                ptr::null(),
                b"x".as_ptr(),
                1,
                ptr::null(),
                0,
                engine.cast::<u8>(),
                1,
                &raw mut len
            ),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_build_client_view(engine, 1, 0, engine.cast::<MuxClientView>()),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_last_error(
                engine,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &raw mut err_len
            ),
            MUX_OK
        );
        assert_eq!(&err_buf[..err_len], b"at_ms is null");

        mux_engine_free(engine);
    }
}

#[test]
fn fixlist_finding_5_expand_format_records_fixes_only_on_fit_and_before_copy() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let tz_pair = MuxEnvPair {
        name: mux_bytes(b"TZ"),
        value: mux_bytes(b"UTC"),
    };
    let startup = MuxStartup {
        shell: empty_bytes(),
        editor: empty_bytes(),
        time_zone: empty_bytes(),
        global_environment: &raw const tz_pair,
        global_environment_count: 1,
        has_shell: 0,
        has_editor: 0,
        has_time_zone: 0,
        pad: 0,
    };
    let mut now_ms = 86_400_000_u64;

    // SAFETY: valid pointers testing format expansion fix recording order and retry.
    unsafe {
        assert_eq!(
            mux_engine_create_with_startup(
                &raw const limits,
                &raw const startup,
                ptr::null(),
                &raw mut engine
            ),
            MUX_OK
        );
        create_started_session(engine, &mut now_ms, b"s0");
        let set_df = to_mux_bytes(&[b"set-option", b"-g", b"@df", b"%Y##,%m#"]);
        assert_eq!(
            mux_submit_command(engine, now_ms, ptr::null(), set_df.as_ptr(), set_df.len()),
            MUX_OK
        );
        now_ms += 1;
        let mut reply = sentinel_reply();
        let mut drain_buf = [0_u8; 64];
        let mut drain_len = 0_usize;
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                drain_buf.as_mut_ptr(),
                drain_buf.len(),
                &raw mut drain_len
            ),
            MUX_OK
        );
        let target = MuxFormatTarget {
            has_session: 1,
            session_id: 0,
            ..MuxFormatTarget::default()
        };
        let template = b"#{t/f/#{@df}/:session_created}";
        let mut needed = 0_usize;
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                template.as_ptr(),
                template.len(),
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                &raw mut needed
            ),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 8);

        let mut fixes = sentinel_fixes();
        let mut fix_buf = [0_u8; 256];
        let mut fix_len = 0_usize;
        assert_eq!(
            mux_take_fixes(
                engine,
                &raw mut fixes,
                fix_buf.as_mut_ptr(),
                fix_buf.len(),
                &raw mut fix_len
            ),
            MUX_OK
        );
        assert_eq!(fixes.count, 0);

        let mut out_buf = [SENTINEL_BYTE; 16];
        let mut out_len = SENTINEL_LEN;
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                template.as_ptr(),
                template.len(),
                ptr::null(),
                0,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                &raw mut out_len
            ),
            MUX_OK
        );
        assert_eq!(&out_buf[..out_len], b"1970,01#");
        assert!(out_buf[out_len..].iter().all(|&b| b == SENTINEL_BYTE));

        assert_eq!(
            mux_take_fixes(
                engine,
                &raw mut fixes,
                fix_buf.as_mut_ptr(),
                fix_buf.len(),
                &raw mut fix_len
            ),
            MUX_OK
        );
        assert_eq!(fixes.count, 1);
        assert_eq!(
            decode_records(&fix_buf[..fix_len], fixes.count),
            vec![b"format.strip-drops-hashes-and-trailing".as_slice()]
        );
        mux_engine_free(engine);
    }
}

#[test]
fn fixlist_finding_6_max_write_file_request_fits_output_cap() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let mut req = sentinel_request();
    let mut reply = sentinel_reply();
    let mut small = [0_u8; 512];
    let mut len = 0_usize;

    // SAFETY: valid heap buffers exercising a 16 MiB write-file request.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        let load = to_mux_bytes(&[b"load-buffer", b"/in"]);
        assert_eq!(
            mux_submit_command(engine, 1, ptr::null(), load.as_ptr(), load.len()),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                small.as_mut_ptr(),
                small.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_READ_FILE);
        let big = vec![b'A'; 16_777_216];
        assert_eq!(
            mux_complete_file_read(engine, 2, req.id, big.as_ptr(), big.len()),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                small.as_mut_ptr(),
                small.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        let save_path = b"/out/max-buffer.bin";
        let save = to_mux_bytes(&[b"save-buffer", save_path]);
        assert_eq!(
            mux_submit_command(engine, 3, ptr::null(), save.as_ptr(), save.len()),
            MUX_OK
        );
        let expected_len = 4 + save_path.len() + 4 + big.len();
        let mut needed = 0_usize;
        assert_eq!(
            mux_next_request(engine, &raw mut req, ptr::null_mut(), 0, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, expected_len);

        let mut payload = vec![0_u8; needed];
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                payload.as_mut_ptr(),
                payload.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_WRITE_FILE);
        assert_eq!(len, expected_len);
        assert_eq!(mux_complete_file_written(engine, 4, req.id), MUX_OK);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                small.as_mut_ptr(),
                small.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        mux_engine_free(engine);
    }
}

#[test]
fn fixlist_finding_7_queue_depth_one_delayed_job_completes_via_deadline() {
    let limits = MuxLimits {
        sessions: 4,
        windows: 8,
        links: 16,
        panes: 16,
        panes_per_window: 4,
        queue_depth: 1,
    };
    let mut engine = ptr::null_mut();
    let mut req = sentinel_request();
    let mut reply = sentinel_reply();
    let mut buf = [0_u8; 512];
    let mut len = 0_usize;

    // SAFETY: valid pointers testing queue_depth == 1 deadline completion.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        let delayed = to_mux_bytes(&[b"run-shell", b"-d", b"0.1", b"echo later"]);
        assert_eq!(
            mux_submit_command(engine, 10, ptr::null(), delayed.as_ptr(), delayed.len()),
            MUX_OK
        );
        let extra = to_mux_bytes(&[b"list-sessions"]);
        assert_eq!(
            mux_submit_command(engine, 11, ptr::null(), extra.as_ptr(), extra.len()),
            MUX_TOO_LARGE
        );
        let mut due_ms = 0_u64;
        assert_eq!(mux_deadline(engine, &raw mut due_ms), MUX_OK);
        assert_eq!(due_ms, 110);
        assert_eq!(mux_submit_deadline(engine, due_ms), MUX_OK);
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_RUN_JOB);
        assert_eq!(
            mux_complete_job(engine, due_ms + 1, req.id, 0, b"done\n".as_ptr(), 5),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        assert_eq!(
            decode_records(&buf[..len], reply.line_count),
            vec![b"done".as_slice()]
        );
        mux_engine_free(engine);
    }
}

#[test]
fn fixlist_finding_8_startup_settings_host_info_and_config_lifecycle() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let env_pair = MuxEnvPair {
        name: mux_bytes(b"BOOT_VAR"),
        value: mux_bytes(b"42"),
    };
    let startup = MuxStartup {
        shell: mux_bytes(b"/bin/zsh"),
        editor: mux_bytes(b"nvim"),
        time_zone: empty_bytes(),
        global_environment: &raw const env_pair,
        global_environment_count: 1,
        has_shell: 1,
        has_editor: 1,
        has_time_zone: 0,
        pad: 0,
    };
    let host_info = MuxHostInfo {
        host: mux_bytes(b"h1.local"),
        socket_path: mux_bytes(b"/run/mux"),
        user: mux_bytes(b"u1"),
        start_time_sec: 123_456,
        pid: 77,
        has_pid: 1,
        uid: 500,
        has_uid: 1,
        has_start_time: 1,
        pad: 0,
    };
    let mut buf = [0_u8; 512];
    let mut len = 0_usize;

    // SAFETY: valid non-overlapping pointers testing startup, host_info, and config lifecycle.
    unsafe {
        assert_eq!(
            mux_engine_create_with_startup(
                &raw const limits,
                &raw const startup,
                &raw const host_info,
                &raw mut engine
            ),
            MUX_OK
        );
        let fmt = b"#{host}|#{user}|#{socket_path}|#{pid}|#{start_time}";
        assert_eq!(
            mux_expand_format(
                engine,
                1,
                ptr::null(),
                fmt.as_ptr(),
                fmt.len(),
                ptr::null(),
                0,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(&buf[..len], b"h1.local|u1|/run/mux|77|123456");

        let updated = MuxHostInfo {
            host: mux_bytes(b"h2.local"),
            ..host_info
        };
        assert_eq!(mux_set_host_info(engine, &raw const updated), MUX_OK);
        let host_fmt = b"#{host}";
        assert_eq!(
            mux_expand_format(
                engine,
                2,
                ptr::null(),
                host_fmt.as_ptr(),
                host_fmt.len(),
                ptr::null(),
                0,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(&buf[..len], b"h2.local");

        assert_eq!(mux_begin_startup_config(engine), MUX_OK);
        let bad_cfg = b"unknown-command-xyz\n";
        assert_eq!(
            mux_submit_command_text(engine, 3, ptr::null(), bad_cfg.as_ptr(), bad_cfg.len()),
            MUX_OK
        );
        let mut reply = sentinel_reply();
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        assert_eq!(mux_finish_startup_config(engine), MUX_OK);
        mux_engine_free(engine);
    }
}

#[test]
fn fixlist_finding_10_next_request_retry_after_too_small() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();

    // SAFETY: valid pointers testing sentinel preservation and retry on mux_next_request.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        let cmd = to_mux_bytes(&[b"new-session", b"-d", b"-s", b"retry", b"cat", b"-"]);
        assert_eq!(
            mux_submit_command(engine, 1, ptr::null(), cmd.as_ptr(), cmd.len()),
            MUX_OK
        );

        let mut req = sentinel_request();
        let mut small = [SENTINEL_BYTE; 8];
        let mut needed = SENTINEL_LEN;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                small.as_mut_ptr(),
                small.len(),
                &raw mut needed
            ),
            MUX_TOO_SMALL
        );
        assert!(needed > small.len());
        assert_eq!(req, sentinel_request());
        assert!(small.iter().all(|&b| b == SENTINEL_BYTE));
        assert_eq!(mux_complete_started(engine, 2, 0, 1000), MUX_ABSENT);

        let mut full = vec![SENTINEL_BYTE; needed + 8];
        let mut actual_len = SENTINEL_LEN;
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                full.as_mut_ptr(),
                full.len(),
                &raw mut actual_len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_START_PANE);
        assert_eq!(actual_len, needed);
        assert!(full[actual_len..].iter().all(|&b| b == SENTINEL_BYTE));
        assert_eq!(mux_complete_started(engine, 3, req.id, 1000), MUX_OK);
        mux_engine_free(engine);
    }
}

#[test]
fn fixlist_finding_11_view_mouse_and_host_events_through_c_abi() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let tz_pair = MuxEnvPair {
        name: mux_bytes(b"TZ"),
        value: mux_bytes(b"UTC"),
    };
    let startup = MuxStartup {
        shell: empty_bytes(),
        editor: empty_bytes(),
        time_zone: empty_bytes(),
        global_environment: &raw const tz_pair,
        global_environment_count: 1,
        has_shell: 0,
        has_editor: 0,
        has_time_zone: 0,
        pad: 0,
    };
    let mut now_ms = 86_400_000_u64;
    let mut req = sentinel_request();
    let mut reply = sentinel_reply();
    let mut buf = [0_u8; 4096];
    let mut len = 0_usize;

    // SAFETY: valid non-overlapping buffers exercising view, mouse, and host events.
    unsafe {
        assert_eq!(
            mux_engine_create_with_startup(
                &raw const limits,
                &raw const startup,
                ptr::null(),
                &raw mut engine
            ),
            MUX_OK
        );
        let mut view = MuxClientView::default();
        assert_eq!(
            mux_build_client_view(engine, now_ms, 99, &raw mut view),
            MUX_ABSENT
        );
        assert_eq!(
            mux_view_panes(engine, ptr::null_mut(), 0, &raw mut len),
            MUX_ABSENT
        );

        create_started_session(engine, &mut now_ms, b"s0");
        let spec = MuxClientConnect {
            name: mux_bytes(b"t0"),
            tty: mux_bytes(b"/dev/pts/0"),
            peer_user: empty_bytes(),
            kind: MUX_CLIENT_TERMINAL,
            has_session: 1,
            session_id: 0,
            width: 80,
            height: 24,
            features: MUX_TERM_FEATURE_CLIPBOARD,
            peer_kind: MUX_CLIENT_PEER_SERVER_OWNER,
            peer_uid: 0,
            has_peer_gid: 0,
            peer_gid: 0,
            has_peer_user: 0,
            pad: 0,
        };
        assert_eq!(
            mux_submit_client_connect(engine, now_ms, &raw const spec),
            MUX_OK
        );
        now_ms += 1;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        for args in [
            &[b"set-option".as_slice(), b"-g", b"mouse", b"on"][..],
            &[b"set-option", b"-g", b"pane-border-status", b"top"],
            &[b"set-option", b"-g", b"pane-border-format", b"P#{pane_id}"],
            &[b"split-window", b"-d", b"-t", b"s0:0"],
            &[b"display-message", b"-c", b"t0", b"-d", b"500", b"hello"],
        ] {
            let argv = to_mux_bytes(args);
            assert_eq!(
                mux_submit_command(engine, now_ms, ptr::null(), argv.as_ptr(), argv.len()),
                MUX_OK
            );
            now_ms += 1;
            while mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len,
            ) == MUX_OK
            {
                if req.kind == MUX_REQUEST_START_PANE {
                    assert_eq!(mux_complete_started(engine, now_ms, req.id, 1001), MUX_OK);
                    now_ms += 1;
                }
            }
            while mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len,
            ) == MUX_OK
            {}
        }

        assert_eq!(
            mux_build_client_view(engine, now_ms, 0, &raw mut view),
            MUX_OK
        );
        assert_eq!(view.pane_count, 2);
        assert_eq!(view.active_pane_id, 0);
        assert_eq!(view.pane_status_count, 2);
        assert_eq!(view.status_override_kind, MUX_STATUS_OVERRIDE_MESSAGE);

        let mut panes = [MuxViewPane::default(); 4];
        assert_eq!(
            mux_view_panes(engine, panes.as_mut_ptr(), 1, &raw mut len),
            MUX_TOO_SMALL
        );
        assert_eq!(len, 2);
        assert_eq!(
            mux_view_panes(engine, panes.as_mut_ptr(), panes.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(len, 2);
        assert_ne!(panes[0].flags & MUX_VIEW_PANE_ACTIVE, 0);

        let mut runs = vec![MuxViewRun::default(); view.run_count as usize];
        assert_eq!(
            mux_view_runs(engine, runs.as_mut_ptr(), runs.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(len, view.run_count as usize);

        let mut sl = MuxViewStatusLine::default();
        assert_eq!(mux_view_status_line_info(engine, 0, &raw mut sl), MUX_OK);
        let mut spans = vec![MuxViewSpan::default(); sl.span_count as usize];
        assert_eq!(
            mux_view_status_line_spans(engine, 0, spans.as_mut_ptr(), spans.len(), &raw mut len),
            MUX_OK
        );
        let mut ranges = vec![MuxViewRange::default(); sl.range_count.max(1) as usize];
        assert_eq!(
            mux_view_status_line_ranges(engine, 0, ranges.as_mut_ptr(), ranges.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(
            mux_view_status_line_text(engine, 0, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(len, sl.text_len as usize);

        let mut ps = [MuxViewPaneStatus::default(); 4];
        assert_eq!(
            mux_view_pane_status_lines(engine, ps.as_mut_ptr(), ps.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(len, 2);
        assert_eq!(
            mux_view_pane_status_text(engine, 0, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(len, ps[0].text_len as usize);
        assert!(buf[..len].starts_with(b"P%0"));

        let mut ov_spans = vec![MuxViewSpan::default(); view.override_span_count.max(1) as usize];
        assert_eq!(
            mux_view_override_spans(engine, ov_spans.as_mut_ptr(), ov_spans.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(
            mux_view_override_text(engine, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_OK
        );
        assert!(buf[..len].starts_with(b"hello"));
        assert_eq!(
            mux_view_override_raw_text(engine, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(&buf[..len], b"hello");

        let click_down = MuxMouseEvent {
            x: 5,
            y: 16,
            kind: MUX_MOUSE_EVENT_DOWN,
            has_button: 1,
            button: MUX_MOUSE_BUTTON_1,
            modifiers: 0,
            encoding: MUX_MOUSE_ENCODING_SGR,
        };
        let click_up = MuxMouseEvent {
            kind: MUX_MOUSE_EVENT_UP,
            ..click_down
        };
        assert_eq!(
            mux_submit_mouse(engine, now_ms, 0, &raw const click_down),
            MUX_OK
        );
        now_ms += 1;
        assert_eq!(
            mux_submit_mouse(engine, now_ms, 0, &raw const click_up),
            MUX_OK
        );
        now_ms += 1;
        assert_eq!(
            mux_build_client_view(engine, now_ms, 0, &raw mut view),
            MUX_OK
        );
        assert_eq!(view.active_pane_id, 1);

        assert_eq!(mux_submit_client_focus(engine, now_ms, 0, 0), MUX_OK);
        assert_eq!(
            mux_submit_client_theme(engine, now_ms, 0, MUX_CLIENT_THEME_DARK),
            MUX_OK
        );
        let mark = MuxPaneShellMark {
            kind: MUX_SHELL_MARK_COMMAND_FINISHED,
            has_exit_status: 1,
            exit_status: 0,
        };
        assert_eq!(
            mux_submit_pane_shell_mark(engine, now_ms, 1, &raw const mark),
            MUX_OK
        );
        assert_eq!(
            mux_submit_pane_set_clipboard(engine, now_ms, 1, b"abc".as_ptr(), 3),
            MUX_OK
        );
        mux_engine_free(engine);
    }
}

#[test]
fn new_boundary_facts_startup_tz_selection_menu_and_theme_query() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let startup = MuxStartup {
        shell: empty_bytes(),
        editor: empty_bytes(),
        time_zone: mux_bytes(b"UTC-2"),
        global_environment: ptr::null(),
        global_environment_count: 0,
        has_shell: 0,
        has_editor: 0,
        has_time_zone: 1,
        pad: 0,
    };
    let mut now_ms = 3_600_000_u64;
    let mut req = sentinel_request();
    let mut reply = sentinel_reply();
    let mut buf = [0_u8; 4096];
    let mut len = 0_usize;

    // SAFETY: valid non-overlapping pointers testing new boundary structs and functions.
    unsafe {
        assert_eq!(
            mux_engine_create_with_startup(
                &raw const limits,
                &raw const startup,
                ptr::null(),
                &raw mut engine
            ),
            MUX_OK
        );
        create_started_session(engine, &mut now_ms, b"s0");
        let fmt = b"%H-%M|#{t/f/%%%%H-%%%%M:session_created}";
        let fmt_target = MuxFormatTarget {
            has_session: 1,
            session_id: 0,
            ..MuxFormatTarget::default()
        };
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const fmt_target,
                fmt.as_ptr(),
                fmt.len(),
                ptr::null(),
                0,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(&buf[..len], b"03-00|03-00");
        let spec = MuxClientConnect {
            name: mux_bytes(b"t0"),
            tty: mux_bytes(b"/dev/pts/0"),
            peer_user: empty_bytes(),
            kind: MUX_CLIENT_TERMINAL,
            has_session: 1,
            session_id: 0,
            width: 80,
            height: 24,
            features: MUX_TERM_FEATURE_CLIPBOARD,
            peer_kind: MUX_CLIENT_PEER_SERVER_OWNER,
            peer_uid: 0,
            has_peer_gid: 0,
            peer_gid: 0,
            has_peer_user: 0,
            pad: 0,
        };
        assert_eq!(
            mux_submit_client_connect(engine, now_ms, &raw const spec),
            MUX_OK
        );
        now_ms += 1;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        let cursor_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_CURSOR,
            cursor: MuxPaneCursor {
                x: 12,
                y: 4,
                visible: 1,
                saved_x: u32::MAX,
                saved_y: u32::MAX,
                ..MuxPaneCursor::default()
            },
            ..empty_fact()
        };
        let hist_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_HISTORY,
            history: MuxPaneHistory {
                size: 50,
                bytes: 4096,
                ..MuxPaneHistory::default()
            },
            ..empty_fact()
        };
        let term_modes_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_TERMINAL_MODES,
            value: MUX_TERM_MODE_FOCUS_EVENTS | MUX_TERM_MODE_THEME_UPDATES,
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const cursor_fact),
            MUX_OK
        );
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const hist_fact),
            MUX_OK
        );
        let mut drain_reply = sentinel_reply();
        let mut drain_buf = [0_u8; 64];
        let mut drain_len = 0_usize;
        while mux_next_reply(
            engine,
            &raw mut drain_reply,
            drain_buf.as_mut_ptr(),
            drain_buf.len(),
            &raw mut drain_len,
        ) == MUX_OK
        {
            assert_eq!(drain_reply.kind, MUX_REPLY_OK);
        }
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const term_modes_fact),
            MUX_OK
        );

        let target = MuxFormatTarget {
            has_session: 1,
            session_id: 0,
            has_window_index: 1,
            window_index: 0,
            has_pane: 1,
            pane_id: 0,
            has_client: 1,
            client_id: 0,
            ..MuxFormatTarget::default()
        };
        let fact_fmt = b"#{cursor_x},#{cursor_y},#{history_size}";
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                fact_fmt.as_ptr(),
                fact_fmt.len(),
                ptr::null(),
                0,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(&buf[..len], b"12,4,50");

        let clip_on = to_mux_bytes(&[b"set-option", b"-s", b"set-clipboard", b"on"]);
        assert_eq!(
            mux_submit_command(engine, now_ms, ptr::null(), clip_on.as_ptr(), clip_on.len()),
            MUX_OK
        );
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        assert_eq!(
            mux_submit_pane_set_clipboard_selection(
                engine,
                now_ms,
                0,
                b"p".as_ptr(),
                1,
                b"primary-data".as_ptr(),
                12
            ),
            MUX_OK
        );
        let mut saw_clip = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_SET_CLIPBOARD {
                assert_ne!(req.flags & MUX_REQ_FLAG_HAS_SELECTION, 0);
                assert_eq!(
                    decode_records(&buf[..len], 2),
                    vec![b"p".as_slice(), b"primary-data".as_slice()]
                );
                saw_clip = true;
            }
        }
        assert!(saw_clip);

        assert_eq!(
            mux_submit_client_theme(engine, now_ms, 0, MUX_CLIENT_THEME_DARK),
            MUX_OK
        );
        let mut saw_query = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_QUERY_TERMINAL_COLOURS {
                saw_query = true;
            }
        }
        assert!(saw_query);

        let menu_cmd = to_mux_bytes(&[
            b"display-menu",
            b"-c",
            b"t0",
            b"-T",
            b"MenuTitle",
            b"ItemA",
            b"a",
            b"list-sessions",
        ]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                menu_cmd.as_ptr(),
                menu_cmd.len()
            ),
            MUX_OK
        );
        let mut view = MuxClientView::default();
        assert_eq!(
            mux_build_client_view(engine, now_ms, 0, &raw mut view),
            MUX_OK
        );
        assert_eq!(view.has_menu_overlay, 1);
        let mut menu = MuxViewMenu::default();
        assert_eq!(mux_view_menu_info(engine, &raw mut menu), MUX_OK);
        assert_eq!(menu.row_count, 1);
        assert_eq!(
            mux_view_menu_title_text(engine, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(&buf[..len], b"MenuTitle");
        let mut rows = [MuxViewMenuRow::default(); 4];
        assert_eq!(
            mux_view_menu_rows(engine, rows.as_mut_ptr(), rows.len(), &raw mut len),
            MUX_OK
        );
        assert_eq!(len, 1);
        let mut row_spans = vec![MuxViewSpan::default(); rows[0].span_count.max(1) as usize];
        assert_eq!(
            mux_view_menu_row_spans(
                engine,
                0,
                row_spans.as_mut_ptr(),
                row_spans.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(
            mux_view_menu_row_text(engine, 0, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_OK
        );
        assert!(buf[..len].starts_with(b"ItemA"));

        mux_engine_free(engine);
    }
}

#[test]
fn content_requests_completions_and_expand_with_facts() {
    let limits = test_limits();
    let mut engine = ptr::null_mut();
    let mut now_ms = 1_000_u64;

    // SAFETY: exercises new content-request, pipe-closed, fact-query, and completion C ABI calls.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        create_started_session(engine, &mut now_ms, b"s0");

        let path_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_PATH,
            bytes: mux_bytes(b"file://h/p"),
            ..empty_fact()
        };
        let pb_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_PROGRESS_BAR,
            progress_bar: MuxPaneProgressBar {
                state: MUX_PROGRESS_BAR_NORMAL,
                progress: 42,
            },
            ..empty_fact()
        };
        let tty_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_TTY,
            bytes: mux_bytes(b"/dev/pts/7"),
            ..empty_fact()
        };
        let hist_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_HISTORY,
            history: MuxPaneHistory {
                size: 12,
                bytes: 2048,
                added: 7,
                collected: 3,
                generation: 5,
                ..MuxPaneHistory::default()
            },
            ..empty_fact()
        };
        let ch_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_CURSOR_CHARACTER,
            value: 1,
            bytes: mux_bytes(b"Q"),
            ..empty_fact()
        };
        let colours_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_COLOURS,
            colours: MuxPaneColours { fg: 1, bg: 4 },
            ..empty_fact()
        };
        let sr_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_SCROLL_REGION,
            scroll_region: MuxPaneScrollRegion {
                upper: 2,
                lower: 18,
            },
            ..empty_fact()
        };
        let output_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_OUTPUT,
            output: MuxPaneOutput {
                generation: 99,
                unseen_changes: 1,
                pad: 0,
            },
            ..empty_fact()
        };
        let search_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_SEARCH_STRING,
            bytes: mux_bytes(b"needle"),
            ..empty_fact()
        };
        let tab_stops = [8_u32, 16, 24];
        let tabs_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_TABS,
            tabs: tab_stops.as_ptr(),
            tabs_count: tab_stops.len(),
            ..empty_fact()
        };
        let cursor_shape_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_CURSOR,
            cursor: MuxPaneCursor {
                x: 3,
                y: 2,
                visible: 1,
                saved_x: 9,
                saved_y: 10,
                blinking: 1,
                blinking_set: 1,
                very_visible: 1,
                shape: MUX_CURSOR_SHAPE_BAR,
                has_colour: 1,
                colour: 2,
                pad: 0,
            },
            ..empty_fact()
        };
        let term_modes_fact = MuxPaneFact {
            kind: MUX_PANE_FACT_TERMINAL_MODES,
            value: MUX_TERM_MODE_INSERT | MUX_TERM_MODE_WRAP | MUX_TERM_MODE_SYNCHRONIZED_OUTPUT,
            ..empty_fact()
        };
        for fact in [
            path_fact,
            pb_fact,
            tty_fact,
            hist_fact,
            ch_fact,
            colours_fact,
            sr_fact,
            output_fact,
            search_fact,
            tabs_fact,
            cursor_shape_fact,
            term_modes_fact,
        ] {
            assert_eq!(
                mux_submit_pane_fact(engine, now_ms, 0, &raw const fact),
                MUX_OK
            );
        }
        let mut drain_reply = sentinel_reply();
        let mut drain_buf = [0_u8; 64];
        let mut drain_len = 0_usize;
        while mux_next_reply(
            engine,
            &raw mut drain_reply,
            drain_buf.as_mut_ptr(),
            drain_buf.len(),
            &raw mut drain_len,
        ) == MUX_OK
        {
            assert_eq!(drain_reply.kind, MUX_REPLY_OK);
        }

        let target = MuxFormatTarget {
            has_session: 1,
            session_id: 0,
            has_window_index: 1,
            window_index: 0,
            has_pane: 1,
            pane_id: 0,
            ..MuxFormatTarget::default()
        };
        let mut buf = [0_u8; 512];
        let mut len = 0_usize;
        let pushed_fmt = b"#{pane_path}|#{pane_pb_state}|#{pane_pb_progress}|#{pane_tty}|#{history_bytes}|#{cursor_character}|#{cursor_shape}|#{cursor_colour}|#{pane_fg}|#{pane_bg}|#{scroll_region_upper}-#{scroll_region_lower}|#{pane_output_generation}:#{pane_unseen_changes}|#{pane_search_string}|#{pane_tabs}|#{insert_flag}#{synchronized_output_flag}";
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                pushed_fmt.as_ptr(),
                pushed_fmt.len(),
                ptr::null(),
                0,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(
            &buf[..len],
            b"file://h/p|normal|42|/dev/pts/7|2048|Q|bar|green|red|blue|2-18|99:1|needle|8,16,24|11"
        );

        let dyn_fmt = b"hb=#{history_all_bytes}";
        let mut needed = 0_usize;
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                dyn_fmt.as_ptr(),
                dyn_fmt.len(),
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                &raw mut needed
            ),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 28);
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                dyn_fmt.as_ptr(),
                dyn_fmt.len(),
                ptr::null(),
                0,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_NEED_FACTS
        );
        assert_eq!(len, 28);
        assert_eq!(u32::from_le_bytes(buf[0..4].try_into().unwrap()), 1);
        assert_eq!(
            u32::from_le_bytes(buf[4..8].try_into().unwrap()),
            MUX_FACT_QUERY_HISTORY_ALL_BYTES
        );

        let answer = MuxPaneFactAnswer {
            query: MuxPaneFactQuery {
                kind: MUX_FACT_QUERY_HISTORY_ALL_BYTES,
                pane_id: 0,
                param0: 0,
                param1: 0,
                param2: 0,
                pad: 0,
                pattern: empty_bytes(),
            },
            value_kind: MUX_FACT_ANSWER_BYTES,
            has_matched_row: 0,
            matched_row: 0,
            pad: 0,
            bytes: mux_bytes(b"4096"),
        };
        assert_eq!(
            mux_expand_format(
                engine,
                now_ms,
                &raw const target,
                dyn_fmt.as_ptr(),
                dyn_fmt.len(),
                &raw const answer,
                1,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(&buf[..len], b"hb=4096");

        let mut req = sentinel_request();
        let mut reply = sentinel_reply();

        let cap_cmd = to_mux_bytes(&[b"capture-pane", b"-p", b"-a", b"-q"]);
        assert_eq!(
            mux_submit_command(engine, now_ms, ptr::null(), cap_cmd.as_ptr(), cap_cmd.len()),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_ABSENT
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK_RAW);
        assert_eq!(&buf[..len], b"\n");

        let alt_on = MuxPaneFact {
            kind: MUX_PANE_FACT_ALTERNATE_SCREEN,
            value: 1,
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const alt_on),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        assert_eq!(
            mux_submit_command(engine, now_ms, ptr::null(), cap_cmd.as_ptr(), cap_cmd.len()),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_CAPTURE_PANE);
        assert_eq!(
            mux_complete_pane_captured(
                engine,
                now_ms,
                req.id,
                MUX_CAPTURE_RESULT_NO_ALTERNATE_SCREEN,
                ptr::null(),
                0
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK_RAW);
        assert_eq!(&buf[..len], b"\n");

        let cap_cmd2 = to_mux_bytes(&[b"capture-pane", b"-p"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                cap_cmd2.as_ptr(),
                cap_cmd2.len()
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_CAPTURE_PANE);
        assert_eq!(
            mux_complete_pane_captured(
                engine,
                now_ms,
                req.id,
                MUX_CAPTURE_RESULT_BYTES,
                b"ok\n".as_ptr(),
                3
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK_RAW);
        assert_eq!(&buf[..len], b"ok\n");

        let clear_cmd = to_mux_bytes(&[b"clear-history", b"-H"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                clear_cmd.as_ptr(),
                clear_cmd.len()
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_CLEAR_PANE_HISTORY);
        assert_eq!(req.needs_completion, 1);
        assert_eq!(req.mode, MUX_CLEAR_HYPERLINKS_CLEAR);
        assert_eq!(
            mux_complete_clear_pane_history(engine, now_ms, req.id),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        let trim_cmd = to_mux_bytes(&[b"resize-pane", b"-T"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                trim_cmd.as_ptr(),
                trim_cmd.len()
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_TRIM_PANE_HISTORY);
        assert_eq!(req.needs_completion, 1);
        assert_eq!(
            mux_complete_trim_pane_history(engine, now_ms, req.id),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        let pipe_cmd = to_mux_bytes(&[b"pipe-pane", b"-I", b"cat"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                pipe_cmd.as_ptr(),
                pipe_cmd.len()
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_OPEN_PANE_PIPE);
        assert_eq!(req.mode, MUX_PIPE_DIR_INPUT);
        assert_eq!(&buf[..len], b"cat");
        assert_eq!(
            mux_complete_pipe_opened(engine, now_ms, req.id, 999),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        assert_eq!(mux_submit_pane_pipe_closed(engine, now_ms, 0), MUX_OK);
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            assert_eq!(reply.kind, MUX_REPLY_OK);
        }

        let query_cmd = to_mux_bytes(&[b"display-message", b"-p", b"#{history_all_bytes}"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                query_cmd.as_ptr(),
                query_cmd.len()
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_QUERY_PANE_FACTS);
        assert_eq!(req.argument_count, 1);
        assert_eq!(
            mux_complete_pane_facts(engine, now_ms, req.id, &raw const answer, 1),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        assert_eq!(decode_records(&buf[..len], 1), vec![b"4096".as_slice()]);

        let split_empty = to_mux_bytes(&[b"split-window", b"-I"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                split_empty.as_ptr(),
                split_empty.len()
            ),
            MUX_OK
        );
        let mut saw_feed = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_FEED_PANE_INPUT {
                saw_feed = true;
                assert_eq!(
                    mux_complete_pane_input_finished(engine, now_ms, req.id),
                    MUX_OK
                );
            }
        }
        assert!(saw_feed);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        mux_engine_free(engine);
    }
}

#[test]
fn popup_editor_acl_reports_and_shell_check_ffi_surface() {
    let limits = test_limits();
    let mut engine: *mut MuxEngine = ptr::null_mut();
    let startup = MuxStartup {
        shell: empty_bytes(),
        editor: empty_bytes(),
        time_zone: mux_bytes(b"UTC"),
        global_environment: ptr::null(),
        global_environment_count: 0,
        has_shell: 0,
        has_editor: 0,
        has_time_zone: 1,
        pad: 0,
    };
    let mut now_ms = 86_400_000_u64;
    let mut req = sentinel_request();
    let mut reply = sentinel_reply();
    let mut buf = [0_u8; 2048];
    let mut len = 0_usize;

    // SAFETY: all pointers are valid, aligned, and disjoint for the duration of each call.
    unsafe {
        assert_eq!(
            mux_engine_create_with_startup(
                &raw const limits,
                &raw const startup,
                ptr::null(),
                &raw mut engine
            ),
            MUX_OK
        );
        let host = MuxHostInfo {
            host: mux_bytes(b"box.local"),
            socket_path: mux_bytes(b"/tmp/mux.sock"),
            user: mux_bytes(b"owner"),
            start_time_sec: 1_700_000_000,
            pid: 42,
            has_pid: 1,
            uid: 1000,
            has_uid: 1,
            has_start_time: 1,
            pad: 0,
        };
        assert_eq!(mux_set_host_info(engine, &raw const host), MUX_OK);
        create_started_session(engine, &mut now_ms, b"s0");
        let spec = MuxClientConnect {
            name: mux_bytes(b"t0"),
            tty: mux_bytes(b"/dev/pts/0"),
            peer_user: mux_bytes(b"owner"),
            kind: MUX_CLIENT_TERMINAL,
            has_session: 1,
            session_id: 0,
            width: 80,
            height: 24,
            features: MUX_TERM_FEATURE_CLIPBOARD,
            peer_kind: MUX_CLIENT_PEER_CREDENTIALS,
            peer_uid: 1000,
            has_peer_gid: 1,
            peer_gid: 1000,
            has_peer_user: 1,
            pad: 0,
        };
        assert_eq!(
            mux_submit_client_connect(engine, now_ms, &raw const spec),
            MUX_OK
        );
        now_ms += 1;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        let caller = empty_caller();
        let popup_cmd = b"display-popup -c t0 -w 30 -h 8 -x 4 -y 12 -T Pop -E cat";
        assert_eq!(
            mux_submit_command_text(
                engine,
                now_ms,
                &raw const caller,
                popup_cmd.as_ptr(),
                popup_cmd.len(),
            ),
            MUX_OK
        );
        now_ms += 1;
        let mut saw_open = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_OPEN_POPUP {
                saw_open = true;
                assert_eq!(req.client_id, 0);
                assert_eq!(req.width, 28);
                assert_eq!(req.height, 6);
                assert_eq!(mux_complete_popup_opened(engine, now_ms, req.id), MUX_OK);
            }
        }
        assert!(saw_open);

        let popup_fact = MuxPopupFact {
            kind: MUX_POPUP_FACT_KEY_MODES,
            mouse_modes: 0,
            key_modes: MuxPaneKeyModes {
                cursor_keys: 1,
                keypad: 1,
                bracketed_paste: 1,
                extended_keys: 1,
                extended_keys_format: 1,
                pad: 0,
                backspace: 0x7f,
            },
        };
        assert_eq!(
            mux_submit_popup_fact(engine, now_ms, 0, &raw const popup_fact),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        let mut view = MuxClientView::default();
        assert_eq!(
            mux_build_client_view(engine, now_ms, 0, &raw mut view),
            MUX_OK
        );
        assert_eq!(view.has_popup_overlay, 1);
        assert_eq!(view.popup_client_id, 0);

        let mut popup = MuxViewPopup::default();
        assert_eq!(mux_view_popup_info(engine, &raw mut popup), MUX_OK);
        assert_eq!(popup.x, 4);
        assert_eq!(popup.y, 4);
        assert_eq!(popup.width, 30);
        assert_eq!(popup.height, 8);
        assert_eq!(popup.title_text_len, 26);
        assert_eq!(popup.title_link_len, 0);

        let mut spans = [MuxViewSpan::default(); 8];
        let mut span_len = 0_usize;
        assert_eq!(
            mux_view_popup_title_spans(engine, spans.as_mut_ptr(), spans.len(), &raw mut span_len),
            MUX_OK
        );
        assert!(span_len >= 1);
        let mut title_len = 0_usize;
        assert_eq!(
            mux_view_popup_title_text(engine, buf.as_mut_ptr(), buf.len(), &raw mut title_len),
            MUX_OK
        );
        assert_eq!(&buf[..3], b"Pop");
        assert_eq!(title_len, 26);
        let mut link_len = 0_usize;
        assert_eq!(
            mux_view_popup_title_links(engine, buf.as_mut_ptr(), buf.len(), &raw mut link_len),
            MUX_OK
        );
        assert_eq!(link_len, 0);

        assert_eq!(mux_submit_key(engine, now_ms, 0, u64::from(b'a')), MUX_OK);
        let mut saw_write = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_WRITE_POPUP {
                saw_write = true;
                assert_eq!(&buf[..len], b"a");
            }
        }
        assert!(saw_write);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        assert_eq!(
            mux_submit_popup_exited(engine, now_ms, 0, MUX_EXIT_EXITED, 0),
            MUX_OK
        );
        let mut saw_close = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_CLOSE_POPUP {
                saw_close = true;
            }
        }
        assert!(saw_close);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        let acl_cmd = b"server-access -a alice";
        assert_eq!(
            mux_submit_command_text(
                engine,
                now_ms,
                &raw const caller,
                acl_cmd.as_ptr(),
                acl_cmd.len(),
            ),
            MUX_OK
        );
        let mut saw_lookup = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_LOOKUP_ACCOUNT {
                saw_lookup = true;
                let alice = b"alice";
                assert_eq!(
                    mux_complete_account_resolved(
                        engine,
                        now_ms,
                        req.id,
                        1,
                        2000,
                        alice.as_ptr(),
                        alice.len()
                    ),
                    MUX_OK
                );
            }
        }
        assert!(saw_lookup);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        let list_acl_cmd = b"server-access -l";
        assert_eq!(
            mux_submit_command_text(
                engine,
                now_ms,
                &raw const caller,
                list_acl_cmd.as_ptr(),
                list_acl_cmd.len(),
            ),
            MUX_OK
        );
        let mut saw_list_lookup = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_LOOKUP_ACCOUNT_NAMES {
                saw_list_lookup = true;
                assert_eq!(req.argument_count, 2);
                assert_eq!(len, 16);
                let q0_kind = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
                let q0_id = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
                let q1_kind = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
                let q1_id = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
                assert_eq!((q0_kind, q0_id), (1, 1000));
                assert_eq!((q1_kind, q1_id), (1, 2000));
                let bad_pad = [MuxAccountNameAnswer {
                    name: empty_bytes(),
                    found: 0,
                    pad: 1,
                }];
                assert_eq!(
                    mux_complete_account_names_resolved(
                        engine,
                        now_ms,
                        req.id,
                        bad_pad.as_ptr(),
                        bad_pad.len(),
                    ),
                    MUX_BAD_ARGUMENT
                );
                let bad_missing = [MuxAccountNameAnswer {
                    name: mux_bytes(b"x"),
                    found: 0,
                    pad: 0,
                }];
                assert_eq!(
                    mux_complete_account_names_resolved(
                        engine,
                        now_ms,
                        req.id,
                        bad_missing.as_ptr(),
                        bad_missing.len(),
                    ),
                    MUX_BAD_ARGUMENT
                );
                assert_eq!(
                    mux_complete_account_names_resolved(engine, now_ms, req.id, ptr::null(), 1025),
                    MUX_TOO_LARGE
                );
                let answers = [
                    MuxAccountNameAnswer {
                        name: mux_bytes(b"owner"),
                        found: 1,
                        pad: 0,
                    },
                    MuxAccountNameAnswer {
                        name: empty_bytes(),
                        found: 0,
                        pad: 0,
                    },
                ];
                assert_eq!(
                    mux_complete_account_names_resolved(
                        engine,
                        now_ms,
                        req.id,
                        answers.as_ptr(),
                        answers.len(),
                    ),
                    MUX_OK
                );
                assert_eq!(
                    mux_complete_account_names_resolved(
                        engine,
                        now_ms,
                        req.id,
                        answers.as_ptr(),
                        answers.len(),
                    ),
                    MUX_ABSENT
                );
            }
        }
        assert!(saw_list_lookup);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        assert_eq!(
            decode_records(&buf[..len], reply.line_count),
            vec![b"owner (U,W)".as_slice(), b"unknown (U,W)".as_slice()]
        );

        let unknown_peer = MuxClientConnect {
            name: mux_bytes(b"u0"),
            tty: mux_bytes(b"/dev/pts/8"),
            peer_user: empty_bytes(),
            kind: MUX_CLIENT_TERMINAL,
            has_session: 1,
            session_id: 0,
            width: 80,
            height: 24,
            features: 0,
            peer_kind: MUX_CLIENT_PEER_UNKNOWN,
            peer_uid: 0,
            has_peer_gid: 0,
            peer_gid: 0,
            has_peer_user: 0,
            pad: 0,
        };
        assert_eq!(
            mux_submit_client_connect(engine, now_ms, &raw const unknown_peer),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_ERROR);
        assert_eq!(&buf[..len], b"access not allowed");

        let bad_peer_spec = MuxClientConnect {
            peer_kind: 99,
            ..unknown_peer
        };
        assert_eq!(
            mux_submit_client_connect(engine, now_ms, &raw const bad_peer_spec),
            MUX_BAD_ARGUMENT
        );

        let legacy_ev = MuxMouseEvent {
            x: 1,
            y: 1,
            kind: MUX_MOUSE_EVENT_UP,
            has_button: 0,
            button: 0,
            modifiers: 0,
            encoding: MUX_MOUSE_ENCODING_LEGACY,
        };
        assert_eq!(
            mux_submit_mouse(engine, now_ms, 0, &raw const legacy_ev),
            MUX_OK
        );
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        let terms_cmd = b"show-messages -T";
        assert_eq!(
            mux_submit_command_text(
                engine,
                now_ms,
                &raw const caller,
                terms_cmd.as_ptr(),
                terms_cmd.len(),
            ),
            MUX_OK
        );
        let mut saw_terms = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_QUERY_TERMINALS {
                saw_terms = true;
                let report = b"term-0: xterm-256color\n";
                assert_eq!(
                    mux_complete_terminals_report(
                        engine,
                        now_ms,
                        req.id,
                        report.as_ptr(),
                        report.len()
                    ),
                    MUX_OK
                );
            }
        }
        assert!(saw_terms);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        assert_eq!(
            decode_records(&buf[..len], reply.line_count),
            vec![b"term-0: xterm-256color".as_slice()]
        );

        let jobs_cmd = b"show-messages -J";
        assert_eq!(
            mux_submit_command_text(
                engine,
                now_ms,
                &raw const caller,
                jobs_cmd.as_ptr(),
                jobs_cmd.len(),
            ),
            MUX_OK
        );
        let mut saw_jobs = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_QUERY_JOBS {
                saw_jobs = true;
                let report = b"job-1: running\n";
                assert_eq!(
                    mux_complete_jobs_report(engine, now_ms, req.id, report.as_ptr(), report.len()),
                    MUX_OK
                );
            }
        }
        assert!(saw_jobs);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);
        assert_eq!(
            decode_records(&buf[..len], reply.line_count),
            vec![b"job-1: running".as_slice()]
        );

        let shell_cmd = b"set-option -g default-shell /bin/zsh";
        assert_eq!(
            mux_submit_command_text(
                engine,
                now_ms,
                &raw const caller,
                shell_cmd.as_ptr(),
                shell_cmd.len(),
            ),
            MUX_OK
        );
        let mut saw_check = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_CHECK_EXECUTABLE {
                saw_check = true;
                assert_eq!(
                    mux_complete_executable_checked(engine, now_ms, req.id, MUX_EXECUTABLE_OK),
                    MUX_OK
                );
            }
        }
        assert!(saw_check);
        assert_eq!(
            mux_next_reply(
                engine,
                &raw mut reply,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(reply.kind, MUX_REPLY_OK);

        let set_buf = b"set-buffer hello";
        assert_eq!(
            mux_submit_command_text(
                engine,
                now_ms,
                &raw const caller,
                set_buf.as_ptr(),
                set_buf.len(),
            ),
            MUX_OK
        );
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        let chooser = b"choose-buffer -t %0";
        assert_eq!(
            mux_submit_command_text(
                engine,
                now_ms,
                &raw const caller,
                chooser.as_ptr(),
                chooser.len(),
            ),
            MUX_OK
        );
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        assert_eq!(mux_submit_key(engine, now_ms, 0, u64::from(b'e')), MUX_OK);
        let mut saw_tmp = false;
        let mut editor_pane = 0_u32;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_CREATE_TEMP_FILE {
                saw_tmp = true;
                let path = b"/tmp/tmux-buf.tmp";
                assert_eq!(
                    mux_complete_temp_file_created(
                        engine,
                        now_ms,
                        req.id,
                        path.as_ptr(),
                        path.len()
                    ),
                    MUX_OK
                );
            } else if req.kind == MUX_REQUEST_CHECK_EXECUTABLE {
                assert_eq!(
                    mux_complete_executable_checked(engine, now_ms, req.id, MUX_EXECUTABLE_OK),
                    MUX_OK
                );
            } else if req.kind == MUX_REQUEST_START_PANE {
                editor_pane = req.pane_id;
                assert_eq!(mux_complete_started(engine, now_ms, req.id, 999), MUX_OK);
            }
        }
        assert!(saw_tmp);
        assert!(editor_pane != 0);
        assert_eq!(
            mux_submit_pane_exited(engine, now_ms, editor_pane, MUX_EXIT_EXITED, 0),
            MUX_OK
        );
        let mut saw_read = false;
        let mut saw_remove = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_READ_FILE {
                saw_read = true;
                let updated = b"edited";
                assert_eq!(
                    mux_complete_file_read(engine, now_ms, req.id, updated.as_ptr(), updated.len()),
                    MUX_OK
                );
            } else if req.kind == MUX_REQUEST_REMOVE_FILE {
                saw_remove = true;
            }
        }
        assert!(saw_read);
        assert!(saw_remove);

        mux_engine_free(engine);
    }
}

#[test]
fn view_with_facts_streaming_job_and_cancellations_ffi() {
    let limits = test_limits();
    let mut engine: *mut MuxEngine = ptr::null_mut();
    let mut now_ms = 1_000_u64;
    let mut req = sentinel_request();
    let mut reply = sentinel_reply();
    let mut buf = [0_u8; 2048];
    let mut len = 0_usize;

    // SAFETY: valid pointers owned by this test.
    unsafe {
        assert_eq!(
            mux_engine_create(&raw const limits, &raw mut engine),
            MUX_OK
        );
        let new_sess = to_mux_bytes(&[b"new-session", b"-d", b"-s", b"s"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                new_sess.as_ptr(),
                new_sess.len()
            ),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_START_PANE);
        assert_eq!(mux_complete_started(engine, now_ms, req.id, 100), MUX_OK);
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        let spec = MuxClientConnect {
            name: mux_bytes(b"c0"),
            tty: mux_bytes(b"/dev/pts/0"),
            peer_user: empty_bytes(),
            kind: MUX_CLIENT_TERMINAL,
            has_session: 1,
            session_id: 0,
            width: 80,
            height: 24,
            features: 0,
            peer_kind: MUX_CLIENT_PEER_SERVER_OWNER,
            peer_uid: 0,
            has_peer_gid: 0,
            peer_gid: 0,
            has_peer_user: 0,
            pad: 0,
        };
        assert_eq!(
            mux_submit_client_connect(engine, now_ms, &raw const spec),
            MUX_OK
        );
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        let set_sf = to_mux_bytes(&[b"set-option", b"-g", b"status-format[0]", b"match=#{C:hi}"]);
        assert_eq!(
            mux_submit_command(engine, now_ms, ptr::null(), set_sf.as_ptr(), set_sf.len()),
            MUX_OK
        );
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}

        let mut view = MuxClientView::default();
        let mut missing_len = 0_usize;
        assert_eq!(
            mux_build_client_view_with_facts(
                engine,
                now_ms,
                0,
                ptr::null(),
                0,
                &raw mut view,
                ptr::null_mut(),
                0,
                &raw mut missing_len
            ),
            MUX_TOO_SMALL
        );
        assert_eq!(missing_len, 30);
        assert_eq!(
            mux_build_client_view_with_facts(
                engine,
                now_ms,
                0,
                ptr::null(),
                0,
                &raw mut view,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut missing_len
            ),
            MUX_NEED_FACTS
        );
        assert_eq!(missing_len, 30);
        assert_eq!(u32::from_le_bytes(buf[0..4].try_into().unwrap()), 1);
        assert_eq!(
            u32::from_le_bytes(buf[4..8].try_into().unwrap()),
            MUX_FACT_QUERY_PANE_SEARCH
        );

        let search_ans = MuxPaneFactAnswer {
            query: MuxPaneFactQuery {
                kind: MUX_FACT_QUERY_PANE_SEARCH,
                pane_id: 0,
                param0: MUX_SEARCH_MATCH_GLOB,
                param1: MUX_SEARCH_CASE_SENSITIVE,
                param2: 0,
                pad: 0,
                pattern: mux_bytes(b"hi"),
            },
            value_kind: MUX_FACT_ANSWER_SEARCH,
            has_matched_row: 1,
            matched_row: 0,
            pad: 0,
            bytes: empty_bytes(),
        };
        assert_eq!(
            mux_build_client_view_with_facts(
                engine,
                now_ms,
                0,
                &raw const search_ans,
                1,
                &raw mut view,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut missing_len
            ),
            MUX_OK
        );
        assert_eq!(missing_len, 0);
        assert_eq!(
            mux_view_status_line_text(engine, 0, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_OK
        );
        assert!(buf[..len].starts_with(b"match=1"));

        let set_job_sf = to_mux_bytes(&[b"set-option", b"-g", b"status-format[0]", b"#(echo run)"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                set_job_sf.as_ptr(),
                set_job_sf.len()
            ),
            MUX_OK
        );
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        assert_eq!(
            mux_build_client_view(engine, now_ms, 0, &raw mut view),
            MUX_OK
        );
        assert_eq!(
            mux_next_request(
                engine,
                &raw mut req,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut len
            ),
            MUX_OK
        );
        assert_eq!(req.kind, MUX_REQUEST_RUN_JOB);
        assert_eq!(req.job_output_mode, MUX_JOB_OUTPUT_STREAM);
        let stream_job_id = req.id;

        now_ms += 2_000;
        let chunk = b"first\n";
        assert_eq!(
            mux_submit_job_output(engine, now_ms, stream_job_id, chunk.as_ptr(), chunk.len()),
            MUX_OK
        );
        assert_eq!(
            mux_build_client_view(engine, now_ms, 0, &raw mut view),
            MUX_OK
        );
        assert_eq!(
            mux_view_status_line_text(engine, 0, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_OK
        );
        assert!(buf[..len].starts_with(b"first"));

        let refresh_s = to_mux_bytes(&[b"refresh-client", b"-S", b"-t", b"c0"]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                ptr::null(),
                refresh_s.as_ptr(),
                refresh_s.len()
            ),
            MUX_OK
        );
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        while mux_next_reply(
            engine,
            &raw mut reply,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {}
        assert_eq!(
            mux_build_client_view(engine, now_ms, 0, &raw mut view),
            MUX_OK
        );
        let mut saw_cancel_job = false;
        let mut saw_new_job = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_CANCEL_JOB {
                assert_eq!(req.target_request_id, stream_job_id);
                assert_eq!(req.needs_completion, 0);
                saw_cancel_job = true;
            } else if req.kind == MUX_REQUEST_RUN_JOB {
                assert_eq!(req.job_output_mode, MUX_JOB_OUTPUT_STREAM);
                saw_new_job = true;
            }
        }
        assert!(saw_cancel_job);
        assert!(saw_new_job);
        assert_eq!(
            mux_submit_job_output(engine, now_ms, stream_job_id, chunk.as_ptr(), chunk.len()),
            MUX_ABSENT
        );
        assert_eq!(
            mux_complete_job(engine, now_ms, stream_job_id, 0, ptr::null(), 0),
            MUX_ABSENT
        );

        let split_i = to_mux_bytes(&[b"split-window", b"-I"]);
        assert_eq!(
            mux_submit_command(engine, now_ms, ptr::null(), split_i.as_ptr(), split_i.len()),
            MUX_OK
        );
        let mut feed_req_id = 0_u64;
        let mut empty_pane_id = 0_u32;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_FEED_PANE_INPUT {
                feed_req_id = req.id;
                empty_pane_id = req.pane_id;
            }
        }
        assert!(feed_req_id != 0);
        let client_caller = MuxCaller {
            directory: empty_bytes(),
            home: empty_bytes(),
            environment: ptr::null(),
            environment_count: 0,
            client_id: 0,
            has_client: 1,
            has_directory: 0,
            has_home: 0,
        };
        let target_arg = format!("%{empty_pane_id}");
        let kill_p = to_mux_bytes(&[b"kill-pane", b"-t", target_arg.as_bytes()]);
        assert_eq!(
            mux_submit_command(
                engine,
                now_ms,
                &raw const client_caller,
                kill_p.as_ptr(),
                kill_p.len()
            ),
            MUX_OK
        );
        let mut saw_cancel_input = false;
        while mux_next_request(
            engine,
            &raw mut req,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        ) == MUX_OK
        {
            if req.kind == MUX_REQUEST_CANCEL_PANE_INPUT {
                assert_eq!(req.target_request_id, feed_req_id);
                assert_eq!(req.needs_completion, 0);
                saw_cancel_input = true;
            }
        }
        assert!(saw_cancel_input);
        assert_eq!(
            mux_complete_pane_input_finished(engine, now_ms, feed_req_id),
            MUX_ABSENT
        );

        let bad_shape = MuxPaneFact {
            kind: MUX_PANE_FACT_CURSOR,
            cursor: MuxPaneCursor {
                shape: 99,
                ..MuxPaneCursor::default()
            },
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const bad_shape),
            MUX_BAD_ARGUMENT
        );
        let bad_tabs_len = MuxPaneFact {
            kind: MUX_PANE_FACT_TABS,
            tabs: ptr::null(),
            tabs_count: 10_001,
            ..empty_fact()
        };
        assert_eq!(
            mux_submit_pane_fact(engine, now_ms, 0, &raw const bad_tabs_len),
            MUX_TOO_LARGE
        );
        let _ = MUX_JOB_OUTPUT_ON_EXIT;

        mux_engine_free(engine);
    }
}
