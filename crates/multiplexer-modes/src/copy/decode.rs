use std::{error::Error, fmt, str};

use super::{
    action::{
        Action, CopyArgs, CopyPipeArgs, FormatExpansion, IncrementalPrefix, IncrementalSearch,
        JumpChar, PipeArgs, PromptTarget, SearchText, SelectionMode,
    },
    table::{CommandEntry, CommandId, lookup},
};

/// Maximum arguments accepted by [`decode`], including the command name.
pub const ARGUMENTS_MAX: u32 = 1_024;
/// Maximum total bytes across all arguments accepted by [`decode`] (1 MiB).
pub const COMMAND_BYTES_MAX: u32 = 1_048_576;

/// A recorded bug fix where [`decode`] diverges from tmux.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fix {
    /// Rejected an empty argument to an incremental search command.
    ///
    /// In tmux, passing `""` to `search-forward-incremental` or
    /// `search-backward-incremental` reads past the terminating NUL byte when
    /// stripping the direction prefix. [`decode`] rejects it with
    /// [`DecodeError::EmptyIncrementalArgument`] instead.
    IncrementalEmptyArgument,
}

impl Fix {
    /// Returns the stable identifier for this fix.
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::IncrementalEmptyArgument => "modes.copy-incremental-empty-argument",
        }
    }
}

/// A copy-mode command decoded by [`decode`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub entry: &'static CommandEntry,
    pub action: Action,
}

/// Output of [`decode`], pairing the result with any [`Fix`] that fired.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct DecodeOutcome {
    pub result: Result<Decoded, DecodeError>,
    /// Set when decoding avoided a tmux bug instead of reproducing it.
    pub fix: Option<Fix>,
}

impl DecodeOutcome {
    const fn ok(decoded: Decoded) -> Self {
        Self {
            result: Ok(decoded),
            fix: None,
        }
    }

    const fn err(error: DecodeError) -> Self {
        Self {
            result: Err(error),
            fix: None,
        }
    }

    const fn err_with_fix(error: DecodeError, fix: Fix) -> Self {
        Self {
            result: Err(error),
            fix: Some(fix),
        }
    }
}

