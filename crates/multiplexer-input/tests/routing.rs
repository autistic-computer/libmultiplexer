use multiplexer_input::{
    DragCapture, InputError, KeyAction, KeyContext, KeyOptions, MouseButton, MouseEncoding,
    MouseEventKind, MouseHit, MouseLocation, MouseModifiers, MouseStatusRange, MouseView,
    PaneMouseModes, PaneScrollbar, PaneView, RawMouseEvent, RoutingState, ScrollbarPart,
    ScrollbarPosition, TABLE_ACTIVITY_MAX, TableActivity, TableName, WindowLinkId,
    WindowPaneSummary, on_deadline, route_double_click, route_key, route_mouse,
};
use multiplexer_state::keys::{
    BINDINGS_PER_TABLE_MAX, BindRequest, COMMAND_BYTES_MAX, Limits, NOTE_BYTES_MAX, Repeat, Store,
    TABLE_NAME_BYTES_MAX, TABLES_MAX, TOTAL_BYTES_MAX,
};
use multiplexer_text::key::{DRAGGING, KeyCode, KeyParse, PASTE_END, PASTE_START};
use multiplexer_view::{
    ClickableRange, PaneBorderLines, PaneBorderStatus, RangeTarget, StatusPosition, UserRangeName,
    status_bar_layout,
};

fn parse_key(raw: &[u8]) -> KeyCode {
    let KeyParse::Key(key) = KeyCode::parse(raw) else {
        panic!("expected valid key");
    };
    key
}

fn empty_store() -> Store {
    let limits = Limits {
        tables: TABLES_MAX,
        bindings_per_table: BINDINGS_PER_TABLE_MAX,
        table_name_bytes: TABLE_NAME_BYTES_MAX,
        note_bytes: NOTE_BYTES_MAX,
        command_bytes: COMMAND_BYTES_MAX,
        total_bytes: TOTAL_BYTES_MAX,
    };
    Store::try_new(limits).expect("empty key store fits within limits")
}

fn activity() -> TableActivity {
    TableActivity::try_new(TABLE_ACTIVITY_MAX).expect("valid table activity capacity")
}

fn bind(store: &mut Store, table: &[u8], key: &[u8], repeat: Repeat, command: &[u8]) {
    let out = store.bind_key(BindRequest {
        table,
        key,
        note: None,
        repeat,
        command: Some(command),
    });
    assert!(out.result.is_ok());
}

