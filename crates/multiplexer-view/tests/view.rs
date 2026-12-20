use multiplexer_layout::{PaneEntry, PaneKey, Rect};
use multiplexer_text::colour::Colour;
use multiplexer_view::{
    ArrowDirection, Attributes, BorderCell, BorderCellType, ByteRange, CellStyle, ClickableRange,
    ColourMode, PaneBorderIndicators, PaneBorderLines, PaneBorderStatus, PaneStatusLine,
    RangeTarget, RunKind, STATUS_INPUT_BYTES_MAX, STATUS_LINES_MAX, STATUS_LINKS_MAX,
    STATUS_RANGES_MAX, STYLE_INPUT_BYTES_MAX, STYLE_TOKEN_BYTES_MAX, SpanKind, SpanRangeError,
    StatusBarLayout, StatusDrawBuffer, StatusDrawError, StatusDrawInput, StatusPosition,
    StatusSpan, StatusSpanView, StyleAlign, StyleDefaultAction, StyleList, StyleParseError,
    StyleWidth, UserRangeName, VIEW_RUNS_MAX, ViewCapacityError, ViewError, WINDOW_HEIGHT_MAX,
    WINDOW_PANES_MAX, WINDOW_WIDTH_MAX, WindowViewBuffer, WindowViewInput, WindowViewOptions,
    ZOrderedPane, ZOrderedWindowViewInput, build_window_view, build_window_view_z_ordered,
    compute_pane_status_lines, draw_status_line, format_width, parse_attributes, parse_style,
    status_bar_layout, status_prompt_line, viewport_for_client,
};

fn rendered_text(buf: &StatusDrawBuffer) -> Vec<u8> {
    let mut out = Vec::new();
    for span in buf.spans() {
        out.extend_from_slice(buf.span_text(span));
    }
    out
}

#[test]
fn parses_styles_and_restores_on_error() {
    let base = CellStyle::new(
        Colour::parse(b"white").unwrap(),
        Colour::parse(b"black").unwrap(),
        Colour::DEFAULT,
        Attributes::BOLD,
    );
    let mut style = parse_style(
        base,
        b"fg=red,bg=#112233,us=colour42,italics|underscore,nobold,dim=40%,width=50%,pad=2,\
          align=centre,list=focus,fill=blue,range=user|0123456789abcdef99,link=https://x.test",
    )
    .unwrap();
    assert_eq!(style.cell.fg, Colour::parse(b"red").unwrap());
    assert_eq!(style.cell.bg, Colour::parse(b"#112233").unwrap());
    assert_eq!(style.cell.us, Colour::parse(b"colour42").unwrap());
    assert_eq!(
        style.cell.attrs,
        Attributes::ITALICS.union(Attributes::UNDERSCORE)
    );
    assert_eq!(style.dim, 40);
    assert_eq!(style.width, StyleWidth::Percent(50));
    assert_eq!(style.pad, Some(2));
    assert_eq!(style.align, StyleAlign::Centre);
    assert_eq!(style.list, StyleList::Focus);
    assert_eq!(style.fill, Colour::parse(b"blue").unwrap());
    assert_eq!(
        style.range,
        RangeTarget::User(UserRangeName::from_bytes_truncated(b"0123456789abcde"))
    );
    assert_eq!(style.link(), Some(&b"https://x.test"[..]));

    let snapshot = style.clone();
    assert!(matches!(
        style.apply(base, b"fg=green,noLINK"),
        Err(StyleParseError::InvalidAttribute)
    ));
    assert_eq!(style, snapshot);

    style
        .apply(base, b"NOlink,NOattr,range=unknown|ignored,push-default")
        .unwrap();
    assert_eq!(style.link(), None);
    assert!(style.cell.attrs.contains(Attributes::NOATTR));
    assert_eq!(style.default_action, StyleDefaultAction::Push);
    assert_eq!(style.range, snapshot.range);

    let too_long = vec![b'a'; STYLE_TOKEN_BYTES_MAX + 1];
    assert!(matches!(
        parse_style(base, &too_long),
        Err(StyleParseError::TokenTooLong { .. })
    ));
    assert_eq!(
        parse_attributes(b"bold|reverse").unwrap(),
        Attributes::BOLD.union(Attributes::REVERSE)
    );
}

