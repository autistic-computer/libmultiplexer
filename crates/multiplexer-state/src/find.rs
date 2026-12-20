//! tmux target resolution over [`State`].
//!
//! Parses tmux's `session:window.pane` target syntax, including sigil ids
//! (`$0`, `@0`, `%0`), exact `=` prefixes, prefix and glob matching, relative
//! offsets (`+N`, `-N`), special tokens (`!`, `^`, `$`, `@`/`{active}`/
//! `{current}`, `~`/`{marked}`, `=`/`{mouse}`) and pane positions and
//! directions. Use [`resolve`] or [`resolve_with_mouse`] when you have client
//! context, flags or mouse coordinates, or [`resolve_target`] for a plain
//! `Result`.
//!
//! [`State`]: crate::State

mod geometry;
mod lookup;

use std::{error::Error, fmt};

use multiplexer_text::glob::{MATCH_STEPS_MAX, MatchError};

use crate::{
    ids::{ClientId, PaneId, SessionId, WindowId},
    state::{LinkRef, State},
};

pub use geometry::{Direction, resolve_neighbor, resolve_position};
pub(crate) use geometry::{Reach, is_adjacent};

/// Maximum glob-matching steps shared across all candidates in one lookup.
///
/// Exceeding this budget returns [`FindLimitError::GlobStepLimit`].
pub const GLOB_STEPS_MAX: u32 = MATCH_STEPS_MAX;

const _: () = assert!(GLOB_STEPS_MAX == 1_000_000);

/// Level of the multiplexer hierarchy a bare target names first.
///
/// Targets without `:`, `.`, `$`, `@` or `%` start lookup at this level and
/// fall back outward (`Pane` to `Window` to `Session`) unless the syntax fixes
/// a narrower part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FindType {
    Session,
    Window,
    Pane,
}

/// Bitflags controlling target lookup, matching and error reporting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct FindFlags(u32);

impl FindFlags {
    pub const NONE: Self = Self(0);
    /// Prefer unattached sessions when picking a default session.
    pub const PREFER_UNATTACHED: Self = Self(1 << 0);
    /// Suppress error reporting (`reported = false` on failure).
    pub const QUIET: Self = Self(1 << 1);
    /// Allow a numeric or offset window index that has no existing link.
    pub const WINDOW_INDEX: Self = Self(1 << 2);
    /// Fall back to the marked pane before the context or client default.
    pub const DEFAULT_MARKED: Self = Self(1 << 3);
    /// Match session names only by exact bytes, skipping prefix and glob.
    pub const EXACT_SESSION: Self = Self(1 << 4);
    /// Match window names only by exact bytes, skipping tokens, prefix and
    /// glob.
    pub const EXACT_WINDOW: Self = Self(1 << 5);
    /// Suppress error reporting and drop foreign panes from partial failure
    /// state.
    pub const CANFAIL: Self = Self(1 << 6);

    /// Builds flags from raw bits, clearing any bits above `0x7f`.
    pub const fn from_bits_truncate(bits: u32) -> Self {
        Self(bits & 0x7f)
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns `true` if [`Self::QUIET`] or [`Self::CANFAIL`] is set.
    pub const fn is_silent(self) -> bool {
        self.contains(Self::QUIET) || self.contains(Self::CANFAIL)
    }
}

/// Resolved session, window link, window, pane and window index.
///
/// Failed lookups may return a partially filled `FindState` with `None` in
/// unresolved slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FindState {
    pub session: Option<SessionId>,
    pub link: Option<LinkRef>,
    pub window: Option<WindowId>,
    pub pane: Option<PaneId>,
    /// Resolved window index, or `-1` when no index was selected.
    pub index: i32,
}

impl FindState {
    pub const fn empty() -> Self {
        Self {
            session: None,
            link: None,
            window: None,
            pane: None,
            index: -1,
        }
    }

    /// Returns `true` when all four target fields are `None`, ignoring `index`.
    pub const fn is_empty(&self) -> bool {
        self.session.is_none()
            && self.link.is_none()
            && self.window.is_none()
            && self.pane.is_none()
    }
}

/// Target ids captured from a mouse event for `=` and `{mouse}` lookups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MouseTarget {
    pub session: Option<SessionId>,
    pub window: Option<WindowId>,
    pub pane: Option<PaneId>,
}

