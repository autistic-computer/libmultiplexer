use std::{collections::BTreeMap, error::Error, fmt};

use crate::table::CommandKind;

/// Maximum byte length of a command string, one parsed word, or one command.
pub const COMMAND_BYTES_MAX: u32 = 65_536;
/// Maximum byte length of a config file passed to [`parse_file`] or
/// [`source_file`].
///
/// [`parse_file`]: crate::parse_file
/// [`source_file`]: crate::source_file
pub const FILE_BYTES_MAX: u32 = 1_048_576;
/// Maximum total expanded word bytes across one parse and its aliases.
pub const TOTAL_BYTES_MAX: u32 = 1_048_576;
/// Maximum nesting depth of `{ ... }` command blocks.
pub const BLOCK_DEPTH_MAX: u32 = 64;
/// Maximum nesting depth of `%if` / `%endif` conditional blocks.
pub const CONDITION_DEPTH_MAX: u32 = 64;
/// Maximum nesting depth of `#{...}` formats in `%if` and `%elif` tests.
pub const FORMAT_DEPTH_MAX: u32 = 100;
/// Maximum alias expansion depth (aliases do not expand inside aliases).
pub const ALIAS_DEPTH_MAX: u32 = 1;
/// Maximum total commands produced by one parse, nested blocks included.
pub const COMMANDS_MAX: u32 = 65_536;
/// Maximum number of variables stored in a [`ParseEnv`].
pub const ENV_VARS_MAX: u32 = 4_096;
/// Maximum byte length of a variable name in [`ParseEnv`].
pub const ENV_NAME_BYTES_MAX: u32 = 4_096;
/// Maximum byte length of a variable value in [`ParseEnv`].
pub const ENV_VALUE_BYTES_MAX: u32 = 131_072;
/// Maximum combined name and value bytes across all entries in [`ParseEnv`].
pub const ENV_TOTAL_BYTES_MAX: u32 = 2_097_152;
/// Maximum byte length of a `NAME=value` assignment payload during parsing.
pub const ENVIRON_ASSIGN_BYTES_MAX: u32 = 16_384;
/// Maximum byte length of a variable name in `$NAME` or `${NAME}`.
pub const VAR_NAME_BYTES_MAX: u32 = 1_022;
/// Maximum byte length of a user name in `~user`.
pub const USER_NAME_BYTES_MAX: u32 = 1_022;

const _: () = assert!(COMMAND_BYTES_MAX > ENVIRON_ASSIGN_BYTES_MAX);
const _: () = assert!(FILE_BYTES_MAX >= COMMAND_BYTES_MAX);
const _: () = assert!(TOTAL_BYTES_MAX >= COMMAND_BYTES_MAX);
const _: () = assert!(ALIAS_DEPTH_MAX >= 1);
const _: () = assert!(ENV_NAME_BYTES_MAX <= ENV_TOTAL_BYTES_MAX);
const _: () = assert!(ENV_VALUE_BYTES_MAX <= ENV_TOTAL_BYTES_MAX);

/// A deliberate fix for a tmux C parser bug.
///
/// Reported in [`ParseFixes`] only when the input actually produced a
/// different outcome from tmux.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParseFix {
    /// Keeps NUL bytes in words instead of truncating at the first zero byte.
    EscapedNulTruncates,
    /// Treats byte `0xff` as ordinary data instead of end-of-file.
    ByteFfAsEof,
    /// Rejects `\U` code points above `U+10FFFF` instead of encoding them.
    UnicodeAboveMax,
    /// Does not let a NUL byte terminate a `%` directive keyword in a file.
    NulEndsPercentKeyword,
    /// Does not let a NUL after `#` in a multiline quote stop comment removal.
    NulProtectsQuotedHash,
}

impl ParseFix {
    const ALL: [Self; 5] = [
        Self::EscapedNulTruncates,
        Self::ByteFfAsEof,
        Self::UnicodeAboveMax,
        Self::NulEndsPercentKeyword,
        Self::NulProtectsQuotedHash,
    ];

