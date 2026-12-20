use multiplexer_text::key::KeyCode;

use super::editor::{
    CompletionRequest, IncrementalEvent, KeyMode, KeyOutcome, Prompt, PromptConfig, PromptFlags,
};
use super::error::{LimitKind, PromptError};
use super::history::{PromptHistory, PromptType};
use super::{LABEL_BYTES_MAX, PROMPT_BYTES_MAX, PROMPT_STEPS_MAX, TEMPLATE_BYTES_MAX};

/// Whether [`build_prompt_steps`] splits prompt labels and inputs on commas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptSplit {
    /// Split on `,` into up to [`PROMPT_STEPS_MAX`] steps (`command-prompt`).
    Comma,
    /// Keep `prompts` and `inputs` verbatim as one step (`command-prompt -l`).
    Literal,
}

/// One step's label and initial input for a [`CommandPromptSequence`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptStep {
    pub label: Vec<u8>,
    pub initial: Vec<u8>,
}

/// Result of [`CommandPromptSequence::preview_numeric_pass_through`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NumericPassThrough {
    /// The sequence consumes the key, is already finished, or its template
    /// fails to expand.
    HandlesKey,
    /// A non-digit closes a multi-step numeric prompt (or already-closed
    /// prompt) without running a command.
    MultiStep,
    /// A non-digit finishes the final numeric step with these answers and
    /// passes the key through.
    FinalStep(Vec<Vec<u8>>),
}

/// Result of feeding a key or completions to a [`CommandPromptSequence`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SequenceOutcome {
    /// Active step changed visibly; redraw.
    Changed,
    /// Key was absorbed with no visible change.
    Unchanged,
    /// Active step was accepted and the prompt moved to the next step.
    Advanced,
    /// Final step was accepted and the template expanded.
    ///
    /// `pass_through` is `true` when a [`PromptFlags::NUMERIC`] prompt closed
    /// on a non-digit key that your host should still route.
    Completed {
        answers: Vec<Vec<u8>>,
        command: Vec<u8>,
        pass_through: bool,
    },
    /// Sequence ended without running a command.
    Cancelled,
    /// Incremental prompt updated; `command` has `<prefix><text>` substituted.
    Incremental {
        prefix: u8,
        text: Vec<u8>,
        command: Vec<u8>,
    },
    /// `Tab` requested completions; call
    /// [`CommandPromptSequence::finish_completion`].
    Complete(CompletionRequest),
    /// Key was not handled, including a multi-step [`PromptFlags::NUMERIC`]
    /// pass-through.
    NotHandled,
    /// Input, completion or template expansion exceeded a limit.
    LimitExceeded,
}