/// Caller context used when a target omits session, window or pane parts.
///
/// Current-target selection tries, in order: the marked pane when
/// [`FindFlags::DEFAULT_MARKED`] is set, `current` if [`valid_state`] accepts
/// it, and [`from_caller`] for `client` and `caller_pane`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FindContext {
    pub client: Option<ClientId>,
    /// Prior resolved target to reuse when still valid in [`State`].
    ///
    /// [`State`]: crate::State
    pub current: FindState,
    /// Pane a caller that is not a client runs in, read from its `TMUX_PANE`
    /// with [`pane_id_from_text`].
    ///
    /// Used only when `client` names no client in [`State`].
    ///
    /// [`State`]: crate::State
    pub caller_pane: Option<PaneId>,
}

impl FindContext {
    pub const fn empty() -> Self {
        Self {
            client: None,
            current: FindState::empty(),
            caller_pane: None,
        }
    }

    pub const fn from_client(client: Option<ClientId>) -> Self {
        Self {
            client,
            current: FindState::empty(),
            caller_pane: None,
        }
    }
}

/// Behavioral difference from tmux applied during a lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FindFix {
    /// Filled the attached session for `@`, `{active}` or `{current}` instead
    /// of leaving the session unset.
    ActiveSessionUnset,
    /// Identifier for avoiding tmux's server exit on a session-level `@`
    /// lookup; [`resolve`] records [`Self::ActiveSessionUnset`] for both.
    ActiveServerExit,
    /// Cleared a pane from another window or session on a failed
    /// [`FindFlags::CANFAIL`] lookup.
    CanFailPartialState,
}

impl FindFix {
    const COUNT: usize = 3;

    /// Returns the stable identifier string for this difference.
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::ActiveSessionUnset => "find.active-session-unset",
            Self::ActiveServerExit => "find.active-server-exit",
            Self::CanFailPartialState => "find.canfail-partial-state",
        }
    }
}

const _: () = {
    const fn slot(fix: FindFix) -> usize {
        match fix {
            FindFix::ActiveSessionUnset => 0,
            FindFix::ActiveServerExit => 1,
            FindFix::CanFailPartialState => 2,
        }
    }
    assert!(slot(FindFix::ActiveSessionUnset) < FindFix::COUNT);
    assert!(slot(FindFix::ActiveServerExit) < FindFix::COUNT);
    assert!(slot(FindFix::CanFailPartialState) < FindFix::COUNT);
};

/// Deduplicated list of [`FindFix`] entries recorded during one lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindFixes {
    items: [FindFix; FindFix::COUNT],
    len: u8,
}

impl FindFixes {
    pub const fn empty() -> Self {
        Self {
            items: [FindFix::ActiveSessionUnset; FindFix::COUNT],
            len: 0,
        }
    }

    /// Appends `fix` if it is not already recorded.
    pub fn push(&mut self, fix: FindFix) {
        if self.as_slice().contains(&fix) {
            return;
        }
        let idx = usize::from(self.len);
        assert!(idx < self.items.len(), "find fixes cannot exceed variants");
        self.items[idx] = fix;
        self.len += 1;
    }

    pub fn as_slice(&self) -> &[FindFix] {
        &self.items[..usize::from(self.len)]
    }

    pub const fn len(&self) -> usize {
        self.len as usize
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Reason a lookup outcome is [`FindOutcome::NotCovered`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NotCoveredReason {
    /// Mouse targets are not handled by this lookup path.
    ///
    /// [`resolve`] and [`resolve_with_mouse`] currently handle mouse targets
    /// directly and do not produce this variant.
    MouseTarget,
}

impl NotCoveredReason {
    /// Returns the human-readable reason text.
    pub const fn message(self) -> &'static str {
        match self {
            Self::MouseTarget => "mouse target is not covered",
        }
    }
}

/// Outcome of [`resolve`] or [`resolve_with_mouse`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindOutcome {
    /// Lookup matched a target.
    Found(FindState),
    /// Lookup failed with tmux error bytes and any partial state.
    Failed {
        message: Vec<u8>,
        /// `false` when [`FindFlags::QUIET`] or [`FindFlags::CANFAIL`]
        /// suppressed error reporting.
        reported: bool,
        state: FindState,
    },
    /// The selected current [`FindState`] was not valid in [`State`].
    ///
    /// [`State`]: crate::State
    Fatal,
    /// Target form is not handled by this lookup path.
    NotCovered(NotCoveredReason),
}

/// Result of a target lookup paired with any [`FindFix`] applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindResolution {
    pub outcome: FindOutcome,
    pub fixes: FindFixes,
}

