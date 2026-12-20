use multiplexer_layout::{
    Change, FloatingBorder, FloatingPaneSpec, FocusPolicy, Layout, LayoutError, PaneEntry, PaneKey,
    PaneReserve, Preset, PresetOptions, QuirkFix, Rect, ScrollbarReserve, SignedRect, SizeSpec,
    SplitAxis, SplitOptions, SplitScope, SplitSide, StatusRow, ZoomPolicy,
};

fn p(raw: u32) -> PaneKey {
    PaneKey::new(raw)
}

fn status_row_top() -> PaneReserve {
    PaneReserve {
        scrollbars: ScrollbarReserve::Off,
        status_row: StatusRow::Top,
    }
}

fn entry(id: u32, x: u32, y: u32, width: u32, height: u32) -> PaneEntry {
    PaneEntry {
        pane: p(id),
        rect: Rect {
            x,
            y,
            width,
            height,
        },
    }
}

#[test]
fn fix_full_split_zero_rows() {
    let mut layout = Layout::try_new(p(0), 20, 5).unwrap();
    assert_eq!(
        layout
            .split_full(
                SplitAxis::TopBottom,
                SplitSide::After,
                Some(SizeSpec::Cells(1)),
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(1))
    );
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::LeftRight,
                SplitSide::After,
                None,
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(2))
    );
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::TopBottom,
                SplitSide::After,
                None,
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(3))
    );
    let before = layout.clone();
    let report = layout.split_full(
        SplitAxis::LeftRight,
        SplitSide::After,
        None,
        FocusPolicy::Detach,
    );
    assert_eq!(report.result, Err(LayoutError::NoSpace));
    assert_eq!(report.fix(), Some(QuirkFix::FullSplitZeroRows));
    assert_eq!(layout, before);
    assert_eq!(
        layout.panes(),
        vec![
            entry(0, 0, 0, 10, 1),
            entry(3, 0, 2, 10, 1),
            entry(2, 11, 0, 9, 3),
            entry(1, 0, 4, 20, 1),
        ]
    );
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn fix_zoomed_full_split_zero_rows() {
    let mut layout = Layout::try_new(p(0), 20, 5).unwrap();
    assert_eq!(
        layout
            .split_full(
                SplitAxis::TopBottom,
                SplitSide::After,
                Some(SizeSpec::Cells(1)),
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(1))
    );
    for axis in [SplitAxis::LeftRight, SplitAxis::TopBottom] {
        let split = layout.split_pane(p(0), axis, SplitSide::After, None, FocusPolicy::Detach);
        assert!(split.result.is_ok());
    }
    let before = layout.clone();
    let report = layout.split_with(
        p(0),
        SplitOptions {
            axis: SplitAxis::LeftRight,
            side: SplitSide::After,
            scope: SplitScope::Full,
            size: None,
            focus: FocusPolicy::Detach,
            zoom: ZoomPolicy::Preserve,
            border: FloatingBorder::Bordered,
        },
    );
    assert_eq!(report.result, Err(LayoutError::NoSpace));
    assert_eq!(report.fix(), Some(QuirkFix::ZoomedFullSplitZeroRows));
    assert_eq!(layout, before);
    assert_eq!(layout.zoomed_pane(), None);
    assert_eq!(
        layout.panes(),
        vec![
            entry(0, 0, 0, 10, 1),
            entry(3, 0, 2, 10, 1),
            entry(2, 11, 0, 9, 3),
            entry(1, 0, 4, 20, 1),
        ]
    );
}

