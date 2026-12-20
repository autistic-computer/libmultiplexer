use crate::{
    FocusPolicy, LAYOUT_DEPTH_MAX, LayoutError, PANE_SIZE_MIN, PaneKey, Rect, SizeSpec, SplitAxis,
    SplitSide, WINDOW_SIZE_MAX,
    tree::{CellId, Tree},
};

pub(crate) const FLOATING_OFFSET_MIN: i32 = -10_001;
pub(crate) const FLOATING_OFFSET_MAX: i32 = 10_001;

/// Signed position and unsigned size of a pane in window cells.
///
/// Floating panes may extend past the top or left edge of a window with
/// negative `x` or `y` down to `-10_001`. Converts to and from [`Rect`] via
/// `TryFrom`, returning [`LayoutError::InvalidPosition`] if a coordinate is
/// out of range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignedRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl TryFrom<Rect> for SignedRect {
    type Error = LayoutError;

    fn try_from(rect: Rect) -> Result<Self, Self::Error> {
        let x = i32::try_from(rect.x).map_err(|_| LayoutError::InvalidPosition)?;
        let y = i32::try_from(rect.y).map_err(|_| LayoutError::InvalidPosition)?;
        Ok(Self {
            x,
            y,
            width: rect.width,
            height: rect.height,
        })
    }
}

impl TryFrom<SignedRect> for Rect {
    type Error = LayoutError;

    fn try_from(rect: SignedRect) -> Result<Self, Self::Error> {
        let x = u32::try_from(rect.x).map_err(|_| LayoutError::InvalidPosition)?;
        let y = u32::try_from(rect.y).map_err(|_| LayoutError::InvalidPosition)?;
        Ok(Self {
            x,
            y,
            width: rect.width,
            height: rect.height,
        })
    }
}

/// A requested floating-pane coordinate in cells or as a percentage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PositionSpec {
    /// Signed offset in cells from the top-left corner of the window.
    Cells(i32),
    /// Percentage of the window extent (`0..=1000`), rounded down to cells.
    Percent(u32),
}

/// Whether a floating pane reserves a one-cell border around its content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FloatingBorder {
    /// One border cell on every side (default).
    ///
    /// Explicit widths and heights are treated as outer dimensions and shrunk
    /// by two cells for the content area; explicit `x` and `y` positions shift
    /// inward by one cell.
    #[default]
    Bordered,
    /// No border padding; sizes and positions apply directly to the content.
    None,
}

impl FloatingBorder {
    pub(crate) const fn pad(self) -> u32 {
        match self {
            Self::Bordered => 1,
            Self::None => 0,
        }
    }

    pub(crate) const fn pad_i32(self) -> i32 {
        match self {
            Self::Bordered => 1,
            Self::None => 0,
        }
    }
}

/// Whether a new floating pane locks focus as the window's modal pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ModalPolicy {
    /// Regular floating pane that does not restrict focus (default).
    #[default]
    Regular,
    /// Modal floating pane that holds focus until removed.
    ///
    /// At most one modal pane may exist in a window. A modal pane always stays
    /// visible over zoom, as if [`OverZoomPolicy::FloatOverZoom`] were set.
    Modal,
}

/// Whether a floating pane stays visible while another pane is zoomed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverZoomPolicy {
    /// Hidden whenever the window is zoomed (default).
    #[default]
    HiddenWhenZoomed,
    /// Kept visible over a zoomed pane; moves and resizes sync back on unzoom.
    FloatOverZoom,
}

/// Whether an operation unzooms a zoomed window or keeps zoom active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ZoomPolicy {
    /// Leave zoom mode when the operation runs (default).
    #[default]
    Unzoom,
    /// Keep the window zoomed across the operation (`-Z` in tmux).
    Preserve,
}

/// Which edge of a floating pane moves during a relative resize.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ResizeAnchor {
    /// Move the right or bottom edge, keeping `x` and `y` fixed (default).
    #[default]
    End,
    /// Move the left or top edge, shifting `x` or `y` by `-delta`.
    Start,
}

/// A floating layout resize before the pane rectangles are fitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingResize {
    Absolute {
        axis: SplitAxis,
        size: SizeSpec,
    },
    Relative {
        axis: SplitAxis,
        delta: i64,
        anchor: ResizeAnchor,
    },
}

/// Whether [`Layout::split_with`] splits one pane or spans the full window.
///
/// [`Layout::split_with`]: crate::Layout::split_with
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SplitScope {
    /// Split only the target pane (default).
    #[default]
    Target,
    /// Span the full window width or height (`split-window -f`).
    Full,
}