/// Error returned when target resolution exceeds its work budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FindLimitError {
    /// Glob matching across candidate names exceeded `max` steps.
    GlobStepLimit { max: u32 },
}

impl FindLimitError {
    pub(crate) const fn from_match_error(error: MatchError) -> Self {
        match error {
            MatchError::StepLimit { max } => Self::GlobStepLimit { max },
        }
    }
}

impl fmt::Display for FindLimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GlobStepLimit { max } => write!(f, "glob match exceeded {max} steps"),
        }
    }
}

impl Error for FindLimitError {}

/// Resolve `target` against `state` with no mouse target.
///
/// An empty or `None` target resolves to the current target from `context` (or
/// the marked pane when [`FindFlags::DEFAULT_MARKED`] is set). A leading `=` on
/// the session or window part forces exact name matching; otherwise session and
/// window names try exact, unique prefix and unique glob matches, sharing one
/// [`GLOB_STEPS_MAX`] budget across the whole lookup. Use
/// [`resolve_with_mouse`] when `=` or `{mouse}` targets need mouse coordinates.
///
/// # Example
///
/// ```
/// use multiplexer_state::find::{
///     FindContext, FindFlags, FindOutcome, FindState, FindType, resolve,
/// };
/// # use multiplexer_state::{
/// #     DetachMode, Limits, LinkRef, NewSessionSpec, NewWindowSpec, State,
/// # };
/// # let mut state = State::try_new(Limits {
/// #     sessions: 4,
/// #     windows: 4,
/// #     links: 4,
/// #     panes: 4,
/// #     panes_per_window: 4,
/// #     queue_depth: 4,
/// # })?;
/// # let sid = state.allocate_session_id()?;
/// # let w0 = state.allocate_window_id()?;
/// # let p0 = state.allocate_pane_id()?;
/// # state.commit_new_session(NewSessionSpec {
/// #     id: sid,
/// #     name: b"work".to_vec(),
/// #     window_id: w0,
/// #     window_name: b"shell".to_vec(),
/// #     pane_id: p0,
/// #     pid: 1,
/// #     width: 80,
/// #     height: 24,
/// #     now_ms: 1,
/// # })?;
/// # let w1 = state.allocate_window_id()?;
/// # let p1 = state.allocate_pane_id()?;
/// # state.commit_new_window(NewWindowSpec {
/// #     session: sid,
/// #     index: 1,
/// #     window_id: w1,
/// #     window_name: b"edit".to_vec(),
/// #     pane_id: p1,
/// #     pid: 2,
/// #     width: 80,
/// #     height: 24,
/// #     detach: DetachMode::Detached,
/// # })?;
///
/// let res = resolve(
///     &state,
///     &FindContext::empty(),
///     Some(b"work:ed"),
///     FindType::Window,
///     FindFlags::NONE,
/// )?;
/// assert_eq!(
///     res.outcome,
///     FindOutcome::Found(FindState {
///         session: Some(sid),
///         link: Some(LinkRef {
///             session: sid,
///             index: 1,
///         }),
///         window: Some(w1),
///         pane: Some(p1),
///         index: 1,
///     }),
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// Returns [`FindLimitError::GlobStepLimit`] if glob matching exceeds
/// [`GLOB_STEPS_MAX`] steps.
pub fn resolve(
    state: &State,
    context: &FindContext,
    target: Option<&[u8]>,
    find_type: FindType,
    flags: FindFlags,
) -> Result<FindResolution, FindLimitError> {
    lookup::resolve_impl(state, context, None, target, find_type, flags)
}

/// Same as [`resolve`], supplying `mouse` for `=` and `{mouse}` targets.
///
/// For [`FindType::Pane`], resolves `mouse.pane` when present and not blocked
/// by a different modal pane, falling back to the mouse window's active pane.
/// For [`FindType::Window`] and [`FindType::Session`], picks the mouse window's
/// active pane (or the session's current window if `mouse.window` is `None`).
///
/// # Errors
///
/// Returns [`FindLimitError::GlobStepLimit`] if glob matching exceeds
/// [`GLOB_STEPS_MAX`] steps.
pub fn resolve_with_mouse(
    state: &State,
    context: &FindContext,
    mouse: Option<MouseTarget>,
    target: Option<&[u8]>,
    find_type: FindType,
    flags: FindFlags,
) -> Result<FindResolution, FindLimitError> {
    lookup::resolve_impl(state, context, mouse, target, find_type, flags)
}

