use multiplexer_lang::{CommandKind, StrtonumError, parse_strtonum};
use multiplexer_layout::{
    FloatPaneSpec, FloatingBorder, FloatingMoveSpec, FloatingPaneSpec, FloatingPlacement,
    FloatingResize, FocusPolicy, LAYOUT_DEPTH_MAX, LayoutError, ModalPolicy, OverZoomPolicy,
    PANE_SIZE_MIN, PositionSpec, Preset, PresetOptions, ResizeAnchor, RotateDirection, SignedRect,
    SizeSpec, SplitAxis, SplitOptions as LayoutSplitOptions, SplitScope, SplitSide,
    WINDOW_SIZE_MAX, ZOrderMove, ZoomPolicy, is_json_layout_bytes,
};
use multiplexer_options::{
    Node, PaneId as OptPaneId, ScalarValue, SessionId as OptSessionId, WindowId as OptWindowId,
    search_builtin,
};
use multiplexer_state::{
    BorderStatus, BreakPaneSingleOutcome, DetachMode, JoinPaneSpec, LayoutSelectError, MarkedPane,
    NewFloatingPaneSpec, PaneFlags, PaneId, SessionId, ShuffleOutcome, SplitPaneWithSpec,
    StateError, SwapPaneOutcome, WindowId,
    environment::{Environment, Visibility},
    find::Direction,
};

use crate::{
    clients::{self, ClientFlags},
    commands::{
        detach_mode, expand_error_result, expand_error_result_with_resume, is_empty_pane_command,
        merge_needed_queries, mode_commands, option_commands::with_checked_shell, prefixed,
        resolve_final_window_name, state_error_result, store_commands, window_commands,
    },
    context::{CommandContext, CommandResult},
    expand::ExpandError,
    hooks::{PaneExitStatusMode, WaitRequest},
    io::{
        AlternateScreen, CAPTURE_BYTES_MAX, CaptureContent, CaptureEmptyCells, CaptureEscape,
        CaptureLineBound, CaptureLineFlags, CaptureLineNumbers, CaptureLineTime, CaptureScreen,
        CaptureSequences, CaptureTrailingSpaces, CaptureWrappedLines, ClearHyperlinks,
        ClientExitReason, ClientKind, CompletionOutcome, OUTPUT_REQUEST_LIMIT_MESSAGE,
        PaneCaptureResult, PaneCaptureSource, PaneFactQuery, PaneHistory, PipeDirection,
        RedrawScope, RequestKind,
    },
    modes::PaneModeKind,
    names::{check_name, clean_name},
    stores::PaneMeta,
    table::CommandRegistration,
    variables::FormatTarget,
};

const SPLIT_WINDOW_TEMPLATE: &[u8] = b"#{session_name}:#{window_index}.#{pane_index}";
const BREAK_PANE_TEMPLATE: &[u8] = b"#{session_name}:#{window_index}.#{pane_index}";
const DEFAULT_WINDOW_WIDTH: u32 = 80;
const DEFAULT_WINDOW_HEIGHT: u32 = 24;
const QUIRK_SWAP_PANE_CROSS_WINDOW_MARK: &str = "server.swap-pane-cross-window-resurrects-mark";
const QUIRK_SWAP_PANE_DIRECTION_ERROR_UNZOOMS: &str = "server.swap-pane-direction-error-unzooms";
const DIFF_ROTATE_WINDOW_KEEPS_PANE_SIZES: &str = "server.rotate-window-keeps-pane-sizes";
const DIFF_SPLIT_ZOOM_SKIPS_NEW_PANE_FIT: &str = "server.split-zoom-skips-new-pane-fit";
const DIFF_TILED_NEW_PANE_ON_ZOOMED_FLOAT: &str = "server.tiled-new-pane-on-zoomed-float-exit";
const DIFF_SPLIT_FAILED_SPAWN_UNTOUCHED: &str = "server.split-window-failed-spawn-untouched";
const DIFF_CAPTURE_PANE_P_NO_CLIENT: &str = "server.capture-pane-p-no-client";
const DIFF_PANE_INPUT_NO_CLIENT: &str = "server.pane-input-no-client";
const DIFF_CAPTURE_BYTES_LIMIT: &str = "limit.panes.capture-bytes";

pub(crate) const COMMANDS: &[CommandRegistration] = &[
    CommandRegistration {
        kind: CommandKind::SplitWindow,
        check_supported: None,
        handler: exec_split_window,
    },
    CommandRegistration {
        kind: CommandKind::NewPane,
        check_supported: None,
        handler: exec_split_window,
    },
    CommandRegistration {
        kind: CommandKind::KillPane,
        check_supported: None,
        handler: exec_kill_pane,
    },
    CommandRegistration {
        kind: CommandKind::SelectPane,
        check_supported: None,
        handler: exec_select_pane,
    },
    CommandRegistration {
        kind: CommandKind::LastPane,
        check_supported: None,
        handler: exec_last_pane,
    },
    CommandRegistration {
        kind: CommandKind::SwapPane,
        check_supported: None,
        handler: exec_swap_pane,
    },
    CommandRegistration {
        kind: CommandKind::RotateWindow,
        check_supported: None,
        handler: exec_rotate_window,
    },
    CommandRegistration {
        kind: CommandKind::ResizePane,
        check_supported: None,
        handler: exec_resize_pane,
    },
    CommandRegistration {
        kind: CommandKind::ResizeWindow,
        check_supported: None,
        handler: exec_resize_window,
    },
    CommandRegistration {
        kind: CommandKind::SelectLayout,
        check_supported: None,
        handler: exec_select_layout,
    },
    CommandRegistration {
        kind: CommandKind::NextLayout,
        check_supported: None,
        handler: exec_next_layout,
    },
    CommandRegistration {
        kind: CommandKind::PreviousLayout,
        check_supported: None,
        handler: exec_previous_layout,
    },
    CommandRegistration {
        kind: CommandKind::BreakPane,
        check_supported: None,
        handler: exec_break_pane,
    },
    CommandRegistration {
        kind: CommandKind::JoinPane,
        check_supported: None,
        handler: exec_join_pane,
    },
    CommandRegistration {
        kind: CommandKind::MovePane,
        check_supported: None,
        handler: exec_move_pane,
    },
    CommandRegistration {
        kind: CommandKind::RespawnPane,
        check_supported: None,
        handler: exec_respawn_pane,
    },
    CommandRegistration {
        kind: CommandKind::RespawnWindow,
        check_supported: None,
        handler: exec_respawn_window,
    },
    CommandRegistration {
        kind: CommandKind::CapturePane,
        check_supported: None,
        handler: exec_capture_pane,
    },
    CommandRegistration {
        kind: CommandKind::PipePane,
        check_supported: None,
        handler: exec_pipe_pane,
    },
    CommandRegistration {
        kind: CommandKind::ClearHistory,
        check_supported: None,
        handler: exec_clear_history,
    },
];

struct SplitOptions {
    border_lines: Option<u32>,
    window_style: Option<Vec<u8>>,
    active_border_style: Option<Vec<u8>>,
    border_style: Option<Vec<u8>>,
    remain_key: bool,
    remain_format: Option<Vec<u8>>,
    title: Option<Vec<u8>>,
    print_format: Option<Vec<u8>>,
}

enum SplitPlan {
    Floating {
        spec: FloatingPaneSpec,
        over_zoom: bool,
        borderless: bool,
    },
    Split {
        options: LayoutSplitOptions,
        borderless: bool,
    },
}

struct SplitCommit {
    session: SessionId,
    link_index: u32,
    window: WindowId,
    target_pane: PaneId,
    new_pane: PaneId,
    plan: SplitPlan,
    empty: bool,
    input: bool,
    wait_exit: bool,
    arguments: Vec<Vec<u8>>,
    start_path: Vec<u8>,
    shell: Vec<u8>,
    options: SplitOptions,
    unzoomed_before_start: bool,
}

const MS_PER_SECOND: u64 = 1_000;

fn c_string_prefix(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn pane_has_exited(ctx: &CommandContext<'_>, pane: PaneId) -> bool {
    let Some(detail) = ctx.state().pane_detail(pane) else {
        return true;
    };
    !detail.flags.contains(PaneFlags::HAS_PTY)
        || detail.pid == 0
        || ctx
            .pane_meta(pane)
            .is_some_and(|meta| meta.dead_status.is_some() || meta.empty)
}

fn parse_capture_bound(
    ctx: &mut CommandContext<'_>,
    flag: u8,
    target: FormatTarget<'_>,
    dash_bound: CaptureLineBound,
    fallback: CaptureLineBound,
    missing_queries: &mut Vec<PaneFactQuery>,
) -> Result<CaptureLineBound, CommandResult> {
    let Some(raw) = ctx.flag_value(flag).map(<[u8]>::to_vec) else {
        return Ok(fallback);
    };
    if c_string_prefix(&raw) == b"-" {
        return Ok(dash_bound);
    }
    let expanded = match ctx.expand_format(&raw, target) {
        Ok(val) => val,
        Err(ExpandError::NeedFacts(queries)) => {
            merge_needed_queries(missing_queries, queries);
            return Ok(fallback);
        }
        Err(err) => return Err(expand_error_result(err)),
    };
    match parse_strtonum(
        c_string_prefix(&expanded),
        i64::from(i32::MIN),
        i64::from(i16::MAX),
    ) {
        Ok(n) => Ok(CaptureLineBound::Line(
            i32::try_from(n).expect("capture bound fits in i32"),
        )),
        Err(_) => Ok(fallback),
    }
}

fn parse_capture_bounds(
    ctx: &mut CommandContext<'_>,
) -> Result<(CaptureLineBound, CaptureLineBound), CommandResult> {
    let target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let mut missing_queries = Vec::new();
    let start = parse_capture_bound(
        ctx,
        b'S',
        target,
        CaptureLineBound::HistoryTop,
        CaptureLineBound::VisibleTop,
        &mut missing_queries,
    )?;
    let end = parse_capture_bound(
        ctx,
        b'E',
        target,
        CaptureLineBound::VisibleBottom,
        CaptureLineBound::VisibleBottom,
        &mut missing_queries,
    )?;
    if !missing_queries.is_empty() {
        return Err(CommandResult::NeedFacts {
            queries: missing_queries,
            resume: None,
            trace: Vec::new(),
        });
    }
    Ok((start, end))
}

fn build_capture_history_source(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
) -> Result<PaneCaptureSource, CommandResult> {
    let screen = if ctx.has_flag(b'a') {
        CaptureScreen::Alternate
    } else if ctx.has_flag(b'M')
        && matches!(
            ctx.modes().pane_top_mode(pane),
            Some(PaneModeKind::Copy | PaneModeKind::View)
        )
    {
        CaptureScreen::Mode
    } else {
        CaptureScreen::Main
    };
    let (start, end) = parse_capture_bounds(ctx)?;
    let join_lines = ctx.has_flag(b'J');
    Ok(PaneCaptureSource::History {
        screen,
        content: if ctx.has_flag(b'H') {
            CaptureContent::Hyperlinks
        } else {
            CaptureContent::Text
        },
        start,
        end,
        sequences: if ctx.has_flag(b'e') {
            CaptureSequences::Include
        } else {
            CaptureSequences::Plain
        },
        escape: if ctx.has_flag(b'C') {
            CaptureEscape::Octal
        } else {
            CaptureEscape::Raw
        },
        wrapped_lines: if join_lines {
            CaptureWrappedLines::Join
        } else {
            CaptureWrappedLines::Break
        },
        empty_cells: if !join_lines && !ctx.has_flag(b'T') {
            CaptureEmptyCells::Include
        } else {
            CaptureEmptyCells::Omit
        },
        trailing_spaces: if !join_lines && !ctx.has_flag(b'N') {
            CaptureTrailingSpaces::Trim
        } else {
            CaptureTrailingSpaces::Preserve
        },
        line_numbers: if ctx.has_flag(b'L') {
            CaptureLineNumbers::Include
        } else {
            CaptureLineNumbers::Omit
        },
        line_flags: if ctx.has_flag(b'F') {
            CaptureLineFlags::Include
        } else {
            CaptureLineFlags::Omit
        },
        line_time: if ctx.has_flag(b'I') {
            CaptureLineTime::Include
        } else {
            CaptureLineTime::Omit
        },
    })
}

fn exec_capture_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    let pane = ctx.target().pane.expect("resolved pane target has pane");
    let quiet = ctx.has_flag(b'q');
    let print = ctx.has_flag(b'p');
    let buffer_name = ctx.flag_value(b'b').map(<[u8]>::to_vec);
    let source = if ctx.has_flag(b'R') {
        PaneCaptureSource::Grid
    } else if ctx.has_flag(b'P') && !ctx.has_flag(b'H') {
        let escape = if ctx.has_flag(b'C') {
            CaptureEscape::Octal
        } else {
            CaptureEscape::Raw
        };
        PaneCaptureSource::Pending { escape }
    } else {
        if ctx.has_flag(b'a')
            && !ctx
                .pane_meta(pane)
                .is_some_and(|meta| meta.alternate_screen == AlternateScreen::Alternate)
        {
            if !quiet {
                return CommandResult::Error(b"no alternate screen".to_vec());
            }
            return deliver_capture_bytes(ctx, b"", print, buffer_name.as_deref());
        }
        match build_capture_history_source(ctx, pane) {
            Ok(source) => source,
            Err(res) => return res,
        }
    };
    CommandResult::Wait {
        request: RequestKind::CapturePane { pane, source },
        on_complete: Box::new(move |ctx, outcome| {
            finish_capture_pane(ctx, outcome, quiet, print, buffer_name.as_deref())
        }),
    }
}

fn finish_capture_pane(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    quiet: bool,
    print: bool,
    buffer_name: Option<&[u8]>,
) -> CommandResult {
    let bytes: &[u8] = match *outcome {
        CompletionOutcome::PaneCaptured {
            result: PaneCaptureResult::Bytes(data),
        } => {
            if data.len() > CAPTURE_BYTES_MAX {
                ctx.record_difference(DIFF_CAPTURE_BYTES_LIMIT);
                return CommandResult::Error(
                    format!("captured pane too large (max {CAPTURE_BYTES_MAX} bytes)").into_bytes(),
                );
            }
            data
        }
        CompletionOutcome::PaneCaptured {
            result: PaneCaptureResult::NoAlternateScreen,
        } => {
            if !quiet {
                return CommandResult::Error(b"no alternate screen".to_vec());
            }
            b""
        }
        CompletionOutcome::Failed { reason } => return CommandResult::Error(reason.to_vec()),
        CompletionOutcome::Started { .. }
        | CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            return CommandResult::Error(b"unexpected completion for pane capture".to_vec());
        }
    };
    deliver_capture_bytes(ctx, bytes, print, buffer_name)
}

fn deliver_capture_bytes(
    ctx: &mut CommandContext<'_>,
    bytes: &[u8],
    print: bool,
    buffer_name: Option<&[u8]>,
) -> CommandResult {
    if print {
        let trimmed = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        if !ctx.has_client() {
            ctx.record_difference(DIFF_CAPTURE_PANE_P_NO_CLIENT);
            return CommandResult::Error(b"can't write to client".to_vec());
        }
        if ctx.is_control_client() {
            ctx.print_line_unsanitized(c_string_prefix(trimmed).to_vec());
            return CommandResult::Done;
        }
        if !ctx.is_unattached_non_control_client() {
            return CommandResult::Error(b"can't write to client".to_vec());
        }
        let mut out = Vec::with_capacity(trimmed.len() + 1);
        out.extend_from_slice(trimmed);
        out.push(b'\n');
        ctx.print_raw(out);
        return CommandResult::Done;
    }
    let limit = store_commands::buffer_limit(ctx.options());
    let now_sec = ctx.now_ms().div_euclid(MS_PER_SECOND);
    match ctx
        .buffers_mut()
        .paste_set(limit, now_sec, buffer_name, bytes)
    {
        Ok(events) => {
            ctx.push_buffer_events(events);
            CommandResult::Done
        }
        Err(error) => CommandResult::Error(error.to_bytes()),
    }
}

fn exec_pipe_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    let (session, link_index, _window, pane) = target_pane_coords(ctx);
    if pane_has_exited(ctx, pane) {
        return CommandResult::Error(b"target pane has exited".to_vec());
    }
    let had_pipe = ctx.pane_meta(pane).is_some_and(|meta| meta.pipe_open);
    let raw_command = ctx.positional_text(0).map(std::borrow::Cow::into_owned);
    let has_command = raw_command
        .as_deref()
        .is_some_and(|raw| !c_string_prefix(raw).is_empty());
    let opens_new_pipe = has_command && !(ctx.has_flag(b'o') && had_pipe);
    let need = u32::from(had_pipe).saturating_add(u32::from(opens_new_pipe));
    if need > 0 && !ctx.has_output_room(need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if had_pipe {
        if let Some(meta) = ctx.pane_meta_mut(pane) {
            meta.pipe_open = false;
            meta.pipe_pid = None;
        }
        let _ = ctx
            .emit_request(RequestKind::ClosePanePipe { pane })
            .expect("output room checked before close pane pipe");
    }
    if !opens_new_pipe {
        return CommandResult::Done;
    }
    let Some(raw_command) = raw_command else {
        return CommandResult::Done;
    };
    let direction = if ctx.has_flag(b'I') {
        if ctx.has_flag(b'O') {
            PipeDirection::InputOutput
        } else {
            PipeDirection::Input
        }
    } else {
        PipeDirection::Output
    };
    finish_pipe_pane_open(ctx, session, link_index, pane, direction, raw_command)
}

fn complete_pipe_pane_open(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    outcome: &CompletionOutcome<'_>,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::PipeOpened { pid } => {
            if ctx.state().pane(pane).is_none() || ctx.pane_meta(pane).is_none() {
                return CommandResult::Done;
            }
            if !ctx.has_output_room(0) {
                return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            }
            if let Some(meta) = ctx.pane_meta_mut(pane) {
                meta.pipe_open = true;
                meta.pipe_pid = Some(pid);
            }
            CommandResult::Done
        }
        CompletionOutcome::Failed { reason } => CommandResult::Error(reason.to_vec()),
        CompletionOutcome::Started { .. }
        | CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            CommandResult::Error(b"unexpected completion for pane pipe".to_vec())
        }
    }
}

fn finish_pipe_pane_open(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    pane: PaneId,
    direction: PipeDirection,
    raw_command: Vec<u8>,
) -> CommandResult {
    if ctx.state().pane(pane).is_none() || ctx.pane_meta(pane).is_none() {
        return CommandResult::Done;
    }
    let target =
        FormatTarget::from_defaults(ctx.state(), Some(session), Some(link_index), Some(pane))
            .with_client(ctx.target_client());
    let expanded = match ctx.expand_format_time(&raw_command, target) {
        Ok(val) => val,
        Err(err) => {
            return expand_error_result_with_resume(
                err,
                Box::new(move |ctx| {
                    finish_pipe_pane_open(ctx, session, link_index, pane, direction, raw_command)
                }),
            );
        }
    };
    if !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    CommandResult::Wait {
        request: RequestKind::OpenPanePipe {
            pane,
            command: expanded,
            direction,
        },
        on_complete: Box::new(move |ctx, outcome| complete_pipe_pane_open(ctx, pane, outcome)),
    }
}