/// Why [`decode`] rejected a copy-mode command argument vector.
///
/// Each variant formats with tmux-style error text via [`fmt::Display`]. Where
/// present, `command` holds the ASCII name from [`CommandEntry::name`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The argument slice was empty.
    MissingCommand,
    /// The first argument matched no exact name in [`COMMAND_TABLE`].
    ///
    /// [`COMMAND_TABLE`]: crate::copy::COMMAND_TABLE
    UnknownCommand { name: Vec<u8> },
    /// A byte after `-` is neither ASCII alphanumeric nor `?`.
    InvalidFlag { command: &'static [u8], flag: u8 },
    /// An ASCII alphanumeric flag is not in [`ArgsTemplate::flags`].
    ///
    /// [`ArgsTemplate::flags`]: crate::copy::ArgsTemplate::flags
    UnknownFlag { command: &'static [u8], flag: u8 },
    /// A `-?` flag requested command usage.
    HelpFlag { command: &'static [u8] },
    /// Fewer positional arguments than [`ArgsTemplate::min_args`].
    ///
    /// [`ArgsTemplate::min_args`]: crate::copy::ArgsTemplate::min_args
    TooFewArguments {
        command: &'static [u8],
        min: u32,
        actual: u32,
    },
    /// More positional arguments than [`ArgsTemplate::max_args`].
    ///
    /// [`ArgsTemplate::max_args`]: crate::copy::ArgsTemplate::max_args
    TooManyArguments {
        command: &'static [u8],
        max: u32,
        actual: u32,
    },
    /// An incremental search command received an empty argument.
    EmptyIncrementalArgument { command: &'static [u8] },
    /// The raw argument slice exceeded [`ARGUMENTS_MAX`].
    TooManyRawArguments { actual: u64, max: u32 },
    /// Total bytes across all raw arguments exceeded [`COMMAND_BYTES_MAX`].
    CommandTooLong { actual: u64, max: u32 },
}

#[derive(Clone, Copy, Default)]
struct FlagSet(u128);

impl FlagSet {
    fn insert(&mut self, flag: u8) {
        assert!(flag.is_ascii_alphanumeric(), "non-ascii flag byte {flag}");
        self.0 |= 1u128 << u32::from(flag);
    }

    const fn has(self, flag: u8) -> bool {
        assert!(flag < 128, "ascii flag byte out of range");
        (self.0 & (1u128 << flag)) != 0
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingCommand => f.write_str("no command"),
            Self::UnknownCommand { name } => {
                write!(f, "unknown command: {}", String::from_utf8_lossy(name))
            }
            Self::InvalidFlag { command, flag } => write!(
                f,
                "command {}: invalid flag -{}",
                command_name_str(command),
                String::from_utf8_lossy(&[*flag]),
            ),
            Self::UnknownFlag { command, flag } => write!(
                f,
                "command {}: unknown flag -{}",
                command_name_str(command),
                char::from(*flag),
            ),
            Self::HelpFlag { command } => write!(f, "usage: {}", command_name_str(command)),
            Self::TooFewArguments { command, min, .. } => write!(
                f,
                "command {}: too few arguments (need at least {min})",
                command_name_str(command),
            ),
            Self::TooManyArguments { command, max, .. } => write!(
                f,
                "command {}: too many arguments (need at most {max})",
                command_name_str(command),
            ),
            Self::EmptyIncrementalArgument { command } => write!(
                f,
                "command {}: empty incremental search argument",
                command_name_str(command),
            ),
            Self::TooManyRawArguments { max, .. } => write!(f, "too many arguments (max {max})"),
            Self::CommandTooLong { max, .. } => write!(f, "command too long (max {max} bytes)"),
        }
    }
}

impl Error for DecodeError {}

/// Decode a copy-mode command argument vector into a typed [`Action`].
///
/// `arguments[0]` must be an exact tmux copy-mode command name (as passed
/// to `send-keys -X`). Leading tokens starting with `-` of length two or more
/// are parsed as clusters of single-letter flags until `--` or the first
/// non-flag token; a bare `b"-"` is treated as a positional argument. Remaining
/// tokens are checked against the command's [`ArgsTemplate`] and decoded into
/// an [`Action`].
///
/// [`ArgsTemplate`]: crate::copy::ArgsTemplate
///
/// `expansion` marks whether search patterns should be format-expanded before
/// searching (set when invoked via `send-keys -F`). It affects only
/// [`Action::SearchForward`], [`Action::SearchBackward`],
/// [`Action::SearchForwardText`] and [`Action::SearchBackwardText`]; every
/// other command ignores it.
///
/// Limits ([`ARGUMENTS_MAX`] arguments and [`COMMAND_BYTES_MAX`] total bytes)
/// are checked before command lookup. Where tmux silently ignores invalid
/// positional values, `decode` preserves that behavior: an unknown selection
/// mode decodes to `mode: None`, an empty jump target to `character: None`, an
/// empty search pattern or pipe command to `None`, and non-numeric `goto-line`
/// text verbatim. One tmux bug is fixed: an empty argument to either
/// incremental search command returns [`DecodeError::EmptyIncrementalArgument`]
/// with [`Fix::IncrementalEmptyArgument`].
///
/// # Example
///
/// ```
/// use multiplexer_modes::copy::{
///     Action, CopyArgs, DecodeError, Fix, FormatExpansion, SearchText, decode,
/// };
///
/// let copy = decode(
///     &[b"copy-selection", b"-C", b"--", b"-P"],
///     FormatExpansion::Literal,
/// );
/// assert_eq!(copy.fix, None);
/// assert_eq!(
///     copy.result.unwrap().action,
///     Action::CopySelection(CopyArgs {
///         set_paste: true,
///         set_clipboard: false,
///         prefix: Some(b"-P".to_vec()),
///     }),
/// );
///
/// let search = decode(
///     &[b"search-forward", b"#{pane_id}"],
///     FormatExpansion::Expand,
/// );
/// assert_eq!(
///     search.result.unwrap().action,
///     Action::SearchForward {
///         text: Some(SearchText {
///             bytes: b"#{pane_id}".to_vec(),
///             expansion: FormatExpansion::Expand,
///         }),
///     },
/// );
///
/// let empty_inc = decode(
///     &[b"search-forward-incremental", b""],
///     FormatExpansion::Literal,
/// );
/// assert_eq!(
///     empty_inc.result,
///     Err(DecodeError::EmptyIncrementalArgument {
///         command: b"search-forward-incremental",
///     }),
/// );
/// assert_eq!(empty_inc.fix, Some(Fix::IncrementalEmptyArgument));
/// ```
pub fn decode(arguments: &[&[u8]], expansion: FormatExpansion) -> DecodeOutcome {
    if let Err(error) = check_limits(arguments) {
        return DecodeOutcome::err(error);
    }
    let Some((&name, rest)) = arguments.split_first() else {
        return DecodeOutcome::err(DecodeError::MissingCommand);
    };
    let Some(entry) = lookup(name) else {
        return DecodeOutcome::err(DecodeError::UnknownCommand {
            name: name.to_vec(),
        });
    };
    let (flags, positionals) = match parse_arguments(entry, rest) {
        Ok(parsed) => parsed,
        Err(error) => return DecodeOutcome::err(error),
    };
    match build_action(entry, flags, positionals, expansion) {
        Ok(action) => {
            assert_eq!(action.command_id(), Some(entry.id));
            DecodeOutcome::ok(Decoded { entry, action })
        }
        Err((error, fix)) => DecodeOutcome::err_with_fix(error, fix),
    }
}

fn check_limits(arguments: &[&[u8]]) -> Result<(), DecodeError> {
    let raw_count = u64::try_from(arguments.len()).unwrap_or(u64::MAX);
    if raw_count > u64::from(ARGUMENTS_MAX) {
        return Err(DecodeError::TooManyRawArguments {
            actual: raw_count,
            max: ARGUMENTS_MAX,
        });
    }
    let mut total_bytes = 0u64;
    for argument in arguments {
        let len = u64::try_from(argument.len()).unwrap_or(u64::MAX);
        total_bytes = total_bytes.saturating_add(len);
        if total_bytes > u64::from(COMMAND_BYTES_MAX) {
            return Err(DecodeError::CommandTooLong {
                actual: total_bytes,
                max: COMMAND_BYTES_MAX,
            });
        }
    }
    Ok(())
}

fn parse_arguments<'src>(
    entry: &'static CommandEntry,
    arguments: &'src [&'src [u8]],
) -> Result<(FlagSet, &'src [&'src [u8]]), DecodeError> {
    let mut flags = FlagSet::default();
    let mut index = 0usize;
    while let Some(&word) = arguments.get(index) {
        if word.len() < 2 || word[0] != b'-' {
            break;
        }
        index += 1;
        if word == b"--" {
            break;
        }
        parse_flag_cluster(entry, &word[1..], &mut flags)?;
    }
    let positionals = &arguments[index..];
    let count = u32::try_from(positionals.len()).expect("arguments bounded by ARGUMENTS_MAX");
    if count < entry.args.min_args {
        return Err(DecodeError::TooFewArguments {
            command: entry.name,
            min: entry.args.min_args,
            actual: count,
        });
    }
    if count > entry.args.max_args {
        return Err(DecodeError::TooManyArguments {
            command: entry.name,
            max: entry.args.max_args,
            actual: count,
        });
    }
    Ok((flags, positionals))
}

