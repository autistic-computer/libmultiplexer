use std::mem::offset_of;

use multiplexer_engine::{
    ArrowDirection, Attributes, BorderCellType, CELL_BYTES_MAX, COLOUR_FLAG_256, COLOUR_FLAG_RGB,
    COLOUR_FLAG_THEME, CellRun, CellStyle, ClickableRange, ClientViewBuffer, Colour,
    DisplayPaneEntry, DisplayPanesView, FillCell, MenuBorderLines, MenuOverlay, MenuOverlayRow,
    PaneBorderIndicators, PaneBorderLines, PaneBorderStatus, PaneModeKind, PaneStatusView,
    PopupOverlay, RangeTarget, RunKind, STYLE_RANGE_USER_BYTES_MAX, ScrollbarPartKind, SpanKind,
    StatusBarOverride, StatusDrawBuffer, StatusPosition, VIEW_MESSAGE_BYTES_MAX, VIEW_PANES_MAX,
    VIEW_RUNS_MAX, VIEW_STATUS_LINES_MAX, ViewPane,
};

use crate::{
    abi::{SliceOut, assert_field_type},
    status::Failure,
};

pub(crate) const STATUS_POS_TOP: u32 = 1;
pub(crate) const STATUS_POS_BOTTOM: u32 = 2;

pub(crate) const BORDER_STATUS_OFF: u32 = 0;
pub(crate) const BORDER_STATUS_TOP: u32 = 1;
pub(crate) const BORDER_STATUS_BOTTOM: u32 = 2;

pub(crate) const BORDER_LINES_SINGLE: u32 = 0;
pub(crate) const BORDER_LINES_DOUBLE: u32 = 1;
pub(crate) const BORDER_LINES_HEAVY: u32 = 2;
pub(crate) const BORDER_LINES_SIMPLE: u32 = 3;
pub(crate) const BORDER_LINES_NUMBER: u32 = 4;
pub(crate) const BORDER_LINES_SPACES: u32 = 5;
pub(crate) const BORDER_LINES_NONE: u32 = 6;

pub(crate) const BORDER_INDICATORS_OFF: u32 = 0;
pub(crate) const BORDER_INDICATORS_COLOUR: u32 = 1;
pub(crate) const BORDER_INDICATORS_ARROWS: u32 = 2;
pub(crate) const BORDER_INDICATORS_BOTH: u32 = 3;

pub(crate) const BORDER_CELL_NONE: u32 = 0;
pub(crate) const BORDER_CELL_TOP_BOTTOM: u32 = 1;
pub(crate) const BORDER_CELL_LEFT_RIGHT: u32 = 2;
pub(crate) const BORDER_CELL_TOP_LEFT: u32 = 3;
pub(crate) const BORDER_CELL_TOP_RIGHT: u32 = 4;
pub(crate) const BORDER_CELL_BOTTOM_LEFT: u32 = 5;
pub(crate) const BORDER_CELL_BOTTOM_RIGHT: u32 = 6;
pub(crate) const BORDER_CELL_TOP_JOIN: u32 = 7;
pub(crate) const BORDER_CELL_BOTTOM_JOIN: u32 = 8;
pub(crate) const BORDER_CELL_LEFT_JOIN: u32 = 9;
pub(crate) const BORDER_CELL_RIGHT_JOIN: u32 = 10;
pub(crate) const BORDER_CELL_JOIN: u32 = 11;

pub(crate) const ARROW_NONE: u32 = 0;
pub(crate) const ARROW_LEFT: u32 = 1;
pub(crate) const ARROW_RIGHT: u32 = 2;
pub(crate) const ARROW_UP: u32 = 3;
pub(crate) const ARROW_DOWN: u32 = 4;

pub(crate) const RUN_PANE: u32 = 1;
pub(crate) const RUN_BORDER: u32 = 2;
pub(crate) const RUN_PANE_STATUS: u32 = 3;
pub(crate) const RUN_EMPTY: u32 = 4;
pub(crate) const RUN_OUTSIDE: u32 = 5;
pub(crate) const RUN_SCROLLBAR: u32 = 6;

pub(crate) const SCROLLBAR_PART_TRACK: u32 = 1;
pub(crate) const SCROLLBAR_PART_SLIDER: u32 = 2;
pub(crate) const SCROLLBAR_PART_PAD: u32 = 3;

pub(crate) const RUN_FLAG_ACTIVE: u32 = 1 << 0;
pub(crate) const RUN_FLAG_MARKED: u32 = 1 << 1;
pub(crate) const RUN_FLAG_SCROLLBAR_LEFT: u32 = 1 << 2;
pub(crate) const RUN_FLAG_SCROLLBAR_OVERLAY: u32 = 1 << 3;

pub(crate) const MENU_BORDER_LINES_SINGLE: u32 = 0;
pub(crate) const MENU_BORDER_LINES_DOUBLE: u32 = 1;
pub(crate) const MENU_BORDER_LINES_HEAVY: u32 = 2;
pub(crate) const MENU_BORDER_LINES_SIMPLE: u32 = 3;
pub(crate) const MENU_BORDER_LINES_ROUNDED: u32 = 4;
pub(crate) const MENU_BORDER_LINES_PADDED: u32 = 5;
pub(crate) const MENU_BORDER_LINES_NONE: u32 = 6;

pub(crate) const MENU_ROW_SEPARATOR: u32 = 1 << 0;
pub(crate) const MENU_ROW_DISABLED: u32 = 1 << 1;
pub(crate) const MENU_ROW_SELECTED: u32 = 1 << 2;

pub(crate) const DISPLAY_PANE_ACTIVE: u32 = 1 << 0;
pub(crate) const DISPLAY_PANE_FLOATING: u32 = 1 << 1;
pub(crate) const DISPLAY_PANE_HAS_KEY: u32 = 1 << 2;
pub(crate) const DISPLAY_PANE_HAS_FORMAT: u32 = 1 << 3;

pub(crate) const VIEW_PANE_ACTIVE: u32 = 1 << 0;
pub(crate) const VIEW_PANE_MARKED: u32 = 1 << 1;
pub(crate) const VIEW_PANE_FLOATING: u32 = 1 << 2;
pub(crate) const VIEW_PANE_HAS_MODE: u32 = 1 << 3;

pub(crate) const PANE_MODE_NONE: u32 = 0;
pub(crate) const PANE_MODE_COPY: u32 = 1;
pub(crate) const PANE_MODE_TREE: u32 = 2;
pub(crate) const PANE_MODE_BUFFER: u32 = 3;
pub(crate) const PANE_MODE_CLIENT: u32 = 4;
pub(crate) const PANE_MODE_CUSTOMIZE: u32 = 5;
pub(crate) const PANE_MODE_SWITCH: u32 = 6;
pub(crate) const PANE_MODE_DISPLAY_PANES: u32 = 7;
pub(crate) const PANE_MODE_CLOCK: u32 = 8;
pub(crate) const PANE_MODE_VIEW: u32 = 9;

pub(crate) const SPAN_DRAWN: u32 = 1;
pub(crate) const SPAN_BACKGROUND: u32 = 2;

pub(crate) const RANGE_TARGET_NONE: u32 = 0;
pub(crate) const RANGE_TARGET_LEFT: u32 = 1;
pub(crate) const RANGE_TARGET_RIGHT: u32 = 2;
pub(crate) const RANGE_TARGET_PANE: u32 = 3;
pub(crate) const RANGE_TARGET_WINDOW: u32 = 4;
pub(crate) const RANGE_TARGET_SESSION: u32 = 5;
pub(crate) const RANGE_TARGET_USER: u32 = 6;
pub(crate) const RANGE_TARGET_CONTROL: u32 = 7;

pub(crate) const STATUS_OVERRIDE_NONE: u32 = 0;
pub(crate) const STATUS_OVERRIDE_MESSAGE: u32 = 1;
pub(crate) const STATUS_OVERRIDE_PROMPT: u32 = 2;

pub(crate) const RANGE_NAME_CAPACITY: usize = 16;
pub(crate) const FILL_CELL_BYTES_CAPACITY: usize = 32;

const _: () = assert!(CELL_BYTES_MAX == FILL_CELL_BYTES_CAPACITY);
const _: () = assert!(VIEW_STATUS_LINES_MAX == 5);
const _: () = assert!(VIEW_PANES_MAX == 1_024);
const _: () = assert!(VIEW_RUNS_MAX == 1_048_576);
const _: () = assert!(VIEW_MESSAGE_BYTES_MAX == 262_144);
const _: () = assert!(STYLE_RANGE_USER_BYTES_MAX == 15);
const _: () = assert!(STYLE_RANGE_USER_BYTES_MAX <= RANGE_NAME_CAPACITY);
const _: () = assert!(Colour::NONE.raw() == -1);
const _: () = assert!(Colour::DEFAULT.raw() == 8);
const _: () = assert!(Colour::TERMINAL.raw() == 9);
const _: () = assert!(COLOUR_FLAG_256 == 0x0100_0000);
const _: () = assert!(COLOUR_FLAG_RGB == 0x0200_0000);
const _: () = assert!(COLOUR_FLAG_THEME == 0x0400_0000);
const _: () = assert!(Attributes::BRIGHT.bits() == 0x0001);
const _: () = assert!(Attributes::DIM.bits() == 0x0002);
const _: () = assert!(Attributes::UNDERSCORE.bits() == 0x0004);
const _: () = assert!(Attributes::BLINK.bits() == 0x0008);
const _: () = assert!(Attributes::REVERSE.bits() == 0x0010);
const _: () = assert!(Attributes::HIDDEN.bits() == 0x0020);
const _: () = assert!(Attributes::ITALICS.bits() == 0x0040);
const _: () = assert!(Attributes::CHARSET.bits() == 0x0080);
const _: () = assert!(Attributes::STRIKETHROUGH.bits() == 0x0100);
const _: () = assert!(Attributes::DOUBLE_UNDERSCORE.bits() == 0x0200);
const _: () = assert!(Attributes::CURLY_UNDERSCORE.bits() == 0x0400);
const _: () = assert!(Attributes::DOTTED_UNDERSCORE.bits() == 0x0800);
const _: () = assert!(Attributes::DASHED_UNDERSCORE.bits() == 0x1000);
const _: () = assert!(Attributes::OVERLINE.bits() == 0x2000);
const _: () = assert!(Attributes::NOATTR.bits() == 0x4000);

