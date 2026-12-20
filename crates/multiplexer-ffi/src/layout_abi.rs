use std::mem::{MaybeUninit, offset_of};

use multiplexer_layout::{
    FloatPaneSpec, FloatingBorder, FloatingMoveSpec, FloatingPaneSpec, FloatingPlacement,
    FocusPolicy, JSON_DEPTH_MAX, LAYOUT_DEPTH_MAX, LAYOUT_INPUT_BYTES_MAX, LayoutError,
    ModalPolicy, OverZoomPolicy, PANE_SIZE_MIN, PaneKey, PaneState, PositionSpec, Preset,
    PresetOptions, QuirkFix, Rect, ResizeAnchor, RotateDirection, SizeSpec, SplitAxis,
    SplitOptions, SplitScope, SplitSide, WINDOW_FLOATING_PANES_MAX, WINDOW_PANES_MAX,
    WINDOW_SIZE_MAX, ZOrderMove, ZoomPolicy,
};

pub(crate) const LAYOUT_OUTPUT_BYTES_MAX: usize = 1_048_576;
pub(crate) const LAYOUT_FIXES_MAX: usize = 16;

const RECORD_HEADER_SIZE_BYTES: usize = 4;

pub(crate) const AXIS_LEFT_RIGHT: u32 = 1;
pub(crate) const AXIS_TOP_BOTTOM: u32 = 2;

pub(crate) const SIDE_AFTER: u32 = 1;
pub(crate) const SIDE_BEFORE: u32 = 2;

pub(crate) const FOCUS_ATTACH: u32 = 1;
pub(crate) const FOCUS_DETACH: u32 = 2;

pub(crate) const SIZE_DEFAULT: u32 = 0;
pub(crate) const SIZE_CELLS: u32 = 1;
pub(crate) const SIZE_PERCENT: u32 = 2;

pub(crate) const POSITION_DEFAULT: u32 = 0;
pub(crate) const POSITION_CELLS: u32 = 1;
pub(crate) const POSITION_PERCENT: u32 = 2;

pub(crate) const ROTATE_UP: u32 = 1;
pub(crate) const ROTATE_DOWN: u32 = 2;

pub(crate) const PRESET_EVEN_HORIZONTAL: u32 = 1;
pub(crate) const PRESET_EVEN_VERTICAL: u32 = 2;
pub(crate) const PRESET_MAIN_HORIZONTAL: u32 = 3;
pub(crate) const PRESET_MAIN_HORIZONTAL_MIRRORED: u32 = 4;
pub(crate) const PRESET_MAIN_VERTICAL: u32 = 5;
pub(crate) const PRESET_MAIN_VERTICAL_MIRRORED: u32 = 6;
pub(crate) const PRESET_TILED: u32 = 7;

pub(crate) const ZOOM_UNZOOM: u32 = 1;
pub(crate) const ZOOM_PRESERVE: u32 = 2;

pub(crate) const SPLIT_TARGET: u32 = 1;
pub(crate) const SPLIT_FULL: u32 = 2;

pub(crate) const BORDER_BORDERED: u32 = 1;
pub(crate) const BORDER_NONE: u32 = 2;

pub(crate) const MODAL_REGULAR: u32 = 1;
pub(crate) const MODAL_MODAL: u32 = 2;

pub(crate) const OVER_ZOOM_HIDE: u32 = 1;
pub(crate) const OVER_ZOOM_FLOAT: u32 = 2;

pub(crate) const RESIZE_END: u32 = 1;
pub(crate) const RESIZE_START: u32 = 2;

pub(crate) const Z_FRONT: u32 = 1;
pub(crate) const Z_BACK: u32 = 2;
pub(crate) const Z_FORWARD: u32 = 3;
pub(crate) const Z_BACKWARD: u32 = 4;
pub(crate) const Z_FORWARD_LOOP: u32 = 5;
pub(crate) const Z_BACKWARD_LOOP: u32 = 6;

pub(crate) const PLACEMENT_TOP_LEFT: u32 = 1;
pub(crate) const PLACEMENT_TOP_CENTER: u32 = 2;
pub(crate) const PLACEMENT_TOP_RIGHT: u32 = 3;
pub(crate) const PLACEMENT_CENTER_LEFT: u32 = 4;
pub(crate) const PLACEMENT_CENTER: u32 = 5;
pub(crate) const PLACEMENT_CENTER_RIGHT: u32 = 6;
pub(crate) const PLACEMENT_BOTTOM_LEFT: u32 = 7;
pub(crate) const PLACEMENT_BOTTOM_CENTER: u32 = 8;
pub(crate) const PLACEMENT_BOTTOM_RIGHT: u32 = 9;
pub(crate) const PLACEMENT_TOP_LEFT_CENTER: u32 = 10;
pub(crate) const PLACEMENT_TOP_RIGHT_CENTER: u32 = 11;
pub(crate) const PLACEMENT_BOTTOM_LEFT_CENTER: u32 = 12;
pub(crate) const PLACEMENT_BOTTOM_RIGHT_CENTER: u32 = 13;

pub(crate) const PANE_FLAG_FLOATING: u32 = 1 << 0;
pub(crate) const PANE_FLAG_MODAL: u32 = 1 << 1;
pub(crate) const PANE_FLAG_ZOOMED: u32 = 1 << 2;
pub(crate) const PANE_FLAG_VISIBLE: u32 = 1 << 3;

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());
const _: () = assert!(PANE_SIZE_MIN == 1);
const _: () = assert!(WINDOW_SIZE_MAX == 10_000);
const _: () = assert!(LAYOUT_DEPTH_MAX == 256);
const _: () = assert!(WINDOW_PANES_MAX == 1_024);
const _: () = assert!(WINDOW_FLOATING_PANES_MAX == 256);
const _: () = assert!(JSON_DEPTH_MAX == 200);
const _: () = assert!(LAYOUT_INPUT_BYTES_MAX == 524_288);
const _: () = assert!(LAYOUT_OUTPUT_BYTES_MAX == 1_048_576);
const _: () = assert!(LAYOUT_OUTPUT_BYTES_MAX >= LAYOUT_INPUT_BYTES_MAX + 64);
const _: () = assert!(LAYOUT_FIXES_MAX == 16);
const _: () =
    assert!((WINDOW_PANES_MAX as usize) * size_of::<MuxLayoutPane>() <= LAYOUT_OUTPUT_BYTES_MAX);