fn parse_flag_cluster(
    entry: &'static CommandEntry,
    cluster: &[u8],
    flags: &mut FlagSet,
) -> Result<(), DecodeError> {
    for &flag in cluster {
        if flag == b'?' {
            return Err(DecodeError::HelpFlag {
                command: entry.name,
            });
        }
        if !flag.is_ascii_alphanumeric() {
            return Err(DecodeError::InvalidFlag {
                command: entry.name,
                flag,
            });
        }
        if !entry.args.flags.contains(&flag) {
            return Err(DecodeError::UnknownFlag {
                command: entry.name,
                flag,
            });
        }
        flags.insert(flag);
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "exhaustive match over all 99 copy-mode commands"
)]
fn build_action(
    entry: &'static CommandEntry,
    flags: FlagSet,
    positionals: &[&[u8]],
    expansion: FormatExpansion,
) -> Result<Action, (DecodeError, Fix)> {
    let action = match entry.id {
        CommandId::AppendSelection => Action::AppendSelection,
        CommandId::AppendSelectionAndCancel => Action::AppendSelectionAndCancel,
        CommandId::BackToIndentation => Action::BackToIndentation,
        CommandId::BeginSelection => Action::BeginSelection,
        CommandId::BottomLine => Action::BottomLine,
        CommandId::Cancel => Action::Cancel,
        CommandId::ClearSelection => Action::ClearSelection,
        CommandId::CopyEndOfLine => Action::CopyEndOfLine(decode_copy_args(flags, positionals)),
        CommandId::CopyEndOfLineAndCancel => {
            Action::CopyEndOfLineAndCancel(decode_copy_args(flags, positionals))
        }
        CommandId::CopyLine => Action::CopyLine(decode_copy_args(flags, positionals)),
        CommandId::CopyLineAndCancel => {
            Action::CopyLineAndCancel(decode_copy_args(flags, positionals))
        }
        CommandId::CopyPipe => Action::CopyPipe(decode_copy_pipe_args(flags, positionals)),
        CommandId::CopyPipeAndCancel => {
            Action::CopyPipeAndCancel(decode_copy_pipe_args(flags, positionals))
        }
        CommandId::CopyPipeEndOfLine => {
            Action::CopyPipeEndOfLine(decode_copy_pipe_args(flags, positionals))
        }
        CommandId::CopyPipeEndOfLineAndCancel => {
            Action::CopyPipeEndOfLineAndCancel(decode_copy_pipe_args(flags, positionals))
        }
        CommandId::CopyPipeLine => Action::CopyPipeLine(decode_copy_pipe_args(flags, positionals)),
        CommandId::CopyPipeLineAndCancel => {
            Action::CopyPipeLineAndCancel(decode_copy_pipe_args(flags, positionals))
        }
        CommandId::CopyPipeNoClear => {
            Action::CopyPipeNoClear(decode_copy_pipe_args(flags, positionals))
        }
        CommandId::CopySelection => Action::CopySelection(decode_copy_args(flags, positionals)),
        CommandId::CopySelectionAndCancel => {
            Action::CopySelectionAndCancel(decode_copy_args(flags, positionals))
        }
        CommandId::CopySelectionNoClear => {
            Action::CopySelectionNoClear(decode_copy_args(flags, positionals))
        }
        CommandId::CursorCentreHorizontal => Action::CursorCentreHorizontal,
        CommandId::CursorCentreVertical => Action::CursorCentreVertical,
        CommandId::CursorDown => Action::CursorDown,
        CommandId::CursorDownAndCancel => Action::CursorDownAndCancel,
        CommandId::CursorLeft => Action::CursorLeft,
        CommandId::CursorRight => Action::CursorRight,
        CommandId::CursorUp => Action::CursorUp,
        CommandId::EndOfLine => Action::EndOfLine,
        CommandId::GotoLine => Action::GotoLine {
            text: required_positional(positionals).to_vec(),
        },
        CommandId::HalfpageDown => Action::HalfpageDown,
        CommandId::HalfpageDownAndCancel => Action::HalfpageDownAndCancel,
        CommandId::HalfpageUp => Action::HalfpageUp,
        CommandId::HistoryBottom => Action::HistoryBottom,
        CommandId::HistoryTop => Action::HistoryTop,
        CommandId::JumpAgain => Action::JumpAgain,
        CommandId::JumpBackward => Action::JumpBackward {
            character: JumpChar::from_first_char(required_positional(positionals)),
        },
        CommandId::JumpForward => Action::JumpForward {
            character: JumpChar::from_first_char(required_positional(positionals)),
        },
        CommandId::JumpReverse => Action::JumpReverse,
        CommandId::JumpToBackward => Action::JumpToBackward {
            character: JumpChar::from_first_char(required_positional(positionals)),
        },
        CommandId::JumpToForward => Action::JumpToForward {
            character: JumpChar::from_first_char(required_positional(positionals)),
        },
        CommandId::JumpToMark => Action::JumpToMark,
        CommandId::LineNumbersOff => Action::LineNumbersOff,
        CommandId::LineNumbersOn => Action::LineNumbersOn,
        CommandId::LineNumbersToggle => Action::LineNumbersToggle,
        CommandId::MiddleLine => Action::MiddleLine,
        CommandId::NextMatchingBracket => Action::NextMatchingBracket,
        CommandId::NextParagraph => Action::NextParagraph,
        CommandId::NextPrompt => Action::NextPrompt {
            target: decode_prompt_target(flags),
        },
        CommandId::NextSpace => Action::NextSpace,
        CommandId::NextSpaceEnd => Action::NextSpaceEnd,
        CommandId::NextWord => Action::NextWord,
        CommandId::NextWordEnd => Action::NextWordEnd,
        CommandId::OtherEnd => Action::OtherEnd,
        CommandId::PageDown => Action::PageDown,
        CommandId::PageDownAndCancel => Action::PageDownAndCancel,
        CommandId::PageUp => Action::PageUp,
        CommandId::Pipe => Action::Pipe(decode_pipe_args(positionals)),
        CommandId::PipeAndCancel => Action::PipeAndCancel(decode_pipe_args(positionals)),
        CommandId::PipeNoClear => Action::PipeNoClear(decode_pipe_args(positionals)),
        CommandId::PreviousMatchingBracket => Action::PreviousMatchingBracket,
        CommandId::PreviousParagraph => Action::PreviousParagraph,
        CommandId::PreviousPrompt => Action::PreviousPrompt {
            target: decode_prompt_target(flags),
        },
        CommandId::PreviousSpace => Action::PreviousSpace,
        CommandId::PreviousWord => Action::PreviousWord,
        CommandId::RecentreTopBottom => Action::RecentreTopBottom,
        CommandId::RectangleOff => Action::RectangleOff,
        CommandId::RectangleOn => Action::RectangleOn,
        CommandId::RectangleToggle => Action::RectangleToggle,
        CommandId::RefreshNow => Action::RefreshNow,
        CommandId::RefreshOff => Action::RefreshOff,
        CommandId::RefreshOn => Action::RefreshOn,
        CommandId::RefreshToggle => Action::RefreshToggle,
        CommandId::ScrollBottom => Action::ScrollBottom,
        CommandId::ScrollDown => Action::ScrollDown,
        CommandId::ScrollDownAndCancel => Action::ScrollDownAndCancel,
        CommandId::ScrollExitOff => Action::ScrollExitOff,
        CommandId::ScrollExitOn => Action::ScrollExitOn,
        CommandId::ScrollExitToggle => Action::ScrollExitToggle,
        CommandId::ScrollMiddle => Action::ScrollMiddle,
        CommandId::ScrollToMouse => Action::ScrollToMouse {
            scroll_exit: flags.has(b'e'),
        },
        CommandId::ScrollTop => Action::ScrollTop,
        CommandId::ScrollUp => Action::ScrollUp,
        CommandId::SearchAgain => Action::SearchAgain,
        CommandId::SearchBackward => Action::SearchBackward {
            text: decode_search_text(positionals, expansion),
        },
        CommandId::SearchBackwardIncremental => Action::SearchBackwardIncremental(
            decode_incremental_search(entry.name, required_positional(positionals))?,
        ),
        CommandId::SearchBackwardText => Action::SearchBackwardText {
            text: decode_search_text(positionals, expansion),
        },
        CommandId::SearchForward => Action::SearchForward {
            text: decode_search_text(positionals, expansion),
        },
        CommandId::SearchForwardIncremental => Action::SearchForwardIncremental(
            decode_incremental_search(entry.name, required_positional(positionals))?,
        ),
        CommandId::SearchForwardText => Action::SearchForwardText {
            text: decode_search_text(positionals, expansion),
        },
        CommandId::SearchReverse => Action::SearchReverse,
        CommandId::SelectLine => Action::SelectLine,
        CommandId::SelectWord => Action::SelectWord,
        CommandId::SelectionMode => Action::SelectionMode {
            mode: decode_selection_mode(positionals.first().copied()),
        },
        CommandId::SetMark => Action::SetMark,
        CommandId::StartOfLine => Action::StartOfLine,
        CommandId::StopSelection => Action::StopSelection,
        CommandId::TogglePosition => Action::TogglePosition,
        CommandId::TopLine => Action::TopLine,
    };
    Ok(action)
}

