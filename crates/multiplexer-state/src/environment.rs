//! Global and per-session tmux environment tables.
//!
//! [`Environment`] holds one sorted table of byte-valued variables, cleared
//! (`-r`) tombstones and visibility flags. [`Store`] combines the global
//! environment with per-session tables keyed by [`SessionKey`] and implements
//! tmux's `set-environment`, `show-environment` and format lookup rules.
//!
//! All names and values are raw bytes truncated at the first NUL, every
//! collection is bounded by explicit [`Limits`], and failed mutations leave the
//! table unchanged.

use std::{error::Error, fmt};

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());
const _: () = assert!(NAME_BYTES_MAX <= TOTAL_BYTES_MAX);
const _: () = assert!(VALUE_BYTES_MAX <= TOTAL_BYTES_MAX);
const _: () = assert!(size_of::<Record>() <= 32);
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<Environment>();
    assert_send::<Store>();
};

/// Maximum per-session environments a [`Store`] may hold (1,024).
pub const SESSIONS_MAX: u32 = 1_024;
/// Maximum variables in one [`Environment`] (4,096).
pub const VARIABLES_MAX: u32 = 4_096;
/// Maximum byte length of a variable name (4,096).
pub const NAME_BYTES_MAX: u32 = 4_096;
/// Maximum byte length of a variable value (131,072).
pub const VALUE_BYTES_MAX: u32 = 131_072;
/// Maximum live name and value bytes in one [`Environment`] (2 MiB).
pub const TOTAL_BYTES_MAX: u32 = 2_097_152;

const COMPACT_MIN_BYTES: usize = 4_096;

/// Session id key for per-session environments in [`Store`], formatted as `$3`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct SessionKey(u32);

impl SessionKey {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for SessionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "${}", self.0)
    }
}

/// Capacity caps passed to [`Environment::try_new`] and [`Store::try_new`].
///
/// Every field must be at least `1` and at most its matching `*_MAX` constant.
/// `variables`, `name_bytes`, `value_bytes` and `total_bytes` apply to each
/// [`Environment`] separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Maximum session environments in a [`Store`] (up to [`SESSIONS_MAX`]).
    pub sessions: u32,
    /// Maximum variables in one [`Environment`] (up to [`VARIABLES_MAX`]).
    pub variables: u32,
    /// Maximum bytes in a variable name (up to [`NAME_BYTES_MAX`]).
    pub name_bytes: u32,
    /// Maximum bytes in a variable value (up to [`VALUE_BYTES_MAX`]).
    pub value_bytes: u32,
    /// Maximum live name and value bytes in one [`Environment`] (up to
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
        check_limit("sessions", self.sessions, SESSIONS_MAX)?;
        check_limit("variables", self.variables, VARIABLES_MAX)?;
        check_limit("name_bytes", self.name_bytes, NAME_BYTES_MAX)?;
        check_limit("value_bytes", self.value_bytes, VALUE_BYTES_MAX)?;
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
            Self::Zero { field } => write!(f, "environment limit {field} must be at least 1"),
            Self::ExceedsMax { field, value, max } => {
                write!(
                    f,
                    "environment limit {field} is {value}, above maximum {max}"
                )
            }
        }
    }
}

impl Error for LimitsError {}

/// Which configured [`Limits`] cap stopped an environment mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LimitKind {
    Sessions,
    Variables,
    NameBytes,
    ValueBytes,
    TotalBytes,
}

impl LimitKind {
    /// Returns the stable `limit.env.*` identifier for this limit.
    pub const fn difference_id(self) -> &'static str {
        match self {
            Self::Sessions => "limit.env.sessions",
            Self::Variables => "limit.env.variables",
            Self::NameBytes => "limit.env.name-bytes",
            Self::ValueBytes => "limit.env.value-bytes",
            Self::TotalBytes => "limit.env.total-bytes",
        }
    }
}

impl fmt::Display for LimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sessions => f.write_str("environment sessions"),
            Self::Variables => f.write_str("environment variables"),
            Self::NameBytes => f.write_str("environment name bytes"),
            Self::ValueBytes => f.write_str("environment value bytes"),
            Self::TotalBytes => f.write_str("environment total bytes"),
        }
    }
}

/// Error returned when an environment mutation would exceed a [`Limits`] cap.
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

/// Whether an entry is exported to child processes or kept hidden (`-h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Visibility {
    /// Exported by [`Environment::process_entries`] and shown without `-h`.
    Visible,
    /// Omitted from [`Environment::process_entries`] and shown only with `-h`.
    Hidden,
}

/// Whether a command targets the global or a session environment (`-g`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopeChoice {
    Global,
    Session,
}

/// Operation performed by [`Store::set_environment`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SetAction {
    /// Set the variable to a value.
    Set,
    /// Delete the entry from the table (`-u`).
    Unset,
    /// Store a `None` tombstone (`-r`) so child processes unset the variable.
    Clear,
}

/// Output format for [`Store::show_environment`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShowFormat {
    /// `NAME=VALUE`, or `-NAME` for a cleared entry.
    Plain,
    /// `NAME="..."; export NAME;` (escaping `$`, `` ` ``, `"` and `\`), or
    /// `unset NAME;` (`-s`).
    Shell,
}

/// Behavioral difference from tmux triggered by an environment command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Difference {
    /// `set-environment -g` with a target error wrote nothing instead of
    /// mutating the global environment before failing.
    SetenvTargetFailureAborts,
    /// Operation hit a configured [`Limits`] cap.
    Limit(LimitKind),
}

impl Difference {
    /// Returns the stable identifier string for this difference.
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::SetenvTargetFailureAborts => "env.setenv-g-at-writes-and-fails",
            Self::Limit(kind) => kind.difference_id(),
        }
    }
}

/// Session target resolution outcome passed to [`SetRequest`] and
/// [`ShowRequest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedTarget<'a> {
    /// Target resolved to a live session.
    Session {
        session: SessionKey,
        text: Option<&'a [u8]>,
    },
    /// No session matched (`text: None` means no current session; `Some` holds
    /// the unresolved `-t` text).
    MissingSession { text: Option<&'a [u8]> },
    /// Target lookup failed with an explicit error (for example `-t @` with no
    /// client).
    TargetError { message: &'a [u8] },
}

/// Parameters for [`Store::set_environment`] (tmux `set-environment`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetRequest<'a> {
    pub name: &'a [u8],
    /// Value bytes; required for [`SetAction::Set`] and forbidden for
    /// [`SetAction::Unset`] and [`SetAction::Clear`].
    pub value: Option<&'a [u8]>,
    pub scope: ScopeChoice,
    pub target: ResolvedTarget<'a>,
    pub visibility: Visibility,
    pub action: SetAction,
}