const _: () = assert!(
    (WINDOW_PANES_MAX as usize) * size_of::<MuxLayoutPaneState>() <= LAYOUT_OUTPUT_BYTES_MAX
);
const _: () = assert!((WINDOW_PANES_MAX as usize) * size_of::<u32>() <= LAYOUT_OUTPUT_BYTES_MAX);

trait SameType<Other> {}
impl<T> SameType<T> for T {}

const fn assert_field_type<T, F, Expected>(_accessor: fn(&T) -> &F)
where
    F: SameType<Expected>,
{
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayoutOutcome {
    Done,
    Absent,
}

impl LayoutOutcome {
    pub(crate) const fn status(self) -> i32 {
        match self {
            Self::Done => 0,
            Self::Absent => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayoutStatus {
    BadArgument,
    Panic,
    TooSmall,
    TooLarge,
    NotFound,
    NoSpace,
    LastPane,
    Invalid,
    Unsupported,
    NotFloating,
    AlreadyFloating,
    ModalExists,
    PaneIsModal,
    Zoomed,
    NotZoomed,
    SinglePane,
    InvalidPosition,
}

impl LayoutStatus {
    pub(crate) const fn status(self) -> i32 {
        match self {
            Self::BadArgument => -1,
            Self::Panic => -2,
            Self::TooSmall => -4,
            Self::TooLarge => -5,
            Self::NotFound => -100,
            Self::NoSpace => -101,
            Self::LastPane => -102,
            Self::Invalid => -103,
            Self::Unsupported => -104,
            Self::NotFloating => -105,
            Self::AlreadyFloating => -106,
            Self::ModalExists => -107,
            Self::PaneIsModal => -108,
            Self::Zoomed => -109,
            Self::NotZoomed => -110,
            Self::SinglePane => -111,
            Self::InvalidPosition => -112,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LayoutFailure {
    pub(crate) code: LayoutStatus,
    pub(crate) message: Vec<u8>,
}

impl LayoutFailure {
    pub(crate) fn argument(message: String) -> Self {
        Self {
            code: LayoutStatus::BadArgument,
            message: message.into_bytes(),
        }
    }

    pub(crate) fn null(name: &str) -> Self {
        Self::argument(format!("{name} is null"))
    }

    pub(crate) fn too_small(message: String) -> Self {
        Self {
            code: LayoutStatus::TooSmall,
            message: message.into_bytes(),
        }
    }

    pub(crate) fn too_large(message: String) -> Self {
        Self {
            code: LayoutStatus::TooLarge,
            message: message.into_bytes(),
        }
    }

    pub(crate) fn from_layout_error(error: LayoutError) -> Self {
        let code = match &error {
            LayoutError::InvalidSize
            | LayoutError::DuplicatePane
            | LayoutError::InvalidAdjustment
            | LayoutError::SamePane => LayoutStatus::BadArgument,
            LayoutError::PaneNotFound | LayoutError::NoLastPane => LayoutStatus::NotFound,
            LayoutError::NoSpace | LayoutError::PresetDoesNotFit => LayoutStatus::NoSpace,
            LayoutError::LastPane => LayoutStatus::LastPane,
            LayoutError::DepthLimit
            | LayoutError::PaneLimit
            | LayoutError::FloatingPaneLimit
            | LayoutError::PaneIdExhausted
            | LayoutError::WidthTooLarge
            | LayoutError::HeightTooLarge
            | LayoutError::InputTooLarge => LayoutStatus::TooLarge,
            LayoutError::InvalidLayout | LayoutError::InvalidLayoutMessage(_) => {
                LayoutStatus::Invalid
            }
            LayoutError::UnsupportedFloating => LayoutStatus::Unsupported,
            LayoutError::NotFloating => LayoutStatus::NotFloating,
            LayoutError::AlreadyFloating => LayoutStatus::AlreadyFloating,
            LayoutError::ModalPaneExists => LayoutStatus::ModalExists,
            LayoutError::PaneIsModal => LayoutStatus::PaneIsModal,
            LayoutError::WindowZoomed => LayoutStatus::Zoomed,
            LayoutError::WindowNotZoomed => LayoutStatus::NotZoomed,
            LayoutError::CannotZoomSinglePane => LayoutStatus::SinglePane,
            LayoutError::InvalidPosition => LayoutStatus::InvalidPosition,
        };
        let message = match error {
            LayoutError::InvalidLayoutMessage(bytes) => bytes,
            other => other.to_string().into_bytes(),
        };
        Self { code, message }
    }
}

/// Width or height specification in default, cell or percentage form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutSize {
    /// `MUX_LAYOUT_SIZE_*` kind (`0` default, `1` cells, `2` percent).
    pub kind: u32,
    /// Must be `0` when `kind` is default; cells or percentage otherwise.
    pub value: u32,
}

const _: () = {
    assert!(size_of::<MuxLayoutSize>() == 8);
    assert!(size_of::<MuxLayoutSize>() == size_of::<u32>() * 2);
    assert!(align_of::<MuxLayoutSize>() == 4);
    assert!(offset_of!(MuxLayoutSize, kind) == 0);
    assert!(offset_of!(MuxLayoutSize, value) == 4);
    assert_field_type::<MuxLayoutSize, _, u32>(|s| &s.kind);
    assert_field_type::<MuxLayoutSize, _, u32>(|s| &s.value);
};

/// Floating-pane origin specification in default, cell or percentage form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutPosition {
    /// `MUX_LAYOUT_POSITION_*` kind (`0` default, `1` cells, `2` percent).
    pub kind: u32,
    /// Must be `0` when default, signed cells when cells, or `>= 0` percent.
    pub value: i32,
}

const _: () = {
    assert!(size_of::<MuxLayoutPosition>() == 8);
    assert!(size_of::<MuxLayoutPosition>() == size_of::<u32>() + size_of::<i32>());
    assert!(align_of::<MuxLayoutPosition>() == 4);
    assert!(offset_of!(MuxLayoutPosition, kind) == 0);
    assert!(offset_of!(MuxLayoutPosition, value) == 4);
    assert_field_type::<MuxLayoutPosition, _, u32>(|s| &s.kind);
    assert_field_type::<MuxLayoutPosition, _, i32>(|s| &s.value);
};

/// Options for splitting a tiled pane with [`mux_layout_split`].
///
/// Populate `axis`, `side` and `focus` with `MUX_LAYOUT_AXIS_*`,
/// `MUX_LAYOUT_SIDE_*` and `MUX_LAYOUT_FOCUS_*` constants from
/// `multiplexer_layout.h`.
///
/// [`mux_layout_split`]: crate::mux_layout_split
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutSplitOptions {
    pub axis: u32,
    pub side: u32,
    pub focus: u32,
    pub size: MuxLayoutSize,
}

const _: () = {
    assert!(size_of::<MuxLayoutSplitOptions>() == 20);
    assert!(
        size_of::<MuxLayoutSplitOptions>() == size_of::<u32>() * 3 + size_of::<MuxLayoutSize>()
    );
    assert!(align_of::<MuxLayoutSplitOptions>() == 4);
    assert!(offset_of!(MuxLayoutSplitOptions, axis) == 0);
    assert!(offset_of!(MuxLayoutSplitOptions, side) == 4);
    assert!(offset_of!(MuxLayoutSplitOptions, focus) == 8);
    assert!(offset_of!(MuxLayoutSplitOptions, size) == 12);
    assert_field_type::<MuxLayoutSplitOptions, _, u32>(|s| &s.axis);
    assert_field_type::<MuxLayoutSplitOptions, _, u32>(|s| &s.side);
    assert_field_type::<MuxLayoutSplitOptions, _, u32>(|s| &s.focus);
    assert_field_type::<MuxLayoutSplitOptions, _, MuxLayoutSize>(|s| &s.size);
};

/// Full split options for [`mux_layout_split_with`], including scope, zoom and
/// border policy.
///
/// Populate `axis`, `side`, `scope`, `focus`, `zoom` and `border` with the
/// matching `MUX_LAYOUT_*` constants from `multiplexer_layout.h`.
///
/// [`mux_layout_split_with`]: crate::mux_layout_split_with
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutSplitWithOptions {
    pub axis: u32,
    pub side: u32,
    pub scope: u32,
    pub focus: u32,
    pub zoom: u32,
    pub border: u32,
    pub size: MuxLayoutSize,
}

const _: () = {
    assert!(size_of::<MuxLayoutSplitWithOptions>() == 32);
    assert!(
        size_of::<MuxLayoutSplitWithOptions>() == size_of::<u32>() * 6 + size_of::<MuxLayoutSize>()
    );
    assert!(align_of::<MuxLayoutSplitWithOptions>() == 4);
    assert!(offset_of!(MuxLayoutSplitWithOptions, axis) == 0);
    assert!(offset_of!(MuxLayoutSplitWithOptions, side) == 4);
    assert!(offset_of!(MuxLayoutSplitWithOptions, scope) == 8);
    assert!(offset_of!(MuxLayoutSplitWithOptions, focus) == 12);
    assert!(offset_of!(MuxLayoutSplitWithOptions, zoom) == 16);
    assert!(offset_of!(MuxLayoutSplitWithOptions, border) == 20);
    assert!(offset_of!(MuxLayoutSplitWithOptions, size) == 24);
    assert_field_type::<MuxLayoutSplitWithOptions, _, u32>(|s| &s.axis);
    assert_field_type::<MuxLayoutSplitWithOptions, _, u32>(|s| &s.side);
    assert_field_type::<MuxLayoutSplitWithOptions, _, u32>(|s| &s.scope);
    assert_field_type::<MuxLayoutSplitWithOptions, _, u32>(|s| &s.focus);
    assert_field_type::<MuxLayoutSplitWithOptions, _, u32>(|s| &s.zoom);
    assert_field_type::<MuxLayoutSplitWithOptions, _, u32>(|s| &s.border);
    assert_field_type::<MuxLayoutSplitWithOptions, _, MuxLayoutSize>(|s| &s.size);
};

/// Options for preset layouts in [`mux_layout_set_preset_options`] and
/// [`mux_layout_read_preset_options`].
///
/// [`mux_layout_set_preset_options`]: crate::mux_layout_set_preset_options
/// [`mux_layout_read_preset_options`]: crate::mux_layout_read_preset_options
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutPresetOptions {
    pub main_width: MuxLayoutSize,
    pub main_height: MuxLayoutSize,
    pub other_width: MuxLayoutSize,
    pub other_height: MuxLayoutSize,
    /// Maximum tiled columns (`0` means unlimited).
    pub max_columns: u32,
}

const _: () = {
    assert!(size_of::<MuxLayoutPresetOptions>() == 36);
    assert!(
        size_of::<MuxLayoutPresetOptions>() == size_of::<MuxLayoutSize>() * 4 + size_of::<u32>()
    );
    assert!(align_of::<MuxLayoutPresetOptions>() == 4);
    assert!(offset_of!(MuxLayoutPresetOptions, main_width) == 0);
    assert!(offset_of!(MuxLayoutPresetOptions, main_height) == 8);
    assert!(offset_of!(MuxLayoutPresetOptions, other_width) == 16);
    assert!(offset_of!(MuxLayoutPresetOptions, other_height) == 24);
    assert!(offset_of!(MuxLayoutPresetOptions, max_columns) == 32);
    assert_field_type::<MuxLayoutPresetOptions, _, MuxLayoutSize>(|s| &s.main_width);
    assert_field_type::<MuxLayoutPresetOptions, _, MuxLayoutSize>(|s| &s.main_height);
    assert_field_type::<MuxLayoutPresetOptions, _, MuxLayoutSize>(|s| &s.other_width);
    assert_field_type::<MuxLayoutPresetOptions, _, MuxLayoutSize>(|s| &s.other_height);
    assert_field_type::<MuxLayoutPresetOptions, _, u32>(|s| &s.max_columns);
};

/// Options for adding a floating pane with [`mux_layout_add_floating_pane`].
///
/// Populate `border`, `modal`, `over_zoom`, `focus` and `zoom` with the
/// matching `MUX_LAYOUT_*` constants from `multiplexer_layout.h`.
///
/// [`mux_layout_add_floating_pane`]: crate::mux_layout_add_floating_pane
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutFloatingOptions {
    pub width: MuxLayoutSize,
    pub height: MuxLayoutSize,
    pub x: MuxLayoutPosition,
    pub y: MuxLayoutPosition,
    pub border: u32,
    pub modal: u32,
    pub over_zoom: u32,
    pub focus: u32,
    pub zoom: u32,
}

const _: () = {
    assert!(size_of::<MuxLayoutFloatingOptions>() == 52);
    assert!(
        size_of::<MuxLayoutFloatingOptions>()
            == size_of::<MuxLayoutSize>() * 2
                + size_of::<MuxLayoutPosition>() * 2
                + size_of::<u32>() * 5
    );
    assert!(align_of::<MuxLayoutFloatingOptions>() == 4);
    assert!(offset_of!(MuxLayoutFloatingOptions, width) == 0);
    assert!(offset_of!(MuxLayoutFloatingOptions, height) == 8);
    assert!(offset_of!(MuxLayoutFloatingOptions, x) == 16);
    assert!(offset_of!(MuxLayoutFloatingOptions, y) == 24);
    assert!(offset_of!(MuxLayoutFloatingOptions, border) == 32);
    assert!(offset_of!(MuxLayoutFloatingOptions, modal) == 36);
    assert!(offset_of!(MuxLayoutFloatingOptions, over_zoom) == 40);
    assert!(offset_of!(MuxLayoutFloatingOptions, focus) == 44);
    assert!(offset_of!(MuxLayoutFloatingOptions, zoom) == 48);
    assert_field_type::<MuxLayoutFloatingOptions, _, MuxLayoutSize>(|s| &s.width);
    assert_field_type::<MuxLayoutFloatingOptions, _, MuxLayoutSize>(|s| &s.height);
    assert_field_type::<MuxLayoutFloatingOptions, _, MuxLayoutPosition>(|s| &s.x);
    assert_field_type::<MuxLayoutFloatingOptions, _, MuxLayoutPosition>(|s| &s.y);
    assert_field_type::<MuxLayoutFloatingOptions, _, u32>(|s| &s.border);
    assert_field_type::<MuxLayoutFloatingOptions, _, u32>(|s| &s.modal);
    assert_field_type::<MuxLayoutFloatingOptions, _, u32>(|s| &s.over_zoom);
    assert_field_type::<MuxLayoutFloatingOptions, _, u32>(|s| &s.focus);
    assert_field_type::<MuxLayoutFloatingOptions, _, u32>(|s| &s.zoom);
};

/// Position and relative offset for [`mux_layout_move_floating_pane`].
///
/// [`mux_layout_move_floating_pane`]: crate::mux_layout_move_floating_pane
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutFloatingMove {
    pub x: MuxLayoutPosition,
    pub y: MuxLayoutPosition,
    /// Horizontal cell delta applied after `x`.
    pub dx: i32,
    /// Vertical cell delta applied after `y`.
    pub dy: i32,
}

const _: () = {
    assert!(size_of::<MuxLayoutFloatingMove>() == 24);
    assert!(
        size_of::<MuxLayoutFloatingMove>()
            == size_of::<MuxLayoutPosition>() * 2 + size_of::<i32>() * 2
    );
    assert!(align_of::<MuxLayoutFloatingMove>() == 4);
    assert!(offset_of!(MuxLayoutFloatingMove, x) == 0);
    assert!(offset_of!(MuxLayoutFloatingMove, y) == 8);
    assert!(offset_of!(MuxLayoutFloatingMove, dx) == 16);
    assert!(offset_of!(MuxLayoutFloatingMove, dy) == 20);
    assert_field_type::<MuxLayoutFloatingMove, _, MuxLayoutPosition>(|s| &s.x);
    assert_field_type::<MuxLayoutFloatingMove, _, MuxLayoutPosition>(|s| &s.y);
    assert_field_type::<MuxLayoutFloatingMove, _, i32>(|s| &s.dx);
    assert_field_type::<MuxLayoutFloatingMove, _, i32>(|s| &s.dy);
};

/// Options for converting a tiled pane to floating with
/// [`mux_layout_float_pane`].
///
/// Populate `border` and `focus` with `MUX_LAYOUT_BORDER_*` and
/// `MUX_LAYOUT_FOCUS_*` constants from `multiplexer_layout.h`.
///
/// [`mux_layout_float_pane`]: crate::mux_layout_float_pane
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutFloatOptions {
    pub width: MuxLayoutSize,
    pub height: MuxLayoutSize,
    pub x: MuxLayoutPosition,
    pub y: MuxLayoutPosition,
    pub border: u32,
    pub focus: u32,
}

const _: () = {
    assert!(size_of::<MuxLayoutFloatOptions>() == 40);
    assert!(
        size_of::<MuxLayoutFloatOptions>()
            == size_of::<MuxLayoutSize>() * 2
                + size_of::<MuxLayoutPosition>() * 2
                + size_of::<u32>() * 2
    );
    assert!(align_of::<MuxLayoutFloatOptions>() == 4);
    assert!(offset_of!(MuxLayoutFloatOptions, width) == 0);
    assert!(offset_of!(MuxLayoutFloatOptions, height) == 8);
    assert!(offset_of!(MuxLayoutFloatOptions, x) == 16);
    assert!(offset_of!(MuxLayoutFloatOptions, y) == 24);
    assert!(offset_of!(MuxLayoutFloatOptions, border) == 32);
    assert!(offset_of!(MuxLayoutFloatOptions, focus) == 36);
    assert_field_type::<MuxLayoutFloatOptions, _, MuxLayoutSize>(|s| &s.width);
    assert_field_type::<MuxLayoutFloatOptions, _, MuxLayoutSize>(|s| &s.height);
    assert_field_type::<MuxLayoutFloatOptions, _, MuxLayoutPosition>(|s| &s.x);
    assert_field_type::<MuxLayoutFloatOptions, _, MuxLayoutPosition>(|s| &s.y);
    assert_field_type::<MuxLayoutFloatOptions, _, u32>(|s| &s.border);
    assert_field_type::<MuxLayoutFloatOptions, _, u32>(|s| &s.focus);
};

/// Unsigned pane rectangle and state in a [`MuxLayout`].
///
/// Coordinates and sizes are in cells with a 0-based origin. Queries returning
/// this struct fail with `MUX_LAYOUT_INVALID_POSITION` if any pane sits at a
/// negative floating coordinate; use [`mux_layout_find_pane_state`] or
/// [`mux_layout_pane_states`] for signed coordinates.
///
/// [`MuxLayout`]: crate::MuxLayout
/// [`mux_layout_find_pane_state`]: crate::mux_layout_find_pane_state
/// [`mux_layout_pane_states`]: crate::mux_layout_pane_states
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutPane {
    pub id: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// `1` if this is the active pane, `0` otherwise.
    pub active: u32,
    /// Bitmask of `MUX_LAYOUT_PANE_*` flags.
    pub flags: u32,
    /// Stacking rank (`0` is frontmost floating; tiled panes share the rank
    /// past visible floating panes).
    pub z_index: u32,
    pub unzoomed_width: u32,
    pub unzoomed_height: u32,
}

const _: () = {
    assert!(size_of::<MuxLayoutPane>() == 40);
    assert!(size_of::<MuxLayoutPane>() == size_of::<u32>() * 10);
    assert!(align_of::<MuxLayoutPane>() == 4);
    assert!(offset_of!(MuxLayoutPane, id) == 0);
    assert!(offset_of!(MuxLayoutPane, x) == 4);
    assert!(offset_of!(MuxLayoutPane, y) == 8);
    assert!(offset_of!(MuxLayoutPane, width) == 12);
    assert!(offset_of!(MuxLayoutPane, height) == 16);
    assert!(offset_of!(MuxLayoutPane, active) == 20);
    assert!(offset_of!(MuxLayoutPane, flags) == 24);
    assert!(offset_of!(MuxLayoutPane, z_index) == 28);
    assert!(offset_of!(MuxLayoutPane, unzoomed_width) == 32);
    assert!(offset_of!(MuxLayoutPane, unzoomed_height) == 36);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.id);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.x);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.y);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.width);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.height);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.active);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.flags);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.z_index);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.unzoomed_width);
    assert_field_type::<MuxLayoutPane, _, u32>(|s| &s.unzoomed_height);
};

