//! tmux key tables, default bindings, `list-keys`, `send-keys` and key
//! encoding.
//!
//! [`Store`] holds bounded key tables and can start preloaded with tmux's
//! 308 default bindings across 5 tables (`prefix`, `root`, `copy-mode`,
//! `copy-mode-vi` and `move`). [`send_keys`] and [`send_prefix`] encode key
//! commands into pane input bytes, and [`encode_key`] encodes a single
//! [`KeyCode`].

mod defaults;
mod encode;
mod format;

use std::{
    borrow::Cow,
    cmp::Ordering,
    error::Error,
    fmt,
    sync::{Arc, OnceLock},
};

use multiplexer_lang::{Command, ParseContext, ParseEnv, parse_string, print_escaped};
use multiplexer_text::{
    key::{CTRL, KeyCode, KeyFormat, KeyParse, META, SHIFT},
    vis, width,
};

use defaults::DEFAULT_BINDINGS;
pub use encode::{
    BracketedPasteMode, CursorKeyMode, EncodeOutcome, ExtendedKeysFormat, ExtendedKeysMode,
    KeypadMode, PaneKeyModes, encode_key, encode_literal_text, parse_hex_literal,
};
use format::{LookupUse, OutputBudget, VarValue};

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());
const _: () = assert!(TABLE_NAME_BYTES_MAX <= TOTAL_BYTES_MAX);
const _: () = assert!(NOTE_BYTES_MAX <= TOTAL_BYTES_MAX);
const _: () = assert!(COMMAND_BYTES_MAX <= TOTAL_BYTES_MAX);
const _: () = assert!(PREFIX_BYTES_MAX <= LIST_OUTPUT_BYTES_MAX);
const _: () = assert!(TOTAL_BYTES_MAX <= LIST_OUTPUT_BYTES_MAX);
const _: () = assert!(FORMAT_BYTES_MAX <= LIST_OUTPUT_BYTES_MAX);
const _: () = assert!(FORMAT_BYTES_MAX <= FORMAT_STEPS_MAX);
const _: () = assert!(SEND_BYTES_MAX >= COMMAND_BYTES_MAX);
const _: () = assert!(TABLES_MAX >= 5);
const _: () = assert!(BINDINGS_PER_TABLE_MAX >= 308);
const _: () = assert!(DEFAULT_BINDINGS.len() == 308);
const _: () = assert!(size_of::<BindingRecord>() <= 32);
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<Store>();
};

/// Maximum key tables a [`Store`] may hold (256).
pub const TABLES_MAX: u32 = 256;
/// Maximum active bindings in one key table (4,096).
pub const BINDINGS_PER_TABLE_MAX: u32 = 4_096;
/// Maximum byte length of a key table name (1,024).
pub const TABLE_NAME_BYTES_MAX: u32 = 1_024;
/// Maximum byte length of a binding note (4,096).
pub const NOTE_BYTES_MAX: u32 = 4_096;
/// Maximum byte length of a binding command string (65,536).
pub const COMMAND_BYTES_MAX: u32 = 65_536;
/// Maximum live bytes across all table names, notes and commands (4 MiB).
pub const TOTAL_BYTES_MAX: u32 = 4_194_304;
/// Maximum byte length of a `list-keys -P` prefix override (4,096).
pub const PREFIX_BYTES_MAX: u32 = 4_096;
/// Maximum total output bytes produced by one [`Store::list_keys`] call
/// (16 MiB).
pub const LIST_OUTPUT_BYTES_MAX: u32 = 16_777_216;
/// Maximum byte length of a `list-keys -F` or `send-keys -N` format string
/// (65,536).
pub const FORMAT_BYTES_MAX: u32 = 65_536;
/// Maximum evaluation steps per format expansion in [`Store::list_keys`] or
/// [`send_keys`] (1,000,000).
pub const FORMAT_STEPS_MAX: u32 = 1_000_000;
/// Maximum input or output bytes in one [`send_keys`] call (1 MiB).
pub const SEND_BYTES_MAX: u32 = 1_048_576;

/// Default tmux prefix key (`C-b`).
pub const DEFAULT_PREFIX: KeyCode = KeyCode::from_raw(0x0000_2000_0000_0062);

const ROOT_TABLE: &[u8] = b"root";
const PREFIX_TABLE: &[u8] = b"prefix";
const COMPACT_MIN_BYTES: usize = 8_192;
const COMPACT_MIN_PARSED: usize = 512;
const NO_SPAN: u32 = u32::MAX;
const NO_PARSED: u32 = u32::MAX;
const DEFAULT_PARSED_TAG: u32 = 1 << 31;

/// Capacity caps passed to [`Store::try_new`] and [`Store::try_with_defaults`].
///
/// Every field must be at least `1` and at most its matching `*_MAX` constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Maximum key tables (up to [`TABLES_MAX`]).
    pub tables: u32,
    /// Maximum active bindings in one table (up to [`BINDINGS_PER_TABLE_MAX`]).
    pub bindings_per_table: u32,
    /// Maximum bytes in a table name (up to [`TABLE_NAME_BYTES_MAX`]).
    pub table_name_bytes: u32,
    /// Maximum bytes in a binding note (up to [`NOTE_BYTES_MAX`]).
    pub note_bytes: u32,
    /// Maximum bytes in a binding command string (up to [`COMMAND_BYTES_MAX`]).
    pub command_bytes: u32,
    /// Maximum live bytes across all table names, notes and commands (up to
    /// [`TOTAL_BYTES_MAX`]).
    pub total_bytes: u32,
}

impl Limits {
    /// Checks that every field is between `1` and its hard maximum.
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] naming the first field that is zero or above its
    /// maximum.
    pub fn validate(self) -> Result<(), LimitsError> {
        check_limit("tables", self.tables, TABLES_MAX)?;
        check_limit(
            "bindings_per_table",
            self.bindings_per_table,
            BINDINGS_PER_TABLE_MAX,
        )?;
        check_limit(
            "table_name_bytes",
            self.table_name_bytes,
            TABLE_NAME_BYTES_MAX,
        )?;
        check_limit("note_bytes", self.note_bytes, NOTE_BYTES_MAX)?;
        check_limit("command_bytes", self.command_bytes, COMMAND_BYTES_MAX)?;
        check_limit("total_bytes", self.total_bytes, TOTAL_BYTES_MAX)?;
        Ok(())
    }
}

fn check_limit(field: &'static str, value: u32, max: u32) -> Result<(), LimitsError> {
    if value == 0 {
        return Err(LimitsError::Zero { field });
    }
    if value > max {
        return Err(LimitsError::ExceedsMax { field, value, max });
    }
    Ok(())
}

/// Why [`Limits::validate`] rejected a [`Limits`] value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitsError {
    Zero {
        field: &'static str,
    },
    ExceedsMax {
        field: &'static str,
        value: u32,
        max: u32,
    },
}

impl fmt::Display for LimitsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Zero { field } => write!(f, "key table limit {field} must be at least 1"),
            Self::ExceedsMax { field, value, max } => {
                write!(f, "key table limit {field} is {value}, above maximum {max}")
            }
        }
    }
}

impl Error for LimitsError {}

/// Which configured or hard limit stopped a key operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LimitKind {
    Tables,
    BindingsPerTable,
    TableNameBytes,
    NoteBytes,
    CommandBytes,
    TotalBytes,
    PrefixBytes,
    ListOutputBytes,
    FormatBytes,
    FormatSteps,
    SendBytes,
}

impl LimitKind {
    /// Returns the stable `limit.keys.*` identifier for this limit.
    pub const fn difference_id(self) -> &'static str {
        match self {
            Self::Tables => "limit.keys.tables",
            Self::BindingsPerTable => "limit.keys.bindings-per-table",
            Self::TableNameBytes => "limit.keys.table-name-bytes",
            Self::NoteBytes => "limit.keys.note-bytes",
            Self::CommandBytes => "limit.keys.command-bytes",
            Self::TotalBytes => "limit.keys.total-bytes",
            Self::PrefixBytes => "limit.keys.prefix-bytes",
            Self::ListOutputBytes => "limit.keys.list-output-bytes",
            Self::FormatBytes => "limit.keys.format-bytes",
            Self::FormatSteps => "limit.keys.format-steps",
            Self::SendBytes => "limit.keys.send-bytes",
        }
    }
}

impl fmt::Display for LimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tables => f.write_str("key tables"),
            Self::BindingsPerTable => f.write_str("key bindings per table"),
            Self::TableNameBytes => f.write_str("key table name bytes"),
            Self::NoteBytes => f.write_str("key binding note bytes"),
            Self::CommandBytes => f.write_str("key binding command bytes"),
            Self::TotalBytes => f.write_str("key store total bytes"),
            Self::PrefixBytes => f.write_str("key listing prefix bytes"),
            Self::ListOutputBytes => f.write_str("key listing output bytes"),
            Self::FormatBytes => f.write_str("key format bytes"),
            Self::FormatSteps => f.write_str("key format steps"),
            Self::SendBytes => f.write_str("send-keys bytes"),
        }
    }
}

/// Error returned when a key operation would exceed a limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LimitError {
    pub kind: LimitKind,
    pub max: u32,
}

impl LimitError {
    /// Wraps this limit error as [`Difference::Limit`].
    pub const fn difference(self) -> Difference {
        Difference::Limit(self.kind)
    }
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "limit reached for {} (max {})", self.kind, self.max)
    }
}

impl Error for LimitError {}

/// Error returned by [`Store::try_with_defaults`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError {
    /// The supplied [`Limits`] failed validation.
    Limits(LimitsError),
    /// The validated [`Limits`] are too small to load tmux's 308 defaults.
    Limit(LimitError),
}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limits(error) => write!(f, "{error}"),
            Self::Limit(error) => write!(f, "{error}"),
        }
    }
}

impl Error for InitError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Limits(error) => Some(error),
            Self::Limit(error) => Some(error),
        }
    }
}

/// Behavioral difference from tmux recorded by a key operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Difference {
    /// `list-keys -N` skipped a missing `prefix` or `root` table instead of
    /// crashing.
    ListNotesMissingTable,
    /// `C-[NUL]` failed Ctrl encoding instead of matching a C string
    /// terminator.
    CtrlNulStrchr,
    /// A rejected `M-C-` key emitted no stray `ESC` before literal fallback.
    MetaCtrlRejectPartial,
    /// `User1000` formatted in full instead of truncating to `User100`.
    User1000Truncated,
    /// Operation exceeded a configured or hard limit.
    Limit(LimitKind),
}

impl Difference {
    /// Returns the stable identifier string for this difference.
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::ListNotesMissingTable => "keys.list-notes-missing-table-exit",
            Self::CtrlNulStrchr => "keys.ctrl-nul-strchr",
            Self::MetaCtrlRejectPartial => "keys.meta-ctrl-reject-partial",
            Self::User1000Truncated => "options.user1000-truncated",
            Self::Limit(kind) => kind.difference_id(),
        }
    }
}

/// Format feature not handled by [`Store::list_keys`] or [`send_keys`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NotCovered {
    /// Template used format syntax beyond plain variables, conditionals and
    /// `##`, `#,`, `#}` escapes.
    FormatUnsupported,
}

impl NotCovered {
    /// Returns the short category tag (`"format"`).
    pub const fn reason(self) -> &'static str {
        match self {
            Self::FormatUnsupported => "format",
        }
    }
}

/// Whether a key binding repeats without re-pressing the prefix (`-r`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Repeat {
    No,
    Yes,
}

/// Whether `unbind-key` named a table with `-T` or used the default table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TableScope {
    /// Missing table is ignored without error.
    Implicit,
    /// Missing table fails with [`CommandError::NoTable`].
    Explicit,
}

/// Whether `unbind-key -q` suppresses error messages.
///
/// Under [`Self::Quiet`], command failures return [`CommandError::Quiet`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuietMode {
    Loud,
    Quiet,
}

/// Which bindings `list-keys -N` includes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NotesFilter {
    /// Only bindings that carry a note.
    NotedOnly,
    /// All bindings, falling back to the command text when unnoted.
    All,
}

/// Whether `list-keys -1` stops after the first matching row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SingleMode {
    All,
    First,
}

/// Sort direction for [`Store::list_keys`] (`-r` reverses).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Forward,
    Reverse,
}

/// Destination for [`Store::list_keys`] rows when [`SingleMode::First`] (`-1`)
/// is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListSink {
    /// Writes rows into [`ListOutput::lines`].
    Output,
    /// Writes the single row into [`ListOutput::status`].
    Status,
}

/// How [`send_keys`] interprets each argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SendMode {
    /// Parse as a tmux key name, falling back to literal text if unknown,
    /// `None`, mouse or rejected.
    Named,
    /// Encode every argument as literal text (`-l`).
    Literal,
    /// Parse each argument as one hex byte (`-H`), skipping invalid tokens.
    Hex,
}

/// Whether `send-keys -R` resets terminal input modes before encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResetInput {
    No,
    Yes,
}

/// Whether the calling client is allowed to send input to panes.
///
/// [`Self::ReadOnly`] fails with [`CommandError::ClientReadOnly`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientAccess {
    ReadWrite,
    ReadOnly,
}

/// Which configured prefix key [`send_prefix`] encodes (`-2` selects
/// secondary).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrefixChoice {
    Primary,
    Secondary,
}

/// Parameters for [`Store::bind_key`] (raw command text).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindRequest<'a> {
    pub table: &'a [u8],
    pub key: &'a [u8],
    pub note: Option<&'a [u8]>,
    pub repeat: Repeat,
    /// Command text to bind, or `None` to edit `note` and `repeat` on an
    /// existing binding.
    pub command: Option<&'a [u8]>,
}

/// Parameters for [`Store::bind_key_commands`] (pre-parsed commands).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindCommandsRequest<'a> {
    pub table: &'a [u8],
    pub key: &'a [u8],
    pub note: Option<&'a [u8]>,
    pub repeat: Repeat,
    /// Pre-parsed commands to bind, or `None` to edit `note` and `repeat` on an
    /// existing binding.
    pub commands: Option<Arc<[Command]>>,
}

/// Whether [`Store::unbind_key`] clears a table (`-a`) or removes one binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnbindAction<'a> {
    /// Remove all bindings in the table (`-a`); fails with
    /// [`CommandError::KeyGivenWithAll`] when `extra_key` is `Some`.
    All { extra_key: Option<&'a [u8]> },
    /// Remove one key binding; fails with [`CommandError::MissingKey`] when
    /// `key` is `None`.
    Single {
        key: Option<&'a [u8]>,
        scope: TableScope,
    },
}

/// Parameters for [`Store::unbind_key`] (tmux `unbind-key`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnbindRequest<'a> {
    pub table: &'a [u8],
    pub action: UnbindAction<'a>,
    pub quiet: QuietMode,
}

/// Parameters for [`Store::list_keys`] (tmux `list-keys`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListRequest<'a> {
    /// Specific table to list, or `None` for all tables (or `prefix` and `root`
    /// when `notes_count > 0`).
    pub table: Option<&'a [u8]>,
    /// Optional key spelling filter; fails with [`CommandError::UnknownKey`] if
    /// no binding matches.
    pub key: Option<&'a [u8]>,
    /// Number of `-N` flags (`0` for `bind-key` lines, `> 0` for notes mode).
    pub notes_count: u32,
    pub notes_filter: NotesFilter,
    pub single: SingleMode,
    /// Optional `-O` sort key (`order`, `index`, `key`, `modifier`, `name`,
    /// `title`, `activity`, `creation`, `size`, `z`).
    pub sort: Option<&'a [u8]>,
    pub direction: SortDirection,
    /// Optional `-F` format template supporting `key_*` and `notes_only`
    /// variables and conditionals.
    pub format: Option<&'a [u8]>,
    /// Explicit `-P` prefix string for notes listings.
    pub prefix_override: Option<&'a [u8]>,
    /// Fallback prefix key when `prefix_override` is `None`.
    pub global_prefix: KeyCode,
    pub sink: ListSink,
}

/// Rendered lines returned by [`Store::list_keys`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListOutput {
    pub lines: Vec<Vec<u8>>,
    /// Status-bar lines populated when [`SingleMode::First`] and
    /// [`ListSink::Status`] are both set.
    pub status: Vec<Vec<u8>>,
}

/// Parameters for [`send_keys`] (tmux `send-keys`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendKeysRequest<'a> {
    /// Key names, literal strings or hex tokens to encode; when empty, encodes
    /// `event_key`.
    pub args: &'a [&'a [u8]],
    pub mode: SendMode,
    /// Optional `-N` repeat count (format-expanded, must be `1..=u32::MAX`).
    pub repeat_count: Option<&'a [u8]>,
    pub reset_input: ResetInput,
    pub client_access: ClientAccess,
    /// Triggering key sent when `args` is empty and neither `repeat_count` nor
    /// `reset_input` is set.
    pub event_key: KeyCode,
    pub pane_modes: PaneKeyModes,
}

