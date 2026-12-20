use std::{num::NonZeroU8, str};

use super::table::CommandId;

/// Whether an [`Action`] finishes in [`Settings`] or requires the pane grid.
///
/// [`Settings`]: crate::copy::Settings
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionKind {
    /// Handled by [`Settings::apply`] without reading pane contents.
    ///
    /// [`Settings::apply`]: crate::copy::Settings::apply
    Mode,
    /// Must be executed by the host against its screen and scrollback grid.
    NeedsPane,
}

/// Which OSC 133 shell mark `next-prompt` and `previous-prompt` jump to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptTarget {
    /// Start of a shell prompt (default, without `-o`).
    Prompt,
    /// Start of command output (`-o`).
    Output,
}

/// Unit of selection in copy mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectionMode {
    /// Single cells (`char` or `c`).
    Char,
    /// Words split by the `word-separators` option (`word` or `w`).
    Word,
    /// Whole lines (`line` or `l`).
    Line,
}

/// Leading direction byte of an incremental search argument.
///
/// In tmux, `search-forward-incremental` and `search-backward-incremental`
/// strip the first byte of their argument to pick the search direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IncrementalPrefix {
    /// `=`: search in the command's own direction.
    Current,
    /// `+`: search downward toward newer output.
    Forward,
    /// `-`: search upward toward older history.
    Backward,
    /// Any other leading byte; tmux skips searching when it sees one.
    Other(u8),
}

/// Target character or raw byte for a copy-mode jump command.
///
/// Stores 1 to 4 bytes inline; `Option<JumpChar>` has the same size as
/// `JumpChar`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JumpChar {
    bytes: [u8; 4],
    len: NonZeroU8,
}

const _: () = assert!(size_of::<JumpChar>() <= 16);
const _: () = assert!(size_of::<Option<JumpChar>>() == size_of::<JumpChar>());

/// Decoded flags and optional buffer prefix for non-piping copy commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyArgs {
    /// Store copied bytes in a paste buffer (`false` when `-P` is given).
    pub set_paste: bool,
    /// Emit an OSC 52 clipboard update (`false` when `-C` is given).
    pub set_clipboard: bool,
    /// Optional paste-buffer name prefix; `""` stays `Some(vec![])`.
    pub prefix: Option<Vec<u8>>,
}

/// Decoded flags, shell command and buffer prefix for `copy-pipe*` commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyPipeArgs {
    /// Store copied bytes in a paste buffer (`false` when `-P` is given).
    pub set_paste: bool,
    /// Emit an OSC 52 clipboard update (`false` when `-C` is given).
    pub set_clipboard: bool,
    /// Non-empty shell command to pipe bytes to; `""` decodes to `None`.
    pub command: Option<Vec<u8>>,
    /// Optional paste-buffer name prefix; `""` stays `Some(vec![])`.
    pub prefix: Option<Vec<u8>>,
}

/// Decoded optional shell command for `pipe*` commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipeArgs {
    /// Non-empty shell command to pipe bytes to; `""` decodes to `None`.
    pub command: Option<Vec<u8>>,
}

/// Whether a search pattern should be format-expanded before searching.
///
/// Passed to [`decode`] and carried on [`SearchText`] for the four
/// non-incremental search commands.
///
/// [`decode`]: crate::copy::decode
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormatExpansion {
    /// Match the bytes as given.
    Literal,
    /// Expand tmux `#{...}` formats first (set by `send-keys -F`).
    Expand,
}

/// Non-empty search pattern paired with its [`FormatExpansion`] setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchText {
    pub bytes: Vec<u8>,
    pub expansion: FormatExpansion,
}

/// Decoded prefix byte and remaining literal pattern of an incremental search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncrementalSearch {
    pub prefix: IncrementalPrefix,
    /// Literal pattern bytes after the prefix; empty clears search highlights.
    pub text: Vec<u8>,
}