/// Named anchor position for [`Layout::place_floating_pane`].
///
/// Covers the nine edges, corners and center of the window, plus the four
/// quadrant centers (`TopLeftCenter`, `TopRightCenter`, `BottomLeftCenter` and
/// `BottomRightCenter`, centered at one-quarter or three-quarters of each
/// axis).
///
/// [`Layout::place_floating_pane`]: crate::Layout::place_floating_pane
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatingPlacement {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    TopLeftCenter,
    TopRightCenter,
    BottomLeftCenter,
    BottomRightCenter,
}

impl FloatingPlacement {
    /// Looks up a placement by its tmux name.
    ///
    /// Accepts both `"centre"` and `"center"` spellings.
    ///
    /// ```
    /// use multiplexer_layout::FloatingPlacement;
    ///
    /// assert_eq!(
    ///     FloatingPlacement::lookup("top-centre"),
    ///     Some(FloatingPlacement::TopCenter),
    /// );
    /// assert_eq!(
    ///     FloatingPlacement::lookup("center"),
    ///     Some(FloatingPlacement::Center),
    /// );
    /// assert_eq!(FloatingPlacement::lookup("middle"), None);
    /// ```
    pub fn lookup(input: &str) -> Option<Self> {
        match input {
            "top-left" => Some(Self::TopLeft),
            "top-centre" | "top-center" => Some(Self::TopCenter),
            "top-right" => Some(Self::TopRight),
            "centre-left" | "center-left" => Some(Self::CenterLeft),
            "centre" | "center" => Some(Self::Center),
            "centre-right" | "center-right" => Some(Self::CenterRight),
            "bottom-left" => Some(Self::BottomLeft),
            "bottom-centre" | "bottom-center" => Some(Self::BottomCenter),
            "bottom-right" => Some(Self::BottomRight),
            "top-left-centre" | "top-left-center" => Some(Self::TopLeftCenter),
            "top-right-centre" | "top-right-center" => Some(Self::TopRightCenter),
            "bottom-left-centre" | "bottom-left-center" => Some(Self::BottomLeftCenter),
            "bottom-right-centre" | "bottom-right-center" => Some(Self::BottomRightCenter),
            _ => None,
        }
    }
}

/// Stacking movement for [`Layout::reorder_floating_pane`].
///
/// [`Layout::reorder_floating_pane`]: crate::Layout::reorder_floating_pane
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZOrderMove {
    /// Move to the very front (`"front"`).
    Front,
    /// Move behind all other floating panes, ahead of tiled panes (`"back"`).
    Back,
    /// Move one visible step toward the front (`"forward"`).
    Forward,
    /// Move one visible floating step toward the back (`"backward"`).
    Backward,
    /// Move one step forward, wrapping from front to back (`"forward-loop"`).
    ForwardLoop,
    /// Move one step backward, wrapping from back to front (`"backward-loop"`).
    BackwardLoop,
}

impl ZOrderMove {
    /// Looks up a z-order movement by its tmux name.
    ///
    /// ```
    /// use multiplexer_layout::ZOrderMove;
    ///
    /// assert_eq!(
    ///     ZOrderMove::lookup("forward-loop"),
    ///     Some(ZOrderMove::ForwardLoop),
    /// );
    /// assert_eq!(ZOrderMove::lookup("top"), None);
    /// ```
    pub fn lookup(input: &str) -> Option<Self> {
        match input {
            "front" => Some(Self::Front),
            "back" => Some(Self::Back),
            "forward" => Some(Self::Forward),
            "backward" => Some(Self::Backward),
            "forward-loop" => Some(Self::ForwardLoop),
            "backward-loop" => Some(Self::BackwardLoop),
            _ => None,
        }
    }
}

/// Configuration for creating a floating pane with
/// [`Layout::add_floating_pane`].
///
/// `Default` leaves `width`, `height`, `x` and `y` unset (defaulting to half
/// the window width, a quarter of the window height and cascading placement),
/// with [`FloatingBorder::Bordered`], [`ModalPolicy::Regular`],
/// [`OverZoomPolicy::HiddenWhenZoomed`], [`FocusPolicy::Attach`] and
/// [`ZoomPolicy::Unzoom`].
///
/// [`Layout::add_floating_pane`]: crate::Layout::add_floating_pane
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatingPaneSpec {
    pub width: Option<SizeSpec>,
    pub height: Option<SizeSpec>,
    pub x: Option<PositionSpec>,
    pub y: Option<PositionSpec>,
    pub border: FloatingBorder,
    pub modal: ModalPolicy,
    pub over_zoom: OverZoomPolicy,
    pub focus: FocusPolicy,
    pub zoom: ZoomPolicy,
}

impl Default for FloatingPaneSpec {
    fn default() -> Self {
        Self {
            width: None,
            height: None,
            x: None,
            y: None,
            border: FloatingBorder::Bordered,
            modal: ModalPolicy::Regular,
            over_zoom: OverZoomPolicy::HiddenWhenZoomed,
            focus: FocusPolicy::Attach,
            zoom: ZoomPolicy::Unzoom,
        }
    }
}