/// Parameters for [`send_prefix`] (tmux `send-prefix`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendPrefixRequest {
    pub choice: PrefixChoice,
    pub prefix: KeyCode,
    pub prefix2: KeyCode,
    pub client_access: ClientAccess,
    pub pane_modes: PaneKeyModes,
}

/// Encoded pane bytes and execution flags returned by [`send_keys`] and
/// [`send_prefix`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendOutput {
    /// Bytes for one repetition; write them to the pane `repetitions` times.
    pub pane_bytes: Vec<u8>,
    /// Number of times to send `pane_bytes` (always at least `1`).
    pub repetitions: u32,
    /// `true` when the host should also reset the pane's terminal input state.
    pub reset_input: bool,
}

/// Borrowed view of one key binding in a [`Store`].
#[derive(Clone, Copy, Debug, Eq)]
pub struct BindingView<'a> {
    pub key: KeyCode,
    /// Formatted command text as shown by `list-keys`.
    pub command: &'a [u8],
    /// Already-materialized pre-parsed commands, or empty when bound with
    /// [`Store::bind_key`] or when returned from [`Store::binding_for_routing`]
    /// for a built-in default that has not been parsed yet.
    ///
    /// Call [`BindingView::resolved_commands`] or
    /// [`BindingView::shared_commands`] to parse a lazy default on demand.
    pub commands: &'a [Command],
    pub note: Option<&'a [u8]>,
    pub repeat: Repeat,
    parsed: Option<&'a Arc<[Command]>>,
    default_index: Option<u16>,
}

impl PartialEq for BindingView<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.command == other.command
            && self.note == other.note
            && self.repeat == other.repeat
            && match (self.default_index, other.default_index) {
                (Some(a), Some(b)) if a == b => true,
                (None, None) => self.commands == other.commands,
                _ => self.resolved_commands() == other.resolved_commands(),
            }
    }
}

impl<'a> BindingView<'a> {
    /// Returns the pre-parsed commands for this binding, parsing and caching a
    /// built-in default on first use when looked up via
    /// [`Store::binding_for_routing`].
    ///
    /// Returns an empty slice for raw text bindings added with
    /// [`Store::bind_key`].
    pub fn resolved_commands(&self) -> &'a [Command] {
        if let Some(parsed) = self.parsed {
            return parsed.as_ref();
        }
        self.default_index
            .map_or(&[], |idx| default_parsed_command(usize::from(idx)).as_ref())
    }

    /// Clones the shared `Arc<[Command]>` handle if this binding holds
    /// pre-parsed commands, parsing and caching a built-in default on first
    /// use.
    pub fn shared_commands(&self) -> Option<Arc<[Command]>> {
        if let Some(parsed) = self.parsed {
            return Some(Arc::clone(parsed));
        }
        self.default_index
            .map(|idx| Arc::clone(default_parsed_command(usize::from(idx))))
    }
}

/// tmux command error returned by key-table and `send-keys` operations.
///
/// Each variant formats to the tmux error text returned by
/// [`CommandError::to_bytes`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// `unknown key: <spelling>`.
    UnknownKey { spelling: Vec<u8> },
    /// `invalid key: <spelling>` (from `list-keys` key parsing).
    InvalidKey { spelling: Vec<u8> },
    /// `table <name> doesn't exist`.
    NoTable { name: Vec<u8> },
    /// `key given with -a`.
    KeyGivenWithAll,
    /// `missing key`.
    MissingKey,
    /// Empty error bytes when `unbind-key -q` suppressed an error.
    Quiet,
    /// `invalid sort order`.
    InvalidSortOrder,
    /// `client is read-only`.
    ClientReadOnly,
    /// `repeat count invalid`.
    RepeatCountInvalid,
    /// `repeat count too small`.
    RepeatCountTooSmall,
    /// `repeat count too large`.
    RepeatCountTooLarge,
    /// A configured or hard limit was reached.
    Limit(LimitError),
}

impl CommandError {
    /// Formats this error as raw tmux message bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::UnknownKey { spelling } => join_prefix(b"unknown key: ", spelling),
            Self::InvalidKey { spelling } => join_prefix(b"invalid key: ", spelling),
            Self::NoTable { name } => join_three(b"table ", name, b" doesn't exist"),
            Self::KeyGivenWithAll => b"key given with -a".to_vec(),
            Self::MissingKey => b"missing key".to_vec(),
            Self::Quiet => Vec::new(),
            Self::InvalidSortOrder => b"invalid sort order".to_vec(),
            Self::ClientReadOnly => b"client is read-only".to_vec(),
            Self::RepeatCountInvalid => b"repeat count invalid".to_vec(),
            Self::RepeatCountTooSmall => b"repeat count too small".to_vec(),
            Self::RepeatCountTooLarge => b"repeat count too large".to_vec(),
            Self::Limit(error) => error.to_string().into_bytes(),
        }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.to_bytes()))
    }
}

impl Error for CommandError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Limit(error) => Some(error),
            Self::UnknownKey { .. }
            | Self::InvalidKey { .. }
            | Self::NoTable { .. }
            | Self::KeyGivenWithAll
            | Self::MissingKey
            | Self::Quiet
            | Self::InvalidSortOrder
            | Self::ClientReadOnly
            | Self::RepeatCountInvalid
            | Self::RepeatCountTooSmall
            | Self::RepeatCountTooLarge => None,
        }
    }
}

/// Error returned inside [`CommandOutcome`] by key operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Command(CommandError),
    NotCovered(NotCovered),
}

/// Result of a key operation paired with any [`Difference`] recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome<T> {
    pub result: Result<T, Failure>,
    pub differences: Vec<Difference>,
}

impl<T> CommandOutcome<T> {
    fn ok(value: T, differences: Vec<Difference>) -> Self {
        Self {
            result: Ok(value),
            differences,
        }
    }

