use std::{collections::BTreeSet, error::Error, fmt};

use multiplexer_layout::{Layout, LayoutError, PaneKey, Rect, SplitAxis};

use crate::{
    events::{EventBytes, MarkedPaneChange, PriorClientTarget, StateEvent, StateEventBuffer},
    find::FindState,
    ids::{
        ClientId, ClientSlot, LinkSlot, PaneId, PaneSlot, SessionGroupSlot, SessionId, SessionSlot,
        WindowId, WindowSlot,
    },
    limits::{
        CLIENTS_MAX, Limits, LimitsError, NAME_BYTES_MAX, PANE_BASE_INDEX_MAX, WINDOW_INDEX_MAX,
    },
    pool::Pool,
};

const _: () = assert!(size_of::<LinkRecord>() <= 32);
const _: () = assert!(size_of::<PaneRecord>() <= 256);
const _: () = assert!(size_of::<WindowRecord>() <= 256);
const _: () = assert!(size_of::<SessionRecord>() <= 512);
const _: () = assert!(size_of::<SessionGroupRecord>() <= 256);
const _: () = assert!(size_of::<ClientRecord>() <= 1_024);
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<State>();
};

/// Whether creating, linking or splitting selects the new target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetachMode {
    /// Make the new window or pane current (the tmux default).
    Select,
    /// Leave the current selection unchanged (tmux `-d`).
    Detached,
}

/// Monotonic activity timestamp in seconds and microseconds.
///
/// Matches tmux's `struct timeval` ordering. When [`State`] stamps activity
/// from a millisecond clock, timestamps never move backward: if the new clock
/// value is not later than the previous stamp, `usec` advances by `1`
/// (carrying into `sec` past `999_999`), keeping rapid calls ordered.
///
/// ```
/// use multiplexer_state::ActivityStamp;
///
/// let earlier = ActivityStamp::new(5, 250_000);
/// let later = ActivityStamp::new(5, 250_001);
/// assert!(later.is_newer_than(earlier));
/// assert!(!earlier.is_newer_than(earlier));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActivityStamp {
    /// Whole seconds since the epoch.
    pub sec: i64,
    /// Sub-second microseconds (`0..=999_999` for stamps produced by
    /// [`State`]).
    pub usec: i64,
}

const ACTIVITY_USEC_MAX: i64 = 999_999;

impl ActivityStamp {
    /// Zero timestamp (`0` seconds, `0` microseconds).
    pub const ZERO: Self = Self { sec: 0, usec: 0 };

    pub const fn new(sec: i64, usec: i64) -> Self {
        Self { sec, usec }
    }

    /// Returns `true` if `self` is strictly later than `other`.
    pub const fn is_newer_than(self, other: Self) -> bool {
        self.sec > other.sec || (self.sec == other.sec && self.usec > other.usec)
    }
}

/// Placement of the pane border status line (`pane-border-status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BorderStatus {
    Off,
    Top,
    Bottom,
}

/// Pane position and size in terminal cells.
///
/// `x` and `y` are signed so floating panes can extend past the window's top
/// or left edge, unlike [`Rect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl PaneRect {
    /// Converts a layout [`Rect`], returning `None` if `x` or `y` exceeds
    /// `i32::MAX`.
    pub fn from_layout_rect(rect: Rect) -> Option<Self> {
        Some(Self {
            x: i32::try_from(rect.x).ok()?,
            y: i32::try_from(rect.y).ok()?,
            width: rect.width,
            height: rect.height,
        })
    }

    /// Converts to a layout [`Rect`], clamping negative `x` or `y` to `0`.
    pub fn to_layout_rect(self) -> Rect {
        Rect {
            x: u32::try_from(self.x).unwrap_or(0),
            y: u32::try_from(self.y).unwrap_or(0),
            width: self.width,
            height: self.height,
        }
    }
}

/// Bit flags describing a pane's role and visibility.
///
/// ```
/// use multiplexer_state::PaneFlags;
///
/// let flags = PaneFlags::DEFAULT_TILED.union(PaneFlags::FLOATING);
/// assert!(flags.contains(PaneFlags::HAS_PTY));
/// assert!(flags.contains(PaneFlags::FLOATING));
/// assert_eq!(
///     PaneFlags::from_bits_truncate(0xff),
///     PaneFlags::HAS_PTY
///         .union(PaneFlags::VISIBLE)
///         .union(PaneFlags::FLOATING)
///         .union(PaneFlags::BORDERLESS),
/// );
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct PaneFlags(u8);

impl PaneFlags {
    /// No flags set.
    pub const NONE: Self = Self(0);
    /// The pane has a backing PTY and can accept terminal input.
    pub const HAS_PTY: Self = Self(1 << 0);
    /// The pane is currently visible in its window's layout.
    pub const VISIBLE: Self = Self(1 << 1);
    /// The pane floats above the tiled layout.
    pub const FLOATING: Self = Self(1 << 2);
    /// A floating pane drawn without a border frame.
    pub const BORDERLESS: Self = Self(1 << 3);
    /// An empty pane with no running process and no PTY.
    pub const EMPTY: Self = Self(1 << 4);
    /// A floating pane that stays visible even when a tiled pane is zoomed.
    pub const OVER_ZOOM: Self = Self(1 << 5);
    /// A tiled pane that keeps prior floating geometry after retiling.
    pub const SAVED_FLOATING_GEOM: Self = Self(1 << 6);
    /// Default flags for a normal tiled pane: [`Self::HAS_PTY`] and
    /// [`Self::VISIBLE`].
    pub const DEFAULT_TILED: Self = Self((1 << 0) | (1 << 1));

    /// Builds flags from raw bits, keeping only the low four bits (`0x0f`).
    ///
    /// Keeps [`Self::HAS_PTY`], [`Self::VISIBLE`], [`Self::FLOATING`] and
    /// [`Self::BORDERLESS`]; clears [`Self::EMPTY`], [`Self::OVER_ZOOM`],
    /// [`Self::SAVED_FLOATING_GEOM`] and bit 7.
    pub const fn from_bits_truncate(bits: u8) -> Self {
        Self(bits & 0x0f)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Returns `true` if every bit in `other` is set in `self`.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns the bitwise OR of `self` and `other`.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns the bits in `self` that are not set in `other`.
    #[must_use]
    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// Identifies a window link by its session and window index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LinkRef {
    pub session: SessionId,
    pub index: u32,
}

/// The server's marked pane (`~` target), with its session, link and window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MarkedPane {
    pub session: SessionId,
    pub link_index: u32,
    pub window: WindowId,
    pub pane: PaneId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SyncWindowCount {
    window: WindowSlot,
    count: u32,
    first_position: u32,
}

/// Which collection reached its cap in [`StateError::CapacityExceeded`] or
/// [`SnapshotError::CapacityExceeded`].
///
/// [`SnapshotError::CapacityExceeded`]: crate::SnapshotError::CapacityExceeded
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityKind {
    Sessions,
    SessionGroups,
    Windows,
    Links,
    Panes,
    PanesPerWindow,
    Clients,
}

impl fmt::Display for CapacityKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sessions => f.write_str("sessions"),
            Self::SessionGroups => f.write_str("session groups"),
            Self::Windows => f.write_str("windows"),
            Self::Links => f.write_str("window links"),
            Self::Panes => f.write_str("panes"),
            Self::PanesPerWindow => f.write_str("panes per window"),
            Self::Clients => f.write_str("clients"),
        }
    }
}

/// Alert flags on a window link or window (activity, bell, silence).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct LinkAlertFlags(u8);

impl LinkAlertFlags {
    /// No alerts set.
    pub const NONE: Self = Self(0);
    /// Output activity alert (`#` flag in tmux).
    pub const ACTIVITY: Self = Self(1 << 0);
    /// Bell alert (`!` flag in tmux).
    pub const BELL: Self = Self(1 << 1);
    /// Silence timeout alert (`~` flag in tmux).
    pub const SILENCE: Self = Self(1 << 2);
    /// All three alert flags combined.
    pub const ALL: Self = Self((1 << 0) | (1 << 1) | (1 << 2));

    /// Builds flags from raw bits, masking to the three alert bits (`0x07`).
    pub const fn from_bits_truncate(bits: u8) -> Self {
        Self(bits & 0x07)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns `true` if every bit in `other` is set in `self`.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns the bitwise OR of `self` and `other`.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Result of [`State::kill_other_links_in_session`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KillOtherLinksOutcome {
    /// Matched tmux: the kept window was linked only once in the session.
    SameAsTmux,
    /// The kept window had duplicate links in the session; duplicates were
    /// detached and the target link survived, whereas tmux kills the
    /// target window too.
    KeptDoubleLinkedTarget,
}

/// Result of [`State::link_window_with_outcome`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkWindowOutcome {
    /// Matched tmux behavior.
    SameAsTmux,
    /// Kept the marked pane on the source session instead of leaving a
    /// cross-session mismatched mark as tmux does.
    KeptMarkAcrossSessions,
}

impl LinkWindowOutcome {
    /// Returns the difference identifier when behavior diverged from tmux,
    /// or `None`.
    pub const fn quirk_id(self) -> Option<&'static str> {
        match self {
            Self::SameAsTmux => None,
            Self::KeptMarkAcrossSessions => Some("find.link-window-breaks-mark"),
        }
    }
}

/// Result of [`State::commit_new_window_at`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWindowAtOutcome {
    /// Panes destroyed when replacing an existing link closed its window.
    pub closed_panes: Vec<PaneId>,
    /// `true` if overwriting the existing link cleared the marked pane.
    pub cleared_mark: bool,
}

/// Result of [`State::link_window_at`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkWindowAtOutcome {
    /// Panes destroyed when overwriting an existing link closed its window.
    pub closed_panes: Vec<PaneId>,
    /// `true` when the marked pane was on the source link across different
    /// sessions, avoiding tmux's mismatched mark.
    pub kept_mark_across_sessions: bool,
}

/// Result of [`State::swap_window_links`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwapWindowOutcome {
    /// `true` if the marked pane was updated where tmux leaves it stale
    /// (destination marked, or source marked across sessions).
    pub fixed_mark: bool,
}

/// Index range shifted up by [`State::preview_shuffle_up`] or
/// [`State::shuffle_window_links_up`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShuffleOutcome {
    /// Window index freed for the incoming link.
    pub inserted_index: u32,
    /// First unused index above `inserted_index` that absorbed the shift.
    pub gap_index: u32,
}

/// Arguments for [`State::link_window_at`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkWindowSpec {
    pub source_session: SessionId,
    pub source_index: u32,
    pub dest_session: SessionId,
    pub dest_index: u32,
    /// Replace an existing link at `dest_index` (tmux `-k`) instead of
    /// failing.
    pub overwrite: bool,
    /// Whether to select the new link in `dest_session`.
    pub detach: DetachMode,
    /// `true` for a move (`move-window`), which relocates a cross-session
    /// mark to the destination link.
    pub is_move: bool,
}

/// Result of [`State::renumber_session_windows`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenumberOutcome {
    /// `true` if at least one link index changed.
    pub changed: bool,
    /// `true` if the same window appeared more than once in the session's
    /// last-window stack before renumbering.
    pub double_link_in_last_links: bool,
    /// `true` if the last-window stack held a non-first link to a
    /// double-linked window before renumbering.
    pub curw_window_in_last_links: bool,
}

/// Error returned when a [`State`] operation is rejected.
///
/// Lookups return `*NotFound` when the named object is not live, and
/// `Duplicate*Id` when a live object already carries that id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateError {
    /// A capacity in [`Limits`] (or [`CLIENTS_MAX`]) was reached.
    CapacityExceeded {
        kind: CapacityKind,
        max: u32,
    },
    /// A 32-bit monotonic id counter reached `u32::MAX`.
    IdExhausted {
        kind: &'static str,
    },
    /// The id was not allocated by [`State::allocate_session_id`] or was
    /// already passed by a newer committed session id.
    InvalidSessionId {
        id: SessionId,
    },
    DuplicateSessionId {
        id: SessionId,
    },
    /// The id was not allocated by [`State::allocate_window_id`] or was
    /// already passed by a newer committed window id.
    InvalidWindowId {
        id: WindowId,
    },
    DuplicateWindowId {
        id: WindowId,
    },
    /// The id was not allocated by [`State::allocate_pane_id`] or was already
    /// passed by a newer committed pane id.
    InvalidPaneId {
        id: PaneId,
    },
    DuplicatePaneId {
        id: PaneId,
    },
    /// The id was not allocated by [`State::allocate_client_id`].
    InvalidClientId {
        id: ClientId,
    },
    DuplicateClientId {
        id: ClientId,
    },
    /// Another live session already has this exact byte name.
    DuplicateSession {
        name: Vec<u8>,
    },
    /// A name or tty exceeded [`NAME_BYTES_MAX`] bytes.
    NameTooLong {
        kind: &'static str,
        len: usize,
        max: usize,
    },
    SessionNotFound {
        id: SessionId,
    },
    WindowNotFound {
        id: WindowId,
    },
    LinkNotFound {
        session: SessionId,
        index: u32,
    },
    PaneNotFound {
        id: PaneId,
    },
    ClientNotFound {
        id: ClientId,
    },
    PaneNotInWindow {
        pane: PaneId,
        window: WindowId,
    },
    /// The session already belongs to a session group.
    SessionAlreadyGrouped {
        session: SessionId,
    },
    /// Source and destination sessions are distinct members of the same group.
    SessionsAreGrouped,
    /// A window link index exceeded [`WINDOW_INDEX_MAX`].
    WindowIndexOutOfRange {
        index: u32,
        max: u32,
    },
    /// Another window is already linked at this index and overwrite was off.
    WindowIndexInUse {
        index: u32,
    },
    /// The same window is already linked at the destination index.
    SameWindowIndex {
        index: u32,
    },
    /// The window's [`Layout`] rejected the operation.
    Layout(LayoutError),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CapacityExceeded { kind, max } => {
                write!(f, "limit reached for {kind} (max {max})")
            }
            Self::IdExhausted { kind } => write!(f, "{kind} ids exhausted"),
            Self::InvalidSessionId { id } => write!(f, "invalid session id: {id}"),
            Self::DuplicateSessionId { id } => write!(f, "duplicate session id: {id}"),
            Self::InvalidWindowId { id } => write!(f, "invalid window id: {id}"),
            Self::DuplicateWindowId { id } => write!(f, "duplicate window id: {id}"),
            Self::InvalidPaneId { id } => write!(f, "invalid pane id: {id}"),
            Self::DuplicatePaneId { id } => write!(f, "duplicate pane id: {id}"),
            Self::InvalidClientId { id } => write!(f, "invalid client id: {id}"),
            Self::DuplicateClientId { id } => write!(f, "duplicate client id: {id}"),
            Self::DuplicateSession { name } => {
                write!(f, "duplicate session: {}", String::from_utf8_lossy(name))
            }
            Self::NameTooLong { kind, len, max } => {
                write!(f, "{kind} name too long ({len} bytes, max {max})")
            }
            Self::SessionNotFound { id } => write!(f, "can't find session: {id}"),
            Self::WindowNotFound { id } => write!(f, "can't find window: {id}"),
            Self::LinkNotFound { index, .. } => write!(f, "can't find window: {index}"),
            Self::PaneNotFound { id } => write!(f, "can't find pane: {id}"),
            Self::ClientNotFound { id } => write!(f, "can't find client: {id}"),
            Self::PaneNotInWindow { pane, window } => {
                write!(f, "pane {pane} does not belong to window {window}")
            }
            Self::SessionAlreadyGrouped { session } => {
                write!(f, "session {session} already belongs to a group")
            }
            Self::SessionsAreGrouped => f.write_str("sessions are grouped"),
            Self::WindowIndexOutOfRange { index, max } => {
                write!(f, "window index {index} exceeds maximum {max}")
            }
            Self::WindowIndexInUse { index } => write!(f, "index in use: {index}"),
            Self::SameWindowIndex { index } => write!(f, "same index: {index}"),
            Self::Layout(error) => write!(f, "{error}"),
        }
    }
}

impl Error for StateError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Layout(error) => Some(error),
            Self::CapacityExceeded { .. }
            | Self::IdExhausted { .. }
            | Self::InvalidSessionId { .. }
            | Self::DuplicateSessionId { .. }
            | Self::InvalidWindowId { .. }
            | Self::DuplicateWindowId { .. }
            | Self::InvalidPaneId { .. }
            | Self::DuplicatePaneId { .. }
            | Self::InvalidClientId { .. }
            | Self::DuplicateClientId { .. }
            | Self::DuplicateSession { .. }
            | Self::NameTooLong { .. }
            | Self::SessionNotFound { .. }
            | Self::WindowNotFound { .. }
            | Self::LinkNotFound { .. }
            | Self::PaneNotFound { .. }
            | Self::ClientNotFound { .. }
            | Self::PaneNotInWindow { .. }
            | Self::SessionAlreadyGrouped { .. }
            | Self::SessionsAreGrouped
            | Self::WindowIndexOutOfRange { .. }
            | Self::WindowIndexInUse { .. }
            | Self::SameWindowIndex { .. } => None,
        }
    }
}

/// Arguments for [`State::commit_new_session`],
/// [`State::commit_new_session_at`] and
/// [`State::commit_new_session_at_deferred`].
///
/// `id`, `window_id` and `pane_id` must come from
/// [`State::allocate_session_id`], [`State::allocate_window_id`] and
/// [`State::allocate_pane_id`] and commit in strictly increasing order.
/// `width` and `height` are in cells, from [`PANE_SIZE_MIN`] to
/// [`WINDOW_SIZE_MAX`].
///
/// [`PANE_SIZE_MIN`]: crate::PANE_SIZE_MIN
/// [`WINDOW_SIZE_MAX`]: crate::WINDOW_SIZE_MAX
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSessionSpec {
    pub id: SessionId,
    pub name: Vec<u8>,
    pub window_id: WindowId,
    pub window_name: Vec<u8>,
    pub pane_id: PaneId,
    /// Process id recorded for the initial pane, or `0` if none.
    pub pid: u32,
    pub width: u32,
    pub height: u32,
    /// Creation timestamp in milliseconds.
    pub now_ms: u64,
}

/// Arguments for [`State::commit_new_window`] and
/// [`State::commit_new_window_at`].
///
/// `window_id` and `pane_id` must come from [`State::allocate_window_id`] and
/// [`State::allocate_pane_id`] and commit in strictly increasing order.
/// `width` and `height` are in cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWindowSpec {
    pub session: SessionId,
    pub index: u32,
    pub window_id: WindowId,
    pub window_name: Vec<u8>,
    pub pane_id: PaneId,
    pub pid: u32,
    pub width: u32,
    pub height: u32,
    pub detach: DetachMode,
}

/// Arguments for [`State::commit_split_pane`].
///
/// `new_pane` must come from [`State::allocate_pane_id`] and commit in
/// strictly increasing order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitPaneSpec {
    pub window: WindowId,
    pub target_pane: PaneId,
    pub axis: SplitAxis,
    pub new_pane: PaneId,
    pub pid: u32,
    pub detach: DetachMode,
}

/// Read-only view of a live session returned by [`State::session`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionSnapshot<'a> {
    pub id: SessionId,
    pub name: &'a [u8],
    pub window_count: u32,
    pub current_window_index: u32,
    pub default_width: u32,
    pub default_height: u32,
}

/// Read-only view of a window link connecting a session index to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowLinkSnapshot {
    pub session: SessionId,
    pub index: u32,
    pub window: WindowId,
}

/// Read-only view of a live window returned by [`State::window`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSnapshot<'a> {
    pub id: WindowId,
    pub name: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub active_pane: PaneId,
    pub pane_count: u32,
}

/// Summary of a live pane returned by [`State::pane`].
///
/// `index` starts at the owning window's `pane-base-index`, and `rect` is the
/// pane's raw rectangle converted via [`PaneRect::to_layout_rect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneSnapshot {
    pub id: PaneId,
    pub window: WindowId,
    pub index: u32,
    pub rect: Rect,
    pub pid: u32,
}

/// Full geometry, flags and tty of a live pane returned by
/// [`State::pane_detail`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneDetail<'a> {
    pub id: PaneId,
    pub window: WindowId,
    /// Pane index in the window, starting at its `pane-base-index`.
    pub index: u32,
    /// Pane rectangle without border-status adjustment.
    pub raw: PaneRect,
    /// Full pane rectangle used by geometry lookups (matches `raw` in
    /// layout-backed windows).
    pub full: PaneRect,
    /// Monotonic counter stamped whenever the pane becomes active, used to
    /// break ties in directional pane lookups.
    pub active_point: u32,
    pub tty: &'a [u8],
    pub flags: PaneFlags,
    pub pid: u32,
}

/// Read-only view of a live client returned by [`State::client`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientSnapshot<'a> {
    pub id: ClientId,
    pub name: &'a [u8],
    pub tty: &'a [u8],
    pub session: Option<SessionId>,
    pub activity: ActivityStamp,
    /// Value of the client's `TMUX_PANE` variable, when set.
    pub tmux_pane: Option<&'a [u8]>,
}

