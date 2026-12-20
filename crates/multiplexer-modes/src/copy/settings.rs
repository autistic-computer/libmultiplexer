use super::action::{Action, ActionKind, JumpChar, SelectionMode};

/// Backing source of a copy-mode or view-mode session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CopySource {
    /// Viewing the pane that entered copy mode; refresh is allowed.
    SamePane,
    /// Viewing another pane (`copy-mode -s`); refresh is disabled.
    OtherPane,
    /// Viewing command output in view mode; refresh is disabled.
    View,
}

/// Key style for copy mode, from the `mode-keys` window option.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModeKeys {
    /// Uses the `copy-mode` key table.
    Emacs,
    /// Uses the `copy-mode-vi` key table.
    Vi,
}

/// Which end of an active selection tracks cursor movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CursorDrag {
    /// Selection bounds stay fixed as the cursor moves.
    None,
    /// Cursor moves the end of the selection.
    EndSelection,
    /// Cursor moves the start of the selection.
    StartSelection,
}

/// Direction in which a word or line selection is being extended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineSelection {
    /// No directional word or line selection is active.
    None,
    /// Extending forward from the selection anchor.
    LeftRight,
    /// Extending backward from the selection anchor.
    RightLeft,
}

/// Per-mode override controlling whether copy-mode line numbers are shown.
///
/// Combined with [`Settings::line_numbers_option`] by
/// [`Settings::effective_line_numbers`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineNumbers {
    /// Hidden regardless of `copy-mode-line-numbers`.
    Off,
    /// Follow [`Settings::line_numbers_option`].
    FromOption,
    /// Show [`LineNumberMode::Default`] if the option is off; else follow it.
    ForcedDefault,
}

/// Numbering style for copy-mode line numbers (`copy-mode-line-numbers`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineNumberMode {
    /// No line numbers.
    Off,
    /// Distance from the start of the live screen (0 at the top of the screen).
    Default,
    /// 1-based line numbers from the top of scrollback.
    Absolute,
    /// Distance in lines from the cursor's row.
    Relative,
    /// Absolute number on the cursor's row, relative distance on all others.
    Hybrid,
}

/// Next viewport position for [`Action::RecentreTopBottom`].
///
/// Starts at `Middle` and cycles `Middle`, `Top`, `Bottom` while the cursor
/// stays on the same backing line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecentreState {
    Top,
    Middle,
    Bottom,
}

/// Direction and landing rule of a [`SavedJump`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JumpKind {
    /// Land on the next matching character to the right.
    Forward,
    /// Land on the previous matching character to the left.
    Backward,
    /// Stop one cell before the next match to the right.
    ToForward,
    /// Stop one cell after the previous match to the left.
    ToBackward,
}

/// Last character jump, reused by `jump-again` and `jump-reverse`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SavedJump {
    pub kind: JumpKind,
    pub character: JumpChar,
}

const _: () = assert!(size_of::<SavedJump>() <= 16);

/// Vertical direction of a copy-mode search.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchDirection {
    /// Backward into older history.
    Up,
    /// Forward toward newer output.
    Down,
}

/// Matching mode of a [`SavedSearch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchKind {
    /// Fixed substring match (`search-*-text` and incremental searches).
    Literal,
    /// Regular expression match (`search-forward` and `search-backward`).
    Regex,
}

/// Last search query and directions, reused by repeat search commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedSearch {
    /// Direction of the original search; `search-again` repeats this way.
    pub direction: SearchDirection,
    /// Direction of the most recent search step, updated by `search-reverse`.
    pub last_direction: SearchDirection,
    pub kind: SearchKind,
    pub text: Vec<u8>,
}

/// Copy-mode settings that do not depend on pane grid contents.
///
/// Holds the mode state that lives outside the host's screen buffer: key table
/// style, selection flags, scroll-exit, line numbers, refresh state, and the
/// last search and jump for repeat commands. [`Settings::new`] starts in Emacs
/// mode on [`CopySource::SamePane`] with [`LineNumbers::FromOption`] and
/// [`RecentreState::Middle`].
///
/// Pass decoded actions to [`Settings::apply`] first. It finishes the 12
/// [`ActionKind::Mode`] actions directly and returns `None` for the 87 grid
/// commands and three mouse drags so the host can carry them out with a copy of
/// these settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub source: CopySource,
    pub mode_keys: ModeKeys,
    pub cursor_drag: CursorDrag,
    pub line_selection: LineSelection,
    pub selection_mode: SelectionMode,
    /// Whether rectangular (block) selection is active.
    pub rectangle: bool,
    /// Exit copy mode when scrolling down reaches the bottom with no selection.
    pub scroll_exit: bool,
    /// Hide the top-right position indicator.
    pub hide_position: bool,
    pub line_numbers: LineNumbers,
    /// Value of the `copy-mode-line-numbers` window option.
    pub line_numbers_option: LineNumberMode,
    pub recentre_state: RecentreState,
    /// Whether the jump mark is set and visible.
    pub show_mark: bool,
    /// Whether periodic backing-pane refresh is turned on.
    pub refresh_active: bool,
    pub search: Option<SavedSearch>,
    pub jump: Option<SavedJump>,
}