/// Cell colours and text attributes for rendered views.
///
/// `fg`, `bg` and `us` hold raw tmux colour values (`MUX_COLOUR_*`: `-1` none,
/// `8` default, `9` terminal, `0..=7` / `90..=97` palette, or flagged with
/// `MUX_COLOUR_FLAG_256`, `MUX_COLOUR_FLAG_RGB` or `MUX_COLOUR_FLAG_THEME`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxCellStyle {
    pub fg: i32,
    pub bg: i32,
    pub us: i32,
    /// Bitmask of `MUX_ATTR_*` attribute flags.
    pub attrs: u32,
}

const _: () = {
    assert!(size_of::<MuxCellStyle>() == 16);
    assert!(size_of::<MuxCellStyle>() == size_of::<i32>() * 3 + size_of::<u32>());
    assert!(align_of::<MuxCellStyle>() == 4);
    assert!(offset_of!(MuxCellStyle, fg) == 0);
    assert!(offset_of!(MuxCellStyle, bg) == 4);
    assert!(offset_of!(MuxCellStyle, us) == 8);
    assert!(offset_of!(MuxCellStyle, attrs) == 12);
    assert_field_type::<MuxCellStyle, _, i32>(|s| &raw const s.fg);
    assert_field_type::<MuxCellStyle, _, i32>(|s| &raw const s.bg);
    assert_field_type::<MuxCellStyle, _, i32>(|s| &raw const s.us);
    assert_field_type::<MuxCellStyle, _, u32>(|s| &raw const s.attrs);
};

/// Fixed-capacity user range name inside [`MuxViewRange`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxRangeName {
    /// Valid prefix length in `bytes` (`0..=15`).
    pub len: u32,
    /// Raw name bytes; only `bytes[..len]` is meaningful.
    pub bytes: [u8; RANGE_NAME_CAPACITY],
}

const _: () = {
    assert!(size_of::<MuxRangeName>() == 20);
    assert!(size_of::<MuxRangeName>() == size_of::<u32>() + RANGE_NAME_CAPACITY);
    assert!(align_of::<MuxRangeName>() == 4);
    assert!(offset_of!(MuxRangeName, len) == 0);
    assert!(offset_of!(MuxRangeName, bytes) == 4);
    assert_field_type::<MuxRangeName, _, u32>(|s| &raw const s.len);
    assert_field_type::<MuxRangeName, _, [u8; RANGE_NAME_CAPACITY]>(|s| &raw const s.bytes);
};

/// Grapheme bytes and style used to fill empty cells inside or outside a
/// window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxFillCell {
    /// Valid prefix length in `bytes` (`0..=32`).
    pub len: u32,
    /// Raw cell bytes; only `bytes[..len]` is meaningful.
    pub bytes: [u8; FILL_CELL_BYTES_CAPACITY],
    pub style: MuxCellStyle,
}

const _: () = {
    assert!(size_of::<MuxFillCell>() == 52);
    assert!(
        size_of::<MuxFillCell>()
            == size_of::<u32>() + FILL_CELL_BYTES_CAPACITY + size_of::<MuxCellStyle>()
    );
    assert!(align_of::<MuxFillCell>() == 4);
    assert!(offset_of!(MuxFillCell, len) == 0);
    assert!(offset_of!(MuxFillCell, bytes) == 4);
    assert!(offset_of!(MuxFillCell, style) == 36);
    assert_field_type::<MuxFillCell, _, u32>(|s| &raw const s.len);
    assert_field_type::<MuxFillCell, _, [u8; FILL_CELL_BYTES_CAPACITY]>(|s| &raw const s.bytes);
    assert_field_type::<MuxFillCell, _, MuxCellStyle>(|s| &raw const s.style);
};

/// Pane rectangle, mode and border styles in a built [`MuxClientView`].
///
/// Coordinates and sizes are in cells with a 0-based window origin; `x` and
/// `y` may be negative for floating panes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewPane {
    pub pane_id: u32,
    pub index: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub z_order: u32,
    /// Bitmask of `MUX_VIEW_PANE_*` flags.
    pub flags: u32,
    /// `MUX_BORDER_LINES_*` constant.
    pub border_lines: u32,
    /// `MUX_BORDER_STATUS_*` constant.
    pub border_status: u32,
    /// `MUX_PANE_MODE_*` constant (`0` when no mode is active).
    pub mode_kind: u32,
    pub border_style: MuxCellStyle,
    pub active_border_style: MuxCellStyle,
    pub scrollbar_style: MuxCellStyle,
}

const _: () = {
    assert!(size_of::<MuxViewPane>() == 92);
    assert!(
        size_of::<MuxViewPane>()
            == size_of::<u32>() * 9 + size_of::<i32>() * 2 + size_of::<MuxCellStyle>() * 3
    );
    assert!(align_of::<MuxViewPane>() == 4);
    assert!(offset_of!(MuxViewPane, pane_id) == 0);
    assert!(offset_of!(MuxViewPane, index) == 4);
    assert!(offset_of!(MuxViewPane, x) == 8);
    assert!(offset_of!(MuxViewPane, y) == 12);
    assert!(offset_of!(MuxViewPane, width) == 16);
    assert!(offset_of!(MuxViewPane, height) == 20);
    assert!(offset_of!(MuxViewPane, z_order) == 24);
    assert!(offset_of!(MuxViewPane, flags) == 28);
    assert!(offset_of!(MuxViewPane, border_lines) == 32);
    assert!(offset_of!(MuxViewPane, border_status) == 36);
    assert!(offset_of!(MuxViewPane, mode_kind) == 40);
    assert!(offset_of!(MuxViewPane, border_style) == 44);
    assert!(offset_of!(MuxViewPane, active_border_style) == 60);
    assert!(offset_of!(MuxViewPane, scrollbar_style) == 76);
    assert_field_type::<MuxViewPane, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxViewPane, _, u32>(|s| &raw const s.index);
    assert_field_type::<MuxViewPane, _, i32>(|s| &raw const s.x);
    assert_field_type::<MuxViewPane, _, i32>(|s| &raw const s.y);
    assert_field_type::<MuxViewPane, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxViewPane, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxViewPane, _, u32>(|s| &raw const s.z_order);
    assert_field_type::<MuxViewPane, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxViewPane, _, u32>(|s| &raw const s.border_lines);
    assert_field_type::<MuxViewPane, _, u32>(|s| &raw const s.border_status);
    assert_field_type::<MuxViewPane, _, u32>(|s| &raw const s.mode_kind);
    assert_field_type::<MuxViewPane, _, MuxCellStyle>(|s| &raw const s.border_style);
    assert_field_type::<MuxViewPane, _, MuxCellStyle>(|s| &raw const s.active_border_style);
    assert_field_type::<MuxViewPane, _, MuxCellStyle>(|s| &raw const s.scrollbar_style);
};

/// Contiguous horizontal cell run in a built [`MuxClientView`].
///
/// `row`, `col` and `len` are in cells with a 0-based client origin. Fields
/// unused by `kind` are `0`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewRun {
    pub row: u32,
    pub col: u32,
    /// Run length in cells.
    pub len: u32,
    /// `MUX_RUN_*` constant.
    pub kind: u32,
    /// Zero when `has_pane == 0`.
    pub pane_id: u32,
    /// `0` or `1`.
    pub has_pane: u32,
    /// Pane column for `MUX_RUN_PANE`, or status column offset for
    /// `MUX_RUN_PANE_STATUS`.
    pub pane_x: u32,
    /// Pane row for `MUX_RUN_PANE`; `0` otherwise.
    pub pane_y: u32,
    /// `MUX_BORDER_CELL_*` for borders and pane status, or
    /// `MUX_SCROLLBAR_PART_*` for scrollbars.
    pub border_type: u32,
    /// `MUX_BORDER_LINES_*` constant.
    pub border_lines: u32,
    /// `MUX_ARROW_*` direction (`0` when none).
    pub arrow: u32,
    /// Bitmask of `MUX_RUN_FLAG_*` flags.
    pub flags: u32,
}

const _: () = {
    assert!(size_of::<MuxViewRun>() == 48);
    assert!(size_of::<MuxViewRun>() == size_of::<u32>() * 12);
    assert!(align_of::<MuxViewRun>() == 4);
    assert!(offset_of!(MuxViewRun, row) == 0);
    assert!(offset_of!(MuxViewRun, col) == 4);
    assert!(offset_of!(MuxViewRun, len) == 8);
    assert!(offset_of!(MuxViewRun, kind) == 12);
    assert!(offset_of!(MuxViewRun, pane_id) == 16);
    assert!(offset_of!(MuxViewRun, has_pane) == 20);
    assert!(offset_of!(MuxViewRun, pane_x) == 24);
    assert!(offset_of!(MuxViewRun, pane_y) == 28);
    assert!(offset_of!(MuxViewRun, border_type) == 32);
    assert!(offset_of!(MuxViewRun, border_lines) == 36);
    assert!(offset_of!(MuxViewRun, arrow) == 40);
    assert!(offset_of!(MuxViewRun, flags) == 44);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.row);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.col);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.len);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.has_pane);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.pane_x);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.pane_y);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.border_type);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.border_lines);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.arrow);
    assert_field_type::<MuxViewRun, _, u32>(|s| &raw const s.flags);
};