/// A copy-mode action: one of the 99 tmux commands or a mouse drag event.
///
/// Every command variant matches its hyphenated name in [`COMMAND_TABLE`] (for
/// example, `CopyPipeAndCancel` is `copy-pipe-and-cancel`). Suffixes follow
/// tmux's naming across families:
///
/// [`COMMAND_TABLE`]: crate::copy::COMMAND_TABLE
///
/// - `*AndCancel` exits copy mode after copying, piping or reaching the bottom
///   of history while moving down.
/// - `*NoClear` leaves the selection active after copying or piping instead of
///   clearing it.
/// - `*On`, `*Off` and `*Toggle` set or flip a flag.
///
/// Call [`Action::kind`] (or [`Settings::apply`]) to tell who runs an action.
/// Twelve variants have [`ActionKind::Mode`] and finish inside
/// [`Settings::apply`]: `Cancel`, `StopSelection`, `TogglePosition`, and the
/// `LineNumbers*`, `RefreshOff`/`On`/`Toggle` and `ScrollExit*` families. The
/// other 87 commands and three `MouseDrag*` variants have
/// [`ActionKind::NeedsPane`] and must be executed by the host on its grid. Five
/// of them look like settings but touch the grid or selection bounds:
/// `SetMark`, `SelectionMode`, `RectangleOff`, `RectangleOn` and
/// `RectangleToggle`.
///
/// [`Settings::apply`]: crate::copy::Settings::apply
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Appends the selection to the top paste buffer and clears the selection.
    AppendSelection,
    AppendSelectionAndCancel,
    BackToIndentation,
    BeginSelection,
    BottomLine,
    Cancel,
    /// Discards the active selection (unlike `StopSelection`, which keeps it).
    ClearSelection,
    CopyEndOfLine(CopyArgs),
    CopyEndOfLineAndCancel(CopyArgs),
    CopyLine(CopyArgs),
    CopyLineAndCancel(CopyArgs),
    CopyPipe(CopyPipeArgs),
    CopyPipeAndCancel(CopyPipeArgs),
    CopyPipeEndOfLine(CopyPipeArgs),
    CopyPipeEndOfLineAndCancel(CopyPipeArgs),
    CopyPipeLine(CopyPipeArgs),
    CopyPipeLineAndCancel(CopyPipeArgs),
    CopyPipeNoClear(CopyPipeArgs),
    CopySelection(CopyArgs),
    CopySelectionAndCancel(CopyArgs),
    CopySelectionNoClear(CopyArgs),
    CursorCentreHorizontal,
    CursorCentreVertical,
    CursorDown,
    /// Moves down and exits if already at the bottom row and bottom of history.
    CursorDownAndCancel,
    CursorLeft,
    CursorRight,
    CursorUp,
    EndOfLine,
    /// Scrolls to a line; `text` is raw bytes (non-numeric is a no-op).
    ///
    /// 1-based from top when [line number mode] is absolute, relative or
    /// hybrid; scroll offset from bottom otherwise.
    ///
    /// [line number mode]: crate::copy::Settings::effective_line_numbers
    GotoLine {
        text: Vec<u8>,
    },
    HalfpageDown,
    HalfpageDownAndCancel,
    HalfpageUp,
    HistoryBottom,
    HistoryTop,
    JumpAgain,
    /// Lands on the previous match on the line (`None` is a no-op).
    JumpBackward {
        character: Option<JumpChar>,
    },
    /// Lands on the next match on the line (`None` is a no-op).
    JumpForward {
        character: Option<JumpChar>,
    },
    JumpReverse,
    /// Stops one cell after the previous match on the line (`None` is a no-op).
    JumpToBackward {
        character: Option<JumpChar>,
    },
    /// Stops one cell before the next match on the line (`None` is a no-op).
    JumpToForward {
        character: Option<JumpChar>,
    },
    JumpToMark,
    LineNumbersOff,
    LineNumbersOn,
    LineNumbersToggle,
    MiddleLine,
    /// Mouse drag release at pane-local 0-based `(x, y)` (no [`CommandId`]).
    MouseDragRelease {
        x: u32,
        y: u32,
    },
    /// Mouse drag start at pane-local 0-based `(x, y)` (no [`CommandId`]).
    MouseDragStart {
        x: u32,
        y: u32,
    },
    /// Mouse drag update at pane-local 0-based `(x, y)` (no [`CommandId`]).
    MouseDragUpdate {
        x: u32,
        y: u32,
    },
    NextMatchingBracket,
    NextParagraph,
    NextPrompt {
        target: PromptTarget,
    },
    /// Moves to the next whitespace-delimited word, ignoring `word-separators`.
    NextSpace,
    /// Moves to the end of the next whitespace-delimited word.
    NextSpaceEnd,
    NextWord,
    NextWordEnd,
    /// Moves the cursor to the opposite end of the active selection.
    OtherEnd,
    PageDown,
    PageDownAndCancel,
    PageUp,
    /// Pipes selected bytes to a shell command without touching paste buffers.
    Pipe(PipeArgs),
    PipeAndCancel(PipeArgs),
    PipeNoClear(PipeArgs),
    PreviousMatchingBracket,
    PreviousParagraph,
    PreviousPrompt {
        target: PromptTarget,
    },
    /// Moves to the previous whitespace-delimited word.
    PreviousSpace,
    PreviousWord,
    /// Cycles the cursor line through middle, top and bottom of the viewport.
    RecentreTopBottom,
    RectangleOff,
    RectangleOn,
    RectangleToggle,
    /// Re-snapshots the backing pane grid if [`Settings::refresh_allowed`].
    ///
    /// [`Settings::refresh_allowed`]: crate::copy::Settings::refresh_allowed
    RefreshNow,
    RefreshOff,
    RefreshOn,
    RefreshToggle,
    /// Scrolls the viewport so the cursor line sits at the bottom.
    ScrollBottom,
    ScrollDown,
    ScrollDownAndCancel,
    ScrollExitOff,
    ScrollExitOn,
    ScrollExitToggle,
    /// Scrolls the viewport so the cursor line sits in the middle.
    ScrollMiddle,
    /// Scrolls to the mouse; `scroll_exit` (`-e`) exits at the bottom when no
    /// selection is active.
    ScrollToMouse {
        scroll_exit: bool,
    },
    /// Scrolls the viewport so the cursor line sits at the top.
    ScrollTop,
    ScrollUp,
    SearchAgain,
    /// Regex search upward; `None` is a no-op.
    SearchBackward {
        text: Option<SearchText>,
    },
    /// Literal incremental search upward; ignores [`FormatExpansion`].
    SearchBackwardIncremental(IncrementalSearch),
    /// Literal substring search upward; `None` is a no-op.
    SearchBackwardText {
        text: Option<SearchText>,
    },
    /// Regex search downward; `None` is a no-op.
    SearchForward {
        text: Option<SearchText>,
    },
    /// Literal incremental search downward; ignores [`FormatExpansion`].
    SearchForwardIncremental(IncrementalSearch),
    /// Literal substring search downward; `None` is a no-op.
    SearchForwardText {
        text: Option<SearchText>,
    },
    SearchReverse,
    SelectLine,
    SelectWord,
    /// Sets selection unit (`None` is a no-op; omitted arg is `Char`).
    SelectionMode {
        mode: Option<SelectionMode>,
    },
    /// Saves the cursor's grid position as the jump mark and shows it.
    SetMark,
    StartOfLine,
    /// Detaches cursor drag from the selection while keeping it highlighted.
    StopSelection,
    /// Toggles visibility of the top-right position indicator.
    TogglePosition,
    TopLine,
}

