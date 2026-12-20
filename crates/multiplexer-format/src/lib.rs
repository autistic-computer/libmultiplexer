//! Compiler and expander for tmux's `#{...}` format language.
//!
//! tmux uses format templates in status lines, `display-message -p`,
//! `list-panes -F`, hooks and chooser rows. This crate compiles a template
//! once into a [`Template`] and expands it against a [`Lookup`] you implement:
//!
//! - [`compile`] and [`Template::compile`] parse a template into a compact,
//!   reusable program;
//! - [`expand`] runs that program into a reusable `Vec<u8>` and [`Scratch`],
//!   supporting conditionals, loops, comparisons, arithmetic, regex and glob
//!   matching, fuzzy matching, time formatting and modifiers;
//! - [`expand_verbose`] compiles and expands a template while collecting
//!   tmux-style `#` trace lines.
//!
//! The crate holds no multiplexer state and does no I/O, clock reads, shell
//! execution or terminal emulation. Your [`Lookup`] supplies variables, loop
//! rows, the clock and time zone, on-demand pane facts and optional `#(...)`
//! job output.
//!
//! # Compiling and expanding
//!
//! Compile a template once, then expand it for each target scope while reusing
//! [`Scratch`] and the output buffer:
//!
//! ```
//! use multiplexer_format::{
//!     ClientQuery, ExpandOutcome, Flags, Locals, Lookup, LookupMode,
//!     LoopKind, LoopRowSink, ObjectKind, Scratch, SortCriteria, Template,
//!     TimeZone, Value, ValueBuf, expand,
//! };
//!
//! struct Pane {
//!     id: u32,
//!     title: &'static [u8],
//!     active: bool,
//! }
//!
//! struct Panes([Pane; 2]);
//!
//! impl Lookup for Panes {
//!     type Scope = usize;
//!
//!     fn lookup<'a>(
//!         &'a self,
//!         scope: usize,
//!         _mode: LookupMode,
//!         locals: &'a Locals<'a>,
//!         name: &[u8],
//!         out: &mut ValueBuf<'_>,
//!     ) -> Value<'a> {
//!         if let Some(val) = locals.get(name) {
//!             return Value::Text(val);
//!         }
//!         let pane = &self.0[scope];
//!         match name {
//!             b"pane_id" => {
//!                 out.push_byte(b'%');
//!                 out.push_u64(u64::from(pane.id));
//!                 Value::Buffered
//!             }
//!             b"pane_title" => Value::Text(pane.title),
//!             b"pane_active" => Value::Unsigned(u64::from(pane.active)),
//!             _ => Value::Missing,
//!         }
//!     }
//!
//!     fn has_object(&self, scope: usize, _kind: ObjectKind) -> bool {
//!         scope < self.0.len()
//!     }
//!
//!     fn name_exists(&self, _: usize, _: ObjectKind, _: &[u8]) -> bool {
//!         false
//!     }
//!
//!     fn client_query<'a>(
//!         &'a self,
//!         _: usize,
//!         _: ClientQuery,
//!         _: &[u8],
//!     ) -> &'a [u8] {
//!         b""
//!     }
//!
//!     fn theme_colour(&self, _: usize, _: u32) -> Option<i32> {
//!         None
//!     }
//!
//!     fn loop_rows(
//!         &self,
//!         _: usize,
//!         _: LoopKind,
//!         _: SortCriteria,
//!         _: &mut LoopRowSink<'_, usize>,
//!     ) {
//!     }
//!
//!     fn now_seconds(&self) -> i64 {
//!         1_704_067_200
//!     }
//!
//!     fn time_zone(&self) -> Option<TimeZone<'_>> {
//!         Some(TimeZone::UTC)
//!     }
//!
//!     fn origin_ms(&self) -> u64 {
//!         0
//!     }
//! }
//!
//! let panes = Panes([
//!     Pane { id: 0, title: b"shell", active: true },
//!     Pane { id: 1, title: b"editor", active: false },
//! ]);
//! let tpl = Template::compile(
//!     b"#{pane_id}: #{=4:pane_title}#{?pane_active, *,}",
//! )?;
//! let mut scratch = Scratch::new();
//! let mut out = Vec::new();
//!
//! let outcome = expand(
//!     &tpl, &panes, 0, Flags::PLAIN, &mut scratch, &mut out,
//! )?;
//! assert!(matches!(outcome, ExpandOutcome::Done(_)));
//! assert_eq!(out, b"%0: shel *");
//!
//! let outcome = expand(
//!     &tpl, &panes, 1, Flags::PLAIN, &mut scratch, &mut out,
//! )?;
//! assert!(matches!(outcome, ExpandOutcome::Done(_)));
//! assert_eq!(out, b"%1: edit");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Loops
//!
//! Loop modifiers (`#{S:...}`, `#{W:...}`, `#{P:...}`, `#{L:...}`, `#{O:...}`
//! and `#{V:...}`) call [`Lookup::loop_rows`], which emits rows into a
//! [`LoopRowSink`]. Session, window and pane loops accept a second template
//! for the row marked [`RowKind::Current`], and each row binds loop-local
//! variables in [`Locals`]:
//!
//! ```
//! use multiplexer_format::{
//!     ExpandOutcome, Flags, LoopKind, LoopRowSink, RowKind, Scratch, Template,
//!     expand,
//! };
//! # use multiplexer_format::{
//! #     ClientQuery, Locals, Lookup, LookupMode, ObjectKind, SortCriteria,
//! #     TimeZone, Value, ValueBuf,
//! # };
//!
//! fn emit_windows(
//!     count: usize,
//!     kind: LoopKind,
//!     sink: &mut LoopRowSink<'_, usize>,
//! ) {
//!     if kind == LoopKind::Windows {
//!         for i in 0..count {
//!             let row = if i == 1 {
//!                 RowKind::Current
//!             } else {
//!                 RowKind::Ordinary
//!             };
//!             sink.push_row(i, row, u32::try_from(i).unwrap_or(0));
//!         }
//!     }
//! }
//! # struct Windows(&'static [&'static [u8]]);
//! # impl Lookup for Windows {
//! #     type Scope = usize;
//! #     fn lookup<'a>(
//! #         &'a self,
//! #         scope: usize,
//! #         _: LookupMode,
//! #         locals: &'a Locals<'a>,
//! #         name: &[u8],
//! #         _: &mut ValueBuf<'_>,
//! #     ) -> Value<'a> {
//! #         if let Some(v) = locals.get(name) {
//! #             return Value::Text(v);
//! #         }
//! #         match name {
//! #             b"window_name" => Value::Text(self.0[scope]),
//! #             _ => Value::Missing,
//! #         }
//! #     }
//! #     fn has_object(&self, _: usize, _: ObjectKind) -> bool { true }
//! #     fn name_exists(&self, _: usize, _: ObjectKind, _: &[u8]) -> bool {
//! #         false
//! #     }
//! #     fn client_query<'a>(
//! #         &'a self,
//! #         _: usize,
//! #         _: ClientQuery,
//! #         _: &[u8],
//! #     ) -> &'a [u8] {
//! #         b""
//! #     }
//! #     fn theme_colour(&self, _: usize, _: u32) -> Option<i32> { None }
//! #     fn loop_rows(
//! #         &self,
//! #         _: usize,
//! #         kind: LoopKind,
//! #         _: SortCriteria,
//! #         sink: &mut LoopRowSink<'_, usize>,
//! #     ) {
//! #         emit_windows(self.0.len(), kind, sink);
//! #     }
//! #     fn now_seconds(&self) -> i64 { 0 }
//! #     fn time_zone(&self) -> Option<TimeZone<'_>> { Some(TimeZone::UTC) }
//! #     fn origin_ms(&self) -> u64 { 0 }
//! # }
//!
//! let windows = Windows(&[b"sh", b"vim", b"logs"]);
//! let tpl = Template::compile(
//!     b"#{W:#{loop_index}:#W ,#{loop_index}:[#W] }",
//! )?;
//! let mut scratch = Scratch::new();
//! let mut out = Vec::new();
//!
//! let outcome = expand(
//!     &tpl, &windows, 0, Flags::PLAIN, &mut scratch, &mut out,
//! )?;
//! assert!(matches!(outcome, ExpandOutcome::Done(_)));
//! assert_eq!(out, b"0:sh 1:[vim] 2:logs ");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Deferred pane facts
//!
//! Terminal-owned variables such as `pane_title` or `cursor_x` do not have to
//! be loaded ahead of time. Return [`Value::NeedFact`] from [`Lookup::lookup`]
//! (or [`PaneSearchOutcome::NeedFact`] from [`Lookup::pane_search`]) and
//! [`expand`] collects up to [`NEEDED_FACTS_MAX`] unique requests, clears
//! `output`, and returns [`ExpandOutcome::NeedFacts`]. Populate those facts
//! and run [`expand`] again:
//!
//! ```
//! use multiplexer_format::{
//!     ExpandOutcome, Flags, NeededFact, PaneFact, PaneId, Scratch, Template,
//!     expand,
//! };
//! # use std::collections::BTreeMap;
//! # use multiplexer_format::{
//! #     ClientQuery, Locals, Lookup, LookupMode, LoopKind, LoopRowSink,
//! #     ObjectKind, SortCriteria, TimeZone, Value, ValueBuf,
//! # };
//! # struct GridLookup(BTreeMap<(PaneId, PaneFact), &'static [u8]>);
//! # impl GridLookup {
//! #     fn new() -> Self { Self(BTreeMap::new()) }
//! #     fn set(&mut self, pane: PaneId, fact: PaneFact, val: &'static [u8]) {
//! #         self.0.insert((pane, fact), val);
//! #     }
//! # }
//! # impl Lookup for GridLookup {
//! #     type Scope = u32;
//! #     fn lookup<'a>(
//! #         &'a self,
//! #         scope: u32,
//! #         _: LookupMode,
//! #         locals: &'a Locals<'a>,
//! #         name: &[u8],
//! #         _: &mut ValueBuf<'_>,
//! #     ) -> Value<'a> {
//! #         if let Some(v) = locals.get(name) {
//! #             return Value::Text(v);
//! #         }
//! #         if let Some(fact) = PaneFact::from_name(name) {
//! #             let pane = PaneId::new(scope);
//! #             return match self.0.get(&(pane, fact)) {
//! #                 Some(&bytes) => Value::Text(bytes),
//! #                 None => Value::NeedFact(NeededFact { pane, fact }),
//! #             };
//! #         }
//! #         Value::Missing
//! #     }
//! #     fn has_object(&self, _: u32, _: ObjectKind) -> bool { true }
//! #     fn name_exists(&self, _: u32, _: ObjectKind, _: &[u8]) -> bool {
//! #         false
//! #     }
//! #     fn client_query<'a>(
//! #         &'a self,
//! #         _: u32,
//! #         _: ClientQuery,
//! #         _: &[u8],
//! #     ) -> &'a [u8] {
//! #         b""
//! #     }
//! #     fn theme_colour(&self, _: u32, _: u32) -> Option<i32> { None }
//! #     fn loop_rows(
//! #         &self,
//! #         _: u32,
//! #         _: LoopKind,
//! #         _: SortCriteria,
//! #         _: &mut LoopRowSink<'_, u32>,
//! #     ) {}
//! #     fn now_seconds(&self) -> i64 { 0 }
//! #     fn time_zone(&self) -> Option<TimeZone<'_>> { Some(TimeZone::UTC) }
//! #     fn origin_ms(&self) -> u64 { 0 }
//! # }
//!
//! let tpl = Template::compile(b"#{pane_title}@#{cursor_x}")?;
//! let mut lookup = GridLookup::new();
//! let mut scratch = Scratch::new();
//! let mut out = Vec::new();
//!
//! let first = expand(&tpl, &lookup, 3, Flags::PLAIN, &mut scratch, &mut out)?;
//! assert!(out.is_empty());
//! let ExpandOutcome::NeedFacts { facts, .. } = first else {
//!     unreachable!();
//! };
//! assert_eq!(
//!     facts,
//!     &[
//!         NeededFact { pane: PaneId::new(3), fact: PaneFact::PaneTitle },
//!         NeededFact { pane: PaneId::new(3), fact: PaneFact::CursorX },
//!     ],
//! );
//!
//! lookup.set(PaneId::new(3), PaneFact::PaneTitle, b"vim");
//! lookup.set(PaneId::new(3), PaneFact::CursorX, b"12");
//!
//! let second = expand(
//!     &tpl, &lookup, 3, Flags::PLAIN, &mut scratch, &mut out,
//! )?;
//! assert!(matches!(second, ExpandOutcome::Done(_)));
//! assert_eq!(out, b"vim@12");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Text is bytes
//!
//! Templates, variable names, lookup values and expanded output are raw bytes
//! with no UTF-8 assumption. Following tmux's C strings, compilation and text
//! lookups stop at the first NUL byte (`0x00`).
//!
//! # Allocations, limits and threads
//!
//! [`Template::compile`] allocates the compiled program once. [`expand`]
//! clears and reuses both `scratch` and `output`; once their capacities are
//! warm, repeated expansions of ordinary templates allocate nothing.
//!
//! Every table, nesting depth, regex budget, fuzzy table and output buffer has
//! a named `*_MAX` or `*_LIMIT` constant. Crossing a compile cap returns
//! [`CompileError`], and crossing a runtime cap returns [`ExpandError`] with
//! `output` cleared. Instead of tmux's 100 ms wall-clock timeout, expansion
//! work is bounded by [`FORMAT_STEP_LIMIT`] steps so the same input always
//! gives the same result. Where this crate avoids a tmux bug,
//! [`ExpandReport::fixes`] records which [`Fix`] applied.
//!
//! [`Template`] is `Send` and `Sync` and can be shared across threads while
//! each caller keeps its own [`Scratch`].