    fn err(failure: Failure, mut differences: Vec<Difference>) -> Self {
        if let Failure::Command(CommandError::Limit(limit)) = failure {
            push_unique_difference(&mut differences, limit.difference());
        }
        Self {
            result: Err(failure),
            differences,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortOrder {
    Enumeration,
    ReverseEnumeration,
    Key,
    Modifier,
    Table,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ByteSpan {
    start: u32,
    len: u32,
}

impl ByteSpan {
    fn slice(self, bytes: &[u8]) -> &[u8] {
        let start = self.start as usize;
        let end = start + self.len as usize;
        &bytes[start..end]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BindingRecord {
    key: KeyCode,
    command: ByteSpan,
    note_start: u32,
    note_len: u32,
    parsed_slot: u32,
    repeat: Repeat,
}

impl BindingRecord {
    fn new(
        key: KeyCode,
        command: ByteSpan,
        note: Option<ByteSpan>,
        parsed_slot: u32,
        repeat: Repeat,
    ) -> Self {
        let (note_start, note_len) = match note {
            Some(span) => (span.start, span.len),
            None => (NO_SPAN, 0),
        };
        Self {
            key,
            command,
            note_start,
            note_len,
            parsed_slot,
            repeat,
        }
    }

    const fn note(self) -> Option<ByteSpan> {
        if self.note_start == NO_SPAN {
            None
        } else {
            Some(ByteSpan {
                start: self.note_start,
                len: self.note_len,
            })
        }
    }

    fn set_note(&mut self, note: Option<ByteSpan>) {
        if let Some(span) = note {
            self.note_start = span.start;
            self.note_len = span.len;
        } else {
            self.note_start = NO_SPAN;
            self.note_len = 0;
        }
    }

    fn byte_len(self) -> u32 {
        self.command
            .len
            .checked_add(self.note().map_or(0, |span| span.len))
            .expect("binding byte length fits in u32")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TableRecord {
    name: ByteSpan,
    active: Vec<BindingRecord>,
    defaults: Vec<BindingRecord>,
}

/// Bounded store of tmux key tables and their default bindings.
///
/// Each table holds active bindings and an optional snapshot of defaults so
/// [`Store::reset_key`] and [`Store::reset_table`] can restore them. All table
/// names, notes and command bytes live in a compacting byte arena bounded by
/// [`Limits`]. Input byte slices stop at the first NUL, keys are normalized on
/// insert and lookup, and failed mutations leave the store untouched.
///
/// Start from [`Store::try_with_defaults`] for tmux's 308 default bindings
/// across 5 tables (`prefix`, `root`, `copy-mode`, `copy-mode-vi` and `move`),
/// or [`Store::try_new`] for an empty store.
///
/// # Example
///
/// ```
/// use multiplexer_state::keys::{
///     BINDINGS_PER_TABLE_MAX, BindRequest, COMMAND_BYTES_MAX, DEFAULT_PREFIX,
///     Limits, NOTE_BYTES_MAX, Repeat, Store, TABLE_NAME_BYTES_MAX,
///     TABLES_MAX, TOTAL_BYTES_MAX,
/// };
///
/// let mut store = Store::try_with_defaults(Limits {
///     tables: TABLES_MAX,
///     bindings_per_table: BINDINGS_PER_TABLE_MAX,
///     table_name_bytes: TABLE_NAME_BYTES_MAX,
///     note_bytes: NOTE_BYTES_MAX,
///     command_bytes: COMMAND_BYTES_MAX,
///     total_bytes: TOTAL_BYTES_MAX,
/// })?;
/// assert_eq!(store.table_count(), 5);
/// assert_eq!(
///     store.binding(b"prefix", DEFAULT_PREFIX).unwrap().command,
///     b"send-prefix",
/// );
///
/// let bound = store.bind_key(BindRequest {
///     table: b"prefix",
///     key: b"C-b",
///     note: Some(b"custom"),
///     repeat: Repeat::Yes,
///     command: Some(b"list-buffers"),
/// });
/// assert!(bound.result.is_ok());
/// store.reset_key(b"prefix", DEFAULT_PREFIX)?;
/// assert_eq!(
///     store.binding(b"prefix", DEFAULT_PREFIX).unwrap().command,
///     b"send-prefix",
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    limits: Limits,
    tables: Vec<TableRecord>,
    bytes: Vec<u8>,
    live_bytes: u32,
    parsed: Vec<Arc<[Command]>>,
    client_at_root: bool,
}

impl Store {
    /// Creates an empty key store after validating `limits`.
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] if any field in `limits` is zero or above its
    /// hard maximum.
    pub fn try_new(limits: Limits) -> Result<Self, LimitsError> {
        limits.validate()?;
        Ok(Self {
            limits,
            tables: Vec::new(),
            bytes: Vec::new(),
            live_bytes: 0,
            parsed: Vec::new(),
            client_at_root: false,
        })
    }

    /// Creates a key store preloaded with tmux's 308 default bindings and
    /// default snapshots.
    ///
    /// Also calls [`Store::with_command_client`], so `root` remains present as
    /// an empty table after `unbind-key -aT root`.
    ///
    /// # Errors
    ///
    /// Returns [`InitError::Limits`] if `limits` is invalid, or
    /// [`InitError::Limit`] if `limits` is too small to hold the default tables
    /// and snapshots.
    pub fn try_with_defaults(limits: Limits) -> Result<Self, InitError> {
        let mut store = Self::try_new(limits).map_err(InitError::Limits)?;
        let mut exact_bytes = 0usize;
        let mut prev_table: &[u8] = b"";
        for entry in DEFAULT_BINDINGS {
            if entry.table != prev_table {
                exact_bytes = exact_bytes.saturating_add(entry.table.len());
                prev_table = entry.table;
            }
            let entry_len = entry
                .command
                .len()
                .saturating_add(entry.note.map_or(0, <[u8]>::len));
            exact_bytes = exact_bytes.saturating_add(entry_len.saturating_mul(2));
        }
        store
            .bytes
            .reserve_exact(exact_bytes.min(limits.total_bytes as usize));
        for (idx, entry) in DEFAULT_BINDINGS.iter().enumerate() {
            let repeat = if entry.repeat {
                Repeat::Yes
            } else {
                Repeat::No
            };
            let default_slot =
                DEFAULT_PARSED_TAG | u32::try_from(idx).expect("default binding index fits in u32");
            store
                .add_binding_slot(
                    entry.table,
                    KeyCode::from_raw(entry.key),
                    entry.note,
                    repeat,
                    Some(entry.command),
                    default_slot,
                )
                .map_err(InitError::Limit)?;
        }
        store.snapshot_defaults().map_err(InitError::Limit)?;
        store.with_command_client().map_err(InitError::Limit)?;
        Ok(store)
    }

    pub const fn limits(&self) -> Limits {
        self.limits
    }

    pub fn table_count(&self) -> u32 {
        u32::try_from(self.tables.len()).expect("table count fits in u32")
    }

    pub fn has_table(&self, name: &[u8]) -> bool {
        self.find_table(c_string(name)).is_some()
    }

    fn binding_view(&self, entry: BindingRecord, materialize_default: bool) -> BindingView<'_> {
        let (parsed, default_index) = if entry.parsed_slot == NO_PARSED {
            (None, None)
        } else if (entry.parsed_slot & DEFAULT_PARSED_TAG) != 0 {
            let idx = (entry.parsed_slot & !DEFAULT_PARSED_TAG) as usize;
            let parsed = if materialize_default {
                Some(default_parsed_command(idx))
            } else {
                default_parsed_command_cached(idx)
            };
            (
                parsed,
                Some(u16::try_from(idx).expect("default binding index fits in u16")),
            )
        } else {
            (self.parsed.get(entry.parsed_slot as usize), None)
        };
        BindingView {
            key: entry.key,
            command: entry.command.slice(&self.bytes),
            commands: parsed.map_or(&[], Arc::as_ref),
            note: entry.note().map(|span| span.slice(&self.bytes)),
            repeat: entry.repeat,
            parsed,
            default_index,
        }
    }

    /// Looks up the active binding for `key` (normalized) in `table`.
    pub fn binding(&self, table: &[u8], key: KeyCode) -> Option<BindingView<'_>> {
        let index = self.find_table(c_string(table))?;
        let normalized = key.normalize();
        let entry = self.tables[index]
            .active
            .binary_search_by_key(&normalized, |record| record.key)
            .ok()
            .map(|pos| self.tables[index].active[pos])?;
        Some(self.binding_view(entry, true))
    }

    /// Looks up the active binding for `key` (normalized) in `table` without
    /// parsing an unmaterialized built-in default command.
    ///
    /// Intended for zero-allocation key routing; [`BindingView::commands`] may
    /// be empty for an unmaterialized built-in default. Call
    /// [`BindingView::resolved_commands`] or [`BindingView::shared_commands`]
    /// when the matched binding executes.
    pub fn binding_for_routing(&self, table: &[u8], key: KeyCode) -> Option<BindingView<'_>> {
        let index = self.find_table(c_string(table))?;
        let normalized = key.normalize();
        let entry = self.tables[index]
            .active
            .binary_search_by_key(&normalized, |record| record.key)
            .ok()
            .map(|pos| self.tables[index].active[pos])?;
        Some(self.binding_view(entry, false))
    }

    /// Looks up the snapshotted default binding for `key` (normalized) in
    /// `table`.
    pub fn default_binding(&self, table: &[u8], key: KeyCode) -> Option<BindingView<'_>> {
        let index = self.find_table(c_string(table))?;
        let normalized = key.normalize();
        let entry = self.tables[index]
            .defaults
            .binary_search_by_key(&normalized, |record| record.key)
            .ok()
            .map(|pos| self.tables[index].defaults[pos])?;
        Some(self.binding_view(entry, true))
    }

    /// Ensures the `root` table exists and keeps it empty instead of deleting
    /// it on `unbind-key -aT root`.
    ///
    /// Matches tmux keeping the `root` table alive while a client references
    /// it.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] if creating the `root` table would exceed
    /// `limits`.
    pub fn with_command_client(&mut self) -> Result<(), LimitError> {
        self.ensure_table(ROOT_TABLE)?;
        self.client_at_root = true;
        Ok(())
    }

    /// Creates `name` as an empty table if it does not already exist.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] if `table_name_bytes`, `tables` or `total_bytes`
    /// would be exceeded.
    pub fn ensure_empty_table(&mut self, name: &[u8]) -> Result<(), LimitError> {
        let _ = self.ensure_table(c_string(name))?;
        Ok(())
    }

    /// Executes `bind-key` with raw command text, or edits `note` and `repeat`
    /// when `command` is `None`.
    ///
    /// Rejects unknown keys and [`KeyCode::NONE`]. When `command` is `None`,
    /// ensures `table` exists and, if `key` is already bound, updates `note`
    /// (when `Some`) and enables repeat if [`Repeat::Yes`] (never clears an
    /// existing repeat flag). Leaves the store untouched on limit errors.
    pub fn bind_key(&mut self, request: BindRequest<'_>) -> CommandOutcome<()> {
        let spelling = c_string(request.key);
        let key = match parse_bindable_key(spelling) {
            Ok(key) => key,
            Err(failure) => return CommandOutcome::err(failure, Vec::new()),
        };
        let table = c_string(request.table);
        let note = request.note.map(c_string);
        let command = request.command.map(c_string);
        match self.add_binding(table, key, note, request.repeat, command, None) {
            Ok(()) => CommandOutcome::ok((), Vec::new()),
            Err(limit) => {
                CommandOutcome::err(Failure::Command(CommandError::Limit(limit)), Vec::new())
            }
        }
    }

    /// Same as [`Store::bind_key`], storing pre-parsed commands alongside their
    /// formatted text.
    pub fn bind_key_commands(&mut self, request: BindCommandsRequest<'_>) -> CommandOutcome<()> {
        let spelling = c_string(request.key);
        let key = match parse_bindable_key(spelling) {
            Ok(key) => key,
            Err(failure) => return CommandOutcome::err(failure, Vec::new()),
        };
        let table = c_string(request.table);
        let note = request.note.map(c_string);
        let formatted = request.commands.as_deref().map(print_escaped);
        let command = formatted.as_deref().map(c_string);
        match self.add_binding(table, key, note, request.repeat, command, request.commands) {
            Ok(()) => CommandOutcome::ok((), Vec::new()),
            Err(limit) => {
                CommandOutcome::err(Failure::Command(CommandError::Limit(limit)), Vec::new())
            }
        }
    }

    /// Executes `unbind-key` to clear a table (`-a`) or remove one binding.
    ///
    /// Removing the last active binding of a table with no default snapshot
    /// deletes that table. Clearing `root` with `-a` leaves it empty when
    /// [`Store::with_command_client`] is active.
    pub fn unbind_key(&mut self, request: UnbindRequest<'_>) -> CommandOutcome<()> {
        let table = c_string(request.table);
        let outcome = match request.action {
            UnbindAction::All { extra_key } => self.unbind_all(table, extra_key),
            UnbindAction::Single { key, scope } => self.unbind_one(table, key, scope),
        };
        match outcome {
            Ok(()) => CommandOutcome::ok((), Vec::new()),
            Err(Failure::Command(error)) => {
                let reported = match request.quiet {
                    QuietMode::Quiet => CommandError::Quiet,
                    QuietMode::Loud => error,
                };
                CommandOutcome::err(Failure::Command(reported), Vec::new())
            }
            Err(Failure::NotCovered(reason)) => {
                CommandOutcome::err(Failure::NotCovered(reason), Vec::new())
            }
        }
    }

    /// Restores `key` in `table` to its default binding, or removes it if it
    /// has no default.
    ///
    /// Does nothing if `table` or `key` is absent.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] with [`LimitKind::TotalBytes`] if restoring the
    /// default bytes would exceed `limits.total_bytes`, leaving the binding
    /// unchanged.
    pub fn reset_key(&mut self, table: &[u8], key: KeyCode) -> Result<(), LimitError> {
        let table_name = c_string(table);
        let Some(table_idx) = self.find_table(table_name) else {
            return Ok(());
        };
        let normalized = key.normalize();
        let Ok(active_pos) = self.tables[table_idx]
            .active
            .binary_search_by_key(&normalized, |record| record.key)
        else {
            return Ok(());
        };
        let Ok(default_pos) = self.tables[table_idx]
            .defaults
            .binary_search_by_key(&normalized, |record| record.key)
        else {
            self.remove_key_at(table_idx, active_pos);
            return Ok(());
        };
        let default_rec = self.tables[table_idx].defaults[default_pos];
        let old_bytes = self.tables[table_idx].active[active_pos].byte_len();
        let added_bytes = default_rec.byte_len();
        self.check_total_bytes(old_bytes, added_bytes)?;
        let command = default_rec.command.slice(&self.bytes).to_vec();
        let note = default_rec
            .note()
            .map(|span| span.slice(&self.bytes).to_vec());
        self.reserve_arena(added_bytes)?;
        let command_span = self.push_bytes(&command);
        let note_span = note.as_deref().map(|bytes| self.push_bytes(bytes));
        self.tables[table_idx].active[active_pos] = BindingRecord::new(
            normalized,
            command_span,
            note_span,
            default_rec.parsed_slot,
            default_rec.repeat,
        );
        self.adjust_live_bytes(old_bytes, added_bytes);
        self.maybe_compact();
        Ok(())
    }

    /// Restores every active binding in `table` to its default, or removes
    /// `table` if it has no default snapshot.
    ///
    /// Active keys without a default are dropped; keys that were unbound are
    /// not re-added. Validates total bytes before mutating, so a limit error
    /// leaves `table` untouched.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] with [`LimitKind::TotalBytes`] if the restored
    /// bytes would exceed `limits.total_bytes`.
    pub fn reset_table(&mut self, table: &[u8]) -> Result<(), LimitError> {
        let table_name = c_string(table);
        let Some(table_idx) = self.find_table(table_name) else {
            return Ok(());
        };
        if self.tables[table_idx].defaults.is_empty() {
            self.remove_table_at(table_idx);
            return Ok(());
        }
        let plan = self.plan_reset_table(table_idx)?;
        self.reserve_arena(plan.added_bytes)?;
        let mut next_active = Vec::with_capacity(plan.default_positions.len());
        for default_pos in plan.default_positions {
            let default_rec = self.tables[table_idx].defaults[default_pos];
            let command = self.clone_span(default_rec.command);
            let note = default_rec.note().map(|span| self.clone_span(span));
            next_active.push(BindingRecord::new(
                default_rec.key,
                command,
                note,
                default_rec.parsed_slot,
                default_rec.repeat,
            ));
        }
        self.tables[table_idx].active = next_active;
        self.adjust_live_bytes(plan.freed_bytes, plan.added_bytes);
        self.maybe_compact();
        Ok(())
    }

    fn plan_reset_table(&self, table_idx: usize) -> Result<ResetTablePlan, LimitError> {
        let table = &self.tables[table_idx];
        let mut freed_bytes = 0u32;
        let mut added_bytes = 0u32;
        let mut default_positions = Vec::with_capacity(table.active.len());
        for record in &table.active {
            freed_bytes = freed_bytes
                .checked_add(record.byte_len())
                .expect("table active bytes fit in u32");
            if let Ok(default_pos) = table
                .defaults
                .binary_search_by_key(&record.key, |candidate| candidate.key)
            {
                let default_rec = table.defaults[default_pos];
                added_bytes =
                    added_bytes
                        .checked_add(default_rec.byte_len())
                        .ok_or(LimitError {
                            kind: LimitKind::TotalBytes,
                            max: self.limits.total_bytes,
                        })?;
                default_positions.push(default_pos);
            }
        }
        self.check_total_bytes(freed_bytes, added_bytes)?;
        Ok(ResetTablePlan {
            default_positions,
            freed_bytes,
            added_bytes,
        })
    }

    fn clone_span(&mut self, span: ByteSpan) -> ByteSpan {
        let start = u32::try_from(self.bytes.len()).expect("arena offset fits in u32");
        let src_start = span.start as usize;
        let src_end = src_start + span.len as usize;
        self.bytes.extend_from_within(src_start..src_end);
        ByteSpan {
            start,
            len: span.len,
        }
    }

    /// Executes `list-keys`, formatting `bind-key` lines, `-N` notes or a `-F`
    /// template.
    ///
    /// In `-F` templates, supports variables `notes_only`, `key_has_repeat`,
    /// `key_string_width`, `key_table_width`, `key_repeat`, `key_note`,
    /// `key_prefix`, `key_table`, `key_string` and `key_command`, conditionals
    /// (`#{?cond,yes,no}`) and `##`, `#,`, `#}` escapes; other syntax returns
    /// [`NotCovered::FormatUnsupported`]. Enforces [`PREFIX_BYTES_MAX`],
    /// [`FORMAT_BYTES_MAX`], [`FORMAT_STEPS_MAX`] and
    /// [`LIST_OUTPUT_BYTES_MAX`].
    pub fn list_keys(&self, request: ListRequest<'_>) -> CommandOutcome<ListOutput> {
        let mut differences = Vec::new();
        let only_key = match request.key {
            None => None,
            Some(raw) => {
                let spelling = c_string(raw);
                match parse_list_key(spelling) {
                    Ok(key) => Some((spelling, key)),
                    Err(failure) => return CommandOutcome::err(failure, differences),
                }
            }
        };
        let order = match parse_sort_order(request.sort.map(c_string)) {
            Ok(order) => order,
            Err(error) => return CommandOutcome::err(Failure::Command(error), differences),
        };
        let mut rows = match self.select_list_rows(
            request.table.map(c_string),
            only_key.map(|(_, key)| key),
            request.notes_count > 0,
            order,
            request.direction,
            &mut differences,
        ) {
            Ok(rows) => rows,
            Err(failure) => return CommandOutcome::err(failure, differences),
        };
        filter_list_rows(&mut rows, only_key.map(|(_, key)| key), request);
        if let Some((spelling, _)) = only_key
            && rows.is_empty()
        {
            return CommandOutcome::err(
                Failure::Command(CommandError::UnknownKey {
                    spelling: spelling.to_vec(),
                }),
                differences,
            );
        }
        if request.single == SingleMode::First && rows.len() > 1 {
            rows.truncate(1);
        }
        match self.render_list_rows(request, &rows, &mut differences) {
            Ok(output) => CommandOutcome::ok(output, differences),
            Err(failure) => CommandOutcome::err(failure, differences),
        }
    }

    fn unbind_all(&mut self, table: &[u8], extra_key: Option<&[u8]>) -> Result<(), Failure> {
        if extra_key.is_some() {
            return Err(Failure::Command(CommandError::KeyGivenWithAll));
        }
        let Some(table_idx) = self.find_table(table) else {
            return Err(Failure::Command(CommandError::NoTable {
                name: table.to_vec(),
            }));
        };
        self.remove_table_at(table_idx);
        Ok(())
    }

    fn unbind_one(
        &mut self,
        table: &[u8],
        key: Option<&[u8]>,
        scope: TableScope,
    ) -> Result<(), Failure> {
        let Some(raw_key) = key else {
            return Err(Failure::Command(CommandError::MissingKey));
        };
        let normalized = parse_bindable_key(c_string(raw_key))?;
        let Some(table_idx) = self.find_table(table) else {
            if scope == TableScope::Explicit {
                return Err(Failure::Command(CommandError::NoTable {
                    name: table.to_vec(),
                }));
            }
            return Ok(());
        };
        if let Ok(pos) = self.tables[table_idx]
            .active
            .binary_search_by_key(&normalized, |record| record.key)
        {
            self.remove_key_at(table_idx, pos);
        }
        Ok(())
    }

    fn snapshot_defaults(&mut self) -> Result<(), LimitError> {
        let mut needed = 0u32;
        for table in &self.tables {
            for record in &table.active {
                needed = needed.checked_add(record.byte_len()).ok_or(LimitError {
                    kind: LimitKind::TotalBytes,
                    max: self.limits.total_bytes,
                })?;
            }
        }
        self.check_total_bytes(0, needed)?;
        self.reserve_arena(needed)?;
        for table_idx in 0..self.tables.len() {
            let count = self.tables[table_idx].active.len();
            let mut defaults = Vec::with_capacity(count);
            for pos in 0..count {
                let record = self.tables[table_idx].active[pos];
                let cmd_span = self.clone_span(record.command);
                let note_span = record.note().map(|span| self.clone_span(span));
                defaults.push(BindingRecord::new(
                    record.key,
                    cmd_span,
                    note_span,
                    record.parsed_slot,
                    record.repeat,
                ));
            }
            self.tables[table_idx].defaults = defaults;
        }
        self.adjust_live_bytes(0, needed);
        Ok(())
    }

    fn find_table(&self, name: &[u8]) -> Option<usize> {
        self.tables
            .binary_search_by(|table| table.name.slice(&self.bytes).cmp(name))
            .ok()
    }

    fn ensure_table(&mut self, name: &[u8]) -> Result<usize, LimitError> {
        match self
            .tables
            .binary_search_by(|table| table.name.slice(&self.bytes).cmp(name))
        {
            Ok(index) => Ok(index),
            Err(insert_at) => {
                let name_len = check_slice_limit(
                    name.len(),
                    self.limits.table_name_bytes,
                    LimitKind::TableNameBytes,
                )?;
                if self.table_count() >= self.limits.tables {
                    return Err(LimitError {
                        kind: LimitKind::Tables,
                        max: self.limits.tables,
                    });
                }
                self.check_total_bytes(0, name_len)?;
                self.reserve_arena(name_len)?;
                let name_span = self.push_bytes(name);
                self.tables.insert(
                    insert_at,
                    TableRecord {
                        name: name_span,
                        active: Vec::new(),
                        defaults: Vec::new(),
                    },
                );
                self.adjust_live_bytes(0, name_len);
                Ok(insert_at)
            }
        }
    }

    fn add_binding(
        &mut self,
        table: &[u8],
        key: KeyCode,
        note: Option<&[u8]>,
        repeat: Repeat,
        command: Option<&[u8]>,
        parsed: Option<Arc<[Command]>>,
    ) -> Result<(), LimitError> {
        let normalized = key.normalize();
        let Some(command_bytes) = command else {
            return self.edit_existing_binding(table, normalized, note, repeat);
        };
        let plan = self.plan_add_binding(table, normalized, command_bytes, note)?;
        self.reserve_arena(plan.added_bytes)?;
        let parsed_slot = parsed.map_or(NO_PARSED, |cmds| self.push_parsed(cmds));
        self.commit_binding(
            plan,
            table,
            normalized,
            command_bytes,
            note,
            repeat,
            parsed_slot,
        );
        Ok(())
    }

    fn add_binding_slot(
        &mut self,
        table: &[u8],
        key: KeyCode,
        note: Option<&[u8]>,
        repeat: Repeat,
        command: Option<&[u8]>,
        parsed_slot: u32,
    ) -> Result<(), LimitError> {
        let normalized = key.normalize();
        let Some(command_bytes) = command else {
            return self.edit_existing_binding(table, normalized, note, repeat);
        };
        let plan = self.plan_add_binding(table, normalized, command_bytes, note)?;
        self.reserve_arena(plan.added_bytes)?;
        self.commit_binding(
            plan,
            table,
            normalized,
            command_bytes,
            note,
            repeat,
            parsed_slot,
        );
        Ok(())
    }

    fn commit_binding(
        &mut self,
        plan: AddPlan,
        table: &[u8],
        normalized: KeyCode,
        command_bytes: &[u8],
        note: Option<&[u8]>,
        repeat: Repeat,
        parsed_slot: u32,
    ) {
        let table_idx = match plan.table_pos {
            Ok(idx) => idx,
            Err(insert_at) => {
                let name_span = self.push_bytes(table);
                self.tables.insert(
                    insert_at,
                    TableRecord {
                        name: name_span,
                        active: Vec::new(),
                        defaults: Vec::new(),
                    },
                );
                insert_at
            }
        };
        let cmd_span = self.push_bytes(command_bytes);
        let note_span = note.map(|bytes| self.push_bytes(bytes));
        let record = BindingRecord::new(normalized, cmd_span, note_span, parsed_slot, repeat);
        if let Some(pos) = plan.existing_pos {
            self.tables[table_idx].active[pos] = record;
        } else {
            let Err(insert_at) = self.tables[table_idx]
                .active
                .binary_search_by_key(&normalized, |entry| entry.key)
            else {
                unreachable!("checked absent before insertion");
            };
            self.tables[table_idx].active.insert(insert_at, record);
        }
        self.adjust_live_bytes(plan.freed_bytes, plan.added_bytes);
        self.maybe_compact();
    }

    fn plan_add_binding(
        &self,
        table: &[u8],
        normalized: KeyCode,
        command_bytes: &[u8],
        note: Option<&[u8]>,
    ) -> Result<AddPlan, LimitError> {
        let cmd_len = check_slice_limit(
            command_bytes.len(),
            self.limits.command_bytes,
            LimitKind::CommandBytes,
        )?;
        let note_len = match note {
            Some(bytes) => {
                check_slice_limit(bytes.len(), self.limits.note_bytes, LimitKind::NoteBytes)?
            }
            None => 0,
        };
        let table_pos = self
            .tables
            .binary_search_by(|record| record.name.slice(&self.bytes).cmp(table));
        let (name_len, existing_pos, freed_bytes) = if let Ok(idx) = table_pos {
            let found = self.tables[idx]
                .active
                .binary_search_by_key(&normalized, |record| record.key);
            if let Ok(pos) = found {
                (0u32, Some(pos), self.tables[idx].active[pos].byte_len())
            } else {
                let active_count =
                    u32::try_from(self.tables[idx].active.len()).expect("active count fits in u32");
                if active_count >= self.limits.bindings_per_table {
                    return Err(LimitError {
                        kind: LimitKind::BindingsPerTable,
                        max: self.limits.bindings_per_table,
                    });
                }
                (0u32, None, 0u32)
            }
        } else {
            let len = check_slice_limit(
                table.len(),
                self.limits.table_name_bytes,
                LimitKind::TableNameBytes,
            )?;
            if self.table_count() >= self.limits.tables {
                return Err(LimitError {
                    kind: LimitKind::Tables,
                    max: self.limits.tables,
                });
            }
            (len, None, 0u32)
        };
        let added_bytes = name_len
            .checked_add(cmd_len)
            .and_then(|sum| sum.checked_add(note_len))
            .ok_or(LimitError {
                kind: LimitKind::TotalBytes,
                max: self.limits.total_bytes,
            })?;
        self.check_total_bytes(freed_bytes, added_bytes)?;
        Ok(AddPlan {
            table_pos,
            existing_pos,
            freed_bytes,
            added_bytes,
        })
    }

    fn edit_existing_binding(
        &mut self,
        table: &[u8],
        normalized: KeyCode,
        note: Option<&[u8]>,
        repeat: Repeat,
    ) -> Result<(), LimitError> {
        let note_len = match note {
            Some(bytes) => {
                check_slice_limit(bytes.len(), self.limits.note_bytes, LimitKind::NoteBytes)?
            }
            None => 0,
        };
        let Some(table_idx) = self.find_table(table) else {
            self.ensure_table(table)?;
            return Ok(());
        };
        let Ok(pos) = self.tables[table_idx]
            .active
            .binary_search_by_key(&normalized, |record| record.key)
        else {
            return Ok(());
        };
        let existing = self.tables[table_idx].active[pos];
        let (freed_bytes, added_bytes) = match note {
            Some(_) => (existing.note().map_or(0, |span| span.len), note_len),
            None => (0, 0),
        };
        self.check_total_bytes(freed_bytes, added_bytes)?;
        self.reserve_arena(added_bytes)?;
        let new_note = match note {
            Some(bytes) => Some(self.push_bytes(bytes)),
            None => existing.note(),
        };
        let new_repeat = match (existing.repeat, repeat) {
            (Repeat::Yes, _) | (_, Repeat::Yes) => Repeat::Yes,
            (Repeat::No, Repeat::No) => Repeat::No,
        };
        self.tables[table_idx].active[pos] = BindingRecord::new(
            existing.key,
            existing.command,
            new_note,
            existing.parsed_slot,
            new_repeat,
        );
        self.adjust_live_bytes(freed_bytes, added_bytes);
        self.maybe_compact();
        Ok(())
    }

    fn remove_key_at(&mut self, table_idx: usize, key_pos: usize) {
        let removed = self.tables[table_idx].active.remove(key_pos);
        self.adjust_live_bytes(removed.byte_len(), 0);
        if self.tables[table_idx].active.is_empty() && self.tables[table_idx].defaults.is_empty() {
            let table = self.tables.remove(table_idx);
            let is_root = table.name.slice(&self.bytes) == ROOT_TABLE;
            self.adjust_live_bytes(table.name.len, 0);
            if is_root {
                self.client_at_root = false;
            }
        }
        self.maybe_compact();
    }

    fn remove_table_at(&mut self, table_idx: usize) {
        let is_root = self.tables[table_idx].name.slice(&self.bytes) == ROOT_TABLE;
        let freed_entries = table_entries_bytes(&self.tables[table_idx]);
        if self.client_at_root && is_root {
            self.tables[table_idx].active.clear();
            self.tables[table_idx].defaults.clear();
            self.adjust_live_bytes(freed_entries, 0);
        } else {
            let table = self.tables.remove(table_idx);
            let total_freed = freed_entries
                .checked_add(table.name.len)
                .expect("freed table bytes fit in u32");
            self.adjust_live_bytes(total_freed, 0);
            if is_root {
                self.client_at_root = false;
            }
        }
        self.maybe_compact();
    }

    fn check_total_bytes(&self, freed: u32, added: u32) -> Result<(), LimitError> {
        let reduced = self
            .live_bytes
            .checked_sub(freed)
            .expect("freed bytes do not exceed live_bytes");
        let next = reduced.checked_add(added).ok_or(LimitError {
            kind: LimitKind::TotalBytes,
            max: self.limits.total_bytes,
        })?;
        if next > self.limits.total_bytes {
            return Err(LimitError {
                kind: LimitKind::TotalBytes,
                max: self.limits.total_bytes,
            });
        }
        Ok(())
    }

    fn reserve_arena(&mut self, added: u32) -> Result<(), LimitError> {
        let needed = self.bytes.len().checked_add(added as usize);
        if needed.is_none_or(|total| u32::try_from(total).is_err()) {
            self.compact();
            let after = self.bytes.len().checked_add(added as usize);
            if after.is_none_or(|total| u32::try_from(total).is_err()) {
                return Err(LimitError {
                    kind: LimitKind::TotalBytes,
                    max: self.limits.total_bytes,
                });
            }
        }
        Ok(())
    }

    fn push_bytes(&mut self, slice: &[u8]) -> ByteSpan {
        let start = u32::try_from(self.bytes.len()).expect("arena offset fits in u32");
        let len = u32::try_from(slice.len()).expect("slice length fits in u32");
        self.bytes.extend_from_slice(slice);
        ByteSpan { start, len }
    }

    fn adjust_live_bytes(&mut self, freed: u32, added: u32) {
        let reduced = self
            .live_bytes
            .checked_sub(freed)
            .expect("freed bytes do not exceed live_bytes");
        self.live_bytes = reduced
            .checked_add(added)
            .expect("validated live_bytes fits in u32");
        assert!(
            self.live_bytes <= self.limits.total_bytes,
            "live_bytes {} exceeded limit {}",
            self.live_bytes,
            self.limits.total_bytes
        );
    }

    fn push_parsed(&mut self, commands: Arc<[Command]>) -> u32 {
        if self.parsed.len() >= DEFAULT_PARSED_TAG as usize {
            self.compact();
        }
        let slot = u32::try_from(self.parsed.len()).expect("parsed slot fits in u32");
        self.parsed.push(commands);
        slot
    }

    fn live_binding_count(&self) -> usize {
        self.tables
            .iter()
            .map(|t| t.active.len().saturating_add(t.defaults.len()))
            .sum()
    }

    fn maybe_compact(&mut self) {
        let live = self.live_bytes as usize;
        let bytes_stale =
            self.bytes.len() > COMPACT_MIN_BYTES && self.bytes.len() > live.saturating_mul(2);
        let live_records = self.live_binding_count();
        let parsed_stale = self.parsed.len() > COMPACT_MIN_PARSED
            && self.parsed.len() > live_records.saturating_mul(2);
        if bytes_stale || parsed_stale {
            self.compact();
        }
    }

    fn compact(&mut self) {
        let mut next = Vec::with_capacity(self.live_bytes as usize);
        let mut remap = vec![NO_PARSED; self.parsed.len()];
        let mut next_parsed = Vec::new();
        for table in &mut self.tables {
            table.name = copy_span(&self.bytes, table.name, &mut next);
            for record in &mut table.active {
                compact_record(
                    record,
                    &self.bytes,
                    &mut next,
                    &self.parsed,
                    &mut remap,
                    &mut next_parsed,
                );
            }
            for record in &mut table.defaults {
                compact_record(
                    record,
                    &self.bytes,
                    &mut next,
                    &self.parsed,
                    &mut remap,
                    &mut next_parsed,
                );
            }
        }
        assert_eq!(next.len(), self.live_bytes as usize);
        self.bytes = next;
        self.parsed = next_parsed;
    }

    fn select_list_rows<'a>(
        &'a self,
        table_name: Option<&[u8]>,
        only_key: Option<KeyCode>,
        notes_mode: bool,
        order: SortOrder,
        direction: SortDirection,
        differences: &mut Vec<Difference>,
    ) -> Result<Vec<RowRef<'a>>, Failure> {
        if let Some(name) = table_name {
            let Some(table_idx) = self.find_table(name) else {
                return Err(Failure::Command(CommandError::NoTable {
                    name: name.to_vec(),
                }));
            };
            if let Some(key) = only_key {
                let mut rows = Vec::new();
                if let Ok(pos) = self.tables[table_idx]
                    .active
                    .binary_search_by_key(&key, |record| record.key)
                {
                    rows.push(self.row_ref(table_idx, pos));
                }
                return Ok(rows);
            }
            let mut rows = self.table_rows(table_idx);
            sort_rows(&mut rows, order, direction);
            return Ok(rows);
        }
        if notes_mode {
            let mut combined = Vec::new();
            for name in [PREFIX_TABLE, ROOT_TABLE] {
                if let Some(table_idx) = self.find_table(name) {
                    let mut rows = self.table_rows(table_idx);
                    sort_rows(&mut rows, order, direction);
                    combined.extend(rows);
                } else {
                    push_unique_difference(differences, Difference::ListNotesMissingTable);
                }
            }
            return Ok(combined);
        }
        let mut rows = Vec::new();
        for table_idx in 0..self.tables.len() {
            rows.extend(self.table_rows(table_idx));
        }
        sort_rows(&mut rows, order, direction);
        Ok(rows)
    }