#[test]
fn fix_full_split_server_exit() {
    let mut layout = Layout::try_new(p(0), 20, 7).unwrap();
    assert_eq!(
        layout
            .split_full(
                SplitAxis::TopBottom,
                SplitSide::After,
                Some(SizeSpec::Cells(1)),
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(1))
    );
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::LeftRight,
                SplitSide::After,
                None,
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(2))
    );
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::TopBottom,
                SplitSide::After,
                Some(SizeSpec::Cells(1)),
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(3))
    );
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::TopBottom,
                SplitSide::After,
                None,
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(4))
    );
    let before = layout.clone();
    let report = layout.split_full(
        SplitAxis::LeftRight,
        SplitSide::After,
        None,
        FocusPolicy::Detach,
    );
    assert_eq!(report.result, Err(LayoutError::NoSpace));
    assert_eq!(report.fix(), Some(QuirkFix::FullSplitServerExit));
    assert_eq!(layout, before);
    assert_eq!(
        layout.panes(),
        vec![
            entry(0, 0, 0, 10, 1),
            entry(4, 0, 2, 10, 1),
            entry(3, 0, 4, 10, 1),
            entry(2, 11, 0, 9, 5),
            entry(1, 0, 6, 20, 1),
        ]
    );
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn fix_tiled_narrow_rows() {
    let mut layout = Layout::try_new(p(0), 1, 5).unwrap();
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::TopBottom,
                SplitSide::After,
                Some(SizeSpec::Cells(1)),
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(1))
    );
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::TopBottom,
                SplitSide::After,
                Some(SizeSpec::Cells(1)),
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(2))
    );
    let before = layout.clone();
    let report = layout.select_preset(Preset::Tiled);
    assert_eq!(report.result, Err(LayoutError::PresetDoesNotFit));
    assert_eq!(report.fix(), Some(QuirkFix::TiledNarrowRows));
    assert_eq!(layout, before);
    assert_eq!(
        layout.panes(),
        vec![
            entry(0, 0, 0, 1, 1),
            entry(2, 0, 2, 1, 1),
            entry(1, 0, 4, 1, 1),
        ]
    );
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn fix_tiled_narrow_server_exit() {
    let mut layout = Layout::try_new(p(0), 1, 13).unwrap();
    for expected in 1..=6 {
        assert_eq!(
            layout
                .split_pane(
                    p(0),
                    SplitAxis::TopBottom,
                    SplitSide::After,
                    Some(SizeSpec::Cells(1)),
                    FocusPolicy::Detach,
                )
                .result,
            Ok(p(expected))
        );
    }
    let before = layout.clone();
    let report = layout.select_preset(Preset::Tiled);
    assert_eq!(report.result, Err(LayoutError::PresetDoesNotFit));
    assert_eq!(report.fix(), Some(QuirkFix::TiledNarrowServerExit));
    assert_eq!(layout, before);
    assert_eq!(layout.pane_count(), 7);
    assert_eq!(layout.width(), 1);
    assert_eq!(layout.height(), 13);
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn fix_json_trim_exceeds_maximum() {
    let mut layout = Layout::try_new(p(0), 80, 24).unwrap();
    let before = layout.clone();
    let overwide = br#"{"V":2,"L":{"t":"h","w":10000,"h":10,"x":0,"y":0,"c":[{"t":"p","w":10000,"h":10,"x":0,"y":0,"i":0},{"t":"p","w":10000,"h":10,"x":0,"y":0,"i":1}]}}"#;
    let report = layout.select_layout(overwide);
    assert_eq!(
        report.result,
        Err(LayoutError::InvalidLayoutMessage(
            b"invalid width 20001".to_vec()
        ))
    );
    assert_eq!(report.fix(), Some(QuirkFix::JsonTrimExceedsMaximum));
    assert_eq!(layout, before);
    assert_eq!(layout.panes(), vec![entry(0, 0, 0, 80, 24)]);
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn fix_retile_narrow_neighbour() {
    let mut layout = Layout::try_new(p(0), 3, 5).unwrap();
    assert_eq!(
        layout
            .add_floating_pane(p(0), FloatingPaneSpec::default())
            .result,
        Ok(p(1))
    );
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::LeftRight,
                SplitSide::After,
                None,
                FocusPolicy::Attach,
            )
            .result,
        Ok(p(2))
    );
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::TopBottom,
                SplitSide::After,
                None,
                FocusPolicy::Attach,
            )
            .result,
        Ok(p(3))
    );
    let before = layout.clone();
    let report = layout.retile_pane(p(1), FocusPolicy::Attach);
    assert_eq!(report.result, Err(LayoutError::NoSpace));
    assert_eq!(report.fix(), Some(QuirkFix::RetileNarrowNeighbour));
    assert_eq!(report.fix().unwrap().id(), "layout.retile-narrow-neighbour");
    assert_eq!(layout, before);
    assert!(layout.is_pane_floating(p(1)));
    assert_eq!(
        layout.pane_signed_rect(p(0)),
        Some(SignedRect {
            x: 0,
            y: 0,
            width: 1,
            height: 2,
        })
    );
    assert_eq!(
        layout.pane_signed_rect(p(3)),
        Some(SignedRect {
            x: 0,
            y: 3,
            width: 1,
            height: 2,
        })
    );
    assert_eq!(
        layout.pane_signed_rect(p(2)),
        Some(SignedRect {
            x: 2,
            y: 0,
            width: 1,
            height: 5,
        })
    );
    assert_eq!(
        layout.pane_signed_rect(p(1)),
        Some(SignedRect {
            x: 4,
            y: 2,
            width: 1,
            height: 1,
        })
    );
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn fix_string_empty_branch_server_exit() {
    let mut layout = Layout::try_new(p(0), 80, 24).unwrap();
    let before = layout.clone();
    let report = layout.select_layout(b"7cb2,11x4,0,0{3x4,0,0,0,3x4,4,0,1,3x4,8,0[3x4,8,0,2]}");
    assert_eq!(report.result, Err(LayoutError::InvalidLayout));
    assert_eq!(report.fix(), Some(QuirkFix::StringEmptyBranchServerExit));
    assert_eq!(layout, before);
    assert_eq!(layout.panes(), vec![entry(0, 0, 0, 80, 24)]);
    assert_eq!(layout.check_invariants(), Ok(()));
}

