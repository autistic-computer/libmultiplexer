#![expect(unsafe_code, reason = "exercises the exported layout C ABI directly")]

use std::{fmt::Write as _, ptr, thread};

use multiplexer_ffi::{
    MuxLayout, MuxLayoutFloatOptions, MuxLayoutFloatingMove, MuxLayoutFloatingOptions,
    MuxLayoutPane, MuxLayoutPaneState, MuxLayoutPosition, MuxLayoutPresetOptions, MuxLayoutSize,
    MuxLayoutSplitOptions, MuxLayoutSplitWithOptions, mux_layout_add_floating_pane,
    mux_layout_create, mux_layout_dump_v1, mux_layout_dump_v2, mux_layout_dump_visible_v1,
    mux_layout_dump_visible_v2, mux_layout_find_pane, mux_layout_find_pane_state,
    mux_layout_float_pane, mux_layout_free, mux_layout_is_zoomed, mux_layout_last_error,
    mux_layout_last_fixes, mux_layout_last_preset, mux_layout_modal_pane,
    mux_layout_move_floating_pane, mux_layout_pane_count, mux_layout_pane_order,
    mux_layout_pane_states, mux_layout_panes, mux_layout_place_floating_pane,
    mux_layout_read_preset_options, mux_layout_remove, mux_layout_reorder_floating_pane,
    mux_layout_repeat_last_preset, mux_layout_resize_floating_pane,
    mux_layout_resize_floating_pane_to, mux_layout_resize_pane, mux_layout_resize_pane_to,
    mux_layout_resize_window, mux_layout_retile_pane, mux_layout_rotate,
    mux_layout_rotate_with_zoom, mux_layout_select_layout, mux_layout_select_next_preset,
    mux_layout_select_pane, mux_layout_select_pane_with_zoom, mux_layout_select_preset,
    mux_layout_select_previous_preset, mux_layout_set_floating_z_index, mux_layout_set_pane_border,
    mux_layout_set_preset_options, mux_layout_split, mux_layout_split_full, mux_layout_split_with,
    mux_layout_spread, mux_layout_swap_panes, mux_layout_swap_panes_with_zoom,
    mux_layout_toggle_zoom, mux_layout_unzoom, mux_layout_window_size, mux_layout_z_order,
    mux_layout_zoom, mux_layout_zoomed_pane,
};
use multiplexer_layout::{
    Change, FloatPaneSpec, FloatingBorder, FloatingMoveSpec, FloatingPaneSpec, FloatingPlacement,
    FocusPolicy, LAYOUT_INPUT_BYTES_MAX, Layout, ModalPolicy, OverZoomPolicy, PaneKey, PaneState,
    PositionSpec, Preset, PresetOptions, ResizeAnchor, RotateDirection, SizeSpec, SplitAxis,
    SplitOptions, SplitScope, SplitSide, WINDOW_FLOATING_PANES_MAX, ZOrderMove, ZoomPolicy,
};

const MUX_OK: i32 = 0;
const MUX_ABSENT: i32 = 1;
const MUX_BAD_ARGUMENT: i32 = -1;
const MUX_TOO_SMALL: i32 = -4;
const MUX_TOO_LARGE: i32 = -5;
const MUX_LAYOUT_NOT_FOUND: i32 = -100;
const MUX_LAYOUT_NO_SPACE: i32 = -101;
const MUX_LAYOUT_LAST_PANE: i32 = -102;
const MUX_LAYOUT_INVALID: i32 = -103;
const MUX_LAYOUT_NOT_FLOATING: i32 = -105;
const MUX_LAYOUT_ALREADY_FLOATING: i32 = -106;
const MUX_LAYOUT_MODAL_EXISTS: i32 = -107;
const MUX_LAYOUT_PANE_IS_MODAL: i32 = -108;
const MUX_LAYOUT_ZOOMED: i32 = -109;
const MUX_LAYOUT_NOT_ZOOMED: i32 = -110;
const MUX_LAYOUT_SINGLE_PANE: i32 = -111;
const MUX_LAYOUT_INVALID_POSITION: i32 = -112;

const MUX_LAYOUT_AXIS_LEFT_RIGHT: u32 = 1;
const MUX_LAYOUT_AXIS_TOP_BOTTOM: u32 = 2;
const MUX_LAYOUT_SIDE_AFTER: u32 = 1;
const MUX_LAYOUT_SIDE_BEFORE: u32 = 2;
const MUX_LAYOUT_FOCUS_ATTACH: u32 = 1;
const MUX_LAYOUT_FOCUS_DETACH: u32 = 2;
const MUX_LAYOUT_SIZE_DEFAULT: u32 = 0;
const MUX_LAYOUT_SIZE_CELLS: u32 = 1;
const MUX_LAYOUT_SIZE_PERCENT: u32 = 2;
const MUX_LAYOUT_POSITION_DEFAULT: u32 = 0;
const MUX_LAYOUT_POSITION_CELLS: u32 = 1;
const MUX_LAYOUT_POSITION_PERCENT: u32 = 2;
const MUX_LAYOUT_ROTATE_UP: u32 = 1;
const MUX_LAYOUT_ROTATE_DOWN: u32 = 2;
const MUX_LAYOUT_PRESET_MAIN_HORIZONTAL: u32 = 3;
const MUX_LAYOUT_PRESET_MAIN_VERTICAL: u32 = 5;
const MUX_LAYOUT_PRESET_TILED: u32 = 7;
const MUX_LAYOUT_ZOOM_UNZOOM: u32 = 1;
const MUX_LAYOUT_ZOOM_PRESERVE: u32 = 2;
const MUX_LAYOUT_SPLIT_TARGET: u32 = 1;
const MUX_LAYOUT_BORDER_BORDERED: u32 = 1;
const MUX_LAYOUT_BORDER_NONE: u32 = 2;
const MUX_LAYOUT_MODAL_REGULAR: u32 = 1;
const MUX_LAYOUT_MODAL_MODAL: u32 = 2;
const MUX_LAYOUT_OVER_ZOOM_HIDE: u32 = 1;
const MUX_LAYOUT_OVER_ZOOM_FLOAT: u32 = 2;
const MUX_LAYOUT_RESIZE_END: u32 = 1;
const MUX_LAYOUT_RESIZE_START: u32 = 2;
const MUX_LAYOUT_Z_FRONT: u32 = 1;
const MUX_LAYOUT_Z_BACK: u32 = 2;
const MUX_LAYOUT_Z_FORWARD: u32 = 3;
const MUX_LAYOUT_Z_BACKWARD: u32 = 4;
const MUX_LAYOUT_PLACEMENT_TOP_LEFT: u32 = 1;
const MUX_LAYOUT_PLACEMENT_CENTER: u32 = 5;

const MUX_LAYOUT_PANE_FLOATING: u32 = 1 << 0;
const MUX_LAYOUT_PANE_MODAL: u32 = 1 << 1;
const MUX_LAYOUT_PANE_ZOOMED: u32 = 1 << 2;
const MUX_LAYOUT_PANE_VISIBLE: u32 = 1 << 3;

const LAYOUT_OUTPUT_BYTES_MAX: usize = 1_048_576;

fn direct_pane_flags(state: PaneState, zoomed_pane: Option<PaneKey>) -> u32 {
    let mut flags = 0_u32;
    if state.floating {
        flags |= MUX_LAYOUT_PANE_FLOATING;
    }
    if state.modal {
        flags |= MUX_LAYOUT_PANE_MODAL;
    }
    if zoomed_pane == Some(state.pane) {
        flags |= MUX_LAYOUT_PANE_ZOOMED;
    }
    if state.visible {
        flags |= MUX_LAYOUT_PANE_VISIBLE;
    }
    flags
}

fn format_layout_step(layout: &Layout, step_name: &str, out: &mut String) {
    let zoomed = layout.zoomed_pane();
    writeln!(out, "step {step_name}").unwrap();
    write!(
        out,
        "window {}x{} panes={} zoomed={} order=",
        layout.width(),
        layout.height(),
        layout.pane_count(),
        u32::from(layout.is_zoomed())
    )
    .unwrap();
    for (idx, pane) in layout.pane_order().iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write!(out, "{}", pane.raw()).unwrap();
    }
    out.push_str(" z=");
    for (idx, pane) in layout.z_order().iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write!(out, "{}", pane.raw()).unwrap();
    }
    out.push('\n');
    for state in layout.pane_states() {
        let flags = direct_pane_flags(state, zoomed);
        writeln!(
            out,
            "pane {} {},{} {}x{} unzoomed={}x{} active={} flags=0x{:x} z={}",
            state.pane.raw(),
            state.rect.x,
            state.rect.y,
            state.rect.width,
            state.rect.height,
            state.unzoomed_width,
            state.unzoomed_height,
            u32::from(state.active),
            flags,
            state.z_index,
        )
        .unwrap();
    }
    writeln!(out, "v1 {}", layout.dump_v1()).unwrap();
    writeln!(out, "vis_v1 {}", layout.dump_visible_v1()).unwrap();
    writeln!(out, "v2 {}", layout.dump_v2(0).unwrap()).unwrap();
    writeln!(out, "vis_v2 {}", layout.dump_visible_v2(0).unwrap()).unwrap();
}

fn sentinel_pane() -> MuxLayoutPane {
    MuxLayoutPane {
        id: 77,
        x: 77,
        y: 77,
        width: 77,
        height: 77,
        active: 77,
        flags: 77,
        z_index: 77,
        unzoomed_width: 77,
        unzoomed_height: 77,
    }
}

