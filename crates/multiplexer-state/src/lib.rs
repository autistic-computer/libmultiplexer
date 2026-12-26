//! Live multiplexer state, target resolution and stores for tmux.
//!
//! This crate holds the data model behind a tmux server: sessions, session
//! groups, windows, window links, panes, clients, target resolution and the
//! three stores (paste buffers, environments and key tables). It does no I/O:
//! it owns no PTYs, processes, terminals, files, sockets or clock.
//!
//! A host embedding the multiplexer normally uses `multiplexer-engine`, which
//! runs commands, hooks, options, timers and client views on top of this
//! crate. Reach for `multiplexer-state` directly when you work with the object
//! ids ([`SessionId`], [`WindowId`], [`PaneId`], [`ClientId`]), configure
//! [`Limits`], inspect [`State`] snapshots or events, resolve tmux targets
//! with [`find`], or embed one of the standalone stores ([`buffers`],
//! [`environment`], [`keys`]).
//!
//! # Sessions, windows and panes
//!
//! Create a [`State`] with explicit [`Limits`]. Creating sessions, windows and
//! panes follows an allocate-then-commit flow: allocate monotonic ids first,
//! perform any host work such as spawning a PTY, then commit the record:
//!
//! ```
//! use multiplexer_layout::{Rect, SplitAxis};
//! use multiplexer_state::{
//!     DetachMode, Limits, NewSessionSpec, SplitPaneSpec, State,
//! };
//!
//! let limits = Limits {
//!     sessions: 8,
//!     windows: 16,
//!     links: 32,
//!     panes: 32,
//!     panes_per_window: 8,
//!     queue_depth: 16,
//! };
//! let mut state = State::try_new(limits)?;
//! let s0 = state.allocate_session_id()?;
//! let w0 = state.allocate_window_id()?;
//! let p0 = state.allocate_pane_id()?;
//! state.commit_new_session(NewSessionSpec {
//!     id: s0,
//!     name: b"work".to_vec(),
//!     window_id: w0,
//!     window_name: b"shell".to_vec(),
//!     pane_id: p0,
//!     pid: 1000,
//!     width: 80,
//!     height: 24,
//!     now_ms: 1_000,
//! })?;
//!
//! let p1 = state.allocate_pane_id()?;
//! state.commit_split_pane(SplitPaneSpec {
//!     window: w0,
//!     target_pane: p0,
//!     axis: SplitAxis::LeftRight,
//!     new_pane: p1,
//!     pid: 1001,
//!     detach: DetachMode::Select,
//! })?;
//!
//! let window = state.window(w0).unwrap();
//! assert_eq!(window.pane_count, 2);
//! assert_eq!(window.active_pane, p1);
//! assert_eq!(
//!     state.pane(p0).unwrap().rect,
//!     Rect { x: 0, y: 0, width: 40, height: 24 },
//! );
//! assert_eq!(
//!     state.pane(p1).unwrap().rect,
//!     Rect { x: 41, y: 0, width: 39, height: 24 },
//! );
//! state.clear_events();
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Target resolution
//!
//! [`find`] resolves tmux target syntax (`session:window.pane`, prefixes,
//! globs, marks and directional pane tokens) against a [`State`]:
//!
//! ```
//! use multiplexer_layout::SplitAxis;
//! use multiplexer_state::{
//!     DetachMode, Limits, LinkRef, NewSessionSpec, SplitPaneSpec, State,
//!     find::{
//!         FindContext, FindFlags, FindOutcome, FindState, FindType, resolve,
//!     },
//! };
//!
//! # let limits = Limits {
//! #     sessions: 4,
//! #     windows: 4,
//! #     links: 4,
//! #     panes: 4,
//! #     panes_per_window: 4,
//! #     queue_depth: 4,
//! # };
//! # let mut state = State::try_new(limits)?;
//! # let s0 = state.allocate_session_id()?;
//! # let w0 = state.allocate_window_id()?;
//! # let p0 = state.allocate_pane_id()?;
//! # state.commit_new_session(NewSessionSpec {
//! #     id: s0,
//! #     name: b"work".to_vec(),
//! #     window_id: w0,
//! #     window_name: b"shell".to_vec(),
//! #     pane_id: p0,
//! #     pid: 1000,
//! #     width: 80,
//! #     height: 24,
//! #     now_ms: 1_000,
//! # })?;
//! # let p1 = state.allocate_pane_id()?;
//! # state.commit_split_pane(SplitPaneSpec {
//! #     window: w0,
//! #     target_pane: p0,
//! #     axis: SplitAxis::LeftRight,
//! #     new_pane: p1,
//! #     pid: 1001,
//! #     detach: DetachMode::Detached,
//! # })?;
//! let res = resolve(
//!     &state,
//!     &FindContext::empty(),
//!     Some(b"work:.{right-of}"),
//!     FindType::Pane,
//!     FindFlags::NONE,
//! )?;
//! assert_eq!(
//!     res.outcome,
//!     FindOutcome::Found(FindState {
//!         session: Some(s0),
//!         link: Some(LinkRef { session: s0, index: 0 }),
//!         window: Some(w0),
//!         pane: Some(p1),
//!         index: 0,
//!     }),
//! );
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Stores and events
//!
//! Four public modules hold subsystems alongside [`State`]:
//!
//! - [`find`] resolves tmux targets and neighbor or corner pane positions.
//! - [`buffers`] stores paste buffers with automatic naming and eviction.
//! - [`environment`] stores global and per-session environments.
//! - [`keys`] stores key tables with tmux's 308 default bindings and
//!   encodes keystrokes into pane bytes.
//!
//! Mutations on [`State`] append [`StateEvent`] entries to a bounded event
//! buffer (also reachable under [`events`]). Inspect them with
//! [`State::events`], resolve embedded byte spans with [`State::event_bytes`],
//! and drain them with [`State::clear_events`] after each command or batch.
//!
//! # Limits, bytes and threads
//!
//! Every collection is bounded up front by [`Limits`] (capped by
//! [`SESSIONS_MAX`], [`WINDOWS_MAX`], [`LINKS_MAX`], [`PANES_MAX`],
//! [`WINDOW_PANES_MAX`] and [`QUEUE_DEPTH_MAX`]); clients are capped at
//! [`CLIENTS_MAX`] and names at [`NAME_BYTES_MAX`]. Crossing a limit returns
//! an error without mutating state. Object ids are 32-bit, grow monotonically
//! and are never reused; running out returns [`StateError::IdExhausted`].
//!
//! Names, working directories, environment values, paste buffers and key table
//! text are raw byte slices (`&[u8]`) with no UTF-8 requirement.
//!
//! [`State::try_new`] allocates the fixed-capacity object pools up front;
//! mutations may allocate for variable-length names, history lists or events,
//! and the `collect_*` readers write into caller-owned `Vec` buffers you can
//! reuse. [`State`] and the stores in [`buffers`], [`environment`] and
//! [`keys`] are `Send` with no internal locking.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