#[test]
fn two_pane_border_runs_half_colour_arrows_and_pane_status() {
    let panes = [
        PaneEntry {
            pane: PaneKey::new(0),
            rect: Rect {
                x: 0,
                y: 1,
                width: 9,
                height: 5,
            },
        },
        PaneEntry {
            pane: PaneKey::new(1),
            rect: Rect {
                x: 10,
                y: 1,
                width: 10,
                height: 5,
            },
        },
    ];
    let input = WindowViewInput {
        window_width: 20,
        window_height: 6,
        viewport: viewport_for_client(20, 6, 0, 0),
        panes: &panes,
        active: Some(PaneKey::new(1)),
        marked: Some(PaneKey::new(0)),
        options: WindowViewOptions {
            border_status: PaneBorderStatus::Top,
            border_lines: PaneBorderLines::Double,
            border_indicators: PaneBorderIndicators::Both,
        },
    };
    let mut buf = WindowViewBuffer::new();
    build_window_view(&input, &mut buf).unwrap();

    let mut direct_status = Vec::new();
    compute_pane_status_lines(&input, &mut direct_status).unwrap();
    assert_eq!(
        buf.pane_status_lines(),
        &[
            PaneStatusLine {
                pane: PaneKey::new(0),
                row: 0,
                col: 2,
                width: 7,
                offset: 0,
                total_width: 7,
            },
            PaneStatusLine {
                pane: PaneKey::new(1),
                row: 0,
                col: 12,
                width: 8,
                offset: 0,
                total_width: 8,
            },
        ]
    );
    assert_eq!(buf.pane_status_lines(), direct_status.as_slice());

    let top_join = buf
        .runs()
        .iter()
        .find(|run| run.row == 0 && run.col == 9)
        .unwrap();
    assert_eq!(top_join.len, 1);
    match &top_join.kind {
        RunKind::Border(cell) => {
            assert_eq!(cell.cell_type, BorderCellType::TopJoin);
            assert_eq!(cell.pane, Some(PaneKey::new(0)));
            assert!(!cell.is_active);
            assert!(cell.is_marked);
            assert_eq!(cell.lines, PaneBorderLines::Double);
        }
        other => panic!("expected top join border, got {other:?}"),
    }

    let arrow_run = buf
        .runs()
        .iter()
        .find(|run| run.row == 2 && run.col == 9)
        .unwrap();
    match &arrow_run.kind {
        RunKind::Border(cell) => {
            assert_eq!(cell.arrow, Some(ArrowDirection::Right));
            assert_eq!(cell.pane, Some(PaneKey::new(0)));
        }
        other => panic!("expected border with right arrow, got {other:?}"),
    }

    let lower_split = buf
        .runs()
        .iter()
        .find(|run| run.row == 4 && run.col == 9)
        .unwrap();
    match &lower_split.kind {
        RunKind::Border(cell) => {
            assert_eq!(cell.cell_type, BorderCellType::TopBottom);
            assert_eq!(cell.pane, Some(PaneKey::new(1)));
            assert!(cell.is_active);
            assert!(cell.is_marked);
        }
        other => panic!("expected active lower border, got {other:?}"),
    }
}