fn sentinel_pane_state() -> MuxLayoutPaneState {
    MuxLayoutPaneState {
        id: 77,
        x: 77,
        y: 77,
        width: 77,
        height: 77,
        active: 77,
        flags: 77,
        z_index: 77,
        unzoomed_width: 77,
        unzoomed_height: 77,
    }
}

fn default_floating_options() -> MuxLayoutFloatingOptions {
    MuxLayoutFloatingOptions {
        width: MuxLayoutSize {
            kind: MUX_LAYOUT_SIZE_DEFAULT,
            value: 0,
        },
        height: MuxLayoutSize {
            kind: MUX_LAYOUT_SIZE_DEFAULT,
            value: 0,
        },
        x: MuxLayoutPosition {
            kind: MUX_LAYOUT_POSITION_DEFAULT,
            value: 0,
        },
        y: MuxLayoutPosition {
            kind: MUX_LAYOUT_POSITION_DEFAULT,
            value: 0,
        },
        border: MUX_LAYOUT_BORDER_BORDERED,
        modal: MUX_LAYOUT_MODAL_REGULAR,
        over_zoom: MUX_LAYOUT_OVER_ZOOM_HIDE,
        focus: MUX_LAYOUT_FOCUS_ATTACH,
        zoom: MUX_LAYOUT_ZOOM_UNZOOM,
    }
}

fn default_float_options() -> MuxLayoutFloatOptions {
    MuxLayoutFloatOptions {
        width: MuxLayoutSize {
            kind: MUX_LAYOUT_SIZE_DEFAULT,
            value: 0,
        },
        height: MuxLayoutSize {
            kind: MUX_LAYOUT_SIZE_DEFAULT,
            value: 0,
        },
        x: MuxLayoutPosition {
            kind: MUX_LAYOUT_POSITION_DEFAULT,
            value: 0,
        },
        y: MuxLayoutPosition {
            kind: MUX_LAYOUT_POSITION_DEFAULT,
            value: 0,
        },
        border: MUX_LAYOUT_BORDER_BORDERED,
        focus: MUX_LAYOUT_FOCUS_ATTACH,
    }
}

fn default_split_with_options() -> MuxLayoutSplitWithOptions {
    MuxLayoutSplitWithOptions {
        axis: MUX_LAYOUT_AXIS_TOP_BOTTOM,
        side: MUX_LAYOUT_SIDE_AFTER,
        scope: MUX_LAYOUT_SPLIT_TARGET,
        focus: MUX_LAYOUT_FOCUS_ATTACH,
        zoom: MUX_LAYOUT_ZOOM_UNZOOM,
        border: MUX_LAYOUT_BORDER_BORDERED,
        size: MuxLayoutSize {
            kind: MUX_LAYOUT_SIZE_DEFAULT,
            value: 0,
        },
    }
}

fn decode_fix_records(buf: &[u8], count: u32) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut cursor = 0_usize;
    for _ in 0..count {
        let len_bytes: [u8; 4] = buf[cursor..cursor + 4].try_into().unwrap();
        let rec_len = u32::from_le_bytes(len_bytes) as usize;
        cursor += 4;
        out.push(buf[cursor..cursor + rec_len].to_vec());
        cursor += rec_len;
    }
    assert_eq!(cursor, buf.len());
    out
}

unsafe fn read_last_error(layout: *const MuxLayout) -> Vec<u8> {
    let mut buf = [0_u8; 256];
    let mut len = 0_usize;
    // SAFETY: caller provides a live layout handle; `buf` and `len` are local and disjoint.
    unsafe {
        assert_eq!(
            mux_layout_last_error(layout, buf.as_mut_ptr(), buf.len(), &raw mut len),
            MUX_OK
        );
    }
    buf[..len].to_vec()
}

#[derive(Debug, PartialEq, Eq)]
struct LayoutSnapshot {
    width: u32,
    height: u32,
    pane_count: u32,
    order: Vec<u32>,
    panes: Vec<MuxLayoutPane>,
    v1: Vec<u8>,
    v2: Vec<u8>,
}

unsafe fn snapshot_layout(layout: *const MuxLayout) -> LayoutSnapshot {
    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut pane_count = 0_u32;
    let mut order_buf = [0_u32; 16];
    let mut order_len = 0_usize;
    let mut panes_buf = [sentinel_pane(); 16];
    let mut panes_len = 0_usize;
    let mut v1_buf = [0_u8; 4096];
    let mut v1_len = 0_usize;
    let mut v2_buf = [0_u8; 4096];
    let mut v2_len = 0_usize;
    // SAFETY: caller provides a live layout handle; all output buffers are local, aligned, and
    // disjoint from each other and `layout`.
    unsafe {
        assert_eq!(
            mux_layout_window_size(layout, &raw mut width, &raw mut height),
            MUX_OK
        );
        assert_eq!(mux_layout_pane_count(layout, &raw mut pane_count), MUX_OK);
        assert_eq!(
            mux_layout_pane_order(
                layout,
                order_buf.as_mut_ptr(),
                order_buf.len(),
                &raw mut order_len
            ),
            MUX_OK
        );
        assert_eq!(
            mux_layout_panes(
                layout,
                panes_buf.as_mut_ptr(),
                panes_buf.len(),
                &raw mut panes_len
            ),
            MUX_OK
        );
        assert_eq!(
            mux_layout_dump_v1(layout, v1_buf.as_mut_ptr(), v1_buf.len(), &raw mut v1_len),
            MUX_OK
        );
        assert_eq!(
            mux_layout_dump_v2(
                layout,
                0,
                v2_buf.as_mut_ptr(),
                v2_buf.len(),
                &raw mut v2_len
            ),
            MUX_OK
        );
    }
    LayoutSnapshot {
        width,
        height,
        pane_count,
        order: order_buf[..order_len].to_vec(),
        panes: panes_buf[..panes_len].to_vec(),
        v1: v1_buf[..v1_len].to_vec(),
        v2: v2_buf[..v2_len].to_vec(),
    }
}

#[test]
fn direct_layout_scenario_matches_expected_output() {
    let mut layout = Layout::try_new(PaneKey::new(0), 80, 24).unwrap();
    let mut output = String::new();

    format_layout_step(&layout, "create", &mut output);

    let pane1 = layout
        .split_pane(
            PaneKey::new(0),
            SplitAxis::LeftRight,
            SplitSide::After,
            None,
            FocusPolicy::Attach,
        )
        .result
        .unwrap();
    assert_eq!(pane1, PaneKey::new(1));
    format_layout_step(&layout, "split-lr", &mut output);

    let pane2 = layout
        .split_pane(
            pane1,
            SplitAxis::TopBottom,
            SplitSide::After,
            Some(SizeSpec::Cells(10)),
            FocusPolicy::Attach,
        )
        .result
        .unwrap();
    assert_eq!(pane2, PaneKey::new(2));
    format_layout_step(&layout, "split-tb", &mut output);

    let pane3 = layout
        .split_full(
            SplitAxis::TopBottom,
            SplitSide::Before,
            Some(SizeSpec::Percent(25)),
            FocusPolicy::Detach,
        )
        .result
        .unwrap();
    assert_eq!(pane3, PaneKey::new(3));
    format_layout_step(&layout, "split-full", &mut output);

    assert_eq!(
        layout
            .resize_pane(PaneKey::new(0), SplitAxis::LeftRight, 6)
            .result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "resize-pane", &mut output);

    assert_eq!(
        layout
            .resize_pane_to(pane2, SplitAxis::TopBottom, SizeSpec::Cells(8))
            .result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "resize-pane-to", &mut output);

    assert_eq!(layout.resize_window(100, 30).result, Ok(Change::Applied));
    let saved_v1 = layout.dump_v1();
    format_layout_step(&layout, "resize-window", &mut output);

    assert_eq!(
        layout
            .swap_panes(PaneKey::new(0), pane2, FocusPolicy::Attach)
            .result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "swap", &mut output);

    assert_eq!(
        layout.rotate(RotateDirection::Down).result,
        Ok(Change::Applied)
    );
    let saved_v2 = layout.dump_v2(0).unwrap();
    format_layout_step(&layout, "rotate", &mut output);

    assert_eq!(layout.spread(pane1).result, Ok(Change::Applied));
    format_layout_step(&layout, "spread", &mut output);

    assert_eq!(
        layout.select_pane(PaneKey::new(0)).result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "select-pane", &mut output);

    layout.set_preset_options(PresetOptions {
        main_width: Some(SizeSpec::Cells(40)),
        main_height: Some(SizeSpec::Cells(24)),
        other_width: Some(SizeSpec::Cells(0)),
        other_height: Some(SizeSpec::Cells(0)),
        max_columns: 0,
    });
    assert_eq!(
        layout.select_preset(Preset::MainVertical).result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "preset-main-v", &mut output);

    assert_eq!(
        layout.select_next_preset().result,
        Ok(Preset::MainVerticalMirrored)
    );
    format_layout_step(&layout, "next-preset", &mut output);

    assert_eq!(
        layout.select_previous_preset().result,
        Ok(Preset::MainVertical)
    );
    format_layout_step(&layout, "prev-preset", &mut output);

    assert_eq!(
        layout.select_layout(saved_v1.as_bytes()).result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "select-v1", &mut output);

    assert_eq!(
        layout.select_layout(saved_v2.as_bytes()).result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "select-v2", &mut output);

    assert_eq!(layout.remove(pane2), Ok(()));
    format_layout_step(&layout, "remove", &mut output);

    let pane4 = layout
        .add_floating_pane(
            pane3,
            FloatingPaneSpec {
                width: Some(SizeSpec::Cells(30)),
                height: Some(SizeSpec::Cells(10)),
                x: Some(PositionSpec::Cells(10)),
                y: Some(PositionSpec::Cells(4)),
                border: FloatingBorder::Bordered,
                modal: ModalPolicy::Regular,
                over_zoom: OverZoomPolicy::HiddenWhenZoomed,
                focus: FocusPolicy::Attach,
                zoom: ZoomPolicy::Unzoom,
            },
        )
        .result
        .unwrap();
    assert_eq!(pane4, PaneKey::new(4));
    format_layout_step(&layout, "add-floating", &mut output);

    assert_eq!(
        layout
            .move_floating_pane(
                pane4,
                FloatingMoveSpec {
                    x: Some(PositionSpec::Cells(-4)),
                    y: Some(PositionSpec::Cells(-2)),
                    dx: 0,
                    dy: 0,
                },
            )
            .result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "move-floating", &mut output);

    assert_eq!(
        layout
            .resize_floating_pane(pane4, SplitAxis::LeftRight, 4, ResizeAnchor::Start)
            .result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "resize-floating", &mut output);

    assert_eq!(
        layout
            .float_pane(
                pane1,
                FloatPaneSpec {
                    width: Some(SizeSpec::Cells(24)),
                    height: Some(SizeSpec::Cells(8)),
                    x: Some(PositionSpec::Cells(40)),
                    y: Some(PositionSpec::Cells(6)),
                    border: FloatingBorder::Bordered,
                    focus: FocusPolicy::Attach,
                },
            )
            .result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "float-pane", &mut output);

    assert_eq!(
        layout
            .reorder_floating_pane(pane4, ZOrderMove::Front)
            .result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "raise-floating", &mut output);

    assert_eq!(
        layout.retile_pane(pane1, FocusPolicy::Attach).result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "retile-pane", &mut output);

    assert_eq!(layout.zoom(pane3).result, Ok(Change::Applied));
    format_layout_step(&layout, "zoom", &mut output);

    assert_eq!(layout.unzoom().result, Ok(Change::Applied));
    format_layout_step(&layout, "unzoom", &mut output);

    assert_eq!(layout.toggle_zoom(pane3).result, Ok(Change::Applied));
    format_layout_step(&layout, "toggle-zoom", &mut output);

    let pane5 = layout
        .split_with(
            pane3,
            SplitOptions {
                axis: SplitAxis::TopBottom,
                side: SplitSide::After,
                scope: SplitScope::Target,
                size: None,
                focus: FocusPolicy::Attach,
                zoom: ZoomPolicy::Preserve,
                border: FloatingBorder::Bordered,
            },
        )
        .result
        .unwrap();
    assert_eq!(pane5, PaneKey::new(5));
    let saved_floating_v2 = layout.dump_v2(0).unwrap();
    format_layout_step(&layout, "split-zoomed", &mut output);

    assert_eq!(layout.unzoom().result, Ok(Change::Applied));
    format_layout_step(&layout, "unzoom-split", &mut output);

    assert_eq!(
        layout
            .place_floating_pane(pane4, FloatingPlacement::Center)
            .result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "place-floating", &mut output);

    assert_eq!(
        layout.select_layout(saved_floating_v2.as_bytes()).result,
        Ok(Change::Applied)
    );
    format_layout_step(&layout, "select-floating-v2", &mut output);

    assert_eq!(output, include_str!("layout.expected"));
}

