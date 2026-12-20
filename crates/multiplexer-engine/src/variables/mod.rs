pub(crate) mod buffer;
pub(crate) mod client;
pub(crate) mod key;
pub(crate) mod pane;
pub(crate) mod server;
pub(crate) mod session;
pub(crate) mod window;

use std::cell::Cell;

use multiplexer_format::NeededFact;
use multiplexer_options::OptionStore;
use multiplexer_state::{
    ClientId, PaneId, SessionId, State, WindowId, buffers, environment, find::FindState, keys,
};

use crate::{
    io::{MouseFactScreen, PaneFactAnswer, PaneFactQuery, ResolvedFactValue},
    modes::MouseEventData,
    stores::{ClientMeta, HostInfo, PaneMeta},
};

pub use key::KeyFormatContext;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FormatKind {
    #[default]
    Unknown,
    Session,
    Window,
    Pane,
}

/// Objects and context bound during a `#{...}` format expansion.
///
/// Pass to [`Engine::expand_format_into`] or [`expand_format_with_facts`].
/// Start from [`FormatTarget::empty`], [`FormatTarget::from_defaults`] or
/// [`FormatTarget::from_find_state`], then refine with the `with_*` builders.
///
/// [`Engine::expand_format_into`]: crate::Engine::expand_format_into
/// [`expand_format_with_facts`]: crate::Engine::expand_format_with_facts
///
/// # Example
///
/// ```
/// use multiplexer_engine::{Engine, FormatTarget};
/// use multiplexer_state::Limits;
///
/// # let limits = Limits {
/// #     sessions: 4,
/// #     windows: 8,
/// #     links: 8,
/// #     panes: 16,
/// #     panes_per_window: 8,
/// #     queue_depth: 16,
/// # };
/// let engine = Engine::try_new(limits)?;
/// let target = FormatTarget::empty().with_line(Some(4));
/// let mut out = Vec::new();
/// engine.expand_format_into(0, b"line=#{line}", target, &mut out)?;
/// assert_eq!(out, b"line=4");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatTarget<'a> {
    pub session: Option<SessionId>,
    pub window_index: Option<u32>,
    pub window: Option<WindowId>,
    pub pane: Option<PaneId>,
    pub client: Option<ClientId>,
    /// Paste buffer name for `#{buffer_*}` variables.
    pub buffer: Option<&'a [u8]>,
    /// Key table name for `#{key_table}` when `key` is `None`.
    pub key_table: Option<&'a [u8]>,
    /// Key-binding row context for `list-keys -F` variables.
    pub key: Option<KeyFormatContext<'a>>,
    /// Primary object kind for `#{session_format}`, `#{window_format}` and
    /// `#{pane_format}`.
    pub kind: FormatKind,
    /// Client whose control-mode flags govern layout formatting for this row.
    pub creator: Option<ClientId>,
    /// Supplies unattached CLI fallback values when `client` is `None`.
    pub unattached_client: bool,
    /// Zero-based row number exposed as `#{line}` in list and chooser formats.
    pub line: Option<u32>,
    /// Extra `(name, value)` pairs checked before built-in variables, capped
    /// at [`LOOKUP_EXTRA_FORMATS_MAX`].
    ///
    /// [`LOOKUP_EXTRA_FORMATS_MAX`]: crate::LOOKUP_EXTRA_FORMATS_MAX
    pub extra_formats: &'a [(Vec<u8>, Vec<u8>)],
}

impl<'a> FormatTarget<'a> {
    /// Returns a target with every field unset.
    pub const fn empty() -> Self {
        Self {
            session: None,
            window_index: None,
            window: None,
            pane: None,
            client: None,
            buffer: None,
            key_table: None,
            key: None,
            kind: FormatKind::Unknown,
            creator: None,
            unattached_client: false,
            line: None,
            extra_formats: &[],
        }
    }

    /// Builds a target from explicit ids and fills missing lower levels from
    /// `state`.
    ///
    /// Sets `kind` to the most specific id supplied (`pane`, then
    /// `window_index`, then `session`), resolves the session's current window
    /// when `window_index` is `None`, and resolves the window's active pane
    /// when `pane` is `None`.
    pub fn from_defaults(
        state: &State,
        session: Option<SessionId>,
        window_index: Option<u32>,
        pane: Option<PaneId>,
    ) -> Self {
        let kind = if pane.is_some() {
            FormatKind::Pane
        } else if window_index.is_some() {
            FormatKind::Window
        } else if session.is_some() {
            FormatKind::Session
        } else {
            FormatKind::Unknown
        };
        let resolved_index = window_index
            .or_else(|| session.and_then(|id| state.session(id).map(|s| s.current_window_index)));
        let resolved_window = session
            .zip(resolved_index)
            .and_then(|(sid, idx)| state.window_link(sid, idx).map(|link| link.window))
            .or_else(|| pane.and_then(|pid| state.pane(pid).map(|p| p.window)));
        let resolved_pane = pane.or_else(|| {
            resolved_window.and_then(|wid| state.window(wid).map(|window| window.active_pane))
        });
        Self {
            session,
            window_index: resolved_index,
            window: resolved_window,
            pane: resolved_pane,
            client: None,
            buffer: None,
            key_table: None,
            key: None,
            kind,
            creator: None,
            unattached_client: false,
            line: None,
            extra_formats: &[],
        }
    }

