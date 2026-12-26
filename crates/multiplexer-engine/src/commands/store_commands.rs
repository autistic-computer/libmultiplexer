use std::cmp::Ordering;

use multiplexer_lang::CommandKind;
use multiplexer_options::{Node, OptionStore, OptionValue, ScalarValue};
use multiplexer_state::{
    ClientId,
    buffers::{
        self, AppendMode, BracketMode, BracketedPaste, BufferLimit, CommandError as BufferError,
        DeleteAfterPaste, Event as BufferEvent, FileReadOutcome, PaneInput, PaneState,
        PasteEncoding, PasteRequest, SetRequest as BufferSetRequest, SortOrder,
    },
    environment::{
        ResolvedTarget, ScopeChoice, SessionKey, SetAction, SetRequest as EnvSetRequest,
        ShowFormat, ShowRequest as EnvShowRequest, Visibility,
    },
    keys::BracketedPasteMode,
};

use crate::{
    commands::{expand_error_result, merge_needed_queries},
    context::{CommandContext, CommandResult},
    expand::ExpandError,
    io::{
        ClientKind, CompletionOutcome, FileWriteMode, OUTPUT_REQUEST_LIMIT_MESSAGE, PaneFactQuery,
        RequestKind, TerminalFeatures,
    },
    table::CommandRegistration,
    variables::FormatTarget,
};

const LIST_BUFFERS_TEMPLATE: &[u8] = b"#{buffer_name}: #{buffer_size} bytes: \"#{buffer_sample}\"";
const MS_PER_SECOND: u64 = 1_000;
const QUIRK_SHOW_BUFFER_NO_CLIENT: &str = "server.show-buffer-no-client";

pub(crate) const COMMANDS: &[CommandRegistration] = &[
    CommandRegistration {
        kind: CommandKind::DeleteBuffer,
        check_supported: None,
        handler: exec_delete_buffer,
    },
    CommandRegistration {
        kind: CommandKind::ListBuffers,
        check_supported: None,
        handler: exec_list_buffers,
    },
    CommandRegistration {
        kind: CommandKind::LoadBuffer,
        check_supported: None,
        handler: exec_load_buffer,
    },
    CommandRegistration {
        kind: CommandKind::PasteBuffer,
        check_supported: None,
        handler: exec_paste_buffer,
    },
    CommandRegistration {
        kind: CommandKind::SaveBuffer,
        check_supported: None,
        handler: exec_save_buffer,
    },
    CommandRegistration {
        kind: CommandKind::SetBuffer,
        check_supported: None,
        handler: exec_set_buffer,
    },
    CommandRegistration {
        kind: CommandKind::SetEnvironment,
        check_supported: None,
        handler: exec_set_environment,
    },
    CommandRegistration {
        kind: CommandKind::ShowBuffer,
        check_supported: None,
        handler: exec_show_buffer,
    },
    CommandRegistration {
        kind: CommandKind::ShowEnvironment,
        check_supported: None,
        handler: exec_show_environment,
    },
];

struct BufferSortRow {
    name: Vec<u8>,
    order: u32,
    size: usize,
}

fn exec_delete_buffer(ctx: &mut CommandContext<'_>) -> CommandResult {
    let name = ctx.flag_value(b'b').map(<[u8]>::to_vec);
    match ctx.buffers_mut().delete_buffer(name.as_deref()) {
        Ok(events) => {
            ctx.push_buffer_events(events);
            CommandResult::Done
        }
        Err(error) => CommandResult::Error(error.to_bytes()),
    }
}