/// Change produced by [`Settings::apply`] for a mode-only [`Action`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsChange {
    /// Action was handled with no state change (already set or disallowed).
    Unchanged,
    /// [`Action::Cancel`] requested exiting copy mode.
    Exited,
    /// [`Settings::scroll_exit`] changed to this value.
    ScrollExit(bool),
    /// [`Settings::refresh_active`] changed to this value.
    Refresh(bool),
    /// Line number override changed to `state`, resolving to `effective`.
    LineNumbers {
        state: LineNumbers,
        effective: LineNumberMode,
    },
    /// [`Settings::hide_position`] toggled to this value.
    HidePosition(bool),
    /// [`Action::StopSelection`] reset active drag, line selection or mode.
    SelectionStopped {
        previous_drag: CursorDrag,
        previous_line_selection: LineSelection,
        previous_mode: SelectionMode,
    },
}

const _: () = assert!(size_of::<SettingsChange>() <= 16);

#[derive(Clone, Copy)]
enum Switch {
    Off,
    On,
    Toggle,
}

impl Default for Settings {
    fn default() -> Self {
        Self::new()
    }
}

impl Settings {
    pub const fn new() -> Self {
        Self {
            source: CopySource::SamePane,
            mode_keys: ModeKeys::Emacs,
            cursor_drag: CursorDrag::None,
            line_selection: LineSelection::None,
            selection_mode: SelectionMode::Char,
            rectangle: false,
            scroll_exit: false,
            hide_position: false,
            line_numbers: LineNumbers::FromOption,
            line_numbers_option: LineNumberMode::Off,
            recentre_state: RecentreState::Middle,
            show_mark: false,
            refresh_active: false,
            search: None,
            jump: None,
        }
    }

    /// Returns initial settings for view mode: [`CopySource::View`] with
    /// [`LineNumbers::Off`].
    pub const fn view() -> Self {
        let mut settings = Self::new();
        settings.source = CopySource::View;
        settings.line_numbers = LineNumbers::Off;
        settings
    }

