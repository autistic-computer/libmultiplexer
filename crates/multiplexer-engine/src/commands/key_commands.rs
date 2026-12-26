use std::{cmp::Ordering, ops::ControlFlow, sync::Arc};

use multiplexer_lang::{
    Command, CommandValue, EnvVisibility, ParseContext, ParseEnv, StrtonumError,
    parse_argument_values, parse_string, parse_strtonum,
};
use multiplexer_modes::copy::{
    self, Action as CopyAction, ActionKind as CopyActionKind, DecodeError as CopyDecodeError,
    FormatExpansion, JumpKind, SavedJump, SavedSearch, SearchDirection, SearchKind,
    Settings as CopySettings,
};
use multiplexer_options::{
    Node, OptionStore, OptionValue, PaneId as OptPaneId, ScalarValue, SessionId as OptSessionId,
};
use multiplexer_state::{
    ClientId, PaneFlags, PaneId, QUEUE_DEPTH_MAX, SessionId, WindowId,
    environment::Visibility,
    find::FindState,
    keys::{
        self, BindCommandsRequest, BracketedPasteMode, CommandError, CursorKeyMode,
        Difference as KeyDifference, EncodeOutcome, ExtendedKeysFormat, ExtendedKeysMode, Failure,
        KeypadMode, ListRequest, ListSink, NotesFilter, PaneKeyModes, QuietMode, Repeat,
        SingleMode, SortDirection, TableScope, UnbindAction, UnbindRequest, encode_key,
        encode_literal_text, parse_hex_literal,
    },
};
use multiplexer_text::{
    key::{KeyCode, KeyFormat, KeyParse},
    width,
};

use crate::{
    clients::ClientFlags,
    commands::{
        check_allowed_flags, check_format_supported, cmd_flag_value, expand_error_result,
        merge_needed_queries, prefixed, setup_commands::display_time_option_ms,
    },
    context::{CommandContext, CommandResult},
    expand::ExpandError,
    io::{ClientKind, OUTPUT_REQUEST_LIMIT_MESSAGE, PaneFactQuery, RequestKind},
    stores::PaneMeta,
    table::CommandRegistration,
    variables::{FormatTarget, KeyFormatContext},
};

const ROOT_TABLE: &[u8] = b"root";
const PREFIX_TABLE: &[u8] = b"prefix";
const PANE_WRITE_BYTES_MAX: usize = 1_048_576;
const SEND_KEYS_DISPATCH_MAX: usize = QUEUE_DEPTH_MAX as usize;

const DIFFERENCE_PANE_WRITE_LIMIT: &str = "limit.keys.pane-write-bytes";
const DIFFERENCE_DISPATCH_LIMIT: &str = "limit.keys.dispatch-count";
const DIFFERENCE_CODEPOINT_WIDTH_KEY_CODE: &str = "keys.codepoint-width-key-code";

pub(crate) const COMMANDS: &[CommandRegistration] = &[
    CommandRegistration {
        kind: multiplexer_lang::CommandKind::BindKey,
        check_supported: Some(check_bind_key),
        handler: exec_bind_key,
    },
    CommandRegistration {
        kind: multiplexer_lang::CommandKind::UnbindKey,
        check_supported: Some(check_unbind_key),
        handler: exec_unbind_key,
    },
    CommandRegistration {
        kind: multiplexer_lang::CommandKind::ListKeys,
        check_supported: Some(check_list_keys),
        handler: exec_list_keys,
    },
    CommandRegistration {
        kind: multiplexer_lang::CommandKind::SendKeys,
        check_supported: Some(check_send_keys),
        handler: exec_send_keys,
    },
    CommandRegistration {
        kind: multiplexer_lang::CommandKind::SendPrefix,
        check_supported: Some(check_send_prefix),
        handler: exec_send_prefix,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListSortOrder {
    Enumeration,
    ReverseEnumeration,
    Key,
    Modifier,
    Table,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SendMode {
    Named,
    Literal,
    Hex,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrefixChoice {
    Primary,
    Secondary,
}

#[derive(Clone, Copy)]
struct BorrowedKeyRow<'a> {
    table: &'a [u8],
    key: KeyCode,
    command: &'a [u8],
    note: Option<&'a [u8]>,
    repeat: Repeat,
}

struct DispatchedBatch {
    commands: Vec<Command>,
    client: Option<ClientId>,
    current: FindState,
    event_key: KeyCode,
}

enum PassKey {
    Key(KeyCode),
    MouseName { key: KeyCode, literal: Vec<KeyCode> },
}

impl PassKey {
    const fn key(&self) -> KeyCode {
        match self {
            Self::Key(key) | Self::MouseName { key, .. } => *key,
        }
    }
}

struct PaneWriteSlot {
    pane: PaneId,
    modes: PaneKeyModes,
    bytes: Vec<u8>,
}

#[derive(Clone, Copy)]
struct PaneTargetInfo {
    id: PaneId,
    window: WindowId,
    flags: PaneFlags,
}

struct FormatRowPlan<'a> {
    rows: Vec<BorrowedKeyRow<'a>>,
    formatted_keys: Vec<Vec<u8>>,
    prefix: Vec<u8>,
    key_string_width: u32,
    key_table_width: u32,
    has_repeat: bool,
    differences: Vec<&'static str>,
}

fn check_bind_key(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"nrNT")
}

fn check_unbind_key(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"anqT")
}

fn check_list_keys(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"1aFNOPTr")?;
    if let Some(template) = cmd_flag_value(cmd, b'F') {
        check_format_supported(c_string(template))?;
    }
    Ok(())
}

fn check_send_keys(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"cFHKlMNRtX")?;
    if let Some(repeat) = cmd_flag_value(cmd, b'N') {
        check_format_supported(c_string(repeat))?;
    }
    Ok(())
}

fn check_send_prefix(cmd: &Command) -> Result<(), &'static str> {
    check_allowed_flags(cmd, b"2t")
}

fn exec_bind_key(ctx: &mut CommandContext<'_>) -> CommandResult {
    let Some(key_raw) = ctx.positional_text(0).map(std::borrow::Cow::into_owned) else {
        return CommandResult::Error(b"not enough arguments".to_vec());
    };
    let key_c = c_string(&key_raw);
    let parsed_key = match KeyCode::parse(key_c) {
        KeyParse::Unknown => {
            return CommandResult::Error(prefixed(b"unknown key: ", key_c));
        }
        KeyParse::Key(code) if code == KeyCode::NONE => {
            return CommandResult::Error(prefixed(b"unknown key: ", key_c));
        }
        KeyParse::Key(code) => code,
    };

    let table = select_bind_table(ctx).to_vec();
    let repeat = if ctx.has_flag(b'r') {
        Repeat::Yes
    } else {
        Repeat::No
    };
    let note = ctx.flag_value(b'N').map(<[u8]>::to_vec);
    let commands = match parse_bind_command(ctx) {
        Ok(cmds) => cmds,
        Err(result) => return result,
    };

    let outcome = ctx.keys_mut().bind_key_commands(BindCommandsRequest {
        table: &table,
        key: &key_raw,
        note: note.as_deref(),
        repeat,
        commands,
    });
    record_key_differences(ctx, &outcome.differences);
    match outcome.result {
        Ok(()) => {
            if ctx
                .stores_mut()
                .record_bound_key_width(c_string(&table), parsed_key)
            {
                ctx.record_difference(DIFFERENCE_CODEPOINT_WIDTH_KEY_CODE);
            }
            CommandResult::Done
        }
        Err(Failure::Command(err)) => CommandResult::Error(err.to_bytes()),
        Err(Failure::NotCovered(_)) => {
            unreachable!("bind-key/unbind-key/default list-keys never return NotCovered")
        }
    }
}

fn select_bind_table<'a>(ctx: &'a CommandContext<'_>) -> &'a [u8] {
    if let Some(table) = ctx.flag_value(b'T') {
        table
    } else if ctx.has_flag(b'n') {
        ROOT_TABLE
    } else {
        PREFIX_TABLE
    }
}