fn exec_set_buffer(ctx: &mut CommandContext<'_>) -> CommandResult {
    let name = ctx.flag_value(b'b').map(<[u8]>::to_vec);
    let rename = ctx.flag_value(b'n').map(<[u8]>::to_vec);
    let data = ctx.positional_text(0).map(std::borrow::Cow::into_owned);
    let append = if ctx.has_flag(b'a') {
        AppendMode::Append
    } else {
        AppendMode::Replace
    };
    let clip_client = if rename.is_none() && ctx.has_flag(b'w') {
        clipboard_target(ctx, ctx.target_client())
    } else {
        None
    };
    if clip_client.is_some() && !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let limit = buffer_limit(ctx.options());
    let now_sec = ctx.now_ms().div_euclid(MS_PER_SECOND);
    let outcome = ctx.buffers_mut().set_buffer(
        limit,
        now_sec,
        BufferSetRequest {
            name: name.as_deref(),
            rename: rename.as_deref(),
            data: data.as_deref(),
            append,
        },
    );
    if let Some(diff) = outcome.difference {
        ctx.record_difference(diff.quirk_id());
    }
    match outcome.result {
        Err(error) => CommandResult::Error(error.to_bytes()),
        Ok(events) => {
            if let Some(client_id) = clip_client
                && let Some(stored) = changed_buffer_data(ctx, &events)
            {
                let _ = ctx
                    .emit_request(RequestKind::SetClipboard {
                        client: Some(client_id),
                        selection: Vec::new(),
                        data: stored,
                    })
                    .expect("output room checked before set-buffer commit");
            }
            ctx.push_buffer_events(events);
            CommandResult::Done
        }
    }
}

fn exec_list_buffers(ctx: &mut CommandContext<'_>) -> CommandResult {
    let template = ctx
        .flag_value(b'F')
        .unwrap_or(LIST_BUFFERS_TEMPLATE)
        .to_vec();
    let filter = ctx.flag_value(b'f').map(<[u8]>::to_vec);
    let sort_order = match ctx.flag_value(b'O') {
        Some(raw) => match buffers::parse_sort(c_string_prefix(raw)) {
            Some(order) => Some(order),
            None => return CommandResult::Error(BufferError::InvalidSortOrder.to_bytes()),
        },
        None => None,
    };
    let reversed = ctx.has_flag(b'r');
    let mut rows: Vec<BufferSortRow> = ctx
        .buffers()
        .walk()
        .map(|buf| BufferSortRow {
            name: buf.name.to_vec(),
            order: buf.order,
            size: buf.data.len(),
        })
        .collect();
    if let Some(order) = sort_order {
        sort_buffer_rows(&mut rows, order, reversed);
    }
    let client = ctx.client();
    let mut missing_queries: Vec<PaneFactQuery> = Vec::new();
    for row in &rows {
        let target = FormatTarget::empty()
            .with_creator(client)
            .with_buffer(Some(row.name.as_slice()));
        if let Some(filter_fmt) = filter.as_deref() {
            let expanded = match ctx.expand_format(filter_fmt, target) {
                Ok(value) => value,
                Err(ExpandError::NeedFacts(queries)) => {
                    merge_needed_queries(&mut missing_queries, queries);
                    continue;
                }
                Err(error) => return expand_error_result(error),
            };
            if !format_true(&expanded) {
                continue;
            }
        }
        let line = match ctx.expand_format(&template, target) {
            Ok(line) => line,
            Err(ExpandError::NeedFacts(queries)) => {
                merge_needed_queries(&mut missing_queries, queries);
                continue;
            }
            Err(error) => return expand_error_result(error),
        };
        if missing_queries.is_empty() {
            ctx.print_line(line);
        }
    }
    if !missing_queries.is_empty() {
        return CommandResult::NeedFacts {
            queries: missing_queries,
            resume: None,
            trace: Vec::new(),
        };
    }
    CommandResult::Done
}