#[test]
fn status_draw_handles_ranges_defaults_fill_wide_chars_and_unterminated() {
    let mut buf = StatusDrawBuffer::new();
    let base = CellStyle::new(
        Colour::parse(b"white").unwrap(),
        Colour::parse(b"black").unwrap(),
        Colour::DEFAULT,
        Attributes::NONE,
    );

    draw_status_line(
        &StatusDrawInput {
            expanded: b"#[range=left]L#[norange]#[range=window|4]W#[norange]#[range=pane|%7]P#[norange]#[range=session|$2]S#[norange]#[range=user|ok]U#[norange]#[align=right range=right]R#[norange]",
            width: 10,
            base_style: base,
            colour_mode: ColourMode::Normal,
        },
        &mut buf,
    )
    .unwrap();
    assert_eq!(rendered_text(&buf), b"LWPSU    R");
    assert_eq!(
        buf.ranges(),
        &[
            ClickableRange {
                start: 0,
                end: 1,
                target: RangeTarget::Left,
            },
            ClickableRange {
                start: 1,
                end: 2,
                target: RangeTarget::Window(4),
            },
            ClickableRange {
                start: 2,
                end: 3,
                target: RangeTarget::Pane(7),
            },
            ClickableRange {
                start: 3,
                end: 4,
                target: RangeTarget::Session(2),
            },
            ClickableRange {
                start: 4,
                end: 5,
                target: RangeTarget::User(UserRangeName::from_bytes_truncated(b"ok")),
            },
            ClickableRange {
                start: 9,
                end: 10,
                target: RangeTarget::Right,
            },
        ]
    );
    assert_eq!(buf.range_at(9).unwrap().target, RangeTarget::Right);
    assert_eq!(buf.range_at(6), None);

    draw_status_line(
        &StatusDrawInput {
            expanded: "界界".as_bytes(),
            width: 3,
            base_style: base,
            colour_mode: ColourMode::Normal,
        },
        &mut buf,
    )
    .unwrap();
    assert_eq!(rendered_text(&buf), "界 ".as_bytes());
    assert_eq!(buf.spans()[0].kind, SpanKind::Drawn);
    assert_eq!(buf.spans()[1].kind, SpanKind::Background);

    draw_status_line(
        &StatusDrawInput {
            expanded: b"#[fill=red]#[range=left]abc#[fg=red",
            width: 6,
            base_style: base,
            colour_mode: ColourMode::Normal,
        },
        &mut buf,
    )
    .unwrap();
    assert_eq!(rendered_text(&buf), b"      ");
    assert!(buf.ranges().is_empty());
    assert_eq!(buf.fill(), None);
    assert_eq!(buf.spans()[0].style, base);

    draw_status_line(
        &StatusDrawInput {
            expanded: b"#[fg=red,bg=blue,bold]hi",
            width: 4,
            base_style: base,
            colour_mode: ColourMode::DefaultColours,
        },
        &mut buf,
    )
    .unwrap();
    assert_eq!(buf.spans()[0].style.fg, base.fg);
    assert_eq!(buf.spans()[0].style.bg, base.bg);
    assert_eq!(buf.spans()[0].style.attrs, Attributes::BOLD);

    assert_eq!(
        format_width(b"##[fg=red]#[fg=blue]ab\xe7\x95\x8c").unwrap(),
        13
    );
}