#[derive(Clone, Debug)]
pub(crate) struct SessionRecord {
    pub(crate) id: SessionId,
    pub(crate) name: Vec<u8>,
    pub(crate) default_width: u32,
    pub(crate) default_height: u32,
    pub(crate) attached: u32,
    pub(crate) created: ActivityStamp,
    pub(crate) activity: ActivityStamp,
    pub(crate) last_attached: ActivityStamp,
    pub(crate) first_link: Option<LinkSlot>,
    pub(crate) link_count: u32,
    pub(crate) link_index: Vec<(u32, LinkSlot)>,
    pub(crate) current_link: LinkSlot,
    pub(crate) last_links: Vec<LinkSlot>,
    pub(crate) group: Option<SessionGroupSlot>,
    pub(crate) cwd: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(crate) struct SessionGroupRecord {
    pub(crate) name: Vec<u8>,
    pub(crate) members: Vec<SessionSlot>,
}

#[derive(Clone, Debug)]
pub(crate) struct WindowRecord {
    pub(crate) id: WindowId,
    pub(crate) name: Vec<u8>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) manual_width: u32,
    pub(crate) manual_height: u32,
    pub(crate) pane_base_index: u32,
    pub(crate) border_status: BorderStatus,
    pub(crate) alert_flags: LinkAlertFlags,
    pub(crate) created: ActivityStamp,
    pub(crate) activity: ActivityStamp,
    pub(crate) first_link: Option<LinkSlot>,
    pub(crate) link_count: u32,
    pub(crate) first_pane: PaneSlot,
    pub(crate) pane_count: u32,
    pub(crate) active_pane: PaneSlot,
    pub(crate) modal_pane: Option<PaneSlot>,
    pub(crate) float_cascade: (i32, i32),
    pub(crate) last_panes: Vec<PaneSlot>,
    pub(crate) z_order: Vec<PaneSlot>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LinkRecord {
    pub(crate) session: SessionSlot,
    pub(crate) window: WindowSlot,
    pub(crate) index: u32,
    pub(crate) prev_in_session: Option<LinkSlot>,
    pub(crate) next_in_session: Option<LinkSlot>,
    pub(crate) prev_in_window: Option<LinkSlot>,
    pub(crate) next_in_window: Option<LinkSlot>,
    pub(crate) alert_flags: LinkAlertFlags,
}

#[derive(Clone, Debug)]
pub(crate) struct PaneRecord {
    pub(crate) id: PaneId,
    pub(crate) window: WindowSlot,
    pub(crate) prev_in_window: Option<PaneSlot>,
    pub(crate) next_in_window: Option<PaneSlot>,
    pub(crate) pid: u32,
    pub(crate) active_point: u32,
    pub(crate) raw: PaneRect,
    pub(crate) full: PaneRect,
    pub(crate) tty: Vec<u8>,
    pub(crate) flags: PaneFlags,
}

#[derive(Clone, Debug)]
pub(crate) struct ClientRecord {
    pub(crate) id: ClientId,
    pub(crate) name: Vec<u8>,
    pub(crate) tty: Vec<u8>,
    pub(crate) session: Option<SessionSlot>,
    pub(crate) activity: ActivityStamp,
    pub(crate) tmux_pane: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MarkedSlot {
    pub(crate) session: SessionSlot,
    pub(crate) link: LinkSlot,
    pub(crate) window: WindowSlot,
    pub(crate) pane: PaneSlot,
}

/// The live multiplexer state: sessions, groups, windows, links, panes and
/// clients.
///
/// Sessions are ordered lexicographically by their byte name. Each session
/// holds one or more window links sorted by non-negative index (`0` through
/// [`WINDOW_INDEX_MAX`]), a current link and a last-window stack. A window can
/// be linked into several sessions (or several indices of one session) and is
/// destroyed when its last link is detached. Sessions in a session group share
/// identical window links at the same indices while keeping independent
/// current and last windows.
///
/// Creating a session, window or pane is two-step: allocate an id first
/// (`allocate_*_id`), perform any host work such as spawning a PTY, then
/// commit the record (`commit_*`). Session, window and pane ids must commit
/// in strictly increasing order.
///
/// Mutations append [`StateEvent`] entries to a bounded internal buffer. Read
/// them via [`State::events`], [`State::unapplied_events`] or
/// [`State::unnotified_events`], resolve byte spans via
/// [`State::event_bytes`], and drain the buffer with [`State::clear_events`]
/// after each command or batch.
///
/// # Example
///
/// ```
/// use multiplexer_state::{
///     DetachMode, Limits, NewSessionSpec, NewWindowSpec, State,
/// };
///
/// let limits = Limits {
///     sessions: 4,
///     windows: 8,
///     links: 16,
///     panes: 16,
///     panes_per_window: 8,
///     queue_depth: 16,
/// };
/// let mut state = State::try_new(limits)?;
/// let s0 = state.allocate_session_id()?;
/// let w0 = state.allocate_window_id()?;
/// let p0 = state.allocate_pane_id()?;
/// state.commit_new_session(NewSessionSpec {
///     id: s0,
///     name: b"main".to_vec(),
///     window_id: w0,
///     window_name: b"code".to_vec(),
///     pane_id: p0,
///     pid: 1000,
///     width: 80,
///     height: 24,
///     now_ms: 10,
/// })?;
///
/// let w1 = state.allocate_window_id()?;
/// let p1 = state.allocate_pane_id()?;
/// state.commit_new_window(NewWindowSpec {
///     session: s0,
///     index: 1,
///     window_id: w1,
///     window_name: b"logs".to_vec(),
///     pane_id: p1,
///     pid: 1001,
///     width: 80,
///     height: 24,
///     detach: DetachMode::Select,
/// })?;
///
/// assert_eq!(state.session(s0).unwrap().current_window_index, 1);
/// assert_eq!(state.last_window(s0)?, true);
/// assert_eq!(state.session(s0).unwrap().current_window_index, 0);
/// state.clear_events();
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct State {
    pub(crate) limits: Limits,
    pub(crate) sessions: Pool<SessionRecord>,
    pub(crate) session_groups: Pool<SessionGroupRecord>,
    pub(crate) windows: Pool<WindowRecord>,
    pub(crate) window_layouts: Vec<Option<Box<Layout>>>,
    pub(crate) links: Pool<LinkRecord>,
    pub(crate) panes: Pool<PaneRecord>,
    pub(crate) clients: Pool<ClientRecord>,
    pub(crate) session_order: Vec<SessionSlot>,
    pub(crate) session_group_order: Vec<SessionGroupSlot>,
    pub(crate) client_order: Vec<ClientSlot>,
    pub(crate) marked: Option<MarkedSlot>,
    pub(crate) next_session_id: Option<u32>,
    pub(crate) next_window_id: Option<u32>,
    pub(crate) next_pane_id: Option<u32>,
    pub(crate) next_client_id: Option<u32>,
    pub(crate) last_committed_session_id: Option<u32>,
    pub(crate) last_committed_window_id: Option<u32>,
    pub(crate) last_committed_pane_id: Option<u32>,
    pub(crate) next_active_point: u32,
    pub(crate) last_stamp: ActivityStamp,
    pub(crate) window_id_index: Vec<(WindowId, WindowSlot)>,
    pub(crate) pane_id_index: Vec<(PaneId, PaneSlot)>,
    pub(crate) group_sync_preserved_mark: bool,
    pub(crate) events: StateEventBuffer,
}

impl State {
    /// Creates an empty [`State`] with capacity limits from `limits`.
    ///
    /// Session groups use `limits.sessions` slots and clients always use
    /// [`CLIENTS_MAX`] slots.
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] if any field of `limits` is `0` or exceeds its
    /// hard maximum.
    pub fn try_new(limits: Limits) -> Result<Self, LimitsError> {
        limits.validate()?;
        Ok(Self {
            limits,
            sessions: Pool::with_capacity(limits.sessions),
            session_groups: Pool::with_capacity(limits.sessions),
            windows: Pool::with_capacity(limits.windows),
            window_layouts: Vec::new(),
            links: Pool::with_capacity(limits.links),
            panes: Pool::with_capacity(limits.panes),
            clients: Pool::with_capacity(CLIENTS_MAX),
            session_order: Vec::new(),
            session_group_order: Vec::new(),
            client_order: Vec::new(),
            marked: None,
            next_session_id: Some(0),
            next_window_id: Some(0),
            next_pane_id: Some(0),
            next_client_id: Some(0),
            last_committed_session_id: None,
            last_committed_window_id: None,
            last_committed_pane_id: None,
            next_active_point: 1,
            last_stamp: ActivityStamp::ZERO,
            window_id_index: Vec::new(),
            pane_id_index: Vec::new(),
            group_sync_preserved_mark: false,
            events: StateEventBuffer::new(limits),
        })
    }

    /// Returns and clears whether a recent session-group sync preserved a
    /// marked pane inside a synced member session.
    ///
    /// tmux recreates every member link during group sync without updating
    /// the mark; this crate keeps unchanged links intact so the mark survives.
    pub fn take_group_sync_preserved_mark(&mut self) -> bool {
        std::mem::replace(&mut self.group_sync_preserved_mark, false)
    }

    /// Returns all [`StateEvent`] entries recorded since the last
    /// [`Self::clear_events`].
    pub fn events(&self) -> &[StateEvent] {
        self.events.events()
    }

    /// Resolves a byte span carried inside a [`StateEvent`] from the current
    /// event buffer.
    ///
    /// # Panics
    ///
    /// Panics if `span` does not come from the current buffer (for example
    /// after [`Self::clear_events`]).
    pub fn event_bytes(&self, span: EventBytes) -> &[u8] {
        self.events.bytes(span)
    }

    /// Returns events recorded after the last [`Self::mark_events_applied`].
    pub fn unapplied_events(&self) -> &[StateEvent] {
        self.events.unapplied_events()
    }

    /// Advances the applied cursor to the end of the current event buffer.
    pub fn mark_events_applied(&mut self) {
        self.events.mark_applied();
    }

    /// Returns events recorded after the last [`Self::mark_events_notified`].
    pub fn unnotified_events(&self) -> &[StateEvent] {
        self.events.unnotified_events()
    }

    /// Returns `true` if any events follow the notified cursor.
    pub fn has_unnotified_events(&self) -> bool {
        self.events.has_unnotified()
    }

    /// Advances the notified cursor to the end of the current event buffer.
    pub fn mark_events_notified(&mut self) {
        self.events.mark_notified();
    }

    /// Empties the event buffer, drops its byte arena and resets both cursors.
    ///
    /// Call this after processing each command or batch; pushing past
    /// [`Self::event_buffer_max`] panics.
    pub fn clear_events(&mut self) {
        self.events.clear();
    }

    /// Moves all buffered events, bytes and cursors into a
    /// [`SavedStateEvents`], leaving the buffer empty.
    ///
    /// [`SavedStateEvents`]: crate::SavedStateEvents
    pub fn take_event_snapshot(&mut self) -> crate::events::SavedStateEvents {
        self.events.take_snapshot()
    }

    /// Prepends saved events ahead of the current buffer, shifting byte spans
    /// and preserving cursors.
    pub fn prepend_event_snapshot(&mut self, saved: crate::events::SavedStateEvents) {
        self.events.prepend_snapshot(saved);
    }

    /// Returns the maximum number of events the buffer can hold before
    /// [`Self::clear_events`] must be called.
    pub const fn event_buffer_max(&self) -> usize {
        self.events.max_events()
    }

    /// Returns `true` if the event buffer is non-empty.
    pub fn has_pending_events(&self) -> bool {
        !self.events.is_empty()
    }

    /// Returns `true` if any events follow the applied cursor.
    pub fn has_unapplied_events(&self) -> bool {
        self.events.has_unapplied()
    }

    /// Returns the link to `window` in the lexicographically first session
    /// name, breaking ties by lowest window index.
    pub fn first_window_link(&self, window: WindowId) -> Option<WindowLinkSnapshot> {
        let window_slot = self.find_window_slot_by_id(window)?;
        let record = self.window_record(window_slot);
        let first = record.first_link?;
        if record.link_count == 1 {
            let link = self.link_record(first);
            return Some(WindowLinkSnapshot {
                session: self.session_record(link.session).id,
                index: link.index,
                window,
            });
        }
        let mut best: Option<(&[u8], u32, SessionId)> = None;
        let mut cursor = Some(first);
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            let session = self.session_record(link.session);
            let candidate = (session.name.as_slice(), link.index, session.id);
            let replace = match best {
                None => true,
                Some((best_name, best_idx, _)) => {
                    candidate.0 < best_name || (candidate.0 == best_name && candidate.1 < best_idx)
                }
            };
            if replace {
                best = Some(candidate);
            }
            cursor = link.next_in_window;
        }
        best.map(|(_, index, session)| WindowLinkSnapshot {
            session,
            index,
            window,
        })
    }

    pub const fn limits(&self) -> Limits {
        self.limits
    }

    pub const fn session_count(&self) -> u32 {
        self.sessions.live_count()
    }

    pub const fn client_count(&self) -> u32 {
        self.clients.live_count()
    }

