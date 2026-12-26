//! tmux paste buffers: automatic stack, named buffers and paste encoding.
//!
//! [`Store`] keeps automatic buffers (`buffer0`, `buffer1`, ...) evicted
//! oldest-first past a [`BufferLimit`], alongside named buffers that are never
//! auto-evicted. All sizes are bounded by explicit [`Limits`], and failed
//! writes leave the store untouched.
//!
//! The store does no file I/O: [`Store::prepare_load`] / [`Store::finish_load`]
//! and [`Store::prepare_save`] / [`Store::finish_save`] hand read and write
//! requests to the host.

use std::{cmp::Ordering, error::Error, fmt, num::NonZeroU32};

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());
const _: () = assert!(BUFFERS_MAX.checked_mul(NAME_BYTES_MAX).is_some());
const _: () = assert!(BUFFER_BYTES_MAX <= TOTAL_BYTES_MAX);
const _: () = assert!(BUFFER_BYTES_MAX <= PASTE_OUTPUT_BYTES_MAX);
const _: () = assert!(size_of::<BufferRecord>() <= 32);
const _: () = assert!(size_of::<Option<BufferLimit>>() == 4);
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<Store>();
};

/// Maximum total paste buffers a [`Store`] may be configured to hold (4,096).
pub const BUFFERS_MAX: u32 = 4_096;
/// Maximum byte length of a single paste buffer (16 MiB).
pub const BUFFER_BYTES_MAX: u32 = 16_777_216;
/// Maximum live payload bytes across all paste buffers (64 MiB).
pub const TOTAL_BYTES_MAX: u32 = 67_108_864;
/// Maximum byte length of a cleaned paste buffer name (4,096).
pub const NAME_BYTES_MAX: u32 = 4_096;
/// Maximum bytes [`Store::paste_buffer`] may emit in one call (64 MiB).
pub const PASTE_OUTPUT_BYTES_MAX: u32 = 67_108_864;
/// Default tmux `buffer-limit` for automatic buffers (50).
pub const AUTOMATIC_LIMIT_DEFAULT: u32 = 50;
/// Maximum tmux `buffer-limit` (`i32::MAX`, 2,147,483,647).
pub const AUTOMATIC_LIMIT_MAX: u32 = 2_147_483_647;

const SAMPLE_WIDTH: usize = 200;
const COMPACT_MIN_BYTES: usize = 4_096;

/// Validated tmux `buffer-limit` cap on [`BufferKind::Automatic`] buffers.
///
/// Always in `1..=AUTOMATIC_LIMIT_MAX`. Named buffers are not counted toward
/// this cap and are never evicted when new automatic buffers are added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct BufferLimit(NonZeroU32);

impl BufferLimit {
    /// Builds a limit if `value` is in `1..=AUTOMATIC_LIMIT_MAX`.
    ///
    /// # Errors
    ///
    /// Returns [`BufferLimitError::Zero`] for `0` or
    /// [`BufferLimitError::ExceedsMax`] above [`AUTOMATIC_LIMIT_MAX`].
    pub fn try_new(value: u32) -> Result<Self, BufferLimitError> {
        if value == 0 {
            return Err(BufferLimitError::Zero);
        }
        if value > AUTOMATIC_LIMIT_MAX {
            return Err(BufferLimitError::ExceedsMax {
                value,
                max: AUTOMATIC_LIMIT_MAX,
            });
        }
        let non_zero = NonZeroU32::new(value).expect("checked non-zero");
        Ok(Self(non_zero))
    }

    /// Returns tmux's default automatic limit ([`AUTOMATIC_LIMIT_DEFAULT`]).
    pub const fn default_limit() -> Self {
        Self(NonZeroU32::new(AUTOMATIC_LIMIT_DEFAULT).expect("default limit is non-zero"))
    }

    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

/// Why [`BufferLimit::try_new`] rejected a limit value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferLimitError {
    Zero,
    ExceedsMax { value: u32, max: u32 },
}

impl fmt::Display for BufferLimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Zero => f.write_str("buffer-limit must be at least 1"),
            Self::ExceedsMax { value, max } => {
                write!(f, "buffer-limit is {value}, above maximum {max}")
            }
        }
    }
}

impl Error for BufferLimitError {}

/// Capacity caps passed to [`Store::try_new`].
///
/// Every field must be at least `1` and at most its matching `*_MAX` constant.
/// There is no `Default` so embedders pick explicit bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Maximum live automatic and named buffers combined (up to
    /// [`BUFFERS_MAX`]).
    pub buffers: u32,
    /// Maximum bytes in a single buffer (up to [`BUFFER_BYTES_MAX`]).
    pub buffer_bytes: u32,
    /// Maximum live payload bytes across all buffers (up to
    /// [`TOTAL_BYTES_MAX`]).
    pub total_bytes: u32,
    /// Maximum bytes in a cleaned buffer name (up to [`NAME_BYTES_MAX`]).
    pub name_bytes: u32,
    /// Maximum output bytes per [`Store::paste_buffer`] call (up to
    /// [`PASTE_OUTPUT_BYTES_MAX`]).
    pub paste_output_bytes: u32,
}

impl Limits {
    /// Checks that every field is between `1` and its hard maximum.
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] naming the first field that is zero or above its
    /// maximum.
    pub fn validate(self) -> Result<(), LimitsError> {
        check_limit("buffers", self.buffers, BUFFERS_MAX)?;
        check_limit("buffer_bytes", self.buffer_bytes, BUFFER_BYTES_MAX)?;
        check_limit("total_bytes", self.total_bytes, TOTAL_BYTES_MAX)?;
        check_limit("name_bytes", self.name_bytes, NAME_BYTES_MAX)?;
        check_limit(
            "paste_output_bytes",
            self.paste_output_bytes,
            PASTE_OUTPUT_BYTES_MAX,
        )?;
        Ok(())
    }

    fn max_name_arena(self) -> u32 {
        self.buffers
            .checked_mul(self.name_bytes)
            .expect("validated buffers * name_bytes fits in u32")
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

/// Why [`Limits::validate`] or [`Store::try_new`] rejected a [`Limits`] value.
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
            Self::Zero { field } => write!(f, "buffer limit {field} must be at least 1"),
            Self::ExceedsMax { field, value, max } => {
                write!(f, "buffer limit {field} is {value}, above maximum {max}")
            }
        }
    }
}

impl Error for LimitsError {}

/// Which configured [`Limits`] cap stopped a paste-buffer operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LimitKind {
    Buffers,
    BufferBytes,
    TotalBytes,
    NameBytes,
    PasteOutputBytes,
}

impl LimitKind {
    /// Returns the stable `limit.buffers.*` identifier for this limit.
    pub const fn difference_id(self) -> &'static str {
        match self {
            Self::Buffers => "limit.buffers.count",
            Self::BufferBytes => "limit.buffers.buffer-bytes",
            Self::TotalBytes => "limit.buffers.total-bytes",
            Self::NameBytes => "limit.buffers.name-bytes",
            Self::PasteOutputBytes => "limit.buffers.paste-output-bytes",
        }
    }
}

impl fmt::Display for LimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Buffers => f.write_str("paste buffers"),
            Self::BufferBytes => f.write_str("paste buffer bytes"),
            Self::TotalBytes => f.write_str("total paste buffer bytes"),
            Self::NameBytes => f.write_str("paste buffer name bytes"),
            Self::PasteOutputBytes => f.write_str("paste output bytes"),
        }
    }
}

/// Error returned when a paste-buffer operation would exceed a [`Limits`] cap.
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

/// Behavioral difference from tmux recorded by a paste-buffer command.
///
/// tmux does not cap named buffer count, name length, buffer bytes, total
/// bytes or paste output bytes; hitting any [`Limits`] cap is recorded here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Difference {
    Limit(LimitKind),
}

impl Difference {
    /// Returns the stable identifier string for this difference.
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::Limit(kind) => kind.difference_id(),
        }
    }
}

/// Whether a paste buffer was auto-named or given an explicit name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BufferKind {
    /// Auto-named (`buffer0`, ...); eligible for [`BufferLimit`] eviction and
    /// returned by [`Store::top`].
    Automatic,
    /// Explicitly named or renamed; exempt from [`BufferLimit`] eviction and
    /// skipped by [`Store::top`].
    Named,
}

/// Whether [`Store::set_buffer`] replaces or appends to an existing buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppendMode {
    Replace,
    /// Appends when `name` is `Some` and already exists; otherwise creates a
    /// new buffer.
    Append,
}

/// Whether [`Store::paste_buffer`] deletes the buffer after encoding (`-d`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeleteAfterPaste {
    Keep,
    Delete,
}

/// How [`Store::paste_buffer`] encodes bytes before sending them to a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PasteEncoding {
    /// Default mode: keeps printable ASCII, valid UTF-8 and BEL/BS/TAB/LF/CR,
    /// escaping other bytes as `^X`, `M-X` or `\ooo`.
    Safe,
    /// Raw mode (`-r`): copies bytes unchanged, only replacing `\n` with the
    /// separator.
    Raw,
}

/// Whether the caller requested bracketed paste (`paste-buffer -p`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BracketMode {
    Plain,
    /// Wraps output in `ESC[200~` and `ESC[201~` when the target pane also has
    /// [`BracketedPaste::Enabled`].
    Bracketed,
}

/// Whether the target pane accepts input (`select-pane -d` disables it).
///
/// When [`Self::Disabled`], [`Store::paste_buffer`] produces empty bytes while
/// still honoring [`DeleteAfterPaste::Delete`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneInput {
    Enabled,
    Disabled,
}

/// Whether the target pane has terminal bracketed paste mode enabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BracketedPaste {
    Disabled,
    Enabled,
}

/// File write mode for `save-buffer` (`-a` appends).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SaveMode {
    Truncate,
    Append,
}

