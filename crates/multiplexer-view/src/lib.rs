//! Draw data for a tmux client: window cell runs, pane borders, pane
//! status lines and formatted status bars, built into buffers you reuse.
//!
//! When an embedder paints a client frame, this crate works out what belongs
//! in every cell without touching a terminal or owning multiplexer state:
//!
//! - [`build_window_view`], [`build_window_view_z_ordered`] and
//!   [`build_scene_window_view`] turn pane geometry into row-major [`CellRun`]
//!   slices and visible [`PaneStatusLine`] ranges;
//! - [`draw_status_line`] renders an expanded tmux format string with `#[...]`
//!   directives into styled [`StatusSpan`] runs and [`ClickableRange`] mouse
//!   targets;
//! - [`status_bar_layout`] and [`status_prompt_line`] divide client height
//!   between the window viewport and up to [`STATUS_LINES_MAX`] status rows;
//! - [`parse_style`] and [`parse_attributes`] parse tmux style strings into
//!   [`ParsedStyle`] and [`Attributes`].
//!
//! It does no I/O, owns no PTYs or terminal grids, and draws nothing itself.
//! You hand in plain values (pane rectangles, border options, expanded format
//! bytes) and paint the resulting runs and spans onto your terminal or GUI.
//!
//! # Window views and borders
//!
//! A window view tiles every row of a client viewport from left to right with
//! pane interiors, border cells (carrying junction shape, owning pane, active
//! and marked flags, and optional arrows), pane status slots, scrollbars and
//! empty or outside-window cells:
//!
//! ```
//! use multiplexer_layout::{PaneEntry, PaneKey, Rect};
//! use multiplexer_view::{
//!     BorderCellType, PaneBorderIndicators, PaneBorderLines,
//!     PaneBorderStatus, PaneStatusLine, RunKind, WindowViewBuffer,
//!     WindowViewInput, WindowViewOptions, build_window_view,
//!     viewport_for_client,
//! };
//!
//! let panes = [
//!     PaneEntry {
//!         pane: PaneKey::new(0),
//!         rect: Rect { x: 0, y: 1, width: 9, height: 5 },
//!     },
//!     PaneEntry {
//!         pane: PaneKey::new(1),
//!         rect: Rect { x: 10, y: 1, width: 10, height: 5 },
//!     },
//! ];
//! let mut buf = WindowViewBuffer::new();
//! build_window_view(
//!     &WindowViewInput {
//!         window_width: 20,
//!         window_height: 6,
//!         viewport: viewport_for_client(20, 6, 0, 0),
//!         panes: &panes,
//!         active: Some(PaneKey::new(1)),
//!         marked: Some(PaneKey::new(0)),
//!         options: WindowViewOptions {
//!             border_status: PaneBorderStatus::Top,
//!             border_lines: PaneBorderLines::Double,
//!             border_indicators: PaneBorderIndicators::Both,
//!         },
//!     },
//!     &mut buf,
//! )?;
//!
//! assert_eq!(
//!     buf.pane_status_lines(),
//!     &[
//!         PaneStatusLine {
//!             pane: PaneKey::new(0),
//!             row: 0,
//!             col: 2,
//!             width: 7,
//!             offset: 0,
//!             total_width: 7,
//!         },
//!         PaneStatusLine {
//!             pane: PaneKey::new(1),
//!             row: 0,
//!             col: 12,
//!             width: 8,
//!             offset: 0,
//!             total_width: 8,
//!         },
//!     ]
//! );
//! let join = buf
//!     .runs()
//!     .iter()
//!     .find(|run| run.row == 0 && run.col == 9)
//!     .unwrap();
//! match &join.kind {
//!     RunKind::Border(cell) => {
//!         assert_eq!(cell.cell_type, BorderCellType::TopJoin);
//!         assert_eq!(cell.pane, Some(PaneKey::new(0)));
//!         assert!(cell.is_marked);
//!     }
//!     other => panic!("expected border, got {other:?}"),
//! }
//! # Ok::<(), multiplexer_view::ViewError>(())
//! ```
//!
//! # Status lines and styles
//!
//! Split the client's height with [`status_bar_layout`], then pass each
//! expanded status format to [`draw_status_line`]. Read back styled slices
//! with [`StatusDrawBuffer::span_views`] and map mouse columns with
//! [`StatusDrawBuffer::range_at`]:
//!
//! ```
//! use multiplexer_text::colour::Colour;
//! use multiplexer_view::{
//!     Attributes, CellStyle, ColourMode, RangeTarget, StatusDrawBuffer,
//!     StatusDrawInput, StatusPosition, draw_status_line, status_bar_layout,
//! };
//!
//! let bar = status_bar_layout(24, 1, StatusPosition::Bottom)?;
//! assert_eq!(bar.status_row, Some(23));
//! assert_eq!(bar.window_height, 23);
//!
//! let mut status = StatusDrawBuffer::new();
//! draw_status_line(
//!     &StatusDrawInput {
//!         expanded: b"#[range=window|0 fg=green,bold]0:sh#[norange default]\
//!                     #[align=right range=right]12:00#[norange]",
//!         width: 12,
//!         base_style: CellStyle::DEFAULT,
//!         colour_mode: ColourMode::Normal,
//!     },
//!     &mut status,
//! )?;
//!
//! let spans: Vec<_> = status.span_views().collect();
//! assert_eq!(spans[0].text, b"0:sh");
//! assert_eq!(spans[0].style.fg, Colour::parse(b"green").unwrap());
//! assert_eq!(spans[0].style.attrs, Attributes::BOLD);
//! assert_eq!(spans[1].text, b"   ");
//! assert_eq!(spans[2].text, b"12:00");
//! assert_eq!(status.range_at(1).unwrap().target, RangeTarget::Window(0));
//! assert_eq!(status.range_at(10).unwrap().target, RangeTarget::Right);
//! assert_eq!(status.range_at(5), None);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Bytes, limits and reuse
//!
//! Status text, style strings, [`UserRangeName`] values and hyperlink URIs are
//! raw `&[u8]` with no promise of UTF-8. In [`draw_status_line`] and
//! [`format_width`], control bytes and invalid UTF-8 bytes are skipped instead
//! of failing.
//!
//! Keep one [`WindowViewBuffer`] and one [`StatusDrawBuffer`] per client
//! across frames. Once warmed for a given size (or pre-sized with
//! [`WindowViewBuffer::try_with_capacity`]), repeated rebuilds of the same or
//! smaller size allocate nothing. On error, the window-view builders and
//! [`draw_status_line`] leave their output buffer empty, and
//! [`ParsedStyle::apply`] leaves the style untouched.
//!
//! Every size and collection has a named maximum (`WINDOW_WIDTH_MAX`,
//! `WINDOW_HEIGHT_MAX`, `WINDOW_PANES_MAX`, `VIEW_RUNS_MAX`,
//! `STATUS_LINES_MAX`, `STATUS_INPUT_BYTES_MAX`, `STATUS_RANGES_MAX`,
//! `STATUS_LINKS_MAX`, `STYLE_INPUT_BYTES_MAX`); crossing one returns an error
//! rather than panicking.
//!
//! Every type in this crate is `Send` and `Sync`.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