fn exec_show_buffer(ctx: &mut CommandContext<'_>) -> CommandResult {
    let name = ctx.flag_value(b'b');
    let data = match ctx.buffers().show_buffer(name) {
        Ok(data) => data.to_vec(),
        Err(error) => return CommandResult::Error(error.to_bytes()),
    };
    if ctx.exec_client().is_none() {
        ctx.record_difference(QUIRK_SHOW_BUFFER_NO_CLIENT);
        ctx.print_raw(data);
        return CommandResult::Done;
    }
    let Some(client_id) = ctx.client() else {
        ctx.print_raw(data);
        return CommandResult::Done;
    };
    let (Some(client), Some(meta)) = (ctx.state().client(client_id), ctx.client_meta(client_id))
    else {
        ctx.print_raw(data);
        return CommandResult::Done;
    };
    if meta.kind == ClientKind::Control {
        let text = c_string_prefix(&data);
        ctx.print_line(text.to_vec());
        return CommandResult::Done;
    }
    if let Some(session_id) = client.session {
        let active_pane = ctx
            .state()
            .session(session_id)
            .and_then(|s| ctx.state().window_link(session_id, s.current_window_index))
            .and_then(|link| ctx.state().window(link.window))
            .map(|w| w.active_pane);
        if let Some(pane) = active_pane {
            let lines = split_show_buffer_view_lines(&data);
            if let Err(err) = ctx.deliver_pane_view_lines(pane, lines) {
                return CommandResult::Error(err);
            }
        }
        return CommandResult::Done;
    }
    ctx.print_raw(data);
    CommandResult::Done
}

fn split_show_buffer_view_lines(data: &[u8]) -> Vec<Vec<u8>> {
    if data.is_empty() {
        return Vec::new();
    }
    data.split(|&byte| byte == b'\n')
        .map(|part| c_string_prefix(part).to_vec())
        .collect()
}

fn exec_paste_buffer(ctx: &mut CommandContext<'_>) -> CommandResult {
    let pane_id = ctx.target().pane.expect("resolved pane target has pane");
    let pane_state = paste_pane_state(ctx, pane_id);
    let name = ctx.flag_value(b'b').map(<[u8]>::to_vec);
    let separator = match ctx.flag_value(b's') {
        Some(sep) => sep.to_vec(),
        None if ctx.has_flag(b'r') => b"\n".to_vec(),
        None => b"\r".to_vec(),
    };
    let delete = if ctx.has_flag(b'd') {
        DeleteAfterPaste::Delete
    } else {
        DeleteAfterPaste::Keep
    };
    let encoding = if ctx.has_flag(b'S') {
        PasteEncoding::Raw
    } else {
        PasteEncoding::Safe
    };
    let bracket = if ctx.has_flag(b'p') {
        BracketMode::Bracketed
    } else {
        BracketMode::Plain
    };
    if !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let outcome = ctx.buffers_mut().paste_buffer(PasteRequest {
        name: name.as_deref(),
        delete,
        encoding,
        bracket,
        separator: &separator,
        pane: pane_state,
    });
    if let Some(diff) = outcome.difference {
        ctx.record_difference(diff.quirk_id());
    }
    match outcome.result {
        Err(error) => CommandResult::Error(error.to_bytes()),
        Ok(reply) => {
            if !reply.pane_bytes.is_empty() {
                let _ = ctx
                    .emit_request(RequestKind::WritePane {
                        pane: pane_id,
                        data: reply.pane_bytes,
                    })
                    .expect("output room checked before paste-buffer commit");
            }
            ctx.push_buffer_events(reply.events);
            CommandResult::Done
        }
    }
}

fn exec_load_buffer(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(raw_path) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"not enough arguments".to_vec());
    };
    let name = ctx.flag_value(b'b').map(<[u8]>::to_vec);
    let want_clipboard = ctx.has_flag(b'w');
    let target_client = ctx.target_client();
    let format_target = target_format(ctx);
    let expanded = match ctx.expand_format(&raw_path, format_target) {
        Ok(path) => path,
        Err(error) => return expand_error_result(error),
    };
    let path_str = c_string_prefix(&expanded);
    let resolved_path = if path_str == b"-" {
        if !allow_stdio(ctx) {
            return CommandResult::ContinueError(file_io_bytes(b"Bad file descriptor", b"-"));
        }
        b"-".to_vec()
    } else {
        resolve_file_path(ctx, path_str)
    };
    let request_path = resolved_path.clone();
    CommandResult::Wait {
        request: RequestKind::ReadFile { path: request_path },
        on_complete: Box::new(move |ctx, outcome| {
            finish_load_buffer(
                ctx,
                outcome,
                &resolved_path,
                name.as_deref(),
                want_clipboard,
                target_client,
            )
        }),
    }
}

