use std::{cmp::Ordering, collections::BTreeMap};

use multiplexer_lang::{CommandKind, parse_strtonum};
use multiplexer_options::{Node, OptionValue, ScalarValue, SessionId as OptSessionId};
use multiplexer_state::{ClientId, PaneId, SessionId, State, WindowId, WindowLinkSnapshot};
use multiplexer_text::push_display;

use crate::{
    commands::{
        expand_error_result, merge_needed_queries, pane_commands::start_pane_stdin_input, prefixed,
    },
    context::{CommandContext, CommandResult},
    expand::ExpandError,
    io::{ClientBytesKind, ClientKind, OUTPUT_REQUEST_LIMIT_MESSAGE, PaneFactQuery, RequestKind},
    table::CommandRegistration,
    variables::{self, FormatTarget, VariableFn},
};

const LIST_SESSIONS_TEMPLATE: &[u8] = b"#{session_name}: #{session_windows} windows (created #{t:session_created})#{?session_grouped, (group ,}#{session_group}#{?session_grouped,),}#{?session_attached, (attached),}";
const LIST_WINDOWS_TEMPLATE: &[u8] = b"#{window_index}: #{window_name}#{window_raw_flags} (#{window_panes} panes) [#{window_width}x#{window_height}] [layout #{window_layout}] #{window_id}#{?window_active, (active),}";
const LIST_WINDOWS_WITH_SESSION_TEMPLATE: &[u8] = b"#{session_name}:#{window_index}: #{window_name}#{window_raw_flags} (#{window_panes} panes) [#{window_width}x#{window_height}] ";
const LIST_PANES_WINDOW_TEMPLATE: &[u8] = b"#{pane_index}: [#{pane_width}x#{pane_height}#{?pane_floating_flag, #{pane_x}#,#{pane_y}#,#{pane_z}}] [history #{history_size}/#{history_limit}, #{history_bytes} bytes] #{pane_id}#{?pane_active, (active),}#{?pane_dead, (dead),}";
const LIST_PANES_SESSION_TEMPLATE: &[u8] = b"#{window_index}.#{pane_index}: [#{pane_width}x#{pane_height}#{?pane_floating_flag, #{pane_x}#,#{pane_y}#,#{pane_z}}] [history #{history_size}/#{history_limit}, #{history_bytes} bytes] #{pane_id}#{?pane_active, (active),}#{?pane_dead, (dead),}";
const LIST_PANES_SERVER_TEMPLATE: &[u8] = b"#{session_name}:#{window_index}.#{pane_index}: [#{pane_width}x#{pane_height}#{?pane_floating_flag, #{pane_x}#,#{pane_y}#,#{pane_z}}] [history #{history_size}/#{history_limit}, #{history_bytes} bytes] #{pane_id}#{?pane_active, (active),}#{?pane_dead, (dead),}";
const DISPLAY_MESSAGE_TEMPLATE: &[u8] =
    b"[#{session_name}] #{window_index}:#{window_name}, current pane #{pane_index} - (%H:%M %d-%b-%y)";

const QUIRK_LIST_SESSIONS_SORT_ARRAY: &str = "server.list-sessions-format-overwrites-sort-array";
const QUIRK_LIST_WINDOWS_SORT_ARRAY: &str = "server.list-windows-format-overwrites-sort-array";
const QUIRK_LIST_PANES_SORT_ARRAY: &str = "server.list-panes-format-overwrites-sort-array";
const QUIRK_CONTROL_MESSAGE_NEWLINE: &str = "server.control-message-newline-splits-line";
const DEFAULT_DISPLAY_TIME_MS: u32 = 750;
const JSON_ERROR_CTX_LEN: usize = 8;
const JSON_PARSE_DEPTH_MAX: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortOrder {
    Activity,
    Creation,
    Index,
    Modifier,
    Name,
    Order,
    Size,
    Z,
}

pub(crate) const COMMANDS: &[CommandRegistration] = &[
    CommandRegistration {
        kind: CommandKind::HasSession,
        check_supported: None,
        handler: exec_has_session,
    },
    CommandRegistration {
        kind: CommandKind::ListSessions,
        check_supported: None,
        handler: exec_list_sessions,
    },
    CommandRegistration {
        kind: CommandKind::ListWindows,
        check_supported: None,
        handler: exec_list_windows,
    },
    CommandRegistration {
        kind: CommandKind::ListPanes,
        check_supported: None,
        handler: exec_list_panes,
    },
    CommandRegistration {
        kind: CommandKind::DisplayMessage,
        check_supported: None,
        handler: exec_display_message,
    },
];

fn parse_sort_order(raw: Option<&[u8]>) -> Option<SortOrder> {
    let bytes = raw?;
    if bytes.eq_ignore_ascii_case(b"activity") {
        Some(SortOrder::Activity)
    } else if bytes.eq_ignore_ascii_case(b"creation") {
        Some(SortOrder::Creation)
    } else if bytes.eq_ignore_ascii_case(b"index") || bytes.eq_ignore_ascii_case(b"key") {
        Some(SortOrder::Index)
    } else if bytes.eq_ignore_ascii_case(b"modifier") {
        Some(SortOrder::Modifier)
    } else if bytes.eq_ignore_ascii_case(b"name") || bytes.eq_ignore_ascii_case(b"title") {
        Some(SortOrder::Name)
    } else if bytes.eq_ignore_ascii_case(b"order") {
        Some(SortOrder::Order)
    } else if bytes.eq_ignore_ascii_case(b"size") {
        Some(SortOrder::Size)
    } else if bytes.eq_ignore_ascii_case(b"z") {
        Some(SortOrder::Z)
    } else {
        None
    }
}