    fn table_rows(&self, table_idx: usize) -> Vec<RowRef<'_>> {
        let mut rows = Vec::with_capacity(self.tables[table_idx].active.len());
        for pos in 0..self.tables[table_idx].active.len() {
            rows.push(self.row_ref(table_idx, pos));
        }
        rows
    }

    fn row_ref(&self, table_idx: usize, pos: usize) -> RowRef<'_> {
        let table = &self.tables[table_idx];
        let record = table.active[pos];
        RowRef {
            table_name: table.name.slice(&self.bytes),
            key: record.key,
            command: record.command.slice(&self.bytes),
            note: record.note().map(|span| span.slice(&self.bytes)),
            repeat: record.repeat,
        }
    }

    fn render_list_rows(
        &self,
        request: ListRequest<'_>,
        rows: &[RowRef<'_>],
        differences: &mut Vec<Difference>,
    ) -> Result<ListOutput, Failure> {
        if let Some(raw) = request.prefix_override {
            check_slice_limit(
                c_string(raw).len(),
                PREFIX_BYTES_MAX,
                LimitKind::PrefixBytes,
            )
            .map_err(|limit| Failure::Command(CommandError::Limit(limit)))?;
        }
        match request.format {
            None => render_default_list(request, rows, differences),
            Some(raw_template) => {
                render_format_list(request, c_string(raw_template), rows, differences)
            }
        }
    }

    /// Iterates over all existing table names in lexicographical order.
    pub fn table_names(&self) -> impl Iterator<Item = &[u8]> {
        self.tables
            .iter()
            .map(|table| table.name.slice(&self.bytes))
    }

    /// Iterates over active bindings in `table` ordered by normalized
    /// [`KeyCode`].
    pub fn table_bindings(&self, table: &[u8]) -> Option<impl Iterator<Item = BindingView<'_>>> {
        let index = self.find_table(c_string(table))?;
        Some(
            self.tables[index]
                .active
                .iter()
                .map(|entry| self.binding_view(*entry, true)),
        )
    }
}

/// Encode a `send-keys` request into pane input bytes and a repetition count.
///
/// Rejects [`ClientAccess::ReadOnly`], expands and checks `-N` repeat counts
/// (`1..=u32::MAX`), applies [`PaneKeyModes::after_reset`] when
/// [`ResetInput::Yes`], enforces [`SEND_BYTES_MAX`] on both input and output,
/// and encodes each argument under `request.mode`. Under [`SendMode::Named`],
/// unknown keys, [`KeyCode::NONE`], mouse keys and rejected keys fall back to
/// [`encode_literal_text`].
///
/// [`SendOutput::pane_bytes`] holds one repetition; write it
/// [`SendOutput::repetitions`] times to the pane.
///
/// # Example
///
/// ```
/// use multiplexer_state::keys::{
///     ClientAccess, PaneKeyModes, ResetInput, SendKeysRequest, SendMode,
///     SendOutput, send_keys,
/// };
/// use multiplexer_text::key::KeyCode;
///
/// let out = send_keys(SendKeysRequest {
///     args: &[b"C-c", b"Enter"],
///     mode: SendMode::Named,
///     repeat_count: Some(b"2"),
///     reset_input: ResetInput::No,
///     client_access: ClientAccess::ReadWrite,
///     event_key: KeyCode::NONE,
///     pane_modes: PaneKeyModes::standard(),
/// });
/// assert_eq!(
///     out.result,
///     Ok(SendOutput {
///         pane_bytes: b"\x03\r".to_vec(),
///         repetitions: 2,
///         reset_input: false,
///     }),
/// );
/// ```
pub fn send_keys(request: SendKeysRequest<'_>) -> CommandOutcome<SendOutput> {
    let mut differences = Vec::new();
    if request.client_access == ClientAccess::ReadOnly {
        return CommandOutcome::err(Failure::Command(CommandError::ClientReadOnly), differences);
    }
    let repetitions = match request.repeat_count {
        None => 1,
        Some(raw) => match parse_expanded_repeat(c_string(raw)) {
            Ok(count) => count,
            Err(failure) => return CommandOutcome::err(failure, differences),
        },
    };
    let reset_input = request.reset_input == ResetInput::Yes;
    let effective_modes = if reset_input {
        request.pane_modes.after_reset()
    } else {
        request.pane_modes
    };
    if request.args.is_empty() {
        let mut pane_bytes = Vec::new();
        if request.repeat_count.is_none()
            && !reset_input
            && !request.event_key.is_mouse()
            && let EncodeOutcome::Rejected {
                difference: Some(diff),
            } = encode_key(request.event_key, effective_modes, &mut pane_bytes)
        {
            push_unique_difference(&mut differences, diff);
        }
        return CommandOutcome::ok(
            SendOutput {
                pane_bytes,
                repetitions: 1,
                reset_input,
            },
            differences,
        );
    }
    if let Err(limit) = check_send_input_limit(request.args) {
        return CommandOutcome::err(Failure::Command(CommandError::Limit(limit)), differences);
    }
    let mut pane_bytes = Vec::new();
    let mut key_scratch = Vec::with_capacity(32);
    for &arg in request.args {
        if let Err(failure) = encode_send_argument(
            c_string(arg),
            request.mode,
            effective_modes,
            &mut key_scratch,
            &mut pane_bytes,
            &mut differences,
        ) {
            return CommandOutcome::err(failure, differences);
        }
    }
    CommandOutcome::ok(
        SendOutput {
            pane_bytes,
            repetitions,
            reset_input,
        },
        differences,
    )
}

/// Encode the primary or secondary prefix key (`send-prefix`) into pane bytes.
///
/// Rejects [`ClientAccess::ReadOnly`], picks `prefix` or `prefix2` via
/// `request.choice`, and encodes it with [`encode_key`] (skipping mouse keys).
pub fn send_prefix(request: SendPrefixRequest) -> CommandOutcome<SendOutput> {
    let mut differences = Vec::new();
    if request.client_access == ClientAccess::ReadOnly {
        return CommandOutcome::err(Failure::Command(CommandError::ClientReadOnly), differences);
    }
    let key = match request.choice {
        PrefixChoice::Primary => request.prefix,
        PrefixChoice::Secondary => request.prefix2,
    };
    let mut pane_bytes = Vec::new();
    if !key.is_mouse()
        && let EncodeOutcome::Rejected {
            difference: Some(diff),
        } = encode_key(key, request.pane_modes, &mut pane_bytes)
    {
        push_unique_difference(&mut differences, diff);
    }
    CommandOutcome::ok(
        SendOutput {
            pane_bytes,
            repetitions: 1,
            reset_input: false,
        },
        differences,
    )
}

#[derive(Clone, Copy)]
struct AddPlan {
    table_pos: Result<usize, usize>,
    existing_pos: Option<usize>,
    freed_bytes: u32,
    added_bytes: u32,
}

struct ResetTablePlan {
    default_positions: Vec<usize>,
    freed_bytes: u32,
    added_bytes: u32,
}

#[derive(Clone, Copy)]
struct RowRef<'a> {
    table_name: &'a [u8],
    key: KeyCode,
    command: &'a [u8],
    note: Option<&'a [u8]>,
    repeat: Repeat,
}

#[derive(Clone, Copy)]
struct ListingMeta<'a> {
    notes_count: u32,
    has_repeat: bool,
    key_width: u32,
    table_width: u32,
    prefix: &'a [u8],
}

#[derive(Clone, Copy)]
struct FormattedKey {
    bytes: [u8; 64],
    len: u8,
    truncated: bool,
}

impl FormattedKey {
    fn from_key(key: KeyCode) -> Self {
        let mut scratch = Vec::with_capacity(64);
        let truncated = match key.format_into(&mut scratch) {
            KeyFormat::Formatted => false,
            KeyFormat::TruncatedInTmux => true,
        };
        assert!(
            scratch.len() <= 64,
            "formatted key length {} exceeds 64",
            scratch.len()
        );
        let mut bytes = [0u8; 64];
        bytes[..scratch.len()].copy_from_slice(&scratch);
        let len = u8::try_from(scratch.len()).expect("validated key length fits in u8");
        Self {
            bytes,
            len,
            truncated,
        }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

enum CachedPrefix<'a> {
    Borrowed(&'a [u8]),
    Formatted(FormattedKey),
}

struct FormatCache<'a> {
    rows: &'a [RowRef<'a>],
    request: ListRequest<'a>,
    has_repeat: Option<bool>,
    table_width: Option<u32>,
    key_width: Option<(u32, bool)>,
    prefix: Option<CachedPrefix<'a>>,
}

