//! Tiled and floating window layouts for a terminal multiplexer, matching
//! tmux.
//!
//! This crate manages a window's cell tree ([`Layout`]): splitting, resizing,
//! removing, swapping, rotating and spreading panes, applying tmux's seven
//! built-in presets, zooming a pane, managing floating and modal panes, and
//! reading or writing both classic checksummed layout strings and tmux
//! JSON layouts.
//!
//! It does no I/O, owns no PTYs, draws nothing and needs no server. You can
//! embed it on its own whenever you want tmux-style splits and pane geometry.
//!
//! # Splitting and reading back
//!
//! Start with one pane filling a window, split it along
//! [`SplitAxis::LeftRight`] or [`SplitAxis::TopBottom`], and read back each
//! pane's [`Rect`] or layout string. Every tiled split inserts a one-cell
//! border between adjacent cells.
//!
//! ```
//! use multiplexer_layout::{
//!     Layout, PaneEntry, PaneKey, Rect, SplitAxis,
//! };
//!
//! let mut layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
//! let right = layout.split(
//!     PaneKey::new(0),
//!     SplitAxis::LeftRight,
//!     PaneKey::new(1),
//! )?;
//! assert_eq!(
//!     right,
//!     Rect { x: 41, y: 0, width: 39, height: 24 },
//! );
//!
//! let bottom_right = layout.split(
//!     PaneKey::new(1),
//!     SplitAxis::TopBottom,
//!     PaneKey::new(2),
//! )?;
//! assert_eq!(
//!     bottom_right,
//!     Rect { x: 41, y: 13, width: 39, height: 11 },
//! );
//!
//! assert_eq!(
//!     layout.panes(),
//!     vec![
//!         PaneEntry {
//!             pane: PaneKey::new(0),
//!             rect: Rect { x: 0, y: 0, width: 40, height: 24 },
//!         },
//!         PaneEntry {
//!             pane: PaneKey::new(1),
//!             rect: Rect { x: 41, y: 0, width: 39, height: 12 },
//!         },
//!         PaneEntry {
//!             pane: PaneKey::new(2),
//!             rect: Rect { x: 41, y: 13, width: 39, height: 11 },
//!         },
//!     ],
//! );
//!
//! let v1 = layout.dump_v1();
//! assert_eq!(
//!     v1,
//!     "d67e,80x24,0,0{40x24,0,0,0,39x24,41,0[39x12,41,0,1,39x11,41,13,2]}",
//! );
//! # Ok::<(), multiplexer_layout::LayoutError>(())
//! ```
//!
//! # Presets, zoom and layout strings
//!
//! [`Layout::select_preset`] rearranges tiled panes into any [`Preset`].
//! [`Layout::toggle_zoom`] expands one pane to fill the window while keeping
//! the unzoomed tree saved: [`Layout::dump_v1`] and [`Layout::dump_v2`] dump
//! the saved tree, while [`Layout::dump_visible_v1`] and
//! [`Layout::dump_visible_v2`] dump what is currently visible.
//! [`Layout::select_layout`] parses either format and restores the layout.
//!
//! ```
//! use multiplexer_layout::{
//!     Change, Layout, PaneKey, Preset, Rect, SplitAxis,
//! };
//!
//! let mut layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
//! layout.split(PaneKey::new(0), SplitAxis::LeftRight, PaneKey::new(1))?;
//! layout.split(PaneKey::new(1), SplitAxis::LeftRight, PaneKey::new(2))?;
//!
//! assert_eq!(
//!     layout.select_preset(Preset::EvenHorizontal).result,
//!     Ok(Change::Applied),
//! );
//! assert_eq!(
//!     layout.pane_rect(PaneKey::new(0)),
//!     Some(Rect { x: 0, y: 0, width: 26, height: 24 }),
//! );
//!
//! let saved = layout.dump_v2(0).expect("valid v2 layout");
//! assert_eq!(
//!     layout.toggle_zoom(PaneKey::new(1)).result,
//!     Ok(Change::Applied),
//! );
//! assert_eq!(
//!     layout.pane_rect(PaneKey::new(1)),
//!     Some(Rect { x: 0, y: 0, width: 80, height: 24 }),
//! );
//! assert_eq!(
//!     layout.dump_visible_v1(),
//!     "b25e,80x24,0,0,1",
//! );
//!
//! assert_eq!(
//!     layout.select_layout(saved.as_bytes()).result,
//!     Ok(Change::Applied),
//! );
//! assert!(!layout.is_zoomed());
//! assert_eq!(layout.pane_rect(PaneKey::new(1)).map(|r| r.width), Some(26));
//! # Ok::<(), multiplexer_layout::LayoutError>(())
//! ```
//!
//! # Floating panes
//!
//! Floating panes sit above the tiled tree in front-to-back [`Layout::z_order`]
//! with signed coordinates ([`SignedRect`]), optional one-cell borders
//! ([`FloatingBorder`]), modal focus locking ([`ModalPolicy`]) and visibility
//! over zoom ([`OverZoomPolicy`]).
//!
//! ```
//! use multiplexer_layout::{
//!     Change, FloatingPaneSpec, FocusPolicy, Layout, PaneKey, PositionSpec,
//!     SignedRect, SizeSpec,
//! };
//!
//! let mut layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
//! let spec = FloatingPaneSpec {
//!     width: Some(SizeSpec::Cells(22)),
//!     height: Some(SizeSpec::Cells(10)),
//!     x: Some(PositionSpec::Cells(5)),
//!     y: Some(PositionSpec::Cells(3)),
//!     ..FloatingPaneSpec::default()
//! };
//! let floating = layout.add_floating_pane(PaneKey::new(0), spec).result?;
//! assert_eq!(
//!     layout.pane_signed_rect(floating),
//!     Some(SignedRect { x: 6, y: 4, width: 20, height: 8 }),
//! );
//! assert_eq!(
//!     layout.retile_pane(floating, FocusPolicy::Attach).result,
//!     Ok(Change::Applied),
//! );
//! assert!(!layout.is_pane_floating(floating));
//! # Ok::<(), multiplexer_layout::LayoutError>(())
//! ```
//!
//! # Limits, bytes and threads
//!
//! Operations that return an [`OperationReport`] pair their `Result` with an
//! optional [`QuirkFix`] when this crate prevents a tmux bug such as a
//! zero-sized pane, an oversize dimension or a server exit. Any operation that
//! returns `Err` leaves the [`Layout`] untouched.
//!
//! Every dimension and collection has a named ceiling: [`PANE_SIZE_MIN`] (1),
//! [`WINDOW_SIZE_MAX`] (10,000), [`WINDOW_PANES_MAX`] (1,024),
//! [`WINDOW_FLOATING_PANES_MAX`] (256), [`LAYOUT_DEPTH_MAX`] (256),
//! [`JSON_DEPTH_MAX`] (200) and [`LAYOUT_INPUT_BYTES_MAX`] (524,288). Crossing
//! any limit returns a [`LayoutError`] without changing state.
//!
//! [`Layout::select_layout`] accepts raw bytes (`&[u8]`) rather than `&str`,
//! stopping at the first NUL byte as tmux's C strings do. JSON parser errors
//! keep raw bytes in [`LayoutError::InvalidLayoutMessage`] because inputs are
//! not required to be valid UTF-8.
//!
//! [`Layout`] stores its cell arena and pane lists on the heap, so mutating
//! and cloning operations may allocate. Every type in this crate is `Send`
//! and `Sync`.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

mod floating;
mod focus;
mod json;
mod ops;
mod preset;
mod small_sort;
mod tree;
mod v1;
mod v2;
mod zoom;

use std::fmt;

use floating::{
    CascadeState, add_floating_cell_in_tree, clamp_floating_rect, compute_floating_resize_absolute,
    compute_floating_resize_relative, compute_moved_offset, compute_placement,
    compute_split_floating_rects, reorder_z_order, resolve_floating_args, set_z_order_rank,
};
pub use floating::{
    FloatPaneSpec, FloatingBorder, FloatingMoveSpec, FloatingPaneSpec, FloatingPlacement,
    FloatingResize, ModalPolicy, OverZoomPolicy, PaneState, PositionSpec, ResizeAnchor, SignedRect,
    SplitOptions, SplitScope, ZOrderMove, ZoomPolicy,
};
use focus::Focus;
use ops::{
    destroy_cell, insert_full_pane_order, insert_pane_order, insert_tile, kill_pane_in_tree,
    preview_split_rect, remove_tile, resize_pane_absolute, resize_pane_delta, resize_window_tree,
    rotate_in_tree, split_full_in_tree, split_pane_in_tree, spread_in_tree, swap_panes_in_tree,
};
use preset::apply_preset_tree;
use tree::{CellData, Minimum, Tree};
use v1::{dump_v1, select_v1};
use v2::{dump_v2, is_json_layout, select_v2};
use zoom::{
    PaneMeta, PushedZoom, ZoomState, build_zoom_live_tree, cell_z_index_before_zoom,
    cell_z_index_for_dump, check_zoom_invariants, find_meta, find_meta_mut, fix_panes_actual,
    pane_z_index_in_order, restore_zoomed_in_z_order, rotate_panes_actual, sync_over_zoom_to_saved,
};

/// Smallest width or height a pane can have, in cells.
pub const PANE_SIZE_MIN: u32 = 1;
/// Largest width or height a window or pane can have, in cells.
pub const WINDOW_SIZE_MAX: u32 = 10_000;
/// Maximum nesting depth of a cell tree, counting the root as depth 1.
pub const LAYOUT_DEPTH_MAX: usize = 256;
/// Maximum total panes in one [`Layout`], tiled and floating together.
pub const WINDOW_PANES_MAX: u32 = 1_024;
/// Maximum floating panes in one [`Layout`].
pub const WINDOW_FLOATING_PANES_MAX: u32 = 256;
/// Maximum JSON object nesting depth accepted by [`Layout::select_layout`].
pub const JSON_DEPTH_MAX: usize = 200;
/// Maximum input byte length accepted by [`Layout::select_layout`].
pub const LAYOUT_INPUT_BYTES_MAX: usize = 524_288;

const _: () = assert!(WINDOW_FLOATING_PANES_MAX <= WINDOW_PANES_MAX);
const _: () = assert!(LAYOUT_INPUT_BYTES_MAX >= 12 + 1_024 * 108 + 1_023 * 58);

/// An identifier for a pane inside a [`Layout`].
///
/// tmux formats pane ids as `%n`. Operations that allocate a pane key mint
/// sequential values from [`Layout::next_pane_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneKey(u32);

impl PaneKey {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// The axis along which a split node arranges its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SplitAxis {
    /// Children sit side by side, separated by one-cell vertical borders.
    LeftRight,
    /// Children stack top to bottom, separated by one-cell horizontal borders.
    TopBottom,
}

impl SplitAxis {
    /// Returns the perpendicular axis.
    #[must_use]
    pub const fn flip(self) -> Self {
        match self {
            Self::LeftRight => Self::TopBottom,
            Self::TopBottom => Self::LeftRight,
        }
    }
}

/// Unsigned position and size of a pane in window cells.
///
/// Coordinates start at `(0, 0)` in the top-left corner. Floating panes can
/// sit at negative offsets, which [`Layout::pane_rect`] wraps to `u32`; use
/// [`SignedRect`] and [`Layout::pane_signed_rect`] when negative coordinates
/// matter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Which side of a target pane a split places the new pane on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SplitSide {
    /// To the right of or below the target.
    After,
    /// To the left of or above the target.
    Before,
}

/// Whether an operation moves focus to the pane it creates or moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FocusPolicy {
    /// Focus the new or moved pane unless a modal pane holds focus.
    Attach,
    /// Leave focus where it is rather than focusing the new pane.
    Detach,
}

/// A requested width or height in cells or as a percentage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SizeSpec {
    /// Exact extent in cells.
    Cells(u32),
    /// Percentage of the target or window extent, rounded down to whole cells.
    Percent(u32),
}

/// Direction to cycle panes in [`Layout::rotate`] and
/// [`Layout::swap_pane_step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RotateDirection {
    /// Shift each pane toward the start of [`Layout::pane_order`] (`-U`).
    Up,
    /// Shift each pane toward the end of [`Layout::pane_order`] (`-D`).
    Down,
}

/// One of tmux's seven built-in window layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    /// `"even-horizontal"`: all tiled panes side by side with equal widths.
    EvenHorizontal,
    /// `"even-vertical"`: all tiled panes stacked with equal heights.
    EvenVertical,
    /// `"main-horizontal"`: one main pane on top, others side by side below.
    MainHorizontal,
    /// `"main-horizontal-mirrored"`: one main pane on bottom, others above.
    MainHorizontalMirrored,
    /// `"main-vertical"`: one main pane on the left, others stacked on right.
    MainVertical,
    /// `"main-vertical-mirrored"`: one main pane on the right, others on left.
    MainVerticalMirrored,
    /// `"tiled"`: tiled panes arranged in a grid of equal rows and columns.
    Tiled,
}

/// Sizing options for the main and tiled [`Preset`]s.
///
/// `Default` matches tmux's defaults: `main_width = 80`, `main_height = 24`,
/// `other_width = 0`, `other_height = 0` and `max_columns = 0` (uncapped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetOptions {
    /// Main pane width for [`Preset::MainVertical`] and its mirror
    /// (`main-pane-width`).
    pub main_width: Option<SizeSpec>,
    /// Main pane height for [`Preset::MainHorizontal`] and its mirror
    /// (`main-pane-height`).
    pub main_height: Option<SizeSpec>,
    /// Secondary region width for vertical main presets when non-zero
    /// (`other-pane-width`).
    pub other_width: Option<SizeSpec>,
    /// Secondary region height for horizontal main presets when non-zero
    /// (`other-pane-height`).
    pub other_height: Option<SizeSpec>,
    /// Maximum columns for [`Preset::Tiled`]; `0` leaves columns uncapped
    /// (`tiled-layout-max-columns`).
    pub max_columns: u32,
}

impl Default for PresetOptions {
    fn default() -> Self {
        Self {
            main_width: Some(SizeSpec::Cells(80)),
            main_height: Some(SizeSpec::Cells(24)),
            other_width: Some(SizeSpec::Cells(0)),
            other_height: Some(SizeSpec::Cells(0)),
            max_columns: 0,
        }
    }
}

/// A pane key paired with its unsigned rectangle, returned by
/// [`Layout::panes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneEntry {
    pub pane: PaneKey,
    pub rect: Rect,
}

/// Which edge of the window carries the pane status row.
///
/// The tiled panes touching that edge give up one row to it, so each keeps at
/// least two rows where other panes keep [`PANE_SIZE_MIN`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StatusRow {
    /// No pane status row.
    #[default]
    Off,
    /// The status row is drawn along the top edge.
    Top,
    /// The status row is drawn along the bottom edge.
    Bottom,
}

/// Whether panes give up columns to a scrollbar, and on which side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollbarReserve {
    /// Scrollbars take no columns from panes.
    #[default]
    Off,
    /// Every pane always shows its scrollbar along its left edge.
    Left,
    /// Every pane always shows its scrollbar along its right edge.
    Right,
}

/// Room tiled panes keep beyond [`PANE_SIZE_MIN`], set with
/// [`Layout::set_pane_reserve`].
///
/// With [`ScrollbarReserve::Left`] or [`ScrollbarReserve::Right`], no tiled
/// pane shrinks below [`PANE_SIZE_MIN`] plus the active pane's scrollbar
/// columns ([`Layout::set_pane_scrollbar`]), and a split needs room for the
/// target pane's scrollbar. With a [`StatusRow`], panes on that edge keep one
/// more row.
///
/// ```
/// use multiplexer_layout::{
///     Layout, PaneKey, PaneReserve, ScrollbarReserve, SplitAxis, StatusRow,
/// };
///
/// let mut layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
/// layout.split(PaneKey::new(0), SplitAxis::LeftRight, PaneKey::new(1))?;
/// layout.set_pane_scrollbar(PaneKey::new(0), 2)?;
/// layout.set_pane_reserve(PaneReserve {
///     scrollbars: ScrollbarReserve::Right,
///     status_row: StatusRow::Off,
/// });
/// layout.resize_window(3, 24).into_result()?;
/// assert_eq!(layout.width(), 7);
/// # Ok::<(), multiplexer_layout::LayoutError>(())
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PaneReserve {
    pub scrollbars: ScrollbarReserve,
    pub status_row: StatusRow,
}

/// Whether a layout operation changed state or had nothing to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// The operation ran and updated the layout.
    Applied,
    /// The operation was a valid no-op and left the layout unchanged.
    Noop,
}

/// A deliberate fix where this crate diverges from a tmux bug or limit.
///
/// Returned in [`OperationReport::fix`] whenever an operation takes the fixed
/// path instead of reproducing a tmux crash, zero-sized pane or invalid
/// state. Each variant carries a stable identifier via [`QuirkFix::id`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum QuirkFix {
    /// `layout.full-split-zero-rows`: reject a full split that would leave a
    /// zero-height pane.
    FullSplitZeroRows,
    /// `layout.zoomed-full-split-zero-rows`: reject a full split under
    /// [`ZoomPolicy::Preserve`] that would leave a zero-height pane in the
    /// layout saved for the zoom.
    ZoomedFullSplitZeroRows,
    /// `layout.full-split-server-exit`: reject a full split whose refit would
    /// underflow instead of crashing.
    FullSplitServerExit,
    /// `layout.tiled-narrow-rows`: reject [`Preset::Tiled`] when the window is
    /// narrower than the grid's columns and borders.
    TiledNarrowRows,
    /// `layout.tiled-narrow-server-exit`: reject [`Preset::Tiled`] when
    /// subtracting grid borders would underflow.
    TiledNarrowServerExit,
    /// `layout.json-trim-exceeds-maximum`: reject a trimmed JSON layout whose
    /// resulting window dimension exceeds [`WINDOW_SIZE_MAX`].
    JsonTrimExceedsMaximum,
    /// `limit.layout.root-exceeds-maximum`: reject a selected layout whose
    /// repaired root dimension exceeds [`WINDOW_SIZE_MAX`].
    RootExceedsMaximum,
    /// `layout.retile-narrow-neighbour`: reject [`Layout::retile_pane`] when
    /// the neighbouring subtree cannot shrink enough to make room.
    RetileNarrowNeighbour,
    /// `layout.string-empty-branch-server-exit`: reject a layout string whose
    /// bottom-right trimming reaches an empty branch.
    StringEmptyBranchServerExit,
    /// `layout.spread-squeezes-nested-split`: in [`Layout::spread`], shrink a
    /// nested split no further than its panes allow and divide the remaining
    /// space among the other children, so no pane leaves the window.
    SpreadSqueezesNestedSplit,
    /// `layout.border-status-minimum-even-vertical`: grow the window by one
    /// row when [`Preset::EvenVertical`] has no room for the [`StatusRow`].
    BorderStatusMinimumEvenVertical,
    /// `layout.main-pane-height-zero`: clamp a configured zero main-pane size
    /// to [`PANE_SIZE_MIN`] so every pane stays positive.
    MainPaneHeightZero,
    /// `layout.json-active-on-last-stack`: omit the active pane from its own
    /// last-pane stack when importing a JSON layout.
    JsonActiveOnLastStack,
    /// `layout.json-unzooms-on-error`: keep a zoomed window zoomed when a JSON
    /// [`Layout::select_layout`] fails.
    JsonUnzoomsOnError,
}

