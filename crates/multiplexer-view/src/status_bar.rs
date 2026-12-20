use crate::{STATUS_LINES_MAX, ViewError, WINDOW_HEIGHT_MAX};

/// Vertical placement of the client status bar (`status-position` in tmux).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StatusPosition {
    Top,
    #[default]
    Bottom,
}

/// Row split between the client status bar and the window viewport.
///
/// Returned by [`status_bar_layout`]. All row indices are zero-based from the
/// top of the client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusBarLayout {
    /// First client row of the status bar, or `None` when `status_lines` is 0.
    pub status_row: Option<u32>,
    /// Rows given to the status bar, clamped to the client height.
    pub status_lines: u32,
    /// First client row of the window viewport.
    pub window_row: u32,
    /// Client rows left for the window viewport.
    pub window_height: u32,
}

/// Divide `client_height` rows between the status bar and the window viewport.
///
/// `status_lines` is clamped to `client_height`. When the effective line count
/// is `0`, [`StatusBarLayout::status_row`] is `None` and the viewport covers
/// the entire client height.
///
/// # Example
///
/// ```
/// use multiplexer_view::{
///     StatusBarLayout, StatusPosition, status_bar_layout,
/// };
///
/// let layout = status_bar_layout(24, 2, StatusPosition::Top)?;
/// assert_eq!(
///     layout,
///     StatusBarLayout {
///         status_row: Some(0),
///         status_lines: 2,
///         window_row: 2,
///         window_height: 22,
///     }
/// );
/// # Ok::<(), multiplexer_view::ViewError>(())
/// ```
///
/// # Errors
///
/// Returns [`ViewError::HeightTooLarge`] when `client_height` exceeds
/// [`WINDOW_HEIGHT_MAX`], or [`ViewError::TooManyStatusLines`] when
/// `status_lines` exceeds [`STATUS_LINES_MAX`].
pub fn status_bar_layout(
    client_height: u32,
    status_lines: u32,
    position: StatusPosition,
) -> Result<StatusBarLayout, ViewError> {
    if client_height > WINDOW_HEIGHT_MAX {
        return Err(ViewError::HeightTooLarge {
            height: client_height,
            max: WINDOW_HEIGHT_MAX,
        });
    }
    if status_lines > STATUS_LINES_MAX {
        return Err(ViewError::TooManyStatusLines {
            lines: status_lines,
            max: STATUS_LINES_MAX,
        });
    }
    let effective_lines = status_lines.min(client_height);
    let window_height = client_height.saturating_sub(effective_lines);
    if effective_lines == 0 {
        return Ok(StatusBarLayout {
            status_row: None,
            status_lines: 0,
            window_row: 0,
            window_height,
        });
    }
    let (status_row, window_row) = match position {
        StatusPosition::Top => (0, effective_lines),
        StatusPosition::Bottom => (window_height, 0),
    };
    Ok(StatusBarLayout {
        status_row: Some(status_row),
        status_lines: effective_lines,
        window_row,
        window_height,
    })
}

/// Return the status-bar row index for messages and prompts.
///
/// Returns `0` when `status_lines` is `0`; otherwise clamps `message_line` to
/// `status_lines - 1`.
///
/// ```
/// use multiplexer_view::status_prompt_line;
///
/// assert_eq!(status_prompt_line(3, 5), 2);
/// assert_eq!(status_prompt_line(0, 3), 0);
/// ```
pub const fn status_prompt_line(status_lines: u32, message_line: u32) -> u32 {
    if status_lines == 0 {
        return 0;
    }
    let last = status_lines - 1;
    if message_line > last {
        last
    } else {
        message_line
    }
}