mod border;
mod format_draw;
mod small_sort;
mod status_bar;
mod style;

use std::{error::Error, fmt};

use multiplexer_layout::PaneKey;

pub use border::{
    ArrowDirection, BorderCell, BorderCellType, CellRun, PaneBorderIndicators, PaneBorderLines,
    PaneBorderStatus, PaneStatusLine, RunKind, ScenePane, SceneScrollbar, SceneWindowViewInput,
    ScrollbarPartKind, ViewCapacityError, WindowViewBuffer, WindowViewInput, WindowViewOptions,
    ZOrderedPane, ZOrderedWindowViewInput, build_scene_window_view, build_window_view,
    build_window_view_z_ordered, compute_pane_status_lines, viewport_for_client,
};
pub use format_draw::{
    ByteRange, ClickableRange, ColourMode, SpanKind, SpanRangeError, StatusDrawBuffer,
    StatusDrawError, StatusDrawInput, StatusSpan, StatusSpanView, StatusSpanViews,
    draw_status_line, format_width,
};
pub use status_bar::{StatusBarLayout, StatusPosition, status_bar_layout, status_prompt_line};
pub use style::{
    Attributes, CellStyle, ParsedStyle, RangeTarget, STYLE_INPUT_BYTES_MAX, STYLE_LINK_BYTES_MAX,
    STYLE_RANGE_USER_BYTES_MAX, STYLE_TOKEN_BYTES_MAX, StyleAlign, StyleDefaultAction, StyleList,
    StyleParseError, StyleWidth, UserRangeName, parse_attributes, parse_style,
};

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());

