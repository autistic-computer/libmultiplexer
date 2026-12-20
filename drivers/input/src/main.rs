mod engine_mode;

use std::{
    collections::BTreeMap,
    env,
    io::{self, BufRead, BufReader, BufWriter, Write},
    process,
};

use multiplexer_input::{
    KeyAction, KeyContext, KeyOptions, MouseButton, MouseEncoding, MouseEventKind, MouseFormatVars,
    MouseModifiers, MouseView, PaneMouseModes, PaneScrollbar, PaneView, RawMouseEvent,
    RoutingState, ScrollbarPosition, TABLE_ACTIVITY_MAX, TableActivity, TableName, WindowLinkId,
    WindowPaneSummary, on_deadline, route_double_click, route_key, route_mouse,
};
use multiplexer_state::keys::{
    BINDINGS_PER_TABLE_MAX, BindRequest, COMMAND_BYTES_MAX, DEFAULT_PREFIX, Limits, NOTE_BYTES_MAX,
    PaneKeyModes, Repeat, Store, TABLE_NAME_BYTES_MAX, TABLES_MAX, TOTAL_BYTES_MAX, encode_key,
};
use multiplexer_text::key::{DRAGGING, KeyCode, KeyParse};
use multiplexer_view::{
    CellStyle, ClickableRange, ColourMode, PaneBorderLines, PaneBorderStatus, StatusBarLayout,
    StatusDrawBuffer, StatusDrawInput, StatusPosition, draw_status_line, parse_style,
    status_bar_layout,
};

struct BindingSpec {
    table: Vec<u8>,
    repeat: Repeat,
    key: Vec<u8>,
    command: Vec<u8>,
}

struct PaneSpec {
    id: u32,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    active: bool,
    visible: bool,
    floating: bool,
    scrollbar: Option<PaneScrollbar>,
    mouse_modes: PaneMouseModes,
}

struct ClientSlot {
    state: RoutingState,
    read_only: bool,
}

enum EventPayload {
    Key { client: String, key: KeyCode },
    Mouse(RawMouseEvent),
    CheckTables,
    StatusUpdate { index: u32, expanded: Vec<u8> },
}

struct TimedEvent {
    time_ms: u64,
    payload: EventPayload,
}

struct OutputLog {
    hits: Vec<String>,
    tables: Vec<String>,
    pane_bytes: BTreeMap<u32, Vec<u8>>,
}

struct Scenario {
    client_width: u32,
    client_height: u32,
    window_id: u32,
    window_width: u32,
    window_height: u32,
    session_id: u32,
    offset_x: u32,
    offset_y: u32,
    border_status: PaneBorderStatus,
    scrollbar_position: ScrollbarPosition,
    status_lines: u32,
    status_position: StatusPosition,
    status_style: CellStyle,
    prefix: KeyCode,
    prefix2: KeyCode,
    key_table: Vec<u8>,
    repeat_time_ms: u32,
    initial_repeat_time_ms: u32,
    prefix_timeout_ms: u32,
    assume_paste_time_ms: u32,
    mouse: bool,
    terminal_bracketed_paste: bool,
    clients: BTreeMap<String, bool>,
    panes: Vec<PaneSpec>,
    tracked_panes: Vec<u32>,
    window_links: Vec<WindowLinkId>,
    session_ids: Vec<u32>,
    status_formats: BTreeMap<u32, Vec<u8>>,
    bindings: Vec<BindingSpec>,
    events: Vec<TimedEvent>,
    finish_ms: u64,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            client_width: 80,
            client_height: 24,
            window_id: 0,
            window_width: 80,
            window_height: 23,
            session_id: 0,
            offset_x: 0,
            offset_y: 0,
            border_status: PaneBorderStatus::Off,
            scrollbar_position: ScrollbarPosition::Right,
            status_lines: 1,
            status_position: StatusPosition::Bottom,
            status_style: CellStyle::DEFAULT,
            prefix: DEFAULT_PREFIX,
            prefix2: KeyCode::NONE,
            key_table: b"root".to_vec(),
            repeat_time_ms: 500,
            initial_repeat_time_ms: 0,
            prefix_timeout_ms: 0,
            assume_paste_time_ms: 0,
            mouse: false,
            terminal_bracketed_paste: true,
            clients: BTreeMap::new(),
            panes: Vec::new(),
            tracked_panes: Vec::new(),
            window_links: Vec::new(),
            session_ids: Vec::new(),
            status_formats: BTreeMap::new(),
            bindings: Vec::new(),
            events: Vec::new(),
            finish_ms: 0,
        }
    }
}