fn parse_bind_command(
    ctx: &mut CommandContext<'_>,
) -> Result<Option<Arc<[Command]>>, CommandResult> {
    let positionals = ctx.positionals();
    if positionals.len() <= 1 {
        return Ok(None);
    }
    if positionals.len() == 2 {
        match &positionals[1] {
            CommandValue::Block(commands) => return Ok(Some(Arc::from(commands.as_slice()))),
            CommandValue::Text(text) => {
                let raw = c_string(text).to_vec();
                let aliases = ctx.options().parsed_command_aliases();
                let parse_ctx = ParseContext {
                    home: ctx.caller().home.as_deref(),
                    user_homes: &[],
                    aliases: &aliases,
                    expand: None,
                };
                let mut local_env = parse_env_from_global(ctx);
                let outcome = parse_string(&parse_ctx, &mut local_env, &raw);
                for fix in outcome.fixes.iter() {
                    ctx.record_difference(fix.quirk_id());
                }
                return match outcome.result {
                    Ok(commands) => Ok(Some(Arc::from(commands))),
                    Err(diag) => Err(CommandResult::Error(diag.message)),
                };
            }
        }
    }
    let aliases = ctx.options().parsed_command_aliases();
    let parse_ctx = ParseContext {
        home: ctx.caller().home.as_deref(),
        user_homes: &[],
        aliases: &aliases,
        expand: None,
    };
    let mut local_env = ParseEnv::new();
    let prepared: Vec<CommandValue> = positionals[1..]
        .iter()
        .map(|value| match value {
            CommandValue::Text(bytes) => CommandValue::Text(c_string(bytes).to_vec()),
            CommandValue::Block(commands) => CommandValue::Block(commands.clone()),
        })
        .collect();
    let outcome = parse_argument_values(&parse_ctx, &mut local_env, &prepared);
    for fix in outcome.fixes.iter() {
        ctx.record_difference(fix.quirk_id());
    }
    match outcome.result {
        Ok(commands) => Ok(Some(Arc::from(commands))),
        Err(diag) => Err(CommandResult::Error(diag.message)),
    }
}

fn parse_env_from_global(ctx: &CommandContext<'_>) -> ParseEnv {
    let mut env = ctx.parse_env().clone();
    for entry in ctx.environment().global().iter() {
        if let Some(value) = entry.value {
            let visibility = match entry.visibility {
                Visibility::Visible => EnvVisibility::Public,
                Visibility::Hidden => EnvVisibility::Hidden,
            };
            if env
                .put(entry.name.to_vec(), value.to_vec(), visibility)
                .is_err()
            {
                break;
            }
        }
    }
    env
}

fn exec_unbind_key(ctx: &mut CommandContext<'_>) -> CommandResult {
    let (table, scope) = if let Some(explicit) = ctx.flag_value(b'T') {
        (explicit.to_vec(), TableScope::Explicit)
    } else if ctx.has_flag(b'n') {
        (ROOT_TABLE.to_vec(), TableScope::Implicit)
    } else {
        (PREFIX_TABLE.to_vec(), TableScope::Implicit)
    };
    let quiet = if ctx.has_flag(b'q') {
        QuietMode::Quiet
    } else {
        QuietMode::Loud
    };
    let unbind_all = ctx.has_flag(b'a');
    let key_arg = ctx.positional_text(0).map(std::borrow::Cow::into_owned);
    let action = if unbind_all {
        UnbindAction::All {
            extra_key: key_arg.as_deref(),
        }
    } else {
        UnbindAction::Single {
            key: key_arg.as_deref(),
            scope,
        }
    };
    let outcome = ctx.keys_mut().unbind_key(UnbindRequest {
        table: &table,
        action,
        quiet,
    });
    record_key_differences(ctx, &outcome.differences);
    match outcome.result {
        Ok(()) => {
            if unbind_all {
                let table_name = c_string(&table);
                ctx.stores_mut()
                    .clear_bound_key_widths_for_table(table_name);
                reset_clients_on_table(ctx, table_name);
            } else if let Some(raw) = key_arg.as_deref()
                && let KeyParse::Key(code) = KeyCode::parse(c_string(raw))
                && ctx
                    .stores_mut()
                    .take_bound_key_width_drifted(c_string(&table), code)
            {
                ctx.record_difference(DIFFERENCE_CODEPOINT_WIDTH_KEY_CODE);
            }
            CommandResult::Done
        }
        Err(Failure::Command(CommandError::Quiet)) => CommandResult::QuietError,
        Err(Failure::Command(err)) => CommandResult::Error(err.to_bytes()),
        Err(Failure::NotCovered(_)) => {
            unreachable!("bind-key/unbind-key/default list-keys never return NotCovered")
        }
    }
}

fn reset_clients_on_table(ctx: &mut CommandContext<'_>, removed_table: &[u8]) {
    let mut clients = Vec::new();
    ctx.state().collect_clients(&mut clients);
    let now_ms = ctx.now_ms();
    for client_id in clients {
        let on_removed = ctx
            .modes()
            .client_key_table(ctx.state(), ctx.options(), client_id)
            == Some(removed_table);
        if on_removed {
            let default_table = client_default_key_table(ctx, client_id);
            let stores = ctx.stores_mut();
            stores.modes.reset_client_key_table(
                client_id,
                &default_table,
                now_ms,
                &mut stores.deadlines,
            );
            let _ = stores.keys.ensure_empty_table(&default_table).ok();
        }
    }
}

fn exec_list_keys(ctx: &mut CommandContext<'_>) -> CommandResult {
    let global_prefix = option_key(
        ctx.options(),
        Node::GlobalSession,
        b"prefix",
        keys::DEFAULT_PREFIX,
    );
    let sink = if is_terminal_target_client(ctx) {
        ListSink::Status
    } else {
        ListSink::Output
    };
    if let Some(template) = ctx.flag_value(b'F') {
        let owned_template = c_string(template).to_vec();
        exec_list_keys_formatted(ctx, &owned_template, global_prefix, sink)
    } else {
        exec_list_keys_default(ctx, global_prefix, sink)
    }
}

fn exec_list_keys_default(
    ctx: &mut CommandContext<'_>,
    global_prefix: KeyCode,
    sink: ListSink,
) -> CommandResult {
    let key_arg = ctx.positional_text(0).map(std::borrow::Cow::into_owned);
    let request = ListRequest {
        table: ctx.flag_value(b'T'),
        key: key_arg.as_deref(),
        notes_count: ctx.flag_count(b'N'),
        notes_filter: if ctx.has_flag(b'a') {
            NotesFilter::All
        } else {
            NotesFilter::NotedOnly
        },
        single: if ctx.has_flag(b'1') {
            SingleMode::First
        } else {
            SingleMode::All
        },
        sort: ctx.flag_value(b'O'),
        direction: if ctx.has_flag(b'r') {
            SortDirection::Reverse
        } else {
            SortDirection::Forward
        },
        format: None,
        prefix_override: ctx.flag_value(b'P'),
        global_prefix,
        sink,
    };
    let outcome = ctx.keys().list_keys(request);
    record_key_differences(ctx, &outcome.differences);
    match outcome.result {
        Ok(listed) => {
            if let Some(raw) = key_arg.as_deref()
                && let KeyParse::Key(code) = KeyCode::parse(c_string(raw))
                && ctx
                    .stores()
                    .has_drifted_bound_key(ctx.flag_value(b'T').map(c_string), code)
            {
                ctx.record_difference(DIFFERENCE_CODEPOINT_WIDTH_KEY_CODE);
            }
            if let Some(status_line) = listed.status.into_iter().next() {
                if let Some(tc) = ctx.target_client() {
                    if !ctx.has_output_room(1) {
                        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
                    }
                    let delay_ms = display_time_option_ms(ctx, tc);
                    ctx.modes_mut().set_client_message(tc, status_line.clone());
                    let _ = ctx
                        .emit_request(RequestKind::ClientMessage {
                            client: tc,
                            message: status_line,
                            delay_ms,
                            ignore_keys: false,
                            ignore_styles: true,
                        })
                        .expect("output room checked before client message");
                }
                return CommandResult::Done;
            }
            for line in listed.lines {
                ctx.print_line(line);
            }
            CommandResult::Done
        }
        Err(Failure::Command(err)) => CommandResult::Error(err.to_bytes()),
        Err(Failure::NotCovered(_)) => {
            unreachable!("bind-key/unbind-key/default list-keys never return NotCovered")
        }
    }
}