#[test]
fn paste_detection_covers_bracket_paste_and_assume_paste_time() {
    let mut store = empty_store();
    let mut ta = activity();
    bind(&mut store, b"root", b"a", Repeat::No, b"cmd-a");

    let ctx = KeyContext::for_pane(Some(3));
    let key_a = parse_key(b"a");
    let opts = KeyOptions {
        assume_paste_time_ms: 10,
        terminal_bracketed_paste: false,
        ..KeyOptions::tmux_defaults()
    };

    let s0 = RoutingState::new();
    let r1 = route_key(&s0, &mut ta, key_a, 1_000, &ctx, &opts, &store).expect("route");
    assert!(matches!(r1.action, KeyAction::RunBinding { .. }));
    assert!(!r1.state.is_assume_pasting());

    let r2 = route_key(&r1.state, &mut ta, key_a, 1_002, &ctx, &opts, &store).expect("route");
    assert!(matches!(r2.action, KeyAction::RunBinding { .. }));
    assert!(r2.state.is_assume_pasting());

    let r3 = route_key(&r2.state, &mut ta, key_a, 1_004, &ctx, &opts, &store).expect("route");
    assert_eq!(
        r3.action,
        KeyAction::PasteToPane {
            pane: 3,
            key: key_a
        }
    );

    let r4 = route_key(&r3.state, &mut ta, key_a, 1_050, &ctx, &opts, &store).expect("route");
    assert!(matches!(r4.action, KeyAction::RunBinding { .. }));
    assert!(!r4.state.is_assume_pasting());

    let opts_over_sec = KeyOptions {
        assume_paste_time_ms: 1_500,
        terminal_bracketed_paste: false,
        ..KeyOptions::tmux_defaults()
    };
    let o1 = route_key(&s0, &mut ta, key_a, 0, &ctx, &opts_over_sec, &store).expect("route");
    let o2 = route_key(
        &o1.state,
        &mut ta,
        key_a,
        1_100,
        &ctx,
        &opts_over_sec,
        &store,
    )
    .expect("route");
    let o3 = route_key(
        &o2.state,
        &mut ta,
        key_a,
        2_200,
        &ctx,
        &opts_over_sec,
        &store,
    )
    .expect("route");
    assert!(matches!(o1.action, KeyAction::RunBinding { .. }));
    assert!(matches!(o2.action, KeyAction::RunBinding { .. }));
    assert!(matches!(o3.action, KeyAction::RunBinding { .. }));
    assert!(!o3.state.is_assume_pasting());

    let opts_enbp = KeyOptions {
        terminal_bracketed_paste: true,
        ..opts
    };
    let b1 = route_key(&s0, &mut ta, key_a, 2_000, &ctx, &opts_enbp, &store).expect("route");
    let b2 = route_key(&b1.state, &mut ta, key_a, 2_001, &ctx, &opts_enbp, &store).expect("route");
    let b3 = route_key(&b2.state, &mut ta, key_a, 2_002, &ctx, &opts_enbp, &store).expect("route");
    assert!(matches!(b3.action, KeyAction::RunBinding { .. }));

    let p_start = route_key(
        &s0,
        &mut ta,
        KeyCode::from_raw(PASTE_START),
        3_000,
        &ctx,
        &opts_enbp,
        &store,
    )
    .expect("route");
    assert!(p_start.state.is_bracket_pasting());
    assert_eq!(
        p_start.action,
        KeyAction::SendToPane {
            pane: 3,
            key: KeyCode::from_raw(PASTE_START)
        }
    );

    let p_mid = route_key(
        &p_start.state,
        &mut ta,
        key_a,
        3_500,
        &ctx,
        &opts_enbp,
        &store,
    )
    .expect("route");
    assert_eq!(
        p_mid.action,
        KeyAction::PasteToPane {
            pane: 3,
            key: key_a
        }
    );

    let p_end = route_key(
        &p_mid.state,
        &mut ta,
        KeyCode::from_raw(PASTE_END),
        4_000,
        &ctx,
        &opts_enbp,
        &store,
    )
    .expect("route");
    assert!(!p_end.state.is_bracket_pasting());
    let after = route_key(
        &p_end.state,
        &mut ta,
        key_a,
        4_500,
        &ctx,
        &opts_enbp,
        &store,
    )
    .expect("route");
    assert!(matches!(after.action, KeyAction::RunBinding { .. }));
}

#[test]
fn mode_table_and_read_only_and_capture_all_keys_route_like_tmux() {
    let mut store = empty_store();
    let mut ta = activity();
    bind(&mut store, b"copy-mode-vi", b"j", Repeat::No, b"down");
    bind(&mut store, b"root", b"r", Repeat::No, b"root-r");
    bind(&mut store, b"prefix", b"d", Repeat::No, b"detach");

    let opts = KeyOptions::tmux_defaults();
    let mode_ctx = KeyContext {
        pane: Some(1),
        pane_mode_table: Some(b"copy-mode-vi"),
        pane_capture_all_keys: false,
        pane_exited: false,
        read_only: false,
    };

    let s0 = RoutingState::new();
    let r_mode =
        route_key(&s0, &mut ta, parse_key(b"j"), 100, &mode_ctx, &opts, &store).expect("route");
    let KeyAction::RunBinding { binding, .. } = r_mode.action else {
        panic!("expected copy-mode-vi binding");
    };
    assert_eq!(binding.command, b"down");

    let r_unbound_mode =
        route_key(&s0, &mut ta, parse_key(b"z"), 200, &mode_ctx, &opts, &store).expect("route");
    assert_eq!(r_unbound_mode.action, KeyAction::Drop);

    let r_fallback_root =
        route_key(&s0, &mut ta, parse_key(b"r"), 300, &mode_ctx, &opts, &store).expect("route");
    let KeyAction::RunBinding { binding, .. } = r_fallback_root.action else {
        panic!("expected root fallback binding");
    };
    assert_eq!(binding.command, b"root-r");

    let capture_ctx = KeyContext {
        pane: Some(1),
        pane_mode_table: None,
        pane_capture_all_keys: true,
        pane_exited: false,
        read_only: false,
    };
    let r_cap = route_key(
        &s0,
        &mut ta,
        parse_key(b"r"),
        400,
        &capture_ctx,
        &opts,
        &store,
    )
    .expect("route");
    assert_eq!(
        r_cap.action,
        KeyAction::SendToPane {
            pane: 1,
            key: parse_key(b"r")
        }
    );

    let ro_ctx = KeyContext {
        pane: Some(1),
        pane_mode_table: None,
        pane_capture_all_keys: false,
        pane_exited: false,
        read_only: true,
    };
    let ro_unbound =
        route_key(&s0, &mut ta, parse_key(b"z"), 500, &ro_ctx, &opts, &store).expect("route");
    assert_eq!(ro_unbound.action, KeyAction::Drop);
    let ro_prefix =
        route_key(&s0, &mut ta, parse_key(b"C-b"), 600, &ro_ctx, &opts, &store).expect("route");
    assert!(ro_prefix.state.is_prefix());
    let ro_detach = route_key(
        &ro_prefix.state,
        &mut ta,
        parse_key(b"d"),
        650,
        &ro_ctx,
        &opts,
        &store,
    )
    .expect("route");
    assert!(matches!(ro_detach.action, KeyAction::RunBinding { .. }));
    let ro_mouse = route_key(
        &s0,
        &mut ta,
        parse_key(b"MouseDown1Pane"),
        700,
        &ro_ctx,
        &KeyOptions {
            mouse: true,
            ..opts
        },
        &store,
    )
    .expect("route");
    assert_eq!(ro_mouse.action, KeyAction::Drop);
}