#[test]
fn status_bar_layout_and_named_limits_enforce_bounds() {
    assert_eq!(
        status_bar_layout(24, 2, StatusPosition::Top).unwrap(),
        StatusBarLayout {
            status_row: Some(0),
            status_lines: 2,
            window_row: 2,
            window_height: 22,
        }
    );
    assert_eq!(
        status_bar_layout(24, 1, StatusPosition::Bottom).unwrap(),
        StatusBarLayout {
            status_row: Some(23),
            status_lines: 1,
            window_row: 0,
            window_height: 23,
        }
    );
    assert_eq!(
        status_bar_layout(24, 0, StatusPosition::Bottom).unwrap(),
        StatusBarLayout {
            status_row: None,
            status_lines: 0,
            window_row: 0,
            window_height: 24,
        }
    );
    assert_eq!(status_prompt_line(0, 3), 0);
    assert_eq!(status_prompt_line(3, 5), 2);

    assert_eq!(
        status_bar_layout(24, STATUS_LINES_MAX + 1, StatusPosition::Bottom),
        Err(ViewError::TooManyStatusLines {
            lines: STATUS_LINES_MAX + 1,
            max: STATUS_LINES_MAX,
        })
    );
    assert_eq!(
        status_bar_layout(WINDOW_HEIGHT_MAX + 1, 1, StatusPosition::Bottom),
        Err(ViewError::HeightTooLarge {
            height: WINDOW_HEIGHT_MAX + 1,
            max: WINDOW_HEIGHT_MAX,
        })
    );

    let mut view_buf = WindowViewBuffer::new();
    let bad_width = WindowViewInput {
        window_width: WINDOW_WIDTH_MAX + 1,
        window_height: 10,
        viewport: viewport_for_client(10, 10, 0, 0),
        panes: &[],
        active: None,
        marked: None,
        options: WindowViewOptions::default(),
    };
    assert_eq!(
        build_window_view(&bad_width, &mut view_buf),
        Err(ViewError::WidthTooLarge {
            width: WINDOW_WIDTH_MAX + 1,
            max: WINDOW_WIDTH_MAX,
        })
    );

    let too_many_panes = vec![
        PaneEntry {
            pane: PaneKey::new(0),
            rect: Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
        };
        (WINDOW_PANES_MAX as usize) + 1
    ];
    let bad_panes = WindowViewInput {
        window_width: 80,
        window_height: 24,
        viewport: viewport_for_client(80, 24, 0, 0),
        panes: &too_many_panes,
        active: None,
        marked: None,
        options: WindowViewOptions::default(),
    };
    assert_eq!(
        build_window_view(&bad_panes, &mut view_buf),
        Err(ViewError::TooManyPanes {
            count: WINDOW_PANES_MAX + 1,
            max: WINDOW_PANES_MAX,
        })
    );

    let mut status_buf = StatusDrawBuffer::new();
    let oversized = vec![b'x'; (STATUS_INPUT_BYTES_MAX as usize) + 1];
    assert_eq!(
        draw_status_line(
            &StatusDrawInput {
                expanded: &oversized,
                width: 80,
                base_style: CellStyle::DEFAULT,
                colour_mode: ColourMode::Normal,
            },
            &mut status_buf,
        ),
        Err(StatusDrawError::InputTooLong {
            len: STATUS_INPUT_BYTES_MAX + 1,
            max: STATUS_INPUT_BYTES_MAX,
        })
    );

    let mut many_ranges = Vec::new();
    for i in 0..=STATUS_RANGES_MAX {
        many_ranges.extend_from_slice(format!("#[range=window|{i}]a#[norange]").as_bytes());
    }
    assert_eq!(
        draw_status_line(
            &StatusDrawInput {
                expanded: &many_ranges,
                width: 80,
                base_style: CellStyle::DEFAULT,
                colour_mode: ColourMode::Normal,
            },
            &mut status_buf,
        ),
        Err(StatusDrawError::TooManyRanges {
            max: STATUS_RANGES_MAX,
        })
    );

    let junk: [u8; 16] = [
        0xff, 0xfe, 0x00, b'#', b'[', 0x80, 0xc0, b']', b'#', b'#', b'[', 0xf4, 0x90, 0x80, 0x80,
        0x7f,
    ];
    draw_status_line(
        &StatusDrawInput {
            expanded: &junk,
            width: 10,
            base_style: CellStyle::DEFAULT,
            colour_mode: ColourMode::Normal,
        },
        &mut status_buf,
    )
    .unwrap();
    assert_eq!(status_buf.spans().iter().map(|s| s.width).sum::<u32>(), 10);
}

