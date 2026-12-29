//! C ABI bindings for libmultiplexer: tmux sessions, windows, panes,
//! commands, layouts, options, formats, key tables, modes and rendered views.
//!
//! This crate is for hosts written in C, C++ or another language that links
//! this library as a `staticlib` or `cdylib` and includes `multiplexer.h` (the
//! full engine) or `multiplexer_layout.h` (standalone layouts). If your host is
//! written in Rust, depend on `multiplexer-engine` or `multiplexer-layout`
//! directly instead of crossing this C ABI.
//!
//! The library does no I/O. Your host owns PTYs, terminal emulation, pane
//! contents, drawing, sockets, processes, files and the clock. You feed
//! commands, events, time and completions in, and carry out the requests and
//! replies that come back.
//!
//! # Handles and lifecycle
//!
//! Two opaque handle types cross the boundary:
//!
//! - [`MuxEngine`]: created with [`mux_engine_create`] or
//!   [`mux_engine_create_with_startup`] and freed with [`mux_engine_free`].
//! - [`MuxLayout`]: a standalone pane-layout tree created with
//!   [`mux_layout_create`] and freed with [`mux_layout_free`].
//!
//! Passing `NULL` to either free function is a no-op.
//!
//! ```
//! use std::ptr;
//!
//! use multiplexer_ffi::{
//!     MuxLimits, mux_engine_create, mux_engine_free, mux_read_sessions,
//! };
//!
//! let limits = MuxLimits {
//!     sessions: 64,
//!     windows: 256,
//!     links: 512,
//!     panes: 512,
//!     panes_per_window: 64,
//!     queue_depth: 1_024,
//! };
//! let mut engine = ptr::null_mut();
//! let mut sessions = 0usize;
//! unsafe {
//!     assert_eq!(mux_engine_create(&raw const limits, &raw mut engine), 0);
//!     assert_eq!(
//!         mux_read_sessions(engine, ptr::null_mut(), 0, &raw mut sessions),
//!         0,
//!     );
//!     assert_eq!(sessions, 0);
//!     mux_engine_free(engine);
//! }
//! ```
//!
//! # Ownership and bytes
//!
//! Every call copies the inputs it needs before returning and retains no caller
//! pointer afterward. Outputs are written into buffers you own; no call returns
//! a pointer into library storage. Output buffers must not overlap each other
//! or the handle.
//!
//! All names, paths, commands and text cross as raw bytes ([`MuxBytes`] or
//! `(data, len)` pairs) with no NUL terminator and no UTF-8 assumption.
//!
//! # Errors and panics
//!
//! Every fallible function returns an `i32` status code: `0` (`MUX_OK`) on
//! success, `1` (`MUX_ABSENT`) when an optional result is absent, and a
//! negative value on failure. The C headers define all `MUX_*` status, enum and
//! flag constants.
//!
//! Call [`mux_last_error`] or [`mux_layout_last_error`] to read the byte
//! message from the last recorded error. When a caller buffer is too small, the
//! call returns `-4` (`MUX_TOO_SMALL`), writes only the required length to
//! `*len` (or `*missing_len`), leaves the buffer untouched and does not
//! overwrite the last error.
//!
//! Panics never unwind across the C boundary. A caught panic returns `-2`
//! (`MUX_PANIC`), records a message and poisons the handle so every later call
//! returns `-2` except [`mux_last_error`], [`mux_layout_last_error`],
//! [`mux_engine_free`] and [`mux_layout_free`].
//!
//! # Threads, allocation and limits
//!
//! [`MuxEngine`] and [`MuxLayout`] are `Send` and not `Sync`. Calls on one
//! handle must never overlap; moving a handle between threads requires external
//! synchronization (a happens-before edge) between every two calls, including
//! `*const` calls, which update internal error and cache state. Separate
//! handles are independent.
//!
//! Creating a handle, growing state and storing variable-sized data allocate on
//! the Rust heap. [`MuxEngine`] keeps one reusable buffer for each view kind
//! (client, prompt, tree and switch), so rebuilding a view reuses its storage
//! once warm.
//!
//! Every capacity is bounded: engine creation takes explicit [`MuxLimits`],
//! engine output buffers cap at 64 MiB (`67_108_864` bytes), and layout output
//! buffers cap at 1 MiB (`1_048_576` bytes).

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

mod abi;
mod copy_abi;
mod export;
mod handle;
mod layout_abi;
mod layout_export;
mod layout_handle;
mod layout_raw;
mod mode_abi;
mod mode_export;
mod raw;
mod status;
mod view_abi;
mod view_export;

pub use abi::{
    MuxAccountNameAnswer, MuxBytes, MuxCaller, MuxCapturePaneRequest, MuxClientConnect,
    MuxClientInfo, MuxCopyDone, MuxEnvPair, MuxFixes, MuxFormatTarget, MuxHostInfo, MuxLimits,
    MuxMouseEvent, MuxOutputCounters, MuxPaneColours, MuxPaneCursor, MuxPaneFact,
    MuxPaneFactAnswer, MuxPaneFactQuery, MuxPaneHistory, MuxPaneKeyModes, MuxPaneOutput,
    MuxPaneProgressBar, MuxPaneRect, MuxPaneScrollRegion, MuxPaneShellMark, MuxPopupFact, MuxReply,
    MuxRequest, MuxRequestHeadroom, MuxSessionLink, MuxStartup, MuxWindowInfo,
};
pub use copy_abi::MuxCopyModeRequest;
pub use export::*;
pub use handle::MuxEngine;
pub use layout_abi::{MuxLayoutPane, MuxLayoutPresetOptions, MuxLayoutSize, MuxLayoutSplitOptions};
pub use layout_export::*;
pub use layout_handle::MuxLayout;
pub use mode_abi::{
    MuxClientDetails, MuxControlPaneOutput, MuxPaneClockSettings, MuxPaneCopySettings,
    MuxPaneFacts, MuxPaneMode, MuxPromptView, MuxSessionInfo, MuxSwitchView, MuxSwitchViewRow,
    MuxTreePreviewSlot, MuxTreeView, MuxTreeViewRow,
};
pub use mode_export::*;
pub use view_abi::{
    MuxCellStyle, MuxClientView, MuxFillCell, MuxRangeName, MuxViewDisplayPaneEntry,
    MuxViewDisplayPanes, MuxViewMenu, MuxViewMenuRow, MuxViewPane, MuxViewPaneStatus, MuxViewPopup,
    MuxViewRange, MuxViewRun, MuxViewSpan, MuxViewStatusLine,
};
pub use view_export::*;