fn exec_list_keys_formatted(
    ctx: &mut CommandContext<'_>,
    template: &[u8],
    global_prefix: KeyCode,
    sink: ListSink,
) -> CommandResult {
    let (lines, differences) = match build_formatted_key_lines(ctx, template, global_prefix) {
        Ok(pair) => pair,
        Err((differences, result)) => {
            for quirk in differences {
                ctx.record_difference(quirk);
            }
            return result;
        }
    };
    for quirk in differences {
        ctx.record_difference(quirk);
    }
    if ctx.has_flag(b'1') && sink == ListSink::Status {
        if let Some(first) = lines.into_iter().next()
            && let Some(tc) = ctx.target_client()
        {
            if !ctx.has_output_room(1) {
                return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            }
            let delay_ms = display_time_option_ms(ctx, tc);
            ctx.modes_mut().set_client_message(tc, first.clone());
            let _ = ctx
                .emit_request(RequestKind::ClientMessage {
                    client: tc,
                    message: first,
                    delay_ms,
                    ignore_keys: false,
                    ignore_styles: true,
                })
                .expect("output room checked before client message");
        }
        return CommandResult::Done;
    }
    for line in lines {
        ctx.print_line(line);
    }
    CommandResult::Done
}

fn build_formatted_key_lines(
    ctx: &CommandContext<'_>,
    template: &[u8],
    global_prefix: KeyCode,
) -> Result<(Vec<Vec<u8>>, Vec<&'static str>), (Vec<&'static str>, CommandResult)> {
    let plan = prepare_format_rows(ctx, global_prefix)?;
    let notes_only = ctx.flag_count(b'N');
    let base_target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let mut lines = Vec::with_capacity(plan.rows.len());
    let mut scratch = Vec::with_capacity(128);
    let mut missing_queries: Vec<PaneFactQuery> = Vec::new();
    for (row, key_string) in plan.rows.iter().zip(&plan.formatted_keys) {
        let key_ctx = KeyFormatContext {
            notes_only,
            has_repeat: plan.has_repeat,
            key_string_width: plan.key_string_width,
            key_table_width: plan.key_table_width,
            repeat: row.repeat == Repeat::Yes,
            note: row.note.unwrap_or(b""),
            prefix: &plan.prefix,
            table: row.table,
            key_string,
            command: row.command,
        };
        let row_target = base_target
            .with_key(Some(key_ctx))
            .with_key_table(Some(row.table));
        scratch.clear();
        match ctx.expand_format_into(template, row_target, &mut scratch) {
            Ok(()) => {}
            Err(ExpandError::NeedFacts(queries)) => {
                merge_needed_queries(&mut missing_queries, queries);
                continue;
            }
            Err(err) => return Err((plan.differences, expand_error_result(err))),
        }
        if missing_queries.is_empty() {
            let line = c_string(&scratch);
            if !line.is_empty() {
                lines.push(line.to_vec());
            }
        }
    }
    if !missing_queries.is_empty() {
        return Err((
            Vec::new(),
            CommandResult::NeedFacts {
                queries: missing_queries,
                resume: None,
                trace: Vec::new(),
            },
        ));
    }
    Ok((lines, plan.differences))
}

fn prepare_format_rows<'a>(
    ctx: &'a CommandContext<'_>,
    global_prefix: KeyCode,
) -> Result<FormatRowPlan<'a>, (Vec<&'static str>, CommandResult)> {
    let mut differences = Vec::new();
    let only_key_arg = ctx.positional_text(0);
    let only_key = match parse_list_key_arg(only_key_arg.as_deref()) {
        Ok(key) => key,
        Err(result) => return Err((differences, result)),
    };
    let order = match parse_list_sort_order(ctx.flag_value(b'O')) {
        Ok(order) => order,
        Err(err) => return Err((differences, CommandResult::Error(err))),
    };
    let direction = if ctx.has_flag(b'r') {
        SortDirection::Reverse
    } else {
        SortDirection::Forward
    };
    let notes_count = ctx.flag_count(b'N');
    let mut rows = select_format_rows(
        ctx.keys(),
        ctx.flag_value(b'T'),
        notes_count,
        order,
        direction,
        &mut differences,
    )
    .map_err(|result| (differences.clone(), result))?;

    let filter_notes = notes_count > 0 && !ctx.has_flag(b'a');
    rows.retain(|row| {
        let key_ok = only_key.is_none_or(|key| key == row.key);
        let note_ok = !filter_notes || row.note.is_some();
        key_ok && note_ok
    });
    if only_key.is_some() && rows.is_empty() {
        let raw = only_key_arg.as_deref().map(c_string).unwrap_or_default();
        return Err((
            differences,
            CommandResult::Error(prefixed(b"unknown key: ", raw)),
        ));
    }
    if let Some(code) = only_key
        && ctx
            .stores()
            .has_drifted_bound_key(ctx.flag_value(b'T').map(c_string), code)
    {
        differences.push(DIFFERENCE_CODEPOINT_WIDTH_KEY_CODE);
    }
    if ctx.has_flag(b'1') && rows.len() > 1 {
        rows.truncate(1);
    }
    let prefix = resolve_listing_prefix(ctx.flag_value(b'P'), global_prefix, &mut differences);
    Ok(finish_format_row_plan(rows, prefix, differences))
}

fn finish_format_row_plan<'a>(
    rows: Vec<BorrowedKeyRow<'a>>,
    prefix: Vec<u8>,
    mut differences: Vec<&'static str>,
) -> FormatRowPlan<'a> {
    let mut formatted_keys = Vec::with_capacity(rows.len());
    let mut key_string_width = 0u32;
    let mut key_table_width = 0u32;
    let mut has_repeat = false;
    for row in &rows {
        let mut key_bytes = Vec::new();
        format_key_with_diff(row.key, &mut key_bytes, &mut differences);
        key_string_width = key_string_width.max(width::bytes(&key_bytes));
        key_table_width = key_table_width.max(width::bytes(row.table));
        if row.repeat == Repeat::Yes {
            has_repeat = true;
        }
        formatted_keys.push(key_bytes);
    }
    FormatRowPlan {
        rows,
        formatted_keys,
        prefix,
        key_string_width,
        key_table_width,
        has_repeat,
        differences,
    }
}

fn select_format_rows<'a>(
    store: &'a keys::Store,
    table_flag: Option<&[u8]>,
    notes_count: u32,
    order: ListSortOrder,
    direction: SortDirection,
    differences: &mut Vec<&'static str>,
) -> Result<Vec<BorrowedKeyRow<'a>>, CommandResult> {
    if let Some(raw_table) = table_flag {
        let name = c_string(raw_table);
        let Some(mut rows) = collect_table_rows(store, name) else {
            return Err(CommandResult::Error(no_table_error(name)));
        };
        sort_key_rows(&mut rows, order, direction);
        return Ok(rows);
    }
    if notes_count > 0 {
        let mut combined = Vec::new();
        for name in [PREFIX_TABLE, ROOT_TABLE] {
            if let Some(mut rows) = collect_table_rows(store, name) {
                sort_key_rows(&mut rows, order, direction);
                combined.extend(rows);
            } else {
                push_unique_str(differences, KeyDifference::ListNotesMissingTable.quirk_id());
            }
        }
        return Ok(combined);
    }
    let mut all_rows = Vec::new();
    for name in store.table_names() {
        if let Some(rows) = collect_table_rows(store, name) {
            all_rows.extend(rows);
        }
    }
    sort_key_rows(&mut all_rows, order, direction);
    Ok(all_rows)
}

fn collect_table_rows<'a>(store: &'a keys::Store, name: &[u8]) -> Option<Vec<BorrowedKeyRow<'a>>> {
    let table_name = store.table_names().find(|&candidate| candidate == name)?;
    let iter = store.table_bindings(table_name)?;
    let rows = iter
        .map(|view| BorrowedKeyRow {
            table: table_name,
            key: view.key,
            command: view.command,
            note: view.note,
            repeat: view.repeat,
        })
        .collect();
    Some(rows)
}