fn main() {
    let engine = env::args().nth(1).as_deref() == Some("--engine");
    let result = if engine {
        let stdin = io::stdin();
        let stdout = io::stdout();
        let mut out = BufWriter::new(stdout.lock());
        engine_mode::run_engine_mode(BufReader::new(stdin.lock()), &mut out)
            .and_then(|()| out.flush().map_err(|err| err.to_string()))
    } else {
        run()
    };
    if let Err(err) = result {
        eprintln!("error: {err}");
        process::exit(1);
    }
}

fn build_status_ranges(
    scenario: &Scenario,
    bar: &StatusBarLayout,
    status_formats: &BTreeMap<u32, Vec<u8>>,
) -> Result<Vec<Vec<ClickableRange>>, String> {
    let mut status_ranges_owned = Vec::new();
    let mut draw_buf = StatusDrawBuffer::new();
    for idx in 0..bar.status_lines {
        let expanded = status_formats.get(&idx).map_or(&[][..], Vec::as_slice);
        let draw_input = StatusDrawInput {
            expanded,
            width: scenario.client_width,
            base_style: scenario.status_style,
            colour_mode: ColourMode::Normal,
        };
        draw_status_line(&draw_input, &mut draw_buf).map_err(|err| err.to_string())?;
        status_ranges_owned.push(draw_buf.ranges().to_vec());
    }
    Ok(status_ranges_owned)
}

fn build_mouse_view<'src>(
    scenario: &'src Scenario,
    bar: &StatusBarLayout,
    status_range_slices: &'src [&'src [ClickableRange]],
    pane_views: &'src [PaneView],
    active_pane: Option<u32>,
) -> MouseView<'src> {
    MouseView {
        session_id: scenario.session_id,
        window_id: scenario.window_id,
        client_width: scenario.client_width,
        client_height: scenario.client_height,
        window_width: scenario.window_width,
        window_height: scenario.window_height,
        offset_x: scenario.offset_x,
        offset_y: scenario.offset_y,
        status_bar: bar.clone(),
        status_ranges: status_range_slices,
        border_status: scenario.border_status,
        scrollbar_position: scenario.scrollbar_position,
        panes: pane_views,
        border_ranges: &[],
        active_pane,
        window_links: &scenario.window_links,
        session_ids: &scenario.session_ids,
        all_pane_ids: &scenario.tracked_panes,
    }
}