/// Styled text span inside a status line, overlay, prompt, tree or switch row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewSpan {
    /// 0-based display column in cells.
    pub col: u32,
    /// Display width in cells.
    pub width: u32,
    /// Byte offset into the paired `*_text` buffer.
    pub text_offset: u32,
    /// Byte length in the paired `*_text` buffer.
    pub text_len: u32,
    /// `0` or `1`; when `0`, `link_offset` and `link_len` are `0`.
    pub has_link: u32,
    /// Byte offset into the paired `*_links` buffer.
    pub link_offset: u32,
    /// Byte length in the paired `*_links` buffer.
    pub link_len: u32,
    /// `MUX_SPAN_DRAWN` (`1`) or `MUX_SPAN_BACKGROUND` (`2`).
    pub kind: u32,
    pub style: MuxCellStyle,
}

const _: () = {
    assert!(size_of::<MuxViewSpan>() == 48);
    assert!(size_of::<MuxViewSpan>() == size_of::<[u32; 8]>() + size_of::<MuxCellStyle>());
    assert!(align_of::<MuxViewSpan>() == 4);
    assert!(offset_of!(MuxViewSpan, col) == 0);
    assert!(offset_of!(MuxViewSpan, width) == 4);
    assert!(offset_of!(MuxViewSpan, text_offset) == 8);
    assert!(offset_of!(MuxViewSpan, text_len) == 12);
    assert!(offset_of!(MuxViewSpan, has_link) == 16);
    assert!(offset_of!(MuxViewSpan, link_offset) == 20);
    assert!(offset_of!(MuxViewSpan, link_len) == 24);
    assert!(offset_of!(MuxViewSpan, kind) == 28);
    assert!(offset_of!(MuxViewSpan, style) == 32);
    assert_field_type::<MuxViewSpan, _, u32>(|s| &raw const s.col);
    assert_field_type::<MuxViewSpan, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxViewSpan, _, u32>(|s| &raw const s.text_offset);
    assert_field_type::<MuxViewSpan, _, u32>(|s| &raw const s.text_len);
    assert_field_type::<MuxViewSpan, _, u32>(|s| &raw const s.has_link);
    assert_field_type::<MuxViewSpan, _, u32>(|s| &raw const s.link_offset);
    assert_field_type::<MuxViewSpan, _, u32>(|s| &raw const s.link_len);
    assert_field_type::<MuxViewSpan, _, u32>(|s| &raw const s.kind);
    assert_field_type::<MuxViewSpan, _, MuxCellStyle>(|s| &raw const s.style);
};

/// Clickable column range inside a styled line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewRange {
    /// 0-based start column (inclusive), in cells.
    pub start: u32,
    /// 0-based end column (exclusive), in cells.
    pub end: u32,
    /// `MUX_RANGE_TARGET_*` constant.
    pub target_kind: u32,
    /// Target pane, window or session ID, or control byte; `0` when unused.
    pub target_id: u32,
    /// Populated only when `target_kind` is `MUX_RANGE_TARGET_USER`.
    pub user_name: MuxRangeName,
}

const _: () = {
    assert!(size_of::<MuxViewRange>() == 36);
    assert!(size_of::<MuxViewRange>() == size_of::<u32>() * 4 + size_of::<MuxRangeName>());
    assert!(align_of::<MuxViewRange>() == 4);
    assert!(offset_of!(MuxViewRange, start) == 0);
    assert!(offset_of!(MuxViewRange, end) == 4);
    assert!(offset_of!(MuxViewRange, target_kind) == 8);
    assert!(offset_of!(MuxViewRange, target_id) == 12);
    assert!(offset_of!(MuxViewRange, user_name) == 16);
    assert_field_type::<MuxViewRange, _, u32>(|s| &raw const s.start);
    assert_field_type::<MuxViewRange, _, u32>(|s| &raw const s.end);
    assert_field_type::<MuxViewRange, _, u32>(|s| &raw const s.target_kind);
    assert_field_type::<MuxViewRange, _, u32>(|s| &raw const s.target_id);
    assert_field_type::<MuxViewRange, _, MuxRangeName>(|s| &raw const s.user_name);
};

/// Header for one status line in a built [`MuxClientView`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewStatusLine {
    pub span_count: u32,
    pub range_count: u32,
    /// Byte length for [`mux_view_status_line_text`].
    ///
    /// [`mux_view_status_line_text`]: crate::mux_view_status_line_text
    pub text_len: u32,
    /// Byte length for [`mux_view_status_line_links`].
    ///
    /// [`mux_view_status_line_links`]: crate::mux_view_status_line_links
    pub link_len: u32,
    /// `0` or `1`; when `0`, `fill_colour` is `0`.
    pub has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `has_fill == 1`.
    pub fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxViewStatusLine>() == 24);
    assert!(size_of::<MuxViewStatusLine>() == size_of::<u32>() * 5 + size_of::<i32>());
    assert!(align_of::<MuxViewStatusLine>() == 4);
    assert!(offset_of!(MuxViewStatusLine, span_count) == 0);
    assert!(offset_of!(MuxViewStatusLine, range_count) == 4);
    assert!(offset_of!(MuxViewStatusLine, text_len) == 8);
    assert!(offset_of!(MuxViewStatusLine, link_len) == 12);
    assert!(offset_of!(MuxViewStatusLine, has_fill) == 16);
    assert!(offset_of!(MuxViewStatusLine, fill_colour) == 20);
    assert_field_type::<MuxViewStatusLine, _, u32>(|s| &raw const s.span_count);
    assert_field_type::<MuxViewStatusLine, _, u32>(|s| &raw const s.range_count);
    assert_field_type::<MuxViewStatusLine, _, u32>(|s| &raw const s.text_len);
    assert_field_type::<MuxViewStatusLine, _, u32>(|s| &raw const s.link_len);
    assert_field_type::<MuxViewStatusLine, _, u32>(|s| &raw const s.has_fill);
    assert_field_type::<MuxViewStatusLine, _, i32>(|s| &raw const s.fill_colour);
};

/// Header for one pane border status line in a built [`MuxClientView`].
///
/// Positions and widths are in cells with a 0-based origin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewPaneStatus {
    pub pane_id: u32,
    pub row: u32,
    pub col: u32,
    pub width: u32,
    pub offset: u32,
    pub total_width: u32,
    /// `1` if the pane is active, `0` otherwise.
    pub is_active: u32,
    pub span_count: u32,
    pub range_count: u32,
    /// Byte length for [`mux_view_pane_status_text`].
    ///
    /// [`mux_view_pane_status_text`]: crate::mux_view_pane_status_text
    pub text_len: u32,
    /// Byte length for [`mux_view_pane_status_links`].
    ///
    /// [`mux_view_pane_status_links`]: crate::mux_view_pane_status_links
    pub link_len: u32,
    /// `0` or `1`; when `0`, `fill_colour` is `0`.
    pub has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `has_fill == 1`.
    pub fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxViewPaneStatus>() == 52);
    assert!(size_of::<MuxViewPaneStatus>() == size_of::<u32>() * 12 + size_of::<i32>());
    assert!(align_of::<MuxViewPaneStatus>() == 4);
    assert!(offset_of!(MuxViewPaneStatus, pane_id) == 0);
    assert!(offset_of!(MuxViewPaneStatus, row) == 4);
    assert!(offset_of!(MuxViewPaneStatus, col) == 8);
    assert!(offset_of!(MuxViewPaneStatus, width) == 12);
    assert!(offset_of!(MuxViewPaneStatus, offset) == 16);
    assert!(offset_of!(MuxViewPaneStatus, total_width) == 20);
    assert!(offset_of!(MuxViewPaneStatus, is_active) == 24);
    assert!(offset_of!(MuxViewPaneStatus, span_count) == 28);
    assert!(offset_of!(MuxViewPaneStatus, range_count) == 32);
    assert!(offset_of!(MuxViewPaneStatus, text_len) == 36);
    assert!(offset_of!(MuxViewPaneStatus, link_len) == 40);
    assert!(offset_of!(MuxViewPaneStatus, has_fill) == 44);
    assert!(offset_of!(MuxViewPaneStatus, fill_colour) == 48);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.row);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.col);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.offset);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.total_width);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.is_active);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.span_count);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.range_count);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.text_len);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.link_len);
    assert_field_type::<MuxViewPaneStatus, _, u32>(|s| &raw const s.has_fill);
    assert_field_type::<MuxViewPaneStatus, _, i32>(|s| &raw const s.fill_colour);
};

/// Menu overlay header read by [`mux_view_menu_info`].
///
/// Positions and dimensions are in cells with a 0-based client origin.
///
/// [`mux_view_menu_info`]: crate::mux_view_menu_info
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewMenu {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// `MUX_MENU_BORDER_LINES_*` constant.
    pub border_lines: u32,
    /// `0` or `1`; when `0`, `selected` is `0`.
    pub has_selected: u32,
    /// 0-based selected row index when `has_selected == 1`.
    pub selected: u32,
    pub style: MuxCellStyle,
    pub selected_style: MuxCellStyle,
    pub border_style: MuxCellStyle,
    pub title_span_count: u32,
    /// Byte length for [`mux_view_menu_title_text`].
    ///
    /// [`mux_view_menu_title_text`]: crate::mux_view_menu_title_text
    pub title_text_len: u32,
    /// Byte length for [`mux_view_menu_title_links`].
    ///
    /// [`mux_view_menu_title_links`]: crate::mux_view_menu_title_links
    pub title_link_len: u32,
    pub row_count: u32,
    pub title_range_count: u32,
    /// `0` or `1`; when `0`, `title_fill_colour` is `0`.
    pub title_has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `title_has_fill == 1`.
    pub title_fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxViewMenu>() == 104);
    assert!(
        size_of::<MuxViewMenu>()
            == size_of::<u32>() * 13 + size_of::<i32>() + size_of::<MuxCellStyle>() * 3
    );
    assert!(align_of::<MuxViewMenu>() == 4);
    assert!(offset_of!(MuxViewMenu, x) == 0);
    assert!(offset_of!(MuxViewMenu, y) == 4);
    assert!(offset_of!(MuxViewMenu, width) == 8);
    assert!(offset_of!(MuxViewMenu, height) == 12);
    assert!(offset_of!(MuxViewMenu, border_lines) == 16);
    assert!(offset_of!(MuxViewMenu, has_selected) == 20);
    assert!(offset_of!(MuxViewMenu, selected) == 24);
    assert!(offset_of!(MuxViewMenu, style) == 28);
    assert!(offset_of!(MuxViewMenu, selected_style) == 44);
    assert!(offset_of!(MuxViewMenu, border_style) == 60);
    assert!(offset_of!(MuxViewMenu, title_span_count) == 76);
    assert!(offset_of!(MuxViewMenu, title_text_len) == 80);
    assert!(offset_of!(MuxViewMenu, title_link_len) == 84);
    assert!(offset_of!(MuxViewMenu, row_count) == 88);
    assert!(offset_of!(MuxViewMenu, title_range_count) == 92);
    assert!(offset_of!(MuxViewMenu, title_has_fill) == 96);
    assert!(offset_of!(MuxViewMenu, title_fill_colour) == 100);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.x);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.y);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.border_lines);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.has_selected);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.selected);
    assert_field_type::<MuxViewMenu, _, MuxCellStyle>(|s| &raw const s.style);
    assert_field_type::<MuxViewMenu, _, MuxCellStyle>(|s| &raw const s.selected_style);
    assert_field_type::<MuxViewMenu, _, MuxCellStyle>(|s| &raw const s.border_style);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.title_span_count);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.title_text_len);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.title_link_len);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.row_count);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.title_range_count);
    assert_field_type::<MuxViewMenu, _, u32>(|s| &raw const s.title_has_fill);
    assert_field_type::<MuxViewMenu, _, i32>(|s| &raw const s.title_fill_colour);
};

