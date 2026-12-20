//! Client key and mouse routing matching tmux: key tables, prefix and
//! repeat state, mouse hit-testing, and multi-click and drag tracking.
//!
//! When a client sends a key or mouse event, a multiplexer decides whether to
//! switch key tables, run a binding, forward or paste input to a pane, or
//! drop it. This crate computes those routing decisions without doing I/O:
//!
//! - [`route_key`] resolves key-table lookups, prefix keys, repeatable
//!   bindings, bracketed paste, and `assume-paste-time` detection;
//! - [`route_mouse`] and [`route_mouse_captured`] hit-test raw terminal mouse
//!   events over a [`MouseView`], track drag and click state, and produce
//!   tmux mouse key codes and [`MouseFormatVars`];
//! - [`on_deadline`] and [`route_double_click`] advance repeat and click
//!   timers when the host clock reaches `next_deadline_ms`.
//!
//! It owns no clock, runs no commands, encodes no bytes for PTYs, and draws
//! nothing. You pass the key-table store, a [`MouseView`] snapshot, and the
//! current time in milliseconds; it returns the action to take and the next
//! [`RoutingState`].
//!
//! # Key routing
//!
//! Each client owns a [`RoutingState`], while all clients share one
//! [`TableActivity`] so `prefix-timeout` measures when any client last
//! entered the `"prefix"` table, as in tmux. Call [`route_key`] for each key
//! and [`on_deadline`] when `next_deadline_ms` arrives:
//!
//! ```
//! use multiplexer_input::{
//!     KeyAction, KeyContext, KeyOptions, RoutingState, TABLE_ACTIVITY_MAX,
//!     TableActivity, on_deadline, route_key,
//! };
//! # use multiplexer_state::keys::{
//! #     BINDINGS_PER_TABLE_MAX, BindRequest, COMMAND_BYTES_MAX, Limits,
//! #     NOTE_BYTES_MAX, Repeat, Store, TABLE_NAME_BYTES_MAX, TABLES_MAX,
//! #     TOTAL_BYTES_MAX,
//! # };
//! # use multiplexer_text::key::{KeyCode, KeyParse};
//! # let limits = Limits {
//! #     tables: TABLES_MAX,
//! #     bindings_per_table: BINDINGS_PER_TABLE_MAX,
//! #     table_name_bytes: TABLE_NAME_BYTES_MAX,
//! #     note_bytes: NOTE_BYTES_MAX,
//! #     command_bytes: COMMAND_BYTES_MAX,
//! #     total_bytes: TOTAL_BYTES_MAX,
//! # };
//! # let mut tables = Store::try_new(limits).unwrap();
//! # tables.bind_key(BindRequest {
//! #     table: b"prefix",
//! #     key: b"Left",
//! #     note: None,
//! #     repeat: Repeat::Yes,
//! #     command: Some(b"select-pane -L"),
//! # });
//! # let parse = |raw: &[u8]| match KeyCode::parse(raw) {
//! #     KeyParse::Key(k) => k,
//! #     KeyParse::Unknown => panic!("bad key"),
//! # };
//!
//! let mut activity = TableActivity::try_new(TABLE_ACTIVITY_MAX)?;
//! let options = KeyOptions::tmux_defaults();
//! let ctx = KeyContext::for_pane(Some(0));
//! let state = RoutingState::new();
//!
//! let key_a = parse(b"a");
//! let out = route_key(&state, &mut activity, key_a, 1_000, &ctx, &options,
//!     &tables)?;
//! assert_eq!(out.action, KeyAction::SendToPane { pane: 0, key: key_a });
//!
//! let out = route_key(&out.state, &mut activity, parse(b"C-b"), 1_100, &ctx,
//!     &options, &tables)?;
//! assert_eq!(out.action, KeyAction::Drop);
//! assert!(out.state.is_prefix());
//!
//! let out = route_key(&out.state, &mut activity, parse(b"Left"), 1_200, &ctx,
//!     &options, &tables)?;
//! assert!(matches!(
//!     out.action,
//!     KeyAction::RunBinding { repeating: true, .. }
//! ));
//! assert_eq!(out.next_deadline_ms, Some(1_700));
//!
//! let dl = on_deadline(&out.state, &mut activity, options.key_table, 1_700)?;
//! assert!(dl.repeat_expired);
//! assert_eq!(dl.state.active_table(options.key_table), b"root");
//! # Ok::<(), multiplexer_input::InputError>(())
//! ```
//!
//! # Mouse routing and double-clicks
//!
//! [`route_mouse`] classifies a [`RawMouseEvent`], hit-tests it against a
//! [`MouseView`], and returns a mouse [`KeyCode`] to feed into [`route_key`]
//! (unless it is [`KeyCode::UNKNOWN`] or a captured drag). A second click
//! within [`CLICK_TIMEOUT_MS`] arms the click timer; if no third click
//! arrives, [`on_deadline`] hands back a [`PendingDoubleClick`] for
//! [`route_double_click`]:
//!
//! [`KeyCode`]: multiplexer_text::key::KeyCode
//! [`KeyCode::UNKNOWN`]: multiplexer_text::key::KeyCode::UNKNOWN
//!
//! ```
//! use multiplexer_input::{
//!     MouseButton, MouseEncoding, MouseEventKind, MouseHit, MouseModifiers,
//!     MouseView, PaneView, RawMouseEvent, RoutingState, ScrollbarPosition,
//!     TABLE_ACTIVITY_MAX, TableActivity, WindowLinkId, on_deadline,
//!     route_double_click, route_mouse,
//! };
//! # use multiplexer_text::key::{KeyCode, KeyParse};
//! # use multiplexer_view::{
//! #     PaneBorderStatus, StatusPosition, status_bar_layout,
//! # };
//! # let parse = |raw: &[u8]| match KeyCode::parse(raw) {
//! #     KeyParse::Key(k) => k,
//! #     KeyParse::Unknown => panic!("bad key"),
//! # };
//! # let status_bar = status_bar_layout(24, 1, StatusPosition::Bottom)
//! #     .unwrap();
//! # let panes = [PaneView::tiled(0, 0, 0, 80, 23)];
//! # let links = [WindowLinkId {
//! #     index: 0,
//! #     window_id: 0,
//! #     active_pane: None,
//! # }];
//! # let view = MouseView {
//! #     session_id: 0,
//! #     window_id: 0,
//! #     client_width: 80,
//! #     client_height: 24,
//! #     window_width: 80,
//! #     window_height: 23,
//! #     offset_x: 0,
//! #     offset_y: 0,
//! #     status_bar,
//! #     status_ranges: &[],
//! #     border_status: PaneBorderStatus::Off,
//! #     scrollbar_position: ScrollbarPosition::Right,
//! #     panes: &panes,
//! #     border_ranges: &[],
//! #     active_pane: Some(0),
//! #     window_links: &links,
//! #     session_ids: &[0],
//! #     all_pane_ids: &[0],
//! # };
//!
//! let mut activity = TableActivity::try_new(TABLE_ACTIVITY_MAX)?;
//! let down = RawMouseEvent {
//!     x: 5,
//!     y: 4,
//!     kind: MouseEventKind::Down(MouseButton::Button1),
//!     modifiers: MouseModifiers::NONE,
//!     encoding: MouseEncoding::Sgr,
//! };
//!
//! let first = route_mouse(&RoutingState::new(), down, 1_000, &view)?;
//! assert_eq!(first.key, parse(b"MouseDown1Pane"));
//! assert_eq!(first.hit, MouseHit::Pane { pane: 0, x: 5, y: 4 });
//!
//! let second = route_mouse(&first.state, down, 1_050, &view)?;
//! assert_eq!(second.key, parse(b"SecondClick1Pane"));
//! assert_eq!(second.next_deadline_ms, Some(1_350));
//!
//! let dl = on_deadline(&second.state, &mut activity, b"root", 1_350)?;
//! let pending = dl.double_click.expect("double click ready");
//! let dbl = route_double_click(&dl.state, pending, &view)?;
//! assert_eq!(dbl.key, parse(b"DoubleClick1Pane"));
//! assert!(dbl.ignore_for_pane);
//! # Ok::<(), multiplexer_input::InputError>(())
//! ```
//!
//! # Timers and table activity
//!
//! [`RoutingState::next_deadline_ms`] returns the earlier of the active
//! repeat deadline and the active multi-click deadline. Arm one timer for
//! that millisecond timestamp and call [`on_deadline`] when the clock
//! reaches it.
//!
//! `prefix-timeout` does not produce a deadline. As in tmux, [`route_key`]
//! checks it lazily when the next key arrives against the shared
//! [`TableActivity`] timestamp for `"prefix"`.
//!
//! # Limits, allocations, and threads
//!
//! Key table names are raw bytes with no UTF-8 requirement: they must be
//! non-empty, free of NUL bytes, and at most [`TABLE_NAME_BYTES_MAX`] bytes.
//!
//! [`TableActivity::try_new`] allocates once for its fixed capacity (at most
//! [`TABLE_ACTIVITY_MAX`]). [`route_key`], [`route_mouse`],
//! [`route_mouse_captured`], [`route_double_click`], and [`on_deadline`]
//! never allocate.
//!
//! Every [`MouseView`] dimension and slice is validated against this crate's
//! `*_MAX` constants before routing; an error leaves your [`RoutingState`]
//! and [`TableActivity`] untouched. Every public type is `Send` and `Sync`.

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