/// Target coordinates and relative offsets for [`Layout::move_floating_pane`].
///
/// When `x` or `y` is `Some`, it replaces that coordinate (adjusted for border
/// padding) before `dx` and `dy` are added.
///
/// [`Layout::move_floating_pane`]: crate::Layout::move_floating_pane
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FloatingMoveSpec {
    pub x: Option<PositionSpec>,
    pub y: Option<PositionSpec>,
    pub dx: i32,
    pub dy: i32,
}

/// Configuration for detaching a tiled pane with [`Layout::float_pane`].
///
/// When `width`, `height`, `x` or `y` is `None`, the pane reuses its saved
/// floating geometry from an earlier [`Layout::retile_pane`] if present,
/// falling back to half width, a quarter height and cascading placement.
/// `Default` sets [`FloatingBorder::Bordered`] and [`FocusPolicy::Attach`].
///
/// [`Layout::float_pane`]: crate::Layout::float_pane
/// [`Layout::retile_pane`]: crate::Layout::retile_pane
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatPaneSpec {
    pub width: Option<SizeSpec>,
    pub height: Option<SizeSpec>,
    pub x: Option<PositionSpec>,
    pub y: Option<PositionSpec>,
    pub border: FloatingBorder,
    pub focus: FocusPolicy,
}

impl Default for FloatPaneSpec {
    fn default() -> Self {
        Self {
            width: None,
            height: None,
            x: None,
            y: None,
            border: FloatingBorder::Bordered,
            focus: FocusPolicy::Attach,
        }
    }
}

/// Options for [`Layout::split_with`], [`Layout::join_pane`],
/// [`Layout::join_external_pane`] and [`begin_join_pane_same_window`].
///
/// `Default` splits [`SplitAxis::TopBottom`] on [`SplitSide::After`] with
/// [`SplitScope::Target`], `size: None` (even split), [`FocusPolicy::Attach`],
/// [`ZoomPolicy::Unzoom`] and [`FloatingBorder::Bordered`]. When splitting a
/// floating pane, `size` is ignored.
///
/// [`Layout::split_with`]: crate::Layout::split_with
/// [`Layout::join_pane`]: crate::Layout::join_pane
/// [`Layout::join_external_pane`]: crate::Layout::join_external_pane
/// [`begin_join_pane_same_window`]: crate::Layout::begin_join_pane_same_window
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitOptions {
    pub axis: SplitAxis,
    pub side: SplitSide,
    pub scope: SplitScope,
    pub size: Option<SizeSpec>,
    pub focus: FocusPolicy,
    pub zoom: ZoomPolicy,
    pub border: FloatingBorder,
}

impl Default for SplitOptions {
    fn default() -> Self {
        Self {
            axis: SplitAxis::TopBottom,
            side: SplitSide::After,
            scope: SplitScope::Target,
            size: None,
            focus: FocusPolicy::Attach,
            zoom: ZoomPolicy::Unzoom,
            border: FloatingBorder::Bordered,
        }
    }
}