/// Resolve a [`MouseTarget`] directly to a pane-level [`FindState`].
///
/// Requires a live `mouse.session`. Defaults `mouse.window` to that session's
/// current window and `mouse.pane` to that window's active pane. Returns `None`
/// if any id is missing, the window is not linked into the session, or a
/// different modal pane is open in that window.
pub fn resolve_from_mouse(state: &State, mouse: MouseTarget) -> Option<FindState> {
    lookup::resolve_from_mouse(state, mouse)
}

/// Check that every id and link in `fs` exists and agrees in `state`.
///
/// Returns `true` only when `session`, `link`, `window` and `pane` are all
/// `Some`, `link` belongs to `session` and points at `window`, and `pane` lives
/// in `window`.
pub fn valid_state(state: &State, fs: &FindState) -> bool {
    lookup::valid_state(state, fs)
}

/// Find an attached client by name or tty, or pick the current client.
///
/// When `target` is `Some`, strips a trailing `:` and matches attached clients
/// by exact client name, full tty path or tty without a `/dev/` prefix. When
/// `target` is `None`, returns `context.client` if attached, else the most
/// recently active client on the session owning the pane matching
/// `context.client`'s tty or `TMUX_PANE` (or `context.caller_pane` when
/// `context.client` names no client), else the most active client on the best
/// session.
pub fn find_client(
    state: &State,
    context: &FindContext,
    target: Option<&[u8]>,
) -> Option<ClientId> {
    lookup::find_client(state, context, target)
}

/// Build the default [`FindState`] for `client`, or for the best session.
///
/// If `client` is attached, returns its session's current window and active
/// pane with `index = -1`. Otherwise checks whether `client` runs inside a pane
/// (by matching tty or `TMUX_PANE`) and picks the best session linked to that
/// window, falling back to the best session overall while honoring
/// [`FindFlags::PREFER_UNATTACHED`].
pub fn from_client(state: &State, client: Option<ClientId>, flags: FindFlags) -> Option<FindState> {
    lookup::from_client(state, client, flags)
}

/// Same as [`from_client`], with `caller_pane` standing in for the pane a
/// caller that is not a client runs in.
///
/// When `client` names no client and `caller_pane` names a pane, picks the
/// best session linked to that pane's window and returns the session's
/// current window and active pane, which need not be `caller_pane` itself.
/// When the pane does not exist, falls back to the best session.
pub fn from_caller(
    state: &State,
    client: Option<ClientId>,
    caller_pane: Option<PaneId>,
    flags: FindFlags,
) -> Option<FindState> {
    lookup::from_caller(state, client, caller_pane, flags)
}

/// Read a pane id written as `%N`, the way tmux reads `TMUX_PANE`.
///
/// Spaces before the number and a sign are accepted, as tmux's number parser
/// accepts them. Anything else, or a number outside `0..=u32::MAX`, gives
/// `None`.
///
/// # Examples
///
/// ```
/// use multiplexer_state::{PaneId, find::pane_id_from_text};
///
/// assert_eq!(pane_id_from_text(b"%7"), Some(PaneId::new(7)));
/// assert_eq!(pane_id_from_text(b"% 7"), Some(PaneId::new(7)));
/// assert_eq!(pane_id_from_text(b"7"), None);
/// assert_eq!(pane_id_from_text(b"%7x"), None);
/// ```
pub fn pane_id_from_text(text: &[u8]) -> Option<PaneId> {
    lookup::pane_id_from_text(text)
}

/// Build a [`FindState`] for `window` using the best session linked to it.
///
/// Picks the window's active pane and its best link in the chosen session.
pub fn from_window(state: &State, window: WindowId) -> Option<FindState> {
    lookup::from_window(state, window)
}

/// Target granularity accepted by [`resolve_target`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    Session,
    Window,
    /// Window lookup that also accepts a vacant numeric or offset index.
    WindowIndex,
    Pane,
}

/// Whether [`resolve_target`] returns partial state on a suppressed failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanFail {
    No,
    Yes,
}

/// Simplified target ids returned by [`resolve_target`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub session: Option<SessionId>,
    pub window_index: Option<u32>,
    pub window: Option<WindowId>,
    pub pane: Option<PaneId>,
}