/// Parameters for [`Store::show_environment`] (tmux `show-environment`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowRequest<'a> {
    /// Single variable name to inspect, or `None` to list every matching entry.
    pub name: Option<&'a [u8]>,
    pub scope: ScopeChoice,
    pub target: ResolvedTarget<'a>,
    pub visibility: Visibility,
    pub format: ShowFormat,
}

/// Borrowed view of one entry in an [`Environment`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub name: &'a [u8],
    /// Assigned bytes, or `None` for a cleared (`-r`) tombstone.
    pub value: Option<&'a [u8]>,
    pub visibility: Visibility,
}

/// Error returned by [`Store::set_environment`] or [`Store::show_environment`].
///
/// Each variant formats to the tmux error text returned by
/// [`CommandError::to_bytes`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// `empty variable name`.
    EmptyVariableName,
    /// `variable name contains =`.
    NameContainsEquals,
    /// `no current session`.
    NoCurrentSession,
    /// `no such session: <target>`.
    NoSuchSession { target: Vec<u8> },
    /// Target lookup error passed through from [`ResolvedTarget::TargetError`].
    TargetFailed { message: Vec<u8> },
    /// `can't specify a value with -u`.
    ValueWithUnset,
    /// `can't specify a value with -r`.
    ValueWithRemove,
    /// `no value specified`.
    NoValueSpecified,
    /// `unknown variable: <name>`.
    UnknownVariable { name: Vec<u8> },
    /// A configured [`Limits`] cap was reached.
    Limit(LimitError),
}

impl CommandError {
    /// Formats this error as raw tmux message bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::EmptyVariableName => b"empty variable name".to_vec(),
            Self::NameContainsEquals => b"variable name contains =".to_vec(),
            Self::NoCurrentSession => b"no current session".to_vec(),
            Self::NoSuchSession { target } => join_prefix(b"no such session: ", target),
            Self::TargetFailed { message } => message.clone(),
            Self::ValueWithUnset => b"can't specify a value with -u".to_vec(),
            Self::ValueWithRemove => b"can't specify a value with -r".to_vec(),
            Self::NoValueSpecified => b"no value specified".to_vec(),
            Self::UnknownVariable { name } => join_prefix(b"unknown variable: ", name),
            Self::Limit(error) => error.to_string().into_bytes(),
        }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyVariableName => f.write_str("empty variable name"),
            Self::NameContainsEquals => f.write_str("variable name contains ="),
            Self::NoCurrentSession => f.write_str("no current session"),
            Self::NoSuchSession { target } => {
                write!(f, "no such session: {}", String::from_utf8_lossy(target))
            }
            Self::TargetFailed { message } => f.write_str(&String::from_utf8_lossy(message)),
            Self::ValueWithUnset => f.write_str("can't specify a value with -u"),
            Self::ValueWithRemove => f.write_str("can't specify a value with -r"),
            Self::NoValueSpecified => f.write_str("no value specified"),
            Self::UnknownVariable { name } => {
                write!(f, "unknown variable: {}", String::from_utf8_lossy(name))
            }
            Self::Limit(error) => write!(f, "{error}"),
        }
    }
}

impl Error for CommandError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Limit(error) => Some(error),
            Self::EmptyVariableName
            | Self::NameContainsEquals
            | Self::NoCurrentSession
            | Self::NoSuchSession { .. }
            | Self::TargetFailed { .. }
            | Self::ValueWithUnset
            | Self::ValueWithRemove
            | Self::NoValueSpecified
            | Self::UnknownVariable { .. } => None,
        }
    }
}

/// Output lines and any [`Difference`] from an environment command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome {
    pub result: Result<Vec<Vec<u8>>, CommandError>,
    pub difference: Option<Difference>,
}

impl CommandOutcome {
    fn ok(lines: Vec<Vec<u8>>) -> Self {
        Self {
            result: Ok(lines),
            difference: None,
        }
    }

    fn err(error: CommandError, difference: Option<Difference>) -> Self {
        Self {
            result: Err(error),
            difference,
        }
    }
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
struct Record {
    name: ByteSpan,
    value: Option<ByteSpan>,
    visibility: Visibility,
}

/// Single bounded table of environment variables sorted by name.
///
/// Each entry holds a byte name, an optional byte value (`None` marks a `-r`
/// tombstone meaning "unset in child processes") and a [`Visibility`]. All
/// input slices stop at the first NUL byte. Overwrites compact dead bytes
/// automatically to stay within `limits.total_bytes`, and any limit error
/// leaves the table untouched.
///
/// # Example
///
/// ```
/// use multiplexer_state::environment::{
///     Entry, Environment, Limits, Visibility,
/// };
///
/// let mut env = Environment::try_new(Limits {
///     sessions: 4,
///     variables: 16,
///     name_bytes: 64,
///     value_bytes: 128,
///     total_bytes: 512,
/// })?;
/// env.set(b"TERM", b"tmux-256color", Visibility::Visible)?;
/// env.set(b"SECRET", b"1", Visibility::Hidden)?;
/// env.clear(b"DISPLAY")?;
///
/// let exported: Vec<_> = env.process_entries().collect();
/// assert_eq!(
///     exported,
///     vec![(b"TERM".as_slice(), b"tmux-256color".as_slice())],
/// );
/// assert_eq!(
///     env.find(b"DISPLAY"),
///     Some(Entry {
///         name: b"DISPLAY",
///         value: None,
///         visibility: Visibility::Visible,
///     }),
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment {
    limits: Limits,
    records: Vec<Record>,
    bytes: Vec<u8>,
    live_bytes: u32,
}

impl Environment {
    /// Creates an empty environment after validating `limits`.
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
            bytes: Vec::new(),
            live_bytes: 0,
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

    /// Returns the total live name and value bytes currently stored.
    pub const fn live_bytes(&self) -> u32 {
        self.live_bytes
    }

    /// Looks up an entry by `name` (truncated at the first NUL).
    pub fn find(&self, name: &[u8]) -> Option<Entry<'_>> {
        let key = c_string_prefix(name);
        let index = self.search(key).ok()?;
        Some(self.entry_at(index))
    }