/// Sort key for [`Store::list_buffers`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortOrder {
    /// Keep stack order (newest insertion first).
    Order,
    /// Newest insertion `order` first, breaking ties by name.
    Creation,
    /// Smallest byte length first, breaking ties by name.
    Size,
    /// Lexicographical by buffer name bytes.
    Name,
}

/// Sort direction for [`Store::list_buffers`] (`-r` reverses).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Forward,
    Reverse,
}

/// Readiness of the target pane passed into [`PasteRequest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneState<'a> {
    /// Target pane is alive and may receive bytes.
    Live {
        input: PaneInput,
        bracketed: BracketedPaste,
    },
    /// Target pane process exited; fails with
    /// [`CommandError::TargetPaneExited`].
    Exited,
    /// Target lookup failed; fails with [`CommandError::TargetMissing`].
    Missing { message: &'a [u8] },
}

/// Parameters for [`Store::set_buffer`] (tmux `set-buffer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetRequest<'a> {
    /// Buffer to rename or write, or `None` for the top automatic buffer or a
    /// new automatic buffer.
    pub name: Option<&'a [u8]>,
    /// New name (`-n`); when `Some`, renames the buffer and ignores `data` and
    /// `append`.
    pub rename: Option<&'a [u8]>,
    /// Bytes to store, truncated at the first NUL byte.
    pub data: Option<&'a [u8]>,
    pub append: AppendMode,
}

/// Parameters for [`Store::list_buffers`] (tmux `list-buffers`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListRequest<'a> {
    /// Optional `-O` sort name parsed by [`parse_sort`]; when `None`, stack
    /// order is kept and `direction` is ignored.
    pub sort: Option<&'a [u8]>,
    pub direction: SortDirection,
}

/// Parameters for [`Store::paste_buffer`] (tmux `paste-buffer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteRequest<'a> {
    /// Buffer to paste, or `None` for the top automatic buffer.
    pub name: Option<&'a [u8]>,
    pub delete: DeleteAfterPaste,
    pub encoding: PasteEncoding,
    pub bracket: BracketMode,
    /// Replacement bytes for each `\n` (tmux defaults to `b"\r"`), truncated at
    /// the first NUL.
    pub separator: &'a [u8],
    pub pane: PaneState<'a>,
}

/// Encoded pane bytes and store events produced by [`Store::paste_buffer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasteReply {
    pub pane_bytes: Vec<u8>,
    pub events: Vec<Event>,
}

/// Host file-read request produced by [`Store::prepare_load`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileReadRequest {
    pub path: Vec<u8>,
}

/// Result of a host file read passed into [`Store::finish_load`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileReadOutcome<'a> {
    Ok { data: &'a [u8] },
    Err { reason: &'a [u8], path: &'a [u8] },
}

/// Host file-write request produced by [`Store::prepare_save`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileWriteRequest {
    pub path: Vec<u8>,
    pub mode: SaveMode,
    pub data: Vec<u8>,
}

/// Result of a host file write passed into [`Store::finish_save`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileWriteOutcome<'a> {
    Ok,
    Err { reason: &'a [u8], path: &'a [u8] },
}

/// Change notification emitted when paste buffers are added, replaced, renamed
/// or removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Corresponds to control-mode `%paste-buffer-deleted <name>`.
    Deleted { name: Vec<u8> },
    /// Corresponds to control-mode `%paste-buffer-changed <name>`.
    Changed { name: Vec<u8> },
}

/// Internal counter exhaustion fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fault {
    /// Every candidate automatic name probed collided with a live buffer.
    AutomaticNamesExhausted,
    /// The wrapping 32-bit insertion order counter collided with a live buffer.
    LiveOrderCollision,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AutomaticNamesExhausted => f.write_str("automatic buffer names exhausted"),
            Self::LiveOrderCollision => f.write_str("paste buffer order collision"),
        }
    }
}

impl Error for Fault {}

/// tmux command error returned by paste-buffer operations.
///
/// Each variant formats to the tmux error text returned by
/// [`CommandError::to_bytes`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// `no buffer` (when modifying or deleting without a name and no automatic
    /// buffer exists).
    NoBuffer,
    /// `no buffers` (when reading or saving without a name and no automatic
    /// buffer exists).
    NoBuffers,
    /// `unknown buffer: <name>` (on `set-buffer -n` or `delete-buffer`).
    UnknownBuffer { name: Vec<u8> },
    /// `no buffer <name>` (on `show-buffer`, `save-buffer`, `paste-buffer` or
    /// `paste_rename`).
    NoSuchBuffer { name: Vec<u8> },
    /// `empty buffer name`.
    EmptyBufferName,
    /// `new name is empty`.
    NewNameEmpty,
    /// `invalid buffer name: <name>` (contains control bytes or invalid UTF-8).
    InvalidBufferName { name: Vec<u8> },
    /// `no data specified`.
    NoDataSpecified,
    /// `invalid sort order`.
    InvalidSortOrder,
    /// `target pane has exited`.
    TargetPaneExited,
    /// Target lookup error passed through from [`PaneState::Missing`].
    TargetMissing { message: Vec<u8> },
    /// `<reason>: <path>` from host file I/O.
    FileIo { reason: Vec<u8>, path: Vec<u8> },
}

impl CommandError {
    /// Formats this error as raw tmux message bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::NoBuffer => b"no buffer".to_vec(),
            Self::NoBuffers => b"no buffers".to_vec(),
            Self::UnknownBuffer { name } => join_prefix(b"unknown buffer: ", name),
            Self::NoSuchBuffer { name } => join_prefix(b"no buffer ", name),
            Self::EmptyBufferName => b"empty buffer name".to_vec(),
            Self::NewNameEmpty => b"new name is empty".to_vec(),
            Self::InvalidBufferName { name } => join_prefix(b"invalid buffer name: ", name),
            Self::NoDataSpecified => b"no data specified".to_vec(),
            Self::InvalidSortOrder => b"invalid sort order".to_vec(),
            Self::TargetPaneExited => b"target pane has exited".to_vec(),
            Self::TargetMissing { message } => message.clone(),
            Self::FileIo { reason, path } => {
                let mut out = Vec::with_capacity(reason.len() + 2 + path.len());
                out.extend_from_slice(reason);
                out.extend_from_slice(b": ");
                out.extend_from_slice(path);
                out
            }
        }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.to_bytes()))
    }
}

impl Error for CommandError {}

/// Combined error type for fallible paste-buffer operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Command(CommandError),
    Limit(LimitError),
    Fault(Fault),
}

impl Failure {
    /// Returns [`Difference::Limit`] when this failure came from a [`Limits`]
    /// cap.
    pub const fn difference(&self) -> Option<Difference> {
        match self {
            Self::Limit(error) => Some(error.difference()),
            Self::Command(_) | Self::Fault(_) => None,
        }
    }

    /// Formats this failure as raw message bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Command(error) => error.to_bytes(),
            Self::Limit(error) => error.to_string().into_bytes(),
            Self::Fault(fault) => fault.to_string().into_bytes(),
        }
    }
}

/// Command result paired with any [`Difference`] triggered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome<T> {
    pub result: Result<T, Failure>,
    pub difference: Option<Difference>,
}

impl<T> CommandOutcome<T> {
    fn from_result(result: Result<T, Failure>) -> Self {
        let difference = result.as_ref().err().and_then(Failure::difference);
        Self { result, difference }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command(error) => write!(f, "{error}"),
            Self::Limit(error) => write!(f, "{error}"),
            Self::Fault(fault) => write!(f, "{fault}"),
        }
    }
}

impl Error for Failure {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Command(error) => Some(error),
            Self::Limit(error) => Some(error),
            Self::Fault(fault) => Some(fault),
        }
    }
}

/// Borrowed view of one paste buffer inside a [`Store`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buffer<'a> {
    pub name: &'a [u8],
    pub data: &'a [u8],
    pub kind: BufferKind,
    /// Caller-supplied creation timestamp.
    pub created: u64,
    /// Monotonic insertion sequence number (higher is newer).
    pub order: u32,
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
struct BufferRecord {
    name: ByteSpan,
    data: ByteSpan,
    kind: BufferKind,
    created: u64,
    order: u32,
}

/// Bounded store of tmux automatic and named paste buffers.
///
/// Buffers are stored newest-first by insertion `order` in compacting byte
/// arenas bounded by [`Limits`]. Automatic buffers get names `<prefix>0`,
/// `<prefix>1`, ... and are evicted oldest-first past a [`BufferLimit`]. Named
/// buffers are validated as printable ASCII or valid UTF-8 with `\` doubled
/// (matching tmux's `clean_name`), are exempt from automatic eviction and are
/// skipped by [`Store::top`].
///
/// Every mutating method checks limits before evicting or modifying state, so a
/// failure leaves the store unchanged. Raw payload methods
/// ([`Store::paste_add`], [`Store::paste_set`],
/// [`Store::paste_replace_if_order`], [`Store::finish_load`]) keep NUL bytes in
/// data; [`Store::set_buffer`] data and all names, prefixes, paths and
/// separators stop at the first NUL.
///
/// # Example
///
/// ```
/// use multiplexer_state::buffers::{
///     BracketMode, BracketedPaste, BufferLimit, DeleteAfterPaste, Event,
///     Limits, PaneInput, PaneState, PasteEncoding, PasteRequest, Store,
/// };
///
/// let mut store = Store::try_new(Limits {
///     buffers: 16,
///     buffer_bytes: 1_024,
///     total_bytes: 4_096,
///     name_bytes: 64,
///     paste_output_bytes: 4_096,
/// })?;
/// let limit = BufferLimit::default_limit();
/// let events = store.paste_add(limit, 100, None, b"hi\nthere")?;
/// assert_eq!(events, vec![Event::Changed { name: b"buffer0".to_vec() }]);
///
/// let reply = store
///     .paste_buffer(PasteRequest {
///         name: None,
///         delete: DeleteAfterPaste::Keep,
///         encoding: PasteEncoding::Safe,
///         bracket: BracketMode::Bracketed,
///         separator: b"\r",
///         pane: PaneState::Live {
///             input: PaneInput::Enabled,
///             bracketed: BracketedPaste::Enabled,
///         },
///     })
///     .result?;
/// assert_eq!(reply.pane_bytes, b"\x1b[200~hi\rthere\x1b[201~");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    limits: Limits,
    records: Vec<BufferRecord>,
    names: Vec<u8>,
    data: Vec<u8>,
    live_name_bytes: u32,
    live_data_bytes: u32,
    next_index: u32,
    next_order: u32,
}

