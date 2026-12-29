use multiplexer_state::keys::{BindingView, DEFAULT_PREFIX, Repeat, Store};
use multiplexer_text::key::{
    FOCUS_IN, FOCUS_OUT, KeyCode, MOUSEMOVE_BORDER, MOUSEMOVE_PANE, MOUSEMOVE_STATUS,
    MOUSEMOVE_STATUS_LEFT, MOUSEMOVE_STATUS_RIGHT, PASTE_END, PASTE_START, REPORT_DARK_THEME,
    REPORT_LIGHT_THEME,
};

use crate::{InputError, KEY_SENT, RoutingState, TABLE_LOOKUP_STEPS_MAX, TableActivity};

const ROOT_TABLE: &[u8] = b"root";
const PREFIX_TABLE: &[u8] = b"prefix";
const MOUSEMOVE_STATUS_DEFAULT: u64 = MOUSEMOVE_PANE + 4;
const ASSUME_PASTE_MAX_GAP_MS: u64 = 1_000;

/// Session and client options that control [`route_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyOptions<'src> {
    /// Primary prefix key (tmux `prefix`, default `C-b`). `KeyCode::NONE`
    /// disables it.
    pub prefix: KeyCode,
    /// Secondary prefix key (tmux `prefix2`, default `KeyCode::NONE`).
    pub prefix2: KeyCode,
    /// Default key table name (tmux `key-table`). Empty falls back to
    /// `b"root"`.
    pub key_table: &'src [u8],
    /// Repeat window in milliseconds for `-r` bindings (tmux `repeat-time`,
    /// default `500`). `0` disables repeating.
    pub repeat_time_ms: u32,
    /// First-step repeat window in milliseconds when entering repeat or
    /// switching repeat keys (tmux `initial-repeat-time`). `0` uses
    /// `repeat_time_ms`.
    pub initial_repeat_time_ms: u32,
    /// Maximum age in milliseconds of the `"prefix"` table entry before the
    /// next key falls back to the default table (tmux `prefix-timeout`). `0`
    /// disables the timeout; ignored while repeating a `-r` binding.
    pub prefix_timeout_ms: u32,
    /// Inter-key gap threshold in milliseconds for heuristic paste detection
    /// (tmux `assume-paste-time`, default `1`, capped at 1000 ms). `0`
    /// disables it.
    pub assume_paste_time_ms: u32,
    /// Whether mouse key bindings are enabled (tmux `mouse`). When `false`,
    /// mouse key codes skip key tables and forward to the pane.
    pub mouse: bool,
    /// Whether the client terminal supports bracketed paste (tmux `enbp`).
    /// When `true`, `assume_paste_time_ms` is disabled.
    pub terminal_bracketed_paste: bool,
}

impl KeyOptions<'static> {
    /// Returns tmux's default key routing options.
    ///
    /// Uses `C-b` as `prefix`, `b"root"` as `key_table`, 500 ms
    /// `repeat_time_ms`, 1 ms `assume_paste_time_ms`, and `mouse` disabled.
    pub const fn tmux_defaults() -> Self {
        Self {
            prefix: DEFAULT_PREFIX,
            prefix2: KeyCode::NONE,
            key_table: ROOT_TABLE,
            repeat_time_ms: 500,
            initial_repeat_time_ms: 0,
            prefix_timeout_ms: 0,
            assume_paste_time_ms: 1,
            mouse: false,
            terminal_bracketed_paste: false,
        }
    }
}

impl Default for KeyOptions<'static> {
    fn default() -> Self {
        Self::tmux_defaults()
    }
}

impl KeyOptions<'_> {
    pub(crate) const fn default_table(&self) -> &[u8] {
        if self.key_table.is_empty() {
            ROOT_TABLE
        } else {
            self.key_table
        }
    }
}

/// Target pane and client flags supplied to [`route_key`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyContext<'src> {
    /// Target pane id, or `None` when no pane can receive forwarded input.
    pub pane: Option<u32>,
    /// Key table of the pane's active mode (such as `b"copy-mode"` or
    /// `b"copy-mode-vi"`), consulted ahead of the default table while the
    /// client is on its default table.
    pub pane_mode_table: Option<&'src [u8]>,
    /// `true` if the pane captures all non-mouse keys directly when live and
    /// not in a mode.
    pub pane_capture_all_keys: bool,
    /// `true` if the pane process has exited; disables
    /// `pane_capture_all_keys`.
    pub pane_exited: bool,
    /// `true` for a read-only client: drops mouse keys and suppresses
    /// forwarding or pasting to a pane, while still matching key tables.
    pub read_only: bool,
}