/// One menu row header read by [`mux_view_menu_rows`].
///
/// [`mux_view_menu_rows`]: crate::mux_view_menu_rows
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewMenuRow {
    /// Bitmask of `MUX_MENU_ROW_*` flags.
    pub flags: u32,
    pub span_count: u32,
    /// Byte length for [`mux_view_menu_row_text`].
    ///
    /// [`mux_view_menu_row_text`]: crate::mux_view_menu_row_text
    pub text_len: u32,
    /// Byte length for [`mux_view_menu_row_links`].
    ///
    /// [`mux_view_menu_row_links`]: crate::mux_view_menu_row_links
    pub link_len: u32,
    pub style: MuxCellStyle,
    pub range_count: u32,
    /// `0` or `1`; when `0`, `fill_colour` is `0`.
    pub has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `has_fill == 1`.
    pub fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxViewMenuRow>() == 44);
    assert!(
        size_of::<MuxViewMenuRow>()
            == size_of::<u32>() * 6 + size_of::<i32>() + size_of::<MuxCellStyle>()
    );
    assert!(align_of::<MuxViewMenuRow>() == 4);
    assert!(offset_of!(MuxViewMenuRow, flags) == 0);
    assert!(offset_of!(MuxViewMenuRow, span_count) == 4);
    assert!(offset_of!(MuxViewMenuRow, text_len) == 8);
    assert!(offset_of!(MuxViewMenuRow, link_len) == 12);
    assert!(offset_of!(MuxViewMenuRow, style) == 16);
    assert!(offset_of!(MuxViewMenuRow, range_count) == 32);
    assert!(offset_of!(MuxViewMenuRow, has_fill) == 36);
    assert!(offset_of!(MuxViewMenuRow, fill_colour) == 40);
    assert_field_type::<MuxViewMenuRow, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxViewMenuRow, _, u32>(|s| &raw const s.span_count);
    assert_field_type::<MuxViewMenuRow, _, u32>(|s| &raw const s.text_len);
    assert_field_type::<MuxViewMenuRow, _, u32>(|s| &raw const s.link_len);
    assert_field_type::<MuxViewMenuRow, _, MuxCellStyle>(|s| &raw const s.style);
    assert_field_type::<MuxViewMenuRow, _, u32>(|s| &raw const s.range_count);
    assert_field_type::<MuxViewMenuRow, _, u32>(|s| &raw const s.has_fill);
    assert_field_type::<MuxViewMenuRow, _, i32>(|s| &raw const s.fill_colour);
};

/// Popup overlay header read by [`mux_view_popup_info`].
///
/// Positions and dimensions are in cells with a 0-based client origin.
///
/// [`mux_view_popup_info`]: crate::mux_view_popup_info
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewPopup {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// `MUX_MENU_BORDER_LINES_*` constant.
    pub border_lines: u32,
    pub style: MuxCellStyle,
    pub border_style: MuxCellStyle,
    pub title_span_count: u32,
    /// Byte length for [`mux_view_popup_title_text`].
    ///
    /// [`mux_view_popup_title_text`]: crate::mux_view_popup_title_text
    pub title_text_len: u32,
    /// Byte length for [`mux_view_popup_title_links`].
    ///
    /// [`mux_view_popup_title_links`]: crate::mux_view_popup_title_links
    pub title_link_len: u32,
    pub title_range_count: u32,
    /// `0` or `1`; when `0`, `title_fill_colour` is `0`.
    pub title_has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `title_has_fill == 1`.
    pub title_fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxViewPopup>() == 76);
    assert!(
        size_of::<MuxViewPopup>()
            == size_of::<u32>() * 10 + size_of::<i32>() + size_of::<[MuxCellStyle; 2]>()
    );
    assert!(align_of::<MuxViewPopup>() == 4);
    assert!(offset_of!(MuxViewPopup, x) == 0);
    assert!(offset_of!(MuxViewPopup, y) == 4);
    assert!(offset_of!(MuxViewPopup, width) == 8);
    assert!(offset_of!(MuxViewPopup, height) == 12);
    assert!(offset_of!(MuxViewPopup, border_lines) == 16);
    assert!(offset_of!(MuxViewPopup, style) == 20);
    assert!(offset_of!(MuxViewPopup, border_style) == 36);
    assert!(offset_of!(MuxViewPopup, title_span_count) == 52);
    assert!(offset_of!(MuxViewPopup, title_text_len) == 56);
    assert!(offset_of!(MuxViewPopup, title_link_len) == 60);
    assert!(offset_of!(MuxViewPopup, title_range_count) == 64);
    assert!(offset_of!(MuxViewPopup, title_has_fill) == 68);
    assert!(offset_of!(MuxViewPopup, title_fill_colour) == 72);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.x);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.y);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.border_lines);
    assert_field_type::<MuxViewPopup, _, MuxCellStyle>(|s| &raw const s.style);
    assert_field_type::<MuxViewPopup, _, MuxCellStyle>(|s| &raw const s.border_style);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.title_span_count);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.title_text_len);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.title_link_len);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.title_range_count);
    assert_field_type::<MuxViewPopup, _, u32>(|s| &raw const s.title_has_fill);
    assert_field_type::<MuxViewPopup, _, i32>(|s| &raw const s.title_fill_colour);
};