impl Store {
    /// Creates an empty paste-buffer store after validating `limits`.
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] if any field in `limits` is zero or above its
    /// hard maximum.
    pub fn try_new(limits: Limits) -> Result<Self, LimitsError> {
        limits.validate()?;
        Ok(Self {
            limits,
            records: Vec::new(),
            names: Vec::new(),
            data: Vec::new(),
            live_name_bytes: 0,
            live_data_bytes: 0,
            next_index: 0,
            next_order: 0,
        })
    }

    pub const fn limits(&self) -> Limits {
        self.limits
    }

    pub fn len(&self) -> u32 {
        u32::try_from(self.records.len()).expect("record count fits in u32")
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Returns the total byte length of all live buffer payloads.
    pub const fn live_data_bytes(&self) -> u32 {
        self.live_data_bytes
    }

    /// Returns the newest [`BufferKind::Automatic`] buffer, skipping named
    /// buffers.
    pub fn top(&self) -> Option<Buffer<'_>> {
        self.find_top_index().map(|index| self.buffer_at(index))
    }

    /// Looks up a buffer by exact stored name (truncated at the first NUL).
    pub fn get_name(&self, name: &[u8]) -> Option<Buffer<'_>> {
        self.find_name_index(c_string_prefix(name))
            .map(|index| self.buffer_at(index))
    }

    /// Iterates over all buffers from newest to oldest insertion order.
    pub fn walk(&self) -> impl Iterator<Item = Buffer<'_>> {
        (0..self.records.len()).map(|index| self.buffer_at(index))
    }

    /// Predicts how many [`Event`] items [`Store::paste_add`] will emit.
    ///
    /// Returns `0` for empty `data`, or the count of automatic buffers evicted
    /// past `limit` plus `1` for the new buffer.
    pub fn paste_add_event_count(&self, limit: BufferLimit, data: &[u8]) -> u32 {
        if data.is_empty() {
            return 0;
        }
        self.eviction_count(limit).saturating_add(1)
    }

    /// Predicts how many [`Event`] items [`Store::paste_set`] will emit.
    ///
    /// Returns `0` when `data` is empty or `name` is empty or invalid, matches
    /// [`Store::paste_add_event_count`] when `name` is `None`, and otherwise
    /// returns `2` when replacing an existing cleaned name or `1` for a new
    /// name.
    pub fn paste_set_event_count(
        &self,
        limit: BufferLimit,
        name: Option<&[u8]>,
        data: &[u8],
    ) -> u32 {
        if data.is_empty() {
            return 0;
        }
        let Some(raw_name) = name else {
            return self.paste_add_event_count(limit, data);
        };
        let trimmed = c_string_prefix(raw_name);
        if trimmed.is_empty() {
            return 0;
        }
        let Ok(cleaned) = clean_name(trimmed) else {
            return 0;
        };
        1_u32.saturating_add(u32::from(self.find_name_index(&cleaned).is_some()))
    }

    /// Adds a [`BufferKind::Automatic`] buffer, evicting oldest automatic
    /// buffers past `limit`.
    ///
    /// Empty `data` is a no-op returning no events. Defaults `prefix` to
    /// `b"buffer"` (truncated at the first NUL) and appends an incrementing
    /// number that skips live names. Emits [`Event::Deleted`] oldest-first for
    /// evicted buffers followed by [`Event::Changed`] for the new buffer.
    /// Preserves NUL bytes in `data` and leaves the store untouched on error.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Limit`] if `buffer_bytes`, `buffers`, `total_bytes`
    /// or `name_bytes` would be exceeded, or [`Failure::Fault`] on counter
    /// exhaustion.
    pub fn paste_add(
        &mut self,
        limit: BufferLimit,
        now: u64,
        prefix: Option<&[u8]>,
        data: &[u8],
    ) -> Result<Vec<Event>, Failure> {
        if data.is_empty() {
            return Ok(Vec::new());
        }
        let data_len = check_byte_len(data.len(), self.limits.buffer_bytes, LimitKind::BufferBytes)
            .map_err(Failure::Limit)?;
        let evicted = self.plan_evictions(limit);
        let kept_count = self.records.len() - evicted.len();
        if kept_count >= self.limits.buffers as usize {
            return Err(Failure::Limit(LimitError {
                kind: LimitKind::Buffers,
                max: self.limits.buffers,
            }));
        }
        let evicted_data_bytes: u32 = evicted.iter().map(|&idx| self.records[idx].data.len).sum();
        let new_live_data = compute_live_bytes(
            self.live_data_bytes,
            evicted_data_bytes,
            data_len,
            self.limits.total_bytes,
        )
        .map_err(Failure::Limit)?;
        let raw_prefix = c_string_prefix(prefix.unwrap_or(b"buffer"));
        let (name_bytes, next_index) = self.probe_automatic_name(raw_prefix, &evicted)?;
        let name_len = check_byte_len(
            name_bytes.len(),
            self.limits.name_bytes,
            LimitKind::NameBytes,
        )
        .map_err(Failure::Limit)?;
        let order = self.next_order;
        if self.has_live_order_excluding(order, &evicted) {
            return Err(Failure::Fault(Fault::LiveOrderCollision));
        }
        let expected_events = self.paste_add_event_count(limit, data);
        let mut events = Vec::with_capacity(evicted.len() + 1);
        for &idx in evicted.iter().rev() {
            events.push(Event::Deleted {
                name: self.records[idx].name.slice(&self.names).to_vec(),
            });
        }
        self.remove_evicted(&evicted);
        self.insert_record(
            &name_bytes,
            name_len,
            data,
            data_len,
            BufferKind::Automatic,
            now,
            order,
        );
        self.next_index = next_index;
        self.next_order = order.wrapping_add(1);
        assert_eq!(self.live_data_bytes, new_live_data);
        events.push(Event::Changed { name: name_bytes });
        assert_eq!(events.len(), expected_events as usize);
        Ok(events)
    }

    /// Creates or replaces a [`BufferKind::Named`] buffer, or delegates to
    /// [`Store::paste_add`] when `name` is `None`.
    ///
    /// Empty `data` is a no-op returning no events. Truncates `name` at the
    /// first NUL, validates printable ASCII or valid UTF-8 and doubles `\`
    /// bytes. Replacing an existing buffer with the same cleaned name emits
    /// [`Event::Deleted`] then [`Event::Changed`]. Preserves NUL bytes in
    /// `data` and leaves the store untouched on error.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Command`] for an empty or invalid name,
    /// [`Failure::Limit`] when a [`Limits`] cap would be exceeded, or
    /// [`Failure::Fault`] on counter exhaustion.
    pub fn paste_set(
        &mut self,
        limit: BufferLimit,
        now: u64,
        name: Option<&[u8]>,
        data: &[u8],
    ) -> Result<Vec<Event>, Failure> {
        if data.is_empty() {
            return Ok(Vec::new());
        }
        let Some(raw_name) = name else {
            return self.paste_add(limit, now, None, data);
        };
        let trimmed = c_string_prefix(raw_name);
        if trimmed.is_empty() {
            return Err(Failure::Command(CommandError::EmptyBufferName));
        }
        let cleaned = clean_name(trimmed).map_err(Failure::Command)?;
        let name_len = check_byte_len(cleaned.len(), self.limits.name_bytes, LimitKind::NameBytes)
            .map_err(Failure::Limit)?;
        let data_len = check_byte_len(data.len(), self.limits.buffer_bytes, LimitKind::BufferBytes)
            .map_err(Failure::Limit)?;
        let old_index = self.find_name_index(&cleaned);
        let kept_count = self.records.len() - usize::from(old_index.is_some());
        if kept_count >= self.limits.buffers as usize {
            return Err(Failure::Limit(LimitError {
                kind: LimitKind::Buffers,
                max: self.limits.buffers,
            }));
        }
        let old_data_len = old_index.map_or(0, |idx| self.records[idx].data.len);
        let new_live_data = compute_live_bytes(
            self.live_data_bytes,
            old_data_len,
            data_len,
            self.limits.total_bytes,
        )
        .map_err(Failure::Limit)?;
        let order = self.next_order;
        let excluded = old_index.into_iter().collect::<Vec<usize>>();
        if self.has_live_order_excluding(order, &excluded) {
            return Err(Failure::Fault(Fault::LiveOrderCollision));
        }
        let expected_events = self.paste_set_event_count(limit, name, data);
        let mut events = Vec::with_capacity(2);
        if let Some(old_idx) = old_index {
            events.push(Event::Deleted {
                name: cleaned.clone(),
            });
            self.remove_index(old_idx);
        }
        self.insert_record(
            &cleaned,
            name_len,
            data,
            data_len,
            BufferKind::Named,
            now,
            order,
        );
        self.next_order = order.wrapping_add(1);
        assert_eq!(self.live_data_bytes, new_live_data);
        events.push(Event::Changed { name: cleaned });
        assert_eq!(events.len(), expected_events as usize);
        Ok(events)
    }

    /// Replaces `name`'s payload in place only if its [`Buffer::order`] still
    /// equals `expected_order`.
    ///
    /// Keeps the buffer's position, kind and order unchanged, which lets
    /// asynchronous edits (such as editing a buffer in an external editor)
    /// ignore stale completions. Returns `Ok(vec![])` when `data` is empty,
    /// `name` is missing or its `order` changed.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Limit`] if `buffer_bytes` or `total_bytes` would be
    /// exceeded, leaving the buffer untouched.
    pub fn paste_replace_if_order(
        &mut self,
        name: &[u8],
        expected_order: u32,
        data: &[u8],
    ) -> Result<Vec<Event>, Failure> {
        if data.is_empty() {
            return Ok(Vec::new());
        }
        let Some(idx) = self.find_name_index(c_string_prefix(name)) else {
            return Ok(Vec::new());
        };
        if self.records[idx].order != expected_order {
            return Ok(Vec::new());
        }
        let data_len = check_byte_len(data.len(), self.limits.buffer_bytes, LimitKind::BufferBytes)
            .map_err(Failure::Limit)?;
        let old_data_len = self.records[idx].data.len;
        let new_live_data = compute_live_bytes(
            self.live_data_bytes,
            old_data_len,
            data_len,
            self.limits.total_bytes,
        )
        .map_err(Failure::Limit)?;
        self.live_data_bytes = self
            .live_data_bytes
            .checked_sub(old_data_len)
            .expect("live data bytes cannot underflow");
        self.prepare_data_space(data_len, Some(idx));
        let span = push_bytes(&mut self.data, data);
        self.records[idx].data = span;
        self.live_data_bytes = new_live_data;
        assert!(self.data.len() <= self.limits.total_bytes as usize);
        let record_name = self.records[idx].name.slice(&self.names).to_vec();
        Ok(vec![Event::Changed { name: record_name }])
    }

    /// Renames `old_name` to `new_name` and marks the buffer
    /// [`BufferKind::Named`].
    ///
    /// Cleans `new_name` by doubling `\` bytes. Returns `Ok(vec![])` if the
    /// cleaned name equals `old_name`. If another buffer already holds the
    /// cleaned target name, deletes it first and emits `Deleted` (target),
    /// `Deleted` (old), `Changed` (new).
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Command`] for empty, invalid or missing names, or
    /// [`Failure::Limit`] if the cleaned name exceeds `limits.name_bytes`.
    pub fn paste_rename(
        &mut self,
        old_name: Option<&[u8]>,
        new_name: Option<&[u8]>,
    ) -> Result<Vec<Event>, Failure> {
        let old = old_name.map_or(b"".as_slice(), c_string_prefix);
        let new = new_name.map_or(b"".as_slice(), c_string_prefix);
        if old.is_empty() {
            return Err(Failure::Command(CommandError::NoBuffer));
        }
        if new.is_empty() {
            return Err(Failure::Command(CommandError::NewNameEmpty));
        }
        let cleaned = clean_name(new).map_err(Failure::Command)?;
        let Some(src_index) = self.find_name_index(old) else {
            return Err(Failure::Command(CommandError::NoSuchBuffer {
                name: old.to_vec(),
            }));
        };
        let new_name_len =
            check_byte_len(cleaned.len(), self.limits.name_bytes, LimitKind::NameBytes)
                .map_err(Failure::Limit)?;
        if cleaned == old {
            return Ok(Vec::new());
        }
        let dst_index = self.find_name_index(&cleaned);
        let mut events = Vec::with_capacity(3);
        let mut adjusted_src = src_index;
        if let Some(dst_idx) = dst_index {
            events.push(Event::Deleted {
                name: cleaned.clone(),
            });
            self.remove_index(dst_idx);
            if dst_idx < adjusted_src {
                adjusted_src -= 1;
            }
        }
        let old_name_bytes = self.records[adjusted_src].name.slice(&self.names).to_vec();
        let old_name_len = self.records[adjusted_src].name.len;
        self.live_name_bytes = self
            .live_name_bytes
            .checked_sub(old_name_len)
            .expect("live name bytes cannot underflow");
        self.prepare_name_space(new_name_len, Some(adjusted_src));
        let span = push_bytes(&mut self.names, &cleaned);
        self.records[adjusted_src].name = span;
        self.records[adjusted_src].kind = BufferKind::Named;
        self.live_name_bytes = self
            .live_name_bytes
            .checked_add(new_name_len)
            .expect("live name bytes fits in u32");
        events.push(Event::Deleted {
            name: old_name_bytes,
        });
        events.push(Event::Changed { name: cleaned });
        Ok(events)
    }

    /// Executes tmux `set-buffer`: renames, replaces, appends or creates a
    /// buffer.
    ///
    /// When `request.rename` is `Some`, renames `request.name` (or the top
    /// automatic buffer). Otherwise truncates `request.data` at the first NUL;
    /// empty data is a no-op. Under [`AppendMode::Append`] with a `Some` name
    /// matching an existing buffer, concatenates onto that buffer's bytes
    /// before calling [`Store::paste_set`]. Leaves the store untouched on
    /// error.
    pub fn set_buffer(
        &mut self,
        limit: BufferLimit,
        now: u64,
        request: SetRequest<'_>,
    ) -> CommandOutcome<Vec<Event>> {
        CommandOutcome::from_result(self.set_buffer_inner(limit, now, request))
    }

    fn set_buffer_inner(
        &mut self,
        limit: BufferLimit,
        now: u64,
        request: SetRequest<'_>,
    ) -> Result<Vec<Event>, Failure> {
        if let Some(new_name) = request.rename {
            let source_index = self
                .require_for_change(request.name)
                .map_err(Failure::Command)?;
            let old_name = self.records[source_index].name.slice(&self.names).to_vec();
            return self.paste_rename(Some(&old_name), Some(new_name));
        }
        let Some(raw_data) = request.data else {
            return Err(Failure::Command(CommandError::NoDataSpecified));
        };
        let data = c_string_prefix(raw_data);
        if data.is_empty() {
            return Ok(Vec::new());
        }
        if request.append == AppendMode::Append
            && let Some(prior_idx) = request
                .name
                .and_then(|raw| self.find_name_index(c_string_prefix(raw)))
        {
            let prior = self.records[prior_idx].data.slice(&self.data);
            let combined_len =
                prior
                    .len()
                    .checked_add(data.len())
                    .ok_or(Failure::Limit(LimitError {
                        kind: LimitKind::BufferBytes,
                        max: self.limits.buffer_bytes,
                    }))?;
            let _ = check_byte_len(
                combined_len,
                self.limits.buffer_bytes,
                LimitKind::BufferBytes,
            )
            .map_err(Failure::Limit)?;
            let mut combined = Vec::with_capacity(combined_len);
            combined.extend_from_slice(prior);
            combined.extend_from_slice(data);
            return self.paste_set(limit, now, request.name, &combined);
        }
        self.paste_set(limit, now, request.name, data)
    }

    /// Executes tmux `delete-buffer` on `name` or the top automatic buffer.
    ///
    /// # Errors
    ///
    /// Returns [`CommandError::UnknownBuffer`] when `name` is missing, or
    /// [`CommandError::NoBuffer`] when `name` is `None` and no automatic buffer
    /// exists.
    pub fn delete_buffer(&mut self, name: Option<&[u8]>) -> Result<Vec<Event>, CommandError> {
        let index = self.require_for_change(name)?;
        let deleted_name = self.records[index].name.slice(&self.names).to_vec();
        self.remove_index(index);
        Ok(vec![Event::Deleted { name: deleted_name }])
    }

    /// Returns the raw payload bytes of `name` or the top automatic buffer
    /// (tmux `show-buffer`).
    ///
    /// # Errors
    ///
    /// Returns [`CommandError::NoSuchBuffer`] when `name` is missing, or
    /// [`CommandError::NoBuffers`] when `name` is `None` and no automatic
    /// buffer exists.
    pub fn show_buffer(&self, name: Option<&[u8]>) -> Result<&[u8], CommandError> {
        let index = self.require_for_read(name)?;
        Ok(self.records[index].data.slice(&self.data))
    }

    /// Formats tmux `list-buffers` lines as `<name>: <len> bytes: "<sample>"`.
    ///
    /// When `request.sort` is `None`, preserves stack order and ignores
    /// `request.direction`. Otherwise sorts by [`parse_sort`] and reverses when
    /// [`SortDirection::Reverse`].
    ///
    /// # Errors
    ///
    /// Returns [`CommandError::InvalidSortOrder`] when `request.sort` is not a
    /// recognized sort name.
    pub fn list_buffers(&self, request: ListRequest<'_>) -> Result<Vec<Vec<u8>>, CommandError> {
        let mut indices: Vec<usize> = (0..self.records.len()).collect();
        if let Some(raw_sort) = request.sort {
            let Some(sort_order) = parse_sort(c_string_prefix(raw_sort)) else {
                return Err(CommandError::InvalidSortOrder);
            };
            if sort_order != SortOrder::Order {
                crate::small_sort::sort_stable_by(&mut indices, |&a, &b| {
                    self.compare_indices(sort_order, a, b)
                });
            }
            if request.direction == SortDirection::Reverse {
                indices.reverse();
            }
        }
        let lines = indices
            .into_iter()
            .map(|index| default_line(self.buffer_at(index)))
            .collect();
        Ok(lines)
    }

    /// Builds a [`FileReadRequest`] for `load-buffer`, truncating `path` at the
    /// first NUL.
    pub fn prepare_load(&self, path: &[u8]) -> FileReadRequest {
        FileReadRequest {
            path: c_string_prefix(path).to_vec(),
        }
    }

    /// Completes `load-buffer` by storing the bytes returned by the host via
    /// [`Store::paste_set`].
    pub fn finish_load(
        &mut self,
        limit: BufferLimit,
        now: u64,
        name: Option<&[u8]>,
        outcome: FileReadOutcome<'_>,
    ) -> CommandOutcome<Vec<Event>> {
        let result = match outcome {
            FileReadOutcome::Err { reason, path } => Err(Failure::Command(CommandError::FileIo {
                reason: reason.to_vec(),
                path: path.to_vec(),
            })),
            FileReadOutcome::Ok { data } => self.paste_set(limit, now, name, data),
        };
        CommandOutcome::from_result(result)
    }

    /// Snapshots `name` (or the top automatic buffer) into a
    /// [`FileWriteRequest`] for `save-buffer`.
    ///
    /// # Errors
    ///
    /// Returns [`CommandError::NoSuchBuffer`] or [`CommandError::NoBuffers`] if
    /// the target buffer does not exist.
    pub fn prepare_save(
        &self,
        name: Option<&[u8]>,
        path: &[u8],
        mode: SaveMode,
    ) -> Result<FileWriteRequest, CommandError> {
        let index = self.require_for_read(name)?;
        Ok(FileWriteRequest {
            path: c_string_prefix(path).to_vec(),
            mode,
            data: self.records[index].data.slice(&self.data).to_vec(),
        })
    }

    /// Completes `save-buffer`, returning `Some(data)` when `request.path` is
    /// `b"-"` (stdout) and `None` for a file path.
    ///
    /// # Errors
    ///
    /// Returns [`CommandError::FileIo`] when `outcome` is
    /// [`FileWriteOutcome::Err`].
    pub fn finish_save(
        request: &FileWriteRequest,
        outcome: FileWriteOutcome<'_>,
    ) -> Result<Option<Vec<u8>>, CommandError> {
        match outcome {
            FileWriteOutcome::Err { reason, path } => Err(CommandError::FileIo {
                reason: reason.to_vec(),
                path: path.to_vec(),
            }),
            FileWriteOutcome::Ok => {
                if request.path == b"-" {
                    Ok(Some(request.data.clone()))
                } else {
                    Ok(None)
                }
            }
        }
    }

    /// Executes tmux `paste-buffer`, encoding bytes for the target pane and
    /// optionally deleting the buffer.
    ///
    /// When `request.name` is `None` and no automatic buffer exists, succeeds
    /// with empty `pane_bytes` and no events. Checks
    /// `limits.paste_output_bytes` before allocating output or applying
    /// [`DeleteAfterPaste::Delete`], so a limit failure leaves the buffer
    /// intact.
    pub fn paste_buffer(&mut self, request: PasteRequest<'_>) -> CommandOutcome<PasteReply> {
        CommandOutcome::from_result(self.paste_buffer_inner(request))
    }

    fn paste_buffer_inner(&mut self, request: PasteRequest<'_>) -> Result<PasteReply, Failure> {
        let (input, bracketed) = match request.pane {
            PaneState::Missing { message } => {
                return Err(Failure::Command(CommandError::TargetMissing {
                    message: c_string_prefix(message).to_vec(),
                }));
            }
            PaneState::Exited => return Err(Failure::Command(CommandError::TargetPaneExited)),
            PaneState::Live { input, bracketed } => (input, bracketed),
        };
        let index = if let Some(raw) = request.name {
            let key = c_string_prefix(raw);
            let Some(found) = self.find_name_index(key) else {
                return Err(Failure::Command(CommandError::NoSuchBuffer {
                    name: key.to_vec(),
                }));
            };
            found
        } else {
            let Some(found) = self.find_top_index() else {
                return Ok(PasteReply {
                    pane_bytes: Vec::new(),
                    events: Vec::new(),
                });
            };
            found
        };
        let pane_bytes = paste_bytes(
            self.records[index].data.slice(&self.data),
            request.encoding,
            request.bracket,
            c_string_prefix(request.separator),
            input,
            bracketed,
            self.limits.paste_output_bytes,
        )
        .map_err(Failure::Limit)?;
        let events = if request.delete == DeleteAfterPaste::Delete {
            let deleted_name = self.records[index].name.slice(&self.names).to_vec();
            self.remove_index(index);
            vec![Event::Deleted { name: deleted_name }]
        } else {
            Vec::new()
        };
        Ok(PasteReply { pane_bytes, events })
    }

    fn require_for_change(&self, name: Option<&[u8]>) -> Result<usize, CommandError> {
        match name {
            Some(raw) => {
                let key = c_string_prefix(raw);
                self.find_name_index(key)
                    .ok_or_else(|| CommandError::UnknownBuffer { name: key.to_vec() })
            }
            None => self.find_top_index().ok_or(CommandError::NoBuffer),
        }
    }

    fn require_for_read(&self, name: Option<&[u8]>) -> Result<usize, CommandError> {
        match name {
            Some(raw) => {
                let key = c_string_prefix(raw);
                self.find_name_index(key)
                    .ok_or_else(|| CommandError::NoSuchBuffer { name: key.to_vec() })
            }
            None => self.find_top_index().ok_or(CommandError::NoBuffers),
        }
    }

    fn find_top_index(&self) -> Option<usize> {
        self.records
            .iter()
            .position(|record| record.kind == BufferKind::Automatic)
    }

    fn find_name_index(&self, key: &[u8]) -> Option<usize> {
        if key.is_empty() {
            return None;
        }
        self.records
            .iter()
            .position(|record| record.name.slice(&self.names) == key)
    }

    fn buffer_at(&self, index: usize) -> Buffer<'_> {
        let record = self.records[index];
        Buffer {
            name: record.name.slice(&self.names),
            data: record.data.slice(&self.data),
            kind: record.kind,
            created: record.created,
            order: record.order,
        }
    }

    fn eviction_count(&self, limit: BufferLimit) -> u32 {
        let keep_quota = limit.get() - 1;
        let auto_count = u32::try_from(
            self.records
                .iter()
                .filter(|record| record.kind == BufferKind::Automatic)
                .count(),
        )
        .expect("record count fits in u32");
        auto_count.saturating_sub(keep_quota)
    }

    fn plan_evictions(&self, limit: BufferLimit) -> Vec<usize> {
        let keep_quota = limit.get() - 1;
        let mut kept_auto = 0u32;
        let mut evicted = Vec::new();
        for (index, record) in self.records.iter().enumerate() {
            if record.kind == BufferKind::Automatic {
                if kept_auto < keep_quota {
                    kept_auto += 1;
                } else {
                    evicted.push(index);
                }
            }
        }
        evicted
    }

    fn probe_automatic_name(
        &self,
        prefix: &[u8],
        evicted: &[usize],
    ) -> Result<(Vec<u8>, u32), Failure> {
        let kept_count = self.records.len() - evicted.len();
        let max_probes = kept_count + 1;
        let mut candidate_index = self.next_index;
        for _ in 0..max_probes {
            let candidate = format_automatic_name(prefix, candidate_index);
            let next_index = candidate_index.wrapping_add(1);
            if !self.has_live_name_excluding(&candidate, evicted) {
                return Ok((candidate, next_index));
            }
            candidate_index = next_index;
        }
        Err(Failure::Fault(Fault::AutomaticNamesExhausted))
    }

    fn has_live_name_excluding(&self, target: &[u8], excluded: &[usize]) -> bool {
        self.records.iter().enumerate().any(|(idx, record)| {
            !excluded.contains(&idx) && record.name.slice(&self.names) == target
        })
    }

    fn has_live_order_excluding(&self, order: u32, excluded: &[usize]) -> bool {
        self.records
            .iter()
            .enumerate()
            .any(|(idx, record)| !excluded.contains(&idx) && record.order == order)
    }

    fn remove_evicted(&mut self, evicted: &[usize]) {
        for &idx in evicted.iter().rev() {
            self.remove_index(idx);
        }
    }

    fn remove_index(&mut self, index: usize) {
        let removed = self.records.remove(index);
        self.live_name_bytes = self
            .live_name_bytes
            .checked_sub(removed.name.len)
            .expect("live name bytes cannot underflow");
        self.live_data_bytes = self
            .live_data_bytes
            .checked_sub(removed.data.len)
            .expect("live data bytes cannot underflow");
    }

    fn insert_record(
        &mut self,
        name: &[u8],
        name_len: u32,
        data: &[u8],
        data_len: u32,
        kind: BufferKind,
        created: u64,
        order: u32,
    ) {
        self.prepare_name_space(name_len, None);
        self.prepare_data_space(data_len, None);
        let name_span = push_bytes(&mut self.names, name);
        let data_span = push_bytes(&mut self.data, data);
        let insert_pos = self
            .records
            .binary_search_by(|record| order.cmp(&record.order))
            .expect_err("order uniqueness checked before insert");
        self.records.insert(
            insert_pos,
            BufferRecord {
                name: name_span,
                data: data_span,
                kind,
                created,
                order,
            },
        );
        self.live_name_bytes = self
            .live_name_bytes
            .checked_add(name_len)
            .expect("live name bytes fits in u32");
        self.live_data_bytes = self
            .live_data_bytes
            .checked_add(data_len)
            .expect("live data bytes fits in u32");
        assert!(self.records.len() <= self.limits.buffers as usize);
        assert!(self.data.len() <= self.limits.total_bytes as usize);
    }

    fn prepare_name_space(&mut self, needed: u32, skip_index: Option<usize>) {
        let max_arena = self.limits.max_name_arena() as usize;
        let current_len = self.names.len();
        let dead = current_len.saturating_sub(self.live_name_bytes as usize);
        let exceeds = current_len.saturating_add(needed as usize) > max_arena;
        let bloated = current_len >= COMPACT_MIN_BYTES && dead >= self.live_name_bytes as usize;
        if exceeds || bloated {
            let reserve = self.live_name_bytes.saturating_add(needed) as usize;
            let mut rebuilt = Vec::with_capacity(reserve.min(max_arena));
            for (idx, record) in self.records.iter_mut().enumerate() {
                if skip_index == Some(idx) {
                    continue;
                }
                let start = u32::try_from(rebuilt.len()).expect("compacted offset fits in u32");
                rebuilt.extend_from_slice(record.name.slice(&self.names));
                record.name.start = start;
            }
            self.names = rebuilt;
        }
    }

    fn prepare_data_space(&mut self, needed: u32, skip_index: Option<usize>) {
        let max_arena = self.limits.total_bytes as usize;
        let current_len = self.data.len();
        let dead = current_len.saturating_sub(self.live_data_bytes as usize);
        let exceeds = current_len.saturating_add(needed as usize) > max_arena;
        let bloated = current_len >= COMPACT_MIN_BYTES && dead >= self.live_data_bytes as usize;
        if exceeds || bloated {
            let reserve = self.live_data_bytes.saturating_add(needed) as usize;
            let mut rebuilt = Vec::with_capacity(reserve.min(max_arena));
            for (idx, record) in self.records.iter_mut().enumerate() {
                if skip_index == Some(idx) {
                    continue;
                }
                let start = u32::try_from(rebuilt.len()).expect("compacted offset fits in u32");
                rebuilt.extend_from_slice(record.data.slice(&self.data));
                record.data.start = start;
            }
            self.data = rebuilt;
        }
    }

    fn compare_indices(&self, sort: SortOrder, a_idx: usize, b_idx: usize) -> Ordering {
        let a = self.records[a_idx];
        let b = self.records[b_idx];
        let primary = match sort {
            SortOrder::Creation => b.order.cmp(&a.order),
            SortOrder::Size => a.data.len.cmp(&b.data.len),
            SortOrder::Name | SortOrder::Order => Ordering::Equal,
        };
        if primary == Ordering::Equal {
            a.name.slice(&self.names).cmp(b.name.slice(&self.names))
        } else {
            primary
        }
    }
}

/// Build tmux's 200-byte escaped preview of paste-buffer bytes.
///
/// Scans at most the first 200 bytes of `data`, copies valid UTF-8 and
/// printable ASCII (doubling `\`), escapes C0 controls (`\a`, `\b`, `\t`, `\n`,
/// `\v`, `\f`, `\r`, `\0` or `\000` before an octal digit) and other bytes as
/// `\ooo`. If `data` or the escaped bytes exceed 200 bytes, truncates to 200
/// bytes and appends `...`.
///
/// ```
/// use multiplexer_state::buffers::make_sample;
///
/// assert_eq!(make_sample(b"a\\b\nc\x007\x008"), b"a\\\\b\\nc\\0007\\08");
/// ```
pub fn make_sample(data: &[u8]) -> Vec<u8> {
    let prefix = &data[..data.len().min(SAMPLE_WIDTH)];
    let mut out = Vec::with_capacity(prefix.len());
    let mut index = 0usize;
    while index < prefix.len() {
        let remaining = &prefix[index..];
        if let Some(len) = utf8_sequence_len(remaining) {
            out.extend_from_slice(&remaining[..len]);
            index += len;
        } else {
            let next = remaining.get(1).copied();
            encode_sample_byte(remaining[0], next, &mut out);
            index += 1;
        }
    }
    if data.len() > SAMPLE_WIDTH || out.len() > SAMPLE_WIDTH {
        out.truncate(SAMPLE_WIDTH);
        out.extend_from_slice(b"...");
    }
    out
}