    /// Returns a read-only snapshot of session `id`, or `None` if not live.
    pub fn session(&self, id: SessionId) -> Option<SessionSnapshot<'_>> {
        let slot = self.find_session_slot_by_id(id)?;
        let record = self.session_record(slot);
        let current_window_index = self.link_record(record.current_link).index;
        Some(SessionSnapshot {
            id: record.id,
            name: &record.name,
            window_count: record.link_count,
            current_window_index,
            default_width: record.default_width,
            default_height: record.default_height,
        })
    }

    /// Looks up a live session by exact byte name.
    pub fn session_by_name(&self, name: &[u8]) -> Option<SessionId> {
        let slot = self.find_session_slot_by_name(name)?;
        Some(self.session_record(slot).id)
    }

    /// Returns the attached-client count recorded on session `id`.
    pub fn session_attached_count(&self, id: SessionId) -> Option<u32> {
        let slot = self.find_session_slot_by_id(id)?;
        Some(self.session_record(slot).attached)
    }

    /// Returns the last activity timestamp of session `id`.
    pub fn session_activity(&self, id: SessionId) -> Option<ActivityStamp> {
        let slot = self.find_session_slot_by_id(id)?;
        Some(self.session_record(slot).activity)
    }

    /// Returns the creation timestamp of session `id`.
    pub fn session_created(&self, id: SessionId) -> Option<ActivityStamp> {
        let slot = self.find_session_slot_by_id(id)?;
        Some(self.session_record(slot).created)
    }

    /// Returns when a client last attached to session `id`, or
    /// [`ActivityStamp::ZERO`] if never attached.
    pub fn session_last_attached(&self, id: SessionId) -> Option<ActivityStamp> {
        let slot = self.find_session_slot_by_id(id)?;
        Some(self.session_record(slot).last_attached)
    }

    /// Updates session `id`'s activity timestamp monotonically from `now_ms`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `id` is not live.
    pub fn touch_session_activity(&mut self, id: SessionId, now_ms: u64) -> Result<(), StateError> {
        let slot = self
            .find_session_slot_by_id(id)
            .ok_or(StateError::SessionNotFound { id })?;
        let activity = self.activity_stamp_from_ms(now_ms);
        self.session_record_mut(slot).activity = activity;
        Ok(())
    }

    /// Overwrites the attached-client counter on session `id` without touching
    /// client records.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `id` is not live.
    pub fn set_session_attached(&mut self, id: SessionId, attached: u32) -> Result<(), StateError> {
        let slot = self
            .find_session_slot_by_id(id)
            .ok_or(StateError::SessionNotFound { id })?;
        self.session_record_mut(slot).attached = attached;
        Ok(())
    }

    /// Returns the name of the session group containing `id`, if any.
    pub fn session_group_of(&self, id: SessionId) -> Option<&[u8]> {
        let slot = self.find_session_slot_by_id(id)?;
        let group_slot = self.session_record(slot).group?;
        Some(&self.session_group_record(group_slot).name)
    }

    /// Clears `out` and fills it with the member session ids of `group_name`
    /// in join order.
    pub fn collect_session_group_members(&self, group_name: &[u8], out: &mut Vec<SessionId>) {
        out.clear();
        self.for_each_session_group_member(group_name, |sid| out.push(sid));
    }

    /// Visits every member session of `group_name` in join order; does nothing
    /// if the group does not exist.
    pub fn for_each_session_group_member(&self, group_name: &[u8], mut f: impl FnMut(SessionId)) {
        let Some(group_slot) = self.find_session_group_by_name(group_name) else {
            return;
        };
        for &session_slot in &self.session_group_record(group_slot).members {
            f(self.session_record(session_slot).id);
        }
    }

    /// Returns how many sessions belong to `group_name`, or `0` if absent.
    pub fn session_group_member_count(&self, group_name: &[u8]) -> usize {
        self.find_session_group_by_name(group_name)
            .map_or(0, |slot| self.session_group_record(slot).members.len())
    }

    /// Adds `session` to `group_name`, creating the group or syncing
    /// `session`'s links to the existing group.
    ///
    /// Same as [`Self::add_session_to_group_with_closed`], discarding any
    /// closed pane ids.
    ///
    /// # Errors
    ///
    /// Same as [`Self::add_session_to_group_with_closed`].
    pub fn add_session_to_group(
        &mut self,
        group_name: &[u8],
        session: SessionId,
    ) -> Result<(), StateError> {
        let mut closed_panes = Vec::new();
        self.add_session_to_group_with_closed(group_name, session, &mut closed_panes)
    }

    /// Adds `session` to `group_name`, syncing its links and appending any
    /// closed panes to `closed_panes`.
    ///
    /// If `group_name` does not exist, creates a new group containing
    /// `session`. Otherwise appends `session` and replaces its window links
    /// with those of the group's first member, destroying any window that
    /// loses its last link. Does not clear `closed_panes` first.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::NameTooLong`], [`StateError::SessionNotFound`],
    /// [`StateError::SessionAlreadyGrouped`], or
    /// [`StateError::CapacityExceeded`] (`Links` or `SessionGroups`), leaving
    /// state unchanged.
    pub fn add_session_to_group_with_closed(
        &mut self,
        group_name: &[u8],
        session: SessionId,
        closed_panes: &mut Vec<PaneId>,
    ) -> Result<(), StateError> {
        validate_name_len("session group", group_name)?;
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        if self.session_record(session_slot).group.is_some() {
            return Err(StateError::SessionAlreadyGrouped { session });
        }
        if let Some(group_slot) = self.find_session_group_by_name(group_name) {
            let target_slot = self.session_group_record(group_slot).members[0];
            let target_links = self.session_record(target_slot).link_count;
            let current_links = self.session_record(session_slot).link_count;
            let extra_links = target_links.saturating_sub(current_links);
            if !self.links.has_spare(extra_links) {
                return Err(StateError::CapacityExceeded {
                    kind: CapacityKind::Links,
                    max: self.limits.links,
                });
            }
            self.session_group_record_mut(group_slot)
                .members
                .push(session_slot);
            self.session_record_mut(session_slot).group = Some(group_slot);
            let group_size = self.session_group_size(session_slot);
            let group_bytes = self.events.push_bytes(group_name);
            self.events.push(StateEvent::SessionAddedToGroup {
                session,
                group: group_bytes,
                group_size,
            });
            self.sync_session_to_target(target_slot, session_slot, closed_panes);
            return Ok(());
        }
        let group_slot = self.create_session_group(group_name.to_vec())?;
        self.session_group_record_mut(group_slot)
            .members
            .push(session_slot);
        self.session_record_mut(session_slot).group = Some(group_slot);
        let group_bytes = self.events.push_bytes(group_name);
        self.events.push(StateEvent::SessionAddedToGroup {
            session,
            group: group_bytes,
            group_size: 1,
        });
        Ok(())
    }

    /// Returns `true` if a live session group has exact byte name `name`.
    pub fn has_session_group(&self, name: &[u8]) -> bool {
        self.find_session_group_by_name(name).is_some()
    }

    /// Returns the working directory stored on session `id`.
    pub fn session_cwd(&self, id: SessionId) -> Option<&[u8]> {
        let slot = self.find_session_slot_by_id(id)?;
        Some(&self.session_record(slot).cwd)
    }

    /// Sets the working directory stored on session `id` (raw bytes, no length
    /// cap).
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `id` is not live.
    pub fn set_session_cwd(&mut self, id: SessionId, cwd: Vec<u8>) -> Result<(), StateError> {
        let slot = self
            .find_session_slot_by_id(id)
            .ok_or(StateError::SessionNotFound { id })?;
        self.session_record_mut(slot).cwd = cwd;
        Ok(())
    }

    /// Returns how many session links currently point to window `id`.
    pub fn window_link_count(&self, id: WindowId) -> Option<u32> {
        let slot = self.find_window_slot_by_id(id)?;
        Some(self.window_record(slot).link_count)
    }

    /// Clears `out` and fills it with distinct sessions linked to `window`,
    /// ordered by session name.
    pub fn collect_window_sessions(&self, window: WindowId, out: &mut Vec<SessionId>) {
        out.clear();
        let Some(window_slot) = self.find_window_slot_by_id(window) else {
            return;
        };
        for &session_slot in &self.session_order {
            if self
                .find_first_link_for_window(session_slot, window_slot)
                .is_some()
            {
                out.push(self.session_record(session_slot).id);
            }
        }
    }

    /// Returns `true` if `session` has at least one link to `window`.
    pub fn session_has_window(&self, session: SessionId, window: WindowId) -> bool {
        let Some(session_slot) = self.find_session_slot_by_id(session) else {
            return false;
        };
        let Some(window_slot) = self.find_window_slot_by_id(window) else {
            return false;
        };
        self.find_first_link_for_window(session_slot, window_slot)
            .is_some()
    }

    /// Returns the alert flags currently set on link `session:index`.
    pub fn link_alert_flags(&self, session: SessionId, index: u32) -> Option<LinkAlertFlags> {
        let session_slot = self.find_session_slot_by_id(session)?;
        let link_slot = self.find_link_in_session(session_slot, index)?;
        Some(self.link_record(link_slot).alert_flags)
    }

    /// Returns the union of alert flags currently recorded on `window`.
    pub fn window_alert_flags(&self, window: WindowId) -> Option<LinkAlertFlags> {
        let window_slot = self.find_window_slot_by_id(window)?;
        Some(self.window_record(window_slot).alert_flags)
    }

    /// Replaces the alert flags on link `session:index` and unions `flags`
    /// into the target window's flags.
    ///
    /// Clearing bits on one link does not clear bits already recorded on the
    /// window itself.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] or [`StateError::LinkNotFound`].
    pub fn set_link_alert_flags(
        &mut self,
        session: SessionId,
        index: u32,
        flags: LinkAlertFlags,
    ) -> Result<(), StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let link_slot = self
            .find_link_in_session(session_slot, index)
            .ok_or(StateError::LinkNotFound { session, index })?;
        self.link_record_mut(link_slot).alert_flags = flags;
        let window_slot = self.link_record(link_slot).window;
        let window = self.window_record_mut(window_slot);
        window.alert_flags = window.alert_flags.union(flags);
        Ok(())
    }

    /// Returns the most recently active session other than `exclude`,
    /// optionally restricted to sessions with `attached == 0`.
    pub fn newest_other_session(
        &self,
        exclude: SessionId,
        unattached_only: bool,
    ) -> Option<SessionId> {
        let slot = self.best_session_slot(false, |candidate| {
            candidate.id != exclude && (!unattached_only || candidate.attached == 0)
        })?;
        Some(self.session_record(slot).id)
    }

    /// Returns the next or previous session in lexicographic name order,
    /// wrapping around, or `None` if fewer than two sessions exist or `id` is
    /// not live.
    pub fn adjacent_session_by_name(&self, id: SessionId, previous: bool) -> Option<SessionId> {
        let len = self.session_order.len();
        if len <= 1 {
            return None;
        }
        let pos = self
            .session_order
            .iter()
            .position(|&slot| self.session_record(slot).id == id)?;
        let next_pos = if previous {
            if pos == 0 { len - 1 } else { pos - 1 }
        } else if pos + 1 == len {
            0
        } else {
            pos + 1
        };
        Some(self.session_record(self.session_order[next_pos]).id)
    }

    /// Returns the live session with the newest activity timestamp, or `None`
    /// when there are no sessions.
    pub fn best_session(&self) -> Option<SessionId> {
        let slot = self.best_session_slot(false, |_| true)?;
        Some(self.session_record(slot).id)
    }

    /// Returns a read-only snapshot of window `id`, or `None` if not live.
    pub fn window(&self, id: WindowId) -> Option<WindowSnapshot<'_>> {
        let slot = self.find_window_slot_by_id(id)?;
        let record = self.window_record(slot);
        let active_pane = self.pane_record(record.active_pane).id;
        Some(WindowSnapshot {
            id: record.id,
            name: &record.name,
            width: record.width,
            height: record.height,
            active_pane,
            pane_count: record.pane_count,
        })
    }

    /// Returns the pane border status placement of window `id`.
    pub fn window_border_status(&self, id: WindowId) -> Option<BorderStatus> {
        let slot = self.find_window_slot_by_id(id)?;
        Some(self.window_record(slot).border_status)
    }

    /// Returns the starting pane index (`pane-base-index`) of window `id`.
    pub fn window_pane_base_index(&self, id: WindowId) -> Option<u32> {
        let slot = self.find_window_slot_by_id(id)?;
        Some(self.window_record(slot).pane_base_index)
    }

    /// Sets window `id`'s `pane-base-index`, clamping `base` to
    /// [`PANE_BASE_INDEX_MAX`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] if `id` is not live.
    pub fn set_window_pane_base_index(
        &mut self,
        id: WindowId,
        base: u32,
    ) -> Result<(), StateError> {
        let slot = self
            .find_window_slot_by_id(id)
            .ok_or(StateError::WindowNotFound { id })?;
        self.window_record_mut(slot).pane_base_index = base.min(PANE_BASE_INDEX_MAX);
        Ok(())
    }

    /// Sets window `id`'s pane border status placement.
    ///
    /// Does not emit pane-resize events on its own; call
    /// [`Self::fix_window_panes_border_change`] to record affected pane
    /// heights.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] if `id` is not live.
    pub fn set_window_border_status(
        &mut self,
        id: WindowId,
        status: BorderStatus,
    ) -> Result<(), StateError> {
        let slot = self
            .find_window_slot_by_id(id)
            .ok_or(StateError::WindowNotFound { id })?;
        self.window_record_mut(slot).border_status = status;
        Ok(())
    }

    /// Returns the creation timestamp of window `id`.
    pub fn window_created(&self, id: WindowId) -> Option<ActivityStamp> {
        let slot = self.find_window_slot_by_id(id)?;
        Some(self.window_record(slot).created)
    }

    /// Returns the last activity timestamp of window `id`.
    pub fn window_activity(&self, id: WindowId) -> Option<ActivityStamp> {
        let slot = self.find_window_slot_by_id(id)?;
        Some(self.window_record(slot).activity)
    }

    /// Sets both creation and activity timestamps of window `id` monotonically
    /// from `now_ms`; no-op if not live.
    pub fn set_window_timestamps(&mut self, id: WindowId, now_ms: u64) {
        if let Some(slot) = self.find_window_slot_by_id(id) {
            let stamp = self.activity_stamp_from_ms(now_ms);
            let record = self.window_record_mut(slot);
            record.created = stamp;
            record.activity = stamp;
        }
    }

    /// Updates window `id`'s activity timestamp monotonically from `now_ms`;
    /// no-op if not live.
    pub fn touch_window_activity(&mut self, id: WindowId, now_ms: u64) {
        if let Some(slot) = self.find_window_slot_by_id(id) {
            let stamp = self.activity_stamp_from_ms(now_ms);
            self.window_record_mut(slot).activity = stamp;
        }
    }

    /// Updates client `id`'s activity timestamp monotonically from `now_ms`;
    /// no-op if not live.
    pub fn touch_client_activity(&mut self, id: ClientId, now_ms: u64) {
        if let Some(slot) = self.find_client_slot_by_id(id) {
            let stamp = self.activity_stamp_from_ms(now_ms);
            self.client_record_mut(slot).activity = stamp;
        }
    }

    /// Returns `true` if window `id` is currently zoomed on one pane.
    pub fn window_is_zoomed(&self, id: WindowId) -> bool {
        self.find_window_slot_by_id(id)
            .and_then(|slot| self.window_layout(slot))
            .is_some_and(Layout::is_zoomed)
    }

    /// Borrows a window's layout, including panes hidden by zoom.
    ///
    /// Clone the layout to preview how a resize would fit the split tree
    /// without changing the window or emitting events.
    pub fn layout(&self, id: WindowId) -> Option<&Layout> {
        self.window_layout(self.find_window_slot_by_id(id)?)
    }

    /// Returns the zoomed pane in window `id`, if zoomed.
    pub fn window_zoomed_pane(&self, id: WindowId) -> Option<PaneId> {
        let slot = self.find_window_slot_by_id(id)?;
        let key = self.window_layout(slot)?.zoomed_pane()?;
        Some(PaneId::new(key.raw()))
    }

    /// Returns `true` if `pane` is floating in `window`'s visible layout tree.
    ///
    /// Returns `false` for floating panes currently hidden behind a zoomed
    /// tiled pane; see [`Self::pane_is_floating_with_hidden`].
    pub fn pane_is_floating(&self, window: WindowId, pane: PaneId) -> bool {
        self.find_window_slot_by_id(window)
            .and_then(|slot| self.window_layout(slot))
            .is_some_and(|layout| layout.is_pane_floating(PaneKey::new(pane.raw())))
    }

    /// Returns `true` if `pane` is floating in `window`, including panes
    /// currently hidden by zoom.
    pub fn pane_is_floating_with_hidden(&self, window: WindowId, pane: PaneId) -> bool {
        self.find_window_slot_by_id(window)
            .and_then(|slot| self.window_layout(slot))
            .is_some_and(|layout| layout.is_pane_floating_with_hidden(PaneKey::new(pane.raw())))
    }

    /// Returns `true` if `pane` is floating in `window`'s unzoomed layout
    /// tree.
    pub fn pane_is_saved_floating(&self, window: WindowId, pane: PaneId) -> bool {
        self.find_window_slot_by_id(window)
            .and_then(|slot| self.window_layout(slot))
            .and_then(|layout| layout.pane_state(PaneKey::new(pane.raw())))
            .is_some_and(|st| st.saved_floating)
    }

    /// Dumps `(full, visible)` layout strings for window `id` in tmux v1
    /// checksum format or JSON (`json == true`).
    ///
    /// Returns `None` if the window is not live or has no layout tree.
    pub fn window_layout_strings(&self, id: WindowId, json: bool) -> Option<(String, String)> {
        let (layout, base) = self.window_layout_with_focus(id)?;
        if json {
            let full = layout.dump_v2(base).unwrap_or_default();
            let visible = layout.dump_visible_v2(base).unwrap_or_default();
            Some((full, visible))
        } else {
            Some((layout.dump_v1(), layout.dump_visible_v1()))
        }
    }

    /// Dumps the full layout string for window `id` as it stood just before
    /// the window was zoomed, in tmux v1 checksum format or JSON
    /// (`json == true`).
    ///
    /// Differs from the first string of [`State::window_layout_strings`]
    /// only in JSON, and only in the `"z"` of floating panes while a floating
    /// pane is zoomed. It is the layout to report for a change that happened
    /// before the zoom and is reported after it.
    ///
    /// Returns `None` if the window is not live or has no layout tree.
    pub fn window_layout_string_before_zoom(&self, id: WindowId, json: bool) -> Option<String> {
        let (layout, base) = self.window_layout_with_focus(id)?;
        if json {
            Some(layout.dump_v2_before_zoom(base).unwrap_or_default())
        } else {
            Some(layout.dump_v1())
        }
    }

    fn window_layout_with_focus(&self, id: WindowId) -> Option<(Layout, u32)> {
        let slot = self.find_window_slot_by_id(id)?;
        let record = self.window_record(slot);
        let mut layout = self.window_layout(slot)?.clone();
        let active = PaneKey::new(self.pane_record(record.active_pane).id.raw());
        let last: Vec<PaneKey> = record
            .last_panes
            .iter()
            .map(|&pane_slot| PaneKey::new(self.pane_record(pane_slot).id.raw()))
            .collect();
        drop(layout.set_focus(active, &last));
        Some((layout, record.pane_base_index))
    }

    /// Looks up the window link at `session:index`.
    pub fn window_link(&self, session: SessionId, index: u32) -> Option<WindowLinkSnapshot> {
        let session_slot = self.find_session_slot_by_id(session)?;
        let link_slot = self.find_link_in_session(session_slot, index)?;
        let link = self.link_record(link_slot);
        let window_id = self.window_record(link.window).id;
        Some(WindowLinkSnapshot {
            session,
            index: link.index,
            window: window_id,
        })
    }

    /// Returns a summary snapshot of pane `id`, or `None` if not live.
    pub fn pane(&self, id: PaneId) -> Option<PaneSnapshot> {
        let pane_slot = self.find_pane_slot_by_id(id)?;
        let pane = self.pane_record(pane_slot);
        let window = self.window_record(pane.window);
        let index = self.pane_index_in_window(pane.window, pane_slot);
        Some(PaneSnapshot {
            id: pane.id,
            window: window.id,
            index,
            rect: pane.raw.to_layout_rect(),
            pid: pane.pid,
        })
    }

    /// Returns full geometry, flags, tty and `active_point` for pane `id`.
    pub fn pane_detail(&self, id: PaneId) -> Option<PaneDetail<'_>> {
        let pane_slot = self.find_pane_slot_by_id(id)?;
        let pane = self.pane_record(pane_slot);
        let window = self.window_record(pane.window);
        let index = self.pane_index_in_window(pane.window, pane_slot);
        Some(PaneDetail {
            id: pane.id,
            window: window.id,
            index,
            raw: pane.raw,
            full: pane.full,
            active_point: pane.active_point,
            tty: &pane.tty,
            flags: pane.flags,
            pid: pane.pid,
        })
    }

    /// Returns a read-only snapshot of client `id`, or `None` if not live.
    pub fn client(&self, id: ClientId) -> Option<ClientSnapshot<'_>> {
        let slot = self.find_client_slot_by_id(id)?;
        let record = self.client_record(slot);
        let session = record.session.map(|s| self.session_record(s).id);
        Some(ClientSnapshot {
            id: record.id,
            name: &record.name,
            tty: &record.tty,
            session,
            activity: record.activity,
            tmux_pane: record.tmux_pane.as_deref(),
        })
    }

    /// Returns the server's currently marked pane, if set.
    pub fn marked_pane(&self) -> Option<MarkedPane> {
        let mark = self.marked?;
        Some(MarkedPane {
            session: self.session_record(mark.session).id,
            link_index: self.link_record(mark.link).index,
            window: self.window_record(mark.window).id,
            pane: self.pane_record(mark.pane).id,
        })
    }

    /// Sets the marked pane without recording a
    /// [`StateEvent::MarkedPaneChanged`] event.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`], [`StateError::LinkNotFound`]
    /// or [`StateError::PaneNotInWindow`].
    pub fn set_marked_pane(
        &mut self,
        session: SessionId,
        link_index: u32,
        pane: PaneId,
    ) -> Result<(), StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let link_slot = self.find_link_in_session(session_slot, link_index).ok_or(
            StateError::LinkNotFound {
                session,
                index: link_index,
            },
        )?;
        let window_slot = self.link_record(link_slot).window;
        let window_id = self.window_record(window_slot).id;
        let pane_slot =
            self.find_pane_in_window(window_slot, pane)
                .ok_or(StateError::PaneNotInWindow {
                    pane,
                    window: window_id,
                })?;
        self.set_marked_slot(Some(MarkedSlot {
            session: session_slot,
            link: link_slot,
            window: window_slot,
            pane: pane_slot,
        }));
        Ok(())
    }

    /// Sets the marked pane and records [`StateEvent::MarkedPaneChanged`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`], [`StateError::LinkNotFound`]
    /// or [`StateError::PaneNotInWindow`].
    pub fn select_pane_set_mark(
        &mut self,
        session: SessionId,
        link_index: u32,
        pane: PaneId,
    ) -> Result<(), StateError> {
        let old_pub = self.marked_pane();
        self.set_marked_pane(session, link_index, pane)?;
        let new_pub = self
            .marked_pane()
            .expect("set_marked_pane leaves mark populated");
        self.events.push(StateEvent::MarkedPaneChanged {
            change: MarkedPaneChange {
                old_pane: old_pub.map(|m| m.pane),
                new_pane: Some(new_pub.pane),
                active_window: new_pub.window,
                active_pane: new_pub.pane,
            },
        });
        Ok(())
    }

    /// Clears the marked pane and records [`StateEvent::MarkedPaneChanged`],
    /// using `window` and `pane` as fallback active ids if no mark was set.
    pub fn select_pane_clear_mark(&mut self, window: WindowId, pane: PaneId) {
        let old_pub = self.marked_pane();
        self.set_marked_slot(None);
        let (active_window, active_pane) = old_pub.map_or((window, pane), |m| (m.window, m.pane));
        self.events.push(StateEvent::MarkedPaneChanged {
            change: MarkedPaneChange {
                old_pane: old_pub.map(|m| m.pane),
                new_pane: None,
                active_window,
                active_pane,
            },
        });
    }

    /// Clears the marked pane without recording an event.
    pub fn clear_marked_pane(&mut self) {
        self.set_marked_slot(None);
    }

    /// Clears `out` and fills it with live session ids in lexicographic name
    /// order.
    pub fn collect_sessions(&self, out: &mut Vec<SessionId>) {
        out.clear();
        for &slot in &self.session_order {
            out.push(self.session_record(slot).id);
        }
    }

    /// Clears `out` and fills it with `session`'s window links in ascending
    /// index order.
    pub fn collect_session_links(&self, session: SessionId, out: &mut Vec<WindowLinkSnapshot>) {
        out.clear();
        let Some(session_slot) = self.find_session_slot_by_id(session) else {
            return;
        };
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            let window = self.window_record(link.window).id;
            out.push(WindowLinkSnapshot {
                session,
                index: link.index,
                window,
            });
            cursor = link.next_in_session;
        }
    }

    /// Clears `out` and fills it with `window`'s panes in window pane order.
    pub fn collect_window_panes(&self, window: WindowId, out: &mut Vec<PaneId>) {
        out.clear();
        let Some(window_slot) = self.find_window_slot_by_id(window) else {
            return;
        };
        let mut cursor = Some(self.window_record(window_slot).first_pane);
        while let Some(pane_slot) = cursor {
            let pane = self.pane_record(pane_slot);
            out.push(pane.id);
            cursor = pane.next_in_window;
        }
    }

    /// Clears `out` and fills it with live client ids in connection order.
    pub fn collect_clients(&self, out: &mut Vec<ClientId>) {
        out.clear();
        self.for_each_client(|cid| out.push(cid));
    }

    /// Visits every live client id in connection order.
    pub fn for_each_client(&self, mut f: impl FnMut(ClientId)) {
        for &slot in &self.client_order {
            f(self.client_record(slot).id);
        }
    }

    /// Clears `out` and fills it with all live window ids in pool-slot order.
    pub fn collect_windows(&self, out: &mut Vec<WindowId>) {
        out.clear();
        for (_, window) in self.windows.iter_live() {
            out.push(window.id);
        }
    }

    /// Clears `out` and fills it with `(pane, window)` pairs for all live
    /// panes in pool-slot order.
    pub fn collect_pane_windows(&self, out: &mut Vec<(PaneId, WindowId)>) {
        out.clear();
        for (_, pane) in self.panes.iter_live() {
            let window_id = self.window_record(pane.window).id;
            out.push((pane.id, window_id));
        }
    }

    /// Returns the next session id to be allocated, or `None` if exhausted.
    pub const fn next_session_id(&self) -> Option<u32> {
        self.next_session_id
    }

    /// Returns the next window id to be allocated, or `None` if exhausted.
    pub const fn next_window_id(&self) -> Option<u32> {
        self.next_window_id
    }

    /// Returns the highest window link index in session `id`, or `None` if not
    /// live.
    pub fn session_last_window_index(&self, id: SessionId) -> Option<u32> {
        let session_slot = self.find_session_slot_by_id(id)?;
        let mut cursor = self.session_record(session_slot).first_link;
        let mut last = None;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            last = Some(link.index);
            cursor = link.next_in_session;
        }
        last
    }

    /// Clears `out` and fills it with `id`'s last-window history stack, most
    /// recent first.
    pub fn collect_session_last_links(&self, id: SessionId, out: &mut Vec<u32>) {
        out.clear();
        let Some(session_slot) = self.find_session_slot_by_id(id) else {
            return;
        };
        for &link_slot in &self.session_record(session_slot).last_links {
            out.push(self.link_record(link_slot).index);
        }
    }

    /// Clears `out` and fills it with every link pointing to window `id`,
    /// oldest attachment first.
    pub fn collect_window_links(&self, id: WindowId, out: &mut Vec<WindowLinkSnapshot>) {
        out.clear();
        let Some(window_slot) = self.find_window_slot_by_id(id) else {
            return;
        };
        let mut cursor = self.window_record(window_slot).first_link;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            let session = self.session_record(link.session).id;
            out.push(WindowLinkSnapshot {
                session,
                index: link.index,
                window: id,
            });
            cursor = link.next_in_window;
        }
        out.reverse();
    }

    /// Returns the modal pane currently blocking focus changes in window `id`,
    /// if any.
    pub fn window_modal_pane(&self, id: WindowId) -> Option<PaneId> {
        let slot = self.find_window_slot_by_id(id)?;
        let pane_slot = self.window_record(slot).modal_pane?;
        Some(self.pane_record(pane_slot).id)
    }

    /// Returns the most recently active previous pane in window `id`, if any.
    pub fn window_last_pane(&self, id: WindowId) -> Option<PaneId> {
        let slot = self.find_window_slot_by_id(id)?;
        let pane_slot = *self.window_record(slot).last_panes.first()?;
        Some(self.pane_record(pane_slot).id)
    }

    /// Returns `pane`'s front-to-back stacking rank in `window`.
    ///
    /// `0` is the topmost floating pane; tiled panes rank behind floating
    /// panes ahead of them (`1` when no floating pane sits in front).
    pub fn pane_z_index(&self, window: WindowId, pane: PaneId) -> Option<u32> {
        let window_slot = self.find_window_slot_by_id(window)?;
        let target_slot = self.find_pane_in_window(window_slot, pane)?;
        if let Some(layout) = self.window_layout(window_slot) {
            return layout.pane_z_index(PaneKey::new(pane.raw()));
        }
        let mut z = 0_u32;
        for &pane_slot in &self.window_record(window_slot).z_order {
            let record = self.pane_record(pane_slot);
            if pane_slot == target_slot {
                if !record.flags.contains(PaneFlags::FLOATING) {
                    z = z.saturating_add(1);
                }
                return Some(z);
            }
            if record.flags.contains(PaneFlags::FLOATING) {
                z = z.saturating_add(1);
            }
        }
        None
    }

    /// Returns the manual `(width, height)` in cells set on window `id`,
    /// preferring its layout's manual size when present.
    pub fn window_manual_size(&self, id: WindowId) -> Option<(u32, u32)> {
        let slot = self.find_window_slot_by_id(id)?;
        if let Some(size) = self.window_layout(slot)?.manual_size() {
            return Some(size);
        }
        let rec = self.window_record(slot);
        Some((rec.manual_width, rec.manual_height))
    }

    /// Serializes window `id`'s full layout as a tmux v1 checksum string
    /// (`old_format == true`) or v2 JSON string using `pane_base_index`.
    pub fn dump_window_layout(
        &self,
        id: WindowId,
        pane_base_index: u32,
        old_format: bool,
    ) -> Option<String> {
        let slot = self.find_window_slot_by_id(id)?;
        let record = self.window_record(slot);
        let mut layout = self.window_layout(slot)?.clone();
        let active = PaneKey::new(self.pane_record(record.active_pane).id.raw());
        let last: Vec<PaneKey> = record
            .last_panes
            .iter()
            .map(|&pane_slot| PaneKey::new(self.pane_record(pane_slot).id.raw()))
            .collect();
        layout.set_focus(active, &last).ok()?;
        if old_format {
            Some(layout.dump_v1())
        } else {
            layout.dump_v2(pane_base_index)
        }
    }

    /// Same as [`Self::dump_window_layout`], but dumps only the visible layout
    /// (reflecting zoom).
    pub fn dump_window_visible_layout(
        &self,
        id: WindowId,
        pane_base_index: u32,
        old_format: bool,
    ) -> Option<String> {
        let slot = self.find_window_slot_by_id(id)?;
        let record = self.window_record(slot);
        let mut layout = self.window_layout(slot)?.clone();
        let active = PaneKey::new(self.pane_record(record.active_pane).id.raw());
        let last: Vec<PaneKey> = record
            .last_panes
            .iter()
            .map(|&pane_slot| PaneKey::new(self.pane_record(pane_slot).id.raw()))
            .collect();
        layout.set_focus(active, &last).ok()?;
        if old_format {
            Some(layout.dump_visible_v1())
        } else {
            layout.dump_visible_v2(pane_base_index)
        }
    }

    /// Returns the lowest unused window link index in `session` starting from
    /// `0`, or `None` if `session` is missing or full up to
    /// [`WINDOW_INDEX_MAX`].
    pub fn next_free_window_index(&self, session: SessionId) -> Option<u32> {
        let session_slot = self.find_session_slot_by_id(session)?;
        let mut candidate = 0_u32;
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            let index = self.link_record(link_slot).index;
            if candidate < index {
                return Some(candidate);
            }
            if candidate == index {
                candidate = candidate.checked_add(1)?;
                if candidate > WINDOW_INDEX_MAX {
                    return None;
                }
            }
            cursor = self.link_record(link_slot).next_in_session;
        }
        (candidate <= WINDOW_INDEX_MAX).then_some(candidate)
    }

    /// Returns the lowest unused window link index in `session` at or above
    /// `start`, wrapping back to `0..start` before returning `None`.
    pub fn next_free_window_index_from(&self, session: SessionId, start: u32) -> Option<u32> {
        let session_slot = self.find_session_slot_by_id(session)?;
        let origin = start.min(WINDOW_INDEX_MAX);
        if let Some(found) = self.first_free_window_index_in(session_slot, origin, WINDOW_INDEX_MAX)
        {
            return Some(found);
        }
        if origin > 0 {
            return self.first_free_window_index_in(session_slot, 0, origin - 1);
        }
        None
    }

    /// Computes the link range that [`Self::shuffle_window_links_up`] would
    /// shift up by `1` without mutating state.
    ///
    /// When `before` is `true`, frees `anchor_index`; when `false`, frees
    /// `anchor_index + 1`. Returns `None` if the anchor link does not exist or
    /// no gap exists below [`WINDOW_INDEX_MAX`].
    pub fn preview_shuffle_up(
        &self,
        session: SessionId,
        anchor_index: u32,
        before: bool,
    ) -> Option<ShuffleOutcome> {
        let session_slot = self.find_session_slot_by_id(session)?;
        self.preview_shuffle_up_slot(session_slot, anchor_index, before)
    }

    /// Checks room for one more session group (capped by [`Limits::sessions`]).
    ///
    /// # Errors
    ///
    /// Returns [`StateError::CapacityExceeded`] when the group pool is full.
    pub fn check_new_session_group_capacity(&self) -> Result<(), StateError> {
        if !self.session_groups.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::SessionGroups,
                max: self.limits.sessions,
            });
        }
        Ok(())
    }

    /// Checks room for `needed` additional window links.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::CapacityExceeded`] when fewer than `needed` link
    /// slots remain.
    pub fn check_links_capacity(&self, needed: u32) -> Result<(), StateError> {
        if !self.links.has_spare(needed) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Links,
                max: self.limits.links,
            });
        }
        Ok(())
    }

    /// Computes the rectangle a new pane would receive from splitting `pane`
    /// along `axis`, without mutating state.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`],
    /// [`StateError::CapacityExceeded`] (`Panes` or `PanesPerWindow`), or
    /// [`StateError::Layout`].
    pub fn preview_split(
        &self,
        window: WindowId,
        pane: PaneId,
        axis: SplitAxis,
    ) -> Result<Rect, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.check_split_pane_capacity_slot(window_slot)?;
        let layout = self
            .window_layout(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .preview_split(PaneKey::new(pane.raw()), axis)
            .map_err(StateError::Layout)
    }

    /// Checks room for a new session (one session, window, link and pane).
    ///
    /// # Errors
    ///
    /// Returns [`StateError::CapacityExceeded`] if any required pool is full.
    pub fn check_new_session_capacity(&self) -> Result<(), StateError> {
        if !self.sessions.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Sessions,
                max: self.limits.sessions,
            });
        }
        self.check_new_window_capacity()
    }

    /// Checks room for a new ungrouped window (one window, link and pane).
    ///
    /// # Errors
    ///
    /// Returns [`StateError::CapacityExceeded`] if any required pool is full.
    pub fn check_new_window_capacity(&self) -> Result<(), StateError> {
        if !self.windows.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Windows,
                max: self.limits.windows,
            });
        }
        if !self.links.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Links,
                max: self.limits.links,
            });
        }
        if !self.panes.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Panes,
                max: self.limits.panes,
            });
        }
        Ok(())
    }

    /// Checks room for one more window link.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::CapacityExceeded`] when the link pool is full.
    pub fn check_link_window_capacity(&self) -> Result<(), StateError> {
        if !self.links.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Links,
                max: self.limits.links,
            });
        }
        Ok(())
    }

    /// Checks room for one more pane globally and inside `window`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or
    /// [`StateError::CapacityExceeded`] (`Panes` or `PanesPerWindow`).
    pub fn check_split_pane_capacity(&self, window: WindowId) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.check_split_pane_capacity_slot(window_slot)
    }

    /// Allocates the next monotonic [`SessionId`], starting at `0`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::IdExhausted`] once `u32::MAX` has been handed
    /// out.
    pub fn allocate_session_id(&mut self) -> Result<SessionId, StateError> {
        let id = self
            .next_session_id
            .ok_or(StateError::IdExhausted { kind: "session" })?;
        self.next_session_id = id.checked_add(1);
        Ok(SessionId(id))
    }

    /// Allocates the next monotonic [`WindowId`], starting at `0`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::IdExhausted`] once `u32::MAX` has been handed
    /// out.
    pub fn allocate_window_id(&mut self) -> Result<WindowId, StateError> {
        let id = self
            .next_window_id
            .ok_or(StateError::IdExhausted { kind: "window" })?;
        self.next_window_id = id.checked_add(1);
        Ok(WindowId(id))
    }

    /// Allocates the next monotonic [`PaneId`], starting at `0`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::IdExhausted`] once `u32::MAX` has been handed
    /// out.
    pub fn allocate_pane_id(&mut self) -> Result<PaneId, StateError> {
        let id = self
            .next_pane_id
            .ok_or(StateError::IdExhausted { kind: "pane" })?;
        self.next_pane_id = id.checked_add(1);
        Ok(PaneId(id))
    }

    /// Allocates the next monotonic [`ClientId`], starting at `0`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::IdExhausted`] once `u32::MAX` has been handed
    /// out.
    pub fn allocate_client_id(&mut self) -> Result<ClientId, StateError> {
        let id = self
            .next_client_id
            .ok_or(StateError::IdExhausted { kind: "client" })?;
        self.next_client_id = id.checked_add(1);
        Ok(ClientId(id))
    }

    /// Registers a new client using an id from [`Self::allocate_client_id`],
    /// optionally attached to `session`.
    ///
    /// Increments `session`'s attached count and `last_attached` when
    /// `session` is `Some`, and records [`StateEvent::ClientConnected`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::DuplicateClientId`],
    /// [`StateError::InvalidClientId`], [`StateError::NameTooLong`],
    /// [`StateError::CapacityExceeded`] (`Clients`), or
    /// [`StateError::SessionNotFound`], leaving state unchanged.
    pub fn connect_client(
        &mut self,
        id: ClientId,
        name: Vec<u8>,
        tty: Vec<u8>,
        session: Option<SessionId>,
        now_ms: u64,
    ) -> Result<(), StateError> {
        if self.find_client_slot_by_id(id).is_some() {
            return Err(StateError::DuplicateClientId { id });
        }
        if self.next_client_id.is_some_and(|next| id.raw() >= next) {
            return Err(StateError::InvalidClientId { id });
        }
        validate_name_len("client", &name)?;
        validate_name_len("client tty", &tty)?;
        if !self.clients.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Clients,
                max: CLIENTS_MAX,
            });
        }
        let session_slot = match session {
            Some(sid) => Some(
                self.find_session_slot_by_id(sid)
                    .ok_or(StateError::SessionNotFound { id: sid })?,
            ),
            None => None,
        };
        let activity = self.activity_stamp_from_ms(now_ms);
        let pool_index = self
            .clients
            .insert(ClientRecord {
                id,
                name,
                tty,
                session: session_slot,
                activity,
                tmux_pane: None,
            })
            .expect("client capacity checked");
        self.client_order.push(ClientSlot::from_index(pool_index));
        if let Some(slot) = session_slot {
            let record = self.session_record_mut(slot);
            record.attached = record.attached.saturating_add(1);
            record.last_attached = activity;
        }
        self.events.push(StateEvent::ClientConnected { client: id });
        Ok(())
    }

    /// Attaches client `id` to `session` (detaching from any prior session),
    /// updates attached counts and `last_attached`, and records
    /// [`StateEvent::ClientSessionChanged`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::ClientNotFound`] or
    /// [`StateError::SessionNotFound`], leaving state unchanged.
    pub fn attach_client(
        &mut self,
        id: ClientId,
        session: SessionId,
        now_ms: u64,
    ) -> Result<(), StateError> {
        let client_slot = self
            .find_client_slot_by_id(id)
            .ok_or(StateError::ClientNotFound { id })?;
        let new_session = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let old_session = self.client_record(client_slot).session;
        let old_session_id = old_session.map(|slot| self.session_record(slot).id);
        let attached_stamp = self.activity_stamp_from_ms(now_ms);
        if old_session != Some(new_session) {
            if let Some(prev) = old_session {
                let prev_record = self.session_record_mut(prev);
                prev_record.attached = prev_record.attached.saturating_sub(1);
            }
            let next_record = self.session_record_mut(new_session);
            next_record.attached = next_record.attached.saturating_add(1);
            self.client_record_mut(client_slot).session = Some(new_session);
        }
        self.session_record_mut(new_session).last_attached = attached_stamp;
        self.events.push(StateEvent::ClientSessionChanged {
            client: id,
            old_session: old_session_id,
            new_session: session,
        });
        Ok(())
    }

    /// Sets or clears `id`'s `TMUX_PANE` value, used when resolving defaults
    /// for an unattached client.
    ///
    /// Queues no event.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::ClientNotFound`] if `id` does not exist, or
    /// [`StateError::NameTooLong`] if `tmux_pane` exceeds [`NAME_BYTES_MAX`].
    pub fn set_client_tmux_pane(
        &mut self,
        id: ClientId,
        tmux_pane: Option<&[u8]>,
    ) -> Result<(), StateError> {
        if let Some(value) = tmux_pane {
            validate_name_len("client tmux_pane", value)?;
        }
        let client_slot = self
            .find_client_slot_by_id(id)
            .ok_or(StateError::ClientNotFound { id })?;
        self.client_record_mut(client_slot).tmux_pane = tmux_pane.map(<[u8]>::to_vec);
        Ok(())
    }

    /// Removes client `id`, decrements its session's attached count if
    /// attached, and records [`StateEvent::ClientDisconnected`] with its prior
    /// target.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::ClientNotFound`] if `id` is not live.
    pub fn disconnect_client(&mut self, id: ClientId) -> Result<(), StateError> {
        let client_slot = self
            .find_client_slot_by_id(id)
            .ok_or(StateError::ClientNotFound { id })?;
        let prior = self.capture_client_prior(client_slot);
        self.finish_disconnect_client_slot(id, client_slot, prior);
        Ok(())
    }

    /// First half of two-step client teardown: captures client `id`'s current
    /// target and clears its session attachment without removing the client.
    ///
    /// Records [`StateEvent::ClientSessionCleared`] if the client was
    /// attached. Complete teardown with [`Self::finish_disconnect_client`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::ClientNotFound`] if `id` is not live.
    pub fn detach_client_for_exit(
        &mut self,
        id: ClientId,
    ) -> Result<PriorClientTarget, StateError> {
        let client_slot = self
            .find_client_slot_by_id(id)
            .ok_or(StateError::ClientNotFound { id })?;
        let prior = self.capture_client_prior(client_slot);
        let session_slot = self.client_record(client_slot).session;
        if let Some(slot) = session_slot {
            let old_session = self.session_record(slot).id;
            let record = self.session_record_mut(slot);
            record.attached = record.attached.saturating_sub(1);
            self.client_record_mut(client_slot).session = None;
            self.events.push(StateEvent::ClientSessionCleared {
                client: id,
                old_session,
            });
        }
        Ok(prior)
    }

    /// Second half of two-step client teardown started by
    /// [`Self::detach_client_for_exit`]: removes client `id` and records
    /// [`StateEvent::ClientDisconnected`] with `prior`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::ClientNotFound`] if `id` is not live.
    pub fn finish_disconnect_client(
        &mut self,
        id: ClientId,
        prior: PriorClientTarget,
    ) -> Result<(), StateError> {
        let client_slot = self
            .find_client_slot_by_id(id)
            .ok_or(StateError::ClientNotFound { id })?;
        self.finish_disconnect_client_slot(id, client_slot, prior);
        Ok(())
    }

    fn finish_disconnect_client_slot(
        &mut self,
        id: ClientId,
        client_slot: ClientSlot,
        prior: PriorClientTarget,
    ) {
        let name = self.push_client_name_bytes(client_slot);
        let session_slot = self.client_record(client_slot).session;
        if let Some(slot) = session_slot {
            let record = self.session_record_mut(slot);
            record.attached = record.attached.saturating_sub(1);
        }
        self.client_order.retain(|&slot| slot != client_slot);
        let _removed = self.clients.remove(client_slot.index());
        self.events.push(StateEvent::ClientDisconnected {
            client: id,
            name,
            prior,
        });
    }

    /// Creates a session with its initial window linked at index `0` and
    /// initial pane.
    ///
    /// Records `PaneCreated`, `WindowCreated`, `WindowLinked` and
    /// `SessionCreated`.
    ///
    /// # Errors
    ///
    /// Rejects unallocated, duplicate or out-of-order ids, names over
    /// [`NAME_BYTES_MAX`], duplicate session names, full pools or invalid
    /// window dimensions, leaving state unchanged.
    pub fn commit_new_session(&mut self, spec: NewSessionSpec) -> Result<(), StateError> {
        self.validate_new_session_id(spec.id)?;
        self.validate_new_window_id(spec.window_id)?;
        self.validate_new_pane_id(spec.pane_id)?;
        validate_name_len("session", &spec.name)?;
        validate_name_len("window", &spec.window_name)?;
        self.check_new_session_capacity()?;
        if self.find_session_slot_by_name(&spec.name).is_some() {
            return Err(StateError::DuplicateSession { name: spec.name });
        }
        let layout = Layout::try_new(PaneKey::new(spec.pane_id.raw()), spec.width, spec.height)
            .map_err(StateError::Layout)?;
        let (window_slot, _pane_slot) = self.insert_window_and_pane(
            spec.window_id,
            spec.window_name,
            layout,
            spec.pane_id,
            spec.pid,
        );
        let activity = self.activity_stamp_from_ms(spec.now_ms);
        {
            let win = self.window_record_mut(window_slot);
            win.created = activity;
            win.activity = activity;
        }
        let placeholder_link = LinkSlot::from_index(0);
        let session_index = self
            .sessions
            .insert(SessionRecord {
                id: spec.id,
                name: spec.name,
                default_width: spec.width,
                default_height: spec.height,
                attached: 0,
                created: activity,
                activity,
                last_attached: ActivityStamp::ZERO,
                first_link: None,
                link_count: 0,
                link_index: Vec::new(),
                current_link: placeholder_link,
                last_links: Vec::new(),
                group: None,
                cwd: Vec::new(),
            })
            .expect("session capacity checked");
        let session_slot = SessionSlot::from_index(session_index);
        let link_slot = self.attach_link(session_slot, window_slot, 0);
        self.session_record_mut(session_slot).current_link = link_slot;
        self.insert_session_order(session_slot);
        self.last_committed_session_id = Some(spec.id.raw());
        self.last_committed_window_id = Some(spec.window_id.raw());
        self.last_committed_pane_id = Some(spec.pane_id.raw());
        self.events
            .push(StateEvent::SessionCreated { session: spec.id });
        Ok(())
    }

    /// Creates a new window with one pane, links it into
    /// `spec.session:spec.index` (failing if occupied) and syncs any session
    /// group.
    ///
    /// Selects the new link when `spec.detach` is [`DetachMode::Select`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`],
    /// [`StateError::WindowIndexOutOfRange`],
    /// [`StateError::WindowIndexInUse`], id validation errors,
    /// [`StateError::NameTooLong`], [`StateError::CapacityExceeded`] or
    /// [`StateError::Layout`], leaving state unchanged.
    pub fn commit_new_window(&mut self, spec: NewWindowSpec) -> Result<(), StateError> {
        let session_slot = self
            .find_session_slot_by_id(spec.session)
            .ok_or(StateError::SessionNotFound { id: spec.session })?;
        validate_window_index(spec.index)?;
        if self
            .find_link_in_session(session_slot, spec.index)
            .is_some()
        {
            return Err(StateError::WindowIndexInUse { index: spec.index });
        }
        self.validate_new_window_id(spec.window_id)?;
        self.validate_new_pane_id(spec.pane_id)?;
        validate_name_len("window", &spec.window_name)?;
        self.check_new_window_capacity_for_session(session_slot)?;
        let layout = Layout::try_new(PaneKey::new(spec.pane_id.raw()), spec.width, spec.height)
            .map_err(StateError::Layout)?;
        let (window_slot, _pane_slot) = self.insert_window_and_pane_quiet(
            spec.window_id,
            spec.window_name,
            layout,
            spec.pane_id,
            spec.pid,
        );
        let link_slot = self.attach_link_quiet(session_slot, window_slot, spec.index);
        match spec.detach {
            DetachMode::Select => self.select_link(session_slot, link_slot),
            DetachMode::Detached => {}
        }
        let window_name = self.push_window_name_bytes(window_slot);
        self.events.push(StateEvent::WindowCreated {
            window: spec.window_id,
            name: window_name,
        });
        self.events.push(StateEvent::WindowLinked {
            session: spec.session,
            index: spec.index,
            window: spec.window_id,
            relinked: false,
            sync_source: None,
        });
        let mut closed_panes = Vec::new();
        self.sync_group_from(session_slot, &mut closed_panes);
        assert!(
            closed_panes.is_empty(),
            "adding a window to a group cannot close panes"
        );
        self.last_committed_window_id = Some(spec.window_id.raw());
        self.last_committed_pane_id = Some(spec.pane_id.raw());
        Ok(())
    }

    /// Same as [`Self::link_window_with_outcome`], discarding the
    /// [`LinkWindowOutcome`].
    ///
    /// # Errors
    ///
    /// Same as [`Self::link_window_with_outcome`].
    pub fn link_window(
        &mut self,
        source_session: SessionId,
        source_index: u32,
        dest_session: SessionId,
        dest_index: u32,
        detach: DetachMode,
    ) -> Result<(), StateError> {
        self.link_window_with_outcome(
            source_session,
            source_index,
            dest_session,
            dest_index,
            detach,
        )?;
        Ok(())
    }

    /// Links the window at `source_session:source_index` into
    /// `dest_session:dest_index` without overwriting and syncs `dest_session`'s
    /// group.
    ///
    /// If the marked pane sits on the source link, moves the mark to the new
    /// link within the same session (matching tmux); across sessions,
    /// keeps the mark on the source link and returns
    /// [`LinkWindowOutcome::KeptMarkAcrossSessions`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowIndexOutOfRange`],
    /// [`StateError::SessionNotFound`], [`StateError::LinkNotFound`],
    /// [`StateError::SessionsAreGrouped`], [`StateError::SameWindowIndex`],
    /// [`StateError::WindowIndexInUse`] or [`StateError::CapacityExceeded`]
    /// (`Links`), leaving state unchanged.
    pub fn link_window_with_outcome(
        &mut self,
        source_session: SessionId,
        source_index: u32,
        dest_session: SessionId,
        dest_index: u32,
        detach: DetachMode,
    ) -> Result<LinkWindowOutcome, StateError> {
        validate_window_index(dest_index)?;
        let src_session_slot = self
            .find_session_slot_by_id(source_session)
            .ok_or(StateError::SessionNotFound { id: source_session })?;
        let src_link_slot = self
            .find_link_in_session(src_session_slot, source_index)
            .ok_or(StateError::LinkNotFound {
                session: source_session,
                index: source_index,
            })?;
        let window_slot = self.link_record(src_link_slot).window;
        let dst_session_slot = self
            .find_session_slot_by_id(dest_session)
            .ok_or(StateError::SessionNotFound { id: dest_session })?;
        if src_session_slot != dst_session_slot
            && let Some(src_group) = self.session_record(src_session_slot).group
            && self.session_record(dst_session_slot).group == Some(src_group)
        {
            return Err(StateError::SessionsAreGrouped);
        }
        if let Some(existing) = self.find_link_in_session(dst_session_slot, dest_index) {
            if self.link_record(existing).window == window_slot {
                return Err(StateError::SameWindowIndex { index: dest_index });
            }
            return Err(StateError::WindowIndexInUse { index: dest_index });
        }
        self.check_group_link_capacity(dst_session_slot)?;
        let new_link = self.attach_link(dst_session_slot, window_slot, dest_index);
        let mut outcome = LinkWindowOutcome::SameAsTmux;
        if let Some(mut mark) = self.marked
            && mark.link == src_link_slot
        {
            if src_session_slot == dst_session_slot {
                mark.link = new_link;
                self.set_marked_slot(Some(mark));
            } else {
                outcome = LinkWindowOutcome::KeptMarkAcrossSessions;
            }
        }
        match detach {
            DetachMode::Select => self.select_link(dst_session_slot, new_link),
            DetachMode::Detached => {}
        }
        let mut closed_panes = Vec::new();
        self.sync_group_from(dst_session_slot, &mut closed_panes);
        assert!(
            closed_panes.is_empty(),
            "linking a window into a group cannot close panes"
        );
        Ok(outcome)
    }

    /// Splits `spec.target_pane` in `spec.window` along `spec.axis` into equal
    /// halves, inserting `spec.new_pane` after the target pane.
    ///
    /// Syncs pane rectangles, records `PaneCreated` and `WindowLayoutChanged`,
    /// and selects `spec.new_pane` when `spec.detach` is
    /// [`DetachMode::Select`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotFound`],
    /// id validation errors, [`StateError::CapacityExceeded`] (`Panes` or
    /// `PanesPerWindow`) or [`StateError::Layout`], leaving state unchanged.
    pub fn commit_split_pane(&mut self, spec: SplitPaneSpec) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(spec.window)
            .ok_or(StateError::WindowNotFound { id: spec.window })?;
        let target_pane_slot = self
            .find_pane_in_window(window_slot, spec.target_pane)
            .ok_or(StateError::PaneNotFound {
                id: spec.target_pane,
            })?;
        self.validate_new_pane_id(spec.new_pane)?;
        self.check_split_pane_capacity_slot(window_slot)?;
        let _new_rect = {
            let layout = self
                .window_layout_mut(window_slot)
                .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
            layout
                .split(
                    PaneKey::new(spec.target_pane.raw()),
                    spec.axis,
                    PaneKey::new(spec.new_pane.raw()),
                )
                .map_err(StateError::Layout)?
        };
        let window_rect = {
            let w = self.window_record(window_slot);
            PaneRect {
                x: 0,
                y: 0,
                width: w.width,
                height: w.height,
            }
        };
        let new_pane_slot = self.insert_split_pane_record(
            window_slot,
            target_pane_slot,
            spec.new_pane,
            spec.pid,
            window_rect,
        );
        let _ = self.sync_window_pane_rects_from_layout(window_slot);
        self.events.push(StateEvent::PaneCreated {
            window: spec.window,
            pane: spec.new_pane,
            respawn: false,
        });
        let window = self.window_record_mut(window_slot);
        window.pane_count += 1;
        window.z_order.push(new_pane_slot);
        self.events.push(StateEvent::WindowLayoutChanged {
            window: spec.window,
        });
        match spec.detach {
            DetachMode::Select => self.select_pane_in_window(window_slot, new_pane_slot),
            DetachMode::Detached => {}
        }
        self.last_committed_pane_id = Some(spec.new_pane.raw());
        Ok(())
    }

    /// Detaches every link to `window`, destroys `window` and its panes, and
    /// clears then fills `closed_panes` with the closed pane ids.
    ///
    /// Any session whose last link pointed at `window` is also destroyed.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] (after clearing `closed_panes`)
    /// if `window` is not live.
    pub fn kill_window(
        &mut self,
        window: WindowId,
        closed_panes: &mut Vec<PaneId>,
    ) -> Result<(), StateError> {
        closed_panes.clear();
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.kill_window_slot(window_slot, closed_panes);
        Ok(())
    }

    /// Destroys `session`, detaching its clients and links, and clears then
    /// fills `closed_panes` with panes from any closed windows.
    ///
    /// Same as [`Self::destroy_session_only`], except this clears
    /// `closed_panes` first.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] (after clearing `closed_panes`)
    /// if `session` is not live.
    pub fn kill_session(
        &mut self,
        session: SessionId,
        closed_panes: &mut Vec<PaneId>,
    ) -> Result<(), StateError> {
        closed_panes.clear();
        self.destroy_session_only(session, closed_panes)
    }

    /// Resizes `window` and its layout to `width` by `height` cells, returning
    /// `true` if the window dimensions changed.
    ///
    /// Records `WindowResized`, `PaneResized` for each changed pane, and
    /// `WindowLayoutChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`].
    pub fn fit_window(
        &mut self,
        window: WindowId,
        width: u32,
        height: u32,
    ) -> Result<bool, StateError> {
        let changed = self.fit_window_without_layout_event(window, width, height)?;
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(changed)
    }

    /// Same as [`Self::fit_window`], but omits
    /// [`StateEvent::WindowLayoutChanged`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`].
    pub fn fit_window_without_layout_event(
        &mut self,
        window: WindowId,
        width: u32,
        height: u32,
    ) -> Result<bool, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let old = {
            let record = self.window_record(window_slot);
            (record.width, record.height)
        };
        let (new_w, new_h) = {
            let layout = self
                .window_layout_mut(window_slot)
                .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
            layout
                .fit_window(width, height)
                .map_err(StateError::Layout)?;
            (layout.width(), layout.height())
        };
        let record = self.window_record_mut(window_slot);
        record.width = new_w;
        record.height = new_h;
        let window_changed = old != (new_w, new_h);
        let _panes_changed = self.sync_window_pane_rects_from_layout(window_slot);
        self.events.push(StateEvent::WindowResized {
            window,
            old_width: old.0,
            old_height: old.1,
            width: new_w,
            height: new_h,
        });
        Ok(window_changed)
    }

    /// Stores the manual `(width, height)` in cells on `window` without
    /// resizing its layout.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] if `window` is not live.
    pub fn set_window_manual_size(
        &mut self,
        window: WindowId,
        width: u32,
        height: u32,
    ) -> Result<(), StateError> {
        let slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let rec = self.window_record_mut(slot);
        rec.manual_width = width;
        rec.manual_height = height;
        Ok(())
    }

    /// Computes tiled panes whose effective size changes when
    /// `pane-border-status` transitions from `old_border` to `new_border`.
    ///
    /// Records [`StateEvent::PaneResized`] for each affected pane and returns
    /// `(pane, width, height)`. Does not update `window`'s stored
    /// `border_status`; call [`Self::set_window_border_status`] separately.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] if `window` is not live.
    pub fn fix_window_panes_border_change(
        &mut self,
        window: WindowId,
        old_border: BorderStatus,
        new_border: BorderStatus,
    ) -> Result<Vec<(PaneId, u32, u32)>, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        if old_border == new_border {
            return Ok(Vec::new());
        }
        let win_height = self.window_record(window_slot).height;
        let mut resized = Vec::new();
        let mut cursor = Some(self.window_record(window_slot).first_pane);
        while let Some(pane_slot) = cursor {
            let pane = self.pane_record(pane_slot);
            let pane_id = pane.id;
            let floating = pane.flags.contains(PaneFlags::FLOATING);
            let rect = pane.raw;
            cursor = pane.next_in_window;
            let old_eff = apply_pane_border_status_rect(rect, floating, old_border, win_height);
            let new_eff = apply_pane_border_status_rect(rect, floating, new_border, win_height);
            if old_eff.width != new_eff.width || old_eff.height != new_eff.height {
                self.events.push(StateEvent::PaneResized {
                    window,
                    pane: pane_id,
                    old_width: old_eff.width,
                    old_height: old_eff.height,
                    width: new_eff.width,
                    height: new_eff.height,
                });
                resized.push((pane_id, new_eff.width, new_eff.height));
            }
        }
        Ok(resized)
    }

    /// Makes link `session:index` the current window without clearing alerts,
    /// returning `true` if the selection changed.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] or [`StateError::LinkNotFound`].
    pub fn select_window_link(
        &mut self,
        session: SessionId,
        index: u32,
    ) -> Result<bool, StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let link_slot = self
            .find_link_in_session(session_slot, index)
            .ok_or(StateError::LinkNotFound { session, index })?;
        if self.session_record(session_slot).current_link == link_slot {
            return Ok(false);
        }
        self.select_link(session_slot, link_slot);
        Ok(true)
    }

    /// Makes `pane` active in `window`, updates the last-pane stack and layout
    /// focus, and returns `true` if focus changed.
    ///
    /// Returns `Ok(false)` without changing focus if `pane` is already active
    /// or another pane is currently modal in `window`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`],
    /// [`StateError::PaneNotInWindow`] or [`StateError::Layout`].
    pub fn select_pane(&mut self, window: WindowId, pane: PaneId) -> Result<bool, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        let record = self.window_record(window_slot);
        if record.modal_pane.is_some_and(|modal| modal != pane_slot) {
            return Ok(false);
        }
        if record.active_pane == pane_slot {
            return Ok(false);
        }
        self.select_pane_in_window(window_slot, pane_slot);
        let last_keys: Vec<PaneKey> = self
            .window_record(window_slot)
            .last_panes
            .iter()
            .map(|&slot| PaneKey::new(self.pane_record(slot).id.raw()))
            .collect();
        if let Some(layout) = self.window_layout_mut(window_slot) {
            layout
                .set_focus(PaneKey::new(pane.raw()), &last_keys)
                .map_err(StateError::Layout)?;
        }
        Ok(true)
    }

    /// Returns `true` if `pane` belongs to `window` and is visible in its
    /// layout (not hidden by zoom).
    ///
    /// Returns `true` for snapshot-loaded windows that have no layout tree.
    pub fn is_pane_visible(&self, window: WindowId, pane: PaneId) -> bool {
        let Some(window_slot) = self.find_window_slot_by_id(window) else {
            return false;
        };
        if self.find_pane_in_window(window_slot, pane).is_none() {
            return false;
        }
        self.window_layout(window_slot)
            .is_none_or(|layout| layout.is_pane_visible(PaneKey::new(pane.raw())))
    }

    /// Counts panes across all windows linked in `session` other than the
    /// window at `keep_index`, or `0` if missing or only one link exists.
    pub fn count_other_window_panes(&self, session: SessionId, keep_index: u32) -> u32 {
        let Some(session_slot) = self.find_session_slot_by_id(session) else {
            return 0;
        };
        let Some(keep_link_slot) = self.find_link_in_session(session_slot, keep_index) else {
            return 0;
        };
        if self.session_record(session_slot).link_count == 1 {
            return 0;
        }
        let target_window = self.link_record(keep_link_slot).window;
        let (other_windows, _) = self.partition_session_links(session_slot, target_window);
        other_windows.iter().fold(0_u32, |total, &window_slot| {
            total.saturating_add(self.window_record(window_slot).pane_count)
        })
    }

    /// Kills every window linked in `session` other than the window at
    /// `keep_index`, detaches duplicate links to the kept window, and clears
    /// then fills `closed_panes`.
    ///
    /// Syncs any session group. When the kept window was linked more than once
    /// in `session`, detaches the duplicates and returns
    /// [`KillOtherLinksOutcome::KeptDoubleLinkedTarget`] instead of killing
    /// the target window as tmux does.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] or [`StateError::LinkNotFound`]
    /// (after clearing `closed_panes`).
    pub fn kill_other_links_in_session(
        &mut self,
        session: SessionId,
        keep_index: u32,
        closed_panes: &mut Vec<PaneId>,
    ) -> Result<KillOtherLinksOutcome, StateError> {
        closed_panes.clear();
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let keep_link_slot = self.find_link_in_session(session_slot, keep_index).ok_or(
            StateError::LinkNotFound {
                session,
                index: keep_index,
            },
        )?;
        if self.session_record(session_slot).link_count == 1 {
            return Ok(KillOtherLinksOutcome::SameAsTmux);
        }
        let target_window = self.link_record(keep_link_slot).window;
        let (other_windows, same_window_links) =
            self.partition_session_links(session_slot, target_window);
        for other_window in other_windows {
            if self.windows.get(other_window.index()).is_some() {
                self.kill_window_slot(other_window, closed_panes);
            }
        }
        if same_window_links <= 1 {
            return Ok(KillOtherLinksOutcome::SameAsTmux);
        }
        let duplicate_links = self.collect_other_link_slots(session_slot, keep_link_slot);
        for link_slot in duplicate_links {
            self.detach_link(session_slot, link_slot, closed_panes);
        }
        let session_record = self.session_record_mut(session_slot);
        session_record.current_link = keep_link_slot;
        session_record.last_links.clear();
        self.sync_group_from(session_slot, closed_panes);
        Ok(KillOtherLinksOutcome::KeptDoubleLinkedTarget)
    }

    /// Same as [`Self::commit_new_session`], but links the initial window at
    /// `index` and sets the session's initial `cwd`.
    ///
    /// # Errors
    ///
    /// Same as [`Self::commit_new_session`], plus
    /// [`StateError::WindowIndexOutOfRange`].
    pub fn commit_new_session_at(
        &mut self,
        spec: NewSessionSpec,
        index: u32,
        cwd: Vec<u8>,
    ) -> Result<(), StateError> {
        let id = spec.id;
        self.commit_new_session_at_inner(spec, index, cwd, true)?;
        let _ = id;
        Ok(())
    }

    /// Same as [`Self::commit_new_session_at`], but defers
    /// [`StateEvent::SessionCreated`] until [`Self::record_session_created`]
    /// is called.
    ///
    /// # Errors
    ///
    /// Same as [`Self::commit_new_session_at`].
    pub fn commit_new_session_at_deferred(
        &mut self,
        spec: NewSessionSpec,
        index: u32,
        cwd: Vec<u8>,
    ) -> Result<(), StateError> {
        self.commit_new_session_at_inner(spec, index, cwd, false)
    }

    /// Appends [`StateEvent::SessionCreated`] for live session `session`,
    /// completing [`Self::commit_new_session_at_deferred`].
    ///
    /// No-op if `session` is not live.
    pub fn record_session_created(&mut self, session: SessionId) {
        if self.find_session_slot_by_id(session).is_some() {
            self.events.push(StateEvent::SessionCreated { session });
        }
    }

    fn commit_new_session_at_inner(
        &mut self,
        spec: NewSessionSpec,
        index: u32,
        cwd: Vec<u8>,
        emit_created: bool,
    ) -> Result<(), StateError> {
        validate_window_index(index)?;
        self.validate_new_session_id(spec.id)?;
        self.validate_new_window_id(spec.window_id)?;
        self.validate_new_pane_id(spec.pane_id)?;
        validate_name_len("session", &spec.name)?;
        validate_name_len("window", &spec.window_name)?;
        self.check_new_session_capacity()?;
        if self.find_session_slot_by_name(&spec.name).is_some() {
            return Err(StateError::DuplicateSession { name: spec.name });
        }
        let layout = Layout::try_new(PaneKey::new(spec.pane_id.raw()), spec.width, spec.height)
            .map_err(StateError::Layout)?;
        let (window_slot, _pane_slot) = self.insert_window_and_pane(
            spec.window_id,
            spec.window_name,
            layout,
            spec.pane_id,
            spec.pid,
        );
        let activity = self.activity_stamp_from_ms(spec.now_ms);
        {
            let win = self.window_record_mut(window_slot);
            win.created = activity;
            win.activity = activity;
        }
        let placeholder_link = LinkSlot::from_index(0);
        let session_index = self
            .sessions
            .insert(SessionRecord {
                id: spec.id,
                name: spec.name,
                default_width: spec.width,
                default_height: spec.height,
                attached: 0,
                created: activity,
                activity,
                last_attached: ActivityStamp::ZERO,
                first_link: None,
                link_count: 0,
                link_index: Vec::new(),
                current_link: placeholder_link,
                last_links: Vec::new(),
                group: None,
                cwd,
            })
            .expect("session capacity checked");
        let session_slot = SessionSlot::from_index(session_index);
        let link_slot = self.attach_link(session_slot, window_slot, index);
        self.session_record_mut(session_slot).current_link = link_slot;
        self.insert_session_order(session_slot);
        self.last_committed_session_id = Some(spec.id.raw());
        self.last_committed_window_id = Some(spec.window_id.raw());
        self.last_committed_pane_id = Some(spec.pane_id.raw());
        if emit_created {
            self.events
                .push(StateEvent::SessionCreated { session: spec.id });
        }
        Ok(())
    }

    /// Creates a window at `spec.session:spec.index`, optionally replacing an
    /// existing link (`overwrite`) and creating an empty pane (`empty`).
    ///
    /// When `empty` is `true`, sets `PaneFlags::VISIBLE | PaneFlags::EMPTY`
    /// without `HAS_PTY`. When overwriting the session's current link, the new
    /// link becomes current regardless of `spec.detach`; otherwise
    /// [`DetachMode::Select`] selects it and clears alerts. Syncs any session
    /// group.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`],
    /// [`StateError::WindowIndexOutOfRange`],
    /// [`StateError::WindowIndexInUse`] (when `!overwrite`), id validation
    /// errors, [`StateError::NameTooLong`], [`StateError::CapacityExceeded`]
    /// or [`StateError::Layout`], leaving state unchanged.
    pub fn commit_new_window_at(
        &mut self,
        spec: NewWindowSpec,
        overwrite: bool,
        empty: bool,
    ) -> Result<NewWindowAtOutcome, StateError> {
        let session_slot = self
            .find_session_slot_by_id(spec.session)
            .ok_or(StateError::SessionNotFound { id: spec.session })?;
        validate_window_index(spec.index)?;
        let existing = self.find_link_in_session(session_slot, spec.index);
        if existing.is_some() && !overwrite {
            return Err(StateError::WindowIndexInUse { index: spec.index });
        }
        self.validate_new_window_id(spec.window_id)?;
        self.validate_new_pane_id(spec.pane_id)?;
        validate_name_len("window", &spec.window_name)?;
        self.check_window_and_pane_capacity(false)?;
        if existing.is_none() {
            self.check_group_link_capacity(session_slot)?;
        }
        let layout = Layout::try_new(PaneKey::new(spec.pane_id.raw()), spec.width, spec.height)
            .map_err(StateError::Layout)?;
        let mut closed_panes = Vec::new();
        let (was_current, cleared_mark) = match existing {
            Some(old_link) => {
                self.replace_existing_link_slot(session_slot, old_link, &mut closed_panes)
            }
            None => (false, false),
        };
        let (window_slot, pane_slot) = self.insert_window_and_pane_quiet(
            spec.window_id,
            spec.window_name,
            layout,
            spec.pane_id,
            spec.pid,
        );
        if empty {
            self.pane_record_mut(pane_slot).flags = PaneFlags::VISIBLE.union(PaneFlags::EMPTY);
        }
        let link_slot = self.attach_link_quiet(session_slot, window_slot, spec.index);
        if was_current {
            self.session_record_mut(session_slot).current_link = link_slot;
        } else if spec.detach == DetachMode::Select {
            self.select_link_and_clear_alerts(session_slot, link_slot);
        }
        let window_name = self.push_window_name_bytes(window_slot);
        self.events.push(StateEvent::WindowCreated {
            window: spec.window_id,
            name: window_name,
        });
        self.events.push(StateEvent::WindowLinked {
            session: spec.session,
            index: spec.index,
            window: spec.window_id,
            relinked: false,
            sync_source: None,
        });
        self.sync_group_from(session_slot, &mut closed_panes);
        self.last_committed_window_id = Some(spec.window_id.raw());
        self.last_committed_pane_id = Some(spec.pane_id.raw());
        Ok(NewWindowAtOutcome {
            closed_panes,
            cleared_mark,
        })
    }

    /// Replaces window `id`'s byte name and records
    /// [`StateEvent::WindowRenamed`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::NameTooLong`] or [`StateError::WindowNotFound`].
    pub fn rename_window(&mut self, id: WindowId, name: Vec<u8>) -> Result<(), StateError> {
        validate_name_len("window", &name)?;
        let window_slot = self
            .find_window_slot_by_id(id)
            .ok_or(StateError::WindowNotFound { id })?;
        let old_name = self.push_window_name_bytes(window_slot);
        self.window_record_mut(window_slot).name = name;
        self.events.push(StateEvent::WindowRenamed {
            window: id,
            old_name,
        });
        Ok(())
    }

    /// Same as [`Self::rename_window`], reusing the window's existing name
    /// buffer from a borrowed byte slice.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::NameTooLong`] or [`StateError::WindowNotFound`].
    pub fn rename_window_bytes(&mut self, id: WindowId, name: &[u8]) -> Result<(), StateError> {
        validate_name_len("window", name)?;
        let window_slot = self
            .find_window_slot_by_id(id)
            .ok_or(StateError::WindowNotFound { id })?;
        let old_name = self.push_window_name_bytes(window_slot);
        let record_name = &mut self.window_record_mut(window_slot).name;
        record_name.clear();
        record_name.extend_from_slice(name);
        self.events.push(StateEvent::WindowRenamed {
            window: id,
            old_name,
        });
        Ok(())
    }

    /// Replaces session `id`'s byte name, re-sorts session order and records
    /// [`StateEvent::SessionRenamed`].
    ///
    /// No-op without an event if `name` already matches the current name.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::NameTooLong`], [`StateError::SessionNotFound`] or
    /// [`StateError::DuplicateSession`].
    pub fn rename_session(&mut self, id: SessionId, name: Vec<u8>) -> Result<(), StateError> {
        validate_name_len("session", &name)?;
        let session_slot = self
            .find_session_slot_by_id(id)
            .ok_or(StateError::SessionNotFound { id })?;
        if self.session_record(session_slot).name == name {
            return Ok(());
        }
        if self.find_session_slot_by_name(&name).is_some() {
            return Err(StateError::DuplicateSession { name });
        }
        let old_name = self.push_session_name_bytes(session_slot);
        self.session_order.retain(|&slot| slot != session_slot);
        self.session_record_mut(session_slot).name = name;
        self.insert_session_order(session_slot);
        self.events.push(StateEvent::SessionRenamed {
            session: id,
            old_name,
        });
        Ok(())
    }

    /// Same as [`Self::select_window_link`], and clears alert flags on the
    /// selected window and all its links.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] or [`StateError::LinkNotFound`].
    pub fn select_window_index(
        &mut self,
        session: SessionId,
        index: u32,
    ) -> Result<bool, StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let link_slot = self
            .find_link_in_session(session_slot, index)
            .ok_or(StateError::LinkNotFound { session, index })?;
        if self.session_record(session_slot).current_link == link_slot {
            return Ok(false);
        }
        self.select_link_and_clear_alerts(session_slot, link_slot);
        Ok(true)
    }

    /// Selects the next window link in `session` (wrapping around), optionally
    /// restricting to links with non-empty [`LinkAlertFlags`].
    ///
    /// Clears alerts on the newly selected window and returns `true` if
    /// selection changed.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `session` is not live.
    pub fn next_window(
        &mut self,
        session: SessionId,
        alert_only: bool,
    ) -> Result<bool, StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let Some(next_slot) = self.find_next_link_slot(session_slot, alert_only) else {
            return Ok(false);
        };
        if next_slot == self.session_record(session_slot).current_link {
            return Ok(false);
        }
        self.select_link_and_clear_alerts(session_slot, next_slot);
        Ok(true)
    }

    /// Same as [`Self::next_window`], stepping backward by link index.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `session` is not live.
    pub fn previous_window(
        &mut self,
        session: SessionId,
        alert_only: bool,
    ) -> Result<bool, StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let Some(prev_slot) = self.find_previous_link_slot(session_slot, alert_only) else {
            return Ok(false);
        };
        if prev_slot == self.session_record(session_slot).current_link {
            return Ok(false);
        }
        self.select_link_and_clear_alerts(session_slot, prev_slot);
        Ok(true)
    }

    /// Switches `session` to the top of its last-window stack, clearing
    /// alerts, and returns `true` if selection changed.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `session` is not live.
    pub fn last_window(&mut self, session: SessionId) -> Result<bool, StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let Some(&last_slot) = self.session_record(session_slot).last_links.first() else {
            return Ok(false);
        };
        if last_slot == self.session_record(session_slot).current_link {
            return Ok(false);
        }
        self.select_link_and_clear_alerts(session_slot, last_slot);
        Ok(true)
    }

    /// Clears alert flags on every link in `session` and on their target
    /// windows, recording [`StateEvent::SessionAlertsCleared`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `session` is not live.
    pub fn clear_session_alerts(&mut self, session: SessionId) -> Result<(), StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            let (window_slot, next) = {
                let link = self.link_record_mut(link_slot);
                link.alert_flags = LinkAlertFlags::NONE;
                (link.window, link.next_in_session)
            };
            self.window_record_mut(window_slot).alert_flags = LinkAlertFlags::NONE;
            cursor = next;
        }
        self.events
            .push(StateEvent::SessionAlertsCleared { session });
        Ok(())
    }

    /// Shifts a contiguous run of window links up by `1` to free
    /// `anchor_index` (`before == true`) or `anchor_index + 1`
    /// (`before == false`).
    ///
    /// Records [`StateEvent::LinkReindexed`] from highest index down. Returns
    /// `Ok(None)` without mutating state if `anchor_index` is missing or no
    /// gap exists below [`WINDOW_INDEX_MAX`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `session` is not live.
    pub fn shuffle_window_links_up(
        &mut self,
        session: SessionId,
        anchor_index: u32,
        before: bool,
    ) -> Result<Option<ShuffleOutcome>, StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let Some(outcome) = self.preview_shuffle_up_slot(session_slot, anchor_index, before) else {
            return Ok(None);
        };
        let mut shifted: Vec<(u32, u32, WindowId)> = Vec::new();
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            let link = *self.link_record(link_slot);
            if link.index >= outcome.inserted_index && link.index < outcome.gap_index {
                let new_index = link.index + 1;
                self.link_record_mut(link_slot).index = new_index;
                let window = self.window_record(link.window).id;
                shifted.push((link.index, new_index, window));
            }
            cursor = link.next_in_session;
        }
        for entry in &mut self.session_record_mut(session_slot).link_index {
            if entry.0 >= outcome.inserted_index && entry.0 < outcome.gap_index {
                entry.0 += 1;
            }
        }
        for &(old_index, new_index, window) in shifted.iter().rev() {
            self.events.push(StateEvent::LinkReindexed {
                session,
                old_index,
                new_index,
                window,
            });
        }
        Ok(Some(outcome))
    }

    /// Links a window according to `spec`, supporting overwrite, move-style
    /// cross-session mark relocation and session-group syncing.
    ///
    /// Unlike [`Self::link_window_with_outcome`], this does not reject two
    /// distinct sessions in the same group; check
    /// [`Self::sessions_in_same_group`] first when enforcing tmux's
    /// `link-window` or `move-window` rule.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowIndexOutOfRange`],
    /// [`StateError::SessionNotFound`], [`StateError::LinkNotFound`],
    /// [`StateError::SameWindowIndex`], [`StateError::WindowIndexInUse`] or
    /// [`StateError::CapacityExceeded`] (`Links`), leaving state unchanged.
    pub fn link_window_at(
        &mut self,
        spec: LinkWindowSpec,
    ) -> Result<LinkWindowAtOutcome, StateError> {
        validate_window_index(spec.dest_index)?;
        let src_session_slot = self.find_session_slot_by_id(spec.source_session).ok_or(
            StateError::SessionNotFound {
                id: spec.source_session,
            },
        )?;
        let src_link_slot = self
            .find_link_in_session(src_session_slot, spec.source_index)
            .ok_or(StateError::LinkNotFound {
                session: spec.source_session,
                index: spec.source_index,
            })?;
        let window_slot = self.link_record(src_link_slot).window;
        let dst_session_slot =
            self.find_session_slot_by_id(spec.dest_session)
                .ok_or(StateError::SessionNotFound {
                    id: spec.dest_session,
                })?;
        let existing = self.find_link_in_session(dst_session_slot, spec.dest_index);
        if let Some(old_link) = existing {
            if self.link_record(old_link).window == window_slot {
                return Err(StateError::SameWindowIndex {
                    index: spec.dest_index,
                });
            }
            if !spec.overwrite {
                return Err(StateError::WindowIndexInUse {
                    index: spec.dest_index,
                });
            }
        } else {
            self.check_group_link_capacity(dst_session_slot)?;
        }
        let mut closed_panes = Vec::new();
        let replaced_current =
            self.replace_existing_for_link(dst_session_slot, existing, &mut closed_panes);
        let new_link = self.attach_link(dst_session_slot, window_slot, spec.dest_index);
        let had_replaced_current = self.restore_replaced_current_after_link(
            dst_session_slot,
            spec.dest_session,
            spec.dest_index,
            window_slot,
            new_link,
            replaced_current,
        );
        let kept_mark_across_sessions = self.update_mark_after_link(
            src_session_slot,
            src_link_slot,
            dst_session_slot,
            new_link,
            spec.is_move,
        );
        self.sync_group_from(dst_session_slot, &mut closed_panes);
        if !had_replaced_current && spec.detach == DetachMode::Select {
            self.select_link_and_clear_alerts(dst_session_slot, new_link);
        }
        Ok(LinkWindowAtOutcome {
            closed_panes,
            kept_mark_across_sessions,
        })
    }

    fn replace_existing_for_link(
        &mut self,
        dst_session_slot: SessionSlot,
        existing: Option<LinkSlot>,
        closed_panes: &mut Vec<PaneId>,
    ) -> Option<(u32, WindowId, EventBytes)> {
        let old_link = existing?;
        let is_cur = self.session_record(dst_session_slot).current_link == old_link;
        let old_info = if is_cur {
            let old_rec = *self.link_record(old_link);
            let old_window = self.window_record(old_rec.window).id;
            let old_window_name = self.push_window_name_bytes(old_rec.window);
            Some((old_rec.index, old_window, old_window_name))
        } else {
            None
        };
        let _ = self.replace_existing_link_slot(dst_session_slot, old_link, closed_panes);
        old_info
    }

    fn restore_replaced_current_after_link(
        &mut self,
        dst_session_slot: SessionSlot,
        dest_session: SessionId,
        dest_index: u32,
        window_slot: WindowSlot,
        new_link: LinkSlot,
        replaced_current: Option<(u32, WindowId, EventBytes)>,
    ) -> bool {
        let Some((old_index, old_window, old_window_name)) = replaced_current else {
            return false;
        };
        let old_last = self
            .session_record(dst_session_slot)
            .last_links
            .first()
            .map(|&slot| self.link_record(slot).index);
        self.session_record_mut(dst_session_slot).current_link = new_link;
        let new_window = self.window_record(window_slot).id;
        self.events.push(StateEvent::SessionWindowChanged {
            session: dest_session,
            old_index,
            old_window,
            old_window_name,
            new_index: dest_index,
            new_window,
            old_last,
        });
        self.clear_window_alerts_slot(window_slot);
        true
    }

    /// Detaches link `session:index` when `session` has more than one link,
    /// appending panes from any closed window to `closed_panes` and syncing
    /// any session group.
    ///
    /// Returns `Ok(false)` without mutating state if `session` has only one
    /// link left. Does not clear `closed_panes` first.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] or [`StateError::LinkNotFound`].
    pub fn detach_single_link(
        &mut self,
        session: SessionId,
        index: u32,
        closed_panes: &mut Vec<PaneId>,
    ) -> Result<bool, StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let link_slot = self
            .find_link_in_session(session_slot, index)
            .ok_or(StateError::LinkNotFound { session, index })?;
        if self.session_record(session_slot).link_count == 1 {
            return Ok(false);
        }
        let link = *self.link_record(link_slot);
        if self.marked.is_some_and(|mark| mark.link == link_slot) {
            self.set_marked_slot(None);
        }
        if self.session_record(session_slot).current_link == link_slot {
            let replacement = self.fallback_link_in_session(session_slot, link_slot);
            self.select_link_and_clear_alerts(session_slot, replacement);
        }
        self.push_window_unlinked(session_slot, link, false);
        self.unlink_from_session(session_slot, link_slot, link);
        self.unlink_from_window(link.window, link_slot, link);
        let _removed = self.links.remove(link_slot.index());
        if self.window_record(link.window).link_count == 0 {
            self.destroy_window_slot(link.window, closed_panes);
        }
        self.sync_group_from(session_slot, closed_panes);
        Ok(true)
    }

    /// Exchanges the windows referenced by `source_session:source_index` and
    /// `dest_session:dest_index`, updates any mark and syncs session groups.
    ///
    /// Selects the swapped links when `select` is `true`. No-op returning
    /// `fixed_mark: false` when both links already point to the same window.
    /// Does not check whether the two sessions are grouped; callers enforcing
    /// tmux's `swap-window` check must reject that first.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] or [`StateError::LinkNotFound`].
    pub fn swap_window_links(
        &mut self,
        source_session: SessionId,
        source_index: u32,
        dest_session: SessionId,
        dest_index: u32,
        select: bool,
    ) -> Result<SwapWindowOutcome, StateError> {
        let source_slot = self
            .find_session_slot_by_id(source_session)
            .ok_or(StateError::SessionNotFound { id: source_session })?;
        let source_link = self.find_link_in_session(source_slot, source_index).ok_or(
            StateError::LinkNotFound {
                session: source_session,
                index: source_index,
            },
        )?;
        let dest_slot = self
            .find_session_slot_by_id(dest_session)
            .ok_or(StateError::SessionNotFound { id: dest_session })?;
        let dest_link =
            self.find_link_in_session(dest_slot, dest_index)
                .ok_or(StateError::LinkNotFound {
                    session: dest_session,
                    index: dest_index,
                })?;
        let source_win = self.link_record(source_link).window;
        let dest_win = self.link_record(dest_link).window;
        if source_win == dest_win {
            return Ok(SwapWindowOutcome { fixed_mark: false });
        }
        let source_copy = *self.link_record(source_link);
        self.unlink_from_window(source_win, source_link, source_copy);
        let dest_copy = *self.link_record(dest_link);
        self.unlink_from_window(dest_win, dest_link, dest_copy);
        self.rebind_link_to_window(source_link, dest_win);
        self.rebind_link_to_window(dest_link, source_win);
        let src_win_id = self.window_record(source_win).id;
        let dst_win_id = self.window_record(dest_win).id;
        self.events.push(StateEvent::LinksSwapped {
            src_session: source_session,
            src_index: source_index,
            src_window: src_win_id,
            dst_session: dest_session,
            dst_index: dest_index,
            dst_window: dst_win_id,
        });
        let fixed_mark =
            self.update_mark_after_swap(source_slot, source_link, dest_slot, dest_link);
        if select {
            self.select_link_and_clear_alerts(dest_slot, dest_link);
            if source_slot != dest_slot {
                self.select_link_and_clear_alerts(source_slot, source_link);
            }
        }
        let mut closed_panes = Vec::new();
        self.sync_group_from(source_slot, &mut closed_panes);
        if source_slot != dest_slot {
            self.sync_group_from(dest_slot, &mut closed_panes);
        }
        assert!(
            closed_panes.is_empty(),
            "swapping windows in a group cannot close panes"
        );
        Ok(SwapWindowOutcome { fixed_mark })
    }

    /// Packs all links in `session` consecutively starting at `base_index`,
    /// preserving order, selection, mark and last-window history.
    ///
    /// Records [`StateEvent::LinkReindexed`] for each moved link. Returns
    /// `changed: false` without mutating state if the packed indices would
    /// exceed [`WINDOW_INDEX_MAX`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `session` is not live.
    pub fn renumber_session_windows(
        &mut self,
        session: SessionId,
        base_index: u32,
    ) -> Result<RenumberOutcome, StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let count = self.session_record(session_slot).link_count;
        let max_needed = u64::from(base_index).saturating_add(u64::from(count.saturating_sub(1)));
        if max_needed > u64::from(WINDOW_INDEX_MAX) {
            return Ok(RenumberOutcome {
                changed: false,
                double_link_in_last_links: false,
                curw_window_in_last_links: false,
            });
        }
        let (double_link_in_last_links, curw_window_in_last_links) =
            self.detect_renumber_lastw_aliases(session_slot);
        let mut changed = false;
        let mut downward: Vec<(u32, u32, WindowId)> = Vec::new();
        let mut upward: Vec<(u32, u32, WindowId)> = Vec::new();
        let mut next_index = base_index;
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            let old_index = self.link_record(link_slot).index;
            let window_slot = self.link_record(link_slot).window;
            let next = self.link_record(link_slot).next_in_session;
            if old_index != next_index {
                self.link_record_mut(link_slot).index = next_index;
                let window = self.window_record(window_slot).id;
                if next_index < old_index {
                    downward.push((old_index, next_index, window));
                } else {
                    upward.push((old_index, next_index, window));
                }
                changed = true;
            }
            next_index += 1;
            cursor = next;
        }
        for (offset, entry) in self
            .session_record_mut(session_slot)
            .link_index
            .iter_mut()
            .enumerate()
        {
            entry.0 = base_index + u32::try_from(offset).expect("link offset fits in u32");
        }
        for &(old_index, new_index, window) in &downward {
            self.events.push(StateEvent::LinkReindexed {
                session,
                old_index,
                new_index,
                window,
            });
        }
        for &(old_index, new_index, window) in upward.iter().rev() {
            self.events.push(StateEvent::LinkReindexed {
                session,
                old_index,
                new_index,
                window,
            });
        }
        Ok(RenumberOutcome {
            changed,
            double_link_in_last_links,
            curw_window_in_last_links,
        })
    }

    /// Destroys `session`, detaching its clients and links and appending panes
    /// from any closed windows to `closed_panes` without clearing it first.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`] if `session` is not live.
    pub fn destroy_session_only(
        &mut self,
        session: SessionId,
        closed_panes: &mut Vec<PaneId>,
    ) -> Result<(), StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        if self.marked.is_some_and(|mark| mark.session == session_slot) {
            self.set_marked_slot(None);
        }
        let session_name = self.push_session_name_bytes(session_slot);
        self.events.push(StateEvent::SessionClosed {
            session,
            name: session_name,
        });
        self.detach_clients_of_session(session_slot);
        self.remove_session_from_group(session_slot, true);
        self.detach_all_session_links(session_slot, closed_panes);
        self.session_order.retain(|&slot| slot != session_slot);
        let _removed = self.sessions.remove(session_slot.index());
        Ok(())
    }

    pub(crate) fn session_record(&self, slot: SessionSlot) -> &SessionRecord {
        self.sessions
            .get(slot.index())
            .expect("session slot must be live")
    }

    pub(crate) fn session_record_mut(&mut self, slot: SessionSlot) -> &mut SessionRecord {
        self.sessions
            .get_mut(slot.index())
            .expect("session slot must be live")
    }

    pub(crate) fn session_group_record(&self, slot: SessionGroupSlot) -> &SessionGroupRecord {
        self.session_groups
            .get(slot.index())
            .expect("session group slot must be live")
    }

    pub(crate) fn session_group_record_mut(
        &mut self,
        slot: SessionGroupSlot,
    ) -> &mut SessionGroupRecord {
        self.session_groups
            .get_mut(slot.index())
            .expect("session group slot must be live")
    }

    pub(crate) fn window_record(&self, slot: WindowSlot) -> &WindowRecord {
        self.windows
            .get(slot.index())
            .expect("window slot must be live")
    }

    pub(crate) fn window_record_mut(&mut self, slot: WindowSlot) -> &mut WindowRecord {
        self.windows
            .get_mut(slot.index())
            .expect("window slot must be live")
    }

    pub(crate) fn window_layout(&self, slot: WindowSlot) -> Option<&Layout> {
        self.window_layouts
            .get(slot.index() as usize)
            .and_then(Option::as_deref)
    }

    pub(crate) fn window_layout_mut(&mut self, slot: WindowSlot) -> Option<&mut Layout> {
        self.window_layouts
            .get_mut(slot.index() as usize)
            .and_then(Option::as_deref_mut)
    }

    pub(crate) fn set_window_layout(&mut self, slot: WindowSlot, layout: Layout) {
        let index = slot.index() as usize;
        if index >= self.window_layouts.len() {
            self.window_layouts.resize_with(index + 1, || None);
        }
        self.window_layouts[index] = Some(Box::new(layout));
    }

    pub(crate) fn clear_window_layout(&mut self, slot: WindowSlot) {
        if let Some(entry) = self.window_layouts.get_mut(slot.index() as usize) {
            *entry = None;
        }
    }

    pub(crate) fn take_window_layout(&mut self, slot: WindowSlot) -> Option<Layout> {
        self.window_layouts
            .get_mut(slot.index() as usize)
            .and_then(Option::take)
            .map(|boxed| *boxed)
    }

    pub(crate) fn link_record(&self, slot: LinkSlot) -> &LinkRecord {
        self.links
            .get(slot.index())
            .expect("link slot must be live")
    }

    pub(crate) fn link_record_mut(&mut self, slot: LinkSlot) -> &mut LinkRecord {
        self.links
            .get_mut(slot.index())
            .expect("link slot must be live")
    }

    pub(crate) fn pane_record(&self, slot: PaneSlot) -> &PaneRecord {
        self.panes
            .get(slot.index())
            .expect("pane slot must be live")
    }

    pub(crate) fn pane_record_mut(&mut self, slot: PaneSlot) -> &mut PaneRecord {
        self.panes
            .get_mut(slot.index())
            .expect("pane slot must be live")
    }

    pub(crate) fn client_record(&self, slot: ClientSlot) -> &ClientRecord {
        self.clients
            .get(slot.index())
            .expect("client slot must be live")
    }

    pub(crate) fn client_record_mut(&mut self, slot: ClientSlot) -> &mut ClientRecord {
        self.clients
            .get_mut(slot.index())
            .expect("client slot must be live")
    }

    pub(crate) fn best_session_slot(
        &self,
        prefer_unattached: bool,
        accept: impl Fn(&SessionRecord) -> bool,
    ) -> Option<SessionSlot> {
        let mut best: Option<SessionSlot> = None;
        for &slot in &self.session_order {
            let candidate = self.session_record(slot);
            if !accept(candidate) {
                continue;
            }
            let better = match best {
                None => true,
                Some(best_slot) => {
                    session_is_better(candidate, self.session_record(best_slot), prefer_unattached)
                }
            };
            if better {
                best = Some(slot);
            }
        }
        best
    }

    pub(crate) fn find_session_slot_by_id(&self, id: SessionId) -> Option<SessionSlot> {
        self.session_order
            .iter()
            .copied()
            .find(|&slot| self.session_record(slot).id == id)
    }

    pub(crate) fn find_session_slot_by_name(&self, name: &[u8]) -> Option<SessionSlot> {
        let position = self
            .session_order
            .binary_search_by(|&slot| self.session_record(slot).name.as_slice().cmp(name))
            .ok()?;
        Some(self.session_order[position])
    }

    pub(crate) fn find_session_group_by_name(&self, name: &[u8]) -> Option<SessionGroupSlot> {
        let position = self
            .session_group_order
            .binary_search_by(|&slot| self.session_group_record(slot).name.as_slice().cmp(name))
            .ok()?;
        Some(self.session_group_order[position])
    }

    pub(crate) fn find_window_slot_by_id(&self, id: WindowId) -> Option<WindowSlot> {
        let raw = id.raw();
        if let Some(record) = self.windows.get(raw)
            && record.id == id
        {
            return Some(WindowSlot::from_index(raw));
        }
        let pos = self
            .window_id_index
            .binary_search_by_key(&id, |&(wid, _)| wid)
            .ok()?;
        Some(self.window_id_index[pos].1)
    }

    pub(crate) fn find_pane_slot_by_id(&self, id: PaneId) -> Option<PaneSlot> {
        let raw = id.raw();
        if let Some(record) = self.panes.get(raw)
            && record.id == id
        {
            return Some(PaneSlot::from_index(raw));
        }
        let pos = self
            .pane_id_index
            .binary_search_by_key(&id, |&(pid, _)| pid)
            .ok()?;
        Some(self.pane_id_index[pos].1)
    }

    pub(crate) fn register_window_slot(&mut self, id: WindowId, slot: WindowSlot) {
        if let Some(&(last_id, _)) = self.window_id_index.last()
            && last_id < id
        {
            self.window_id_index.push((id, slot));
            return;
        }
        match self
            .window_id_index
            .binary_search_by_key(&id, |&(wid, _)| wid)
        {
            Ok(pos) => self.window_id_index[pos].1 = slot,
            Err(pos) => self.window_id_index.insert(pos, (id, slot)),
        }
    }

    pub(crate) fn unregister_window_slot(&mut self, id: WindowId) {
        if let Ok(pos) = self
            .window_id_index
            .binary_search_by_key(&id, |&(wid, _)| wid)
        {
            self.window_id_index.remove(pos);
        }
    }

    pub(crate) fn register_pane_slot(&mut self, id: PaneId, slot: PaneSlot) {
        if let Some(&(last_id, _)) = self.pane_id_index.last()
            && last_id < id
        {
            self.pane_id_index.push((id, slot));
            return;
        }
        match self
            .pane_id_index
            .binary_search_by_key(&id, |&(pid, _)| pid)
        {
            Ok(pos) => self.pane_id_index[pos].1 = slot,
            Err(pos) => self.pane_id_index.insert(pos, (id, slot)),
        }
    }

    pub(crate) fn unregister_pane_slot(&mut self, id: PaneId) {
        if let Ok(pos) = self
            .pane_id_index
            .binary_search_by_key(&id, |&(pid, _)| pid)
        {
            self.pane_id_index.remove(pos);
        }
    }

    pub(crate) fn set_marked_slot(&mut self, new_mark: Option<MarkedSlot>) {
        self.marked = new_mark;
    }

    pub(crate) fn push_window_name_bytes(&mut self, slot: WindowSlot) -> EventBytes {
        let name = self
            .windows
            .get(slot.index())
            .expect("window slot must be live")
            .name
            .as_slice();
        self.events.push_bytes(name)
    }

    pub(crate) fn push_session_name_bytes(&mut self, slot: SessionSlot) -> EventBytes {
        let name = self
            .sessions
            .get(slot.index())
            .expect("session slot must be live")
            .name
            .as_slice();
        self.events.push_bytes(name)
    }

    pub(crate) fn push_group_name_bytes(&mut self, slot: SessionGroupSlot) -> EventBytes {
        let name = self
            .session_groups
            .get(slot.index())
            .expect("session group slot must be live")
            .name
            .as_slice();
        self.events.push_bytes(name)
    }

    pub(crate) fn push_client_name_bytes(&mut self, slot: ClientSlot) -> EventBytes {
        let name = self
            .clients
            .get(slot.index())
            .expect("client slot must be live")
            .name
            .as_slice();
        self.events.push_bytes(name)
    }

    pub(crate) fn push_window_unlinked(
        &mut self,
        session_slot: SessionSlot,
        link: LinkRecord,
        session_closing: bool,
    ) {
        self.push_window_unlinked_with_mode(session_slot, link, session_closing, false);
    }

    fn push_window_unlinked_with_mode(
        &mut self,
        session_slot: SessionSlot,
        link: LinkRecord,
        session_closing: bool,
        already_removed: bool,
    ) {
        let session = self.session_record(session_slot).id;
        let session_name = self.push_session_name_bytes(session_slot);
        let window_rec = self.window_record(link.window);
        let window = window_rec.id;
        let active_pane = self.pane_record(window_rec.active_pane).id;
        let window_name = self.push_window_name_bytes(link.window);
        self.events.push(StateEvent::WindowUnlinked {
            session,
            session_name,
            index: link.index,
            window,
            window_name,
            active_pane,
            session_closing,
            already_removed,
        });
    }

    fn capture_client_prior(&self, client_slot: ClientSlot) -> PriorClientTarget {
        let Some(session_slot) = self.client_record(client_slot).session else {
            return PriorClientTarget::new(false, FindState::empty());
        };
        let session = self.session_record(session_slot);
        let link = self.link_record(session.current_link);
        let window = self.window_record(link.window);
        let active_pane = self.pane_record(window.active_pane).id;
        let fs = FindState {
            session: Some(session.id),
            link: Some(LinkRef {
                session: session.id,
                index: link.index,
            }),
            window: Some(window.id),
            pane: Some(active_pane),
            index: i32::try_from(link.index).unwrap_or(-1),
        };
        PriorClientTarget::new(true, fs)
    }

    pub(crate) fn find_client_slot_by_id(&self, id: ClientId) -> Option<ClientSlot> {
        self.client_order
            .iter()
            .copied()
            .find(|&slot| self.client_record(slot).id == id)
    }

    pub(crate) fn find_pane_in_window(
        &self,
        window_slot: WindowSlot,
        id: PaneId,
    ) -> Option<PaneSlot> {
        let mut cursor = Some(self.window_record(window_slot).first_pane);
        while let Some(pane_slot) = cursor {
            let pane = self.pane_record(pane_slot);
            if pane.id == id {
                return Some(pane_slot);
            }
            cursor = pane.next_in_window;
        }
        None
    }

    pub(crate) fn find_link_in_session(
        &self,
        session_slot: SessionSlot,
        target: u32,
    ) -> Option<LinkSlot> {
        let session = self.session_record(session_slot);
        if session.link_count > 0
            && self
                .links
                .get(session.current_link.index())
                .is_some_and(|link| link.session == session_slot && link.index == target)
        {
            return Some(session.current_link);
        }
        if let Some(&(idx, slot)) = session.link_index.get(target as usize)
            && idx == target
        {
            return Some(slot);
        }
        let pos = session
            .link_index
            .binary_search_by_key(&target, |&(idx, _)| idx)
            .ok()?;
        Some(session.link_index[pos].1)
    }

    pub(crate) fn find_first_link_for_window(
        &self,
        session_slot: SessionSlot,
        window_slot: WindowSlot,
    ) -> Option<LinkSlot> {
        let mut best: Option<(u32, LinkSlot)> = None;
        let mut cursor = self.window_record(window_slot).first_link;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            if link.session == session_slot
                && best.is_none_or(|(best_idx, _)| link.index < best_idx)
            {
                best = Some((link.index, link_slot));
            }
            cursor = link.next_in_window;
        }
        best.map(|(_, slot)| slot)
    }

    pub(crate) fn best_link_to_window(
        &self,
        session_slot: SessionSlot,
        window_slot: WindowSlot,
    ) -> Option<LinkSlot> {
        let current = self.session_record(session_slot).current_link;
        if self.link_record(current).window == window_slot {
            return Some(current);
        }
        self.find_first_link_for_window(session_slot, window_slot)
    }

    pub(crate) fn insert_session_order(&mut self, session_slot: SessionSlot) {
        let name = self.session_record(session_slot).name.as_slice();
        let position = self
            .session_order
            .binary_search_by(|&existing| self.session_record(existing).name.as_slice().cmp(name))
            .expect_err("session name is unique");
        self.session_order.insert(position, session_slot);
    }

    pub(crate) fn attach_link(
        &mut self,
        session_slot: SessionSlot,
        window_slot: WindowSlot,
        index: u32,
    ) -> LinkSlot {
        let (prev_in_session, next_in_session) =
            self.find_session_link_insertion(session_slot, index);
        self.insert_link_between(
            session_slot,
            prev_in_session,
            next_in_session,
            window_slot,
            index,
            true,
        )
    }

    pub(crate) fn attach_link_quiet(
        &mut self,
        session_slot: SessionSlot,
        window_slot: WindowSlot,
        index: u32,
    ) -> LinkSlot {
        let (prev_in_session, next_in_session) =
            self.find_session_link_insertion(session_slot, index);
        self.insert_link_between(
            session_slot,
            prev_in_session,
            next_in_session,
            window_slot,
            index,
            false,
        )
    }

    pub(crate) fn append_link_after(
        &mut self,
        session_slot: SessionSlot,
        tail: Option<LinkSlot>,
        window_slot: WindowSlot,
        index: u32,
    ) -> LinkSlot {
        match tail {
            Some(prev) => {
                let prev_link = self.link_record(prev);
                assert_eq!(prev_link.session, session_slot);
                assert!(prev_link.next_in_session.is_none());
                assert!(prev_link.index < index);
            }
            None => {
                assert!(self.session_record(session_slot).first_link.is_none());
            }
        }
        self.insert_link_between(session_slot, tail, None, window_slot, index, true)
    }

    pub(crate) fn sessions_have_equal_links(&self, a: SessionSlot, b: SessionSlot) -> bool {
        let rec_a = self.session_record(a);
        let rec_b = self.session_record(b);
        if rec_a.link_count != rec_b.link_count {
            return false;
        }
        let mut cursor_a = rec_a.first_link;
        let mut cursor_b = rec_b.first_link;
        while let (Some(la), Some(lb)) = (cursor_a, cursor_b) {
            let link_a = self.link_record(la);
            let link_b = self.link_record(lb);
            if link_a.index != link_b.index || link_a.window != link_b.window {
                return false;
            }
            cursor_a = link_a.next_in_session;
            cursor_b = link_b.next_in_session;
        }
        cursor_a.is_none() && cursor_b.is_none()
    }

    fn insert_link_between(
        &mut self,
        session_slot: SessionSlot,
        prev_in_session: Option<LinkSlot>,
        next_in_session: Option<LinkSlot>,
        window_slot: WindowSlot,
        index: u32,
        emit_event: bool,
    ) -> LinkSlot {
        assert!(
            index <= WINDOW_INDEX_MAX,
            "link index {index} exceeds maximum {WINDOW_INDEX_MAX}"
        );
        let next_in_window = self.window_record(window_slot).first_link;
        let link_index = self
            .links
            .insert(LinkRecord {
                session: session_slot,
                window: window_slot,
                index,
                prev_in_session,
                next_in_session,
                prev_in_window: None,
                next_in_window,
                alert_flags: LinkAlertFlags::NONE,
            })
            .expect("link capacity checked");
        let link_slot = LinkSlot::from_index(link_index);
        match prev_in_session {
            Some(prev) => self.link_record_mut(prev).next_in_session = Some(link_slot),
            None => self.session_record_mut(session_slot).first_link = Some(link_slot),
        }
        if let Some(next) = next_in_session {
            self.link_record_mut(next).prev_in_session = Some(link_slot);
        }
        let session = self.session_record_mut(session_slot);
        session.link_count += 1;
        if session
            .link_index
            .last()
            .is_none_or(|&(last_idx, _)| last_idx < index)
        {
            session.link_index.push((index, link_slot));
        } else if let Err(pos) = session
            .link_index
            .binary_search_by_key(&index, |&(idx, _)| idx)
        {
            session.link_index.insert(pos, (index, link_slot));
        }
        if let Some(first) = next_in_window {
            self.link_record_mut(first).prev_in_window = Some(link_slot);
        }
        let window = self.window_record_mut(window_slot);
        window.first_link = Some(link_slot);
        window.link_count += 1;
        if emit_event {
            let session_id = self.session_record(session_slot).id;
            let window_id = self.window_record(window_slot).id;
            self.events.push(StateEvent::WindowLinked {
                session: session_id,
                index,
                window: window_id,
                relinked: false,
                sync_source: None,
            });
        }
        link_slot
    }

    pub(crate) fn session_group_size(&self, session_slot: SessionSlot) -> u32 {
        let Some(group_slot) = self.session_record(session_slot).group else {
            return 1;
        };
        u32::try_from(self.session_group_record(group_slot).members.len())
            .expect("session group size fits in u32")
    }

    fn check_group_link_capacity(&self, session_slot: SessionSlot) -> Result<(), StateError> {
        let needed = self.session_group_size(session_slot);
        if !self.links.has_spare(needed) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Links,
                max: self.limits.links,
            });
        }
        Ok(())
    }

    fn check_new_window_capacity_for_session(
        &self,
        session_slot: SessionSlot,
    ) -> Result<(), StateError> {
        if !self.windows.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Windows,
                max: self.limits.windows,
            });
        }
        self.check_group_link_capacity(session_slot)?;
        if !self.panes.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Panes,
                max: self.limits.panes,
            });
        }
        Ok(())
    }

    pub(crate) fn sync_group_from(
        &mut self,
        target_slot: SessionSlot,
        closed_panes: &mut Vec<PaneId>,
    ) {
        let Some(group_slot) = self.session_record(target_slot).group else {
            return;
        };
        let members = self.session_group_record(group_slot).members.clone();
        for member_slot in members {
            if member_slot != target_slot {
                self.sync_session_to_target(target_slot, member_slot, closed_panes);
            }
        }
    }

    fn sync_session_to_target(
        &mut self,
        target_slot: SessionSlot,
        member_slot: SessionSlot,
        closed_panes: &mut Vec<PaneId>,
    ) {
        let target_entries = self.collect_session_link_entries(target_slot);
        if target_entries.is_empty() {
            return;
        }
        let target_pairs: Vec<(u32, WindowSlot)> =
            target_entries.iter().map(|&(i, w, _)| (i, w)).collect();
        let (desired_current, old_last_indices) =
            self.prepare_member_selection_for_sync(member_slot, &target_pairs);
        let old_counts = self.collect_session_window_counts(member_slot);
        let (to_remove, to_add) = self.diff_session_links(member_slot, &target_pairs);
        let mut removed_links = Vec::with_capacity(to_remove.len());
        for link_slot in to_remove {
            let link = *self.link_record(link_slot);
            if self.marked.is_some_and(|mark| mark.link == link_slot) {
                self.set_marked_slot(None);
            }
            self.unlink_from_session(member_slot, link_slot, link);
            self.unlink_from_window(link.window, link_slot, link);
            let _removed = self.links.remove(link_slot.index());
            removed_links.push(link);
        }
        self.insert_sorted_session_links_quiet(member_slot, &to_add);
        self.apply_synced_link_alerts(member_slot, &target_entries);
        let target_session_id = self.session_record(target_slot).id;
        let mut target_windows: Vec<WindowSlot> = target_pairs.iter().map(|&(_, w)| w).collect();
        crate::small_sort::sort_unstable(&mut target_windows);
        target_windows.dedup();
        self.emit_synced_window_linked_events(
            target_session_id,
            member_slot,
            &target_pairs,
            &target_windows,
            old_counts,
        );
        self.restore_synced_session_selection(member_slot, desired_current, &old_last_indices);
        if self.marked.is_some_and(|mark| mark.session == member_slot) {
            self.group_sync_preserved_mark = true;
        }
        for link in removed_links {
            if target_windows.binary_search(&link.window).is_err() {
                self.push_window_unlinked_with_mode(member_slot, link, false, true);
            }
            if self.windows.get(link.window.index()).is_some()
                && self.window_record(link.window).link_count == 0
            {
                self.destroy_window_slot(link.window, closed_panes);
            }
        }
    }

    fn collect_session_link_entries(
        &self,
        session_slot: SessionSlot,
    ) -> Vec<(u32, WindowSlot, LinkAlertFlags)> {
        let session = self.session_record(session_slot);
        let mut out = Vec::with_capacity(session.link_count as usize);
        let mut cursor = session.first_link;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            out.push((link.index, link.window, link.alert_flags));
            cursor = link.next_in_session;
        }
        out
    }

    fn collect_session_window_counts(&self, session_slot: SessionSlot) -> Vec<SyncWindowCount> {
        let mut seen: Vec<(WindowSlot, u32)> = Vec::new();
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            let position = u32::try_from(seen.len()).expect("session link position fits in u32");
            seen.push((link.window, position));
            cursor = link.next_in_session;
        }
        crate::small_sort::sort_unstable(&mut seen);
        let mut counts: Vec<SyncWindowCount> = Vec::new();
        for (window, position) in seen {
            match counts.last_mut() {
                Some(last) if last.window == window => last.count = last.count.saturating_add(1),
                _ => counts.push(SyncWindowCount {
                    window,
                    count: 1,
                    first_position: position,
                }),
            }
        }
        counts
    }

    fn apply_synced_link_alerts(
        &mut self,
        member_slot: SessionSlot,
        target_entries: &[(u32, WindowSlot, LinkAlertFlags)],
    ) {
        let mut cursor = self.session_record(member_slot).first_link;
        let mut idx = 0_usize;
        while let Some(link_slot) = cursor {
            if let Some(&(_, _, flags)) = target_entries.get(idx) {
                let link = self.link_record_mut(link_slot);
                link.alert_flags = flags;
            }
            cursor = self.link_record(link_slot).next_in_session;
            idx += 1;
        }
    }

    fn emit_synced_window_linked_events(
        &mut self,
        target_session: SessionId,
        member_slot: SessionSlot,
        target_pairs: &[(u32, WindowSlot)],
        target_windows: &[WindowSlot],
        mut remaining_existing: Vec<SyncWindowCount>,
    ) {
        let session_id = self.session_record(member_slot).id;
        for &(index, window_slot) in target_pairs {
            let relinked =
                match remaining_existing.binary_search_by_key(&window_slot, |entry| entry.window) {
                    Ok(pos) if remaining_existing[pos].count > 0 => {
                        remaining_existing[pos].count -= 1;
                        true
                    }
                    Ok(_) | Err(_) => false,
                };
            let window_id = self.window_record(window_slot).id;
            self.events.push(StateEvent::WindowLinked {
                session: session_id,
                index,
                window: window_id,
                relinked,
                sync_source: Some(target_session),
            });
        }
        remaining_existing
            .retain(|entry| entry.count > 0 && target_windows.binary_search(&entry.window).is_ok());
        crate::small_sort::sort_unstable_by_key(&mut remaining_existing, |entry| {
            entry.first_position
        });
        for entry in remaining_existing {
            let window_id = self.window_record(entry.window).id;
            for _ in 0..entry.count {
                self.events.push(StateEvent::GroupDuplicateLinkDropped {
                    session: session_id,
                    window: window_id,
                });
            }
        }
    }

    fn prepare_member_selection_for_sync(
        &mut self,
        member_slot: SessionSlot,
        target_pairs: &[(u32, WindowSlot)],
    ) -> (u32, Vec<u32>) {
        let cur_slot = self.session_record(member_slot).current_link;
        let cur_idx = self.link_record(cur_slot).index;
        if target_pairs
            .binary_search_by_key(&cur_idx, |&(idx, _)| idx)
            .is_err()
        {
            let replacement = self
                .session_record(member_slot)
                .last_links
                .first()
                .copied()
                .or_else(|| self.previous_link_in_session(member_slot, cur_slot));
            if let Some(next_slot) = replacement
                && next_slot != cur_slot
            {
                self.select_link(member_slot, next_slot);
            }
        }
        let member = self.session_record(member_slot);
        let desired_current = self.link_record(member.current_link).index;
        let old_last_indices = member
            .last_links
            .iter()
            .map(|&slot| self.link_record(slot).index)
            .collect();
        (desired_current, old_last_indices)
    }

    fn previous_link_in_session(
        &self,
        session_slot: SessionSlot,
        current: LinkSlot,
    ) -> Option<LinkSlot> {
        if let Some(prev) = self.link_record(current).prev_in_session {
            return Some(prev);
        }
        let mut tail = self.session_record(session_slot).first_link?;
        while let Some(next) = self.link_record(tail).next_in_session {
            tail = next;
        }
        Some(tail)
    }

    fn diff_session_links(
        &self,
        member_slot: SessionSlot,
        target_pairs: &[(u32, WindowSlot)],
    ) -> (Vec<LinkSlot>, Vec<(u32, WindowSlot)>) {
        let mut to_remove = Vec::new();
        let mut to_add = Vec::new();
        let mut cursor = self.session_record(member_slot).first_link;
        let mut target_idx = 0_usize;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            while target_idx < target_pairs.len() && target_pairs[target_idx].0 < link.index {
                to_add.push(target_pairs[target_idx]);
                target_idx += 1;
            }
            if target_idx < target_pairs.len() && target_pairs[target_idx].0 == link.index {
                if target_pairs[target_idx].1 != link.window {
                    to_remove.push(link_slot);
                    to_add.push(target_pairs[target_idx]);
                }
                target_idx += 1;
            } else {
                to_remove.push(link_slot);
            }
            cursor = link.next_in_session;
        }
        while target_idx < target_pairs.len() {
            to_add.push(target_pairs[target_idx]);
            target_idx += 1;
        }
        (to_remove, to_add)
    }

    fn insert_sorted_session_links_quiet(
        &mut self,
        session_slot: SessionSlot,
        to_add: &[(u32, WindowSlot)],
    ) {
        let mut prev = None;
        let mut cursor = self.session_record(session_slot).first_link;
        for &(index, window_slot) in to_add {
            while let Some(link_slot) = cursor {
                let link = self.link_record(link_slot);
                if link.index > index {
                    break;
                }
                prev = Some(link_slot);
                cursor = link.next_in_session;
            }
            let inserted =
                self.insert_link_between(session_slot, prev, cursor, window_slot, index, false);
            prev = Some(inserted);
        }
    }

    fn restore_synced_session_selection(
        &mut self,
        session_slot: SessionSlot,
        desired_current: u32,
        old_last_indices: &[u32],
    ) {
        let session = self.session_record(session_slot);
        let mut links = Vec::with_capacity(session.link_count as usize);
        let mut cursor = session.first_link;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            links.push((link.index, link_slot));
            cursor = link.next_in_session;
        }
        let lookup = |idx: u32| -> Option<LinkSlot> {
            links
                .binary_search_by_key(&idx, |&(link_idx, _)| link_idx)
                .ok()
                .map(|pos| links[pos].1)
        };
        let new_current = lookup(desired_current)
            .unwrap_or_else(|| links.first().expect("synced session has links").1);
        let mut seen = BTreeSet::new();
        let mut new_last = Vec::with_capacity(old_last_indices.len().min(links.len()));
        for &idx in old_last_indices {
            if let Some(slot) = lookup(idx)
                && slot != new_current
                && seen.insert(slot)
            {
                new_last.push(slot);
            }
        }
        let session = self.session_record_mut(session_slot);
        session.current_link = new_current;
        session.last_links = new_last;
    }

    fn create_session_group(&mut self, name: Vec<u8>) -> Result<SessionGroupSlot, StateError> {
        let Some(index) = self.session_groups.insert(SessionGroupRecord {
            name,
            members: Vec::new(),
        }) else {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::SessionGroups,
                max: self.limits.sessions,
            });
        };
        let slot = SessionGroupSlot::from_index(index);
        let name = self.session_group_record(slot).name.as_slice();
        let position = self
            .session_group_order
            .binary_search_by(|&existing| {
                self.session_group_record(existing)
                    .name
                    .as_slice()
                    .cmp(name)
            })
            .expect_err("session group name is unique");
        self.session_group_order.insert(position, slot);
        Ok(slot)
    }

    pub(crate) fn remove_session_from_group(
        &mut self,
        session_slot: SessionSlot,
        session_closing: bool,
    ) {
        let Some(group_slot) = self.session_record_mut(session_slot).group.take() else {
            return;
        };
        let session = self.session_record(session_slot).id;
        let group_name = self.push_group_name_bytes(group_slot);
        let group = self.session_group_record_mut(group_slot);
        let before_size =
            u32::try_from(group.members.len()).expect("session group size fits in u32");
        group.members.retain(|&member| member != session_slot);
        if group.members.is_empty() {
            self.session_group_order.retain(|&slot| slot != group_slot);
            let _removed = self.session_groups.remove(group_slot.index());
        }
        self.events.push(StateEvent::SessionRemovedFromGroup {
            session,
            group: group_name,
            group_size: before_size,
            session_closing,
        });
    }

    pub(crate) fn detach_clients_of_session(&mut self, session_slot: SessionSlot) {
        let old_session = self.session_record(session_slot).id;
        for index in 0..self.client_order.len() {
            let client_slot = self.client_order[index];
            let client = self.client_record_mut(client_slot);
            if client.session == Some(session_slot) {
                let client_id = client.id;
                client.session = None;
                self.events.push(StateEvent::ClientSessionCleared {
                    client: client_id,
                    old_session,
                });
            }
        }
    }

    fn validate_new_session_id(&self, id: SessionId) -> Result<(), StateError> {
        if self.find_session_slot_by_id(id).is_some() {
            return Err(StateError::DuplicateSessionId { id });
        }
        if self.next_session_id.is_some_and(|next| id.raw() >= next)
            || self
                .last_committed_session_id
                .is_some_and(|last| id.raw() <= last)
        {
            return Err(StateError::InvalidSessionId { id });
        }
        Ok(())
    }

    pub(crate) fn validate_new_window_id(&self, id: WindowId) -> Result<(), StateError> {
        if self.find_window_slot_by_id(id).is_some() {
            return Err(StateError::DuplicateWindowId { id });
        }
        if self.next_window_id.is_some_and(|next| id.raw() >= next)
            || self
                .last_committed_window_id
                .is_some_and(|last| id.raw() <= last)
        {
            return Err(StateError::InvalidWindowId { id });
        }
        Ok(())
    }

    pub(crate) fn validate_new_pane_id(&self, id: PaneId) -> Result<(), StateError> {
        if self.find_pane_slot_by_id(id).is_some() {
            return Err(StateError::DuplicatePaneId { id });
        }
        if self.next_pane_id.is_some_and(|next| id.raw() >= next)
            || self
                .last_committed_pane_id
                .is_some_and(|last| id.raw() <= last)
        {
            return Err(StateError::InvalidPaneId { id });
        }
        Ok(())
    }

    pub(crate) fn check_split_pane_capacity_slot(
        &self,
        window_slot: WindowSlot,
    ) -> Result<(), StateError> {
        if !self.panes.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Panes,
                max: self.limits.panes,
            });
        }
        if self.window_record(window_slot).pane_count >= self.limits.panes_per_window {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::PanesPerWindow,
                max: self.limits.panes_per_window,
            });
        }
        Ok(())
    }

    fn activity_stamp_from_ms(&mut self, now_ms: u64) -> ActivityStamp {
        let sec = i64::try_from(now_ms / 1_000).unwrap_or(i64::MAX);
        let usec = i64::try_from((now_ms % 1_000) * 1_000).unwrap_or(i64::MAX);
        let clock = ActivityStamp::new(sec, usec);
        let stamp = if clock.is_newer_than(self.last_stamp) {
            clock
        } else if self.last_stamp.usec < ACTIVITY_USEC_MAX {
            ActivityStamp::new(self.last_stamp.sec, self.last_stamp.usec + 1)
        } else {
            ActivityStamp::new(self.last_stamp.sec.saturating_add(1), 0)
        };
        self.last_stamp = stamp;
        stamp
    }

    fn pane_index_in_window(&self, window_slot: WindowSlot, target: PaneSlot) -> u32 {
        let window = self.window_record(window_slot);
        let mut index = window.pane_base_index;
        let mut cursor = Some(window.first_pane);
        while let Some(pane_slot) = cursor {
            if pane_slot == target {
                return index;
            }
            index += 1;
            cursor = self.pane_record(pane_slot).next_in_window;
        }
        unreachable!("pane must exist in its owning window")
    }

    fn take_active_point(&mut self) -> u32 {
        let point = self.next_active_point;
        self.next_active_point = self.next_active_point.saturating_add(1);
        point
    }

    pub(crate) fn select_pane_in_window(&mut self, window_slot: WindowSlot, pane_slot: PaneSlot) {
        let previous = self.window_record(window_slot).active_pane;
        if previous == pane_slot {
            return;
        }
        let window_id = self.window_record(window_slot).id;
        let old_pane = self.pane_record(previous).id;
        let new_pane = self.pane_record(pane_slot).id;
        let active_point = self.take_active_point();
        let window = self.window_record_mut(window_slot);
        window
            .last_panes
            .retain(|&entry| entry != pane_slot && entry != previous);
        window.last_panes.insert(0, previous);
        window.active_pane = pane_slot;
        self.pane_record_mut(pane_slot).active_point = active_point;
        self.events.push(StateEvent::WindowPaneChanged {
            window: window_id,
            old_pane,
            new_pane,
        });
    }

    fn insert_window_and_pane(
        &mut self,
        window_id: WindowId,
        window_name: Vec<u8>,
        layout: Layout,
        pane_id: PaneId,
        pid: u32,
    ) -> (WindowSlot, PaneSlot) {
        let pair = self.insert_window_and_pane_quiet(window_id, window_name, layout, pane_id, pid);
        let name = self.push_window_name_bytes(pair.0);
        self.events.push(StateEvent::WindowCreated {
            window: window_id,
            name,
        });
        pair
    }

    fn insert_window_and_pane_quiet(
        &mut self,
        window_id: WindowId,
        window_name: Vec<u8>,
        layout: Layout,
        pane_id: PaneId,
        pid: u32,
    ) -> (WindowSlot, PaneSlot) {
        let rect = PaneRect::from_layout_rect(
            layout
                .pane_rect(PaneKey::new(pane_id.raw()))
                .expect("fresh layout contains its pane"),
        )
        .expect("layout coordinates fit in i32");
        let width = layout.width();
        let height = layout.height();
        let active_point = self.take_active_point();
        let placeholder_window = WindowSlot::from_index(0);
        let pane_index = self
            .panes
            .insert(PaneRecord {
                id: pane_id,
                window: placeholder_window,
                prev_in_window: None,
                next_in_window: None,
                pid,
                active_point,
                raw: rect,
                full: rect,
                tty: Vec::new(),
                flags: PaneFlags::DEFAULT_TILED,
            })
            .expect("pane capacity checked");
        let pane_slot = PaneSlot::from_index(pane_index);
        let window_index = self
            .windows
            .insert(WindowRecord {
                id: window_id,
                name: window_name,
                width,
                height,
                manual_width: width,
                manual_height: height,
                pane_base_index: 0,
                border_status: BorderStatus::Off,
                alert_flags: LinkAlertFlags::NONE,
                created: ActivityStamp::ZERO,
                activity: ActivityStamp::ZERO,
                first_link: None,
                link_count: 0,
                first_pane: pane_slot,
                pane_count: 1,
                active_pane: pane_slot,
                modal_pane: None,
                float_cascade: (0, 0),
                last_panes: Vec::new(),
                z_order: vec![pane_slot],
            })
            .expect("window capacity checked");
        let window_slot = WindowSlot::from_index(window_index);
        self.set_window_layout(window_slot, layout);
        self.pane_record_mut(pane_slot).window = window_slot;
        self.register_pane_slot(pane_id, pane_slot);
        self.register_window_slot(window_id, window_slot);
        self.events.push(StateEvent::PaneCreated {
            window: window_id,
            pane: pane_id,
            respawn: false,
        });
        (window_slot, pane_slot)
    }

    fn insert_split_pane_record(
        &mut self,
        window_slot: WindowSlot,
        target_pane_slot: PaneSlot,
        new_pane: PaneId,
        pid: u32,
        rect: PaneRect,
    ) -> PaneSlot {
        let next_pane = self.pane_record(target_pane_slot).next_in_window;
        let pane_index = self
            .panes
            .insert(PaneRecord {
                id: new_pane,
                window: window_slot,
                prev_in_window: Some(target_pane_slot),
                next_in_window: next_pane,
                pid,
                active_point: 0,
                raw: rect,
                full: rect,
                tty: Vec::new(),
                flags: PaneFlags::DEFAULT_TILED,
            })
            .expect("pane capacity checked");
        let new_pane_slot = PaneSlot::from_index(pane_index);
        self.pane_record_mut(target_pane_slot).next_in_window = Some(new_pane_slot);
        if let Some(following) = next_pane {
            self.pane_record_mut(following).prev_in_window = Some(new_pane_slot);
        }
        self.register_pane_slot(new_pane, new_pane_slot);
        new_pane_slot
    }

    pub(crate) fn sync_window_pane_rects_from_layout(&mut self, window_slot: WindowSlot) -> bool {
        let window_id = self.window_record(window_slot).id;
        let mut any_resized = false;
        let (z_keys, modal_key) = {
            let layout = self
                .window_layout(window_slot)
                .expect("layout-backed window has layout");
            (layout.z_order().to_vec(), layout.modal_pane())
        };
        let mut cursor = Some(self.window_record(window_slot).first_pane);
        while let Some(pane_slot) = cursor {
            let (pane_id, old_w, old_h, next) = {
                let pane = self.pane_record(pane_slot);
                (
                    pane.id,
                    pane.raw.width,
                    pane.raw.height,
                    pane.next_in_window,
                )
            };
            let st = self
                .window_layout(window_slot)
                .expect("layout-backed window has layout")
                .pane_state(PaneKey::new(pane_id.raw()))
                .expect("window pane exists in layout");
            let raw = PaneRect {
                x: st.rect.x,
                y: st.rect.y,
                width: st.rect.width,
                height: st.rect.height,
            };
            let pane = self.pane_record_mut(pane_slot);
            pane.raw = raw;
            pane.full = raw;
            pane.flags = pane
                .flags
                .difference(PaneFlags::FLOATING.union(PaneFlags::VISIBLE));
            if st.floating {
                pane.flags = pane.flags.union(PaneFlags::FLOATING);
            }
            if st.visible {
                pane.flags = pane.flags.union(PaneFlags::VISIBLE);
            }
            if old_w != raw.width || old_h != raw.height {
                any_resized = true;
                self.events.push(StateEvent::PaneResized {
                    window: window_id,
                    pane: pane_id,
                    old_width: old_w,
                    old_height: old_h,
                    width: raw.width,
                    height: raw.height,
                });
            }
            cursor = next;
        }
        let z_slots: Vec<PaneSlot> = z_keys
            .into_iter()
            .filter_map(|key| self.find_pane_slot_by_id(PaneId::new(key.raw())))
            .collect();
        let modal_slot =
            modal_key.and_then(|key| self.find_pane_slot_by_id(PaneId::new(key.raw())));
        let window = self.window_record_mut(window_slot);
        if z_slots.len() == window.pane_count as usize {
            window.z_order = z_slots;
        }
        window.modal_pane = modal_slot;
        any_resized
    }

    fn find_session_link_insertion(
        &self,
        session_slot: SessionSlot,
        index: u32,
    ) -> (Option<LinkSlot>, Option<LinkSlot>) {
        let link_index = &self.session_record(session_slot).link_index;
        if let Some(&(last_idx, last_slot)) = link_index.last()
            && last_idx < index
        {
            return (Some(last_slot), None);
        }
        let pos = link_index.partition_point(|&(idx, _)| idx <= index);
        let prev = pos.checked_sub(1).map(|i| link_index[i].1);
        let next = link_index.get(pos).map(|&(_, slot)| slot);
        (prev, next)
    }

    pub(crate) fn select_link(&mut self, session_slot: SessionSlot, link_slot: LinkSlot) {
        let current = self.session_record(session_slot).current_link;
        if current == link_slot {
            return;
        }
        let session_id = self.session_record(session_slot).id;
        let old_link = *self.link_record(current);
        let old_window = self.window_record(old_link.window).id;
        let old_window_name = self.push_window_name_bytes(old_link.window);
        let new_link = *self.link_record(link_slot);
        let new_window = self.window_record(new_link.window).id;
        let old_last = self
            .session_record(session_slot)
            .last_links
            .first()
            .map(|&slot| self.link_record(slot).index);
        let session = self.session_record_mut(session_slot);
        session
            .last_links
            .retain(|&entry| entry != link_slot && entry != current);
        session.last_links.insert(0, current);
        session.current_link = link_slot;
        self.events.push(StateEvent::SessionWindowChanged {
            session: session_id,
            old_index: old_link.index,
            old_window,
            old_window_name,
            new_index: new_link.index,
            new_window,
            old_last,
        });
    }

    pub(crate) fn kill_window_slot(
        &mut self,
        window_slot: WindowSlot,
        closed_panes: &mut Vec<PaneId>,
    ) {
        let count = self.window_record(window_slot).link_count as usize;
        let mut links = Vec::with_capacity(count);
        let mut cursor = self.window_record(window_slot).first_link;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            links.push((link.session, link.index, link_slot));
            cursor = link.next_in_window;
        }
        if links.len() > 1 {
            crate::small_sort::sort_unstable_by_key(&mut links, |&(session, index, _)| {
                (session.index(), index)
            });
        }
        for (session_slot, _, link_slot) in links {
            self.detach_link(session_slot, link_slot, closed_panes);
        }
        assert!(
            self.windows.get(window_slot.index()).is_none(),
            "killed window slot {} remained live",
            window_slot.index()
        );
    }

    pub(crate) fn detach_link(
        &mut self,
        session_slot: SessionSlot,
        link_slot: LinkSlot,
        closed_panes: &mut Vec<PaneId>,
    ) {
        let link = *self.link_record(link_slot);
        let destroying_session = self.session_record(session_slot).link_count == 1;
        if destroying_session {
            if self
                .marked
                .is_some_and(|mark| mark.link == link_slot || mark.session == session_slot)
            {
                self.set_marked_slot(None);
            }
            let session_id = self.session_record(session_slot).id;
            let session_name = self.push_session_name_bytes(session_slot);
            self.events.push(StateEvent::SessionClosed {
                session: session_id,
                name: session_name,
            });
            self.detach_clients_of_session(session_slot);
            self.remove_session_from_group(session_slot, true);
            self.push_window_unlinked(session_slot, link, true);
            self.unlink_from_session(session_slot, link_slot, link);
            self.unlink_from_window(link.window, link_slot, link);
            let _removed = self.links.remove(link_slot.index());
            self.session_order.retain(|&slot| slot != session_slot);
            let _removed = self.sessions.remove(session_slot.index());
        } else {
            if self.marked.is_some_and(|mark| mark.link == link_slot) {
                self.set_marked_slot(None);
            }
            if self.session_record(session_slot).current_link == link_slot {
                let replacement = self.fallback_link_in_session(session_slot, link_slot);
                self.select_link(session_slot, replacement);
            }
            self.push_window_unlinked(session_slot, link, false);
            self.unlink_from_session(session_slot, link_slot, link);
            self.unlink_from_window(link.window, link_slot, link);
            let _removed = self.links.remove(link_slot.index());
        }
        if self.window_record(link.window).link_count == 0 {
            self.destroy_window_slot(link.window, closed_panes);
        }
    }

    pub(crate) fn fallback_link_in_session(
        &self,
        session_slot: SessionSlot,
        removing: LinkSlot,
    ) -> LinkSlot {
        let session = self.session_record(session_slot);
        if let Some(&last) = session.last_links.iter().find(|&&entry| entry != removing) {
            return last;
        }
        let link = self.link_record(removing);
        if let Some(prev) = link.prev_in_session {
            return prev;
        }
        let mut tail = session.first_link.expect("session has remaining links");
        while let Some(next) = self.link_record(tail).next_in_session {
            tail = next;
        }
        if tail != removing {
            return tail;
        }
        link.next_in_session
            .expect("session with more than one link has a neighbour")
    }

    pub(crate) fn unlink_from_session(
        &mut self,
        session_slot: SessionSlot,
        link_slot: LinkSlot,
        link: LinkRecord,
    ) {
        match link.prev_in_session {
            Some(prev) => self.link_record_mut(prev).next_in_session = link.next_in_session,
            None => self.session_record_mut(session_slot).first_link = link.next_in_session,
        }
        if let Some(next) = link.next_in_session {
            self.link_record_mut(next).prev_in_session = link.prev_in_session;
        }
        let session = self.session_record_mut(session_slot);
        session.last_links.retain(|&entry| entry != link_slot);
        if let Ok(pos) = session
            .link_index
            .binary_search_by_key(&link.index, |&(idx, _)| idx)
        {
            session.link_index.remove(pos);
        }
        session.link_count = session
            .link_count
            .checked_sub(1)
            .expect("session link count cannot underflow");
    }

    pub(crate) fn unlink_from_window(
        &mut self,
        window_slot: WindowSlot,
        _link_slot: LinkSlot,
        link: LinkRecord,
    ) {
        match link.prev_in_window {
            Some(prev) => self.link_record_mut(prev).next_in_window = link.next_in_window,
            None => self.window_record_mut(window_slot).first_link = link.next_in_window,
        }
        if let Some(next) = link.next_in_window {
            self.link_record_mut(next).prev_in_window = link.prev_in_window;
        }
        let window = self.window_record_mut(window_slot);
        window.link_count = window
            .link_count
            .checked_sub(1)
            .expect("window link count cannot underflow");
    }

    fn destroy_window_slot(&mut self, window_slot: WindowSlot, closed_panes: &mut Vec<PaneId>) {
        if self.marked.is_some_and(|mark| mark.window == window_slot) {
            self.set_marked_slot(None);
        }
        let window_id = self.window_record(window_slot).id;
        let window_name = self.push_window_name_bytes(window_slot);
        let win = self.window_record(window_slot);
        let mut cursor = (win.pane_count > 0).then_some(win.first_pane);
        while let Some(pane_slot) = cursor {
            let pane = self.pane_record(pane_slot);
            let pane_id = pane.id;
            let next = pane.next_in_window;
            self.unregister_pane_slot(pane_id);
            let _removed = self.panes.remove(pane_slot.index());
            self.events.push(StateEvent::PaneClosed {
                window: window_id,
                pane: pane_id,
            });
            closed_panes.push(pane_id);
            cursor = next;
        }
        self.clear_window_layout(window_slot);
        self.unregister_window_slot(window_id);
        let _removed = self.windows.remove(window_slot.index());
        self.events.push(StateEvent::WindowClosed {
            window: window_id,
            name: window_name,
        });
    }

    fn partition_session_links(
        &self,
        session_slot: SessionSlot,
        target_window: WindowSlot,
    ) -> (Vec<WindowSlot>, u32) {
        let mut seen = vec![false; self.windows.capacity() as usize];
        let mut other_windows = Vec::new();
        let mut same_window_links = 0_u32;
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            let link = self.link_record(link_slot);
            if link.window == target_window {
                same_window_links += 1;
            } else {
                let idx = link.window.index() as usize;
                if !seen[idx] {
                    seen[idx] = true;
                    other_windows.push(link.window);
                }
            }
            cursor = link.next_in_session;
        }
        (other_windows, same_window_links)
    }

    fn collect_other_link_slots(
        &self,
        session_slot: SessionSlot,
        keep_link_slot: LinkSlot,
    ) -> Vec<LinkSlot> {
        let mut others = Vec::new();
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            if link_slot != keep_link_slot {
                others.push(link_slot);
            }
            cursor = self.link_record(link_slot).next_in_session;
        }
        others
    }

    fn first_free_window_index_in(
        &self,
        session_slot: SessionSlot,
        start: u32,
        end: u32,
    ) -> Option<u32> {
        let mut candidate = start;
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            let index = self.link_record(link_slot).index;
            if index < candidate {
                cursor = self.link_record(link_slot).next_in_session;
                continue;
            }
            if candidate < index {
                return (candidate <= end).then_some(candidate);
            }
            if candidate >= end {
                return None;
            }
            candidate += 1;
            cursor = self.link_record(link_slot).next_in_session;
        }
        (candidate <= end).then_some(candidate)
    }

    fn preview_shuffle_up_slot(
        &self,
        session_slot: SessionSlot,
        anchor_index: u32,
        before: bool,
    ) -> Option<ShuffleOutcome> {
        if anchor_index >= WINDOW_INDEX_MAX {
            return None;
        }
        let anchor_slot = self.find_link_in_session(session_slot, anchor_index)?;
        let start_idx = if before {
            anchor_index
        } else {
            anchor_index.checked_add(1)?
        };
        if start_idx >= WINDOW_INDEX_MAX {
            return None;
        }
        let mut cursor = if before {
            Some(anchor_slot)
        } else {
            self.link_record(anchor_slot).next_in_session
        };
        let mut expected = start_idx;
        while let Some(link_slot) = cursor {
            let idx = self.link_record(link_slot).index;
            if idx == expected {
                if expected >= WINDOW_INDEX_MAX {
                    return None;
                }
                expected += 1;
                cursor = self.link_record(link_slot).next_in_session;
            } else {
                break;
            }
        }
        if expected >= WINDOW_INDEX_MAX {
            return None;
        }
        Some(ShuffleOutcome {
            inserted_index: start_idx,
            gap_index: expected,
        })
    }

    fn check_window_and_pane_capacity(&self, needs_link: bool) -> Result<(), StateError> {
        if !self.windows.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Windows,
                max: self.limits.windows,
            });
        }
        if needs_link && !self.links.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Links,
                max: self.limits.links,
            });
        }
        if !self.panes.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Panes,
                max: self.limits.panes,
            });
        }
        Ok(())
    }

    fn replace_existing_link_slot(
        &mut self,
        session_slot: SessionSlot,
        old_link: LinkSlot,
        closed_panes: &mut Vec<PaneId>,
    ) -> (bool, bool) {
        let link = *self.link_record(old_link);
        let old_window_will_close = self.window_record(link.window).link_count == 1;
        let cleared_mark = self.marked.is_some_and(|mark| {
            mark.link == old_link || (old_window_will_close && mark.window == link.window)
        });
        if cleared_mark {
            self.set_marked_slot(None);
        }
        let was_current = self.session_record(session_slot).current_link == old_link;
        self.push_window_unlinked(session_slot, link, false);
        self.unlink_from_session(session_slot, old_link, link);
        self.unlink_from_window(link.window, old_link, link);
        let _removed = self.links.remove(old_link.index());
        if self.window_record(link.window).link_count == 0 {
            self.destroy_window_slot(link.window, closed_panes);
        }
        (was_current, cleared_mark)
    }

    fn select_link_and_clear_alerts(&mut self, session_slot: SessionSlot, link_slot: LinkSlot) {
        let window_slot = self.link_record(link_slot).window;
        self.select_link(session_slot, link_slot);
        self.clear_window_alerts_slot(window_slot);
    }

    fn clear_window_alerts_slot(&mut self, window_slot: WindowSlot) {
        let window_id = self.window_record(window_slot).id;
        self.window_record_mut(window_slot).alert_flags = LinkAlertFlags::NONE;
        let mut cursor = self.window_record(window_slot).first_link;
        while let Some(link_slot) = cursor {
            let link = self.link_record_mut(link_slot);
            link.alert_flags = LinkAlertFlags::NONE;
            cursor = link.next_in_window;
        }
        self.events
            .push(StateEvent::WindowAlertsCleared { window: window_id });
    }

    fn find_next_link_slot(&self, session_slot: SessionSlot, alert_only: bool) -> Option<LinkSlot> {
        let session = self.session_record(session_slot);
        let mut cursor = self.link_record(session.current_link).next_in_session;
        while let Some(link_slot) = cursor {
            if !alert_only || !self.link_record(link_slot).alert_flags.is_empty() {
                return Some(link_slot);
            }
            cursor = self.link_record(link_slot).next_in_session;
        }
        let mut wrap = session.first_link;
        while let Some(link_slot) = wrap {
            if !alert_only || !self.link_record(link_slot).alert_flags.is_empty() {
                return Some(link_slot);
            }
            wrap = self.link_record(link_slot).next_in_session;
        }
        None
    }

    fn find_previous_link_slot(
        &self,
        session_slot: SessionSlot,
        alert_only: bool,
    ) -> Option<LinkSlot> {
        let session = self.session_record(session_slot);
        let mut cursor = self.link_record(session.current_link).prev_in_session;
        while let Some(link_slot) = cursor {
            if !alert_only || !self.link_record(link_slot).alert_flags.is_empty() {
                return Some(link_slot);
            }
            cursor = self.link_record(link_slot).prev_in_session;
        }
        let mut tail = session.first_link?;
        while let Some(next) = self.link_record(tail).next_in_session {
            tail = next;
        }
        let mut wrap = Some(tail);
        while let Some(link_slot) = wrap {
            if !alert_only || !self.link_record(link_slot).alert_flags.is_empty() {
                return Some(link_slot);
            }
            wrap = self.link_record(link_slot).prev_in_session;
        }
        None
    }

    fn update_mark_after_link(
        &mut self,
        src_session: SessionSlot,
        src_link: LinkSlot,
        dst_session: SessionSlot,
        new_link: LinkSlot,
        is_move: bool,
    ) -> bool {
        let Some(mut mark) = self.marked else {
            return false;
        };
        if mark.link != src_link {
            return false;
        }
        if src_session == dst_session {
            mark.link = new_link;
            self.set_marked_slot(Some(mark));
            return false;
        }
        if is_move {
            mark.session = dst_session;
            mark.link = new_link;
            self.set_marked_slot(Some(mark));
            return true;
        }
        true
    }

    fn rebind_link_to_window(&mut self, link_slot: LinkSlot, window_slot: WindowSlot) {
        let next_in_window = self.window_record(window_slot).first_link;
        {
            let link = self.link_record_mut(link_slot);
            link.window = window_slot;
            link.prev_in_window = None;
            link.next_in_window = next_in_window;
        }
        if let Some(first) = next_in_window {
            self.link_record_mut(first).prev_in_window = Some(link_slot);
        }
        let window = self.window_record_mut(window_slot);
        window.first_link = Some(link_slot);
        window.link_count += 1;
    }

    fn update_mark_after_swap(
        &mut self,
        src_session: SessionSlot,
        src_link: LinkSlot,
        dst_session: SessionSlot,
        dst_link: LinkSlot,
    ) -> bool {
        let Some(mut mark) = self.marked else {
            return false;
        };
        if mark.link == src_link {
            mark.session = dst_session;
            mark.link = dst_link;
            self.set_marked_slot(Some(mark));
            return src_session != dst_session;
        }
        if mark.link == dst_link {
            mark.session = src_session;
            mark.link = src_link;
            self.set_marked_slot(Some(mark));
            return true;
        }
        false
    }

    fn detect_renumber_lastw_aliases(&self, session_slot: SessionSlot) -> (bool, bool) {
        let session = self.session_record(session_slot);
        let mut seen_windows: Vec<WindowSlot> = Vec::new();
        let mut double_link = false;
        let mut non_first_in_lastw = false;
        for &entry in &session.last_links {
            let win = self.link_record(entry).window;
            if seen_windows.contains(&win) {
                double_link = true;
            } else {
                seen_windows.push(win);
            }
            if self.find_first_link_for_window(session_slot, win) != Some(entry) {
                non_first_in_lastw = true;
            }
        }
        (double_link, non_first_in_lastw)
    }

    fn detach_all_session_links(
        &mut self,
        session_slot: SessionSlot,
        closed_panes: &mut Vec<PaneId>,
    ) {
        let mut cursor = self.session_record(session_slot).first_link;
        while let Some(link_slot) = cursor {
            let link = *self.link_record(link_slot);
            cursor = link.next_in_session;
            self.push_window_unlinked(session_slot, link, true);
            self.unlink_from_window(link.window, link_slot, link);
            let _removed = self.links.remove(link_slot.index());
            if self.window_record(link.window).link_count == 0 {
                self.destroy_window_slot(link.window, closed_panes);
            }
        }
        let session = self.session_record_mut(session_slot);
        session.first_link = None;
        session.link_count = 0;
        session.link_index.clear();
        session.last_links.clear();
    }
}