/// Multi-step `command-prompt` runner that collects answers and expands a
/// command template.
///
/// Build the step list with [`build_prompt_steps`], create the sequence with
/// [`CommandPromptSequence::try_new`], and feed keys with
/// [`CommandPromptSequence::handle_key`]. For [`PromptFlags::INCREMENTAL`],
/// call [`CommandPromptSequence::incremental_start`] once after creation;
/// `Enter` and movement keys then close with [`SequenceOutcome::Cancelled`]
/// because edits already fire via [`SequenceOutcome::Incremental`].
///
/// Multi-step sequences with [`PromptFlags::KEY`] or [`PromptFlags::NUMERIC`]
/// close on step `0` (`Cancelled` or `NotHandled`) without advancing, matching
/// tmux. Once finished, further calls to `handle_key`, `finish_completion`
/// or `incremental_start` return [`PromptError::SequenceFinished`].
///
/// # Example
///
/// ```
/// use multiplexer_modes::prompt::{
///     CommandPromptSequence, DEFAULT_HISTORY_LIMIT, DEFAULT_WORD_SEPARATORS,
///     KeyMode, PromptFlags, PromptHistory, PromptSplit, PromptType,
///     SequenceOutcome, build_prompt_steps, parse_key,
/// };
///
/// let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT)?;
/// let steps = build_prompt_steps(
///     Some(b"key,val"),
///     Some(b"@a,1"),
///     Some(b"set -g %1 %2"),
///     PromptSplit::Comma,
/// )?;
/// let mut seq = CommandPromptSequence::try_new(
///     steps,
///     Some(b"set -g %1 %2"),
///     KeyMode::Emacs,
///     PromptType::Command,
///     PromptFlags::EMPTY,
///     DEFAULT_WORD_SEPARATORS,
/// )?;
///
/// let enter = parse_key(b"Enter").unwrap();
/// assert_eq!(
///     seq.handle_key(enter, &mut history, None)?,
///     SequenceOutcome::Advanced,
/// );
/// assert_eq!(seq.step(), 1);
/// assert_eq!(
///     seq.handle_key(enter, &mut history, None)?,
///     SequenceOutcome::Completed {
///         answers: vec![b"@a".to_vec(), b"1".to_vec()],
///         command: b"set -g @a 1".to_vec(),
///         pass_through: false,
///     },
/// );
/// # Ok::<(), multiplexer_modes::prompt::PromptError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandPromptSequence {
    prompt: Prompt,
    steps: Vec<PromptStep>,
    current: u32,
    answers: Vec<Vec<u8>>,
    template: Vec<u8>,
    finished: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QuoteMode {
    None,
    Single,
    Double,
}

/// Build [`PromptStep`] entries from `command-prompt` `-p`, `-I`, template and
/// `-l` arguments.
///
/// When `prompts` is `None`, derives `(<first-word>)` from `template` (up to
/// the first space or comma), or `:` when `template` is also `None`. With
/// [`PromptSplit::Comma`], splits `prompts` and `inputs` on `,`, appends a
/// space to every label except the default `:`, and pads missing inputs with
/// empty slices. With [`PromptSplit::Literal`], keeps both verbatim as one
/// step with no added space.
///
/// ```
/// use multiplexer_modes::prompt::{PromptSplit, build_prompt_steps};
///
/// let steps = build_prompt_steps(
///     Some(b"old,new"),
///     Some(b"foo"),
///     None,
///     PromptSplit::Comma,
/// )?;
/// assert_eq!(steps.len(), 2);
/// assert_eq!(steps[0].label, b"old ");
/// assert_eq!(steps[0].initial, b"foo");
/// assert_eq!(steps[1].label, b"new ");
/// assert_eq!(steps[1].initial, b"");
/// # Ok::<(), multiplexer_modes::prompt::PromptError>(())
/// ```
///
/// # Errors
///
/// Returns [`PromptError::LimitExceeded`] if the step count exceeds
/// [`PROMPT_STEPS_MAX`], any label exceeds [`LABEL_BYTES_MAX`], or any initial
/// input exceeds [`PROMPT_BYTES_MAX`].
pub fn build_prompt_steps(
    prompts: Option<&[u8]>,
    inputs: Option<&[u8]>,
    template: Option<&[u8]>,
    split: PromptSplit,
) -> Result<Vec<PromptStep>, PromptError> {
    let (raw_prompts, add_space) = match prompts {
        Some(custom) => (custom.to_vec(), true),
        None => match template {
            Some(tpl) => {
                let head_end = tpl
                    .iter()
                    .position(|&byte| byte == b' ' || byte == b',')
                    .unwrap_or(tpl.len());
                let mut label = Vec::with_capacity(head_end + 2);
                label.push(b'(');
                label.extend_from_slice(&tpl[..head_end]);
                label.push(b')');
                (label, true)
            }
            None => (b":".to_vec(), false),
        },
    };

    if split == PromptSplit::Literal {
        let initial = inputs.unwrap_or(b"");
        validate_step(&raw_prompts, initial)?;
        return Ok(vec![PromptStep {
            label: raw_prompts,
            initial: initial.to_vec(),
        }]);
    }

    let mut input_iter = inputs.map(|bytes| bytes.split(|&byte| byte == b','));
    let mut steps = Vec::new();
    for piece in raw_prompts.split(|&byte| byte == b',') {
        let count = u32::try_from(steps.len() + 1).unwrap_or(u32::MAX);
        if count > PROMPT_STEPS_MAX {
            return Err(PromptError::LimitExceeded {
                kind: LimitKind::PromptSteps,
                value: count,
                max: PROMPT_STEPS_MAX,
            });
        }
        let mut label = Vec::with_capacity(piece.len() + usize::from(add_space));
        label.extend_from_slice(piece);
        if add_space {
            label.push(b' ');
        }
        let initial = input_iter.as_mut().and_then(Iterator::next).unwrap_or(b"");
        validate_step(&label, initial)?;
        steps.push(PromptStep {
            label,
            initial: initial.to_vec(),
        });
    }
    Ok(steps)
}