impl JumpChar {
    /// Extracts the first UTF-8 character of `input`, or its first raw byte.
    ///
    /// Returns `None` if `input` is empty. A valid 2-, 3- or 4-byte UTF-8
    /// sequence at the start of `input` is kept whole; otherwise only the first
    /// byte is kept. Trailing bytes are ignored, matching tmux.
    ///
    /// ```
    /// use multiplexer_modes::copy::JumpChar;
    ///
    /// let utf8 = JumpChar::from_first_char("éx".as_bytes()).unwrap();
    /// assert_eq!(utf8.as_bytes(), "é".as_bytes());
    ///
    /// let raw = JumpChar::from_first_char(b"\xffz").unwrap();
    /// assert_eq!(raw.as_bytes(), b"\xff");
    ///
    /// assert_eq!(JumpChar::from_first_char(b""), None);
    /// ```
    pub fn from_first_char(input: &[u8]) -> Option<Self> {
        let &first = input.first()?;
        let utf8_len = match first {
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => 1,
        };
        let slice = if utf8_len > 1
            && let Some(candidate) = input.get(..utf8_len)
            && str::from_utf8(candidate).is_ok()
        {
            candidate
        } else {
            &input[..1]
        };
        let mut bytes = [0u8; 4];
        bytes[..slice.len()].copy_from_slice(slice);
        let len_u8 = u8::try_from(slice.len()).expect("jump character length is 1..=4");
        let len = NonZeroU8::new(len_u8).expect("jump character is non-empty");
        Some(Self { bytes, len })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len.get())]
    }
}