fn finish_load_buffer(
    ctx: &mut CommandContext<'_>,
    outcome: &CompletionOutcome<'_>,
    resolved_path: &[u8],
    name: Option<&[u8]>,
    want_clipboard: bool,
    target_client: Option<ClientId>,
) -> CommandResult {
    match *outcome {
        CompletionOutcome::Failed { reason } => {
            CommandResult::ContinueError(file_io_bytes(reason, resolved_path))
        }
        CompletionOutcome::FileRead { contents } => {
            if contents.is_empty() {
                return CommandResult::Done;
            }
            let clip_client = if want_clipboard {
                clipboard_target(ctx, target_client)
            } else {
                None
            };
            if clip_client.is_some() && !ctx.has_output_room(1) {
                return CommandResult::ContinueError(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            }
            let limit = buffer_limit(ctx.options());
            let now_sec = ctx.now_ms().div_euclid(MS_PER_SECOND);
            let result = ctx.buffers_mut().finish_load(
                limit,
                now_sec,
                name,
                FileReadOutcome::Ok { data: contents },
            );
            if let Some(diff) = result.difference {
                ctx.record_difference(diff.quirk_id());
            }
            match result.result {
                Err(error) => CommandResult::ContinueError(error.to_bytes()),
                Ok(events) => {
                    if let Some(client_id) = clip_client
                        && let Some(stored) = changed_buffer_data(ctx, &events)
                    {
                        let _ = ctx
                            .emit_request(RequestKind::SetClipboard {
                                client: Some(client_id),
                                selection: Vec::new(),
                                data: stored,
                            })
                            .expect("output room checked before load-buffer commit");
                    }
                    ctx.push_buffer_events(events);
                    CommandResult::Done
                }
            }
        }
        CompletionOutcome::Started { .. }
        | CompletionOutcome::JobFinished { .. }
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
            CommandResult::Error(b"unexpected completion for file read".to_vec())
        }
    }
}

fn exec_save_buffer(ctx: &mut CommandContext<'_>) -> CommandResult {
    let data = match ctx.buffers().show_buffer(ctx.flag_value(b'b')) {
        Ok(data) => data.to_vec(),
        Err(error) => return CommandResult::Error(error.to_bytes()),
    };
    let Some(raw_path) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"not enough arguments".to_vec());
    };
    let format_target = target_format(ctx);
    let expanded = match ctx.expand_format(&raw_path, format_target) {
        Ok(path) => path,
        Err(error) => return expand_error_result(error),
    };
    let path_str = c_string_prefix(&expanded);
    if path_str == b"-" {
        if !allow_stdio(ctx) {
            return CommandResult::ContinueError(file_io_bytes(b"Bad file descriptor", b"-"));
        }
        ctx.print_raw(data);
        return CommandResult::Done;
    }
    let resolved_path = resolve_file_path(ctx, path_str);
    let mode = if ctx.has_flag(b'a') {
        FileWriteMode::Append
    } else {
        FileWriteMode::Truncate
    };
    let request_path = resolved_path.clone();
    CommandResult::Wait {
        request: RequestKind::WriteFile {
            path: request_path,
            data,
            mode,
        },
        on_complete: Box::new(move |_ctx, outcome| finish_save_buffer(outcome, &resolved_path)),
    }
}

fn finish_save_buffer(outcome: &CompletionOutcome<'_>, resolved_path: &[u8]) -> CommandResult {
    match *outcome {
        CompletionOutcome::FileWritten => CommandResult::Done,
        CompletionOutcome::Failed { reason } => {
            CommandResult::ContinueError(file_io_bytes(reason, resolved_path))
        }
        CompletionOutcome::Started { .. }
        | CompletionOutcome::JobFinished { .. }
        | CompletionOutcome::FileRead { .. }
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
            CommandResult::Error(b"unexpected completion for file write".to_vec())
        }
    }
}