fn decode_copy_args(flags: FlagSet, positionals: &[&[u8]]) -> CopyArgs {
    CopyArgs {
        set_paste: !flags.has(b'P'),
        set_clipboard: !flags.has(b'C'),
        prefix: positionals.first().map(|bytes| (*bytes).to_vec()),
    }
}

fn decode_copy_pipe_args(flags: FlagSet, positionals: &[&[u8]]) -> CopyPipeArgs {
    CopyPipeArgs {
        set_paste: !flags.has(b'P'),
        set_clipboard: !flags.has(b'C'),
        command: optional_non_empty(positionals),
        prefix: positionals.get(1).map(|bytes| (*bytes).to_vec()),
    }
}

fn decode_pipe_args(positionals: &[&[u8]]) -> PipeArgs {
    PipeArgs {
        command: optional_non_empty(positionals),
    }
}

fn decode_prompt_target(flags: FlagSet) -> PromptTarget {
    if flags.has(b'o') {
        PromptTarget::Output
    } else {
        PromptTarget::Prompt
    }
}

fn decode_search_text(positionals: &[&[u8]], expansion: FormatExpansion) -> Option<SearchText> {
    optional_non_empty(positionals).map(|bytes| SearchText { bytes, expansion })
}

fn decode_incremental_search(
    command: &'static [u8],
    raw: &[u8],
) -> Result<IncrementalSearch, (DecodeError, Fix)> {
    let Some((&head, tail)) = raw.split_first() else {
        return Err((
            DecodeError::EmptyIncrementalArgument { command },
            Fix::IncrementalEmptyArgument,
        ));
    };
    let prefix = match head {
        b'=' => IncrementalPrefix::Current,
        b'+' => IncrementalPrefix::Forward,
        b'-' => IncrementalPrefix::Backward,
        other => IncrementalPrefix::Other(other),
    };
    Ok(IncrementalSearch {
        prefix,
        text: tail.to_vec(),
    })
}

fn decode_selection_mode(raw: Option<&[u8]>) -> Option<SelectionMode> {
    let Some(bytes) = raw else {
        return Some(SelectionMode::Char);
    };
    if bytes.eq_ignore_ascii_case(b"char") || bytes.eq_ignore_ascii_case(b"c") {
        Some(SelectionMode::Char)
    } else if bytes.eq_ignore_ascii_case(b"word") || bytes.eq_ignore_ascii_case(b"w") {
        Some(SelectionMode::Word)
    } else if bytes.eq_ignore_ascii_case(b"line") || bytes.eq_ignore_ascii_case(b"l") {
        Some(SelectionMode::Line)
    } else {
        None
    }
}

fn required_positional<'src>(positionals: &'src [&'src [u8]]) -> &'src [u8] {
    positionals
        .first()
        .copied()
        .expect("min_args validation guarantees positional 0 exists")
}

fn optional_non_empty(positionals: &[&[u8]]) -> Option<Vec<u8>> {
    positionals
        .first()
        .copied()
        .filter(|bytes| !bytes.is_empty())
        .map(<[u8]>::to_vec)
}

fn command_name_str(command: &'static [u8]) -> &'static str {
    str::from_utf8(command).expect("copy command table names are ASCII")
}