/// Parse a tmux `-O` buffer sort-order name (ASCII case-insensitive).
///
/// Recognizes `order`, `creation`, `size`, and maps `name`, `title`,
/// `activity`, `index`, `key`, `modifier` and `z` to [`SortOrder::Name`].
///
/// ```
/// use multiplexer_state::buffers::{SortOrder, parse_sort};
///
/// assert_eq!(parse_sort(b"SIZE"), Some(SortOrder::Size));
/// assert_eq!(parse_sort(b"title"), Some(SortOrder::Name));
/// assert_eq!(parse_sort(b"unknown"), None);
/// ```
pub fn parse_sort(value: &[u8]) -> Option<SortOrder> {
    if value.eq_ignore_ascii_case(b"order") {
        Some(SortOrder::Order)
    } else if value.eq_ignore_ascii_case(b"creation") {
        Some(SortOrder::Creation)
    } else if value.eq_ignore_ascii_case(b"size") {
        Some(SortOrder::Size)
    } else if value.eq_ignore_ascii_case(b"activity")
        || value.eq_ignore_ascii_case(b"index")
        || value.eq_ignore_ascii_case(b"key")
        || value.eq_ignore_ascii_case(b"modifier")
        || value.eq_ignore_ascii_case(b"name")
        || value.eq_ignore_ascii_case(b"title")
        || value.eq_ignore_ascii_case(b"z")
    {
        Some(SortOrder::Name)
    } else {
        None
    }
}