    /// Returns the active key table name: `b"copy-mode"` or `b"copy-mode-vi"`.
    pub const fn key_table(&self) -> &'static [u8] {
        match self.mode_keys {
            ModeKeys::Emacs => b"copy-mode",
            ModeKeys::Vi => b"copy-mode-vi",
        }
    }

    /// Returns `true` only when `source` is [`CopySource::SamePane`].
    ///
    /// tmux disallows refreshing another pane (`copy-mode -s`) or view
    /// mode, so [`Action::RefreshOn`] and [`Action::RefreshToggle`] have no
    /// effect when this returns `false`.
    pub const fn refresh_allowed(&self) -> bool {
        match self.source {
            CopySource::SamePane => true,
            CopySource::OtherPane | CopySource::View => false,
        }
    }

    /// Resolves `line_numbers` against `line_numbers_option` to the active
    /// numbering style.
    ///
    /// [`LineNumbers::Off`] always yields [`LineNumberMode::Off`],
    /// [`LineNumbers::FromOption`] returns `line_numbers_option`, and
    /// [`LineNumbers::ForcedDefault`] substitutes [`LineNumberMode::Default`]
    /// when `line_numbers_option` is [`LineNumberMode::Off`].
    pub const fn effective_line_numbers(&self) -> LineNumberMode {
        match self.line_numbers {
            LineNumbers::Off => LineNumberMode::Off,
            LineNumbers::FromOption => self.line_numbers_option,
            LineNumbers::ForcedDefault => match self.line_numbers_option {
                LineNumberMode::Off | LineNumberMode::Default => LineNumberMode::Default,
                LineNumberMode::Absolute => LineNumberMode::Absolute,
                LineNumberMode::Relative => LineNumberMode::Relative,
                LineNumberMode::Hybrid => LineNumberMode::Hybrid,
            },
        }
    }

    /// Returns `true` if [`Self::effective_line_numbers`] is not
    /// [`LineNumberMode::Off`].
    pub const fn line_numbers_active(&self) -> bool {
        match self.effective_line_numbers() {
            LineNumberMode::Off => false,
            LineNumberMode::Default
            | LineNumberMode::Absolute
            | LineNumberMode::Relative
            | LineNumberMode::Hybrid => true,
        }
    }

    /// Applies a mode-only [`Action`], returning `None` if it needs the pane.
    ///
    /// Returns `Some` if and only if `action.kind() == ActionKind::Mode` (the
    /// 12 mode actions). Returns `None` without modifying `self` for all 87
    /// grid commands and three mouse drag actions.
    ///
    /// Notable rules:
    ///
    /// - [`Action::Cancel`] returns `Some(SettingsChange::Exited)` without
    ///   mutating `self`; the caller pops copy mode from the pane's mode stack.
    /// - [`Action::RefreshOn`] and [`Action::RefreshToggle`] return
    ///   [`SettingsChange::Unchanged`] when [`Self::refresh_allowed`] is
    ///   `false`.
    /// - [`Action::LineNumbersOn`] and [`Action::LineNumbersToggle`] switch to
    ///   [`LineNumbers::ForcedDefault`] when `line_numbers_option` is
    ///   [`LineNumberMode::Off`].
    /// - [`Action::StopSelection`] resets `cursor_drag`, `line_selection` and
    ///   `selection_mode` (to [`SelectionMode::Char`]), returning
    ///   [`SettingsChange::Unchanged`] if already at those defaults.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_modes::copy::{
    ///     Action, LineNumberMode, LineNumbers, Settings, SettingsChange,
    /// };
    ///
    /// let mut settings = Settings::new();
    /// assert_eq!(
    ///     settings.apply(&Action::LineNumbersOn),
    ///     Some(SettingsChange::LineNumbers {
    ///         state: LineNumbers::ForcedDefault,
    ///         effective: LineNumberMode::Default,
    ///     }),
    /// );
    /// assert_eq!(
    ///     settings.apply(&Action::Cancel),
    ///     Some(SettingsChange::Exited),
    /// );
    /// assert_eq!(settings.apply(&Action::CursorDown), None);
    /// ```
    #[expect(
        clippy::too_many_lines,
        reason = "exhaustive match over all 99 copy-mode actions"
    )]
    pub fn apply(&mut self, action: &Action) -> Option<SettingsChange> {
        let result = match action {
            Action::Cancel => Some(SettingsChange::Exited),
            Action::LineNumbersOff => Some(self.apply_line_numbers(Switch::Off)),
            Action::LineNumbersOn => Some(self.apply_line_numbers(Switch::On)),
            Action::LineNumbersToggle => Some(self.apply_line_numbers(Switch::Toggle)),
            Action::RefreshOff => Some(self.apply_refresh(Switch::Off)),
            Action::RefreshOn => Some(self.apply_refresh(Switch::On)),
            Action::RefreshToggle => Some(self.apply_refresh(Switch::Toggle)),
            Action::ScrollExitOff => Some(self.apply_scroll_exit(Switch::Off)),
            Action::ScrollExitOn => Some(self.apply_scroll_exit(Switch::On)),
            Action::ScrollExitToggle => Some(self.apply_scroll_exit(Switch::Toggle)),
            Action::StopSelection => Some(self.apply_stop_selection()),
            Action::TogglePosition => Some(self.apply_toggle_position()),
            Action::AppendSelection
            | Action::AppendSelectionAndCancel
            | Action::BackToIndentation
            | Action::BeginSelection
            | Action::BottomLine
            | Action::ClearSelection
            | Action::CopyEndOfLine(_)
            | Action::CopyEndOfLineAndCancel(_)
            | Action::CopyLine(_)
            | Action::CopyLineAndCancel(_)
            | Action::CopyPipe(_)
            | Action::CopyPipeAndCancel(_)
            | Action::CopyPipeEndOfLine(_)
            | Action::CopyPipeEndOfLineAndCancel(_)
            | Action::CopyPipeLine(_)
            | Action::CopyPipeLineAndCancel(_)
            | Action::CopyPipeNoClear(_)
            | Action::CopySelection(_)
            | Action::CopySelectionAndCancel(_)
            | Action::CopySelectionNoClear(_)
            | Action::CursorCentreHorizontal
            | Action::CursorCentreVertical
            | Action::CursorDown
            | Action::CursorDownAndCancel
            | Action::CursorLeft
            | Action::CursorRight
            | Action::CursorUp
            | Action::EndOfLine
            | Action::GotoLine { .. }
            | Action::HalfpageDown
            | Action::HalfpageDownAndCancel
            | Action::HalfpageUp
            | Action::HistoryBottom
            | Action::HistoryTop
            | Action::JumpAgain
            | Action::JumpBackward { .. }
            | Action::JumpForward { .. }
            | Action::JumpReverse
            | Action::JumpToBackward { .. }
            | Action::JumpToForward { .. }
            | Action::JumpToMark
            | Action::MiddleLine
            | Action::MouseDragRelease { .. }
            | Action::MouseDragStart { .. }
            | Action::MouseDragUpdate { .. }
            | Action::NextMatchingBracket
            | Action::NextParagraph
            | Action::NextPrompt { .. }
            | Action::NextSpace
            | Action::NextSpaceEnd
            | Action::NextWord
            | Action::NextWordEnd
            | Action::OtherEnd
            | Action::PageDown
            | Action::PageDownAndCancel
            | Action::PageUp
            | Action::Pipe(_)
            | Action::PipeAndCancel(_)
            | Action::PipeNoClear(_)
            | Action::PreviousMatchingBracket
            | Action::PreviousParagraph
            | Action::PreviousPrompt { .. }
            | Action::PreviousSpace
            | Action::PreviousWord
            | Action::RecentreTopBottom
            | Action::RectangleOff
            | Action::RectangleOn
            | Action::RectangleToggle
            | Action::RefreshNow
            | Action::ScrollBottom
            | Action::ScrollDown
            | Action::ScrollDownAndCancel
            | Action::ScrollMiddle
            | Action::ScrollToMouse { .. }
            | Action::ScrollTop
            | Action::ScrollUp
            | Action::SearchAgain
            | Action::SearchBackward { .. }
            | Action::SearchBackwardIncremental(_)
            | Action::SearchBackwardText { .. }
            | Action::SearchForward { .. }
            | Action::SearchForwardIncremental(_)
            | Action::SearchForwardText { .. }
            | Action::SearchReverse
            | Action::SelectLine
            | Action::SelectWord
            | Action::SelectionMode { .. }
            | Action::SetMark
            | Action::StartOfLine
            | Action::TopLine => None,
        };
        assert_eq!(result.is_some(), matches!(action.kind(), ActionKind::Mode));
        result
    }

    fn apply_scroll_exit(&mut self, switch: Switch) -> SettingsChange {
        let next = match switch {
            Switch::Off => false,
            Switch::On => true,
            Switch::Toggle => !self.scroll_exit,
        };
        if self.scroll_exit == next {
            return SettingsChange::Unchanged;
        }
        self.scroll_exit = next;
        SettingsChange::ScrollExit(next)
    }

    fn apply_refresh(&mut self, switch: Switch) -> SettingsChange {
        let want_on = match switch {
            Switch::Off => false,
            Switch::On => true,
            Switch::Toggle => !self.refresh_active,
        };
        if want_on {
            if !self.refresh_allowed() || self.refresh_active {
                return SettingsChange::Unchanged;
            }
            self.refresh_active = true;
            return SettingsChange::Refresh(true);
        }
        if !self.refresh_active {
            return SettingsChange::Unchanged;
        }
        self.refresh_active = false;
        SettingsChange::Refresh(false)
    }

    fn apply_line_numbers(&mut self, switch: Switch) -> SettingsChange {
        let was_active = self.line_numbers_active();
        let (enabled, force) = match switch {
            Switch::Off => (false, false),
            Switch::On => (true, true),
            Switch::Toggle => (!was_active, true),
        };
        let target = if !enabled {
            LineNumbers::Off
        } else if force && matches!(self.line_numbers_option, LineNumberMode::Off) {
            LineNumbers::ForcedDefault
        } else {
            LineNumbers::FromOption
        };
        if self.line_numbers == target && was_active == enabled {
            return SettingsChange::Unchanged;
        }
        self.line_numbers = target;
        SettingsChange::LineNumbers {
            state: target,
            effective: self.effective_line_numbers(),
        }
    }

    fn apply_toggle_position(&mut self) -> SettingsChange {
        self.hide_position = !self.hide_position;
        SettingsChange::HidePosition(self.hide_position)
    }

    fn apply_stop_selection(&mut self) -> SettingsChange {
        let previous_drag = self.cursor_drag;
        let previous_line_selection = self.line_selection;
        let previous_mode = self.selection_mode;
        if matches!(previous_drag, CursorDrag::None)
            && matches!(previous_line_selection, LineSelection::None)
            && matches!(previous_mode, SelectionMode::Char)
        {
            return SettingsChange::Unchanged;
        }
        self.cursor_drag = CursorDrag::None;
        self.line_selection = LineSelection::None;
        self.selection_mode = SelectionMode::Char;
        SettingsChange::SelectionStopped {
            previous_drag,
            previous_line_selection,
            previous_mode,
        }
    }
}