fn run() -> Result<(), String> {
    let stdin = io::stdin();
    let scenario = read_scenario(BufReader::new(stdin.lock()))?;

    let store = build_key_store(&scenario)?;
    let bar = status_bar_layout(
        scenario.client_height,
        scenario.status_lines,
        scenario.status_position,
    )
    .map_err(|err| err.to_string())?;

    let mut status_formats = scenario.status_formats.clone();
    let mut status_ranges_owned = build_status_ranges(&scenario, &bar, &status_formats)?;

    let pane_views: Vec<PaneView> = scenario
        .panes
        .iter()
        .map(|pane| PaneView {
            id: pane.id,
            x: pane.x,
            y: pane.y,
            width: pane.width,
            height: pane.height,
            visible: pane.visible,
            floating: pane.floating,
            border_lines: PaneBorderLines::Single,
            border_status: None,
            scrollbar: pane.scrollbar,
            border_ranges_start: 0,
            border_ranges_len: 0,
            mouse_modes: pane.mouse_modes,
        })
        .collect();
    let active_pane = scenario
        .panes
        .iter()
        .find(|pane| pane.active)
        .map(|pane| pane.id);
    let active_pane_modes = scenario
        .panes
        .iter()
        .find(|pane| pane.active)
        .map(|pane| pane.mouse_modes);

    let options = KeyOptions {
        prefix: scenario.prefix,
        prefix2: scenario.prefix2,
        key_table: &scenario.key_table,
        repeat_time_ms: scenario.repeat_time_ms,
        initial_repeat_time_ms: scenario.initial_repeat_time_ms,
        prefix_timeout_ms: scenario.prefix_timeout_ms,
        assume_paste_time_ms: scenario.assume_paste_time_ms,
        mouse: scenario.mouse,
        terminal_bracketed_paste: scenario.terminal_bracketed_paste,
    };

    let mut clients: BTreeMap<String, ClientSlot> = BTreeMap::new();
    if scenario.clients.is_empty() {
        clients.insert(
            "A".to_owned(),
            ClientSlot {
                state: RoutingState::new(),
                read_only: false,
            },
        );
    } else {
        for (name, &read_only) in &scenario.clients {
            clients.insert(
                name.clone(),
                ClientSlot {
                    state: RoutingState::new(),
                    read_only,
                },
            );
        }
    }

    let mut table_activity =
        TableActivity::try_new(TABLE_ACTIVITY_MAX).map_err(|err| err.to_string())?;

    let mut pane_bytes: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    for pane in &scenario.panes {
        pane_bytes.entry(pane.id).or_default();
    }
    for &id in &scenario.tracked_panes {
        pane_bytes.entry(id).or_default();
    }

    let mut log = OutputLog {
        hits: Vec::new(),
        tables: Vec::new(),
        pane_bytes,
    };
    let mut last_time = 0u64;

    for ev in &scenario.events {
        last_time = last_time.max(ev.time_ms);
        {
            let status_range_slices: Vec<&[ClickableRange]> =
                status_ranges_owned.iter().map(Vec::as_slice).collect();
            let view = build_mouse_view(
                &scenario,
                &bar,
                &status_range_slices,
                &pane_views,
                active_pane,
            );
            drain_all_deadlines(
                &mut clients,
                &mut table_activity,
                ev.time_ms,
                active_pane,
                &options,
                &store,
                &view,
                active_pane_modes,
                &mut log,
            )?;
        }
        match &ev.payload {
            EventPayload::Key { client, key } => {
                let slot = clients
                    .get_mut(client)
                    .ok_or_else(|| format!("unknown client '{client}'"))?;
                let key_ctx = KeyContext {
                    read_only: slot.read_only,
                    ..KeyContext::for_pane(active_pane)
                };
                let outcome = route_key(
                    &slot.state,
                    &mut table_activity,
                    *key,
                    ev.time_ms,
                    &key_ctx,
                    &options,
                    &store,
                )
                .map_err(|err| err.to_string())?;
                slot.state = outcome.state;
                record_action(
                    outcome.action,
                    None,
                    active_pane_modes,
                    &store,
                    &mut slot.state,
                    &mut log,
                )?;
            }
            EventPayload::Mouse(raw_mouse) => {
                let status_range_slices: Vec<&[ClickableRange]> =
                    status_ranges_owned.iter().map(Vec::as_slice).collect();
                let view = build_mouse_view(
                    &scenario,
                    &bar,
                    &status_range_slices,
                    &pane_views,
                    active_pane,
                );
                let slot = clients
                    .get_mut("A")
                    .ok_or_else(|| "missing default client A".to_owned())?;
                let mout = route_mouse(&slot.state, *raw_mouse, ev.time_ms, &view)
                    .map_err(|err| err.to_string())?;
                slot.state = mout.state;
                if mout.key != KeyCode::UNKNOWN && mout.key.base() != DRAGGING {
                    let mctx = KeyContext {
                        pane: mout.target_pane,
                        read_only: slot.read_only,
                        ..KeyContext::for_pane(active_pane)
                    };
                    let kout = route_key(
                        &slot.state,
                        &mut table_activity,
                        mout.key,
                        ev.time_ms,
                        &mctx,
                        &options,
                        &store,
                    )
                    .map_err(|err| err.to_string())?;
                    slot.state = kout.state;
                    record_action(
                        kout.action,
                        Some(mout.vars),
                        active_pane_modes,
                        &store,
                        &mut slot.state,
                        &mut log,
                    )?;
                }
            }
            EventPayload::CheckTables => {
                let default_table = if scenario.key_table.is_empty() {
                    b"root".as_slice()
                } else {
                    scenario.key_table.as_slice()
                };
                for (name, slot) in &clients {
                    let tbl = String::from_utf8_lossy(slot.state.active_table(default_table));
                    log.tables.push(format!("{name} {tbl}"));
                }
            }
            EventPayload::StatusUpdate { index, expanded } => {
                status_formats.insert(*index, expanded.clone());
                status_ranges_owned = build_status_ranges(&scenario, &bar, &status_formats)?;
            }
        }
    }

    let final_ms = scenario.finish_ms.max(last_time);
    {
        let status_range_slices: Vec<&[ClickableRange]> =
            status_ranges_owned.iter().map(Vec::as_slice).collect();
        let view = build_mouse_view(
            &scenario,
            &bar,
            &status_range_slices,
            &pane_views,
            active_pane,
        );
        drain_all_deadlines(
            &mut clients,
            &mut table_activity,
            final_ms,
            active_pane,
            &options,
            &store,
            &view,
            active_pane_modes,
            &mut log,
        )?;
    }

    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    for hit in &log.hits {
        writeln!(out, "HIT {hit}").map_err(|err| err.to_string())?;
    }
    for (pane_id, bytes) in &log.pane_bytes {
        writeln!(out, "PANE %{pane_id} {}", encode_hex(bytes)).map_err(|err| err.to_string())?;
    }
    for table in &log.tables {
        writeln!(out, "TABLE {table}").map_err(|err| err.to_string())?;
    }
    out.flush().map_err(|err| err.to_string())
}

