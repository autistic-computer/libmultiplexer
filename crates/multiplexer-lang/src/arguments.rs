use std::{error::Error, fmt};

use crate::{
    model::{ParseLimit, ParseLimitError, TOTAL_BYTES_MAX},
    table::{ArgsTemplate, CommandEntry, CommandKind, lookup_command},
};

/// Maximum number of words in one command, including the command name.
pub const ARGUMENTS_MAX: usize = 1_024;
/// Maximum total bytes across all arguments passed to [`parse_command`].
pub const COMMAND_ARGUMENT_BYTES_MAX: u32 = TOTAL_BYTES_MAX;

/// One flag collected by [`parse_command`].
///
/// Flags appear in the order they were first seen. A repeated flag increments
/// `count` and appends any new value to `values`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlagEntry {
    /// ASCII flag byte without the leading `-` (for example `b't'`).
    pub flag: u8,
    pub count: u32,
    /// Values given to the flag in order; empty for bare flags.
    pub values: Vec<Vec<u8>>,
}

/// A single command parsed from an argument vector by [`parse_command`].
///
/// Flag queries (`has_flag`, `flag_count`, `flag_value`) take the ASCII flag
/// byte without `-` (for example `b't'`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCommand {
    kind: CommandKind,
    name: &'static [u8],
    flags: Vec<FlagEntry>,
    positionals: Vec<Vec<u8>>,
}

/// Result of [`parse_command`] on a recognized command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseOutcome {
    /// The command matched its [`ArgsTemplate`] and was parsed.
    Parsed(ParsedCommand),
    /// Reserved for a [`CommandEntry`] without an [`ArgsTemplate`].
    ///
    /// Every command in [`COMMAND_TABLE`] currently has a template, so
    /// [`parse_command`] does not produce this variant.
    ///
    /// [`COMMAND_TABLE`]: crate::COMMAND_TABLE
    NotBuilt {
        kind: CommandKind,
        name: &'static [u8],
    },
}

/// Error returned by [`parse_command`].
///
/// Holds tmux's formatted error message in raw bytes and, when a parser cap
/// was crossed, the [`ParseLimitError`] (also exposed through
/// [`std::error::Error::source`]). `Display` uses lossy UTF-8 replacement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    message: Vec<u8>,
    limit: Option<ParseLimitError>,
}

/// Error returned by [`parse_strtonum`].
///
/// Matches OpenBSD `strtonum(3)` error strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrtonumError {
    /// Input is not a base-10 integer, or `min > max`. Displays as `"invalid"`.
    Invalid,
    /// Value is below `min`. Displays as `"too small"`.
    TooSmall,
    /// Value is above `max`. Displays as `"too large"`.
    TooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlagMode {
    Bare,
    Required,
    Optional,
}

impl ParsedCommand {
    pub const fn kind(&self) -> CommandKind {
        self.kind
    }

    /// Returns the full command name, resolving built-in aliases and prefixes.
    pub const fn name(&self) -> &'static [u8] {
        self.name
    }

    pub fn flags(&self) -> &[FlagEntry] {
        &self.flags
    }

    pub fn has_flag(&self, flag: u8) -> bool {
        self.flag_count(flag) > 0
    }

    pub fn flag_count(&self, flag: u8) -> u32 {
        self.flags
            .iter()
            .find(|entry| entry.flag == flag)
            .map_or(0, |entry| entry.count)
    }

    /// Returns the last value given to `flag`, or `None` if absent or bare.
    pub fn flag_value(&self, flag: u8) -> Option<&[u8]> {
        self.flags
            .iter()
            .find(|entry| entry.flag == flag)
            .and_then(|entry| entry.values.last().map(Vec::as_slice))
    }

    pub fn positionals(&self) -> &[Vec<u8>] {
        &self.positionals
    }

    pub fn into_positionals(self) -> Vec<Vec<u8>> {
        self.positionals
    }
}

impl ParseError {
    fn from_message(message: Vec<u8>) -> Self {
        Self {
            message,
            limit: None,
        }
    }

    fn from_limit(limit: ParseLimitError) -> Self {
        Self {
            message: limit.to_bytes(),
            limit: Some(limit),
        }
    }

    /// Returns the limit that was exceeded, if the error came from a cap.
    pub const fn limit(&self) -> Option<ParseLimitError> {
        self.limit
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.message
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.message
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.message))
    }
}

impl Error for ParseError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.limit
            .as_ref()
            .map(|limit| limit as &(dyn Error + 'static))
    }
}

impl StrtonumError {
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Invalid => b"invalid",
            Self::TooSmall => b"too small",
            Self::TooLarge => b"too large",
        }
    }
}