fn clean_name(raw: &[u8]) -> Result<Vec<u8>, CommandError> {
    if !is_valid_name(raw) {
        return Err(CommandError::InvalidBufferName { name: raw.to_vec() });
    }
    let mut out = Vec::with_capacity(raw.len());
    for &byte in raw {
        if byte == b'\\' {
            out.push(b'\\');
        }
        out.push(byte);
    }
    Ok(out)
}

fn is_valid_name(bytes: &[u8]) -> bool {
    let mut index = 0usize;
    while index < bytes.len() {
        let remaining = &bytes[index..];
        if let Some(len) = utf8_sequence_len(remaining) {
            index += len;
        } else if is_graphic_or_space(remaining[0]) {
            index += 1;
        } else {
            return false;
        }
    }
    true
}

fn default_line(buffer: Buffer<'_>) -> Vec<u8> {
    let sample = make_sample(buffer.data);
    let size_text = buffer.data.len().to_string();
    let mut line = Vec::with_capacity(buffer.name.len() + size_text.len() + sample.len() + 12);
    line.extend_from_slice(buffer.name);
    line.extend_from_slice(b": ");
    line.extend_from_slice(size_text.as_bytes());
    line.extend_from_slice(b" bytes: \"");
    line.extend_from_slice(&sample);
    line.push(b'"');
    line
}