/// Full read-only snapshot of one pane, returned by [`Layout::pane_state`] and
/// [`Layout::pane_states`].
///
/// [`Layout::pane_state`]: crate::Layout::pane_state
/// [`Layout::pane_states`]: crate::Layout::pane_states
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneState {
    pub pane: PaneKey,
    pub rect: SignedRect,
    pub unzoomed_width: u32,
    pub unzoomed_height: u32,
    /// Whether the pane is floating in the current visible tree (`false` when
    /// hidden or currently zoomed).
    pub floating: bool,
    /// Whether the pane is floating in the saved unzoomed tree.
    pub saved_floating: bool,
    pub modal: bool,
    /// Zero-based front-to-back rank (`0` is frontmost floating; tiled panes
    /// sit behind all visible floating panes).
    pub z_index: u32,
    pub active: bool,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CascadeState {
    pub(crate) x: i32,
    pub(crate) y: i32,
}

pub(crate) fn floating_rect_valid(rect: SignedRect) -> bool {
    rect.width >= PANE_SIZE_MIN
        && rect.width <= WINDOW_SIZE_MAX
        && rect.height >= PANE_SIZE_MIN
        && rect.height <= WINDOW_SIZE_MAX
        && rect.x >= FLOATING_OFFSET_MIN
        && rect.x <= FLOATING_OFFSET_MAX
        && rect.y >= FLOATING_OFFSET_MIN
        && rect.y <= FLOATING_OFFSET_MAX
}

pub(crate) fn resolve_size_bounded(
    spec: SizeSpec,
    extent: u32,
    lo: i64,
    hi: i64,
) -> Result<i32, LayoutError> {
    let val = match spec {
        SizeSpec::Cells(n) => i64::from(n),
        SizeSpec::Percent(pct) => {
            if pct > 1_000 {
                return Err(LayoutError::InvalidSize);
            }
            (i64::from(extent) * i64::from(pct)) / 100
        }
    };
    if val < lo || val > hi {
        return Err(LayoutError::InvalidSize);
    }
    i32::try_from(val).map_err(|_| LayoutError::InvalidSize)
}

pub(crate) fn resolve_position_bounded(
    spec: PositionSpec,
    extent: u32,
    lo: i64,
    hi: i64,
) -> Result<i32, LayoutError> {
    let val = match spec {
        PositionSpec::Cells(n) => i64::from(n),
        PositionSpec::Percent(pct) => {
            if pct > 1_000 {
                return Err(LayoutError::InvalidPosition);
            }
            (i64::from(extent) * i64::from(pct)) / 100
        }
    };
    if val < lo || val > hi {
        return Err(LayoutError::InvalidPosition);
    }
    i32::try_from(val).map_err(|_| LayoutError::InvalidPosition)
}

fn resolve_cascade_coord(
    explicit: Option<i32>,
    had_arg: bool,
    size: i32,
    pad: i32,
    window_extent: i32,
    step: i32,
    last: &mut i32,
) -> Result<i32, LayoutError> {
    match explicit {
        None => {
            let candidate = if *last == 0 {
                step
            } else {
                let next = last.saturating_add(step);
                if i64::from(next) + i64::from(size) + i64::from(pad) > i64::from(window_extent) {
                    step
                } else {
                    next
                }
            };
            *last = candidate;
            Ok(candidate)
        }
        Some(pos) => {
            if had_arg {
                pos.checked_add(pad).ok_or(LayoutError::InvalidPosition)
            } else {
                Ok(pos)
            }
        }
    }
}

pub(crate) fn resolve_floating_args(
    window_width: u32,
    window_height: u32,
    border: FloatingBorder,
    saved: Option<SignedRect>,
    width_arg: Option<SizeSpec>,
    height_arg: Option<SizeSpec>,
    x_arg: Option<PositionSpec>,
    y_arg: Option<PositionSpec>,
    has_visible_floating: bool,
    cascade: CascadeState,
) -> Result<(SignedRect, CascadeState), LayoutError> {
    let max_size = i64::from(WINDOW_SIZE_MAX);
    let pad = border.pad_i32();
    let mut sx = match saved {
        Some(rect) => i32::try_from(rect.width).map_err(|_| LayoutError::InvalidSize)?,
        None => i32::try_from(window_width / 2).map_err(|_| LayoutError::InvalidSize)?,
    };
    let mut sy = match saved {
        Some(rect) => i32::try_from(rect.height).map_err(|_| LayoutError::InvalidSize)?,
        None => i32::try_from(window_height / 4).map_err(|_| LayoutError::InvalidSize)?,
    };
    let mut ox = saved.map(|rect| rect.x);
    let mut oy = saved.map(|rect| rect.y);
    if let Some(spec) = width_arg {
        sx = resolve_size_bounded(spec, window_width, 0, max_size)? - 2 * pad;
    }
    if let Some(spec) = height_arg {
        sy = resolve_size_bounded(spec, window_height, 0, max_size)? - 2 * pad;
    }
    if let Some(spec) = x_arg {
        ox = Some(resolve_position_bounded(
            spec,
            window_width,
            -i64::from(sx),
            i64::from(window_width),
        )?);
    }
    if let Some(spec) = y_arg {
        oy = Some(resolve_position_bounded(
            spec,
            window_height,
            -i64::from(sy),
            i64::from(window_height),
        )?);
    }
    let mut next_cascade = if has_visible_floating {
        cascade
    } else {
        CascadeState::default()
    };
    let win_w = i32::try_from(window_width).map_err(|_| LayoutError::InvalidSize)?;
    let win_h = i32::try_from(window_height).map_err(|_| LayoutError::InvalidSize)?;
    let final_x =
        resolve_cascade_coord(ox, x_arg.is_some(), sx, pad, win_w, 4, &mut next_cascade.x)?;
    let final_y =
        resolve_cascade_coord(oy, y_arg.is_some(), sy, pad, win_h, 2, &mut next_cascade.y)?;
    let min_i32 = i32::try_from(PANE_SIZE_MIN).expect("PANE_SIZE_MIN fits i32");
    let max_i32 = i32::try_from(WINDOW_SIZE_MAX).expect("WINDOW_SIZE_MAX fits i32");
    if sx < min_i32 || sx > max_i32 || sy < min_i32 || sy > max_i32 {
        return Err(LayoutError::InvalidSize);
    }
    let rect = SignedRect {
        x: final_x,
        y: final_y,
        width: u32::try_from(sx).map_err(|_| LayoutError::InvalidSize)?,
        height: u32::try_from(sy).map_err(|_| LayoutError::InvalidSize)?,
    };
    if !floating_rect_valid(rect) {
        return Err(LayoutError::InvalidPosition);
    }
    Ok((rect, next_cascade))
}

#[derive(Clone, Copy)]
struct SplitBox {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Clone, Copy)]
struct SplitBounds {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
    pad: i32,
}