/// Signed pane rectangle and state in a [`MuxLayout`], supporting negative
/// floating coordinates.
///
/// Coordinates and sizes are in cells with a 0-based origin.
///
/// [`MuxLayout`]: crate::MuxLayout
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MuxLayoutPaneState {
    pub id: u32,
    /// Signed horizontal cell coordinate (may be negative for floating panes).
    pub x: i32,
    /// Signed vertical cell coordinate (may be negative for floating panes).
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// `1` if this is the active pane, `0` otherwise.
    pub active: u32,
    /// Bitmask of `MUX_LAYOUT_PANE_*` flags.
    pub flags: u32,
    /// Stacking rank (`0` is frontmost floating; tiled panes share the rank
    /// past visible floating panes).
    pub z_index: u32,
    pub unzoomed_width: u32,
    pub unzoomed_height: u32,
}

const _: () = {
    assert!(size_of::<MuxLayoutPaneState>() == 40);
    assert!(
        size_of::<MuxLayoutPaneState>()
            == size_of::<u32>() + size_of::<i32>() * 2 + size_of::<u32>() * 7
    );
    assert!(align_of::<MuxLayoutPaneState>() == 4);
    assert!(offset_of!(MuxLayoutPaneState, id) == 0);
    assert!(offset_of!(MuxLayoutPaneState, x) == 4);
    assert!(offset_of!(MuxLayoutPaneState, y) == 8);
    assert!(offset_of!(MuxLayoutPaneState, width) == 12);
    assert!(offset_of!(MuxLayoutPaneState, height) == 16);
    assert!(offset_of!(MuxLayoutPaneState, active) == 20);
    assert!(offset_of!(MuxLayoutPaneState, flags) == 24);
    assert!(offset_of!(MuxLayoutPaneState, z_index) == 28);
    assert!(offset_of!(MuxLayoutPaneState, unzoomed_width) == 32);
    assert!(offset_of!(MuxLayoutPaneState, unzoomed_height) == 36);
    assert_field_type::<MuxLayoutPaneState, _, u32>(|s| &s.id);
    assert_field_type::<MuxLayoutPaneState, _, i32>(|s| &s.x);
    assert_field_type::<MuxLayoutPaneState, _, i32>(|s| &s.y);
    assert_field_type::<MuxLayoutPaneState, _, u32>(|s| &s.width);
    assert_field_type::<MuxLayoutPaneState, _, u32>(|s| &s.height);
    assert_field_type::<MuxLayoutPaneState, _, u32>(|s| &s.active);
    assert_field_type::<MuxLayoutPaneState, _, u32>(|s| &s.flags);
    assert_field_type::<MuxLayoutPaneState, _, u32>(|s| &s.z_index);
    assert_field_type::<MuxLayoutPaneState, _, u32>(|s| &s.unzoomed_width);
    assert_field_type::<MuxLayoutPaneState, _, u32>(|s| &s.unzoomed_height);
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct DecodedSplit {
    pub(crate) axis: SplitAxis,
    pub(crate) side: SplitSide,
    pub(crate) focus: FocusPolicy,
    pub(crate) size: Option<SizeSpec>,
}

pub(crate) fn validate_window_size(width: u32, height: u32) -> Result<(), LayoutFailure> {
    if !(PANE_SIZE_MIN..=WINDOW_SIZE_MAX).contains(&width)
        || !(PANE_SIZE_MIN..=WINDOW_SIZE_MAX).contains(&height)
    {
        return Err(LayoutFailure::from_layout_error(LayoutError::InvalidSize));
    }
    Ok(())
}

pub(crate) fn decode_axis(raw: u32) -> Result<SplitAxis, LayoutFailure> {
    match raw {
        AXIS_LEFT_RIGHT => Ok(SplitAxis::LeftRight),
        AXIS_TOP_BOTTOM => Ok(SplitAxis::TopBottom),
        _ => Err(LayoutFailure::argument(format!("invalid axis {raw}"))),
    }
}

pub(crate) fn decode_side(raw: u32) -> Result<SplitSide, LayoutFailure> {
    match raw {
        SIDE_AFTER => Ok(SplitSide::After),
        SIDE_BEFORE => Ok(SplitSide::Before),
        _ => Err(LayoutFailure::argument(format!("invalid split side {raw}"))),
    }
}

pub(crate) fn decode_focus(raw: u32) -> Result<FocusPolicy, LayoutFailure> {
    match raw {
        FOCUS_ATTACH => Ok(FocusPolicy::Attach),
        FOCUS_DETACH => Ok(FocusPolicy::Detach),
        _ => Err(LayoutFailure::argument(format!(
            "invalid focus policy {raw}"
        ))),
    }
}

pub(crate) fn decode_zoom(raw: u32) -> Result<ZoomPolicy, LayoutFailure> {
    match raw {
        ZOOM_UNZOOM => Ok(ZoomPolicy::Unzoom),
        ZOOM_PRESERVE => Ok(ZoomPolicy::Preserve),
        _ => Err(LayoutFailure::argument(format!(
            "invalid zoom policy {raw}"
        ))),
    }
}

pub(crate) fn decode_split_scope(raw: u32) -> Result<SplitScope, LayoutFailure> {
    match raw {
        SPLIT_TARGET => Ok(SplitScope::Target),
        SPLIT_FULL => Ok(SplitScope::Full),
        _ => Err(LayoutFailure::argument(format!(
            "invalid split scope {raw}"
        ))),
    }
}

pub(crate) fn decode_border(raw: u32) -> Result<FloatingBorder, LayoutFailure> {
    match raw {
        BORDER_BORDERED => Ok(FloatingBorder::Bordered),
        BORDER_NONE => Ok(FloatingBorder::None),
        _ => Err(LayoutFailure::argument(format!("invalid border {raw}"))),
    }
}

pub(crate) fn decode_modal(raw: u32) -> Result<ModalPolicy, LayoutFailure> {
    match raw {
        MODAL_REGULAR => Ok(ModalPolicy::Regular),
        MODAL_MODAL => Ok(ModalPolicy::Modal),
        _ => Err(LayoutFailure::argument(format!(
            "invalid modal policy {raw}"
        ))),
    }
}

pub(crate) fn decode_over_zoom(raw: u32) -> Result<OverZoomPolicy, LayoutFailure> {
    match raw {
        OVER_ZOOM_HIDE => Ok(OverZoomPolicy::HiddenWhenZoomed),
        OVER_ZOOM_FLOAT => Ok(OverZoomPolicy::FloatOverZoom),
        _ => Err(LayoutFailure::argument(format!(
            "invalid over-zoom policy {raw}"
        ))),
    }
}

pub(crate) fn decode_resize_anchor(raw: u32) -> Result<ResizeAnchor, LayoutFailure> {
    match raw {
        RESIZE_END => Ok(ResizeAnchor::End),
        RESIZE_START => Ok(ResizeAnchor::Start),
        _ => Err(LayoutFailure::argument(format!(
            "invalid resize anchor {raw}"
        ))),
    }
}

pub(crate) fn decode_z_move(raw: u32) -> Result<ZOrderMove, LayoutFailure> {
    match raw {
        Z_FRONT => Ok(ZOrderMove::Front),
        Z_BACK => Ok(ZOrderMove::Back),
        Z_FORWARD => Ok(ZOrderMove::Forward),
        Z_BACKWARD => Ok(ZOrderMove::Backward),
        Z_FORWARD_LOOP => Ok(ZOrderMove::ForwardLoop),
        Z_BACKWARD_LOOP => Ok(ZOrderMove::BackwardLoop),
        _ => Err(LayoutFailure::argument(format!(
            "invalid z-order move {raw}"
        ))),
    }
}

pub(crate) fn decode_placement(raw: u32) -> Result<FloatingPlacement, LayoutFailure> {
    match raw {
        PLACEMENT_TOP_LEFT => Ok(FloatingPlacement::TopLeft),
        PLACEMENT_TOP_CENTER => Ok(FloatingPlacement::TopCenter),
        PLACEMENT_TOP_RIGHT => Ok(FloatingPlacement::TopRight),
        PLACEMENT_CENTER_LEFT => Ok(FloatingPlacement::CenterLeft),
        PLACEMENT_CENTER => Ok(FloatingPlacement::Center),
        PLACEMENT_CENTER_RIGHT => Ok(FloatingPlacement::CenterRight),
        PLACEMENT_BOTTOM_LEFT => Ok(FloatingPlacement::BottomLeft),
        PLACEMENT_BOTTOM_CENTER => Ok(FloatingPlacement::BottomCenter),
        PLACEMENT_BOTTOM_RIGHT => Ok(FloatingPlacement::BottomRight),
        PLACEMENT_TOP_LEFT_CENTER => Ok(FloatingPlacement::TopLeftCenter),
        PLACEMENT_TOP_RIGHT_CENTER => Ok(FloatingPlacement::TopRightCenter),
        PLACEMENT_BOTTOM_LEFT_CENTER => Ok(FloatingPlacement::BottomLeftCenter),
        PLACEMENT_BOTTOM_RIGHT_CENTER => Ok(FloatingPlacement::BottomRightCenter),
        _ => Err(LayoutFailure::argument(format!(
            "invalid floating placement {raw}"
        ))),
    }
}

pub(crate) fn decode_optional_size(
    raw: MuxLayoutSize,
    name: &str,
) -> Result<Option<SizeSpec>, LayoutFailure> {
    match raw.kind {
        SIZE_DEFAULT => {
            if raw.value != 0 {
                return Err(LayoutFailure::argument(format!(
                    "{name} default size must have value 0"
                )));
            }
            Ok(None)
        }
        SIZE_CELLS => Ok(Some(SizeSpec::Cells(raw.value))),
        SIZE_PERCENT => Ok(Some(SizeSpec::Percent(raw.value))),
        other => Err(LayoutFailure::argument(format!(
            "invalid {name} size kind {other}"
        ))),
    }
}

pub(crate) fn decode_required_size(
    raw: MuxLayoutSize,
    name: &str,
) -> Result<SizeSpec, LayoutFailure> {
    match raw.kind {
        SIZE_CELLS => Ok(SizeSpec::Cells(raw.value)),
        SIZE_PERCENT => Ok(SizeSpec::Percent(raw.value)),
        other => Err(LayoutFailure::argument(format!(
            "invalid {name} size kind {other}"
        ))),
    }
}

pub(crate) fn decode_optional_position(
    raw: MuxLayoutPosition,
    name: &str,
) -> Result<Option<PositionSpec>, LayoutFailure> {
    match raw.kind {
        POSITION_DEFAULT => {
            if raw.value != 0 {
                return Err(LayoutFailure::argument(format!(
                    "{name} default position must have value 0"
                )));
            }
            Ok(None)
        }
        POSITION_CELLS => Ok(Some(PositionSpec::Cells(raw.value))),
        POSITION_PERCENT => {
            let percent = u32::try_from(raw.value).map_err(|_| {
                LayoutFailure::argument(format!("{name} percent position must be non-negative"))
            })?;
            Ok(Some(PositionSpec::Percent(percent)))
        }
        other => Err(LayoutFailure::argument(format!(
            "invalid {name} position kind {other}"
        ))),
    }
}

pub(crate) fn decode_split_options(
    raw: &MuxLayoutSplitOptions,
) -> Result<DecodedSplit, LayoutFailure> {
    Ok(DecodedSplit {
        axis: decode_axis(raw.axis)?,
        side: decode_side(raw.side)?,
        focus: decode_focus(raw.focus)?,
        size: decode_optional_size(raw.size, "split")?,
    })
}

pub(crate) fn decode_split_with_options(
    raw: &MuxLayoutSplitWithOptions,
) -> Result<SplitOptions, LayoutFailure> {
    Ok(SplitOptions {
        axis: decode_axis(raw.axis)?,
        side: decode_side(raw.side)?,
        scope: decode_split_scope(raw.scope)?,
        size: decode_optional_size(raw.size, "split")?,
        focus: decode_focus(raw.focus)?,
        zoom: decode_zoom(raw.zoom)?,
        border: decode_border(raw.border)?,
    })
}

pub(crate) fn decode_floating_options(
    raw: &MuxLayoutFloatingOptions,
) -> Result<FloatingPaneSpec, LayoutFailure> {
    Ok(FloatingPaneSpec {
        width: decode_optional_size(raw.width, "width")?,
        height: decode_optional_size(raw.height, "height")?,
        x: decode_optional_position(raw.x, "x")?,
        y: decode_optional_position(raw.y, "y")?,
        border: decode_border(raw.border)?,
        modal: decode_modal(raw.modal)?,
        over_zoom: decode_over_zoom(raw.over_zoom)?,
        focus: decode_focus(raw.focus)?,
        zoom: decode_zoom(raw.zoom)?,
    })
}

pub(crate) fn decode_floating_move(
    raw: &MuxLayoutFloatingMove,
) -> Result<FloatingMoveSpec, LayoutFailure> {
    Ok(FloatingMoveSpec {
        x: decode_optional_position(raw.x, "x")?,
        y: decode_optional_position(raw.y, "y")?,
        dx: raw.dx,
        dy: raw.dy,
    })
}

pub(crate) fn decode_float_options(
    raw: &MuxLayoutFloatOptions,
) -> Result<FloatPaneSpec, LayoutFailure> {
    Ok(FloatPaneSpec {
        width: decode_optional_size(raw.width, "width")?,
        height: decode_optional_size(raw.height, "height")?,
        x: decode_optional_position(raw.x, "x")?,
        y: decode_optional_position(raw.y, "y")?,
        border: decode_border(raw.border)?,
        focus: decode_focus(raw.focus)?,
    })
}

pub(crate) fn decode_rotate(raw: u32) -> Result<RotateDirection, LayoutFailure> {
    match raw {
        ROTATE_UP => Ok(RotateDirection::Up),
        ROTATE_DOWN => Ok(RotateDirection::Down),
        _ => Err(LayoutFailure::argument(format!(
            "invalid rotate direction {raw}"
        ))),
    }
}

pub(crate) fn decode_preset(raw: u32) -> Result<Preset, LayoutFailure> {
    match raw {
        PRESET_EVEN_HORIZONTAL => Ok(Preset::EvenHorizontal),
        PRESET_EVEN_VERTICAL => Ok(Preset::EvenVertical),
        PRESET_MAIN_HORIZONTAL => Ok(Preset::MainHorizontal),
        PRESET_MAIN_HORIZONTAL_MIRRORED => Ok(Preset::MainHorizontalMirrored),
        PRESET_MAIN_VERTICAL => Ok(Preset::MainVertical),
        PRESET_MAIN_VERTICAL_MIRRORED => Ok(Preset::MainVerticalMirrored),
        PRESET_TILED => Ok(Preset::Tiled),
        _ => Err(LayoutFailure::argument(format!("invalid preset {raw}"))),
    }
}

pub(crate) const fn encode_preset(preset: Preset) -> u32 {
    match preset {
        Preset::EvenHorizontal => PRESET_EVEN_HORIZONTAL,
        Preset::EvenVertical => PRESET_EVEN_VERTICAL,
        Preset::MainHorizontal => PRESET_MAIN_HORIZONTAL,
        Preset::MainHorizontalMirrored => PRESET_MAIN_HORIZONTAL_MIRRORED,
        Preset::MainVertical => PRESET_MAIN_VERTICAL,
        Preset::MainVerticalMirrored => PRESET_MAIN_VERTICAL_MIRRORED,
        Preset::Tiled => PRESET_TILED,
    }
}

pub(crate) const fn encode_size(spec: Option<SizeSpec>) -> MuxLayoutSize {
    match spec {
        None => MuxLayoutSize {
            kind: SIZE_DEFAULT,
            value: 0,
        },
        Some(SizeSpec::Cells(value)) => MuxLayoutSize {
            kind: SIZE_CELLS,
            value,
        },
        Some(SizeSpec::Percent(value)) => MuxLayoutSize {
            kind: SIZE_PERCENT,
            value,
        },
    }
}

pub(crate) fn decode_preset_options(
    raw: &MuxLayoutPresetOptions,
) -> Result<PresetOptions, LayoutFailure> {
    Ok(PresetOptions {
        main_width: decode_optional_size(raw.main_width, "main_width")?,
        main_height: decode_optional_size(raw.main_height, "main_height")?,
        other_width: decode_optional_size(raw.other_width, "other_width")?,
        other_height: decode_optional_size(raw.other_height, "other_height")?,
        max_columns: raw.max_columns,
    })
}

pub(crate) const fn encode_preset_options(options: PresetOptions) -> MuxLayoutPresetOptions {
    MuxLayoutPresetOptions {
        main_width: encode_size(options.main_width),
        main_height: encode_size(options.main_height),
        other_width: encode_size(options.other_width),
        other_height: encode_size(options.other_height),
        max_columns: options.max_columns,
    }
}

fn pane_flags(state: PaneState, zoomed_pane: Option<PaneKey>) -> u32 {
    let mut flags = 0_u32;
    if state.floating {
        flags |= PANE_FLAG_FLOATING;
    }
    if state.modal {
        flags |= PANE_FLAG_MODAL;
    }
    if zoomed_pane == Some(state.pane) {
        flags |= PANE_FLAG_ZOOMED;
    }
    if state.visible {
        flags |= PANE_FLAG_VISIBLE;
    }
    flags
}

pub(crate) fn encode_pane(
    state: PaneState,
    zoomed_pane: Option<PaneKey>,
) -> Result<MuxLayoutPane, LayoutFailure> {
    let rect = Rect::try_from(state.rect).map_err(LayoutFailure::from_layout_error)?;
    Ok(MuxLayoutPane {
        id: state.pane.raw(),
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
        active: u32::from(state.active),
        flags: pane_flags(state, zoomed_pane),
        z_index: state.z_index,
        unzoomed_width: state.unzoomed_width,
        unzoomed_height: state.unzoomed_height,
    })
}

pub(crate) fn encode_pane_state(
    state: PaneState,
    zoomed_pane: Option<PaneKey>,
) -> MuxLayoutPaneState {
    MuxLayoutPaneState {
        id: state.pane.raw(),
        x: state.rect.x,
        y: state.rect.y,
        width: state.rect.width,
        height: state.rect.height,
        active: u32::from(state.active),
        flags: pane_flags(state, zoomed_pane),
        z_index: state.z_index,
        unzoomed_width: state.unzoomed_width,
        unzoomed_height: state.unzoomed_height,
    }
}

pub(crate) struct ByteOut<'call> {
    pub(crate) room: &'call mut [MaybeUninit<u8>],
    pub(crate) len: &'call mut MaybeUninit<usize>,
}

