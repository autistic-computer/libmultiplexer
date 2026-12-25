use std::{fmt, hash};

use multiplexer_text::key::KeyCode;

use crate::{InputError, TABLE_ACTIVITY_MAX, TABLE_NAME_BYTES_MAX, mouse_route::MouseLocation};

const TABLE_NAME_INLINE_CAPACITY: usize = 32;
const ROOT_TABLE: &[u8] = b"root";
const PREFIX_TABLE: &[u8] = b"prefix";

const _: () = assert!(TABLE_NAME_BYTES_MAX <= u16::MAX as u32);
const _: () = assert!(TABLE_NAME_INLINE_CAPACITY <= u8::MAX as usize);

#[derive(Clone)]
enum TableNameStorage {
    Inline {
        bytes: [u8; TABLE_NAME_INLINE_CAPACITY],
        len: u8,
    },
    Heap(Box<[u8]>),
}

/// A validated key table name stored inline for names up to 32 bytes and on
/// the heap for longer names.
///
/// Table names are raw bytes with no UTF-8 assumption: non-empty, free of NUL
/// bytes, and at most [`TABLE_NAME_BYTES_MAX`] bytes long.
#[derive(Clone)]
pub struct TableName(TableNameStorage);

impl TableName {
    /// Validates and copies `input` into a `TableName`.
    ///
    /// ```
    /// use multiplexer_input::{InputError, TableName};
    ///
    /// let name = TableName::try_new(b"copy-mode-vi")?;
    /// assert_eq!(name.as_bytes(), b"copy-mode-vi");
    /// assert_eq!(TableName::try_new(b""), Err(InputError::TableNameEmpty));
    /// assert_eq!(
    ///     TableName::try_new(b"a\0b"),
    ///     Err(InputError::TableNameContainsNul),
    /// );
    /// # Ok::<(), InputError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`InputError::TableNameEmpty`],
    /// [`InputError::TableNameContainsNul`], or
    /// [`InputError::TableNameTooLong`] when `input` breaks those rules.
    pub fn try_new(input: &[u8]) -> Result<Self, InputError> {
        validate_table_name(input)?;
        if input.len() <= TABLE_NAME_INLINE_CAPACITY {
            let mut bytes = [0u8; TABLE_NAME_INLINE_CAPACITY];
            bytes[..input.len()].copy_from_slice(input);
            let len = u8::try_from(input.len()).expect("inline table name length fits in u8");
            Ok(Self(TableNameStorage::Inline { bytes, len }))
        } else {
            Ok(Self(TableNameStorage::Heap(input.into())))
        }
    }

    pub(crate) const fn empty() -> Self {
        Self(TableNameStorage::Inline {
            bytes: [0u8; TABLE_NAME_INLINE_CAPACITY],
            len: 0,
        })
    }

    pub fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            TableNameStorage::Inline { bytes, len } => &bytes[..usize::from(*len)],
            TableNameStorage::Heap(bytes) => bytes,
        }
    }

    pub fn len(&self) -> u32 {
        u32::try_from(self.as_bytes().len()).expect("validated table name length fits in u32")
    }

    pub fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }
}

impl PartialEq for TableName {
    fn eq(&self, other: &Self) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl Eq for TableName {}

impl hash::Hash for TableName {
    fn hash<H: hash::Hasher>(&self, state: &mut H) {
        self.as_bytes().hash(state);
    }
}

impl fmt::Debug for TableName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("TableName")
            .field(&String::from_utf8_lossy(self.as_bytes()))
            .finish()
    }
}