fn exec_set_environment(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(name) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"not enough arguments".to_vec());
    };
    let trimmed_name = c_string_prefix(&name);
    if trimmed_name.is_empty() {
        return CommandResult::Error(b"empty variable name".to_vec());
    }
    if trimmed_name.contains(&b'=') {
        return CommandResult::Error(b"variable name contains =".to_vec());
    }
    let value = match ctx.positional_text(1).map(std::borrow::Cow::into_owned) {
        Some(raw) if ctx.has_flag(b'F') => {
            let format_target = target_format(ctx);
            match ctx.expand_format(&raw, format_target) {
                Ok(expanded) => Some(expanded),
                Err(error) => return expand_error_result(error),
            }
        }
        other => other,
    };
    let scope = env_scope(ctx);
    let visibility = env_visibility(ctx);
    let action = if ctx.has_flag(b'u') {
        SetAction::Unset
    } else if ctx.has_flag(b'r') {
        SetAction::Clear
    } else {
        SetAction::Set
    };
    let raw_target = ctx.flag_value(b't').map(<[u8]>::to_vec);
    let target = env_target(ctx, raw_target.as_deref());
    let outcome = ctx.environment_mut().set_environment(EnvSetRequest {
        name: &name,
        value: value.as_deref(),
        scope,
        target,
        visibility,
        action,
    });
    if let Some(diff) = outcome.difference {
        ctx.record_difference(diff.quirk_id());
    }
    match outcome.result {
        Ok(_lines) => CommandResult::Done,
        Err(error) => CommandResult::Error(error.to_bytes()),
    }
}

fn exec_show_environment(ctx: &mut CommandContext<'_>) -> CommandResult {
    let name = ctx.positional_text(0);
    let scope = env_scope(ctx);
    let visibility = env_visibility(ctx);
    let format = if ctx.has_flag(b's') {
        ShowFormat::Shell
    } else {
        ShowFormat::Plain
    };
    let raw_target = ctx.flag_value(b't');
    let target = env_target(ctx, raw_target);
    let outcome = ctx.environment().show_environment(EnvShowRequest {
        name: name.as_deref(),
        scope,
        target,
        visibility,
        format,
    });
    if let Some(diff) = outcome.difference {
        ctx.record_difference(diff.quirk_id());
    }
    match outcome.result {
        Ok(lines) => {
            for line in lines {
                ctx.print_line(line);
            }
            CommandResult::Done
        }
        Err(error) => CommandResult::Error(error.to_bytes()),
    }
}

pub(crate) fn buffer_limit(options: &OptionStore) -> BufferLimit {
    let Some(entry) = options.get_only(Node::Server, b"buffer-limit") else {
        return BufferLimit::default_limit();
    };
    match entry.value {
        OptionValue::Scalar(ScalarValue::Number(value)) => u32::try_from(value)
            .ok()
            .and_then(|limit| BufferLimit::try_new(limit).ok())
            .unwrap_or_else(BufferLimit::default_limit),
        OptionValue::Scalar(_) | OptionValue::Array(_) => BufferLimit::default_limit(),
    }
}

fn clipboard_target(ctx: &CommandContext<'_>, client: Option<ClientId>) -> Option<ClientId> {
    let id = client?;
    let attached = ctx
        .state()
        .client(id)
        .is_some_and(|record| record.session.is_some());
    if !attached {
        return None;
    }
    let eligible = ctx.client_meta(id).is_some_and(|meta| {
        meta.kind == ClientKind::Terminal && meta.features.contains(TerminalFeatures::CLIPBOARD)
    });
    eligible.then_some(id)
}

fn changed_buffer_data(ctx: &CommandContext<'_>, events: &[BufferEvent]) -> Option<Vec<u8>> {
    for event in events.iter().rev() {
        if let BufferEvent::Changed { name } = event {
            return ctx
                .buffers()
                .get_name(name)
                .map(|buffer| buffer.data.to_vec());
        }
    }
    None
}