/// Summary of a built client view returned by [`mux_build_client_view`] and
/// [`mux_build_client_view_with_facts`].
///
/// Coordinates and dimensions are in cells with a 0-based client origin. Each
/// `has_*` flag is `0` or `1`, and its paired ID, index or coordinate is `0`
/// when `0`. Byte-length fields (`*_len`) give exact buffer sizes for the
/// paired `mux_view_*` readers.
///
/// [`mux_build_client_view`]: crate::mux_build_client_view
/// [`mux_build_client_view_with_facts`]:
///     crate::mux_build_client_view_with_facts
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxClientView {
    pub client_id: u32,
    pub client_width: u32,
    pub client_height: u32,
    pub has_session: u32,
    pub session_id: u32,
    pub has_window_index: u32,
    pub window_index: u32,
    pub has_window: u32,
    pub window_id: u32,
    pub window_width: u32,
    pub window_height: u32,
    pub viewport_x: u32,
    pub viewport_y: u32,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub has_status_row: u32,
    pub status_row: u32,
    pub status_lines: u32,
    pub window_row: u32,
    pub window_area_height: u32,
    /// `MUX_STATUS_POS_TOP` (`1`) or `MUX_STATUS_POS_BOTTOM` (`2`).
    pub status_position: u32,
    pub status_style: MuxCellStyle,
    /// `MUX_BORDER_STATUS_*` constant.
    pub border_status: u32,
    /// `MUX_BORDER_LINES_*` constant.
    pub border_lines: u32,
    /// `MUX_BORDER_INDICATORS_*` constant.
    pub border_indicators: u32,
    pub border_style: MuxCellStyle,
    pub active_border_style: MuxCellStyle,
    pub has_active_pane: u32,
    pub active_pane_id: u32,
    pub has_marked_pane: u32,
    pub marked_pane_id: u32,
    /// `MUX_STATUS_OVERRIDE_*` constant (`0` when no override is active).
    pub status_override_kind: u32,
    pub status_override_row: u32,
    pub status_override_x: u32,
    pub status_override_width: u32,
    pub status_override_style: MuxCellStyle,
    pub has_menu_overlay: u32,
    pub menu_client_id: u32,
    pub has_display_panes: u32,
    pub display_panes_pane_id: u32,
    pub display_panes_source_window: u32,
    pub display_panes_count: u32,
    pub display_panes_base_index: u32,
    pub pane_count: u32,
    pub run_count: u32,
    pub pane_status_count: u32,
    pub status_line_count: u32,
    pub override_span_count: u32,
    pub override_text_len: u32,
    pub override_link_len: u32,
    pub override_raw_text_len: u32,
    pub has_override_cursor_x: u32,
    pub override_cursor_x: u32,
    pub inside_fill: MuxFillCell,
    pub outside_fill: MuxFillCell,
    pub has_popup_overlay: u32,
    pub popup_client_id: u32,
    pub override_range_count: u32,
    pub override_has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `override_has_fill == 1`.
    pub override_fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxClientView>() == 384);
    assert!(
        size_of::<MuxClientView>()
            == size_of::<u32>() * 53
                + size_of::<i32>()
                + size_of::<MuxCellStyle>() * 4
                + size_of::<MuxFillCell>() * 2
    );
    assert!(align_of::<MuxClientView>() == 4);
    assert!(offset_of!(MuxClientView, client_id) == 0);
    assert!(offset_of!(MuxClientView, client_width) == 4);
    assert!(offset_of!(MuxClientView, client_height) == 8);
    assert!(offset_of!(MuxClientView, has_session) == 12);
    assert!(offset_of!(MuxClientView, session_id) == 16);
    assert!(offset_of!(MuxClientView, has_window_index) == 20);
    assert!(offset_of!(MuxClientView, window_index) == 24);
    assert!(offset_of!(MuxClientView, has_window) == 28);
    assert!(offset_of!(MuxClientView, window_id) == 32);
    assert!(offset_of!(MuxClientView, window_width) == 36);
    assert!(offset_of!(MuxClientView, window_height) == 40);
    assert!(offset_of!(MuxClientView, viewport_x) == 44);
    assert!(offset_of!(MuxClientView, viewport_y) == 48);
    assert!(offset_of!(MuxClientView, viewport_width) == 52);
    assert!(offset_of!(MuxClientView, viewport_height) == 56);
    assert!(offset_of!(MuxClientView, has_status_row) == 60);
    assert!(offset_of!(MuxClientView, status_row) == 64);
    assert!(offset_of!(MuxClientView, status_lines) == 68);
    assert!(offset_of!(MuxClientView, window_row) == 72);
    assert!(offset_of!(MuxClientView, window_area_height) == 76);
    assert!(offset_of!(MuxClientView, status_position) == 80);
    assert!(offset_of!(MuxClientView, status_style) == 84);
    assert!(offset_of!(MuxClientView, border_status) == 100);
    assert!(offset_of!(MuxClientView, border_lines) == 104);
    assert!(offset_of!(MuxClientView, border_indicators) == 108);
    assert!(offset_of!(MuxClientView, border_style) == 112);
    assert!(offset_of!(MuxClientView, active_border_style) == 128);
    assert!(offset_of!(MuxClientView, has_active_pane) == 144);
    assert!(offset_of!(MuxClientView, active_pane_id) == 148);
    assert!(offset_of!(MuxClientView, has_marked_pane) == 152);
    assert!(offset_of!(MuxClientView, marked_pane_id) == 156);
    assert!(offset_of!(MuxClientView, status_override_kind) == 160);
    assert!(offset_of!(MuxClientView, status_override_row) == 164);
    assert!(offset_of!(MuxClientView, status_override_x) == 168);
    assert!(offset_of!(MuxClientView, status_override_width) == 172);
    assert!(offset_of!(MuxClientView, status_override_style) == 176);
    assert!(offset_of!(MuxClientView, has_menu_overlay) == 192);
    assert!(offset_of!(MuxClientView, menu_client_id) == 196);
    assert!(offset_of!(MuxClientView, has_display_panes) == 200);
    assert!(offset_of!(MuxClientView, display_panes_pane_id) == 204);
    assert!(offset_of!(MuxClientView, display_panes_source_window) == 208);
    assert!(offset_of!(MuxClientView, display_panes_count) == 212);
    assert!(offset_of!(MuxClientView, display_panes_base_index) == 216);
    assert!(offset_of!(MuxClientView, pane_count) == 220);
    assert!(offset_of!(MuxClientView, run_count) == 224);
    assert!(offset_of!(MuxClientView, pane_status_count) == 228);
    assert!(offset_of!(MuxClientView, status_line_count) == 232);
    assert!(offset_of!(MuxClientView, override_span_count) == 236);
    assert!(offset_of!(MuxClientView, override_text_len) == 240);
    assert!(offset_of!(MuxClientView, override_link_len) == 244);
    assert!(offset_of!(MuxClientView, override_raw_text_len) == 248);
    assert!(offset_of!(MuxClientView, has_override_cursor_x) == 252);
    assert!(offset_of!(MuxClientView, override_cursor_x) == 256);
    assert!(offset_of!(MuxClientView, inside_fill) == 260);
    assert!(offset_of!(MuxClientView, outside_fill) == 312);
    assert!(offset_of!(MuxClientView, has_popup_overlay) == 364);
    assert!(offset_of!(MuxClientView, popup_client_id) == 368);
    assert!(offset_of!(MuxClientView, override_range_count) == 372);
    assert!(offset_of!(MuxClientView, override_has_fill) == 376);
    assert!(offset_of!(MuxClientView, override_fill_colour) == 380);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.client_id);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.client_width);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.client_height);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_session);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.session_id);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_window_index);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.window_index);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_window);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.window_id);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.window_width);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.window_height);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.viewport_x);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.viewport_y);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.viewport_width);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.viewport_height);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_status_row);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.status_row);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.status_lines);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.window_row);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.window_area_height);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.status_position);
    assert_field_type::<MuxClientView, _, MuxCellStyle>(|s| &raw const s.status_style);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.border_status);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.border_lines);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.border_indicators);
    assert_field_type::<MuxClientView, _, MuxCellStyle>(|s| &raw const s.border_style);
    assert_field_type::<MuxClientView, _, MuxCellStyle>(|s| &raw const s.active_border_style);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_active_pane);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.active_pane_id);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_marked_pane);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.marked_pane_id);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.status_override_kind);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.status_override_row);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.status_override_x);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.status_override_width);
    assert_field_type::<MuxClientView, _, MuxCellStyle>(|s| &raw const s.status_override_style);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_menu_overlay);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.menu_client_id);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_display_panes);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.display_panes_pane_id);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.display_panes_source_window);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.display_panes_count);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.display_panes_base_index);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.pane_count);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.run_count);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.pane_status_count);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.status_line_count);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.override_span_count);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.override_text_len);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.override_link_len);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.override_raw_text_len);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_override_cursor_x);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.override_cursor_x);
    assert_field_type::<MuxClientView, _, MuxFillCell>(|s| &raw const s.inside_fill);
    assert_field_type::<MuxClientView, _, MuxFillCell>(|s| &raw const s.outside_fill);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.has_popup_overlay);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.popup_client_id);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.override_range_count);
    assert_field_type::<MuxClientView, _, u32>(|s| &raw const s.override_has_fill);
    assert_field_type::<MuxClientView, _, i32>(|s| &raw const s.override_fill_colour);
};

/// Header for an active display-panes overlay read by
/// [`mux_view_display_panes_info`].
///
/// Dimensions are in cells.
///
/// [`mux_view_display_panes_info`]: crate::mux_view_display_panes_info
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewDisplayPanes {
    pub pane_id: u32,
    pub source_window: u32,
    pub pane_count: u32,
    pub base_index: u32,
    pub width: u32,
    pub height: u32,
    pub entry_count: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) for inactive pane numbers.
    pub colour: i32,
    /// Raw tmux colour (`MUX_COLOUR_*`) for the active pane number.
    pub active_colour: i32,
    pub border_style: MuxCellStyle,
}

const _: () = {
    assert!(size_of::<MuxViewDisplayPanes>() == 52);
    assert!(
        size_of::<MuxViewDisplayPanes>()
            == size_of::<u32>() * 7 + size_of::<i32>() * 2 + size_of::<MuxCellStyle>()
    );
    assert!(align_of::<MuxViewDisplayPanes>() == 4);
    assert!(offset_of!(MuxViewDisplayPanes, pane_id) == 0);
    assert!(offset_of!(MuxViewDisplayPanes, source_window) == 4);
    assert!(offset_of!(MuxViewDisplayPanes, pane_count) == 8);
    assert!(offset_of!(MuxViewDisplayPanes, base_index) == 12);
    assert!(offset_of!(MuxViewDisplayPanes, width) == 16);
    assert!(offset_of!(MuxViewDisplayPanes, height) == 20);
    assert!(offset_of!(MuxViewDisplayPanes, entry_count) == 24);
    assert!(offset_of!(MuxViewDisplayPanes, colour) == 28);
    assert!(offset_of!(MuxViewDisplayPanes, active_colour) == 32);
    assert!(offset_of!(MuxViewDisplayPanes, border_style) == 36);
    assert_field_type::<MuxViewDisplayPanes, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxViewDisplayPanes, _, u32>(|s| &raw const s.source_window);
    assert_field_type::<MuxViewDisplayPanes, _, u32>(|s| &raw const s.pane_count);
    assert_field_type::<MuxViewDisplayPanes, _, u32>(|s| &raw const s.base_index);
    assert_field_type::<MuxViewDisplayPanes, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxViewDisplayPanes, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxViewDisplayPanes, _, u32>(|s| &raw const s.entry_count);
    assert_field_type::<MuxViewDisplayPanes, _, i32>(|s| &raw const s.colour);
    assert_field_type::<MuxViewDisplayPanes, _, i32>(|s| &raw const s.active_colour);
    assert_field_type::<MuxViewDisplayPanes, _, MuxCellStyle>(|s| &raw const s.border_style);
};