/// Maximum window or viewport width, in cells (`10_000`, matching tmux).
pub const WINDOW_WIDTH_MAX: u32 = multiplexer_layout::WINDOW_SIZE_MAX;
/// Maximum window or viewport height, in cells (`10_000`, matching tmux).
pub const WINDOW_HEIGHT_MAX: u32 = multiplexer_layout::WINDOW_SIZE_MAX;
/// Maximum number of panes in one window view (`1_024`).
pub const WINDOW_PANES_MAX: u32 = multiplexer_layout::WINDOW_PANES_MAX;
/// Maximum number of lines in a client status bar (`5`, matching tmux).
pub const STATUS_LINES_MAX: u32 = 5;
/// Maximum number of [`CellRun`] entries in one window view (`1_048_576`).
pub const VIEW_RUNS_MAX: u32 = 1_048_576;
/// Maximum width of a rendered status line, in cells (`10_000`).
pub const STATUS_WIDTH_MAX: u32 = WINDOW_WIDTH_MAX;
/// Maximum byte length of an expanded format string passed to
/// [`draw_status_line`] or [`format_width`] (`262_144`).
pub const STATUS_INPUT_BYTES_MAX: u32 = 262_144;
/// Maximum scratch cells kept per alignment band while drawing a status line.
pub const STATUS_SCRATCH_CELLS_MAX: u32 = STATUS_INPUT_BYTES_MAX;
/// Maximum number of [`StatusSpan`] entries produced for one status line.
pub const STATUS_SPANS_MAX: u32 = STATUS_WIDTH_MAX;
/// Maximum number of [`ClickableRange`] entries produced for one status line.
pub const STATUS_RANGES_MAX: u32 = 1_024;
/// Maximum number of distinct hyperlink URIs interned in one
/// [`StatusDrawBuffer`].
pub const STATUS_LINKS_MAX: u32 = 4_096;
/// Maximum total bytes of interned hyperlink URIs in one [`StatusDrawBuffer`].
pub const STATUS_LINKS_BYTES_MAX: u32 = 65_536;
/// Maximum UTF-8 bytes stored in one status cell, combining marks included.
pub const CELL_BYTES_MAX: usize = 32;
const CELL_BYTES_MAX_U32: u32 = 32;
/// Maximum total text bytes across all spans in one [`StatusDrawBuffer`].
pub const STATUS_TEXT_BYTES_MAX: u32 = STATUS_WIDTH_MAX * CELL_BYTES_MAX_U32;

const _: () = assert!(CELL_BYTES_MAX == CELL_BYTES_MAX_U32 as usize);
const _: () = assert!(STATUS_SCRATCH_CELLS_MAX >= STATUS_WIDTH_MAX);
const _: () = assert!(STATUS_LINKS_MAX <= STATUS_LINKS_BYTES_MAX);

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<WindowViewBuffer>();
    assert_send_sync::<StatusDrawBuffer>();
    assert_send_sync::<CellRun>();
    assert_send_sync::<PaneStatusLine>();
    assert_send_sync::<StatusSpan>();
    assert_send_sync::<StatusSpanView<'static>>();
    assert_send_sync::<ClickableRange>();
    assert_send_sync::<ParsedStyle>();
    assert_send_sync::<ZOrderedPane>();
    assert_send_sync::<ScenePane>();
    assert_send_sync::<SceneScrollbar>();
    assert_send_sync::<ScrollbarPartKind>();
    assert_send_sync::<ViewError>();
    assert_send_sync::<ViewCapacityError>();
    assert_send_sync::<StatusDrawError>();
    assert_send_sync::<SpanRangeError>();
    assert_send_sync::<StyleParseError>();
};

/// Why a window-view or status-bar layout call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewError {
    /// Window or viewport width exceeded [`WINDOW_WIDTH_MAX`].
    WidthTooLarge { width: u32, max: u32 },
    /// Window, viewport or client height exceeded [`WINDOW_HEIGHT_MAX`].
    HeightTooLarge { height: u32, max: u32 },
    /// Input pane count exceeded [`WINDOW_PANES_MAX`].
    TooManyPanes { count: u32, max: u32 },
    /// Building the view would exceed [`VIEW_RUNS_MAX`] cell runs.
    TooManyRuns { max: u32 },
    /// Requested status line count exceeded [`STATUS_LINES_MAX`].
    TooManyStatusLines { lines: u32, max: u32 },
    /// A pane had zero width or height, or coordinates outside allowed bounds.
    InvalidPaneRect { pane: PaneKey },
}

impl fmt::Display for ViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WidthTooLarge { width, max } => {
                write!(f, "width {width} exceeds maximum {max}")
            }
            Self::HeightTooLarge { height, max } => {
                write!(f, "height {height} exceeds maximum {max}")
            }
            Self::TooManyPanes { count, max } => {
                write!(f, "pane count {count} exceeds maximum {max}")
            }
            Self::TooManyRuns { max } => {
                write!(f, "cell run count exceeds maximum {max}")
            }
            Self::TooManyStatusLines { lines, max } => {
                write!(f, "status line count {lines} exceeds maximum {max}")
            }
            Self::InvalidPaneRect { pane } => {
                write!(f, "pane {} has invalid rectangle", pane.raw())
            }
        }
    }
}

impl Error for ViewError {}
