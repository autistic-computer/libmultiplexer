use std::{error::Error, fmt, mem};

use multiplexer_layout::{PaneEntry, PaneKey, Rect, SplitAxis};

use crate::{VIEW_RUNS_MAX, ViewError, WINDOW_HEIGHT_MAX, WINDOW_PANES_MAX, WINDOW_WIDTH_MAX};

const MASK_L: u8 = 0x1;
const MASK_R: u8 = 0x2;
const MASK_U: u8 = 0x4;
const MASK_D: u8 = 0x8;
const ROW_INTERIORS_MAX: usize = (WINDOW_PANES_MAX as usize) * 2;

/// Placement of pane border status lines (`pane-border-status` in tmux).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PaneBorderStatus {
    /// No pane border status lines.
    #[default]
    Off,
    /// On each pane's top border (`y - 1`).
    Top,
    /// On each pane's bottom border (`y + height`).
    Bottom,
}

/// Character set for pane borders (`pane-border-lines` in tmux).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PaneBorderLines {
    /// Single-line box drawing characters.
    #[default]
    Single,
    /// Double-line box drawing characters.
    Double,
    /// Heavy box drawing characters.
    Heavy,
    /// Plain ASCII characters (`-`, `|`, `+`).
    Simple,
    /// Pane index digits.
    Number,
    /// Blank spaces.
    Spaces,
    /// Suppress borders, arrows and pane status lines on floating panes.
    None,
}

/// How pane borders mark the active pane (`pane-border-indicators` in tmux).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PaneBorderIndicators {
    /// Neither half-border colouring nor indicator arrows.
    Off,
    /// In a window with two tiled panes, split ownership of the shared border
    /// at the window midpoint so each half follows one pane.
    #[default]
    Colour,
    /// Mark border cells beside the active pane with [`ArrowDirection`]
    /// arrows.
    Arrows,
    /// Enable both half-border colouring and indicator arrows.
    Both,
}

/// Box-drawing junction shape for a border cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BorderCellType {
    /// Vertical line connecting top and bottom.
    TopBottom,
    /// Horizontal line connecting left and right.
    LeftRight,
    /// Top-left corner connecting right and down.
    TopLeft,
    /// Top-right corner connecting left and down.
    TopRight,
    /// Bottom-left corner connecting right and up.
    BottomLeft,
    /// Bottom-right corner connecting left and up.
    BottomRight,
    /// T-junction on a top edge connecting left, right and down.
    TopJoin,
    /// T-junction on a bottom edge connecting left, right and up.
    BottomJoin,
    /// T-junction on a left edge connecting up, down and right.
    LeftJoin,
    /// T-junction on a right edge connecting up, down and left.
    RightJoin,
    /// Four-way cross connecting all four sides.
    Join,
    /// Border cell with no connecting arms.
    None,
}

/// Direction an active-pane border arrow points, toward the active pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArrowDirection {
    Left,
    Right,
    Up,
    Down,
}

/// Draw attributes for one pane border cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BorderCell {
    pub cell_type: BorderCellType,
    /// Pane that owns this cell's style.
    ///
    /// In a two-pane split with colour indicators, ownership splits at the
    /// window midpoint. Otherwise an adjacent active pane wins, followed by
    /// the top, bottom, left and right adjacent panes in that order.
    pub pane: Option<PaneKey>,
    /// `true` when `pane` is the active pane.
    pub is_active: bool,
    /// `true` when any pane adjacent to this cell is the marked pane.
    pub is_marked: bool,
    /// Optional indicator arrow toward the active pane.
    ///
    /// Border cells with an arrow are never merged into longer runs.
    pub arrow: Option<ArrowDirection>,
    pub lines: PaneBorderLines,
}

const _: () = assert!(size_of::<BorderCell>() <= 16);

/// Which part of a pane scrollbar a cell belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollbarPartKind {
    /// Background track outside the slider thumb.
    Track,
    /// Movable slider thumb showing the current scroll position.
    Slider,
    /// Padding columns separating the track from the pane interior.
    Pad,
}

/// Scrollbar geometry attached to a [`ScenePane`].
///
/// When `width + pad` is `0`, no scrollbar cells are emitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SceneScrollbar {
    /// Width of the track and slider, in cells.
    pub width: u32,
    /// Padding columns between the pane interior and the track.
    pub pad: u32,
    /// First pane-relative row of the slider thumb.
    pub slider_y: u32,
    /// Height of the slider thumb, in rows.
    pub slider_h: u32,
    /// `true` for the left edge of the pane; `false` for the right edge.
    pub left: bool,
    /// `true` to draw inside the pane's edge columns; `false` to sit outside
    /// the pane rectangle and shift that side's border outward.
    pub overlay: bool,
}

/// One pane in a [`SceneWindowViewInput`].
///
/// Supports floating placement, explicit z-order, per-pane border settings and
/// scrollbars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScenePane {
    pub pane: PaneKey,
    /// Left column of the pane interior in window coordinates.
    ///
    /// May be negative only when `floating` is `true`, bounded in magnitude by
    /// [`WINDOW_WIDTH_MAX`].
    pub x: i32,
    /// Top row of the pane interior in window coordinates.
    ///
    /// May be negative only when `floating` is `true`, bounded in magnitude by
    /// [`WINDOW_HEIGHT_MAX`].
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Stacking order: smaller values sit closer to the front, with ties
    /// broken toward earlier entries in [`SceneWindowViewInput::panes`].
    pub z_order: u32,
    /// When `true`, the pane carves over lower panes and may omit borders with
    /// [`PaneBorderLines::None`].
    pub floating: bool,
    pub border_lines: PaneBorderLines,
    pub border_status: PaneBorderStatus,
    pub scrollbar: Option<SceneScrollbar>,
}

/// Inputs to [`build_scene_window_view`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneWindowViewInput<'src> {
    pub window_width: u32,
    pub window_height: u32,
    /// Visible slice of the window in window coordinates.
    pub viewport: Rect,
    pub panes: &'src [ScenePane],
    pub active: Option<PaneKey>,
    pub marked: Option<PaneKey>,
    /// Window-level border options; `border_indicators` applies window-wide
    /// while each [`ScenePane`] supplies its own `border_lines` and
    /// `border_status`.
    pub options: WindowViewOptions,
}

/// What one horizontal [`CellRun`] represents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunKind {
    /// Cells inside a pane, starting at pane-relative `(pane_x, pane_y)`.
    Pane {
        pane: PaneKey,
        pane_x: u32,
        pane_y: u32,
    },
    /// Identical adjacent pane border cells.
    ///
    /// Cells carrying an arrow are never merged, so an arrow run always has
    /// `len == 1`.
    Border(BorderCell),
    /// Cells of a pane's border status line, starting at column `offset`.
    ///
    /// `border_type` and `lines` describe the underlying border cell to draw
    /// past or behind the formatted status text.
    PaneStatus {
        pane: PaneKey,
        offset: u32,
        border_type: BorderCellType,
        is_active: bool,
        lines: PaneBorderLines,
    },
    /// Cells of a pane scrollbar (`Track`, `Slider` or `Pad`).
    Scrollbar {
        pane: PaneKey,
        part: ScrollbarPartKind,
        left: bool,
        overlay: bool,
    },
    /// Cells inside the window not covered by any pane, border, status line or
    /// scrollbar.
    Empty,
    /// Viewport cells past `window_width` or `window_height`.
    Outside,
}

/// One horizontal run of cells on a viewport row.
///
/// Window view builders emit runs in row-major, left-to-right order covering
/// every cell of the viewport with no gaps or overlaps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellRun {
    /// Zero-based row within the viewport.
    pub row: u32,
    /// Starting zero-based column within the viewport.
    pub col: u32,
    /// Number of cells in the run.
    pub len: u32,
    pub kind: RunKind,
}

/// Visible slice of one pane's border status line inside the viewport.
///
/// A pane status line begins two columns right of the pane's left edge
/// (`pane.x + 2`). Draw the pane's formatted border title with
/// [`draw_status_line`] at `total_width` columns, then display columns
/// `offset..offset + width` at `(row, col)`.
///
/// [`draw_status_line`]: crate::draw_status_line
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneStatusLine {
    pub pane: PaneKey,
    /// Zero-based viewport row.
    pub row: u32,
    /// Starting zero-based viewport column of the visible slice.
    pub col: u32,
    /// Width of the visible slice, in cells.
    pub width: u32,
    /// First status-line column shown at `col` (non-zero when clipped on the
    /// left by the viewport).
    pub offset: u32,
    /// Highest status-line column reached (`offset + width` when unoccluded on
    /// the right).
    pub total_width: u32,
}

/// Window-level border display options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WindowViewOptions {
    pub border_status: PaneBorderStatus,
    pub border_lines: PaneBorderLines,
    pub border_indicators: PaneBorderIndicators,
}

/// Inputs to [`build_window_view`] and [`compute_pane_status_lines`].
///
/// Earlier entries in `panes` sit closer to the front when borders or
/// rectangles overlap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowViewInput<'src> {
    pub window_width: u32,
    pub window_height: u32,
    /// Visible slice of the window in window coordinates.
    pub viewport: Rect,
    pub panes: &'src [PaneEntry],
    pub active: Option<PaneKey>,
    pub marked: Option<PaneKey>,
    pub options: WindowViewOptions,
}

/// One tiled pane paired with an explicit stacking rank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZOrderedPane {
    pub entry: PaneEntry,
    /// Smaller values sit closer to the front; ties break toward earlier
    /// entries in [`ZOrderedWindowViewInput::panes`].
    pub z_order: u32,
}