#[test]
fn four_pane_junction_and_bottom_status_follow_reverse_z_order() {
    let four_panes = [
        ZOrderedPane {
            entry: PaneEntry {
                pane: PaneKey::new(0),
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 10,
                    height: 5,
                },
            },
            z_order: 0,
        },
        ZOrderedPane {
            entry: PaneEntry {
                pane: PaneKey::new(3),
                rect: Rect {
                    x: 11,
                    y: 0,
                    width: 9,
                    height: 5,
                },
            },
            z_order: 3,
        },
        ZOrderedPane {
            entry: PaneEntry {
                pane: PaneKey::new(1),
                rect: Rect {
                    x: 0,
                    y: 6,
                    width: 10,
                    height: 4,
                },
            },
            z_order: 1,
        },
        ZOrderedPane {
            entry: PaneEntry {
                pane: PaneKey::new(2),
                rect: Rect {
                    x: 11,
                    y: 6,
                    width: 9,
                    height: 4,
                },
            },
            z_order: 2,
        },
    ];
    let mut buf = WindowViewBuffer::new();
    build_window_view_z_ordered(
        &ZOrderedWindowViewInput {
            window_width: 20,
            window_height: 10,
            viewport: viewport_for_client(20, 10, 0, 0),
            panes: &four_panes,
            active: Some(PaneKey::new(3)),
            marked: Some(PaneKey::new(3)),
            options: WindowViewOptions {
                border_status: PaneBorderStatus::Off,
                border_lines: PaneBorderLines::Number,
                border_indicators: PaneBorderIndicators::Colour,
            },
        },
        &mut buf,
    )
    .unwrap();
    let junction = buf
        .runs()
        .iter()
        .find(|run| run.row == 5 && run.col <= 10 && run.col + run.len > 10)
        .unwrap();
    assert_eq!(
        junction.kind,
        RunKind::Border(BorderCell {
            cell_type: BorderCellType::Join,
            pane: Some(PaneKey::new(0)),
            is_active: false,
            is_marked: false,
            arrow: None,
            lines: PaneBorderLines::Number,
        })
    );

    let bottom_status_panes = [
        ZOrderedPane {
            entry: PaneEntry {
                pane: PaneKey::new(2),
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 20,
                    height: 5,
                },
            },
            z_order: 2,
        },
        ZOrderedPane {
            entry: PaneEntry {
                pane: PaneKey::new(0),
                rect: Rect {
                    x: 0,
                    y: 6,
                    width: 10,
                    height: 3,
                },
            },
            z_order: 0,
        },
        ZOrderedPane {
            entry: PaneEntry {
                pane: PaneKey::new(1),
                rect: Rect {
                    x: 11,
                    y: 6,
                    width: 9,
                    height: 3,
                },
            },
            z_order: 1,
        },
    ];
    build_window_view_z_ordered(
        &ZOrderedWindowViewInput {
            window_width: 20,
            window_height: 10,
            viewport: viewport_for_client(20, 10, 0, 0),
            panes: &bottom_status_panes,
            active: Some(PaneKey::new(0)),
            marked: None,
            options: WindowViewOptions {
                border_status: PaneBorderStatus::Bottom,
                border_lines: PaneBorderLines::Single,
                border_indicators: PaneBorderIndicators::Colour,
            },
        },
        &mut buf,
    )
    .unwrap();
    let status_at_join = buf
        .runs()
        .iter()
        .find(|run| run.row == 5 && run.col <= 10 && run.col + run.len > 10)
        .unwrap();
    assert_eq!(
        status_at_join.kind,
        RunKind::PaneStatus {
            pane: PaneKey::new(2),
            offset: 0,
            border_type: BorderCellType::LeftRight,
            is_active: false,
            lines: PaneBorderLines::Single,
        }
    );
    assert_eq!(status_at_join.col, 2);
    assert_eq!(status_at_join.len, 18);
}