impl ResolvedTarget {
    pub const fn empty() -> Self {
        Self {
            session: None,
            window_index: None,
            window: None,
            pane: None,
        }
    }

    fn from_find_state(fs: FindState, kind: TargetKind) -> Self {
        let window_index = match kind {
            TargetKind::WindowIndex => u32::try_from(fs.index).ok(),
            TargetKind::Session | TargetKind::Window | TargetKind::Pane => {
                fs.link.map(|link| link.index)
            }
        };
        Self {
            session: fs.session,
            window_index,
            window: fs.window,
            pane: fs.pane,
        }
    }
}

/// Error returned by [`resolve_target`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindError {
    /// tmux-formatted error bytes, including glob step limits and fatal state.
    Tmux(Vec<u8>),
    /// Target form is not built for this lookup path.
    NotBuilt(&'static str),
}

impl fmt::Display for FindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tmux(message) => f.write_str(&String::from_utf8_lossy(message)),
            Self::NotBuilt(reason) => f.write_str(reason),
        }
    }
}

impl Error for FindError {}

/// Resolve `raw` with an empty [`FindContext`] into a [`ResolvedTarget`].
///
/// Wraps [`resolve`] for callers that do not track a client or prior target.
/// With [`CanFail::Yes`], sets [`FindFlags::CANFAIL`] and returns the partial
/// [`ResolvedTarget`] whenever error reporting was suppressed.
///
/// ```
/// use multiplexer_state::find::{
///     CanFail, ResolvedTarget, TargetKind, resolve_target,
/// };
/// # use multiplexer_state::{Limits, NewSessionSpec, State};
/// # let mut state = State::try_new(Limits {
/// #     sessions: 4,
/// #     windows: 4,
/// #     links: 4,
/// #     panes: 4,
/// #     panes_per_window: 4,
/// #     queue_depth: 4,
/// # })?;
/// # let sid = state.allocate_session_id()?;
/// # let wid = state.allocate_window_id()?;
/// # let pid = state.allocate_pane_id()?;
/// # state.commit_new_session(NewSessionSpec {
/// #     id: sid,
/// #     name: b"work".to_vec(),
/// #     window_id: wid,
/// #     window_name: b"edit".to_vec(),
/// #     pane_id: pid,
/// #     pid: 1,
/// #     width: 80,
/// #     height: 24,
/// #     now_ms: 1,
/// # })?;
///
/// let slot = resolve_target(
///     &state,
///     Some(b"work:5"),
///     TargetKind::WindowIndex,
///     CanFail::No,
/// )?;
/// assert_eq!(
///     slot,
///     ResolvedTarget {
///         session: Some(sid),
///         window_index: Some(5),
///         window: Some(wid),
///         pane: None,
///     },
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// Returns [`FindError::Tmux`] when the lookup fails with a reported error or
/// hits [`GLOB_STEPS_MAX`], or [`FindError::NotBuilt`] if the lookup reports
/// [`FindOutcome::NotCovered`].
pub fn resolve_target(
    state: &State,
    raw: Option<&[u8]>,
    kind: TargetKind,
    can_fail: CanFail,
) -> Result<ResolvedTarget, FindError> {
    let (find_type, mut flags) = match kind {
        TargetKind::Session => (FindType::Session, FindFlags::NONE),
        TargetKind::Window => (FindType::Window, FindFlags::NONE),
        TargetKind::WindowIndex => (FindType::Window, FindFlags::WINDOW_INDEX),
        TargetKind::Pane => (FindType::Pane, FindFlags::NONE),
    };
    if can_fail == CanFail::Yes {
        flags = flags.union(FindFlags::CANFAIL);
    }
    let resolution = resolve(state, &FindContext::empty(), raw, find_type, flags)
        .map_err(|error| FindError::Tmux(error.to_string().into_bytes()))?;
    match resolution.outcome {
        FindOutcome::Found(fs) => Ok(ResolvedTarget::from_find_state(fs, kind)),
        FindOutcome::Failed {
            message,
            reported,
            state: partial,
        } => {
            if can_fail == CanFail::Yes && !reported {
                Ok(ResolvedTarget::from_find_state(partial, kind))
            } else {
                Err(FindError::Tmux(message))
            }
        }
        FindOutcome::NotCovered(reason) => Err(FindError::NotBuilt(reason.message())),
        FindOutcome::Fatal => Err(FindError::Tmux(b"invalid current find state".to_vec())),
    }
}