    /// Assigns `value` and `visibility` to `name`, replacing any existing
    /// entry.
    ///
    /// Both `name` and `value` stop at the first NUL byte. Leaves `self`
    /// untouched on error.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] if `name_bytes`, `value_bytes`, `variables` or
    /// `total_bytes` would be exceeded.
    pub fn set(
        &mut self,
        name: &[u8],
        value: &[u8],
        visibility: Visibility,
    ) -> Result<(), LimitError> {
        let key = c_string_prefix(name);
        let val = c_string_prefix(value);
        let name_len = check_byte_len(key.len(), self.limits.name_bytes, LimitKind::NameBytes)?;
        let value_len = check_byte_len(val.len(), self.limits.value_bytes, LimitKind::ValueBytes)?;
        match self.search(key) {
            Ok(index) => {
                let old_val_len = self.records[index].value.map_or(0, |span| span.len);
                let new_live = compute_live_bytes(
                    self.live_bytes,
                    old_val_len,
                    value_len,
                    self.limits.total_bytes,
                )?;
                self.prepare_space(value_len, Some(index));
                let val_span = self.push_bytes(val);
                self.records[index].value = Some(val_span);
                self.records[index].visibility = visibility;
                self.live_bytes = new_live;
                assert!(self.bytes.len() <= self.limits.total_bytes as usize);
                Ok(())
            }
            Err(index) => {
                if self.len() >= self.limits.variables {
                    return Err(LimitError {
                        kind: LimitKind::Variables,
                        max: self.limits.variables,
                    });
                }
                let added = name_len.checked_add(value_len).ok_or(LimitError {
                    kind: LimitKind::TotalBytes,
                    max: self.limits.total_bytes,
                })?;
                let new_live =
                    compute_live_bytes(self.live_bytes, 0, added, self.limits.total_bytes)?;
                self.prepare_space(added, None);
                let name_span = self.push_bytes(key);
                let val_span = self.push_bytes(val);
                self.records.insert(
                    index,
                    Record {
                        name: name_span,
                        value: Some(val_span),
                        visibility,
                    },
                );
                self.live_bytes = new_live;
                assert!(self.bytes.len() <= self.limits.total_bytes as usize);
                Ok(())
            }
        }
    }

    /// Parses a `NAME=VALUE` byte slice and stores it via [`Environment::set`].
    ///
    /// Stops at the first NUL and does nothing if no `=` byte is present.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] under the same conditions as
    /// [`Environment::set`].
    pub fn put(&mut self, assignment: &[u8], visibility: Visibility) -> Result<(), LimitError> {
        let trimmed = c_string_prefix(assignment);
        let Some(pos) = trimmed.iter().position(|&byte| byte == b'=') else {
            return Ok(());
        };
        let name = &trimmed[..pos];
        let value = &trimmed[pos + 1..];
        self.set(name, value, visibility)
    }