#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());

mod binary64;
mod colour;
mod compile;
mod display;
mod expand;
mod fuzzy;
mod regex;
mod regex_syntax;
mod scalar;
mod syntax;
mod time;
mod types;

pub use crate::compile::Template;
pub use crate::expand::{TRACE_BYTES_MAX, TRACE_LINES_MAX, expand, expand_verbose};
pub use crate::types::{
    COMPILE_BYTES_MAX, COMPILE_DEPTH_MAX, COMPILE_MODS_MAX, COMPILE_OPS_MAX,
    COMPILE_REPLACEMENTS_MAX, COMPILE_SUB_LISTS_MAX, COMPILE_SUBS_MAX, COMPILE_WORK_MAX, CaseFold,
    CharacterInfo, ClientQuery, CompileError, EnvironmentScope, ExpandError, ExpandOutcome,
    ExpandReport, FORMAT_CYCLE_STEP_MAX, FORMAT_LOOP_LIMIT, FORMAT_MAX_PRECISION,
    FORMAT_MAX_REPEAT, FORMAT_MAX_REPEAT_BYTES, FORMAT_MAX_WIDTH, FORMAT_STEP_LIMIT,
    FORMAT_STRFTIME_CUSTOM_BYTES_MAX, FORMAT_STRFTIME_PREPASS_BYTES_MAX, FUZZY_COLUMNS_MAX,
    FUZZY_GLYPHS_MAX, FUZZY_POSITIONS_MAX, Fix, Fixes, FixesIter, Flags, FormatJobOutcome,
    LOOKUP_VALUE_BYTES_MAX, LOOP_ENTRIES_MAX, LOOP_ROWS_MAX, Locals, Lookup, LookupMode, LoopKind,
    LoopRowSink, NEEDED_FACTS_MAX, NeededFact, OUTPUT_BYTES_MAX, ObjectKind, OptionScope, Order,
    OutsideReason, PaneFact, PaneId, PaneSearchOutcome, REGEX_BRACKET_ATOMS_MAX,
    REGEX_CAPTURES_MAX, REGEX_CURSORS_MAX, REGEX_MATCH_BUDGET, REGEX_NODES_MAX,
    REGEX_PATTERN_BYTES_MAX, REGEX_STACK_MAX, REGEX_SUBJECT_BYTES_MAX, REGEX_TAGS_MAX,
    REGEX_VISITED_MAX, REGEX_WALK_STACK_MAX, RowKind, Scratch, SortCriteria, SortDirection,
    TEMPLATE_BYTES_MAX, TimeZone, Value, ValueBuf,
};

/// Compile a tmux format template from raw bytes.
///
/// Shorthand for [`Template::compile`]. Input stops at the first NUL byte
/// (`0x00`) and need not be UTF-8.
///
/// # Errors
///
/// Returns [`CompileError`] if `input` exceeds a size, nesting, work or
/// storage limit.
pub fn compile(input: &[u8]) -> Result<Template, CompileError> {
    Template::compile(input)
}