impl fmt::Display for StrtonumError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid"),
            Self::TooSmall => f.write_str("too small"),
            Self::TooLarge => f.write_str("too large"),
        }
    }
}

impl Error for StrtonumError {}

/// Parse a single pre-split command argument vector.
///
/// `arguments[0]` is looked up via [`lookup_command`] (built-in alias, full
/// name, or unique prefix), and `arguments[1..]` are parsed against the
/// command's [`ArgsTemplate`]. Flag parsing stops at `--` (consumed) or the
/// first word that does not start with `-` (including a bare `-`).
///
/// Unlike [`parse_arguments`], this does not split on `;`, expand user
/// aliases, or parse `{ ... }` blocks.
///
/// [`parse_arguments`]: crate::parse_arguments
///
/// # Example
///
/// ```
/// use multiplexer_lang::{CommandKind, ParseOutcome, parse_command};
///
/// let ParseOutcome::Parsed(cmd) = parse_command(&[
///     b"new", b"-ds", b"work", b"-x80", b"cat", b"-",
/// ])? else {
///     unreachable!();
/// };
/// assert_eq!(cmd.kind(), CommandKind::NewSession);
/// assert_eq!(cmd.name(), b"new-session");
/// assert!(cmd.has_flag(b'd'));
/// assert_eq!(cmd.flag_value(b's'), Some(b"work".as_slice()));
/// assert_eq!(cmd.flag_value(b'x'), Some(b"80".as_slice()));
/// assert_eq!(cmd.positionals(), &[b"cat".to_vec(), b"-".to_vec()]);
/// # Ok::<(), multiplexer_lang::ParseError>(())
/// ```
///
/// # Errors
///
/// Returns [`ParseError`] if `arguments` is empty, exceeds [`ARGUMENTS_MAX`]
/// words or [`COMMAND_ARGUMENT_BYTES_MAX`] total bytes, names an unknown or
/// ambiguous command, passes `-?` (returning `usage: ...`), uses an invalid or
/// unknown flag, omits a required flag value, or falls outside the command's
/// positional count bounds.
pub fn parse_command(arguments: &[&[u8]]) -> Result<ParseOutcome, ParseError> {
    if arguments.is_empty() {
        return Err(ParseError::from_message(b"no command".to_vec()));
    }
    if arguments.len() > ARGUMENTS_MAX {
        return Err(ParseError::from_limit(ParseLimitError::new(
            ParseLimit::Arguments,
        )));
    }
    check_argument_bytes(arguments)?;
    let entry = lookup_command(arguments[0]).map_err(ParseError::from_message)?;
    let Some(template) = entry.template else {
        return Ok(ParseOutcome::NotBuilt {
            kind: entry.kind,
            name: entry.name,
        });
    };
    let (flags, positionals) = parse_arguments(entry, template, &arguments[1..])?;
    Ok(ParseOutcome::Parsed(ParsedCommand {
        kind: entry.kind,
        name: entry.name,
        flags,
        positionals,
    }))
}

fn check_argument_bytes(arguments: &[&[u8]]) -> Result<(), ParseError> {
    let mut total: u64 = 0;
    for arg in arguments {
        let len = u64::try_from(arg.len()).unwrap_or(u64::MAX);
        total = total.saturating_add(len);
        if total > u64::from(COMMAND_ARGUMENT_BYTES_MAX) {
            return Err(ParseError::from_limit(ParseLimitError::with_max(
                ParseLimit::CommandBytes,
                COMMAND_ARGUMENT_BYTES_MAX,
            )));
        }
    }
    Ok(())
}