/// One pane label entry in a display-panes overlay read by
/// [`mux_view_display_panes_entries`].
///
/// Coordinates and dimensions are in cells with a 0-based window origin.
///
/// [`mux_view_display_panes_entries`]: crate::mux_view_display_panes_entries
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxViewDisplayPaneEntry {
    pub pane_id: u32,
    pub number: u32,
    /// Selector ASCII byte when `MUX_DISPLAY_PANE_HAS_KEY` is set; `0`
    /// otherwise.
    pub key_byte: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// Bitmask of `MUX_DISPLAY_PANE_*` flags.
    pub flags: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`).
    pub colour: i32,
    pub style: MuxCellStyle,
    pub format_span_count: u32,
    /// Byte length for [`mux_view_display_panes_entry_format_text`].
    ///
    /// [`mux_view_display_panes_entry_format_text`]:
    ///     crate::mux_view_display_panes_entry_format_text
    pub format_text_len: u32,
    /// Byte length for [`mux_view_display_panes_entry_format_links`].
    ///
    /// [`mux_view_display_panes_entry_format_links`]:
    ///     crate::mux_view_display_panes_entry_format_links
    pub format_link_len: u32,
    pub format_range_count: u32,
    /// `0` or `1`; when `0`, `format_fill_colour` is `0`.
    pub format_has_fill: u32,
    /// Raw tmux colour (`MUX_COLOUR_*`) when `format_has_fill == 1`.
    pub format_fill_colour: i32,
}

const _: () = {
    assert!(size_of::<MuxViewDisplayPaneEntry>() == 76);
    assert!(
        size_of::<MuxViewDisplayPaneEntry>()
            == size_of::<u32>() * 13 + size_of::<i32>() * 2 + size_of::<MuxCellStyle>()
    );
    assert!(align_of::<MuxViewDisplayPaneEntry>() == 4);
    assert!(offset_of!(MuxViewDisplayPaneEntry, pane_id) == 0);
    assert!(offset_of!(MuxViewDisplayPaneEntry, number) == 4);
    assert!(offset_of!(MuxViewDisplayPaneEntry, key_byte) == 8);
    assert!(offset_of!(MuxViewDisplayPaneEntry, x) == 12);
    assert!(offset_of!(MuxViewDisplayPaneEntry, y) == 16);
    assert!(offset_of!(MuxViewDisplayPaneEntry, width) == 20);
    assert!(offset_of!(MuxViewDisplayPaneEntry, height) == 24);
    assert!(offset_of!(MuxViewDisplayPaneEntry, flags) == 28);
    assert!(offset_of!(MuxViewDisplayPaneEntry, colour) == 32);
    assert!(offset_of!(MuxViewDisplayPaneEntry, style) == 36);
    assert!(offset_of!(MuxViewDisplayPaneEntry, format_span_count) == 52);
    assert!(offset_of!(MuxViewDisplayPaneEntry, format_text_len) == 56);
    assert!(offset_of!(MuxViewDisplayPaneEntry, format_link_len) == 60);
    assert!(offset_of!(MuxViewDisplayPaneEntry, format_range_count) == 64);
    assert!(offset_of!(MuxViewDisplayPaneEntry, format_has_fill) == 68);
    assert!(offset_of!(MuxViewDisplayPaneEntry, format_fill_colour) == 72);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.pane_id);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.number);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.key_byte);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.x);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.y);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.width);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.height);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.flags);
    assert_field_type::<MuxViewDisplayPaneEntry, _, i32>(|s| &raw const s.colour);
    assert_field_type::<MuxViewDisplayPaneEntry, _, MuxCellStyle>(|s| &raw const s.style);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.format_span_count);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.format_text_len);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.format_link_len);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.format_range_count);
    assert_field_type::<MuxViewDisplayPaneEntry, _, u32>(|s| &raw const s.format_has_fill);
    assert_field_type::<MuxViewDisplayPaneEntry, _, i32>(|s| &raw const s.format_fill_colour);
};

pub(crate) fn encode_fill_cell(cell: FillCell) -> MuxFillCell {
    MuxFillCell {
        len: u32::from(cell.len),
        bytes: cell.bytes,
        style: encode_cell_style(cell.style),
    }
}

const fn encode_menu_border_lines(lines: MenuBorderLines) -> u32 {
    match lines {
        MenuBorderLines::Single => MENU_BORDER_LINES_SINGLE,
        MenuBorderLines::Double => MENU_BORDER_LINES_DOUBLE,
        MenuBorderLines::Heavy => MENU_BORDER_LINES_HEAVY,
        MenuBorderLines::Simple => MENU_BORDER_LINES_SIMPLE,
        MenuBorderLines::Rounded => MENU_BORDER_LINES_ROUNDED,
        MenuBorderLines::Padded => MENU_BORDER_LINES_PADDED,
        MenuBorderLines::None => MENU_BORDER_LINES_NONE,
    }
}

const fn encode_scrollbar_part(part: ScrollbarPartKind) -> u32 {
    match part {
        ScrollbarPartKind::Track => SCROLLBAR_PART_TRACK,
        ScrollbarPartKind::Slider => SCROLLBAR_PART_SLIDER,
        ScrollbarPartKind::Pad => SCROLLBAR_PART_PAD,
    }
}

pub(crate) const fn encode_cell_style(style: CellStyle) -> MuxCellStyle {
    MuxCellStyle {
        fg: style.fg.raw(),
        bg: style.bg.raw(),
        us: style.us.raw(),
        attrs: style.attrs.bits() as u32,
    }
}

const fn encode_status_position(pos: StatusPosition) -> u32 {
    match pos {
        StatusPosition::Top => STATUS_POS_TOP,
        StatusPosition::Bottom => STATUS_POS_BOTTOM,
    }
}

const fn encode_border_status(status: PaneBorderStatus) -> u32 {
    match status {
        PaneBorderStatus::Off => BORDER_STATUS_OFF,
        PaneBorderStatus::Top => BORDER_STATUS_TOP,
        PaneBorderStatus::Bottom => BORDER_STATUS_BOTTOM,
    }
}

const fn encode_border_lines(lines: PaneBorderLines) -> u32 {
    match lines {
        PaneBorderLines::Single => BORDER_LINES_SINGLE,
        PaneBorderLines::Double => BORDER_LINES_DOUBLE,
        PaneBorderLines::Heavy => BORDER_LINES_HEAVY,
        PaneBorderLines::Simple => BORDER_LINES_SIMPLE,
        PaneBorderLines::Number => BORDER_LINES_NUMBER,
        PaneBorderLines::Spaces => BORDER_LINES_SPACES,
        PaneBorderLines::None => BORDER_LINES_NONE,
    }
}

const fn encode_border_indicators(ind: PaneBorderIndicators) -> u32 {
    match ind {
        PaneBorderIndicators::Off => BORDER_INDICATORS_OFF,
        PaneBorderIndicators::Colour => BORDER_INDICATORS_COLOUR,
        PaneBorderIndicators::Arrows => BORDER_INDICATORS_ARROWS,
        PaneBorderIndicators::Both => BORDER_INDICATORS_BOTH,
    }
}

const fn encode_border_cell_type(cell_type: BorderCellType) -> u32 {
    match cell_type {
        BorderCellType::None => BORDER_CELL_NONE,
        BorderCellType::TopBottom => BORDER_CELL_TOP_BOTTOM,
        BorderCellType::LeftRight => BORDER_CELL_LEFT_RIGHT,
        BorderCellType::TopLeft => BORDER_CELL_TOP_LEFT,
        BorderCellType::TopRight => BORDER_CELL_TOP_RIGHT,
        BorderCellType::BottomLeft => BORDER_CELL_BOTTOM_LEFT,
        BorderCellType::BottomRight => BORDER_CELL_BOTTOM_RIGHT,
        BorderCellType::TopJoin => BORDER_CELL_TOP_JOIN,
        BorderCellType::BottomJoin => BORDER_CELL_BOTTOM_JOIN,
        BorderCellType::LeftJoin => BORDER_CELL_LEFT_JOIN,
        BorderCellType::RightJoin => BORDER_CELL_RIGHT_JOIN,
        BorderCellType::Join => BORDER_CELL_JOIN,
    }
}

const fn encode_arrow(arrow: Option<ArrowDirection>) -> u32 {
    match arrow {
        None => ARROW_NONE,
        Some(ArrowDirection::Left) => ARROW_LEFT,
        Some(ArrowDirection::Right) => ARROW_RIGHT,
        Some(ArrowDirection::Up) => ARROW_UP,
        Some(ArrowDirection::Down) => ARROW_DOWN,
    }
}

pub(crate) const fn encode_pane_mode(mode: Option<PaneModeKind>) -> u32 {
    match mode {
        None => PANE_MODE_NONE,
        Some(PaneModeKind::Copy) => PANE_MODE_COPY,
        Some(PaneModeKind::View) => PANE_MODE_VIEW,
        Some(PaneModeKind::Tree) => PANE_MODE_TREE,
        Some(PaneModeKind::Buffer) => PANE_MODE_BUFFER,
        Some(PaneModeKind::Client) => PANE_MODE_CLIENT,
        Some(PaneModeKind::Customize) => PANE_MODE_CUSTOMIZE,
        Some(PaneModeKind::Switch) => PANE_MODE_SWITCH,
        Some(PaneModeKind::DisplayPanes) => PANE_MODE_DISPLAY_PANES,
        Some(PaneModeKind::Clock) => PANE_MODE_CLOCK,
    }
}

const fn encode_span_kind(kind: SpanKind) -> u32 {
    match kind {
        SpanKind::Drawn => SPAN_DRAWN,
        SpanKind::Background => SPAN_BACKGROUND,
    }
}

pub(crate) fn encode_view_pane(pane: &ViewPane) -> MuxViewPane {
    let mut flags = 0_u32;
    if pane.active {
        flags |= VIEW_PANE_ACTIVE;
    }
    if pane.marked {
        flags |= VIEW_PANE_MARKED;
    }
    if pane.floating {
        flags |= VIEW_PANE_FLOATING;
    }
    if pane.mode.is_some() {
        flags |= VIEW_PANE_HAS_MODE;
    }
    MuxViewPane {
        pane_id: pane.pane.raw(),
        index: pane.index,
        x: pane.signed_x,
        y: pane.signed_y,
        width: pane.rect.width,
        height: pane.rect.height,
        z_order: pane.z_order,
        flags,
        border_lines: encode_border_lines(pane.border_lines),
        border_status: encode_border_status(pane.border_status),
        mode_kind: encode_pane_mode(pane.mode),
        border_style: encode_cell_style(pane.border_style),
        active_border_style: encode_cell_style(pane.active_border_style),
        scrollbar_style: encode_cell_style(pane.scrollbar_style),
    }
}

pub(crate) fn encode_view_run(run: &CellRun) -> MuxViewRun {
    let base = MuxViewRun {
        row: run.row,
        col: run.col,
        len: run.len,
        ..MuxViewRun::default()
    };
    match run.kind {
        RunKind::Pane {
            pane,
            pane_x,
            pane_y,
        } => MuxViewRun {
            kind: RUN_PANE,
            pane_id: pane.raw(),
            has_pane: 1,
            pane_x,
            pane_y,
            ..base
        },
        RunKind::Border(cell) => encode_border_run(base, cell),
        RunKind::PaneStatus {
            pane,
            offset,
            border_type,
            is_active,
            lines,
        } => MuxViewRun {
            kind: RUN_PANE_STATUS,
            pane_id: pane.raw(),
            has_pane: 1,
            pane_x: offset,
            border_type: encode_border_cell_type(border_type),
            border_lines: encode_border_lines(lines),
            flags: if is_active { RUN_FLAG_ACTIVE } else { 0 },
            ..base
        },
        RunKind::Scrollbar {
            pane,
            part,
            left,
            overlay,
        } => encode_scrollbar_run(base, pane.raw(), part, left, overlay),
        RunKind::Empty => MuxViewRun {
            kind: RUN_EMPTY,
            ..base
        },
        RunKind::Outside => MuxViewRun {
            kind: RUN_OUTSIDE,
            ..base
        },
    }
}

fn encode_border_run(base: MuxViewRun, cell: multiplexer_engine::BorderCell) -> MuxViewRun {
    let mut flags = 0_u32;
    if cell.is_active {
        flags |= RUN_FLAG_ACTIVE;
    }
    if cell.is_marked {
        flags |= RUN_FLAG_MARKED;
    }
    let (has_pane, pane_id) = match cell.pane {
        Some(p) => (1, p.raw()),
        None => (0, 0),
    };
    MuxViewRun {
        kind: RUN_BORDER,
        pane_id,
        has_pane,
        border_type: encode_border_cell_type(cell.cell_type),
        border_lines: encode_border_lines(cell.lines),
        arrow: encode_arrow(cell.arrow),
        flags,
        ..base
    }
}

fn encode_scrollbar_run(
    base: MuxViewRun,
    pane_id: u32,
    part: ScrollbarPartKind,
    left: bool,
    overlay: bool,
) -> MuxViewRun {
    let mut flags = 0_u32;
    if left {
        flags |= RUN_FLAG_SCROLLBAR_LEFT;
    }
    if overlay {
        flags |= RUN_FLAG_SCROLLBAR_OVERLAY;
    }
    MuxViewRun {
        kind: RUN_SCROLLBAR,
        pane_id,
        has_pane: 1,
        border_type: encode_scrollbar_part(part),
        flags,
        ..base
    }
}

pub(crate) fn encode_view_menu(menu: &MenuOverlay) -> Result<MuxViewMenu, Failure> {
    let title = encode_status_line_info(menu.title())?;
    let row_count = count_u32(menu.rows().len(), "menu row count")?;
    let (has_selected, selected) = opt_u32(menu.selected);
    Ok(MuxViewMenu {
        x: menu.x,
        y: menu.y,
        width: menu.width,
        height: menu.height,
        border_lines: encode_menu_border_lines(menu.border_lines),
        has_selected,
        selected,
        style: encode_cell_style(menu.style),
        selected_style: encode_cell_style(menu.selected_style),
        border_style: encode_cell_style(menu.border_style),
        title_span_count: title.span_count,
        title_text_len: title.text_len,
        title_link_len: title.link_len,
        row_count,
        title_range_count: title.range_count,
        title_has_fill: title.has_fill,
        title_fill_colour: title.fill_colour,
    })
}

pub(crate) fn encode_view_menu_row(row: &MenuOverlayRow) -> Result<MuxViewMenuRow, Failure> {
    let info = encode_status_line_info(row.draw())?;
    let mut flags = 0_u32;
    if row.is_separator {
        flags |= MENU_ROW_SEPARATOR;
    }
    if row.is_disabled {
        flags |= MENU_ROW_DISABLED;
    }
    if row.is_selected {
        flags |= MENU_ROW_SELECTED;
    }
    Ok(MuxViewMenuRow {
        flags,
        span_count: info.span_count,
        text_len: info.text_len,
        link_len: info.link_len,
        style: encode_cell_style(row.style),
        range_count: info.range_count,
        has_fill: info.has_fill,
        fill_colour: info.fill_colour,
    })
}

pub(crate) fn encode_view_popup(popup: &PopupOverlay) -> Result<MuxViewPopup, Failure> {
    let title = encode_status_line_info(popup.title())?;
    Ok(MuxViewPopup {
        x: popup.x,
        y: popup.y,
        width: popup.width,
        height: popup.height,
        border_lines: encode_menu_border_lines(popup.border_lines),
        style: encode_cell_style(popup.style),
        border_style: encode_cell_style(popup.border_style),
        title_span_count: title.span_count,
        title_text_len: title.text_len,
        title_link_len: title.link_len,
        title_range_count: title.range_count,
        title_has_fill: title.has_fill,
        title_fill_colour: title.fill_colour,
    })
}

pub(crate) fn encode_view_range(range: &ClickableRange) -> MuxViewRange {
    let mut user_name = MuxRangeName::default();
    let (target_kind, target_id) = match &range.target {
        RangeTarget::None => (RANGE_TARGET_NONE, 0),
        RangeTarget::Left => (RANGE_TARGET_LEFT, 0),
        RangeTarget::Right => (RANGE_TARGET_RIGHT, 0),
        RangeTarget::Pane(id) => (RANGE_TARGET_PANE, *id),
        RangeTarget::Window(id) => (RANGE_TARGET_WINDOW, *id),
        RangeTarget::Session(id) => (RANGE_TARGET_SESSION, *id),
        RangeTarget::User(name) => {
            let raw = name.as_bytes();
            let count = raw.len().min(RANGE_NAME_CAPACITY);
            user_name.bytes[..count].copy_from_slice(&raw[..count]);
            user_name.len = u32::try_from(count).expect("user range name fits in u32");
            (RANGE_TARGET_USER, 0)
        }
        RangeTarget::Control(byte) => (RANGE_TARGET_CONTROL, u32::from(*byte)),
    };
    MuxViewRange {
        start: range.start,
        end: range.end,
        target_kind,
        target_id,
        user_name,
    }
}

pub(crate) fn status_draw_totals(draw: &StatusDrawBuffer) -> Result<(u32, u32), Failure> {
    let mut text_len = 0_usize;
    let mut link_len = 0_usize;
    for span in draw.span_views() {
        text_len = text_len
            .checked_add(span.text.len())
            .ok_or_else(|| Failure::too_large("status line text overflows usize".to_owned()))?;
        if let Some(link) = span.link {
            link_len = link_len
                .checked_add(link.len())
                .ok_or_else(|| Failure::too_large("status line links overflow usize".to_owned()))?;
        }
    }
    let text = u32::try_from(text_len)
        .map_err(|_| Failure::too_large("status line text exceeds u32".to_owned()))?;
    let links = u32::try_from(link_len)
        .map_err(|_| Failure::too_large("status line links exceed u32".to_owned()))?;
    Ok((text, links))
}

pub(crate) fn encode_status_line_info(
    draw: &StatusDrawBuffer,
) -> Result<MuxViewStatusLine, Failure> {
    let (text_len, link_len) = status_draw_totals(draw)?;
    let span_count = u32::try_from(draw.spans().len())
        .map_err(|_| Failure::too_large("status span count exceeds u32".to_owned()))?;
    let range_count = u32::try_from(draw.ranges().len())
        .map_err(|_| Failure::too_large("status range count exceeds u32".to_owned()))?;
    let (has_fill, fill_colour) = match draw.fill() {
        Some(colour) => (1, colour.raw()),
        None => (0, 0),
    };
    Ok(MuxViewStatusLine {
        span_count,
        range_count,
        text_len,
        link_len,
        has_fill,
        fill_colour,
    })
}

pub(crate) fn encode_pane_status_info(view: &PaneStatusView) -> Result<MuxViewPaneStatus, Failure> {
    let draw = view.draw();
    let info = encode_status_line_info(draw)?;
    Ok(MuxViewPaneStatus {
        pane_id: view.pane.raw(),
        row: view.line.row,
        col: view.line.col,
        width: view.line.width,
        offset: view.line.offset,
        total_width: view.line.total_width,
        is_active: u32::from(view.is_active),
        span_count: info.span_count,
        range_count: info.range_count,
        text_len: info.text_len,
        link_len: info.link_len,
        has_fill: info.has_fill,
        fill_colour: info.fill_colour,
    })
}

pub(crate) fn encode_display_panes(dp: &DisplayPanesView) -> Result<MuxViewDisplayPanes, Failure> {
    let entry_count = count_u32(dp.entries().len(), "display-panes entry count")?;
    Ok(MuxViewDisplayPanes {
        pane_id: dp.pane.raw(),
        source_window: dp.source_window.raw(),
        pane_count: dp.pane_count,
        base_index: dp.base_index,
        width: dp.width,
        height: dp.height,
        entry_count,
        colour: dp.colour.raw(),
        active_colour: dp.active_colour.raw(),
        border_style: encode_cell_style(dp.border_style),
    })
}

pub(crate) fn encode_display_pane_entry(
    entry: &DisplayPaneEntry,
) -> Result<MuxViewDisplayPaneEntry, Failure> {
    let mut flags = 0_u32;
    if entry.active {
        flags |= DISPLAY_PANE_ACTIVE;
    }
    if entry.floating {
        flags |= DISPLAY_PANE_FLOATING;
    }
    let key_byte = match entry.key {
        Some(byte) => {
            flags |= DISPLAY_PANE_HAS_KEY;
            u32::from(byte)
        }
        None => 0,
    };
    let fmt = if entry.has_format() {
        flags |= DISPLAY_PANE_HAS_FORMAT;
        encode_status_line_info(entry.format_draw())?
    } else {
        MuxViewStatusLine::default()
    };
    Ok(MuxViewDisplayPaneEntry {
        pane_id: entry.pane.raw(),
        number: entry.number,
        key_byte,
        x: entry.rect.x,
        y: entry.rect.y,
        width: entry.rect.width,
        height: entry.rect.height,
        flags,
        colour: entry.colour.raw(),
        style: encode_cell_style(entry.style),
        format_span_count: fmt.span_count,
        format_text_len: fmt.text_len,
        format_link_len: fmt.link_len,
        format_range_count: fmt.range_count,
        format_has_fill: fmt.has_fill,
        format_fill_colour: fmt.fill_colour,
    })
}

pub(crate) fn fill_display_pane_entries(
    entries: &[DisplayPaneEntry],
    mut into: SliceOut<'_, MuxViewDisplayPaneEntry>,
) -> Result<(), Failure> {
    for entry in entries {
        let _ = encode_display_pane_entry(entry)?;
    }
    into.check_fit(entries.len())?;
    for (slot, entry) in into.room[..entries.len()].iter_mut().zip(entries.iter()) {
        slot.write(encode_display_pane_entry(entry)?);
    }
    into.len.write(entries.len());
    Ok(())
}

pub(crate) fn fill_pane_status_lines(
    lines: &[PaneStatusView],
    mut into: SliceOut<'_, MuxViewPaneStatus>,
) -> Result<(), Failure> {
    for line in lines {
        let _ = encode_pane_status_info(line)?;
    }
    into.check_fit(lines.len())?;
    for (slot, line) in into.room[..lines.len()].iter_mut().zip(lines.iter()) {
        slot.write(encode_pane_status_info(line)?);
    }
    into.len.write(lines.len());
    Ok(())
}

pub(crate) fn fill_view_menu_rows(
    rows: &[MenuOverlayRow],
    mut into: SliceOut<'_, MuxViewMenuRow>,
) -> Result<(), Failure> {
    for row in rows {
        let _ = encode_view_menu_row(row)?;
    }
    into.check_fit(rows.len())?;
    for (slot, row) in into.room[..rows.len()].iter_mut().zip(rows.iter()) {
        slot.write(encode_view_menu_row(row)?);
    }
    into.len.write(rows.len());
    Ok(())
}

pub(crate) fn fill_draw_spans(
    draw: &StatusDrawBuffer,
    mut into: SliceOut<'_, MuxViewSpan>,
) -> Result<(), Failure> {
    let _ = status_draw_totals(draw)?;
    let count = draw.spans().len();
    into.check_fit(count)?;
    let mut text_offset = 0_u32;
    let mut link_offset = 0_u32;
    let mut cursor = 0_usize;
    for span in draw.span_views() {
        let text_len = u32::try_from(span.text.len())
            .map_err(|_| Failure::too_large("span text exceeds u32".to_owned()))?;
        let (has_link, this_link_offset, link_len) = match span.link {
            Some(link) => {
                let len = u32::try_from(link.len())
                    .map_err(|_| Failure::too_large("span link exceeds u32".to_owned()))?;
                let offset = link_offset;
                link_offset = link_offset
                    .checked_add(len)
                    .ok_or_else(|| Failure::too_large("span link offset exceeds u32".to_owned()))?;
                (1, offset, len)
            }
            None => (0, 0, 0),
        };
        into.room[cursor].write(MuxViewSpan {
            col: span.col,
            width: span.width,
            text_offset,
            text_len,
            has_link,
            link_offset: this_link_offset,
            link_len,
            kind: encode_span_kind(span.kind),
            style: encode_cell_style(span.style),
        });
        text_offset = text_offset
            .checked_add(text_len)
            .ok_or_else(|| Failure::too_large("span text offset exceeds u32".to_owned()))?;
        cursor += 1;
    }
    assert_eq!(cursor, count);
    into.len.write(count);
    Ok(())
}

struct EncodedViewCounts {
    pane_count: u32,
    run_count: u32,
    pane_status_count: u32,
    status_line_count: u32,
    override_info: MuxViewStatusLine,
    override_raw_text_len: u32,
}

fn encode_view_counts(view: &ClientViewBuffer) -> Result<EncodedViewCounts, Failure> {
    let override_info = encode_status_line_info(view.override_draw())?;
    Ok(EncodedViewCounts {
        pane_count: count_u32(view.panes().len(), "view pane count")?,
        run_count: count_u32(view.window_view().runs().len(), "view run count")?,
        pane_status_count: count_u32(view.pane_status_lines().len(), "pane status count")?,
        status_line_count: count_u32(view.status_lines().len(), "status line count")?,
        override_info,
        override_raw_text_len: count_u32(view.override_text().len(), "override text length")?,
    })
}

pub(crate) const fn opt_u32(value: Option<u32>) -> (u32, u32) {
    match value {
        Some(v) => (1, v),
        None => (0, 0),
    }
}

fn fill_view_overlays_and_counts(
    view: &ClientViewBuffer,
    out: &mut MuxClientView,
) -> Result<(), Failure> {
    let (override_kind, override_row, override_x, override_width, override_style) =
        encode_status_override(view.status_override());
    let overlays = view.overlays();
    let (has_menu_overlay, menu_client_id) =
        opt_u32(overlays.menu_client.map(multiplexer_state::ClientId::raw));
    let (has_display_panes, dp_pane, dp_win, dp_count, dp_base) = match overlays.display_panes {
        Some(dp) => (
            1,
            dp.pane.raw(),
            dp.source_window.raw(),
            dp.pane_count,
            dp.base_index,
        ),
        None => (0, 0, 0, 0, 0),
    };
    let counts = encode_view_counts(view)?;
    out.status_override_kind = override_kind;
    out.status_override_row = override_row;
    out.status_override_x = override_x;
    out.status_override_width = override_width;
    out.status_override_style = override_style;
    out.has_menu_overlay = has_menu_overlay;
    out.menu_client_id = menu_client_id;
    out.has_display_panes = has_display_panes;
    out.display_panes_pane_id = dp_pane;
    out.display_panes_source_window = dp_win;
    out.display_panes_count = dp_count;
    out.display_panes_base_index = dp_base;
    out.pane_count = counts.pane_count;
    out.run_count = counts.run_count;
    out.pane_status_count = counts.pane_status_count;
    out.status_line_count = counts.status_line_count;
    out.override_span_count = counts.override_info.span_count;
    out.override_text_len = counts.override_info.text_len;
    out.override_link_len = counts.override_info.link_len;
    out.override_raw_text_len = counts.override_raw_text_len;
    out.override_range_count = counts.override_info.range_count;
    out.override_has_fill = counts.override_info.has_fill;
    out.override_fill_colour = counts.override_info.fill_colour;
    let (has_override_cursor_x, override_cursor_x) = opt_u32(view.override_cursor_x());
    out.has_override_cursor_x = has_override_cursor_x;
    out.override_cursor_x = override_cursor_x;
    out.inside_fill = encode_fill_cell(view.inside_fill());
    out.outside_fill = encode_fill_cell(view.outside_fill());
    let (has_popup_overlay, popup_client_id) =
        opt_u32(overlays.popup_client.map(multiplexer_state::ClientId::raw));
    out.has_popup_overlay = has_popup_overlay;
    out.popup_client_id = popup_client_id;
    Ok(())
}

pub(crate) fn encode_client_view(view: &ClientViewBuffer) -> Result<MuxClientView, Failure> {
    let (has_session, session_id) = opt_u32(view.session().map(multiplexer_state::SessionId::raw));
    let (has_window_index, window_index) = opt_u32(view.window_index());
    let (has_window, window_id) = opt_u32(view.window().map(multiplexer_state::WindowId::raw));
    let bar = view.status_bar();
    let (has_status_row, status_row) = opt_u32(bar.status_row);
    let (has_active_pane, active_pane_id) =
        opt_u32(view.active_pane().map(multiplexer_state::PaneId::raw));
    let (has_marked_pane, marked_pane_id) =
        opt_u32(view.marked_pane().map(multiplexer_state::PaneId::raw));
    let viewport = view.viewport();
    let opts = view.border_options();
    let mut out = MuxClientView {
        client_id: view.client().raw(),
        client_width: view.client_width(),
        client_height: view.client_height(),
        has_session,
        session_id,
        has_window_index,
        window_index,
        has_window,
        window_id,
        window_width: view.window_width(),
        window_height: view.window_height(),
        viewport_x: viewport.x,
        viewport_y: viewport.y,
        viewport_width: viewport.width,
        viewport_height: viewport.height,
        has_status_row,
        status_row,
        status_lines: bar.status_lines,
        window_row: bar.window_row,
        window_area_height: bar.window_height,
        status_position: encode_status_position(view.status_position()),
        status_style: encode_cell_style(view.status_style()),
        border_status: encode_border_status(opts.border_status),
        border_lines: encode_border_lines(opts.border_lines),
        border_indicators: encode_border_indicators(opts.border_indicators),
        border_style: encode_cell_style(view.border_style()),
        active_border_style: encode_cell_style(view.active_border_style()),
        has_active_pane,
        active_pane_id,
        has_marked_pane,
        marked_pane_id,
        ..MuxClientView::default()
    };
    fill_view_overlays_and_counts(view, &mut out)?;
    Ok(out)
}

const fn encode_status_override(over: StatusBarOverride) -> (u32, u32, u32, u32, MuxCellStyle) {
    match over {
        StatusBarOverride::None => (
            STATUS_OVERRIDE_NONE,
            0,
            0,
            0,
            encode_cell_style(CellStyle::DEFAULT),
        ),
        StatusBarOverride::Message {
            row,
            area_x,
            area_width,
            style,
        } => (
            STATUS_OVERRIDE_MESSAGE,
            row,
            area_x,
            area_width,
            encode_cell_style(style),
        ),
        StatusBarOverride::Prompt {
            row,
            area_x,
            area_width,
            style,
        } => (
            STATUS_OVERRIDE_PROMPT,
            row,
            area_x,
            area_width,
            encode_cell_style(style),
        ),
    }
}

pub(crate) fn count_u32(value: usize, name: &str) -> Result<u32, Failure> {
    u32::try_from(value).map_err(|_| Failure::too_large(format!("{name} exceeds u32")))
}