impl KeyContext<'static> {
    /// Returns a writable, non-mode context targeting `pane`.
    pub const fn for_pane(pane: Option<u32>) -> Self {
        Self {
            pane,
            pane_mode_table: None,
            pane_capture_all_keys: false,
            pane_exited: false,
            read_only: false,
        }
    }
}

/// Action returned by [`route_key`] for the host to carry out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction<'tables> {
    /// Execute a matched key binding from the key-table store.
    ///
    /// Lookups use [`Store::binding_for_routing`] so routing never parses
    /// built-in defaults; call [`BindingView::resolved_commands`] or
    /// [`BindingView::shared_commands`] to obtain pre-parsed commands.
    RunBinding {
        binding: BindingView<'tables>,
        /// `true` if the repeat window is armed after this match.
        repeating: bool,
    },
    /// Deliver `key` to `pane`.
    SendToPane { pane: u32, key: KeyCode },
    /// Deliver `key` to `pane` as pasted input during bracketed paste or
    /// `assume-paste-time`.
    PasteToPane { pane: u32, key: KeyCode },
    /// Discard the key (theme reports, `KeyCode::UNKNOWN`, entering `"prefix"`,
    /// an unbound key in a non-default table, or a read-only / pane-less
    /// forward).
    Drop,
}

/// Result of [`route_key`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyOutcome<'tables> {
    pub action: KeyAction<'tables>,
    pub state: RoutingState,
    /// Next repeat or click deadline in milliseconds, if any.
    pub next_deadline_ms: Option<u64>,
    /// `true` when the active key table or repeat state changed and status
    /// lines should redraw.
    pub redraw_status: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveSlot<'src> {
    Client,
    Mode(&'src [u8]),
    Default,
}

enum TableStep<'tables> {
    Done(KeyAction<'tables>),
    RetryDefault { reset_first: bool },
}