fn finish_clear_pane_history(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    before_history: Option<PaneHistory>,
) -> CommandResult {
    if ctx.state().window(window).is_none() {
        return CommandResult::Done;
    }
    let mut redraw_clients = Vec::new();
    let mut all_clients = Vec::new();
    ctx.state().collect_clients(&mut all_clients);
    for cid in all_clients {
        let Some(client) = ctx.state().client(cid) else {
            continue;
        };
        let Some(sid) = client.session else {
            continue;
        };
        let Some(sess) = ctx.state().session(sid) else {
            continue;
        };
        if ctx
            .state()
            .window_link(sid, sess.current_window_index)
            .is_some_and(|link| link.window == window)
        {
            redraw_clients.push(cid);
        }
    }
    let req_need = u32::try_from(redraw_clients.len()).unwrap_or(u32::MAX);
    if !ctx.has_output_room(req_need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if let Some(meta) = ctx.pane_meta_mut(pane)
        && Some(meta.history) == before_history
    {
        meta.history.size = 0;
    }
    for cid in redraw_clients {
        let _ = ctx
            .emit_request(RequestKind::RedrawClient {
                client: cid,
                scope: RedrawScope::All,
            })
            .expect("output room checked before redraw");
    }
    CommandResult::Done
}

fn exec_clear_history(ctx: &mut CommandContext<'_>) -> CommandResult {
    let (_session, _link_index, window, pane) = target_pane_coords(ctx);
    let hyperlinks = if ctx.has_flag(b'H') {
        ClearHyperlinks::Clear
    } else {
        ClearHyperlinks::Keep
    };
    let exit_room = mode_commands::reset_pane_modes_all_room(ctx, pane);
    let wait_req = u32::from(!exit_room.kills_pane);
    let ordinary = exit_room.ordinary.saturating_add(wait_req);
    if !ctx.has_output_room(ordinary) || !ctx.has_client_end_room(exit_room.client_end) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    mode_commands::reset_pane_modes_all(ctx, pane);
    if ctx.state().pane(pane).is_none() {
        return CommandResult::Done;
    }
    let before_history = ctx.pane_meta(pane).map(|meta| meta.history);
    CommandResult::Wait {
        request: RequestKind::ClearPaneHistory { pane, hyperlinks },
        on_complete: Box::new(move |ctx, outcome| match *outcome {
            CompletionOutcome::PaneHistoryCleared => {
                finish_clear_pane_history(ctx, window, pane, before_history)
            }
            CompletionOutcome::Failed { reason } => CommandResult::Error(reason.to_vec()),
            CompletionOutcome::Started { .. }
            | CompletionOutcome::JobFinished { .. }
            | CompletionOutcome::FileRead { .. }
            | CompletionOutcome::FileWritten
            | CompletionOutcome::GlobMatched { .. }
            | CompletionOutcome::CopyModeDone { .. }
            | CompletionOutcome::PaneCaptured { .. }
            | CompletionOutcome::PaneHistoryTrimmed
            | CompletionOutcome::PipeOpened { .. }
            | CompletionOutcome::PaneInputFinished
            | CompletionOutcome::PaneFacts { .. }
            | CompletionOutcome::PopupOpened
            | CompletionOutcome::TempFileCreated { .. }
            | CompletionOutcome::AccountResolved { .. }
            | CompletionOutcome::AccountNamesResolved { .. }
            | CompletionOutcome::TerminalsReport { .. }
            | CompletionOutcome::JobsReport { .. }
            | CompletionOutcome::ExecutableChecked { .. } => {
                CommandResult::Error(b"unexpected completion for clear pane history".to_vec())
            }
        }),
    }
}

#[derive(Clone, Copy)]
struct SplitRoomShape {
    focus: FocusPolicy,
    body_zooms: bool,
    unzoom_before: bool,
    pop_zoom_after: bool,
}

fn split_commit_notes_room(
    ctx: &CommandContext<'_>,
    window: WindowId,
    shape: SplitRoomShape,
) -> u32 {
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    let mut total = if shape.focus == FocusPolicy::Detach {
        0
    } else {
        clients::control_clients(ctx.stores())
    };
    if shape.unzoom_before {
        total = total.saturating_add(layout_notes);
    }
    let body_layout_mult = if shape.body_zooms { 2 } else { 1 };
    total = total.saturating_add(layout_notes.saturating_mul(body_layout_mult));
    if shape.pop_zoom_after && !shape.body_zooms {
        total = total.saturating_add(layout_notes);
    }
    total
}

fn exec_split_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let is_new_pane = ctx.command().kind == CommandKind::NewPane;
    let (_session, _link_index, window, target_pane) = target_pane_coords(ctx);
    let mut unzoomed_sizes: Option<Vec<(PaneId, u32, u32)>> = None;
    if !is_new_pane {
        let mut restore_zoom = active_pane_is_over_zoom(ctx.state(), window);
        if !ctx.state().is_pane_visible(window, target_pane) {
            restore_zoom = false;
        }
        if !restore_zoom && ctx.state().window_zoomed_pane(window).is_some() {
            let old_sizes = collect_pane_sizes(ctx, window);
            let input = ctx.has_flag(b'I');
            let empty = input || ctx.has_flag(b'E') || is_empty_pane_command(ctx.positionals());
            let pane_count = u32::try_from(old_sizes.len()).expect("pane count fits u32");
            let unzoom_notes = clients::window_layout_change_room(ctx.stores(), window);
            let req_need = if empty {
                let shape = SplitRoomShape {
                    focus: focus_from_detach(ctx.has_flag(b'd')),
                    body_zooms: ctx.has_flag(b'Z'),
                    unzoom_before: true,
                    pop_zoom_after: false,
                };
                pane_count
                    .saturating_add(split_commit_notes_room(ctx, window, shape))
                    .saturating_add(u32::from(input && ctx.is_unattached_non_control_client()))
            } else {
                pane_count.saturating_add(1).saturating_add(unzoom_notes)
            };
            if !ctx.has_output_room(req_need) {
                return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            }
            if ctx.state_mut().unzoom_window(window).unwrap_or(false) {
                flush_notes(ctx);
                unzoomed_sizes = Some(old_sizes);
            }
        }
    }
    let unzoomed = unzoomed_sizes.is_some();
    continue_exec_split_window(ctx, unzoomed_sizes.as_deref(), unzoomed)
}

fn emit_optional_resizes(
    ctx: &mut CommandContext<'_>,
    unzoomed_sizes: Option<&[(PaneId, u32, u32)]>,
) {
    if let Some(sizes) = unzoomed_sizes {
        emit_collected_resizes(ctx, sizes);
    }
}

fn finish_split_start_pane(
    ctx: &mut CommandContext<'_>,
    commit: &SplitCommit,
    outcome: &CompletionOutcome<'_>,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::Started { pid } => commit_split_with_resizes(ctx, commit, pid, None),
        CompletionOutcome::Failed { reason } => {
            settle_failed_split_start(ctx, commit);
            CommandResult::Error(prefixed(b"create pane failed: ", reason))
        }
        CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            CommandResult::Error(b"unexpected completion for pane start".to_vec())
        }
    }
}

fn settle_failed_split_start(ctx: &mut CommandContext<'_>, commit: &SplitCommit) {
    let window = commit.window;
    let Some(pane_count) = ctx.state().window(window).map(|w| w.pane_count) else {
        return;
    };
    let zoomed = ctx.state().window_zoomed_pane(window).is_some();
    let (keeps_zoom, over_zoom, splits_float) = match commit.plan {
        SplitPlan::Floating {
            spec, over_zoom, ..
        } => (spec.zoom == ZoomPolicy::Preserve, over_zoom, false),
        SplitPlan::Split { options, .. } => (
            options.zoom == ZoomPolicy::Preserve,
            false,
            ctx.state()
                .split_moves_floating_target(window, commit.target_pane, options),
        ),
    };
    let mut untouched = splits_float;
    if commit.unzoomed_before_start && keeps_zoom && !zoomed {
        let room = clients::window_layout_change_room(ctx.stores(), window);
        if ctx.has_output_room(room) {
            re_zoom_after_push(ctx, window, None);
        } else {
            untouched = true;
        }
    } else {
        untouched |= zoomed || (keeps_zoom && !over_zoom && pane_count >= 2);
    }
    if untouched {
        ctx.record_difference(DIFF_SPLIT_FAILED_SPAWN_UNTOUCHED);
    }
}

fn continue_exec_split_window(
    ctx: &mut CommandContext<'_>,
    unzoomed_sizes: Option<&[(PaneId, u32, u32)]>,
    unzoomed_before_start: bool,
) -> CommandResult {
    let (mut commit, preview_rect, extra_env) = match prepare_split(ctx) {
        Ok(prepared) => prepared,
        Err(CommandResult::NeedFacts {
            queries,
            resume: None,
            trace,
        }) if unzoomed_sizes.is_some() => {
            emit_optional_resizes(ctx, unzoomed_sizes);
            return CommandResult::NeedFacts {
                queries,
                resume: Some(Box::new(move |ctx| {
                    continue_exec_split_window(ctx, None, unzoomed_before_start)
                })),
                trace,
            };
        }
        Err(result) => {
            emit_optional_resizes(ctx, unzoomed_sizes);
            return result;
        }
    };
    commit.unzoomed_before_start = unzoomed_before_start;
    if commit.empty {
        return commit_split_with_resizes(ctx, &commit, 0, unzoomed_sizes);
    }
    emit_optional_resizes(ctx, unzoomed_sizes);
    let raw_shell = window_commands::raw_default_shell(ctx, Some(commit.session)).to_vec();
    with_checked_shell(ctx, &raw_shell, move |ctx, shell_result| {
        let shell = match shell_result {
            Ok(shell) => shell,
            Err(result) => return result,
        };
        start_split_pane_wait(
            ctx,
            commit,
            (preview_rect.width, preview_rect.height),
            &extra_env,
            shell,
        )
    })
}

fn start_split_pane_wait(
    ctx: &mut CommandContext<'_>,
    mut commit: SplitCommit,
    preview_size: (u32, u32),
    extra_env: &[Vec<u8>],
    shell: Vec<u8>,
) -> CommandResult {
    if let Err(result) = check_split_target_alive(ctx, &commit) {
        return result;
    }
    let environment = match window_commands::build_pane_environment(
        ctx,
        Some(commit.session),
        Some(commit.session),
        None,
        extra_env,
        commit.new_pane,
        &shell,
    ) {
        Ok(env) => env,
        Err(result) => return result,
    };
    let mode = window_commands::pane_start_mode(&commit.arguments);
    commit.shell.clone_from(&shell);
    let directory = (!commit.start_path.is_empty()).then(|| commit.start_path.clone());
    if !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    CommandResult::Wait {
        request: RequestKind::StartPane {
            pane: commit.new_pane,
            arguments: commit.arguments.clone(),
            shell,
            mode,
            directory,
            environment,
            width: preview_size.0,
            height: preview_size.1,
        },
        on_complete: Box::new(move |ctx, outcome| finish_split_start_pane(ctx, &commit, outcome)),
    }
}

fn prepare_split(
    ctx: &mut CommandContext<'_>,
) -> Result<(SplitCommit, SignedRect, Vec<Vec<u8>>), CommandResult> {
    let is_new_pane = ctx.command().kind == CommandKind::NewPane;
    let (session, link_index, window, target_pane) = target_pane_coords(ctx);
    let is_floating = if is_new_pane {
        !ctx.has_flag(b'L')
    } else {
        ctx.state()
            .pane_is_floating_with_hidden(window, target_pane)
    };
    if ctx.has_flag(b'O') {
        check_modal_split_target(ctx, window, is_floating)?;
    }
    if is_new_pane
        && is_floating
        && ctx.has_flag(b'M')
        && (ctx.mouse_event().is_none() || ctx.target_client().is_none())
    {
        return Err(CommandResult::Done);
    }
    let (empty, input, border_lines) = validate_split_flags(ctx)?;
    let wait_exit = ctx.has_flag(b'W');
    let border = effective_window_border(ctx, window, border_lines);
    let (plan, preview_rect) = if is_new_pane && is_floating {
        prepare_new_floating_plan(ctx, session, link_index, window, target_pane, border)?
    } else {
        prepare_split_with_plan(
            ctx,
            is_new_pane,
            session,
            link_index,
            window,
            target_pane,
            border,
        )?
    };
    let options = collect_split_options(ctx, session, link_index, target_pane, border_lines)?;
    let directory = resolve_spawn_directory(ctx, session, None)?;
    let raw_args = ctx.positional_texts();
    let arguments = resolve_spawn_arguments(ctx, session, raw_args, &[]);
    let extra_env = collect_and_validate_env_flags(ctx)?;
    let new_pane = allocate_split_pane_id(ctx, window, &plan, empty, input)?;
    let (shell, _) = window_commands::resolve_pane_start_mode(ctx, Some(session), &arguments);
    Ok((
        SplitCommit {
            session,
            link_index,
            window,
            target_pane,
            new_pane,
            plan,
            empty,
            input,
            wait_exit,
            arguments,
            start_path: directory.unwrap_or_default(),
            shell,
            options,
            unzoomed_before_start: false,
        },
        preview_rect,
        extra_env,
    ))
}

fn split_room_shape(
    ctx: &CommandContext<'_>,
    window: WindowId,
    plan: &SplitPlan,
) -> SplitRoomShape {
    let prev_zoomed = ctx.state().window_zoomed_pane(window).is_some();
    let active_oz = active_pane_is_over_zoom(ctx.state(), window);
    match *plan {
        SplitPlan::Floating {
            spec, over_zoom, ..
        } => SplitRoomShape {
            focus: spec.focus,
            body_zooms: spec.zoom == ZoomPolicy::Preserve,
            unzoom_before: prev_zoomed,
            pop_zoom_after: prev_zoomed && (active_oz || over_zoom),
        },
        SplitPlan::Split { options, .. } => SplitRoomShape {
            focus: options.focus,
            body_zooms: options.zoom == ZoomPolicy::Preserve,
            unzoom_before: prev_zoomed,
            pop_zoom_after: prev_zoomed && (options.zoom == ZoomPolicy::Preserve || active_oz),
        },
    }
}

fn allocate_split_pane_id(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    plan: &SplitPlan,
    empty: bool,
    input: bool,
) -> Result<PaneId, CommandResult> {
    let pane_count = ctx.state().window(window).map_or(0, |w| w.pane_count);
    let needed_reqs = if empty {
        let shape = split_room_shape(ctx, window, plan);
        pane_count
            .saturating_add(split_commit_notes_room(ctx, window, shape))
            .saturating_add(u32::from(input && ctx.is_unattached_non_control_client()))
    } else {
        pane_count.saturating_add(1)
    };
    if !ctx.has_output_room(needed_reqs) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    ctx.state_mut()
        .allocate_pane_id()
        .map_err(|_| CommandResult::Error(b"pane ids exhausted".to_vec()))
}

fn check_modal_split_target(
    ctx: &CommandContext<'_>,
    window: WindowId,
    is_floating: bool,
) -> Result<(), CommandResult> {
    if !is_floating {
        return Err(CommandResult::Error(
            b"modal pane must be floating".to_vec(),
        ));
    }
    if ctx.state().window_modal_pane(window).is_some() {
        return Err(CommandResult::Error(
            b"window already has a modal pane".to_vec(),
        ));
    }
    Ok(())
}

fn prepare_new_floating_plan(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    target_pane: PaneId,
    border: FloatingBorder,
) -> Result<(SplitPlan, SignedRect), CommandResult> {
    let geom = parse_floating_geometry_args(
        ctx,
        session,
        link_index,
        window,
        target_pane,
        border,
        true,
        b"",
    )?;
    let modal = if ctx.has_flag(b'O') {
        ModalPolicy::Modal
    } else {
        ModalPolicy::Regular
    };
    let over_zoom_flag = ctx.has_flag(b'O') || ctx.has_flag(b'A');
    let spec = FloatingPaneSpec {
        width: geom.width,
        height: geom.height,
        x: geom.x,
        y: geom.y,
        border,
        modal,
        over_zoom: if over_zoom_flag {
            OverZoomPolicy::FloatOverZoom
        } else {
            OverZoomPolicy::HiddenWhenZoomed
        },
        focus: focus_from_detach(ctx.has_flag(b'd')),
        zoom: zoom_from_flag(ctx.has_flag(b'Z')),
    };
    let rect = ctx
        .state()
        .preview_new_floating_pane(window, target_pane, spec)
        .map_err(|err| map_split_state_error(&err, b""))?;
    if !ctx.stores().fits_grid(rect.width, rect.height) {
        return Err(CommandResult::Error(b"terminal grid too large".to_vec()));
    }
    Ok((
        SplitPlan::Floating {
            spec,
            over_zoom: over_zoom_flag,
            borderless: border == FloatingBorder::None,
        },
        rect,
    ))
}

fn prepare_split_with_plan(
    ctx: &mut CommandContext<'_>,
    is_new_pane: bool,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    target_pane: PaneId,
    border: FloatingBorder,
) -> Result<(SplitPlan, SignedRect), CommandResult> {
    let target_floating = ctx
        .state()
        .pane_is_floating_with_hidden(window, target_pane);
    if is_new_pane && ctx.state().pane_is_saved_floating(window, target_pane) {
        if !ctx.state().pane_is_floating(window, target_pane) {
            ctx.record_difference(DIFF_TILED_NEW_PANE_ON_ZOOMED_FLOAT);
        }
        return Err(CommandResult::Error(
            b"can't split a floating pane".to_vec(),
        ));
    }
    let (axis, side, full) = split_geometry_flags(ctx);
    let requested_size = if target_floating {
        None
    } else {
        parse_tiled_split_size(
            ctx,
            session,
            link_index,
            window,
            target_pane,
            axis,
            full,
            b"invalid tiled geometry ",
        )?
    };
    let options = LayoutSplitOptions {
        axis,
        side,
        scope: if full {
            SplitScope::Full
        } else {
            SplitScope::Target
        },
        size: requested_size,
        focus: focus_from_detach(ctx.has_flag(b'd')),
        zoom: zoom_from_flag(ctx.has_flag(b'Z')),
        border,
    };
    let (rect, _fix) = ctx
        .state()
        .preview_split_with(window, target_pane, options)
        .map_err(|err| {
            if let Some(fix) = err.fix {
                ctx.record_difference(fix.id());
            }
            if !target_floating
                && matches!(err.error, StateError::Layout(LayoutError::NoSpace))
                && !active_pane_is_over_zoom(ctx.state(), window)
                && ctx.has_output_room(clients::window_layout_change_room(ctx.stores(), window))
            {
                drop(ctx.state_mut().unzoom_window(window));
            }
            map_split_state_error(&err.error, b"")
        })?;
    Ok((
        SplitPlan::Split {
            options,
            borderless: border == FloatingBorder::None,
        },
        rect,
    ))
}

fn split_geometry_flags(ctx: &CommandContext<'_>) -> (SplitAxis, SplitSide, bool) {
    let axis = if ctx.has_flag(b'h') {
        SplitAxis::LeftRight
    } else {
        SplitAxis::TopBottom
    };
    let side = if ctx.has_flag(b'b') {
        SplitSide::Before
    } else {
        SplitSide::After
    };
    (axis, side, ctx.has_flag(b'f'))
}

fn focus_from_detach(detached: bool) -> FocusPolicy {
    if detached {
        FocusPolicy::Detach
    } else {
        FocusPolicy::Attach
    }
}

fn zoom_from_flag(preserve: bool) -> ZoomPolicy {
    if preserve {
        ZoomPolicy::Preserve
    } else {
        ZoomPolicy::Unzoom
    }
}

fn validate_split_flags(
    ctx: &CommandContext<'_>,
) -> Result<(bool, bool, Option<u32>), CommandResult> {
    let input = ctx.has_flag(b'I');
    let empty = input || ctx.has_flag(b'E') || is_empty_pane_command(ctx.positionals());
    if empty && !ctx.positionals().is_empty() && !is_empty_pane_command(ctx.positionals()) {
        return Err(CommandResult::Error(
            b"command cannot be given for empty pane".to_vec(),
        ));
    }
    let border_lines = parse_border_lines_flag(ctx)?;
    Ok((empty, input, border_lines))
}

fn effective_window_border(
    ctx: &CommandContext<'_>,
    window: WindowId,
    explicit: Option<u32>,
) -> FloatingBorder {
    let lines = explicit.unwrap_or_else(|| {
        ctx.options()
            .get(
                Node::Window(OptWindowId(window.raw())),
                b"pane-border-lines",
            )
            .and_then(|(_, entry)| match entry.value {
                multiplexer_options::OptionValue::Scalar(ScalarValue::Choice(c)) => Some(c),
                _ => None,
            })
            .unwrap_or(0)
    });
    if lines == 6 {
        FloatingBorder::None
    } else {
        FloatingBorder::Bordered
    }
}

struct FloatingGeomArgs {
    width: Option<SizeSpec>,
    height: Option<SizeSpec>,
    x: Option<PositionSpec>,
    y: Option<PositionSpec>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "parses tmux floating -x/-y/-X/-Y arguments against window bounds"
)]
fn parse_floating_geometry_args(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    pane: PaneId,
    border: FloatingBorder,
    check_default_size: bool,
    err_prefix: &[u8],
) -> Result<FloatingGeomArgs, CommandResult> {
    let (win_width, win_height) = {
        let win = ctx.state().window(window).expect("window exists");
        (win.width, win.height)
    };
    let pad = i64::from(border != FloatingBorder::None);
    let pos_prefix = prefixed(err_prefix, b"position ");
    let (width, height, sx, sy) = parse_floating_size_flags(
        ctx,
        session,
        link_index,
        pane,
        win_width,
        win_height,
        pad,
        &pos_prefix,
    )?;
    let (mut x, mut y) = parse_floating_pos_flags(
        ctx,
        session,
        link_index,
        pane,
        win_width,
        win_height,
        sx,
        sy,
        width.is_some() || check_default_size,
        height.is_some() || check_default_size,
        &pos_prefix,
    )?;
    let saved_pane = (!check_default_size).then_some(pane);
    apply_float_cascade(
        ctx,
        window,
        saved_pane,
        (sx, sy),
        (win_width, win_height),
        pad,
        &mut x,
        &mut y,
    );
    if (width.is_some() || check_default_size)
        && (sx < i64::from(PANE_SIZE_MIN) || sx > i64::from(WINDOW_SIZE_MAX))
    {
        return Err(CommandResult::Error(prefixed(err_prefix, b"invalid width")));
    }
    if (height.is_some() || check_default_size)
        && (sy < i64::from(PANE_SIZE_MIN) || sy > i64::from(WINDOW_SIZE_MAX))
    {
        return Err(CommandResult::Error(prefixed(
            err_prefix,
            b"invalid height",
        )));
    }
    Ok(FloatingGeomArgs {
        width,
        height,
        x,
        y,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "advances window float cascade and fills omitted floating coordinates"
)]
fn apply_float_cascade(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    saved_pane: Option<PaneId>,
    pane_size: (i64, i64),
    win_size: (u32, u32),
    pad: i64,
    x: &mut Option<PositionSpec>,
    y: &mut Option<PositionSpec>,
) {
    let (sx, sy) = pane_size;
    let (win_width, win_height) = win_size;
    let pad_i32 = i32::try_from(pad).expect("border pad fits i32");
    let Some((cx, cy)) = ctx.state_mut().window_advance_float_cascade(
        window,
        saved_pane,
        i32::try_from(sx).unwrap_or(0),
        i32::try_from(sy).unwrap_or(0),
        pad_i32,
        x.is_some(),
        y.is_some(),
    ) else {
        return;
    };
    if x.is_none()
        && let Some(ox) = cx
        && i64::from(ox) - pad >= -sx
        && i64::from(ox) - pad <= i64::from(win_width)
    {
        *x = Some(PositionSpec::Cells(ox - pad_i32));
    }
    if y.is_none()
        && let Some(oy) = cy
        && i64::from(oy) - pad >= -sy
        && i64::from(oy) - pad <= i64::from(win_height)
    {
        *y = Some(PositionSpec::Cells(oy - pad_i32));
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "parses floating -x/-y flags against window bounds and border padding"
)]
fn parse_floating_size_flags(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    pane: PaneId,
    win_width: u32,
    win_height: u32,
    pad: i64,
    pos_prefix: &[u8],
) -> Result<(Option<SizeSpec>, Option<SizeSpec>, i64, i64), CommandResult> {
    let mut sx = i64::from(win_width / 2);
    let mut sy = i64::from(win_height / 4);
    let target =
        FormatTarget::from_defaults(ctx.state(), Some(session), Some(link_index), Some(pane))
            .with_client(ctx.target_client());
    let width = if let Some(raw) = ctx.flag_value(b'x').map(<[u8]>::to_vec) {
        let val = parse_percentage_and_expand(
            ctx,
            &raw,
            0,
            i64::from(WINDOW_SIZE_MAX),
            win_width,
            target,
            pos_prefix,
        )?;
        sx = val - 2 * pad;
        Some(SizeSpec::Cells(u32::try_from(val).expect("width fits u32")))
    } else {
        None
    };
    let height = if let Some(raw) = ctx.flag_value(b'y').map(<[u8]>::to_vec) {
        let val = parse_percentage_and_expand(
            ctx,
            &raw,
            0,
            i64::from(WINDOW_SIZE_MAX),
            win_height,
            target,
            pos_prefix,
        )?;
        sy = val - 2 * pad;
        Some(SizeSpec::Cells(
            u32::try_from(val).expect("height fits u32"),
        ))
    } else {
        None
    };
    Ok((width, height, sx, sy))
}

#[expect(
    clippy::too_many_arguments,
    reason = "parses floating -X/-Y position flags against resolved dimensions"
)]
fn parse_floating_pos_flags(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    pane: PaneId,
    win_width: u32,
    win_height: u32,
    sx: i64,
    sy: i64,
    bound_x: bool,
    bound_y: bool,
    pos_prefix: &[u8],
) -> Result<(Option<PositionSpec>, Option<PositionSpec>), CommandResult> {
    let target =
        FormatTarget::from_defaults(ctx.state(), Some(session), Some(link_index), Some(pane))
            .with_client(ctx.target_client());
    let x = if let Some(raw) = ctx.flag_value(b'X').map(<[u8]>::to_vec) {
        let min_x = if bound_x {
            -sx
        } else {
            -i64::from(WINDOW_SIZE_MAX)
        };
        let val = parse_percentage_and_expand(
            ctx,
            &raw,
            min_x,
            i64::from(win_width),
            win_width,
            target,
            pos_prefix,
        )?;
        Some(PositionSpec::Cells(i32::try_from(val).expect("x fits i32")))
    } else {
        None
    };
    let y = if let Some(raw) = ctx.flag_value(b'Y').map(<[u8]>::to_vec) {
        let min_y = if bound_y {
            -sy
        } else {
            -i64::from(WINDOW_SIZE_MAX)
        };
        let val = parse_percentage_and_expand(
            ctx,
            &raw,
            min_y,
            i64::from(win_height),
            win_height,
            target,
            pos_prefix,
        )?;
        Some(PositionSpec::Cells(i32::try_from(val).expect("y fits i32")))
    } else {
        None
    };
    Ok((x, y))
}