fn drain_all_deadlines(
    clients: &mut BTreeMap<String, ClientSlot>,
    table_activity: &mut TableActivity,
    target_ms: u64,
    active_pane: Option<u32>,
    options: &KeyOptions<'_>,
    store: &Store,
    view: &MouseView<'_>,
    active_pane_modes: Option<PaneMouseModes>,
    log: &mut OutputLog,
) -> Result<(), String> {
    for slot in clients.values_mut() {
        let key_ctx = KeyContext {
            read_only: slot.read_only,
            ..KeyContext::for_pane(active_pane)
        };
        drain_deadlines(
            &mut slot.state,
            table_activity,
            target_ms,
            &key_ctx,
            options,
            store,
            view,
            active_pane_modes,
            log,
        )?;
    }
    Ok(())
}

fn drain_deadlines(
    state: &mut RoutingState,
    table_activity: &mut TableActivity,
    target_ms: u64,
    key_ctx: &KeyContext<'_>,
    options: &KeyOptions<'_>,
    store: &Store,
    view: &MouseView<'_>,
    active_pane_modes: Option<PaneMouseModes>,
    log: &mut OutputLog,
) -> Result<(), String> {
    let mut guard = 0u32;
    while let Some(deadline) = state.next_deadline_ms() {
        if deadline > target_ms {
            break;
        }
        guard += 1;
        if guard > 1_024 {
            return Err("deadline loop exceeded safety bound".to_owned());
        }
        let dl = on_deadline(state, table_activity, options.key_table, deadline)
            .map_err(|err| err.to_string())?;
        *state = dl.state;
        if let Some(pending) = dl.double_click {
            let dc = route_double_click(state, pending, view).map_err(|err| err.to_string())?;
            *state = dc.state;
            if dc.key != KeyCode::UNKNOWN {
                let mctx = KeyContext {
                    pane: dc.target_pane,
                    ..*key_ctx
                };
                let kout = route_key(
                    state,
                    table_activity,
                    dc.key,
                    deadline,
                    &mctx,
                    options,
                    store,
                )
                .map_err(|err| err.to_string())?;
                *state = kout.state;
                record_action(
                    kout.action,
                    Some(dc.vars),
                    active_pane_modes,
                    store,
                    state,
                    log,
                )?;
            }
        }
    }
    Ok(())
}

fn record_action(
    action: KeyAction<'_>,
    mouse_vars: Option<MouseFormatVars>,
    active_pane_modes: Option<PaneMouseModes>,
    store: &Store,
    state: &mut RoutingState,
    log: &mut OutputLog,
) -> Result<(), String> {
    match action {
        KeyAction::RunBinding { binding, .. } => {
            let cmd_str = String::from_utf8_lossy(binding.command);
            let mut parts = cmd_str.split('\t');
            let tag = parts.next().unwrap_or("");
            let switch_table = parts.next();

            let line = format_hit(tag, mouse_vars, active_pane_modes);
            log.hits.push(line);

            if let Some(table_name) = switch_table
                && store.has_table(table_name.as_bytes())
            {
                let parsed =
                    TableName::try_new(table_name.as_bytes()).map_err(|err| err.to_string())?;
                *state = state.with_table(parsed);
            }
        }
        KeyAction::SendToPane { pane, key } | KeyAction::PasteToPane { pane, key } => {
            let buf = log.pane_bytes.entry(pane).or_default();
            let _ = encode_key(key, PaneKeyModes::standard(), buf);
        }
        KeyAction::Drop => {}
    }
    Ok(())
}