impl<'a> FormatCache<'a> {
    fn new(request: ListRequest<'a>, rows: &'a [RowRef<'a>]) -> Self {
        Self {
            rows,
            request,
            has_repeat: None,
            table_width: None,
            key_width: None,
            prefix: None,
        }
    }

    fn has_repeat(&mut self) -> bool {
        *self
            .has_repeat
            .get_or_insert_with(|| self.rows.iter().any(|row| row.repeat == Repeat::Yes))
    }

    fn table_width(&mut self) -> u32 {
        *self.table_width.get_or_insert_with(|| {
            self.rows
                .iter()
                .fold(0u32, |acc, row| acc.max(width::bytes(row.table_name)))
        })
    }

    fn key_width(&mut self) -> (u32, bool) {
        if let Some(cached) = self.key_width {
            return cached;
        }
        let computed = compute_key_width(self.rows);
        self.key_width = Some(computed);
        computed
    }

    fn prefix(&mut self, use_kind: LookupUse, differences: &mut Vec<Difference>) -> VarValue<'a> {
        if self.prefix.is_none() {
            let value = if let Some(override_bytes) = self.request.prefix_override {
                CachedPrefix::Borrowed(c_string(override_bytes))
            } else if self.request.global_prefix == KeyCode::NONE {
                CachedPrefix::Borrowed(b"")
            } else {
                CachedPrefix::Formatted(FormattedKey::from_key(self.request.global_prefix))
            };
            self.prefix = Some(value);
        }
        let Some(cached) = &self.prefix else {
            unreachable!("prefix initialized above");
        };
        match cached {
            CachedPrefix::Borrowed(bytes) => VarValue::Borrowed(bytes),
            CachedPrefix::Formatted(formatted) => {
                if use_kind == LookupUse::Value && formatted.truncated {
                    push_unique_difference(differences, Difference::User1000Truncated);
                }
                VarValue::inline(formatted.as_bytes())
            }
        }
    }
}

fn check_send_input_limit(args: &[&[u8]]) -> Result<(), LimitError> {
    if args.len() > SEND_BYTES_MAX as usize {
        return Err(LimitError {
            kind: LimitKind::SendBytes,
            max: SEND_BYTES_MAX,
        });
    }
    let mut total = 0u32;
    for &arg in args {
        let len = check_slice_limit(c_string(arg).len(), SEND_BYTES_MAX, LimitKind::SendBytes)?;
        total = total.checked_add(len).ok_or(LimitError {
            kind: LimitKind::SendBytes,
            max: SEND_BYTES_MAX,
        })?;
        if total > SEND_BYTES_MAX {
            return Err(LimitError {
                kind: LimitKind::SendBytes,
                max: SEND_BYTES_MAX,
            });
        }
    }
    Ok(())
}

fn append_send_bytes(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Failure> {
    let next = out.len().checked_add(bytes.len());
    if next.is_none_or(|total| total > SEND_BYTES_MAX as usize) {
        return Err(Failure::Command(CommandError::Limit(LimitError {
            kind: LimitKind::SendBytes,
            max: SEND_BYTES_MAX,
        })));
    }
    out.extend_from_slice(bytes);
    Ok(())
}

fn encode_send_argument(
    text: &[u8],
    mode: SendMode,
    pane_modes: PaneKeyModes,
    key_scratch: &mut Vec<u8>,
    out: &mut Vec<u8>,
    differences: &mut Vec<Difference>,
) -> Result<(), Failure> {
    match mode {
        SendMode::Hex => {
            if let Some(key) = parse_hex_literal(text) {
                key_scratch.clear();
                match encode_key(key, pane_modes, key_scratch) {
                    EncodeOutcome::Accepted | EncodeOutcome::Rejected { .. } => {}
                }
                append_send_bytes(out, key_scratch)?;
            }
            Ok(())
        }
        SendMode::Literal => encode_literal_bounded(text, pane_modes, out),
        SendMode::Named => match KeyCode::parse(text) {
            KeyParse::Unknown => encode_literal_bounded(text, pane_modes, out),
            KeyParse::Key(key) => {
                if key == KeyCode::NONE || key.is_mouse() {
                    return encode_literal_bounded(text, pane_modes, out);
                }
                key_scratch.clear();
                match encode_key(key, pane_modes, key_scratch) {
                    EncodeOutcome::Accepted => append_send_bytes(out, key_scratch),
                    EncodeOutcome::Rejected { difference } => {
                        if let Some(diff) = difference {
                            push_unique_difference(differences, diff);
                        }
                        encode_literal_bounded(text, pane_modes, out)
                    }
                }
            }
        },
    }
}

fn encode_literal_bounded(
    text: &[u8],
    pane_modes: PaneKeyModes,
    out: &mut Vec<u8>,
) -> Result<(), Failure> {
    let worst = out.len().checked_add(text.len());
    if worst.is_none_or(|total| total > SEND_BYTES_MAX as usize) {
        return Err(Failure::Command(CommandError::Limit(LimitError {
            kind: LimitKind::SendBytes,
            max: SEND_BYTES_MAX,
        })));
    }
    encode_literal_text(text, pane_modes, out);
    assert!(
        out.len() <= SEND_BYTES_MAX as usize,
        "send-keys output {} exceeded limit {}",
        out.len(),
        SEND_BYTES_MAX
    );
    Ok(())
}

fn parse_bindable_key(spelling: &[u8]) -> Result<KeyCode, Failure> {
    match KeyCode::parse(spelling) {
        KeyParse::Unknown => Err(Failure::Command(CommandError::UnknownKey {
            spelling: spelling.to_vec(),
        })),
        KeyParse::Key(key) => {
            if key == KeyCode::NONE {
                Err(Failure::Command(CommandError::UnknownKey {
                    spelling: spelling.to_vec(),
                }))
            } else {
                Ok(key.normalize())
            }
        }
    }
}

fn parse_list_key(spelling: &[u8]) -> Result<KeyCode, Failure> {
    match KeyCode::parse(spelling) {
        KeyParse::Unknown => Err(Failure::Command(CommandError::InvalidKey {
            spelling: spelling.to_vec(),
        })),
        KeyParse::Key(key) => Ok(key.normalize()),
    }
}

fn parse_sort_order(text: Option<&[u8]>) -> Result<SortOrder, CommandError> {
    let Some(raw) = text else {
        return Ok(SortOrder::Enumeration);
    };
    if raw.eq_ignore_ascii_case(b"order") {
        Ok(SortOrder::ReverseEnumeration)
    } else if raw.eq_ignore_ascii_case(b"index") || raw.eq_ignore_ascii_case(b"key") {
        Ok(SortOrder::Key)
    } else if raw.eq_ignore_ascii_case(b"modifier") {
        Ok(SortOrder::Modifier)
    } else if raw.eq_ignore_ascii_case(b"name") || raw.eq_ignore_ascii_case(b"title") {
        Ok(SortOrder::Table)
    } else if raw.eq_ignore_ascii_case(b"activity")
        || raw.eq_ignore_ascii_case(b"creation")
        || raw.eq_ignore_ascii_case(b"size")
        || raw.eq_ignore_ascii_case(b"z")
    {
        Ok(SortOrder::Other)
    } else {
        Err(CommandError::InvalidSortOrder)
    }
}

fn sort_rows(rows: &mut [RowRef<'_>], order: SortOrder, direction: SortDirection) {
    match order {
        SortOrder::Enumeration => {}
        SortOrder::ReverseEnumeration => {
            if direction == SortDirection::Reverse {
                rows.reverse();
            }
        }
        SortOrder::Key | SortOrder::Modifier | SortOrder::Table | SortOrder::Other => {
            crate::small_sort::sort_stable_by(rows, |left, right| {
                let cmp = compare_rows(order, *left, *right);
                match direction {
                    SortDirection::Forward => cmp,
                    SortDirection::Reverse => cmp.reverse(),
                }
            });
        }
    }
}

fn compare_rows(order: SortOrder, left: RowRef<'_>, right: RowRef<'_>) -> Ordering {
    let primary = match order {
        SortOrder::Key => left.key.cmp(&right.key),
        SortOrder::Modifier => left.key.modifiers().cmp(&right.key.modifiers()),
        SortOrder::Table
        | SortOrder::Enumeration
        | SortOrder::ReverseEnumeration
        | SortOrder::Other => Ordering::Equal,
    };
    primary
        .then_with(|| compare_ascii_case(left.table_name, right.table_name))
        .then_with(|| left.key.cmp(&right.key))
}

fn compare_ascii_case(left: &[u8], right: &[u8]) -> Ordering {
    let left_iter = left.iter().map(u8::to_ascii_lowercase);
    let right_iter = right.iter().map(u8::to_ascii_lowercase);
    left_iter.cmp(right_iter)
}

fn filter_list_rows(
    rows: &mut Vec<RowRef<'_>>,
    only_key: Option<KeyCode>,
    request: ListRequest<'_>,
) {
    let filter_notes = request.notes_count > 0 && request.notes_filter == NotesFilter::NotedOnly;
    rows.retain(|row| {
        let key_ok = only_key.is_none_or(|key| key == row.key);
        let note_ok = !filter_notes || row.note.is_some();
        key_ok && note_ok
    });
}

fn render_default_list(
    request: ListRequest<'_>,
    rows: &[RowRef<'_>],
    differences: &mut Vec<Difference>,
) -> Result<ListOutput, Failure> {
    if rows.is_empty() {
        return Ok(ListOutput {
            lines: Vec::new(),
            status: Vec::new(),
        });
    }
    let prefix_text = if request.notes_count > 0 {
        resolve_listing_prefix(request, differences)
    } else {
        Cow::Borrowed(b"".as_slice())
    };
    let mut key_scratch = Vec::with_capacity(64);
    let mut key_width = 0u32;
    let mut table_width = 0u32;
    let mut has_repeat = false;
    for row in rows {
        key_scratch.clear();
        format_key_checked(row.key, &mut key_scratch, differences);
        key_width = key_width.max(width::bytes(&key_scratch));
        table_width = table_width.max(width::bytes(row.table_name));
        if row.repeat == Repeat::Yes {
            has_repeat = true;
        }
    }
    let meta = ListingMeta {
        notes_count: request.notes_count,
        has_repeat,
        key_width,
        table_width,
        prefix: prefix_text.as_ref(),
    };
    let status_sink = request.single == SingleMode::First && request.sink == ListSink::Status;
    let mut rendered = Vec::new();
    let mut escaped_scratch = Vec::with_capacity(128);
    let mut total_bytes = 0u32;
    for row in rows {
        key_scratch.clear();
        format_key_checked(row.key, &mut key_scratch, differences);
        let line = render_default_row_bounded(
            meta,
            *row,
            &key_scratch,
            &mut escaped_scratch,
            &mut total_bytes,
        )?;
        if status_sink || !line.is_empty() {
            rendered.push(line);
        }
    }
    Ok(finish_list_output(status_sink, rendered))
}

fn render_format_list(
    request: ListRequest<'_>,
    template: &[u8],
    rows: &[RowRef<'_>],
    differences: &mut Vec<Difference>,
) -> Result<ListOutput, Failure> {
    check_slice_limit(template.len(), FORMAT_BYTES_MAX, LimitKind::FormatBytes)
        .map_err(|limit| Failure::Command(CommandError::Limit(limit)))?;
    if rows.is_empty() {
        return Ok(ListOutput {
            lines: Vec::new(),
            status: Vec::new(),
        });
    }
    let status_sink = request.single == SingleMode::First && request.sink == ListSink::Status;
    let mut cache = FormatCache::new(request, rows);
    let mut rendered = Vec::new();
    let mut total_bytes = 0u32;
    for row in rows {
        let remaining = (LIST_OUTPUT_BYTES_MAX - total_bytes) as usize;
        let mut line = render_format_row(template, &mut cache, *row, remaining, differences)?;
        let line_len = c_string(&line).len();
        line.truncate(line_len);
        if status_sink || !line.is_empty() {
            let added = u32::try_from(line.len()).expect("bounded line length fits in u32");
            total_bytes = total_bytes
                .checked_add(added)
                .expect("bounded total output fits in u32");
            assert!(
                total_bytes <= LIST_OUTPUT_BYTES_MAX,
                "list output {total_bytes} exceeded limit {LIST_OUTPUT_BYTES_MAX}"
            );
            rendered.push(line);
        }
    }
    Ok(finish_list_output(status_sink, rendered))
}

fn finish_list_output(status_sink: bool, rendered: Vec<Vec<u8>>) -> ListOutput {
    if status_sink {
        ListOutput {
            lines: Vec::new(),
            status: rendered,
        }
    } else {
        ListOutput {
            lines: rendered,
            status: Vec::new(),
        }
    }
}

fn compute_key_width(rows: &[RowRef<'_>]) -> (u32, bool) {
    let mut lib_width = 0u32;
    let mut tmux_width = 0u32;
    let mut scratch = Vec::with_capacity(64);
    for row in rows {
        scratch.clear();
        match row.key.format_into(&mut scratch) {
            KeyFormat::Formatted => {
                let w = width::bytes(&scratch);
                lib_width = lib_width.max(w);
                tmux_width = tmux_width.max(w);
            }
            KeyFormat::TruncatedInTmux => {
                let w = width::bytes(&scratch);
                lib_width = lib_width.max(w);
                let tmux_w = modifier_prefix_width(row.key) + 7;
                tmux_width = tmux_width.max(tmux_w);
            }
        }
    }
    (lib_width, lib_width != tmux_width)
}

fn modifier_prefix_width(key: KeyCode) -> u32 {
    let mods = key.modifiers();
    let mut total = 0u32;
    if (mods & CTRL) != 0 {
        total += 2;
    }
    if (mods & META) != 0 {
        total += 2;
    }
    if (mods & SHIFT) != 0 {
        total += 2;
    }
    total
}

fn resolve_listing_prefix<'a>(
    request: ListRequest<'a>,
    differences: &mut Vec<Difference>,
) -> Cow<'a, [u8]> {
    if let Some(override_bytes) = request.prefix_override {
        return Cow::Borrowed(c_string(override_bytes));
    }
    if request.global_prefix == KeyCode::NONE {
        return Cow::Borrowed(b"");
    }
    let mut out = Vec::with_capacity(64);
    format_key_checked(request.global_prefix, &mut out, differences);
    Cow::Owned(out)
}

fn format_key_checked(key: KeyCode, out: &mut Vec<u8>, differences: &mut Vec<Difference>) {
    match key.format_into(out) {
        KeyFormat::Formatted => {}
        KeyFormat::TruncatedInTmux => {
            push_unique_difference(differences, Difference::User1000Truncated);
        }
    }
}

fn charge_list_output(total_bytes: &mut u32, added: usize) -> Result<(), Failure> {
    let added_u32 = check_slice_limit(added, LIST_OUTPUT_BYTES_MAX, LimitKind::ListOutputBytes)
        .map_err(|limit| Failure::Command(CommandError::Limit(limit)))?;
    let next = total_bytes
        .checked_add(added_u32)
        .ok_or(Failure::Command(CommandError::Limit(LimitError {
            kind: LimitKind::ListOutputBytes,
            max: LIST_OUTPUT_BYTES_MAX,
        })))?;
    if next > LIST_OUTPUT_BYTES_MAX {
        return Err(Failure::Command(CommandError::Limit(LimitError {
            kind: LimitKind::ListOutputBytes,
            max: LIST_OUTPUT_BYTES_MAX,
        })));
    }
    *total_bytes = next;
    Ok(())
}

fn render_default_row_bounded(
    meta: ListingMeta<'_>,
    row: RowRef<'_>,
    key_str: &[u8],
    escaped_key: &mut Vec<u8>,
    total_bytes: &mut u32,
) -> Result<Vec<u8>, Failure> {
    if meta.notes_count > 0 {
        let note = row.note.unwrap_or(b"");
        let description = if note.is_empty() || note == b"0" {
            row.command
        } else {
            note
        };
        let key_pad = meta.key_width.saturating_sub(width::bytes(key_str)) as usize;
        let row_len = meta
            .prefix
            .len()
            .saturating_add(1)
            .saturating_add(key_str.len())
            .saturating_add(key_pad)
            .saturating_add(1)
            .saturating_add(description.len());
        charge_list_output(total_bytes, row_len)?;
        let mut out = Vec::with_capacity(row_len);
        out.extend_from_slice(meta.prefix);
        out.push(b' ');
        pad_into(key_str, meta.key_width, &mut out);
        out.push(b' ');
        out.extend_from_slice(description);
        assert_eq!(out.len(), row_len);
        return Ok(out);
    }
    escaped_key.clear();
    vis::escape_into(key_str, escaped_key);
    let repeat_len = if meta.has_repeat { 2usize } else { 0usize };
    let table_pad = meta
        .table_width
        .saturating_sub(width::bytes(row.table_name)) as usize;
    let key_pad = meta.key_width.saturating_sub(width::bytes(escaped_key)) as usize;
    let row_len = 9usize
        .saturating_add(repeat_len)
        .saturating_add(4)
        .saturating_add(row.table_name.len())
        .saturating_add(table_pad)
        .saturating_add(1)
        .saturating_add(escaped_key.len())
        .saturating_add(key_pad)
        .saturating_add(1)
        .saturating_add(row.command.len());
    charge_list_output(total_bytes, row_len)?;
    let mut out = Vec::with_capacity(row_len);
    out.extend_from_slice(b"bind-key ");
    if meta.has_repeat {
        if row.repeat == Repeat::Yes {
            out.extend_from_slice(b"-r");
        } else {
            out.extend_from_slice(b"  ");
        }
    }
    out.extend_from_slice(b" -T ");
    pad_into(row.table_name, meta.table_width, &mut out);
    out.push(b' ');
    pad_into(escaped_key, meta.key_width, &mut out);
    out.push(b' ');
    out.extend_from_slice(row.command);
    assert_eq!(out.len(), row_len);
    Ok(out)
}

fn render_format_row<'a>(
    template: &'a [u8],
    cache: &mut FormatCache<'a>,
    row: RowRef<'a>,
    remaining_bytes: usize,
    differences: &mut Vec<Difference>,
) -> Result<Vec<u8>, Failure> {
    let mut row_key: Option<FormattedKey> = None;
    let budget = OutputBudget {
        remaining: remaining_bytes,
        limit_kind: LimitKind::ListOutputBytes,
        limit_max: LIST_OUTPUT_BYTES_MAX,
    };
    format::expand(template, budget, |name, use_kind| {
        Ok(lookup_row_var(
            name,
            use_kind,
            cache,
            row,
            &mut row_key,
            differences,
        ))
    })
}

fn lookup_row_var<'a>(
    name: &[u8],
    use_kind: LookupUse,
    cache: &mut FormatCache<'a>,
    row: RowRef<'a>,
    row_key: &mut Option<FormattedKey>,
    differences: &mut Vec<Difference>,
) -> Option<VarValue<'a>> {
    match name {
        b"notes_only" => Some(format_u32_var(cache.request.notes_count)),
        b"key_has_repeat" => Some(VarValue::Borrowed(if cache.has_repeat() {
            b"1"
        } else {
            b"0"
        })),
        b"key_string_width" => {
            let (lib_width, differs) = cache.key_width();
            if use_kind == LookupUse::Value && differs {
                push_unique_difference(differences, Difference::User1000Truncated);
            }
            Some(format_u32_var(lib_width))
        }
        b"key_table_width" => Some(format_u32_var(cache.table_width())),
        b"key_repeat" => Some(VarValue::Borrowed(if row.repeat == Repeat::Yes {
            b"1"
        } else {
            b"0"
        })),
        b"key_note" => Some(VarValue::Borrowed(row.note.unwrap_or(b""))),
        b"key_prefix" => Some(cache.prefix(use_kind, differences)),
        b"key_table" => Some(VarValue::Borrowed(row.table_name)),
        b"key_string" => {
            let formatted = if let Some(cached) = *row_key {
                cached
            } else {
                let computed = FormattedKey::from_key(row.key);
                *row_key = Some(computed);
                computed
            };
            if use_kind == LookupUse::Value && formatted.truncated {
                push_unique_difference(differences, Difference::User1000Truncated);
            }
            Some(VarValue::inline(formatted.as_bytes()))
        }
        b"key_command" => Some(VarValue::Borrowed(row.command)),
        _ => None,
    }
}