    /// Marks `name` as cleared (`value = None`), inserting a visible tombstone
    /// if absent.
    ///
    /// When `name` already exists, clears its value while keeping its current
    /// [`Visibility`].
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] if inserting a new tombstone would exceed
    /// `name_bytes`, `variables` or `total_bytes`.
    pub fn clear(&mut self, name: &[u8]) -> Result<(), LimitError> {
        let key = c_string_prefix(name);
        match self.search(key) {
            Ok(index) => {
                if let Some(old_val) = self.records[index].value.take() {
                    self.live_bytes = self
                        .live_bytes
                        .checked_sub(old_val.len)
                        .expect("live bytes cannot underflow");
                }
                Ok(())
            }
            Err(index) => {
                let name_len =
                    check_byte_len(key.len(), self.limits.name_bytes, LimitKind::NameBytes)?;
                if self.len() >= self.limits.variables {
                    return Err(LimitError {
                        kind: LimitKind::Variables,
                        max: self.limits.variables,
                    });
                }
                let new_live =
                    compute_live_bytes(self.live_bytes, 0, name_len, self.limits.total_bytes)?;
                self.prepare_space(name_len, None);
                let name_span = self.push_bytes(key);
                self.records.insert(
                    index,
                    Record {
                        name: name_span,
                        value: None,
                        visibility: Visibility::Visible,
                    },
                );
                self.live_bytes = new_live;
                assert!(self.bytes.len() <= self.limits.total_bytes as usize);
                Ok(())
            }
        }
    }

    /// Removes `name` completely from the table and returns `true` if it
    /// existed.
    pub fn unset(&mut self, name: &[u8]) -> bool {
        let key = c_string_prefix(name);
        let Ok(index) = self.search(key) else {
            return false;
        };
        let removed = self.records.remove(index);
        let val_len = removed.value.map_or(0, |span| span.len);
        let total = removed.name.len + val_len;
        self.live_bytes = self
            .live_bytes
            .checked_sub(total)
            .expect("live bytes cannot underflow");
        true
    }

    /// Copies every entry from `source` into `self` atomically.
    ///
    /// Preserves values, tombstones and [`Visibility`]. Validates all limits
    /// before writing, so an error leaves `self` untouched.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] if the merged entries would exceed `self.limits`.
    pub fn copy_from(&mut self, source: &Self) -> Result<(), LimitError> {
        self.validate_copy(source)?;
        for entry in source.iter() {
            match entry.value {
                Some(value) => self.set(entry.name, value, entry.visibility)?,
                None => self.clear(entry.name)?,
            }
        }
        Ok(())
    }

    /// Applies tmux's `update-environment` patterns from `source` atomically.
    ///
    /// For each pattern, copies every valued entry in `source` where
    /// `predicate(pattern, entry.name)` returns `true` as
    /// [`Visibility::Visible`]. If a pattern matches nothing, records a
    /// tombstone for the pattern text itself via [`Environment::clear`]. Stages
    /// changes into a clone so a limit error leaves `self` unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] if the updated table would exceed `self.limits`.
    pub fn update(
        &mut self,
        patterns: &[&[u8]],
        source: &Self,
        mut predicate: impl FnMut(&[u8], &[u8]) -> bool,
    ) -> Result<(), LimitError> {
        let mut staged = self.clone();
        for &raw_pattern in patterns {
            let pattern = c_string_prefix(raw_pattern);
            let mut found_match = false;
            for entry in source.iter() {
                let Some(value) = entry.value else {
                    continue;
                };
                if predicate(pattern, entry.name) {
                    staged.set(entry.name, value, Visibility::Visible)?;
                    found_match = true;
                }
            }
            if !found_match {
                staged.clear(pattern)?;
            }
        }
        *self = staged;
        Ok(())
    }

    /// Iterates over all entries (visible, hidden and tombstones) sorted by
    /// name.
    pub fn iter(&self) -> impl Iterator<Item = Entry<'_>> {
        (0..self.records.len()).map(|index| self.entry_at(index))
    }

    /// Iterates over `(name, value)` pairs suitable for a spawned process.
    ///
    /// Skips [`Visibility::Hidden`] entries, cleared tombstones, empty names
    /// and names containing `=`.
    pub fn process_entries(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.iter().filter_map(|entry| {
            if entry.visibility == Visibility::Hidden
                || entry.name.is_empty()
                || entry.name.contains(&b'=')
            {
                return None;
            }
            entry.value.map(|value| (entry.name, value))
        })
    }

    fn validate_copy(&self, source: &Self) -> Result<(), LimitError> {
        let mut variables = self.len();
        let mut live = self.live_bytes;
        for entry in source.iter() {
            let name_len = check_byte_len(
                entry.name.len(),
                self.limits.name_bytes,
                LimitKind::NameBytes,
            )?;
            let new_val_len = match entry.value {
                Some(value) => {
                    check_byte_len(value.len(), self.limits.value_bytes, LimitKind::ValueBytes)?
                }
                None => 0,
            };
            if let Ok(index) = self.search(entry.name) {
                let old_val_len = self.records[index].value.map_or(0, |span| span.len);
                live = compute_live_bytes(live, old_val_len, new_val_len, self.limits.total_bytes)?;
            } else {
                variables = variables.checked_add(1).ok_or(LimitError {
                    kind: LimitKind::Variables,
                    max: self.limits.variables,
                })?;
                if variables > self.limits.variables {
                    return Err(LimitError {
                        kind: LimitKind::Variables,
                        max: self.limits.variables,
                    });
                }
                let added = name_len.checked_add(new_val_len).ok_or(LimitError {
                    kind: LimitKind::TotalBytes,
                    max: self.limits.total_bytes,
                })?;
                live = compute_live_bytes(live, 0, added, self.limits.total_bytes)?;
            }
        }
        Ok(())
    }

    fn search(&self, key: &[u8]) -> Result<usize, usize> {
        self.records
            .binary_search_by(|record| record.name.slice(&self.bytes).cmp(key))
    }

    fn entry_at(&self, index: usize) -> Entry<'_> {
        let record = self.records[index];
        Entry {
            name: record.name.slice(&self.bytes),
            value: record.value.map(|span| span.slice(&self.bytes)),
            visibility: record.visibility,
        }
    }

    fn prepare_space(&mut self, needed: u32, replacing_value_of: Option<usize>) {
        let current_len = self.bytes.len();
        let dead = current_len.saturating_sub(self.live_bytes as usize);
        let exceeds =
            current_len.saturating_add(needed as usize) > self.limits.total_bytes as usize;
        let bloated = current_len >= COMPACT_MIN_BYTES && dead >= self.live_bytes as usize;
        if exceeds || bloated {
            self.compact(replacing_value_of, needed);
        }
    }

    fn compact(&mut self, skip_value_of: Option<usize>, extra_bytes: u32) {
        let reserve = self.live_bytes.saturating_add(extra_bytes) as usize;
        let mut rebuilt = Vec::with_capacity(reserve.min(self.limits.total_bytes as usize));
        for (index, record) in self.records.iter_mut().enumerate() {
            let name_start = u32::try_from(rebuilt.len()).expect("compacted offset fits in u32");
            rebuilt.extend_from_slice(record.name.slice(&self.bytes));
            record.name.start = name_start;
            if skip_value_of == Some(index) {
                record.value = None;
                continue;
            }
            if let Some(span) = &mut record.value {
                let val_start = u32::try_from(rebuilt.len()).expect("compacted offset fits in u32");
                rebuilt.extend_from_slice(span.slice(&self.bytes));
                span.start = val_start;
            }
        }
        self.bytes = rebuilt;
    }

    fn push_bytes(&mut self, data: &[u8]) -> ByteSpan {
        let start = u32::try_from(self.bytes.len()).expect("buffer offset fits in u32");
        let len = u32::try_from(data.len()).expect("byte length fits in u32");
        self.bytes.extend_from_slice(data);
        ByteSpan { start, len }
    }
}

/// Global and per-session environment tables for a multiplexer server.
///
/// Holds one global [`Environment`] and up to `limits.sessions` per-session
/// tables keyed by [`SessionKey`], implementing `set-environment`,
/// `show-environment` and format lookup (where a session entry, including a
/// cleared tombstone, overrides the global entry).
///
/// # Example
///
/// ```
/// use multiplexer_state::environment::{
///     Limits, ResolvedTarget, ScopeChoice, SessionKey, SetAction, SetRequest,
///     ShowFormat, ShowRequest, Store, Visibility,
/// };
///
/// let mut store = Store::try_new(Limits {
///     sessions: 4,
///     variables: 16,
///     name_bytes: 64,
///     value_bytes: 128,
///     total_bytes: 512,
/// })?;
/// let s0 = SessionKey::new(0);
/// store.set_environment(SetRequest {
///     name: b"FOO",
///     value: Some(b"a\"b"),
///     scope: ScopeChoice::Global,
///     target: ResolvedTarget::MissingSession { text: None },
///     visibility: Visibility::Visible,
///     action: SetAction::Set,
/// });
/// let shown = store.show_environment(ShowRequest {
///     name: Some(b"FOO"),
///     scope: ScopeChoice::Global,
///     target: ResolvedTarget::MissingSession { text: None },
///     visibility: Visibility::Visible,
///     format: ShowFormat::Shell,
/// });
/// assert_eq!(
///     shown.result?,
///     vec![b"FOO=\"a\\\"b\"; export FOO;".to_vec()],
/// );
///
/// store.add_session(s0)?;
/// store.session_mut(s0).unwrap().clear(b"FOO")?;
/// assert_eq!(store.format_lookup(Some(s0), b"FOO"), None);
/// assert_eq!(store.format_lookup(None, b"FOO"), Some(b"a\"b".as_slice()));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    limits: Limits,
    global: Environment,
    sessions: Vec<(SessionKey, Environment)>,
}

