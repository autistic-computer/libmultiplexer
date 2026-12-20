use std::{error::Error, fmt};

/// Error returned when a key table name, table capacity, or [`MouseView`]
/// breaks a crate limit or invariant.
///
/// Operations that return `Err` leave the caller's [`RoutingState`] and
/// [`TableActivity`] unchanged.
///
/// [`MouseView`]: crate::MouseView
/// [`RoutingState`]: crate::RoutingState
/// [`TableActivity`]: crate::TableActivity
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    /// Key table name was empty.
    TableNameEmpty,
    /// Key table name contained a NUL byte (`0`).
    TableNameContainsNul,
    /// Key table name exceeded [`TABLE_NAME_BYTES_MAX`] bytes.
    ///
    /// [`TABLE_NAME_BYTES_MAX`]: crate::TABLE_NAME_BYTES_MAX
    TableNameTooLong { len: u32, max: u32 },
    /// [`TableActivity::try_new`] was called with capacity `0`.
    ///
    /// [`TableActivity::try_new`]: crate::TableActivity::try_new
    TableActivityCapacityZero,
    /// Key table count exceeded [`TABLE_ACTIVITY_MAX`] or the capacity of a
    /// [`TableActivity`].
    ///
    /// [`TABLE_ACTIVITY_MAX`]: crate::TABLE_ACTIVITY_MAX
    /// [`TableActivity`]: crate::TableActivity
    TooManyKeyTables { count: u32, max: u32 },
    /// Client or window width exceeded [`WINDOW_WIDTH_MAX`].
    ///
    /// [`WINDOW_WIDTH_MAX`]: crate::WINDOW_WIDTH_MAX
    WidthTooLarge { width: u32, max: u32 },
    /// Client or window height exceeded [`WINDOW_HEIGHT_MAX`].
    ///
    /// [`WINDOW_HEIGHT_MAX`]: crate::WINDOW_HEIGHT_MAX
    HeightTooLarge { height: u32, max: u32 },
    /// [`MouseView::panes`] exceeded [`WINDOW_PANES_MAX`].
    ///
    /// [`MouseView::panes`]: crate::MouseView::panes
    /// [`WINDOW_PANES_MAX`]: crate::WINDOW_PANES_MAX
    TooManyPanes { count: u32, max: u32 },
    /// Status line count exceeded [`STATUS_LINES_MAX`].
    ///
    /// [`STATUS_LINES_MAX`]: crate::STATUS_LINES_MAX
    TooManyStatusLines { count: u32, max: u32 },
    /// Clickable ranges on 0-based status `line` exceeded
    /// [`STATUS_RANGES_MAX`].
    ///
    /// [`STATUS_RANGES_MAX`]: crate::STATUS_RANGES_MAX
    TooManyStatusRanges { line: u32, count: u32, max: u32 },
    /// Border clickable ranges for `pane` exceeded [`BORDER_RANGES_MAX`].
    ///
    /// [`BORDER_RANGES_MAX`]: crate::BORDER_RANGES_MAX
    TooManyBorderRanges { pane: u32, count: u32, max: u32 },
    /// A pane's border range slice fell outside [`MouseView::border_ranges`].
    ///
    /// [`MouseView::border_ranges`]: crate::MouseView::border_ranges
    BorderRangeOutOfBounds { pane: u32 },
    /// [`MouseView::window_links`] exceeded [`STATUS_WINDOWS_MAX`].
    ///
    /// [`MouseView::window_links`]: crate::MouseView::window_links
    /// [`STATUS_WINDOWS_MAX`]: crate::STATUS_WINDOWS_MAX
    TooManyWindowLinks { count: u32, max: u32 },
    /// [`MouseView::session_ids`] exceeded [`STATUS_SESSIONS_MAX`].
    ///
    /// [`MouseView::session_ids`]: crate::MouseView::session_ids
    /// [`STATUS_SESSIONS_MAX`]: crate::STATUS_SESSIONS_MAX
    TooManySessions { count: u32, max: u32 },
    /// [`MouseView::all_pane_ids`] exceeded [`STATUS_PANES_MAX`].
    ///
    /// [`MouseView::all_pane_ids`]: crate::MouseView::all_pane_ids
    /// [`STATUS_PANES_MAX`]: crate::STATUS_PANES_MAX
    TooManyTrackedPanes { count: u32, max: u32 },
    /// A pane had zero size, dimensions over [`WINDOW_WIDTH_MAX`] or
    /// [`WINDOW_HEIGHT_MAX`], or out-of-range coordinates.
    ///
    /// [`WINDOW_WIDTH_MAX`]: crate::WINDOW_WIDTH_MAX
    /// [`WINDOW_HEIGHT_MAX`]: crate::WINDOW_HEIGHT_MAX
    InvalidPaneRect { pane: u32 },
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TableNameEmpty => f.write_str("key table name is empty"),
            Self::TableNameContainsNul => f.write_str("key table name contains NUL byte"),
            Self::TableNameTooLong { len, max } => {
                write!(f, "key table name length {len} exceeds maximum {max}")
            }
            Self::TableActivityCapacityZero => {
                f.write_str("key table activity capacity must be at least 1")
            }
            Self::TooManyKeyTables { count, max } => {
                write!(f, "key table count {count} exceeds maximum {max}")
            }
            Self::WidthTooLarge { width, max } => {
                write!(f, "width {width} exceeds maximum {max}")
            }
            Self::HeightTooLarge { height, max } => {
                write!(f, "height {height} exceeds maximum {max}")
            }
            Self::TooManyPanes { count, max } => {
                write!(f, "pane count {count} exceeds maximum {max}")
            }
            Self::TooManyStatusLines { count, max } => {
                write!(f, "status line count {count} exceeds maximum {max}")
            }
            Self::TooManyStatusRanges { line, count, max } => {
                write!(
                    f,
                    "status line {line} range count {count} exceeds maximum {max}"
                )
            }
            Self::TooManyBorderRanges { pane, count, max } => {
                write!(
                    f,
                    "pane %{pane} border range count {count} exceeds maximum {max}"
                )
            }
            Self::BorderRangeOutOfBounds { pane } => {
                write!(f, "pane %{pane} border range slice is out of bounds")
            }
            Self::TooManyWindowLinks { count, max } => {
                write!(f, "window link count {count} exceeds maximum {max}")
            }
            Self::TooManySessions { count, max } => {
                write!(f, "session count {count} exceeds maximum {max}")
            }
            Self::TooManyTrackedPanes { count, max } => {
                write!(f, "tracked pane count {count} exceeds maximum {max}")
            }
            Self::InvalidPaneRect { pane } => {
                write!(f, "pane %{pane} has invalid rectangle")
            }
        }
    }
}

impl Error for InputError {}