    const fn bit(self) -> u8 {
        match self {
            Self::EscapedNulTruncates => 1 << 0,
            Self::ByteFfAsEof => 1 << 1,
            Self::UnicodeAboveMax => 1 << 2,
            Self::NulEndsPercentKeyword => 1 << 3,
            Self::NulProtectsQuotedHash => 1 << 4,
        }
    }

    /// Returns the stable identifier for this fix (for example
    /// `"parse.byte-ff-as-eof"`).
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::EscapedNulTruncates => "parse.escaped-nul-truncates",
            Self::ByteFfAsEof => "parse.byte-ff-as-eof",
            Self::UnicodeAboveMax => "parse.unicode-above-max",
            Self::NulEndsPercentKeyword => "parse.nul-ends-percent-keyword",
            Self::NulProtectsQuotedHash => "parse.nul-protects-quoted-hash",
        }
    }
}

/// Bitset of [`ParseFix`] differences observed during a parse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ParseFixes(u8);

impl ParseFixes {
    /// An empty set of fixes.
    pub const EMPTY: Self = Self(0);

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, fix: ParseFix) -> bool {
        (self.0 & fix.bit()) != 0
    }

    pub const fn record(&mut self, fix: ParseFix) {
        self.0 |= fix.bit();
    }

    pub const fn remove(&mut self, fix: ParseFix) {
        self.0 &= !fix.bit();
    }

    /// Unions all fixes from `other` into `self`.
    pub const fn merge(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Iterates over recorded fixes in [`ParseFix`] declaration order.
    pub fn iter(self) -> impl Iterator<Item = ParseFix> {
        ParseFix::ALL
            .into_iter()
            .filter(move |&fix| self.contains(fix))
    }
}

/// Which parser cap was exceeded in a [`ParseLimitError`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParseLimit {
    /// Words in one command, capped at [`ARGUMENTS_MAX`].
    ///
    /// [`ARGUMENTS_MAX`]: crate::ARGUMENTS_MAX
    Arguments,
    /// Bytes of one command or command string, capped at [`COMMAND_BYTES_MAX`]
    /// (or [`COMMAND_ARGUMENT_BYTES_MAX`] in [`parse_command`]).
    ///
    /// [`COMMAND_ARGUMENT_BYTES_MAX`]: crate::COMMAND_ARGUMENT_BYTES_MAX
    /// [`parse_command`]: crate::parse_command
    CommandBytes,
    /// Total expanded word bytes across a parse, capped at [`TOTAL_BYTES_MAX`].
    InputBytes,
    /// Bytes of a config file input, capped at [`FILE_BYTES_MAX`].
    FileBytes,
    /// Total commands produced by one parse, capped at [`COMMANDS_MAX`].
    Commands,
    /// Variables stored in [`ParseEnv`], capped at [`ENV_VARS_MAX`].
    EnvVars,
    /// Nesting depth of `{ ... }` blocks, capped at [`BLOCK_DEPTH_MAX`].
    BlockDepth,
    /// Nesting depth of `%if` blocks, capped at [`CONDITION_DEPTH_MAX`].
    ConditionDepth,
    /// Nesting depth of `#{...}` in `%if` tests, capped at
    /// [`FORMAT_DEPTH_MAX`].
    FormatDepth,
}