impl Store {
    /// Creates a store with an empty global environment after validating
    /// `limits`.
    ///
    /// # Errors
    ///
    /// Returns [`LimitsError`] if any field in `limits` is zero or above its
    /// hard maximum.
    pub fn try_new(limits: Limits) -> Result<Self, LimitsError> {
        let global = Environment::try_new(limits)?;
        Ok(Self {
            limits,
            global,
            sessions: Vec::new(),
        })
    }

    pub const fn limits(&self) -> Limits {
        self.limits
    }

    pub const fn global(&self) -> &Environment {
        &self.global
    }

    pub const fn global_mut(&mut self) -> &mut Environment {
        &mut self.global
    }

    /// Registers an empty environment for `session`, doing nothing if already
    /// present.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError`] with [`LimitKind::Sessions`] if the store is
    /// already at `limits.sessions`.
    pub fn add_session(&mut self, session: SessionKey) -> Result<(), LimitError> {
        let Err(index) = self.search_session(session) else {
            return Ok(());
        };
        let count = u32::try_from(self.sessions.len()).expect("session count fits in u32");
        if count >= self.limits.sessions {
            return Err(LimitError {
                kind: LimitKind::Sessions,
                max: self.limits.sessions,
            });
        }
        let env = Environment::try_new(self.limits).expect("store limits already validated");
        self.sessions.insert(index, (session, env));
        Ok(())
    }

    /// Removes `session`'s environment and returns `true` if it existed.
    pub fn remove_session(&mut self, session: SessionKey) -> bool {
        let Ok(index) = self.search_session(session) else {
            return false;
        };
        self.sessions.remove(index);
        true
    }

    pub fn has_session(&self, session: SessionKey) -> bool {
        self.search_session(session).is_ok()
    }

    pub fn session(&self, session: SessionKey) -> Option<&Environment> {
        let index = self.search_session(session).ok()?;
        Some(&self.sessions[index].1)
    }

    pub fn session_mut(&mut self, session: SessionKey) -> Option<&mut Environment> {
        let index = self.search_session(session).ok()?;
        Some(&mut self.sessions[index].1)
    }

    /// Resolves `name` for format expansion: session entry first, then global.
    ///
    /// A cleared tombstone (`value: None`) in the session shadows a global
    /// value and returns `None`.
    pub fn format_lookup(&self, session: Option<SessionKey>, name: &[u8]) -> Option<&[u8]> {
        let local = session
            .and_then(|key| self.session(key))
            .and_then(|env| env.find(name));
        local
            .or_else(|| self.global.find(name))
            .and_then(|entry| entry.value)
    }

    /// Executes tmux `set-environment` with target and argument validation.
    ///
    /// Rejects empty names, names containing `=`, values with
    /// [`SetAction::Unset`] or [`SetAction::Clear`], missing values with
    /// [`SetAction::Set`], and target errors. Under [`ScopeChoice::Global`]
    /// with [`ResolvedTarget::TargetError`], leaves global untouched and sets
    /// [`Difference::SetenvTargetFailureAborts`] when the write would have
    /// changed global. Under [`ScopeChoice::Session`], lazily registers the
    /// session table on set or clear if absent, leaving it unregistered on a
    /// limit failure.
    pub fn set_environment(&mut self, request: SetRequest<'_>) -> CommandOutcome {
        let name = c_string_prefix(request.name);
        let value = request.value.map(c_string_prefix);
        if let ResolvedTarget::TargetError { message } = request.target {
            let difference = match request.scope {
                ScopeChoice::Global
                    if self.global_set_would_change(
                        name,
                        value,
                        request.visibility,
                        request.action,
                    ) =>
                {
                    Some(Difference::SetenvTargetFailureAborts)
                }
                ScopeChoice::Global | ScopeChoice::Session => None,
            };
            return CommandOutcome::err(
                CommandError::TargetFailed {
                    message: c_string_prefix(message).to_vec(),
                },
                difference,
            );
        }
        if let Err(error) = validate_set_name(name) {
            return CommandOutcome::err(error, None);
        }
        let scope = match select_scope(request.scope, request.target) {
            Ok(scope) => scope,
            Err(error) => return CommandOutcome::err(error, None),
        };
        self.apply_set(scope, name, value, request.visibility, request.action)
    }

    /// Executes tmux `show-environment`, rendering visible or hidden entries.
    ///
    /// Fails with [`CommandError::NoSuchSession`] when `request.target` is an
    /// explicit unresolved `-t` name even under [`ScopeChoice::Global`]. When
    /// `request.name` is `Some`, returns [`CommandError::UnknownVariable`] if
    /// absent, or an empty list if present with the opposite [`Visibility`].
    pub fn show_environment(&self, request: ShowRequest<'_>) -> CommandOutcome {
        match request.target {
            ResolvedTarget::TargetError { message } => {
                return CommandOutcome::err(
                    CommandError::TargetFailed {
                        message: c_string_prefix(message).to_vec(),
                    },
                    None,
                );
            }
            ResolvedTarget::MissingSession { text: Some(text) } => {
                return CommandOutcome::err(
                    CommandError::NoSuchSession {
                        target: c_string_prefix(text).to_vec(),
                    },
                    None,
                );
            }
            ResolvedTarget::Session { .. } | ResolvedTarget::MissingSession { text: None } => {}
        }
        let scope = match select_scope(request.scope, request.target) {
            Ok(scope) => scope,
            Err(error) => return CommandOutcome::err(error, None),
        };
        let env = match scope {
            ResolvedScope::Global => Some(&self.global),
            ResolvedScope::Session(key) => self.session(key),
        };
        if let Some(raw_name) = request.name {
            let name = c_string_prefix(raw_name);
            let Some(entry) = env.and_then(|table| table.find(name)) else {
                return CommandOutcome::err(
                    CommandError::UnknownVariable {
                        name: name.to_vec(),
                    },
                    None,
                );
            };
            let lines = render_visible(entry, request.visibility, request.format)
                .into_iter()
                .collect();
            return CommandOutcome::ok(lines);
        }
        let lines = match env {
            Some(table) => table
                .iter()
                .filter_map(|entry| render_visible(entry, request.visibility, request.format))
                .collect(),
            None => Vec::new(),
        };
        CommandOutcome::ok(lines)
    }