fn split(layout: &mut Layout, target: u32, axis: SplitAxis, cells: Option<u32>) {
    let report = layout.split_pane(
        p(target),
        axis,
        SplitSide::After,
        cells.map(SizeSpec::Cells),
        FocusPolicy::Detach,
    );
    assert!(report.result.is_ok());
}

#[test]
fn fix_spread_squeezes_nested_split() {
    let mut layout = Layout::try_new(p(0), 20, 5).unwrap();
    split(&mut layout, 0, SplitAxis::LeftRight, Some(3));
    split(&mut layout, 0, SplitAxis::LeftRight, Some(9));
    split(&mut layout, 2, SplitAxis::TopBottom, None);
    for _ in 0..3 {
        split(&mut layout, 2, SplitAxis::LeftRight, Some(1));
    }
    let report = layout.spread(p(0));
    assert_eq!(report.result, Ok(Change::Applied));
    assert_eq!(report.fix(), Some(QuirkFix::SpreadSqueezesNestedSplit));
    assert_eq!(
        layout.panes(),
        vec![
            entry(0, 0, 0, 6, 5),
            entry(2, 7, 0, 1, 2),
            entry(6, 9, 0, 1, 2),
            entry(5, 11, 0, 1, 2),
            entry(4, 13, 0, 1, 2),
            entry(3, 7, 3, 7, 2),
            entry(1, 15, 0, 5, 5),
        ]
    );
    assert_eq!(layout.check_invariants(), Ok(()));

    let mut held = Layout::try_new(p(0), 12, 5).unwrap();
    split(&mut held, 0, SplitAxis::LeftRight, Some(7));
    split(&mut held, 1, SplitAxis::TopBottom, None);
    for _ in 0..3 {
        split(&mut held, 1, SplitAxis::LeftRight, Some(1));
    }
    let before = held.panes();
    let report = held.spread(p(0));
    assert_eq!(report.result, Ok(Change::Noop));
    assert_eq!(report.fix(), Some(QuirkFix::SpreadSqueezesNestedSplit));
    assert_eq!(held.panes(), before);
    assert_eq!(
        before,
        vec![
            entry(0, 0, 0, 4, 5),
            entry(1, 5, 0, 1, 2),
            entry(5, 7, 0, 1, 2),
            entry(4, 9, 0, 1, 2),
            entry(3, 11, 0, 1, 2),
            entry(2, 5, 3, 7, 2),
        ]
    );
}