fn parse_list_key_arg(raw: Option<&[u8]>) -> Result<Option<KeyCode>, CommandResult> {
    let Some(bytes) = raw else {
        return Ok(None);
    };
    let text = c_string(bytes);
    match KeyCode::parse(text) {
        KeyParse::Unknown => Err(CommandResult::Error(prefixed(b"invalid key: ", text))),
        KeyParse::Key(key) => Ok(Some(key.normalize())),
    }
}

fn parse_list_sort_order(raw: Option<&[u8]>) -> Result<ListSortOrder, Vec<u8>> {
    let Some(bytes) = raw else {
        return Ok(ListSortOrder::Enumeration);
    };
    let text = c_string(bytes);
    if text.eq_ignore_ascii_case(b"order") {
        Ok(ListSortOrder::ReverseEnumeration)
    } else if text.eq_ignore_ascii_case(b"index") || text.eq_ignore_ascii_case(b"key") {
        Ok(ListSortOrder::Key)
    } else if text.eq_ignore_ascii_case(b"modifier") {
        Ok(ListSortOrder::Modifier)
    } else if text.eq_ignore_ascii_case(b"name") || text.eq_ignore_ascii_case(b"title") {
        Ok(ListSortOrder::Table)
    } else if text.eq_ignore_ascii_case(b"activity")
        || text.eq_ignore_ascii_case(b"creation")
        || text.eq_ignore_ascii_case(b"size")
        || text.eq_ignore_ascii_case(b"z")
    {
        Ok(ListSortOrder::Other)
    } else {
        Err(b"invalid sort order".to_vec())
    }
}