fn target_pane_coords(ctx: &CommandContext<'_>) -> (SessionId, u32, WindowId, PaneId) {
    (
        ctx.target()
            .session
            .expect("resolved pane target has session"),
        ctx.target()
            .link
            .expect("resolved pane target has link")
            .index,
        ctx.target()
            .window
            .expect("resolved pane target has window"),
        ctx.target().pane.expect("resolved pane target has pane"),
    )
}

fn flush_notes(ctx: &mut CommandContext<'_>) {
    let (stores, output, next_req) = ctx.client_parts();
    clients::flush_control_notifications(stores, output, next_req);
}

fn active_pane_is_over_zoom(state: &multiplexer_state::State, window: WindowId) -> bool {
    let Some(zoomed) = state.window_zoomed_pane(window) else {
        return false;
    };
    let Some(active) = state.window(window).map(|w| w.active_pane) else {
        return false;
    };
    active != zoomed && pane_is_floating_over_zoom(state, window, active)
}

fn pane_is_floating_over_zoom(
    state: &multiplexer_state::State,
    window: WindowId,
    pane: PaneId,
) -> bool {
    state.pane_is_floating(window, pane)
        && state
            .pane_detail(pane)
            .is_some_and(|p| p.flags.contains(PaneFlags::OVER_ZOOM))
}

fn re_zoom_after_push(ctx: &mut CommandContext<'_>, window: WindowId, prev_zoomed: Option<PaneId>) {
    let active = ctx.state().window(window).map(|w| w.active_pane);
    let target = match active {
        Some(ap) if !pane_is_floating_over_zoom(ctx.state(), window, ap) => Some(ap),
        _ => prev_zoomed
            .filter(|&z| ctx.state().pane(z).is_some())
            .or(active),
    };
    if let Some(zp) = target {
        drop(ctx.state_mut().zoom_pane(window, zp));
    }
}

fn check_split_target_alive(
    ctx: &CommandContext<'_>,
    commit: &SplitCommit,
) -> Result<(), CommandResult> {
    if ctx.state().window(commit.window).is_none() {
        return Err(map_split_state_error(
            &StateError::WindowNotFound { id: commit.window },
            b"",
        ));
    }
    let target_present = ctx
        .state()
        .pane(commit.target_pane)
        .is_some_and(|p| p.window == commit.window);
    if !target_present {
        return Err(map_split_state_error(
            &StateError::PaneNotFound {
                id: commit.target_pane,
            },
            b"",
        ));
    }
    Ok(())
}

fn commit_split_with_resizes(
    ctx: &mut CommandContext<'_>,
    commit: &SplitCommit,
    pid: u32,
    unzoomed_sizes: Option<&[(PaneId, u32, u32)]>,
) -> CommandResult {
    if let Err(result) = check_split_target_alive(ctx, commit) {
        emit_optional_resizes(ctx, unzoomed_sizes);
        return result;
    }
    let pane_count = if let Some(sizes) = unzoomed_sizes {
        u32::try_from(sizes.len()).expect("pane count fits u32")
    } else {
        ctx.snapshot_window_pane_sizes(commit.window)
    };
    let prev_zoomed = ctx.state().window_zoomed_pane(commit.window);
    let shape = split_room_shape(ctx, commit.window, &commit.plan);
    let pop_zoom_after = shape.pop_zoom_after;
    let needed = pane_count
        .saturating_add(split_commit_notes_room(ctx, commit.window, shape))
        .saturating_add(u32::from(
            commit.input && ctx.is_unattached_non_control_client(),
        ));
    if !ctx.has_output_room(needed) {
        emit_optional_resizes(ctx, unzoomed_sizes);
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if prev_zoomed.is_some()
        && ctx
            .state_mut()
            .unzoom_window(commit.window)
            .unwrap_or(false)
    {
        flush_notes(ctx);
    }
    if let Err(result) = commit_split_body(ctx, commit, pid, prev_zoomed) {
        emit_optional_resizes(ctx, unzoomed_sizes);
        return result;
    }
    if pop_zoom_after {
        flush_notes(ctx);
        re_zoom_after_push(ctx, commit.window, prev_zoomed);
    }
    ctx.sync_stores();
    if let Err(result) = apply_split_pane_metadata(ctx, commit) {
        emit_optional_resizes(ctx, unzoomed_sizes);
        return result;
    }
    let unfitted = ZoomPolicy::Preserve
        == match &commit.plan {
            SplitPlan::Floating { spec, .. } => spec.zoom,
            SplitPlan::Split { options, .. } => options.zoom,
        };
    if unfitted
        && crate::view::pane_shows_fit_of_kept_rect(ctx.stores(), commit.window, commit.new_pane)
    {
        ctx.record_difference(DIFF_SPLIT_ZOOM_SKIPS_NEW_PANE_FIT);
    }
    if let Some(sizes) = unzoomed_sizes {
        emit_collected_resizes(ctx, sizes);
    } else {
        ctx.emit_resized_panes();
    }
    finish_split_print_and_tail(
        ctx,
        commit.session,
        commit.link_index,
        commit.new_pane,
        commit.options.print_format.clone(),
        commit.input,
        commit.wait_exit,
    )
}

fn finish_split_print_and_tail(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    new_pane: PaneId,
    print_format: Option<Vec<u8>>,
    input: bool,
    wait_exit: bool,
) -> CommandResult {
    if let Some(template) = print_format {
        let target = FormatTarget::from_defaults(
            ctx.state(),
            Some(session),
            Some(link_index),
            Some(new_pane),
        )
        .with_client(ctx.target_client());
        match ctx.expand_format(&template, target) {
            Ok(line) => ctx.print_line(line),
            Err(err) => {
                return expand_error_result_with_resume(
                    err,
                    Box::new(move |ctx| {
                        finish_split_print_and_tail(
                            ctx,
                            session,
                            link_index,
                            new_pane,
                            Some(template),
                            input,
                            wait_exit,
                        )
                    }),
                );
            }
        }
    }
    if input && let Some(wait_input) = start_pane_stdin_input(ctx, new_pane) {
        return wait_input;
    }
    if wait_exit {
        let status_mode = if is_unattached_client_caller(ctx) {
            PaneExitStatusMode::Report
        } else {
            PaneExitStatusMode::Ignore
        };
        return CommandResult::Park(WaitRequest::PaneExit {
            pane: new_pane,
            status_mode,
        });
    }
    CommandResult::Done
}

fn is_unattached_client_caller(ctx: &CommandContext<'_>) -> bool {
    ctx.is_unattached_client()
}

pub(crate) fn start_pane_stdin_input(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
) -> Option<CommandResult> {
    if !ctx.has_client() {
        ctx.record_difference(DIFF_PANE_INPUT_NO_CLIENT);
        return None;
    }
    if !ctx.is_unattached_non_control_client() {
        return None;
    }
    if ctx.stdin_reader_claimed() {
        return None;
    }
    if !ctx.has_output_room(1) {
        return Some(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    if !ctx.claim_stdin_reader() {
        return None;
    }
    Some(CommandResult::Wait {
        request: RequestKind::FeedPaneInput {
            pane,
            client: ctx.client(),
        },
        on_complete: Box::new(move |ctx, outcome| finish_pane_stdin_input(ctx, pane, outcome)),
    })
}

fn end_client_for_missing_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    if let Some(client) = ctx.client() {
        let exit_room =
            crate::clients::client_exit_room(ctx.stores(), &[client], ctx.guard_client());
        if !ctx.has_output_room(exit_room.ordinary)
            || !ctx.has_client_end_room(exit_room.client_end)
        {
            return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
        }
        ctx.set_exit_status(1);
        let _ = crate::clients::mark_client_exiting(
            ctx.stores_mut(),
            client,
            ClientExitReason::Exited,
            None,
        );
    } else {
        ctx.set_exit_status(1);
    }
    CommandResult::Done
}

fn finish_pane_stdin_input(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    outcome: &CompletionOutcome<'_>,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::PaneInputFinished | CompletionOutcome::Failed { .. } => {
            if ctx.state().pane(pane).is_none() {
                return end_client_for_missing_pane(ctx);
            }
            CommandResult::Done
        }
        CompletionOutcome::Started { .. }
        | CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            CommandResult::Error(b"unexpected completion for pane input".to_vec())
        }
    }
}

fn commit_split_body(
    ctx: &mut CommandContext<'_>,
    commit: &SplitCommit,
    pid: u32,
    previously_zoomed: Option<PaneId>,
) -> Result<(), CommandResult> {
    match commit.plan {
        SplitPlan::Floating {
            spec,
            over_zoom,
            borderless,
        } => {
            let before = if ctx.has_flag(b'b') {
                if ctx.has_flag(b'f') {
                    ctx.state().window_first_pane(commit.window)
                } else {
                    Some(commit.target_pane)
                }
            } else {
                None
            };
            ctx.state_mut()
                .commit_new_floating_pane_at(
                    NewFloatingPaneSpec {
                        window: commit.window,
                        target_pane: commit.target_pane,
                        new_pane: commit.new_pane,
                        pid,
                        spec,
                        over_zoom,
                        borderless,
                    },
                    before,
                    previously_zoomed,
                )
                .map_err(|err| map_split_state_error(&err, b""))?;
            crate::modes::start_new_pane_mouse_resize(ctx, commit.window, commit.new_pane);
            Ok(())
        }
        SplitPlan::Split {
            options,
            borderless,
        } => match ctx.state_mut().commit_split_with_prior_zoom(
            SplitPaneWithSpec {
                window: commit.window,
                target_pane: commit.target_pane,
                options,
                new_pane: commit.new_pane,
                pid,
                borderless,
            },
            previously_zoomed,
        ) {
            Ok(fix) => {
                if let Some(quirk) = fix {
                    ctx.record_difference(quirk.id());
                }
                Ok(())
            }
            Err(err) => {
                if let Some(quirk) = err.fix {
                    ctx.record_difference(quirk.id());
                }
                Err(map_split_state_error(&err.error, b""))
            }
        },
    }
}

fn apply_split_pane_metadata(
    ctx: &mut CommandContext<'_>,
    commit: &SplitCommit,
) -> Result<(), CommandResult> {
    let opt_pane = Node::Pane(OptPaneId(commit.new_pane.raw()));
    if let Some(ref style) = commit.options.window_style {
        set_pane_str_opt(ctx, opt_pane, b"window-style", style)?;
        set_pane_str_opt(ctx, opt_pane, b"window-active-style", style)?;
    }
    if let Some(ref style) = commit.options.active_border_style {
        set_pane_str_opt(ctx, opt_pane, b"pane-active-border-style", style)?;
    }
    if let Some(ref style) = commit.options.border_style {
        set_pane_str_opt(ctx, opt_pane, b"pane-border-style", style)?;
    }
    if let Some(lines) = commit.options.border_lines {
        set_pane_choice_opt(ctx, opt_pane, b"pane-border-lines", lines)?;
        let border = if lines == 6 {
            FloatingBorder::None
        } else {
            FloatingBorder::Bordered
        };
        drop(
            ctx.state_mut()
                .set_pane_layout_border(commit.window, commit.new_pane, border),
        );
    }
    if commit.options.remain_key {
        set_pane_choice_opt(ctx, opt_pane, b"remain-on-exit", 3)?;
        if let Some(ref fmt) = commit.options.remain_format {
            set_pane_str_opt(ctx, opt_pane, b"remain-on-exit-format", fmt)?;
        }
    }
    let is_modal = ctx.has_flag(b'O');
    let close_on_click = ctx.has_flag(b'C') && is_modal;
    let close_on_cancel = ctx.has_flag(b'D') && is_modal;
    let capture_all_keys = ctx.has_flag(b'K') && is_modal;
    if let Some(meta) = ctx.pane_meta_mut(commit.new_pane) {
        meta.empty = commit.empty;
        if commit.empty {
            meta.cursor.visible = false;
        }
        meta.close_on_click = close_on_click;
        meta.close_on_cancel = close_on_cancel;
        meta.capture_all_keys = capture_all_keys;
        meta.start_command.clone_from(&commit.arguments);
        meta.shell.clone_from(&commit.shell);
        if !commit.start_path.is_empty() {
            PaneMeta::set_bounded(&mut meta.start_path, &commit.start_path)
                .map_err(CommandResult::Error)?;
        }
        if let Some(ref title) = commit.options.title {
            PaneMeta::set_bounded(&mut meta.title, title).map_err(CommandResult::Error)?;
        }
    }
    Ok(())
}

fn collect_split_options(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    target_pane: PaneId,
    border_lines: Option<u32>,
) -> Result<SplitOptions, CommandResult> {
    let title = if let Some(raw_title) = ctx.flag_value(b'T').map(<[u8]>::to_vec) {
        let target = FormatTarget::from_defaults(
            ctx.state(),
            Some(session),
            Some(link_index),
            Some(target_pane),
        )
        .with_client(ctx.target_client());
        let expanded = ctx
            .expand_format(&raw_title, target)
            .map_err(expand_error_result)?;
        Some(clean_name(&expanded))
    } else {
        None
    };
    let print_format = if ctx.has_flag(b'P') {
        let template = ctx
            .flag_value(b'F')
            .unwrap_or(SPLIT_WINDOW_TEMPLATE)
            .to_vec();
        ctx.validate_format(&template)
            .map_err(expand_error_result)?;
        Some(template)
    } else {
        None
    };
    Ok(SplitOptions {
        border_lines,
        window_style: ctx.flag_value(b's').map(<[u8]>::to_vec),
        active_border_style: ctx.flag_value(b'S').map(<[u8]>::to_vec),
        border_style: ctx.flag_value(b'R').map(<[u8]>::to_vec),
        remain_key: ctx.has_flag(b'k') || ctx.has_flag(b'm'),
        remain_format: ctx.flag_value(b'm').map(<[u8]>::to_vec),
        title,
        print_format,
    })
}

fn parse_border_lines_flag(ctx: &CommandContext<'_>) -> Result<Option<u32>, CommandResult> {
    let Some(raw) = ctx.flag_value(b'B') else {
        return Ok(None);
    };
    let row = search_builtin(b"pane-border-lines").expect("pane-border-lines in option table");
    let choices = row.spec().choices;
    for (idx, &choice) in choices.iter().enumerate() {
        if choice == raw {
            let val = u32::try_from(idx).expect("choice index fits in u32");
            return Ok(Some(val));
        }
    }
    Err(CommandResult::Error(prefixed(
        b"pane-border-lines unknown value: ",
        raw,
    )))
}

fn exec_kill_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    let filter = ctx.flag_value(b'f').map(<[u8]>::to_vec);
    if filter.is_some() && !ctx.has_flag(b'a') {
        return CommandResult::Error(b"-f only valid with -a".to_vec());
    }
    let session = ctx
        .target()
        .session
        .expect("resolved pane target has session");
    let link_index = ctx
        .target()
        .link
        .expect("resolved pane target has link")
        .index;
    let window = ctx
        .target()
        .window
        .expect("resolved pane target has window");
    let Some(target_pane) = ctx.target().pane else {
        return CommandResult::Error(b"no active pane to kill".to_vec());
    };
    if ctx.has_flag(b'a') {
        return exec_kill_pane_all(
            ctx,
            session,
            link_index,
            window,
            target_pane,
            filter.as_deref(),
        );
    }
    if ctx
        .state()
        .window(window)
        .is_some_and(|w| w.pane_count == 1)
    {
        return window_commands::kill_single_window_command(ctx, window);
    }
    let pane_count = ctx.snapshot_window_pane_sizes(window);
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    let prev_zoomed = ctx.state().window_zoomed_pane(window).is_some();
    let restore_zoom = prev_zoomed
        && ctx
            .state()
            .pane_detail(target_pane)
            .is_some_and(|p| p.flags.contains(PaneFlags::OVER_ZOOM));
    let layout_mult = 1u32
        .saturating_add(u32::from(prev_zoomed))
        .saturating_add(u32::from(restore_zoom));
    let needed = pane_count
        .saturating_add(layout_notes.saturating_mul(layout_mult))
        .saturating_add(clients::control_clients(ctx.stores()));
    if !ctx.has_output_room(needed) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let mut closed = Vec::new();
    match kill_one_pane_in_multi(ctx, window, target_pane, &mut closed) {
        Ok(()) => {
            ctx.emit_resized_panes_live();
            ctx.emit_closed_panes(&closed);
            CommandResult::Done
        }
        Err(error) => state_error_result(&error),
    }
}

fn kill_one_pane_in_multi(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    closed: &mut Vec<PaneId>,
) -> Result<(), StateError> {
    let over_zoom = ctx
        .state()
        .pane_detail(pane)
        .is_some_and(|p| p.flags.contains(PaneFlags::OVER_ZOOM));
    let prev_zoomed = ctx.state().window_zoomed_pane(window);
    let restore_zoom = prev_zoomed.is_some() && over_zoom;
    if prev_zoomed.is_some() && ctx.state_mut().unzoom_window(window).unwrap_or(false) {
        flush_notes(ctx);
    }
    ctx.state_mut().close_pane_layout(window, pane)?;
    flush_notes(ctx);
    ctx.state_mut().finish_kill_pane(window, pane, closed)?;
    if restore_zoom {
        flush_notes(ctx);
        re_zoom_after_push(ctx, window, prev_zoomed);
    }
    Ok(())
}