impl ByteOut<'_> {
    pub(crate) fn fill_bytes(self, bytes: &[u8]) -> Result<(), LayoutFailure> {
        if bytes.len() > LAYOUT_OUTPUT_BYTES_MAX {
            return Err(LayoutFailure::too_large(format!(
                "output of {} bytes exceeds {LAYOUT_OUTPUT_BYTES_MAX} byte limit",
                bytes.len()
            )));
        }
        let capacity = self.room.len();
        let Some(target) = self.room.get_mut(..bytes.len()) else {
            self.len.write(bytes.len());
            return Err(LayoutFailure::too_small(format!(
                "buffer of {capacity} bytes is short of {} bytes",
                bytes.len()
            )));
        };
        target.write_copy_of_slice(bytes);
        self.len.write(bytes.len());
        Ok(())
    }

    pub(crate) fn fill_fix_records(self, fixes: &[QuirkFix]) -> Result<u32, LayoutFailure> {
        assert!(
            fixes.len() <= LAYOUT_FIXES_MAX,
            "fixes count {} exceeds {}",
            fixes.len(),
            LAYOUT_FIXES_MAX
        );
        let needed = encoded_fixes_size(fixes)?;
        let capacity = self.room.len();
        let Some(target) = self.room.get_mut(..needed) else {
            self.len.write(needed);
            return Err(LayoutFailure::too_small(format!(
                "buffer of {capacity} bytes is short of {needed} bytes"
            )));
        };
        let mut cursor = 0_usize;
        for fix in fixes {
            let id_bytes = fix.id().as_bytes();
            let id_len = u32::try_from(id_bytes.len())
                .expect("fix id length validated by encoded_fixes_size");
            target[cursor..cursor + RECORD_HEADER_SIZE_BYTES]
                .write_copy_of_slice(&id_len.to_le_bytes());
            cursor += RECORD_HEADER_SIZE_BYTES;
            target[cursor..cursor + id_bytes.len()].write_copy_of_slice(id_bytes);
            cursor += id_bytes.len();
        }
        assert_eq!(cursor, needed);
        self.len.write(needed);
        Ok(u32::try_from(fixes.len()).expect("fix count bounded by LAYOUT_FIXES_MAX"))
    }
}