/// Route one key or mouse-derived key code through paste detection and key
/// tables.
///
/// Mirrors tmux's `server_client_key_callback`:
///
/// 1. Theme reports (`REPORT_LIGHT_THEME`, `REPORT_DARK_THEME`) drop without
///    updating activity time.
/// 2. `KeyCode::UNKNOWN` and mouse keys on a read-only client drop; mouse keys
///    with `options.mouse == false` forward straight to the pane.
/// 3. Keys between `PASTE_START` and `PASTE_END` (or rapid non-mouse,
///    non-focus keys without [`KEY_SENT`] when `assume_paste_time_ms` triggers)
///    return [`KeyAction::PasteToPane`].
/// 4. Live panes with `pane_capture_all_keys` (when not in a mode) and focus
///    events (`FOCUS_IN`, `FOCUS_OUT`) forward directly to the pane.
/// 5. A due repeat timer expires, then `key` is normalized and looked up across
///    at most [`TABLE_LOOKUP_STEPS_MAX`] passes: prefix keys enter `"prefix"`
///    unless already there, each table tries exact key then `KeyCode::ANY`,
///    `prefix_timeout_ms` is checked lazily against `table_activity`, and
///    misses or non-repeating keys during repeat fall back to the default
///    table. Unbound keys in a non-default table drop; unbound keys in the
///    default table and unmodified mouse-move keys forward to the pane.
///
/// Allocates nothing. Matched bindings come from
/// [`Store::binding_for_routing`], so [`BindingView::commands`] may be empty
/// for a built-in default until [`BindingView::resolved_commands`] or
/// [`BindingView::shared_commands`] is called.
///
/// # Example
///
/// ```
/// use multiplexer_input::{
///     KeyAction, KeyContext, KeyOptions, RoutingState, TABLE_ACTIVITY_MAX,
///     TableActivity, route_key,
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
/// #     table: b"copy-mode-vi",
/// #     key: b"j",
/// #     note: None,
/// #     repeat: Repeat::No,
/// #     command: Some(b"send-keys -X cursor-down"),
/// # });
/// # let parse = |raw: &[u8]| match KeyCode::parse(raw) {
/// #     KeyParse::Key(k) => k,
/// #     KeyParse::Unknown => panic!("bad key"),
/// # };
///
/// let mut activity = TableActivity::try_new(TABLE_ACTIVITY_MAX)?;
/// let opts = KeyOptions::tmux_defaults();
/// let ctx = KeyContext {
///     pane: Some(1),
///     pane_mode_table: Some(b"copy-mode-vi"),
///     ..KeyContext::for_pane(Some(1))
/// };
///
/// let hit = route_key(
///     &RoutingState::new(),
///     &mut activity,
///     parse(b"j"),
///     100,
///     &ctx,
///     &opts,
///     &tables,
/// )?;
/// let KeyAction::RunBinding { binding, repeating } = hit.action else {
///     panic!("expected binding");
/// };
/// assert_eq!(binding.command, b"send-keys -X cursor-down");
/// assert!(!repeating);
///
/// let miss = route_key(
///     &hit.state,
///     &mut activity,
///     parse(b"z"),
///     200,
///     &ctx,
///     &opts,
///     &tables,
/// )?;
/// assert_eq!(miss.action, KeyAction::Drop);
/// # Ok::<(), multiplexer_input::InputError>(())
/// ```
///
/// # Errors
///
/// Returns [`InputError`] if stamping a key table in `table_activity` fails
/// (invalid `options.key_table` or `table_activity` at capacity), leaving
/// `table_activity` unchanged.
pub fn route_key<'tables>(
    state: &RoutingState,
    table_activity: &mut TableActivity,
    key: KeyCode,
    now_ms: u64,
    context: &KeyContext<'_>,
    options: &KeyOptions<'_>,
    tables: &'tables Store,
) -> Result<KeyOutcome<'tables>, InputError> {
    let mut next = state.clone();

    if key.raw() == REPORT_LIGHT_THEME || key.raw() == REPORT_DARK_THEME {
        return Ok(finish(KeyAction::Drop, next));
    }

    let prev_activity_ms = next.last_activity_ms;
    next.last_activity_ms = Some(now_ms);

    if key == KeyCode::UNKNOWN {
        return Ok(finish(KeyAction::Drop, next));
    }

    if key.is_mouse() && context.read_only {
        return Ok(finish(KeyAction::Drop, next));
    }

    if key.is_mouse() && !options.mouse {
        return Ok(finish(forward_or_drop(context, key), next));
    }

    if check_bracket_paste(&mut next, key) {
        return Ok(finish(paste_or_drop(context, key), next));
    }

    if is_assume_paste_candidate(key)
        && check_assume_paste(&mut next, prev_activity_ms, now_ms, options)
    {
        return Ok(finish(paste_or_drop(context, key), next));
    }

    if context.pane.is_some()
        && context.pane_capture_all_keys
        && !context.pane_exited
        && !key.is_mouse()
        && context.pane_mode_table.is_none()
    {
        return Ok(finish(forward_or_drop(context, key), next));
    }

    if key.raw() == FOCUS_IN || key.raw() == FOCUS_OUT {
        return Ok(finish(forward_or_drop(context, key), next));
    }

    let key0 = key.normalize();
    let default_table = options.default_table();
    let prefix_after_reset = is_prefix_match(key0, options);
    if prefix_after_reset {
        table_activity.ensure_can_stamp_pair(default_table, Some(PREFIX_TABLE))?;
    }

    let mut redraw_status = expire_repeat_if_due(&mut next, table_activity, default_table, now_ms)?;
    let action = route_through_tables(
        &mut next,
        table_activity,
        key,
        key0,
        now_ms,
        context,
        options,
        tables,
        &mut redraw_status,
    )?;
    Ok(finish_with_status(action, next, redraw_status))
}

#[expect(
    clippy::too_many_arguments,
    reason = "routes one key through table fallback steps while tracking status redraw"
)]
fn route_through_tables<'tables>(
    state: &mut RoutingState,
    table_activity: &mut TableActivity,
    key: KeyCode,
    key0: KeyCode,
    now_ms: u64,
    context: &KeyContext<'_>,
    options: &KeyOptions<'_>,
    tables: &'tables Store,
    redraw_status: &mut bool,
) -> Result<KeyAction<'tables>, InputError> {
    let default_table = options.default_table();
    let mut slot = initial_table_slot(state, context, default_table);
    let mut first_was_default = slot_is_default(state, slot, default_table);

    for _ in 0..TABLE_LOOKUP_STEPS_MAX {
        let current_name = resolve_slot_name(state, slot, default_table);
        if is_prefix_match(key0, options) && current_name != PREFIX_TABLE {
            state.enter_prefix(table_activity, now_ms)?;
            *redraw_status = true;
            return Ok(KeyAction::Drop);
        }

        let repeating_at_entry = state.repeating;
        match lookup_one_table(
            state,
            table_activity,
            slot,
            first_was_default,
            repeating_at_entry,
            key,
            key0,
            now_ms,
            context,
            options,
            tables,
            redraw_status,
        )? {
            TableStep::Done(action) => return Ok(action),
            TableStep::RetryDefault { reset_first } => {
                slot = ActiveSlot::Default;
                if reset_first {
                    first_was_default = true;
                }
            }
        }
    }

    Ok(KeyAction::Drop)
}