/// Expand tmux command template placeholders using `answers`, one pass per
/// answer.
///
/// In pass `i` (`1..=9`), `%i` replaces every occurrence unescaped, `%i%`
/// replaces every occurrence with double-quote escaping (`"`, `\`, `$`, `;`,
/// `~` prefixed by `\`), `%%` replaces the first occurrence with single-quote
/// escaping (`'` becomes `'\''`), and `%%%` replaces the first occurrence with
/// double-quote escaping. Passes run in order, so a placeholder introduced by
/// an earlier answer is expanded by a later pass.
///
/// ```
/// use multiplexer_modes::prompt::expand_template;
///
/// assert_eq!(
///     expand_template(b"rename-window '%%'", &[b"a'b"])?,
///     b"rename-window 'a'\\''b'",
/// );
/// assert_eq!(
///     expand_template(b"set -g @v \"%1%\" %2", &[b"x$y", b"ok"])?,
///     b"set -g @v \"x\\$y\" ok",
/// );
/// # Ok::<(), multiplexer_modes::prompt::PromptError>(())
/// ```
///
/// # Errors
///
/// Returns [`PromptError::LimitExceeded`] with [`LimitKind::TemplateBytes`] if
/// `template` or any intermediate expansion exceeds [`TEMPLATE_BYTES_MAX`].
pub fn expand_template(template: &[u8], answers: &[&[u8]]) -> Result<Vec<u8>, PromptError> {
    let template_len = u32::try_from(template.len()).unwrap_or(u32::MAX);
    if template_len > TEMPLATE_BYTES_MAX {
        return Err(PromptError::LimitExceeded {
            kind: LimitKind::TemplateBytes,
            value: template_len,
            max: TEMPLATE_BYTES_MAX,
        });
    }
    let mut current = template.to_vec();
    for (index, &answer) in answers.iter().enumerate() {
        let pass_index = u32::try_from(index + 1).unwrap_or(u32::MAX);
        current = template_replace_once(&current, answer, pass_index)?;
    }
    Ok(current)
}

fn template_replace_once(
    template: &[u8],
    value: &[u8],
    pass_index: u32,
) -> Result<Vec<u8>, PromptError> {
    if !template.contains(&b'%') {
        return Ok(template.to_vec());
    }
    let mut output = Vec::with_capacity(template.len());
    let mut replaced = false;
    let mut index = 0usize;
    while index < template.len() {
        let ch = template[index];
        index += 1;
        if ch == b'%'
            && let Some((quote, next_index)) =
                match_placeholder(template, index, pass_index, &mut replaced)
        {
            index = next_index;
            append_quoted(&mut output, value, quote)?;
            continue;
        }
        push_checked(&mut output, ch)?;
    }
    Ok(output)
}