/// Inputs to [`build_window_view_z_ordered`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZOrderedWindowViewInput<'src> {
    pub window_width: u32,
    pub window_height: u32,
    /// Visible slice of the window in window coordinates.
    pub viewport: Rect,
    pub panes: &'src [ZOrderedPane],
    pub active: Option<PaneKey>,
    pub marked: Option<PaneKey>,
    pub options: WindowViewOptions,
}

/// Why [`WindowViewBuffer::try_with_capacity`] rejected its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewCapacityError {
    /// `viewport_width` exceeded [`WINDOW_WIDTH_MAX`].
    WidthTooLarge { width: u32, max: u32 },
    /// `runs_capacity` exceeded [`VIEW_RUNS_MAX`].
    TooManyRuns { count: u32, max: u32 },
    /// `panes_capacity` exceeded [`WINDOW_PANES_MAX`].
    TooManyPanes { count: u32, max: u32 },
    /// Reserving one of the internal buffers failed.
    AllocationFailed,
}

impl fmt::Display for ViewCapacityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WidthTooLarge { width, max } => {
                write!(f, "viewport width {width} exceeds maximum {max}")
            }
            Self::TooManyRuns { count, max } => {
                write!(f, "run capacity {count} exceeds maximum {max}")
            }
            Self::TooManyPanes { count, max } => {
                write!(f, "pane capacity {count} exceeds maximum {max}")
            }
            Self::AllocationFailed => f.write_str("buffer allocation failed"),
        }
    }
}

impl Error for ViewCapacityError {}

#[derive(Clone, Copy, Debug)]
struct ViewParams {
    window_width: u32,
    window_height: u32,
    viewport: Rect,
    active: Option<PaneKey>,
    marked: Option<PaneKey>,
    options: WindowViewOptions,
}

#[derive(Clone, Copy, Debug)]
enum BuildCell {
    Border {
        top_wp: Option<PaneKey>,
        bottom_wp: Option<PaneKey>,
        left_wp: Option<PaneKey>,
        right_wp: Option<PaneKey>,
        style_wp: Option<PaneKey>,
        top_lines: PaneBorderLines,
        bottom_lines: PaneBorderLines,
        left_lines: PaneBorderLines,
        right_lines: PaneBorderLines,
        style_lines: Option<PaneBorderLines>,
        cell_mask: u8,
        is_arrow: bool,
    },
    PaneStatus {
        pane: PaneKey,
        offset: u32,
        cell_type: BorderCellType,
        lines: PaneBorderLines,
    },
    Scrollbar {
        pane: PaneKey,
        part: ScrollbarPartKind,
        left: bool,
        overlay: bool,
    },
}

#[derive(Clone, Copy, Debug)]
struct StampedCell {
    stamp: u32,
    cell: BuildCell,
}