#[expect(
    clippy::too_many_arguments,
    reason = "looks up one key table matching server_client_key_callback"
)]
fn lookup_one_table<'tables>(
    state: &mut RoutingState,
    table_activity: &mut TableActivity,
    slot: ActiveSlot<'_>,
    first_was_default: bool,
    repeating_at_entry: bool,
    key: KeyCode,
    key0: KeyCode,
    now_ms: u64,
    context: &KeyContext<'_>,
    options: &KeyOptions<'_>,
    tables: &'tables Store,
    redraw_status: &mut bool,
) -> Result<TableStep<'tables>, InputError> {
    let default_table = options.default_table();
    let current_is_default = slot_is_default(state, slot, default_table);

    for lookup_key in [key0, KeyCode::ANY] {
        let current_name = resolve_slot_name(state, slot, default_table);
        let binding = tables.binding_for_routing(current_name, lookup_key);

        if is_prefix_timed_out(table_activity, current_name, now_ms, options) {
            let keep_for_repeat =
                state.repeating && binding.is_some_and(|found| found.repeat == Repeat::Yes);
            if !keep_for_repeat {
                state.reset_to_default_table(default_table, table_activity, now_ms)?;
                *redraw_status = true;
                return Ok(TableStep::RetryDefault { reset_first: true });
            }
        }

        if let Some(found) = binding {
            if state.repeating && found.repeat == Repeat::No {
                state.reset_to_default_table(default_table, table_activity, now_ms)?;
                state.repeating = false;
                state.repeat_deadline_ms = None;
                *redraw_status = true;
                return Ok(TableStep::RetryDefault { reset_first: true });
            }
            let action = apply_matched_binding(state, table_activity, found, now_ms, options)?;
            *redraw_status = true;
            return Ok(TableStep::Done(action));
        }

        if lookup_key == KeyCode::ANY {
            break;
        }
    }

    if is_unmodified_mouse_move(key) {
        return Ok(TableStep::Done(forward_or_drop(context, key)));
    }

    if !current_is_default || state.repeating {
        let was_repeating = state.repeating;
        state.reset_to_default_table(default_table, table_activity, now_ms)?;
        state.repeating = false;
        state.repeat_deadline_ms = None;
        *redraw_status = true;
        return Ok(TableStep::RetryDefault {
            reset_first: was_repeating,
        });
    }

    if !first_was_default && !repeating_at_entry {
        state.reset_to_default_table(default_table, table_activity, now_ms)?;
        *redraw_status = true;
        return Ok(TableStep::Done(KeyAction::Drop));
    }

    Ok(TableStep::Done(forward_or_drop(context, key)))
}

fn apply_matched_binding<'tables>(
    state: &mut RoutingState,
    table_activity: &mut TableActivity,
    binding: BindingView<'tables>,
    now_ms: u64,
    options: &KeyOptions<'_>,
) -> Result<KeyAction<'tables>, InputError> {
    let repeat_ms = compute_repeat_ms(state, binding, options);
    if repeat_ms != 0 {
        state.repeating = true;
        state.last_repeat_key = Some(binding.key);
        state.repeat_deadline_ms = Some(now_ms.saturating_add(u64::from(repeat_ms)));
    } else {
        state.reset_to_default_table(options.default_table(), table_activity, now_ms)?;
        state.repeating = false;
        state.repeat_deadline_ms = None;
    }
    Ok(KeyAction::RunBinding {
        binding,
        repeating: repeat_ms != 0,
    })
}

fn compute_repeat_ms(
    state: &RoutingState,
    binding: BindingView<'_>,
    options: &KeyOptions<'_>,
) -> u32 {
    if binding.repeat == Repeat::No || options.repeat_time_ms == 0 {
        return 0;
    }
    if (!state.repeating || state.last_repeat_key != Some(binding.key))
        && options.initial_repeat_time_ms != 0
    {
        return options.initial_repeat_time_ms;
    }
    options.repeat_time_ms
}

fn initial_table_slot<'src>(
    state: &RoutingState,
    context: &KeyContext<'src>,
    default_table: &[u8],
) -> ActiveSlot<'src> {
    if state.is_default_table(default_table)
        && context.pane.is_some()
        && let Some(mode_table) = context.pane_mode_table
    {
        return ActiveSlot::Mode(mode_table);
    }
    ActiveSlot::Client
}

fn resolve_slot_name<'a>(
    state: &'a RoutingState,
    slot: ActiveSlot<'a>,
    default_table: &'a [u8],
) -> &'a [u8] {
    match slot {
        ActiveSlot::Client => state.active_table(default_table),
        ActiveSlot::Mode(mode_table) => mode_table,
        ActiveSlot::Default => default_table,
    }
}