fn split_overflow_adjust(old_box: &mut SplitBox, new_box: &mut SplitBox, bounds: SplitBounds) {
    let pad = bounds.pad;
    if bounds.left > new_box.x - pad {
        let space = old_box.x + old_box.w - bounds.left - 3 * pad + 1;
        let half = space / 2;
        new_box.w = half;
        old_box.w = half;
        new_box.x = bounds.left + pad;
        old_box.x = new_box.x + new_box.w + 2 * pad;
        if space % 2 == 0 {
            old_box.w -= 1;
        }
    } else if bounds.right < new_box.x + new_box.w + pad {
        let space = bounds.right - old_box.x - 3 * pad + 1;
        let half = space / 2;
        new_box.w = half;
        old_box.w = half;
        new_box.x = old_box.x + old_box.w + 2 * pad;
        if space % 2 == 0 {
            new_box.w -= 1;
        }
    } else if bounds.top > new_box.y - pad {
        let space = old_box.h + old_box.y - bounds.top - 3 * pad + 1;
        let half = space / 2;
        new_box.h = half;
        old_box.h = half;
        new_box.y = bounds.top + pad;
        old_box.y = new_box.y + new_box.h + 2 * pad;
        if space % 2 == 0 {
            old_box.h -= 1;
        }
    } else if bounds.bottom < new_box.y + new_box.h + pad {
        let space = bounds.bottom - old_box.y - 3 * pad + 1;
        let half = space / 2;
        new_box.h = half;
        old_box.h = half;
        new_box.y = old_box.y + old_box.h + 2 * pad;
        if space % 2 == 0 {
            new_box.h -= 1;
        }
    }
}

fn expand_full_split_box(
    old_box: SplitBox,
    new_box: &mut SplitBox,
    bounds: SplitBounds,
    axis: SplitAxis,
    side: SplitSide,
) {
    let pad = bounds.pad;
    match (axis, side) {
        (SplitAxis::LeftRight, SplitSide::Before) => {
            new_box.y = bounds.top + pad;
            new_box.h = bounds.bottom - bounds.top - 2 * pad;
            new_box.x = bounds.left + pad;
            new_box.w = old_box.x - new_box.x - 2 * pad;
        }
        (SplitAxis::LeftRight, SplitSide::After) => {
            new_box.y = bounds.top + pad;
            new_box.h = bounds.bottom - bounds.top - 2 * pad;
            new_box.w = bounds.right - new_box.x - pad;
        }
        (SplitAxis::TopBottom, SplitSide::Before) => {
            new_box.x = bounds.left + pad;
            new_box.w = bounds.right - bounds.left - 2 * pad;
            new_box.y = bounds.top + pad;
            new_box.h = old_box.y - new_box.y - 2 * pad;
        }
        (SplitAxis::TopBottom, SplitSide::After) => {
            new_box.x = bounds.left + pad;
            new_box.w = bounds.right - bounds.left - 2 * pad;
            new_box.h = bounds.bottom - new_box.y - pad;
        }
    }
}

fn split_box_to_rect(box_rect: SplitBox) -> Result<SignedRect, LayoutError> {
    let min_i32 = i32::try_from(PANE_SIZE_MIN).expect("PANE_SIZE_MIN fits i32");
    let max_i32 = i32::try_from(WINDOW_SIZE_MAX).expect("WINDOW_SIZE_MAX fits i32");
    if box_rect.w < min_i32 || box_rect.h < min_i32 || box_rect.w > max_i32 || box_rect.h > max_i32
    {
        return Err(LayoutError::NoSpace);
    }
    let rect = SignedRect {
        x: box_rect.x,
        y: box_rect.y,
        width: u32::try_from(box_rect.w).map_err(|_| LayoutError::NoSpace)?,
        height: u32::try_from(box_rect.h).map_err(|_| LayoutError::NoSpace)?,
    };
    if !floating_rect_valid(rect) {
        return Err(LayoutError::NoSpace);
    }
    Ok(rect)
}