#[test]
fn variation_selector_widens_cell_and_changes_trimming() {
    let mut buf = StatusDrawBuffer::new();
    let base = CellStyle::new(
        Colour::parse(b"black").unwrap(),
        Colour::parse(b"green").unwrap(),
        Colour::DEFAULT,
        Attributes::NONE,
    );
    draw_status_line(
        &StatusDrawInput {
            expanded: b"A\xef\xb8\x8f",
            width: 1,
            base_style: base,
            colour_mode: ColourMode::Normal,
        },
        &mut buf,
    )
    .unwrap();
    assert_eq!(
        buf.spans(),
        &[StatusSpan {
            col: 0,
            width: 1,
            text: ByteRange { start: 0, len: 1 },
            link: None,
            style: base,
            kind: SpanKind::Background,
        }]
    );
    assert_eq!(buf.span_text(&buf.spans()[0]), b" ");

    draw_status_line(
        &StatusDrawInput {
            expanded: b"A\xef\xb8\x8fX",
            width: 4,
            base_style: base,
            colour_mode: ColourMode::Normal,
        },
        &mut buf,
    )
    .unwrap();
    let views: Vec<StatusSpanView<'_>> = buf.span_views().collect();
    assert_eq!(
        views,
        vec![
            StatusSpanView {
                col: 0,
                width: 3,
                text: b"A\xef\xb8\x8fX",
                link: None,
                style: base,
                kind: SpanKind::Drawn,
            },
            StatusSpanView {
                col: 3,
                width: 1,
                text: b" ",
                link: None,
                style: base,
                kind: SpanKind::Background,
            },
        ]
    );
}

#[test]
fn span_accessors_reject_stale_and_overflowing_ranges() {
    let mut buf = StatusDrawBuffer::new();
    draw_status_line(
        &StatusDrawInput {
            expanded: b"#[link=https://example.com]abcdef",
            width: 6,
            base_style: CellStyle::DEFAULT,
            colour_mode: ColourMode::Normal,
        },
        &mut buf,
    )
    .unwrap();
    let stale = buf.spans()[0].clone();

    draw_status_line(
        &StatusDrawInput {
            expanded: b"x",
            width: 1,
            base_style: CellStyle::DEFAULT,
            colour_mode: ColourMode::Normal,
        },
        &mut buf,
    )
    .unwrap();

    assert_eq!(buf.span_text(&stale), b"");
    assert_eq!(buf.span_link(&stale), None);
    assert_eq!(
        buf.try_span_text(&stale),
        Err(SpanRangeError {
            start: 0,
            len: 6,
            available: 1,
        })
    );
    assert_eq!(
        buf.try_span_link(&stale),
        Err(SpanRangeError {
            start: 0,
            len: 19,
            available: 0,
        })
    );

    let overflow = StatusSpan {
        col: 0,
        width: 1,
        text: ByteRange {
            start: u32::MAX,
            len: 2,
        },
        link: Some(ByteRange {
            start: u32::MAX,
            len: 3,
        }),
        style: CellStyle::DEFAULT,
        kind: SpanKind::Drawn,
    };
    assert_eq!(
        buf.try_span_text(&overflow),
        Err(SpanRangeError {
            start: u32::MAX,
            len: 2,
            available: 1,
        })
    );
    assert_eq!(
        buf.try_span_link(&overflow),
        Err(SpanRangeError {
            start: u32::MAX,
            len: 3,
            available: 0,
        })
    );
    let views: Vec<StatusSpanView<'_>> = buf.span_views().collect();
    assert_eq!(
        views,
        vec![StatusSpanView {
            col: 0,
            width: 1,
            text: b"x",
            link: None,
            style: CellStyle::DEFAULT,
            kind: SpanKind::Drawn,
        }]
    );
}