fn format_u32_var(mut value: u32) -> VarValue<'static> {
    if value == 0 {
        return VarValue::Borrowed(b"0");
    }
    let mut digits = [0u8; 10];
    let mut pos = digits.len();
    while value > 0 {
        pos -= 1;
        let digit = u8::try_from(value.rem_euclid(10)).expect("decimal digit fits in u8");
        digits[pos] = b'0' + digit;
        value = value.div_euclid(10);
    }
    VarValue::inline(&digits[pos..])
}

fn parse_expanded_repeat(raw: &[u8]) -> Result<u32, Failure> {
    let budget = OutputBudget {
        remaining: FORMAT_BYTES_MAX as usize,
        limit_kind: LimitKind::FormatBytes,
        limit_max: FORMAT_BYTES_MAX,
    };
    let expanded = format::expand(raw, budget, |_, _| Ok(None))?;
    let trimmed = trim_leading_ascii_whitespace(c_string(&expanded));
    let (negative, digits) = match trimmed.first() {
        Some(&b'-') => (true, &trimmed[1..]),
        Some(&b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if digits.is_empty() {
        return Err(Failure::Command(CommandError::RepeatCountInvalid));
    }
    let limit = u64::from(u32::MAX) + 1;
    let mut value = 0u64;
    for &byte in digits {
        if !byte.is_ascii_digit() {
            return Err(Failure::Command(CommandError::RepeatCountInvalid));
        }
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'))
            .min(limit);
    }
    if negative || value == 0 {
        return Err(Failure::Command(CommandError::RepeatCountTooSmall));
    }
    if value > u64::from(u32::MAX) {
        return Err(Failure::Command(CommandError::RepeatCountTooLarge));
    }
    Ok(u32::try_from(value).expect("validated repeat count fits in u32"))
}

fn pad_into(text: &[u8], target_width: u32, out: &mut Vec<u8>) {
    out.extend_from_slice(text);
    let current = width::bytes(text);
    let spaces = target_width.saturating_sub(current);
    for _ in 0..spaces {
        out.push(b' ');
    }
}

fn table_entries_bytes(table: &TableRecord) -> u32 {
    let mut total = 0u32;
    for record in &table.active {
        total = total
            .checked_add(record.byte_len())
            .expect("table active bytes fit in u32");
    }
    for record in &table.defaults {
        total = total
            .checked_add(record.byte_len())
            .expect("table default bytes fit in u32");
    }
    total
}

fn copy_span(source: &[u8], span: ByteSpan, dest: &mut Vec<u8>) -> ByteSpan {
    let start = u32::try_from(dest.len()).expect("compacted offset fits in u32");
    dest.extend_from_slice(span.slice(source));
    ByteSpan {
        start,
        len: span.len,
    }
}

fn check_slice_limit(actual: usize, max: u32, kind: LimitKind) -> Result<u32, LimitError> {
    let Ok(len) = u32::try_from(actual) else {
        return Err(LimitError { kind, max });
    };
    if len > max {
        return Err(LimitError { kind, max });
    }
    Ok(len)
}

fn push_unique_difference(differences: &mut Vec<Difference>, diff: Difference) {
    if !differences.contains(&diff) {
        differences.push(diff);
    }
}

fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn trim_leading_ascii_whitespace(mut bytes: &[u8]) -> &[u8] {
    while let Some(&first) = bytes.first() {
        if matches!(first, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
            bytes = &bytes[1..];
        } else {
            break;
        }
    }
    bytes
}

fn join_prefix(prefix: &[u8], tail: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(prefix.len() + tail.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(tail);
    out
}

fn join_three(first: &[u8], middle: &[u8], last: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(first.len() + middle.len() + last.len());
    out.extend_from_slice(first);
    out.extend_from_slice(middle);
    out.extend_from_slice(last);
    out
}

fn compact_record(
    record: &mut BindingRecord,
    old_bytes: &[u8],
    next_bytes: &mut Vec<u8>,
    old_parsed: &[Arc<[Command]>],
    remap: &mut [u32],
    next_parsed: &mut Vec<Arc<[Command]>>,
) {
    record.command = copy_span(old_bytes, record.command, next_bytes);
    if let Some(note) = record.note() {
        record.set_note(Some(copy_span(old_bytes, note, next_bytes)));
    }
    if record.parsed_slot != NO_PARSED && (record.parsed_slot & DEFAULT_PARSED_TAG) == 0 {
        let old_idx = record.parsed_slot as usize;
        if remap[old_idx] == NO_PARSED {
            let new_slot = u32::try_from(next_parsed.len()).expect("compacted slot fits in u32");
            next_parsed.push(Arc::clone(&old_parsed[old_idx]));
            remap[old_idx] = new_slot;
        }
        record.parsed_slot = remap[old_idx];
    }
}

static DEFAULT_PARSED_CACHE: [OnceLock<Arc<[Command]>>; DEFAULT_BINDINGS.len()] =
    [const { OnceLock::new() }; DEFAULT_BINDINGS.len()];

fn default_parsed_command_cached(index: usize) -> Option<&'static Arc<[Command]>> {
    DEFAULT_PARSED_CACHE[index].get()
}

fn default_parsed_command(index: usize) -> &'static Arc<[Command]> {
    DEFAULT_PARSED_CACHE[index].get_or_init(|| {
        let entry = &DEFAULT_BINDINGS[index];
        let unescaped = unescape_top_level_semicolons(entry.command);
        let mut env = ParseEnv::new();
        let parsed = parse_string(&ParseContext::empty(), &mut env, &unescaped)
            .result
            .expect("built-in default binding parses cleanly");
        Arc::from(parsed)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanQuote {
    None,
    Single,
    Double,
}

/// Turn unquoted top-level ` \; ` command separators back into ` ; `.
///
/// Reverses escaped command separators produced when formatting key bindings,
/// leaving semicolons inside single quotes, double quotes and `{ ... }` blocks
/// untouched.
///
/// ```
/// use multiplexer_state::keys::unescape_top_level_semicolons;
///
/// assert_eq!(
///     unescape_top_level_semicolons(b"new-window \\; next-window"),
///     b"new-window ; next-window",
/// );
/// assert_eq!(
///     unescape_top_level_semicolons(b"display-message \"a \\; b\""),
///     b"display-message \"a \\; b\"",
/// );
/// ```
pub fn unescape_top_level_semicolons(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    unescape_top_level_semicolons_into(input, &mut out);
    out
}

/// Same as [`unescape_top_level_semicolons`], appending to a `Vec` you reuse.
pub fn unescape_top_level_semicolons_into(input: &[u8], out: &mut Vec<u8>) {
    let mut quote = ScanQuote::None;
    let mut brace_depth = 0u32;
    let mut index = 0usize;
    while index < input.len() {
        let byte = input[index];
        match quote {
            ScanQuote::Single => {
                out.push(byte);
                if byte == b'\'' {
                    quote = ScanQuote::None;
                }
                index += 1;
            }
            ScanQuote::Double => {
                out.push(byte);
                if byte == b'\\' && index + 1 < input.len() {
                    out.push(input[index + 1]);
                    index += 2;
                    continue;
                }
                if byte == b'"' {
                    quote = ScanQuote::None;
                }
                index += 1;
            }
            ScanQuote::None => {
                if brace_depth == 0
                    && byte == b'\\'
                    && input.get(index + 1) == Some(&b';')
                    && index > 0
                    && input[index - 1] == b' '
                    && input.get(index + 2) == Some(&b' ')
                {
                    out.push(b';');
                    index += 2;
                    continue;
                }
                if byte == b'\\' && index + 1 < input.len() {
                    out.push(byte);
                    out.push(input[index + 1]);
                    index += 2;
                    continue;
                }
                if byte == b'\'' {
                    quote = ScanQuote::Single;
                } else if byte == b'"' {
                    quote = ScanQuote::Double;
                } else if byte == b'{' {
                    brace_depth = brace_depth.saturating_add(1);
                } else if byte == b'}' {
                    brace_depth = brace_depth.saturating_sub(1);
                }
                out.push(byte);
                index += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_limits() -> Limits {
        Limits {
            tables: TABLES_MAX,
            bindings_per_table: BINDINGS_PER_TABLE_MAX,
            table_name_bytes: TABLE_NAME_BYTES_MAX,
            note_bytes: NOTE_BYTES_MAX,
            command_bytes: COMMAND_BYTES_MAX,
            total_bytes: TOTAL_BYTES_MAX,
        }
    }

    #[test]
    fn fix_list_notes_missing_table_lists_existing_tables() {
        let mut store = Store::try_new(default_limits()).unwrap();
        let bind_root = store.bind_key(BindRequest {
            table: b"root",
            key: b"z",
            note: Some(b"root tip"),
            repeat: Repeat::No,
            command: Some(b"display-message"),
        });
        assert_eq!(bind_root.result, Ok(()));
        assert!(bind_root.differences.is_empty());

        let outcome = store.list_keys(ListRequest {
            table: None,
            key: None,
            notes_count: 1,
            notes_filter: NotesFilter::NotedOnly,
            single: SingleMode::All,
            sort: None,
            direction: SortDirection::Forward,
            format: None,
            prefix_override: None,
            global_prefix: DEFAULT_PREFIX,
            sink: ListSink::Output,
        });
        assert_eq!(outcome.differences, vec![Difference::ListNotesMissingTable]);
        assert_eq!(
            outcome.result,
            Ok(ListOutput {
                lines: vec![b"C-b z root tip".to_vec()],
                status: Vec::new(),
            })
        );
    }

    #[test]
    fn fix_ctrl_nul_strchr_rejects_and_falls_back() {
        let outcome = send_keys(SendKeysRequest {
            args: &[b"C-[NUL]"],
            mode: SendMode::Named,
            repeat_count: None,
            reset_input: ResetInput::No,
            client_access: ClientAccess::ReadWrite,
            event_key: KeyCode::NONE,
            pane_modes: PaneKeyModes::standard(),
        });
        assert_eq!(outcome.differences, vec![Difference::CtrlNulStrchr]);
        assert_eq!(
            outcome.result,
            Ok(SendOutput {
                pane_bytes: b"C-[NUL]".to_vec(),
                repetitions: 1,
                reset_input: false,
            })
        );
    }

    #[test]
    fn fix_meta_ctrl_reject_writes_no_stray_esc_before_fallback() {
        let outcome = send_keys(SendKeysRequest {
            args: &[b"M-C-#"],
            mode: SendMode::Named,
            repeat_count: None,
            reset_input: ResetInput::No,
            client_access: ClientAccess::ReadWrite,
            event_key: KeyCode::NONE,
            pane_modes: PaneKeyModes::standard(),
        });
        assert_eq!(outcome.differences, vec![Difference::MetaCtrlRejectPartial]);
        assert_eq!(
            outcome.result,
            Ok(SendOutput {
                pane_bytes: b"M-C-#".to_vec(),
                repetitions: 1,
                reset_input: false,
            })
        );

        let dollar = send_keys(SendKeysRequest {
            args: &[b"C-M-$"],
            mode: SendMode::Named,
            repeat_count: None,
            reset_input: ResetInput::No,
            client_access: ClientAccess::ReadWrite,
            event_key: KeyCode::NONE,
            pane_modes: PaneKeyModes::standard(),
        });
        assert_eq!(dollar.differences, vec![Difference::MetaCtrlRejectPartial]);
        assert_eq!(
            dollar.result,
            Ok(SendOutput {
                pane_bytes: b"C-M-$".to_vec(),
                repetitions: 1,
                reset_input: false,
            })
        );
    }

    #[test]
    fn defaults_and_root_unbind_and_reset_match_tmux() {
        let mut store = Store::try_with_defaults(default_limits()).unwrap();
        assert_eq!(store.table_count(), 5);
        assert_eq!(
            store.binding(b"prefix", DEFAULT_PREFIX).map(|view| (
                view.command,
                view.note,
                view.repeat
            )),
            Some((
                b"send-prefix".as_slice(),
                Some(b"Send the prefix key".as_slice()),
                Repeat::No,
            ))
        );

        let overwrite = store.bind_key(BindRequest {
            table: b"prefix",
            key: b"C-b",
            note: Some(b"custom"),
            repeat: Repeat::Yes,
            command: Some(b"list-buffers"),
        });
        assert_eq!(overwrite.result, Ok(()));
        store.reset_key(b"prefix", DEFAULT_PREFIX).unwrap();
        assert_eq!(
            store.binding(b"prefix", DEFAULT_PREFIX).unwrap().command,
            b"send-prefix"
        );

        let unbind_root = store.unbind_key(UnbindRequest {
            table: b"root",
            action: UnbindAction::All { extra_key: None },
            quiet: QuietMode::Loud,
        });
        assert_eq!(unbind_root.result, Ok(()));
        assert!(store.has_table(b"root"));
    }

    #[test]
    fn pane_modes_encode_cursor_keypad_paste_and_extended_keys() {
        let mut out = Vec::new();
        let KeyParse::Key(up) = KeyCode::parse(b"Up") else {
            panic!("expected Up");
        };
        let KeyParse::Key(kp5) = KeyCode::parse(b"KP5") else {
            panic!("expected KP5");
        };
        let KeyParse::Key(ctrl_a) = KeyCode::parse(b"C-a") else {
            panic!("expected C-a");
        };
        let paste_start = KeyCode::from_raw(multiplexer_text::key::PASTE_START);
        let mut app_modes = PaneKeyModes::standard();
        app_modes.cursor_keys = CursorKeyMode::Application;
        app_modes.keypad = KeypadMode::Application;
        app_modes.bracketed_paste = BracketedPasteMode::Enabled;
        app_modes.extended_keys = ExtendedKeysMode::Mode2;
        app_modes.extended_keys_format = ExtendedKeysFormat::CsiU;

        assert_eq!(encode_key(up, app_modes, &mut out), EncodeOutcome::Accepted);
        assert_eq!(out, b"\x1bOA");

        out.clear();
        assert_eq!(
            encode_key(kp5, app_modes, &mut out),
            EncodeOutcome::Accepted
        );
        assert_eq!(out, b"\x1bOu");

        out.clear();
        assert_eq!(
            encode_key(paste_start, app_modes, &mut out),
            EncodeOutcome::Accepted
        );
        assert_eq!(out, b"\x1b[200~");

        out.clear();
        assert_eq!(
            encode_key(paste_start, PaneKeyModes::standard(), &mut out),
            EncodeOutcome::Accepted
        );
        assert!(out.is_empty());

        out.clear();
        assert_eq!(
            encode_key(ctrl_a, app_modes, &mut out),
            EncodeOutcome::Accepted
        );
        assert_eq!(out, b"\x1b[97;5u");

        app_modes.extended_keys_format = ExtendedKeysFormat::Xterm;
        out.clear();
        assert_eq!(
            encode_key(ctrl_a, app_modes, &mut out),
            EncodeOutcome::Accepted
        );
        assert_eq!(out, b"\x1b[27;5;97~");
    }

    #[test]
    fn enforces_limits_without_mutating_store() {
        let mut store = Store::try_new(Limits {
            tables: 1,
            bindings_per_table: 1,
            table_name_bytes: 8,
            note_bytes: 8,
            command_bytes: 16,
            total_bytes: 64,
        })
        .unwrap();
        let first = store.bind_key(BindRequest {
            table: b"t1",
            key: b"a",
            note: Some(b"ok"),
            repeat: Repeat::No,
            command: Some(b"list-buffers"),
        });
        assert_eq!(first.result, Ok(()));

        let second_key = store.bind_key(BindRequest {
            table: b"t1",
            key: b"b",
            note: None,
            repeat: Repeat::No,
            command: Some(b"list-buffers"),
        });
        assert_eq!(
            second_key.result,
            Err(Failure::Command(CommandError::Limit(LimitError {
                kind: LimitKind::BindingsPerTable,
                max: 1,
            })))
        );
        assert_eq!(
            second_key.differences,
            vec![Difference::Limit(LimitKind::BindingsPerTable)]
        );
        assert!(
            store
                .binding(b"t1", KeyCode::from_raw(u64::from(b'b')))
                .is_none()
        );

        let second_table = store.bind_key(BindRequest {
            table: b"t2",
            key: b"a",
            note: None,
            repeat: Repeat::No,
            command: Some(b"list-buffers"),
        });
        assert_eq!(
            second_table.result,
            Err(Failure::Command(CommandError::Limit(LimitError {
                kind: LimitKind::Tables,
                max: 1,
            })))
        );
        assert_eq!(
            second_table.differences,
            vec![Difference::Limit(LimitKind::Tables)]
        );
        assert!(!store.has_table(b"t2"));
    }

    fn list_with_format(store: &Store, template: &[u8]) -> Result<ListOutput, Failure> {
        store
            .list_keys(ListRequest {
                table: Some(b"t1"),
                key: None,
                notes_count: 0,
                notes_filter: NotesFilter::NotedOnly,
                single: SingleMode::All,
                sort: None,
                direction: SortDirection::Forward,
                format: Some(template),
                prefix_override: None,
                global_prefix: DEFAULT_PREFIX,
                sink: ListSink::Output,
            })
            .result
    }

    #[test]
    fn list_keys_format_conditionals_and_escapes() {
        let mut store = Store::try_new(default_limits()).unwrap();
        assert_eq!(
            store
                .bind_key(BindRequest {
                    table: b"t1",
                    key: b"a",
                    note: Some(b"0"),
                    repeat: Repeat::Yes,
                    command: Some(b"display-message hi"),
                })
                .result,
            Ok(())
        );
        assert_eq!(
            store
                .bind_key(BindRequest {
                    table: b"t1",
                    key: b"b",
                    note: Some(b"say"),
                    repeat: Repeat::No,
                    command: Some(b"list-buffers"),
                })
                .result,
            Ok(())
        );

        assert_eq!(
            list_with_format(
                &store,
                b"#{key_string}:#{?key_repeat,r#,y,n#}x}:#{?key_note,#{key_note},#{key_command}}",
            ),
            Ok(ListOutput {
                lines: vec![b"a:r,y:display-message hi".to_vec(), b"b:n}x:say".to_vec()],
                status: Vec::new(),
            })
        );
        assert_eq!(
            list_with_format(&store, b"#{?#{key_repeat},rep,key_note,noted,plain}"),
            Ok(ListOutput {
                lines: vec![b"rep".to_vec(), b"noted".to_vec()],
                status: Vec::new(),
            })
        );
        assert_eq!(
            list_with_format(&store, b"x#{unknown_var}y"),
            Ok(ListOutput {
                lines: vec![b"xy".to_vec(), b"xy".to_vec()],
                status: Vec::new(),
            })
        );
        assert_eq!(
            list_with_format(&store, b"#{?pane_in_mode,yes,no}"),
            Ok(ListOutput {
                lines: vec![b"no".to_vec(), b"no".to_vec()],
                status: Vec::new(),
            })
        );
        assert_eq!(
            list_with_format(&store, b"#{p|10:key_string}"),
            Err(Failure::NotCovered(NotCovered::FormatUnsupported))
        );
    }

    fn parse_key(name: &[u8]) -> KeyCode {
        let KeyParse::Key(code) = KeyCode::parse(name) else {
            panic!("expected valid key: {name:?}");
        };
        code
    }

    fn encode_bytes(key: KeyCode, modes: PaneKeyModes) -> Vec<u8> {
        let mut out = Vec::new();
        assert_eq!(encode_key(key, modes, &mut out), EncodeOutcome::Accepted);
        out
    }

    #[test]
    fn unicode_keys_encode_in_standard_mode1_and_mode2() {
        let eacute = parse_key("é".as_bytes());
        let meta_eacute = parse_key("M-é".as_bytes());
        let ctrl_eacute = parse_key("C-é".as_bytes());
        let hex_a = parse_key(b"0x41");
        let ctrl_rocket = parse_key("C-🚀".as_bytes());

        let std_modes = PaneKeyModes::standard();
        let mode1_csiu = PaneKeyModes {
            extended_keys: ExtendedKeysMode::Mode1,
            extended_keys_format: ExtendedKeysFormat::CsiU,
            ..std_modes
        };
        let mode2_csiu = PaneKeyModes {
            extended_keys: ExtendedKeysMode::Mode2,
            extended_keys_format: ExtendedKeysFormat::CsiU,
            ..std_modes
        };
        let mode2_xterm = PaneKeyModes {
            extended_keys: ExtendedKeysMode::Mode2,
            extended_keys_format: ExtendedKeysFormat::Xterm,
            ..std_modes
        };

        assert_eq!(encode_bytes(eacute, std_modes), [0xc3, 0xa9]);
        assert_eq!(encode_bytes(eacute, mode1_csiu), [0xc3, 0xa9]);
        assert_eq!(encode_bytes(eacute, mode2_csiu), [0xc3, 0xa9]);
        assert_eq!(encode_bytes(hex_a, std_modes), b"A");

        assert_eq!(encode_bytes(meta_eacute, std_modes), [0x1b, 0xc3, 0xa9]);
        assert_eq!(encode_bytes(meta_eacute, mode1_csiu), [0x1b, 0xc3, 0xa9]);
        assert_eq!(encode_bytes(meta_eacute, mode2_csiu), b"\x1b[233;3u");
        assert_eq!(encode_bytes(meta_eacute, mode2_xterm), b"\x1b[27;3;233~");

        assert_eq!(encode_bytes(ctrl_eacute, std_modes), [0xc3, 0xa9]);
        assert_eq!(encode_bytes(ctrl_eacute, mode1_csiu), b"\x1b[233;5u");
        assert_eq!(encode_bytes(ctrl_eacute, mode2_csiu), b"\x1b[233;5u");
        assert_eq!(encode_bytes(ctrl_eacute, mode2_xterm), b"\x1b[27;5;233~");
        assert_eq!(encode_bytes(ctrl_rocket, mode2_csiu), b"\x1b[128640;5u");
        assert_eq!(encode_bytes(ctrl_rocket, mode2_xterm), b"\x1b[27;5;128640~");
    }

    #[test]
    fn send_keys_reset_encodes_with_reset_modes_and_keeps_global_options() {
        let modes = PaneKeyModes {
            cursor_keys: CursorKeyMode::Application,
            keypad: KeypadMode::Application,
            bracketed_paste: BracketedPasteMode::Enabled,
            extended_keys: ExtendedKeysMode::Mode2,
            extended_keys_format: ExtendedKeysFormat::CsiU,
            backspace: KeyCode::from_raw(0x08),
        };
        let reset_modes = modes.after_reset();
        assert_eq!(reset_modes.extended_keys_format, ExtendedKeysFormat::CsiU);
        assert_eq!(reset_modes.backspace, KeyCode::from_raw(0x08));
        assert_eq!(
            encode_bytes(
                KeyCode::from_raw(multiplexer_text::key::PASTE_START),
                reset_modes
            ),
            b""
        );

        let sent = send_keys(SendKeysRequest {
            args: &[b"Up", b"KP5", b"C-a", b"BTab", b"BSpace"],
            mode: SendMode::Named,
            repeat_count: None,
            reset_input: ResetInput::Yes,
            client_access: ClientAccess::ReadWrite,
            event_key: KeyCode::NONE,
            pane_modes: modes,
        });
        assert!(sent.differences.is_empty());
        assert_eq!(
            sent.result,
            Ok(SendOutput {
                pane_bytes: b"\x1b[A5\x01\x1b[Z\x08".to_vec(),
                repetitions: 1,
                reset_input: true,
            })
        );
    }

    fn bind_cmd(store: &mut Store, table: &[u8], key: &[u8], command: &[u8]) {
        assert_eq!(
            store
                .bind_key(BindRequest {
                    table,
                    key,
                    note: None,
                    repeat: Repeat::No,
                    command: Some(command),
                })
                .result,
            Ok(())
        );
    }

    fn list_table(
        store: &Store,
        table: &[u8],
        notes_count: u32,
        format: Option<&[u8]>,
        prefix_override: Option<&[u8]>,
    ) -> CommandOutcome<ListOutput> {
        store.list_keys(ListRequest {
            table: Some(table),
            key: None,
            notes_count,
            notes_filter: NotesFilter::All,
            single: SingleMode::All,
            sort: None,
            direction: SortDirection::Forward,
            format,
            prefix_override,
            global_prefix: DEFAULT_PREFIX,
            sink: ListSink::Output,
        })
    }

    #[test]
    fn reset_table_is_atomic_under_total_byte_limit() {
        let base = Store::try_with_defaults(default_limits()).unwrap();
        let tight_total = base.live_bytes + 4;
        let mut store = Store::try_with_defaults(Limits {
            total_bytes: tight_total,
            ..default_limits()
        })
        .unwrap();
        let first_key = parse_key(b"C-b");
        let second_key = parse_key(b"C-o");
        let first_view = store.binding(b"prefix", first_key).unwrap();
        let first_len = first_view.command.len() + first_view.note.unwrap().len();
        let second_view = store.binding(b"prefix", second_key).unwrap();
        let second_len = second_view.command.len() + second_view.note.unwrap().len();

        bind_cmd(&mut store, b"prefix", b"C-b", b"a");
        bind_cmd(&mut store, b"prefix", b"C-o", b"b");
        let filler = vec![b'z'; first_len.min(second_len)];
        bind_cmd(&mut store, b"t1", b"x", &filler);

        let before_live = store.live_bytes;
        assert_eq!(
            store.reset_table(b"prefix"),
            Err(LimitError {
                kind: LimitKind::TotalBytes,
                max: tight_total,
            })
        );
        assert_eq!(store.live_bytes, before_live);
        assert_eq!(store.binding(b"prefix", first_key).unwrap().command, b"a");
        assert_eq!(store.binding(b"prefix", second_key).unwrap().command, b"b");
    }

    #[test]
    fn enforces_prefix_format_and_send_byte_limits() {
        let mut store = Store::try_new(default_limits()).unwrap();
        bind_cmd(&mut store, b"t1", b"a", b"display-message");

        let long_prefix = vec![b'p'; PREFIX_BYTES_MAX as usize + 1];
        let bad_prefix = list_table(&store, b"t1", 1, None, Some(&long_prefix));
        assert_eq!(
            bad_prefix.result,
            Err(Failure::Command(CommandError::Limit(LimitError {
                kind: LimitKind::PrefixBytes,
                max: PREFIX_BYTES_MAX,
            })))
        );
        assert_eq!(
            bad_prefix.differences,
            vec![Difference::Limit(LimitKind::PrefixBytes)]
        );

        let long_format = vec![b'f'; FORMAT_BYTES_MAX as usize + 1];
        let bad_format = list_table(&store, b"t1", 0, Some(&long_format), None);
        assert_eq!(
            bad_format.result,
            Err(Failure::Command(CommandError::Limit(LimitError {
                kind: LimitKind::FormatBytes,
                max: FORMAT_BYTES_MAX,
            })))
        );
        assert_eq!(
            bad_format.differences,
            vec![Difference::Limit(LimitKind::FormatBytes)]
        );

        let long_send = vec![b's'; SEND_BYTES_MAX as usize + 1];
        let over_send = send_keys(SendKeysRequest {
            args: &[&long_send],
            mode: SendMode::Literal,
            repeat_count: None,
            reset_input: ResetInput::No,
            client_access: ClientAccess::ReadWrite,
            event_key: KeyCode::NONE,
            pane_modes: PaneKeyModes::standard(),
        });
        assert_eq!(
            over_send.result,
            Err(Failure::Command(CommandError::Limit(LimitError {
                kind: LimitKind::SendBytes,
                max: SEND_BYTES_MAX,
            })))
        );
        assert_eq!(
            over_send.differences,
            vec![Difference::Limit(LimitKind::SendBytes)]
        );
    }

    #[test]
    fn enforces_list_output_and_format_scan_step_limits() {
        let mut store = Store::try_new(default_limits()).unwrap();
        let big_cmd = vec![b'c'; COMMAND_BYTES_MAX as usize];
        for index in 0u32..60 {
            let key_name = format!("User{index}");
            bind_cmd(&mut store, b"t1", key_name.as_bytes(), &big_cmd);
        }
        let five_cmds = b"#{key_command}".repeat(5);
        let over_list = list_table(&store, b"t1", 0, Some(&five_cmds), None);
        assert_eq!(
            over_list.result,
            Err(Failure::Command(CommandError::Limit(LimitError {
                kind: LimitKind::ListOutputBytes,
                max: LIST_OUTPUT_BYTES_MAX,
            })))
        );
        assert_eq!(
            over_list.differences,
            vec![Difference::Limit(LimitKind::ListOutputBytes)]
        );

        let mut scan_fmt = Vec::new();
        for _ in 0..80 {
            scan_fmt.extend_from_slice(b"#{?u,x,");
        }
        scan_fmt.extend(std::iter::repeat_n(b'a', 20_000));
        scan_fmt.extend(std::iter::repeat_n(b'}', 80));
        let over_scan = list_table(&store, b"t1", 0, Some(&scan_fmt), None);
        assert_eq!(
            over_scan.result,
            Err(Failure::Command(CommandError::Limit(LimitError {
                kind: LimitKind::FormatSteps,
                max: FORMAT_STEPS_MAX,
            })))
        );
        assert_eq!(
            over_scan.differences,
            vec![Difference::Limit(LimitKind::FormatSteps)]
        );
    }

    #[test]
    fn enforces_notes_list_output_limit_and_records_all_limit_ids() {
        let mut store = Store::try_new(default_limits()).unwrap();
        for index in 0u32..BINDINGS_PER_TABLE_MAX {
            let key_hex = format!("0x{:x}", 0x20 + index);
            bind_cmd(&mut store, b"t1", key_hex.as_bytes(), b"d");
        }
        let max_prefix = vec![b'p'; PREFIX_BYTES_MAX as usize];
        let over_notes = list_table(&store, b"t1", 1, None, Some(&max_prefix));
        assert_eq!(
            over_notes.result,
            Err(Failure::Command(CommandError::Limit(LimitError {
                kind: LimitKind::ListOutputBytes,
                max: LIST_OUTPUT_BYTES_MAX,
            })))
        );
        assert_eq!(
            over_notes.differences,
            vec![Difference::Limit(LimitKind::ListOutputBytes)]
        );

        let record = include_str!("../../../conformance/differences-keys.json");
        let all_kinds = [
            LimitKind::Tables,
            LimitKind::BindingsPerTable,
            LimitKind::TableNameBytes,
            LimitKind::NoteBytes,
            LimitKind::CommandBytes,
            LimitKind::TotalBytes,
            LimitKind::PrefixBytes,
            LimitKind::ListOutputBytes,
            LimitKind::FormatBytes,
            LimitKind::FormatSteps,
            LimitKind::SendBytes,
        ];
        for kind in all_kinds {
            let id = kind.difference_id();
            assert!(id.starts_with("limit.keys."), "bad limit id: {id}");
            let needle = format!("\"id\": \"{id}\"");
            assert!(
                record.contains(&needle),
                "missing {id} in conformance/differences-keys.json"
            );
        }
    }

    #[test]
    fn user1000_fix_reported_only_when_format_output_differs() {
        let mut store = Store::try_new(default_limits()).unwrap();
        assert_eq!(
            store
                .bind_key(BindRequest {
                    table: b"t1",
                    key: b"User1000",
                    note: None,
                    repeat: Repeat::No,
                    command: Some(b"display-message"),
                })
                .result,
            Ok(())
        );
        let list = |store: &Store, fmt: Option<&[u8]>, notes: u32, prefix: KeyCode| {
            store.list_keys(ListRequest {
                table: Some(b"t1"),
                key: None,
                notes_count: notes,
                notes_filter: NotesFilter::All,
                single: SingleMode::All,
                sort: None,
                direction: SortDirection::Forward,
                format: fmt,
                prefix_override: None,
                global_prefix: prefix,
                sink: ListSink::Output,
            })
        };

        let constant = list(&store, Some(b"constant"), 0, DEFAULT_PREFIX);
        assert!(constant.differences.is_empty());
        assert_eq!(constant.result.unwrap().lines, vec![b"constant".to_vec()]);

        let skipped_branch = list(
            &store,
            Some(b"#{?key_repeat,#{key_string},plain}"),
            0,
            DEFAULT_PREFIX,
        );
        assert!(skipped_branch.differences.is_empty());
        assert_eq!(
            skipped_branch.result.unwrap().lines,
            vec![b"plain".to_vec()]
        );

        let used_key = list(&store, Some(b"#{key_string}"), 0, DEFAULT_PREFIX);
        assert_eq!(used_key.differences, vec![Difference::User1000Truncated]);
        assert_eq!(used_key.result.unwrap().lines, vec![b"User1000".to_vec()]);

        let used_width = list(&store, Some(b"#{key_string_width}"), 0, DEFAULT_PREFIX);
        assert_eq!(used_width.differences, vec![Difference::User1000Truncated]);
        assert_eq!(used_width.result.unwrap().lines, vec![b"8".to_vec()]);

        assert_eq!(
            store
                .bind_key(BindRequest {
                    table: b"t1",
                    key: b"MouseDown1Pane",
                    note: None,
                    repeat: Repeat::No,
                    command: Some(b"display-message"),
                })
                .result,
            Ok(())
        );
        let dominated_width = list(&store, Some(b"#{key_string_width}"), 0, DEFAULT_PREFIX);
        assert!(dominated_width.differences.is_empty());
        assert_eq!(
            dominated_width.result.unwrap().lines,
            vec![b"14".to_vec(), b"14".to_vec()]
        );
    }

    #[test]
    fn input_key_encodes_arrows_home_end_and_keypad_in_app_modes() {
        let app_modes = PaneKeyModes {
            cursor_keys: CursorKeyMode::Application,
            keypad: KeypadMode::Application,
            ..PaneKeyModes::standard()
        };
        let cursor_cases: [(&[u8], &[u8], &[u8]); 6] = [
            (b"Up", b"\x1b[A", b"\x1bOA"),
            (b"Down", b"\x1b[B", b"\x1bOB"),
            (b"Right", b"\x1b[C", b"\x1bOC"),
            (b"Left", b"\x1b[D", b"\x1bOD"),
            (b"Home", b"\x1b[1~", b"\x1b[1~"),
            (b"End", b"\x1b[4~", b"\x1b[4~"),
        ];
        for (name, normal, app) in cursor_cases {
            let key = parse_key(name);
            assert_eq!(encode_bytes(key, PaneKeyModes::standard()), normal);
            assert_eq!(encode_bytes(key, app_modes), app);
        }
        let keypad_cases: [(&[u8], &[u8], &[u8]); 16] = [
            (b"KP/", b"/", b"\x1bOo"),
            (b"KP*", b"*", b"\x1bOj"),
            (b"KP-", b"-", b"\x1bOm"),
            (b"KP7", b"7", b"\x1bOw"),
            (b"KP8", b"8", b"\x1bOx"),
            (b"KP9", b"9", b"\x1bOy"),
            (b"KP+", b"+", b"\x1bOk"),
            (b"KP4", b"4", b"\x1bOt"),
            (b"KP5", b"5", b"\x1bOu"),
            (b"KP6", b"6", b"\x1bOv"),
            (b"KP1", b"1", b"\x1bOq"),
            (b"KP2", b"2", b"\x1bOr"),
            (b"KP3", b"3", b"\x1bOs"),
            (b"KPEnter", b"\n", b"\x1bOM"),
            (b"KP0", b"0", b"\x1bOp"),
            (b"KP.", b".", b"\x1bOn"),
        ];
        for (name, normal, app) in keypad_cases {
            let key = parse_key(name);
            assert_eq!(encode_bytes(key, PaneKeyModes::standard()), normal);
            assert_eq!(encode_bytes(key, app_modes), app);
        }
    }

    #[test]
    fn input_key_build_encodes_f1_to_f12_plain_and_modified() {
        let modes = PaneKeyModes::standard();
        let plain: [(&str, &[u8]); 12] = [
            ("F1", b"\x1bOP"),
            ("F2", b"\x1bOQ"),
            ("F3", b"\x1bOR"),
            ("F4", b"\x1bOS"),
            ("F5", b"\x1b[15~"),
            ("F6", b"\x1b[17~"),
            ("F7", b"\x1b[18~"),
            ("F8", b"\x1b[19~"),
            ("F9", b"\x1b[20~"),
            ("F10", b"\x1b[21~"),
            ("F11", b"\x1b[23~"),
            ("F12", b"\x1b[24~"),
        ];
        let modified_templates: [(&str, &str, &str); 12] = [
            ("F1", "\x1b[1;", "P"),
            ("F2", "\x1b[1;", "Q"),
            ("F3", "\x1b[1;", "R"),
            ("F4", "\x1b[1;", "S"),
            ("F5", "\x1b[15;", "~"),
            ("F6", "\x1b[17;", "~"),
            ("F7", "\x1b[18;", "~"),
            ("F8", "\x1b[19;", "~"),
            ("F9", "\x1b[20;", "~"),
            ("F10", "\x1b[21;", "~"),
            ("F11", "\x1b[23;", "~"),
            ("F12", "\x1b[24;", "~"),
        ];
        let modifiers: [(&str, char); 7] = [
            ("S-", '2'),
            ("M-", '3'),
            ("S-M-", '4'),
            ("C-", '5'),
            ("S-C-", '6'),
            ("M-C-", '7'),
            ("S-M-C-", '8'),
        ];
        for (name, expected) in plain {
            assert_eq!(encode_bytes(parse_key(name.as_bytes()), modes), expected);
        }
        for (name, prefix, suffix) in modified_templates {
            for (mod_prefix, code) in modifiers {
                let spelling = format!("{mod_prefix}{name}");
                let expected = format!("{prefix}{code}{suffix}");
                assert_eq!(
                    encode_bytes(parse_key(spelling.as_bytes()), modes),
                    expected.as_bytes()
                );
            }
        }
    }

    #[test]
    fn input_key_vt10x_encodes_ctrl_letters_symbols_and_meta() {
        let modes = PaneKeyModes::standard();
        for offset in 0u8..26 {
            let lower = [b'C', b'-', b'a' + offset];
            let upper = [b'C', b'-', b'A' + offset];
            assert_eq!(encode_bytes(parse_key(&lower), modes), [offset + 1]);
            assert_eq!(encode_bytes(parse_key(&upper), modes), [offset + 1]);
        }
        let ctrl_symbols: [(&[u8], u8); 41] = [
            (b"C-1", b'1'),
            (b"C-!", b'1'),
            (b"C-9", b'9'),
            (b"C-(", b'9'),
            (b"C-0", b'0'),
            (b"C-)", b'0'),
            (b"C-=", b'='),
            (b"C-+", b'+'),
            (b"C-;", b';'),
            (b"C-:", b';'),
            (b"C-'", b'\''),
            (b"C-\"", b'\''),
            (b"C-,", b','),
            (b"C-<", b','),
            (b"C-.", b'.'),
            (b"C->", b'.'),
            (b"C-/", 0x1f),
            (b"C--", 0x1f),
            (b"C-8", 0x7f),
            (b"C-?", 0x7f),
            (b"C-Space", 0x00),
            (b"C-2", 0x00),
            (b"C-3", 0x1b),
            (b"C-4", 0x1c),
            (b"C-5", 0x1d),
            (b"C-6", 0x1e),
            (b"C-7", 0x1f),
            (b"C-@", 0x00),
            (b"C-[", 0x1b),
            (b"C-\\", 0x1c),
            (b"C-]", 0x1d),
            (b"C-^", 0x1e),
            (b"C-_", 0x1f),
            (b"C-`", 0x00),
            (b"C-{", 0x1b),
            (b"C-|", 0x1c),
            (b"C-}", 0x1d),
            (b"C-~", 0x1e),
            (b"C-Tab", 0x09),
            (b"C-[LF]", 0x0a),
            (b"C-Enter", 0x0d),
        ];
        for (spelling, expected) in ctrl_symbols {
            assert_eq!(encode_bytes(parse_key(spelling), modes), [expected]);
        }
        assert_eq!(encode_bytes(parse_key(b"M-a"), modes), b"\x1ba");
        assert_eq!(encode_bytes(parse_key(b"M-/"), modes), b"\x1b/");
        assert_eq!(encode_bytes(parse_key(b"M-C-a"), modes), b"\x1b\x01");
        assert_eq!(encode_bytes(parse_key(b"M-Enter"), modes), b"\x1b\r");
        assert_eq!(encode_bytes(parse_key(b"M-BSpace"), modes), b"\x1b\x7f");
    }

    #[test]
    fn input_key_mode1_and_input_key_extended_encode_both_formats() {
        let mode1_csiu = PaneKeyModes {
            extended_keys: ExtendedKeysMode::Mode1,
            extended_keys_format: ExtendedKeysFormat::CsiU,
            ..PaneKeyModes::standard()
        };
        let mode1_xterm = PaneKeyModes {
            extended_keys_format: ExtendedKeysFormat::Xterm,
            ..mode1_csiu
        };
        let mode2_csiu = PaneKeyModes {
            extended_keys: ExtendedKeysMode::Mode2,
            extended_keys_format: ExtendedKeysFormat::CsiU,
            ..PaneKeyModes::standard()
        };
        let mode2_xterm = PaneKeyModes {
            extended_keys_format: ExtendedKeysFormat::Xterm,
            ..mode2_csiu
        };

        let cases: [(&[u8], &[u8], &[u8], &[u8], &[u8]); 6] = [
            (b"C-a", b"\x01", b"\x01", b"\x1b[97;5u", b"\x1b[27;5;97~"),
            (
                b"S-a",
                b"\x1b[97;2u",
                b"\x1b[27;2;97~",
                b"\x1b[97;2u",
                b"\x1b[27;2;97~",
            ),
            (
                b"C-;",
                b"\x1b[59;5u",
                b"\x1b[27;5;59~",
                b"\x1b[59;5u",
                b"\x1b[27;5;59~",
            ),
            (b"C-/", b"\x1f", b"\x1f", b"\x1b[47;5u", b"\x1b[27;5;47~"),
            (b"M-;", b"\x1b;", b"\x1b;", b"\x1b[59;3u", b"\x1b[27;3;59~"),
            (
                b"C-F1",
                b"\x1b[1;5P",
                b"\x1b[1;5P",
                b"\x1b[1;5P",
                b"\x1b[1;5P",
            ),
        ];
        for (spelling, m1_u, m1_x, m2_u, m2_x) in cases {
            let key = parse_key(spelling);
            assert_eq!(encode_bytes(key, mode1_csiu), m1_u);
            assert_eq!(encode_bytes(key, mode1_xterm), m1_x);
            assert_eq!(encode_bytes(key, mode2_csiu), m2_u);
            assert_eq!(encode_bytes(key, mode2_xterm), m2_x);
        }
        assert_eq!(encode_bytes(parse_key(b"BTab"), mode1_csiu), b"\x1b[Z");
        assert_eq!(encode_bytes(parse_key(b"BTab"), mode2_csiu), b"\x1b[9;2u");
        assert_eq!(
            encode_bytes(parse_key(b"BTab"), mode2_xterm),
            b"\x1b[27;2;9~"
        );
    }

    #[test]
    fn input_key_encodes_bracketed_paste_markers() {
        let disabled = PaneKeyModes::standard();
        let enabled = PaneKeyModes {
            bracketed_paste: BracketedPasteMode::Enabled,
            ..disabled
        };
        let paste_start = KeyCode::from_raw(multiplexer_text::key::PASTE_START);
        let paste_end = KeyCode::from_raw(multiplexer_text::key::PASTE_END);
        assert_eq!(encode_bytes(paste_start, disabled), b"");
        assert_eq!(encode_bytes(paste_end, disabled), b"");
        assert_eq!(encode_bytes(paste_start, enabled), b"\x1b[200~");
        assert_eq!(encode_bytes(paste_end, enabled), b"\x1b[201~");
    }

    #[test]
    fn default_and_bound_commands_keep_parsed_lists_across_edits_and_reset() {
        let mut store = Store::try_with_defaults(default_limits()).unwrap();
        let tab = store.binding(b"prefix", parse_key(b"Tab")).unwrap();
        assert_eq!(tab.commands.len(), 3);

        let mut env = ParseEnv::new();
        let parsed = parse_string(
            &ParseContext::empty(),
            &mut env,
            b"display-message -p A ; display-message -p B",
        )
        .result
        .unwrap();
        let outcome = store.bind_key_commands(BindCommandsRequest {
            table: b"prefix",
            key: b"Tab",
            note: Some(b"two"),
            repeat: Repeat::No,
            commands: Some(Arc::from(parsed)),
        });
        assert_eq!(outcome.result, Ok(()));
        let bound = store.binding(b"prefix", parse_key(b"Tab")).unwrap();
        assert_eq!(bound.commands.len(), 2);
        assert_eq!(
            bound.command,
            b"display-message -p A \\; display-message -p B"
        );

        let edit = store.bind_key_commands(BindCommandsRequest {
            table: b"prefix",
            key: b"Tab",
            note: Some(b"renamed"),
            repeat: Repeat::Yes,
            commands: None,
        });
        assert_eq!(edit.result, Ok(()));
        let edited = store.binding(b"prefix", parse_key(b"Tab")).unwrap();
        assert_eq!(edited.commands.len(), 2);
        assert_eq!(edited.note, Some(b"renamed".as_slice()));
        assert_eq!(edited.repeat, Repeat::Yes);

        store.reset_key(b"prefix", parse_key(b"Tab")).unwrap();
        let restored = store.binding(b"prefix", parse_key(b"Tab")).unwrap();
        assert_eq!(restored.commands.len(), 3);
    }

    #[test]
    fn resolved_commands_and_equality_cover_lazy_raw_and_shared_defaults() {
        let mut store = Store::try_with_defaults(default_limits()).unwrap();
        let key_z = parse_key(b"z");
        let resolved: &[Command] = store
            .binding_for_routing(b"prefix", key_z)
            .unwrap()
            .resolved_commands();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].name(), b"resize-pane");
        assert_eq!(resolved, store.binding(b"prefix", key_z).unwrap().commands);

        let key_q = parse_key(b"q");
        let emacs_q = store.binding_for_routing(b"copy-mode", key_q).unwrap();
        let vi_q = store.binding_for_routing(b"copy-mode-vi", key_q).unwrap();
        assert_eq!(emacs_q, vi_q);

        let raw_outcome = store.bind_key(BindRequest {
            table: b"root",
            key: b"F12",
            note: None,
            repeat: Repeat::No,
            command: Some(b"display-message raw"),
        });
        assert_eq!(raw_outcome.result, Ok(()));
        let raw = store
            .binding_for_routing(b"root", parse_key(b"F12"))
            .unwrap();
        assert!(raw.resolved_commands().is_empty());
        assert!(raw.shared_commands().is_none());
    }
}