impl Action {
    /// Returns whether this action finishes in [`Settings::apply`] or needs
    /// the pane grid.
    ///
    /// Twelve variants return [`ActionKind::Mode`]; the other 87 commands and
    /// three mouse drag actions return [`ActionKind::NeedsPane`].
    ///
    /// [`Settings::apply`]: crate::copy::Settings::apply
    ///
    /// ```
    /// use multiplexer_modes::copy::{Action, ActionKind};
    ///
    /// assert_eq!(Action::Cancel.kind(), ActionKind::Mode);
    /// assert_eq!(Action::SetMark.kind(), ActionKind::NeedsPane);
    /// ```
    #[expect(
        clippy::too_many_lines,
        reason = "exhaustive match over all 99 copy-mode actions"
    )]
    pub const fn kind(&self) -> ActionKind {
        match self {
            Self::Cancel
            | Self::LineNumbersOff
            | Self::LineNumbersOn
            | Self::LineNumbersToggle
            | Self::RefreshOff
            | Self::RefreshOn
            | Self::RefreshToggle
            | Self::ScrollExitOff
            | Self::ScrollExitOn
            | Self::ScrollExitToggle
            | Self::StopSelection
            | Self::TogglePosition => ActionKind::Mode,
            Self::AppendSelection
            | Self::AppendSelectionAndCancel
            | Self::BackToIndentation
            | Self::BeginSelection
            | Self::BottomLine
            | Self::ClearSelection
            | Self::CopyEndOfLine(_)
            | Self::CopyEndOfLineAndCancel(_)
            | Self::CopyLine(_)
            | Self::CopyLineAndCancel(_)
            | Self::CopyPipe(_)
            | Self::CopyPipeAndCancel(_)
            | Self::CopyPipeEndOfLine(_)
            | Self::CopyPipeEndOfLineAndCancel(_)
            | Self::CopyPipeLine(_)
            | Self::CopyPipeLineAndCancel(_)
            | Self::CopyPipeNoClear(_)
            | Self::CopySelection(_)
            | Self::CopySelectionAndCancel(_)
            | Self::CopySelectionNoClear(_)
            | Self::CursorCentreHorizontal
            | Self::CursorCentreVertical
            | Self::CursorDown
            | Self::CursorDownAndCancel
            | Self::CursorLeft
            | Self::CursorRight
            | Self::CursorUp
            | Self::EndOfLine
            | Self::GotoLine { .. }
            | Self::HalfpageDown
            | Self::HalfpageDownAndCancel
            | Self::HalfpageUp
            | Self::HistoryBottom
            | Self::HistoryTop
            | Self::JumpAgain
            | Self::JumpBackward { .. }
            | Self::JumpForward { .. }
            | Self::JumpReverse
            | Self::JumpToBackward { .. }
            | Self::JumpToForward { .. }
            | Self::JumpToMark
            | Self::MiddleLine
            | Self::MouseDragRelease { .. }
            | Self::MouseDragStart { .. }
            | Self::MouseDragUpdate { .. }
            | Self::NextMatchingBracket
            | Self::NextParagraph
            | Self::NextPrompt { .. }
            | Self::NextSpace
            | Self::NextSpaceEnd
            | Self::NextWord
            | Self::NextWordEnd
            | Self::OtherEnd
            | Self::PageDown
            | Self::PageDownAndCancel
            | Self::PageUp
            | Self::Pipe(_)
            | Self::PipeAndCancel(_)
            | Self::PipeNoClear(_)
            | Self::PreviousMatchingBracket
            | Self::PreviousParagraph
            | Self::PreviousPrompt { .. }
            | Self::PreviousSpace
            | Self::PreviousWord
            | Self::RecentreTopBottom
            | Self::RectangleOff
            | Self::RectangleOn
            | Self::RectangleToggle
            | Self::RefreshNow
            | Self::ScrollBottom
            | Self::ScrollDown
            | Self::ScrollDownAndCancel
            | Self::ScrollMiddle
            | Self::ScrollToMouse { .. }
            | Self::ScrollTop
            | Self::ScrollUp
            | Self::SearchAgain
            | Self::SearchBackward { .. }
            | Self::SearchBackwardIncremental(_)
            | Self::SearchBackwardText { .. }
            | Self::SearchForward { .. }
            | Self::SearchForwardIncremental(_)
            | Self::SearchForwardText { .. }
            | Self::SearchReverse
            | Self::SelectLine
            | Self::SelectWord
            | Self::SelectionMode { .. }
            | Self::SetMark
            | Self::StartOfLine
            | Self::TopLine => ActionKind::NeedsPane,
        }
    }

    /// Returns the [`CommandId`] for command actions, or `None` for mouse
    /// drags.
    #[expect(
        clippy::too_many_lines,
        reason = "exhaustive match over all 99 copy-mode actions"
    )]
    pub const fn command_id(&self) -> Option<CommandId> {
        match self {
            Self::AppendSelection => Some(CommandId::AppendSelection),
            Self::AppendSelectionAndCancel => Some(CommandId::AppendSelectionAndCancel),
            Self::BackToIndentation => Some(CommandId::BackToIndentation),
            Self::BeginSelection => Some(CommandId::BeginSelection),
            Self::BottomLine => Some(CommandId::BottomLine),
            Self::Cancel => Some(CommandId::Cancel),
            Self::ClearSelection => Some(CommandId::ClearSelection),
            Self::CopyEndOfLine(_) => Some(CommandId::CopyEndOfLine),
            Self::CopyEndOfLineAndCancel(_) => Some(CommandId::CopyEndOfLineAndCancel),
            Self::CopyLine(_) => Some(CommandId::CopyLine),
            Self::CopyLineAndCancel(_) => Some(CommandId::CopyLineAndCancel),
            Self::CopyPipe(_) => Some(CommandId::CopyPipe),
            Self::CopyPipeAndCancel(_) => Some(CommandId::CopyPipeAndCancel),
            Self::CopyPipeEndOfLine(_) => Some(CommandId::CopyPipeEndOfLine),
            Self::CopyPipeEndOfLineAndCancel(_) => Some(CommandId::CopyPipeEndOfLineAndCancel),
            Self::CopyPipeLine(_) => Some(CommandId::CopyPipeLine),
            Self::CopyPipeLineAndCancel(_) => Some(CommandId::CopyPipeLineAndCancel),
            Self::CopyPipeNoClear(_) => Some(CommandId::CopyPipeNoClear),
            Self::CopySelection(_) => Some(CommandId::CopySelection),
            Self::CopySelectionAndCancel(_) => Some(CommandId::CopySelectionAndCancel),
            Self::CopySelectionNoClear(_) => Some(CommandId::CopySelectionNoClear),
            Self::CursorCentreHorizontal => Some(CommandId::CursorCentreHorizontal),
            Self::CursorCentreVertical => Some(CommandId::CursorCentreVertical),
            Self::CursorDown => Some(CommandId::CursorDown),
            Self::CursorDownAndCancel => Some(CommandId::CursorDownAndCancel),
            Self::CursorLeft => Some(CommandId::CursorLeft),
            Self::CursorRight => Some(CommandId::CursorRight),
            Self::CursorUp => Some(CommandId::CursorUp),
            Self::EndOfLine => Some(CommandId::EndOfLine),
            Self::GotoLine { .. } => Some(CommandId::GotoLine),
            Self::HalfpageDown => Some(CommandId::HalfpageDown),
            Self::HalfpageDownAndCancel => Some(CommandId::HalfpageDownAndCancel),
            Self::HalfpageUp => Some(CommandId::HalfpageUp),
            Self::HistoryBottom => Some(CommandId::HistoryBottom),
            Self::HistoryTop => Some(CommandId::HistoryTop),
            Self::JumpAgain => Some(CommandId::JumpAgain),
            Self::JumpBackward { .. } => Some(CommandId::JumpBackward),
            Self::JumpForward { .. } => Some(CommandId::JumpForward),
            Self::JumpReverse => Some(CommandId::JumpReverse),
            Self::JumpToBackward { .. } => Some(CommandId::JumpToBackward),
            Self::JumpToForward { .. } => Some(CommandId::JumpToForward),
            Self::JumpToMark => Some(CommandId::JumpToMark),
            Self::LineNumbersOff => Some(CommandId::LineNumbersOff),
            Self::LineNumbersOn => Some(CommandId::LineNumbersOn),
            Self::LineNumbersToggle => Some(CommandId::LineNumbersToggle),
            Self::MiddleLine => Some(CommandId::MiddleLine),
            Self::MouseDragRelease { .. }
            | Self::MouseDragStart { .. }
            | Self::MouseDragUpdate { .. } => None,
            Self::NextMatchingBracket => Some(CommandId::NextMatchingBracket),
            Self::NextParagraph => Some(CommandId::NextParagraph),
            Self::NextPrompt { .. } => Some(CommandId::NextPrompt),
            Self::NextSpace => Some(CommandId::NextSpace),
            Self::NextSpaceEnd => Some(CommandId::NextSpaceEnd),
            Self::NextWord => Some(CommandId::NextWord),
            Self::NextWordEnd => Some(CommandId::NextWordEnd),
            Self::OtherEnd => Some(CommandId::OtherEnd),
            Self::PageDown => Some(CommandId::PageDown),
            Self::PageDownAndCancel => Some(CommandId::PageDownAndCancel),
            Self::PageUp => Some(CommandId::PageUp),
            Self::Pipe(_) => Some(CommandId::Pipe),
            Self::PipeAndCancel(_) => Some(CommandId::PipeAndCancel),
            Self::PipeNoClear(_) => Some(CommandId::PipeNoClear),
            Self::PreviousMatchingBracket => Some(CommandId::PreviousMatchingBracket),
            Self::PreviousParagraph => Some(CommandId::PreviousParagraph),
            Self::PreviousPrompt { .. } => Some(CommandId::PreviousPrompt),
            Self::PreviousSpace => Some(CommandId::PreviousSpace),
            Self::PreviousWord => Some(CommandId::PreviousWord),
            Self::RecentreTopBottom => Some(CommandId::RecentreTopBottom),
            Self::RectangleOff => Some(CommandId::RectangleOff),
            Self::RectangleOn => Some(CommandId::RectangleOn),
            Self::RectangleToggle => Some(CommandId::RectangleToggle),
            Self::RefreshNow => Some(CommandId::RefreshNow),
            Self::RefreshOff => Some(CommandId::RefreshOff),
            Self::RefreshOn => Some(CommandId::RefreshOn),
            Self::RefreshToggle => Some(CommandId::RefreshToggle),
            Self::ScrollBottom => Some(CommandId::ScrollBottom),
            Self::ScrollDown => Some(CommandId::ScrollDown),
            Self::ScrollDownAndCancel => Some(CommandId::ScrollDownAndCancel),
            Self::ScrollExitOff => Some(CommandId::ScrollExitOff),
            Self::ScrollExitOn => Some(CommandId::ScrollExitOn),
            Self::ScrollExitToggle => Some(CommandId::ScrollExitToggle),
            Self::ScrollMiddle => Some(CommandId::ScrollMiddle),
            Self::ScrollToMouse { .. } => Some(CommandId::ScrollToMouse),
            Self::ScrollTop => Some(CommandId::ScrollTop),
            Self::ScrollUp => Some(CommandId::ScrollUp),
            Self::SearchAgain => Some(CommandId::SearchAgain),
            Self::SearchBackward { .. } => Some(CommandId::SearchBackward),
            Self::SearchBackwardIncremental(_) => Some(CommandId::SearchBackwardIncremental),
            Self::SearchBackwardText { .. } => Some(CommandId::SearchBackwardText),
            Self::SearchForward { .. } => Some(CommandId::SearchForward),
            Self::SearchForwardIncremental(_) => Some(CommandId::SearchForwardIncremental),
            Self::SearchForwardText { .. } => Some(CommandId::SearchForwardText),
            Self::SearchReverse => Some(CommandId::SearchReverse),
            Self::SelectLine => Some(CommandId::SelectLine),
            Self::SelectWord => Some(CommandId::SelectWord),
            Self::SelectionMode { .. } => Some(CommandId::SelectionMode),
            Self::SetMark => Some(CommandId::SetMark),
            Self::StartOfLine => Some(CommandId::StartOfLine),
            Self::StopSelection => Some(CommandId::StopSelection),
            Self::TogglePosition => Some(CommandId::TogglePosition),
            Self::TopLine => Some(CommandId::TopLine),
        }
    }
}