fn read_sort_order(ctx: &CommandContext<'_>) -> Result<Option<SortOrder>, CommandResult> {
    let order = parse_sort_order(ctx.flag_value(b'O'));
    if order.is_none() && ctx.has_flag(b'O') {
        return Err(CommandResult::Error(b"invalid sort order".to_vec()));
    }
    Ok(order)
}

fn format_true(bytes: &[u8]) -> bool {
    let prefix = match bytes.iter().position(|&b| b == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    };
    !prefix.is_empty() && prefix != b"0"
}

fn contains_format_loop(template: &[u8], tag: u8) -> bool {
    template
        .windows(3)
        .any(|window| window[0] == b'#' && window[1] == b'{' && window[2] == tag)
}

fn has_loop_in_options(filter: Option<&[u8]>, template: &[u8], tag: u8) -> bool {
    filter.is_some_and(|f| contains_format_loop(f, tag)) || contains_format_loop(template, tag)
}

fn exec_has_session(_ctx: &mut CommandContext<'_>) -> CommandResult {
    CommandResult::Done
}

fn sort_sessions(state: &State, sessions: &mut [SessionId], order: Option<SortOrder>, rev: bool) {
    let Some(order) = order else {
        return;
    };
    if sessions.len() < 2 {
        return;
    }
    if order == SortOrder::Order {
        if rev {
            sessions.reverse();
        }
        return;
    }
    crate::small_sort::sort_stable_by(sessions, |&a, &b| {
        let ord = compare_sessions(state, a, b, order);
        if rev { ord.reverse() } else { ord }
    });
}

fn compare_sessions(state: &State, a: SessionId, b: SessionId, order: SortOrder) -> Ordering {
    let (Some(sa), Some(sb)) = (state.session(a), state.session(b)) else {
        return Ordering::Equal;
    };
    let primary = match order {
        SortOrder::Index => sa.id.raw().cmp(&sb.id.raw()),
        SortOrder::Creation => state.session_created(a).cmp(&state.session_created(b)),
        SortOrder::Activity => {
            let act_a = state.session_activity(a);
            let act_b = state.session_activity(b);
            act_b.cmp(&act_a)
        }
        SortOrder::Name => sa.name.cmp(sb.name),
        SortOrder::Modifier | SortOrder::Order | SortOrder::Size | SortOrder::Z => Ordering::Equal,
    };
    primary.then_with(|| sa.name.cmp(sb.name))
}