#[test]
fn fix_border_status_minimum_even_vertical() {
    let mut layout = Layout::try_new(p(0), 20, 3).unwrap();
    let split = layout.split_pane(
        p(0),
        SplitAxis::LeftRight,
        SplitSide::After,
        None,
        FocusPolicy::Detach,
    );
    assert_eq!(split.result, Ok(p(1)));
    layout.set_pane_reserve(status_row_top());
    let report = layout.select_preset(Preset::EvenVertical);
    assert_eq!(report.result, Ok(Change::Applied));
    assert_eq!(
        report.fix(),
        Some(QuirkFix::BorderStatusMinimumEvenVertical)
    );
    assert_eq!((layout.width(), layout.height()), (20, 4));
    assert_eq!(
        layout.panes(),
        vec![entry(0, 0, 0, 20, 2), entry(1, 0, 3, 20, 1)]
    );
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn fix_main_pane_height_zero() {
    let mut layout = Layout::try_new(p(0), 3, 5).unwrap();
    layout.set_preset_options(PresetOptions {
        main_height: Some(SizeSpec::Cells(0)),
        ..PresetOptions::default()
    });
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::TopBottom,
                SplitSide::After,
                None,
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(1))
    );
    let report = layout.select_preset(Preset::MainHorizontal);
    assert_eq!(report.result, Ok(Change::Applied));
    assert_eq!(report.fix(), Some(QuirkFix::MainPaneHeightZero));
    assert_eq!(
        layout.panes(),
        vec![entry(0, 0, 0, 3, 1), entry(1, 0, 2, 3, 3)]
    );
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn fix_json_active_on_last_stack() {
    let mut layout = Layout::try_new(p(0), 81, 25).unwrap();
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::LeftRight,
                SplitSide::After,
                None,
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(1))
    );
    let json = br#"{"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":40,"h":25,"x":0,"y":0,"l":0,"i":0},{"t":"p","w":40,"h":25,"x":41,"y":0,"l":2,"i":1}]}}"#;
    let report = layout.select_layout(json);
    assert_eq!(report.result, Ok(Change::Applied));
    assert_eq!(report.fix(), Some(QuirkFix::JsonActiveOnLastStack));
    assert_eq!(layout.active_pane(), p(0));
    assert_eq!(layout.last_panes(), &[p(1)]);
    assert_eq!(
        layout.dump_v2(0).as_deref(),
        Some(
            r#"{"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":40,"h":25,"x":0,"y":0,"a":true,"i":0,"I":"%0"},{"t":"p","w":40,"h":25,"x":41,"y":0,"l":0,"i":1,"I":"%1"}]}}"#
        )
    );
    let last_target = layout.last_panes()[0];
    assert_eq!(layout.select_pane(last_target).result, Ok(Change::Applied));
    assert_eq!(layout.active_pane(), p(1));
    assert_eq!(layout.last_panes(), &[p(0)]);
    assert_eq!(layout.check_invariants(), Ok(()));

    assert_eq!(layout.select_pane(p(0)).result, Ok(Change::Applied));
    let float_json = br#"{"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":81,"h":25,"x":0,"y":0,"l":0,"i":0},{"t":"p","w":20,"h":6,"x":2,"y":1,"l":1,"z":0,"i":1}]}}"#;
    let float_report = layout.select_layout(float_json);
    assert_eq!(float_report.result, Ok(Change::Applied));
    assert_eq!(float_report.fix(), Some(QuirkFix::JsonActiveOnLastStack));
    assert_eq!(layout.active_pane(), p(0));
    assert_eq!(layout.last_panes(), &[p(1)]);
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn fix_json_unzooms_on_error() {
    let mut layout = Layout::try_new(p(0), 80, 24).unwrap();
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::LeftRight,
                SplitSide::After,
                None,
                FocusPolicy::Attach,
            )
            .result,
        Ok(p(1))
    );
    assert_eq!(layout.toggle_zoom(p(1)).result, Ok(Change::Applied));
    assert!(layout.is_zoomed());
    let before = layout.clone();
    let report = layout.select_layout(b"{bad}");
    assert_eq!(
        report.result,
        Err(LayoutError::InvalidLayoutMessage(
            b"tokenization error: bad}".to_vec()
        ))
    );
    assert_eq!(report.fix(), Some(QuirkFix::JsonUnzoomsOnError));
    assert_eq!(report.fix().unwrap().id(), "layout.json-unzooms-on-error");
    assert!(layout.is_zoomed());
    assert_eq!(layout, before);
    assert_eq!(layout.active_pane(), p(1));
    assert_eq!(layout.last_panes(), &[p(0)]);
    assert_eq!(
        layout.dump_v2(0).as_deref(),
        Some(
            r#"{"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":40,"h":24,"x":0,"y":0,"l":0,"i":0,"I":"%0"},{"t":"p","w":39,"h":24,"x":41,"y":0,"a":true,"i":1,"I":"%1"}]}}"#
        )
    );
    assert_eq!(
        layout.dump_visible_v2(0).as_deref(),
        Some(r#"{"V":2,"L":{"t":"p","w":80,"h":24,"x":0,"y":0,"a":true,"i":1,"I":"%1"}}"#)
    );
    assert_eq!(layout.check_invariants(), Ok(()));
}