fn format_hit(
    tag: &str,
    mouse_vars: Option<MouseFormatVars>,
    active_pane_modes: Option<PaneMouseModes>,
) -> String {
    if let Some(vars) = mouse_vars {
        let mx = opt_u32(vars.mouse_x);
        let my = opt_u32(vars.mouse_y);
        let mp = vars
            .mouse_pane
            .map_or_else(String::new, |id| format!("%{id}"));
        let msl = opt_u32(vars.mouse_status_line);
        let msr = vars.mouse_status_range.map_or_else(String::new, |r| {
            String::from_utf8_lossy(r.as_bytes()).into_owned()
        });
        let f_all = opt_bool(vars.mouse_all_flag());
        let f_any = opt_bool(vars.mouse_any_flag());
        let f_btn = opt_bool(vars.mouse_button_flag());
        let f_sgr = opt_bool(vars.mouse_sgr_flag());
        let f_std = opt_bool(vars.mouse_standard_flag());
        let f_utf8 = opt_bool(vars.mouse_utf8_flag());
        format!("{tag}|{mx}|{my}|{mp}|{msl}|{msr}|{f_all}|{f_any}|{f_btn}|{f_sgr}|{f_std}|{f_utf8}")
    } else {
        let f_all = opt_bool(active_pane_modes.map(PaneMouseModes::all));
        let f_any = opt_bool(active_pane_modes.map(PaneMouseModes::any));
        let f_btn = opt_bool(active_pane_modes.map(PaneMouseModes::button));
        let f_sgr = opt_bool(active_pane_modes.map(PaneMouseModes::sgr));
        let f_std = opt_bool(active_pane_modes.map(PaneMouseModes::standard));
        let f_utf8 = opt_bool(active_pane_modes.map(PaneMouseModes::utf8));
        format!("{tag}||||||{f_all}|{f_any}|{f_btn}|{f_sgr}|{f_std}|{f_utf8}")
    }
}

fn opt_u32(val: Option<u32>) -> String {
    val.map_or_else(String::new, |n| n.to_string())
}

fn opt_bool(val: Option<bool>) -> &'static str {
    match val {
        Some(true) => "1",
        Some(false) => "0",
        None => "",
    }
}

fn build_key_store(scenario: &Scenario) -> Result<Store, String> {
    let limits = Limits {
        tables: TABLES_MAX,
        bindings_per_table: BINDINGS_PER_TABLE_MAX,
        table_name_bytes: TABLE_NAME_BYTES_MAX,
        note_bytes: NOTE_BYTES_MAX,
        command_bytes: COMMAND_BYTES_MAX,
        total_bytes: TOTAL_BYTES_MAX,
    };
    let mut store = Store::try_new(limits).map_err(|err| err.to_string())?;
    store.with_command_client().map_err(|err| err.to_string())?;
    for binding in &scenario.bindings {
        let out = store.bind_key(BindRequest {
            table: &binding.table,
            key: &binding.key,
            note: None,
            repeat: binding.repeat,
            command: Some(&binding.command),
        });
        if let Err(failure) = out.result {
            return Err(format!("bind failed: {failure:?}"));
        }
    }
    Ok(store)
}

fn read_scenario<R: BufRead>(mut reader: R) -> Result<Scenario, String> {
    let mut scenario = Scenario::default();
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).map_err(|err| err.to_string())?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        parse_line(&mut scenario, trimmed)?;
    }
    Ok(scenario)
}