impl QuirkFix {
    /// Returns the stable dot-separated identifier for this fix.
    pub const fn id(self) -> &'static str {
        match self {
            Self::FullSplitZeroRows => "layout.full-split-zero-rows",
            Self::ZoomedFullSplitZeroRows => "layout.zoomed-full-split-zero-rows",
            Self::FullSplitServerExit => "layout.full-split-server-exit",
            Self::TiledNarrowRows => "layout.tiled-narrow-rows",
            Self::TiledNarrowServerExit => "layout.tiled-narrow-server-exit",
            Self::JsonTrimExceedsMaximum => "layout.json-trim-exceeds-maximum",
            Self::RootExceedsMaximum => "limit.layout.root-exceeds-maximum",
            Self::RetileNarrowNeighbour => "layout.retile-narrow-neighbour",
            Self::StringEmptyBranchServerExit => "layout.string-empty-branch-server-exit",
            Self::SpreadSqueezesNestedSplit => "layout.spread-squeezes-nested-split",
            Self::BorderStatusMinimumEvenVertical => "layout.border-status-minimum-even-vertical",
            Self::MainPaneHeightZero => "layout.main-pane-height-zero",
            Self::JsonActiveOnLastStack => "layout.json-active-on-last-stack",
            Self::JsonUnzoomsOnError => "layout.json-unzooms-on-error",
        }
    }
}

/// The outcome of a layout operation, paired with any [`QuirkFix`] it
/// triggered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationReport<T> {
    pub result: Result<T, LayoutError>,
    pub fix: Option<QuirkFix>,
}

impl<T> OperationReport<T> {
    pub const fn ok(value: T) -> Self {
        Self {
            result: Ok(value),
            fix: None,
        }
    }

    pub const fn err(error: LayoutError) -> Self {
        Self {
            result: Err(error),
            fix: None,
        }
    }

    pub const fn with_fix(result: Result<T, LayoutError>, fix: Option<QuirkFix>) -> Self {
        Self { result, fix }
    }

    pub const fn fix(&self) -> Option<QuirkFix> {
        self.fix
    }

    /// Returns the triggered fix as a zero- or one-element slice.
    pub fn fixes(&self) -> &[QuirkFix] {
        self.fix.as_slice()
    }

    pub fn into_result(self) -> Result<T, LayoutError> {
        self.result
    }
}

/// A declarative cell tree passed to [`Layout::from_tree`].
///
/// Every child of a [`CellSpec::Node`] must match the node's cross-axis size,
/// and the children's sizes along `axis` plus one border cell between each
/// adjacent pair must equal the node's extent along `axis`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CellSpec {
    /// A leaf cell holding one tiled pane.
    Pane {
        pane: PaneKey,
        width: u32,
        height: u32,
    },
    /// A split container holding child cells along `axis`.
    ///
    /// A non-root node may have empty `children` only when `width` and
    /// `height` are both `0`.
    Node {
        axis: SplitAxis,
        width: u32,
        height: u32,
        children: Vec<CellSpec>,
    },
}

/// Why a [`Layout`] operation failed.
///
/// Every variant formats a readable message via `Display`. Failed operations
/// leave the [`Layout`] untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// Width or height is below [`PANE_SIZE_MIN`], above [`WINDOW_SIZE_MAX`],
    /// or exceeds 1000%.
    InvalidSize,
    PaneNotFound,
    DuplicatePane,
    /// Not enough cells left to split or retile with borders and minimum sizes.
    NoSpace,
    LastPane,
    /// Cell tree nesting would exceed [`LAYOUT_DEPTH_MAX`].
    DepthLimit,
    /// Window would exceed [`WINDOW_PANES_MAX`] panes or the 8,192-cell arena.
    PaneLimit,
    /// Window would exceed [`WINDOW_FLOATING_PANES_MAX`] floating panes.
    FloatingPaneLimit,
    /// The pane-key allocator reached `u32::MAX` and cannot mint another key.
    PaneIdExhausted,
    WidthTooLarge,
    HeightTooLarge,
    /// The preset exceeds [`WINDOW_SIZE_MAX`] or does not fit the window width.
    PresetDoesNotFit,
    /// Layout input exceeds [`LAYOUT_INPUT_BYTES_MAX`] bytes.
    InputTooLarge,
    /// Classic layout string failed validation, or imported metadata is
    /// inconsistent.
    InvalidLayout,
    /// JSON layout parse or validation error carrying raw bytes (not guaranteed
    /// UTF-8).
    InvalidLayoutMessage(Vec<u8>),
    /// A JSON layout contained floating panes when passed to
    /// [`Layout::select_layout_tiled`].
    UnsupportedFloating,
    NotFloating,
    AlreadyFloating,
    ModalPaneExists,
    PaneIsModal,
    WindowZoomed,
    WindowNotZoomed,
    CannotZoomSinglePane,
    NoLastPane,
    /// Coordinate is outside `-10_001..=10_001` (or window bounds) or cannot
    /// convert between [`SignedRect`] and [`Rect`].
    InvalidPosition,
    /// Relative move or resize overflowed or pushed a floating pane out of
    /// bounds.
    InvalidAdjustment,
    SamePane,
}

impl LayoutError {
    /// Returns the raw error bytes for [`LayoutError::InvalidLayoutMessage`],
    /// or `None` for other variants.
    pub fn message_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::InvalidLayoutMessage(bytes) => Some(bytes),
            _ => None,
        }
    }
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSize => f.write_str("invalid window size"),
            Self::PaneNotFound => f.write_str("pane not found"),
            Self::DuplicatePane => f.write_str("duplicate pane"),
            Self::NoSpace => f.write_str("no space for a new pane"),
            Self::LastPane => f.write_str("cannot remove last pane"),
            Self::DepthLimit => f.write_str("layout depth limit exceeded"),
            Self::PaneLimit => f.write_str("window pane limit exceeded"),
            Self::FloatingPaneLimit => f.write_str("floating pane limit exceeded"),
            Self::PaneIdExhausted => f.write_str("pane id limit reached"),
            Self::WidthTooLarge => f.write_str("width too large"),
            Self::HeightTooLarge => f.write_str("height too large"),
            Self::PresetDoesNotFit => f.write_str("not enough space for layout"),
            Self::InputTooLarge => f.write_str("layout input too large"),
            Self::InvalidLayout => f.write_str("invalid layout"),
            Self::InvalidLayoutMessage(bytes) => f.write_str(&String::from_utf8_lossy(bytes)),
            Self::UnsupportedFloating => f.write_str("floating panes are not supported"),
            Self::NotFloating => f.write_str("pane is not floating"),
            Self::AlreadyFloating => f.write_str("pane is already floating"),
            Self::ModalPaneExists => f.write_str("window already has a modal pane"),
            Self::PaneIsModal => f.write_str("pane is modal"),
            Self::WindowZoomed => f.write_str("window is zoomed"),
            Self::WindowNotZoomed => f.write_str("window is not zoomed"),
            Self::CannotZoomSinglePane => f.write_str("cannot zoom a single pane"),
            Self::NoLastPane => f.write_str("no last pane"),
            Self::InvalidPosition => f.write_str("invalid position"),
            Self::InvalidAdjustment => f.write_str("invalid adjustment"),
            Self::SamePane => f.write_str("source and target panes must be different"),
        }
    }
}

impl std::error::Error for LayoutError {}

/// An internal invariant violation reported by [`Layout::check_invariants`].
///
/// Variants cover tree geometry (`EmptySplit`, `UnarySplit`, `ZeroSizedPane`,
/// `CrossAxisMismatch`, `SpanMismatch`), limits (`SizeExceedsMaximum`,
/// `InvalidWindowSize`, `DepthExceeded`, `PaneLimitExceeded`,
/// `FloatingLimitExceeded`, `FloatingBoundsOutOfRange`), arena integrity
/// (`ArenaLinksCorrupt`, `ArenaReachabilityMismatch`, `FreeListCorrupt`,
/// cached flag mismatches), and consistency across pane order, z-order, focus,
/// modal and zoom state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutInvariantError {
    EmptySplit,
    UnarySplit,
    ZeroSizedPane { pane: PaneKey },
    SizeExceedsMaximum { width: u32, height: u32 },
    InvalidWindowSize { width: u32, height: u32 },
    CrossAxisMismatch,
    SpanMismatch,
    DepthExceeded,
    PaneLimitExceeded { count: u32, max: u32 },
    FloatingLimitExceeded { count: u32, max: u32 },
    FloatingBoundsOutOfRange { pane: PaneKey },
    PaneCountMismatch,
    DuplicatePane { pane: PaneKey },
    InvalidNextPane { pane: PaneKey, next: u32 },
    InvalidManualSize { width: u32, height: u32 },
    ArenaLinksCorrupt,
    ArenaReachabilityMismatch { live: u32, reachable: u32 },
    FreeListCorrupt,
    EmptySplitFlagMismatch { cached: bool, actual: bool },
    FloatingFlagMismatch { cached: bool, actual: bool },
    InvalidActivePane { pane: PaneKey },
    ActiveOnLastStack { pane: PaneKey },
    InvalidLastPane { pane: PaneKey },
    DuplicateLastPane { pane: PaneKey },
    ZOrderMismatch,
    InvalidModalPane { pane: PaneKey },
    InvalidModalLastPane { pane: PaneKey },
    ZoomStateInvalid,
}

impl LayoutInvariantError {
    fn static_message(&self) -> Option<&'static str> {
        match self {
            Self::EmptySplit => Some("layout contains an empty split"),
            Self::UnarySplit => Some("layout contains a single-child split"),
            Self::CrossAxisMismatch => Some("child cross-axis size mismatches parent"),
            Self::SpanMismatch => Some("children span does not match parent"),
            Self::DepthExceeded => Some("layout depth exceeds maximum"),
            Self::PaneCountMismatch => Some("pane order does not match tree panes"),
            Self::ArenaLinksCorrupt => Some("layout arena links are corrupt"),
            Self::FreeListCorrupt => Some("layout arena free list is corrupt"),
            Self::ZOrderMismatch => Some("z-order does not match layout panes"),
            Self::ZoomStateInvalid => Some("zoom state is inconsistent with layout"),
            _ => None,
        }
    }
    fn pane_message(&self) -> Option<(&'static str, PaneKey)> {
        match *self {
            Self::ZeroSizedPane { pane } => Some(("has zero width or height", pane)),
            Self::FloatingBoundsOutOfRange { pane } => Some(("is out of bounds", pane)),
            Self::DuplicatePane { pane } => Some(("is duplicated", pane)),
            Self::InvalidActivePane { pane } => Some(("is not in layout", pane)),
            Self::ActiveOnLastStack { pane } => Some(("appears on last-pane stack", pane)),
            Self::InvalidLastPane { pane } => Some(("is not in layout (last-pane)", pane)),
            Self::DuplicateLastPane { pane } => Some(("is duplicated on last-pane stack", pane)),
            Self::InvalidModalPane { pane } => Some(("is not in layout (modal)", pane)),
            Self::InvalidModalLastPane { pane } => Some(("is invalid modal last pane", pane)),
            _ => None,
        }
    }
}

impl fmt::Display for LayoutInvariantError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(msg) = self.static_message() {
            return f.write_str(msg);
        }
        if let Some((detail, pane)) = self.pane_message() {
            return write!(f, "pane %{} {detail}", pane.raw());
        }
        match self {
            Self::SizeExceedsMaximum { width, height } => {
                write!(f, "window size {width}x{height} exceeds maximum")
            }
            Self::InvalidWindowSize { width, height } => {
                write!(f, "window size {width}x{height} is invalid")
            }
            Self::PaneLimitExceeded { count, max } => {
                write!(f, "pane count {count} exceeds maximum {max}")
            }
            Self::FloatingLimitExceeded { count, max } => {
                write!(f, "floating pane count {count} exceeds maximum {max}")
            }
            Self::InvalidNextPane { pane, next } => {
                write!(
                    f,
                    "pane %{} is not below allocator cursor {next}",
                    pane.raw()
                )
            }
            Self::InvalidManualSize { width, height } => {
                write!(f, "manual size {width}x{height} is out of bounds")
            }
            Self::ArenaReachabilityMismatch { live, reachable } => {
                write!(
                    f,
                    "layout arena live count {live} mismatches reachable {reachable}"
                )
            }
            Self::EmptySplitFlagMismatch { cached, actual } => {
                write!(
                    f,
                    "cached empty-split flag {cached} mismatches actual {actual}"
                )
            }
            Self::FloatingFlagMismatch { cached, actual } => {
                write!(
                    f,
                    "cached floating flag {cached} mismatches actual {actual}"
                )
            }
            _ => unreachable!("handled by static_message or pane_message"),
        }
    }
}

impl std::error::Error for LayoutInvariantError {}

/// A window's complete layout state: cell tree, floating panes, focus and zoom.
///
/// Adjacent tiled cells are separated by a one-cell border along their parent's
/// [`SplitAxis`]. While zoomed, the unzoomed tree stays saved and a live view
/// holds the zoomed pane plus any [`OverZoomPolicy::FloatOverZoom`] panes.
///
/// Operations that return `Err` leave the `Layout` unchanged.
///
/// ```
/// use multiplexer_layout::{Layout, PaneKey, Rect, SplitAxis};
///
/// let mut layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
/// let added = layout.split(
///     PaneKey::new(0),
///     SplitAxis::LeftRight,
///     PaneKey::new(1),
/// )?;
/// assert_eq!(added, Rect { x: 41, y: 0, width: 39, height: 24 });
/// assert_eq!(layout.pane_count(), 2);
/// # Ok::<(), multiplexer_layout::LayoutError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    tree: Tree,
    window_width: u32,
    window_height: u32,
    pane_order: Vec<PaneKey>,
    z_order: Vec<PaneKey>,
    meta: Vec<PaneMeta>,
    next_id: Option<u32>,
    manual_size: Option<(u32, u32)>,
    last_preset: Option<Preset>,
    preset_options: PresetOptions,
    focus: Focus,
    modal: Option<PaneKey>,
    modal_last: Option<PaneKey>,
    cascade: CascadeState,
    zoom: Option<ZoomState>,
    reserve: PaneReserve,
    reserve_pane: Option<PaneKey>,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Layout>();
    assert_send_sync::<LayoutError>();
    assert_send_sync::<LayoutInvariantError>();
};