fn apply_pane_border_status_rect(
    rect: PaneRect,
    floating: bool,
    border_status: BorderStatus,
    window_height: u32,
) -> PaneRect {
    let mut y = rect.y;
    let mut height = rect.height;
    if !floating {
        let add_border = match border_status {
            BorderStatus::Off => false,
            BorderStatus::Top => y == 0,
            BorderStatus::Bottom => {
                let bottom = y.saturating_add(i32::try_from(height).unwrap_or(i32::MAX));
                bottom == i32::try_from(window_height).unwrap_or(i32::MAX)
            }
        };
        if add_border {
            if border_status == BorderStatus::Top {
                y = y.saturating_add(1);
            }
            if height > 1 {
                height -= 1;
            }
        }
    }
    PaneRect {
        x: rect.x,
        y,
        width: rect.width,
        height,
    }
}

pub(crate) fn session_is_better(
    candidate: &SessionRecord,
    best: &SessionRecord,
    prefer_unattached: bool,
) -> bool {
    if prefer_unattached && ((candidate.attached == 0) != (best.attached == 0)) {
        return candidate.attached == 0;
    }
    candidate.activity.is_newer_than(best.activity)
}

pub(crate) fn validate_window_index(index: u32) -> Result<(), StateError> {
    if index > WINDOW_INDEX_MAX {
        return Err(StateError::WindowIndexOutOfRange {
            index,
            max: WINDOW_INDEX_MAX,
        });
    }
    Ok(())
}