impl ParseLimit {
    /// Returns the stable identifier for this limit (for example
    /// `"limit.parse.arguments"`).
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::Arguments => "limit.parse.arguments",
            Self::CommandBytes => "limit.parse.command-bytes",
            Self::InputBytes => "limit.parse.input-bytes",
            Self::FileBytes => "limit.parse.file-bytes",
            Self::Commands => "limit.parse.commands",
            Self::EnvVars => "limit.parse.env-vars",
            Self::BlockDepth => "limit.parse.block-depth",
            Self::ConditionDepth => "limit.parse.condition-depth",
            Self::FormatDepth => "limit.parse.format-depth",
        }
    }

    /// Returns the default cap for this limit.
    pub const fn max(self) -> u32 {
        match self {
            Self::Arguments => 1_024,
            Self::CommandBytes => COMMAND_BYTES_MAX,
            Self::InputBytes => TOTAL_BYTES_MAX,
            Self::FileBytes => FILE_BYTES_MAX,
            Self::Commands => COMMANDS_MAX,
            Self::EnvVars => ENV_VARS_MAX,
            Self::BlockDepth => BLOCK_DEPTH_MAX,
            Self::ConditionDepth => CONDITION_DEPTH_MAX,
            Self::FormatDepth => FORMAT_DEPTH_MAX,
        }
    }
}

/// Limit metadata attached to a [`Diagnostic`] or [`ParseError`] when a parser
/// cap is exceeded.
///
/// [`ParseError`]: crate::ParseError
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParseLimitError {
    pub kind: ParseLimit,
    /// The enforced cap, which may differ from [`ParseLimit::max`] (for
    /// example [`parse_command`] uses [`COMMAND_ARGUMENT_BYTES_MAX`]).
    ///
    /// [`parse_command`]: crate::parse_command
    /// [`COMMAND_ARGUMENT_BYTES_MAX`]: crate::COMMAND_ARGUMENT_BYTES_MAX
    pub max: u32,
}

impl ParseLimitError {
    pub const fn new(kind: ParseLimit) -> Self {
        Self {
            kind,
            max: kind.max(),
        }
    }

    /// Creates an error with an explicit cap `max` instead of `kind.max()`.
    pub const fn with_max(kind: ParseLimit, max: u32) -> Self {
        Self { kind, max }
    }

    /// Returns the stable identifier for `self.kind`.
    pub const fn quirk_id(self) -> &'static str {
        self.kind.quirk_id()
    }

    /// Formats the error message as bytes.
    pub fn to_bytes(self) -> Vec<u8> {
        self.to_string().into_bytes()
    }
}

impl fmt::Display for ParseLimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            ParseLimit::Arguments => write!(f, "too many arguments (max {})", self.max),
            ParseLimit::CommandBytes => f.write_str("command is too long"),
            ParseLimit::InputBytes => f.write_str("input exceeds byte limit"),
            ParseLimit::FileBytes => f.write_str("file is too large"),
            ParseLimit::Commands => f.write_str("too many commands"),
            ParseLimit::EnvVars => write!(f, "too many environment variables (max {})", self.max),
            ParseLimit::BlockDepth => f.write_str("block nesting limit exceeded"),
            ParseLimit::ConditionDepth => f.write_str("conditional nesting limit exceeded"),
            ParseLimit::FormatDepth => f.write_str("format nesting limit exceeded"),
        }
    }
}

impl Error for ParseLimitError {}

/// Visibility of a variable in [`ParseEnv`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvVisibility {
    /// Set by a regular `NAME=value` assignment.
    Public,
    /// Set by `%hidden NAME=value` (not exported to spawned processes).
    Hidden,
}

/// Which [`ParseEnv`] cap a call to [`ParseEnv::put`] exceeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EnvLimitKind {
    /// Variable count exceeded [`ENV_VARS_MAX`].
    Variables,
    /// Name length exceeded [`ENV_NAME_BYTES_MAX`].
    NameBytes,
    /// Value length exceeded [`ENV_VALUE_BYTES_MAX`].
    ValueBytes,
    /// Combined name and value bytes exceeded [`ENV_TOTAL_BYTES_MAX`].
    TotalBytes,
}

/// Error returned by [`ParseEnv::put`] when a size or count cap would be
/// exceeded.
///
/// The [`ParseEnv`] is left untouched when this error is returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EnvLimitError {
    pub kind: EnvLimitKind,
    pub max: u32,
}