    fn global_set_would_change(
        &self,
        name: &[u8],
        value: Option<&[u8]>,
        visibility: Visibility,
        action: SetAction,
    ) -> bool {
        if validate_set_name(name).is_err() {
            return false;
        }
        let Ok(validated) = validate_set_action(action, value) else {
            return false;
        };
        match validated {
            ValidatedAction::Unset => self.global.find(name).is_some(),
            ValidatedAction::Clear => self
                .global
                .find(name)
                .is_none_or(|entry| entry.value.is_some()),
            ValidatedAction::Set(val) => self
                .global
                .find(name)
                .is_none_or(|entry| entry.value != Some(val) || entry.visibility != visibility),
        }
    }

    fn apply_set(
        &mut self,
        scope: ResolvedScope,
        name: &[u8],
        value: Option<&[u8]>,
        visibility: Visibility,
        action: SetAction,
    ) -> CommandOutcome {
        let validated = match validate_set_action(action, value) {
            Ok(validated) => validated,
            Err(error) => return CommandOutcome::err(error, None),
        };
        match validated {
            ValidatedAction::Unset => {
                match scope {
                    ResolvedScope::Global => {
                        let _ = self.global.unset(name);
                    }
                    ResolvedScope::Session(key) => {
                        if let Some(env) = self.session_mut(key) {
                            let _ = env.unset(name);
                        }
                    }
                }
                CommandOutcome::ok(Vec::new())
            }
            ValidatedAction::Clear => {
                let result = self.mutate_scope(scope, |env| env.clear(name));
                finish_mutation(result)
            }
            ValidatedAction::Set(val) => {
                let result = self.mutate_scope(scope, |env| env.set(name, val, visibility));
                finish_mutation(result)
            }
        }
    }

    fn mutate_scope(
        &mut self,
        scope: ResolvedScope,
        mutate: impl FnOnce(&mut Environment) -> Result<(), LimitError>,
    ) -> Result<(), LimitError> {
        match scope {
            ResolvedScope::Global => mutate(&mut self.global),
            ResolvedScope::Session(key) => match self.search_session(key) {
                Ok(index) => mutate(&mut self.sessions[index].1),
                Err(insert_index) => {
                    let count =
                        u32::try_from(self.sessions.len()).expect("session count fits in u32");
                    if count >= self.limits.sessions {
                        return Err(LimitError {
                            kind: LimitKind::Sessions,
                            max: self.limits.sessions,
                        });
                    }
                    let mut env =
                        Environment::try_new(self.limits).expect("store limits already validated");
                    mutate(&mut env)?;
                    self.sessions.insert(insert_index, (key, env));
                    Ok(())
                }
            },
        }
    }