pub(crate) fn validate_name_len(kind: &'static str, name: &[u8]) -> Result<(), StateError> {
    if name.len() > NAME_BYTES_MAX {
        return Err(StateError::NameTooLong {
            kind,
            len: name.len(),
            max: NAME_BYTES_MAX,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_limits() -> Limits {
        Limits {
            sessions: 2,
            windows: 2,
            links: 3,
            panes: 3,
            panes_per_window: 2,
            queue_depth: 8,
        }
    }

    #[test]
    fn enforces_capacity_without_mutating_state() {
        let mut state = State::try_new(small_limits()).unwrap();
        let s0 = state.allocate_session_id().unwrap();
        let w0 = state.allocate_window_id().unwrap();
        let p0 = state.allocate_pane_id().unwrap();
        state
            .commit_new_session(NewSessionSpec {
                id: s0,
                name: b"a".to_vec(),
                window_id: w0,
                window_name: b"main".to_vec(),
                pane_id: p0,
                pid: 1000,
                width: 80,
                height: 24,
                now_ms: 1,
            })
            .unwrap();
        state.check_invariants().unwrap();

        let s1 = state.allocate_session_id().unwrap();
        let w1 = state.allocate_window_id().unwrap();
        let p1 = state.allocate_pane_id().unwrap();
        state
            .commit_new_session(NewSessionSpec {
                id: s1,
                name: b"b".to_vec(),
                window_id: w1,
                window_name: b"main".to_vec(),
                pane_id: p1,
                pid: 1001,
                width: 80,
                height: 24,
                now_ms: 2,
            })
            .unwrap();
        state.check_invariants().unwrap();

        assert_eq!(
            state.check_new_session_capacity(),
            Err(StateError::CapacityExceeded {
                kind: CapacityKind::Sessions,
                max: 2,
            })
        );
        assert_eq!(state.session_count(), 2);
        state.check_invariants().unwrap();
    }

    fn session_spec(
        id: SessionId,
        name: &[u8],
        window_id: WindowId,
        pane_id: PaneId,
        pid: u32,
        now_ms: u64,
    ) -> NewSessionSpec {
        NewSessionSpec {
            id,
            name: name.to_vec(),
            window_id,
            window_name: b"main".to_vec(),
            pane_id,
            pid,
            width: 80,
            height: 24,
            now_ms,
        }
    }

    #[test]
    fn rejects_duplicate_and_unallocated_commit_ids() {
        let mut state = State::try_new(small_limits()).unwrap();
        let s0 = state.allocate_session_id().unwrap();
        let w0 = state.allocate_window_id().unwrap();
        let p0 = state.allocate_pane_id().unwrap();
        state
            .commit_new_session(session_spec(s0, b"a", w0, p0, 1000, 1))
            .unwrap();

        let w1 = state.allocate_window_id().unwrap();
        let p1 = state.allocate_pane_id().unwrap();
        assert_eq!(
            state.commit_new_session(session_spec(s0, b"b", w1, p1, 1001, 2)),
            Err(StateError::DuplicateSessionId { id: s0 })
        );
        assert_eq!(state.session_count(), 1);
        assert!(state.session_by_name(b"b").is_none());
        assert_eq!(
            state.commit_new_window(NewWindowSpec {
                session: s0,
                index: 1,
                window_id: w0,
                window_name: b"dup".to_vec(),
                pane_id: p1,
                pid: 1002,
                width: 80,
                height: 24,
                detach: DetachMode::Detached,
            }),
            Err(StateError::DuplicateWindowId { id: w0 })
        );
        assert_eq!(
            state.commit_split_pane(SplitPaneSpec {
                window: w0,
                target_pane: p0,
                axis: SplitAxis::TopBottom,
                new_pane: p0,
                pid: 1003,
                detach: DetachMode::Detached,
            }),
            Err(StateError::DuplicatePaneId { id: p0 })
        );

        let mut closed = Vec::new();
        state.kill_window(w0, &mut closed).unwrap();
        assert_eq!(closed, vec![p0]);
        assert_eq!(
            state.commit_new_session(session_spec(s0, b"reused", w1, p1, 1004, 3)),
            Err(StateError::InvalidSessionId { id: s0 })
        );
        state.check_invariants().unwrap();
    }

    #[test]
    fn rejects_out_of_range_link_index_and_checks_invariants() {
        let mut state = State::try_new(small_limits()).unwrap();
        let s0 = state.allocate_session_id().unwrap();
        let w0 = state.allocate_window_id().unwrap();
        let p0 = state.allocate_pane_id().unwrap();
        state
            .commit_new_session(session_spec(s0, b"a", w0, p0, 1000, 1))
            .unwrap();

        let bad_index = WINDOW_INDEX_MAX + 1;
        let w1 = state.allocate_window_id().unwrap();
        let p1 = state.allocate_pane_id().unwrap();
        assert_eq!(
            state.commit_new_window(NewWindowSpec {
                session: s0,
                index: bad_index,
                window_id: w1,
                window_name: b"bad".to_vec(),
                pane_id: p1,
                pid: 1001,
                width: 80,
                height: 24,
                detach: DetachMode::Detached,
            }),
            Err(StateError::WindowIndexOutOfRange {
                index: bad_index,
                max: WINDOW_INDEX_MAX,
            })
        );
        assert_eq!(
            state.link_window(s0, 0, s0, bad_index, DetachMode::Detached),
            Err(StateError::WindowIndexOutOfRange {
                index: bad_index,
                max: WINDOW_INDEX_MAX,
            })
        );
        state.check_invariants().unwrap();

        let session_slot = state.find_session_slot_by_id(s0).unwrap();
        let link_slot = state.session_record(session_slot).current_link;
        state.link_record_mut(link_slot).index = bad_index;
        assert_eq!(
            state.check_invariants(),
            Err(crate::InvariantError::LinkIndexOutOfRange {
                session: s0,
                index: bad_index,
                max: WINDOW_INDEX_MAX,
            })
        );
        state.link_record_mut(link_slot).index = 0;

        state
            .session_record_mut(session_slot)
            .last_links
            .push(link_slot);
        assert_eq!(
            state.check_invariants(),
            Err(crate::InvariantError::SessionLastLinkContainsCurrent { session: s0 })
        );
    }

    #[test]
    fn invariants_reject_invalid_sizes_and_unequal_group_links() {
        let mut state = State::try_new(small_limits()).unwrap();
        let s0 = state.allocate_session_id().unwrap();
        let w0 = state.allocate_window_id().unwrap();
        let p0 = state.allocate_pane_id().unwrap();
        state
            .commit_new_session(session_spec(s0, b"a", w0, p0, 1000, 1))
            .unwrap();
        let s1 = state.allocate_session_id().unwrap();
        let w1 = state.allocate_window_id().unwrap();
        let p1 = state.allocate_pane_id().unwrap();
        state
            .commit_new_session(session_spec(s1, b"b", w1, p1, 1001, 2))
            .unwrap();
        state.add_session_to_group(b"grp", s0).unwrap();
        state.add_session_to_group(b"grp", s1).unwrap();
        state.check_invariants().unwrap();

        let window_slot = state.find_window_slot_by_id(w0).unwrap();
        state.window_record_mut(window_slot).width = crate::WINDOW_SIZE_MAX + 1;
        assert_eq!(
            state.check_invariants(),
            Err(crate::InvariantError::WindowSizeInvalid {
                window: w0,
                width: crate::WINDOW_SIZE_MAX + 1,
                height: 24,
            })
        );
        state.window_record_mut(window_slot).width = 80;

        let pane_slot = state.find_pane_slot_by_id(p0).unwrap();
        state.pane_record_mut(pane_slot).raw.width = crate::WINDOW_SIZE_MAX + 1;
        assert_eq!(
            state.check_invariants(),
            Err(crate::InvariantError::PaneSizeInvalid {
                window: w0,
                pane: p0,
                width: crate::WINDOW_SIZE_MAX + 1,
                height: 24,
            })
        );
        state.pane_record_mut(pane_slot).raw.width = 80;

        state.pane_record_mut(pane_slot).full.height = 0;
        assert_eq!(
            state.check_invariants(),
            Err(crate::InvariantError::PaneSizeInvalid {
                window: w0,
                pane: p0,
                width: 80,
                height: 0,
            })
        );
        state.pane_record_mut(pane_slot).full.height = 24;

        let s1_slot = state.find_session_slot_by_id(s1).unwrap();
        let s1_link = state.session_record(s1_slot).first_link.unwrap();
        state.link_record_mut(s1_link).index = 5;
        assert_eq!(
            state.check_invariants(),
            Err(crate::InvariantError::SessionGroupLinksMismatch {
                name: b"grp".to_vec(),
            })
        );
    }
}