impl fmt::Display for EnvLimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            EnvLimitKind::Variables => {
                write!(f, "too many environment variables (max {})", self.max)
            }
            EnvLimitKind::NameBytes => {
                write!(
                    f,
                    "environment variable name is too long (max {})",
                    self.max
                )
            }
            EnvLimitKind::ValueBytes => {
                write!(
                    f,
                    "environment variable value is too long (max {})",
                    self.max
                )
            }
            EnvLimitKind::TotalBytes => {
                write!(f, "environment exceeds byte limit (max {})", self.max)
            }
        }
    }
}

impl Error for EnvLimitError {}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EnvEntry {
    value: Vec<u8>,
    visibility: EnvVisibility,
}

/// Bounded environment table used for `$VAR`, `~`, and config assignments.
///
/// Names and values are raw bytes stored in ascending byte order of the name.
/// Bounded by [`ENV_VARS_MAX`], [`ENV_NAME_BYTES_MAX`],
/// [`ENV_VALUE_BYTES_MAX`], and [`ENV_TOTAL_BYTES_MAX`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParseEnv {
    entries: BTreeMap<Vec<u8>, EnvEntry>,
    total_bytes: u32,
}

impl ParseEnv {
    pub const fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            total_bytes: 0,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the combined byte length of all stored names and values.
    pub const fn total_bytes(&self) -> u32 {
        self.total_bytes
    }

    /// Returns the value of `name`, whether public or hidden.
    pub fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.entries.get(name).map(|entry| entry.value.as_slice())
    }

    /// Returns the value and [`EnvVisibility`] of `name`.
    pub fn get_entry(&self, name: &[u8]) -> Option<(&[u8], EnvVisibility)> {
        self.entries
            .get(name)
            .map(|entry| (entry.value.as_slice(), entry.visibility))
    }

    /// Iterates over `(name, value, visibility)` in ascending byte order.
    pub fn iter(&self) -> impl Iterator<Item = (&[u8], &[u8], EnvVisibility)> {
        self.entries
            .iter()
            .map(|(name, entry)| (name.as_slice(), entry.value.as_slice(), entry.visibility))
    }

    /// Inserts or replaces `name` with `value` and `visibility`.
    ///
    /// Replacing an existing entry updates its visibility too (so a later
    /// `NAME=val` turns a `%hidden` variable back to [`EnvVisibility::Public`])
    /// and adjusts `total_bytes` by the change in value length.
    ///
    /// ```
    /// use multiplexer_lang::{EnvVisibility, ParseEnv};
    ///
    /// let mut env = ParseEnv::new();
    /// env.put(b"FOO".to_vec(), b"bar".to_vec(), EnvVisibility::Hidden)?;
    /// assert_eq!(
    ///     env.get_entry(b"FOO"),
    ///     Some((b"bar".as_slice(), EnvVisibility::Hidden)),
    /// );
    /// assert_eq!(env.total_bytes(), 6);
    /// # Ok::<(), multiplexer_lang::EnvLimitError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`EnvLimitError`] and leaves `self` untouched if inserting or
    /// resizing would exceed [`ENV_NAME_BYTES_MAX`], [`ENV_VALUE_BYTES_MAX`],
    /// [`ENV_VARS_MAX`], or [`ENV_TOTAL_BYTES_MAX`].
    pub fn put(
        &mut self,
        name: Vec<u8>,
        value: Vec<u8>,
        visibility: EnvVisibility,
    ) -> Result<(), EnvLimitError> {
        let name_len = u32::try_from(name.len())
            .ok()
            .filter(|&len| len <= ENV_NAME_BYTES_MAX)
            .ok_or(EnvLimitError {
                kind: EnvLimitKind::NameBytes,
                max: ENV_NAME_BYTES_MAX,
            })?;
        let value_len = u32::try_from(value.len())
            .ok()
            .filter(|&len| len <= ENV_VALUE_BYTES_MAX)
            .ok_or(EnvLimitError {
                kind: EnvLimitKind::ValueBytes,
                max: ENV_VALUE_BYTES_MAX,
            })?;
        if let Some(existing) = self.entries.get_mut(&name) {
            let old_len =
                u32::try_from(existing.value.len()).expect("stored env value length fits in u32");
            let base = self
                .total_bytes
                .checked_sub(old_len)
                .expect("total_bytes accounts for stored env value");
            let next_total = base
                .checked_add(value_len)
                .filter(|&total| total <= ENV_TOTAL_BYTES_MAX)
                .ok_or(EnvLimitError {
                    kind: EnvLimitKind::TotalBytes,
                    max: ENV_TOTAL_BYTES_MAX,
                })?;
            existing.value = value;
            existing.visibility = visibility;
            self.total_bytes = next_total;
            return Ok(());
        }
        if self.entries.len() >= ENV_VARS_MAX as usize {
            return Err(EnvLimitError {
                kind: EnvLimitKind::Variables,
                max: ENV_VARS_MAX,
            });
        }
        let next_total = name_len
            .checked_add(value_len)
            .and_then(|added| self.total_bytes.checked_add(added))
            .filter(|&total| total <= ENV_TOTAL_BYTES_MAX)
            .ok_or(EnvLimitError {
                kind: EnvLimitKind::TotalBytes,
                max: ENV_TOTAL_BYTES_MAX,
            })?;
        self.entries.insert(name, EnvEntry { value, visibility });
        self.total_bytes = next_total;
        Ok(())
    }

    /// Returns the names of all [`EnvVisibility::Hidden`] entries in sorted
    /// byte order.
    pub fn hidden_names(&self) -> Vec<Vec<u8>> {
        self.entries
            .iter()
            .filter(|(_, entry)| entry.visibility == EnvVisibility::Hidden)
            .map(|(name, _)| name.clone())
            .collect()
    }
}