#[test]
fn rejects_nulls_misaligned_overlaps_bad_enums_and_misaligned_free() {
    let mut layout: *mut MuxLayout = ptr::null_mut();

    // SAFETY: tests explicit null, misaligned, and overlapping pointers against FFI validation.
    unsafe {
        assert_eq!(
            mux_layout_create(80, 24, 0, ptr::null_mut()),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(mux_layout_create(80, 24, 0, &raw mut layout), MUX_OK);
        assert!(!layout.is_null());

        let saved_handle = layout;
        assert_eq!(
            mux_layout_create(0, 24, 0, &raw mut layout),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(layout, saved_handle);
        assert_eq!(
            mux_layout_create(10_001, 24, 0, &raw mut layout),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(layout, saved_handle);

        let mut storage = [0_u64; 16];
        let raw_bytes = storage.as_mut_ptr().cast::<u8>();
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "deliberately testing an unaligned FFI pointer"
        )]
        let unaligned_handle = raw_bytes.add(1).cast::<MuxLayout>();
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "deliberately testing an unaligned FFI pointer"
        )]
        let unaligned_u32 = raw_bytes.add(1).cast::<u32>();
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "deliberately testing an unaligned FFI pointer"
        )]
        let unaligned_pane = raw_bytes.add(1).cast::<MuxLayoutPane>();
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "deliberately testing an unaligned FFI pointer"
        )]
        let unaligned_state = raw_bytes.add(1).cast::<MuxLayoutPaneState>();
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "deliberately testing an unaligned FFI pointer"
        )]
        let unaligned_out = raw_bytes.add(1).cast::<*mut MuxLayout>();
        assert_eq!(
            mux_layout_create(80, 24, 0, unaligned_out),
            MUX_BAD_ARGUMENT
        );

        mux_layout_free(ptr::null_mut());
        mux_layout_free(unaligned_handle);
        assert_eq!(
            mux_layout_select_layout(layout, ptr::null(), 0),
            MUX_LAYOUT_INVALID
        );

        let mut width = 55_u32;
        let mut height = 66_u32;
        assert_eq!(
            mux_layout_window_size(ptr::null(), &raw mut width, &raw mut height),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_window_size(unaligned_handle, &raw mut width, &raw mut height),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_window_size(layout, &raw mut width, &raw mut width),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_window_size(layout, layout.cast::<u32>(), &raw mut height),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_window_size(layout, unaligned_u32, &raw mut height),
            MUX_BAD_ARGUMENT
        );
        assert_eq!((width, height), (55, 66));

        let mut needed = 88_usize;
        assert_eq!(
            mux_layout_panes(layout, unaligned_pane, 0, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_pane_states(layout, unaligned_state, 0, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_z_order(layout, unaligned_u32, 0, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(needed, 88);

        let shared_pane = storage.as_mut_ptr().cast::<MuxLayoutPane>();
        let shared_state = storage.as_mut_ptr().cast::<MuxLayoutPaneState>();
        let shared_len = storage.as_mut_ptr().cast::<usize>();
        assert_eq!(
            mux_layout_panes(layout, shared_pane, 1, shared_len),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_pane_states(layout, shared_state, 1, shared_len),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_z_order(layout, storage.as_mut_ptr().cast::<u32>(), 1, shared_len),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_dump_v1(layout, layout.cast::<u8>(), 1, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_dump_visible_v1(layout, layout.cast::<u8>(), 1, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_dump_visible_v2(layout, 0, layout.cast::<u8>(), 1, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(needed, 88);

        let mut fix_count = 44_u32;
        assert_eq!(
            mux_layout_last_fixes(
                layout,
                &raw mut fix_count,
                (&raw mut fix_count).cast::<u8>(),
                4,
                &raw mut needed
            ),
            MUX_BAD_ARGUMENT
        );
        assert_eq!((fix_count, needed), (44, 88));

        let shared_opts = storage.as_ptr().cast::<MuxLayoutSplitOptions>();
        let shared_out = storage.as_mut_ptr().cast::<u32>();
        assert_eq!(
            mux_layout_split(layout, 0, shared_opts, shared_out),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_split_with(
                layout,
                0,
                storage.as_ptr().cast::<MuxLayoutSplitWithOptions>(),
                shared_out
            ),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_add_floating_pane(
                layout,
                0,
                storage.as_ptr().cast::<MuxLayoutFloatingOptions>(),
                shared_out
            ),
            MUX_BAD_ARGUMENT
        );

        let mut out_pane = 99_u32;
        let bad_default_size = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_LEFT_RIGHT,
            side: MUX_LAYOUT_SIDE_AFTER,
            focus: MUX_LAYOUT_FOCUS_ATTACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_DEFAULT,
                value: 3,
            },
        };
        assert_eq!(
            mux_layout_split(layout, 0, &raw const bad_default_size, &raw mut out_pane),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(out_pane, 99);

        let bad_pos_default = MuxLayoutFloatingOptions {
            x: MuxLayoutPosition {
                kind: MUX_LAYOUT_POSITION_DEFAULT,
                value: 1,
            },
            ..default_floating_options()
        };
        assert_eq!(
            mux_layout_add_floating_pane(layout, 0, &raw const bad_pos_default, &raw mut out_pane),
            MUX_BAD_ARGUMENT
        );
        let bad_pos_neg_pct = MuxLayoutFloatingOptions {
            y: MuxLayoutPosition {
                kind: MUX_LAYOUT_POSITION_PERCENT,
                value: -1,
            },
            ..default_floating_options()
        };
        assert_eq!(
            mux_layout_add_floating_pane(layout, 0, &raw const bad_pos_neg_pct, &raw mut out_pane),
            MUX_BAD_ARGUMENT
        );
        let bad_pos_kind = MuxLayoutFloatingMove {
            x: MuxLayoutPosition { kind: 9, value: 0 },
            y: MuxLayoutPosition {
                kind: MUX_LAYOUT_POSITION_DEFAULT,
                value: 0,
            },
            dx: 0,
            dy: 0,
        };
        assert_eq!(
            mux_layout_move_floating_pane(layout, 0, &raw const bad_pos_kind),
            MUX_BAD_ARGUMENT
        );
        let bad_float_border = MuxLayoutFloatOptions {
            border: 0,
            ..default_float_options()
        };
        assert_eq!(
            mux_layout_float_pane(layout, 0, &raw const bad_float_border),
            MUX_BAD_ARGUMENT
        );
        let bad_split_with = MuxLayoutSplitWithOptions {
            scope: 0,
            ..default_split_with_options()
        };
        assert_eq!(
            mux_layout_split_with(layout, 0, &raw const bad_split_with, &raw mut out_pane),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(out_pane, 99);

        let default_size = MuxLayoutSize {
            kind: MUX_LAYOUT_SIZE_DEFAULT,
            value: 0,
        };
        assert_eq!(
            mux_layout_resize_pane_to(
                layout,
                0,
                MUX_LAYOUT_AXIS_LEFT_RIGHT,
                &raw const default_size
            ),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_resize_floating_pane_to(
                layout,
                0,
                MUX_LAYOUT_AXIS_LEFT_RIGHT,
                &raw const default_size
            ),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(mux_layout_resize_pane(layout, 0, 99, 1), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_swap_panes(layout, 0, 0, 0), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_rotate(layout, 0), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_select_preset(layout, 0), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_select_preset(layout, 8), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_zoom(ptr::null_mut(), 0), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_unzoom(ptr::null_mut()), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_toggle_zoom(ptr::null_mut(), 0), MUX_BAD_ARGUMENT);
        assert_eq!(
            mux_layout_is_zoomed(layout, layout.cast::<u32>()),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_zoomed_pane(layout, ptr::null_mut()),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_modal_pane(layout, unaligned_u32),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_select_pane_with_zoom(layout, 0, 0),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_swap_panes_with_zoom(layout, 0, 0, MUX_LAYOUT_FOCUS_ATTACH, 0),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_rotate_with_zoom(layout, MUX_LAYOUT_ROTATE_UP, 9),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_place_floating_pane(layout, 0, 0),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_place_floating_pane(layout, 0, 14),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_resize_floating_pane(layout, 0, MUX_LAYOUT_AXIS_LEFT_RIGHT, 1, 0),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_reorder_floating_pane(layout, 0, 0),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_reorder_floating_pane(layout, 0, 7),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_set_floating_z_index(ptr::null_mut(), 0, 0),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(mux_layout_retile_pane(layout, 0, 0), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_set_pane_border(layout, 0, 0), MUX_BAD_ARGUMENT);
        assert_eq!(
            mux_layout_find_pane_state(layout, 0, unaligned_state),
            MUX_BAD_ARGUMENT
        );

        let wrapping_in = ptr::without_provenance::<u8>(usize::MAX - 1);
        assert_eq!(
            mux_layout_select_layout(layout, wrapping_in, 4),
            MUX_BAD_ARGUMENT
        );
        let wrapping_out = ptr::without_provenance_mut::<u8>(usize::MAX - 1);
        assert_eq!(
            mux_layout_dump_v1(layout, wrapping_out, 4, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_dump_visible_v1(layout, wrapping_out, 4, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(needed, 88);
        let wrapping_u32 = ptr::without_provenance_mut::<u32>(usize::MAX - (align_of::<u32>() - 1));
        assert_eq!(
            mux_layout_pane_count(layout, wrapping_u32),
            MUX_BAD_ARGUMENT
        );
        let wrapping_pane = ptr::without_provenance_mut::<MuxLayoutPane>(
            usize::MAX - (align_of::<MuxLayoutPane>() - 1),
        );
        assert_eq!(
            mux_layout_panes(layout, wrapping_pane, 1, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        let wrapping_state = ptr::without_provenance_mut::<MuxLayoutPaneState>(
            usize::MAX - (align_of::<MuxLayoutPaneState>() - 1),
        );
        assert_eq!(
            mux_layout_pane_states(layout, wrapping_state, 1, &raw mut needed),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(needed, 88);
        let wrapping_handle =
            ptr::without_provenance::<MuxLayout>(usize::MAX - (align_of::<MuxLayout>() - 1));
        assert_eq!(
            mux_layout_window_size(wrapping_handle, &raw mut width, &raw mut height),
            MUX_BAD_ARGUMENT
        );
        assert_eq!((width, height), (55, 66));

        mux_layout_free(layout);
    }
}

#[test]
fn out_parameters_follow_success_absent_and_too_small_rules() {
    let mut layout: *mut MuxLayout = ptr::null_mut();

    // SAFETY: valid pointers testing out-parameter write rules across all outcomes.
    unsafe {
        assert_eq!(mux_layout_create(80, 24, 0, &raw mut layout), MUX_OK);

        let mut needed = 555_usize;
        assert_eq!(
            mux_layout_last_error(layout, ptr::null_mut(), 0, &raw mut needed),
            MUX_ABSENT
        );
        assert_eq!(needed, 555);

        let mut preset = 55_u32;
        assert_eq!(mux_layout_last_preset(layout, &raw mut preset), MUX_ABSENT);
        assert_eq!(preset, 55);
        assert_eq!(mux_layout_repeat_last_preset(layout), MUX_ABSENT);

        let mut zoomed = 99_u32;
        assert_eq!(mux_layout_is_zoomed(layout, &raw mut zoomed), MUX_OK);
        assert_eq!(zoomed, 0);
        let mut zoomed_id = 55_u32;
        assert_eq!(
            mux_layout_zoomed_pane(layout, &raw mut zoomed_id),
            MUX_ABSENT
        );
        assert_eq!(zoomed_id, 55);
        let mut modal_id = 66_u32;
        assert_eq!(mux_layout_modal_pane(layout, &raw mut modal_id), MUX_ABSENT);
        assert_eq!(modal_id, 66);

        assert_eq!(mux_layout_resize_window(layout, 0, 24), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_select_pane(layout, 999), MUX_ABSENT);
        assert_eq!(mux_layout_spread(layout, 0), MUX_ABSENT);
        assert_eq!(
            mux_layout_select_next_preset(layout, ptr::null_mut()),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_select_previous_preset(layout, ptr::null_mut()),
            MUX_BAD_ARGUMENT
        );

        let mut pane = sentinel_pane();
        assert_eq!(mux_layout_find_pane(layout, 999, &raw mut pane), MUX_ABSENT);
        assert_eq!(pane, sentinel_pane());

        let mut state = sentinel_pane_state();
        assert_eq!(
            mux_layout_find_pane_state(layout, 999, &raw mut state),
            MUX_ABSENT
        );
        assert_eq!(state, sentinel_pane_state());

        assert_eq!(mux_layout_remove(layout, 0), MUX_LAYOUT_LAST_PANE);
        assert_eq!(mux_layout_remove(layout, 999), MUX_LAYOUT_NOT_FOUND);

        let mut err_buf = [b'z'; 64];
        assert_eq!(
            mux_layout_last_error(layout, err_buf.as_mut_ptr(), 4, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, b"pane not found".len());
        assert_eq!(&err_buf[..4], b"zzzz");

        assert_eq!(
            mux_layout_panes(layout, ptr::null_mut(), 0, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 1);

        assert_eq!(
            mux_layout_pane_states(layout, ptr::null_mut(), 0, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 1);

        assert_eq!(
            mux_layout_z_order(layout, ptr::null_mut(), 0, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 1);

        assert_eq!(read_last_error(layout), b"pane not found");

        assert_eq!(
            mux_layout_pane_order(layout, ptr::null_mut(), 0, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 1);

        let mut two_pane: *mut MuxLayout = ptr::null_mut();
        assert_eq!(mux_layout_create(80, 24, 0, &raw mut two_pane), MUX_OK);
        let split_opts = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_LEFT_RIGHT,
            side: MUX_LAYOUT_SIDE_AFTER,
            focus: MUX_LAYOUT_FOCUS_ATTACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_DEFAULT,
                value: 0,
            },
        };
        let mut second_pane = 0_u32;
        assert_eq!(
            mux_layout_split(two_pane, 0, &raw const split_opts, &raw mut second_pane),
            MUX_OK
        );
        let mut panes_buf = [sentinel_pane(); 2];
        assert_eq!(
            mux_layout_panes(two_pane, panes_buf.as_mut_ptr(), 1, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 2);
        assert_eq!(panes_buf, [sentinel_pane(); 2]);

        let mut states_buf = [sentinel_pane_state(); 2];
        assert_eq!(
            mux_layout_pane_states(two_pane, states_buf.as_mut_ptr(), 1, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 2);
        assert_eq!(states_buf, [sentinel_pane_state(); 2]);

        let mut order_buf = [77_u32; 2];
        assert_eq!(
            mux_layout_pane_order(two_pane, order_buf.as_mut_ptr(), 1, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 2);
        assert_eq!(order_buf, [77_u32; 2]);

        assert_eq!(
            mux_layout_z_order(two_pane, order_buf.as_mut_ptr(), 1, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, 2);
        assert_eq!(order_buf, [77_u32; 2]);
        mux_layout_free(two_pane);

        let mut v1_buf = [b'q'; 4];
        assert_eq!(
            mux_layout_dump_v1(layout, v1_buf.as_mut_ptr(), v1_buf.len(), &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, b"b25d,80x24,0,0,0".len());
        assert_eq!(&v1_buf, b"qqqq");

        assert_eq!(
            mux_layout_dump_visible_v1(layout, v1_buf.as_mut_ptr(), v1_buf.len(), &raw mut needed),
            MUX_TOO_SMALL
        );
        assert_eq!(needed, b"b25d,80x24,0,0,0".len());
        assert_eq!(&v1_buf, b"qqqq");

        assert_eq!(
            mux_layout_dump_v2(layout, 0, ptr::null_mut(), 0, &raw mut needed),
            MUX_TOO_SMALL
        );
        assert!(needed > 40);

        let mut vis_v2_needed = 0_usize;
        assert_eq!(
            mux_layout_dump_visible_v2(layout, 0, ptr::null_mut(), 0, &raw mut vis_v2_needed),
            MUX_TOO_SMALL
        );
        assert_eq!(vis_v2_needed, needed);

        let mut count = 0_u32;
        assert_eq!(mux_layout_pane_count(layout, &raw mut count), MUX_OK);
        assert_eq!(count, 1);
        assert_eq!(
            mux_layout_panes(
                layout,
                panes_buf.as_mut_ptr(),
                panes_buf.len(),
                &raw mut needed
            ),
            MUX_OK
        );
        assert_eq!(needed, 1);
        assert_eq!(
            panes_buf[0],
            MuxLayoutPane {
                id: 0,
                x: 0,
                y: 0,
                width: 80,
                height: 24,
                active: 1,
                flags: MUX_LAYOUT_PANE_VISIBLE,
                z_index: 1,
                unzoomed_width: 80,
                unzoomed_height: 24,
            }
        );

        assert_eq!(
            mux_layout_pane_states(
                layout,
                states_buf.as_mut_ptr(),
                states_buf.len(),
                &raw mut needed
            ),
            MUX_OK
        );
        assert_eq!(needed, 1);
        assert_eq!(
            states_buf[0],
            MuxLayoutPaneState {
                id: 0,
                x: 0,
                y: 0,
                width: 80,
                height: 24,
                active: 1,
                flags: MUX_LAYOUT_PANE_VISIBLE,
                z_index: 1,
                unzoomed_width: 80,
                unzoomed_height: 24,
            }
        );

        assert_eq!(
            mux_layout_pane_order(
                layout,
                order_buf.as_mut_ptr(),
                order_buf.len(),
                &raw mut needed
            ),
            MUX_OK
        );
        assert_eq!(needed, 1);
        assert_eq!(order_buf[0], 0);

        assert_eq!(
            mux_layout_z_order(
                layout,
                order_buf.as_mut_ptr(),
                order_buf.len(),
                &raw mut needed
            ),
            MUX_OK
        );
        assert_eq!(needed, 1);
        assert_eq!(order_buf[0], 0);

        mux_layout_free(layout);
    }
}

#[test]
fn enforces_named_limits_before_copying() {
    let mut layout: *mut MuxLayout = ptr::null_mut();

    // SAFETY: tests explicit boundary lengths against named limits.
    unsafe {
        assert_eq!(mux_layout_create(80, 24, u32::MAX, &raw mut layout), MUX_OK);

        assert_eq!(
            mux_layout_select_layout(layout, ptr::null(), LAYOUT_INPUT_BYTES_MAX + 1),
            MUX_TOO_LARGE
        );
        assert_eq!(
            mux_layout_select_layout(layout, ptr::null(), usize::MAX),
            MUX_TOO_LARGE
        );

        let mut needed = 123_usize;
        assert_eq!(
            mux_layout_dump_v1(
                layout,
                ptr::null_mut(),
                LAYOUT_OUTPUT_BYTES_MAX + 1,
                &raw mut needed
            ),
            MUX_TOO_LARGE
        );
        assert_eq!(
            mux_layout_dump_visible_v1(
                layout,
                ptr::null_mut(),
                LAYOUT_OUTPUT_BYTES_MAX + 1,
                &raw mut needed
            ),
            MUX_TOO_LARGE
        );
        assert_eq!(
            mux_layout_dump_visible_v2(
                layout,
                0,
                ptr::null_mut(),
                LAYOUT_OUTPUT_BYTES_MAX + 1,
                &raw mut needed
            ),
            MUX_TOO_LARGE
        );
        assert_eq!(needed, 123);
        assert_eq!(
            mux_layout_panes(layout, ptr::null_mut(), usize::MAX, &raw mut needed),
            MUX_TOO_LARGE
        );
        assert_eq!(
            mux_layout_pane_states(layout, ptr::null_mut(), usize::MAX, &raw mut needed),
            MUX_TOO_LARGE
        );
        assert_eq!(needed, 123);
        assert_eq!(
            mux_layout_pane_order(
                layout,
                ptr::null_mut(),
                LAYOUT_OUTPUT_BYTES_MAX,
                &raw mut needed
            ),
            MUX_TOO_LARGE
        );
        assert_eq!(
            mux_layout_z_order(
                layout,
                ptr::null_mut(),
                LAYOUT_OUTPUT_BYTES_MAX,
                &raw mut needed
            ),
            MUX_TOO_LARGE
        );
        assert_eq!(needed, 123);

        let too_wide = MuxLayoutSize {
            kind: MUX_LAYOUT_SIZE_CELLS,
            value: 10_001,
        };
        assert_eq!(
            mux_layout_resize_pane_to(
                layout,
                u32::MAX,
                MUX_LAYOUT_AXIS_LEFT_RIGHT,
                &raw const too_wide
            ),
            MUX_TOO_LARGE
        );
        assert_eq!(read_last_error(layout), b"width too large");

        let too_high = MuxLayoutSize {
            kind: MUX_LAYOUT_SIZE_PERCENT,
            value: 1_001,
        };
        assert_eq!(
            mux_layout_resize_pane_to(
                layout,
                u32::MAX,
                MUX_LAYOUT_AXIS_TOP_BOTTOM,
                &raw const too_high
            ),
            MUX_TOO_LARGE
        );
        assert_eq!(read_last_error(layout), b"height too large");

        let split_opts = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_LEFT_RIGHT,
            side: MUX_LAYOUT_SIDE_AFTER,
            focus: MUX_LAYOUT_FOCUS_ATTACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_DEFAULT,
                value: 0,
            },
        };
        let mut out_pane = 777_u32;
        assert_eq!(
            mux_layout_split(layout, u32::MAX, &raw const split_opts, &raw mut out_pane),
            MUX_TOO_LARGE
        );
        assert_eq!(out_pane, 777);

        let mut capped: *mut MuxLayout = ptr::null_mut();
        assert_eq!(mux_layout_create(80, 24, 0, &raw mut capped), MUX_OK);
        let small_float = MuxLayoutFloatingOptions {
            width: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 10,
            },
            height: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 5,
            },
            focus: MUX_LAYOUT_FOCUS_DETACH,
            ..default_floating_options()
        };
        for expected in 1..=WINDOW_FLOATING_PANES_MAX {
            let mut created = 0_u32;
            assert_eq!(
                mux_layout_add_floating_pane(capped, 0, &raw const small_float, &raw mut created),
                MUX_OK
            );
            assert_eq!(created, expected);
        }
        let mut extra = 888_u32;
        assert_eq!(
            mux_layout_add_floating_pane(capped, 0, &raw const small_float, &raw mut extra),
            MUX_TOO_LARGE
        );
        assert_eq!(extra, 888);
        assert_eq!(read_last_error(capped), b"floating pane limit exceeded");
        mux_layout_free(capped);

        mux_layout_free(layout);
    }
}

#[test]
fn preserves_non_utf8_tmux_errors_records_fixes_and_covers_presets() {
    let mut layout: *mut MuxLayout = ptr::null_mut();

    // SAFETY: valid pointers exercising raw error bytes, quirk fixes, and preset operations.
    unsafe {
        assert_eq!(mux_layout_create(80, 24, 0, &raw mut layout), MUX_OK);

        let bad_json =
            b"{\"V\":2,\"L\":{\"t\":\"\xff\",\"w\":80,\"h\":24,\"x\":0,\"y\":0,\"i\":0}}";
        assert_eq!(
            mux_layout_select_layout(layout, bad_json.as_ptr(), bad_json.len()),
            MUX_LAYOUT_INVALID
        );
        assert_eq!(read_last_error(layout), b"unknown cell type \"\xff\"");

        let floating_json =
            b"{\"V\":2,\"L\":{\"t\":\"p\",\"w\":40,\"h\":12,\"x\":5,\"y\":3,\"i\":0,\"z\":1}}";
        assert_eq!(
            mux_layout_select_layout(layout, floating_json.as_ptr(), floating_json.len()),
            MUX_OK
        );
        let mut floated_pane = sentinel_pane();
        assert_eq!(
            mux_layout_find_pane(layout, 0, &raw mut floated_pane),
            MUX_OK
        );
        assert_eq!(
            floated_pane,
            MuxLayoutPane {
                id: 0,
                x: 5,
                y: 3,
                width: 40,
                height: 12,
                active: 1,
                flags: MUX_LAYOUT_PANE_FLOATING | MUX_LAYOUT_PANE_VISIBLE,
                z_index: 0,
                unzoomed_width: 40,
                unzoomed_height: 12,
            }
        );
        assert_eq!(
            mux_layout_retile_pane(layout, 0, MUX_LAYOUT_FOCUS_ATTACH),
            MUX_OK
        );

        let mut opts = MuxLayoutPresetOptions {
            main_width: MuxLayoutSize { kind: 0, value: 0 },
            main_height: MuxLayoutSize { kind: 0, value: 0 },
            other_width: MuxLayoutSize { kind: 0, value: 0 },
            other_height: MuxLayoutSize { kind: 0, value: 0 },
            max_columns: 99,
        };
        assert_eq!(
            mux_layout_read_preset_options(layout, &raw mut opts),
            MUX_OK
        );
        assert_eq!(
            opts,
            MuxLayoutPresetOptions {
                main_width: MuxLayoutSize {
                    kind: MUX_LAYOUT_SIZE_CELLS,
                    value: 80,
                },
                main_height: MuxLayoutSize {
                    kind: MUX_LAYOUT_SIZE_CELLS,
                    value: 24,
                },
                other_width: MuxLayoutSize {
                    kind: MUX_LAYOUT_SIZE_CELLS,
                    value: 0,
                },
                other_height: MuxLayoutSize {
                    kind: MUX_LAYOUT_SIZE_CELLS,
                    value: 0,
                },
                max_columns: 0,
            }
        );

        let split_opts = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_LEFT_RIGHT,
            side: MUX_LAYOUT_SIDE_AFTER,
            focus: MUX_LAYOUT_FOCUS_ATTACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_DEFAULT,
                value: 0,
            },
        };
        let mut pane1 = 0_u32;
        assert_eq!(
            mux_layout_split(layout, 0, &raw const split_opts, &raw mut pane1),
            MUX_OK
        );
        assert_eq!(pane1, 1);

        let zero_main_opts = MuxLayoutPresetOptions {
            main_height: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 0,
            },
            ..opts
        };
        assert_eq!(
            mux_layout_set_preset_options(layout, &raw const zero_main_opts),
            MUX_OK
        );
        assert_eq!(
            mux_layout_select_preset(layout, MUX_LAYOUT_PRESET_MAIN_HORIZONTAL),
            MUX_OK
        );

        let mut w = 0_u32;
        let mut h = 0_u32;
        assert_eq!(
            mux_layout_window_size(layout, &raw mut w, &raw mut h),
            MUX_OK
        );
        assert_eq!((w, h), (80, 24));

        let mut fix_count = 77_u32;
        let mut fix_len = 0_usize;
        assert_eq!(
            mux_layout_last_fixes(
                layout,
                &raw mut fix_count,
                ptr::null_mut(),
                0,
                &raw mut fix_len
            ),
            MUX_TOO_SMALL
        );
        assert_eq!(fix_count, 77);
        assert_eq!(fix_len, 4 + b"layout.main-pane-height-zero".len());

        let mut fix_buf = [0_u8; 128];
        assert_eq!(
            mux_layout_last_fixes(
                layout,
                &raw mut fix_count,
                fix_buf.as_mut_ptr(),
                fix_buf.len(),
                &raw mut fix_len
            ),
            MUX_OK
        );
        assert_eq!(fix_count, 1);
        assert_eq!(
            decode_fix_records(&fix_buf[..fix_len], fix_count),
            vec![b"layout.main-pane-height-zero".to_vec()]
        );

        assert_eq!(mux_layout_zoom(layout, 0), MUX_OK);
        assert_eq!(
            mux_layout_select_layout(layout, bad_json.as_ptr(), bad_json.len()),
            MUX_LAYOUT_INVALID
        );
        let mut zoomed = 0_u32;
        assert_eq!(mux_layout_is_zoomed(layout, &raw mut zoomed), MUX_OK);
        assert_eq!(zoomed, 1);
        assert_eq!(
            mux_layout_last_fixes(
                layout,
                &raw mut fix_count,
                fix_buf.as_mut_ptr(),
                fix_buf.len(),
                &raw mut fix_len
            ),
            MUX_OK
        );
        assert_eq!(fix_count, 1);
        assert_eq!(
            decode_fix_records(&fix_buf[..fix_len], fix_count),
            vec![b"layout.json-unzooms-on-error".to_vec()]
        );
        assert_eq!(mux_layout_unzoom(layout), MUX_OK);

        assert_eq!(mux_layout_rotate(layout, MUX_LAYOUT_ROTATE_UP), MUX_OK);
        assert_eq!(
            mux_layout_last_fixes(
                layout,
                &raw mut fix_count,
                ptr::null_mut(),
                0,
                &raw mut fix_len
            ),
            MUX_OK
        );
        assert_eq!((fix_count, fix_len), (0, 0));

        assert_eq!(
            mux_layout_select_preset(layout, MUX_LAYOUT_PRESET_MAIN_VERTICAL),
            MUX_OK
        );
        let mut last_preset = 0_u32;
        assert_eq!(mux_layout_last_preset(layout, &raw mut last_preset), MUX_OK);
        assert_eq!(last_preset, MUX_LAYOUT_PRESET_MAIN_VERTICAL);
        assert_eq!(mux_layout_repeat_last_preset(layout), MUX_OK);
        assert_eq!(
            mux_layout_select_preset(layout, MUX_LAYOUT_PRESET_TILED),
            MUX_OK
        );
        let mut cycled = 0_u32;
        assert_eq!(
            mux_layout_select_next_preset(layout, &raw mut cycled),
            MUX_OK
        );
        assert_eq!(cycled, 1);
        assert_eq!(
            mux_layout_select_previous_preset(layout, &raw mut cycled),
            MUX_OK
        );
        assert_eq!(cycled, MUX_LAYOUT_PRESET_TILED);

        let mut narrow: *mut MuxLayout = ptr::null_mut();
        assert_eq!(mux_layout_create(20, 5, 0, &raw mut narrow), MUX_OK);
        let split_tb_one = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_TOP_BOTTOM,
            side: MUX_LAYOUT_SIDE_AFTER,
            focus: MUX_LAYOUT_FOCUS_DETACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 1,
            },
        };
        let split_lr_detach = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_LEFT_RIGHT,
            side: MUX_LAYOUT_SIDE_AFTER,
            focus: MUX_LAYOUT_FOCUS_DETACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_DEFAULT,
                value: 0,
            },
        };
        let split_tb_before = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_TOP_BOTTOM,
            side: MUX_LAYOUT_SIDE_BEFORE,
            focus: MUX_LAYOUT_FOCUS_DETACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_DEFAULT,
                value: 0,
            },
        };
        let mut p1 = 0_u32;
        let mut p2 = 0_u32;
        let mut p3 = 0_u32;
        assert_eq!(
            mux_layout_split_full(narrow, &raw const split_tb_one, &raw mut p1),
            MUX_OK
        );
        assert_eq!(
            mux_layout_split(narrow, 0, &raw const split_lr_detach, &raw mut p2),
            MUX_OK
        );
        assert_eq!(
            mux_layout_split(narrow, 0, &raw const split_tb_before, &raw mut p3),
            MUX_OK
        );
        let before_failed_split = snapshot_layout(narrow);
        let mut p4 = 99_u32;
        assert_eq!(
            mux_layout_split_full(narrow, &raw const split_lr_detach, &raw mut p4),
            MUX_LAYOUT_NO_SPACE
        );
        assert_eq!(p4, 99);
        assert_eq!(snapshot_layout(narrow), before_failed_split);
        assert_eq!(
            mux_layout_last_fixes(
                narrow,
                &raw mut fix_count,
                fix_buf.as_mut_ptr(),
                fix_buf.len(),
                &raw mut fix_len
            ),
            MUX_OK
        );
        assert_eq!(fix_count, 1);
        assert_eq!(
            decode_fix_records(&fix_buf[..fix_len], fix_count),
            vec![b"layout.full-split-zero-rows".to_vec()]
        );

        assert_eq!(
            mux_layout_split(narrow, 0, &raw const split_lr_detach, &raw mut p4),
            MUX_OK
        );
        assert_eq!(p4, 4);

        mux_layout_free(narrow);
        mux_layout_free(layout);
    }
}

#[test]
fn refused_calls_preserve_last_error_and_fixes() {
    let mut layout: *mut MuxLayout = ptr::null_mut();

    // SAFETY: valid handle and aligned local buffers testing pre-borrow refusal semantics.
    unsafe {
        assert_eq!(mux_layout_create(80, 24, 0, &raw mut layout), MUX_OK);
        let split_opts = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_LEFT_RIGHT,
            side: MUX_LAYOUT_SIDE_AFTER,
            focus: MUX_LAYOUT_FOCUS_ATTACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_DEFAULT,
                value: 0,
            },
        };
        let mut pane1 = 0_u32;
        assert_eq!(
            mux_layout_split(layout, 0, &raw const split_opts, &raw mut pane1),
            MUX_OK
        );

        assert_eq!(mux_layout_remove(layout, 999), MUX_LAYOUT_NOT_FOUND);
        let zero_main_opts = MuxLayoutPresetOptions {
            main_width: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 80,
            },
            main_height: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 0,
            },
            other_width: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 0,
            },
            other_height: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 0,
            },
            max_columns: 0,
        };
        assert_eq!(
            mux_layout_set_preset_options(layout, &raw const zero_main_opts),
            MUX_OK
        );
        assert_eq!(
            mux_layout_select_preset(layout, MUX_LAYOUT_PRESET_MAIN_HORIZONTAL),
            MUX_OK
        );

        let mut storage = [0_u64; 16];
        let shared_opts = storage.as_ptr().cast::<MuxLayoutSplitOptions>();
        let shared_out = storage.as_mut_ptr().cast::<u32>();
        assert_eq!(
            mux_layout_split(layout, 0, shared_opts, shared_out),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_split(layout, 0, &raw const split_opts, layout.cast::<u32>()),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_select_layout(layout, ptr::null(), LAYOUT_INPUT_BYTES_MAX + 1),
            MUX_TOO_LARGE
        );
        assert_eq!(
            mux_layout_select_layout(layout, ptr::without_provenance::<u8>(usize::MAX - 1), 4),
            MUX_BAD_ARGUMENT
        );
        let bad_axis_opts = MuxLayoutSplitOptions {
            axis: 99,
            ..split_opts
        };
        let mut out_pane = 55_u32;
        assert_eq!(
            mux_layout_split(layout, 0, &raw const bad_axis_opts, &raw mut out_pane),
            MUX_BAD_ARGUMENT
        );
        let bad_split_with = MuxLayoutSplitWithOptions {
            zoom: 99,
            ..default_split_with_options()
        };
        assert_eq!(
            mux_layout_split_with(layout, 0, &raw const bad_split_with, &raw mut out_pane),
            MUX_BAD_ARGUMENT
        );
        let bad_floating_opts = MuxLayoutFloatingOptions {
            modal: 99,
            ..default_floating_options()
        };
        assert_eq!(
            mux_layout_add_floating_pane(
                layout,
                0,
                &raw const bad_floating_opts,
                &raw mut out_pane
            ),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(out_pane, 55);
        assert_eq!(mux_layout_resize_window(layout, 0, 24), MUX_BAD_ARGUMENT);
        assert_eq!(
            mux_layout_select_pane_with_zoom(layout, 0, 99),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_swap_panes_with_zoom(layout, 0, 1, MUX_LAYOUT_FOCUS_ATTACH, 99),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_rotate_with_zoom(layout, MUX_LAYOUT_ROTATE_UP, 99),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_move_floating_pane(layout, 0, ptr::null()),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_place_floating_pane(layout, 0, 99),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_resize_floating_pane(layout, 0, MUX_LAYOUT_AXIS_LEFT_RIGHT, 1, 99),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_resize_floating_pane_to(layout, 0, MUX_LAYOUT_AXIS_LEFT_RIGHT, ptr::null()),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_reorder_floating_pane(layout, 0, 99),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(
            mux_layout_float_pane(layout, 0, ptr::null()),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(mux_layout_retile_pane(layout, 0, 99), MUX_BAD_ARGUMENT);
        assert_eq!(mux_layout_set_pane_border(layout, 0, 99), MUX_BAD_ARGUMENT);

        let mut w = 11_u32;
        assert_eq!(
            mux_layout_window_size(layout, &raw mut w, &raw mut w),
            MUX_BAD_ARGUMENT
        );
        assert_eq!(w, 11);
        let mut needed = 22_usize;
        assert_eq!(
            mux_layout_dump_v1(
                layout,
                ptr::null_mut(),
                LAYOUT_OUTPUT_BYTES_MAX + 1,
                &raw mut needed
            ),
            MUX_TOO_LARGE
        );
        assert_eq!(
            mux_layout_pane_states(layout, ptr::null_mut(), usize::MAX, &raw mut needed),
            MUX_TOO_LARGE
        );
        assert_eq!(
            mux_layout_z_order(
                layout,
                ptr::null_mut(),
                LAYOUT_OUTPUT_BYTES_MAX,
                &raw mut needed
            ),
            MUX_TOO_LARGE
        );
        assert_eq!(needed, 22);

        assert_eq!(read_last_error(layout), b"pane not found");

        let mut fix_count = 0_u32;
        let mut fix_buf = [0_u8; 128];
        let mut fix_len = 0_usize;
        assert_eq!(
            mux_layout_last_fixes(
                layout,
                &raw mut fix_count,
                fix_buf.as_mut_ptr(),
                fix_buf.len(),
                &raw mut fix_len
            ),
            MUX_OK
        );
        assert_eq!(fix_count, 1);
        assert_eq!(
            decode_fix_records(&fix_buf[..fix_len], fix_count),
            vec![b"layout.main-pane-height-zero".to_vec()]
        );

        mux_layout_free(layout);
    }
}

#[test]
fn covers_zoom_floating_modal_negative_positions_and_error_codes() {
    let mut layout: *mut MuxLayout = ptr::null_mut();

    // SAFETY: valid pointers exercising zoom, floating, modal, negative coords, and error codes.
    unsafe {
        assert_eq!(mux_layout_create(80, 24, 0, &raw mut layout), MUX_OK);

        assert_eq!(mux_layout_zoom(layout, 0), MUX_LAYOUT_SINGLE_PANE);
        assert_eq!(read_last_error(layout), b"cannot zoom a single pane");
        assert_eq!(mux_layout_toggle_zoom(layout, 0), MUX_ABSENT);
        assert_eq!(mux_layout_unzoom(layout), MUX_LAYOUT_NOT_ZOOMED);
        assert_eq!(read_last_error(layout), b"window is not zoomed");

        let move_noop = MuxLayoutFloatingMove {
            x: MuxLayoutPosition {
                kind: MUX_LAYOUT_POSITION_DEFAULT,
                value: 0,
            },
            y: MuxLayoutPosition {
                kind: MUX_LAYOUT_POSITION_DEFAULT,
                value: 0,
            },
            dx: 1,
            dy: 0,
        };
        let resize_cells = MuxLayoutSize {
            kind: MUX_LAYOUT_SIZE_CELLS,
            value: 20,
        };
        assert_eq!(
            mux_layout_move_floating_pane(layout, 0, &raw const move_noop),
            MUX_LAYOUT_NOT_FLOATING
        );
        assert_eq!(read_last_error(layout), b"pane is not floating");
        assert_eq!(
            mux_layout_place_floating_pane(layout, 0, MUX_LAYOUT_PLACEMENT_CENTER),
            MUX_LAYOUT_NOT_FLOATING
        );
        assert_eq!(
            mux_layout_resize_floating_pane(
                layout,
                0,
                MUX_LAYOUT_AXIS_LEFT_RIGHT,
                2,
                MUX_LAYOUT_RESIZE_END
            ),
            MUX_LAYOUT_NOT_FLOATING
        );
        assert_eq!(
            mux_layout_resize_floating_pane_to(
                layout,
                0,
                MUX_LAYOUT_AXIS_LEFT_RIGHT,
                &raw const resize_cells
            ),
            MUX_LAYOUT_NOT_FLOATING
        );
        assert_eq!(
            mux_layout_reorder_floating_pane(layout, 0, MUX_LAYOUT_Z_FRONT),
            MUX_LAYOUT_NOT_FLOATING
        );
        assert_eq!(
            mux_layout_set_floating_z_index(layout, 0, 0),
            MUX_LAYOUT_NOT_FLOATING
        );
        assert_eq!(
            mux_layout_retile_pane(layout, 0, MUX_LAYOUT_FOCUS_ATTACH),
            MUX_LAYOUT_NOT_FLOATING
        );

        let split_opts = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_LEFT_RIGHT,
            side: MUX_LAYOUT_SIDE_AFTER,
            focus: MUX_LAYOUT_FOCUS_DETACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_DEFAULT,
                value: 0,
            },
        };
        let mut pane1 = 0_u32;
        assert_eq!(
            mux_layout_split(layout, 0, &raw const split_opts, &raw mut pane1),
            MUX_OK
        );
        assert_eq!(pane1, 1);

        let bad_pos_opts = MuxLayoutFloatingOptions {
            width: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 10,
            },
            height: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 6,
            },
            x: MuxLayoutPosition {
                kind: MUX_LAYOUT_POSITION_CELLS,
                value: -500,
            },
            ..default_floating_options()
        };
        let mut unused_id = 99_u32;
        assert_eq!(
            mux_layout_add_floating_pane(layout, 0, &raw const bad_pos_opts, &raw mut unused_id),
            MUX_LAYOUT_INVALID_POSITION
        );
        assert_eq!(unused_id, 99);
        assert_eq!(read_last_error(layout), b"invalid position");

        let over_zoom_neg = MuxLayoutFloatingOptions {
            width: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 12,
            },
            height: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 6,
            },
            x: MuxLayoutPosition {
                kind: MUX_LAYOUT_POSITION_CELLS,
                value: -4,
            },
            y: MuxLayoutPosition {
                kind: MUX_LAYOUT_POSITION_CELLS,
                value: -2,
            },
            over_zoom: MUX_LAYOUT_OVER_ZOOM_FLOAT,
            focus: MUX_LAYOUT_FOCUS_DETACH,
            ..default_floating_options()
        };
        let mut pane2 = 0_u32;
        assert_eq!(
            mux_layout_add_floating_pane(layout, 0, &raw const over_zoom_neg, &raw mut pane2),
            MUX_OK
        );
        assert_eq!(pane2, 2);

        let mut float_again = default_float_options();
        assert_eq!(
            mux_layout_float_pane(layout, pane2, &raw const float_again),
            MUX_LAYOUT_ALREADY_FLOATING
        );
        assert_eq!(read_last_error(layout), b"pane is already floating");

        let mut unsigned_pane = sentinel_pane();
        assert_eq!(
            mux_layout_find_pane(layout, pane2, &raw mut unsigned_pane),
            MUX_LAYOUT_INVALID_POSITION
        );
        assert_eq!(unsigned_pane, sentinel_pane());
        assert_eq!(
            mux_layout_find_pane(layout, 0, &raw mut unsigned_pane),
            MUX_OK
        );
        assert_eq!(unsigned_pane.id, 0);

        let mut panes_buf = [sentinel_pane(); 4];
        let mut panes_len = 77_usize;
        assert_eq!(
            mux_layout_panes(
                layout,
                panes_buf.as_mut_ptr(),
                panes_buf.len(),
                &raw mut panes_len
            ),
            MUX_LAYOUT_INVALID_POSITION
        );
        assert_eq!(panes_len, 77);
        assert_eq!(panes_buf, [sentinel_pane(); 4]);

        let mut signed_pane = sentinel_pane_state();
        assert_eq!(
            mux_layout_find_pane_state(layout, pane2, &raw mut signed_pane),
            MUX_OK
        );
        assert_eq!(
            signed_pane,
            MuxLayoutPaneState {
                id: pane2,
                x: -3,
                y: -1,
                width: 10,
                height: 4,
                active: 0,
                flags: MUX_LAYOUT_PANE_FLOATING | MUX_LAYOUT_PANE_VISIBLE,
                z_index: 0,
                unzoomed_width: 10,
                unzoomed_height: 4,
            }
        );

        assert_eq!(
            mux_layout_resize_floating_pane(
                layout,
                pane2,
                MUX_LAYOUT_AXIS_LEFT_RIGHT,
                4,
                MUX_LAYOUT_RESIZE_START
            ),
            MUX_OK
        );
        assert_eq!(
            mux_layout_find_pane_state(layout, pane2, &raw mut signed_pane),
            MUX_OK
        );
        assert_eq!((signed_pane.x, signed_pane.width), (-7, 14));

        assert_eq!(
            mux_layout_set_pane_border(layout, pane2, MUX_LAYOUT_BORDER_NONE),
            MUX_OK
        );
        assert_eq!(
            mux_layout_resize_floating_pane_to(
                layout,
                pane2,
                MUX_LAYOUT_AXIS_LEFT_RIGHT,
                &raw const resize_cells
            ),
            MUX_OK
        );
        assert_eq!(
            mux_layout_find_pane_state(layout, pane2, &raw mut signed_pane),
            MUX_OK
        );
        assert_eq!(signed_pane.width, 20);
        assert_eq!(
            mux_layout_place_floating_pane(layout, pane2, MUX_LAYOUT_PLACEMENT_TOP_LEFT),
            MUX_OK
        );
        assert_eq!(
            mux_layout_find_pane_state(layout, pane2, &raw mut signed_pane),
            MUX_OK
        );
        assert_eq!((signed_pane.x, signed_pane.y), (0, 0));

        assert_eq!(mux_layout_zoom(layout, 0), MUX_OK);
        assert_eq!(mux_layout_zoom(layout, 1), MUX_LAYOUT_ZOOMED);
        assert_eq!(read_last_error(layout), b"window is zoomed");
        assert_eq!(
            mux_layout_float_pane(layout, 1, &raw const float_again),
            MUX_LAYOUT_ZOOMED
        );

        let mut zoomed_id = 0_u32;
        assert_eq!(mux_layout_zoomed_pane(layout, &raw mut zoomed_id), MUX_OK);
        assert_eq!(zoomed_id, 0);
        assert_eq!(
            mux_layout_find_pane_state(layout, pane2, &raw mut signed_pane),
            MUX_OK
        );
        assert_eq!(
            signed_pane.flags,
            MUX_LAYOUT_PANE_FLOATING | MUX_LAYOUT_PANE_VISIBLE
        );

        assert_eq!(
            mux_layout_select_pane_with_zoom(layout, pane1, MUX_LAYOUT_ZOOM_PRESERVE),
            MUX_OK
        );
        assert_eq!(mux_layout_zoomed_pane(layout, &raw mut zoomed_id), MUX_OK);
        assert_eq!(zoomed_id, pane1);

        assert_eq!(
            mux_layout_swap_panes_with_zoom(
                layout,
                pane1,
                0,
                MUX_LAYOUT_FOCUS_ATTACH,
                MUX_LAYOUT_ZOOM_PRESERVE
            ),
            MUX_OK
        );
        assert_eq!(mux_layout_zoomed_pane(layout, &raw mut zoomed_id), MUX_OK);
        assert_eq!(zoomed_id, 0);

        assert_eq!(
            mux_layout_rotate_with_zoom(layout, MUX_LAYOUT_ROTATE_DOWN, MUX_LAYOUT_ZOOM_PRESERVE),
            MUX_OK
        );
        let mut is_zoomed = 0_u32;
        assert_eq!(mux_layout_is_zoomed(layout, &raw mut is_zoomed), MUX_OK);
        assert_eq!(is_zoomed, 1);
        assert_eq!(mux_layout_unzoom(layout), MUX_OK);

        let modal_opts = MuxLayoutFloatingOptions {
            width: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 20,
            },
            height: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_CELLS,
                value: 8,
            },
            modal: MUX_LAYOUT_MODAL_MODAL,
            ..default_floating_options()
        };
        let mut pane3 = 0_u32;
        assert_eq!(
            mux_layout_add_floating_pane(layout, 0, &raw const modal_opts, &raw mut pane3),
            MUX_OK
        );
        assert_eq!(pane3, 3);
        let mut modal_id = 0_u32;
        assert_eq!(mux_layout_modal_pane(layout, &raw mut modal_id), MUX_OK);
        assert_eq!(modal_id, pane3);
        assert_eq!(
            mux_layout_find_pane_state(layout, pane3, &raw mut signed_pane),
            MUX_OK
        );
        assert_eq!(
            signed_pane.flags,
            MUX_LAYOUT_PANE_FLOATING | MUX_LAYOUT_PANE_MODAL | MUX_LAYOUT_PANE_VISIBLE
        );
        assert_eq!(
            mux_layout_add_floating_pane(layout, 0, &raw const modal_opts, &raw mut unused_id),
            MUX_LAYOUT_MODAL_EXISTS
        );
        assert_eq!(read_last_error(layout), b"window already has a modal pane");

        float_again.border = MUX_LAYOUT_BORDER_BORDERED;
        assert_eq!(
            mux_layout_float_pane(layout, pane3, &raw const float_again),
            MUX_LAYOUT_PANE_IS_MODAL
        );
        assert_eq!(read_last_error(layout), b"pane is modal");
        assert_eq!(
            mux_layout_retile_pane(layout, pane3, MUX_LAYOUT_FOCUS_ATTACH),
            MUX_LAYOUT_PANE_IS_MODAL
        );
        assert_eq!(
            mux_layout_swap_panes(layout, pane3, 0, MUX_LAYOUT_FOCUS_ATTACH),
            MUX_LAYOUT_PANE_IS_MODAL
        );
        assert_eq!(
            mux_layout_swap_panes_with_zoom(
                layout,
                pane3,
                0,
                MUX_LAYOUT_FOCUS_ATTACH,
                MUX_LAYOUT_ZOOM_UNZOOM
            ),
            MUX_LAYOUT_PANE_IS_MODAL
        );

        assert_eq!(
            mux_layout_reorder_floating_pane(layout, pane3, MUX_LAYOUT_Z_BACK),
            MUX_OK
        );
        assert_eq!(
            mux_layout_reorder_floating_pane(layout, pane3, MUX_LAYOUT_Z_FORWARD),
            MUX_OK
        );
        assert_eq!(
            mux_layout_reorder_floating_pane(layout, pane3, MUX_LAYOUT_Z_BACKWARD),
            MUX_OK
        );
        assert_eq!(mux_layout_set_floating_z_index(layout, pane3, 0), MUX_OK);
        assert_eq!(
            mux_layout_find_pane_state(layout, pane3, &raw mut signed_pane),
            MUX_OK
        );
        assert_eq!(signed_pane.z_index, 0);

        mux_layout_free(layout);
    }
}