fn sort_key_rows(rows: &mut [BorrowedKeyRow<'_>], order: ListSortOrder, direction: SortDirection) {
    match order {
        ListSortOrder::Enumeration => {}
        ListSortOrder::ReverseEnumeration => {
            if direction == SortDirection::Reverse {
                rows.reverse();
            }
        }
        ListSortOrder::Key
        | ListSortOrder::Modifier
        | ListSortOrder::Table
        | ListSortOrder::Other => {
            crate::small_sort::sort_stable_by(rows, |left, right| {
                let cmp = compare_key_rows(order, *left, *right);
                match direction {
                    SortDirection::Forward => cmp,
                    SortDirection::Reverse => cmp.reverse(),
                }
            });
        }
    }
}

fn compare_key_rows(
    order: ListSortOrder,
    left: BorrowedKeyRow<'_>,
    right: BorrowedKeyRow<'_>,
) -> Ordering {
    let primary = match order {
        ListSortOrder::Key => left.key.cmp(&right.key),
        ListSortOrder::Modifier => left.key.modifiers().cmp(&right.key.modifiers()),
        ListSortOrder::Table
        | ListSortOrder::Enumeration
        | ListSortOrder::ReverseEnumeration
        | ListSortOrder::Other => Ordering::Equal,
    };
    primary
        .then_with(|| compare_ascii_case(left.table, right.table))
        .then_with(|| left.key.cmp(&right.key))
}

fn compare_ascii_case(left: &[u8], right: &[u8]) -> Ordering {
    left.iter()
        .map(u8::to_ascii_lowercase)
        .cmp(right.iter().map(u8::to_ascii_lowercase))
}

fn resolve_listing_prefix(
    prefix_override: Option<&[u8]>,
    global_prefix: KeyCode,
    differences: &mut Vec<&'static str>,
) -> Vec<u8> {
    if let Some(override_bytes) = prefix_override {
        return c_string(override_bytes).to_vec();
    }
    if global_prefix == KeyCode::NONE {
        return Vec::new();
    }
    let mut out = Vec::new();
    format_key_with_diff(global_prefix, &mut out, differences);
    out
}

fn format_key_with_diff(key: KeyCode, out: &mut Vec<u8>, differences: &mut Vec<&'static str>) {
    match key.format_into(out) {
        KeyFormat::Formatted => {}
        KeyFormat::TruncatedInTmux => {
            push_unique_str(differences, KeyDifference::User1000Truncated.quirk_id());
        }
    }
}

fn check_send_target_readonly(
    ctx: &CommandContext<'_>,
    allow_x: bool,
) -> Result<(), CommandResult> {
    if allow_x && ctx.has_flag(b'X') {
        return Ok(());
    }
    let readonly = ctx.target_client().is_some_and(|cid| {
        ctx.stores()
            .client_store
            .get(cid)
            .is_some_and(|c| c.flags.contains(ClientFlags::READONLY))
    });
    if readonly {
        return Err(CommandResult::Error(b"client is read-only".to_vec()));
    }
    Ok(())
}

fn exec_send_keys(ctx: &mut CommandContext<'_>) -> CommandResult {
    if let Err(result) = check_send_target_readonly(ctx, true) {
        return result;
    }
    let Some(pane_id) = ctx.target().pane else {
        return CommandResult::Error(b"no current target".to_vec());
    };
    let Some(pane_info) = pane_target_info(ctx, pane_id) else {
        return CommandResult::Error(b"no current target".to_vec());
    };
    let repeat = match parse_repeat_flag(ctx) {
        Ok(count) => count,
        Err(result) => return result,
    };
    let sets_repeat = ctx.has_flag(b'N') && (ctx.has_flag(b'X') || ctx.positionals().is_empty());
    if sets_repeat
        && ctx.modes().pane_copy_mode(pane_id).is_none()
        && ctx.modes().pane_top_mode(pane_id).is_some()
    {
        return CommandResult::Error(b"not in a mode".to_vec());
    }
    if ctx.has_flag(b'R') && !ctx.has_flag(b'X') && !ctx.has_flag(b'M') {
        let need = send_keys_reset_room(ctx, pane_info);
        if !ctx.has_output_room(need) {
            return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
        }
    }
    if ctx.has_flag(b'X') {
        let explicit_repeat = ctx.has_flag(b'N').then_some(repeat);
        return exec_send_copy_mode_command(ctx, pane_id, explicit_repeat);
    }
    if sets_repeat && let Some(mode) = ctx.modes_mut().copy_mode_mut(pane_id) {
        mode.repeat_prefix = repeat;
    }
    if ctx.has_flag(b'M') {
        return crate::modes::exec_send_keys_mouse(ctx);
    }
    if ctx.has_flag(b'R')
        && let Err(result) = reset_pane_input(ctx, pane_id)
    {
        return result;
    }
    if ctx.positionals().is_empty() {
        if ctx.has_flag(b'N') || ctx.has_flag(b'R') {
            return CommandResult::Done;
        }
        return send_event_key(ctx, pane_info, repeat);
    }
    let mode = if ctx.has_flag(b'H') {
        SendMode::Hex
    } else if ctx.has_flag(b'l') {
        SendMode::Literal
    } else {
        SendMode::Named
    };
    if ctx.has_flag(b'K') {
        return exec_send_keys_client(ctx, mode, repeat);
    }
    if ctx.modes().pane_top_mode(pane_id).is_some() {
        return exec_send_keys_pane_mode(ctx, pane_info, mode, repeat);
    }
    exec_send_keys_pane(ctx, pane_info, mode, repeat)
}

fn exec_send_prefix(ctx: &mut CommandContext<'_>) -> CommandResult {
    if let Err(result) = check_send_target_readonly(ctx, false) {
        return result;
    }
    let Some(pane_id) = ctx.target().pane else {
        return CommandResult::Error(b"no current target".to_vec());
    };
    let Some(session_id) = ctx.target().session else {
        return CommandResult::Error(b"no current target".to_vec());
    };
    let Some(pane_info) = pane_target_info(ctx, pane_id) else {
        return CommandResult::Error(b"no current target".to_vec());
    };
    let choice = if ctx.has_flag(b'2') {
        PrefixChoice::Secondary
    } else {
        PrefixChoice::Primary
    };
    let key = session_prefix_key(ctx.options(), session_id, choice);
    if ctx.modes().pane_top_mode(pane_id).is_some() {
        return dispatch_keys_to_pane_mode(ctx, pane_info, &[PassKey::Key(key)], 1);
    }
    send_single_key_to_pane(ctx, pane_info, key, 1)
}

fn parse_repeat_flag(ctx: &mut CommandContext<'_>) -> Result<u32, CommandResult> {
    let Some(raw) = ctx.flag_value(b'N').map(<[u8]>::to_vec) else {
        return Ok(1);
    };
    let target = FormatTarget::from_find_state(ctx.state(), ctx.target(), ctx.target_client());
    let expanded = ctx
        .expand_format(c_string(&raw), target)
        .map_err(expand_error_result)?;
    let value = parse_strtonum(c_string(&expanded), 1, i64::from(u32::MAX)).map_err(|err| {
        let message = match err {
            StrtonumError::Invalid => b"repeat count invalid".to_vec(),
            StrtonumError::TooSmall => b"repeat count too small".to_vec(),
            StrtonumError::TooLarge => b"repeat count too large".to_vec(),
        };
        CommandResult::Error(message)
    })?;
    Ok(u32::try_from(value).expect("validated repeat count fits in u32"))
}

fn exec_send_copy_mode_command(
    ctx: &mut CommandContext<'_>,
    pane_id: PaneId,
    explicit_repeat: Option<u32>,
) -> CommandResult {
    let in_copy_mode = ctx.modes().pane_copy_mode(pane_id).is_some();
    if !in_copy_mode {
        return CommandResult::Error(b"not in a mode".to_vec());
    }
    if ctx.positionals().is_empty() {
        if let Some(repeat) = explicit_repeat
            && let Some(mode) = ctx.modes_mut().copy_mode_mut(pane_id)
        {
            mode.repeat_prefix = repeat;
        }
        return CommandResult::Done;
    }
    let raw_args: Vec<Vec<u8>> = ctx
        .positional_texts()
        .into_iter()
        .map(|bytes| c_string(&bytes).to_vec())
        .collect();
    let arg_refs: Vec<&[u8]> = raw_args.iter().map(Vec::as_slice).collect();
    let expansion = if ctx.has_flag(b'F') {
        FormatExpansion::Expand
    } else {
        FormatExpansion::Literal
    };
    let outcome = copy::decode(&arg_refs, expansion);
    if let Some(fix) = outcome.fix {
        ctx.record_difference(fix.quirk_id());
    }
    let mut action = match outcome.result {
        Ok(decoded) => decoded.action,
        Err(err) => {
            reset_copy_repeat_prefix(ctx, pane_id);
            if outcome.fix.is_some()
                || matches!(
                    err,
                    CopyDecodeError::TooManyRawArguments { .. }
                        | CopyDecodeError::CommandTooLong { .. }
                )
            {
                return CommandResult::Error(err.to_string().into_bytes());
            }
            return CommandResult::Done;
        }
    };
    let skip_search = match expand_copy_search_text(ctx, pane_id, &mut action) {
        Ok(skip) => skip,
        Err(result) => {
            if !matches!(result, CommandResult::NeedFacts { .. }) {
                reset_copy_repeat_prefix(ctx, pane_id);
            }
            return result;
        }
    };
    if skip_search {
        reset_copy_repeat_prefix(ctx, pane_id);
        return CommandResult::Done;
    }
    apply_copy_mode_action(ctx, pane_id, action, explicit_repeat)
}

fn apply_copy_mode_action(
    ctx: &mut CommandContext<'_>,
    pane_id: PaneId,
    action: CopyAction,
    explicit_repeat: Option<u32>,
) -> CommandResult {
    let Some(source_pane) = ctx.modes().pane_copy_mode(pane_id).map(|m| m.source_pane) else {
        return CommandResult::Error(b"not in a mode".to_vec());
    };
    if action.kind() == CopyActionKind::NeedsPane && !ctx.has_output_room(1) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    let repeat = match explicit_repeat {
        Some(value) => {
            reset_copy_repeat_prefix(ctx, pane_id);
            value.max(1)
        }
        None => take_copy_repeat_prefix(ctx, pane_id),
    };
    if action.kind() == CopyActionKind::NeedsPane
        && let Some(mode) = ctx.modes_mut().copy_mode_mut(pane_id)
    {
        update_copy_settings_for_pane_action(&mut mode.settings, &action);
    }
    crate::modes::dispatch_copy_action(ctx, pane_id, source_pane, action, repeat)
}

fn reset_copy_repeat_prefix(ctx: &mut CommandContext<'_>, pane_id: PaneId) {
    if let Some(mode) = ctx.modes_mut().copy_mode_mut(pane_id) {
        mode.repeat_prefix = 1;
    }
}

fn take_copy_repeat_prefix(ctx: &mut CommandContext<'_>, pane_id: PaneId) -> u32 {
    if let Some(mode) = ctx.modes_mut().copy_mode_mut(pane_id) {
        let current = mode.repeat_prefix.max(1);
        mode.repeat_prefix = 1;
        current
    } else {
        1
    }
}

fn expand_copy_search_text(
    ctx: &mut CommandContext<'_>,
    pane_id: PaneId,
    action: &mut CopyAction,
) -> Result<bool, CommandResult> {
    let search_slot = match action {
        CopyAction::SearchForward { text }
        | CopyAction::SearchBackward { text }
        | CopyAction::SearchForwardText { text }
        | CopyAction::SearchBackwardText { text } => text.as_mut(),
        _ => None,
    };
    let Some(search) = search_slot else {
        return Ok(false);
    };
    if search.expansion != FormatExpansion::Expand {
        return Ok(false);
    }
    let target = FormatTarget::from_defaults(ctx.state(), None, None, Some(pane_id));
    let expanded = ctx
        .expand_format(c_string(&search.bytes), target)
        .map_err(expand_error_result)?;
    let trimmed = c_string(&expanded);
    if trimmed.is_empty() {
        return Ok(true);
    }
    search.bytes = trimmed.to_vec();
    search.expansion = FormatExpansion::Literal;
    Ok(false)
}

fn update_copy_settings_for_pane_action(settings: &mut CopySettings, action: &CopyAction) {
    match action {
        CopyAction::SearchForward { text: Some(search) } if !search.bytes.is_empty() => {
            settings.search = Some(SavedSearch {
                direction: SearchDirection::Down,
                last_direction: SearchDirection::Down,
                kind: SearchKind::Regex,
                text: search.bytes.clone(),
            });
        }
        CopyAction::SearchBackward { text: Some(search) } if !search.bytes.is_empty() => {
            settings.search = Some(SavedSearch {
                direction: SearchDirection::Up,
                last_direction: SearchDirection::Up,
                kind: SearchKind::Regex,
                text: search.bytes.clone(),
            });
        }
        CopyAction::SearchForwardText { text: Some(search) } if !search.bytes.is_empty() => {
            settings.search = Some(SavedSearch {
                direction: SearchDirection::Down,
                last_direction: SearchDirection::Down,
                kind: SearchKind::Literal,
                text: search.bytes.clone(),
            });
        }
        CopyAction::SearchBackwardText { text: Some(search) } if !search.bytes.is_empty() => {
            settings.search = Some(SavedSearch {
                direction: SearchDirection::Up,
                last_direction: SearchDirection::Up,
                kind: SearchKind::Literal,
                text: search.bytes.clone(),
            });
        }
        CopyAction::JumpForward {
            character: Some(ch),
        } => {
            settings.jump = Some(SavedJump {
                kind: JumpKind::Forward,
                character: *ch,
            });
        }
        CopyAction::JumpBackward {
            character: Some(ch),
        } => {
            settings.jump = Some(SavedJump {
                kind: JumpKind::Backward,
                character: *ch,
            });
        }
        CopyAction::JumpToForward {
            character: Some(ch),
        } => {
            settings.jump = Some(SavedJump {
                kind: JumpKind::ToForward,
                character: *ch,
            });
        }
        CopyAction::JumpToBackward {
            character: Some(ch),
        } => {
            settings.jump = Some(SavedJump {
                kind: JumpKind::ToBackward,
                character: *ch,
            });
        }
        _ => {}
    }
}

fn send_keys_reset_room(ctx: &mut CommandContext<'_>, pane_info: PaneTargetInfo) -> u32 {
    let mut need = 1u32;
    if !ctx.positionals().is_empty()
        && !ctx.has_flag(b'K')
        && ctx.modes().pane_top_mode(pane_info.id).is_none()
    {
        let target_accepts = ctx.state().pane_detail(pane_info.id).is_some_and(|detail| {
            ctx.pane_meta(pane_info.id)
                .is_some_and(|meta| pane_accepts_input(detail.flags, meta))
        });
        let synced_count =
            u32::try_from(collect_synced_panes(ctx, pane_info.window, pane_info.id).len())
                .unwrap_or(u32::MAX);
        need = need
            .saturating_add(u32::from(target_accepts))
            .saturating_add(synced_count);
    }
    need
}

fn reset_pane_input(ctx: &mut CommandContext<'_>, pane_id: PaneId) -> Result<(), CommandResult> {
    if !ctx.has_output_room(1) {
        return Err(CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec()));
    }
    let ext_choice = option_choice(ctx.options(), Node::Server, b"extended-keys", 0);
    let ext_mode = if ext_choice == 2 {
        ExtendedKeysMode::Mode1
    } else {
        ExtendedKeysMode::Standard
    };
    if let Some(meta) = ctx.pane_meta_mut(pane_id) {
        meta.key_modes.cursor_keys = CursorKeyMode::Normal;
        meta.key_modes.keypad = KeypadMode::Normal;
        meta.key_modes.bracketed_paste = BracketedPasteMode::Disabled;
        meta.key_modes.extended_keys = ext_mode;
    }
    let _ = ctx
        .emit_request(RequestKind::ResetPane { pane: pane_id })
        .expect("output room checked before ResetPane");
    Ok(())
}

