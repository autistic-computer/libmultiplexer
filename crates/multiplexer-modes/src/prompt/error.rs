use std::error::Error;
use std::fmt;

/// Which named limit was exceeded in a [`PromptError::LimitExceeded`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LimitKind {
    /// Prompt buffer or history entry exceeded [`PROMPT_BYTES_MAX`].
    ///
    /// [`PROMPT_BYTES_MAX`]: crate::prompt::PROMPT_BYTES_MAX
    PromptBytes,
    /// Prompt label exceeded [`LABEL_BYTES_MAX`].
    ///
    /// [`LABEL_BYTES_MAX`]: crate::prompt::LABEL_BYTES_MAX
    LabelBytes,
    /// Word-separator list exceeded [`WORD_SEPARATORS_BYTES_MAX`].
    ///
    /// [`WORD_SEPARATORS_BYTES_MAX`]: crate::prompt::WORD_SEPARATORS_BYTES_MAX
    WordSeparatorsBytes,
    /// History entry limit exceeded [`HISTORY_ENTRIES_MAX`].
    ///
    /// [`HISTORY_ENTRIES_MAX`]: crate::prompt::HISTORY_ENTRIES_MAX
    HistoryEntries,
    /// Step count was `0` or exceeded [`PROMPT_STEPS_MAX`].
    ///
    /// [`PROMPT_STEPS_MAX`]: crate::prompt::PROMPT_STEPS_MAX
    PromptSteps,
    /// Template or expanded command exceeded [`TEMPLATE_BYTES_MAX`].
    ///
    /// [`TEMPLATE_BYTES_MAX`]: crate::prompt::TEMPLATE_BYTES_MAX
    TemplateBytes,
    /// Pane count exceeded [`DISPLAY_PANES_MAX`].
    ///
    /// [`DISPLAY_PANES_MAX`]: crate::prompt::DISPLAY_PANES_MAX
    DisplayPanes,
}

impl LimitKind {
    /// Returns the recorded difference identifier when this limit differs from
    /// tmux, or `None`.
    ///
    /// Only [`LimitKind::HistoryEntries`] currently carries an identifier
    /// (`"limit.modes.prompt-history-entries"`).
    pub const fn quirk_id(self) -> Option<&'static str> {
        match self {
            Self::HistoryEntries => Some("limit.modes.prompt-history-entries"),
            Self::PromptBytes
            | Self::LabelBytes
            | Self::WordSeparatorsBytes
            | Self::PromptSteps
            | Self::TemplateBytes
            | Self::DisplayPanes => None,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::PromptBytes => "prompt bytes",
            Self::LabelBytes => "prompt label bytes",
            Self::WordSeparatorsBytes => "word separators bytes",
            Self::HistoryEntries => "prompt history entries",
            Self::PromptSteps => "prompt steps",
            Self::TemplateBytes => "template bytes",
            Self::DisplayPanes => "display panes",
        }
    }
}

/// Error returned when creating or driving a prompt, history or template.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptError {
    /// A byte length or count fell outside its named limit (or zero steps).
    LimitExceeded {
        kind: LimitKind,
        value: u32,
        max: u32,
    },
    /// Confirm key was not a single printable ASCII byte (`0x20..=0x7e`).
    InvalidConfirmKey,
    /// Prompt type name was neither `command` nor `search`.
    UnknownPromptType,
    /// A [`CommandPromptSequence`] method was called after it finished.
    ///
    /// [`CommandPromptSequence`]: crate::prompt::CommandPromptSequence
    SequenceFinished,
}

impl PromptError {
    /// Returns [`LimitKind::quirk_id`] for [`PromptError::LimitExceeded`], or
    /// `None` for other variants.
    pub const fn quirk_id(self) -> Option<&'static str> {
        match self {
            Self::LimitExceeded { kind, .. } => kind.quirk_id(),
            Self::InvalidConfirmKey | Self::UnknownPromptType | Self::SequenceFinished => None,
        }
    }
}

impl fmt::Display for PromptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitExceeded { kind, value, max } => {
                write!(f, "{} {value} exceeds maximum {max}", kind.label())
            }
            Self::InvalidConfirmKey => f.write_str("invalid confirm key"),
            Self::UnknownPromptType => f.write_str("unknown prompt type"),
            Self::SequenceFinished => f.write_str("prompt sequence already finished"),
        }
    }
}

impl Error for PromptError {}