fn exec_kill_pane_all(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    keep_pane: PaneId,
    filter: Option<&[u8]>,
) -> CommandResult {
    if let Some(template) = filter
        && let Err(err) = ctx.validate_format(template)
    {
        return expand_error_result(err);
    }
    let old_sizes = collect_pane_sizes(ctx, window);
    let pane_count = u32::try_from(old_sizes.len()).expect("window pane count fits in u32");
    let killed = pane_count.saturating_sub(1);
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    let zoomed = u32::from(ctx.state().window_zoomed_pane(window).is_some());
    let needed = pane_count
        .saturating_add(layout_notes.saturating_mul(zoomed.saturating_add(killed)))
        .saturating_add(clients::control_clients(ctx.stores()).saturating_mul(killed));
    if !ctx.has_output_room(needed) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if ctx.state_mut().unzoom_window(window).unwrap_or(false) {
        flush_notes(ctx);
    }
    let panes = ctx.collect_window_panes_scratch(window);
    resume_kill_pane_all(
        ctx,
        session,
        link_index,
        window,
        keep_pane,
        panes,
        0,
        filter.map(<[u8]>::to_vec),
        &old_sizes,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "carries kill-pane -a -f loop state across on-demand fact queries"
)]
fn resume_kill_pane_all(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    keep_pane: PaneId,
    panes: Vec<PaneId>,
    start_idx: usize,
    filter: Option<Vec<u8>>,
    old_sizes: &[(PaneId, u32, u32)],
) -> CommandResult {
    let mut closed = Vec::new();
    for idx in start_idx..panes.len() {
        let pane_id = panes[idx];
        if pane_id == keep_pane || ctx.state().pane(pane_id).is_none() {
            continue;
        }
        if let Some(ref template) = filter {
            let target = FormatTarget::from_defaults(
                ctx.state(),
                Some(session),
                Some(link_index),
                Some(pane_id),
            );
            let expanded = match ctx.expand_format(template, target) {
                Ok(val) => val,
                Err(ExpandError::NeedFacts(queries)) => {
                    emit_kill_pane_all_effects(ctx, old_sizes, &closed);
                    return CommandResult::NeedFacts {
                        queries,
                        resume: Some(Box::new(move |ctx| {
                            let fresh_sizes = collect_pane_sizes(ctx, window);
                            resume_kill_pane_all(
                                ctx,
                                session,
                                link_index,
                                window,
                                keep_pane,
                                panes,
                                idx,
                                filter,
                                &fresh_sizes,
                            )
                        })),
                        trace: Vec::new(),
                    };
                }
                Err(err) => {
                    emit_kill_pane_all_effects(ctx, old_sizes, &closed);
                    return expand_error_result(err);
                }
            };
            if !format_is_true(&expanded) {
                continue;
            }
        }
        if let Err(error) = kill_one_pane_in_multi(ctx, window, pane_id, &mut closed) {
            emit_kill_pane_all_effects(ctx, old_sizes, &closed);
            return state_error_result(&error);
        }
        flush_notes(ctx);
    }
    emit_kill_pane_all_effects(ctx, old_sizes, &closed);
    CommandResult::Done
}

fn emit_kill_pane_all_effects(
    ctx: &mut CommandContext<'_>,
    old_sizes: &[(PaneId, u32, u32)],
    closed: &[PaneId],
) {
    emit_collected_resizes(ctx, old_sizes);
    ctx.emit_closed_panes(closed);
}

fn check_select_pane_room(
    ctx: &CommandContext<'_>,
    window: WindowId,
    orig_pane: PaneId,
    dir: Option<Direction>,
) -> Result<(), CommandResult> {
    let returns_early =
        ctx.has_flag(b'g') || ctx.has_flag(b'e') || ctx.has_flag(b'd') || ctx.has_flag(b'T');
    let needs_room = !returns_early
        && (dir.is_some()
            || ctx
                .state()
                .window(window)
                .is_some_and(|w| w.active_pane != orig_pane));
    if needs_room {
        let pane_count = ctx.state().window(window).map_or(0, |w| w.pane_count);
        let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
        let zoom_mult = if ctx.state().window_zoomed_pane(window).is_some() {
            2u32
        } else {
            0u32
        };
        let needed = pane_count
            .saturating_add(clients::control_clients(ctx.stores()))
            .saturating_add(layout_notes.saturating_mul(zoom_mult));
        if !ctx.has_output_room(needed) {
            return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
        }
    }
    Ok(())
}

fn exec_select_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.has_flag(b'l') {
        return exec_last_pane_body(ctx);
    }
    let (session, link_index, window, orig_pane) = target_pane_coords(ctx);
    let mut pane = orig_pane;
    if ctx.has_flag(b'm') || ctx.has_flag(b'M') {
        return toggle_marked_pane(ctx, session, link_index, window, pane);
    }
    let dir = directional_flag(ctx);
    if let Err(result) = check_select_pane_room(ctx, window, orig_pane, dir) {
        return result;
    }
    if let Some(result) = apply_select_pane_style(ctx, pane) {
        return result;
    }
    if let Some(dir) = dir {
        let Some(neighbor) = resolve_select_pane_direction(ctx, window, pane, dir) else {
            return CommandResult::Done;
        };
        pane = neighbor;
    }
    if ctx.has_flag(b'e') {
        if let Some(meta) = ctx.pane_meta_mut(pane) {
            meta.input_off = false;
        }
        ctx.stores_mut().mark_status_window(window);
        return CommandResult::Done;
    }
    if ctx.has_flag(b'd') {
        if let Some(meta) = ctx.pane_meta_mut(pane) {
            meta.input_off = true;
        }
        ctx.stores_mut().mark_status_window(window);
        return CommandResult::Done;
    }
    if let Some(raw_title) = ctx.flag_value(b'T').map(<[u8]>::to_vec) {
        return set_pane_title_from_template(ctx, session, link_index, orig_pane, pane, raw_title);
    }
    if ctx
        .state()
        .window(window)
        .is_some_and(|w| w.active_pane == pane)
    {
        return CommandResult::Done;
    }
    let _ = ctx.snapshot_window_pane_sizes(window);
    let blocked_by_modal = ctx
        .state()
        .window_modal_pane(window)
        .is_some_and(|m| m != pane);
    let visible = blocked_by_modal || ctx.state().is_pane_visible(window, pane);
    let prev_zoomed = ctx.state().window_zoomed_pane(window);
    let want_rezoom = !visible && prev_zoomed.is_some() && ctx.has_flag(b'Z');
    if !visible && prev_zoomed.is_some() && ctx.state_mut().unzoom_window(window).unwrap_or(false) {
        flush_notes(ctx);
    }
    match ctx
        .state_mut()
        .select_pane_with_zoom(window, pane, ZoomPolicy::Unzoom)
    {
        Ok(_) => {
            if want_rezoom {
                flush_notes(ctx);
                re_zoom_after_push(ctx, window, prev_zoomed);
            }
            ctx.emit_resized_panes();
            CommandResult::Done
        }
        Err(error) => state_error_result(&error),
    }
}

fn resolve_select_pane_direction(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    dir: Direction,
) -> Option<PaneId> {
    let prev_zoomed = ctx.state().window_zoomed_pane(window);
    if prev_zoomed.is_some() && ctx.state_mut().unzoom_window(window).unwrap_or(false) {
        flush_notes(ctx);
    }
    let neighbor = ctx.state().resolve_neighbor_unzoomed(window, pane, dir);
    if prev_zoomed.is_some() {
        re_zoom_after_push(ctx, window, prev_zoomed);
        flush_notes(ctx);
    }
    neighbor
}

fn toggle_marked_pane(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    pane: PaneId,
) -> CommandResult {
    if ctx.has_flag(b'm') && !ctx.state().is_pane_visible(window, pane) {
        return CommandResult::Done;
    }
    let same = ctx.state().marked_pane()
        == Some(MarkedPane {
            session,
            link_index,
            window,
            pane,
        });
    if ctx.has_flag(b'M') || same {
        ctx.state_mut().select_pane_clear_mark(window, pane);
    } else if let Err(error) = ctx
        .state_mut()
        .select_pane_set_mark(session, link_index, pane)
    {
        return state_error_result(&error);
    }
    if ctx.state().pane_is_floating(window, pane) {
        let selected = if ctx.state().is_pane_visible(window, pane) {
            ctx.state_mut()
                .select_pane_with_zoom(window, pane, ZoomPolicy::Unzoom)
        } else {
            ctx.state_mut().select_pane(window, pane)
        };
        drop(selected);
    }
    CommandResult::Done
}

fn apply_select_pane_style(ctx: &mut CommandContext<'_>, pane: PaneId) -> Option<CommandResult> {
    if let Some(style) = ctx.flag_value(b'P').map(<[u8]>::to_vec) {
        let opt_pane = Node::Pane(OptPaneId(pane.raw()));
        if let Err(result) = set_pane_str_opt(ctx, opt_pane, b"window-style", &style) {
            return Some(result);
        }
        if let Err(result) = set_pane_str_opt(ctx, opt_pane, b"window-active-style", &style) {
            return Some(result);
        }
    }
    if ctx.has_flag(b'g') {
        let mut out = Vec::new();
        if let Some((_, entry)) = ctx
            .options()
            .get(Node::Pane(OptPaneId(pane.raw())), b"window-style")
        {
            let _ = entry.format_into(None, false, &mut out);
        }
        ctx.print_line(out);
        return Some(CommandResult::Done);
    }
    None
}

fn set_pane_title_from_template(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    format_pane: PaneId,
    dest_pane: PaneId,
    raw_title: Vec<u8>,
) -> CommandResult {
    let target = FormatTarget::from_defaults(
        ctx.state(),
        Some(session),
        Some(link_index),
        Some(format_pane),
    )
    .with_client(ctx.target_client());
    let expanded = match ctx.expand_format(&raw_title, target) {
        Ok(val) => val,
        Err(err) => {
            return expand_error_result_with_resume(
                err,
                Box::new(move |ctx| {
                    set_pane_title_from_template(
                        ctx,
                        session,
                        link_index,
                        format_pane,
                        dest_pane,
                        raw_title,
                    )
                }),
            );
        }
    };
    let cleaned = clean_name(&expanded);
    if let Some(meta) = ctx.pane_meta_mut(dest_pane)
        && let Err(msg) = PaneMeta::set_bounded(&mut meta.title, &cleaned)
    {
        return CommandResult::Error(msg);
    }
    if let Some(window) = ctx.state().pane(dest_pane).map(|p| p.window) {
        ctx.stores_mut().mark_status_window(window);
    }
    CommandResult::Done
}

fn directional_flag(ctx: &CommandContext<'_>) -> Option<Direction> {
    if ctx.has_flag(b'L') {
        Some(Direction::Left)
    } else if ctx.has_flag(b'R') {
        Some(Direction::Right)
    } else if ctx.has_flag(b'U') {
        Some(Direction::Up)
    } else if ctx.has_flag(b'D') {
        Some(Direction::Down)
    } else {
        None
    }
}

fn exec_last_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    exec_last_pane_body(ctx)
}

fn exec_last_pane_body(ctx: &mut CommandContext<'_>) -> CommandResult {
    let window = ctx.target().window.expect("resolved target has window");
    let last_pane = match ctx.state().resolve_last_pane(window) {
        Ok(Some(id)) => id,
        Ok(None) => return CommandResult::Error(b"no last pane".to_vec()),
        Err(error) => return state_error_result(&error),
    };
    if ctx.has_flag(b'e') {
        if let Some(meta) = ctx.pane_meta_mut(last_pane) {
            meta.input_off = false;
        }
        ctx.stores_mut().mark_status_window(window);
        return CommandResult::Done;
    }
    if ctx.has_flag(b'd') {
        if let Some(meta) = ctx.pane_meta_mut(last_pane) {
            meta.input_off = true;
        }
        ctx.stores_mut().mark_status_window(window);
        return CommandResult::Done;
    }
    let pane_count = ctx.snapshot_window_pane_sizes(window);
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    let zoom_mult = if ctx.state().window_zoomed_pane(window).is_some() {
        1u32.saturating_add(u32::from(ctx.has_flag(b'Z')))
    } else {
        0u32
    };
    let needed = pane_count
        .saturating_add(clients::control_clients(ctx.stores()))
        .saturating_add(layout_notes.saturating_mul(zoom_mult));
    if !ctx.has_output_room(needed) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let blocked_by_modal = ctx
        .state()
        .window_modal_pane(window)
        .is_some_and(|m| m != last_pane);
    let visible = blocked_by_modal || ctx.state().is_pane_visible(window, last_pane);
    let prev_zoomed = ctx.state().window_zoomed_pane(window);
    let want_rezoom = !visible && prev_zoomed.is_some() && ctx.has_flag(b'Z');
    if !visible && prev_zoomed.is_some() && ctx.state_mut().unzoom_window(window).unwrap_or(false) {
        flush_notes(ctx);
    }
    match ctx
        .state_mut()
        .select_last_pane_with_zoom(window, ZoomPolicy::Unzoom)
    {
        Ok(()) => {
            if want_rezoom {
                flush_notes(ctx);
                re_zoom_after_push(ctx, window, prev_zoomed);
            }
            ctx.emit_resized_panes();
            CommandResult::Done
        }
        Err(error) => state_error_result(&error),
    }
}

fn exec_swap_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    let (dst_session, dst_link, dst_window, dst_pane) = target_pane_coords(ctx);
    let detach = detach_mode(ctx.has_flag(b'd'));
    let zoom = zoom_from_flag(ctx.has_flag(b'Z'));
    let src_window = ctx.source().window.expect("resolved source has window");
    let src_pane = ctx.source().pane.expect("resolved source has pane");
    if ctx.state().window_modal_pane(src_window) == Some(src_pane)
        || ctx.state().window_modal_pane(dst_window) == Some(dst_pane)
    {
        return CommandResult::Error(b"pane is modal".to_vec());
    }
    if ctx.has_flag(b'D') || ctx.has_flag(b'U') {
        return exec_swap_pane_direction(ctx, dst_window, dst_pane, detach, zoom);
    }
    let src_session = ctx.source().session.expect("resolved source has session");
    let src_link = ctx.source().link.expect("resolved source has link").index;
    let mut old_sizes = collect_pane_sizes(ctx, src_window);
    if dst_window != src_window {
        old_sizes.extend(collect_pane_sizes(ctx, dst_window));
    }
    let req_need = swap_pane_room(ctx, src_window, dst_window, zoom, &old_sizes);
    if !ctx.has_output_room(req_need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let dst_prev_zoomed = ctx.state().window_zoomed_pane(dst_window);
    if dst_prev_zoomed.is_some() && ctx.state_mut().unzoom_window(dst_window).unwrap_or(false) {
        flush_notes(ctx);
    }
    let src_prev_zoomed = if src_window == dst_window {
        None
    } else {
        let pz = ctx.state().window_zoomed_pane(src_window);
        if pz.is_some() && ctx.state_mut().unzoom_window(src_window).unwrap_or(false) {
            flush_notes(ctx);
        }
        pz
    };
    let result = ctx.state_mut().swap_pane_with_zoom(
        src_session,
        src_link,
        src_window,
        src_pane,
        dst_session,
        dst_link,
        dst_window,
        dst_pane,
        detach,
        ZoomPolicy::Unzoom,
    );
    finish_swap_pane_result(
        ctx,
        result,
        src_window,
        dst_window,
        src_prev_zoomed,
        dst_prev_zoomed,
        zoom,
        &old_sizes,
    )
}

fn swap_pane_room(
    ctx: &CommandContext<'_>,
    src_window: WindowId,
    dst_window: WindowId,
    zoom: ZoomPolicy,
    old_sizes: &[(PaneId, u32, u32)],
) -> u32 {
    let mut total = u32::try_from(old_sizes.len()).unwrap_or(u32::MAX);
    let dst_zoomed = ctx.state().window_zoomed_pane(dst_window).is_some();
    let dst_layout = clients::window_layout_change_room(ctx.stores(), dst_window);
    let dst_mult = 1u32
        .saturating_add(u32::from(dst_zoomed))
        .saturating_add(u32::from(dst_zoomed && zoom == ZoomPolicy::Preserve));
    total = total.saturating_add(dst_layout.saturating_mul(dst_mult));
    let unguarded = clients::control_clients(ctx.stores());
    total = total.saturating_add(unguarded);
    if src_window != dst_window {
        let src_zoomed = ctx.state().window_zoomed_pane(src_window).is_some();
        let src_layout = clients::window_layout_change_room(ctx.stores(), src_window);
        let src_mult = 1u32
            .saturating_add(u32::from(src_zoomed))
            .saturating_add(u32::from(src_zoomed && zoom == ZoomPolicy::Preserve));
        total = total
            .saturating_add(src_layout.saturating_mul(src_mult))
            .saturating_add(unguarded);
    }
    total
}

#[expect(
    clippy::too_many_arguments,
    reason = "handles post-swap zoom restoration and resize emission for both windows"
)]
fn finish_swap_pane_result(
    ctx: &mut CommandContext<'_>,
    result: Result<SwapPaneOutcome, StateError>,
    src_window: WindowId,
    dst_window: WindowId,
    src_prev_zoomed: Option<PaneId>,
    dst_prev_zoomed: Option<PaneId>,
    zoom: ZoomPolicy,
    old_sizes: &[(PaneId, u32, u32)],
) -> CommandResult {
    match result {
        Ok(outcome) => {
            if let SwapPaneOutcome::CrossWindow { moved_mark } = outcome {
                ctx.sync_stores();
                if moved_mark {
                    ctx.record_difference(QUIRK_SWAP_PANE_CROSS_WINDOW_MARK);
                }
            }
            if zoom == ZoomPolicy::Preserve {
                flush_notes(ctx);
                if src_window == dst_window {
                    if dst_prev_zoomed.is_some() {
                        re_zoom_after_push(ctx, dst_window, dst_prev_zoomed);
                    }
                } else {
                    if src_prev_zoomed.is_some() {
                        re_zoom_after_push(ctx, src_window, src_prev_zoomed);
                    }
                    if dst_prev_zoomed.is_some() {
                        re_zoom_after_push(ctx, dst_window, dst_prev_zoomed);
                    }
                }
            }
            emit_collected_resizes(ctx, old_sizes);
            CommandResult::Done
        }
        Err(error) => {
            emit_collected_resizes(ctx, old_sizes);
            state_error_result(&error)
        }
    }
}

fn exec_swap_pane_direction(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    detach: DetachMode,
    zoom: ZoomPolicy,
) -> CommandResult {
    let down = ctx.has_flag(b'D');
    if ctx.state().pane_is_floating_with_hidden(window, pane)
        || ctx.state().pane_is_saved_floating(window, pane)
    {
        let prev_zoomed = ctx.state().window_zoomed_pane(window);
        if prev_zoomed.is_some() && zoom == ZoomPolicy::Unzoom {
            ctx.record_difference(QUIRK_SWAP_PANE_DIRECTION_ERROR_UNZOOMS);
        }
        if prev_zoomed.is_some() && zoom == ZoomPolicy::Preserve {
            let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
            if !ctx.has_output_room(layout_notes.saturating_mul(2)) {
                return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            }
            if ctx.state_mut().unzoom_window(window).unwrap_or(false) {
                flush_notes(ctx);
                re_zoom_after_push(ctx, window, prev_zoomed);
            }
        }
        let msg = if down {
            b"cannot swap down on floating pane".to_vec()
        } else {
            b"cannot swap up on floating pane".to_vec()
        };
        return CommandResult::Error(msg);
    }
    let pane_count = ctx.snapshot_window_pane_sizes(window);
    let prev_zoomed = ctx.state().window_zoomed_pane(window);
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    let layout_mult = 1u32
        .saturating_add(u32::from(prev_zoomed.is_some()))
        .saturating_add(u32::from(
            prev_zoomed.is_some() && zoom == ZoomPolicy::Preserve,
        ));
    let needed = pane_count
        .saturating_add(layout_notes.saturating_mul(layout_mult))
        .saturating_add(clients::control_clients(ctx.stores()));
    if !ctx.has_output_room(needed) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if prev_zoomed.is_some() && ctx.state_mut().unzoom_window(window).unwrap_or(false) {
        flush_notes(ctx);
    }
    let dir = if down {
        RotateDirection::Down
    } else {
        RotateDirection::Up
    };
    match ctx
        .state_mut()
        .swap_pane_step(window, pane, dir, detach, ZoomPolicy::Unzoom)
    {
        Ok(()) => {
            if zoom == ZoomPolicy::Preserve && prev_zoomed.is_some() {
                flush_notes(ctx);
                re_zoom_after_push(ctx, window, prev_zoomed);
            }
            ctx.emit_resized_panes();
            CommandResult::Done
        }
        Err(error) => state_error_result(&error),
    }
}

fn exec_rotate_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let window = ctx
        .target()
        .window
        .expect("resolved window target has window");
    let direction = if ctx.has_flag(b'D') {
        RotateDirection::Down
    } else {
        RotateDirection::Up
    };
    let old_sizes = collect_pane_sizes(ctx, window);
    let zoom = zoom_from_flag(ctx.has_flag(b'Z'));
    let prev_zoomed = ctx.state().window_zoomed_pane(window);
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    let layout_mult = 1u32
        .saturating_add(u32::from(prev_zoomed.is_some()))
        .saturating_add(u32::from(
            prev_zoomed.is_some() && zoom == ZoomPolicy::Preserve,
        ));
    let req_need = u32::try_from(old_sizes.len())
        .unwrap_or(u32::MAX)
        .saturating_add(layout_notes.saturating_mul(layout_mult))
        .saturating_add(clients::control_clients(ctx.stores()));
    if !ctx.has_output_room(req_need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if prev_zoomed.is_some() && ctx.state_mut().unzoom_window(window).unwrap_or(false) {
        flush_notes(ctx);
    }
    let kept = crate::view::window_shown_rects(ctx.stores(), window);
    if let Err(error) =
        ctx.state_mut()
            .rotate_window_with_zoom(window, direction, ZoomPolicy::Unzoom)
    {
        return state_error_result(&error);
    }
    let fitted = crate::view::window_shown_rects(ctx.stores(), window);
    if zoom == ZoomPolicy::Preserve && prev_zoomed.is_some() {
        flush_notes(ctx);
        re_zoom_after_push(ctx, window, prev_zoomed);
    }
    let zoomed = ctx.state().window_zoomed_pane(window);
    if kept
        .iter()
        .zip(&fitted)
        .any(|(&(_, kept), &(pane, fitted))| kept != fitted && Some(pane) != zoomed)
    {
        ctx.record_difference(DIFF_ROTATE_WINDOW_KEEPS_PANE_SIZES);
    }
    let mut rotated = ctx.collect_window_panes_scratch(window);
    if direction == RotateDirection::Up {
        rotated.reverse();
    }
    for pane_id in rotated {
        if let Some(&(_, old_w, old_h)) = old_sizes.iter().find(|&&(id, _, _)| id == pane_id) {
            emit_single_pane_resize_if_changed(ctx, pane_id, old_w, old_h);
        }
    }
    CommandResult::Done
}