impl Layout {
    /// Creates a single-pane layout of `width` by `height` cells.
    ///
    /// Sets [`Layout::active_pane`] to `pane`, initializes
    /// [`Layout::next_pane_key`] to `pane.raw().checked_add(1)`, and uses
    /// default [`PresetOptions`].
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::InvalidSize`] when `width` or `height` is
    /// outside `PANE_SIZE_MIN..=WINDOW_SIZE_MAX`.
    pub fn try_new(pane: PaneKey, width: u32, height: u32) -> Result<Self, LayoutError> {
        if !window_size_valid(width, height) {
            return Err(LayoutError::InvalidSize);
        }
        let rect = SignedRect {
            x: 0,
            y: 0,
            width,
            height,
        };
        Ok(Self {
            tree: Tree::new_single(pane, width, height),
            window_width: width,
            window_height: height,
            pane_order: vec![pane],
            z_order: vec![pane],
            meta: vec![PaneMeta {
                pane,
                actual: rect,
                border: FloatingBorder::Bordered,
                over_zoom: false,
                scrollbar: 0,
            }],
            next_id: pane.raw().checked_add(1),
            manual_size: None,
            last_preset: None,
            preset_options: PresetOptions::default(),
            focus: Focus::new(pane),
            modal: None,
            modal_last: None,
            cascade: CascadeState::default(),
            zoom: None,
            reserve: PaneReserve::default(),
            reserve_pane: None,
        })
    }

    /// Builds a tiled layout from a declarative [`CellSpec`] tree.
    ///
    /// - `next_pane`: initial allocator cursor (`None` marks it exhausted). If
    ///   `Some`, it must be strictly greater than every pane key in `root`.
    /// - `manual_size`: optional target size remembered as
    ///   [`Layout::manual_size`] that future operations refit to.
    /// - `pane_order`: explicit pane order; `None` uses depth-first tree order.
    ///   The first pane in the resulting order becomes active.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::InvalidSize`], [`LayoutError::InvalidLayout`],
    /// [`LayoutError::PaneLimit`], [`LayoutError::DepthLimit`],
    /// [`LayoutError::DuplicatePane`] or [`LayoutError::PaneNotFound`] if the
    /// tree or metadata is invalid.
    pub fn from_tree(
        root: &CellSpec,
        next_pane: Option<PaneKey>,
        manual_size: Option<(u32, u32)>,
        pane_order: Option<&[PaneKey]>,
    ) -> Result<Self, LayoutError> {
        if let Some((width, height)) = manual_size
            && !window_size_valid(width, height)
        {
            return Err(LayoutError::InvalidSize);
        }
        if let Some(given) = pane_order {
            if given.is_empty() {
                return Err(LayoutError::InvalidLayout);
            }
            if !u32::try_from(given.len()).is_ok_and(|len| len <= WINDOW_PANES_MAX) {
                return Err(LayoutError::PaneLimit);
            }
        }
        let tree = Tree::from_cell_spec(root)?;
        let tree_panes: Vec<PaneKey> = tree
            .all_panes_in_tree_order()
            .into_iter()
            .map(|(pane, _, _)| pane)
            .collect();
        if tree_panes.is_empty() {
            return Err(LayoutError::InvalidLayout);
        }
        let mut sorted_tree = tree_panes.clone();
        crate::small_sort::sort_unstable(&mut sorted_tree);
        if sorted_tree.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(LayoutError::DuplicatePane);
        }
        if let Some(next) = next_pane
            && sorted_tree
                .last()
                .is_some_and(|max| max.raw() >= next.raw())
        {
            return Err(LayoutError::InvalidLayout);
        }
        let order = match pane_order {
            Some(given) => {
                validate_pane_permutation(&sorted_tree, given)?;
                given.to_vec()
            }
            None => tree_panes,
        };
        Ok(Self::from_validated_tree(
            tree,
            order,
            next_pane,
            manual_size,
        ))
    }

    fn from_validated_tree(
        tree: Tree,
        order: Vec<PaneKey>,
        next_pane: Option<PaneKey>,
        manual_size: Option<(u32, u32)>,
    ) -> Self {
        let active = order[0];
        let root_cell = tree.cell(tree.root);
        let meta = order
            .iter()
            .map(|&pane| {
                let cid = tree.find_pane(pane).expect("pane exists in tree");
                PaneMeta {
                    pane,
                    actual: tree.cell_signed_rect(cid),
                    border: FloatingBorder::Bordered,
                    over_zoom: false,
                    scrollbar: 0,
                }
            })
            .collect();
        Self {
            tree,
            window_width: root_cell.sx,
            window_height: root_cell.sy,
            z_order: order.clone(),
            pane_order: order,
            meta,
            next_id: next_pane.map(PaneKey::raw),
            manual_size,
            last_preset: None,
            preset_options: PresetOptions::default(),
            focus: Focus::new(active),
            modal: None,
            modal_last: None,
            cascade: CascadeState::default(),
            zoom: None,
            reserve: PaneReserve::default(),
            reserve_pane: None,
        }
    }

    pub const fn width(&self) -> u32 {
        self.window_width
    }

    pub const fn height(&self) -> u32 {
        self.window_height
    }

    /// Returns the total pane count, tiled and floating, including panes
    /// hidden behind zoom.
    pub fn pane_count(&self) -> u32 {
        u32::try_from(self.pane_order.len()).expect("pane count fits u32")
    }

    /// Returns the number of floating panes in the saved layout.
    pub fn floating_pane_count(&self) -> u32 {
        self.tree.floating_pane_count()
    }

    pub const fn is_zoomed(&self) -> bool {
        self.zoom.is_some()
    }

    pub fn zoomed_pane(&self) -> Option<PaneKey> {
        self.zoom.as_ref().map(|z| z.zoomed_pane)
    }

    pub const fn modal_pane(&self) -> Option<PaneKey> {
        self.modal
    }

    fn visible_tree(&self) -> &Tree {
        match &self.zoom {
            Some(zstate) => &zstate.live_tree,
            None => &self.tree,
        }
    }

    fn visible_tree_mut(&mut self) -> &mut Tree {
        match &mut self.zoom {
            Some(zstate) => &mut zstate.live_tree,
            None => &mut self.tree,
        }
    }

    /// Returns `true` if `pane` appears in the current (possibly zoomed) view.
    ///
    /// While zoomed, only the zoomed pane and any
    /// [`OverZoomPolicy::FloatOverZoom`] panes are visible.
    pub fn is_pane_visible(&self, pane: PaneKey) -> bool {
        self.visible_tree().find_pane(pane).is_some()
    }

    /// Returns `true` if `pane` is floating in the current visible view.
    ///
    /// Returns `false` for panes hidden behind zoom and for a floating pane
    /// while it is itself zoomed. See [`Layout::is_pane_floating_with_hidden`]
    /// to include hidden floating panes.
    pub fn is_pane_floating(&self, pane: PaneKey) -> bool {
        self.visible_tree().is_pane_floating(pane)
    }

    /// Returns `true` if `pane` is floating in the visible view, or in the
    /// saved tree when hidden behind zoom.
    ///
    /// Returns `false` for the zoomed pane itself while zoomed, even if it was
    /// floating before zooming.
    pub fn is_pane_floating_with_hidden(&self, pane: PaneKey) -> bool {
        match &self.zoom {
            Some(zstate) => match zstate.live_tree.find_pane(pane) {
                Some(id) => zstate.live_tree.cell(id).is_floating_pane(),
                None => self.tree.is_pane_floating(pane),
            },
            None => self.tree.is_pane_floating(pane),
        }
    }

    fn has_visible_floating_panes(&self) -> bool {
        self.visible_tree().has_floating
    }

    fn active_is_over_zoom(&self) -> bool {
        self.is_zoomed()
            && find_meta(&self.meta, self.focus.active).is_some_and(|entry| entry.over_zoom)
            && self.is_pane_floating(self.focus.active)
    }

    /// Returns `pane`'s front-to-back stacking rank (`0` is frontmost
    /// floating).
    ///
    /// Counts visible floating panes ahead of `pane` in [`Layout::z_order`],
    /// plus `1` if `pane` is not visibly floating so tiled panes rank behind
    /// all floating panes. Returns `None` if `pane` is not in the layout.
    pub fn pane_z_index(&self, pane: PaneKey) -> Option<u32> {
        pane_z_index_in_order(&self.z_order, self.visible_tree(), pane)
    }

    /// Returns `pane`'s current rectangle with signed offsets.
    ///
    /// Reflects the zoomed geometry while zoomed, and preserves negative `x`
    /// and `y` on floating panes.
    pub fn pane_signed_rect(&self, pane: PaneKey) -> Option<SignedRect> {
        find_meta(&self.meta, pane).map(|entry| entry.actual)
    }

    /// Returns `pane`'s `(width, height)` in the saved unzoomed tree.
    pub fn pane_unzoomed_size(&self, pane: PaneKey) -> Option<(u32, u32)> {
        let id = self.tree.find_pane(pane)?;
        let cell = self.tree.cell(id);
        Some((cell.sx, cell.sy))
    }

    /// Returns `pane`'s signed rectangle in the saved unzoomed tree.
    pub fn pane_unzoomed_signed_rect(&self, pane: PaneKey) -> Option<SignedRect> {
        let id = self.tree.find_pane(pane)?;
        Some(self.tree.cell_signed_rect(id))
    }

    /// Returns a snapshot of `pane`'s geometry, visibility, focus and floating
    /// flags.
    pub fn pane_state(&self, pane: PaneKey) -> Option<PaneState> {
        let entry = find_meta(&self.meta, pane)?;
        let saved_id = self.tree.find_pane(pane)?;
        let saved_cell = self.tree.cell(saved_id);
        let z_index = self.pane_z_index(pane)?;
        Some(PaneState {
            pane,
            rect: entry.actual,
            unzoomed_width: saved_cell.sx,
            unzoomed_height: saved_cell.sy,
            floating: self.is_pane_floating(pane),
            saved_floating: saved_cell.is_floating_pane(),
            modal: self.modal == Some(pane),
            z_index,
            active: self.focus.active == pane,
            visible: self.is_pane_visible(pane),
        })
    }

    /// Returns [`PaneState`] snapshots for all panes in [`Layout::pane_order`].
    pub fn pane_states(&self) -> Vec<PaneState> {
        self.pane_order
            .iter()
            .filter_map(|&pane| self.pane_state(pane))
            .collect()
    }

    /// Returns `pane`'s current rectangle with unsigned offsets.
    ///
    /// Negative offsets on floating panes are bit-cast to `u32` (wrapping in
    /// two's complement). Use [`Layout::pane_signed_rect`] when floating panes
    /// may extend past the top or left edge.
    pub fn pane_rect(&self, pane: PaneKey) -> Option<Rect> {
        let rect = self.pane_signed_rect(pane)?;
        let x = u32::from_ne_bytes(rect.x.to_ne_bytes());
        let y = u32::from_ne_bytes(rect.y.to_ne_bytes());
        Some(Rect {
            x,
            y,
            width: rect.width,
            height: rect.height,
        })
    }

    /// Returns all panes and their [`Rect`]s in [`Layout::pane_order`].
    ///
    /// Floating panes with negative offsets wrap their coordinates to `u32`,
    /// as in [`Layout::pane_rect`]. Use [`Layout::pane_states`] for signed
    /// coordinates.
    pub fn panes(&self) -> Vec<PaneEntry> {
        if self.zoom.is_none() && !self.tree.has_floating {
            let mut tree_rects = self.tree.panes_in_tree_order();
            crate::small_sort::sort_unstable_by_key(&mut tree_rects, |&(id, _)| id);
            let mut out = Vec::with_capacity(self.pane_order.len());
            for &pane in &self.pane_order {
                if let Ok(idx) = tree_rects.binary_search_by_key(&pane, |&(id, _)| id) {
                    out.push(PaneEntry {
                        pane,
                        rect: tree_rects[idx].1,
                    });
                }
            }
            return out;
        }
        let mut out = Vec::with_capacity(self.pane_order.len());
        for &pane in &self.pane_order {
            if let Some(rect) = self.pane_rect(pane) {
                out.push(PaneEntry { pane, rect });
            }
        }
        out
    }

    /// Returns all pane keys in tmux pane-index order.
    pub fn pane_order(&self) -> &[PaneKey] {
        &self.pane_order
    }

    /// Returns all pane keys from frontmost to backmost stacking order.
    pub fn z_order(&self) -> &[PaneKey] {
        &self.z_order
    }

    pub const fn active_pane(&self) -> PaneKey {
        self.focus.active
    }

    /// Returns previously active panes, most recent first, excluding
    /// [`Layout::active_pane`].
    pub fn last_panes(&self) -> &[PaneKey] {
        &self.focus.last
    }

    /// Returns the next key auto-allocating operations will assign, or `None`
    /// if the allocator is exhausted.
    pub fn next_pane_key(&self) -> Option<PaneKey> {
        self.next_id.map(PaneKey::new)
    }

    /// Sets the pane-key allocator cursor.
    ///
    /// Passing `None` marks the allocator exhausted.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::InvalidLayout`] if `next` is `Some` and less
    /// than or equal to any pane key currently in the layout.
    pub fn set_next_pane_key(&mut self, next: Option<PaneKey>) -> Result<(), LayoutError> {
        if let Some(cursor) = next
            && self
                .pane_order
                .iter()
                .any(|pane| pane.raw() >= cursor.raw())
        {
            return Err(LayoutError::InvalidLayout);
        }
        self.next_id = next.map(PaneKey::raw);
        Ok(())
    }

    /// Returns the manual window size set by [`Layout::resize_window`] or
    /// [`Layout::from_tree`].
    ///
    /// When set, mutating operations refit the window back to this size.
    pub const fn manual_size(&self) -> Option<(u32, u32)> {
        self.manual_size
    }

    /// Returns the most recently applied [`Preset`], if any.
    pub const fn last_preset(&self) -> Option<Preset> {
        self.last_preset
    }

    pub const fn preset_options(&self) -> PresetOptions {
        self.preset_options
    }

    /// Replaces the [`PresetOptions`] used by future preset selections.
    ///
    /// Does not resize existing panes until a preset is applied.
    pub fn set_preset_options(&mut self, options: PresetOptions) {
        self.preset_options = options;
    }

    /// Replaces the active pane and last-pane stack atomically.
    ///
    /// # Errors
    ///
    /// Leaves focus unchanged and returns [`LayoutError::PaneNotFound`] if
    /// `active` or any entry in `last` is missing,
    /// [`LayoutError::DuplicatePane`] if `last` contains `active` or a
    /// duplicate, or [`LayoutError::PaneLimit`] /
    /// [`LayoutError::InvalidLayout`] if `last` is too long.
    pub fn set_focus(&mut self, active: PaneKey, last: &[PaneKey]) -> Result<(), LayoutError> {
        let Ok(last_len) = u32::try_from(last.len()) else {
            return Err(LayoutError::PaneLimit);
        };
        if last_len >= WINDOW_PANES_MAX {
            return Err(LayoutError::PaneLimit);
        }
        if last.len() >= self.pane_order.len() {
            return Err(LayoutError::InvalidLayout);
        }
        let mut sorted_order = self.pane_order.clone();
        crate::small_sort::sort_unstable(&mut sorted_order);
        if sorted_order.binary_search(&active).is_err() {
            return Err(LayoutError::PaneNotFound);
        }
        let mut seen = vec![false; sorted_order.len()];
        for &pane in last {
            if pane == active {
                return Err(LayoutError::DuplicatePane);
            }
            let Ok(idx) = sorted_order.binary_search(&pane) else {
                return Err(LayoutError::PaneNotFound);
            };
            if seen[idx] {
                return Err(LayoutError::DuplicatePane);
            }
            seen[idx] = true;
        }
        self.focus = Focus {
            active,
            last: last.to_vec(),
        };
        Ok(())
    }

    /// Returns `true` if every tiled cell meets [`PANE_SIZE_MIN`], tiles its
    /// parent, and (without floating panes) no split has fewer than two
    /// children.
    pub fn is_well_formed(&self) -> bool {
        self.tree.is_well_formed_tiled()
    }

    /// Returns `true` if the saved tree has at least one tiled pane and every
    /// tiled subtree tiles within [`WINDOW_SIZE_MAX`] and [`LAYOUT_DEPTH_MAX`].
    ///
    /// Unlike [`Layout::is_well_formed`], single-child split wrappers are
    /// accepted.
    pub fn is_tiled(&self) -> bool {
        self.tree.tiles_within_bounds()
    }

    /// Formats the saved unzoomed layout as a classic checksummed tmux layout
    /// string.
    ///
    /// Floating panes are omitted and single-child wrappers are collapsed.
    ///
    /// ```
    /// use multiplexer_layout::{Layout, PaneKey};
    ///
    /// let layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
    /// assert_eq!(layout.dump_v1(), "b25d,80x24,0,0,0");
    /// # Ok::<(), multiplexer_layout::LayoutError>(())
    /// ```
    pub fn dump_v1(&self) -> String {
        dump_v1(&self.tree)
    }

    /// Formats the current (possibly zoomed) layout as a classic checksummed
    /// tmux layout string.
    pub fn dump_visible_v1(&self) -> String {
        dump_v1(self.visible_tree())
    }

    /// Formats the saved unzoomed layout as a tmux JSON (`"V":2`) string.
    ///
    /// Adds `pane_base_index` to each pane's position in
    /// [`Layout::pane_order`] to form its `"i"` field. Returns `None` if the
    /// tree holds an empty split node or an unassigned placeholder pane from
    /// [`Layout::begin_join_pane_same_window`].
    ///
    /// ```
    /// use multiplexer_layout::{Layout, PaneKey};
    ///
    /// let layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
    /// assert_eq!(
    ///     layout.dump_v2(0).as_deref(),
    ///     Some(concat!(
    ///         r#"{"V":2,"L":{"t":"p","w":80,"h":24,"x":0,"y":0,"#,
    ///         r#""a":true,"i":0,"I":"%0"}}"#,
    ///     )),
    /// );
    /// # Ok::<(), multiplexer_layout::LayoutError>(())
    /// ```
    pub fn dump_v2(&self, pane_base_index: u32) -> Option<String> {
        let dumping_saved = self.zoom.is_some();
        dump_v2(
            &self.tree,
            &self.pane_order,
            &self.focus,
            pane_base_index,
            |pane| {
                cell_z_index_for_dump(
                    &self.z_order,
                    &self.tree,
                    self.zoom.as_ref(),
                    self.focus.active,
                    pane,
                    dumping_saved,
                )
            },
        )
    }

    /// Formats the saved unzoomed layout as JSON with each floating pane's
    /// `"z"` as it was just before the window was zoomed.
    ///
    /// Zooming a floating pane moves it behind the other floating panes, and
    /// [`Layout::dump_v2`] then ranks it first while it is the active pane.
    /// A layout change that happened before the zoom and is reported after it
    /// needs the earlier ranks, which this gives. Equal to
    /// [`Layout::dump_v2`] while the window is not zoomed or a tiled pane is
    /// zoomed.
    ///
    /// See [`Layout::dump_v2`] for `pane_base_index` and when `None` is
    /// returned.
    pub fn dump_v2_before_zoom(&self, pane_base_index: u32) -> Option<String> {
        let Some(zoom) = self.zoom.as_ref() else {
            return self.dump_v2(pane_base_index);
        };
        dump_v2(
            &self.tree,
            &self.pane_order,
            &self.focus,
            pane_base_index,
            |pane| cell_z_index_before_zoom(&self.z_order, &self.tree, zoom, pane),
        )
    }

    /// Formats the current (possibly zoomed) layout as a tmux JSON
    /// (`"V":2`) string.
    ///
    /// See [`Layout::dump_v2`] for `pane_base_index` and when `None` is
    /// returned.
    pub fn dump_visible_v2(&self, pane_base_index: u32) -> Option<String> {
        dump_v2(
            self.visible_tree(),
            &self.pane_order,
            &self.focus,
            pane_base_index,
            |pane| {
                cell_z_index_for_dump(
                    &self.z_order,
                    &self.tree,
                    self.zoom.as_ref(),
                    self.focus.active,
                    pane,
                    false,
                )
            },
        )
    }

    /// Computes the rectangle a default [`Layout::split`] on `target` along
    /// `axis` would give the new pane, without modifying the layout.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneLimit`], [`LayoutError::PaneNotFound`],
    /// [`LayoutError::AlreadyFloating`], [`LayoutError::DepthLimit`] or
    /// [`LayoutError::NoSpace`].
    pub fn preview_split(&self, target: PaneKey, axis: SplitAxis) -> Result<Rect, LayoutError> {
        preview_split_rect(&self.tree, target, axis, self.room_for(target))
    }

    fn zoom_internal(&mut self, target: PaneKey) -> Result<(), LayoutError> {
        if self.zoom.is_some() {
            return Err(LayoutError::WindowZoomed);
        }
        if self.pane_order.len() <= 1 {
            return Err(LayoutError::CannotZoomSinglePane);
        }
        if !self.pane_order.contains(&target) {
            return Err(LayoutError::PaneNotFound);
        }
        if self.focus.active != target && !self.active_is_over_zoom_unzoomed() {
            let _ = self.focus.select_with_modal(target, self.modal);
        }
        let live_tree = build_zoom_live_tree(
            &self.tree,
            &self.pane_order,
            &self.meta,
            target,
            self.window_width,
            self.window_height,
        );
        let mut floats_ahead_before = None;
        if self.tree.is_pane_floating(target)
            && let Some(pos) = self.z_order.iter().position(|&id| id == target)
        {
            let ahead = self.z_order[..pos]
                .iter()
                .filter(|&&pane| self.tree.is_pane_floating(pane))
                .count();
            floats_ahead_before =
                Some(u32::try_from(ahead).expect("a window holds fewer panes than u32::MAX"));
            self.z_order.remove(pos);
            self.z_order.push(target);
        }
        fix_panes_actual(&live_tree, &mut self.meta, None);
        self.zoom = Some(ZoomState {
            zoomed_pane: target,
            live_tree,
            floats_ahead_before,
        });
        Ok(())
    }

    fn active_is_over_zoom_unzoomed(&self) -> bool {
        find_meta(&self.meta, self.focus.active).is_some_and(|entry| entry.over_zoom)
            && self.tree.is_pane_floating(self.focus.active)
    }

    fn unzoom_internal(&mut self) -> bool {
        let Some(zstate) = self.zoom.take() else {
            return false;
        };
        sync_over_zoom_to_saved(&mut self.tree, &zstate, &self.pane_order, &self.meta);
        restore_zoomed_in_z_order(
            &mut self.z_order,
            &self.tree,
            zstate.zoomed_pane,
            self.focus.active,
        );
        fix_panes_actual(&self.tree, &mut self.meta, None);
        true
    }

    fn push_zoom(&mut self, always: bool, flag: bool) -> PushedZoom {
        let was_zoomed = self.zoomed_pane();
        let restore = flag && (always || self.is_zoomed());
        let _ = self.unzoom_internal();
        PushedZoom {
            restore,
            was_zoomed: if restore { was_zoomed } else { None },
        }
    }

    fn pop_zoom(&mut self, pushed: PushedZoom) -> bool {
        if !pushed.restore {
            return false;
        }
        let mut target = pushed.was_zoomed;
        if !self.active_is_over_zoom_unzoomed() {
            target = Some(self.focus.active);
        }
        let chosen = match target {
            Some(pane) if self.pane_order.contains(&pane) => pane,
            _ => self.focus.active,
        };
        self.zoom_internal(chosen).is_ok()
    }

    fn move_pane_to_front_if_floating(&mut self, pane: PaneKey) {
        if self.is_pane_floating(pane)
            && let Some(pos) = self.z_order.iter().position(|&id| id == pane)
        {
            self.z_order.remove(pos);
            self.z_order.insert(0, pane);
        }
    }

    fn insert_z_new_floating(&mut self, pane: PaneKey) {
        if let Some(modal_pane) = self.modal
            && let Some(pos) = self.z_order.iter().position(|&id| id == modal_pane)
        {
            self.z_order.insert(pos + 1, pane);
            return;
        }
        self.z_order.insert(0, pane);
    }

    /// Zooms `target` to fill the window, hiding other panes except
    /// [`OverZoomPolicy::FloatOverZoom`] panes.
    ///
    /// Moves focus to `target` unless an over-zoom floating pane is active.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::WindowZoomed`],
    /// [`LayoutError::CannotZoomSinglePane`] or [`LayoutError::PaneNotFound`].
    pub fn zoom(&mut self, target: PaneKey) -> OperationReport<Change> {
        match self.zoom_internal(target) {
            Ok(()) => OperationReport::ok(Change::Applied),
            Err(err) => OperationReport::err(err),
        }
    }

    /// Restores the saved unzoomed tree and syncs over-zoom floating panes.
    ///
    /// Any moves or resizes applied to [`OverZoomPolicy::FloatOverZoom`] panes
    /// while zoomed are copied back to the saved tree.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::WindowNotZoomed`] if the window is not zoomed.
    pub fn unzoom(&mut self) -> OperationReport<Change> {
        if self.unzoom_internal() {
            OperationReport::ok(Change::Applied)
        } else {
            OperationReport::err(LayoutError::WindowNotZoomed)
        }
    }

    /// Unzooms if zoomed; otherwise zooms `target`.
    ///
    /// When already zoomed, `target` is ignored and the window unzooms. On a
    /// single-pane window, returns `Ok(Change::Noop)` instead of an error.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] if not zoomed and `target` is
    /// missing.
    pub fn toggle_zoom(&mut self, target: PaneKey) -> OperationReport<Change> {
        if self.is_zoomed() {
            let _ = self.unzoom_internal();
            return OperationReport::ok(Change::Applied);
        }
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if self.pane_order.len() <= 1 {
            return OperationReport::ok(Change::Noop);
        }
        match self.zoom_internal(target) {
            Ok(()) => OperationReport::ok(Change::Applied),
            Err(err) => OperationReport::err(err),
        }
    }

    /// Splits a tiled pane in half with an explicit `new_pane` key and returns
    /// its [`Rect`].
    ///
    /// Places `new_pane` on [`SplitSide::After`] with a one-cell border
    /// between the two panes, unzooms if zoomed, leaves focus unchanged, and
    /// advances [`Layout::next_pane_key`] past `new_pane` if needed.
    ///
    /// ```
    /// use multiplexer_layout::{Layout, PaneKey, Rect, SplitAxis};
    ///
    /// let mut layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
    /// let rect = layout.split(
    ///     PaneKey::new(0),
    ///     SplitAxis::TopBottom,
    ///     PaneKey::new(1),
    /// )?;
    /// assert_eq!(rect, Rect { x: 0, y: 13, width: 80, height: 11 });
    /// # Ok::<(), multiplexer_layout::LayoutError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneLimit`], [`LayoutError::DuplicatePane`],
    /// [`LayoutError::PaneNotFound`], [`LayoutError::AlreadyFloating`],
    /// [`LayoutError::NoSpace`] or [`LayoutError::DepthLimit`].
    pub fn split(
        &mut self,
        target: PaneKey,
        axis: SplitAxis,
        new_pane: PaneKey,
    ) -> Result<Rect, LayoutError> {
        let minimum = self.minimum();
        let mut candidate = self.tree.clone();
        split_pane_in_tree(
            &mut candidate,
            target,
            axis,
            SplitSide::After,
            None,
            new_pane,
            self.room_for(target),
        )?;
        let _ = self.unzoom_internal();
        self.tree = candidate;
        insert_pane_order(&mut self.pane_order, target, new_pane, SplitSide::After);
        self.z_order.push(new_pane);
        self.meta.push(PaneMeta {
            pane: new_pane,
            actual: SignedRect {
                x: 0,
                y: 0,
                width: self.window_width,
                height: self.window_height,
            },
            border: FloatingBorder::Bordered,
            over_zoom: false,
            scrollbar: 0,
        });
        if let Some(next) = self.next_id
            && new_pane.raw() >= next
        {
            self.next_id = new_pane.raw().checked_add(1);
        }
        fix_panes_actual(&self.tree, &mut self.meta, None);
        self.refit(minimum);
        Ok(self
            .pane_rect(new_pane)
            .expect("newly split pane must exist in tree"))
    }

    /// First half of a two-step removal: unzooms and closes `pane`'s cell in
    /// the tree.
    ///
    /// Leaves `pane` in [`Layout::pane_order`], [`Layout::z_order`] and focus
    /// so you can inspect or dump the updated tree before calling
    /// [`Layout::finish_remove_pane`]. Until `finish_remove_pane` runs,
    /// [`Layout::check_invariants`] reports `PaneCountMismatch`. Most callers
    /// should use [`Layout::remove`] or [`Layout::kill_pane`].
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] or [`LayoutError::LastPane`].
    pub fn close_pane_cell(&mut self, pane: PaneKey) -> Result<(), LayoutError> {
        if !self.pane_order.contains(&pane) {
            return Err(LayoutError::PaneNotFound);
        }
        if self.pane_order.len() <= 1 {
            return Err(LayoutError::LastPane);
        }
        let _ = self.unzoom_internal();
        kill_pane_in_tree(&mut self.tree, pane)?;
        fix_panes_actual(&self.tree, &mut self.meta, None);
        if self.focus.active != pane {
            self.refit(self.minimum());
        }
        Ok(())
    }

    /// Finishes a two-step removal started by [`Layout::close_pane_cell`].
    ///
    /// Drops `pane` from [`Layout::pane_order`], [`Layout::z_order`], focus
    /// and modal tracking, and refits to [`Layout::manual_size`] if set.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] or [`LayoutError::LastPane`].
    pub fn finish_remove_pane(&mut self, pane: PaneKey) -> Result<(), LayoutError> {
        if !self.pane_order.contains(&pane) {
            return Err(LayoutError::PaneNotFound);
        }
        if self.pane_order.len() <= 1 {
            return Err(LayoutError::LastPane);
        }
        let before = self.pane_order.clone();
        self.pane_order.retain(|&id| id != pane);
        self.z_order.retain(|&id| id != pane);
        self.meta.retain(|entry| entry.pane != pane);
        self.focus.remove_with_modal(
            &before,
            &self.pane_order,
            pane,
            &mut self.modal,
            &mut self.modal_last,
        );
        self.refit(self.minimum());
        Ok(())
    }

    /// Refreshes every pane's cached rectangle from the saved unzoomed tree.
    pub fn fix_panes(&mut self) {
        fix_panes_actual(&self.tree, &mut self.meta, None);
    }

    /// Renames `from` to `to` across the tree, pane order, z-order, focus,
    /// modal and zoom state.
    ///
    /// Advances [`Layout::next_pane_key`] past `to` if needed. Does nothing
    /// when `from == to`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] if `from` is absent or
    /// [`LayoutError::DuplicatePane`] if `to` already exists.
    pub fn remap_pane_key(&mut self, from: PaneKey, to: PaneKey) -> Result<(), LayoutError> {
        if from == to {
            return Ok(());
        }
        if !self.pane_order.contains(&from) {
            return Err(LayoutError::PaneNotFound);
        }
        if self.pane_order.contains(&to) {
            return Err(LayoutError::DuplicatePane);
        }
        let map = |id: PaneKey| if id == from { to } else { id };
        self.tree.remap_pane_ids(map);
        if self.tree.unassigned_pane == Some(from) {
            self.tree.unassigned_pane = Some(to);
        }
        for id in &mut self.pane_order {
            *id = map(*id);
        }
        for id in &mut self.z_order {
            *id = map(*id);
        }
        for entry in &mut self.meta {
            entry.pane = map(entry.pane);
        }
        self.focus.active = map(self.focus.active);
        for id in &mut self.focus.last {
            *id = map(*id);
        }
        if let Some(modal) = self.modal {
            self.modal = Some(map(modal));
        }
        if let Some(modal_last) = self.modal_last {
            self.modal_last = Some(map(modal_last));
        }
        if let Some(ref mut zoom) = self.zoom {
            zoom.zoomed_pane = map(zoom.zoomed_pane);
            zoom.live_tree.remap_pane_ids(map);
        }
        if let Some(next) = self.next_id
            && to.raw() >= next
        {
            self.next_id = to.raw().checked_add(1);
        }
        Ok(())
    }

    /// Removes `pane` from the layout and gives its tiled space to a
    /// neighbour.
    ///
    /// Unzooms unless `pane` was an [`OverZoomPolicy::FloatOverZoom`] pane.
    /// Updates focus if `pane` was active or modal.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] or [`LayoutError::LastPane`].
    pub fn remove(&mut self, pane: PaneKey) -> Result<(), LayoutError> {
        if !self.pane_order.contains(&pane) {
            return Err(LayoutError::PaneNotFound);
        }
        if self.pane_order.len() <= 1 {
            return Err(LayoutError::LastPane);
        }
        let is_over_zoom = find_meta(&self.meta, pane).is_some_and(|entry| entry.over_zoom);
        let pushed = self.push_zoom(false, is_over_zoom);
        let before = self.pane_order.clone();
        kill_pane_in_tree(&mut self.tree, pane)?;
        self.pane_order.retain(|&id| id != pane);
        self.z_order.retain(|&id| id != pane);
        self.meta.retain(|entry| entry.pane != pane);
        self.focus.remove_with_modal(
            &before,
            &self.pane_order,
            pane,
            &mut self.modal,
            &mut self.modal_last,
        );
        fix_panes_actual(&self.tree, &mut self.meta, None);
        let _ = self.pop_zoom(pushed);
        self.refit(self.minimum());
        Ok(())
    }

    /// Moves focus to `pane`, unzooming if `pane` is hidden behind zoom.
    ///
    /// Same as [`Layout::select_pane_with_zoom`] with [`ZoomPolicy::Unzoom`].
    pub fn select_pane(&mut self, pane: PaneKey) -> OperationReport<Change> {
        self.select_pane_with_zoom(pane, ZoomPolicy::Unzoom)
    }

    /// Moves focus to `pane`, applying `zoom` if `pane` is hidden behind zoom.
    ///
    /// Brings a floating `pane` to the front of [`Layout::z_order`]. If
    /// another pane is modal, focus and zoom remain unchanged. Returns
    /// `Ok(Change::Noop)` if `pane` is not in the layout.
    pub fn select_pane_with_zoom(
        &mut self,
        pane: PaneKey,
        zoom: ZoomPolicy,
    ) -> OperationReport<Change> {
        if !self.pane_order.contains(&pane) {
            return OperationReport::ok(Change::Noop);
        }
        if pane == self.focus.active {
            return OperationReport::ok(Change::Applied);
        }
        let blocked_by_modal = self.modal.is_some_and(|m| m != pane);
        let visible = blocked_by_modal || self.is_pane_visible(pane);
        let pushed = if visible {
            None
        } else {
            Some(self.push_zoom(false, zoom == ZoomPolicy::Preserve))
        };
        if !blocked_by_modal {
            self.move_pane_to_front_if_floating(pane);
            let _ = self.focus.select_with_modal(pane, self.modal);
        }
        if let Some(p) = pushed {
            let _ = self.pop_zoom(p);
        }
        OperationReport::ok(Change::Applied)
    }

    /// Moves focus to the most recent pane on [`Layout::last_panes`], or the
    /// other pane in a two-pane window.
    ///
    /// Applies `zoom` if the target pane is hidden behind zoom.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::NoLastPane`] when the last-pane stack is empty
    /// and the window does not have exactly two panes.
    pub fn select_last_pane(&mut self, zoom: ZoomPolicy) -> OperationReport<Change> {
        let Some(last) = self.focus.last_candidate(&self.pane_order) else {
            return OperationReport::err(LayoutError::NoLastPane);
        };
        self.select_pane_with_zoom(last, zoom)
    }

    fn push_pane_meta(&mut self, pane: PaneKey, border: FloatingBorder, over_zoom: bool) {
        self.meta.push(PaneMeta {
            pane,
            actual: SignedRect {
                x: 0,
                y: 0,
                width: self.window_width,
                height: self.window_height,
            },
            border,
            over_zoom,
            scrollbar: 0,
        });
    }

    fn check_floating_capacity(&self, anchor: PaneKey) -> Result<(), LayoutError> {
        if self.pane_count() >= WINDOW_PANES_MAX {
            return Err(LayoutError::PaneLimit);
        }
        if self.floating_pane_count() >= WINDOW_FLOATING_PANES_MAX {
            return Err(LayoutError::FloatingPaneLimit);
        }
        let anchor_id = self
            .tree
            .find_pane(anchor)
            .ok_or(LayoutError::PaneNotFound)?;
        let has_parent = self.tree.cell(anchor_id).parent.is_some();
        if !has_parent && self.tree.max_depth() + 1 > LAYOUT_DEPTH_MAX {
            return Err(LayoutError::DepthLimit);
        }
        if !self.tree.has_spare_cells(if has_parent { 1 } else { 2 }) {
            return Err(LayoutError::PaneLimit);
        }
        Ok(())
    }

    /// Creates a new floating pane anchored to `target` in the tree and
    /// returns its allocated [`PaneKey`].
    ///
    /// Omitted `width` and `height` default to half the window width and a
    /// quarter of the window height. Omitted `x` and `y` cascade by `+4`
    /// columns and `+2` rows from the previous floating pane, resetting when
    /// no floating panes are visible or when a step would pass the window
    /// edge. With [`FloatingBorder::Bordered`], explicit sizes are outer
    /// dimensions shrunk by two cells and explicit offsets shift inward by
    /// one cell.
    ///
    /// With [`ZoomPolicy::Preserve`] the window ends zoomed on its active
    /// pane, whether or not it was zoomed before. A new pane that floats over
    /// zoom, or one made while such a pane is active in a zoomed window,
    /// keeps the window as it was instead: zoomed if it was zoomed, and not
    /// otherwise.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneIdExhausted`], [`LayoutError::PaneLimit`],
    /// [`LayoutError::FloatingPaneLimit`], [`LayoutError::PaneNotFound`],
    /// [`LayoutError::DepthLimit`], [`LayoutError::ModalPaneExists`],
    /// [`LayoutError::InvalidSize`] or [`LayoutError::InvalidPosition`].
    pub fn add_floating_pane(
        &mut self,
        target: PaneKey,
        spec: FloatingPaneSpec,
    ) -> OperationReport<PaneKey> {
        self.add_floating_pane_at(target, spec, None, None)
    }

    /// Creates a floating pane and inserts it before the specified pane in
    /// window order. If `before` is absent, appends it.
    ///
    /// `previously_zoomed` is the pane that was zoomed before the caller
    /// unzoomed the window for this call. With [`ZoomPolicy::Preserve`] it
    /// gets the zoom back when a pane that floats over zoom is active.
    ///
    /// Returns the same errors as [`Self::add_floating_pane`], including
    /// [`LayoutError::PaneNotFound`] if `before` is absent from the window.
    pub fn add_floating_pane_at(
        &mut self,
        target: PaneKey,
        spec: FloatingPaneSpec,
        before: Option<PaneKey>,
        previously_zoomed: Option<PaneKey>,
    ) -> OperationReport<PaneKey> {
        let minimum = self.minimum();
        let Some(raw_id) = self.next_id else {
            return OperationReport::err(LayoutError::PaneIdExhausted);
        };
        if let Err(err) = self.check_floating_capacity(target) {
            return OperationReport::err(err);
        }
        let index = match before {
            Some(key) => {
                let Some(index) = self.pane_order.iter().position(|&pane| pane == key) else {
                    return OperationReport::err(LayoutError::PaneNotFound);
                };
                index
            }
            None => self.pane_order.len(),
        };
        if spec.modal == ModalPolicy::Modal && self.modal.is_some() {
            return OperationReport::err(LayoutError::ModalPaneExists);
        }
        let (rect, next_cascade) = match resolve_floating_args(
            self.window_width,
            self.window_height,
            spec.border,
            None,
            spec.width,
            spec.height,
            spec.x,
            spec.y,
            self.has_visible_floating_panes(),
            self.cascade,
        ) {
            Ok(resolved) => resolved,
            Err(err) => return OperationReport::err(err),
        };
        let new_pane = PaneKey::new(raw_id);
        let over_zoom =
            spec.over_zoom == OverZoomPolicy::FloatOverZoom || spec.modal == ModalPolicy::Modal;
        let mut pushed = if over_zoom || self.active_is_over_zoom() {
            self.push_zoom(false, true)
        } else {
            self.push_zoom(true, spec.zoom == ZoomPolicy::Preserve)
        };
        pushed.was_zoomed = pushed.was_zoomed.or(previously_zoomed);
        self.cascade = next_cascade;
        let anchor_after = self.tree.find_pane(target);
        if let Err(err) = add_floating_cell_in_tree(&mut self.tree, anchor_after, new_pane, rect) {
            let _ = self.pop_zoom(pushed);
            return OperationReport::err(err);
        }
        self.next_id = raw_id.checked_add(1);
        self.pane_order.insert(index, new_pane);
        self.insert_z_new_floating(new_pane);
        self.push_pane_meta(new_pane, spec.border, over_zoom);
        let skip = (spec.zoom == ZoomPolicy::Preserve).then_some(new_pane);
        fix_panes_actual(&self.tree, &mut self.meta, skip);
        if spec.modal == ModalPolicy::Modal {
            self.modal_last = Some(self.focus.active);
            self.modal = Some(new_pane);
            self.move_pane_to_front_if_floating(new_pane);
            self.focus.select(new_pane);
        } else if spec.focus == FocusPolicy::Attach && self.modal.is_none() {
            self.focus.select(new_pane);
        }
        let _ = self.pop_zoom(pushed);
        self.refit(minimum);
        OperationReport::ok(new_pane)
    }

    /// Splits `target` and allocates the next [`PaneKey`] for the new pane.
    ///
    /// Shorthand for [`Layout::split_with`] with [`SplitScope::Target`],
    /// [`ZoomPolicy::Unzoom`] and [`FloatingBorder::Bordered`]. Works on both
    /// tiled and floating target panes.
    pub fn split_pane(
        &mut self,
        target: PaneKey,
        axis: SplitAxis,
        side: SplitSide,
        spec: Option<SizeSpec>,
        focus: FocusPolicy,
    ) -> OperationReport<PaneKey> {
        self.split_with(
            target,
            SplitOptions {
                axis,
                side,
                scope: SplitScope::Target,
                size: spec,
                focus,
                zoom: ZoomPolicy::Unzoom,
                border: FloatingBorder::Bordered,
            },
        )
    }

    /// Splits across the full window width or height (`split-window -f`) and
    /// allocates a new [`PaneKey`].
    ///
    /// Records [`QuirkFix::FullSplitZeroRows`] or
    /// [`QuirkFix::FullSplitServerExit`] when rejecting a split that would
    /// leave a zero-sized pane or underflow.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneIdExhausted`], [`LayoutError::PaneLimit`],
    /// [`LayoutError::NoSpace`] or [`LayoutError::DepthLimit`].
    pub fn split_full(
        &mut self,
        axis: SplitAxis,
        side: SplitSide,
        spec: Option<SizeSpec>,
        focus: FocusPolicy,
    ) -> OperationReport<PaneKey> {
        let minimum = self.minimum();
        let Some(raw_id) = self.next_id else {
            return OperationReport::err(LayoutError::PaneIdExhausted);
        };
        let new_pane = PaneKey::new(raw_id);
        let restore_zoom = self.active_is_over_zoom();
        let (result, fix) =
            split_full_in_tree(&self.tree, axis, side, spec, new_pane, minimum, minimum);
        match result {
            Ok(candidate) => {
                let pushed = if restore_zoom {
                    self.push_zoom(false, true)
                } else {
                    let _ = self.unzoom_internal();
                    self.push_zoom(true, false)
                };
                self.tree = candidate;
                self.next_id = raw_id.checked_add(1);
                insert_full_pane_order(&mut self.pane_order, new_pane, side);
                self.z_order.push(new_pane);
                self.meta.push(PaneMeta {
                    pane: new_pane,
                    actual: SignedRect {
                        x: 0,
                        y: 0,
                        width: self.window_width,
                        height: self.window_height,
                    },
                    border: FloatingBorder::Bordered,
                    over_zoom: false,
                    scrollbar: 0,
                });
                fix_panes_actual(&self.tree, &mut self.meta, None);
                self.focus.on_split(new_pane, focus, self.modal);
                let _ = self.pop_zoom(pushed);
                self.refit(minimum);
                OperationReport::with_fix(Ok(new_pane), fix)
            }
            Err(err) => OperationReport::with_fix(Err(err), fix),
        }
    }

    /// Splits `target` using [`SplitOptions`] and allocates a new [`PaneKey`].
    ///
    /// On a tiled `target`, splits either `target` or the full window
    /// depending on `options.scope`. On a floating `target`, places a second
    /// floating pane beside it, shrinking both if needed to stay within window
    /// margins (ignoring `options.size`). With [`ZoomPolicy::Preserve`] the
    /// window ends zoomed for either kind of target: on its active pane, or
    /// on the pane that was zoomed if the active pane floats over zoom.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneIdExhausted`], [`LayoutError::PaneLimit`],
    /// [`LayoutError::FloatingPaneLimit`], [`LayoutError::PaneNotFound`],
    /// [`LayoutError::NoSpace`] or [`LayoutError::DepthLimit`].
    pub fn split_with(
        &mut self,
        target: PaneKey,
        options: SplitOptions,
    ) -> OperationReport<PaneKey> {
        self.split_with_prior_zoom(target, options, None)
    }

    /// Splits a pane after the caller has unzoomed the window. A preserving
    /// split can restore `previously_zoomed` if an overlay holds focus.
    ///
    /// Returns the same errors as [`Self::split_with`].
    pub fn split_with_prior_zoom(
        &mut self,
        target: PaneKey,
        options: SplitOptions,
        previously_zoomed: Option<PaneKey>,
    ) -> OperationReport<PaneKey> {
        let Some(raw_id) = self.next_id else {
            return OperationReport::err(LayoutError::PaneIdExhausted);
        };
        if self.pane_count() >= WINDOW_PANES_MAX {
            return OperationReport::err(LayoutError::PaneLimit);
        }
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        let restore_zoom = self.active_is_over_zoom() && self.is_pane_visible(target);
        let target_is_floating = if restore_zoom {
            self.is_pane_floating(target)
        } else {
            self.tree.is_pane_floating(target)
        };
        if target_is_floating {
            self.split_floating_pane(
                target,
                PaneKey::new(raw_id),
                options,
                restore_zoom,
                previously_zoomed,
            )
        } else {
            self.split_tiled_pane(
                target,
                PaneKey::new(raw_id),
                options,
                restore_zoom,
                previously_zoomed,
            )
        }
    }

    fn split_floating_pane(
        &mut self,
        target: PaneKey,
        new_pane: PaneKey,
        options: SplitOptions,
        restore_zoom: bool,
        previously_zoomed: Option<PaneKey>,
    ) -> OperationReport<PaneKey> {
        let minimum = self.minimum();
        if let Err(err) = self.check_floating_capacity(target) {
            return OperationReport::err(err);
        }
        let cur_tree = if restore_zoom {
            self.visible_tree()
        } else {
            &self.tree
        };
        let Some(cur_id) = cur_tree.find_pane(target) else {
            return OperationReport::err(LayoutError::PaneNotFound);
        };
        let cur_rect = cur_tree.cell_signed_rect(cur_id);
        let (old_rect, new_rect) = match compute_split_floating_rects(
            cur_rect,
            self.window_width,
            self.window_height,
            options.border,
            options.axis,
            options.side,
            options.scope,
        ) {
            Ok(rects) => rects,
            Err(err) => return OperationReport::err(err),
        };
        let mut pushed = if restore_zoom {
            if let Some(live_id) = self.visible_tree().find_pane(target) {
                self.visible_tree_mut().set_cell_rect(live_id, old_rect);
            }
            self.push_zoom(false, true)
        } else {
            let p = self.push_zoom(true, options.zoom == ZoomPolicy::Preserve);
            if let Some(saved_id) = self.tree.find_pane(target) {
                self.tree.set_cell_rect(saved_id, old_rect);
            }
            p
        };
        pushed.was_zoomed = pushed.was_zoomed.or(previously_zoomed);
        let anchor_id = self.tree.find_pane(target);
        if let Err(err) = add_floating_cell_in_tree(&mut self.tree, anchor_id, new_pane, new_rect) {
            let _ = self.pop_zoom(pushed);
            return OperationReport::err(err);
        }
        self.next_id = new_pane.raw().checked_add(1);
        match (options.side, options.scope) {
            (SplitSide::Before, SplitScope::Full) => self.pane_order.insert(0, new_pane),
            (SplitSide::Before, SplitScope::Target) => {
                insert_pane_order(&mut self.pane_order, target, new_pane, SplitSide::Before);
            }
            (SplitSide::After, _) => self.pane_order.push(new_pane),
        }
        self.insert_z_new_floating(new_pane);
        self.push_pane_meta(new_pane, options.border, false);
        let skip = (options.zoom == ZoomPolicy::Preserve).then_some(new_pane);
        fix_panes_actual(&self.tree, &mut self.meta, skip);
        self.focus.on_split(new_pane, options.focus, self.modal);
        let _ = self.pop_zoom(pushed);
        self.refit(minimum);
        OperationReport::ok(new_pane)
    }

    fn split_tiled_candidate(
        &self,
        target: PaneKey,
        new_pane: PaneKey,
        options: SplitOptions,
    ) -> (Result<Tree, LayoutError>, Option<QuirkFix>) {
        let room = self.room_for(target);
        match options.scope {
            SplitScope::Full => {
                if self.tree.is_pane_floating(target) {
                    return (Err(LayoutError::AlreadyFloating), None);
                }
                let (result, fix) = split_full_in_tree(
                    &self.tree,
                    options.axis,
                    options.side,
                    options.size,
                    new_pane,
                    room,
                    self.minimum(),
                );
                let fix = match (fix, options.zoom) {
                    (Some(QuirkFix::FullSplitZeroRows), ZoomPolicy::Preserve) => {
                        Some(QuirkFix::ZoomedFullSplitZeroRows)
                    }
                    (fix, ZoomPolicy::Preserve | ZoomPolicy::Unzoom) => fix,
                };
                (result, fix)
            }
            SplitScope::Target => {
                let mut candidate = self.tree.clone();
                let result = split_pane_in_tree(
                    &mut candidate,
                    target,
                    options.axis,
                    options.side,
                    options.size,
                    new_pane,
                    room,
                );
                (result.map(|()| candidate), None)
            }
        }
    }

    fn split_tiled_pane(
        &mut self,
        target: PaneKey,
        new_pane: PaneKey,
        options: SplitOptions,
        restore_zoom: bool,
        previously_zoomed: Option<PaneKey>,
    ) -> OperationReport<PaneKey> {
        let minimum = self.minimum();
        let (candidate, fix) = match self.split_tiled_candidate(target, new_pane, options) {
            (Ok(candidate), fix) => (candidate, fix),
            (Err(err), fix) => return OperationReport::with_fix(Err(err), fix),
        };
        let mut pushed = if restore_zoom {
            self.push_zoom(false, true)
        } else {
            let _ = self.unzoom_internal();
            self.push_zoom(true, options.zoom == ZoomPolicy::Preserve)
        };
        pushed.was_zoomed = pushed.was_zoomed.or(previously_zoomed);
        self.tree = candidate;
        self.next_id = new_pane.raw().checked_add(1);
        match options.scope {
            SplitScope::Full => {
                insert_full_pane_order(&mut self.pane_order, new_pane, options.side);
            }
            SplitScope::Target => {
                insert_pane_order(&mut self.pane_order, target, new_pane, options.side);
            }
        }
        self.z_order.push(new_pane);
        self.meta.push(PaneMeta {
            pane: new_pane,
            actual: SignedRect {
                x: 0,
                y: 0,
                width: self.window_width,
                height: self.window_height,
            },
            border: options.border,
            over_zoom: false,
            scrollbar: 0,
        });
        let skip = (options.zoom == ZoomPolicy::Preserve).then_some(new_pane);
        fix_panes_actual(&self.tree, &mut self.meta, skip);
        self.focus.on_split(new_pane, options.focus, self.modal);
        let _ = self.pop_zoom(pushed);
        self.refit(minimum);
        OperationReport::with_fix(Ok(new_pane), fix)
    }

    /// Moves a visibly floating pane to explicit coordinates and/or by a
    /// relative offset.
    ///
    /// Returns `Ok(Change::Noop)` if the resulting coordinates match the
    /// current ones.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`], [`LayoutError::NotFloating`],
    /// [`LayoutError::InvalidPosition`] or [`LayoutError::InvalidAdjustment`].
    pub fn move_floating_pane(
        &mut self,
        target: PaneKey,
        spec: FloatingMoveSpec,
    ) -> OperationReport<Change> {
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if !self.is_pane_floating(target) {
            return OperationReport::err(LayoutError::NotFloating);
        }
        let border =
            find_meta(&self.meta, target).map_or(FloatingBorder::Bordered, |entry| entry.border);
        let cell_id = self
            .visible_tree()
            .find_pane(target)
            .expect("floating pane exists in visible tree");
        let cur = self.visible_tree().offset(cell_id);
        let (nx, ny) =
            match compute_moved_offset(cur, self.window_width, self.window_height, border, spec) {
                Ok(pos) => pos,
                Err(err) => return OperationReport::err(err),
            };
        if (nx, ny) == cur {
            return OperationReport::ok(Change::Noop);
        }
        self.visible_tree_mut().set_offset(cell_id, nx, ny);
        let tree_snapshot = self.visible_tree().clone();
        fix_panes_actual(&tree_snapshot, &mut self.meta, None);
        OperationReport::ok(Change::Applied)
    }

    /// Snaps a visibly floating pane to a named [`FloatingPlacement`] anchor
    /// within the window, accounting for its border padding.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] or [`LayoutError::NotFloating`].
    pub fn place_floating_pane(
        &mut self,
        target: PaneKey,
        placement: FloatingPlacement,
    ) -> OperationReport<Change> {
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if !self.is_pane_floating(target) {
            return OperationReport::err(LayoutError::NotFloating);
        }
        let border =
            find_meta(&self.meta, target).map_or(FloatingBorder::Bordered, |entry| entry.border);
        let cell_id = self
            .visible_tree()
            .find_pane(target)
            .expect("floating pane exists in visible tree");
        let rect = self.visible_tree().cell_signed_rect(cell_id);
        let (nx, ny) = compute_placement(
            self.window_width,
            self.window_height,
            rect.width,
            rect.height,
            border,
            placement,
        );
        if (nx, ny) != (rect.x, rect.y) {
            self.visible_tree_mut().set_offset(cell_id, nx, ny);
            let tree_snapshot = self.visible_tree().clone();
            fix_panes_actual(&tree_snapshot, &mut self.meta, None);
        }
        OperationReport::ok(Change::Applied)
    }

    /// Changes a visibly floating pane's stacking position in
    /// [`Layout::z_order`].
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] or [`LayoutError::NotFloating`].
    pub fn reorder_floating_pane(
        &mut self,
        target: PaneKey,
        movement: ZOrderMove,
    ) -> OperationReport<Change> {
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if !self.is_pane_floating(target) {
            return OperationReport::err(LayoutError::NotFloating);
        }
        let saved = self.tree.clone();
        let zoom = self.zoom.clone();
        let vis_check = |pane: PaneKey| match &zoom {
            Some(z) => z.live_tree.find_pane(pane).is_some(),
            None => saved.find_pane(pane).is_some(),
        };
        let vis_float = |pane: PaneKey| match &zoom {
            Some(z) => z.live_tree.is_pane_floating(pane),
            None => saved.is_pane_floating(pane),
        };
        let hidden_float = |pane: PaneKey| match &zoom {
            Some(z) => match z.live_tree.find_pane(pane) {
                Some(id) => z.live_tree.cell(id).is_floating_pane(),
                None => saved.is_pane_floating(pane),
            },
            None => saved.is_pane_floating(pane),
        };
        reorder_z_order(
            &mut self.z_order,
            target,
            movement,
            vis_check,
            vis_float,
            hidden_float,
        );
        OperationReport::ok(Change::Applied)
    }

    /// Moves a visibly floating pane to zero-based stacking rank `z_index`
    /// among visible floating panes.
    ///
    /// A `z_index` past the last visible floating pane places `target` behind
    /// all other floating panes while keeping it ahead of tiled panes.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] or [`LayoutError::NotFloating`].
    pub fn set_floating_z_index(
        &mut self,
        target: PaneKey,
        z_index: u32,
    ) -> OperationReport<Change> {
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if !self.is_pane_floating(target) {
            return OperationReport::err(LayoutError::NotFloating);
        }
        let saved = self.tree.clone();
        let zoom = self.zoom.clone();
        let vis_check = |pane: PaneKey| match &zoom {
            Some(z) => z.live_tree.find_pane(pane).is_some(),
            None => saved.find_pane(pane).is_some(),
        };
        let hidden_float = |pane: PaneKey| match &zoom {
            Some(z) => match z.live_tree.find_pane(pane) {
                Some(id) => z.live_tree.cell(id).is_floating_pane(),
                None => saved.is_pane_floating(pane),
            },
            None => saved.is_pane_floating(pane),
        };
        set_z_order_rank(&mut self.z_order, target, z_index, vis_check, hidden_float);
        OperationReport::ok(Change::Applied)
    }

    /// Resizes a visibly floating pane by `delta` cells along `axis`,
    /// anchoring either edge.
    ///
    /// With [`ResizeAnchor::Start`], `x` or `y` shifts by `-delta` so the far
    /// edge stays put; with [`ResizeAnchor::End`], the origin stays put.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`], [`LayoutError::NotFloating`] or
    /// [`LayoutError::InvalidAdjustment`].
    pub fn resize_floating_pane(
        &mut self,
        target: PaneKey,
        axis: SplitAxis,
        delta: i64,
        anchor: ResizeAnchor,
    ) -> OperationReport<Change> {
        let result = self.edit_floating_pane_cell(
            target,
            FloatingResize::Relative {
                axis,
                delta,
                anchor,
            },
        );
        if result.is_ok() {
            self.fit_floating_pane_resize(target);
        }
        OperationReport::with_fix(result.map(|()| Change::Applied), None)
    }

    /// Sets a visibly floating pane's width or height to `size`.
    ///
    /// For [`FloatingBorder::Bordered`] panes, sizes of at least
    /// `PANE_SIZE_MIN + 2` have two cells subtracted for the border.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`], [`LayoutError::NotFloating`],
    /// [`LayoutError::WidthTooLarge`], [`LayoutError::HeightTooLarge`] or
    /// [`LayoutError::InvalidSize`].
    pub fn resize_floating_pane_to(
        &mut self,
        target: PaneKey,
        axis: SplitAxis,
        size: SizeSpec,
    ) -> OperationReport<Change> {
        let result = self.edit_floating_pane_cell(target, FloatingResize::Absolute { axis, size });
        if result.is_ok() {
            self.fit_floating_pane_resize(target);
        }
        OperationReport::with_fix(result.map(|()| Change::Applied), None)
    }

    /// Resizes a floating cell without fitting the pane rectangles.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::resize_floating_pane`] or
    /// [`Self::resize_floating_pane_to`], depending on `resize`.
    pub fn edit_floating_pane_cell(
        &mut self,
        target: PaneKey,
        resize: FloatingResize,
    ) -> Result<(), LayoutError> {
        if !self.pane_order.contains(&target) {
            return Err(LayoutError::PaneNotFound);
        }
        if !self.is_pane_floating(target) {
            return Err(LayoutError::NotFloating);
        }
        let cell_id = self
            .visible_tree()
            .find_pane(target)
            .expect("floating pane exists in visible tree");
        match resize {
            FloatingResize::Absolute { axis, size } => {
                let border = find_meta(&self.meta, target)
                    .map_or(FloatingBorder::Bordered, |entry| entry.border);
                let extent = match axis {
                    SplitAxis::LeftRight => self.window_width,
                    SplitAxis::TopBottom => self.window_height,
                };
                let next_size = compute_floating_resize_absolute(extent, border, axis, size)?;
                self.visible_tree_mut()
                    .cell_mut(cell_id)
                    .set_extent(axis, next_size);
            }
            FloatingResize::Relative {
                axis,
                delta,
                anchor,
            } => {
                let current = self.visible_tree().cell_signed_rect(cell_id);
                let updated = compute_floating_resize_relative(current, axis, delta, anchor)?;
                self.visible_tree_mut().set_cell_rect(cell_id, updated);
            }
        }
        Ok(())
    }

    /// Fits the pane rectangles after one or more floating cell resizes.
    pub fn fit_floating_pane_resize(&mut self, target: PaneKey) {
        let tree = self.visible_tree();
        if tree
            .find_pane(target)
            .is_some_and(|cell| tree.cell(cell).parent.is_some())
        {
            self.visible_tree_mut().fix_offsets();
        }
        let tree_snapshot = self.visible_tree().clone();
        fix_panes_actual(&tree_snapshot, &mut self.meta, None);
    }

    /// Fits every visible pane's rectangle to its cell.
    ///
    /// Panes hidden by a zoom keep the rectangle they had. tmux does this when
    /// a pane status or scrollbar option changes, which also settles a
    /// floating cell left edited by a failed [`Layout::resize_pane_cmd`].
    ///
    /// ```
    /// use multiplexer_layout::{
    ///     FloatingPaneSpec, FloatingResize, FocusPolicy, Layout, PaneKey, ResizeAnchor, SplitAxis,
    /// };
    ///
    /// let mut layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
    /// let spec = FloatingPaneSpec {
    ///     focus: FocusPolicy::Detach,
    ///     ..FloatingPaneSpec::default()
    /// };
    /// let floating = layout.add_floating_pane(PaneKey::new(0), spec).into_result()?;
    /// layout.edit_floating_pane_cell(
    ///     floating,
    ///     FloatingResize::Relative {
    ///         axis: SplitAxis::LeftRight,
    ///         delta: 3,
    ///         anchor: ResizeAnchor::Start,
    ///     },
    /// )?;
    /// let width = |layout: &Layout| layout.pane_signed_rect(floating).map(|rect| rect.width);
    /// assert_eq!(width(&layout), Some(40));
    /// layout.fit_panes();
    /// assert_eq!(width(&layout), Some(43));
    /// # Ok::<(), multiplexer_layout::LayoutError>(())
    /// ```
    pub fn fit_panes(&mut self) {
        let tree_snapshot = self.visible_tree().clone();
        fix_panes_actual(&tree_snapshot, &mut self.meta, None);
    }

    /// Detaches a tiled pane into a floating pane and gives its tiled space to
    /// a neighbour.
    ///
    /// Reuses the pane's saved floating geometry from a prior
    /// [`Layout::retile_pane`] for any `None` fields in `spec`, and brings
    /// `target` to the front of [`Layout::z_order`].
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`], [`LayoutError::PaneIsModal`],
    /// [`LayoutError::AlreadyFloating`], [`LayoutError::WindowZoomed`],
    /// [`LayoutError::FloatingPaneLimit`], [`LayoutError::InvalidSize`] or
    /// [`LayoutError::InvalidPosition`].
    pub fn float_pane(&mut self, target: PaneKey, spec: FloatPaneSpec) -> OperationReport<Change> {
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if self.modal == Some(target) {
            return OperationReport::err(LayoutError::PaneIsModal);
        }
        if self.is_pane_floating(target) {
            return OperationReport::err(LayoutError::AlreadyFloating);
        }
        if self.is_zoomed() {
            return OperationReport::err(LayoutError::WindowZoomed);
        }
        if self.floating_pane_count() >= WINDOW_FLOATING_PANES_MAX {
            return OperationReport::err(LayoutError::FloatingPaneLimit);
        }
        let cell_id = self
            .tree
            .find_pane(target)
            .expect("target pane exists in tree");
        let saved_fg = self.tree.saved_floating(cell_id);
        let (rect, next_cascade) = match resolve_floating_args(
            self.window_width,
            self.window_height,
            spec.border,
            saved_fg,
            spec.width,
            spec.height,
            spec.x,
            spec.y,
            self.has_visible_floating_panes(),
            self.cascade,
        ) {
            Ok(resolved) => resolved,
            Err(err) => return OperationReport::err(err),
        };
        self.cascade = next_cascade;
        self.tree.set_saved_floating(cell_id, Some(rect));
        remove_tile(&mut self.tree, cell_id);
        self.tree.set_cell_rect(cell_id, rect);
        self.tree.set_floating(cell_id, true);
        if let Some(pos) = self.z_order.iter().position(|&id| id == target) {
            self.z_order.remove(pos);
        }
        self.z_order.insert(0, target);
        if spec.focus == FocusPolicy::Attach {
            let _ = self.focus.select_with_modal(target, self.modal);
        }
        self.tree.fix_offsets();
        fix_panes_actual(&self.tree, &mut self.meta, None);
        OperationReport::ok(Change::Applied)
    }

    /// Moves a floating pane back into the tiled tree and saves its floating
    /// geometry.
    ///
    /// Unzooms if zoomed. Records [`QuirkFix::RetileNarrowNeighbour`] if the
    /// neighbouring subtree cannot shrink enough to make room.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`], [`LayoutError::PaneIsModal`],
    /// [`LayoutError::NotFloating`] or [`LayoutError::NoSpace`].
    pub fn retile_pane(&mut self, target: PaneKey, focus: FocusPolicy) -> OperationReport<Change> {
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if self.modal == Some(target) {
            return OperationReport::err(LayoutError::PaneIsModal);
        }
        if !self.tree.is_pane_floating(target) {
            return OperationReport::err(LayoutError::NotFloating);
        }
        let minimum = self.minimum();
        let mut candidate = self.clone();
        let _ = candidate.unzoom_internal();
        let cell_id = candidate
            .tree
            .find_pane(target)
            .expect("target exists in tree");
        let cur_rect = candidate.tree.cell_signed_rect(cell_id);
        candidate.tree.set_saved_floating(cell_id, Some(cur_rect));
        let (res, fix) = insert_tile(
            &mut candidate.tree,
            cell_id,
            candidate.window_width,
            candidate.window_height,
            minimum,
            |pane| self.room_for(pane),
        );
        if let Err(err) = res {
            return OperationReport::with_fix(Err(err), fix);
        }
        candidate.tree.set_floating(cell_id, false);
        if let Some(pos) = candidate.z_order.iter().position(|&id| id == target) {
            candidate.z_order.remove(pos);
        }
        candidate.z_order.push(target);
        if focus == FocusPolicy::Attach {
            let _ = candidate.focus.select_with_modal(target, candidate.modal);
        }
        candidate.tree.fix_offsets();
        fix_panes_actual(&candidate.tree, &mut candidate.meta, None);
        *self = candidate;
        OperationReport::with_fix(Ok(Change::Applied), fix)
    }

    fn plan_tiled_join(
        tree: &Tree,
        target: PaneKey,
        inserted: PaneKey,
        options: SplitOptions,
        room: Minimum,
        minimum: Minimum,
    ) -> (Result<Tree, LayoutError>, Option<QuirkFix>) {
        if tree.is_pane_floating(target) {
            return (Err(LayoutError::AlreadyFloating), None);
        }
        match options.scope {
            SplitScope::Full => split_full_in_tree(
                tree,
                options.axis,
                options.side,
                options.size,
                inserted,
                room,
                minimum,
            ),
            SplitScope::Target => {
                let mut next = tree.clone();
                let res = split_pane_in_tree(
                    &mut next,
                    target,
                    options.axis,
                    options.side,
                    options.size,
                    inserted,
                    room,
                );
                (res.map(|()| next), None)
            }
        }
    }

    /// Two-step same-window join: sets `self` to the intermediate layout and
    /// returns the finished `Layout`.
    ///
    /// On success, `self` holds tmux's intermediate tree (with `source`'s old
    /// cell removed and an unassigned placeholder cell at `target`) so a host
    /// can dump the intermediate layout before replacing `self` with the
    /// returned `Layout`. Most callers should use [`Layout::join_pane`].
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`], [`LayoutError::PaneIsModal`],
    /// [`LayoutError::SamePane`], [`LayoutError::AlreadyFloating`],
    /// [`LayoutError::NoSpace`], [`LayoutError::DepthLimit`] or
    /// [`LayoutError::PaneLimit`].
    pub fn begin_join_pane_same_window(
        &mut self,
        source: PaneKey,
        target: PaneKey,
        options: SplitOptions,
    ) -> OperationReport<Self> {
        let minimum = self.minimum();
        if !self.pane_order.contains(&source) || !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if self.modal == Some(source) || self.modal == Some(target) {
            return OperationReport::err(LayoutError::PaneIsModal);
        }
        if source == target {
            return OperationReport::err(LayoutError::SamePane);
        }
        let mut candidate = self.clone();
        let _ = candidate.unzoom_internal();
        if candidate.tree.find_pane(source).is_none() {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        let placeholder = unused_pane_key(&candidate.pane_order);
        let (res, fix) = Self::plan_tiled_join(
            &candidate.tree,
            target,
            placeholder,
            options,
            self.room_for(target),
            minimum,
        );
        let mut next_tree = match res {
            Ok(tree) => tree,
            Err(err) => return OperationReport::with_fix(Err(err), fix),
        };
        if let Some(old_src_id) = next_tree.find_pane(source) {
            destroy_cell(&mut next_tree, old_src_id);
        }
        next_tree.fix_offsets();
        let mut inter_tree = next_tree.clone();
        inter_tree.unassigned_pane = Some(placeholder);
        next_tree.remap_pane_ids(|id| if id == placeholder { source } else { id });
        next_tree.fix_offsets();
        candidate.tree = next_tree;
        candidate.pane_order.retain(|&id| id != source);
        candidate.z_order.retain(|&id| id != source);
        insert_pane_order(&mut candidate.pane_order, target, source, options.side);
        insert_pane_order(&mut candidate.z_order, target, source, options.side);
        fix_panes_actual(&candidate.tree, &mut candidate.meta, None);
        if options.focus == FocusPolicy::Attach {
            let _ = candidate.focus.select_with_modal(source, candidate.modal);
        }
        candidate.refit(minimum);
        self.tree = inter_tree;
        self.zoom = None;
        OperationReport::with_fix(Ok(candidate), fix)
    }

    /// Moves `source` to split tiled `target` within the same window
    /// (`join-pane`).
    ///
    /// If `source == target` and `source` is floating, delegates to
    /// [`Layout::retile_pane`]; if tiled, returns [`LayoutError::SamePane`].
    /// Unzooms if zoomed.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`], [`LayoutError::PaneIsModal`],
    /// [`LayoutError::SamePane`], [`LayoutError::AlreadyFloating`],
    /// [`LayoutError::NoSpace`], [`LayoutError::DepthLimit`] or
    /// [`LayoutError::PaneLimit`].
    pub fn join_pane(
        &mut self,
        source: PaneKey,
        target: PaneKey,
        options: SplitOptions,
    ) -> OperationReport<Change> {
        let minimum = self.minimum();
        if !self.pane_order.contains(&source) || !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if self.modal == Some(source) || self.modal == Some(target) {
            return OperationReport::err(LayoutError::PaneIsModal);
        }
        if source == target {
            if self.tree.is_pane_floating(source) {
                return self.retile_pane(source, options.focus);
            }
            return OperationReport::err(LayoutError::SamePane);
        }
        let mut candidate = self.clone();
        let _ = candidate.unzoom_internal();
        let Some(old_src_id) = candidate.tree.find_pane(source) else {
            return OperationReport::err(LayoutError::PaneNotFound);
        };
        let placeholder = unused_pane_key(&candidate.pane_order);
        let old_src_floating = candidate.tree.cell(old_src_id).is_floating_pane();
        candidate.tree.cell_mut(old_src_id).data = CellData::Pane {
            pane: placeholder,
            floating: old_src_floating,
        };
        let (res, fix) = Self::plan_tiled_join(
            &candidate.tree,
            target,
            source,
            options,
            self.room_for(target),
            minimum,
        );
        let next_tree = match res {
            Ok(tree) => tree,
            Err(err) => return OperationReport::with_fix(Err(err), fix),
        };
        candidate.tree = next_tree;
        if let Some(dead_id) = candidate.tree.find_pane(placeholder) {
            destroy_cell(&mut candidate.tree, dead_id);
        }
        candidate.pane_order.retain(|&id| id != source);
        candidate.z_order.retain(|&id| id != source);
        insert_pane_order(&mut candidate.pane_order, target, source, options.side);
        insert_pane_order(&mut candidate.z_order, target, source, options.side);
        candidate.tree.fix_offsets();
        fix_panes_actual(&candidate.tree, &mut candidate.meta, None);
        if options.focus == FocusPolicy::Attach {
            let _ = candidate.focus.select_with_modal(source, candidate.modal);
        }
        candidate.refit(minimum);
        *self = candidate;
        OperationReport::with_fix(Ok(Change::Applied), fix)
    }

    /// Inserts a pane from another window by splitting tiled `target`,
    /// returning `new_pane`.
    ///
    /// Unzooms if zoomed and advances [`Layout::next_pane_key`] past
    /// `new_pane` if needed.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneLimit`], [`LayoutError::DuplicatePane`],
    /// [`LayoutError::PaneNotFound`], [`LayoutError::PaneIsModal`],
    /// [`LayoutError::AlreadyFloating`], [`LayoutError::NoSpace`] or
    /// [`LayoutError::DepthLimit`].
    pub fn join_external_pane(
        &mut self,
        new_pane: PaneKey,
        target: PaneKey,
        options: SplitOptions,
    ) -> OperationReport<PaneKey> {
        let minimum = self.minimum();
        if self.pane_count() >= WINDOW_PANES_MAX {
            return OperationReport::err(LayoutError::PaneLimit);
        }
        if self.pane_order.contains(&new_pane) {
            return OperationReport::err(LayoutError::DuplicatePane);
        }
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if self.modal == Some(target) {
            return OperationReport::err(LayoutError::PaneIsModal);
        }
        let mut candidate = self.clone();
        let _ = candidate.unzoom_internal();
        let (res, fix) = Self::plan_tiled_join(
            &candidate.tree,
            target,
            new_pane,
            options,
            self.room_for(target),
            minimum,
        );
        let next_tree = match res {
            Ok(tree) => tree,
            Err(err) => return OperationReport::with_fix(Err(err), fix),
        };
        candidate.tree = next_tree;
        if let Some(next) = candidate.next_id
            && new_pane.raw() >= next
        {
            candidate.next_id = new_pane.raw().checked_add(1);
        }
        insert_pane_order(&mut candidate.pane_order, target, new_pane, options.side);
        insert_pane_order(&mut candidate.z_order, target, new_pane, options.side);
        candidate.push_pane_meta(new_pane, options.border, false);
        candidate.tree.fix_offsets();
        fix_panes_actual(&candidate.tree, &mut candidate.meta, None);
        if options.focus == FocusPolicy::Attach {
            let _ = candidate.focus.select_with_modal(new_pane, candidate.modal);
        }
        candidate.refit(minimum);
        *self = candidate;
        OperationReport::with_fix(Ok(new_pane), fix)
    }

    /// Resizes `target` by `delta` cells along `axis` (positive grows,
    /// negative shrinks).
    ///
    /// For floating panes, delegates to [`Layout::resize_floating_pane`] with
    /// [`ResizeAnchor::End`]. For tiled panes, unzooms and transfers cells
    /// with sibling donors along `axis`, returning `Ok(Change::Noop)` if
    /// `target` is missing or has no ancestor split along `axis`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::InvalidAdjustment`] if a floating resize goes
    /// out of bounds.
    pub fn resize_pane(
        &mut self,
        target: PaneKey,
        axis: SplitAxis,
        delta: i64,
    ) -> OperationReport<Change> {
        let minimum = self.minimum();
        if !self.pane_order.contains(&target) {
            return OperationReport::ok(Change::Noop);
        }
        if self.is_pane_floating(target) {
            return self.resize_floating_pane(target, axis, delta, ResizeAnchor::End);
        }
        let mut candidate = self.clone();
        let _ = candidate.unzoom_internal();
        if candidate.is_pane_floating(target) {
            let report = candidate.resize_floating_pane(target, axis, delta, ResizeAnchor::End);
            if report.result.is_ok() {
                *self = candidate;
            }
            return report;
        }
        let change = resize_pane_delta(&mut candidate.tree, target, axis, delta, minimum);
        if change == Change::Applied {
            fix_panes_actual(&candidate.tree, &mut candidate.meta, None);
            candidate.refit(minimum);
        }
        *self = candidate;
        OperationReport::ok(change)
    }

    /// Drags the tiled border near `(lx, ly)` to `(x, y)`.
    ///
    /// Searches `(lx, ly)` and its four orthogonal neighbours for tiled split
    /// borders and shifts matching horizontal or vertical splits by
    /// `(x - lx, y - ly)`. Returns `Ok(Change::Noop)` while zoomed or when no
    /// border matches.
    pub fn resize_by_border(
        &mut self,
        lx: u32,
        ly: u32,
        x: u32,
        y: u32,
    ) -> OperationReport<Change> {
        let minimum = self.minimum();
        if self.zoom.is_some() {
            return OperationReport::ok(Change::Noop);
        }
        let mut candidate = self.clone();
        let change = ops::resize_by_border(&mut candidate.tree, lx, ly, x, y, minimum);
        if change == Change::Applied {
            fix_panes_actual(&candidate.tree, &mut candidate.meta, None);
            candidate.refit(minimum);
            *self = candidate;
        }
        OperationReport::ok(change)
    }

    /// Resizes `target` along `axis` to an absolute cell count or percentage
    /// of the window extent.
    ///
    /// Delegates floating targets to [`Layout::resize_floating_pane_to`].
    /// Unzooms tiled targets; returns `Ok(Change::Noop)` if `target` is
    /// missing (when `size` is in bounds) or has no ancestor split along
    /// `axis`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::WidthTooLarge`], [`LayoutError::HeightTooLarge`]
    /// or [`LayoutError::InvalidSize`].
    pub fn resize_pane_to(
        &mut self,
        target: PaneKey,
        axis: SplitAxis,
        size: SizeSpec,
    ) -> OperationReport<Change> {
        let minimum = self.minimum();
        if !self.pane_order.contains(&target) {
            let extent = match axis {
                SplitAxis::LeftRight => self.window_width,
                SplitAxis::TopBottom => self.window_height,
            };
            if ops::resize_too_large(extent, size) {
                return OperationReport::err(match axis {
                    SplitAxis::LeftRight => LayoutError::WidthTooLarge,
                    SplitAxis::TopBottom => LayoutError::HeightTooLarge,
                });
            }
            return OperationReport::ok(Change::Noop);
        }
        if self.is_pane_floating(target) {
            return self.resize_floating_pane_to(target, axis, size);
        }
        let mut candidate = self.clone();
        let _ = candidate.unzoom_internal();
        if candidate.is_pane_floating(target) {
            let report = candidate.resize_floating_pane_to(target, axis, size);
            if report.result.is_ok() {
                *self = candidate;
            }
            return report;
        }
        let extent = match axis {
            SplitAxis::LeftRight => candidate.window_width,
            SplitAxis::TopBottom => candidate.window_height,
        };
        let result = resize_pane_absolute(&mut candidate.tree, target, axis, size, extent, minimum);
        match result {
            Ok(change) => {
                if change == Change::Applied {
                    fix_panes_actual(&candidate.tree, &mut candidate.meta, None);
                    candidate.refit(minimum);
                }
                *self = candidate;
                OperationReport::ok(change)
            }
            Err(err) => OperationReport::err(err),
        }
    }

    /// Applies a `resize-pane` command's absolute `width`, `height` and
    /// directional `adjustments` atomically.
    ///
    /// For tiled targets, [`ResizeAnchor::Start`] negates `delta` (matching
    /// `-L` / `-U`). Leaves the layout untouched if any step fails. Returns
    /// `Ok(Change::Noop)` if `target` is missing.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::WidthTooLarge`], [`LayoutError::HeightTooLarge`],
    /// [`LayoutError::InvalidSize`] or [`LayoutError::InvalidAdjustment`].
    pub fn resize_pane_cmd(
        &mut self,
        target: PaneKey,
        width: Option<SizeSpec>,
        height: Option<SizeSpec>,
        adjustments: &[(SplitAxis, i64, ResizeAnchor)],
    ) -> OperationReport<Change> {
        let minimum = self.minimum();
        if !self.pane_order.contains(&target) {
            return OperationReport::ok(Change::Noop);
        }
        let mut candidate = self.clone();
        if !candidate.is_pane_floating(target) {
            let _ = candidate.unzoom_internal();
        }
        let floating = candidate.is_pane_floating(target);
        for (axis, spec) in [
            (SplitAxis::LeftRight, width),
            (SplitAxis::TopBottom, height),
        ] {
            let Some(spec) = spec else {
                continue;
            };
            let resized = if floating {
                candidate.resize_floating_pane_to(target, axis, spec).result
            } else {
                let extent = match axis {
                    SplitAxis::LeftRight => candidate.window_width,
                    SplitAxis::TopBottom => candidate.window_height,
                };
                resize_pane_absolute(&mut candidate.tree, target, axis, spec, extent, minimum)
            };
            if let Err(err) = resized {
                return OperationReport::err(err);
            }
        }
        for &(axis, delta, anchor) in adjustments {
            if floating {
                if let Err(err) = candidate
                    .resize_floating_pane(target, axis, delta, anchor)
                    .result
                {
                    return OperationReport::err(err);
                }
            } else {
                let signed = match anchor {
                    ResizeAnchor::Start => match delta.checked_neg() {
                        Some(neg) => neg,
                        None => return OperationReport::err(LayoutError::InvalidAdjustment),
                    },
                    ResizeAnchor::End => delta,
                };
                let _ = resize_pane_delta(&mut candidate.tree, target, axis, signed, minimum);
            }
        }
        let snapshot = candidate.visible_tree().clone();
        fix_panes_actual(&snapshot, &mut candidate.meta, None);
        candidate.refit(minimum);
        *self = candidate;
        OperationReport::ok(Change::Applied)
    }

    /// Sets [`Layout::manual_size`] to `(width, height)` and resizes the
    /// window to fit.
    ///
    /// Clamps floating panes into the new bounds and preserves zoom. If the
    /// tiled tree's minimum span exceeds `width` or `height`, actual window
    /// dimensions stay at the tree's minimum.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::InvalidSize`] when `width` or `height` is
    /// outside `PANE_SIZE_MIN..=WINDOW_SIZE_MAX`.
    pub fn resize_window(&mut self, width: u32, height: u32) -> OperationReport<Change> {
        if !window_size_valid(width, height) {
            return OperationReport::err(LayoutError::InvalidSize);
        }
        self.manual_size = Some((width, height));
        self.apply_window_resize(width, height, self.minimum());
        OperationReport::ok(Change::Applied)
    }

    /// Resizes the window to fit `(width, height)` without changing
    /// [`Layout::manual_size`].
    ///
    /// Clamps floating panes and preserves zoom, as in
    /// [`Layout::resize_window`].
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::InvalidSize`] when `width` or `height` is
    /// outside `PANE_SIZE_MIN..=WINDOW_SIZE_MAX`.
    pub fn fit_window(&mut self, width: u32, height: u32) -> Result<(), LayoutError> {
        if !window_size_valid(width, height) {
            return Err(LayoutError::InvalidSize);
        }
        self.apply_window_resize(width, height, self.minimum());
        Ok(())
    }

    fn apply_window_resize(&mut self, width: u32, height: u32, minimum: Minimum) {
        let zwp = self.zoomed_pane();
        if zwp.is_some() {
            let _ = self.unzoom_internal();
        }
        resize_window_tree(&mut self.tree, width, height, minimum);
        self.clamp_saved_floating_panes(width, height);
        fix_panes_actual(&self.tree, &mut self.meta, None);
        let root = self.tree.cell(self.tree.root);
        self.window_width = width.max(root.sx);
        self.window_height = height.max(root.sy);
        if let Some(zoomed) = zwp
            && self.pane_order.contains(&zoomed)
        {
            let _restored = self.zoom_internal(zoomed).is_ok();
        }
    }

    fn clamp_saved_floating_panes(&mut self, width: u32, height: u32) {
        for &pane in &self.z_order {
            let Some(id) = self.tree.find_pane(pane) else {
                continue;
            };
            if !self.tree.cell(id).is_floating_pane() {
                continue;
            }
            let border =
                find_meta(&self.meta, pane).map_or(FloatingBorder::Bordered, |entry| entry.border);
            let cur = self.tree.cell_signed_rect(id);
            let clamped = clamp_floating_rect(cur, border, width, height);
            self.tree.set_cell_rect(id, clamped);
        }
    }

    /// Removes `target`, returning `Ok(Change::Noop)` if it is missing or the
    /// last remaining pane.
    ///
    /// Otherwise behaves like [`Layout::remove`].
    pub fn kill_pane(&mut self, target: PaneKey) -> OperationReport<Change> {
        match self.remove(target) {
            Ok(()) => OperationReport::ok(Change::Applied),
            Err(LayoutError::PaneNotFound | LayoutError::LastPane) => {
                OperationReport::ok(Change::Noop)
            }
            Err(err) => OperationReport::err(err),
        }
    }

    /// Swaps `source` and `target` in the tree, pane order and z-order,
    /// unzooming if zoomed.
    ///
    /// Same as [`Layout::swap_panes_with_zoom`] with [`ZoomPolicy::Unzoom`].
    pub fn swap_panes(
        &mut self,
        source: PaneKey,
        target: PaneKey,
        focus: FocusPolicy,
    ) -> OperationReport<Change> {
        self.swap_panes_with_zoom(source, target, focus, ZoomPolicy::Unzoom)
    }

    /// Swaps `source` and `target` in the tree, pane order and z-order,
    /// honoring `focus` and `zoom`.
    ///
    /// With [`FocusPolicy::Attach`], focus moves to `target`. With
    /// [`FocusPolicy::Detach`], if either swapped pane was active, focus
    /// switches to the other pane so it stays on the same slot. Returns
    /// `Ok(Change::Noop)` if either pane is missing.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneIsModal`] if `source` or `target` is modal.
    pub fn swap_panes_with_zoom(
        &mut self,
        source: PaneKey,
        target: PaneKey,
        focus: FocusPolicy,
        zoom: ZoomPolicy,
    ) -> OperationReport<Change> {
        let minimum = self.minimum();
        if !self.pane_order.contains(&source) || !self.pane_order.contains(&target) {
            return OperationReport::ok(Change::Noop);
        }
        if self.modal == Some(source) || self.modal == Some(target) {
            return OperationReport::err(LayoutError::PaneIsModal);
        }
        let pushed = self.push_zoom(false, zoom == ZoomPolicy::Preserve);
        if source != target {
            let _ = swap_panes_in_tree(
                &mut self.tree,
                &mut self.pane_order,
                &mut self.z_order,
                source,
                target,
            );
            fix_panes_actual(&self.tree, &mut self.meta, None);
            self.focus.on_swap(source, target, focus, self.modal);
        }
        let _ = self.pop_zoom(pushed);
        self.refit(minimum);
        OperationReport::ok(Change::Applied)
    }

    /// Swaps a tiled `target` with the adjacent tiled pane in `direction`
    /// (`swap-pane -U` / `-D`), wrapping around the tiled pane order.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`], [`LayoutError::PaneIsModal`] or
    /// [`LayoutError::AlreadyFloating`].
    pub fn swap_pane_step(
        &mut self,
        target: PaneKey,
        direction: RotateDirection,
        focus: FocusPolicy,
        zoom: ZoomPolicy,
    ) -> OperationReport<Change> {
        if !self.pane_order.contains(&target) {
            return OperationReport::err(LayoutError::PaneNotFound);
        }
        if self.modal == Some(target) {
            return OperationReport::err(LayoutError::PaneIsModal);
        }
        if self.tree.is_pane_floating(target) {
            return OperationReport::err(LayoutError::AlreadyFloating);
        }
        let tiled: Vec<PaneKey> = self
            .pane_order
            .iter()
            .copied()
            .filter(|&pane| !self.tree.is_pane_floating(pane))
            .collect();
        let Some(pos) = tiled.iter().position(|&pane| pane == target) else {
            return OperationReport::err(LayoutError::AlreadyFloating);
        };
        let len = tiled.len();
        let source = match direction {
            RotateDirection::Down => tiled[(pos + 1) % len],
            RotateDirection::Up => tiled[(pos + len - 1) % len],
        };
        self.swap_panes_with_zoom(source, target, focus, zoom)
    }

    /// Rotates every pane into the next or previous pane's cell, unzooming if
    /// zoomed.
    ///
    /// Same as [`Layout::rotate_with_zoom`] with [`ZoomPolicy::Unzoom`].
    pub fn rotate(&mut self, direction: RotateDirection) -> OperationReport<Change> {
        self.rotate_with_zoom(direction, ZoomPolicy::Unzoom)
    }

    /// Rotates every pane into the next or previous pane's cell
    /// (`rotate-window`), honoring `zoom`.
    ///
    /// Rotates [`Layout::pane_order`] and advances active focus in the same
    /// direction unless a modal pane holds focus.
    pub fn rotate_with_zoom(
        &mut self,
        direction: RotateDirection,
        zoom: ZoomPolicy,
    ) -> OperationReport<Change> {
        let minimum = self.minimum();
        let pushed = self.push_zoom(false, zoom == ZoomPolicy::Preserve);
        let before = self.pane_order.clone();
        rotate_in_tree(&mut self.tree, &mut self.pane_order, direction);
        rotate_panes_actual(&before, &mut self.meta, direction);
        self.focus.on_rotate(&before, direction, self.modal);
        let _ = self.pop_zoom(pushed);
        self.refit(minimum);
        OperationReport::ok(Change::Applied)
    }

    /// Distributes space evenly among the tiled siblings of `target`, panes
    /// and nested splits alike (`select-layout -E`).
    ///
    /// Walks up from `target`'s parent until a node changes size, unzooming if
    /// zoomed. A nested split is resized to its share like a pane. One whose
    /// panes cannot shrink that far keeps the smallest size they allow, the
    /// other children share the rest, and the report carries
    /// [`QuirkFix::SpreadSqueezesNestedSplit`]. The child on the
    /// [`StatusRow`]'s edge gets one row more than its siblings. Returns
    /// `Ok(Change::Noop)` if `target` is missing or nothing changed.
    pub fn spread(&mut self, target: PaneKey) -> OperationReport<Change> {
        let minimum = self.minimum();
        if !self.pane_order.contains(&target) {
            return OperationReport::ok(Change::Noop);
        }
        let _ = self.unzoom_internal();
        let (change, fix) = spread_in_tree(&mut self.tree, target, minimum);
        if change == Change::Applied {
            fix_panes_actual(&self.tree, &mut self.meta, None);
            self.refit(minimum);
        }
        OperationReport::with_fix(Ok(change), fix)
    }

    /// Rearranges all tiled panes according to `preset` and
    /// [`Layout::preset_options`].
    ///
    /// Preserves floating panes, unzooms if zoomed, and records `preset` as
    /// [`Layout::last_preset`]. May record [`QuirkFix::MainPaneHeightZero`],
    /// [`QuirkFix::TiledNarrowRows`], [`QuirkFix::TiledNarrowServerExit`] or
    /// [`QuirkFix::BorderStatusMinimumEvenVertical`].
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PresetDoesNotFit`] if the resulting layout
    /// cannot fit within [`WINDOW_SIZE_MAX`] or the window is too narrow for
    /// [`Preset::Tiled`].
    pub fn select_preset(&mut self, preset: Preset) -> OperationReport<Change> {
        let minimum = self.minimum();
        let (result, fix) = apply_preset_tree(
            &self.tree,
            &self.pane_order,
            self.window_width,
            self.window_height,
            preset,
            self.preset_options,
            minimum.status_row,
        );
        match result {
            Ok(Some(candidate)) => {
                let _ = self.unzoom_internal();
                let root = candidate.cell(candidate.root);
                self.tree = candidate;
                self.window_width = root.sx;
                self.window_height = root.sy;
                self.last_preset = Some(preset);
                fix_panes_actual(&self.tree, &mut self.meta, None);
                self.refit(minimum);
                OperationReport::with_fix(Ok(Change::Applied), fix)
            }
            Ok(None) => {
                let _ = self.unzoom_internal();
                self.last_preset = Some(preset);
                self.refit(minimum);
                OperationReport::with_fix(Ok(Change::Applied), fix)
            }
            Err(err) => OperationReport::with_fix(Err(err), fix),
        }
    }

    /// Applies the preset after [`Layout::last_preset`] and returns the preset
    /// chosen.
    pub fn select_next_preset(&mut self) -> OperationReport<Preset> {
        let preset = Preset::next(self.last_preset);
        let report = self.select_preset(preset);
        OperationReport::with_fix(report.result.map(|_| preset), report.fix)
    }

    /// Applies the preset before [`Layout::last_preset`] and returns the
    /// preset chosen.
    pub fn select_previous_preset(&mut self) -> OperationReport<Preset> {
        let preset = Preset::previous(self.last_preset);
        let report = self.select_preset(preset);
        OperationReport::with_fix(report.result.map(|_| preset), report.fix)
    }

    /// Re-applies [`Layout::last_preset`], or unzooms and returns
    /// `Ok(Change::Noop)` if none was set.
    pub fn repeat_last_preset(&mut self) -> OperationReport<Change> {
        let Some(preset) = self.last_preset else {
            let _ = self.unzoom_internal();
            return OperationReport::ok(Change::Noop);
        };
        self.select_preset(preset)
    }

    /// Parses and applies a classic checksummed layout string or a tmux
    /// JSON (`"V":2`) layout.
    ///
    /// Leading ASCII whitespace is skipped and input stops at the first NUL
    /// byte (`0x00`). Input starting with `{` is parsed as JSON v2 (restoring
    /// tiled and floating panes, active focus, last-pane stack and z-order);
    /// other input is parsed as a classic checksummed v1 string (rearranging
    /// tiled panes while preserving existing floating panes).
    ///
    /// When the layout describes more panes than the window holds, excess
    /// leaves are trimmed from the bottom right. On error, the layout and zoom
    /// state remain untouched (recording [`QuirkFix::JsonUnzoomsOnError`] when
    /// a zoomed window rejects JSON).
    ///
    /// ```
    /// use multiplexer_layout::{Change, Layout, PaneKey, Rect, SplitAxis};
    ///
    /// let mut layout = Layout::try_new(PaneKey::new(0), 80, 24)?;
    /// layout.split(PaneKey::new(0), SplitAxis::LeftRight, PaneKey::new(1))?;
    /// let v1 = layout.dump_v1();
    /// assert_eq!(
    ///     layout.select_layout(v1.as_bytes()).result,
    ///     Ok(Change::Applied),
    /// );
    /// assert_eq!(
    ///     layout.pane_rect(PaneKey::new(1)),
    ///     Some(Rect { x: 41, y: 0, width: 39, height: 24 }),
    /// );
    /// # Ok::<(), multiplexer_layout::LayoutError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::InputTooLarge`], [`LayoutError::InvalidLayout`],
    /// [`LayoutError::InvalidLayoutMessage`],
    /// [`LayoutError::FloatingPaneLimit`] or [`LayoutError::DepthLimit`].
    pub fn select_layout(&mut self, raw: &[u8]) -> OperationReport<Change> {
        self.select_layout_inner(raw, true)
    }

    /// Same as [`Layout::select_layout`], but rejects JSON layouts containing
    /// floating panes with [`LayoutError::UnsupportedFloating`].
    pub fn select_layout_tiled(&mut self, raw: &[u8]) -> OperationReport<Change> {
        self.select_layout_inner(raw, false)
    }

    fn select_layout_inner(&mut self, raw: &[u8], allow_floating: bool) -> OperationReport<Change> {
        let minimum = self.minimum();
        if raw.len() > LAYOUT_INPUT_BYTES_MAX {
            return OperationReport::err(LayoutError::InputTooLarge);
        }
        if is_json_layout(raw) {
            let (result, fix) = select_v2(
                raw,
                &self.pane_order,
                &self.focus,
                self.modal,
                allow_floating,
            );
            match result {
                Ok(selection) => {
                    let _ = self.unzoom_internal();
                    let has_tiled = selection.tree.has_tiled(selection.tree.root);
                    let root = selection.tree.cell(selection.tree.root);
                    self.tree = selection.tree;
                    if has_tiled {
                        self.window_width = root.sx;
                        self.window_height = root.sy;
                    }
                    self.focus = selection.focus;
                    self.rebuild_z_order_from_v2(&selection.floating_z);
                    fix_panes_actual(&self.tree, &mut self.meta, None);
                    self.refit(minimum);
                    OperationReport::with_fix(Ok(Change::Applied), fix)
                }
                Err(err) => {
                    let final_fix = if self.is_zoomed() {
                        fix.or(Some(QuirkFix::JsonUnzoomsOnError))
                    } else {
                        fix
                    };
                    OperationReport::with_fix(Err(err), final_fix)
                }
            }
        } else {
            let (result, fix) = select_v1(raw, &self.tree, &self.pane_order);
            match result {
                Ok(candidate) => {
                    let _ = self.unzoom_internal();
                    let root = candidate.cell(candidate.root);
                    self.tree = candidate;
                    self.window_width = root.sx;
                    self.window_height = root.sy;
                    fix_panes_actual(&self.tree, &mut self.meta, None);
                    self.refit(minimum);
                    OperationReport::with_fix(Ok(Change::Applied), fix)
                }
                Err(err) => OperationReport::with_fix(Err(err), fix),
            }
        }
    }

    fn rebuild_z_order_from_v2(&mut self, floating_z: &[PaneKey]) {
        let mut next = Vec::with_capacity(self.z_order.len());
        next.extend_from_slice(floating_z);
        for &pane in &self.z_order {
            if !self.tree.is_pane_floating(pane) {
                next.push(pane);
            }
        }
        self.z_order = next;
    }

    /// Sets whether `pane` reserves a one-cell border when placed, moved,
    /// resized or clamped as a floating pane.
    ///
    /// Does not move or resize `pane` immediately.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] if `pane` is not in the layout.
    pub fn set_pane_border(
        &mut self,
        pane: PaneKey,
        border: FloatingBorder,
    ) -> Result<(), LayoutError> {
        let entry = find_meta_mut(&mut self.meta, pane).ok_or(LayoutError::PaneNotFound)?;
        entry.border = border;
        Ok(())
    }

    /// Returns the room tiled panes keep beyond [`PANE_SIZE_MIN`].
    pub const fn pane_reserve(&self) -> PaneReserve {
        self.reserve
    }

    /// Sets the room tiled panes keep beyond [`PANE_SIZE_MIN`].
    ///
    /// Does not move or resize any pane immediately; later operations and
    /// window resizes honor the new minimum.
    pub const fn set_pane_reserve(&mut self, reserve: PaneReserve) {
        self.reserve = reserve;
    }

    /// Pins the pane whose scrollbar columns set the smallest pane width.
    ///
    /// `None`, the default, reads the active pane. tmux sizes a window after
    /// a join with the pane that was active before it, so a host matching
    /// that order pins the old active pane, calls [`Layout::fit_window`], and
    /// passes `None` again.
    pub const fn set_reserve_pane(&mut self, pane: Option<PaneKey>) {
        self.reserve_pane = pane;
    }

    /// Returns the columns `pane`'s scrollbar takes, or `None` if `pane` is
    /// not in the layout.
    pub fn pane_scrollbar(&self, pane: PaneKey) -> Option<u32> {
        find_meta(&self.meta, pane).map(|entry| entry.scrollbar)
    }

    /// Sets the columns `pane`'s scrollbar takes: its width plus its padding.
    ///
    /// Not read under [`ScrollbarReserve::Off`]. Does not move or resize
    /// `pane` immediately.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::PaneNotFound`] if `pane` is not in the layout.
    pub fn set_pane_scrollbar(&mut self, pane: PaneKey, columns: u32) -> Result<(), LayoutError> {
        let entry = find_meta_mut(&mut self.meta, pane).ok_or(LayoutError::PaneNotFound)?;
        entry.scrollbar = columns;
        Ok(())
    }

    /// Verifies every structural, geometric, limit, focus, z-order, modal and
    /// zoom invariant of this layout.
    ///
    /// Intended for tests and fuzzers. Always returns `Ok(())` outside the
    /// intermediate state between [`Layout::close_pane_cell`] and
    /// [`Layout::finish_remove_pane`] or after
    /// [`Layout::begin_join_pane_same_window`].
    ///
    /// # Errors
    ///
    /// Returns the first [`LayoutInvariantError`] found.
    pub fn check_invariants(&self) -> Result<(), LayoutInvariantError> {
        if !window_size_valid(self.window_width, self.window_height) {
            return Err(LayoutInvariantError::InvalidWindowSize {
                width: self.window_width,
                height: self.window_height,
            });
        }
        self.tree.check_tree_invariants()?;
        if self.tree.has_tiled(self.tree.root) {
            let root = self.tree.cell(self.tree.root);
            if root.sx != self.window_width || root.sy != self.window_height {
                return Err(LayoutInvariantError::SpanMismatch);
            }
        }
        let floating_count = self.tree.floating_pane_count();
        if floating_count > WINDOW_FLOATING_PANES_MAX {
            return Err(LayoutInvariantError::FloatingLimitExceeded {
                count: floating_count,
                max: WINDOW_FLOATING_PANES_MAX,
            });
        }
        if let Some((width, height)) = self.manual_size
            && !window_size_valid(width, height)
        {
            return Err(LayoutInvariantError::InvalidManualSize { width, height });
        }
        let sorted_tree = self.check_pane_invariants()?;
        self.check_focus_invariants(&sorted_tree)?;
        self.check_z_and_modal_invariants(&sorted_tree)?;
        if let Some(zstate) = &self.zoom {
            check_zoom_invariants(
                &self.tree,
                zstate,
                &sorted_tree,
                &self.meta,
                self.window_width,
                self.window_height,
            )?;
        }
        Ok(())
    }

    fn check_pane_invariants(&self) -> Result<Vec<PaneKey>, LayoutInvariantError> {
        let tree_panes: Vec<PaneKey> = self
            .tree
            .all_panes_in_tree_order()
            .into_iter()
            .map(|(pane, _, _)| pane)
            .collect();
        let tree_count = u32::try_from(tree_panes.len()).unwrap_or(u32::MAX);
        if tree_count > WINDOW_PANES_MAX {
            return Err(LayoutInvariantError::PaneLimitExceeded {
                count: tree_count,
                max: WINDOW_PANES_MAX,
            });
        }
        let order_count = u32::try_from(self.pane_order.len()).unwrap_or(u32::MAX);
        if order_count > WINDOW_PANES_MAX {
            return Err(LayoutInvariantError::PaneLimitExceeded {
                count: order_count,
                max: WINDOW_PANES_MAX,
            });
        }
        if tree_panes.len() != self.pane_order.len() || self.meta.len() != self.pane_order.len() {
            return Err(LayoutInvariantError::PaneCountMismatch);
        }
        let mut sorted_tree = tree_panes;
        crate::small_sort::sort_unstable(&mut sorted_tree);
        for pair in sorted_tree.windows(2) {
            if pair[0] == pair[1] {
                return Err(LayoutInvariantError::DuplicatePane { pane: pair[0] });
            }
        }
        let mut sorted_order = self.pane_order.clone();
        crate::small_sort::sort_unstable(&mut sorted_order);
        if sorted_tree != sorted_order {
            return Err(LayoutInvariantError::PaneCountMismatch);
        }
        let mut sorted_meta: Vec<PaneKey> = self.meta.iter().map(|entry| entry.pane).collect();
        crate::small_sort::sort_unstable(&mut sorted_meta);
        if sorted_tree != sorted_meta {
            return Err(LayoutInvariantError::PaneCountMismatch);
        }
        if let Some(next) = self.next_id
            && let Some(&max_pane) = sorted_tree.last()
            && max_pane.raw() >= next
        {
            return Err(LayoutInvariantError::InvalidNextPane {
                pane: max_pane,
                next,
            });
        }
        Ok(sorted_tree)
    }

    fn check_focus_invariants(&self, sorted_tree: &[PaneKey]) -> Result<(), LayoutInvariantError> {
        if sorted_tree.binary_search(&self.focus.active).is_err() {
            return Err(LayoutInvariantError::InvalidActivePane {
                pane: self.focus.active,
            });
        }
        let mut seen_last = vec![false; sorted_tree.len()];
        for &pane in &self.focus.last {
            if pane == self.focus.active {
                return Err(LayoutInvariantError::ActiveOnLastStack { pane });
            }
            let Ok(idx) = sorted_tree.binary_search(&pane) else {
                return Err(LayoutInvariantError::InvalidLastPane { pane });
            };
            if seen_last[idx] {
                return Err(LayoutInvariantError::DuplicateLastPane { pane });
            }
            seen_last[idx] = true;
        }
        Ok(())
    }

    fn check_z_and_modal_invariants(
        &self,
        sorted_tree: &[PaneKey],
    ) -> Result<(), LayoutInvariantError> {
        if self.z_order.len() != sorted_tree.len() {
            return Err(LayoutInvariantError::ZOrderMismatch);
        }
        let mut sorted_z = self.z_order.clone();
        crate::small_sort::sort_unstable(&mut sorted_z);
        if sorted_z != sorted_tree {
            return Err(LayoutInvariantError::ZOrderMismatch);
        }
        match (self.modal, self.modal_last) {
            (Some(modal_pane), Some(last_pane)) => {
                if sorted_tree.binary_search(&modal_pane).is_err() {
                    return Err(LayoutInvariantError::InvalidModalPane { pane: modal_pane });
                }
                if last_pane == modal_pane || sorted_tree.binary_search(&last_pane).is_err() {
                    return Err(LayoutInvariantError::InvalidModalLastPane { pane: last_pane });
                }
            }
            (Some(modal_pane), None) => {
                if sorted_tree.binary_search(&modal_pane).is_err() {
                    return Err(LayoutInvariantError::InvalidModalPane { pane: modal_pane });
                }
            }
            (None, Some(last_pane)) => {
                return Err(LayoutInvariantError::InvalidModalLastPane { pane: last_pane });
            }
            (None, None) => {}
        }
        Ok(())
    }

    fn refit(&mut self, minimum: Minimum) {
        if let Some((width, height)) = self.manual_size
            && (width != self.window_width || height != self.window_height)
        {
            self.apply_window_resize(width, height, minimum);
        }
    }

    fn minimum(&self) -> Minimum {
        self.room_for(self.reserve_pane.unwrap_or(self.focus.active))
    }

    fn room_for(&self, pane: PaneKey) -> Minimum {
        let scrollbar = match self.reserve.scrollbars {
            ScrollbarReserve::Off => 0,
            ScrollbarReserve::Left | ScrollbarReserve::Right => {
                find_meta(&self.meta, pane).map_or(0, |entry| entry.scrollbar)
            }
        };
        Minimum {
            scrollbar,
            status_row: self.reserve.status_row,
        }
    }
}