impl Default for StampedCell {
    fn default() -> Self {
        Self {
            stamp: 0,
            cell: BuildCell::Border {
                top_wp: None,
                bottom_wp: None,
                left_wp: None,
                right_wp: None,
                style_wp: None,
                top_lines: PaneBorderLines::Single,
                bottom_lines: PaneBorderLines::Single,
                left_lines: PaneBorderLines::Single,
                right_lines: PaneBorderLines::Single,
                style_lines: None,
                cell_mask: 0,
                is_arrow: false,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct PreparedPane {
    pane: PaneKey,
    z_order: u32,
    orig_index: u32,
    floating: bool,
    skip_borders: bool,
    border_lines: PaneBorderLines,
    rect_x: i64,
    rect_y: i64,
    rect_right: i64,
    rect_bottom: i64,
    inside_col_start: u32,
    inside_col_end: u32,
    inside_pane_x: u32,
    left: i64,
    right: i64,
    top: i64,
    bottom: i64,
    mark_top: bool,
    mark_bottom: bool,
    left_col: Option<u32>,
    right_col: Option<u32>,
    horiz_col_start: u32,
    horiz_col_end: u32,
    horiz_wx_start: i64,
    status_wy: Option<i64>,
    status_col_start: u32,
    status_col_end: u32,
    status_offset_start: u32,
    arrow_horiz_col: Option<u32>,
    arrow_row: Option<i64>,
    arrow_left_col: Option<u32>,
    arrow_right_col: Option<u32>,
    sb_col_start: u32,
    sb_col_end: u32,
    sb_width: u32,
    sb_pad: u32,
    sb_slider_y: u32,
    sb_slider_h: u32,
    sb_left: bool,
    sb_overlay: bool,
}

#[derive(Clone, Copy, Debug)]
struct InteriorSpan {
    col_start: u32,
    col_end: u32,
    pane: PaneKey,
    pane_x: u32,
    pane_y: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HorizontalOwner {
    Top,
    Bottom,
    Neither,
}

/// Reusable scratch and output buffer for window view builders.
///
/// Pass the same buffer across frames to [`build_window_view`],
/// [`build_window_view_z_ordered`] or [`build_scene_window_view`]. Once warmed
/// for a viewport width, run count and pane count (or pre-sized with
/// [`Self::try_with_capacity`]), repeated rebuilds of the same or smaller size
/// perform zero heap allocations.
#[derive(Clone, Debug, Default)]
pub struct WindowViewBuffer {
    row_cells: Vec<StampedCell>,
    row_stamp: u32,
    prepared: Vec<PreparedPane>,
    row_interiors: Vec<InteriorSpan>,
    row_interiors_scratch: Vec<InteriorSpan>,
    runs: Vec<CellRun>,
    pane_status_lines: Vec<PaneStatusLine>,
}

impl WindowViewBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Allocates a buffer with exact capacities for `viewport_width` scanline
    /// cells, `runs_capacity` cell runs and `panes_capacity` panes.
    ///
    /// # Errors
    ///
    /// Returns [`ViewCapacityError`] if any capacity exceeds
    /// [`WINDOW_WIDTH_MAX`], [`VIEW_RUNS_MAX`] or [`WINDOW_PANES_MAX`], or if
    /// reserving memory fails.
    pub fn try_with_capacity(
        viewport_width: u32,
        runs_capacity: u32,
        panes_capacity: u32,
    ) -> Result<Self, ViewCapacityError> {
        if viewport_width > WINDOW_WIDTH_MAX {
            return Err(ViewCapacityError::WidthTooLarge {
                width: viewport_width,
                max: WINDOW_WIDTH_MAX,
            });
        }
        if runs_capacity > VIEW_RUNS_MAX {
            return Err(ViewCapacityError::TooManyRuns {
                count: runs_capacity,
                max: VIEW_RUNS_MAX,
            });
        }
        if panes_capacity > WINDOW_PANES_MAX {
            return Err(ViewCapacityError::TooManyPanes {
                count: panes_capacity,
                max: WINDOW_PANES_MAX,
            });
        }
        let mut row_cells = Vec::new();
        row_cells
            .try_reserve_exact(viewport_width as usize)
            .map_err(|_| ViewCapacityError::AllocationFailed)?;
        let mut runs = Vec::new();
        runs.try_reserve_exact(runs_capacity as usize)
            .map_err(|_| ViewCapacityError::AllocationFailed)?;
        let mut pane_status_lines = Vec::new();
        pane_status_lines
            .try_reserve_exact(panes_capacity as usize)
            .map_err(|_| ViewCapacityError::AllocationFailed)?;
        let mut prepared = Vec::new();
        prepared
            .try_reserve_exact(panes_capacity as usize)
            .map_err(|_| ViewCapacityError::AllocationFailed)?;
        let mut row_interiors = Vec::new();
        row_interiors
            .try_reserve_exact(panes_capacity as usize)
            .map_err(|_| ViewCapacityError::AllocationFailed)?;
        let mut row_interiors_scratch = Vec::new();
        row_interiors_scratch
            .try_reserve_exact(panes_capacity as usize)
            .map_err(|_| ViewCapacityError::AllocationFailed)?;
        Ok(Self {
            row_cells,
            row_stamp: 0,
            prepared,
            row_interiors,
            row_interiors_scratch,
            runs,
            pane_status_lines,
        })
    }

    /// Allocates a buffer with capacities clamped to [`WINDOW_WIDTH_MAX`],
    /// [`VIEW_RUNS_MAX`] and [`WINDOW_PANES_MAX`].
    ///
    /// Falls back to an empty buffer if reservation fails.
    pub fn with_capacity(viewport_width: u32, runs_capacity: u32, panes_capacity: u32) -> Self {
        let width = viewport_width.min(WINDOW_WIDTH_MAX);
        let runs = runs_capacity.min(VIEW_RUNS_MAX);
        let panes = panes_capacity.min(WINDOW_PANES_MAX);
        match Self::try_with_capacity(width, runs, panes) {
            Ok(buffer) => buffer,
            Err(_) => Self::new(),
        }
    }

    /// Empties runs, pane status lines and scratch lists while keeping
    /// allocated capacity for reuse.
    pub fn clear(&mut self) {
        self.runs.clear();
        self.pane_status_lines.clear();
        self.prepared.clear();
        self.row_interiors.clear();
        self.row_interiors_scratch.clear();
    }

    /// Returns the horizontal [`CellRun`] entries of the last built view in
    /// row-major order.
    pub fn runs(&self) -> &[CellRun] {
        &self.runs
    }

    /// Returns the visible [`PaneStatusLine`] entries collected by the last
    /// built view.
    pub fn pane_status_lines(&self) -> &[PaneStatusLine] {
        &self.pane_status_lines
    }
}

/// Build a viewport [`Rect`] for a client window area at `(offset_x,
/// offset_y)`.
pub fn viewport_for_client(
    client_width: u32,
    client_window_height: u32,
    offset_x: u32,
    offset_y: u32,
) -> Rect {
    Rect {
        x: offset_x,
        y: offset_y,
        width: client_width,
        height: client_window_height,
    }
}

/// Build row-major cell runs and pane status lines for a tiled window.
///
/// Earlier entries in `input.panes` sit closer to the front. When there are
/// exactly two panes and colour indicators are on, ownership of their shared
/// border splits at the window midpoint. A zero-width or zero-height viewport
/// produces an empty buffer.
///
/// # Example
///
/// ```
/// use multiplexer_layout::{PaneEntry, PaneKey, Rect};
/// use multiplexer_view::{
///     ArrowDirection, BorderCellType, PaneBorderIndicators, PaneBorderLines,
///     PaneBorderStatus, RunKind, WindowViewBuffer, WindowViewInput,
///     WindowViewOptions, build_window_view, viewport_for_client,
/// };
///
/// let panes = [
///     PaneEntry {
///         pane: PaneKey::new(0),
///         rect: Rect { x: 0, y: 1, width: 9, height: 5 },
///     },
///     PaneEntry {
///         pane: PaneKey::new(1),
///         rect: Rect { x: 10, y: 1, width: 10, height: 5 },
///     },
/// ];
/// let mut buf = WindowViewBuffer::new();
/// build_window_view(
///     &WindowViewInput {
///         window_width: 20,
///         window_height: 6,
///         viewport: viewport_for_client(20, 6, 0, 0),
///         panes: &panes,
///         active: Some(PaneKey::new(1)),
///         marked: None,
///         options: WindowViewOptions {
///             border_status: PaneBorderStatus::Top,
///             border_lines: PaneBorderLines::Single,
///             border_indicators: PaneBorderIndicators::Both,
///         },
///     },
///     &mut buf,
/// )?;
///
/// assert_eq!(buf.pane_status_lines().len(), 2);
/// let arrow = buf
///     .runs()
///     .iter()
///     .find(|run| run.row == 2 && run.col == 9)
///     .unwrap();
/// match &arrow.kind {
///     RunKind::Border(cell) => {
///         assert_eq!(cell.cell_type, BorderCellType::TopBottom);
///         assert_eq!(cell.arrow, Some(ArrowDirection::Right));
///     }
///     other => panic!("expected border, got {other:?}"),
/// }
/// # Ok::<(), multiplexer_view::ViewError>(())
/// ```
///
/// # Errors
///
/// Returns [`ViewError`] and leaves `buffer` empty when window or viewport
/// dimensions exceed [`WINDOW_WIDTH_MAX`] or [`WINDOW_HEIGHT_MAX`],
/// `input.panes` exceeds [`WINDOW_PANES_MAX`], any pane rectangle is invalid,
/// or output runs exceed [`VIEW_RUNS_MAX`].
pub fn build_window_view(
    input: &WindowViewInput<'_>,
    buffer: &mut WindowViewBuffer,
) -> Result<(), ViewError> {
    buffer.clear();
    let params = ViewParams {
        window_width: input.window_width,
        window_height: input.window_height,
        viewport: input.viewport,
        active: input.active,
        marked: input.marked,
        options: input.options,
    };
    validate_view_dimensions(params, input.panes.len())?;
    for entry in input.panes {
        validate_pane_rect(*entry)?;
    }
    if params.viewport.width == 0 || params.viewport.height == 0 {
        return Ok(());
    }
    for (idx, entry) in input.panes.iter().enumerate().rev() {
        let order = u32::try_from(idx).expect("validated pane index fits in u32");
        let scene_pane = scene_pane_from_entry(*entry, order, params.options);
        buffer
            .prepared
            .push(prepare_pane(params, scene_pane, order));
    }
    let two_pane_axis = match input.panes {
        [first, second] => detect_two_pane_axis(*first, *second, params.options.border_indicators),
        _ => None,
    };
    if let Err(err) = build_prepared_rows(params, two_pane_axis, buffer) {
        buffer.clear();
        return Err(err);
    }
    Ok(())
}

/// Same as [`build_window_view`], ordered by [`ZOrderedPane::z_order`].
///
/// Smaller `z_order` values sit closer to the front, with ties broken toward
/// earlier entries in `input.panes`.
///
/// # Errors
///
/// Returns [`ViewError`] and leaves `buffer` empty under the same conditions
/// as [`build_window_view`].
pub fn build_window_view_z_ordered(
    input: &ZOrderedWindowViewInput<'_>,
    buffer: &mut WindowViewBuffer,
) -> Result<(), ViewError> {
    buffer.clear();
    let params = ViewParams {
        window_width: input.window_width,
        window_height: input.window_height,
        viewport: input.viewport,
        active: input.active,
        marked: input.marked,
        options: input.options,
    };
    validate_view_dimensions(params, input.panes.len())?;
    for pane in input.panes {
        validate_pane_rect(pane.entry)?;
    }
    if params.viewport.width == 0 || params.viewport.height == 0 {
        return Ok(());
    }
    for (idx, pane) in input.panes.iter().enumerate() {
        let orig_index = u32::try_from(idx).expect("validated pane index fits in u32");
        let scene_pane = scene_pane_from_entry(pane.entry, pane.z_order, params.options);
        buffer
            .prepared
            .push(prepare_pane(params, scene_pane, orig_index));
    }
    crate::small_sort::sort_unstable_by(&mut buffer.prepared, |a, b| {
        b.z_order
            .cmp(&a.z_order)
            .then_with(|| b.orig_index.cmp(&a.orig_index))
    });
    let two_pane_axis = match input.panes {
        [first, second] => {
            detect_two_pane_axis(first.entry, second.entry, params.options.border_indicators)
        }
        _ => None,
    };
    if let Err(err) = build_prepared_rows(params, two_pane_axis, buffer) {
        buffer.clear();
        return Err(err);
    }
    Ok(())
}

/// Build a window view with floating panes, per-pane borders and scrollbars.
///
/// Panes are stacked by [`ScenePane::z_order`] (smaller values closer to the
/// front, ties broken toward earlier entries in `input.panes`). Floating panes
/// carve over lower panes, accept negative origins up to [`WINDOW_WIDTH_MAX`]
/// and [`WINDOW_HEIGHT_MAX`] in magnitude, and omit borders and status lines
/// when `border_lines` is [`PaneBorderLines::None`]. Two-pane half-border
/// colouring considers only non-floating panes.
///
/// # Example
///
/// ```
/// use multiplexer_layout::PaneKey;
/// use multiplexer_view::{
///     PaneBorderLines, PaneBorderStatus, RunKind, ScenePane, SceneScrollbar,
///     SceneWindowViewInput, ScrollbarPartKind, WindowViewBuffer,
///     WindowViewOptions, build_scene_window_view, viewport_for_client,
/// };
///
/// let panes = [ScenePane {
///     pane: PaneKey::new(0),
///     x: 0,
///     y: 0,
///     width: 10,
///     height: 4,
///     z_order: 0,
///     floating: false,
///     border_lines: PaneBorderLines::Single,
///     border_status: PaneBorderStatus::Off,
///     scrollbar: Some(SceneScrollbar {
///         width: 1,
///         pad: 1,
///         slider_y: 0,
///         slider_h: 2,
///         left: false,
///         overlay: true,
///     }),
/// }];
/// let mut buf = WindowViewBuffer::new();
/// build_scene_window_view(
///     &SceneWindowViewInput {
///         window_width: 10,
///         window_height: 4,
///         viewport: viewport_for_client(10, 4, 0, 0),
///         panes: &panes,
///         active: Some(PaneKey::new(0)),
///         marked: None,
///         options: WindowViewOptions::default(),
///     },
///     &mut buf,
/// )?;
///
/// let slider = buf
///     .runs()
///     .iter()
///     .find(|run| run.row == 0 && run.col == 9)
///     .unwrap();
/// assert_eq!(
///     slider.kind,
///     RunKind::Scrollbar {
///         pane: PaneKey::new(0),
///         part: ScrollbarPartKind::Slider,
///         left: false,
///         overlay: true,
///     }
/// );
/// # Ok::<(), multiplexer_view::ViewError>(())
/// ```
///
/// # Errors
///
/// Returns [`ViewError`] and leaves `buffer` empty under the same conditions
/// as [`build_window_view`], or when a floating pane's origin exceeds
/// [`WINDOW_WIDTH_MAX`] or [`WINDOW_HEIGHT_MAX`] in magnitude.
pub fn build_scene_window_view(
    input: &SceneWindowViewInput<'_>,
    buffer: &mut WindowViewBuffer,
) -> Result<(), ViewError> {
    buffer.clear();
    let params = ViewParams {
        window_width: input.window_width,
        window_height: input.window_height,
        viewport: input.viewport,
        active: input.active,
        marked: input.marked,
        options: input.options,
    };
    validate_view_dimensions(params, input.panes.len())?;
    for pane in input.panes {
        validate_scene_pane(*pane)?;
    }
    if params.viewport.width == 0 || params.viewport.height == 0 {
        return Ok(());
    }
    for (idx, pane) in input.panes.iter().enumerate() {
        let orig_index = u32::try_from(idx).expect("validated pane index fits in u32");
        buffer
            .prepared
            .push(prepare_pane(params, *pane, orig_index));
    }
    crate::small_sort::sort_unstable_by(&mut buffer.prepared, |a, b| {
        b.z_order
            .cmp(&a.z_order)
            .then_with(|| b.orig_index.cmp(&a.orig_index))
    });
    let two_pane_axis = detect_two_pane_axis_scene(input.panes, params.options.border_indicators);
    if let Err(err) = build_prepared_rows(params, two_pane_axis, buffer) {
        buffer.clear();
        return Err(err);
    }
    Ok(())
}

fn scene_pane_from_entry(entry: PaneEntry, z_order: u32, options: WindowViewOptions) -> ScenePane {
    ScenePane {
        pane: entry.pane,
        x: i32::try_from(entry.rect.x).expect("validated pane x fits in i32"),
        y: i32::try_from(entry.rect.y).expect("validated pane y fits in i32"),
        width: entry.rect.width,
        height: entry.rect.height,
        z_order,
        floating: false,
        border_lines: options.border_lines,
        border_status: options.border_status,
        scrollbar: None,
    }
}

/// Compute visible [`PaneStatusLine`] slices without building cell runs.
///
/// Clears `out` before writing. Unlike [`build_window_view`], this computes
/// each pane's status slice directly from its rectangle and does not clip for
/// occlusion by overlapping panes.
///
/// # Errors
///
/// Returns [`ViewError`] and leaves `out` empty when window or viewport
/// dimensions exceed [`WINDOW_WIDTH_MAX`] or [`WINDOW_HEIGHT_MAX`],
/// `input.panes` exceeds [`WINDOW_PANES_MAX`], or any pane rectangle is
/// invalid.
pub fn compute_pane_status_lines(
    input: &WindowViewInput<'_>,
    out: &mut Vec<PaneStatusLine>,
) -> Result<(), ViewError> {
    out.clear();
    let params = ViewParams {
        window_width: input.window_width,
        window_height: input.window_height,
        viewport: input.viewport,
        active: input.active,
        marked: input.marked,
        options: input.options,
    };
    validate_view_dimensions(params, input.panes.len())?;
    for entry in input.panes {
        validate_pane_rect(*entry)?;
    }
    if input.options.border_status == PaneBorderStatus::Off
        || input.viewport.width == 0
        || input.viewport.height == 0
    {
        return Ok(());
    }
    let vp_left = i64::from(input.viewport.x);
    let vp_top = i64::from(input.viewport.y);
    let vp_right = vp_left + i64::from(input.viewport.width);
    let vp_bottom = vp_top + i64::from(input.viewport.height);
    let win_w = i64::from(input.window_width);
    let win_h = i64::from(input.window_height);

    for entry in input.panes {
        let wy = match input.options.border_status {
            PaneBorderStatus::Off => continue,
            PaneBorderStatus::Top => i64::from(entry.rect.y) - 1,
            PaneBorderStatus::Bottom => i64::from(entry.rect.y) + i64::from(entry.rect.height),
        };
        if wy < 0 || wy > win_h || wy < vp_top || wy >= vp_bottom {
            continue;
        }
        let sx = i64::from(entry.rect.x) + 2;
        let ex = i64::from(entry.rect.x) + i64::from(entry.rect.width) - 1;
        if sx > ex {
            continue;
        }
        let vis_start = sx.max(vp_left).max(0);
        let vis_end = ex.min(vp_right - 1).min(win_w);
        if vis_start > vis_end {
            continue;
        }
        let row = u32::try_from(wy - vp_top).expect("row fits in u32");
        let col = u32::try_from(vis_start - vp_left).expect("col fits in u32");
        let width = u32::try_from(vis_end - vis_start + 1).expect("width fits in u32");
        let offset = u32::try_from(vis_start - sx).expect("offset fits in u32");
        out.push(PaneStatusLine {
            pane: entry.pane,
            row,
            col,
            width,
            offset,
            total_width: offset.saturating_add(width),
        });
    }
    Ok(())
}

fn validate_view_dimensions(params: ViewParams, pane_count: usize) -> Result<(), ViewError> {
    if params.window_width > WINDOW_WIDTH_MAX {
        return Err(ViewError::WidthTooLarge {
            width: params.window_width,
            max: WINDOW_WIDTH_MAX,
        });
    }
    if params.window_height > WINDOW_HEIGHT_MAX {
        return Err(ViewError::HeightTooLarge {
            height: params.window_height,
            max: WINDOW_HEIGHT_MAX,
        });
    }
    if params.viewport.width > WINDOW_WIDTH_MAX {
        return Err(ViewError::WidthTooLarge {
            width: params.viewport.width,
            max: WINDOW_WIDTH_MAX,
        });
    }
    if params.viewport.height > WINDOW_HEIGHT_MAX {
        return Err(ViewError::HeightTooLarge {
            height: params.viewport.height,
            max: WINDOW_HEIGHT_MAX,
        });
    }
    if pane_count > WINDOW_PANES_MAX as usize {
        return Err(ViewError::TooManyPanes {
            count: u32::try_from(pane_count).unwrap_or(u32::MAX),
            max: WINDOW_PANES_MAX,
        });
    }
    Ok(())
}

fn validate_pane_rect(entry: PaneEntry) -> Result<(), ViewError> {
    let right_ok = entry
        .rect
        .x
        .checked_add(entry.rect.width)
        .is_some_and(|right| right <= WINDOW_WIDTH_MAX);
    let bottom_ok = entry
        .rect
        .y
        .checked_add(entry.rect.height)
        .is_some_and(|bottom| bottom <= WINDOW_HEIGHT_MAX);
    if entry.rect.width == 0 || entry.rect.height == 0 || !right_ok || !bottom_ok {
        return Err(ViewError::InvalidPaneRect { pane: entry.pane });
    }
    Ok(())
}

fn validate_scene_pane(pane: ScenePane) -> Result<(), ViewError> {
    if pane.width == 0
        || pane.height == 0
        || pane.width > WINDOW_WIDTH_MAX
        || pane.height > WINDOW_HEIGHT_MAX
    {
        return Err(ViewError::InvalidPaneRect { pane: pane.pane });
    }
    if pane.floating {
        if pane.x.unsigned_abs() > WINDOW_WIDTH_MAX || pane.y.unsigned_abs() > WINDOW_HEIGHT_MAX {
            return Err(ViewError::InvalidPaneRect { pane: pane.pane });
        }
        return Ok(());
    }
    if pane.x < 0 || pane.y < 0 {
        return Err(ViewError::InvalidPaneRect { pane: pane.pane });
    }
    let right = i64::from(pane.x) + i64::from(pane.width);
    let bottom = i64::from(pane.y) + i64::from(pane.height);
    if right > i64::from(WINDOW_WIDTH_MAX) || bottom > i64::from(WINDOW_HEIGHT_MAX) {
        return Err(ViewError::InvalidPaneRect { pane: pane.pane });
    }
    Ok(())
}

fn detect_two_pane_axis(
    first: PaneEntry,
    second: PaneEntry,
    indicators: PaneBorderIndicators,
) -> Option<SplitAxis> {
    detect_two_pane_axis_coords(
        (
            i64::from(first.rect.x),
            i64::from(first.rect.y),
            i64::from(first.rect.width),
            i64::from(first.rect.height),
        ),
        (
            i64::from(second.rect.x),
            i64::from(second.rect.y),
            i64::from(second.rect.width),
            i64::from(second.rect.height),
        ),
        indicators,
    )
}

fn detect_two_pane_axis_scene(
    panes: &[ScenePane],
    indicators: PaneBorderIndicators,
) -> Option<SplitAxis> {
    let mut first: Option<&ScenePane> = None;
    let mut second: Option<&ScenePane> = None;
    for pane in panes {
        if pane.floating {
            continue;
        }
        if first.is_none() {
            first = Some(pane);
        } else if second.is_none() {
            second = Some(pane);
        } else {
            return None;
        }
    }
    let (Some(a), Some(b)) = (first, second) else {
        return None;
    };
    detect_two_pane_axis_coords(
        (
            i64::from(a.x),
            i64::from(a.y),
            i64::from(a.width),
            i64::from(a.height),
        ),
        (
            i64::from(b.x),
            i64::from(b.y),
            i64::from(b.width),
            i64::from(b.height),
        ),
        indicators,
    )
}

fn detect_two_pane_axis_coords(
    first: (i64, i64, i64, i64),
    second: (i64, i64, i64, i64),
    indicators: PaneBorderIndicators,
) -> Option<SplitAxis> {
    if !matches!(
        indicators,
        PaneBorderIndicators::Colour | PaneBorderIndicators::Both
    ) {
        return None;
    }
    let first_right = first.0 + first.2;
    let second_right = second.0 + second.2;
    if first_right < second.0 || second_right < first.0 {
        return Some(SplitAxis::LeftRight);
    }
    let first_bottom = first.1 + first.3;
    let second_bottom = second.1 + second.3;
    if first_bottom < second.1 || second_bottom < first.1 {
        return Some(SplitAxis::TopBottom);
    }
    None
}

struct BorderBounds {
    left: i64,
    right: i64,
    top: i64,
    bottom: i64,
    mark_left: bool,
    mark_right: bool,
    mark_top: bool,
    mark_bottom: bool,
}

fn compute_border_bounds(
    params: ViewParams,
    pane: ScenePane,
    rect: (i64, i64, i64, i64),
    sb_left: bool,
    skip_borders: bool,
) -> BorderBounds {
    let win_w = i64::from(params.window_width);
    let win_h = i64::from(params.window_height);
    let sb_border_w = match pane.scrollbar {
        Some(sb) if !sb.overlay => i64::from(sb.width) + i64::from(sb.pad),
        _ => 0,
    };
    let mut left = rect.0 - 1;
    let mut right = rect.2;
    if sb_border_w != 0 {
        if sb_left {
            left -= sb_border_w;
        } else {
            right += sb_border_w;
        }
    }
    let mut top = rect.1 - 1;
    let mut bottom = rect.3;
    let mark_left = !skip_borders && left >= 0;
    let mut mark_top = !skip_borders && top >= 0;
    let (mark_right, mut mark_bottom) = if pane.floating {
        let mr = !skip_borders && right < win_w;
        let mb = !skip_borders && bottom < win_h;
        left = left.max(0);
        right = right.min(win_w - 1);
        top = top.max(0);
        bottom = bottom.min(win_h - 1);
        (mr, mb)
    } else {
        let mr = !skip_borders && right <= win_w;
        let mut mb = !skip_borders && bottom <= win_h;
        match pane.border_status {
            PaneBorderStatus::Top if bottom < win_h => mb = false,
            PaneBorderStatus::Bottom => mark_top = false,
            PaneBorderStatus::Top | PaneBorderStatus::Off => {}
        }
        (mr, mb)
    };
    if skip_borders {
        mark_top = false;
        mark_bottom = false;
    }
    BorderBounds {
        left,
        right,
        top,
        bottom,
        mark_left,
        mark_right,
        mark_top,
        mark_bottom,
    }
}

fn prepare_pane(params: ViewParams, pane: ScenePane, orig_index: u32) -> PreparedPane {
    let (inside_col_start, inside_col_end, inside_pane_x) = prepare_inside(params, pane);
    let rect_x = i64::from(pane.x);
    let rect_y = i64::from(pane.y);
    let rect_right = rect_x + i64::from(pane.width);
    let rect_bottom = rect_y + i64::from(pane.height);
    let skip_borders = pane.floating && pane.border_lines == PaneBorderLines::None;
    let (sb_col_start, sb_col_end, sb_meta) = prepare_scrollbar(params, pane, rect_x, rect_right);
    let b = compute_border_bounds(
        params,
        pane,
        (rect_x, rect_y, rect_right, rect_bottom),
        sb_meta.left,
        skip_borders,
    );
    let (horiz_col_start, horiz_col_end, horiz_wx_start) =
        prepare_horizontal_border(params, b.left, b.right);
    let (status_wy, status_col_start, status_col_end, status_offset_start) = if skip_borders {
        (None, 0, 0, 0)
    } else {
        prepare_status(params, pane, b.right, b.top, b.bottom)
    };
    let (arrow_horiz_col, arrow_row, arrow_left_col, arrow_right_col) = if skip_borders {
        (None, None, None, None)
    } else {
        prepare_arrows(params, pane, b.left, b.right, b.top, b.bottom)
    };
    PreparedPane {
        pane: pane.pane,
        z_order: pane.z_order,
        orig_index,
        floating: pane.floating,
        skip_borders,
        border_lines: pane.border_lines,
        rect_x,
        rect_y,
        rect_right,
        rect_bottom,
        inside_col_start,
        inside_col_end,
        inside_pane_x,
        left: b.left,
        right: b.right,
        top: b.top,
        bottom: b.bottom,
        mark_top: b.mark_top,
        mark_bottom: b.mark_bottom,
        left_col: b.mark_left.then(|| scene_col(params, b.left)).flatten(),
        right_col: b.mark_right.then(|| scene_col(params, b.right)).flatten(),
        horiz_col_start,
        horiz_col_end,
        horiz_wx_start,
        status_wy,
        status_col_start,
        status_col_end,
        status_offset_start,
        arrow_horiz_col,
        arrow_row,
        arrow_left_col,
        arrow_right_col,
        sb_col_start,
        sb_col_end,
        sb_width: sb_meta.width,
        sb_pad: sb_meta.pad,
        sb_slider_y: sb_meta.slider_y,
        sb_slider_h: sb_meta.slider_h,
        sb_left: sb_meta.left,
        sb_overlay: sb_meta.overlay,
    }
}

fn prepare_scrollbar(
    params: ViewParams,
    pane: ScenePane,
    rect_x: i64,
    rect_right: i64,
) -> (u32, u32, SceneScrollbar) {
    let empty = SceneScrollbar {
        width: 0,
        pad: 0,
        slider_y: 0,
        slider_h: 0,
        left: false,
        overlay: false,
    };
    let Some(sb) = pane.scrollbar else {
        return (0, 0, empty);
    };
    let total = if sb.overlay {
        let sum = sb.width.saturating_add(sb.pad);
        if sum > pane.width {
            sb.width.min(pane.width)
        } else {
            sum
        }
    } else {
        sb.width.saturating_add(sb.pad)
    };
    if total == 0 {
        return (0, 0, sb);
    }
    let total_i = i64::from(total);
    let (sx, ex) = if sb.overlay && sb.left {
        (rect_x, rect_x + total_i - 1)
    } else if sb.overlay {
        (rect_right - total_i, rect_right - 1)
    } else if sb.left {
        (rect_x - total_i, rect_x - 1)
    } else {
        (rect_right, rect_right + total_i - 1)
    };
    let vp_x_i = i64::from(params.viewport.x);
    let vp_end_i = vp_x_i + i64::from(params.viewport.width) - 1;
    let win_w = i64::from(params.window_width);
    let vis_start = sx.max(vp_x_i).max(0);
    let vis_end = ex.min(vp_end_i).min(win_w);
    if vis_start > vis_end {
        return (0, 0, sb);
    }
    let col_start = u32::try_from(vis_start - vp_x_i).expect("clamped scrollbar col fits in u32");
    let col_end = u32::try_from(vis_end - vp_x_i + 1).expect("clamped scrollbar end fits in u32");
    (col_start, col_end, sb)
}

fn prepare_inside(params: ViewParams, pane: ScenePane) -> (u32, u32, u32) {
    let vp_x = i64::from(params.viewport.x);
    let vp_end = vp_x + i64::from(params.viewport.width);
    let pane_x = i64::from(pane.x);
    let pane_right = pane_x + i64::from(pane.width);
    let max_wx = if pane.floating {
        i64::from(params.window_width)
    } else {
        i64::from(params.window_width) + 1
    };
    let wx_start = pane_x.max(vp_x).max(0);
    let wx_end = pane_right.min(vp_end).min(max_wx);
    if wx_start < wx_end {
        (
            u32::try_from(wx_start - vp_x).expect("clamped inside start fits in u32"),
            u32::try_from(wx_end - vp_x).expect("clamped inside end fits in u32"),
            u32::try_from(wx_start - pane_x).expect("pane x offset fits in u32"),
        )
    } else {
        (0, 0, 0)
    }
}

fn prepare_horizontal_border(params: ViewParams, left: i64, right: i64) -> (u32, u32, i64) {
    let vp_x_i = i64::from(params.viewport.x);
    let vp_end_i = vp_x_i + i64::from(params.viewport.width) - 1;
    let win_w = i64::from(params.window_width);
    let h_start = left.max(vp_x_i).max(0);
    let h_end = right.min(vp_end_i).min(win_w);
    if h_start <= h_end {
        (
            u32::try_from(h_start - vp_x_i).expect("clamped col fits in u32"),
            u32::try_from(h_end - vp_x_i + 1).expect("clamped col end fits in u32"),
            h_start,
        )
    } else {
        (0, 0, 0)
    }
}

fn prepare_status(
    params: ViewParams,
    pane: ScenePane,
    right: i64,
    top: i64,
    bottom: i64,
) -> (Option<i64>, u32, u32, u32) {
    let status_wy = match pane.border_status {
        PaneBorderStatus::Off => return (None, 0, 0, 0),
        PaneBorderStatus::Top => top,
        PaneBorderStatus::Bottom => bottom,
    };
    let sx = i64::from(pane.x) + 2;
    let ex = right - 1;
    if sx > ex {
        return (None, 0, 0, 0);
    }
    let vp_x_i = i64::from(params.viewport.x);
    let vp_end_i = vp_x_i + i64::from(params.viewport.width) - 1;
    let win_w = i64::from(params.window_width);
    let s_start = sx.max(vp_x_i).max(0);
    let s_end = ex.min(vp_end_i).min(win_w);
    if s_start > s_end {
        return (None, 0, 0, 0);
    }
    let col_start = u32::try_from(s_start - vp_x_i).expect("clamped status col fits in u32");
    let col_end = u32::try_from(s_end - vp_x_i + 1).expect("clamped status end fits in u32");
    let offset_start = u32::try_from(s_start - sx).expect("status offset fits in u32");
    (Some(status_wy), col_start, col_end, offset_start)
}

fn prepare_arrows(
    params: ViewParams,
    pane: ScenePane,
    left: i64,
    right: i64,
    top: i64,
    bottom: i64,
) -> (Option<u32>, Option<i64>, Option<u32>, Option<u32>) {
    if !matches!(
        params.options.border_indicators,
        PaneBorderIndicators::Arrows | PaneBorderIndicators::Both
    ) {
        return (None, None, None, None);
    }
    let arrow_col = i64::from(pane.x) + 1;
    let horiz = if arrow_col >= left && arrow_col <= right {
        scene_col(params, arrow_col)
    } else {
        None
    };
    let arrow_wy = i64::from(pane.y) + 1;
    let row = if arrow_wy >= top && arrow_wy <= bottom {
        Some(arrow_wy)
    } else {
        None
    };
    let left_col = scene_col(params, left);
    let right_col = scene_col(params, right);
    (horiz, row, left_col, right_col)
}

fn build_prepared_rows(
    params: ViewParams,
    two_pane_axis: Option<SplitAxis>,
    buffer: &mut WindowViewBuffer,
) -> Result<(), ViewError> {
    let vp_width = params.viewport.width as usize;
    if buffer.row_cells.len() < vp_width {
        buffer.row_cells.resize(vp_width, StampedCell::default());
    }
    let WindowViewBuffer {
        row_cells,
        row_stamp,
        prepared,
        row_interiors,
        row_interiors_scratch,
        runs,
        pane_status_lines,
    } = buffer;
    let row_slice = &mut row_cells[..vp_width];
    let win_h_i = i64::from(params.window_height);

    for y in 0..params.viewport.height {
        let wy = params.viewport.y.saturating_add(y);
        let wy_i = i64::from(wy);
        let stamp = next_row_stamp(row_stamp, row_slice);
        row_interiors.clear();
        let mut touched: Option<(u32, u32)> = None;
        if wy_i <= win_h_i {
            for pane in prepared.iter() {
                mark_pane_on_row(
                    row_slice,
                    stamp,
                    &mut touched,
                    row_interiors,
                    row_interiors_scratch,
                    pane,
                    wy_i,
                    win_h_i,
                );
            }
        }
        if let (Some(axis), Some((tmin, tmax))) = (two_pane_axis, touched) {
            apply_two_pane_colours(row_slice, stamp, params, wy, axis, tmin, tmax);
        }
        emit_row_runs(
            row_slice,
            stamp,
            touched,
            row_interiors,
            params,
            y,
            wy,
            runs,
            pane_status_lines,
        )?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "marks one pane's interior, borders, and scrollbar on the current scanline"
)]
fn mark_pane_on_row(
    row_slice: &mut [StampedCell],
    stamp: u32,
    touched: &mut Option<(u32, u32)>,
    row_interiors: &mut Vec<InteriorSpan>,
    row_interiors_scratch: &mut Vec<InteriorSpan>,
    pane: &PreparedPane,
    wy_i: i64,
    win_h_i: i64,
) {
    let inside_y_ok = if pane.floating {
        wy_i >= 0 && wy_i < win_h_i && wy_i >= pane.rect_y && wy_i < pane.rect_bottom
    } else {
        wy_i >= pane.rect_y && wy_i < pane.rect_bottom
    };
    if inside_y_ok && pane.inside_col_start < pane.inside_col_end {
        let pane_y = u32::try_from(wy_i - pane.rect_y).expect("pane y offset fits");
        insert_interior(
            row_interiors,
            row_interiors_scratch,
            InteriorSpan {
                col_start: pane.inside_col_start,
                col_end: pane.inside_col_end,
                pane: pane.pane,
                pane_x: pane.inside_pane_x,
                pane_y,
            },
        );
    }
    if !pane.skip_borders && wy_i >= pane.top && wy_i <= pane.bottom {
        mark_pane_row(
            row_slice,
            stamp,
            touched,
            row_interiors,
            row_interiors_scratch,
            pane,
            wy_i,
        );
    }
    if pane.sb_col_start < pane.sb_col_end && wy_i >= pane.rect_y && wy_i < pane.rect_bottom {
        let sy = u32::try_from(wy_i - pane.rect_y).expect("scrollbar y fits");
        mark_pane_scrollbar(
            row_slice,
            stamp,
            touched,
            row_interiors,
            row_interiors_scratch,
            pane,
            sy,
        );
    }
}

fn next_row_stamp(row_stamp: &mut u32, row_cells: &mut [StampedCell]) -> u32 {
    if *row_stamp == u32::MAX {
        for cell in row_cells {
            cell.stamp = 0;
        }
        *row_stamp = 1;
    } else {
        *row_stamp += 1;
    }
    *row_stamp
}

fn insert_interior(
    interiors: &mut Vec<InteriorSpan>,
    scratch: &mut Vec<InteriorSpan>,
    new_span: InteriorSpan,
) {
    if interiors
        .last()
        .is_none_or(|last| new_span.col_start >= last.col_end)
    {
        assert!(
            interiors.len() < ROW_INTERIORS_MAX,
            "row interior count {} reached maximum {ROW_INTERIORS_MAX}",
            interiors.len()
        );
        interiors.push(new_span);
        return;
    }
    let pos = interiors.partition_point(|span| span.col_end <= new_span.col_start);
    if pos == interiors.len() || new_span.col_end <= interiors[pos].col_start {
        assert!(
            interiors.len() < ROW_INTERIORS_MAX,
            "row interior count {} reached maximum {ROW_INTERIORS_MAX}",
            interiors.len()
        );
        interiors.insert(pos, new_span);
        return;
    }

    scratch.clear();
    scratch.extend_from_slice(&interiors[..pos]);
    let mut idx = pos;
    if interiors[idx].col_start < new_span.col_start {
        let mut left = interiors[idx];
        left.col_end = new_span.col_start;
        scratch.push(left);
    }
    scratch.push(new_span);
    while idx < interiors.len() && interiors[idx].col_end <= new_span.col_end {
        idx += 1;
    }
    if idx < interiors.len() && interiors[idx].col_start < new_span.col_end {
        let mut right = interiors[idx];
        let delta = new_span.col_end - right.col_start;
        right.col_start = new_span.col_end;
        right.pane_x = right.pane_x.saturating_add(delta);
        scratch.push(right);
        idx += 1;
    }
    scratch.extend_from_slice(&interiors[idx..]);
    assert!(
        scratch.len() <= ROW_INTERIORS_MAX,
        "row interior count {} exceeds maximum {ROW_INTERIORS_MAX}",
        scratch.len()
    );
    mem::swap(interiors, scratch);
}

fn carve_interior(
    interiors: &mut Vec<InteriorSpan>,
    scratch: &mut Vec<InteriorSpan>,
    col_start: u32,
    col_end: u32,
) {
    if col_start >= col_end || interiors.is_empty() {
        return;
    }
    let pos = interiors.partition_point(|span| span.col_end <= col_start);
    if pos == interiors.len() || interiors[pos].col_start >= col_end {
        return;
    }
    scratch.clear();
    scratch.extend_from_slice(&interiors[..pos]);
    let mut idx = pos;
    if interiors[idx].col_start < col_start {
        let mut left = interiors[idx];
        left.col_end = col_start;
        scratch.push(left);
    }
    while idx < interiors.len() && interiors[idx].col_end <= col_end {
        idx += 1;
    }
    if idx < interiors.len() && interiors[idx].col_start < col_end {
        let mut right = interiors[idx];
        let delta = col_end - right.col_start;
        right.col_start = col_end;
        right.pane_x = right.pane_x.saturating_add(delta);
        scratch.push(right);
        idx += 1;
    }
    scratch.extend_from_slice(&interiors[idx..]);
    assert!(
        scratch.len() <= ROW_INTERIORS_MAX,
        "row interior count {} exceeds maximum {ROW_INTERIORS_MAX}",
        scratch.len()
    );
    mem::swap(interiors, scratch);
}

fn interior_contains(interiors: &[InteriorSpan], col: u32) -> bool {
    let idx = interiors.partition_point(|span| span.col_end <= col);
    interiors.get(idx).is_some_and(|span| col >= span.col_start)
}

fn record_touched(touched: &mut Option<(u32, u32)>, col: u32) {
    match touched {
        Some((min_col, max_col)) => {
            if col < *min_col {
                *min_col = col;
            }
            if col > *max_col {
                *max_col = col;
            }
        }
        None => *touched = Some((col, col)),
    }
}

fn mark_pane_row(
    row_cells: &mut [StampedCell],
    stamp: u32,
    touched: &mut Option<(u32, u32)>,
    interiors: &mut Vec<InteriorSpan>,
    interiors_scratch: &mut Vec<InteriorSpan>,
    pane: &PreparedPane,
    wy: i64,
) {
    if pane.mark_top && wy == pane.top {
        if pane.floating {
            carve_interior(
                interiors,
                interiors_scratch,
                pane.horiz_col_start,
                pane.horiz_col_end,
            );
        }
        mark_horizontal_border(
            row_cells,
            stamp,
            touched,
            interiors,
            pane,
            HorizontalOwner::Bottom,
        );
    }
    if pane.mark_bottom && wy == pane.bottom {
        if pane.floating {
            carve_interior(
                interiors,
                interiors_scratch,
                pane.horiz_col_start,
                pane.horiz_col_end,
            );
        }
        mark_horizontal_border(
            row_cells,
            stamp,
            touched,
            interiors,
            pane,
            HorizontalOwner::Top,
        );
    }
    let v_mask =
        (if wy > pane.top { MASK_U } else { 0 }) | (if wy < pane.bottom { MASK_D } else { 0 });
    for (col_opt, wx) in [(pane.left_col, pane.left), (pane.right_col, pane.right)] {
        if let Some(col) = col_opt {
            if pane.floating {
                carve_interior(interiors, interiors_scratch, col, col.saturating_add(1));
            }
            apply_border_cell(
                row_cells,
                stamp,
                touched,
                interiors,
                col,
                wx,
                pane,
                HorizontalOwner::Neither,
                v_mask,
            );
        }
    }
    if pane.status_wy == Some(wy) {
        mark_pane_status_cells(row_cells, stamp, interiors, pane);
    }
    mark_pane_arrow_cells(row_cells, stamp, interiors, pane, wy);
}

fn mark_pane_scrollbar(
    row_cells: &mut [StampedCell],
    stamp: u32,
    touched: &mut Option<(u32, u32)>,
    interiors: &mut Vec<InteriorSpan>,
    interiors_scratch: &mut Vec<InteriorSpan>,
    pane: &PreparedPane,
    sy: u32,
) {
    carve_interior(
        interiors,
        interiors_scratch,
        pane.sb_col_start,
        pane.sb_col_end,
    );
    let in_slider =
        sy >= pane.sb_slider_y && sy < pane.sb_slider_y.saturating_add(pane.sb_slider_h);
    let total = pane.sb_width.saturating_add(pane.sb_pad);
    for col in pane.sb_col_start..pane.sb_col_end {
        let off = col - pane.sb_col_start;
        let is_pad = if pane.sb_left {
            off >= pane.sb_width && off < total
        } else {
            off < pane.sb_pad
        };
        let part = if is_pad {
            ScrollbarPartKind::Pad
        } else if in_slider {
            ScrollbarPartKind::Slider
        } else {
            ScrollbarPartKind::Track
        };
        let slot = &mut row_cells[col as usize];
        slot.stamp = stamp;
        slot.cell = BuildCell::Scrollbar {
            pane: pane.pane,
            part,
            left: pane.sb_left,
            overlay: pane.sb_overlay,
        };
        record_touched(touched, col);
    }
}

fn mark_horizontal_border(
    row_cells: &mut [StampedCell],
    stamp: u32,
    touched: &mut Option<(u32, u32)>,
    interiors: &[InteriorSpan],
    pane: &PreparedPane,
    owner: HorizontalOwner,
) {
    for col in pane.horiz_col_start..pane.horiz_col_end {
        let wx = pane.horiz_wx_start + i64::from(col - pane.horiz_col_start);
        let mask =
            (if wx > pane.left { MASK_L } else { 0 }) | (if wx < pane.right { MASK_R } else { 0 });
        apply_border_cell(
            row_cells, stamp, touched, interiors, col, wx, pane, owner, mask,
        );
    }
}

fn border_slot_action(slot: &StampedCell, stamp: u32, pane: &PreparedPane) -> Option<bool> {
    if slot.stamp != stamp {
        return Some(true);
    }
    if !pane.floating {
        return matches!(slot.cell, BuildCell::Border { .. }).then_some(false);
    }
    match slot.cell {
        BuildCell::Border {
            top_wp,
            bottom_wp,
            left_wp,
            right_wp,
            ..
        } => Some(!border_has_pane(
            Some(pane.pane),
            top_wp,
            bottom_wp,
            left_wp,
            right_wp,
        )),
        BuildCell::PaneStatus { .. } | BuildCell::Scrollbar { .. } => Some(true),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "applies one border mask update with row state and pane ownership"
)]
fn apply_border_cell(
    row_cells: &mut [StampedCell],
    stamp: u32,
    touched: &mut Option<(u32, u32)>,
    interiors: &[InteriorSpan],
    col: u32,
    wx: i64,
    pane: &PreparedPane,
    owner: HorizontalOwner,
    mask: u8,
) {
    if !pane.floating && interior_contains(interiors, col) {
        return;
    }
    let slot = &mut row_cells[col as usize];
    let Some(should_reset) = border_slot_action(slot, stamp, pane) else {
        return;
    };
    if should_reset {
        slot.stamp = stamp;
        slot.cell = StampedCell::default().cell;
        record_touched(touched, col);
    }
    let BuildCell::Border {
        top_wp,
        bottom_wp,
        left_wp,
        right_wp,
        top_lines,
        bottom_lines,
        left_lines,
        right_lines,
        cell_mask,
        ..
    } = &mut slot.cell
    else {
        return;
    };

    match owner {
        HorizontalOwner::Top => {
            *top_wp = Some(pane.pane);
            *top_lines = pane.border_lines;
        }
        HorizontalOwner::Bottom => {
            *bottom_wp = Some(pane.pane);
            *bottom_lines = pane.border_lines;
        }
        HorizontalOwner::Neither => {}
    }
    if (mask & (MASK_U | MASK_D)) != 0 {
        if wx < pane.rect_x {
            *right_wp = Some(pane.pane);
            *right_lines = pane.border_lines;
        } else if wx >= pane.rect_right {
            *left_wp = Some(pane.pane);
            *left_lines = pane.border_lines;
        }
    }
    *cell_mask |= mask;
}

fn mark_pane_status_cells(
    row_cells: &mut [StampedCell],
    stamp: u32,
    interiors: &[InteriorSpan],
    pane: &PreparedPane,
) {
    for col in pane.status_col_start..pane.status_col_end {
        if interior_contains(interiors, col) {
            continue;
        }
        let slot = &mut row_cells[col as usize];
        if slot.stamp == stamp
            && let BuildCell::Border { cell_mask, .. } = slot.cell
        {
            slot.cell = BuildCell::PaneStatus {
                pane: pane.pane,
                offset: pane
                    .status_offset_start
                    .saturating_add(col - pane.status_col_start),
                cell_type: border_type_from_mask(cell_mask),
                lines: pane.border_lines,
            };
        }
    }
}

fn mark_pane_arrow_cells(
    row_cells: &mut [StampedCell],
    stamp: u32,
    interiors: &[InteriorSpan],
    pane: &PreparedPane,
    wy: i64,
) {
    if (wy == pane.top || wy == pane.bottom)
        && let Some(col) = pane.arrow_horiz_col
    {
        set_arrow_flag(row_cells, stamp, interiors, col);
    }
    if pane.arrow_row == Some(wy) {
        if let Some(col) = pane.arrow_left_col {
            set_arrow_flag(row_cells, stamp, interiors, col);
        }
        if let Some(col) = pane.arrow_right_col {
            set_arrow_flag(row_cells, stamp, interiors, col);
        }
    }
}

fn set_arrow_flag(row_cells: &mut [StampedCell], stamp: u32, interiors: &[InteriorSpan], col: u32) {
    if interior_contains(interiors, col) {
        return;
    }
    let slot = &mut row_cells[col as usize];
    if slot.stamp == stamp
        && let BuildCell::Border { is_arrow, .. } = &mut slot.cell
    {
        *is_arrow = true;
    }
}

fn apply_two_pane_colours(
    row_cells: &mut [StampedCell],
    stamp: u32,
    params: ViewParams,
    wy: u32,
    axis: SplitAxis,
    touched_min: u32,
    touched_max: u32,
) {
    let half_w = params.window_width.div_euclid(2);
    let half_h = params.window_height.div_euclid(2);
    for col in touched_min..=touched_max {
        let slot = &mut row_cells[col as usize];
        if slot.stamp != stamp {
            continue;
        }
        let BuildCell::Border {
            top_wp,
            bottom_wp,
            left_wp,
            right_wp,
            style_wp,
            top_lines,
            bottom_lines,
            left_lines,
            right_lines,
            style_lines,
            ..
        } = &mut slot.cell
        else {
            continue;
        };
        match axis {
            SplitAxis::LeftRight => {
                if left_wp.is_some() && right_wp.is_some() {
                    if wy <= half_h {
                        *style_wp = *left_wp;
                        *style_lines = Some(*left_lines);
                    } else {
                        *style_wp = *right_wp;
                        *style_lines = Some(*right_lines);
                    }
                }
            }
            SplitAxis::TopBottom => {
                if top_wp.is_some() && bottom_wp.is_some() {
                    let wx = params.viewport.x.saturating_add(col);
                    if wx <= half_w {
                        *style_wp = *top_wp;
                        *style_lines = Some(*top_lines);
                    } else {
                        *style_wp = *bottom_wp;
                        *style_lines = Some(*bottom_lines);
                    }
                }
            }
        }
    }
}

fn emit_row_runs(
    row_cells: &[StampedCell],
    stamp: u32,
    touched: Option<(u32, u32)>,
    interiors: &[InteriorSpan],
    params: ViewParams,
    row: u32,
    wy: u32,
    runs: &mut Vec<CellRun>,
    status_lines: &mut Vec<PaneStatusLine>,
) -> Result<(), ViewError> {
    let in_win = if wy >= params.window_height {
        0
    } else {
        params
            .window_width
            .saturating_sub(params.viewport.x)
            .min(params.viewport.width)
    };
    let mut cursor = 0u32;
    for span in interiors {
        if cursor < span.col_start {
            emit_gap(
                row_cells,
                stamp,
                touched,
                params,
                row,
                in_win,
                cursor,
                span.col_start,
                runs,
                status_lines,
            )?;
        }
        let kind = RunKind::Pane {
            pane: span.pane,
            pane_x: span.pane_x,
            pane_y: span.pane_y,
        };
        push_or_merge_run(
            runs,
            row,
            span.col_start,
            span.col_end - span.col_start,
            kind,
        )?;
        cursor = span.col_end;
    }
    if cursor < params.viewport.width {
        emit_gap(
            row_cells,
            stamp,
            touched,
            params,
            row,
            in_win,
            cursor,
            params.viewport.width,
            runs,
            status_lines,
        )?;
    }
    Ok(())
}

fn emit_gap(
    row_cells: &[StampedCell],
    stamp: u32,
    touched: Option<(u32, u32)>,
    params: ViewParams,
    row: u32,
    in_win: u32,
    start: u32,
    end: u32,
    runs: &mut Vec<CellRun>,
    status_lines: &mut Vec<PaneStatusLine>,
) -> Result<(), ViewError> {
    if touched.is_none_or(|(tmin, tmax)| end <= tmin || start > tmax) {
        let empty_end = end.min(in_win);
        if start < empty_end {
            push_or_merge_run(runs, row, start, empty_end - start, RunKind::Empty)?;
        }
        let out_start = start.max(in_win);
        if out_start < end {
            push_or_merge_run(runs, row, out_start, end - out_start, RunKind::Outside)?;
        }
        return Ok(());
    }

    let mut col = start;
    while col < end {
        let first_kind = resolve_gap_cell(row_cells, stamp, params, in_win, col);
        let mut len = 1u32;
        while col + len < end {
            let next_kind = resolve_gap_cell(row_cells, stamp, params, in_win, col + len);
            if !can_merge_run(&first_kind, len, &next_kind) {
                break;
            }
            len += 1;
        }
        if let RunKind::PaneStatus { pane, offset, .. } = &first_kind {
            record_pane_status_run(status_lines, *pane, row, col, len, *offset);
        }
        push_or_merge_run(runs, row, col, len, first_kind)?;
        col += len;
    }
    Ok(())
}

fn push_or_merge_run(
    runs: &mut Vec<CellRun>,
    row: u32,
    col: u32,
    len: u32,
    kind: RunKind,
) -> Result<(), ViewError> {
    if let Some(last) = runs.last_mut()
        && last.row == row
        && last.col.saturating_add(last.len) == col
        && can_merge_run(&last.kind, last.len, &kind)
    {
        last.len = last.len.saturating_add(len);
        return Ok(());
    }
    if runs.len() >= VIEW_RUNS_MAX as usize {
        return Err(ViewError::TooManyRuns { max: VIEW_RUNS_MAX });
    }
    runs.push(CellRun {
        row,
        col,
        len,
        kind,
    });
    Ok(())
}

fn resolve_gap_cell(
    row_cells: &[StampedCell],
    stamp: u32,
    params: ViewParams,
    in_win: u32,
    col: u32,
) -> RunKind {
    let slot = row_cells[col as usize];
    if slot.stamp != stamp {
        return if col < in_win {
            RunKind::Empty
        } else {
            RunKind::Outside
        };
    }
    match slot.cell {
        BuildCell::PaneStatus {
            pane,
            offset,
            cell_type,
            lines,
        } => RunKind::PaneStatus {
            pane,
            offset,
            border_type: cell_type,
            is_active: params.active == Some(pane),
            lines,
        },
        BuildCell::Scrollbar {
            pane,
            part,
            left,
            overlay,
        } => RunKind::Scrollbar {
            pane,
            part,
            left,
            overlay,
        },
        BuildCell::Border {
            top_wp,
            bottom_wp,
            left_wp,
            right_wp,
            style_wp,
            top_lines,
            bottom_lines,
            left_lines,
            right_lines,
            style_lines,
            cell_mask,
            is_arrow,
        } => RunKind::Border(resolve_border_cell(
            params,
            BorderResolveInput {
                top_wp,
                bottom_wp,
                left_wp,
                right_wp,
                style_wp,
                top_lines,
                bottom_lines,
                left_lines,
                right_lines,
                style_lines,
                cell_mask,
                is_arrow,
            },
        )),
    }
}

fn record_pane_status_run(
    status_lines: &mut Vec<PaneStatusLine>,
    pane: PaneKey,
    row: u32,
    col: u32,
    len: u32,
    offset: u32,
) {
    let end_offset = offset.saturating_add(len);
    for existing in status_lines.iter_mut().rev() {
        if existing.row != row {
            break;
        }
        if existing.pane == pane {
            let right_col = col.saturating_add(len);
            existing.width = right_col.saturating_sub(existing.col);
            if end_offset > existing.total_width {
                existing.total_width = end_offset;
            }
            return;
        }
    }
    status_lines.push(PaneStatusLine {
        pane,
        row,
        col,
        width: len,
        offset,
        total_width: end_offset,
    });
}

fn border_has_pane(
    target: Option<PaneKey>,
    top_wp: Option<PaneKey>,
    bottom_wp: Option<PaneKey>,
    left_wp: Option<PaneKey>,
    right_wp: Option<PaneKey>,
) -> bool {
    target.is_some()
        && (top_wp == target || bottom_wp == target || left_wp == target || right_wp == target)
}

#[derive(Clone, Copy)]
struct BorderResolveInput {
    top_wp: Option<PaneKey>,
    bottom_wp: Option<PaneKey>,
    left_wp: Option<PaneKey>,
    right_wp: Option<PaneKey>,
    style_wp: Option<PaneKey>,
    top_lines: PaneBorderLines,
    bottom_lines: PaneBorderLines,
    left_lines: PaneBorderLines,
    right_lines: PaneBorderLines,
    style_lines: Option<PaneBorderLines>,
    cell_mask: u8,
    is_arrow: bool,
}

fn resolve_border_cell(params: ViewParams, input: BorderResolveInput) -> BorderCell {
    let has_active = border_has_pane(
        params.active,
        input.top_wp,
        input.bottom_wp,
        input.left_wp,
        input.right_wp,
    );
    let has_marked = border_has_pane(
        params.marked,
        input.top_wp,
        input.bottom_wp,
        input.left_wp,
        input.right_wp,
    );
    let (owner, lines) = if let Some(explicit) = input.style_wp {
        (
            Some(explicit),
            input.style_lines.unwrap_or(params.options.border_lines),
        )
    } else if has_active {
        let active = params.active;
        let active_lines = if input.top_wp == active {
            input.top_lines
        } else if input.bottom_wp == active {
            input.bottom_lines
        } else if input.left_wp == active {
            input.left_lines
        } else if input.right_wp == active {
            input.right_lines
        } else {
            params.options.border_lines
        };
        (active, active_lines)
    } else if let Some(wp) = input.top_wp {
        (Some(wp), input.top_lines)
    } else if let Some(wp) = input.bottom_wp {
        (Some(wp), input.bottom_lines)
    } else if let Some(wp) = input.left_wp {
        (Some(wp), input.left_lines)
    } else if let Some(wp) = input.right_wp {
        (Some(wp), input.right_lines)
    } else {
        (None, params.options.border_lines)
    };
    let arrow = if input.is_arrow
        && let Some(active) = params.active
    {
        if input.left_wp == Some(active) {
            Some(ArrowDirection::Left)
        } else if input.right_wp == Some(active) {
            Some(ArrowDirection::Right)
        } else if input.top_wp == Some(active) {
            Some(ArrowDirection::Up)
        } else if input.bottom_wp == Some(active) {
            Some(ArrowDirection::Down)
        } else {
            None
        }
    } else {
        None
    };
    BorderCell {
        cell_type: border_type_from_mask(input.cell_mask),
        pane: owner,
        is_active: owner.is_some() && owner == params.active,
        is_marked: has_marked,
        arrow,
        lines,
    }
}

fn can_merge_run(first: &RunKind, current_len: u32, next: &RunKind) -> bool {
    match (first, next) {
        (RunKind::Empty, RunKind::Empty) | (RunKind::Outside, RunKind::Outside) => true,
        (
            RunKind::Pane {
                pane: p1,
                pane_x: x1,
                pane_y: y1,
            },
            RunKind::Pane {
                pane: p2,
                pane_x: x2,
                pane_y: y2,
            },
        ) => p1 == p2 && y1 == y2 && x1.checked_add(current_len) == Some(*x2),
        (RunKind::Border(b1), RunKind::Border(b2)) => b1 == b2 && b1.arrow.is_none(),
        (
            RunKind::PaneStatus {
                pane: p1,
                offset: o1,
                border_type: t1,
                is_active: a1,
                lines: l1,
            },
            RunKind::PaneStatus {
                pane: p2,
                offset: o2,
                border_type: t2,
                is_active: a2,
                lines: l2,
            },
        ) => {
            p1 == p2 && t1 == t2 && a1 == a2 && l1 == l2 && o1.checked_add(current_len) == Some(*o2)
        }
        (
            RunKind::Scrollbar {
                pane: p1,
                part: part1,
                left: l1,
                overlay: o1,
            },
            RunKind::Scrollbar {
                pane: p2,
                part: part2,
                left: l2,
                overlay: o2,
            },
        ) => p1 == p2 && part1 == part2 && l1 == l2 && o1 == o2,
        _ => false,
    }
}

fn scene_col(params: ViewParams, wx: i64) -> Option<u32> {
    if wx < 0 || wx > i64::from(params.window_width) {
        return None;
    }
    let vp_x = i64::from(params.viewport.x);
    if wx < vp_x {
        return None;
    }
    let rel = wx - vp_x;
    if rel >= i64::from(params.viewport.width) {
        return None;
    }
    u32::try_from(rel).ok()
}

fn border_type_from_mask(mask: u8) -> BorderCellType {
    match mask {
        0x0f => BorderCellType::Join,
        0x07 => BorderCellType::BottomJoin,
        0x0b => BorderCellType::TopJoin,
        0x01..=0x03 => BorderCellType::LeftRight,
        0x0d => BorderCellType::RightJoin,
        0x05 => BorderCellType::BottomRight,
        0x09 => BorderCellType::TopRight,
        0x0e => BorderCellType::LeftJoin,
        0x06 => BorderCellType::BottomLeft,
        0x0a => BorderCellType::TopLeft,
        0x0c | 0x04 | 0x08 => BorderCellType::TopBottom,
        _ => BorderCellType::None,
    }
}