fn match_placeholder(
    template: &[u8],
    index: usize,
    pass_index: u32,
    replaced: &mut bool,
) -> Option<(QuoteMode, usize)> {
    let &next = template.get(index)?;
    if (b'1'..=b'9').contains(&next) && u32::from(next - b'0') == pass_index {
        let mut cursor = index + 1;
        let quote = if template.get(cursor) == Some(&b'%') {
            cursor += 1;
            QuoteMode::Double
        } else {
            QuoteMode::None
        };
        return Some((quote, cursor));
    }
    if next == b'%' && !*replaced {
        *replaced = true;
        let mut cursor = index + 1;
        let quote = if template.get(cursor) == Some(&b'%') {
            cursor += 1;
            QuoteMode::Double
        } else {
            QuoteMode::Single
        };
        return Some((quote, cursor));
    }
    None
}

fn append_quoted(output: &mut Vec<u8>, value: &[u8], quote: QuoteMode) -> Result<(), PromptError> {
    const DQUOTE_SPECIAL: &[u8] = b"\"\\$;~";
    for &byte in value {
        match quote {
            QuoteMode::None => push_checked(output, byte)?,
            QuoteMode::Single => {
                if byte == b'\'' {
                    for &escaped in b"'\\''" {
                        push_checked(output, escaped)?;
                    }
                } else {
                    push_checked(output, byte)?;
                }
            }
            QuoteMode::Double => {
                if DQUOTE_SPECIAL.contains(&byte) {
                    push_checked(output, b'\\')?;
                }
                push_checked(output, byte)?;
            }
        }
    }
    Ok(())
}

fn push_checked(output: &mut Vec<u8>, byte: u8) -> Result<(), PromptError> {
    let next_len = u32::try_from(output.len() + 1).unwrap_or(u32::MAX);
    if next_len > TEMPLATE_BYTES_MAX {
        return Err(PromptError::LimitExceeded {
            kind: LimitKind::TemplateBytes,
            value: next_len,
            max: TEMPLATE_BYTES_MAX,
        });
    }
    output.push(byte);
    Ok(())
}

fn validate_step(label: &[u8], initial: &[u8]) -> Result<(), PromptError> {
    let label_len = u32::try_from(label.len()).unwrap_or(u32::MAX);
    if label_len > LABEL_BYTES_MAX {
        return Err(PromptError::LimitExceeded {
            kind: LimitKind::LabelBytes,
            value: label_len,
            max: LABEL_BYTES_MAX,
        });
    }
    let initial_len = u32::try_from(initial.len()).unwrap_or(u32::MAX);
    if initial_len > PROMPT_BYTES_MAX {
        return Err(PromptError::LimitExceeded {
            kind: LimitKind::PromptBytes,
            value: initial_len,
            max: PROMPT_BYTES_MAX,
        });
    }
    Ok(())
}