pub mod buffers;
pub mod environment;
pub mod events;
pub mod find;
mod ids;
mod invariants;
pub mod keys;
mod limits;
mod pane_ops;
mod pool;
mod small_sort;
mod snapshot;
mod state;

#[doc(inline)]
pub use events::{EventBytes, MarkedPaneChange, PriorClientTarget, SavedStateEvents, StateEvent};
pub use ids::{ClientId, PaneId, SessionId, WindowId};
pub use invariants::InvariantError;
pub use limits::{
    CLIENTS_MAX, LINKS_MAX, Limits, LimitsError, NAME_BYTES_MAX, PANE_BASE_INDEX_MAX,
    PANE_SIZE_MIN, PANES_MAX, QUEUE_DEPTH_MAX, SESSIONS_MAX, WINDOW_INDEX_MAX, WINDOW_PANES_MAX,
    WINDOW_SIZE_MAX, WINDOWS_MAX,
};
#[doc(inline)]
pub use multiplexer_layout::ZoomPolicy;
pub use pane_ops::{
    BreakPaneSingleOutcome, JoinPaneOutcome, JoinPaneSpec, LayoutOpOutcome, LayoutSelectError,
    NewFloatingPaneSpec, PendingBreakSplit, PendingJoinCommit, SplitPaneExSpec, SplitPaneWithSpec,
    SplitPreview, SwapPaneOutcome,
};
pub use snapshot::{
    ClientSpec, LinkSpec, MarkedSpec, PaneSpec, SessionGroupSpec, SessionSpec, SnapshotError,
    SnapshotSpec, WindowSpec,
};
pub use state::{
    ActivityStamp, BorderStatus, CapacityKind, ClientSnapshot, DetachMode, KillOtherLinksOutcome,
    LinkAlertFlags, LinkRef, LinkWindowAtOutcome, LinkWindowOutcome, LinkWindowSpec, MarkedPane,
    NewSessionSpec, NewWindowAtOutcome, NewWindowSpec, PaneDetail, PaneFlags, PaneRect,
    PaneSnapshot, RenumberOutcome, SessionSnapshot, ShuffleOutcome, SplitPaneSpec, State,
    StateError, SwapWindowOutcome, WindowLinkSnapshot, WindowSnapshot,
};