/// A `(user, path)` entry for `~user` expansion in [`ParseContext`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserHome {
    pub user: Vec<u8>,
    pub path: Vec<u8>,
}

/// One entry of tmux's `command-alias` option: `name` expands to `value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandAlias {
    pub name: Vec<u8>,
    pub value: Vec<u8>,
}

impl CommandAlias {
    /// Splits a `name=value` alias definition at the first `=`.
    ///
    /// Returns `None` if `raw` contains no `=`.
    ///
    /// ```
    /// use multiplexer_lang::CommandAlias;
    ///
    /// let alias = CommandAlias::from_definition(b"sp=split-window").unwrap();
    /// assert_eq!(alias.name, b"sp");
    /// assert_eq!(alias.value, b"split-window");
    /// assert_eq!(CommandAlias::from_definition(b"no-equals"), None);
    /// ```
    pub fn from_definition(raw: &[u8]) -> Option<Self> {
        let pos = raw.iter().position(|&byte| byte == b'=')?;
        Some(Self {
            name: raw[..pos].to_vec(),
            value: raw[pos + 1..].to_vec(),
        })
    }
}

/// Host-supplied lookups consulted during parsing.
///
/// Because this crate does no I/O, you pass home paths, `command-alias`
/// definitions, and `%if` / `%elif` format expansion here. Because `expand`
/// borrows a plain `dyn Fn`, `ParseContext` is neither `Send` nor `Sync`.
#[derive(Default)]
pub struct ParseContext<'src> {
    /// Fallback home directory for bare `~` when `HOME` in [`ParseEnv`] is
    /// unset or empty.
    pub home: Option<&'src [u8]>,
    /// Lookup table for `~user` expansion; the first matching user wins.
    pub user_homes: &'src [UserHome],
    /// User `command-alias` entries; first match wins, expanded at most
    /// [`ALIAS_DEPTH_MAX`] level deep.
    pub aliases: &'src [CommandAlias],
    /// Expands `%if` and `%elif` test expressions (such as `#{...}` formats).
    ///
    /// When `None`, the raw test bytes are evaluated directly: non-empty and
    /// not equal to `b"0"` is true.
    pub expand: Option<&'src dyn Fn(&[u8]) -> Vec<u8>>,
}