fn paste_pane_state(
    ctx: &CommandContext<'_>,
    pane_id: multiplexer_state::PaneId,
) -> PaneState<'static> {
    let Some(pane) = ctx.state().pane(pane_id) else {
        return PaneState::Exited;
    };
    let meta = ctx.pane_meta(pane_id);
    if pane.pid == 0 || meta.is_some_and(|entry| entry.dead_status.is_some()) {
        return PaneState::Exited;
    }
    let bracketed = if meta
        .is_some_and(|entry| entry.key_modes.bracketed_paste == BracketedPasteMode::Enabled)
    {
        BracketedPaste::Enabled
    } else {
        BracketedPaste::Disabled
    };
    let input = if meta.is_some_and(|entry| entry.input_off) {
        PaneInput::Disabled
    } else {
        PaneInput::Enabled
    };
    PaneState::Live { input, bracketed }
}

fn allow_stdio(ctx: &CommandContext<'_>) -> bool {
    ctx.is_unattached_non_control_client()
}

fn target_format(ctx: &CommandContext<'_>) -> FormatTarget<'static> {
    if ctx.target().session.is_some() {
        return FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    }
    let session = ctx
        .target_client()
        .and_then(|id| ctx.state().client(id)?.session);
    FormatTarget::from_defaults(ctx.state(), session, None, None).with_client(ctx.target_client())
}

fn resolve_home<'a>(ctx: &'a CommandContext<'a>) -> Option<&'a [u8]> {
    ctx.caller().home.as_deref().or_else(|| {
        ctx.environment()
            .global()
            .find(b"HOME")
            .and_then(|entry| entry.value)
    })
}

fn resolve_file_path(ctx: &CommandContext<'_>, path: &[u8]) -> Vec<u8> {
    let home = resolve_home(ctx);
    let expanded = if let Some(rest) = path.strip_prefix(b"~/") {
        let base = home.unwrap_or(b"");
        let mut out = Vec::with_capacity(base.len() + 1 + rest.len());
        out.extend_from_slice(base);
        out.push(b'/');
        out.extend_from_slice(rest);
        out
    } else {
        path.to_vec()
    };
    if ctx.stores().paths.is_absolute(&expanded) {
        return expanded;
    }
    let cwd = ctx.client_base_directory();
    let mut full = Vec::with_capacity(cwd.len() + 1 + expanded.len());
    full.extend_from_slice(cwd);
    full.push(b'/');
    full.extend_from_slice(&expanded);
    full
}

fn file_io_bytes(reason: &[u8], path: &[u8]) -> Vec<u8> {
    BufferError::FileIo {
        reason: reason.to_vec(),
        path: path.to_vec(),
    }
    .to_bytes()
}

fn sort_buffer_rows(rows: &mut [BufferSortRow], order: SortOrder, reversed: bool) {
    if order != SortOrder::Order {
        crate::small_sort::sort_stable_by(rows, |left, right| {
            compare_buffer_rows(order, left, right)
        });
    }
    if reversed {
        rows.reverse();
    }
}

fn compare_buffer_rows(order: SortOrder, left: &BufferSortRow, right: &BufferSortRow) -> Ordering {
    let primary = match order {
        SortOrder::Creation => right.order.cmp(&left.order),
        SortOrder::Size => left.size.cmp(&right.size),
        SortOrder::Name | SortOrder::Order => Ordering::Equal,
    };
    if primary == Ordering::Equal {
        left.name.cmp(&right.name)
    } else {
        primary
    }
}

fn format_true(bytes: &[u8]) -> bool {
    let trimmed = c_string_prefix(bytes);
    !trimmed.is_empty() && trimmed != b"0"
}

fn c_string_prefix(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn env_scope(ctx: &CommandContext<'_>) -> ScopeChoice {
    if ctx.has_flag(b'g') {
        ScopeChoice::Global
    } else {
        ScopeChoice::Session
    }
}

fn env_visibility(ctx: &CommandContext<'_>) -> Visibility {
    if ctx.has_flag(b'h') {
        Visibility::Hidden
    } else {
        Visibility::Visible
    }
}

fn env_target<'a>(ctx: &CommandContext<'_>, raw_target: Option<&'a [u8]>) -> ResolvedTarget<'a> {
    match ctx.target().session {
        Some(session_id) => ResolvedTarget::Session {
            session: SessionKey::new(session_id.raw()),
            text: raw_target,
        },
        None => ResolvedTarget::MissingSession { text: raw_target },
    }
}