    fn search_session(&self, key: SessionKey) -> Result<usize, usize> {
        self.sessions
            .binary_search_by(|(existing, _)| existing.cmp(&key))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResolvedScope {
    Global,
    Session(SessionKey),
}

fn select_scope(
    choice: ScopeChoice,
    target: ResolvedTarget<'_>,
) -> Result<ResolvedScope, CommandError> {
    match choice {
        ScopeChoice::Global => Ok(ResolvedScope::Global),
        ScopeChoice::Session => match target {
            ResolvedTarget::Session { session, .. } => Ok(ResolvedScope::Session(session)),
            ResolvedTarget::MissingSession { text: Some(text) } => {
                Err(CommandError::NoSuchSession {
                    target: c_string_prefix(text).to_vec(),
                })
            }
            ResolvedTarget::MissingSession { text: None } => Err(CommandError::NoCurrentSession),
            ResolvedTarget::TargetError { message } => Err(CommandError::TargetFailed {
                message: c_string_prefix(message).to_vec(),
            }),
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValidatedAction<'a> {
    Unset,
    Clear,
    Set(&'a [u8]),
}

fn validate_set_name(name: &[u8]) -> Result<(), CommandError> {
    if name.is_empty() {
        return Err(CommandError::EmptyVariableName);
    }
    if name.contains(&b'=') {
        return Err(CommandError::NameContainsEquals);
    }
    Ok(())
}

fn validate_set_action(
    action: SetAction,
    value: Option<&[u8]>,
) -> Result<ValidatedAction<'_>, CommandError> {
    match action {
        SetAction::Unset => {
            if value.is_some() {
                return Err(CommandError::ValueWithUnset);
            }
            Ok(ValidatedAction::Unset)
        }
        SetAction::Clear => {
            if value.is_some() {
                return Err(CommandError::ValueWithRemove);
            }
            Ok(ValidatedAction::Clear)
        }
        SetAction::Set => match value {
            Some(val) => Ok(ValidatedAction::Set(val)),
            None => Err(CommandError::NoValueSpecified),
        },
    }
}

fn finish_mutation(result: Result<(), LimitError>) -> CommandOutcome {
    match result {
        Ok(()) => CommandOutcome::ok(Vec::new()),
        Err(error) => CommandOutcome::err(CommandError::Limit(error), Some(error.difference())),
    }
}

fn render_visible(entry: Entry<'_>, visibility: Visibility, format: ShowFormat) -> Option<Vec<u8>> {
    if entry.visibility != visibility {
        return None;
    }
    Some(render_entry(entry.name, entry.value, format))
}

fn render_entry(name: &[u8], value: Option<&[u8]>, format: ShowFormat) -> Vec<u8> {
    match (format, value) {
        (ShowFormat::Plain, Some(val)) => {
            let mut out = Vec::with_capacity(name.len() + 1 + val.len());
            out.extend_from_slice(name);
            out.push(b'=');
            out.extend_from_slice(val);
            out
        }
        (ShowFormat::Plain, None) => {
            let mut out = Vec::with_capacity(1 + name.len());
            out.push(b'-');
            out.extend_from_slice(name);
            out
        }
        (ShowFormat::Shell, Some(val)) => {
            let escaped = shell_escape(val);
            let mut out = Vec::with_capacity(name.len() * 2 + escaped.len() + 13);
            out.extend_from_slice(name);
            out.extend_from_slice(b"=\"");
            out.extend_from_slice(&escaped);
            out.extend_from_slice(b"\"; export ");
            out.extend_from_slice(name);
            out.push(b';');
            out
        }
        (ShowFormat::Shell, None) => {
            let mut out = Vec::with_capacity(7 + name.len());
            out.extend_from_slice(b"unset ");
            out.extend_from_slice(name);
            out.push(b';');
            out
        }
    }
}

fn shell_escape(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    for &byte in value {
        if matches!(byte, b'$' | b'`' | b'"' | b'\\') {
            out.push(b'\\');
        }
        out.push(byte);
    }
    out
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
            sessions: 8,
            variables: 32,
            name_bytes: 64,
            value_bytes: 128,
            total_bytes: 512,
        }
    }

    #[test]
    fn setenv_g_target_failure_writes_nothing_and_reports_fix() {
        let mut store = Store::try_new(test_limits()).unwrap();
        let existing = store.set_environment(SetRequest {
            name: b"KEEP",
            value: Some(b"old"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Visible,
            action: SetAction::Set,
        });
        assert_eq!(existing.result, Ok(Vec::new()));
        assert_eq!(existing.difference, None);

        let failed_new = store.set_environment(SetRequest {
            name: b"X",
            value: Some(b"1"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::TargetError {
                message: b"no current client",
            },
            visibility: Visibility::Visible,
            action: SetAction::Set,
        });
        assert_eq!(
            failed_new.result,
            Err(CommandError::TargetFailed {
                message: b"no current client".to_vec(),
            })
        );
        assert_eq!(
            failed_new.difference,
            Some(Difference::SetenvTargetFailureAborts)
        );
        assert_eq!(
            failed_new.difference.unwrap().quirk_id(),
            "env.setenv-g-at-writes-and-fails"
        );

        let show_x = store.show_environment(ShowRequest {
            name: Some(b"X"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Visible,
            format: ShowFormat::Plain,
        });
        assert_eq!(
            show_x.result,
            Err(CommandError::UnknownVariable {
                name: b"X".to_vec()
            })
        );

        let failed_overwrite = store.set_environment(SetRequest {
            name: b"KEEP",
            value: Some(b"new"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::TargetError {
                message: b"no current client",
            },
            visibility: Visibility::Visible,
            action: SetAction::Set,
        });
        assert_eq!(
            failed_overwrite.difference,
            Some(Difference::SetenvTargetFailureAborts)
        );
        assert_eq!(
            store.global().find(b"KEEP"),
            Some(Entry {
                name: b"KEEP",
                value: Some(b"old"),
                visibility: Visibility::Visible,
            })
        );
    }

    #[test]
    fn kept_quirks_target_and_shell_escaping() {
        let mut store = Store::try_new(test_limits()).unwrap();
        let s0 = SessionKey::new(0);
        store.add_session(s0).unwrap();

        let set_missing_t = store.set_environment(SetRequest {
            name: b"A",
            value: Some(b"a\"b$c`d\\e"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession {
                text: Some(b"missing"),
            },
            visibility: Visibility::Visible,
            action: SetAction::Set,
        });
        assert_eq!(set_missing_t.result, Ok(Vec::new()));
        assert_eq!(set_missing_t.difference, None);

        let show_missing_t = store.show_environment(ShowRequest {
            name: Some(b"A"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession {
                text: Some(b"missing"),
            },
            visibility: Visibility::Visible,
            format: ShowFormat::Plain,
        });
        assert_eq!(
            show_missing_t.result,
            Err(CommandError::NoSuchSession {
                target: b"missing".to_vec(),
            })
        );

        let show_shell = store.show_environment(ShowRequest {
            name: Some(b"A"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Visible,
            format: ShowFormat::Shell,
        });
        assert_eq!(
            show_shell.result,
            Ok(vec![b"A=\"a\\\"b\\$c\\`d\\\\e\"; export A;".to_vec()])
        );

        let mut client_env = Environment::try_new(test_limits()).unwrap();
        client_env
            .set(b"DISPLAY", b":0", Visibility::Visible)
            .unwrap();
        store
            .session_mut(s0)
            .unwrap()
            .update(&[b"DISPLAY", b"NO_SUCH_*"], &client_env, |pat, name| {
                pat == name
            })
            .unwrap();
        assert_eq!(
            store.session(s0).unwrap().find(b"NO_SUCH_*"),
            Some(Entry {
                name: b"NO_SUCH_*",
                value: None,
                visibility: Visibility::Visible,
            })
        );
        store.session_mut(s0).unwrap().clear(b"A").unwrap();
        assert_eq!(store.format_lookup(Some(s0), b"A"), None);
        assert_eq!(
            store.format_lookup(None, b"A"),
            Some(b"a\"b$c`d\\e".as_slice())
        );
    }

    #[test]
    fn kept_quirks_hidden_clear_and_wrong_visibility() {
        let mut store = Store::try_new(test_limits()).unwrap();
        let cleared_new = store.set_environment(SetRequest {
            name: b"NEW_RM",
            value: None,
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Hidden,
            action: SetAction::Clear,
        });
        assert_eq!(cleared_new.result, Ok(Vec::new()));
        let set_hid = store.set_environment(SetRequest {
            name: b"HID",
            value: Some(b"1"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Hidden,
            action: SetAction::Set,
        });
        assert_eq!(set_hid.result, Ok(Vec::new()));
        let cleared_hid = store.set_environment(SetRequest {
            name: b"HID",
            value: None,
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Visible,
            action: SetAction::Clear,
        });
        assert_eq!(cleared_hid.result, Ok(Vec::new()));

        let show_new_rm = store.show_environment(ShowRequest {
            name: Some(b"NEW_RM"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Visible,
            format: ShowFormat::Plain,
        });
        assert_eq!(show_new_rm.result, Ok(vec![b"-NEW_RM".to_vec()]));

        let show_hid_wrong_vis = store.show_environment(ShowRequest {
            name: Some(b"HID"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Visible,
            format: ShowFormat::Plain,
        });
        assert_eq!(show_hid_wrong_vis.result, Ok(Vec::new()));

        let show_hid = store.show_environment(ShowRequest {
            name: Some(b"HID"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Hidden,
            format: ShowFormat::Shell,
        });
        assert_eq!(show_hid.result, Ok(vec![b"unset HID;".to_vec()]));
    }

    #[test]
    fn enforces_limits_without_partial_mutation_and_compacts_dead_bytes() {
        let limits = Limits {
            sessions: 1,
            variables: 2,
            name_bytes: 4,
            value_bytes: 6,
            total_bytes: 12,
        };
        let mut store = Store::try_new(limits).unwrap();
        store.add_session(SessionKey::new(0)).unwrap();
        assert_eq!(
            store.add_session(SessionKey::new(1)),
            Err(LimitError {
                kind: LimitKind::Sessions,
                max: 1,
            })
        );

        let env = store.global_mut();
        assert_eq!(
            env.set(b"12345", b"x", Visibility::Visible),
            Err(LimitError {
                kind: LimitKind::NameBytes,
                max: 4,
            })
        );
        assert_eq!(
            env.set(b"A", b"1234567", Visibility::Visible),
            Err(LimitError {
                kind: LimitKind::ValueBytes,
                max: 6,
            })
        );

        env.set(b"AA", b"1234", Visibility::Visible).unwrap();
        for _ in 0..10 {
            env.set(b"AA", b"5678", Visibility::Visible).unwrap();
        }
        assert_eq!(env.live_bytes(), 6);
        assert!(env.bytes.len() <= 12);

        env.set(b"BB", b"9012", Visibility::Visible).unwrap();
        assert_eq!(
            env.set(b"CC", b"x", Visibility::Visible),
            Err(LimitError {
                kind: LimitKind::Variables,
                max: 2,
            })
        );
        assert_eq!(env.live_bytes(), 12);
        assert_eq!(
            env.set(b"BB", b"12345", Visibility::Visible),
            Err(LimitError {
                kind: LimitKind::TotalBytes,
                max: 12,
            })
        );
        assert_eq!(env.find(b"BB").unwrap().value, Some(b"9012".as_slice()));
        assert_eq!(env.find(b"AA").unwrap().value, Some(b"5678".as_slice()));
    }

    fn session_set<'a>(
        session: SessionKey,
        name: &'a [u8],
        value: Option<&'a [u8]>,
        action: SetAction,
    ) -> SetRequest<'a> {
        SetRequest {
            name,
            value,
            scope: ScopeChoice::Session,
            target: ResolvedTarget::Session {
                session,
                text: None,
            },
            visibility: Visibility::Visible,
            action,
        }
    }

    fn global_target_err<'a>(
        name: &'a [u8],
        value: Option<&'a [u8]>,
        visibility: Visibility,
        action: SetAction,
    ) -> SetRequest<'a> {
        SetRequest {
            name,
            value,
            scope: ScopeChoice::Global,
            target: ResolvedTarget::TargetError {
                message: b"no current client",
            },
            visibility,
            action,
        }
    }

    #[test]
    fn setenv_g_target_failure_reports_fix_only_when_global_would_change() {
        let mut store = Store::try_new(test_limits()).unwrap();
        store
            .global_mut()
            .set(b"X", b"1", Visibility::Visible)
            .unwrap();
        store.global_mut().clear(b"TOMB").unwrap();

        let vis = Visibility::Visible;
        let fix = Some(Difference::SetenvTargetFailureAborts);
        let cases = [
            (
                global_target_err(b"X", Some(b"1"), vis, SetAction::Unset),
                None,
            ),
            (
                global_target_err(b"X", Some(b"1"), vis, SetAction::Clear),
                None,
            ),
            (global_target_err(b"X", None, vis, SetAction::Set), None),
            (
                global_target_err(b"", Some(b"1"), vis, SetAction::Set),
                None,
            ),
            (
                global_target_err(b"A=B", Some(b"1"), vis, SetAction::Set),
                None,
            ),
            (
                global_target_err(b"MISSING", None, vis, SetAction::Unset),
                None,
            ),
            (
                global_target_err(b"TOMB", None, vis, SetAction::Clear),
                None,
            ),
            (
                global_target_err(b"X", Some(b"1"), vis, SetAction::Set),
                None,
            ),
            (global_target_err(b"X", None, vis, SetAction::Unset), fix),
            (global_target_err(b"X", None, vis, SetAction::Clear), fix),
            (
                global_target_err(b"X", Some(b"1"), Visibility::Hidden, SetAction::Set),
                fix,
            ),
        ];

        for (request, expected_diff) in cases {
            let outcome = store.set_environment(request);
            assert_eq!(
                outcome.result,
                Err(CommandError::TargetFailed {
                    message: b"no current client".to_vec(),
                })
            );
            assert_eq!(outcome.difference, expected_diff);
        }

        assert_eq!(
            store.global().find(b"X"),
            Some(Entry {
                name: b"X",
                value: Some(b"1"),
                visibility: vis,
            })
        );
    }

    #[test]
    fn failed_session_write_leaves_store_unchanged_and_reports_limit_ids() {
        let limits = Limits {
            sessions: 1,
            variables: 1,
            name_bytes: 4,
            value_bytes: 4,
            total_bytes: 6,
        };
        let mut store = Store::try_new(limits).unwrap();
        let s0 = SessionKey::new(0);
        let s1 = SessionKey::new(1);

        let over_value =
            store.set_environment(session_set(s0, b"X", Some(b"12345"), SetAction::Set));
        assert_eq!(
            over_value.result,
            Err(CommandError::Limit(LimitError {
                kind: LimitKind::ValueBytes,
                max: 4,
            }))
        );
        assert_eq!(
            over_value.difference.unwrap().quirk_id(),
            "limit.env.value-bytes"
        );
        assert!(!store.has_session(s0));
        assert_eq!(store.session(s0), None);

        let over_name = store.set_environment(session_set(s0, b"12345", None, SetAction::Clear));
        assert_eq!(
            over_name.difference.unwrap().quirk_id(),
            "limit.env.name-bytes"
        );
        assert!(!store.has_session(s0));

        let ok_s1 = store.set_environment(session_set(s1, b"AA", Some(b"1234"), SetAction::Set));
        assert_eq!(ok_s1.result, Ok(Vec::new()));
        assert_eq!(ok_s1.difference, None);

        let over_sessions =
            store.set_environment(session_set(s0, b"A", Some(b"1"), SetAction::Set));
        assert_eq!(
            over_sessions.difference.unwrap().quirk_id(),
            "limit.env.sessions"
        );

        let over_vars = store.set_environment(session_set(s1, b"B", Some(b"1"), SetAction::Set));
        assert_eq!(
            over_vars.difference.unwrap().quirk_id(),
            "limit.env.variables"
        );

        let over_total = store.set_environment(SetRequest {
            name: b"AAA",
            value: Some(b"1234"),
            scope: ScopeChoice::Global,
            target: ResolvedTarget::MissingSession { text: None },
            visibility: Visibility::Visible,
            action: SetAction::Set,
        });
        assert_eq!(
            over_total.difference.unwrap().quirk_id(),
            "limit.env.total-bytes"
        );
    }
}