/// Parse a base-10 signed integer within `min..=max`, matching `strtonum(3)`.
///
/// Skips leading ASCII whitespace (`' '`, `'\t'`, `'\n'`, `0x0b`, `0x0c`,
/// `'\r'`), accepts an optional `+` or `-` sign, and requires one or more
/// ASCII digits with no trailing bytes (including trailing whitespace).
///
/// ```
/// use multiplexer_lang::{StrtonumError, parse_strtonum};
///
/// assert_eq!(parse_strtonum(b"  -42", -100, 100), Ok(-42));
/// assert_eq!(parse_strtonum(b"101", 0, 100), Err(StrtonumError::TooLarge));
/// assert_eq!(parse_strtonum(b"42 ", 0, 100), Err(StrtonumError::Invalid));
/// ```
///
/// # Errors
///
/// Returns [`StrtonumError::Invalid`] if `min > max` or `input` is not a
/// decimal integer, [`StrtonumError::TooSmall`] if below `min`, and
/// [`StrtonumError::TooLarge`] if above `max`.
pub fn parse_strtonum(input: &[u8], min: i64, max: i64) -> Result<i64, StrtonumError> {
    if min > max {
        return Err(StrtonumError::Invalid);
    }
    let trimmed = trim_leading_ascii_whitespace(input);
    let (negative, digits) = match trimmed.first() {
        Some(&b'-') => (true, &trimmed[1..]),
        Some(&b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(StrtonumError::Invalid);
    }
    let mut magnitude: u128 = 0;
    for &byte in digits {
        magnitude = magnitude
            .saturating_mul(10)
            .saturating_add(u128::from(byte - b'0'));
    }
    let value: i128 = if negative {
        let clamped = magnitude.min(i128::MAX.unsigned_abs());
        -i128::try_from(clamped).expect("clamped magnitude fits in i128")
    } else {
        let clamped = magnitude.min(i128::MAX.unsigned_abs());
        i128::try_from(clamped).expect("clamped magnitude fits in i128")
    };
    if value < i128::from(min) {
        return Err(StrtonumError::TooSmall);
    }
    if value > i128::from(max) {
        return Err(StrtonumError::TooLarge);
    }
    Ok(i64::try_from(value).expect("value bounded by i64 range"))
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

fn parse_arguments(
    entry: &CommandEntry,
    template: ArgsTemplate,
    args: &[&[u8]],
) -> Result<(Vec<FlagEntry>, Vec<Vec<u8>>), ParseError> {
    let mut flags = Vec::new();
    let mut index = 0;
    while let Some(&word) = args.get(index) {
        if word.len() < 2 || word[0] != b'-' {
            break;
        }
        index += 1;
        if word == b"--" {
            break;
        }
        parse_flag_cluster(entry, template, &word[1..], args, &mut index, &mut flags)?;
    }
    let remaining = &args[index..];
    validate_positional_bounds(entry, template, remaining.len())?;
    let positionals: Vec<Vec<u8>> = remaining.iter().map(|arg| (*arg).to_vec()).collect();
    Ok((flags, positionals))
}

fn parse_flag_cluster(
    entry: &CommandEntry,
    template: ArgsTemplate,
    cluster: &[u8],
    args: &[&[u8]],
    index: &mut usize,
    flags: &mut Vec<FlagEntry>,
) -> Result<(), ParseError> {
    for (pos, &flag) in cluster.iter().enumerate() {
        if flag == b'?' {
            return Err(usage_error(entry.name, template.usage));
        }
        if !flag.is_ascii_alphanumeric() {
            return Err(command_flag_error(entry.name, b"invalid flag -", flag));
        }
        let Some(mode) = flag_mode(template.flags, flag) else {
            return Err(command_flag_error(entry.name, b"unknown flag -", flag));
        };
        let rest = &cluster[pos + 1..];
        match mode {
            FlagMode::Bare => record_flag(flags, flag, None),
            FlagMode::Required => {
                let value = take_required_value(entry.name, flag, rest, args, index)?;
                record_flag(flags, flag, Some(value));
                break;
            }
            FlagMode::Optional => {
                let value = take_optional_value(rest, args, index);
                record_flag(flags, flag, value);
                break;
            }
        }
    }
    Ok(())
}

fn take_required_value<'a>(
    command_name: &[u8],
    flag: u8,
    attached: &'a [u8],
    args: &'a [&'a [u8]],
    index: &mut usize,
) -> Result<&'a [u8], ParseError> {
    if !attached.is_empty() {
        return Ok(attached);
    }
    let Some(&next) = args.get(*index) else {
        return Err(missing_flag_value_error(command_name, flag));
    };
    *index += 1;
    Ok(next)
}

fn take_optional_value<'a>(
    attached: &'a [u8],
    args: &'a [&'a [u8]],
    index: &mut usize,
) -> Option<&'a [u8]> {
    if !attached.is_empty() {
        return Some(attached);
    }
    let &next = args.get(*index)?;
    if skips_optional_value(next) {
        return None;
    }
    *index += 1;
    Some(next)
}

fn skips_optional_value(argument: &[u8]) -> bool {
    argument.len() >= 2
        && argument[0] == b'-'
        && (argument[1] == b'-' || argument[1].is_ascii_alphabetic())
}

fn flag_mode(template: &[u8], flag: u8) -> Option<FlagMode> {
    let position = template.iter().position(|&candidate| candidate == flag)?;
    if template.get(position + 1) != Some(&b':') {
        return Some(FlagMode::Bare);
    }
    if template.get(position + 2) == Some(&b':') {
        Some(FlagMode::Optional)
    } else {
        Some(FlagMode::Required)
    }
}