impl ParseContext<'_> {
    /// Returns an empty context with no home paths, aliases, or expander.
    pub const fn empty() -> Self {
        Self {
            home: None,
            user_homes: &[],
            aliases: &[],
            expand: None,
        }
    }

    pub(crate) fn alias_for(&self, name: &[u8]) -> Option<&[u8]> {
        self.aliases
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.value.as_slice())
    }
}

/// One parsed flag on a [`Command`].
///
/// Unlike [`FlagEntry`] from [`parse_command`], flags on [`Command`] are kept
/// sorted by ascending `flag` byte.
///
/// [`FlagEntry`]: crate::FlagEntry
/// [`parse_command`]: crate::parse_command
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandFlag {
    /// ASCII flag byte without the leading `-` (for example `b't'`).
    pub flag: u8,
    pub count: u32,
    /// `true` when an optional-value flag first appeared with no value.
    ///
    /// Matches tmux's `ARGS_ENTRY_OPTIONAL_VALUE`: [`print_command`] prints
    /// it without a value and appends `--` if it is the last valued flag.
    ///
    /// [`print_command`]: crate::print_command
    pub missing_first: bool,
    /// Values supplied for the flag in order; empty for bare flags.
    pub values: Vec<Vec<u8>>,
}

/// One positional argument of a [`Command`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandValue {
    /// A plain string argument in raw bytes.
    Text(Vec<u8>),
    /// A `{ ... }` nested command list.
    Block(Vec<Command>),
}

/// One parsed tmux command with its source location, group, flags, and
/// positionals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub kind: CommandKind,
    /// Source file name for commands from [`parse_file`] or
    /// [`parse_string_at`].
    ///
    /// [`parse_file`]: crate::parse_file
    /// [`parse_string_at`]: crate::parse_string_at
    pub file: Option<Vec<u8>>,
    /// Source line number (1-based for files, 0 for [`parse_string`] and
    /// [`parse_arguments`]).
    ///
    /// [`parse_string`]: crate::parse_string
    /// [`parse_arguments`]: crate::parse_arguments
    pub line: u32,
    /// Command group id: commands on the same line share a group.
    ///
    /// [`print_list`] joins commands in the same group with ` ; ` and across
    /// groups with ` ;; `.
    ///
    /// [`print_list`]: crate::print_list
    pub group: u32,
    /// Parsed flags, sorted by ascending [`CommandFlag::flag`] byte.
    pub flags: Vec<CommandFlag>,
    pub positionals: Vec<CommandValue>,
}

impl Command {
    /// Returns the full command name in bytes.
    pub const fn name(&self) -> &'static [u8] {
        self.kind.entry().name
    }
}

/// Error returned when parsing a command string, argument vector, or file
/// fails.
///
/// `Display` writes `message` with lossy UTF-8 replacement, and
/// [`std::error::Error::source`] returns `limit` when a parser cap was hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Line number where the error occurred (`0` when no line applies).
    pub line: u32,
    /// tmux-formatted error text, prefixed with `<file>:<line>: ` when a file
    /// name was supplied.
    pub message: Vec<u8>,
    /// Limit metadata when the error came from a parser cap.
    pub limit: Option<ParseLimitError>,
}

impl Diagnostic {
    pub const fn limit(&self) -> Option<ParseLimitError> {
        self.limit
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.message))
    }
}