#[test]
fn scrollbar_hit_testing_and_drag_capture_and_status_vars() {
    let status_bar = status_bar_layout(24, 1, StatusPosition::Bottom).expect("valid status bar");
    let status_line0 = [
        ClickableRange {
            start: 0,
            end: 5,
            target: RangeTarget::Left,
        },
        ClickableRange {
            start: 6,
            end: 12,
            target: RangeTarget::User(UserRangeName::from_bytes_truncated(b"tag")),
        },
    ];
    let status_ranges: [&[ClickableRange]; 1] = [&status_line0];
    let panes = [PaneView {
        id: 2,
        x: 0,
        y: 0,
        width: 78,
        height: 23,
        visible: true,
        floating: false,
        border_lines: PaneBorderLines::Single,
        border_status: None,
        scrollbar: Some(PaneScrollbar {
            visible: true,
            reserved: true,
            overlay: false,
            width: 1,
            pad: 1,
            slider_y: 5,
            slider_h: 6,
        }),
        border_ranges_start: 0,
        border_ranges_len: 0,
        mouse_modes: PaneMouseModes::STANDARD.union(PaneMouseModes::SGR),
    }];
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
        active_pane: Some(2),
        window_links: &links,
        session_ids: &[0],
        all_pane_ids: &[2],
    };

    let s0 = RoutingState::new();
    let up = route_mouse(
        &s0,
        RawMouseEvent {
            x: 79,
            y: 2,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        100,
        &view,
    )
    .expect("valid view");
    assert_eq!(up.key, parse_key(b"MouseDown1ScrollbarUp"));
    assert_eq!(
        up.hit,
        MouseHit::Scrollbar {
            pane: 2,
            part: ScrollbarPart::Up
        }
    );
    assert_eq!(up.vars.mouse_standard_flag(), Some(true));
    assert_eq!(up.vars.mouse_sgr_flag(), Some(true));
    assert_eq!(up.vars.mouse_any_flag(), Some(true));
    assert_eq!(up.vars.mouse_all_flag(), Some(false));

    let slider = route_mouse(
        &s0,
        RawMouseEvent {
            x: 79,
            y: 7,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        500,
        &view,
    )
    .expect("valid view");
    assert_eq!(slider.key, parse_key(b"MouseDown1ScrollbarSlider"));
    assert_eq!(
        slider.hit,
        MouseHit::Scrollbar {
            pane: 2,
            part: ScrollbarPart::Slider { position: 2 }
        }
    );

    let down = route_mouse(
        &s0,
        RawMouseEvent {
            x: 79,
            y: 15,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        900,
        &view,
    )
    .expect("valid view");
    assert_eq!(down.key, parse_key(b"MouseDown1ScrollbarDown"));
    assert_eq!(
        down.hit,
        MouseHit::Scrollbar {
            pane: 2,
            part: ScrollbarPart::Down
        }
    );

    let status_user = route_mouse(
        &s0,
        RawMouseEvent {
            x: 8,
            y: 23,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        1_300,
        &view,
    )
    .expect("valid view");
    assert_eq!(status_user.key, parse_key(b"MouseDown1Status"));
    assert_eq!(status_user.vars.mouse_status_line, Some(0));
    assert_eq!(
        status_user.vars.mouse_status_range,
        Some(MouseStatusRange::User(UserRangeName::from_bytes_truncated(
            b"tag"
        )))
    );

    let drag_start = route_mouse(
        &slider.state,
        RawMouseEvent {
            x: 79,
            y: 8,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        520,
        &view,
    )
    .expect("valid view");
    assert_eq!(drag_start.key, parse_key(b"MouseDrag1ScrollbarSlider"));
    let captured = drag_start.state.with_drag_capture(DragCapture::Active);
    let drag_cont = route_mouse(
        &captured,
        RawMouseEvent {
            x: 50,
            y: 10,
            kind: MouseEventKind::Drag(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        540,
        &view,
    )
    .expect("valid view");
    assert_eq!(drag_cont.key, KeyCode::from_raw(DRAGGING));
    assert_eq!(drag_cont.location, MouseLocation::ScrollbarSlider);

    let oob = route_mouse(
        &s0,
        RawMouseEvent {
            x: u32::MAX,
            y: u32::MAX,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        2_000,
        &view,
    )
    .expect("out-of-bounds coordinates never panic");
    assert_eq!(oob.key, KeyCode::UNKNOWN);
    assert_eq!(oob.hit, MouseHit::Nowhere);
}

#[test]
fn shared_table_activity_and_lazy_prefix_timeout_and_limits() {
    let mut store = empty_store();
    let mut ta = activity();
    bind(&mut store, b"prefix", b"k", Repeat::No, b"prefix-k");
    bind(&mut store, b"root", b"k", Repeat::No, b"root-k");
    bind(&mut store, b"prefix", b"Left", Repeat::Yes, b"left");

    let opts = KeyOptions {
        repeat_time_ms: 1_000,
        prefix_timeout_ms: 400,
        ..KeyOptions::tmux_defaults()
    };
    let ctx = KeyContext::for_pane(Some(0));

    let client_a = RoutingState::new();
    let client_b = RoutingState::new();
    let a1 = route_key(
        &client_a,
        &mut ta,
        parse_key(b"C-b"),
        0,
        &ctx,
        &opts,
        &store,
    )
    .expect("route");
    assert_eq!(a1.next_deadline_ms, None);
    let b1 = route_key(
        &client_b,
        &mut ta,
        parse_key(b"C-b"),
        350,
        &ctx,
        &opts,
        &store,
    )
    .expect("route");
    assert!(b1.state.is_prefix());
    let a2 = route_key(
        &a1.state,
        &mut ta,
        parse_key(b"k"),
        450,
        &ctx,
        &opts,
        &store,
    )
    .expect("route");
    let KeyAction::RunBinding { binding, .. } = a2.action else {
        panic!("expected prefix binding");
    };
    assert_eq!(binding.command, b"prefix-k");

    let switched = a2
        .state
        .with_table(TableName::try_new(b"prefix").expect("valid"));
    let dl = on_deadline(&switched, &mut ta, opts.key_table, 900).expect("deadline");
    assert_eq!(dl.state.active_table(opts.key_table), b"prefix");
    let after_switch = route_key(
        &dl.state,
        &mut ta,
        parse_key(b"k"),
        950,
        &ctx,
        &opts,
        &store,
    )
    .expect("route");
    let KeyAction::RunBinding { binding, .. } = after_switch.action else {
        panic!("expected root fallback binding");
    };
    assert_eq!(binding.command, b"root-k");

    let p = route_key(
        &client_a,
        &mut ta,
        parse_key(b"C-b"),
        1_000,
        &ctx,
        &opts,
        &store,
    )
    .expect("route");
    let r1 = route_key(
        &p.state,
        &mut ta,
        parse_key(b"Left"),
        1_100,
        &ctx,
        &opts,
        &store,
    )
    .expect("route");
    assert_eq!(r1.next_deadline_ms, Some(2_100));
    let dl_mid = on_deadline(&r1.state, &mut ta, opts.key_table, 1_500).expect("deadline");
    assert!(!dl_mid.repeat_expired);
    assert!(dl_mid.state.is_repeating());
    let r2 = route_key(
        &dl_mid.state,
        &mut ta,
        parse_key(b"Left"),
        1_600,
        &ctx,
        &opts,
        &store,
    )
    .expect("route");
    assert!(matches!(
        r2.action,
        KeyAction::RunBinding {
            repeating: true,
            ..
        }
    ));

    assert_eq!(
        TableActivity::try_new(0),
        Err(InputError::TableActivityCapacityZero)
    );
    assert_eq!(
        TableActivity::try_new(TABLE_ACTIVITY_MAX + 1),
        Err(InputError::TooManyKeyTables {
            count: TABLE_ACTIVITY_MAX + 1,
            max: TABLE_ACTIVITY_MAX,
        })
    );
    let mut small = TableActivity::try_new(1).expect("capacity 1");
    small.stamp(b"root", 10).expect("first fits");
    assert_eq!(
        small.stamp(b"prefix", 20),
        Err(InputError::TooManyKeyTables { count: 2, max: 1 })
    );

    assert_eq!(TableName::try_new(b""), Err(InputError::TableNameEmpty));
    assert_eq!(
        TableName::try_new(b"a\0b"),
        Err(InputError::TableNameContainsNul)
    );
    let long = vec![b'x'; 1_025];
    assert_eq!(
        TableName::try_new(&long),
        Err(InputError::TableNameTooLong {
            len: 1_025,
            max: 1_024
        })
    );
}

#[test]
fn click_stage_miss_other_window_status_and_double_click_reeval() {
    let mut ta = activity();
    let status_bar = status_bar_layout(24, 1, StatusPosition::Bottom).expect("valid status bar");
    let left_ranges = [
        ClickableRange {
            start: 0,
            end: 4,
            target: RangeTarget::Left,
        },
        ClickableRange {
            start: 5,
            end: 9,
            target: RangeTarget::Window(1),
        },
    ];
    let right_ranges = [ClickableRange {
        start: 0,
        end: 4,
        target: RangeTarget::Right,
    }];
    let panes = [PaneView::tiled(0, 0, 0, 40, 15)];
    let links = [
        WindowLinkId {
            index: 0,
            window_id: 0,
            active_pane: Some(WindowPaneSummary::from_pane_view(&panes[0])),
        },
        WindowLinkId {
            index: 1,
            window_id: 1,
            active_pane: Some(WindowPaneSummary {
                id: 7,
                x: 0,
                y: 0,
                width: 80,
                height: 23,
                mouse_modes: PaneMouseModes::STANDARD.union(PaneMouseModes::SGR),
            }),
        },
    ];
    let left_slices: [&[ClickableRange]; 1] = [&left_ranges];
    let right_slices: [&[ClickableRange]; 1] = [&right_ranges];
    let view_before = MouseView {
        session_id: 0,
        window_id: 0,
        client_width: 80,
        client_height: 24,
        window_width: 40,
        window_height: 15,
        offset_x: 0,
        offset_y: 0,
        status_bar: status_bar.clone(),
        status_ranges: &left_slices,
        border_status: PaneBorderStatus::Off,
        scrollbar_position: ScrollbarPosition::Right,
        panes: &panes,
        border_ranges: &[],
        active_pane: Some(0),
        window_links: &links,
        session_ids: &[0],
        all_pane_ids: &[0, 7],
    };
    let view_after = MouseView {
        status_ranges: &right_slices,
        ..view_before.clone()
    };

    let s0 = RoutingState::new();
    let other_win = route_mouse(
        &s0,
        RawMouseEvent {
            x: 6,
            y: 23,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        10,
        &view_before,
    )
    .expect("valid view");
    assert_eq!(other_win.target_window, Some(1));
    assert_eq!(other_win.target_pane, Some(7));
    assert_eq!(other_win.vars.mouse_pane, Some(7));
    assert_eq!(other_win.vars.mouse_standard_flag(), Some(true));
    assert_eq!(other_win.vars.mouse_sgr_flag(), Some(true));

    let c1 = route_mouse(
        &s0,
        RawMouseEvent {
            x: 10,
            y: 5,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        100,
        &view_before,
    )
    .expect("valid view");
    let c2 = route_mouse(
        &c1.state,
        RawMouseEvent {
            x: 60,
            y: 5,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        140,
        &view_before,
    )
    .expect("valid view");
    assert_eq!(c2.key, KeyCode::UNKNOWN);
    assert_eq!(c2.next_deadline_ms, None);
    let c3 = route_mouse(
        &c2.state,
        RawMouseEvent {
            x: 10,
            y: 5,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        180,
        &view_before,
    )
    .expect("valid view");
    assert_eq!(c3.key, parse_key(b"TripleClick1Pane"));

    let d1 = route_mouse(
        &s0,
        RawMouseEvent {
            x: 1,
            y: 23,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        1_000,
        &view_before,
    )
    .expect("valid view");
    let d2 = route_mouse(
        &d1.state,
        RawMouseEvent {
            x: 1,
            y: 23,
            kind: MouseEventKind::Down(MouseButton::Button1),
            modifiers: MouseModifiers::NONE,
            encoding: MouseEncoding::Sgr,
        },
        1_040,
        &view_before,
    )
    .expect("valid view");
    assert_eq!(d2.key, parse_key(b"SecondClick1StatusLeft"));
    let dl = on_deadline(&d2.state, &mut ta, b"root", 1_340).expect("valid deadline");
    let pending = dl.double_click.expect("expected double click");
    let dc = route_double_click(&dl.state, pending, &view_after).expect("valid double click");
    assert_eq!(dc.key, parse_key(b"DoubleClick1StatusRight"));
    assert_eq!(dc.vars.mouse_status_range, Some(MouseStatusRange::Right));
    assert!(dc.ignore_for_pane);
}

#[test]
fn route_key_resolves_lazy_default_binding_commands() {
    let store = Store::try_with_defaults(Limits {
        tables: TABLES_MAX,
        bindings_per_table: BINDINGS_PER_TABLE_MAX,
        table_name_bytes: TABLE_NAME_BYTES_MAX,
        note_bytes: NOTE_BYTES_MAX,
        command_bytes: COMMAND_BYTES_MAX,
        total_bytes: TOTAL_BYTES_MAX,
    })
    .expect("default key store fits within limits");
    let mut ta = activity();
    let opts = KeyOptions::tmux_defaults();
    let ctx = KeyContext::for_pane(Some(0));

    let prefix = route_key(
        &RoutingState::new(),
        &mut ta,
        parse_key(b"C-b"),
        100,
        &ctx,
        &opts,
        &store,
    )
    .expect("route prefix");
    assert_eq!(prefix.action, KeyAction::Drop);

    let hit = route_key(
        &prefix.state,
        &mut ta,
        parse_key(b"Tab"),
        200,
        &ctx,
        &opts,
        &store,
    )
    .expect("route default binding");
    let KeyAction::RunBinding { binding, repeating } = hit.action else {
        panic!("expected default binding");
    };
    assert!(!repeating);
    assert!(binding.commands.is_empty());

    let resolved = binding.resolved_commands();
    assert_eq!(resolved.len(), 3);
    assert_eq!(resolved[0].name(), b"new-pane");
    assert_eq!(resolved[1].name(), b"move-pane");
    assert_eq!(resolved[2].name(), b"switch-mode");

    let shared = binding
        .shared_commands()
        .expect("default binding has shared commands");
    assert_eq!(shared.as_ref(), resolved);

    let second_prefix = route_key(
        &hit.state,
        &mut ta,
        parse_key(b"C-b"),
        300,
        &ctx,
        &opts,
        &store,
    )
    .expect("route second prefix");
    let cached = route_key(
        &second_prefix.state,
        &mut ta,
        parse_key(b"Tab"),
        400,
        &ctx,
        &opts,
        &store,
    )
    .expect("route cached default binding");
    let KeyAction::RunBinding {
        binding: cached_binding,
        ..
    } = cached.action
    else {
        panic!("expected cached default binding");
    };
    assert_eq!(cached_binding.commands, resolved);
    assert_eq!(cached_binding, binding);

    let other_prefix = route_key(
        &cached.state,
        &mut ta,
        parse_key(b"C-b"),
        500,
        &ctx,
        &opts,
        &store,
    )
    .expect("route third prefix");
    let untouched = route_key(
        &other_prefix.state,
        &mut ta,
        parse_key(b"c"),
        600,
        &ctx,
        &opts,
        &store,
    )
    .expect("route untouched default binding");
    let KeyAction::RunBinding {
        binding: untouched_binding,
        ..
    } = untouched.action
    else {
        panic!("expected untouched default binding");
    };
    assert!(untouched_binding.commands.is_empty());
    assert_eq!(untouched_binding.command, b"new-window");
}