pub(crate) fn validate_table_name(input: &[u8]) -> Result<(), InputError> {
    if input.is_empty() {
        return Err(InputError::TableNameEmpty);
    }
    if input.contains(&0) {
        return Err(InputError::TableNameContainsNul);
    }
    let len_u32 = u32::try_from(input.len()).unwrap_or(u32::MAX);
    if len_u32 > TABLE_NAME_BYTES_MAX {
        return Err(InputError::TableNameTooLong {
            len: len_u32,
            max: TABLE_NAME_BYTES_MAX,
        });
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TableActivityEntry {
    name: TableName,
    entered_ms: u64,
}

/// Shared tracker of when each key table was last entered, in milliseconds.
///
/// In tmux, table activity timestamps live on the key tables themselves
/// rather than per client, so entering `"prefix"` on one client refreshes
/// `prefix-timeout` for another. Keep one `TableActivity` across all clients
/// sharing a key-table store.
///
/// [`TableActivity::try_new`] allocates once for its fixed capacity; later
/// [`stamp`] calls never allocate.
///
/// [`stamp`]: TableActivity::stamp
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableActivity {
    entries: Vec<TableActivityEntry>,
    max_tables: u32,
}

impl TableActivity {
    /// Allocates a tracker that holds up to `max_tables` distinct table names.
    ///
    /// # Errors
    ///
    /// Returns [`InputError::TableActivityCapacityZero`] when `max_tables` is
    /// `0`, or [`InputError::TooManyKeyTables`] when it exceeds
    /// [`TABLE_ACTIVITY_MAX`].
    pub fn try_new(max_tables: u32) -> Result<Self, InputError> {
        if max_tables == 0 {
            return Err(InputError::TableActivityCapacityZero);
        }
        if max_tables > TABLE_ACTIVITY_MAX {
            return Err(InputError::TooManyKeyTables {
                count: max_tables,
                max: TABLE_ACTIVITY_MAX,
            });
        }
        Ok(Self {
            entries: Vec::with_capacity(max_tables as usize),
            max_tables,
        })
    }

    /// Records `now_ms` as the last time `table` was entered.
    ///
    /// Updates an existing entry in place or inserts a new one without
    /// allocating.
    ///
    /// ```
    /// use multiplexer_input::{InputError, TableActivity};
    ///
    /// let mut activity = TableActivity::try_new(1)?;
    /// activity.stamp(b"prefix", 100)?;
    /// assert_eq!(activity.entered_ms(b"prefix"), Some(100));
    /// assert_eq!(
    ///     activity.stamp(b"root", 200),
    ///     Err(InputError::TooManyKeyTables { count: 2, max: 1 }),
    /// );
    /// assert!(activity.remove(b"prefix"));
    /// activity.stamp(b"root", 200)?;
    /// assert_eq!(activity.entered_ms(b"root"), Some(200));
    /// # Ok::<(), InputError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a table-name [`InputError`] if an unseen `table` is invalid, or
    /// [`InputError::TooManyKeyTables`] when the tracker is at capacity,
    /// leaving existing entries unchanged.
    pub fn stamp(&mut self, table: &[u8], now_ms: u64) -> Result<(), InputError> {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.name.as_bytes() == table)
        {
            entry.entered_ms = now_ms;
            return Ok(());
        }
        let name = TableName::try_new(table)?;
        if self.entries.len() >= self.max_tables as usize {
            return Err(InputError::TooManyKeyTables {
                count: self.max_tables.saturating_add(1),
                max: self.max_tables,
            });
        }
        self.entries.push(TableActivityEntry {
            name,
            entered_ms: now_ms,
        });
        assert!(
            self.entries.len() <= self.max_tables as usize,
            "table activity entries {} exceeded maximum {}",
            self.entries.len(),
            self.max_tables
        );
        Ok(())
    }

    /// Returns the last timestamp stamped for `table`, or `None` if unseen.
    pub fn entered_ms(&self, table: &[u8]) -> Option<u64> {
        self.entries
            .iter()
            .find(|entry| entry.name.as_bytes() == table)
            .map(|entry| entry.entered_ms)
    }

    /// Removes `table` from the tracker and returns `true` if it was present.
    pub fn remove(&mut self, table: &[u8]) -> bool {
        let Some(pos) = self
            .entries
            .iter()
            .position(|entry| entry.name.as_bytes() == table)
        else {
            return false;
        };
        self.entries.swap_remove(pos);
        true
    }

    pub fn len(&self) -> u32 {
        u32::try_from(self.entries.len()).expect("table activity count fits in u32")
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub const fn capacity(&self) -> u32 {
        self.max_tables
    }

    pub(crate) fn ensure_can_stamp_pair(
        &self,
        first: &[u8],
        second: Option<&[u8]>,
    ) -> Result<(), InputError> {
        validate_table_name(first)?;
        let mut needed = usize::from(self.entered_ms(first).is_none());
        if let Some(other) = second {
            validate_table_name(other)?;
            if other != first && self.entered_ms(other).is_none() {
                needed += 1;
            }
        }
        let total = self.entries.len().saturating_add(needed);
        if total > self.max_tables as usize {
            return Err(InputError::TooManyKeyTables {
                count: u32::try_from(total).unwrap_or(u32::MAX),
                max: self.max_tables,
            });
        }
        Ok(())
    }
}

/// Whether a host drag handler has claimed ongoing mouse drag events.
///
/// Mirrors tmux's `tty.mouse_drag_update` callback being installed during a
/// pane-border, scrollbar, or copy-mode drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DragCapture {
    /// Drag events produce location-specific `MouseDrag` key codes.
    Inactive,
    /// Drag events produce `DRAGGING` (with modifier bits) until the drag ends.
    Active,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum TableKind {
    #[default]
    Default,
    Prefix,
    Custom,
}

/// Saved second-click mouse event returned by [`on_deadline`] when no third
/// click arrived within [`CLICK_TIMEOUT_MS`].
///
/// Pass this value to [`route_double_click`] with the current [`MouseView`].
///
/// [`CLICK_TIMEOUT_MS`]: crate::CLICK_TIMEOUT_MS
/// [`MouseView`]: crate::MouseView
/// [`route_double_click`]: crate::route_double_click
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PendingDoubleClick {
    /// Client column of the second click (0-based).
    pub x: u32,
    /// Client row of the second click (0-based).
    pub y: u32,
    /// Encoded tmux/xterm button and modifier bits of the second click.
    pub b: u32,
    /// Client column of the mouse event preceding the second click (0-based).
    pub lx: u32,
    /// Client row of the mouse event preceding the second click (0-based).
    pub ly: u32,
    /// Encoded button and modifier bits of the preceding mouse event.
    pub lb: u32,
    /// SGR terminator byte (`b'M'`, `b'm'`, or `b' '` when legacy-encoded).
    pub sgr_type: u8,
    /// SGR button and modifier bits, or `0` when `sgr_type` is `b' '`.
    pub sgr_b: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum ClickStage {
    #[default]
    None,
    DoubleClick,
    TripleClick,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MouseState {
    pub(crate) last_x: u32,
    pub(crate) last_y: u32,
    pub(crate) last_b: u32,
    pub(crate) drag_flag: u32,
    pub(crate) drag_capture: bool,
    pub(crate) drag_status: bool,
    pub(crate) drag_x: u32,
    pub(crate) drag_y: u32,
    pub(crate) last_pane: Option<u32>,
    pub(crate) scrolling: bool,
    pub(crate) slider_mpos: Option<u32>,
    pub(crate) click_stage: ClickStage,
    pub(crate) click_deadline_ms: Option<u64>,
    pub(crate) click_button: u32,
    pub(crate) click_loc: MouseLocation,
    pub(crate) click_pane: Option<u32>,
    pub(crate) click_event: Option<PendingDoubleClick>,
}

impl MouseState {
    const fn new() -> Self {
        Self {
            last_x: 0,
            last_y: 0,
            last_b: 0,
            drag_flag: 0,
            drag_capture: false,
            drag_status: false,
            drag_x: 0,
            drag_y: 0,
            last_pane: None,
            scrolling: false,
            slider_mpos: None,
            click_stage: ClickStage::None,
            click_deadline_ms: None,
            click_button: 0,
            click_loc: MouseLocation::Pane,
            click_pane: None,
            click_event: None,
        }
    }
}

/// Per-client key and mouse routing state.
///
/// Holds the active key table, repeat timer, bracketed and heuristic paste
/// state, and mouse drag and click-sequence tracking. All fields live inline
/// with no heap allocations.
///
/// Routing functions ([`route_key`], [`route_mouse`],
/// [`route_mouse_captured`], [`route_double_click`], and [`on_deadline`]) take
/// `&RoutingState` and return an updated value.
///
/// [`route_key`]: crate::route_key
/// [`route_mouse`]: crate::route_mouse
/// [`route_mouse_captured`]: crate::route_mouse_captured
/// [`route_double_click`]: crate::route_double_click
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingState {
    pub(crate) table_kind: TableKind,
    pub(crate) custom_table: TableName,
    pub(crate) repeating: bool,
    pub(crate) repeat_deadline_ms: Option<u64>,
    pub(crate) last_repeat_key: Option<KeyCode>,
    pub(crate) last_activity_ms: Option<u64>,
    pub(crate) bracket_pasting: bool,
    pub(crate) assume_pasting: bool,
    pub(crate) mouse: MouseState,
}

impl Default for RoutingState {
    fn default() -> Self {
        Self::new()
    }
}

impl RoutingState {
    pub const fn new() -> Self {
        Self {
            table_kind: TableKind::Default,
            custom_table: TableName::empty(),
            repeating: false,
            repeat_deadline_ms: None,
            last_repeat_key: None,
            last_activity_ms: None,
            bracket_pasting: false,
            assume_pasting: false,
            mouse: MouseState::new(),
        }
    }

    /// Returns the active key table name.
    ///
    /// When on the default table, an empty `default_table` falls back to
    /// `b"root"`.
    pub fn active_table<'a>(&'a self, default_table: &'a [u8]) -> &'a [u8] {
        let fallback = resolve_default_table(default_table);
        match self.table_kind {
            TableKind::Default => fallback,
            TableKind::Prefix => PREFIX_TABLE,
            TableKind::Custom => self.custom_table.as_bytes(),
        }
    }

    /// Returns `true` if the client is currently in the `"prefix"` key table.
    pub const fn is_prefix(&self) -> bool {
        matches!(self.table_kind, TableKind::Prefix)
    }

    /// Returns `true` if a repeatable binding's repeat window is active.
    pub const fn is_repeating(&self) -> bool {
        self.repeating
    }

    /// Returns the repeat timer deadline in milliseconds while repeating, or
    /// `None`.
    pub const fn repeat_deadline_ms(&self) -> Option<u64> {
        if self.repeating {
            self.repeat_deadline_ms
        } else {
            None
        }
    }

    /// Returns the multi-click timer deadline in milliseconds when armed, or
    /// `None`.
    pub const fn click_deadline_ms(&self) -> Option<u64> {
        self.mouse.click_deadline_ms
    }

    /// Returns the earlier of the active repeat and click deadlines, in
    /// milliseconds.
    ///
    /// Arm a host timer for this timestamp and call [`on_deadline`] when the
    /// clock reaches it. Does not include `prefix-timeout`, which [`route_key`]
    /// checks lazily on the next key.
    ///
    /// [`route_key`]: crate::route_key
    pub const fn next_deadline_ms(&self) -> Option<u64> {
        min_optional(self.repeat_deadline_ms(), self.click_deadline_ms())
    }

    /// Returns `true` if a mouse drag is in progress.
    pub const fn is_dragging(&self) -> bool {
        self.mouse.drag_flag != 0
    }

    /// Returns the pane id locked to an active non-status drag, if any.
    pub const fn last_mouse_pane(&self) -> Option<u32> {
        self.mouse.last_pane
    }

    /// Overwrites the stored previous mouse position and raw button bits.
    ///
    /// Use this when an overlay such as a menu or popup consumes a raw mouse
    /// event outside [`route_mouse`] so a later drag or legacy release still
    /// sees the prior coordinates and button mask.
    ///
    /// [`route_mouse`]: crate::route_mouse
    pub const fn set_last_mouse(&mut self, x: u32, y: u32, b: u32) {
        self.mouse.last_x = x;
        self.mouse.last_y = y;
        self.mouse.last_b = b;
    }

    /// Returns a copy with active drag state cleared.
    ///
    /// Clears drag progress, [`DragCapture`], scrollbar dragging, and the
    /// locked drag pane while keeping key-table and click-sequence state.
    #[must_use]
    pub fn with_mouse_drag_cleared(&self) -> Self {
        let mut next = self.clone();
        next.mouse.drag_flag = 0;
        next.mouse.drag_capture = false;
        next.mouse.scrolling = false;
        next.mouse.slider_mpos = None;
        next.mouse.last_pane = None;
        next
    }

    /// Returns `true` between `PASTE_START` and `PASTE_END` markers.
    pub const fn is_bracket_pasting(&self) -> bool {
        self.bracket_pasting
    }

    /// Returns `true` when rapid key timing has engaged `assume-paste-time`.
    pub const fn is_assume_pasting(&self) -> bool {
        self.assume_pasting
    }

    /// Returns a copy switched to `table` without updating [`TableActivity`].
    #[must_use]
    pub fn with_table(&self, table: TableName) -> Self {
        let mut next = self.clone();
        next.assign_table(table);
        next
    }

    /// Returns a copy switched to `table` after stamping `table_activity`.
    ///
    /// # Errors
    ///
    /// Returns [`InputError::TooManyKeyTables`] when `table_activity` is full
    /// and does not already contain `table`.
    pub fn set_table(
        &self,
        table: TableName,
        table_activity: &mut TableActivity,
        now_ms: u64,
    ) -> Result<Self, InputError> {
        table_activity.stamp(table.as_bytes(), now_ms)?;
        let mut next = self.clone();
        next.assign_table(table);
        Ok(next)
    }

    /// Returns a copy reset to `default_table` after stamping
    /// `table_activity`.
    ///
    /// An empty `default_table` resolves to `b"root"`.
    ///
    /// # Errors
    ///
    /// Returns a table-name [`InputError`] if a non-empty `default_table` is
    /// invalid, or [`InputError::TooManyKeyTables`] when `table_activity` is
    /// full.
    pub fn with_default_table(
        &self,
        default_table: &[u8],
        table_activity: &mut TableActivity,
        now_ms: u64,
    ) -> Result<Self, InputError> {
        let mut next = self.clone();
        next.reset_to_default_table(default_table, table_activity, now_ms)?;
        Ok(next)
    }

    /// Returns a copy with [`DragCapture`] set to `capture`.
    #[must_use]
    pub fn with_drag_capture(&self, capture: DragCapture) -> Self {
        let mut next = self.clone();
        next.mouse.drag_capture = match capture {
            DragCapture::Inactive => false,
            DragCapture::Active => true,
        };
        next
    }

    fn assign_table(&mut self, table: TableName) {
        if table.as_bytes() == PREFIX_TABLE {
            self.table_kind = TableKind::Prefix;
        } else {
            self.table_kind = TableKind::Custom;
            self.custom_table = table;
        }
    }

    pub(crate) fn reset_to_default_table(
        &mut self,
        default_table: &[u8],
        table_activity: &mut TableActivity,
        now_ms: u64,
    ) -> Result<(), InputError> {
        table_activity.stamp(resolve_default_table(default_table), now_ms)?;
        self.table_kind = TableKind::Default;
        Ok(())
    }

    pub(crate) fn enter_prefix(
        &mut self,
        table_activity: &mut TableActivity,
        now_ms: u64,
    ) -> Result<(), InputError> {
        table_activity.stamp(PREFIX_TABLE, now_ms)?;
        self.table_kind = TableKind::Prefix;
        Ok(())
    }

    pub(crate) fn is_default_table(&self, default_table: &[u8]) -> bool {
        self.active_table(default_table) == resolve_default_table(default_table)
    }
}

/// Result of [`on_deadline`]: what expired and the updated [`RoutingState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadlineOutcome {
    /// `true` if a repeat window expired and reset the client to the default
    /// table.
    pub repeat_expired: bool,
    /// Saved second-click event ready for [`route_double_click`] if the click
    /// timer expired without a third click.
    ///
    /// [`route_double_click`]: crate::route_double_click
    pub double_click: Option<PendingDoubleClick>,
    pub state: RoutingState,
    /// Next repeat or click deadline still armed in milliseconds, if any.
    pub next_deadline_ms: Option<u64>,
}

/// Advance repeat and click timers to `now_ms`.
///
/// Call this when the host clock reaches `state.next_deadline_ms()`. When a
/// repeat timer expires (`now_ms >= deadline`), the client returns to
/// `default_table` (or `b"root"` when empty), `table_activity` is stamped at
/// `now_ms`, and [`DeadlineOutcome::repeat_expired`] is `true`. When a
/// second-click timer expires without a third click,
/// [`DeadlineOutcome::double_click`] returns the [`PendingDoubleClick`] to
/// pass to [`route_double_click`].
///
/// Does not expire `prefix-timeout`; [`route_key`] checks that lazily on the
/// next key. Never allocates.
///
/// [`route_double_click`]: crate::route_double_click
/// [`route_key`]: crate::route_key
///
/// # Example
///
/// ```
/// use multiplexer_input::{
///     KeyContext, KeyOptions, RoutingState, TABLE_ACTIVITY_MAX, TableActivity,
///     on_deadline, route_key,
/// };
/// # use multiplexer_state::keys::{
/// #     BINDINGS_PER_TABLE_MAX, BindRequest, COMMAND_BYTES_MAX, Limits,
/// #     NOTE_BYTES_MAX, Repeat, Store, TABLE_NAME_BYTES_MAX, TABLES_MAX,
/// #     TOTAL_BYTES_MAX,
/// # };
/// # use multiplexer_text::key::{KeyCode, KeyParse};
/// # let limits = Limits {
/// #     tables: TABLES_MAX,
/// #     bindings_per_table: BINDINGS_PER_TABLE_MAX,
/// #     table_name_bytes: TABLE_NAME_BYTES_MAX,
/// #     note_bytes: NOTE_BYTES_MAX,
/// #     command_bytes: COMMAND_BYTES_MAX,
/// #     total_bytes: TOTAL_BYTES_MAX,
/// # };
/// # let mut tables = Store::try_new(limits).unwrap();
/// # tables.bind_key(BindRequest {
/// #     table: b"prefix",
/// #     key: b"Left",
/// #     note: None,
/// #     repeat: Repeat::Yes,
/// #     command: Some(b"select-pane -L"),
/// # });
/// # let parse = |raw: &[u8]| match KeyCode::parse(raw) {
/// #     KeyParse::Key(k) => k,
/// #     KeyParse::Unknown => panic!("bad key"),
/// # };
///
/// let mut activity = TableActivity::try_new(TABLE_ACTIVITY_MAX)?;
/// let opts = KeyOptions::tmux_defaults();
/// let ctx = KeyContext::for_pane(Some(0));
/// let p = route_key(
///     &RoutingState::new(),
///     &mut activity,
///     parse(b"C-b"),
///     100,
///     &ctx,
///     &opts,
///     &tables,
/// )?;
/// let r = route_key(
///     &p.state,
///     &mut activity,
///     parse(b"Left"),
///     150,
///     &ctx,
///     &opts,
///     &tables,
/// )?;
/// assert_eq!(r.next_deadline_ms, Some(650));
///
/// let early = on_deadline(&r.state, &mut activity, opts.key_table, 400)?;
/// assert!(!early.repeat_expired);
/// assert!(early.state.is_repeating());
///
/// let due = on_deadline(&early.state, &mut activity, opts.key_table, 650)?;
/// assert!(due.repeat_expired);
/// assert!(!due.state.is_repeating());
/// assert_eq!(due.next_deadline_ms, None);
/// # Ok::<(), multiplexer_input::InputError>(())
/// ```
///
/// # Errors
///
/// Returns [`InputError`] if expiring a repeat timer needs to stamp an invalid
/// `default_table` or `table_activity` has no room for it, leaving
/// `table_activity` untouched.
pub fn on_deadline(
    state: &RoutingState,
    table_activity: &mut TableActivity,
    default_table: &[u8],
    now_ms: u64,
) -> Result<DeadlineOutcome, InputError> {
    let mut next = state.clone();
    let mut repeat_expired = false;
    let mut double_click = None;

    if next.repeating
        && next
            .repeat_deadline_ms
            .is_some_and(|deadline| now_ms >= deadline)
    {
        next.reset_to_default_table(default_table, table_activity, now_ms)?;
        next.repeating = false;
        next.repeat_deadline_ms = None;
        repeat_expired = true;
    }

    if next
        .mouse
        .click_deadline_ms
        .is_some_and(|deadline| now_ms >= deadline)
    {
        next.mouse.click_deadline_ms = None;
        if next.mouse.click_stage == ClickStage::TripleClick {
            double_click = next.mouse.click_event;
            assert!(
                double_click.is_some(),
                "triple-click timer expired without saved click event"
            );
        }
        next.mouse.click_stage = ClickStage::None;
    }

    let next_deadline_ms = next.next_deadline_ms();
    Ok(DeadlineOutcome {
        repeat_expired,
        double_click,
        state: next,
        next_deadline_ms,
    })
}

const fn resolve_default_table(default_table: &[u8]) -> &[u8] {
    if default_table.is_empty() {
        ROOT_TABLE
    } else {
        default_table
    }
}

const fn min_optional(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(x), Some(y)) => {
            if x <= y {
                Some(x)
            } else {
                Some(y)
            }
        }
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}