impl Error for Diagnostic {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.limit
            .as_ref()
            .map(|limit| limit as &(dyn Error + 'static))
    }
}

/// Outcome of parsing a command string, argument vector, or config file.
///
/// Returned by [`parse_string`], [`parse_string_at`], [`parse_arguments`],
/// [`parse_argument_values`], and [`parse_file`]. Carries the parsed commands
/// (or [`Diagnostic`]) together with any [`ParseFix`] differences from tmux
/// observed on the input.
///
/// [`parse_string`]: crate::parse_string
/// [`parse_string_at`]: crate::parse_string_at
/// [`parse_arguments`]: crate::parse_arguments
/// [`parse_argument_values`]: crate::parse_argument_values
/// [`parse_file`]: crate::parse_file
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseListOutcome {
    pub result: Result<Vec<Command>, Diagnostic>,
    pub fixes: ParseFixes,
}

/// Outcome of [`source_file`].
///
/// [`source_file`]: crate::source_file
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFileOutcome {
    /// Newline-terminated trace lines and any trailing error line, as raw
    /// bytes.
    pub output: Vec<u8>,
    pub fixes: ParseFixes,
    /// Set when [`source_file`] failed because a parser cap was exceeded.
    ///
    /// [`source_file`]: crate::source_file
    pub limit: Option<ParseLimitError>,
}

/// Outcome of [`parse_file_with_modes`].
///
/// [`parse_file_with_modes`]: crate::parse_file_with_modes
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceParseOutcome {
    pub result: Result<Vec<Command>, Diagnostic>,
    pub fixes: ParseFixes,
    /// Formatted `<file>:<line>: <commands>` lines collected under
    /// [`SourceVerboseMode::Trace`].
    pub verbose_lines: Vec<Vec<u8>>,
}

/// Whether [`parse_file_with_modes`] applies assignments to [`ParseEnv`].
///
/// [`parse_file_with_modes`]: crate::parse_file_with_modes
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceEnvMode {
    /// Writes `NAME=value` and `%hidden` assignments into [`ParseEnv`].
    Apply,
    /// Validates assignments without modifying [`ParseEnv`] (`source-file -n`).
    ParseOnly,
}

/// Whether [`parse_file_with_modes`] collects formatted trace lines.
///
/// [`parse_file_with_modes`]: crate::parse_file_with_modes
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceVerboseMode {
    /// Collects no trace lines.
    Quiet,
    /// Populates [`SourceParseOutcome::verbose_lines`] (`source-file -v`).
    Trace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EnvWriteMode {
    Apply,
    ParseOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupMode {
    PerLine,
    SingleGroup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AliasMode {
    Expand,
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VerboseMode {
    Quiet,
    Trace,
}

#[derive(Clone, Copy)]
pub(crate) struct RunConfig<'src> {
    pub(crate) file: Option<&'src [u8]>,
    pub(crate) first_line: u32,
    pub(crate) env_write: EnvWriteMode,
    pub(crate) group_mode: GroupMode,
    pub(crate) alias_mode: AliasMode,
    pub(crate) verbose: VerboseMode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RawArg {
    Text {
        bytes: Vec<u8>,
        fixes: ParseFixes,
        quoted_hash_prefix: Option<Vec<u8>>,
    },
    Block {
        commands: Vec<RawCommand>,
        fixes: ParseFixes,
    },
    ParsedBlock(Vec<Command>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawCommand {
    pub(crate) line: u32,
    pub(crate) args: Vec<RawArg>,
    pub(crate) fixes: ParseFixes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PercentNulKind {
    Number,
    Hidden,
    If,
    Elif,
    Else,
    Endif,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Newline,
    Semicolon,
    LBrace,
    RBrace,
    Word(Vec<u8>),
    Equals(Vec<u8>),
    Format(Vec<u8>),
    Hidden,
    If,
    Elif,
    Else,
    Endif,
    Error,
    Eof,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LexToken {
    pub(crate) token: Token,
    pub(crate) fixes: ParseFixes,
    pub(crate) structural_fixes: ParseFixes,
    pub(crate) comment_ff_eol: bool,
    pub(crate) quoted_hash_prefix: Option<Vec<u8>>,
    pub(crate) percent_nul: Option<PercentNulKind>,
}

impl LexToken {
    pub(crate) const fn plain(token: Token) -> Self {
        Self {
            token,
            fixes: ParseFixes::EMPTY,
            structural_fixes: ParseFixes::EMPTY,
            comment_ff_eol: false,
            quoted_hash_prefix: None,
            percent_nul: None,
        }
    }
}
