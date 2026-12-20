use std::alloc::System;

use multiplexer_input::{
    KeyAction, KeyContext, KeyOptions, MouseButton, MouseEncoding, MouseEventKind, MouseModifiers,
    MouseView, PaneView, RawMouseEvent, RoutingState, ScrollbarPosition, TABLE_ACTIVITY_MAX,
    TableActivity, TableName, WindowLinkId, on_deadline, route_double_click, route_key,
    route_mouse,
};
use multiplexer_state::keys::{
    BINDINGS_PER_TABLE_MAX, COMMAND_BYTES_MAX, Limits, NOTE_BYTES_MAX, Store, TABLE_NAME_BYTES_MAX,
    TABLES_MAX, TOTAL_BYTES_MAX,
};
use multiplexer_text::key::{KeyCode, KeyParse};
use multiplexer_view::{
    ClickableRange, PaneBorderStatus, RangeTarget, StatusPosition, status_bar_layout,
};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

fn default_store() -> Store {
    let limits = Limits {
        tables: TABLES_MAX,
        bindings_per_table: BINDINGS_PER_TABLE_MAX,
        table_name_bytes: TABLE_NAME_BYTES_MAX,
        note_bytes: NOTE_BYTES_MAX,
        command_bytes: COMMAND_BYTES_MAX,
        total_bytes: TOTAL_BYTES_MAX,
    };
    Store::try_with_defaults(limits).expect("default key store fits within limits")
}

fn parse_key(raw: &[u8]) -> KeyCode {
    let KeyParse::Key(key) = KeyCode::parse(raw) else {
        panic!("expected valid key");
    };
    key
}

#[test]
fn key_mouse_and_deadline_routing_perform_zero_allocations() {
    let store = default_store();
    let mut table_activity =
        TableActivity::try_new(TABLE_ACTIVITY_MAX).expect("valid table activity capacity");
    let options = KeyOptions {
        mouse: true,
        prefix_timeout_ms: 500,
        ..KeyOptions::tmux_defaults()
    };
    let ctx = KeyContext::for_pane(Some(0));

    let key_a = parse_key(b"a");
    let key_prefix = parse_key(b"C-b");
    let key_left = parse_key(b"Left");
    let key_unbound = parse_key(b"Z");
    let custom_name = TableName::try_new(b"copy-mode-vi").expect("valid table name");

    let status_bar =
        status_bar_layout(24, 1, StatusPosition::Bottom).expect("valid status bar layout");
    let status_ranges_line0 = [ClickableRange {
        start: 0,
        end: 10,
        target: RangeTarget::Left,
    }];
    let status_ranges: [&[ClickableRange]; 1] = [&status_ranges_line0];
    let panes = [
        PaneView::tiled(0, 0, 0, 40, 23),
        PaneView::tiled(1, 41, 0, 39, 23),
    ];
    let links = [WindowLinkId {
        index: 0,
        window_id: 0,
        active_pane: None,
    }];
    let view = MouseView {
        session_id: 0,
        window_id: 0,
        client_width: 80,
        client_height: 24,
        window_width: 80,
        window_height: 23,
        offset_x: 0,
        offset_y: 0,
        status_bar,
        status_ranges: &status_ranges,
        border_status: PaneBorderStatus::Off,
        scrollbar_position: ScrollbarPosition::Right,
        panes: &panes,
        border_ranges: &[],
        active_pane: Some(0),
        window_links: &links,
        session_ids: &[0],
        all_pane_ids: &[0, 1],
    };

    let region = Region::new(GLOBAL);

    let mut state = RoutingState::new();
    let out = route_key(
        &state,
        &mut table_activity,
        key_a,
        1_000,
        &ctx,
        &options,
        &store,
    )
    .expect("valid key route");
    assert_eq!(
        out.action,
        KeyAction::SendToPane {
            pane: 0,
            key: key_a
        }
    );
    state = out.state;

    let out = route_key(
        &state,
        &mut table_activity,
        key_prefix,
        1_100,
        &ctx,
        &options,
        &store,
    )
    .expect("valid key route");
    assert_eq!(out.action, KeyAction::Drop);
    assert!(out.state.is_prefix());
    state = out.state;

    let out = route_key(
        &state,
        &mut table_activity,
        key_unbound,
        1_150,
        &ctx,
        &options,
        &store,
    )
    .expect("valid key route");
    assert_eq!(out.action, KeyAction::Drop);
    assert!(!out.state.is_prefix());
    state = out.state;

    let out = route_key(
        &state,
        &mut table_activity,
        key_prefix,
        1_200,
        &ctx,
        &options,
        &store,
    )
    .expect("valid key route");
    state = out.state;
    let out = route_key(
        &state,
        &mut table_activity,
        key_left,
        1_250,
        &ctx,
        &options,
        &store,
    )
    .expect("valid key route");
    assert!(matches!(
        out.action,
        KeyAction::RunBinding {
            repeating: true,
            ..
        }
    ));
    state = out.state;

    let dl =
        on_deadline(&state, &mut table_activity, options.key_table, 1_800).expect("valid deadline");
    assert!(dl.repeat_expired);
    state = dl.state;

    state = state.with_table(custom_name);
    let out = route_key(
        &state,
        &mut table_activity,
        key_unbound,
        1_950,
        &ctx,
        &options,
        &store,
    )
    .expect("valid key route");
    assert_eq!(out.action, KeyAction::Drop);
    state = out.state;

    let m1 = route_mouse(
        &state,
        RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        2_000,
        &view,
    )
    .expect("valid mouse view");
    let m2 = route_mouse(
        &m1.state,
        RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Up(Some(MouseButton::Button1)),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        2_010,
        &view,
    )
    .expect("valid mouse view");
    let m3 = route_mouse(
        &m2.state,
        RawMouseEvent {
            x: 5,
            y: 5,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        2_050,
        &view,
    )
    .expect("valid mouse view");
    let dl_click = on_deadline(&m3.state, &mut table_activity, options.key_table, 2_400)
        .expect("valid deadline");
    let pending = dl_click.double_click.expect("expected double click");
    let dc = route_double_click(&dl_click.state, pending, &view).expect("valid double click");
    assert_eq!(dc.key, parse_key(b"DoubleClick1Pane"));

    let alloc_counts = region.change();
    assert_eq!(alloc_counts.allocations, 0);
    assert_eq!(alloc_counts.reallocations, 0);
    assert_eq!(alloc_counts.deallocations, 0);
}