fn parse_line(scenario: &mut Scenario, line: &str) -> Result<(), String> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    match parts.as_slice() {
        ["client", w, h] => {
            scenario.client_width = parse_u32(w)?;
            scenario.client_height = parse_u32(h)?;
        }
        ["client-add", name, ro] => {
            scenario.clients.insert((*name).to_owned(), parse_flag(ro)?);
        }
        ["window", id, w, h] => {
            scenario.window_id = parse_prefixed_u32(id, '@')?;
            scenario.window_width = parse_u32(w)?;
            scenario.window_height = parse_u32(h)?;
        }
        ["session", id] => {
            scenario.session_id = parse_prefixed_u32(id, '$')?;
        }
        ["offset", ox, oy] => {
            scenario.offset_x = parse_u32(ox)?;
            scenario.offset_y = parse_u32(oy)?;
        }
        ["border-status", value] => {
            scenario.border_status = match *value {
                "off" => PaneBorderStatus::Off,
                "top" => PaneBorderStatus::Top,
                "bottom" => PaneBorderStatus::Bottom,
                other => return Err(format!("unknown border-status: {other}")),
            };
        }
        ["scrollbar-position", value] => {
            scenario.scrollbar_position = match *value {
                "right" => ScrollbarPosition::Right,
                "left" => ScrollbarPosition::Left,
                other => return Err(format!("unknown scrollbar-position: {other}")),
            };
        }
        ["status-lines", value] => scenario.status_lines = parse_u32(value)?,
        ["status-position", value] => {
            scenario.status_position = match *value {
                "top" => StatusPosition::Top,
                "bottom" => StatusPosition::Bottom,
                other => return Err(format!("unknown status-position: {other}")),
            };
        }
        ["status-style", hex] => scenario.status_style = parse_hex_style(hex)?,
        ["opt", name, value] => parse_option(scenario, name, value)?,
        ["pane", rest @ ..] => scenario.panes.push(parse_pane(rest)?),
        ["pane-modes", id, std_f, btn_f, all_f, sgr_f, utf8_f] => {
            let pid = parse_prefixed_u32(id, '%')?;
            let modes = parse_mouse_modes(std_f, btn_f, all_f, sgr_f, utf8_f)?;
            if let Some(pane) = scenario.panes.iter_mut().find(|pane| pane.id == pid) {
                pane.mouse_modes = modes;
            }
        }
        ["track-pane", id] => {
            scenario.tracked_panes.push(parse_prefixed_u32(id, '%')?);
        }
        ["winlink", index, win_id] => scenario.window_links.push(WindowLinkId {
            index: parse_u32(index)?,
            window_id: parse_prefixed_u32(win_id, '@')?,
            active_pane: None,
        }),
        [
            "winlink",
            index,
            win_id,
            pid,
            px,
            py,
            pw,
            ph,
            std_f,
            btn_f,
            all_f,
            sgr_f,
            utf8_f,
        ] => {
            let summary = WindowPaneSummary {
                id: parse_prefixed_u32(pid, '%')?,
                x: parse_i32(px)?,
                y: parse_i32(py)?,
                width: parse_u32(pw)?,
                height: parse_u32(ph)?,
                mouse_modes: parse_mouse_modes(std_f, btn_f, all_f, sgr_f, utf8_f)?,
            };
            scenario.window_links.push(WindowLinkId {
                index: parse_u32(index)?,
                window_id: parse_prefixed_u32(win_id, '@')?,
                active_pane: Some(summary),
            });
        }
        ["session-id", id] => scenario.session_ids.push(parse_prefixed_u32(id, '$')?),
        ["status", idx, hex] => {
            scenario
                .status_formats
                .insert(parse_u32(idx)?, hex_decode(hex)?);
        }
        ["bind", table, repeat, key, tag] => {
            scenario.bindings.push(BindingSpec {
                table: table.as_bytes().to_vec(),
                repeat: if parse_flag(repeat)? {
                    Repeat::Yes
                } else {
                    Repeat::No
                },
                key: key.as_bytes().to_vec(),
                command: tag.as_bytes().to_vec(),
            });
        }
        ["bind", table, repeat, key, tag, switch_table] => {
            scenario.bindings.push(BindingSpec {
                table: table.as_bytes().to_vec(),
                repeat: if parse_flag(repeat)? {
                    Repeat::Yes
                } else {
                    Repeat::No
                },
                key: key.as_bytes().to_vec(),
                command: format!("{tag}\t{switch_table}").into_bytes(),
            });
        }
        ["event", ts, rest @ ..] => {
            scenario.events.push(parse_event(parse_u64(ts)?, rest)?);
        }
        ["finish", ts] => scenario.finish_ms = parse_u64(ts)?,
        _ => return Err(format!("invalid scenario line: {line}")),
    }
    Ok(())
}