fn exec_resize_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.has_flag(b'T') {
        let pane = ctx.target().pane.expect("resolved pane target has pane");
        if ctx.modes().pane_mode_depth(pane) > 0 {
            return CommandResult::Done;
        }
        if !ctx.has_output_room(1) {
            return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
        }
        return CommandResult::Wait {
            request: RequestKind::TrimPaneHistory { pane },
            on_complete: Box::new(|_ctx, outcome| match *outcome {
                CompletionOutcome::PaneHistoryTrimmed => CommandResult::Done,
                CompletionOutcome::Failed { reason } => CommandResult::Error(reason.to_vec()),
                CompletionOutcome::Started { .. }
                | CompletionOutcome::JobFinished { .. }
                | CompletionOutcome::FileRead { .. }
                | CompletionOutcome::FileWritten
                | CompletionOutcome::GlobMatched { .. }
                | CompletionOutcome::CopyModeDone { .. }
                | CompletionOutcome::PaneCaptured { .. }
                | CompletionOutcome::PaneHistoryCleared
                | CompletionOutcome::PipeOpened { .. }
                | CompletionOutcome::PaneInputFinished
                | CompletionOutcome::PaneFacts { .. }
                | CompletionOutcome::PopupOpened
                | CompletionOutcome::TempFileCreated { .. }
                | CompletionOutcome::AccountResolved { .. }
                | CompletionOutcome::AccountNamesResolved { .. }
                | CompletionOutcome::TerminalsReport { .. }
                | CompletionOutcome::JobsReport { .. }
                | CompletionOutcome::ExecutableChecked { .. } => {
                    CommandResult::Error(b"unexpected completion for trim pane history".to_vec())
                }
            }),
        };
    }
    if ctx.has_flag(b'M') {
        return crate::modes::exec_resize_pane_mouse(ctx);
    }
    let window = ctx
        .target()
        .window
        .expect("resolved pane target has window");
    let pane = ctx.target().pane.expect("resolved pane target has pane");
    let pane_count = ctx.snapshot_window_pane_sizes(window);
    if !ctx.has_output_room(resize_pane_ordinary_room(ctx, window, pane, pane_count)) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if ctx.has_flag(b'Z') {
        return match ctx.state_mut().toggle_zoom_window(window, pane) {
            Ok(_) | Err(StateError::Layout(LayoutError::CannotZoomSinglePane)) => {
                ctx.emit_resized_panes();
                CommandResult::Done
            }
            Err(error) => state_error_result(&error),
        };
    }
    if !ctx.state().pane_is_floating(window, pane)
        && ctx.state_mut().unzoom_window(window).unwrap_or(false)
    {
        flush_notes(ctx);
    }
    let result = apply_resize_pane_steps(ctx, window, pane);
    if matches!(result, CommandResult::Done) {
        ctx.state_mut().record_window_layout_changed(window);
    }
    ctx.emit_resized_panes();
    result
}

fn resize_pane_ordinary_room(
    ctx: &CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    pane_count: u32,
) -> u32 {
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    if ctx.has_flag(b'Z') {
        return pane_count
            .saturating_add(layout_notes)
            .saturating_add(clients::control_clients(ctx.stores()));
    }
    let mut steps = 1u32;
    for flag in *b"xyUDLR" {
        if ctx.has_flag(flag) {
            steps = steps.saturating_add(1);
        }
    }
    if !ctx.state().pane_is_floating(window, pane)
        && ctx.state().window_zoomed_pane(window).is_some()
    {
        steps = steps.saturating_add(1);
    }
    pane_count.saturating_add(layout_notes.saturating_mul(steps))
}

fn apply_resize_pane_steps(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
) -> CommandResult {
    if let Err(err) = apply_resize_pane_xy(ctx, window, pane) {
        return err;
    }
    let result = apply_resize_pane_deltas(ctx, window, pane);
    if matches!(result, CommandResult::Done)
        && ctx.state().pane_is_floating(window, pane)
        && let Err(error) = ctx.state_mut().fit_floating_pane_resize(window, pane)
    {
        return state_error_result(&error);
    }
    result
}

fn apply_resize_pane_xy(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
) -> Result<(), CommandResult> {
    let (win_width, win_height) = {
        let win_snap = ctx.state().window(window).expect("resolved window exists");
        (win_snap.width, win_snap.height)
    };
    if let Some(raw_x) = ctx.flag_value(b'x').map(<[u8]>::to_vec) {
        let val = parse_percentage(&raw_x, 0, i64::from(WINDOW_SIZE_MAX), win_width)
            .map_err(|cause| CommandResult::Error(prefixed(b"width ", cause)))?;
        let x = u32::try_from(val).expect("width fits in u32");
        apply_resize_pane_abs(ctx, window, pane, SplitAxis::LeftRight, x)?;
        flush_notes(ctx);
    }
    if let Some(raw_y) = ctx.flag_value(b'y').map(<[u8]>::to_vec) {
        let val = parse_percentage(&raw_y, 0, i64::from(WINDOW_SIZE_MAX), win_height)
            .map_err(|cause| CommandResult::Error(prefixed(b"height ", cause)))?;
        let mut y = u32::try_from(val).expect("height fits in u32");
        let pane_detail = ctx.state().pane_detail(pane).expect("resolved pane exists");
        let border_status = ctx
            .state()
            .window_border_status(window)
            .unwrap_or(BorderStatus::Off);
        let adjust_border = match border_status {
            BorderStatus::Top => pane_detail.raw.y == 1,
            BorderStatus::Bottom => {
                i64::from(pane_detail.raw.y) + i64::from(pane_detail.raw.height)
                    == i64::from(win_height) - 1
            }
            BorderStatus::Off => false,
        };
        if adjust_border && y < u32::try_from(i32::MAX).expect("i32::MAX fits in u32") {
            y += 1;
        }
        apply_resize_pane_abs(ctx, window, pane, SplitAxis::TopBottom, y)?;
        flush_notes(ctx);
    }
    Ok(())
}

fn apply_resize_pane_abs(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    axis: SplitAxis,
    cells: u32,
) -> Result<(), CommandResult> {
    if ctx.state().pane_is_floating(window, pane) {
        if !ctx.stores().fits_layout(window, |layout| {
            let _ = layout.resize_floating_pane_to(
                multiplexer_layout::PaneKey::new(pane.raw()),
                axis,
                SizeSpec::Cells(cells),
            );
        }) {
            return Err(CommandResult::Error(b"terminal grid too large".to_vec()));
        }
        ctx.state_mut()
            .edit_floating_pane_cell(
                window,
                pane,
                FloatingResize::Absolute {
                    axis,
                    size: SizeSpec::Cells(cells),
                },
            )
            .map_err(|err| {
                map_floating_resize_error(&err, b"size ", b"size is too big or too small")
            })
    } else {
        ctx.state_mut()
            .resize_pane_to(window, pane, axis, SizeSpec::Cells(cells))
            .map_err(|err| state_error_result(&err))
    }
}

fn apply_resize_pane_deltas(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
) -> CommandResult {
    let mut opposite = false;
    for (flag, axis, sign) in [
        (b'U', SplitAxis::TopBottom, -1_i64),
        (b'D', SplitAxis::TopBottom, 1_i64),
        (b'L', SplitAxis::LeftRight, -1_i64),
        (b'R', SplitAxis::LeftRight, 1_i64),
    ] {
        if !ctx.has_flag(flag) {
            continue;
        }
        let raw = ctx
            .flag_value(flag)
            .map(std::borrow::Cow::Borrowed)
            .or_else(|| ctx.positional_text(0))
            .unwrap_or(std::borrow::Cow::Borrowed(b"1"));
        let parsed = match parse_strtonum(&raw, i64::from(i32::MIN), i64::from(i32::MAX)) {
            Ok(v) => v,
            Err(err) => return CommandResult::Error(prefixed(b"adjustment ", err.as_bytes())),
        };
        if ctx.state().pane_is_floating(window, pane) {
            if flag == b'L' || flag == b'U' {
                opposite = true;
            }
            let anchor = if opposite {
                ResizeAnchor::Start
            } else {
                ResizeAnchor::End
            };
            if !ctx.stores().fits_layout(window, |layout| {
                let _ = layout.resize_floating_pane(
                    multiplexer_layout::PaneKey::new(pane.raw()),
                    axis,
                    parsed,
                    anchor,
                );
            }) {
                return CommandResult::Error(b"terminal grid too large".to_vec());
            }
            if let Err(err) = ctx.state_mut().edit_floating_pane_cell(
                window,
                pane,
                FloatingResize::Relative {
                    axis,
                    delta: parsed,
                    anchor,
                },
            ) {
                return map_floating_resize_error(
                    &err,
                    b"adjustment ",
                    b"change is too big or too small",
                );
            }
        } else if let Err(err) =
            ctx.state_mut()
                .resize_pane_delta(window, pane, axis, parsed.saturating_mul(sign))
        {
            return state_error_result(&err);
        }
        flush_notes(ctx);
    }
    CommandResult::Done
}

fn map_floating_resize_error(error: &StateError, prefix: &[u8], range_msg: &[u8]) -> CommandResult {
    match error {
        StateError::Layout(
            LayoutError::InvalidSize
            | LayoutError::InvalidAdjustment
            | LayoutError::WidthTooLarge
            | LayoutError::HeightTooLarge,
        ) => CommandResult::Error(prefixed(prefix, range_msg)),
        StateError::Layout(LayoutError::NotFloating) => {
            CommandResult::Error(prefixed(prefix, b"pane is not floating"))
        }
        other => state_error_result(other),
    }
}

fn exec_resize_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let session = ctx
        .target()
        .session
        .expect("resolved window target has session");
    let window = ctx
        .target()
        .window
        .expect("resolved window target has window");
    let adjust = match ctx.positional_text(0) {
        Some(raw) => match parse_strtonum(&raw, 1, i64::from(i32::MAX)) {
            Ok(val) => u32::try_from(val).expect("adjustment fits in u32"),
            Err(err) => return CommandResult::Error(prefixed(b"adjustment ", err.as_bytes())),
        },
        None => 1,
    };
    let win_snap = ctx.state().window(window).expect("resolved window exists");
    let mut sx = win_snap.width;
    let mut sy = win_snap.height;
    if let Some(raw_x) = ctx.flag_value(b'x') {
        match parse_strtonum(raw_x, i64::from(PANE_SIZE_MIN), i64::from(WINDOW_SIZE_MAX)) {
            Ok(val) => sx = u32::try_from(val).expect("width fits in u32"),
            Err(err) => return CommandResult::Error(prefixed(b"width ", err.as_bytes())),
        }
    }
    if let Some(raw_y) = ctx.flag_value(b'y') {
        match parse_strtonum(raw_y, i64::from(PANE_SIZE_MIN), i64::from(WINDOW_SIZE_MAX)) {
            Ok(val) => sy = u32::try_from(val).expect("height fits in u32"),
            Err(err) => return CommandResult::Error(prefixed(b"height ", err.as_bytes())),
        }
    }
    if ctx.has_flag(b'L') {
        if sx >= adjust {
            sx -= adjust;
        }
    } else if ctx.has_flag(b'R') {
        sx = sx.saturating_add(adjust);
    } else if ctx.has_flag(b'U') {
        if sy >= adjust {
            sy -= adjust;
        }
    } else if ctx.has_flag(b'D') {
        sy = sy.saturating_add(adjust);
    }
    if ctx.has_flag(b'A') {
        (sx, sy) = compute_client_window_size(ctx, session, window, true);
    } else if ctx.has_flag(b'a') {
        (sx, sy) = compute_client_window_size(ctx, session, window, false);
    }
    commit_window_size(ctx, window, sx, sy)
}

fn commit_window_size(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    sx: u32,
    sy: u32,
) -> CommandResult {
    let sx = sx.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX);
    let sy = sy.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX);
    if !ctx.stores().fits_resize(window, sx, sy) {
        return CommandResult::Error(b"terminal grid too large".to_vec());
    }
    let _ = ctx.snapshot_window_pane_sizes(window);
    let needed = clients::window_resize_room(ctx.stores(), window);
    if !ctx.has_output_room(needed) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if let Err(err) = ctx.options_mut().set_builtin_scalar(
        Node::Window(OptWindowId(window.raw())),
        b"window-size",
        ScalarValue::Choice(2),
    ) {
        return CommandResult::Error(err.to_bytes());
    }
    if let Err(error) = ctx.state_mut().set_window_manual_size(window, sx, sy) {
        return state_error_result(&error);
    }
    let (stores, output, next_req) = ctx.client_parts();
    clients::apply_window_resize(stores, output, next_req, window, sx, sy);
    CommandResult::Done
}

fn ignore_client_for_resize(
    ctx: &CommandContext<'_>,
    client_id: multiplexer_state::ClientId,
) -> bool {
    let Some(client) = ctx.state().client(client_id) else {
        return true;
    };
    if client.session.is_none() {
        return true;
    }
    let Some(cs) = ctx.stores().client_store.get(client_id) else {
        return true;
    };
    if cs.flags.intersects(ClientFlags::NOSIZE_FLAGS) {
        return true;
    }
    if cs.flags.contains(ClientFlags::IGNORESIZE) {
        for other in ctx.clients_meta() {
            if ctx
                .state()
                .client(other.id)
                .and_then(|c| c.session)
                .is_none()
            {
                continue;
            }
            if let Some(ocs) = ctx.stores().client_store.get(other.id)
                && !ocs.flags.intersects(ClientFlags::NOSIZE_FLAGS)
                && !ocs.flags.contains(ClientFlags::IGNORESIZE)
            {
                return true;
            }
        }
    }
    if cs.flags.contains(ClientFlags::CONTROL)
        && !cs.flags.contains(ClientFlags::SIZECHANGED)
        && !cs.flags.contains(ClientFlags::WINDOWSIZECHANGED)
    {
        return true;
    }
    false
}

fn compute_client_window_size(
    ctx: &CommandContext<'_>,
    session: SessionId,
    window: WindowId,
    largest: bool,
) -> (u32, u32) {
    let mut linked_sessions = Vec::new();
    ctx.state()
        .collect_window_sessions(window, &mut linked_sessions);
    let mut found: Option<(u32, u32)> = None;
    for meta in ctx.clients_meta() {
        if ignore_client_for_resize(ctx, meta.id) {
            continue;
        }
        let Some(client_session) = ctx.state().client(meta.id).and_then(|c| c.session) else {
            continue;
        };
        if !linked_sessions.contains(&client_session) {
            continue;
        }
        let cs = ctx.stores().client_store.get(meta.id);
        let (cw, ch) = if let Some(cs) = cs
            && let Some((wx, wy)) = cs.window_size(window)
            && wx != 0
            && wy != 0
        {
            (wx, wy)
        } else {
            let no_status = meta.kind == ClientKind::Control
                || cs.is_some_and(|c| c.flags.intersects(ClientFlags::STATUSOFF));
            let status_lines = if no_status {
                0
            } else {
                status_line_count(ctx, client_session)
            };
            (meta.width, meta.height.saturating_sub(status_lines))
        };
        found = Some(match found {
            None => (cw, ch),
            Some((bw, bh)) if largest => (bw.max(cw), bh.max(ch)),
            Some((bw, bh)) => (bw.min(cw), bh.min(ch)),
        });
    }
    if let Some((mut w, mut h)) = found {
        for meta in ctx.clients_meta() {
            if ignore_client_for_resize(ctx, meta.id) {
                continue;
            }
            let Some(cs) = ctx.stores().client_store.get(meta.id) else {
                continue;
            };
            if cs.flags.contains(ClientFlags::WINDOWSIZECHANGED)
                && let Some((cx, cy)) = cs.window_size(window)
            {
                if cx != 0 && w > cx {
                    w = cx;
                }
                if cy != 0 && h > cy {
                    h = cy;
                }
            }
        }
        return (
            w.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
            h.clamp(PANE_SIZE_MIN, WINDOW_SIZE_MAX),
        );
    }
    default_size_option(ctx, session)
}

fn status_line_count(ctx: &CommandContext<'_>, session: SessionId) -> u32 {
    let Some((_, entry)) = ctx
        .options()
        .get(Node::Session(OptSessionId(session.raw())), b"status")
    else {
        return 1;
    };
    match entry.value {
        multiplexer_options::OptionValue::Scalar(ScalarValue::Choice(idx)) => idx,
        _ => 1,
    }
}

fn default_size_option(ctx: &CommandContext<'_>, session: SessionId) -> (u32, u32) {
    let mut text = Vec::new();
    if let Some((_, entry)) = ctx
        .options()
        .get(Node::Session(OptSessionId(session.raw())), b"default-size")
    {
        let _ = entry.format_into(None, false, &mut text);
    }
    if let Some(pos) = text.iter().position(|&b| b == b'x')
        && let Ok(w) = parse_strtonum(&text[..pos], 1, i64::from(WINDOW_SIZE_MAX))
        && let Ok(h) = parse_strtonum(&text[pos + 1..], 1, i64::from(WINDOW_SIZE_MAX))
    {
        return (
            u32::try_from(w).expect("width fits"),
            u32::try_from(h).expect("height fits"),
        );
    }
    (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT)
}

fn exec_next_layout(ctx: &mut CommandContext<'_>) -> CommandResult {
    run_select_layout(ctx, true, false)
}

fn exec_previous_layout(ctx: &mut CommandContext<'_>) -> CommandResult {
    run_select_layout(ctx, false, true)
}

fn exec_select_layout(ctx: &mut CommandContext<'_>) -> CommandResult {
    let next = ctx.has_flag(b'n');
    let previous = ctx.has_flag(b'p');
    run_select_layout(ctx, next, previous)
}

fn run_select_layout(ctx: &mut CommandContext<'_>, next: bool, previous: bool) -> CommandResult {
    let window = ctx.target().window.expect("resolved target has window");
    let pane = ctx.target().pane.unwrap_or_else(|| {
        ctx.state()
            .window(window)
            .expect("window exists")
            .active_pane
    });
    let needed = select_layout_room(ctx, window);
    if !ctx.has_output_room(needed) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let preset_opts = load_preset_options(ctx, window);
    if let Err(error) = ctx
        .state_mut()
        .set_window_preset_options(window, preset_opts)
    {
        return state_error_result(&error);
    }
    let prev_old = ctx.window_old_layout(window).map(<[u8]>::to_vec);
    let layout_arg = ctx
        .positional_text(0)
        .map(std::borrow::Cow::into_owned)
        .or_else(|| prev_old.as_ref().filter(|_| ctx.has_flag(b'o')).cloned());
    let preset_opt = if next {
        Some(Preset::next(ctx.window_last_preset(window)))
    } else if previous {
        Some(Preset::previous(ctx.window_last_preset(window)))
    } else if ctx.has_flag(b'E') || ctx.has_flag(b'o') {
        None
    } else {
        match layout_arg.as_deref() {
            None => ctx.window_last_preset(window),
            Some(raw) => std::str::from_utf8(raw).ok().and_then(Preset::lookup),
        }
    };
    if !ctx.stores().fits_layout(window, |layout| {
        if let Some(preset) = preset_opt {
            let _ = layout.select_preset(preset);
        } else if !ctx.has_flag(b'E')
            && let Some(raw) = &layout_arg
        {
            let _ = layout.select_layout(raw);
        }
    }) {
        return CommandResult::Error(b"terminal grid too large".to_vec());
    }
    let is_json = !ctx.has_flag(b'E')
        && preset_opt.is_none()
        && layout_arg.as_deref().is_some_and(is_json_layout_bytes);
    if !is_json && ctx.state_mut().unzoom_window(window).unwrap_or(false) {
        flush_notes(ctx);
    }
    let current_dump = dump_current_layout(ctx, window);
    ctx.set_window_old_layout(window, current_dump);
    if let Some(preset) = preset_opt {
        return finish_preset_layout(ctx, window, preset, prev_old);
    }
    if ctx.has_flag(b'E') {
        return finish_spread_layout(ctx, window, pane, prev_old);
    }
    let Some(raw_layout) = layout_arg else {
        ctx.emit_resized_panes();
        return CommandResult::Done;
    };
    finish_layout_string(ctx, window, &raw_layout, prev_old)
}

fn select_layout_room(ctx: &mut CommandContext<'_>, window: WindowId) -> u32 {
    let pane_count = ctx.snapshot_window_pane_sizes(window);
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    let zoomed = u32::from(ctx.state().window_zoomed_pane(window).is_some());
    pane_count.saturating_add(layout_notes.saturating_mul(2u32.saturating_add(zoomed)))
}

fn finish_layout_string(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    raw_layout: &[u8],
    prev_old: Option<Vec<u8>>,
) -> CommandResult {
    match ctx
        .state_mut()
        .apply_window_layout_string(window, raw_layout)
    {
        Ok(outcome) => {
            if let Some(fix) = outcome.fix {
                ctx.record_difference(fix.id());
            }
            ctx.emit_resized_panes();
            CommandResult::Done
        }
        Err(err) => {
            ctx.set_window_old_layout(window, prev_old);
            if let Some(fix) = err.fix {
                ctx.record_difference(fix.id());
            }
            ctx.emit_resized_panes();
            map_select_layout_error(ctx, window, raw_layout, err)
        }
    }
}

fn finish_preset_layout(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    preset: Preset,
    prev_old: Option<Vec<u8>>,
) -> CommandResult {
    match ctx.state_mut().apply_window_preset(window, preset) {
        Ok(outcome) => {
            ctx.set_window_last_preset(window, preset);
            if let Some(fix) = outcome.fix {
                ctx.record_difference(fix.id());
            }
            ctx.emit_resized_panes();
            CommandResult::Done
        }
        Err(err) => {
            ctx.set_window_old_layout(window, prev_old);
            if let Some(fix) = err.fix {
                ctx.record_difference(fix.id());
            }
            state_error_result(&err.error)
        }
    }
}