fn encoded_fixes_size(fixes: &[QuirkFix]) -> Result<usize, LayoutFailure> {
    let mut total = 0_usize;
    for fix in fixes {
        let id_bytes = fix.id().as_bytes();
        if u32::try_from(id_bytes.len()).is_err() {
            return Err(LayoutFailure::too_large(format!(
                "fix id of {} bytes exceeds u32 length prefix",
                id_bytes.len()
            )));
        }
        total = total
            .checked_add(RECORD_HEADER_SIZE_BYTES)
            .and_then(|sum| sum.checked_add(id_bytes.len()))
            .ok_or_else(|| LayoutFailure::too_large("encoded fixes exceed usize".to_owned()))?;
    }
    if total > LAYOUT_OUTPUT_BYTES_MAX {
        return Err(LayoutFailure::too_large(format!(
            "encoded fixes of {total} bytes exceed {LAYOUT_OUTPUT_BYTES_MAX} byte limit"
        )));
    }
    Ok(total)
}

pub(crate) struct SliceOut<'call, T: Copy> {
    pub(crate) room: &'call mut [MaybeUninit<T>],
    pub(crate) len: &'call mut MaybeUninit<usize>,
}

impl<T: Copy> SliceOut<'_, T> {
    pub(crate) fn fill_slice(self, items: &[T], max_count: usize) -> Result<(), LayoutFailure> {
        assert!(
            items.len() <= max_count,
            "item count {} exceeds limit {max_count}",
            items.len()
        );
        let capacity = self.room.len();
        let Some(target) = self.room.get_mut(..items.len()) else {
            self.len.write(items.len());
            return Err(LayoutFailure::too_small(format!(
                "buffer of {capacity} items is short of {} items",
                items.len()
            )));
        };
        target.write_copy_of_slice(items);
        self.len.write(items.len());
        Ok(())
    }
}