#[test]
fn buffer_capacity_and_style_parsers_enforce_named_maximums() {
    assert_eq!(
        WindowViewBuffer::try_with_capacity(WINDOW_WIDTH_MAX + 1, 0, 0).unwrap_err(),
        ViewCapacityError::WidthTooLarge {
            width: WINDOW_WIDTH_MAX + 1,
            max: WINDOW_WIDTH_MAX,
        }
    );
    assert_eq!(
        WindowViewBuffer::try_with_capacity(0, VIEW_RUNS_MAX + 1, 0).unwrap_err(),
        ViewCapacityError::TooManyRuns {
            count: VIEW_RUNS_MAX + 1,
            max: VIEW_RUNS_MAX,
        }
    );
    assert_eq!(
        WindowViewBuffer::try_with_capacity(0, 0, WINDOW_PANES_MAX + 1).unwrap_err(),
        ViewCapacityError::TooManyPanes {
            count: WINDOW_PANES_MAX + 1,
            max: WINDOW_PANES_MAX,
        }
    );
    let clamped = WindowViewBuffer::with_capacity(u32::MAX, 0, 0);
    assert!(clamped.runs().is_empty());

    let max_u32 = u32::try_from(STYLE_INPUT_BYTES_MAX).unwrap();
    let many_commas = vec![b','; STYLE_INPUT_BYTES_MAX + 1];
    assert_eq!(
        parse_style(CellStyle::DEFAULT, &many_commas),
        Err(StyleParseError::InputTooLong {
            len: max_u32 + 1,
            max: max_u32,
        })
    );

    let mut many_attrs = Vec::with_capacity(STYLE_INPUT_BYTES_MAX + 8);
    many_attrs.extend_from_slice(b"bold");
    while many_attrs.len() <= STYLE_INPUT_BYTES_MAX {
        many_attrs.extend_from_slice(b",dim");
    }
    let attrs_len = u32::try_from(many_attrs.len()).unwrap();
    assert_eq!(
        parse_attributes(&many_attrs),
        Err(StyleParseError::InputTooLong {
            len: attrs_len,
            max: max_u32,
        })
    );
}

#[test]
fn inset_corners_zero_width_and_link_record_limit() {
    let inset = [PaneEntry {
        pane: PaneKey::new(0),
        rect: Rect {
            x: 1,
            y: 1,
            width: 3,
            height: 2,
        },
    }];
    let mut view_buf = WindowViewBuffer::new();
    build_window_view(
        &WindowViewInput {
            window_width: 6,
            window_height: 5,
            viewport: viewport_for_client(6, 5, 0, 0),
            panes: &inset,
            active: None,
            marked: None,
            options: WindowViewOptions::default(),
        },
        &mut view_buf,
    )
    .unwrap();
    let cell_at = |r: u32, c: u32| {
        view_buf
            .runs()
            .iter()
            .find(|run| run.row == r && run.col <= c && run.col + run.len > c)
            .map(|run| match &run.kind {
                RunKind::Border(cell) => cell.cell_type,
                other => panic!("expected border at ({r},{c}), got {other:?}"),
            })
            .unwrap()
    };
    assert_eq!(cell_at(0, 0), BorderCellType::TopLeft);
    assert_eq!(cell_at(0, 4), BorderCellType::TopRight);
    assert_eq!(cell_at(3, 0), BorderCellType::BottomLeft);
    assert_eq!(cell_at(3, 4), BorderCellType::BottomRight);

    build_window_view(
        &WindowViewInput {
            window_width: 6,
            window_height: 5,
            viewport: viewport_for_client(0, 5, 0, 0),
            panes: &inset,
            active: None,
            marked: None,
            options: WindowViewOptions::default(),
        },
        &mut view_buf,
    )
    .unwrap();
    assert!(view_buf.runs().is_empty());

    let mut status_buf = StatusDrawBuffer::new();
    draw_status_line(
        &StatusDrawInput {
            expanded: b"#[fill=red]hello",
            width: 0,
            base_style: CellStyle::DEFAULT,
            colour_mode: ColourMode::Normal,
        },
        &mut status_buf,
    )
    .unwrap();
    assert!(status_buf.spans().is_empty());
    assert!(status_buf.ranges().is_empty());
    assert_eq!(status_buf.fill(), None);

    let mut many_links = Vec::new();
    for i in 0..=STATUS_LINKS_MAX {
        many_links.extend_from_slice(format!("#[link=u{i}]").as_bytes());
    }
    assert_eq!(
        draw_status_line(
            &StatusDrawInput {
                expanded: &many_links,
                width: 10,
                base_style: CellStyle::DEFAULT,
                colour_mode: ColourMode::Normal,
            },
            &mut status_buf,
        ),
        Err(StatusDrawError::LinkStorageFull {
            max: STATUS_LINKS_MAX,
        })
    );
}
