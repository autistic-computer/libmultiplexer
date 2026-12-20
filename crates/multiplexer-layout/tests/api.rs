use multiplexer_layout::{
    CellSpec, Change, FloatingMoveSpec, FloatingPaneSpec, FocusPolicy, LAYOUT_DEPTH_MAX,
    LAYOUT_INPUT_BYTES_MAX, Layout, LayoutError, OverZoomPolicy, PANE_SIZE_MIN, PaneEntry, PaneKey,
    PaneReserve, PositionSpec, Preset, Rect, ResizeAnchor, RotateDirection, ScrollbarReserve,
    SignedRect, SizeSpec, SplitAxis, SplitSide, StatusRow, WINDOW_FLOATING_PANES_MAX,
    WINDOW_PANES_MAX, WINDOW_SIZE_MAX,
};

#[test]
fn simple_api_preview_split_remove_and_invariants() {
    let mut layout = Layout::try_new(PaneKey::new(10), 80, 24).unwrap();
    assert_eq!(layout.width(), 80);
    assert_eq!(layout.height(), 24);
    assert_eq!(layout.pane_count(), 1);
    assert_eq!(
        layout.pane_rect(PaneKey::new(10)),
        Some(Rect {
            x: 0,
            y: 0,
            width: 80,
            height: 24,
        })
    );
    let preview = layout
        .preview_split(PaneKey::new(10), SplitAxis::LeftRight)
        .unwrap();
    assert_eq!(
        preview,
        Rect {
            x: 41,
            y: 0,
            width: 39,
            height: 24,
        }
    );
    assert_eq!(layout.pane_count(), 1);
    let actual = layout
        .split(PaneKey::new(10), SplitAxis::LeftRight, PaneKey::new(11))
        .unwrap();
    assert_eq!(actual, preview);
    assert_eq!(layout.pane_count(), 2);
    assert_eq!(
        layout.split(PaneKey::new(10), SplitAxis::LeftRight, PaneKey::new(11)),
        Err(LayoutError::DuplicatePane)
    );
    assert_eq!(layout.check_invariants(), Ok(()));
    assert_eq!(layout.remove(PaneKey::new(10)), Ok(()));
    assert_eq!(layout.pane_count(), 1);
    assert_eq!(
        layout.pane_rect(PaneKey::new(11)),
        Some(Rect {
            x: 0,
            y: 0,
            width: 80,
            height: 24,
        })
    );
    assert_eq!(layout.remove(PaneKey::new(11)), Err(LayoutError::LastPane));
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn bounds_size_depth_pane_count_and_id_exhaustion() {
    assert_eq!(
        Layout::try_new(PaneKey::new(0), 0, 10),
        Err(LayoutError::InvalidSize)
    );
    assert_eq!(
        Layout::try_new(PaneKey::new(0), WINDOW_SIZE_MAX + 1, 10),
        Err(LayoutError::InvalidSize)
    );
    let mut layout = Layout::try_new(PaneKey::new(0), WINDOW_SIZE_MAX, PANE_SIZE_MIN).unwrap();
    for step in 1..WINDOW_PANES_MAX {
        let added = layout
            .split_pane(
                PaneKey::new(0),
                SplitAxis::LeftRight,
                SplitSide::After,
                Some(SizeSpec::Cells(1)),
                FocusPolicy::Detach,
            )
            .result
            .unwrap();
        assert_eq!(added, PaneKey::new(step));
    }
    assert_eq!(layout.pane_count(), WINDOW_PANES_MAX);
    assert_eq!(
        layout.split(
            PaneKey::new(0),
            SplitAxis::LeftRight,
            PaneKey::new(WINDOW_PANES_MAX),
        ),
        Err(LayoutError::PaneLimit)
    );
    assert_eq!(layout.check_invariants(), Ok(()));

    let mut deep = Layout::try_new(PaneKey::new(0), WINDOW_SIZE_MAX, WINDOW_SIZE_MAX).unwrap();
    let cur = PaneKey::new(0);
    for depth in 1..LAYOUT_DEPTH_MAX {
        let axis = if depth % 2 == 1 {
            SplitAxis::LeftRight
        } else {
            SplitAxis::TopBottom
        };
        let next = deep
            .split_pane(
                cur,
                axis,
                SplitSide::Before,
                Some(SizeSpec::Cells(1)),
                FocusPolicy::Detach,
            )
            .result
            .unwrap();
        assert_eq!(next, PaneKey::new(u32::try_from(depth).unwrap()));
    }
    let next_axis = if LAYOUT_DEPTH_MAX % 2 == 1 {
        SplitAxis::LeftRight
    } else {
        SplitAxis::TopBottom
    };
    assert_eq!(
        deep.split(
            cur,
            next_axis,
            PaneKey::new(u32::try_from(LAYOUT_DEPTH_MAX).unwrap())
        ),
        Err(LayoutError::DepthLimit)
    );
    assert_eq!(deep.check_invariants(), Ok(()));

    let mut exhausted = Layout::try_new(PaneKey::new(u32::MAX), 10, 10).unwrap();
    let report = exhausted.split_pane(
        PaneKey::new(u32::MAX),
        SplitAxis::LeftRight,
        SplitSide::After,
        None,
        FocusPolicy::Detach,
    );
    assert_eq!(report.result, Err(LayoutError::PaneIdExhausted));
}

#[test]
fn v1_and_v2_roundtrip_and_non_utf8_json_error() {
    let mut layout = Layout::try_new(PaneKey::new(0), 80, 24).unwrap();
    layout
        .split_pane(
            PaneKey::new(0),
            SplitAxis::LeftRight,
            SplitSide::After,
            None,
            FocusPolicy::Attach,
        )
        .result
        .unwrap();
    layout
        .split_pane(
            PaneKey::new(1),
            SplitAxis::TopBottom,
            SplitSide::After,
            None,
            FocusPolicy::Attach,
        )
        .result
        .unwrap();
    let v1 = layout.dump_v1();
    let v2 = layout.dump_v2(0).unwrap();
    let snapshot = layout.clone();

    assert_eq!(
        layout.select_layout(v1.as_bytes()).result,
        Ok(Change::Applied)
    );
    assert_eq!(layout.panes(), snapshot.panes());

    assert_eq!(
        layout.select_layout(v2.as_bytes()).result,
        Ok(Change::Applied)
    );
    assert_eq!(layout, snapshot);

    let bad_bytes = b"{\"V\":2,\"L\":{\"t\":\"\xff\",\"w\":80,\"h\":24,\"x\":0,\"y\":0,\"i\":0}}";
    let err = layout.select_layout(bad_bytes);
    assert_eq!(
        err.result,
        Err(LayoutError::InvalidLayoutMessage(
            b"unknown cell type \"\xff\"".to_vec()
        ))
    );
    assert_eq!(layout, snapshot);
}

fn unary_chain(pane: PaneKey, width: u32, height: u32, wrappers: usize) -> CellSpec {
    let mut node = CellSpec::Pane {
        pane,
        width,
        height,
    };
    for step in 0..wrappers {
        let axis = if step % 2 == 0 {
            SplitAxis::TopBottom
        } else {
            SplitAxis::LeftRight
        };
        node = CellSpec::Node {
            axis,
            width,
            height,
            children: vec![node],
        };
    }
    node
}

fn build_binary_tree_spec(start: u32, count: u32) -> CellSpec {
    if count == 1 {
        return CellSpec::Pane {
            pane: PaneKey::new(start),
            width: 1,
            height: 1,
        };
    }
    let left_count = count / 2;
    let right_count = count - left_count;
    let left = build_binary_tree_spec(start, left_count);
    let right = build_binary_tree_spec(start + left_count, right_count);
    CellSpec::Node {
        axis: SplitAxis::LeftRight,
        width: count * 2 - 1,
        height: 1,
        children: vec![left, right],
    }
}

#[test]
fn errors_preserve_geometry_and_arena_capacity() {
    let spec = CellSpec::Pane {
        pane: PaneKey::new(0),
        width: 5,
        height: 1,
    };
    let mut layout = Layout::from_tree(&spec, Some(PaneKey::new(1)), Some((3, 1)), None).unwrap();
    let expected_rect = Rect {
        x: 0,
        y: 0,
        width: 5,
        height: 1,
    };
    let before = layout.clone();

    assert_eq!(
        layout
            .split_pane(
                PaneKey::new(99),
                SplitAxis::LeftRight,
                SplitSide::After,
                None,
                FocusPolicy::Detach,
            )
            .result,
        Err(LayoutError::PaneNotFound)
    );
    assert_eq!(layout.pane_rect(PaneKey::new(0)), Some(expected_rect));
    assert_eq!(layout, before);

    assert_eq!(
        layout
            .split_full(
                SplitAxis::TopBottom,
                SplitSide::After,
                None,
                FocusPolicy::Detach
            )
            .result,
        Err(LayoutError::NoSpace)
    );
    assert_eq!(layout.pane_rect(PaneKey::new(0)), Some(expected_rect));
    assert_eq!(layout, before);

    assert_eq!(
        layout
            .resize_pane_to(
                PaneKey::new(0),
                SplitAxis::LeftRight,
                SizeSpec::Cells(WINDOW_SIZE_MAX + 1),
            )
            .result,
        Err(LayoutError::WidthTooLarge)
    );
    assert_eq!(layout.pane_rect(PaneKey::new(0)), Some(expected_rect));
    assert_eq!(layout, before);

    assert_eq!(
        layout.select_layout(b"0000,bad").result,
        Err(LayoutError::InvalidLayout)
    );
    assert_eq!(layout.pane_rect(PaneKey::new(0)), Some(expected_rect));
    assert_eq!(layout, before);

    let mut children = Vec::with_capacity(34);
    for id in 0..32_u32 {
        children.push(unary_chain(PaneKey::new(id), 1, 5, 254));
    }
    children.push(unary_chain(PaneKey::new(32), 1, 5, 28));
    children.push(CellSpec::Pane {
        pane: PaneKey::new(33),
        width: 5,
        height: 5,
    });
    let full_arena_spec = CellSpec::Node {
        axis: SplitAxis::LeftRight,
        width: 71,
        height: 5,
        children,
    };
    let mut near_full =
        Layout::from_tree(&full_arena_spec, Some(PaneKey::new(34)), None, None).unwrap();
    assert_eq!(near_full.check_invariants(), Ok(()));

    assert_eq!(
        near_full.split(PaneKey::new(33), SplitAxis::TopBottom, PaneKey::new(34)),
        Err(LayoutError::PaneLimit)
    );
    assert_eq!(near_full.check_invariants(), Ok(()));

    assert_eq!(
        near_full.split(PaneKey::new(33), SplitAxis::LeftRight, PaneKey::new(34)),
        Ok(Rect {
            x: 69,
            y: 0,
            width: 2,
            height: 5,
        })
    );
    assert_eq!(near_full.pane_count(), 35);
    assert_eq!(near_full.check_invariants(), Ok(()));
}

#[test]
fn import_and_focus_validate_before_publishing_and_invariants_allow_unary() {
    let single = CellSpec::Pane {
        pane: PaneKey::new(0),
        width: 80,
        height: 24,
    };
    let oversize_order: Vec<PaneKey> = (0..=WINDOW_PANES_MAX).map(PaneKey::new).collect();
    assert_eq!(
        Layout::from_tree(&single, None, None, Some(&oversize_order)),
        Err(LayoutError::PaneLimit)
    );

    let overflow_children = CellSpec::Node {
        axis: SplitAxis::LeftRight,
        width: 10,
        height: 10,
        children: vec![
            CellSpec::Pane {
                pane: PaneKey::new(0),
                width: u32::MAX - 1,
                height: 10,
            },
            CellSpec::Pane {
                pane: PaneKey::new(1),
                width: 3,
                height: 10,
            },
        ],
    };
    assert_eq!(
        Layout::from_tree(&overflow_children, Some(PaneKey::new(2)), None, None),
        Err(LayoutError::InvalidSize)
    );

    assert_eq!(
        Layout::from_tree(&single, Some(PaneKey::new(1)), Some((0, 10)), None),
        Err(LayoutError::InvalidSize)
    );
    assert_eq!(
        Layout::from_tree(
            &single,
            Some(PaneKey::new(1)),
            Some((WINDOW_SIZE_MAX + 1, 10)),
            None,
        ),
        Err(LayoutError::InvalidSize)
    );
    assert_eq!(
        Layout::from_tree(&single, Some(PaneKey::new(0)), None, None),
        Err(LayoutError::InvalidLayout)
    );
    assert_eq!(
        Layout::from_tree(
            &single,
            Some(PaneKey::new(1)),
            None,
            Some(&[PaneKey::new(9)])
        ),
        Err(LayoutError::PaneNotFound)
    );

    let dup_tree = CellSpec::Node {
        axis: SplitAxis::LeftRight,
        width: 5,
        height: 1,
        children: vec![
            CellSpec::Pane {
                pane: PaneKey::new(0),
                width: 2,
                height: 1,
            },
            CellSpec::Pane {
                pane: PaneKey::new(0),
                width: 2,
                height: 1,
            },
        ],
    };
    assert_eq!(
        Layout::from_tree(&dup_tree, Some(PaneKey::new(1)), None, None),
        Err(LayoutError::DuplicatePane)
    );

    let mut two = Layout::try_new(PaneKey::new(0), 10, 4).unwrap();
    two.split(PaneKey::new(0), SplitAxis::LeftRight, PaneKey::new(1))
        .unwrap();
    assert_eq!(
        two.set_focus(PaneKey::new(0), &[PaneKey::new(0)]),
        Err(LayoutError::DuplicatePane)
    );
    assert_eq!(
        two.set_focus(PaneKey::new(0), &[PaneKey::new(99)]),
        Err(LayoutError::PaneNotFound)
    );
    assert_eq!(
        two.set_focus(PaneKey::new(0), &oversize_order),
        Err(LayoutError::PaneLimit)
    );
    assert_eq!(two.active_pane(), PaneKey::new(0));
    assert!(two.last_panes().is_empty());

    let mut unary = Layout::try_new(PaneKey::new(0), 10, 4).unwrap();
    assert_eq!(
        unary.select_layout(b"2a46,10x4,0,0{10x4,0,0,0}").result,
        Ok(Change::Applied)
    );
    assert!(!unary.is_well_formed());
    assert!(unary.is_tiled());
    assert_eq!(unary.check_invariants(), Ok(()));
}

#[test]
fn json_roundtrip_1024_pane_binary_tree_and_byte_limit() {
    let root = build_binary_tree_spec(0, WINDOW_PANES_MAX);
    let mut layout =
        Layout::from_tree(&root, Some(PaneKey::new(WINDOW_PANES_MAX)), None, None).unwrap();
    assert_eq!(layout.width(), 2_047);
    assert_eq!(layout.height(), 1);
    assert_eq!(layout.pane_count(), WINDOW_PANES_MAX);
    assert_eq!(layout.check_invariants(), Ok(()));

    let v2_detached = layout.dump_v2(0).unwrap();
    assert!(v2_detached.len() <= LAYOUT_INPUT_BYTES_MAX);
    let snapshot_detached = layout.clone();
    assert_eq!(
        layout.select_layout(v2_detached.as_bytes()).result,
        Ok(Change::Applied)
    );
    assert_eq!(layout, snapshot_detached);

    let full_last: Vec<PaneKey> = (1..WINDOW_PANES_MAX).map(PaneKey::new).collect();
    layout.set_focus(PaneKey::new(0), &full_last).unwrap();
    let v2_full = layout.dump_v2(0).unwrap();
    assert!(v2_full.len() <= LAYOUT_INPUT_BYTES_MAX);
    let snapshot_full = layout.clone();
    assert_eq!(
        layout.select_layout(v2_full.as_bytes()).result,
        Ok(Change::Applied)
    );
    assert_eq!(layout, snapshot_full);

    let mut huge_v1 = vec![b'a'; LAYOUT_INPUT_BYTES_MAX + 1];
    huge_v1[..5].copy_from_slice(b"0000,");
    assert_eq!(
        layout.select_layout(&huge_v1).result,
        Err(LayoutError::InputTooLarge)
    );

    let mut huge_json = b"{\"V\":2,\"L\":{\"t\":\"".to_vec();
    huge_json.resize(LAYOUT_INPUT_BYTES_MAX + 1, b'x');
    assert_eq!(
        layout.select_layout(&huge_json).result,
        Err(LayoutError::InputTooLarge)
    );
}

#[test]
fn linear_donors_panes_rotate_and_json_at_pane_limit() {
    let mut children = Vec::with_capacity(usize::try_from(WINDOW_PANES_MAX).unwrap());
    children.push(CellSpec::Pane {
        pane: PaneKey::new(0),
        width: 1,
        height: 1,
    });
    for id in 1..WINDOW_PANES_MAX {
        children.push(CellSpec::Pane {
            pane: PaneKey::new(id),
            width: 2,
            height: 1,
        });
    }
    let width = 1 + (WINDOW_PANES_MAX - 1) * 2 + (WINDOW_PANES_MAX - 1);
    let spec = CellSpec::Node {
        axis: SplitAxis::LeftRight,
        width,
        height: 1,
        children,
    };
    let mut layout =
        Layout::from_tree(&spec, Some(PaneKey::new(WINDOW_PANES_MAX)), None, None).unwrap();
    let donors = i64::from(WINDOW_PANES_MAX - 1);
    assert_eq!(
        layout
            .resize_pane(PaneKey::new(0), SplitAxis::LeftRight, donors)
            .result,
        Ok(Change::Applied)
    );
    let entries = layout.panes();
    assert_eq!(entries.len(), usize::try_from(WINDOW_PANES_MAX).unwrap());
    assert_eq!(
        entries[0],
        PaneEntry {
            pane: PaneKey::new(0),
            rect: Rect {
                x: 0,
                y: 0,
                width: WINDOW_PANES_MAX,
                height: 1,
            },
        }
    );
    assert_eq!(
        entries[usize::try_from(WINDOW_PANES_MAX - 1).unwrap()],
        PaneEntry {
            pane: PaneKey::new(WINDOW_PANES_MAX - 1),
            rect: Rect {
                x: width - 1,
                y: 0,
                width: 1,
                height: 1,
            },
        }
    );

    assert_eq!(
        layout.rotate(RotateDirection::Up).result,
        Ok(Change::Applied)
    );
    assert_eq!(layout.pane_order()[0], PaneKey::new(1));
    assert_eq!(
        layout.pane_order()[usize::try_from(WINDOW_PANES_MAX - 1).unwrap()],
        PaneKey::new(0)
    );
    assert_eq!(
        layout.pane_rect(PaneKey::new(1)),
        Some(Rect {
            x: 0,
            y: 0,
            width: WINDOW_PANES_MAX,
            height: 1,
        })
    );

    let dumped = layout.dump_v2(0).unwrap();
    let before_select = layout.clone();
    assert_eq!(
        layout.select_layout(dumped.as_bytes()).result,
        Ok(Change::Applied)
    );
    assert_eq!(layout, before_select);
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn floating_limit_negative_coords_and_over_zoom_sync() {
    let mut capped = Layout::try_new(PaneKey::new(0), 80, 24).unwrap();
    for expected in 1..=WINDOW_FLOATING_PANES_MAX {
        let added = capped.add_floating_pane(
            PaneKey::new(0),
            FloatingPaneSpec {
                width: Some(SizeSpec::Cells(10)),
                height: Some(SizeSpec::Cells(5)),
                focus: FocusPolicy::Detach,
                ..FloatingPaneSpec::default()
            },
        );
        assert_eq!(added.result, Ok(PaneKey::new(expected)));
    }
    assert_eq!(capped.floating_pane_count(), WINDOW_FLOATING_PANES_MAX);
    let before = capped.clone();
    let extra = capped.add_floating_pane(PaneKey::new(0), FloatingPaneSpec::default());
    assert_eq!(extra.result, Err(LayoutError::FloatingPaneLimit));
    assert_eq!(capped, before);
    assert_eq!(capped.check_invariants(), Ok(()));

    let mut layout = Layout::try_new(PaneKey::new(0), 80, 24).unwrap();
    assert_eq!(
        layout
            .split_pane(
                PaneKey::new(0),
                SplitAxis::LeftRight,
                SplitSide::After,
                None,
                FocusPolicy::Detach,
            )
            .result,
        Ok(PaneKey::new(1))
    );
    assert_eq!(
        layout
            .add_floating_pane(
                PaneKey::new(0),
                FloatingPaneSpec {
                    width: Some(SizeSpec::Cells(12)),
                    height: Some(SizeSpec::Cells(6)),
                    x: Some(PositionSpec::Cells(-4)),
                    y: Some(PositionSpec::Cells(-2)),
                    over_zoom: OverZoomPolicy::FloatOverZoom,
                    focus: FocusPolicy::Detach,
                    ..FloatingPaneSpec::default()
                },
            )
            .result,
        Ok(PaneKey::new(2))
    );
    let neg_rect = layout.pane_signed_rect(PaneKey::new(2)).unwrap();
    assert_eq!(
        neg_rect,
        SignedRect {
            x: -3,
            y: -1,
            width: 10,
            height: 4,
        }
    );
    assert_eq!(Rect::try_from(neg_rect), Err(LayoutError::InvalidPosition));

    assert_eq!(layout.zoom(PaneKey::new(0)).result, Ok(Change::Applied));
    assert_eq!(layout.pane_unzoomed_size(PaneKey::new(0)), Some((40, 24)));
    assert_eq!(
        layout
            .move_floating_pane(
                PaneKey::new(2),
                FloatingMoveSpec {
                    dx: -2,
                    dy: 3,
                    ..FloatingMoveSpec::default()
                },
            )
            .result,
        Ok(Change::Applied)
    );
    assert_eq!(
        layout
            .resize_floating_pane(
                PaneKey::new(2),
                SplitAxis::LeftRight,
                4,
                ResizeAnchor::Start,
            )
            .result,
        Ok(Change::Applied)
    );
    assert_eq!(layout.unzoom().result, Ok(Change::Applied));
    assert_eq!(
        layout.pane_signed_rect(PaneKey::new(2)),
        Some(SignedRect {
            x: -9,
            y: 2,
            width: 14,
            height: 4,
        })
    );
    let dumped = layout.dump_v2(0).unwrap();
    let snapshot = layout.clone();
    assert_eq!(
        layout.select_layout(dumped.as_bytes()).result,
        Ok(Change::Applied)
    );
    assert_eq!(layout, snapshot);
    assert_eq!(layout.check_invariants(), Ok(()));
}

fn pane_spans(layout: &Layout, axis: SplitAxis) -> Vec<(u32, u32)> {
    layout
        .panes()
        .iter()
        .map(|entry| match axis {
            SplitAxis::LeftRight => (entry.pane.raw(), entry.rect.width),
            SplitAxis::TopBottom => (entry.pane.raw(), entry.rect.height),
        })
        .collect()
}

#[test]
fn scrollbar_reserve_reads_the_active_pane_for_fits_and_the_target_for_splits() {
    let wide = PaneKey::new(0);
    let narrow = PaneKey::new(1);
    let mut layout = Layout::try_new(wide, 80, 24).unwrap();
    let split = layout.split_pane(
        wide,
        SplitAxis::LeftRight,
        SplitSide::After,
        None,
        FocusPolicy::Detach,
    );
    assert_eq!(split.result, Ok(narrow));
    layout.set_pane_scrollbar(wide, 5).unwrap();
    layout.set_pane_scrollbar(narrow, 1).unwrap();
    layout.set_pane_reserve(PaneReserve {
        scrollbars: ScrollbarReserve::Right,
        status_row: StatusRow::Off,
    });

    layout.resize_window(3, 24).into_result().unwrap();
    assert_eq!(layout.width(), 13);
    layout.select_pane(narrow).into_result().unwrap();
    layout.resize_window(3, 24).into_result().unwrap();
    assert_eq!(layout.width(), 5);

    layout.set_reserve_pane(Some(wide));
    layout.fit_window(3, 24).unwrap();
    assert_eq!(layout.width(), 5);
    layout.fit_window(80, 24).unwrap();
    layout.fit_window(3, 24).unwrap();
    assert_eq!(layout.width(), 13);
    layout.set_reserve_pane(None);

    layout.resize_window(9, 24).into_result().unwrap();
    assert_eq!(pane_spans(&layout, SplitAxis::LeftRight), [(0, 4), (1, 4)]);
    let refused = layout.split_pane(
        wide,
        SplitAxis::LeftRight,
        SplitSide::After,
        None,
        FocusPolicy::Detach,
    );
    assert_eq!(refused.result, Err(LayoutError::NoSpace));
    let fitted = layout.split_pane(
        narrow,
        SplitAxis::LeftRight,
        SplitSide::After,
        None,
        FocusPolicy::Detach,
    );
    assert_eq!(fitted.result, Ok(PaneKey::new(2)));
    assert_eq!(
        pane_spans(&layout, SplitAxis::LeftRight),
        [(0, 4), (1, 2), (2, 1)]
    );
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn status_row_keeps_two_rows_for_the_panes_on_its_edge() {
    let mut layout = Layout::try_new(PaneKey::new(0), 80, 24).unwrap();
    for axis in [SplitAxis::LeftRight, SplitAxis::TopBottom] {
        let split = layout.split_pane(
            PaneKey::new(0),
            axis,
            SplitSide::After,
            None,
            FocusPolicy::Detach,
        );
        assert!(split.result.is_ok());
    }
    layout.set_pane_reserve(PaneReserve {
        scrollbars: ScrollbarReserve::Off,
        status_row: StatusRow::Bottom,
    });

    layout
        .select_preset(Preset::EvenVertical)
        .into_result()
        .unwrap();
    assert_eq!(
        pane_spans(&layout, SplitAxis::TopBottom),
        [(0, 7), (2, 7), (1, 8)]
    );
    layout
        .resize_pane_to(PaneKey::new(0), SplitAxis::TopBottom, SizeSpec::Cells(30))
        .into_result()
        .unwrap();
    assert_eq!(
        pane_spans(&layout, SplitAxis::TopBottom),
        [(0, 19), (2, 1), (1, 2)]
    );
    layout
        .resize_pane_to(PaneKey::new(1), SplitAxis::TopBottom, SizeSpec::Cells(30))
        .into_result()
        .unwrap();
    assert_eq!(
        pane_spans(&layout, SplitAxis::TopBottom),
        [(0, 1), (2, 1), (1, 20)]
    );
    layout.resize_window(80, 4).into_result().unwrap();
    assert_eq!(layout.height(), 6);
    assert_eq!(
        pane_spans(&layout, SplitAxis::TopBottom),
        [(0, 1), (2, 1), (1, 2)]
    );
    assert_eq!(layout.check_invariants(), Ok(()));
}

#[test]
fn spread_gives_a_nested_split_its_share() {
    let pane = PaneKey::new;
    let cell = |id: u32, x: u32, y: u32, width: u32, height: u32| PaneEntry {
        pane: pane(id),
        rect: Rect {
            x,
            y,
            width,
            height,
        },
    };
    let mut layout = Layout::try_new(pane(0), 12, 3).unwrap();
    for (target, axis, size) in [
        (0, SplitAxis::LeftRight, Some(SizeSpec::Cells(1))),
        (0, SplitAxis::LeftRight, Some(SizeSpec::Cells(1))),
        (2, SplitAxis::TopBottom, None),
    ] {
        let split = layout.split_pane(
            pane(target),
            axis,
            SplitSide::After,
            size,
            FocusPolicy::Detach,
        );
        assert!(split.result.is_ok());
    }
    let report = layout.spread(pane(0));
    assert_eq!(report.result, Ok(Change::Applied));
    assert_eq!(report.fix(), None);
    assert_eq!(
        layout.panes(),
        vec![
            cell(0, 0, 0, 4, 3),
            cell(2, 5, 0, 3, 1),
            cell(3, 5, 2, 3, 1),
            cell(1, 9, 0, 3, 3),
        ]
    );
    assert_eq!(layout.check_invariants(), Ok(()));

    let mut rows = Layout::try_new(pane(0), 20, 13).unwrap();
    for _ in 0..3 {
        let split = rows.split_pane(
            pane(0),
            SplitAxis::LeftRight,
            SplitSide::After,
            None,
            FocusPolicy::Detach,
        );
        assert!(split.result.is_ok());
    }
    let nested = b"3423,20x13,0,0[20x4,0,0[20x2,0,0,0,20x1,0,3,1],20x3,0,5,2,20x4,0,9,3]";
    assert_eq!(rows.select_layout(nested).result, Ok(Change::Applied));
    rows.set_pane_reserve(PaneReserve {
        scrollbars: ScrollbarReserve::Off,
        status_row: StatusRow::Top,
    });
    let report = rows.spread(pane(0));
    assert_eq!(report.result, Ok(Change::Applied));
    assert_eq!(report.fix(), None);
    assert_eq!(
        rows.panes(),
        vec![
            cell(0, 0, 0, 20, 3),
            cell(3, 0, 4, 20, 1),
            cell(2, 0, 6, 20, 3),
            cell(1, 0, 10, 20, 3),
        ]
    );
    assert_eq!(rows.check_invariants(), Ok(()));
}