pub(crate) fn compute_split_floating_rects(
    target: SignedRect,
    window_width: u32,
    window_height: u32,
    border: FloatingBorder,
    axis: SplitAxis,
    side: SplitSide,
    scope: SplitScope,
) -> Result<(SignedRect, SignedRect), LayoutError> {
    let win_w = i32::try_from(window_width).map_err(|_| LayoutError::NoSpace)?;
    let win_h = i32::try_from(window_height).map_err(|_| LayoutError::NoSpace)?;
    let bounds = SplitBounds {
        left: 3,
        right: win_w - 3,
        top: 1,
        bottom: win_h - 1,
        pad: border.pad_i32(),
    };
    let mut old_box = SplitBox {
        x: target.x,
        y: target.y,
        w: i32::try_from(target.width).map_err(|_| LayoutError::NoSpace)?,
        h: i32::try_from(target.height).map_err(|_| LayoutError::NoSpace)?,
    };
    if bounds.left > old_box.x - bounds.pad {
        old_box.x = bounds.left + bounds.pad;
    }
    if bounds.right < old_box.x + old_box.w + bounds.pad {
        old_box.x = bounds.right - old_box.w - bounds.pad;
    }
    if bounds.top > old_box.y - bounds.pad {
        old_box.y = bounds.top + bounds.pad;
    }
    if bounds.bottom < old_box.y + old_box.h + bounds.pad {
        old_box.y = bounds.bottom - old_box.h - bounds.pad;
    }
    let mut new_box = old_box;
    match (axis, side) {
        (SplitAxis::LeftRight, SplitSide::Before) => new_box.x -= old_box.w + 2 * bounds.pad,
        (SplitAxis::LeftRight, SplitSide::After) => new_box.x += old_box.w + 2 * bounds.pad,
        (SplitAxis::TopBottom, SplitSide::Before) => new_box.y -= old_box.h + 2 * bounds.pad,
        (SplitAxis::TopBottom, SplitSide::After) => new_box.y += old_box.h + 2 * bounds.pad,
    }
    split_overflow_adjust(&mut old_box, &mut new_box, bounds);
    if scope == SplitScope::Full {
        expand_full_split_box(old_box, &mut new_box, bounds, axis, side);
    }
    Ok((split_box_to_rect(old_box)?, split_box_to_rect(new_box)?))
}

pub(crate) fn compute_placement(
    window_width: u32,
    window_height: u32,
    pane_width: u32,
    pane_height: u32,
    border: FloatingBorder,
    placement: FloatingPlacement,
) -> (i32, i32) {
    let wx = i32::try_from(window_width).expect("window width fits i32");
    let wy = i32::try_from(window_height).expect("window height fits i32");
    let px = i32::try_from(pane_width).expect("pane width fits i32");
    let py = i32::try_from(pane_height).expect("pane height fits i32");
    let pad = border.pad_i32();
    match placement {
        FloatingPlacement::TopLeft => (pad, pad),
        FloatingPlacement::TopCenter => ((wx - px) / 2, pad),
        FloatingPlacement::TopRight => (wx - px - pad, pad),
        FloatingPlacement::CenterLeft => (pad, (wy - py) / 2),
        FloatingPlacement::Center => ((wx - px) / 2, (wy - py) / 2),
        FloatingPlacement::CenterRight => (wx - px - pad, (wy - py) / 2),
        FloatingPlacement::BottomLeft => (pad, wy - py - pad),
        FloatingPlacement::BottomCenter => ((wx - px) / 2, wy - py - pad),
        FloatingPlacement::BottomRight => (wx - px - pad, wy - py - pad),
        FloatingPlacement::TopLeftCenter => (wx / 4 - px / 2, wy / 4 - py / 2),
        FloatingPlacement::TopRightCenter => ((3 * wx) / 4 - px / 2, wy / 4 - py / 2),
        FloatingPlacement::BottomLeftCenter => (wx / 4 - px / 2, (3 * wy) / 4 - py / 2),
        FloatingPlacement::BottomRightCenter => ((3 * wx) / 4 - px / 2, (3 * wy) / 4 - py / 2),
    }
}

pub(crate) fn compute_moved_offset(
    current: (i32, i32),
    window_width: u32,
    window_height: u32,
    border: FloatingBorder,
    spec: FloatingMoveSpec,
) -> Result<(i32, i32), LayoutError> {
    let pad = border.pad_i32();
    let mut x = current.0;
    let mut y = current.1;
    if let Some(pos) = spec.x {
        let raw = resolve_position_bounded(
            pos,
            window_width,
            -i64::from(window_width),
            i64::from(window_width),
        )?;
        x = raw.checked_add(pad).ok_or(LayoutError::InvalidPosition)?;
    }
    if let Some(pos) = spec.y {
        let raw = resolve_position_bounded(
            pos,
            window_height,
            -i64::from(window_height),
            i64::from(window_height),
        )?;
        y = raw.checked_add(pad).ok_or(LayoutError::InvalidPosition)?;
    }
    x = x
        .checked_add(spec.dx)
        .ok_or(LayoutError::InvalidAdjustment)?;
    y = y
        .checked_add(spec.dy)
        .ok_or(LayoutError::InvalidAdjustment)?;
    if !(FLOATING_OFFSET_MIN..=FLOATING_OFFSET_MAX).contains(&x)
        || !(FLOATING_OFFSET_MIN..=FLOATING_OFFSET_MAX).contains(&y)
    {
        return Err(LayoutError::InvalidPosition);
    }
    Ok((x, y))
}