#[test]
fn synchronized_cross_thread_handoff() {
    let mut layout: *mut MuxLayout = ptr::null_mut();
    // SAFETY: `layout` is local, aligned, and exclusively writable for `mux_layout_create`.
    unsafe {
        assert_eq!(mux_layout_create(80, 24, 0, &raw mut layout), MUX_OK);
    }
    let raw = layout.expose_provenance();
    let worker = thread::spawn(move || {
        let handle = ptr::with_exposed_provenance_mut::<MuxLayout>(raw);
        let split_opts = MuxLayoutSplitOptions {
            axis: MUX_LAYOUT_AXIS_LEFT_RIGHT,
            side: MUX_LAYOUT_SIDE_AFTER,
            focus: MUX_LAYOUT_FOCUS_ATTACH,
            size: MuxLayoutSize {
                kind: MUX_LAYOUT_SIZE_DEFAULT,
                value: 0,
            },
        };
        let mut pane1 = 0_u32;
        // SAFETY: `thread::spawn` synchronizes creation before these calls, and no other thread
        // touches `handle` until `join` completes.
        unsafe {
            assert_eq!(
                mux_layout_split(handle, 0, &raw const split_opts, &raw mut pane1),
                MUX_OK
            );
            assert_eq!(pane1, 1);
            assert_eq!(mux_layout_zoom(handle, pane1), MUX_OK);
            assert_eq!(mux_layout_remove(handle, 999), MUX_LAYOUT_NOT_FOUND);
            assert_eq!(read_last_error(handle), b"pane not found");
        }
        raw
    });
    let returned = worker.join().unwrap();
    let handle = ptr::with_exposed_provenance_mut::<MuxLayout>(returned);
    let mut count = 0_u32;
    let mut zoomed_id = 0_u32;
    // SAFETY: `JoinHandle::join` synchronizes all worker calls before these reads and free.
    unsafe {
        assert_eq!(mux_layout_pane_count(handle, &raw mut count), MUX_OK);
        assert_eq!(count, 2);
        assert_eq!(mux_layout_zoomed_pane(handle, &raw mut zoomed_id), MUX_OK);
        assert_eq!(zoomed_id, 1);
        assert_eq!(read_last_error(handle), b"pane not found");
        mux_layout_free(handle);
    }
}