fn v1_frame(body: &str) -> Vec<u8> {
    let mut sum = 0_u16;
    for &byte in body.as_bytes() {
        sum = sum.rotate_right(1).wrapping_add(u16::from(byte));
    }
    format!("{sum:04x},{body}").into_bytes()
}

#[test]
fn fix_root_repair_exceeds_maximum_uses_limit_id() {
    let mut layout = Layout::try_new(p(0), 80, 24).unwrap();
    assert_eq!(
        layout
            .split_pane(
                p(0),
                SplitAxis::LeftRight,
                SplitSide::After,
                None,
                FocusPolicy::Detach,
            )
            .result,
        Ok(p(1))
    );
    let before = layout.clone();

    let v1_oversize = v1_frame("10000x10,0,0{5000x10,0,0,0,5000x10,5001,0,1}");
    let v1_report = layout.select_layout(&v1_oversize);
    assert_eq!(v1_report.result, Err(LayoutError::InvalidLayout));
    assert_eq!(v1_report.fix(), Some(QuirkFix::RootExceedsMaximum));
    assert_eq!(
        v1_report.fix().unwrap().id(),
        "limit.layout.root-exceeds-maximum"
    );
    assert_eq!(layout, before);

    let v2_oversize = br#"{"V":2,"L":{"t":"h","w":10000,"h":10,"x":0,"y":0,"c":[{"t":"p","w":5000,"h":10,"x":0,"y":0,"i":0},{"t":"p","w":5000,"h":10,"x":5001,"y":0,"i":1}]}}"#;
    let v2_report = layout.select_layout(v2_oversize);
    assert_eq!(
        v2_report.result,
        Err(LayoutError::InvalidLayoutMessage(
            b"invalid width 10001".to_vec()
        ))
    );
    assert_eq!(v2_report.fix(), Some(QuirkFix::RootExceedsMaximum));
    assert_eq!(
        v2_report.fix().unwrap().id(),
        "limit.layout.root-exceeds-maximum"
    );
    assert_eq!(layout, before);
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn record_lists_each_layout_fix() {
    let record = include_str!("../../../conformance/differences-layout.json");
    assert!(!record.contains("\"decision\": \"deferred\""));
    for fixed_id in [
        "layout.zoomed-full-split-zero-rows",
        "layout.spread-squeezes-nested-split",
        "layout.border-status-minimum-even-vertical",
        "layout.retile-narrow-neighbour",
        "layout.json-unzooms-on-error",
        "limit.layout.root-exceeds-maximum",
    ] {
        let needle = format!("\"id\": \"{fixed_id}\",\n      \"decision\": \"fix\"");
        assert!(
            record.contains(&needle),
            "expected fix decision for {fixed_id}"
        );
    }

    let mut layout = Layout::try_new(p(0), 80, 24).unwrap();
    let bad = layout.select_layout(b"{bad}");
    assert_eq!(bad.fix(), None);
}