pub(crate) fn compute_floating_resize_absolute(
    window_extent: u32,
    border: FloatingBorder,
    axis: SplitAxis,
    spec: SizeSpec,
) -> Result<u32, LayoutError> {
    let max_size = i64::from(WINDOW_SIZE_MAX);
    let raw = resolve_size_bounded(spec, window_extent, 0, max_size).map_err(|_| match axis {
        SplitAxis::LeftRight => LayoutError::WidthTooLarge,
        SplitAxis::TopBottom => LayoutError::HeightTooLarge,
    })?;
    let mut size = u32::try_from(raw).map_err(|_| LayoutError::InvalidSize)?;
    if border == FloatingBorder::Bordered && size >= PANE_SIZE_MIN + 2 {
        size -= 2;
    }
    if !(PANE_SIZE_MIN..=WINDOW_SIZE_MAX).contains(&size) {
        return Err(LayoutError::InvalidSize);
    }
    Ok(size)
}

pub(crate) fn compute_floating_resize_relative(
    rect: SignedRect,
    axis: SplitAxis,
    delta: i64,
    anchor: ResizeAnchor,
) -> Result<SignedRect, LayoutError> {
    if delta == 0 {
        return Ok(rect);
    }
    let change = i32::try_from(delta).map_err(|_| LayoutError::InvalidAdjustment)?;
    let mut updated = rect;
    match axis {
        SplitAxis::LeftRight => {
            let next_w = i64::from(rect.width)
                .checked_add(delta)
                .ok_or(LayoutError::InvalidAdjustment)?;
            if next_w < i64::from(PANE_SIZE_MIN) || next_w > i64::from(WINDOW_SIZE_MAX) {
                return Err(LayoutError::InvalidAdjustment);
            }
            updated.width = u32::try_from(next_w).map_err(|_| LayoutError::InvalidAdjustment)?;
            if anchor == ResizeAnchor::Start {
                updated.x = rect
                    .x
                    .checked_sub(change)
                    .ok_or(LayoutError::InvalidAdjustment)?;
            }
        }
        SplitAxis::TopBottom => {
            let next_h = i64::from(rect.height)
                .checked_add(delta)
                .ok_or(LayoutError::InvalidAdjustment)?;
            if next_h < i64::from(PANE_SIZE_MIN) || next_h > i64::from(WINDOW_SIZE_MAX) {
                return Err(LayoutError::InvalidAdjustment);
            }
            updated.height = u32::try_from(next_h).map_err(|_| LayoutError::InvalidAdjustment)?;
            if anchor == ResizeAnchor::Start {
                updated.y = rect
                    .y
                    .checked_sub(change)
                    .ok_or(LayoutError::InvalidAdjustment)?;
            }
        }
    }
    if !floating_rect_valid(updated) {
        return Err(LayoutError::InvalidAdjustment);
    }
    Ok(updated)
}

pub(crate) fn clamp_floating_rect(
    rect: SignedRect,
    border: FloatingBorder,
    sx: u32,
    sy: u32,
) -> SignedRect {
    let pad = border.pad();
    let avail_x = sx.saturating_sub(2 * pad);
    let csx = if rect.width > avail_x {
        avail_x.max(PANE_SIZE_MIN)
    } else {
        rect.width
    };
    let avail_y = sy.saturating_sub(2 * pad);
    let csy = if rect.height > avail_y {
        avail_y.max(PANE_SIZE_MIN)
    } else {
        rect.height
    };
    let mut x = rect.x;
    let mut y = rect.y;
    let x_u32 = u32::from_ne_bytes(x.to_ne_bytes());
    if x_u32.wrapping_add(csx).wrapping_add(pad) > sx {
        x = if csx.saturating_add(2 * pad) >= sx {
            border.pad_i32()
        } else {
            i32::try_from(sx - csx - pad).expect("clamped x fits i32")
        };
    }
    let y_u32 = u32::from_ne_bytes(y.to_ne_bytes());
    if y_u32.wrapping_add(csy).wrapping_add(pad) > sy {
        y = if csy.saturating_add(2 * pad) >= sy {
            border.pad_i32()
        } else {
            i32::try_from(sy - csy - pad).expect("clamped y fits i32")
        };
    }
    SignedRect {
        x,
        y,
        width: csx,
        height: csy,
    }
}