fn send_event_key(
    ctx: &mut CommandContext<'_>,
    pane_info: PaneTargetInfo,
    repeat: u32,
) -> CommandResult {
    let key = ctx.event_key();
    if ctx.has_flag(b'K') {
        let Some(tc) = ctx.target_client() else {
            return CommandResult::Done;
        };
        if repeat as usize > SEND_KEYS_DISPATCH_MAX {
            ctx.record_difference(DIFFERENCE_DISPATCH_LIMIT);
            return CommandResult::Error(dispatch_limit_error());
        }
        return dispatch_client_keys(ctx, tc, &[key], repeat);
    }
    if ctx.modes().pane_top_mode(pane_info.id).is_some() {
        return dispatch_keys_to_pane_mode(ctx, pane_info, &[PassKey::Key(key)], repeat);
    }
    send_single_key_to_pane(ctx, pane_info, key, repeat)
}

fn exec_send_keys_client(
    ctx: &mut CommandContext<'_>,
    mode: SendMode,
    repeat: u32,
) -> CommandResult {
    let Some(tc) = ctx.target_client() else {
        return CommandResult::Done;
    };
    let pass_keys: Vec<KeyCode> = decode_pass_keys(ctx, mode)
        .iter()
        .map(PassKey::key)
        .collect();
    if pass_keys.len().saturating_mul(repeat as usize) > SEND_KEYS_DISPATCH_MAX {
        ctx.record_difference(DIFFERENCE_DISPATCH_LIMIT);
        return CommandResult::Error(dispatch_limit_error());
    }
    dispatch_client_keys(ctx, tc, &pass_keys, repeat)
}

fn dispatch_client_keys(
    ctx: &mut CommandContext<'_>,
    client_id: ClientId,
    pass_keys: &[KeyCode],
    repeat: u32,
) -> CommandResult {
    let total = pass_keys.len().saturating_mul(repeat as usize);
    let mut all_keys = Vec::with_capacity(total);
    for _ in 0..repeat {
        all_keys.extend(
            pass_keys
                .iter()
                .map(|k| KeyCode::from_raw(k.raw() | multiplexer_input::KEY_SENT)),
        );
    }
    ctx.insert_key_events_after(client_id, &all_keys);
    CommandResult::Done
}

fn exec_send_keys_pane_mode(
    ctx: &mut CommandContext<'_>,
    pane_info: PaneTargetInfo,
    mode: SendMode,
    repeat: u32,
) -> CommandResult {
    let pass_keys = decode_pass_keys(ctx, mode);
    dispatch_keys_to_pane_mode(ctx, pane_info, &pass_keys, repeat)
}

fn dispatch_keys_to_pane_mode(
    ctx: &mut CommandContext<'_>,
    pane_info: PaneTargetInfo,
    pass_keys: &[PassKey],
    repeat: u32,
) -> CommandResult {
    let table_at_start = pane_top_mode_has_key_table(ctx, pane_info.id);
    let per_round: usize = pass_keys
        .iter()
        .map(|pass| match pass {
            PassKey::MouseName { literal, .. } if !table_at_start => literal.len(),
            PassKey::Key(_) | PassKey::MouseName { .. } => 1,
        })
        .sum();
    if per_round.saturating_mul(repeat as usize) > SEND_KEYS_DISPATCH_MAX {
        ctx.record_difference(DIFFERENCE_DISPATCH_LIMIT);
        return CommandResult::Error(dispatch_limit_error());
    }
    let mut batches = Vec::new();
    for _ in 0..repeat {
        for pass in pass_keys {
            if let ControlFlow::Break(result) =
                dispatch_pass_key(ctx, pane_info, pass, &mut batches)
            {
                return result;
            }
        }
    }
    queue_dispatched_batches(ctx, batches);
    CommandResult::Done
}

fn pane_top_mode_has_key_table(ctx: &CommandContext<'_>, pane: PaneId) -> bool {
    ctx.modes()
        .pane_top_mode(pane)
        .is_some_and(crate::modes::PaneModeKind::is_copy_or_view)
}

fn dispatch_pass_key(
    ctx: &mut CommandContext<'_>,
    pane_info: PaneTargetInfo,
    pass: &PassKey,
    batches: &mut Vec<DispatchedBatch>,
) -> ControlFlow<CommandResult> {
    match pass {
        PassKey::Key(key) => dispatch_key_to_pane_mode(ctx, pane_info, *key, batches),
        PassKey::MouseName { key, literal } => {
            if pane_top_mode_has_key_table(ctx, pane_info.id) {
                return dispatch_key_to_pane_mode(ctx, pane_info, *key, batches);
            }
            for &literal_key in literal {
                dispatch_key_to_pane_mode(ctx, pane_info, literal_key, batches)?;
            }
            ControlFlow::Continue(())
        }
    }
}

fn dispatch_key_to_pane_mode(
    ctx: &mut CommandContext<'_>,
    pane_info: PaneTargetInfo,
    key: KeyCode,
    batches: &mut Vec<DispatchedBatch>,
) -> ControlFlow<CommandResult> {
    match ctx.modes().pane_top_mode(pane_info.id) {
        Some(kind) if kind.is_copy_or_view() => {
            let table_name = crate::modes::pane_copy_mode_table(ctx.options(), pane_info.id);
            dispatch_copy_table_key(ctx, table_name, key, ctx.target_client(), batches);
            ControlFlow::Continue(())
        }
        Some(_) => deliver_key_to_pane_mode(ctx, pane_info, key, batches),
        None => match send_single_key_to_pane(ctx, pane_info, key, 1) {
            CommandResult::Done => ControlFlow::Continue(()),
            other => ControlFlow::Break(other),
        },
    }
}