fn record_flag(flags: &mut Vec<FlagEntry>, flag: u8, value: Option<&[u8]>) {
    if let Some(existing) = flags.iter_mut().find(|entry| entry.flag == flag) {
        existing.count = existing.count.saturating_add(1);
        if let Some(bytes) = value {
            existing.values.push(bytes.to_vec());
        }
        return;
    }
    let mut values = Vec::new();
    if let Some(bytes) = value {
        values.push(bytes.to_vec());
    }
    flags.push(FlagEntry {
        flag,
        count: 1,
        values,
    });
}

fn validate_positional_bounds(
    entry: &CommandEntry,
    template: ArgsTemplate,
    actual: usize,
) -> Result<(), ParseError> {
    let count = u32::try_from(actual).unwrap_or(u32::MAX);
    if count < template.lower {
        let suffix = format!("too few arguments (need at least {})", template.lower);
        return Err(command_cause_error(entry.name, suffix.as_bytes()));
    }
    if let Some(upper) = template.upper
        && count > upper
    {
        let suffix = format!("too many arguments (need at most {upper})");
        return Err(command_cause_error(entry.name, suffix.as_bytes()));
    }
    Ok(())
}

fn usage_error(command_name: &[u8], usage: &[u8]) -> ParseError {
    let mut message = Vec::with_capacity(b"usage: ".len() + command_name.len() + 1 + usage.len());
    message.extend_from_slice(b"usage: ");
    message.extend_from_slice(command_name);
    message.push(b' ');
    message.extend_from_slice(usage);
    ParseError::from_message(message)
}

fn command_cause_error(command_name: &[u8], cause: &[u8]) -> ParseError {
    let mut message = Vec::with_capacity(b"command ".len() + command_name.len() + 2 + cause.len());
    message.extend_from_slice(b"command ");
    message.extend_from_slice(command_name);
    message.extend_from_slice(b": ");
    message.extend_from_slice(cause);
    ParseError::from_message(message)
}

fn command_flag_error(command_name: &[u8], prefix: &[u8], flag: u8) -> ParseError {
    let mut cause = Vec::with_capacity(prefix.len() + 1);
    cause.extend_from_slice(prefix);
    cause.push(flag);
    command_cause_error(command_name, &cause)
}

fn missing_flag_value_error(command_name: &[u8], flag: u8) -> ParseError {
    let mut cause = Vec::with_capacity(2 + b" expects an argument".len());
    cause.push(b'-');
    cause.push(flag);
    cause.extend_from_slice(b" expects an argument");
    command_cause_error(command_name, &cause)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_command_alias_and_clustered_flags() {
        let outcome =
            parse_command(&[b"new", b"-ds", b"work", b"-x80", b"-y", b"24", b"cat", b"-"]).unwrap();
        let ParseOutcome::Parsed(parsed) = outcome else {
            panic!("expected parsed command, got {outcome:?}");
        };
        assert_eq!(parsed.kind(), CommandKind::NewSession);
        assert!(parsed.has_flag(b'd'));
        assert_eq!(parsed.flag_value(b's'), Some(b"work".as_slice()));
        assert_eq!(parsed.flag_value(b'x'), Some(b"80".as_slice()));
        assert_eq!(parsed.flag_value(b'y'), Some(b"24".as_slice()));
        assert_eq!(parsed.positionals(), &[b"cat".to_vec(), b"-".to_vec()]);
    }

    #[test]
    fn reports_exact_tmux_parse_errors() {
        assert_eq!(parse_command(&[]).unwrap_err().as_bytes(), b"no command");
        assert_eq!(
            parse_command(&[b"bogus"]).unwrap_err().as_bytes(),
            b"unknown command: bogus"
        );
        assert_eq!(
            parse_command(&[b"list"]).unwrap_err().as_bytes(),
            b"ambiguous command: list, could be: list-buffers, list-clients, list-commands, list-keys, list-panes, list-sessions, list-windows"
        );
        assert_eq!(
            parse_command(&[b"kill-window", b"-z"])
                .unwrap_err()
                .as_bytes(),
            b"command kill-window: unknown flag -z"
        );
        assert_eq!(
            parse_command(&[b"kill-window", b"-t"])
                .unwrap_err()
                .as_bytes(),
            b"command kill-window: -t expects an argument"
        );
        assert_eq!(
            parse_command(&[b"kill-window", b"extra"])
                .unwrap_err()
                .as_bytes(),
            b"command kill-window: too many arguments (need at most 0)"
        );
    }

    #[test]
    fn parses_generated_command_templates() {
        let outcome = parse_command(&[b"attach", b"-t", b"w"]).unwrap();
        let ParseOutcome::Parsed(parsed) = outcome else {
            panic!("expected parsed command, got {outcome:?}");
        };
        assert_eq!(parsed.kind(), CommandKind::AttachSession);
        assert_eq!(parsed.name(), b"attach-session");
        assert_eq!(parsed.flag_value(b't'), Some(b"w".as_slice()));
    }
}