fn paste_bytes(
    data: &[u8],
    encoding: PasteEncoding,
    bracket: BracketMode,
    separator: &[u8],
    input: PaneInput,
    pane_bracketed: BracketedPaste,
    max_bytes: u32,
) -> Result<Vec<u8>, LimitError> {
    if input == PaneInput::Disabled {
        return Ok(Vec::new());
    }
    let add_brackets =
        bracket == BracketMode::Bracketed && pane_bracketed == BracketedPaste::Enabled;
    let output_len = paste_output_len(data, encoding, add_brackets, separator, max_bytes)?;
    let mut out = Vec::with_capacity(output_len as usize);
    if add_brackets {
        out.extend_from_slice(b"\x1b[200~");
    }
    for (segment_index, segment) in data.split(|&byte| byte == b'\n').enumerate() {
        if segment_index > 0 {
            out.extend_from_slice(separator);
        }
        match encoding {
            PasteEncoding::Raw => out.extend_from_slice(segment),
            PasteEncoding::Safe => encode_safe_segment(segment, &mut out),
        }
    }
    if add_brackets {
        out.extend_from_slice(b"\x1b[201~");
    }
    assert_eq!(out.len(), output_len as usize);
    Ok(out)
}

fn paste_output_len(
    data: &[u8],
    encoding: PasteEncoding,
    add_brackets: bool,
    separator: &[u8],
    max_bytes: u32,
) -> Result<u32, LimitError> {
    let limit_error = || LimitError {
        kind: LimitKind::PasteOutputBytes,
        max: max_bytes,
    };
    let mut total = if add_brackets { 12_u32 } else { 0_u32 };
    if total > max_bytes {
        return Err(limit_error());
    }
    let mut separator_len: Option<u32> = None;
    for (segment_index, segment) in data.split(|&byte| byte == b'\n').enumerate() {
        if segment_index > 0 {
            let add_sep = if let Some(len) = separator_len {
                len
            } else {
                let len = u32::try_from(separator.len()).map_err(|_| limit_error())?;
                separator_len = Some(len);
                len
            };
            total = add_bounded(total, add_sep, max_bytes)?;
        }
        let segment_len = match encoding {
            PasteEncoding::Raw => u32::try_from(segment.len()).map_err(|_| limit_error())?,
            PasteEncoding::Safe => safe_segment_len(segment, max_bytes - total, max_bytes)?,
        };
        total = add_bounded(total, segment_len, max_bytes)?;
    }
    Ok(total)
}

fn add_bounded(current: u32, added: u32, max_bytes: u32) -> Result<u32, LimitError> {
    let next = current.checked_add(added).ok_or(LimitError {
        kind: LimitKind::PasteOutputBytes,
        max: max_bytes,
    })?;
    if next > max_bytes {
        return Err(LimitError {
            kind: LimitKind::PasteOutputBytes,
            max: max_bytes,
        });
    }
    Ok(next)
}

fn safe_segment_len(
    segment: &[u8],
    remaining_budget: u32,
    max_bytes: u32,
) -> Result<u32, LimitError> {
    let mut len = 0_u32;
    let mut index = 0_usize;
    while index < segment.len() {
        let remaining = &segment[index..];
        let (consumed, produced) = if let Some(utf8_len) = utf8_sequence_len(remaining) {
            let produced = u32::try_from(utf8_len).expect("utf-8 sequence length is at most 4");
            (utf8_len, produced)
        } else {
            (1, safe_byte_len(remaining[0]))
        };
        len = len.checked_add(produced).ok_or(LimitError {
            kind: LimitKind::PasteOutputBytes,
            max: max_bytes,
        })?;
        if len > remaining_budget {
            return Err(LimitError {
                kind: LimitKind::PasteOutputBytes,
                max: max_bytes,
            });
        }
        index += consumed;
    }
    Ok(len)
}