fn deliver_key_to_pane_mode(
    ctx: &mut CommandContext<'_>,
    pane_info: PaneTargetInfo,
    key: KeyCode,
    batches: &mut Vec<DispatchedBatch>,
) -> ControlFlow<CommandResult> {
    let Some(client) = ctx.target_client() else {
        return ControlFlow::Continue(());
    };
    let mut step = crate::modes::deliver_pane_mode_key(ctx.stores_mut(), client, pane_info.id, key);
    let (stores, output, next_req) = ctx.client_parts();
    let _ = crate::commands::client_commands::apply_tree_client_detach(
        stores, output, next_req, &mut step,
    );
    for quirk in step.differences {
        ctx.record_difference(quirk);
    }
    ctx.emit_staged_requests(&mut step.requests);
    if let Some(reason) = step.not_built {
        return ControlFlow::Break(CommandResult::NotBuilt(reason));
    }
    if let Some(err) = step.error {
        return ControlFlow::Break(CommandResult::Error(err));
    }
    for batch in step.commands {
        batches.push(DispatchedBatch {
            commands: batch.commands.to_vec(),
            client: Some(client),
            current: batch.current,
            event_key: batch.event_key,
        });
    }
    ControlFlow::Continue(())
}

fn dispatch_copy_table_key(
    ctx: &CommandContext<'_>,
    table_name: &[u8],
    key: KeyCode,
    client: Option<ClientId>,
    batches: &mut Vec<DispatchedBatch>,
) {
    let Some(commands) = ctx
        .keys()
        .binding(table_name, key.normalize())
        .map(|view| view.commands.to_vec())
    else {
        return;
    };
    if !commands.is_empty() {
        batches.push(DispatchedBatch {
            commands,
            client,
            current: *ctx.target(),
            event_key: key,
        });
    }
}

fn queue_dispatched_batches(ctx: &mut CommandContext<'_>, batches: Vec<DispatchedBatch>) {
    for batch in batches {
        ctx.insert_after_key_dispatch(batch.commands, batch.client, batch.current, batch.event_key);
    }
}

fn decode_pass_keys(ctx: &CommandContext<'_>, mode: SendMode) -> Vec<PassKey> {
    let mut keys = Vec::new();
    for bytes in ctx.positional_texts() {
        let text = c_string(&bytes);
        match mode {
            SendMode::Hex => {
                if let Some(key) = parse_hex_literal(text) {
                    keys.push(PassKey::Key(key));
                }
            }
            SendMode::Literal => keys.extend(literal_keys(text).into_iter().map(PassKey::Key)),
            SendMode::Named => match KeyCode::parse(text) {
                KeyParse::Key(key) if key.is_mouse() => keys.push(PassKey::MouseName {
                    key,
                    literal: literal_keys(text),
                }),
                KeyParse::Key(key) if key != KeyCode::NONE => keys.push(PassKey::Key(key)),
                KeyParse::Unknown | KeyParse::Key(_) => {
                    keys.extend(literal_keys(text).into_iter().map(PassKey::Key));
                }
            },
        }
    }
    keys
}

fn literal_keys(text: &[u8]) -> Vec<KeyCode> {
    let mut keys = Vec::new();
    push_literal_keys(text, &mut keys);
    keys
}

fn push_literal_keys(text: &[u8], out: &mut Vec<KeyCode>) {
    let mut index = 0usize;
    while index < text.len() {
        let rest = &text[index..];
        let first = rest[0];
        if first <= 0x7f {
            out.push(KeyCode::from_raw(u64::from(first)));
            index += 1;
            continue;
        }
        if let Some((ch, len)) = decode_utf8_prefix(rest) {
            out.push(KeyCode::from_unicode(ch));
            index += len;
        } else {
            out.push(KeyCode::from_raw_non_ascii_byte(first));
            index += 1;
        }
    }
}

