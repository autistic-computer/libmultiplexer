use std::{error::Error, fmt};

/// Hard upper bound on [`Limits::sessions`] and session groups (1,024).
pub const SESSIONS_MAX: u32 = 1_024;
/// Hard upper bound on [`Limits::windows`] (8,192).
pub const WINDOWS_MAX: u32 = 8_192;
/// Hard upper bound on [`Limits::links`] (16,384).
pub const LINKS_MAX: u32 = 16_384;
/// Hard upper bound on [`Limits::panes`] (16,384).
pub const PANES_MAX: u32 = 16_384;
/// Hard upper bound on [`Limits::panes_per_window`] (1,024).
pub const WINDOW_PANES_MAX: u32 = multiplexer_layout::WINDOW_PANES_MAX;
/// Smallest allowed width or height of a pane or window, in cells (1).
pub const PANE_SIZE_MIN: u32 = multiplexer_layout::PANE_SIZE_MIN;
/// Largest allowed width or height of a window, in cells (10,000).
pub const WINDOW_SIZE_MAX: u32 = multiplexer_layout::WINDOW_SIZE_MAX;
/// Maximum live clients in a [`State`] (256).
///
/// [`State`]: crate::State
pub const CLIENTS_MAX: u32 = 256;
/// Largest `pane-base-index` value accepted for a window (65,535).
pub const PANE_BASE_INDEX_MAX: u32 = 65_535;
/// Hard upper bound on [`Limits::queue_depth`] (65,536).
pub const QUEUE_DEPTH_MAX: u32 = 65_536;
/// Largest allowed window link index in a session (`i32::MAX`).
pub const WINDOW_INDEX_MAX: u32 = 2_147_483_647;
/// Maximum byte length of a session, window, group, client or tty name
/// (1,024).
pub const NAME_BYTES_MAX: usize = 1_024;

const _: () = assert!(WINDOW_PANES_MAX == 1_024);
const _: () = assert!(PANE_SIZE_MIN == 1);
const _: () = assert!(WINDOW_SIZE_MAX == 10_000);
const _: () = assert!(WINDOW_INDEX_MAX == i32::MAX.cast_unsigned());

pub(crate) const fn is_valid_dimensions(width: u32, height: u32) -> bool {
    width >= PANE_SIZE_MIN
        && width <= WINDOW_SIZE_MAX
        && height >= PANE_SIZE_MIN
        && height <= WINDOW_SIZE_MAX
}

/// Explicit per-instance capacities passed to [`State::try_new`].
///
/// There is no `Default`: you choose every cap up front, between `1` and its
/// matching `*_MAX` constant. [`State::try_new`] allocates fixed-size pools
/// from these counts. Session groups share the `sessions` cap, and clients are
/// always capped at [`CLIENTS_MAX`].
///
/// # Example
///
/// ```
/// use multiplexer_state::{Limits, LimitsError, SESSIONS_MAX};
///
/// let limits = Limits {
///     sessions: 16,
///     windows: 64,
///     links: 128,
///     panes: 128,
///     panes_per_window: 16,
///     queue_depth: 64,
/// };
/// assert_eq!(limits.validate(), Ok(()));
///
/// let invalid = Limits {
///     sessions: SESSIONS_MAX + 1,
///     ..limits
/// };
/// assert_eq!(
///     invalid.validate(),
///     Err(LimitsError::ExceedsMax {
///         field: "sessions",
///         value: SESSIONS_MAX + 1,
///         max: SESSIONS_MAX,
///     }),
/// );
/// ```
///
/// [`State::try_new`]: crate::State::try_new
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Maximum live sessions (and session groups), up to [`SESSIONS_MAX`].
    pub sessions: u32,
    /// Maximum live windows, up to [`WINDOWS_MAX`].
    pub windows: u32,
    /// Maximum window links across all sessions, up to [`LINKS_MAX`].
    pub links: u32,
    /// Maximum live panes across all windows, up to [`PANES_MAX`].
    pub panes: u32,
    /// Maximum panes in a single window, up to [`WINDOW_PANES_MAX`].
    pub panes_per_window: u32,
    /// Maximum queued commands, up to [`QUEUE_DEPTH_MAX`].
    ///
    /// [`State`] validates and stores this cap for callers such as
    /// `multiplexer-engine`.
    ///
    /// [`State`]: crate::State
    pub queue_depth: u32,
}

/// Why [`Limits::validate`] rejected a [`Limits`] value.
///
/// `field` names the struct field that failed validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitsError {
    /// A capacity field was `0`; every field must be at least `1`.
    Zero { field: &'static str },
    /// A capacity field exceeded its hard `*_MAX` constant.
    ExceedsMax {
        field: &'static str,
        value: u32,
        max: u32,
    },
}

impl Limits {
    /// Checks that every field is between `1` and its matching `*_MAX` cap.
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError::Zero`] if any field is `0`, or
    /// [`LimitsError::ExceedsMax`] if any field exceeds its hard maximum.
    pub fn validate(self) -> Result<(), LimitsError> {
        check_field("sessions", self.sessions, SESSIONS_MAX)?;
        check_field("windows", self.windows, WINDOWS_MAX)?;
        check_field("links", self.links, LINKS_MAX)?;
        check_field("panes", self.panes, PANES_MAX)?;
        check_field("panes_per_window", self.panes_per_window, WINDOW_PANES_MAX)?;
        check_field("queue_depth", self.queue_depth, QUEUE_DEPTH_MAX)?;
        Ok(())
    }
}

fn check_field(field: &'static str, value: u32, max: u32) -> Result<(), LimitsError> {
    if value == 0 {
        return Err(LimitsError::Zero { field });
    }
    if value > max {
        return Err(LimitsError::ExceedsMax { field, value, max });
    }
    Ok(())
}

impl fmt::Display for LimitsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Zero { field } => write!(f, "limit {field} must be at least 1"),
            Self::ExceedsMax { field, value, max } => {
                write!(f, "limit {field} is {value}, above maximum {max}")
            }
        }
    }
}

impl Error for LimitsError {}
