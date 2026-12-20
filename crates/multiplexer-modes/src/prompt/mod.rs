//! Command prompts, confirm prompts, history, templates and `display-panes`
//! keys.
//!
//! Start with [`Prompt`] for a single line editor, [`CommandPromptSequence`]
//! for multi-step `command-prompt` flows, [`ConfirmPrompt`] for
//! `confirm-before`, [`PromptHistory`] for command and search history, and
//! [`DisplayPanes`] for `display-panes` key selection.

mod cell;
mod confirm;
mod editor;
mod error;
mod history;
mod motion;
mod panes;
mod render;
mod template;
mod vi;

/// Maximum byte length of a prompt input buffer or history entry.
pub const PROMPT_BYTES_MAX: u32 = 65_536;
/// Maximum byte length of a prompt label.
pub const LABEL_BYTES_MAX: u32 = 65_536;
/// Maximum byte length of a prompt word-separator list.
pub const WORD_SEPARATORS_BYTES_MAX: u32 = 1_024;
/// Maximum stored entries per [`PromptType`] in [`PromptHistory`].
pub const HISTORY_ENTRIES_MAX: u32 = 4_096;
/// Maximum candidates accepted by [`Prompt::finish_completion`].
pub const COMPLETION_CANDIDATES_MAX: u32 = 4_096;
/// Maximum byte length of a word offered for tab completion.
pub const COMPLETION_WORD_BYTES_MAX: u32 = 63;
/// Maximum number of steps in a [`CommandPromptSequence`].
pub const PROMPT_STEPS_MAX: u32 = 64;
/// Maximum byte length of an input or expanded command template.
pub const TEMPLATE_BYTES_MAX: u32 = 1_048_576;
/// Maximum number of panes tracked by [`DisplayPanes`].
pub const DISPLAY_PANES_MAX: u32 = 1_024;

pub use cell::{Cell, format_key, parse_key, unicode_key};
pub use confirm::{ConfirmOutcome, ConfirmPrompt, DefaultConfirm};
pub use editor::{
    CompletionRequest, DEFAULT_WORD_SEPARATORS, IncrementalEvent, KeyMode, KeyOutcome, Prompt,
    PromptConfig, PromptFlags, PromptMode,
};
pub use error::{LimitKind, PromptError};
pub use history::{DEFAULT_HISTORY_LIMIT, PromptHistory, PromptType};
pub use panes::{DisplayPanes, DisplayPanesKeys, DisplayPanesOutcome, pane_display_key};
pub use render::{RenderMetrics, RenderedPrompt};
pub use template::{
    CommandPromptSequence, NumericPassThrough, PromptSplit, PromptStep, SequenceOutcome,
    build_prompt_steps, expand_template,
};

const _: () = {
    const fn assert_send_sync<T: Send + Sync + 'static>() {}
    assert_send_sync::<Cell>();
    assert_send_sync::<PromptFlags>();
    assert_send_sync::<PromptMode>();
    assert_send_sync::<KeyMode>();
    assert_send_sync::<PromptType>();
    assert_send_sync::<Prompt>();
    assert_send_sync::<KeyOutcome>();
    assert_send_sync::<CompletionRequest>();
    assert_send_sync::<IncrementalEvent>();
    assert_send_sync::<PromptHistory>();
    assert_send_sync::<PromptStep>();
    assert_send_sync::<PromptSplit>();
    assert_send_sync::<CommandPromptSequence>();
    assert_send_sync::<NumericPassThrough>();
    assert_send_sync::<SequenceOutcome>();
    assert_send_sync::<DefaultConfirm>();
    assert_send_sync::<ConfirmPrompt>();
    assert_send_sync::<ConfirmOutcome>();
    assert_send_sync::<DisplayPanesKeys>();
    assert_send_sync::<DisplayPanes>();
    assert_send_sync::<DisplayPanesOutcome>();
    assert_send_sync::<RenderMetrics>();
    assert_send_sync::<RenderedPrompt>();
    assert_send_sync::<PromptError>();
    assert_send_sync::<LimitKind>();
};