/// Return `true` if `raw` starts with `{` after optional ASCII whitespace and
/// before any NUL byte.
///
/// Matches how [`Layout::select_layout`] distinguishes tmux JSON layouts
/// from classic checksummed layout strings.
///
/// ```
/// use multiplexer_layout::is_json_layout_bytes;
///
/// assert!(is_json_layout_bytes(b"  {\"V\":2}"));
/// assert!(!is_json_layout_bytes(b"0000,80x24,0,0,0"));
/// assert!(!is_json_layout_bytes(b"\0{\"V\":2}"));
/// ```
pub fn is_json_layout_bytes(raw: &[u8]) -> bool {
    is_json_layout(raw)
}

fn unused_pane_key(existing: &[PaneKey]) -> PaneKey {
    for candidate in 0..=WINDOW_PANES_MAX {
        let key = PaneKey::new(candidate);
        if !existing.contains(&key) {
            return key;
        }
    }
    PaneKey::new(u32::MAX)
}

fn validate_pane_permutation(
    sorted_tree: &[PaneKey],
    given: &[PaneKey],
) -> Result<(), LayoutError> {
    if given.len() != sorted_tree.len() {
        return Err(LayoutError::InvalidLayout);
    }
    let mut seen = vec![false; sorted_tree.len()];
    for &pane in given {
        let Ok(idx) = sorted_tree.binary_search(&pane) else {
            return Err(LayoutError::PaneNotFound);
        };
        if seen[idx] {
            return Err(LayoutError::DuplicatePane);
        }
        seen[idx] = true;
    }
    Ok(())
}