fn parse_mouse_modes(
    std_f: &str,
    btn_f: &str,
    all_f: &str,
    sgr_f: &str,
    utf8_f: &str,
) -> Result<PaneMouseModes, String> {
    let mut modes = PaneMouseModes::NONE;
    if parse_flag(std_f)? {
        modes = modes.union(PaneMouseModes::STANDARD);
    }
    if parse_flag(btn_f)? {
        modes = modes.union(PaneMouseModes::BUTTON);
    }
    if parse_flag(all_f)? {
        modes = modes.union(PaneMouseModes::ALL);
    }
    if parse_flag(sgr_f)? {
        modes = modes.union(PaneMouseModes::SGR);
    }
    if parse_flag(utf8_f)? {
        modes = modes.union(PaneMouseModes::UTF8);
    }
    Ok(modes)
}

fn parse_option(scenario: &mut Scenario, name: &str, value: &str) -> Result<(), String> {
    match name {
        "prefix" => scenario.prefix = parse_key(value)?,
        "prefix2" => scenario.prefix2 = parse_key(value)?,
        "key-table" => {
            scenario.key_table = if value == "-" {
                Vec::new()
            } else {
                value.as_bytes().to_vec()
            };
        }
        "repeat-time" => scenario.repeat_time_ms = parse_u32(value)?,
        "initial-repeat-time" => scenario.initial_repeat_time_ms = parse_u32(value)?,
        "prefix-timeout" => scenario.prefix_timeout_ms = parse_u32(value)?,
        "assume-paste-time" => scenario.assume_paste_time_ms = parse_u32(value)?,
        "mouse" => scenario.mouse = parse_flag(value)?,
        "terminal-bracketed-paste" => scenario.terminal_bracketed_paste = parse_flag(value)?,
        other => return Err(format!("unknown option: {other}")),
    }
    Ok(())
}

fn parse_pane(parts: &[&str]) -> Result<PaneSpec, String> {
    if parts.len() != 8 && parts.len() != 15 {
        return Err(format!("invalid pane field count: {}", parts.len()));
    }
    let scrollbar = if parts.len() == 15 {
        Some(PaneScrollbar {
            visible: parse_flag(parts[8])?,
            reserved: parse_flag(parts[9])?,
            overlay: parse_flag(parts[10])?,
            width: parse_u32(parts[11])?,
            pad: parse_u32(parts[12])?,
            slider_y: parse_u32(parts[13])?,
            slider_h: parse_u32(parts[14])?,
        })
    } else {
        None
    };
    Ok(PaneSpec {
        id: parse_prefixed_u32(parts[0], '%')?,
        x: parse_i32(parts[1])?,
        y: parse_i32(parts[2])?,
        width: parse_u32(parts[3])?,
        height: parse_u32(parts[4])?,
        active: parse_flag(parts[5])?,
        visible: parse_flag(parts[6])?,
        floating: parse_flag(parts[7])?,
        scrollbar,
        mouse_modes: PaneMouseModes::NONE,
    })
}

fn parse_event(time_ms: u64, parts: &[&str]) -> Result<TimedEvent, String> {
    let payload = match parts {
        ["key", key] => EventPayload::Key {
            client: "A".to_owned(),
            key: parse_key(key)?,
        },
        ["client-key", client, key] => EventPayload::Key {
            client: (*client).to_owned(),
            key: parse_key(key)?,
        },
        ["check-tables"] => EventPayload::CheckTables,
        ["status", idx, hex] => EventPayload::StatusUpdate {
            index: parse_u32(idx)?,
            expanded: hex_decode(hex)?,
        },
        ["mouse", kind, btn, x, y, mods] => {
            let button = parse_button(btn)?;
            let ev_kind = match *kind {
                "down" => MouseEventKind::Down(button),
                "up" => MouseEventKind::Up(Some(button)),
                "drag" => MouseEventKind::Drag(button),
                other => return Err(format!("unknown button mouse kind: {other}")),
            };
            EventPayload::Mouse(RawMouseEvent {
                x: parse_u32(x)?,
                y: parse_u32(y)?,
                kind: ev_kind,
                modifiers: parse_modifiers(mods)?,
                encoding: MouseEncoding::Sgr,
            })
        }
        ["mouse", kind, x, y, mods] => {
            let (ev_kind, encoding) = match *kind {
                "move" => (MouseEventKind::Move, MouseEncoding::Sgr),
                "wheel-up" => (MouseEventKind::WheelUp, MouseEncoding::Sgr),
                "wheel-down" => (MouseEventKind::WheelDown, MouseEncoding::Sgr),
                "up-x10" => (MouseEventKind::Up(None), MouseEncoding::Legacy),
                other => return Err(format!("unknown mouse kind: {other}")),
            };
            EventPayload::Mouse(RawMouseEvent {
                x: parse_u32(x)?,
                y: parse_u32(y)?,
                kind: ev_kind,
                modifiers: parse_modifiers(mods)?,
                encoding,
            })
        }
        _ => return Err(format!("invalid event payload: {parts:?}")),
    };
    Ok(TimedEvent { time_ms, payload })
}