fn slot_is_default(state: &RoutingState, slot: ActiveSlot<'_>, default_table: &[u8]) -> bool {
    resolve_slot_name(state, slot, default_table) == default_table
}

fn is_prefix_match(key0: KeyCode, options: &KeyOptions<'_>) -> bool {
    if key0 == KeyCode::NONE {
        return false;
    }
    let primary = options.prefix.normalize();
    let secondary = options.prefix2.normalize();
    (primary != KeyCode::NONE && key0 == primary)
        || (secondary != KeyCode::NONE && key0 == secondary)
}

fn is_prefix_timed_out(
    table_activity: &TableActivity,
    current_name: &[u8],
    now_ms: u64,
    options: &KeyOptions<'_>,
) -> bool {
    if options.prefix_timeout_ms == 0 || current_name != PREFIX_TABLE {
        return false;
    }
    match table_activity.entered_ms(PREFIX_TABLE) {
        Some(entered_ms) => {
            now_ms.saturating_sub(entered_ms) > u64::from(options.prefix_timeout_ms)
        }
        None => true,
    }
}

fn expire_repeat_if_due(
    state: &mut RoutingState,
    table_activity: &mut TableActivity,
    default_table: &[u8],
    now_ms: u64,
) -> Result<bool, InputError> {
    if state.repeating
        && state
            .repeat_deadline_ms
            .is_some_and(|deadline| now_ms >= deadline)
    {
        state.reset_to_default_table(default_table, table_activity, now_ms)?;
        state.repeating = false;
        state.repeat_deadline_ms = None;
        return Ok(true);
    }
    Ok(false)
}

fn check_bracket_paste(state: &mut RoutingState, key: KeyCode) -> bool {
    if key.base() == PASTE_START {
        state.bracket_pasting = true;
        return false;
    }
    if key.base() == PASTE_END {
        state.bracket_pasting = false;
        return false;
    }
    state.bracket_pasting
}

fn is_assume_paste_candidate(key: KeyCode) -> bool {
    !key.is_mouse()
        && key.raw() != FOCUS_IN
        && key.raw() != FOCUS_OUT
        && (key.raw() & KEY_SENT) == 0
}

fn check_assume_paste(
    state: &mut RoutingState,
    prev_activity_ms: Option<u64>,
    now_ms: u64,
    options: &KeyOptions<'_>,
) -> bool {
    if state.bracket_pasting
        || options.assume_paste_time_ms == 0
        || options.terminal_bracketed_paste
    {
        return false;
    }
    let Some(prev) = prev_activity_ms else {
        return false;
    };
    let max_gap_ms = u64::from(options.assume_paste_time_ms).min(ASSUME_PASTE_MAX_GAP_MS);
    if now_ms >= prev && now_ms - prev < max_gap_ms {
        if state.assume_pasting {
            return true;
        }
        state.assume_pasting = true;
        return false;
    }
    state.assume_pasting = false;
    false
}

const fn is_unmodified_mouse_move(key: KeyCode) -> bool {
    matches!(
        key.raw(),
        MOUSEMOVE_PANE
            | MOUSEMOVE_STATUS
            | MOUSEMOVE_STATUS_LEFT
            | MOUSEMOVE_STATUS_RIGHT
            | MOUSEMOVE_STATUS_DEFAULT
            | MOUSEMOVE_BORDER
    )
}

const fn forward_or_drop<'tables>(context: &KeyContext<'_>, key: KeyCode) -> KeyAction<'tables> {
    if context.read_only {
        return KeyAction::Drop;
    }
    match context.pane {
        Some(pane) => KeyAction::SendToPane { pane, key },
        None => KeyAction::Drop,
    }
}

const fn paste_or_drop<'tables>(context: &KeyContext<'_>, key: KeyCode) -> KeyAction<'tables> {
    if context.read_only {
        return KeyAction::Drop;
    }
    match context.pane {
        Some(pane) => KeyAction::PasteToPane { pane, key },
        None => KeyAction::Drop,
    }
}

fn finish(action: KeyAction<'_>, state: RoutingState) -> KeyOutcome<'_> {
    finish_with_status(action, state, false)
}

fn finish_with_status(
    action: KeyAction<'_>,
    state: RoutingState,
    redraw_status: bool,
) -> KeyOutcome<'_> {
    let next_deadline_ms = state.next_deadline_ms();
    KeyOutcome {
        action,
        state,
        next_deadline_ms,
        redraw_status,
    }
}