fn safe_byte_len(byte: u8) -> u32 {
    if is_graphic_or_space(byte) || matches!(byte, 7 | 8 | 9 | 10 | 13) {
        return 1;
    }
    if (byte & 0x7f) == b' ' {
        return 4;
    }
    if byte >= 128 { 3 } else { 2 }
}

fn encode_safe_segment(segment: &[u8], out: &mut Vec<u8>) {
    let mut index = 0usize;
    while index < segment.len() {
        let remaining = &segment[index..];
        if let Some(len) = utf8_sequence_len(remaining) {
            out.extend_from_slice(&remaining[..len]);
            index += len;
        } else {
            encode_safe_byte(remaining[0], out);
            index += 1;
        }
    }
}

fn encode_safe_byte(byte: u8, out: &mut Vec<u8>) {
    if is_graphic_or_space(byte) || matches!(byte, 7 | 8 | 9 | 10 | 13) {
        out.push(byte);
        return;
    }
    let low = byte & 0x7f;
    if low == b' ' {
        push_octal(byte, out);
        return;
    }
    if byte >= 128 {
        out.push(b'M');
    }
    if low == 0x7f {
        out.extend_from_slice(b"^?");
    } else if low < 0x20 {
        out.push(b'^');
        out.push(low + b'@');
    } else {
        out.push(b'-');
        out.push(low);
    }
}

fn encode_sample_byte(byte: u8, next: Option<u8>, out: &mut Vec<u8>) {
    if byte == 0 {
        if next.is_some_and(|n| (b'0'..=b'7').contains(&n)) {
            out.extend_from_slice(b"\\000");
        } else {
            out.extend_from_slice(b"\\0");
        }
        return;
    }
    if is_graphic_or_space(byte) {
        if byte == b'\\' {
            out.push(b'\\');
        }
        out.push(byte);
        return;
    }
    match byte {
        7 => out.extend_from_slice(b"\\a"),
        8 => out.extend_from_slice(b"\\b"),
        9 => out.extend_from_slice(b"\\t"),
        10 => out.extend_from_slice(b"\\n"),
        11 => out.extend_from_slice(b"\\v"),
        12 => out.extend_from_slice(b"\\f"),
        13 => out.extend_from_slice(b"\\r"),
        other => push_octal(other, out),
    }
}

fn push_octal(byte: u8, out: &mut Vec<u8>) {
    out.extend_from_slice(&[
        b'\\',
        b'0' + (byte >> 6),
        b'0' + ((byte >> 3) & 7),
        b'0' + (byte & 7),
    ]);
}

fn is_graphic_or_space(byte: u8) -> bool {
    (b' '..=b'~').contains(&byte)
}

fn utf8_sequence_len(bytes: &[u8]) -> Option<usize> {
    match bytes {
        [a, b, ..] if utf8_two(*a, *b) => Some(2),
        [a, b, c, ..] if utf8_three(*a, *b, *c) => Some(3),
        [a, b, c, d, ..] if utf8_four(*a, *b, *c, *d) => Some(4),
        _ => None,
    }
}

fn is_continuation(byte: u8) -> bool {
    (0x80..=0xbf).contains(&byte)
}

fn utf8_two(a: u8, b: u8) -> bool {
    (0xc2..=0xdf).contains(&a) && is_continuation(b)
}

fn utf8_three(a: u8, b: u8, c: u8) -> bool {
    (0xe0..=0xef).contains(&a)
        && is_continuation(b)
        && is_continuation(c)
        && (a != 0xe0 || b >= 0xa0)
        && (a != 0xed || b < 0xa0)
}

fn utf8_four(a: u8, b: u8, c: u8, d: u8) -> bool {
    (0xf0..=0xf4).contains(&a)
        && is_continuation(b)
        && is_continuation(c)
        && is_continuation(d)
        && (a != 0xf0 || b >= 0x90)
}

fn format_automatic_name(prefix: &[u8], index: u32) -> Vec<u8> {
    let suffix = index.to_string();
    let mut name = Vec::with_capacity(prefix.len() + suffix.len());
    name.extend_from_slice(prefix);
    name.extend_from_slice(suffix.as_bytes());
    name
}

fn push_bytes(arena: &mut Vec<u8>, bytes: &[u8]) -> ByteSpan {
    let start = u32::try_from(arena.len()).expect("arena offset fits in u32");
    let len = u32::try_from(bytes.len()).expect("byte length fits in u32");
    arena.extend_from_slice(bytes);
    ByteSpan { start, len }
}