impl CommandPromptSequence {
    /// Creates a sequence of `1` to [`PROMPT_STEPS_MAX`] steps using
    /// `template` (defaulting to `b"%1"` when `None`).
    ///
    /// Validates every step up front so advancing between steps cannot fail.
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::LimitExceeded`] if `steps` is empty or exceeds
    /// [`PROMPT_STEPS_MAX`], any step exceeds [`LABEL_BYTES_MAX`] or
    /// [`PROMPT_BYTES_MAX`], `template` exceeds [`TEMPLATE_BYTES_MAX`], or
    /// `word_separators` exceeds [`WORD_SEPARATORS_BYTES_MAX`].
    ///
    /// [`WORD_SEPARATORS_BYTES_MAX`]: crate::prompt::WORD_SEPARATORS_BYTES_MAX
    pub fn try_new(
        steps: Vec<PromptStep>,
        template: Option<&[u8]>,
        key_mode: KeyMode,
        prompt_type: PromptType,
        flags: PromptFlags,
        word_separators: &[u8],
    ) -> Result<Self, PromptError> {
        let step_count = u32::try_from(steps.len()).unwrap_or(u32::MAX);
        if step_count == 0 || step_count > PROMPT_STEPS_MAX {
            return Err(PromptError::LimitExceeded {
                kind: LimitKind::PromptSteps,
                value: step_count,
                max: PROMPT_STEPS_MAX,
            });
        }
        for step in &steps {
            validate_step(&step.label, &step.initial)?;
        }
        let template_bytes = template.unwrap_or(b"%1");
        let tpl_len = u32::try_from(template_bytes.len()).unwrap_or(u32::MAX);
        if tpl_len > TEMPLATE_BYTES_MAX {
            return Err(PromptError::LimitExceeded {
                kind: LimitKind::TemplateBytes,
                value: tpl_len,
                max: TEMPLATE_BYTES_MAX,
            });
        }
        let prompt = Prompt::try_new(&PromptConfig {
            label: &steps[0].label,
            initial: &steps[0].initial,
            key_mode,
            prompt_type,
            flags,
            word_separators,
        })?;
        Ok(Self {
            prompt,
            steps,
            current: 0,
            answers: Vec::new(),
            template: template_bytes.to_vec(),
            finished: false,
        })
    }

    pub const fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    pub const fn prompt_mut(&mut self) -> &mut Prompt {
        &mut self.prompt
    }

    pub const fn is_finished(&self) -> bool {
        self.finished
    }

    /// Returns the 0-based index of the active step.
    pub const fn step(&self) -> u32 {
        self.current
    }

    pub fn step_count(&self) -> u32 {
        u32::try_from(self.steps.len()).expect("steps bounded by PROMPT_STEPS_MAX")
    }

    pub fn answers(&self) -> &[Vec<u8>] {
        &self.answers
    }

    /// Returns the initial incremental event and its expanded command, or
    /// `None` if this sequence is not [`PromptFlags::INCREMENTAL`].
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::SequenceFinished`] if the sequence already
    /// ended, or [`PromptError::LimitExceeded`] with
    /// [`LimitKind::TemplateBytes`] if expansion exceeds
    /// [`TEMPLATE_BYTES_MAX`].
    pub fn incremental_start(&self) -> Result<Option<(IncrementalEvent, Vec<u8>)>, PromptError> {
        if self.finished {
            return Err(PromptError::SequenceFinished);
        }
        let Some(event) = self.prompt.incremental_start() else {
            return Ok(None);
        };
        let command = self.expand_incremental(event.prefix, &event.text)?;
        Ok(Some((event, command)))
    }

    /// Checks without mutating state whether `key` will close a numeric prompt
    /// and pass through to normal key routing.
    ///
    /// Useful when your host needs to reserve command queue space before
    /// calling [`CommandPromptSequence::handle_key`].
    pub fn preview_numeric_pass_through(&self, key: KeyCode) -> NumericPassThrough {
        if self.finished {
            return NumericPassThrough::HandlesKey;
        }
        if self.prompt.is_closed() {
            return NumericPassThrough::MultiStep;
        }
        if !self.prompt.is_numeric_pass_through_key(key) {
            return NumericPassThrough::HandlesKey;
        }
        if self.prompt.flags().contains(PromptFlags::INCREMENTAL) {
            return NumericPassThrough::HandlesKey;
        }
        let next = self.current.saturating_add(1);
        if (next as usize) < self.steps.len() {
            return NumericPassThrough::MultiStep;
        }
        let mut answers = self.answers.clone();
        answers.push(self.prompt.text_bytes());
        let refs: Vec<&[u8]> = answers.iter().map(Vec::as_slice).collect();
        if expand_template(&self.template, &refs).is_err() {
            return NumericPassThrough::HandlesKey;
        }
        NumericPassThrough::FinalStep(answers)
    }

    /// Feeds one key to the active step, advancing steps or expanding the
    /// template on the final step.
    ///
    /// If template expansion on the final step exceeds [`TEMPLATE_BYTES_MAX`],
    /// the sequence finishes and returns [`SequenceOutcome::LimitExceeded`].
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::SequenceFinished`] if the sequence already
    /// ended.
    pub fn handle_key(
        &mut self,
        key: KeyCode,
        history: &mut PromptHistory,
        paste_top: Option<&[u8]>,
    ) -> Result<SequenceOutcome, PromptError> {
        if self.finished {
            return Err(PromptError::SequenceFinished);
        }
        let outcome = self.prompt.handle_key(key, history, paste_top);
        Ok(self.map_outcome(outcome))
    }

    /// Supplies completion candidates for the active step after
    /// [`SequenceOutcome::Complete`].
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::SequenceFinished`] if the sequence already
    /// ended.
    pub fn finish_completion(
        &mut self,
        candidates: &[&[u8]],
    ) -> Result<SequenceOutcome, PromptError> {
        if self.finished {
            return Err(PromptError::SequenceFinished);
        }
        let outcome = self.prompt.finish_completion(candidates);
        Ok(self.map_outcome(outcome))
    }

    fn map_outcome(&mut self, outcome: KeyOutcome) -> SequenceOutcome {
        let mapped = match outcome {
            KeyOutcome::Changed => SequenceOutcome::Changed,
            KeyOutcome::Unchanged => SequenceOutcome::Unchanged,
            KeyOutcome::Complete(request) => SequenceOutcome::Complete(request),
            KeyOutcome::NotHandled => SequenceOutcome::NotHandled,
            KeyOutcome::LimitExceeded => SequenceOutcome::LimitExceeded,
            KeyOutcome::Cancelled => {
                self.finished = true;
                SequenceOutcome::Cancelled
            }
            KeyOutcome::Move(_) => {
                self.prompt.close();
                self.finished = true;
                SequenceOutcome::Cancelled
            }
            KeyOutcome::Incremental { prefix, text } => {
                let Ok(command) = self.expand_incremental(prefix, &text) else {
                    return SequenceOutcome::LimitExceeded;
                };
                SequenceOutcome::Incremental {
                    prefix,
                    text,
                    command,
                }
            }
            KeyOutcome::Accepted(text) => self.accept_step(text, false),
            KeyOutcome::AcceptedNotHandled(text) => self.accept_step(text, true),
        };
        assert_eq!(self.finished, self.prompt.is_closed());
        assert!(
            self.answers.len() <= self.steps.len(),
            "answers {} exceeded steps {}",
            self.answers.len(),
            self.steps.len()
        );
        mapped
    }

    fn accept_step(&mut self, text: Vec<u8>, pass_through: bool) -> SequenceOutcome {
        if self.prompt.flags().contains(PromptFlags::INCREMENTAL) {
            self.prompt.close();
            self.finished = true;
            return SequenceOutcome::Cancelled;
        }
        let next = self.current.saturating_add(1);
        if (next as usize) < self.steps.len() {
            if self.prompt.flags().contains(PromptFlags::KEY) {
                self.prompt.close();
                self.finished = true;
                return SequenceOutcome::Cancelled;
            }
            if self.prompt.flags().contains(PromptFlags::NUMERIC) {
                self.prompt.close();
                self.finished = true;
                return SequenceOutcome::NotHandled;
            }
            self.answers.push(text);
            self.current = next;
            let step = &self.steps[next as usize];
            self.prompt
                .update(&step.label, &step.initial)
                .expect("step validated at sequence construction");
            return SequenceOutcome::Advanced;
        }
        self.answers.push(text);
        self.finished = true;
        let refs: Vec<&[u8]> = self.answers.iter().map(Vec::as_slice).collect();
        let Ok(command) = expand_template(&self.template, &refs) else {
            return SequenceOutcome::LimitExceeded;
        };
        SequenceOutcome::Completed {
            answers: self.answers.clone(),
            command,
            pass_through,
        }
    }

    fn expand_incremental(&self, prefix: u8, text: &[u8]) -> Result<Vec<u8>, PromptError> {
        let mut combined = Vec::with_capacity(text.len() + 1);
        combined.push(prefix);
        combined.extend_from_slice(text);
        let mut refs: Vec<&[u8]> = self.answers.iter().map(Vec::as_slice).collect();
        refs.push(&combined);
        expand_template(&self.template, &refs)
    }
}