fn finish_spread_layout(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    prev_old: Option<Vec<u8>>,
) -> CommandResult {
    match ctx.state_mut().spread_window_pane(window, pane) {
        Ok(outcome) => {
            if let Some(fix) = outcome.fix {
                ctx.record_difference(fix.id());
            }
            ctx.emit_resized_panes();
            CommandResult::Done
        }
        Err(err) => {
            ctx.set_window_old_layout(window, prev_old);
            if let Some(fix) = err.fix {
                ctx.record_difference(fix.id());
            }
            state_error_result(&err.error)
        }
    }
}

fn map_select_layout_error(
    ctx: &CommandContext<'_>,
    window: WindowId,
    raw: &[u8],
    err: LayoutSelectError,
) -> CommandResult {
    match err.error {
        StateError::Layout(LayoutError::InvalidLayoutMessage(cause)) => {
            CommandResult::Error(format_layout_cause(&cause, raw))
        }
        StateError::Layout(LayoutError::InvalidLayout) => {
            let pane_count = ctx.state().window(window).map_or(0, |w| w.pane_count);
            let cause = if err.fix.is_some() {
                b"invalid layout".to_vec()
            } else {
                classify_v1_layout_error(raw, pane_count)
            };
            CommandResult::Error(format_layout_cause(&cause, raw))
        }
        other => state_error_result(&other),
    }
}

fn format_layout_cause(cause: &[u8], raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cause.len() + 2 + raw.len());
    out.extend_from_slice(cause);
    out.extend_from_slice(b": ");
    out.extend_from_slice(raw);
    out
}

fn dump_current_layout(ctx: &CommandContext<'_>, window: WindowId) -> Option<Vec<u8>> {
    let base_idx = window_pane_base_index(ctx, window);
    ctx.state()
        .window_layout_v2(window, base_idx)
        .or_else(|| ctx.state().window_layout_v1(window))
        .map(String::into_bytes)
}

fn load_preset_options(ctx: &CommandContext<'_>, window: WindowId) -> PresetOptions {
    let node = Node::Window(OptWindowId(window.raw()));
    let max_columns = match ctx.options().get(node, b"tiled-layout-max-columns") {
        Some((_, entry)) => match entry.value {
            multiplexer_options::OptionValue::Scalar(ScalarValue::Number(n)) => {
                u32::try_from(n).unwrap_or(0)
            }
            _ => 0,
        },
        None => 0,
    };
    PresetOptions {
        main_width: parse_option_size_spec(ctx, node, b"main-pane-width"),
        main_height: parse_option_size_spec(ctx, node, b"main-pane-height"),
        other_width: parse_option_size_spec(ctx, node, b"other-pane-width"),
        other_height: parse_option_size_spec(ctx, node, b"other-pane-height"),
        max_columns,
    }
}

fn parse_option_size_spec(ctx: &CommandContext<'_>, node: Node, name: &[u8]) -> Option<SizeSpec> {
    let (_, entry) = ctx.options().get(node, name)?;
    let mut buf = Vec::new();
    let _ = entry.format_into(None, false, &mut buf);
    if buf.is_empty() {
        return None;
    }
    if let Some(prefix) = buf.strip_suffix(b"%") {
        let pct = parse_strtonum(prefix, 0, 1_000).ok()?;
        let val = u32::try_from(pct).ok()?;
        return Some(SizeSpec::Percent(val));
    }
    let cells = parse_strtonum(&buf, 0, i64::from(u32::MAX)).ok()?;
    let val = u32::try_from(cells).ok()?;
    Some(SizeSpec::Cells(val))
}

fn exec_break_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    let src_session = ctx.source().session.expect("resolved source has session");
    let mut src_link = ctx.source().link.expect("resolved source has link").index;
    let src_window = ctx.source().window.expect("resolved source has window");
    let src_pane = ctx.source().pane.expect("resolved source has pane");
    if ctx.state().window_modal_pane(src_window) == Some(src_pane) {
        return CommandResult::Error(b"pane is modal".to_vec());
    }
    if ctx.has_flag(b'W') {
        return exec_break_pane_float(ctx, src_session, src_link, src_window, src_pane);
    }
    let dst_session = ctx.target().session.expect("resolved target has session");
    let (raw_name, print_format) = match validate_break_pane_options(ctx) {
        Ok(vals) => vals,
        Err(result) => return result,
    };
    let pane_count = ctx
        .state()
        .window(src_window)
        .expect("window exists")
        .pane_count;
    if pane_count == 1 && ctx.state().sessions_in_same_group(src_session, dst_session) {
        return CommandResult::Error(b"sessions are grouped".to_vec());
    }
    let detach = detach_mode(ctx.has_flag(b'd'));
    if let Err(result) = check_break_pane_room(
        ctx,
        src_session,
        src_window,
        dst_session,
        pane_count,
        detach,
    ) {
        return result;
    }
    let dst_index =
        match resolve_break_index_adjusting_source(ctx, src_session, dst_session, &mut src_link) {
            Ok(idx) => idx,
            Err(result) => return result,
        };
    if pane_count == 1 {
        drop(ctx.state_mut().unzoom_window(src_window));
        return finish_break_single(
            ctx,
            src_session,
            src_link,
            src_window,
            src_pane,
            dst_session,
            dst_index,
            raw_name.as_deref(),
            detach,
            print_format.as_deref(),
        );
    }
    let result = finish_break_split(
        ctx,
        src_window,
        src_pane,
        dst_session,
        dst_index,
        raw_name.as_deref(),
        detach,
        print_format.as_deref(),
    );
    if matches!(result, CommandResult::Done) {
        ctx.stores_mut().mark_status_session_group(src_session);
    }
    result
}

fn break_empties_source(
    ctx: &CommandContext<'_>,
    src_session: SessionId,
    dst_session: SessionId,
) -> bool {
    src_session != dst_session
        && ctx
            .state()
            .session(src_session)
            .is_some_and(|row| row.window_count == 1)
}

fn resolve_break_index_adjusting_source(
    ctx: &mut CommandContext<'_>,
    src_session: SessionId,
    dst_session: SessionId,
    src_link: &mut u32,
) -> Result<u32, CommandResult> {
    let (dst_index, shuffled) = resolve_break_target_index(ctx, dst_session)?;
    if src_session == dst_session
        && let Some(outcome) = shuffled
        && outcome.inserted_index <= *src_link
        && *src_link < outcome.gap_index
    {
        *src_link = src_link.saturating_add(1);
    }
    Ok(dst_index)
}

fn check_break_pane_room(
    ctx: &CommandContext<'_>,
    src_session: SessionId,
    src_window: WindowId,
    dst_session: SessionId,
    pane_count: u32,
    detach: DetachMode,
) -> Result<(), CommandResult> {
    let mut ordinary = break_pane_ordinary_room(
        ctx,
        src_session,
        src_window,
        dst_session,
        pane_count,
        detach,
    );
    let mut exits = clients::ClientExitRoom::default();
    if pane_count == 1 && break_empties_source(ctx, src_session, dst_session) {
        let members = window_commands::collect_group_members_or_self(ctx, src_session);
        ordinary = ordinary.saturating_add(clients::kill_sessions_ordinary_overhead(
            ctx.stores(),
            &members,
        ));
        exits = clients::sessions_clients_exit_room(ctx.stores(), &members, ctx.guard_client());
    }
    window_commands::check_kill_rooms(ctx, ordinary, exits)
}

fn break_pane_ordinary_room(
    ctx: &CommandContext<'_>,
    src_session: SessionId,
    src_window: WindowId,
    dst_session: SessionId,
    pane_count: u32,
    detach: DetachMode,
) -> u32 {
    let layout_src = clients::window_layout_change_room(ctx.stores(), src_window);
    let zoomed = u32::from(ctx.state().window_zoomed_pane(src_window).is_some());
    let unguarded = clients::control_clients(ctx.stores());
    let attached = clients::attached_control_clients(ctx.stores());
    let dst_peers = ctx
        .state()
        .session_group_of(dst_session)
        .map_or(1u32, |name| {
            let mut members = Vec::new();
            ctx.state()
                .collect_session_group_members(name, &mut members);
            u32::try_from(members.len().max(1)).unwrap_or(u32::MAX)
        });
    let select_notes = if detach == DetachMode::Select {
        unguarded.saturating_mul(dst_peers)
    } else {
        0
    };
    if pane_count <= 1 {
        let mut links = Vec::new();
        ctx.state().collect_session_links(src_session, &mut links);
        let mut extra = Vec::new();
        for l in links {
            if l.window != src_window && !extra.contains(&l.window) {
                extra.push(l.window);
            }
        }
        return layout_src
            .saturating_mul(zoomed)
            .saturating_add(attached.saturating_mul(dst_peers.saturating_add(1)))
            .saturating_add(unguarded)
            .saturating_add(select_notes)
            .saturating_add(clients::window_resize_room_in_session(
                ctx.stores(),
                src_window,
                dst_session,
            ))
            .saturating_add(clients::pending_deferred_resize_room(ctx.stores(), &extra));
    }
    pane_count
        .saturating_add(layout_src.saturating_mul(1u32.saturating_add(zoomed)))
        .saturating_add(unguarded)
        .saturating_add(attached.saturating_mul(dst_peers))
        .saturating_add(select_notes)
        .saturating_add(clients::session_control_clients(ctx.stores(), dst_session))
        .saturating_add(clients::pending_deferred_resize_room(ctx.stores(), &[]))
}

fn validate_break_pane_options(
    ctx: &mut CommandContext<'_>,
) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), CommandResult> {
    let raw_name = ctx.flag_value(b'n').map(<[u8]>::to_vec);
    if let Some(ref name) = raw_name {
        window_commands::enforce_name_limit(ctx, "window", name.len())?;
        if !check_name(name) {
            return Err(CommandResult::Error(prefixed(
                b"invalid window name: ",
                name,
            )));
        }
    }
    let print_format = if ctx.has_flag(b'P') {
        let template = ctx.flag_value(b'F').unwrap_or(BREAK_PANE_TEMPLATE).to_vec();
        ctx.validate_format(&template)
            .map_err(expand_error_result)?;
        Some(template)
    } else {
        None
    };
    Ok((raw_name, print_format))
}

fn exec_break_pane_float(
    ctx: &mut CommandContext<'_>,
    src_session: SessionId,
    src_link: u32,
    src_window: WindowId,
    src_pane: PaneId,
) -> CommandResult {
    if ctx.state().pane_is_floating(src_window, src_pane) {
        return CommandResult::Error(b"pane is already floating".to_vec());
    }
    if ctx.state().window_is_zoomed(src_window) {
        return CommandResult::Error(b"can't float a pane while window is zoomed".to_vec());
    }
    let border = effective_window_border(ctx, src_window, None);
    let geom = match parse_floating_geometry_args(
        ctx,
        src_session,
        src_link,
        src_window,
        src_pane,
        border,
        false,
        b"failed to float pane: ",
    ) {
        Ok(g) => g,
        Err(err) => return err,
    };
    let pane_count = ctx.snapshot_window_pane_sizes(src_window);
    let needed = pane_count
        .saturating_add(clients::window_layout_change_room(ctx.stores(), src_window))
        .saturating_add(clients::control_clients(ctx.stores()));
    if !ctx.has_output_room(needed) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let spec = FloatPaneSpec {
        width: geom.width,
        height: geom.height,
        x: geom.x,
        y: geom.y,
        border,
        focus: focus_from_detach(ctx.has_flag(b'd')),
    };
    if let Err(err) =
        ctx.state_mut()
            .float_pane(src_window, src_pane, spec, border == FloatingBorder::None)
    {
        return map_split_state_error(&err, b"failed to float pane: ");
    }
    ctx.emit_resized_panes();
    CommandResult::Done
}

fn resolve_break_target_index(
    ctx: &mut CommandContext<'_>,
    dst_session: SessionId,
) -> Result<(u32, Option<ShuffleOutcome>), CommandResult> {
    let before = ctx.has_flag(b'b');
    if ctx.has_flag(b'a') || before {
        let anchor = ctx.target().link.map_or_else(
            || {
                ctx.state()
                    .session(dst_session)
                    .expect("dst session exists")
                    .current_window_index
            },
            |l| l.index,
        );
        return match ctx
            .state_mut()
            .shuffle_window_links_up(dst_session, anchor, before)
        {
            Ok(Some(outcome)) => Ok((outcome.inserted_index, Some(outcome))),
            Ok(None) => Err(CommandResult::Error(b"index in use: -1".to_vec())),
            Err(error) => Err(state_error_result(&error)),
        };
    }
    if let Ok(explicit) = u32::try_from(ctx.target().index) {
        return Ok((explicit, None));
    }
    let base = session_base_index(ctx, dst_session);
    ctx.state()
        .next_free_window_index_from(dst_session, base)
        .map(|idx| (idx, None))
        .ok_or_else(|| CommandResult::Error(b"index in use: -1".to_vec()))
}

#[expect(
    clippy::too_many_arguments,
    reason = "breaks a single-pane window to another link index"
)]
fn finish_break_single(
    ctx: &mut CommandContext<'_>,
    src_session: SessionId,
    src_link: u32,
    src_window: WindowId,
    src_pane: PaneId,
    dst_session: SessionId,
    dst_index: u32,
    raw_name: Option<&[u8]>,
    detach: DetachMode,
    print_format: Option<&[u8]>,
) -> CommandResult {
    let cleaned_name = match raw_name {
        Some(name) => {
            let cleaned = clean_name(name);
            if let Err(err) = window_commands::enforce_name_limit(ctx, "window", cleaned.len()) {
                return err;
            }
            Some(cleaned)
        }
        None => None,
    };
    let had_name = cleaned_name.is_some();
    let destroy_source = break_empties_source(ctx, src_session, dst_session);
    let move_window = if destroy_source {
        multiplexer_state::State::break_pane_single_keep_source
    } else {
        multiplexer_state::State::break_pane_single
    };
    match move_window(
        ctx.state_mut(),
        src_session,
        src_link,
        dst_session,
        dst_index,
        cleaned_name,
        detach,
    ) {
        Ok(BreakPaneSingleOutcome::SessionsGrouped) => {
            CommandResult::Error(b"sessions are grouped".to_vec())
        }
        Ok(BreakPaneSingleOutcome::Moved { new_index }) => {
            if destroy_source && let Err(result) = finish_break_source_session(ctx, src_session) {
                return result;
            }
            if had_name
                && ctx.state().window(src_window).is_some()
                && let Err(err) = ctx.options_mut().set_builtin_scalar(
                    Node::Window(OptWindowId(src_window.raw())),
                    b"automatic-rename",
                    ScalarValue::Flag(false),
                )
            {
                return CommandResult::Error(err.to_bytes());
            }
            let (stores, output, next_req) = ctx.client_parts();
            clients::recalculate_sizes_now(stores, output, next_req, false);
            let final_index = ctx
                .collect_session_links_scratch(dst_session)
                .into_iter()
                .find(|l| l.window == src_window)
                .map_or(new_index, |l| l.index);
            if let Some(template) = print_format {
                return finish_print_format(
                    ctx,
                    dst_session,
                    final_index,
                    src_pane,
                    template.to_vec(),
                );
            }
            CommandResult::Done
        }
        Err(error) => state_error_result(&error),
    }
}

fn finish_break_source_session(
    ctx: &mut CommandContext<'_>,
    src_session: SessionId,
) -> Result<(), CommandResult> {
    let mut closed_panes = Vec::new();
    let mut ended_clients = Vec::new();
    window_commands::destroy_session_group_with_disposition(
        ctx,
        src_session,
        &mut closed_panes,
        &mut ended_clients,
    )?;
    ctx.emit_closed_panes(&closed_panes);
    window_commands::emit_ended_clients(ctx, &ended_clients);
    Ok(())
}

fn finish_print_format(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    pane: PaneId,
    template: Vec<u8>,
) -> CommandResult {
    let target =
        FormatTarget::from_defaults(ctx.state(), Some(session), Some(link_index), Some(pane))
            .with_client(ctx.target_client());
    match ctx.expand_format(&template, target) {
        Ok(line) => {
            ctx.print_line(line);
            CommandResult::Done
        }
        Err(err) => expand_error_result_with_resume(
            err,
            Box::new(move |ctx| finish_print_format(ctx, session, link_index, pane, template)),
        ),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "breaks a pane from a multi-pane window into a new window"
)]
fn finish_break_split(
    ctx: &mut CommandContext<'_>,
    src_window: WindowId,
    src_pane: PaneId,
    dst_session: SessionId,
    dst_index: u32,
    raw_name: Option<&[u8]>,
    detach: DetachMode,
    print_format: Option<&[u8]>,
) -> CommandResult {
    let (final_name, had_name) = match prepare_break_split_name(ctx, src_pane, raw_name) {
        Ok(pair) => pair,
        Err(err) => return err,
    };
    let _ = ctx.snapshot_window_pane_sizes(src_window);
    if ctx.state_mut().unzoom_window(src_window).unwrap_or(false) {
        flush_notes(ctx);
    }
    if ctx.state().window_link(dst_session, dst_index).is_some() {
        ctx.emit_resized_panes();
        return CommandResult::Error(format!("index in use: {dst_index}").into_bytes());
    }
    let Ok(new_window_id) = ctx.state_mut().allocate_window_id() else {
        return CommandResult::Error(b"window ids exhausted".to_vec());
    };
    let pending = match ctx.state_mut().begin_break_pane_split(
        src_window,
        src_pane,
        dst_session,
        dst_index,
        new_window_id,
        final_name,
        detach,
    ) {
        Ok(pending) => pending,
        Err(error) => {
            ctx.emit_resized_panes();
            return state_error_result(&error);
        }
    };
    flush_notes(ctx);
    ctx.state_mut().finish_break_pane_split(pending);
    let now_ms = ctx.now_ms();
    ctx.state_mut().set_window_timestamps(new_window_id, now_ms);
    if let Some(tc) = ctx.target_client() {
        let _ = ctx
            .stores_mut()
            .client_store
            .set_window_latest(new_window_id, tc);
    }
    ctx.sync_stores();
    if had_name
        && let Err(err) = ctx.options_mut().set_builtin_scalar(
            Node::Window(OptWindowId(new_window_id.raw())),
            b"automatic-rename",
            ScalarValue::Flag(false),
        )
    {
        return CommandResult::Error(err.to_bytes());
    }
    ctx.emit_resized_panes();
    if let Some(template) = print_format {
        return finish_print_format(ctx, dst_session, dst_index, src_pane, template.to_vec());
    }
    CommandResult::Done
}

fn prepare_break_split_name(
    ctx: &mut CommandContext<'_>,
    src_pane: PaneId,
    raw_name: Option<&[u8]>,
) -> Result<(Vec<u8>, bool), CommandResult> {
    let explicit_name = match raw_name {
        Some(name) => {
            let cleaned = clean_name(name);
            window_commands::enforce_name_limit(ctx, "window", cleaned.len())?;
            Some(cleaned)
        }
        None => None,
    };
    let had_name = explicit_name.is_some();
    let start_cmd = ctx
        .pane_meta(src_pane)
        .map(|meta| meta.start_command.clone())
        .unwrap_or_default();
    let final_name = resolve_final_window_name(explicit_name, &start_cmd)?;
    Ok((final_name, had_name))
}

fn exec_join_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    run_join_or_move_pane(ctx, false)
}

fn exec_move_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    if ctx.has_flag(b'M') {
        return crate::modes::exec_move_pane_mouse(ctx);
    }
    run_join_or_move_pane(ctx, true)
}

fn exec_floating_move_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    let (dst_session, dst_link, dst_window, dst_pane) = target_pane_coords(ctx);
    if !ctx.state().pane_is_floating(dst_window, dst_pane) {
        return CommandResult::Error(b"pane is not floating".to_vec());
    }
    if let Some(raw_pos) = ctx.flag_value(b'P').map(<[u8]>::to_vec) {
        let Ok(pos_str) = std::str::from_utf8(&raw_pos) else {
            return CommandResult::Error(prefixed(b"unknown position: ", &raw_pos));
        };
        if let Some(placement) = FloatingPlacement::lookup(pos_str) {
            return match ctx
                .state_mut()
                .place_floating_pane(dst_window, dst_pane, placement)
            {
                Ok(()) => CommandResult::Done,
                Err(error) => state_error_result(&error),
            };
        }
        if let Some(z_move) = ZOrderMove::lookup(pos_str) {
            return match ctx
                .state_mut()
                .reorder_floating_pane(dst_window, dst_pane, z_move)
            {
                Ok(()) => CommandResult::Done,
                Err(error) => state_error_result(&error),
            };
        }
        return CommandResult::Error(prefixed(b"unknown position: ", &raw_pos));
    }
    if let Some(raw_z) = ctx.flag_value(b'z').map(<[u8]>::to_vec) {
        let z = match parse_strtonum(&raw_z, 0, i64::from(u32::MAX)) {
            Ok(v) => u32::try_from(v).expect("z-index fits u32"),
            Err(err) => return CommandResult::Error(prefixed(b"z-index ", err.as_bytes())),
        };
        return match ctx
            .state_mut()
            .set_floating_z_index(dst_window, dst_pane, z)
        {
            Ok(()) => CommandResult::Done,
            Err(error) => state_error_result(&error),
        };
    }
    let spec = match parse_floating_move_spec(ctx, dst_session, dst_link, dst_window, dst_pane) {
        Ok(spec) => spec,
        Err(err) => return err,
    };
    match ctx
        .state_mut()
        .move_floating_pane(dst_window, dst_pane, spec)
    {
        Ok(()) => CommandResult::Done,
        Err(error) => state_error_result(&error),
    }
}