const fn window_size_valid(width: u32, height: u32) -> bool {
    width >= PANE_SIZE_MIN
        && width <= WINDOW_SIZE_MAX
        && height >= PANE_SIZE_MIN
        && height <= WINDOW_SIZE_MAX
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invariants_detect_internal_corruption() {
        let mut base = Layout::try_new(PaneKey::new(0), 10, 4).unwrap();
        base.split(PaneKey::new(0), SplitAxis::LeftRight, PaneKey::new(1))
            .unwrap();
        assert_eq!(base.check_invariants(), Ok(()));

        let mut bad_manual = base.clone();
        bad_manual.manual_size = Some((0, 4));
        assert_eq!(
            bad_manual.check_invariants(),
            Err(LayoutInvariantError::InvalidManualSize {
                width: 0,
                height: 4,
            })
        );

        let mut bad_cursor = base.clone();
        bad_cursor.next_id = Some(1);
        assert_eq!(
            bad_cursor.check_invariants(),
            Err(LayoutInvariantError::InvalidNextPane {
                pane: PaneKey::new(1),
                next: 1,
            })
        );

        let mut bad_cap = base.clone();
        bad_cap.pane_order = (0..=WINDOW_PANES_MAX).map(PaneKey::new).collect();
        assert_eq!(
            bad_cap.check_invariants(),
            Err(LayoutInvariantError::PaneLimitExceeded {
                count: WINDOW_PANES_MAX + 1,
                max: WINDOW_PANES_MAX,
            })
        );

        let mut bad_empty_flag = base.clone();
        bad_empty_flag.tree.has_empty_split = true;
        assert_eq!(
            bad_empty_flag.check_invariants(),
            Err(LayoutInvariantError::EmptySplitFlagMismatch {
                cached: true,
                actual: false,
            })
        );

        let mut leaked_cell = base.clone();
        let _ = leaked_cell.tree.alloc_pane(PaneKey::new(9), 1, 1).unwrap();
        assert_eq!(
            leaked_cell.check_invariants(),
            Err(LayoutInvariantError::ArenaReachabilityMismatch {
                live: 4,
                reachable: 3,
            })
        );

        let mut bad_link = base.clone();
        let first = bad_link
            .tree
            .cell(bad_link.tree.root)
            .first_child()
            .unwrap();
        bad_link.tree.cell_mut(first).parent = None;
        assert_eq!(
            bad_link.check_invariants(),
            Err(LayoutInvariantError::ArenaLinksCorrupt)
        );

        let mut bad_free = base.clone();
        let orphan = bad_free.tree.alloc_pane(PaneKey::new(9), 1, 1).unwrap();
        bad_free.tree.free_single(orphan);
        bad_free.tree.cell_mut(orphan).sx = 7;
        assert_eq!(
            bad_free.check_invariants(),
            Err(LayoutInvariantError::FreeListCorrupt)
        );
    }

    #[test]
    fn invariants_detect_floating_and_zoom_corruption() {
        let mut base = Layout::try_new(PaneKey::new(0), 10, 4).unwrap();
        base.split(PaneKey::new(0), SplitAxis::LeftRight, PaneKey::new(1))
            .unwrap();

        let mut bad_float_flag = base.clone();
        bad_float_flag.tree.has_floating = true;
        assert_eq!(
            bad_float_flag.check_invariants(),
            Err(LayoutInvariantError::FloatingFlagMismatch {
                cached: true,
                actual: false,
            })
        );

        let mut bad_z = base.clone();
        bad_z.z_order.pop();
        assert_eq!(
            bad_z.check_invariants(),
            Err(LayoutInvariantError::ZOrderMismatch)
        );

        let mut bad_modal = base.clone();
        bad_modal.modal = Some(PaneKey::new(99));
        assert_eq!(
            bad_modal.check_invariants(),
            Err(LayoutInvariantError::InvalidModalPane {
                pane: PaneKey::new(99),
            })
        );

        let mut zoomed = base.clone();
        assert_eq!(zoomed.zoom(PaneKey::new(0)).result, Ok(Change::Applied));
        assert_eq!(zoomed.check_invariants(), Ok(()));
        let mut bad_zoom = zoomed.clone();
        bad_zoom.zoom.as_mut().unwrap().zoomed_pane = PaneKey::new(99);
        assert_eq!(
            bad_zoom.check_invariants(),
            Err(LayoutInvariantError::ZoomStateInvalid)
        );
    }
}