pub(crate) fn parse_key(raw: &str) -> Result<KeyCode, String> {
    match KeyCode::parse(raw.as_bytes()) {
        KeyParse::Key(key) => Ok(key),
        KeyParse::Unknown => Err(format!("unknown key: {raw}")),
    }
}

pub(crate) fn parse_button(raw: &str) -> Result<MouseButton, String> {
    match raw {
        "1" => Ok(MouseButton::Button1),
        "2" => Ok(MouseButton::Button2),
        "3" => Ok(MouseButton::Button3),
        "6" => Ok(MouseButton::Button6),
        "7" => Ok(MouseButton::Button7),
        "8" => Ok(MouseButton::Button8),
        "9" => Ok(MouseButton::Button9),
        "10" => Ok(MouseButton::Button10),
        "11" => Ok(MouseButton::Button11),
        other => Err(format!("unknown mouse button: {other}")),
    }
}

pub(crate) fn parse_modifiers(raw: &str) -> Result<MouseModifiers, String> {
    if raw == "-" || raw == "none" {
        return Ok(MouseModifiers::NONE);
    }
    let mut mods = MouseModifiers::NONE;
    for part in raw.split('+') {
        match part {
            "shift" => mods = mods.union(MouseModifiers::SHIFT),
            "meta" => mods = mods.union(MouseModifiers::META),
            "ctrl" => mods = mods.union(MouseModifiers::CTRL),
            other => return Err(format!("unknown modifier: {other}")),
        }
    }
    Ok(mods)
}

fn parse_hex_style(hex: &str) -> Result<CellStyle, String> {
    if hex == "-" {
        return Ok(CellStyle::DEFAULT);
    }
    let bytes = hex_decode(hex)?;
    match parse_style(CellStyle::DEFAULT, &bytes) {
        Ok(parsed) => Ok(parsed.cell),
        Err(err) => Err(format!("invalid style: {err}")),
    }
}

fn parse_prefixed_u32(raw: &str, prefix: char) -> Result<u32, String> {
    parse_u32(raw.strip_prefix(prefix).unwrap_or(raw))
}

pub(crate) fn parse_i32(raw: &str) -> Result<i32, String> {
    raw.parse::<i32>()
        .map_err(|err| format!("invalid i32 '{raw}': {err}"))
}

pub(crate) fn parse_u32(raw: &str) -> Result<u32, String> {
    raw.parse::<u32>()
        .map_err(|err| format!("invalid u32 '{raw}': {err}"))
}

pub(crate) fn parse_u64(raw: &str) -> Result<u64, String> {
    raw.parse::<u64>()
        .map_err(|err| format!("invalid u64 '{raw}': {err}"))
}

pub(crate) fn parse_flag(raw: &str) -> Result<bool, String> {
    match raw {
        "0" | "off" => Ok(false),
        "1" | "on" => Ok(true),
        other => Err(format!("invalid flag '{other}'")),
    }
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    if bytes.is_empty() {
        return "-".to_owned();
    }
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

pub(crate) fn hex_decode(raw: &str) -> Result<Vec<u8>, String> {
    if raw == "-" {
        return Ok(Vec::new());
    }
    let bytes = raw.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(format!("odd hex length in '{raw}'"));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let (pairs, _) = bytes.as_chunks::<2>();
    for pair in pairs {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(format!("invalid hex byte 0x{byte:02x}")),
    }
}