fn decode_utf8_prefix(bytes: &[u8]) -> Option<(char, usize)> {
    let expected = match *bytes.first()? {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    let slice = bytes.get(..expected)?;
    let text = std::str::from_utf8(slice).ok()?;
    let ch = text.chars().next()?;
    (ch.len_utf8() == expected).then_some((ch, expected))
}

fn exec_send_keys_pane(
    ctx: &mut CommandContext<'_>,
    pane_info: PaneTargetInfo,
    mode: SendMode,
    repeat: u32,
) -> CommandResult {
    let Some(pane_meta) = ctx.pane_meta(pane_info.id) else {
        return CommandResult::Done;
    };
    if !pane_accepts_input(pane_info.flags, pane_meta) {
        return CommandResult::Done;
    }
    let mut slots = build_pane_write_slots(ctx, pane_info, pane_meta.key_modes);
    let args: Vec<Vec<u8>> = ctx
        .positional_texts()
        .into_iter()
        .map(|bytes| c_string(&bytes).to_vec())
        .collect();
    let mut differences = Vec::new();
    for arg in &args {
        encode_argument_to_panes(arg, mode, &mut slots, &mut differences);
    }
    for quirk in differences {
        ctx.record_difference(quirk);
    }
    emit_repeated_pane_writes(ctx, &slots, repeat)
}

fn send_single_key_to_pane(
    ctx: &mut CommandContext<'_>,
    pane_info: PaneTargetInfo,
    key: KeyCode,
    repeat: u32,
) -> CommandResult {
    if key.is_mouse() {
        return CommandResult::Done;
    }
    let Some(pane_meta) = ctx.pane_meta(pane_info.id) else {
        return CommandResult::Done;
    };
    if !pane_accepts_input(pane_info.flags, pane_meta) {
        return CommandResult::Done;
    }
    let mut slots = build_pane_write_slots(ctx, pane_info, pane_meta.key_modes);
    let (target, synced) = slots.split_first_mut().expect("target slot present");
    match encode_key(key, target.modes, &mut target.bytes) {
        EncodeOutcome::Accepted => {
            for slot in synced {
                let _ = encode_key(key, slot.modes, &mut slot.bytes);
            }
        }
        EncodeOutcome::Rejected { difference } => {
            if let Some(diff) = difference {
                ctx.record_difference(diff.quirk_id());
            }
        }
    }
    emit_repeated_pane_writes(ctx, &slots, repeat)
}

fn build_pane_write_slots(
    ctx: &mut CommandContext<'_>,
    pane_info: PaneTargetInfo,
    raw_target_modes: PaneKeyModes,
) -> Vec<PaneWriteSlot> {
    let target_modes = effective_pane_modes(ctx.options(), raw_target_modes);
    let mut slots = vec![PaneWriteSlot {
        pane: pane_info.id,
        modes: target_modes,
        bytes: Vec::new(),
    }];
    let synced = collect_synced_panes(ctx, pane_info.window, pane_info.id);
    for (pane, modes) in synced {
        slots.push(PaneWriteSlot {
            pane,
            modes,
            bytes: Vec::new(),
        });
    }
    slots
}

fn encode_argument_to_panes(
    text: &[u8],
    mode: SendMode,
    slots: &mut [PaneWriteSlot],
    differences: &mut Vec<&'static str>,
) {
    let (target, synced) = slots.split_first_mut().expect("target slot present");
    match mode {
        SendMode::Hex => {
            if let Some(key) = parse_hex_literal(text)
                && matches!(
                    encode_key(key, target.modes, &mut target.bytes),
                    EncodeOutcome::Accepted
                )
            {
                for slot in synced {
                    let _ = encode_key(key, slot.modes, &mut slot.bytes);
                }
            }
        }
        SendMode::Literal => {
            encode_literal_text(text, target.modes, &mut target.bytes);
            for slot in synced {
                encode_literal_text(text, slot.modes, &mut slot.bytes);
            }
        }
        SendMode::Named => match KeyCode::parse(text) {
            KeyParse::Unknown => {
                encode_literal_text(text, target.modes, &mut target.bytes);
                for slot in synced {
                    encode_literal_text(text, slot.modes, &mut slot.bytes);
                }
            }
            KeyParse::Key(key) => {
                if key == KeyCode::NONE || key.is_mouse() {
                    encode_literal_text(text, target.modes, &mut target.bytes);
                    for slot in synced {
                        encode_literal_text(text, slot.modes, &mut slot.bytes);
                    }
                    return;
                }
                match encode_key(key, target.modes, &mut target.bytes) {
                    EncodeOutcome::Accepted => {
                        for slot in synced {
                            let _ = encode_key(key, slot.modes, &mut slot.bytes);
                        }
                    }
                    EncodeOutcome::Rejected { difference } => {
                        if let Some(diff) = difference {
                            push_unique_str(differences, diff.quirk_id());
                        }
                        encode_literal_text(text, target.modes, &mut target.bytes);
                        for slot in synced {
                            encode_literal_text(text, slot.modes, &mut slot.bytes);
                        }
                    }
                }
            }
        },
    }
}

fn emit_repeated_pane_writes(
    ctx: &mut CommandContext<'_>,
    slots: &[PaneWriteSlot],
    repeat: u32,
) -> CommandResult {
    let repeat_usize = repeat as usize;
    let mut total_bytes = 0usize;
    let mut non_empty = 0u32;
    for slot in slots {
        if slot.bytes.is_empty() {
            continue;
        }
        let Some(slot_total) = slot.bytes.len().checked_mul(repeat_usize) else {
            ctx.record_difference(DIFFERENCE_PANE_WRITE_LIMIT);
            return CommandResult::Error(pane_write_limit_error());
        };
        let Some(next_total) = total_bytes.checked_add(slot_total) else {
            ctx.record_difference(DIFFERENCE_PANE_WRITE_LIMIT);
            return CommandResult::Error(pane_write_limit_error());
        };
        if next_total > PANE_WRITE_BYTES_MAX {
            ctx.record_difference(DIFFERENCE_PANE_WRITE_LIMIT);
            return CommandResult::Error(pane_write_limit_error());
        }
        total_bytes = next_total;
        non_empty = non_empty.saturating_add(1);
    }
    if non_empty == 0 {
        return CommandResult::Done;
    }
    if !ctx.has_output_room(non_empty) {
        return CommandResult::Error(OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
    }
    for slot in slots {
        if slot.bytes.is_empty() {
            continue;
        }
        let mut data = Vec::with_capacity(slot.bytes.len() * repeat_usize);
        for _ in 0..repeat_usize {
            data.extend_from_slice(&slot.bytes);
        }
        let _ = ctx
            .emit_request(RequestKind::WritePane {
                pane: slot.pane,
                data,
            })
            .expect("output room checked before pane writes");
    }
    CommandResult::Done
}

fn collect_synced_panes(
    ctx: &mut CommandContext<'_>,
    window_id: WindowId,
    target_pane: PaneId,
) -> Vec<(PaneId, PaneKeyModes)> {
    if !is_synchronize_panes(ctx.options(), target_pane) {
        return Vec::new();
    }
    let window_panes = ctx.collect_window_panes_scratch(window_id);
    let mut synced = Vec::new();
    for other_id in window_panes {
        if other_id == target_pane {
            continue;
        }
        let Some(detail) = ctx.state().pane_detail(other_id) else {
            continue;
        };
        let Some(meta) = ctx.pane_meta(other_id) else {
            continue;
        };
        if !pane_accepts_input(detail.flags, meta)
            || !detail.flags.contains(PaneFlags::VISIBLE)
            || ctx.modes().pane_copy_mode(other_id).is_some()
            || !is_synchronize_panes(ctx.options(), other_id)
        {
            continue;
        }
        let modes = effective_pane_modes(ctx.options(), meta.key_modes);
        synced.push((other_id, modes));
    }
    synced
}

fn pane_accepts_input(flags: PaneFlags, meta: &PaneMeta) -> bool {
    flags.contains(PaneFlags::HAS_PTY) && meta.dead_status.is_none() && !meta.input_off
}

fn pane_target_info(ctx: &CommandContext<'_>, pane_id: PaneId) -> Option<PaneTargetInfo> {
    let detail = ctx.state().pane_detail(pane_id)?;
    Some(PaneTargetInfo {
        id: detail.id,
        window: detail.window,
        flags: detail.flags,
    })
}

fn effective_pane_modes(options: &OptionStore, base: PaneKeyModes) -> PaneKeyModes {
    let mut modes = base;
    let opt_backspace = option_key(options, Node::Server, b"backspace", KeyCode::from_raw(0x7f));
    if opt_backspace != KeyCode::from_raw(0x7f) {
        modes.backspace = opt_backspace;
    }
    let opt_ext_fmt = option_choice(options, Node::Server, b"extended-keys-format", 1);
    if opt_ext_fmt == 0 {
        modes.extended_keys_format = ExtendedKeysFormat::CsiU;
    }
    let opt_ext_keys = option_choice(options, Node::Server, b"extended-keys", 0);
    if opt_ext_keys == 2 && modes.extended_keys == ExtendedKeysMode::Standard {
        modes.extended_keys = ExtendedKeysMode::Mode1;
    }
    modes
}

fn is_synchronize_panes(options: &OptionStore, pane_id: PaneId) -> bool {
    option_flag(
        options,
        Node::Pane(OptPaneId(pane_id.raw())),
        b"synchronize-panes",
        false,
    )
}

fn session_prefix_key(
    options: &OptionStore,
    session_id: SessionId,
    choice: PrefixChoice,
) -> KeyCode {
    let node = Node::Session(OptSessionId(session_id.raw()));
    match choice {
        PrefixChoice::Primary => option_key(options, node, b"prefix", keys::DEFAULT_PREFIX),
        PrefixChoice::Secondary => option_key(options, node, b"prefix2", KeyCode::NONE),
    }
}

fn client_default_key_table(ctx: &CommandContext<'_>, client_id: ClientId) -> Vec<u8> {
    let Some(session_id) = ctx.state().client(client_id).and_then(|c| c.session) else {
        return ROOT_TABLE.to_vec();
    };
    let name = option_string(
        ctx.options(),
        Node::Session(OptSessionId(session_id.raw())),
        b"key-table",
        ROOT_TABLE,
    );
    if name.is_empty() {
        ROOT_TABLE.to_vec()
    } else {
        name.to_vec()
    }
}

fn is_terminal_target_client(ctx: &CommandContext<'_>) -> bool {
    ctx.target_client()
        .and_then(|id| ctx.client_meta(id))
        .is_some_and(|meta| meta.kind == ClientKind::Terminal)
}

fn option_key(options: &OptionStore, node: Node, name: &[u8], default: KeyCode) -> KeyCode {
    match options.get(node, name) {
        Some((_, entry)) => match &entry.value {
            OptionValue::Scalar(ScalarValue::Key(code)) => *code,
            _ => default,
        },
        None => default,
    }
}

fn option_choice(options: &OptionStore, node: Node, name: &[u8], default: u32) -> u32 {
    match options.get(node, name) {
        Some((_, entry)) => match &entry.value {
            OptionValue::Scalar(ScalarValue::Choice(value)) => *value,
            _ => default,
        },
        None => default,
    }
}

fn option_flag(options: &OptionStore, node: Node, name: &[u8], default: bool) -> bool {
    match options.get(node, name) {
        Some((_, entry)) => match &entry.value {
            OptionValue::Scalar(ScalarValue::Flag(value)) => *value,
            _ => default,
        },
        None => default,
    }
}

fn option_string<'a>(
    options: &'a OptionStore,
    node: Node,
    name: &[u8],
    default: &'a [u8],
) -> &'a [u8] {
    match options.get(node, name) {
        Some((_, entry)) => match &entry.value {
            OptionValue::Scalar(ScalarValue::String(bytes)) => c_string(bytes),
            _ => default,
        },
        None => default,
    }
}

fn record_key_differences(ctx: &mut CommandContext<'_>, differences: &[KeyDifference]) {
    for &diff in differences {
        ctx.record_difference(diff.quirk_id());
    }
}

fn push_unique_str(list: &mut Vec<&'static str>, value: &'static str) {
    if !list.contains(&value) {
        list.push(value);
    }
}

fn no_table_error(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b"table ".len() + name.len() + b" doesn't exist".len());
    out.extend_from_slice(b"table ");
    out.extend_from_slice(name);
    out.extend_from_slice(b" doesn't exist");
    out
}

fn pane_write_limit_error() -> Vec<u8> {
    format!("pane write too large (max {PANE_WRITE_BYTES_MAX} bytes)").into_bytes()
}

fn dispatch_limit_error() -> Vec<u8> {
    format!("too many keys dispatched in one command (max {SEND_KEYS_DISPATCH_MAX})").into_bytes()
}

fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}