    /// Builds a target from a resolved [`FindState`] and optional `client`.
    pub fn from_find_state(state: &State, fs: &FindState, client: Option<ClientId>) -> Self {
        let mut target = if fs.session.is_some() || fs.pane.is_some() {
            Self::from_defaults(state, fs.session, fs.link.map(|link| link.index), fs.pane)
        } else {
            Self::empty()
        };
        target.client = client;
        target
    }

    #[must_use]
    pub const fn with_client(mut self, client: Option<ClientId>) -> Self {
        self.client = client;
        self
    }

    #[must_use]
    pub const fn with_buffer(mut self, buffer: Option<&'a [u8]>) -> Self {
        self.buffer = buffer;
        self
    }

    #[must_use]
    pub const fn with_key_table(mut self, key_table: Option<&'a [u8]>) -> Self {
        self.key_table = key_table;
        self
    }

    #[must_use]
    pub const fn with_key(mut self, key: Option<KeyFormatContext<'a>>) -> Self {
        self.key = key;
        self
    }

    #[must_use]
    pub const fn with_kind(mut self, kind: FormatKind) -> Self {
        self.kind = kind;
        self
    }

    #[must_use]
    pub const fn with_creator(mut self, creator: Option<ClientId>) -> Self {
        self.creator = creator;
        self
    }

    #[must_use]
    pub const fn with_unattached_client(mut self, unattached: bool) -> Self {
        self.unattached_client = unattached;
        self
    }

    #[must_use]
    pub const fn with_line(mut self, line: Option<u32>) -> Self {
        self.line = line;
        self
    }

    #[must_use]
    pub const fn with_extra_formats(mut self, extra_formats: &'a [(Vec<u8>, Vec<u8>)]) -> Self {
        self.extra_formats = extra_formats;
        self
    }
}

/// Read-only snapshot of engine stores passed to a [`VariableFn`] during
/// format evaluation.
pub struct VariableView<'a> {
    pub state: &'a State,
    pub options: &'a OptionStore,
    pub environment: &'a environment::Store,
    pub buffers: &'a buffers::Store,
    pub keys: &'a keys::Store,
    pub clients: &'a [ClientMeta],
    pub(crate) client_store: &'a crate::clients::ClientStore,
    pub(crate) modes: &'a crate::modes::ModeStore,
    pub(crate) alerts: &'a crate::alerts::AlertsState,
    pub panes: &'a [PaneMeta],
    pub(crate) host_info: &'a HostInfo,
    pub(crate) paths: crate::stores::Paths,
    /// Current monotonic clock reading, in milliseconds.
    pub now_ms: u64,
    pub(crate) mouse_event: Option<MouseEventData>,
    pub target: FormatTarget<'a>,
    pub(crate) resolved_facts: &'a [(PaneFactQuery, ResolvedFactValue)],
    pub(crate) resolved_answers: &'a [PaneFactAnswer<'a>],
    pub(crate) needed_fact: Cell<Option<NeededFact>>,
    pub(crate) needed_mouse: Cell<Option<(u32, u32, MouseFactScreen)>>,
    pub(crate) present: Cell<bool>,
}

impl VariableView<'_> {
    pub(crate) fn mark_present(&self) {
        self.present.set(true);
    }

    pub(crate) fn is_present(&self) -> bool {
        self.present.get()
    }
}

/// Evaluator for one format variable, appending its raw bytes to `out`.
pub type VariableFn = fn(&VariableView<'_>, &mut Vec<u8>);

/// Static entry mapping a format variable name to its [`VariableFn`].
#[derive(Clone, Copy)]
pub struct FormatVariable {
    pub name: &'static [u8],
    pub eval: VariableFn,
}

pub(crate) const ALL_GROUPS: &[&[FormatVariable]] = &[
    server::VARIABLES,
    session::VARIABLES,
    window::VARIABLES,
    pane::VARIABLES,
    client::VARIABLES,
    buffer::VARIABLES,
    key::VARIABLES,
];

const fn bytes_equal(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

const _: () = {
    let mut g1 = 0;
    while g1 < ALL_GROUPS.len() {
        let group1 = ALL_GROUPS[g1];
        let mut i1 = 0;
        while i1 < group1.len() {
            assert!(!group1[i1].name.is_empty());
            let mut g2 = g1;
            while g2 < ALL_GROUPS.len() {
                let group2 = ALL_GROUPS[g2];
                let mut i2 = if g2 == g1 { i1 + 1 } else { 0 };
                while i2 < group2.len() {
                    assert!(!bytes_equal(group1[i1].name, group2[i2].name));
                    i2 += 1;
                }
                g2 += 1;
            }
            i1 += 1;
        }
        g1 += 1;
    }
};

pub(crate) fn lookup(name: &[u8]) -> Option<VariableFn> {
    for group in ALL_GROUPS {
        for var in *group {
            if var.name == name {
                return Some(var.eval);
            }
        }
    }
    None
}