mod error;
mod key_route;
mod mouse_route;
mod state;

pub use error::InputError;
pub use key_route::{KeyAction, KeyContext, KeyOptions, KeyOutcome, route_key};
pub use mouse_route::{
    LastMouseState, MouseButton, MouseEncoding, MouseEventKind, MouseFormatVars, MouseHit,
    MouseLocation, MouseModifiers, MouseOutcome, MouseStatusRange, MouseView, PaneMouseModes,
    PaneScrollbar, PaneView, RawMouseEvent, ScrollbarPart, ScrollbarPosition, WindowLinkId,
    WindowPaneSummary, route_double_click, route_mouse, route_mouse_captured,
};
pub use state::{
    DeadlineOutcome, DragCapture, PendingDoubleClick, RoutingState, TableActivity, TableName,
    on_deadline,
};

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());

/// Maximum length of a key table name, in bytes.
pub const TABLE_NAME_BYTES_MAX: u32 = multiplexer_state::keys::TABLE_NAME_BYTES_MAX;
/// Maximum number of key tables a [`TableActivity`] can track.
pub const TABLE_ACTIVITY_MAX: u32 = multiplexer_state::keys::TABLES_MAX;
/// Maximum client or window width in cells accepted by [`MouseView`].
pub const WINDOW_WIDTH_MAX: u32 = multiplexer_view::WINDOW_WIDTH_MAX;
/// Maximum client or window height in cells accepted by [`MouseView`].
pub const WINDOW_HEIGHT_MAX: u32 = multiplexer_view::WINDOW_HEIGHT_MAX;
/// Maximum number of panes in [`MouseView::panes`].
pub const WINDOW_PANES_MAX: u32 = multiplexer_view::WINDOW_PANES_MAX;
/// Maximum number of status lines in a [`MouseView`].
pub const STATUS_LINES_MAX: u32 = multiplexer_view::STATUS_LINES_MAX;
/// Maximum number of clickable ranges on one status line.
pub const STATUS_RANGES_MAX: u32 = multiplexer_view::STATUS_RANGES_MAX;
/// Maximum number of clickable ranges on one pane border.
pub const BORDER_RANGES_MAX: u32 = multiplexer_view::STATUS_RANGES_MAX;
/// Maximum number of window links in [`MouseView::window_links`].
pub const STATUS_WINDOWS_MAX: u32 = 16_384;
/// Maximum number of session ids in [`MouseView::session_ids`].
pub const STATUS_SESSIONS_MAX: u32 = 1_024;
/// Maximum number of tracked pane ids in [`MouseView::all_pane_ids`].
pub const STATUS_PANES_MAX: u32 = 16_384;
/// Maximum number of key-table lookup passes [`route_key`] makes for one key.
pub const TABLE_LOOKUP_STEPS_MAX: u32 = 4;
/// Window in milliseconds between clicks for double- and triple-click
/// detection (tmux's `KEYC_CLICK_TIMEOUT`).
pub const CLICK_TIMEOUT_MS: u64 = 300;
/// Bit flag on a [`KeyCode`] marking a synthetic key (from `send-keys`,
/// tmux's `KEYC_SENT`) so [`route_key`] skips `assume-paste-time` detection.
///
/// [`KeyCode`]: multiplexer_text::key::KeyCode
pub const KEY_SENT: u64 = 0x0040_0000_0000_0000;

const _: () = assert!(TABLE_LOOKUP_STEPS_MAX >= 3);
const _: () = assert!(TABLE_ACTIVITY_MAX >= 4);
const _: () = assert!(CLICK_TIMEOUT_MS > 0);
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<InputError>();
    assert_send_sync::<TableName>();
    assert_send_sync::<TableActivity>();
    assert_send_sync::<RoutingState>();
    assert_send_sync::<DeadlineOutcome>();
    assert_send_sync::<PendingDoubleClick>();
    assert_send_sync::<DragCapture>();
    assert_send_sync::<KeyOptions<'static>>();
    assert_send_sync::<KeyContext<'static>>();
    assert_send_sync::<KeyAction<'static>>();
    assert_send_sync::<KeyOutcome<'static>>();
    assert_send_sync::<LastMouseState>();
    assert_send_sync::<RawMouseEvent>();
    assert_send_sync::<WindowPaneSummary>();
    assert_send_sync::<WindowLinkId>();
    assert_send_sync::<PaneView>();
    assert_send_sync::<MouseView<'static>>();
    assert_send_sync::<MouseOutcome>();
    assert_send_sync::<MouseFormatVars>();
    assert_send_sync::<MouseHit>();
};