fn c_string_prefix(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn check_byte_len(len: usize, max: u32, kind: LimitKind) -> Result<u32, LimitError> {
    let exact = u32::try_from(len).map_err(|_| LimitError { kind, max })?;
    if exact > max {
        return Err(LimitError { kind, max });
    }
    Ok(exact)
}

fn compute_live_bytes(current: u32, removed: u32, added: u32, max: u32) -> Result<u32, LimitError> {
    let base = current
        .checked_sub(removed)
        .expect("removed bytes cannot exceed live bytes");
    let next = base.checked_add(added).ok_or(LimitError {
        kind: LimitKind::TotalBytes,
        max,
    })?;
    if next > max {
        return Err(LimitError {
            kind: LimitKind::TotalBytes,
            max,
        });
    }
    Ok(next)
}

fn join_prefix(prefix: &[u8], tail: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(prefix.len() + tail.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(tail);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_limits() -> Limits {
        Limits {
            buffers: 16,
            buffer_bytes: 1_024,
            total_bytes: 4_096,
            name_bytes: 64,
            paste_output_bytes: 4_096,
        }
    }

    #[test]
    fn save_buffer_hands_out_exact_bytes_and_mode() {
        let mut store = Store::try_new(test_limits()).unwrap();
        let limit = BufferLimit::default_limit();
        let binary_payload = b"a\x007\n\xff\x80end";
        let events = store
            .finish_load(
                limit,
                1,
                Some(b"bin"),
                FileReadOutcome::Ok {
                    data: binary_payload,
                },
            )
            .result
            .unwrap();
        assert_eq!(
            events,
            vec![Event::Changed {
                name: b"bin".to_vec(),
            }]
        );

        let save_file = store
            .prepare_save(Some(b"bin"), b"/tmp/out.bin", SaveMode::Append)
            .unwrap();
        assert_eq!(
            save_file,
            FileWriteRequest {
                path: b"/tmp/out.bin".to_vec(),
                mode: SaveMode::Append,
                data: binary_payload.to_vec(),
            }
        );
        assert_eq!(
            Store::finish_save(&save_file, FileWriteOutcome::Ok),
            Ok(None)
        );

        let auto_events = store.paste_add(limit, 2, None, b"auto\x00data").unwrap();
        assert_eq!(
            auto_events,
            vec![Event::Changed {
                name: b"buffer0".to_vec(),
            }]
        );
        let save_stdout = store.prepare_save(None, b"-", SaveMode::Truncate).unwrap();
        assert_eq!(
            save_stdout,
            FileWriteRequest {
                path: b"-".to_vec(),
                mode: SaveMode::Truncate,
                data: b"auto\x00data".to_vec(),
            }
        );
        assert_eq!(
            Store::finish_save(&save_stdout, FileWriteOutcome::Ok),
            Ok(Some(b"auto\x00data".to_vec()))
        );

        assert_eq!(
            store.prepare_save(Some(b"missing"), b"/tmp/x", SaveMode::Truncate),
            Err(CommandError::NoSuchBuffer {
                name: b"missing".to_vec(),
            })
        );
    }

    #[test]
    fn kept_quirks_names_and_eviction() {
        let mut store = Store::try_new(test_limits()).unwrap();
        let limit = BufferLimit::try_new(2).unwrap();

        let empty_skip = store
            .set_buffer(
                limit,
                1,
                SetRequest {
                    name: Some(b""),
                    rename: None,
                    data: Some(b""),
                    append: AppendMode::Replace,
                },
            )
            .result
            .unwrap();
        assert!(empty_skip.is_empty());
        assert!(store.is_empty());

        let backslash = store
            .set_buffer(
                limit,
                2,
                SetRequest {
                    name: Some(b"a\\b"),
                    rename: None,
                    data: Some(b"hi"),
                    append: AppendMode::Replace,
                },
            )
            .result
            .unwrap();
        assert_eq!(
            backslash,
            vec![Event::Changed {
                name: b"a\\\\b".to_vec(),
            }]
        );
        assert_eq!(store.get_name(b"a\\b"), None);
        assert_eq!(store.get_name(b"a\\\\b").unwrap().data, b"hi");

        let paste_only_named = store
            .paste_buffer(PasteRequest {
                name: None,
                delete: DeleteAfterPaste::Keep,
                encoding: PasteEncoding::Safe,
                bracket: BracketMode::Plain,
                separator: b"\r",
                pane: PaneState::Live {
                    input: PaneInput::Enabled,
                    bracketed: BracketedPaste::Disabled,
                },
            })
            .result
            .unwrap();
        assert!(paste_only_named.pane_bytes.is_empty());
        assert_eq!(store.show_buffer(None), Err(CommandError::NoBuffers));
        assert_eq!(store.delete_buffer(None), Err(CommandError::NoBuffer));
    }

    #[test]
    fn kept_quirks_eviction_and_sample() {
        let mut store = Store::try_new(test_limits()).unwrap();
        let limit = BufferLimit::try_new(2).unwrap();

        let first_events = store.paste_add(limit, 3, None, b"first").unwrap();
        assert_eq!(
            first_events,
            vec![Event::Changed {
                name: b"buffer0".to_vec(),
            }]
        );
        let second_events = store
            .set_buffer(
                limit,
                4,
                SetRequest {
                    name: None,
                    rename: None,
                    data: Some(b"second"),
                    append: AppendMode::Append,
                },
            )
            .result
            .unwrap();
        assert_eq!(
            second_events,
            vec![Event::Changed {
                name: b"buffer1".to_vec(),
            }]
        );
        let third_events = store.paste_add(limit, 5, None, b"third").unwrap();
        assert_eq!(
            third_events,
            vec![
                Event::Deleted {
                    name: b"buffer0".to_vec(),
                },
                Event::Changed {
                    name: b"buffer2".to_vec(),
                },
            ]
        );

        let mut clip_input = vec![b'a'; 199];
        clip_input.push(b'\n');
        let sample = make_sample(&clip_input);
        let mut expected_sample = vec![b'a'; 199];
        expected_sample.extend_from_slice(b"\\...");
        assert_eq!(sample, expected_sample);
        assert_eq!(make_sample(b"\x000\x007\x008\x00"), b"\\0000\\0007\\08\\0");
    }

    #[test]
    fn paste_safe_encoding_and_brackets() {
        let mut store = Store::try_new(test_limits()).unwrap();
        let limit = BufferLimit::default_limit();
        let loaded_events = store
            .finish_load(
                limit,
                6,
                Some(b"raw"),
                FileReadOutcome::Ok {
                    data: b"\x00\x1b\x7f\x80\xa0\xa1\xff\nline2",
                },
            )
            .result
            .unwrap();
        assert_eq!(
            loaded_events,
            vec![Event::Changed {
                name: b"raw".to_vec(),
            }]
        );
        let pasted = store
            .paste_buffer(PasteRequest {
                name: Some(b"raw"),
                delete: DeleteAfterPaste::Delete,
                encoding: PasteEncoding::Safe,
                bracket: BracketMode::Bracketed,
                separator: b"\r",
                pane: PaneState::Live {
                    input: PaneInput::Enabled,
                    bracketed: BracketedPaste::Enabled,
                },
            })
            .result
            .unwrap();
        assert_eq!(
            pasted.pane_bytes,
            b"\x1b[200~^@^[^?M^@\\240M-!M^?\rline2\x1b[201~"
        );
        assert_eq!(
            pasted.events,
            vec![Event::Deleted {
                name: b"raw".to_vec(),
            }]
        );
    }

    fn set_req<'a>(name: Option<&'a [u8]>, data: &'a [u8]) -> SetRequest<'a> {
        SetRequest {
            name,
            rename: None,
            data: Some(data),
            append: AppendMode::Replace,
        }
    }

    fn paste_req<'a>(
        name: &'a [u8],
        delete: DeleteAfterPaste,
        encoding: PasteEncoding,
        separator: &'a [u8],
    ) -> PasteRequest<'a> {
        PasteRequest {
            name: Some(name),
            delete,
            encoding,
            bracket: BracketMode::Plain,
            separator,
            pane: PaneState::Live {
                input: PaneInput::Enabled,
                bracketed: BracketedPaste::Disabled,
            },
        }
    }

    #[test]
    fn enforces_limits_atomically_without_evicting_on_failure() {
        let limits = Limits {
            buffers: 2,
            buffer_bytes: 8,
            total_bytes: 12,
            name_bytes: 8,
            paste_output_bytes: 16,
        };
        let mut store = Store::try_new(limits).unwrap();
        let limit = BufferLimit::try_new(1).unwrap();

        let first = store.paste_add(limit, 1, None, b"123456").unwrap();
        assert_eq!(first.len(), 1);
        let over_buffer = store.set_buffer(limit, 2, set_req(None, b"123456789"));
        assert_eq!(
            over_buffer.result,
            Err(Failure::Limit(LimitError {
                kind: LimitKind::BufferBytes,
                max: 8,
            }))
        );
        assert_eq!(
            over_buffer.difference.unwrap().quirk_id(),
            "limit.buffers.buffer-bytes"
        );
        assert_eq!(store.get_name(b"buffer0").unwrap().data, b"123456");

        let named = store
            .paste_set(limit, 3, Some(b"named"), b"abcdef")
            .unwrap();
        assert_eq!(named.len(), 1);
        let over_total = store.set_buffer(limit, 4, set_req(None, b"1234567"));
        assert_eq!(
            over_total.result,
            Err(Failure::Limit(LimitError {
                kind: LimitKind::TotalBytes,
                max: 12,
            }))
        );
        assert_eq!(
            over_total.difference.unwrap().quirk_id(),
            "limit.buffers.total-bytes"
        );
        assert_eq!(store.get_name(b"buffer0").unwrap().data, b"123456");

        let over_count = store.set_buffer(limit, 5, set_req(Some(b"third"), b"x"));
        assert_eq!(
            over_count.difference.unwrap().quirk_id(),
            "limit.buffers.count"
        );
        let over_name = store.set_buffer(limit, 6, set_req(Some(b"toolongname"), b"x"));
        assert_eq!(
            over_name.difference.unwrap().quirk_id(),
            "limit.buffers.name-bytes"
        );
    }

    fn max_limits() -> Limits {
        Limits {
            buffers: BUFFERS_MAX,
            buffer_bytes: BUFFER_BYTES_MAX,
            total_bytes: TOTAL_BYTES_MAX,
            name_bytes: NAME_BYTES_MAX,
            paste_output_bytes: PASTE_OUTPUT_BYTES_MAX,
        }
    }

    #[test]
    fn paste_buffer_bounds_output_before_allocating_or_deleting() {
        let mut store = Store::try_new(max_limits()).unwrap();
        let limit = BufferLimit::default_limit();
        let one_mib_newlines = vec![b'\n'; 1_048_576];
        let one_kib_sep = vec![b's'; 1_024];
        let loaded = store.finish_load(
            limit,
            1,
            Some(b"nl"),
            FileReadOutcome::Ok {
                data: &one_mib_newlines,
            },
        );
        assert!(loaded.result.is_ok());

        let rejected = store.paste_buffer(paste_req(
            b"nl",
            DeleteAfterPaste::Delete,
            PasteEncoding::Raw,
            &one_kib_sep,
        ));
        assert_eq!(
            rejected.result,
            Err(Failure::Limit(LimitError {
                kind: LimitKind::PasteOutputBytes,
                max: PASTE_OUTPUT_BYTES_MAX,
            }))
        );
        assert_eq!(
            rejected.difference.unwrap().quirk_id(),
            "limit.buffers.paste-output-bytes"
        );
        assert_eq!(store.get_name(b"nl").unwrap().data.len(), 1_048_576);

        let mut small = Store::try_new(Limits {
            paste_output_bytes: 12,
            ..test_limits()
        })
        .unwrap();
        small.paste_set(limit, 1, Some(b"s"), b"a\nb\nc").unwrap();
        let at_limit = small.paste_buffer(paste_req(
            b"s",
            DeleteAfterPaste::Keep,
            PasteEncoding::Safe,
            b"----",
        ));
        assert_eq!(at_limit.difference, None);
        assert_eq!(at_limit.result.unwrap().pane_bytes, b"a----b----c");

        let over_limit = small.paste_buffer(paste_req(
            b"s",
            DeleteAfterPaste::Delete,
            PasteEncoding::Safe,
            b"-----",
        ));
        assert_eq!(
            over_limit.result,
            Err(Failure::Limit(LimitError {
                kind: LimitKind::PasteOutputBytes,
                max: 12,
            }))
        );
        assert_eq!(
            over_limit.difference.unwrap().quirk_id(),
            "limit.buffers.paste-output-bytes"
        );
        assert_eq!(small.get_name(b"s").unwrap().data, b"a\nb\nc");
    }

    #[test]
    fn paste_event_counts_match_add_prefix_eviction_and_replace() {
        let mut store = Store::try_new(test_limits()).unwrap();
        let limit_50 = BufferLimit::default_limit();
        assert_eq!(store.paste_add_event_count(limit_50, b"a"), 1);
        let events = store.paste_add(limit_50, 1, None, b"a").unwrap();
        assert_eq!(
            events,
            vec![Event::Changed {
                name: b"buffer0".to_vec(),
            }]
        );

        assert_eq!(store.paste_add_event_count(limit_50, b"b"), 1);
        let events = store.paste_add(limit_50, 2, Some(b"tag"), b"b").unwrap();
        assert_eq!(
            events,
            vec![Event::Changed {
                name: b"tag1".to_vec(),
            }]
        );

        let limit_1 = BufferLimit::try_new(1).unwrap();
        assert_eq!(store.paste_add_event_count(limit_1, b"c"), 3);
        let events = store.paste_add(limit_1, 3, Some(b"top"), b"c").unwrap();
        assert_eq!(
            events,
            vec![
                Event::Deleted {
                    name: b"buffer0".to_vec(),
                },
                Event::Deleted {
                    name: b"tag1".to_vec(),
                },
                Event::Changed {
                    name: b"top2".to_vec(),
                },
            ]
        );

        assert_eq!(
            store.paste_set_event_count(limit_50, Some(b"top2"), b"cd"),
            2
        );
        let events = store.paste_set(limit_50, 4, Some(b"top2"), b"cd").unwrap();
        assert_eq!(
            events,
            vec![
                Event::Deleted {
                    name: b"top2".to_vec(),
                },
                Event::Changed {
                    name: b"top2".to_vec(),
                },
            ]
        );

        let _ = store.paste_add(limit_50, 5, Some(b"a\\b"), b"x").unwrap();
        assert_eq!(
            store.paste_set_event_count(limit_50, Some(b"a\\b3"), b"xy"),
            1
        );
        let events = store.paste_set(limit_50, 6, Some(b"a\\b3"), b"xy").unwrap();
        assert_eq!(
            events,
            vec![Event::Changed {
                name: b"a\\\\b3".to_vec(),
            }]
        );
    }
}