pub(crate) fn add_floating_cell_in_tree(
    tree: &mut Tree,
    anchor: Option<CellId>,
    pane: PaneKey,
    rect: SignedRect,
) -> Result<CellId, LayoutError> {
    let lc = anchor.unwrap_or(tree.root);
    let has_parent = tree.cell(lc).parent.is_some();
    if !has_parent && tree.max_depth() + 1 > LAYOUT_DEPTH_MAX {
        return Err(LayoutError::DepthLimit);
    }
    let needed = if has_parent { 1 } else { 2 };
    if !tree.has_spare_cells(needed) {
        return Err(LayoutError::PaneLimit);
    }
    if !has_parent {
        let _ = tree.replace_with_node(lc, SplitAxis::TopBottom)?;
    }
    let new_id = tree.alloc_floating_pane(pane, rect)?;
    tree.insert_after(lc, new_id);
    Ok(new_id)
}

pub(crate) fn reorder_z_order(
    z_order: &mut Vec<PaneKey>,
    target: PaneKey,
    movement: ZOrderMove,
    is_visible: impl Fn(PaneKey) -> bool,
    is_visible_floating: impl Fn(PaneKey) -> bool,
    is_floating_with_hidden: impl Fn(PaneKey) -> bool,
) {
    let Some(pos) = z_order.iter().position(|&id| id == target) else {
        return;
    };
    match movement {
        ZOrderMove::Front => {
            z_order.remove(pos);
            z_order.insert(0, target);
        }
        ZOrderMove::Back => {
            z_order.remove(pos);
            insert_before_first_non_floating(z_order, target, &is_floating_with_hidden);
        }
        ZOrderMove::Forward => {
            if let Some(prev_idx) = find_prev_visible(z_order, pos, &is_visible) {
                z_order.remove(pos);
                z_order.insert(prev_idx, target);
            }
        }
        ZOrderMove::Backward => {
            if let Some(next_idx) = find_next_visible(z_order, pos, &is_visible)
                && is_visible_floating(z_order[next_idx])
            {
                z_order.remove(pos);
                z_order.insert(next_idx, target);
            }
        }
        ZOrderMove::ForwardLoop => {
            let prev = find_prev_visible(z_order, pos, &is_visible);
            z_order.remove(pos);
            if let Some(prev_idx) = prev {
                z_order.insert(prev_idx, target);
            } else {
                insert_before_first_non_floating(z_order, target, &is_floating_with_hidden);
            }
        }
        ZOrderMove::BackwardLoop => {
            if let Some(next_idx) = find_next_visible(z_order, pos, &is_visible)
                && is_visible_floating(z_order[next_idx])
            {
                z_order.remove(pos);
                z_order.insert(next_idx, target);
            } else {
                z_order.remove(pos);
                z_order.insert(0, target);
            }
        }
    }
}

pub(crate) fn set_z_order_rank(
    z_order: &mut Vec<PaneKey>,
    target: PaneKey,
    rank: u32,
    is_visible: impl Fn(PaneKey) -> bool,
    is_floating_with_hidden: impl Fn(PaneKey) -> bool,
) {
    let Some(pos) = z_order.iter().position(|&id| id == target) else {
        return;
    };
    z_order.remove(pos);
    let mut seen = 0_u32;
    let mut insert_at = z_order.len();
    for (idx, &pane) in z_order.iter().enumerate() {
        if !is_floating_with_hidden(pane) {
            insert_at = idx;
            break;
        }
        if !is_visible(pane) {
            continue;
        }
        if seen >= rank {
            insert_at = idx;
            break;
        }
        seen += 1;
    }
    z_order.insert(insert_at, target);
}

fn find_prev_visible(
    z_order: &[PaneKey],
    pos: usize,
    is_visible: &impl Fn(PaneKey) -> bool,
) -> Option<usize> {
    let mut idx = pos;
    while idx > 0 {
        idx -= 1;
        if is_visible(z_order[idx]) {
            return Some(idx);
        }
    }
    None
}

fn find_next_visible(
    z_order: &[PaneKey],
    pos: usize,
    is_visible: &impl Fn(PaneKey) -> bool,
) -> Option<usize> {
    let mut idx = pos + 1;
    while idx < z_order.len() {
        if is_visible(z_order[idx]) {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

fn insert_before_first_non_floating(
    z_order: &mut Vec<PaneKey>,
    target: PaneKey,
    is_floating_with_hidden: &impl Fn(PaneKey) -> bool,
) {
    let insert_at = z_order
        .iter()
        .position(|&pane| !is_floating_with_hidden(pane))
        .unwrap_or(z_order.len());
    z_order.insert(insert_at, target);
}
