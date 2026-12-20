use multiplexer_text::key::KeyCode;

use super::LABEL_BYTES_MAX;
use super::editor::{
    DEFAULT_WORD_SEPARATORS, KeyMode, KeyOutcome, Prompt, PromptConfig, PromptFlags,
};
use super::error::{LimitKind, PromptError};
use super::history::{PromptHistory, PromptType};

/// Whether pressing `Enter` at a [`ConfirmPrompt`] confirms or declines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DefaultConfirm {
    No,
    Yes,
}

/// Result of feeding a key to a [`ConfirmPrompt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConfirmOutcome {
    /// The key did not resolve the prompt; keep waiting for another key.
    Pending,
    /// The confirm key was pressed, or `Enter` with [`DefaultConfirm::Yes`].
    Confirmed,
    /// The prompt was declined, cancelled or was already closed.
    Declined,
}

/// Single-key confirmation prompt implementing tmux's `confirm-before`.
///
/// Wraps a [`Prompt`] with [`PromptFlags::SINGLE`]. Pressing the configured
/// confirm key (default `y`), or `Enter` / keypad `Enter` when
/// [`DefaultConfirm::Yes`] is set, closes the prompt with
/// [`ConfirmOutcome::Confirmed`]. Any other accepted key or cancellation
/// closes it with [`ConfirmOutcome::Declined`]; non-character keys such as
/// arrows leave it open with [`ConfirmOutcome::Pending`].
///
/// # Example
///
/// ```
/// use multiplexer_modes::prompt::{
///     ConfirmOutcome, ConfirmPrompt, DefaultConfirm, parse_key,
/// };
///
/// let mut confirm = ConfirmPrompt::try_new(
///     None,
///     DefaultConfirm::No,
///     None,
///     b"kill-pane",
/// )?;
/// assert_eq!(confirm.prompt().label(), b"Confirm 'kill-pane'? (y/n) ");
/// assert_eq!(
///     confirm.handle_key(parse_key(b"Up").unwrap()),
///     ConfirmOutcome::Pending,
/// );
/// assert_eq!(
///     confirm.handle_key(parse_key(b"y").unwrap()),
///     ConfirmOutcome::Confirmed,
/// );
/// # Ok::<(), multiplexer_modes::prompt::PromptError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmPrompt {
    prompt: Prompt,
    confirm_key: u8,
    default_confirm: DefaultConfirm,
}

impl ConfirmPrompt {
    /// Builds a confirmation prompt for `command_name`.
    ///
    /// `confirm_key` defaults to `b'y'` when `None`; when `Some`, it must be a
    /// single printable ASCII byte (`0x20..=0x7e`). When `custom_prompt` is
    /// `Some`, the label is `<custom_prompt> `; otherwise it is
    /// `Confirm '<command_name>'? (<key>/n) `.
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::InvalidConfirmKey`] if `confirm_key` is not one
    /// printable ASCII byte, or [`PromptError::LimitExceeded`] with
    /// [`LimitKind::LabelBytes`] if the resulting label exceeds
    /// [`LABEL_BYTES_MAX`].
    pub fn try_new(
        confirm_key: Option<&[u8]>,
        default_confirm: DefaultConfirm,
        custom_prompt: Option<&[u8]>,
        command_name: &[u8],
    ) -> Result<Self, PromptError> {
        let key_byte = match confirm_key {
            None => b'y',
            Some([single]) if *single > 31 && *single < 127 => *single,
            Some(_) => return Err(PromptError::InvalidConfirmKey),
        };

        let label = if let Some(text) = custom_prompt {
            let mut out = Vec::with_capacity(text.len() + 1);
            out.extend_from_slice(text);
            out.push(b' ');
            out
        } else {
            let mut out = Vec::with_capacity(command_name.len() + 18);
            out.extend_from_slice(b"Confirm '");
            out.extend_from_slice(command_name);
            out.extend_from_slice(b"'? (");
            out.push(key_byte);
            out.extend_from_slice(b"/n) ");
            out
        };

        let label_len = u32::try_from(label.len()).unwrap_or(u32::MAX);
        if label_len > LABEL_BYTES_MAX {
            return Err(PromptError::LimitExceeded {
                kind: LimitKind::LabelBytes,
                value: label_len,
                max: LABEL_BYTES_MAX,
            });
        }

        let prompt = Prompt::try_new(&PromptConfig {
            label: &label,
            initial: b"",
            key_mode: KeyMode::Emacs,
            prompt_type: PromptType::Command,
            flags: PromptFlags::SINGLE,
            word_separators: DEFAULT_WORD_SEPARATORS,
        })?;

        Ok(Self {
            prompt,
            confirm_key: key_byte,
            default_confirm,
        })
    }

    pub const fn confirm_key(&self) -> u8 {
        self.confirm_key
    }

    pub const fn default_confirm(&self) -> DefaultConfirm {
        self.default_confirm
    }

    pub const fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    pub const fn prompt_mut(&mut self) -> &mut Prompt {
        &mut self.prompt
    }

    /// Feeds one key to the prompt and returns whether it confirmed, declined
    /// or is still waiting.
    ///
    /// Returns [`ConfirmOutcome::Declined`] immediately if the prompt is
    /// already closed. Modifier bits such as `Meta` on an ASCII confirm key
    /// are ignored, matching tmux's single-key prompt.
    pub fn handle_key(&mut self, key: KeyCode) -> ConfirmOutcome {
        if self.prompt.is_closed() {
            return ConfirmOutcome::Declined;
        }
        let mut empty_history =
            PromptHistory::try_new(0).expect("zero history limit is always valid");
        match self.prompt.handle_key(key, &mut empty_history, None) {
            KeyOutcome::Accepted(text) => {
                let first = text.first().copied();
                if first == Some(self.confirm_key)
                    || (first == Some(b'\r') && self.default_confirm == DefaultConfirm::Yes)
                {
                    ConfirmOutcome::Confirmed
                } else {
                    ConfirmOutcome::Declined
                }
            }
            KeyOutcome::Cancelled | KeyOutcome::NotHandled => ConfirmOutcome::Declined,
            KeyOutcome::Changed
            | KeyOutcome::Unchanged
            | KeyOutcome::AcceptedNotHandled(_)
            | KeyOutcome::Incremental { .. }
            | KeyOutcome::Move(_)
            | KeyOutcome::Complete(_)
            | KeyOutcome::LimitExceeded => ConfirmOutcome::Pending,
        }
    }
}