fn parse_floating_move_spec(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    pane: PaneId,
) -> Result<FloatingMoveSpec, CommandResult> {
    let (win_width, win_height) = {
        let win = ctx.state().window(window).expect("window exists");
        (win.width, win.height)
    };
    let target =
        FormatTarget::from_defaults(ctx.state(), Some(session), Some(link_index), Some(pane))
            .with_client(ctx.target_client());
    let x = if let Some(raw) = ctx.flag_value(b'X').map(<[u8]>::to_vec) {
        let val = parse_percentage_and_expand(
            ctx,
            &raw,
            -i64::from(win_width),
            i64::from(win_width),
            win_width,
            target,
            b"position ",
        )?;
        Some(PositionSpec::Cells(i32::try_from(val).expect("x fits i32")))
    } else {
        None
    };
    let y = if let Some(raw) = ctx.flag_value(b'Y').map(<[u8]>::to_vec) {
        let val = parse_percentage_and_expand(
            ctx,
            &raw,
            -i64::from(win_height),
            i64::from(win_height),
            win_height,
            target,
            b"position ",
        )?;
        Some(PositionSpec::Cells(i32::try_from(val).expect("y fits i32")))
    } else {
        None
    };
    let mut dx = 0_i32;
    let mut dy = 0_i32;
    for &flag in b"UDLR" {
        if !ctx.has_flag(flag) {
            continue;
        }
        let raw = ctx.flag_value(flag).unwrap_or(b"1");
        let adjust = parse_strtonum(raw, i64::from(i32::MIN), i64::from(i32::MAX))
            .map_err(|err| CommandResult::Error(prefixed(b"offset ", err.as_bytes())))?;
        let delta = i32::try_from(adjust).expect("offset fits i32");
        match flag {
            b'U' => dy = dy.saturating_sub(delta),
            b'D' => dy = dy.saturating_add(delta),
            b'L' => dx = dx.saturating_sub(delta),
            _ => dx = dx.saturating_add(delta),
        }
    }
    Ok(FloatingMoveSpec { x, y, dx, dy })
}

fn join_or_move_ordinary_room(
    ctx: &CommandContext<'_>,
    src_window: WindowId,
    dst_window: WindowId,
    old_sizes: &[(PaneId, u32, u32)],
) -> u32 {
    let mut total = u32::try_from(old_sizes.len()).unwrap_or(u32::MAX);
    let dst_layout = clients::window_layout_change_room(ctx.stores(), dst_window);
    let dst_zoomed = u32::from(ctx.state().window_zoomed_pane(dst_window).is_some());
    total = total.saturating_add(dst_layout.saturating_mul(1u32.saturating_add(dst_zoomed)));
    let unguarded = clients::control_clients(ctx.stores());
    total = total.saturating_add(unguarded);
    if src_window != dst_window {
        let src_layout = clients::window_layout_change_room(ctx.stores(), src_window);
        let src_zoomed = u32::from(ctx.state().window_zoomed_pane(src_window).is_some());
        let emptying = ctx
            .state()
            .window(src_window)
            .is_some_and(|w| w.pane_count == 1);
        if emptying {
            total = total
                .saturating_add(src_layout.saturating_mul(src_zoomed))
                .saturating_add(clients::kill_window_ordinary_overhead(
                    ctx.stores(),
                    src_window,
                ));
        } else {
            total = total
                .saturating_add(src_layout.saturating_mul(1u32.saturating_add(src_zoomed)))
                .saturating_add(unguarded);
        }
    }
    total
}

fn run_join_or_move_pane(ctx: &mut CommandContext<'_>, is_move: bool) -> CommandResult {
    if is_move && has_floating_move_flag(ctx) {
        return exec_floating_move_pane(ctx);
    }
    let (dst_session, dst_link, dst_window, dst_pane) = target_pane_coords(ctx);
    let src_window = ctx.source().window.expect("resolved source has window");
    let src_pane = ctx.source().pane.expect("resolved source has pane");
    if ctx.state().window_modal_pane(src_window) == Some(src_pane)
        || ctx.state().window_modal_pane(dst_window) == Some(dst_pane)
    {
        return CommandResult::Error(b"pane is modal".to_vec());
    }
    let mut old_sizes = collect_pane_sizes(ctx, src_window);
    if dst_window != src_window {
        old_sizes.extend(collect_pane_sizes(ctx, dst_window));
    }
    let emptying_src = src_window != dst_window
        && ctx
            .state()
            .window(src_window)
            .is_some_and(|w| w.pane_count == 1);
    let exit_room = if emptying_src {
        let emptied = window_commands::sessions_emptied_by_window(ctx, src_window);
        crate::clients::sessions_clients_exit_room(ctx.stores(), &emptied, ctx.guard_client())
    } else {
        crate::clients::ClientExitRoom::default()
    };
    let req_need = join_or_move_ordinary_room(ctx, src_window, dst_window, &old_sizes)
        .saturating_add(exit_room.ordinary);
    if !ctx.has_output_room(req_need) || !ctx.has_client_end_room(exit_room.client_end) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if ctx.state_mut().unzoom_window(dst_window).unwrap_or(false) {
        flush_notes(ctx);
    }
    if ctx.state_mut().unzoom_window(src_window).unwrap_or(false) {
        flush_notes(ctx);
    }
    finish_join_or_move_after_unzoom(
        ctx,
        src_window,
        src_pane,
        dst_session,
        dst_link,
        dst_window,
        dst_pane,
        &old_sizes,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "resumes join-pane or move-pane after unzooming windows"
)]
fn finish_join_or_move_after_unzoom(
    ctx: &mut CommandContext<'_>,
    src_window: WindowId,
    src_pane: PaneId,
    dst_session: SessionId,
    dst_link: u32,
    dst_window: WindowId,
    dst_pane: PaneId,
    old_sizes: &[(PaneId, u32, u32)],
) -> CommandResult {
    if src_pane == dst_pane {
        return finish_same_pane_join(ctx, src_window, src_pane, old_sizes);
    }
    if ctx.state().pane_is_floating(dst_window, dst_pane) {
        emit_collected_resizes(ctx, old_sizes);
        return CommandResult::Error(b"size or position can't split a floating pane".to_vec());
    }
    let spec = match build_join_spec(
        ctx,
        src_window,
        src_pane,
        dst_session,
        dst_link,
        dst_window,
        dst_pane,
    ) {
        Ok(spec) => spec,
        Err(CommandResult::NeedFacts { queries, trace, .. }) => {
            emit_collected_resizes(ctx, old_sizes);
            return CommandResult::NeedFacts {
                queries,
                resume: Some(Box::new(move |ctx| {
                    let mut fresh_sizes = collect_pane_sizes(ctx, src_window);
                    if dst_window != src_window {
                        fresh_sizes.extend(collect_pane_sizes(ctx, dst_window));
                    }
                    finish_join_or_move_after_unzoom(
                        ctx,
                        src_window,
                        src_pane,
                        dst_session,
                        dst_link,
                        dst_window,
                        dst_pane,
                        &fresh_sizes,
                    )
                })),
                trace,
            };
        }
        Err(result) => {
            emit_collected_resizes(ctx, old_sizes);
            return result;
        }
    };
    commit_join_pane(ctx, spec, old_sizes)
}

fn commit_join_pane(
    ctx: &mut CommandContext<'_>,
    spec: JoinPaneSpec,
    old_sizes: &[(PaneId, u32, u32)],
) -> CommandResult {
    let mut src_sessions = Vec::new();
    ctx.state()
        .collect_window_sessions(spec.src_window, &mut src_sessions);
    let dst_active_before = ctx
        .state()
        .window(spec.dst_window)
        .map(|window| window.active_pane);
    let pending = match ctx.state_mut().begin_join_pane(spec) {
        Ok(pending) => pending,
        Err(err) => {
            if let Some(fix) = err.fix {
                ctx.record_difference(fix.id());
            }
            emit_collected_resizes(ctx, old_sizes);
            return map_split_state_error(&err.error, b"size or position ");
        }
    };
    flush_notes(ctx);
    let outcome = ctx.state_mut().finish_join_pane(pending);
    if let Some(fix) = outcome.fix {
        ctx.record_difference(fix.id());
    }
    flush_notes(ctx);
    let mut ended_priors = Vec::new();
    let mut ended_clients = Vec::new();
    if outcome.destroyed_src_window {
        window_commands::dispose_sessions_for_emptied_window(
            ctx,
            spec.src_window,
            &mut ended_priors,
        );
        ctx.state_mut()
            .finish_destroy_emptied_window(spec.src_window);
        window_commands::renumber_sessions_or_groups_if_enabled(ctx, &src_sessions);
    }
    let (stores, output, next_request_id) = ctx.client_parts();
    drop(
        stores
            .state
            .set_window_reserve_pane(spec.dst_window, dst_active_before),
    );
    clients::recalculate_sizes_now(stores, output, next_request_id, false);
    drop(stores.state.set_window_reserve_pane(spec.dst_window, None));
    clients::flush_control_notifications(stores, output, next_request_id);
    if !ended_priors.is_empty() {
        clients::apply_deferred_resizes(stores, output, next_request_id);
        clients::flush_control_notifications(stores, output, next_request_id);
    }
    if outcome.destroyed_src_window {
        ctx.state_mut()
            .record_window_layout_changed(spec.dst_window);
        flush_notes(ctx);
    }
    window_commands::finish_exiting_clients(ctx, &ended_priors, &mut ended_clients);
    ctx.sync_stores();
    emit_collected_resizes(ctx, old_sizes);
    window_commands::emit_ended_clients(ctx, &ended_clients);
    CommandResult::Done
}

fn finish_same_pane_join(
    ctx: &mut CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
    old_sizes: &[(PaneId, u32, u32)],
) -> CommandResult {
    if !ctx.state().pane_is_floating(window, pane) {
        emit_collected_resizes(ctx, old_sizes);
        return CommandResult::Error(b"source and target panes must be different".to_vec());
    }
    let detach = detach_mode(ctx.has_flag(b'd'));
    match ctx.state_mut().retile_pane(window, pane, detach) {
        Ok(outcome) => {
            if let Some(fix) = outcome.fix {
                ctx.record_difference(fix.id());
            }
            emit_collected_resizes(ctx, old_sizes);
            CommandResult::Done
        }
        Err(err) => {
            if let Some(fix) = err.fix {
                ctx.record_difference(fix.id());
            }
            emit_collected_resizes(ctx, old_sizes);
            match err.error {
                StateError::Layout(LayoutError::WindowZoomed) => {
                    CommandResult::Error(b"can't tile a pane while window is zoomed".to_vec())
                }
                other => map_split_state_error(&other, b""),
            }
        }
    }
}

fn build_join_spec(
    ctx: &mut CommandContext<'_>,
    src_window: WindowId,
    src_pane: PaneId,
    dst_session: SessionId,
    dst_link: u32,
    dst_window: WindowId,
    dst_pane: PaneId,
) -> Result<JoinPaneSpec, CommandResult> {
    let axis = if ctx.has_flag(b'h') {
        SplitAxis::LeftRight
    } else {
        SplitAxis::TopBottom
    };
    let side = if ctx.has_flag(b'b') {
        SplitSide::Before
    } else {
        SplitSide::After
    };
    let full = ctx.has_flag(b'f');
    let requested_size = parse_tiled_split_size(
        ctx,
        dst_session,
        dst_link,
        dst_window,
        dst_pane,
        axis,
        full,
        b"size or position invalid tiled geometry ",
    )?;
    Ok(JoinPaneSpec {
        src_window,
        src_pane,
        dst_session,
        dst_link_index: dst_link,
        dst_window,
        dst_pane,
        axis,
        side,
        size: requested_size,
        full,
        detach: detach_mode(ctx.has_flag(b'd')),
    })
}

fn has_floating_move_flag(ctx: &CommandContext<'_>) -> bool {
    for flag in *b"PzXYUDLR" {
        if ctx.has_flag(flag) {
            return true;
        }
    }
    false
}

fn exec_respawn_pane(ctx: &mut CommandContext<'_>) -> CommandResult {
    let (session, link_index, _window, pane) = target_pane_coords(ctx);
    let pane_snap = ctx.state().pane(pane).expect("resolved pane exists");
    let is_live = pane_is_live(ctx, pane, pane_snap.pid);
    if !ctx.has_flag(b'k') && is_live {
        let sess_name = ctx
            .state()
            .session(session)
            .expect("session exists")
            .name
            .to_vec();
        return CommandResult::Error(format_respawn_pane_active(
            &sess_name,
            link_index,
            pane_snap.index,
        ));
    }
    let (directory, arguments, has_explicit_args) = match resolve_respawn_inputs(ctx, session, pane)
    {
        Ok(vals) => vals,
        Err(result) => return result,
    };
    if ctx.has_flag(b'E') {
        let new_cmd = has_explicit_args.then_some(arguments);
        return finish_respawn_pane_empty(ctx, pane, is_live, new_cmd, directory.as_deref());
    }
    let extra_env = match collect_and_validate_env_flags(ctx) {
        Ok(env) => env,
        Err(result) => return result,
    };
    let shell = pane_saved_shell(ctx, pane);
    let pane_size = (pane_snap.rect.width, pane_snap.rect.height);
    start_respawn_pane_with_shell(
        ctx,
        session,
        pane,
        is_live,
        pane_size,
        directory,
        arguments,
        has_explicit_args,
        &extra_env,
        shell,
    )
}

fn pane_saved_shell(ctx: &CommandContext<'_>, pane: PaneId) -> Vec<u8> {
    ctx.pane_meta(pane)
        .map(|meta| crate::clients::c_string_prefix(&meta.shell))
        .filter(|shell| !shell.is_empty())
        .map_or_else(
            || crate::commands::option_commands::FALLBACK_SHELL.to_vec(),
            <[u8]>::to_vec,
        )
}

#[expect(
    clippy::too_many_arguments,
    reason = "starts respawned pane after host default-shell check"
)]
fn start_respawn_pane_with_shell(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    pane: PaneId,
    is_live: bool,
    pane_size: (u32, u32),
    directory: Option<Vec<u8>>,
    arguments: Vec<Vec<u8>>,
    has_explicit_args: bool,
    extra_env: &[Vec<u8>],
    shell: Vec<u8>,
) -> CommandResult {
    let environment = match window_commands::build_pane_environment(
        ctx,
        Some(session),
        Some(session),
        None,
        extra_env,
        pane,
        &shell,
    ) {
        Ok(env) => env,
        Err(result) => return result,
    };
    let needed = if is_live { 2 } else { 1 };
    if !ctx.has_output_room(needed) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if is_live {
        drop(ctx.state_mut().set_pane_pid(pane, 0));
        ctx.emit_closed_panes(&[pane]);
    }
    let mode = window_commands::pane_start_mode(&arguments);
    let saved_args = has_explicit_args.then(|| arguments.clone());
    let saved_dir = directory.clone();
    CommandResult::Wait {
        request: RequestKind::StartPane {
            pane,
            arguments,
            shell,
            mode,
            directory,
            environment,
            width: pane_size.0,
            height: pane_size.1,
        },
        on_complete: Box::new(move |ctx, outcome| {
            complete_respawn_pane(ctx, outcome, pane, saved_args, saved_dir.as_deref())
        }),
    }
}

fn complete_respawn_pane(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    pane: PaneId,
    saved_args: Option<Vec<Vec<u8>>>,
    saved_dir: Option<&[u8]>,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::Started { pid } => {
            if ctx.state().pane(pane).is_none() {
                return state_error_result(&StateError::PaneNotFound { id: pane });
            }
            if !ctx.has_output_room(0) {
                return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            }
            if let Err(error) = ctx.state_mut().set_pane_pid(pane, pid) {
                return state_error_result(&error);
            }
            update_respawned_pane_meta(ctx, pane, false, saved_args, saved_dir)
        }
        CompletionOutcome::Failed { reason } => {
            CommandResult::Error(prefixed(b"respawn pane failed: ", reason))
        }
        CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            CommandResult::Error(b"unexpected completion for pane start".to_vec())
        }
    }
}

fn finish_respawn_pane_empty(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    is_live: bool,
    new_cmd: Option<Vec<Vec<u8>>>,
    directory: Option<&[u8]>,
) -> CommandResult {
    if is_live && !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if let Err(error) = ctx.state_mut().set_pane_pid(pane, 0) {
        return state_error_result(&error);
    }
    if is_live {
        ctx.emit_closed_panes(&[pane]);
    }
    update_respawned_pane_meta(ctx, pane, true, new_cmd, directory)
}

fn exec_respawn_window(ctx: &mut CommandContext<'_>) -> CommandResult {
    let (session, link_index, window) = target_window_coords(ctx);
    if let Some(err) = check_respawn_window_active(ctx, session, link_index, window) {
        return err;
    }
    let first_pane = ctx
        .state()
        .window_first_pane(window)
        .expect("window has at least one pane");
    let (win_width, win_height, pane_count) = {
        let win = ctx.state().window(window).expect("window exists");
        (win.width, win.height, win.pane_count)
    };
    let first_snap = ctx.state().pane(first_pane).expect("first pane exists");
    let first_was_live = pane_is_live(ctx, first_pane, first_snap.pid);
    let (directory, arguments, has_explicit_args) =
        match resolve_respawn_inputs(ctx, session, first_pane) {
            Ok(vals) => vals,
            Err(result) => return result,
        };
    if ctx.has_flag(b'E') {
        let new_cmd = has_explicit_args.then_some(arguments);
        return finish_respawn_window_empty(
            ctx,
            session,
            link_index,
            window,
            first_pane,
            first_was_live,
            first_snap.rect.width,
            first_snap.rect.height,
            pane_count,
            new_cmd,
            directory.as_deref(),
        );
    }
    let extra_env = match collect_and_validate_env_flags(ctx) {
        Ok(env) => env,
        Err(result) => return result,
    };
    let shell = pane_saved_shell(ctx, first_pane);
    let old_first_size = (first_snap.rect.width, first_snap.rect.height);
    let win_size = (win_width, win_height);
    start_respawn_window_with_shell(
        ctx,
        session,
        link_index,
        window,
        first_pane,
        first_was_live,
        pane_count,
        old_first_size,
        win_size,
        arguments,
        has_explicit_args,
        directory,
        &extra_env,
        shell,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "prepares window respawn environment after host default-shell check"
)]
fn start_respawn_window_with_shell(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    first_pane: PaneId,
    first_was_live: bool,
    pane_count: u32,
    old_first_size: (u32, u32),
    win_size: (u32, u32),
    arguments: Vec<Vec<u8>>,
    has_explicit_args: bool,
    directory: Option<Vec<u8>>,
    extra_env: &[Vec<u8>],
    shell: Vec<u8>,
) -> CommandResult {
    let environment = match window_commands::build_pane_environment(
        ctx,
        Some(session),
        Some(session),
        None,
        extra_env,
        first_pane,
        &shell,
    ) {
        Ok(env) => env,
        Err(result) => return result,
    };
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    let zoomed = u32::from(ctx.state().window_zoomed_pane(window).is_some());
    let respawn_need = pane_count
        .saturating_add(2)
        .saturating_add(layout_notes.saturating_mul(1u32.saturating_add(zoomed)))
        .saturating_add(clients::control_clients(ctx.stores()));
    if !ctx.has_output_room(respawn_need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    start_respawn_window(
        ctx,
        session,
        link_index,
        window,
        first_pane,
        first_was_live,
        old_first_size,
        win_size,
        arguments,
        has_explicit_args,
        directory,
        environment,
        shell,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "commits window collapse and requests respawn pane start"
)]
fn start_respawn_window(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    first_pane: PaneId,
    first_was_live: bool,
    old_first_size: (u32, u32),
    win_size: (u32, u32),
    arguments: Vec<Vec<u8>>,
    has_explicit_args: bool,
    directory: Option<Vec<u8>>,
    environment: Vec<(Vec<u8>, Vec<u8>)>,
    shell: Vec<u8>,
) -> CommandResult {
    let mut closed = Vec::new();
    if let Err(error) =
        ctx.state_mut()
            .commit_respawn_window(session, link_index, window, 0, &mut closed)
    {
        return state_error_result(&error);
    }
    ctx.sync_stores();
    ctx.emit_closed_panes(&closed);
    emit_single_pane_resize_if_changed(ctx, first_pane, old_first_size.0, old_first_size.1);
    if first_was_live {
        ctx.emit_closed_panes(&[first_pane]);
    }
    let mode = window_commands::pane_start_mode(&arguments);
    let saved_args = has_explicit_args.then(|| arguments.clone());
    let saved_dir = directory.clone();
    CommandResult::Wait {
        request: RequestKind::StartPane {
            pane: first_pane,
            arguments,
            shell,
            mode,
            directory,
            environment,
            width: win_size.0,
            height: win_size.1,
        },
        on_complete: Box::new(move |ctx, outcome| {
            complete_respawn_window(ctx, outcome, first_pane, saved_args, saved_dir.as_deref())
        }),
    }
}

fn target_window_coords(ctx: &CommandContext<'_>) -> (SessionId, u32, WindowId) {
    (
        ctx.target()
            .session
            .expect("resolved window target has session"),
        ctx.target()
            .link
            .expect("resolved window target has link")
            .index,
        ctx.target()
            .window
            .expect("resolved window target has window"),
    )
}

fn complete_respawn_window(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    first_pane: PaneId,
    saved_args: Option<Vec<Vec<u8>>>,
    saved_dir: Option<&[u8]>,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::Started { pid } => {
            if ctx.state().pane(first_pane).is_none() {
                return state_error_result(&StateError::PaneNotFound { id: first_pane });
            }
            if !ctx.has_output_room(0) {
                return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            }
            if let Err(error) = ctx.state_mut().set_pane_pid(first_pane, pid) {
                return state_error_result(&error);
            }
            update_respawned_pane_meta(ctx, first_pane, false, saved_args, saved_dir)
        }
        CompletionOutcome::Failed { reason } => {
            CommandResult::Error(prefixed(b"respawn window failed: ", reason))
        }
        CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileRead { .. }
        | CompletionOutcome::FileWritten
        | CompletionOutcome::GlobMatched { .. }
        | CompletionOutcome::CopyModeDone { .. }
        | CompletionOutcome::PaneCaptured { .. }
        | CompletionOutcome::PaneHistoryCleared
        | CompletionOutcome::PaneHistoryTrimmed
        | CompletionOutcome::PipeOpened { .. }
        | CompletionOutcome::PaneInputFinished
        | CompletionOutcome::PaneFacts { .. }
        | CompletionOutcome::PopupOpened
        | CompletionOutcome::TempFileCreated { .. }
        | CompletionOutcome::AccountResolved { .. }
        | CompletionOutcome::AccountNamesResolved { .. }
        | CompletionOutcome::TerminalsReport { .. }
        | CompletionOutcome::JobsReport { .. }
        | CompletionOutcome::ExecutableChecked { .. } => {
            CommandResult::Error(b"unexpected completion for pane start".to_vec())
        }
    }
}