fn exec_list_sessions(ctx: &mut CommandContext<'_>) -> CommandResult {
    let order = match read_sort_order(ctx) {
        Ok(order) => order,
        Err(result) => return result,
    };
    let reversed = ctx.has_flag(b'r');
    let template = ctx
        .flag_value(b'F')
        .unwrap_or(LIST_SESSIONS_TEMPLATE)
        .to_vec();
    let filter = ctx.flag_value(b'f').map(<[u8]>::to_vec);
    let mut sessions = ctx.collect_sessions_scratch();
    sort_sessions(ctx.state(), &mut sessions, order, reversed);
    let row_count = sessions.len();
    let creator = ctx.client();
    let mut missing_queries: Vec<PaneFactQuery> = Vec::new();
    for (idx, session_id) in sessions.into_iter().enumerate() {
        let line_no = u32::try_from(idx).expect("session count fits u32");
        let target = FormatTarget::from_defaults(ctx.state(), Some(session_id), None, None)
            .with_client(creator)
            .with_creator(creator)
            .with_unattached_client(creator.is_none())
            .with_line(Some(line_no));
        if let Some(ref expr) = filter {
            let expanded = match ctx.expand_format(expr, target) {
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
    if row_count > 1 && has_loop_in_options(filter.as_deref(), &template, b'S') {
        ctx.record_difference(QUIRK_LIST_SESSIONS_SORT_ARRAY);
    }
    CommandResult::Done
}

fn sort_winlinks(
    state: &State,
    links: &mut [WindowLinkSnapshot],
    order: Option<SortOrder>,
    rev: bool,
) {
    let Some(order) = order else {
        return;
    };
    if links.len() < 2 {
        return;
    }
    if order == SortOrder::Order {
        if rev {
            links.reverse();
        }
        return;
    }
    crate::small_sort::sort_stable_by(links, |a, b| {
        let ord = compare_winlinks(state, *a, *b, order);
        if rev { ord.reverse() } else { ord }
    });
}

fn compare_winlinks(
    state: &State,
    a: WindowLinkSnapshot,
    b: WindowLinkSnapshot,
    order: SortOrder,
) -> Ordering {
    let (Some(wa), Some(wb)) = (state.window(a.window), state.window(b.window)) else {
        return Ordering::Equal;
    };
    let primary = match order {
        SortOrder::Index => a.index.cmp(&b.index),
        SortOrder::Creation => state
            .window_created(a.window)
            .cmp(&state.window_created(b.window)),
        SortOrder::Activity => state
            .window_activity(b.window)
            .cmp(&state.window_activity(a.window)),
        SortOrder::Name => wa.name.cmp(wb.name),
        SortOrder::Size => wa
            .width
            .wrapping_mul(wa.height)
            .cmp(&wb.width.wrapping_mul(wb.height)),
        SortOrder::Modifier | SortOrder::Order | SortOrder::Z => Ordering::Equal,
    };
    primary.then_with(|| wa.name.cmp(wb.name))
}

fn exec_list_windows(ctx: &mut CommandContext<'_>) -> CommandResult {
    let order = match read_sort_order(ctx) {
        Ok(order) => order,
        Err(result) => return result,
    };
    let reversed = ctx.has_flag(b'r');
    let all = ctx.has_flag(b'a');
    let default_template = if all {
        LIST_WINDOWS_WITH_SESSION_TEMPLATE
    } else {
        LIST_WINDOWS_TEMPLATE
    };
    let template = ctx.flag_value(b'F').unwrap_or(default_template).to_vec();
    let filter = ctx.flag_value(b'f').map(<[u8]>::to_vec);
    let mut rows = Vec::new();
    if all {
        let sessions = ctx.collect_sessions_scratch();
        for session_id in sessions {
            rows.extend(ctx.collect_session_links_scratch(session_id));
        }
    } else {
        let session_id = ctx.target().session.expect("resolved target has session");
        rows.extend(ctx.collect_session_links_scratch(session_id));
    }
    sort_winlinks(ctx.state(), &mut rows, order, reversed);
    let total = u32::try_from(rows.len()).expect("window link count fits u32");
    let creator = ctx.client();
    let mut missing_queries: Vec<PaneFactQuery> = Vec::new();
    for link in rows {
        let target =
            FormatTarget::from_defaults(ctx.state(), Some(link.session), Some(link.index), None)
                .with_client(creator)
                .with_creator(creator)
                .with_unattached_client(creator.is_none())
                .with_line(Some(total));
        if let Some(ref expr) = filter {
            let expanded = match ctx.expand_format(expr, target) {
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
    if !all && total > 1 && has_loop_in_options(filter.as_deref(), &template, b'W') {
        ctx.record_difference(QUIRK_LIST_WINDOWS_SORT_ARRAY);
    }
    CommandResult::Done
}

fn sort_panes(
    ctx: &CommandContext<'_>,
    window: WindowId,
    panes: &mut [PaneId],
    order: Option<SortOrder>,
    rev: bool,
) {
    let Some(order) = order else {
        return;
    };
    if panes.len() < 2 {
        return;
    }
    if order == SortOrder::Order {
        if rev {
            panes.reverse();
        }
        return;
    }
    crate::small_sort::sort_stable_by(panes, |&a, &b| {
        let ord = compare_panes(ctx, window, a, b, order);
        if rev { ord.reverse() } else { ord }
    });
}

fn compare_panes(
    ctx: &CommandContext<'_>,
    window: WindowId,
    a: PaneId,
    b: PaneId,
    order: SortOrder,
) -> Ordering {
    let state = ctx.state();
    let (Some(pa), Some(pb)) = (state.pane_detail(a), state.pane_detail(b)) else {
        return Ordering::Equal;
    };
    let title_a = ctx
        .pane_meta(a)
        .map_or(&[][..], |meta| meta.title.as_slice());
    let title_b = ctx
        .pane_meta(b)
        .map_or(&[][..], |meta| meta.title.as_slice());
    let primary = match order {
        SortOrder::Activity => pa.active_point.cmp(&pb.active_point),
        SortOrder::Creation => pa.id.raw().cmp(&pb.id.raw()),
        SortOrder::Size => pa
            .raw
            .width
            .wrapping_mul(pa.raw.height)
            .cmp(&pb.raw.width.wrapping_mul(pb.raw.height)),
        SortOrder::Index => pa.index.cmp(&pb.index),
        SortOrder::Name => title_a.cmp(title_b),
        SortOrder::Z => state
            .pane_z_index(window, a)
            .cmp(&state.pane_z_index(window, b)),
        SortOrder::Modifier | SortOrder::Order => Ordering::Equal,
    };
    primary.then_with(|| title_a.cmp(title_b))
}

fn collect_pane_list_links(
    ctx: &mut CommandContext<'_>,
) -> (Vec<WindowLinkSnapshot>, &'static [u8]) {
    if ctx.has_flag(b'a') {
        let mut links = Vec::new();
        let sessions = ctx.collect_sessions_scratch();
        for session_id in sessions {
            links.extend(ctx.collect_session_links_scratch(session_id));
        }
        (links, LIST_PANES_SERVER_TEMPLATE)
    } else if ctx.has_flag(b's') {
        let session_id = ctx.target().session.expect("resolved target has session");
        let links = ctx.collect_session_links_scratch(session_id);
        (links, LIST_PANES_SESSION_TEMPLATE)
    } else {
        let session = ctx.target().session.expect("resolved target has session");
        let index = ctx
            .target()
            .link
            .expect("resolved window target has link")
            .index;
        let window = ctx.target().window.expect("resolved target has window");
        (
            vec![WindowLinkSnapshot {
                session,
                index,
                window,
            }],
            LIST_PANES_WINDOW_TEMPLATE,
        )
    }
}

fn exec_list_panes(ctx: &mut CommandContext<'_>) -> CommandResult {
    let order = match read_sort_order(ctx) {
        Ok(order) => order,
        Err(result) => return result,
    };
    let reversed = ctx.has_flag(b'r');
    let (links, default_template) = collect_pane_list_links(ctx);
    let template = ctx.flag_value(b'F').unwrap_or(default_template).to_vec();
    let filter = ctx.flag_value(b'f').map(<[u8]>::to_vec);
    let creator = ctx.client();
    let mut recorded_sort_fix = false;
    let mut missing_queries: Vec<PaneFactQuery> = Vec::new();
    for link in links {
        let mut panes = ctx.collect_window_panes_scratch(link.window);
        sort_panes(ctx, link.window, &mut panes, order, reversed);
        let total = u32::try_from(panes.len()).expect("pane count fits u32");
        for pane_id in panes {
            let target = FormatTarget::from_defaults(
                ctx.state(),
                Some(link.session),
                Some(link.index),
                Some(pane_id),
            )
            .with_client(creator)
            .with_creator(creator)
            .with_unattached_client(creator.is_none())
            .with_line(Some(total));
            if let Some(ref expr) = filter {
                let expanded = match ctx.expand_format(expr, target) {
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
        if missing_queries.is_empty()
            && !recorded_sort_fix
            && total > 1
            && has_loop_in_options(filter.as_deref(), &template, b'P')
        {
            ctx.record_difference(QUIRK_LIST_PANES_SORT_ARRAY);
            recorded_sort_fix = true;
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

fn find_best_client_for_session(state: &State, session: SessionId) -> Option<ClientId> {
    let filter_session = state
        .session_attached_count(session)
        .is_some_and(|attached| attached > 0)
        .then_some(session);
    let mut clients = Vec::new();
    state.collect_clients(&mut clients);
    let mut best: Option<(ClientId, multiplexer_state::ActivityStamp)> = None;
    for cid in clients {
        let Some(client) = state.client(cid) else {
            continue;
        };
        let Some(client_session) = client.session else {
            continue;
        };
        if let Some(required) = filter_session
            && client_session != required
        {
            continue;
        }
        let replace = match best {
            None => true,
            Some((_, best_activity)) => client.activity.is_newer_than(best_activity),
        };
        if replace {
            best = Some((cid, client.activity));
        }
    }
    best.map(|(cid, _)| cid)
}

fn display_format_client(ctx: &CommandContext<'_>) -> Option<ClientId> {
    let target_session = ctx.target().session;
    if let Some(tc) = ctx.target_client()
        && ctx.state().client(tc).and_then(|c| c.session) == target_session
    {
        return Some(tc);
    }
    target_session.and_then(|sid| find_best_client_for_session(ctx.state(), sid))
}

fn print_all_variables(ctx: &mut CommandContext<'_>, target: FormatTarget<'_>) -> CommandResult {
    let mut entries: Vec<(&'static [u8], VariableFn)> = Vec::new();
    for group in variables::ALL_GROUPS {
        for var in *group {
            entries.push((var.name, var.eval));
        }
    }
    crate::small_sort::sort_unstable_by_key(&mut entries, |&(name, _)| name);
    let mut value = Vec::new();
    let mut missing_queries: Vec<PaneFactQuery> = Vec::new();
    for (name, eval) in entries {
        value.clear();
        let (present, needed) = ctx.eval_variable(eval, target, &mut value);
        if let Some(query) = needed {
            merge_needed_queries(&mut missing_queries, vec![query]);
            continue;
        }
        if !present || !missing_queries.is_empty() {
            continue;
        }
        let mut line = Vec::with_capacity(name.len() + 1 + value.len());
        line.extend_from_slice(name);
        line.push(b'=');
        line.extend_from_slice(&value);
        ctx.print_line(line);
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

fn format_control_message(msg: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b"%message ".len() + msg.len());
    out.extend_from_slice(b"%message ");
    for (idx, &byte) in msg.iter().enumerate() {
        match byte {
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.push(b'\t'),
            0x07 => out.extend_from_slice(b"\\a"),
            0x08 => out.extend_from_slice(b"\\b"),
            0x0b => out.extend_from_slice(b"\\v"),
            0x0c => out.extend_from_slice(b"\\f"),
            0 => {
                let next_digit = msg
                    .get(idx + 1)
                    .is_some_and(|&next| (b'0'..=b'7').contains(&next));
                if next_digit {
                    out.extend_from_slice(b"\\000");
                } else {
                    out.extend_from_slice(b"\\0");
                }
            }
            0x01..=0x1f | 0x7f => {
                out.push(b'\\');
                out.push(b'0' + ((byte >> 6) & 7));
                out.push(b'0' + ((byte >> 3) & 7));
                out.push(b'0' + (byte & 7));
            }
            other => out.push(other),
        }
    }
    out
}

pub(crate) fn display_time_option_ms(ctx: &CommandContext<'_>, client: ClientId) -> u32 {
    let node = ctx
        .state()
        .client(client)
        .and_then(|c| c.session)
        .map_or(Node::GlobalSession, |sid| {
            Node::Session(OptSessionId(sid.raw()))
        });
    let Some((_, entry)) = ctx.options().get(node, b"display-time") else {
        return DEFAULT_DISPLAY_TIME_MS;
    };
    match entry.value {
        OptionValue::Scalar(ScalarValue::Number(val)) => {
            u32::try_from(val).unwrap_or(DEFAULT_DISPLAY_TIME_MS)
        }
        _ => DEFAULT_DISPLAY_TIME_MS,
    }
}

fn dispatch_display_output(
    ctx: &mut CommandContext<'_>,
    msg: Vec<u8>,
    explicit_delay: Option<u32>,
) -> CommandResult {
    if ctx.has_flag(b'p') {
        ctx.print_line(msg);
        return CommandResult::Done;
    }
    let Some(tc_id) = ctx.target_client() else {
        return CommandResult::Done;
    };
    let is_control = ctx
        .client_meta(tc_id)
        .is_some_and(|meta| meta.kind == ClientKind::Control);
    let guarded_reply = is_control && ctx.guard_client() == Some(tc_id);
    if !guarded_reply && !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    if is_control {
        if msg.contains(&b'\n') {
            ctx.record_difference(QUIRK_CONTROL_MESSAGE_NEWLINE);
        }
        let data = format_control_message(&msg);
        if guarded_reply {
            ctx.print_line_unsanitized(data);
        } else {
            let _ = ctx
                .emit_request(RequestKind::ClientBytes {
                    client: tc_id,
                    kind: ClientBytesKind::Control,
                    data,
                })
                .expect("output room checked");
        }
        return CommandResult::Done;
    }
    let delay_ms = explicit_delay.unwrap_or_else(|| display_time_option_ms(ctx, tc_id));
    let _ = ctx
        .emit_request(RequestKind::ClientMessage {
            client: tc_id,
            message: msg,
            delay_ms,
            ignore_keys: ctx.has_flag(b'N'),
            ignore_styles: ctx.has_flag(b'C'),
        })
        .expect("output room checked");
    CommandResult::Done
}

fn emit_verbose_trace_lines(ctx: &mut CommandContext<'_>, lines: Vec<Vec<u8>>) {
    for line in lines {
        ctx.print_line(line);
    }
}

fn expand_display_message_text(
    ctx: &mut CommandContext<'_>,
    template: Vec<u8>,
    target: FormatTarget<'_>,
) -> Result<Vec<u8>, CommandResult> {
    if ctx.has_flag(b'l') {
        return Ok(template);
    }
    if ctx.has_flag(b'v') {
        return match ctx.expand_format_time_verbose(&template, target) {
            Ok((line, trace)) => {
                emit_verbose_trace_lines(ctx, trace);
                Ok(line)
            }
            Err((ExpandError::NeedFacts(queries), trace)) => Err(CommandResult::NeedFacts {
                queries,
                resume: None,
                trace,
            }),
            Err((error, trace)) => {
                if !trace.is_empty() {
                    emit_verbose_trace_lines(ctx, trace);
                }
                Err(expand_error_result(error))
            }
        };
    }
    if let Err(ExpandError::NotBuilt(reason)) = ctx.validate_format(&template) {
        return Err(CommandResult::NotBuilt(reason));
    }
    ctx.expand_format_time(&template, target)
        .map_err(expand_error_result)
}

fn exec_display_message(ctx: &mut CommandContext<'_>) -> CommandResult {
    let has_j = ctx.has_flag(b'j');
    if ctx.has_flag(b'I') && !has_j {
        let Some(pane_id) = ctx.target().pane else {
            return CommandResult::Done;
        };
        if !ctx.pane_meta(pane_id).is_some_and(|meta| meta.empty) {
            return CommandResult::Error(b"pane is not empty".to_vec());
        }
        return start_pane_stdin_input(ctx, pane_id).unwrap_or(CommandResult::Done);
    }
    if ctx.has_flag(b'F') && !ctx.positionals().is_empty() {
        return CommandResult::Error(b"only one of -F or argument must be given".to_vec());
    }
    let explicit_delay = if let Some(raw_delay) = ctx.flag_value(b'd') {
        match parse_strtonum(raw_delay, 0, i64::from(u32::MAX)) {
            Ok(val) => Some(u32::try_from(val).expect("delay fits in u32")),
            Err(err) => return CommandResult::Error(prefixed(b"delay ", err.as_bytes())),
        }
    } else {
        None
    };
    let template = match ctx
        .positional_text(0)
        .map(std::borrow::Cow::into_owned)
        .or_else(|| ctx.flag_value(b'F').map(<[u8]>::to_vec))
    {
        Some(raw) => raw,
        None if has_j => Vec::new(),
        None => DISPLAY_MESSAGE_TEMPLATE.to_vec(),
    };
    let format_client = display_format_client(ctx);
    let target = FormatTarget::from_find_state(ctx.state(), ctx.target(), format_client)
        .with_creator(ctx.client());
    if ctx.has_flag(b'a') && !has_j {
        return print_all_variables(ctx, target);
    }
    let mut msg = match expand_display_message_text(ctx, template, target) {
        Ok(line) => line,
        Err(res) => return res,
    };
    if has_j {
        msg = match tmux_json_roundtrip(&msg) {
            Ok(formatted) => formatted,
            Err(cause) => return CommandResult::Error(cause),
        };
    }
    dispatch_display_output(ctx, msg, explicit_delay)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JsonTokKind {
    OpenObject,
    CloseObject,
    OpenArray,
    CloseArray,
    Comma,
    Colon,
    Quote,
    Value,
    Eof,
}

#[derive(Clone, Copy)]
struct JsonTok {
    kind: JsonTokKind,
    offset: usize,
    len: usize,
}

enum JsonNode {
    String(Vec<u8>),
    Number(i64),
    Boolean(bool),
    Object(BTreeMap<Vec<u8>, Self>),
    Array(Vec<Self>),
}

enum JsonFrame {
    Object {
        fields: BTreeMap<Vec<u8>, JsonNode>,
        pending_key: Option<Vec<u8>>,
    },
    Array {
        members: Vec<JsonNode>,
    },
}

fn tmux_json_roundtrip(input: &[u8]) -> Result<Vec<u8>, Vec<u8>> {
    let trimmed = match input.iter().position(|&b| b == 0) {
        Some(pos) => &input[..pos],
        None => input,
    };
    if trimmed.is_empty() {
        return Err(b"empty input".to_vec());
    }
    let tokens = json_tokenize(trimmed)?;
    let root = json_parse_tokens(trimmed, &tokens)?;
    Ok(json_format_node(&root))
}

fn json_error(reason: &[u8], loc: &[u8]) -> Vec<u8> {
    if loc.is_empty() {
        return reason.to_vec();
    }
    let slice_len = loc.len().min(JSON_ERROR_CTX_LEN);
    let ellipsis = if loc.len() > JSON_ERROR_CTX_LEN {
        b"...".as_slice()
    } else {
        b"".as_slice()
    };
    let mut out = Vec::with_capacity(reason.len() + 2 + slice_len + ellipsis.len());
    out.extend_from_slice(reason);
    out.extend_from_slice(b": ");
    out.extend_from_slice(&loc[..slice_len]);
    out.extend_from_slice(ellipsis);
    out
}

fn json_is_c_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn json_scan_string(input: &[u8], start: usize) -> Result<usize, Vec<u8>> {
    let mut i = start;
    while let Some(&byte) = input.get(i) {
        if byte == b'"' {
            return Ok(i - start);
        }
        if byte < 0x20 {
            return Err(json_error(b"tokenization error", &input[start..]));
        }
        if byte != b'\\' {
            i += 1;
            continue;
        }
        i += 1;
        match input.get(i).copied() {
            Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => i += 1,
            Some(b'u') => {
                let Some(hex) = input.get(i + 1..i + 5) else {
                    return Err(json_error(b"tokenization error", &input[start..]));
                };
                if !hex.iter().all(u8::is_ascii_hexdigit) {
                    return Err(json_error(b"tokenization error", &input[start..]));
                }
                i += 5;
            }
            _ => return Err(json_error(b"tokenization error", &input[start..])),
        }
    }
    Err(json_error(b"tokenization error", &input[start..]))
}

fn json_scan_scalar(input: &[u8], start: usize) -> Result<usize, Vec<u8>> {
    let mut i = start;
    loop {
        if i >= input.len() {
            return Err(json_error(b"tokenization error", &input[start..]));
        }
        i += 1;
        match input.get(i).copied() {
            None => return Err(json_error(b"tokenization error", &input[start..])),
            Some(b']' | b'}' | b',') => return Ok(i - start),
            Some(byte) if json_is_c_space(byte) => return Ok(i - start),
            Some(_) => {}
        }
    }
}

fn json_tokenize(input: &[u8]) -> Result<Vec<JsonTok>, Vec<u8>> {
    let mut tokens: Vec<JsonTok> = Vec::with_capacity(input.len().min(1024));
    let mut i = 0_usize;
    let mut in_string = false;
    let mut last_loc = 0_usize;
    while i < input.len() {
        let loc = i;
        last_loc = loc;
        let kind = if in_string && input[i] != b'"' {
            JsonTokKind::Value
        } else {
            match input[i] {
                b' ' | b'\t' | b'\n' | b'\r' => {
                    i += 1;
                    continue;
                }
                b'{' => JsonTokKind::OpenObject,
                b'}' => JsonTokKind::CloseObject,
                b'[' => JsonTokKind::OpenArray,
                b']' => JsonTokKind::CloseArray,
                b'"' => JsonTokKind::Quote,
                b':' => JsonTokKind::Colon,
                b',' => JsonTokKind::Comma,
                _ => JsonTokKind::Value,
            }
        };
        let len = if kind == JsonTokKind::Value {
            match tokens.last().map(|t| t.kind) {
                Some(JsonTokKind::Quote) => json_scan_string(input, loc)?,
                Some(JsonTokKind::Colon) => json_scan_scalar(input, loc)?,
                _ => return Err(json_error(b"tokenization error", &input[loc..])),
            }
        } else {
            1
        };
        tokens.push(JsonTok {
            kind,
            offset: loc,
            len,
        });
        if kind == JsonTokKind::Quote {
            in_string = !in_string;
        }
        i += len;
    }
    tokens.push(JsonTok {
        kind: JsonTokKind::Eof,
        offset: last_loc,
        len: 0,
    });
    Ok(tokens)
}

fn json_tok_slice(input: &[u8], tok: JsonTok) -> &[u8] {
    &input[tok.offset..tok.offset + tok.len]
}

fn json_parse_quoted(
    input: &[u8],
    tokens: &[JsonTok],
    idx: &mut usize,
    reason: &[u8],
) -> Result<Vec<u8>, Vec<u8>> {
    let start = tokens[*idx].offset;
    if tokens[*idx].kind != JsonTokKind::Quote {
        return Err(json_error(reason, &input[start..]));
    }
    *idx += 1;
    if tokens[*idx].kind != JsonTokKind::Value {
        return Err(json_error(reason, &input[start..]));
    }
    let val = json_tok_slice(input, tokens[*idx]).to_vec();
    *idx += 1;
    if tokens[*idx].kind != JsonTokKind::Quote {
        return Err(json_error(reason, &input[start..]));
    }
    *idx += 1;
    Ok(val)
}

fn json_parse_number(input: &[u8], tok: JsonTok) -> Result<i64, Vec<u8>> {
    let raw = json_tok_slice(input, tok);
    if (raw[0] == b'0' && raw.len() != 1)
        || (raw[0] == b'-' && raw.get(1) == Some(&b'0') && raw.len() != 2)
    {
        return Err(json_error(b"invalid number", &input[tok.offset..]));
    }
    let Ok(text) = std::str::from_utf8(raw) else {
        return Err(json_error(b"invalid number", &input[tok.offset..]));
    };
    text.parse::<i64>()
        .map_err(|_| json_error(b"invalid number", &input[tok.offset..]))
}

fn json_parse_boolean(input: &[u8], tok: JsonTok) -> Result<bool, Vec<u8>> {
    match json_tok_slice(input, tok) {
        b"true" => Ok(true),
        b"false" => Ok(false),
        _ => Err(json_error(b"invalid boolean", &input[tok.offset..])),
    }
}

fn json_parse_tokens(input: &[u8], tokens: &[JsonTok]) -> Result<JsonNode, Vec<u8>> {
    let mut idx = 0_usize;
    if tokens[idx].kind != JsonTokKind::OpenObject {
        return Err(json_error(b"expected object", &input[tokens[idx].offset..]));
    }
    idx += 1;
    let mut stack = vec![JsonFrame::Object {
        fields: BTreeMap::new(),
        pending_key: None,
    }];
    let mut depth = 1_usize;
    let mut finished_node: Option<JsonNode> = None;
    loop {
        if let Some(node) = finished_node.take() {
            let Some(parent) = stack.last_mut() else {
                if tokens[idx].kind != JsonTokKind::Eof {
                    return Err(json_error(
                        b"unexpected trailing data",
                        &input[tokens[idx].offset..],
                    ));
                }
                return Ok(node);
            };
            json_attach_and_advance(input, tokens, &mut idx, parent, node)?;
            continue;
        }
        match stack.last_mut().expect("stack is non-empty") {
            JsonFrame::Object { .. } => {
                if tokens[idx].kind == JsonTokKind::CloseObject {
                    idx += 1;
                    depth -= 1;
                    let Some(JsonFrame::Object { fields, .. }) = stack.pop() else {
                        unreachable!();
                    };
                    finished_node = Some(JsonNode::Object(fields));
                    continue;
                }
                let next_action =
                    json_step_object(input, tokens, &mut idx, &mut stack, &mut depth)?;
                if let Some(node) = next_action {
                    finished_node = Some(node);
                }
            }
            JsonFrame::Array { .. } => {
                if let Some(node) =
                    json_step_array(input, tokens, &mut idx, &mut stack, &mut depth)?
                {
                    finished_node = Some(node);
                }
            }
        }
    }
}

fn json_step_array(
    input: &[u8],
    tokens: &[JsonTok],
    idx: &mut usize,
    stack: &mut Vec<JsonFrame>,
    depth: &mut usize,
) -> Result<Option<JsonNode>, Vec<u8>> {
    if tokens[*idx].kind == JsonTokKind::CloseArray {
        *idx += 1;
        let Some(JsonFrame::Array { members }) = stack.pop() else {
            unreachable!();
        };
        return Ok(Some(JsonNode::Array(members)));
    }
    if tokens[*idx].kind != JsonTokKind::OpenObject {
        return Err(json_error(
            b"invalid array member",
            &input[tokens[*idx].offset..],
        ));
    }
    *depth += 1;
    if *depth > JSON_PARSE_DEPTH_MAX {
        return Err(json_error(
            b"parse depth exceeded",
            &input[tokens[*idx].offset..],
        ));
    }
    *idx += 1;
    stack.push(JsonFrame::Object {
        fields: BTreeMap::new(),
        pending_key: None,
    });
    Ok(None)
}

fn json_step_object(
    input: &[u8],
    tokens: &[JsonTok],
    idx: &mut usize,
    stack: &mut Vec<JsonFrame>,
    depth: &mut usize,
) -> Result<Option<JsonNode>, Vec<u8>> {
    let key = json_parse_quoted(input, tokens, idx, b"invalid key")?;
    let Some(JsonFrame::Object {
        fields,
        pending_key,
    }) = stack.last_mut()
    else {
        unreachable!();
    };
    if fields.contains_key(&key) {
        return Err(json_error(b"duplicate key", &input[tokens[*idx].offset..]));
    }
    if tokens[*idx].kind != JsonTokKind::Colon {
        return Err(json_error(b"missing colon", &input[tokens[*idx].offset..]));
    }
    *idx += 1;
    *pending_key = Some(key);
    match tokens[*idx].kind {
        JsonTokKind::Quote => {
            let s = json_parse_quoted(input, tokens, idx, b"invalid string")?;
            Ok(Some(JsonNode::String(s)))
        }
        JsonTokKind::Value => {
            let tok = tokens[*idx];
            let slice = json_tok_slice(input, tok);
            let is_num = slice.first().is_some_and(u8::is_ascii_digit)
                || (slice.first() == Some(&b'-') && slice.get(1).is_some_and(u8::is_ascii_digit));
            let node = if is_num {
                JsonNode::Number(json_parse_number(input, tok)?)
            } else {
                JsonNode::Boolean(json_parse_boolean(input, tok)?)
            };
            *idx += 1;
            Ok(Some(node))
        }
        JsonTokKind::OpenObject => {
            *depth += 1;
            if *depth > JSON_PARSE_DEPTH_MAX {
                return Err(json_error(
                    b"parse depth exceeded",
                    &input[tokens[*idx].offset..],
                ));
            }
            *idx += 1;
            stack.push(JsonFrame::Object {
                fields: BTreeMap::new(),
                pending_key: None,
            });
            Ok(None)
        }
        JsonTokKind::OpenArray => {
            *idx += 1;
            stack.push(JsonFrame::Array {
                members: Vec::new(),
            });
            Ok(None)
        }
        _ => Err(json_error(
            b"unexpected value when parsing object",
            &input[tokens[*idx].offset..],
        )),
    }
}

fn json_attach_and_advance(
    input: &[u8],
    tokens: &[JsonTok],
    idx: &mut usize,
    parent: &mut JsonFrame,
    child: JsonNode,
) -> Result<(), Vec<u8>> {
    match parent {
        JsonFrame::Object {
            fields,
            pending_key,
        } => {
            let key = pending_key.take().expect("pending key set before value");
            fields.insert(key, child);
            if tokens[*idx].kind == JsonTokKind::Comma {
                if tokens[*idx + 1].kind == JsonTokKind::CloseObject {
                    return Err(json_error(b"invalid object", &input[tokens[*idx].offset..]));
                }
                *idx += 1;
            } else if tokens[*idx].kind != JsonTokKind::CloseObject {
                return Err(json_error(b"invalid object", &input[tokens[*idx].offset..]));
            }
        }
        JsonFrame::Array { members } => {
            members.push(child);
            if tokens[*idx].kind == JsonTokKind::Comma {
                if tokens[*idx + 1].kind == JsonTokKind::CloseArray {
                    return Err(json_error(b"invalid array", &input[tokens[*idx].offset..]));
                }
                *idx += 1;
            } else if tokens[*idx].kind != JsonTokKind::CloseArray {
                return Err(json_error(b"invalid array", &input[tokens[*idx].offset..]));
            }
        }
    }
    Ok(())
}

enum JsonEmit<'a> {
    Node(&'a JsonNode),
    Raw(&'a [u8]),
    Quoted(&'a [u8]),
}

fn json_format_node(root: &JsonNode) -> Vec<u8> {
    let mut out = Vec::new();
    let mut stack = vec![JsonEmit::Node(root)];
    while let Some(step) = stack.pop() {
        match step {
            JsonEmit::Raw(bytes) => out.extend_from_slice(bytes),
            JsonEmit::Quoted(bytes) => {
                out.push(b'"');
                out.extend_from_slice(bytes);
                out.push(b'"');
            }
            JsonEmit::Node(JsonNode::String(bytes)) => {
                out.push(b'"');
                out.extend_from_slice(bytes);
                out.push(b'"');
            }
            JsonEmit::Node(JsonNode::Number(n)) => {
                push_display(&mut out, n);
            }
            JsonEmit::Node(JsonNode::Boolean(b)) => {
                out.extend_from_slice(if *b { b"true" } else { b"false" });
            }
            JsonEmit::Node(JsonNode::Object(fields)) => {
                stack.push(JsonEmit::Raw(b"}"));
                let count = fields.len();
                for (rev_idx, (key, val)) in fields.iter().rev().enumerate() {
                    stack.push(JsonEmit::Node(val));
                    stack.push(JsonEmit::Raw(b":"));
                    stack.push(JsonEmit::Quoted(key));
                    if rev_idx + 1 < count {
                        stack.push(JsonEmit::Raw(b","));
                    }
                }
                stack.push(JsonEmit::Raw(b"{"));
            }
            JsonEmit::Node(JsonNode::Array(members)) => {
                stack.push(JsonEmit::Raw(b"]"));
                let count = members.len();
                for (rev_idx, member) in members.iter().rev().enumerate() {
                    stack.push(JsonEmit::Node(member));
                    if rev_idx + 1 < count {
                        stack.push(JsonEmit::Raw(b","));
                    }
                }
                stack.push(JsonEmit::Raw(b"["));
            }
        }
    }
    out
}