fn check_respawn_window_active(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
) -> Option<CommandResult> {
    if ctx.has_flag(b'k') {
        return None;
    }
    let panes = ctx.collect_window_panes_scratch(window);
    let any_live = panes.iter().any(|&pane_id| {
        ctx.state()
            .pane(pane_id)
            .is_some_and(|snap| pane_is_live(ctx, pane_id, snap.pid))
    });
    if !any_live {
        return None;
    }
    let sess_name = ctx
        .state()
        .session(session)
        .expect("session exists")
        .name
        .to_vec();
    Some(CommandResult::Error(format_respawn_window_active(
        &sess_name, link_index,
    )))
}

#[expect(
    clippy::too_many_arguments,
    reason = "commits an empty respawn-window operation and emits close/resize requests"
)]
fn finish_respawn_window_empty(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    first_pane: PaneId,
    first_was_live: bool,
    old_width: u32,
    old_height: u32,
    pane_count: u32,
    new_cmd: Option<Vec<Vec<u8>>>,
    directory: Option<&[u8]>,
) -> CommandResult {
    let layout_notes = clients::window_layout_change_room(ctx.stores(), window);
    let zoomed = u32::from(ctx.state().window_zoomed_pane(window).is_some());
    let respawn_need = pane_count
        .saturating_add(2)
        .saturating_add(layout_notes.saturating_mul(1u32.saturating_add(zoomed)))
        .saturating_add(clients::control_clients(ctx.stores()));
    if !ctx.has_output_room(respawn_need) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let mut closed = Vec::new();
    if let Err(error) =
        ctx.state_mut()
            .commit_respawn_window(session, link_index, window, 0, &mut closed)
    {
        return state_error_result(&error);
    }
    ctx.sync_stores();
    ctx.emit_closed_panes(&closed);
    emit_single_pane_resize_if_changed(ctx, first_pane, old_width, old_height);
    if first_was_live {
        ctx.emit_closed_panes(&[first_pane]);
    }
    update_respawned_pane_meta(ctx, first_pane, true, new_cmd, directory)
}

fn resolve_respawn_inputs(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    pane: PaneId,
) -> Result<(Option<Vec<u8>>, Vec<Vec<u8>>, bool), CommandResult> {
    let existing_path = ctx
        .pane_meta(pane)
        .map(|meta| meta.start_path.clone())
        .unwrap_or_default();
    let fallback_dir = (!existing_path.is_empty()).then_some(existing_path.as_slice());
    let directory = resolve_spawn_directory(ctx, session, fallback_dir)?;
    let raw_args = ctx.positional_texts();
    let has_explicit = !raw_args.is_empty();
    let existing_cmd = ctx
        .pane_meta(pane)
        .map(|meta| meta.start_command.clone())
        .unwrap_or_default();
    let arguments = resolve_spawn_arguments(ctx, session, raw_args, &existing_cmd);
    Ok((directory, arguments, has_explicit))
}

fn update_respawned_pane_meta(
    ctx: &mut CommandContext<'_>,
    pane: PaneId,
    empty: bool,
    start_command: Option<Vec<Vec<u8>>>,
    directory: Option<&[u8]>,
) -> CommandResult {
    if empty && let Err(error) = ctx.state_mut().clear_pane_tty(pane) {
        return state_error_result(&error);
    }
    if let Some(meta) = ctx.pane_meta_mut(pane) {
        if empty {
            meta.current_pid = 0;
            meta.tty.clear();
        }
        meta.dead_status = None;
        meta.dead_time_sec = None;
        meta.empty = empty;
        meta.cursor.visible = !empty;
        meta.scroll_region = None;
        meta.tabs = None;
        meta.output.unseen_changes = false;
        if let Some(cmd) = start_command {
            meta.start_command = cmd;
        }
        if let Some(dir) = directory
            && let Err(msg) = PaneMeta::set_bounded(&mut meta.start_path, dir)
        {
            return CommandResult::Error(msg);
        }
    }
    CommandResult::Done
}

fn pane_is_live(ctx: &CommandContext<'_>, pane: PaneId, pid: u32) -> bool {
    let dead = ctx
        .pane_meta(pane)
        .is_some_and(|meta| meta.dead_status.is_some() || meta.empty);
    pid != 0 && !dead
}

fn format_respawn_pane_active(session: &[u8], link_index: u32, pane_index: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(session.len() + 48);
    out.extend_from_slice(b"respawn pane failed: pane ");
    out.extend_from_slice(session);
    out.extend_from_slice(format!(":{link_index}.{pane_index} still active").as_bytes());
    out
}

fn format_respawn_window_active(session: &[u8], link_index: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(session.len() + 48);
    out.extend_from_slice(b"respawn window failed: window ");
    out.extend_from_slice(session);
    out.extend_from_slice(format!(":{link_index} still active").as_bytes());
    out
}

#[expect(
    clippy::too_many_arguments,
    reason = "parses tiled split -l/-p size against window or pane geometry"
)]
fn parse_tiled_split_size(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    link_index: u32,
    window: WindowId,
    pane: PaneId,
    axis: SplitAxis,
    full: bool,
    err_prefix: &[u8],
) -> Result<Option<SizeSpec>, CommandResult> {
    if !ctx.has_flag(b'l') && !ctx.has_flag(b'p') {
        return Ok(None);
    }
    let curval = if full {
        let w = ctx.state().window(window).expect("window exists");
        match axis {
            SplitAxis::LeftRight => w.width,
            SplitAxis::TopBottom => w.height,
        }
    } else {
        let (pw, ph) = effective_pane_dimensions(ctx, window, pane);
        match axis {
            SplitAxis::LeftRight => pw,
            SplitAxis::TopBottom => ph,
        }
    };
    let target =
        FormatTarget::from_defaults(ctx.state(), Some(session), Some(link_index), Some(pane))
            .with_client(ctx.target_client());
    if let Some(raw_l) = ctx.flag_value(b'l').map(<[u8]>::to_vec) {
        let val = parse_percentage_and_expand(
            ctx,
            &raw_l,
            0,
            i64::from(i32::MAX),
            curval,
            target,
            err_prefix,
        )?;
        let cells = u32::try_from(val).expect("size fits in u32");
        return Ok(Some(SizeSpec::Cells(cells)));
    }
    if let Some(raw_p) = ctx.flag_value(b'p').map(<[u8]>::to_vec) {
        let expanded = ctx
            .expand_format(&raw_p, target)
            .map_err(expand_error_result)?;
        let pct = parse_strtonum(&expanded, 0, 100)
            .map_err(|err| CommandResult::Error(prefixed(err_prefix, err.as_bytes())))?;
        let cells = i64::from(curval).saturating_mul(pct) / 100;
        let val = u32::try_from(cells).expect("percent size fits in u32");
        return Ok(Some(SizeSpec::Cells(val)));
    }
    Ok(None)
}

fn effective_pane_dimensions(
    ctx: &CommandContext<'_>,
    window: WindowId,
    pane: PaneId,
) -> (u32, u32) {
    let win = ctx.state().window(window).expect("window exists");
    let border_status = ctx
        .state()
        .window_border_status(window)
        .unwrap_or(BorderStatus::Off);
    let detail = ctx.state().pane_detail(pane).expect("pane exists");
    let mut rect = detail.raw;
    if !detail.flags.contains(PaneFlags::FLOATING) {
        let on_top = border_status == BorderStatus::Top && rect.y == 0;
        let on_bottom = border_status == BorderStatus::Bottom
            && i64::from(rect.y) + i64::from(rect.height) == i64::from(win.height);
        if (on_top || on_bottom) && rect.height > 1 {
            rect.height -= 1;
        }
    }
    (rect.width, rect.height)
}

fn parse_percentage_and_expand(
    ctx: &mut CommandContext<'_>,
    raw: &[u8],
    minval: i64,
    maxval: i64,
    curval: u32,
    target: FormatTarget<'_>,
    err_prefix: &[u8],
) -> Result<i64, CommandResult> {
    if let Some(raw_prefix) = raw.strip_suffix(b"%") {
        let expanded = ctx
            .expand_format(raw_prefix, target)
            .map_err(expand_error_result)?;
        let pct = parse_strtonum(&expanded, 0, 1_000)
            .map_err(|err| CommandResult::Error(prefixed(err_prefix, err.as_bytes())))?;
        let value = i64::from(curval).saturating_mul(pct) / 100;
        if value < minval {
            return Err(CommandResult::Error(prefixed(err_prefix, b"too small")));
        }
        if value > maxval {
            return Err(CommandResult::Error(prefixed(err_prefix, b"too large")));
        }
        return Ok(value);
    }
    let expanded = ctx
        .expand_format(raw, target)
        .map_err(expand_error_result)?;
    parse_strtonum(&expanded, minval, maxval)
        .map_err(|err| CommandResult::Error(prefixed(err_prefix, err.as_bytes())))
}

pub(crate) fn parse_percentage(
    raw: &[u8],
    minval: i64,
    maxval: i64,
    curval: u32,
) -> Result<i64, &'static [u8]> {
    if raw.is_empty() {
        return Err(b"empty");
    }
    if let Some(prefix) = raw.strip_suffix(b"%") {
        let pct = parse_strtonum(prefix, 0, 1_000).map_err(StrtonumError::as_bytes)?;
        let value = i64::from(curval).saturating_mul(pct) / 100;
        if value < minval {
            return Err(b"too small");
        }
        if value > maxval {
            return Err(b"too large");
        }
        return Ok(value);
    }
    parse_strtonum(raw, minval, maxval).map_err(StrtonumError::as_bytes)
}

fn resolve_spawn_directory(
    ctx: &mut CommandContext<'_>,
    session: SessionId,
    fallback: Option<&[u8]>,
) -> Result<Option<Vec<u8>>, CommandResult> {
    if let Some(raw_cwd) = ctx.flag_value(b'c').map(<[u8]>::to_vec) {
        let target = FormatTarget::from_defaults(ctx.state(), Some(session), None, None)
            .with_client(ctx.target_client());
        let expanded = ctx
            .expand_format(&raw_cwd, target)
            .map_err(expand_error_result)?;
        let base = window_commands::resolve_server_client_cwd(ctx, Some(session));
        return Ok(Some(window_commands::join_relative_dir(
            ctx.stores().paths,
            &expanded,
            &base,
        )));
    }
    if let Some(dir) = fallback {
        return Ok(Some(dir.to_vec()));
    }
    let cwd = window_commands::resolve_server_client_cwd(ctx, Some(session));
    Ok((!cwd.is_empty()).then_some(cwd))
}

fn resolve_spawn_arguments(
    ctx: &CommandContext<'_>,
    session: SessionId,
    positionals: Vec<Vec<u8>>,
    fallback: &[Vec<u8>],
) -> Vec<Vec<u8>> {
    if !positionals.is_empty() {
        return positionals;
    }
    if !fallback.is_empty() {
        return fallback.to_vec();
    }
    if let Some((_, entry)) = ctx.options().get(
        Node::Session(OptSessionId(session.raw())),
        b"default-command",
    ) {
        let mut cmd = Vec::new();
        let _ = entry.format_into(None, false, &mut cmd);
        if !cmd.is_empty() {
            return vec![cmd];
        }
    }
    Vec::new()
}

fn collect_and_validate_env_flags(ctx: &CommandContext<'_>) -> Result<Vec<Vec<u8>>, CommandResult> {
    let mut env =
        Environment::try_new(ctx.environment().limits()).expect("environment limits valid");
    let mut out = Vec::new();
    for assignment in ctx.flag_values(b'e') {
        env.put(assignment, Visibility::Visible)
            .map_err(|err| CommandResult::Error(err.to_string().into_bytes()))?;
        out.push(assignment.clone());
    }
    Ok(out)
}

fn map_split_state_error(error: &StateError, prefix: &[u8]) -> CommandResult {
    match error {
        StateError::Layout(LayoutError::NoSpace) => {
            CommandResult::Error(prefixed(prefix, b"no space for a new pane"))
        }
        StateError::Layout(LayoutError::AlreadyFloating) => {
            CommandResult::Error(prefixed(prefix, b"can't split a floating pane"))
        }
        StateError::Layout(LayoutError::ModalPaneExists) => {
            CommandResult::Error(prefixed(prefix, b"window already has a modal pane"))
        }
        StateError::Layout(LayoutError::InvalidPosition) => {
            CommandResult::Error(prefixed(prefix, b"position invalid"))
        }
        StateError::Layout(LayoutError::InvalidSize) => {
            CommandResult::Error(prefixed(prefix, b"invalid width"))
        }
        other => state_error_result(other),
    }
}

fn emit_collected_resizes(ctx: &mut CommandContext<'_>, old_sizes: &[(PaneId, u32, u32)]) {
    for &(pane_id, old_w, old_h) in old_sizes {
        emit_single_pane_resize_if_changed(ctx, pane_id, old_w, old_h);
    }
}

fn set_pane_str_opt(
    ctx: &mut CommandContext<'_>,
    node: Node,
    name: &[u8],
    value: &[u8],
) -> Result<(), CommandResult> {
    ctx.options_mut()
        .set_builtin_scalar(node, name, ScalarValue::String(value.to_vec()))
        .map(|_| ())
        .map_err(|err| CommandResult::Error(err.to_bytes()))
}

fn set_pane_choice_opt(
    ctx: &mut CommandContext<'_>,
    node: Node,
    name: &[u8],
    choice: u32,
) -> Result<(), CommandResult> {
    ctx.options_mut()
        .set_builtin_scalar(node, name, ScalarValue::Choice(choice))
        .map(|_| ())
        .map_err(|err| CommandResult::Error(err.to_bytes()))
}

fn format_is_true(expanded: &[u8]) -> bool {
    !expanded.is_empty() && expanded != b"0"
}

fn session_base_index(ctx: &CommandContext<'_>, session: SessionId) -> u32 {
    match ctx
        .options()
        .get(Node::Session(OptSessionId(session.raw())), b"base-index")
    {
        Some((_, entry)) => match entry.value {
            multiplexer_options::OptionValue::Scalar(ScalarValue::Number(n)) => {
                u32::try_from(n).unwrap_or(0)
            }
            _ => 0,
        },
        None => 0,
    }
}

fn window_pane_base_index(ctx: &CommandContext<'_>, window: WindowId) -> u32 {
    match ctx
        .options()
        .get(Node::Window(OptWindowId(window.raw())), b"pane-base-index")
    {
        Some((_, entry)) => match entry.value {
            multiplexer_options::OptionValue::Scalar(ScalarValue::Number(n)) => {
                u32::try_from(n).unwrap_or(0)
            }
            _ => 0,
        },
        None => ctx.state().window_pane_base_index(window).unwrap_or(0),
    }
}

fn collect_pane_sizes(ctx: &mut CommandContext<'_>, window: WindowId) -> Vec<(PaneId, u32, u32)> {
    let panes = ctx.collect_window_panes_scratch(window);
    let mut sizes = Vec::with_capacity(panes.len());
    for pane_id in panes {
        if let Some(pane) = ctx.state().pane(pane_id) {
            sizes.push((pane_id, pane.rect.width, pane.rect.height));
        }
    }
    sizes
}

fn emit_single_pane_resize_if_changed(
    ctx: &mut CommandContext<'_>,
    pane_id: PaneId,
    old_width: u32,
    old_height: u32,
) {
    let Some(pane) = ctx.state().pane(pane_id) else {
        return;
    };
    if pane.rect.width != old_width || pane.rect.height != old_height {
        let width = pane.rect.width;
        let height = pane.rect.height;
        let (_, output, next_req) = ctx.client_parts();
        crate::clients::emit_request(
            output,
            next_req,
            RequestKind::ResizePane {
                pane: pane_id,
                width,
                height,
            },
        );
    }
}

fn classify_v1_layout_error(raw: &[u8], window_panes: u32) -> Vec<u8> {
    let c_prefix = match raw.iter().position(|&b| b == 0) {
        Some(pos) => &raw[..pos],
        None => raw,
    };
    let mut trimmed = c_prefix;
    while let Some(&b) = trimmed.first() {
        if matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
            trimmed = &trimmed[1..];
        } else {
            break;
        }
    }
    if is_json_layout_bytes(trimmed) {
        return b"invalid layout json".to_vec();
    }
    if trimmed.len() < 5 || trimmed[4] != b',' {
        return b"malformed layout header".to_vec();
    }
    let Some(expected_sum) = scan_v1_hex_u16(&trimmed[..4]) else {
        return b"malformed layout header".to_vec();
    };
    let body = &trimmed[5..];
    if v1_checksum(body) != expected_sum {
        return b"invalid layout checksum".to_vec();
    }
    match scan_v1_pane_count(body) {
        V1Scan::Invalid => b"invalid layout".to_vec(),
        V1Scan::Trailing => b"trailing data".to_vec(),
        V1Scan::Count(cells) if window_panes > cells => {
            format!("have {window_panes} panes but need {cells}").into_bytes()
        }
        V1Scan::Count(_) => b"size mismatch after applying layout".to_vec(),
    }
}

enum V1Scan {
    Invalid,
    Trailing,
    Count(u32),
}

fn v1_checksum(body: &[u8]) -> u16 {
    let mut sum = 0_u16;
    for &byte in body {
        sum = sum.rotate_right(1).wrapping_add(u16::from(byte));
    }
    sum
}

fn scan_v1_hex_u16(header: &[u8]) -> Option<u16> {
    let (neg, mut rest) = match header.first().copied() {
        Some(b'-') => (true, &header[1..]),
        Some(b'+') => (false, &header[1..]),
        _ => (false, header),
    };
    if rest.len() >= 2 && rest[0] == b'0' && (rest[1] == b'x' || rest[1] == b'X') {
        rest = &rest[2..];
    }
    if rest.is_empty() {
        return None;
    }
    let mut val = 0_u16;
    for &byte in rest {
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => return None,
        };
        val = val.wrapping_mul(16).wrapping_add(u16::from(digit));
    }
    Some(if neg { 0_u16.wrapping_sub(val) } else { val })
}

fn scan_v1_pane_count(body: &[u8]) -> V1Scan {
    let mut cursor = body;
    let mut closes: Vec<u8> = Vec::new();
    let mut leaves = 0_u32;
    loop {
        let Some(rest) = skip_v1_dims(cursor) else {
            return V1Scan::Invalid;
        };
        let Some((&tag, after_tag)) = rest.split_first() else {
            return V1Scan::Invalid;
        };
        match tag {
            b'{' | b'[' => {
                if closes.len() >= LAYOUT_DEPTH_MAX {
                    return V1Scan::Invalid;
                }
                closes.push(if tag == b'{' { b'}' } else { b']' });
                cursor = after_tag;
            }
            b',' => {
                let Some(mut tail) = skip_v1_digits(after_tag, true) else {
                    return V1Scan::Invalid;
                };
                leaves = leaves.saturating_add(1);
                loop {
                    let Some(&expected_close) = closes.last() else {
                        return if tail.is_empty() {
                            V1Scan::Count(leaves)
                        } else {
                            V1Scan::Trailing
                        };
                    };
                    let Some((&sep, rest_after)) = tail.split_first() else {
                        return V1Scan::Invalid;
                    };
                    if sep == b',' {
                        cursor = rest_after;
                        break;
                    }
                    if sep == expected_close {
                        closes.pop();
                        tail = rest_after;
                        continue;
                    }
                    return V1Scan::Invalid;
                }
            }
            _ => return V1Scan::Invalid,
        }
    }
}

fn skip_v1_dims(input: &[u8]) -> Option<&[u8]> {
    let rest = skip_v1_digits(input, false)?;
    let rest = rest.strip_prefix(b"x")?;
    let rest = skip_v1_digits(rest, false)?;
    let rest = rest.strip_prefix(b",")?;
    let rest = skip_v1_digits(rest, false)?;
    let rest = rest.strip_prefix(b",")?;
    skip_v1_digits(rest, false)
}

fn skip_v1_digits(input: &[u8], allow_long: bool) -> Option<&[u8]> {
    let count = input.iter().take_while(|b| b.is_ascii_digit()).count();
    if count == 0 || (!allow_long && count > 5) {
        return None;
    }
    Some(&input[count..])
}
