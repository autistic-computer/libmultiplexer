use std::ops::{BitAnd, BitOr};

use multiplexer_text::key::{BSPACE, CTRL, KeyCode, MASK_KEY, META};

use super::cell::{
    Cell, KEY_DC, KEY_DOWN, KEY_END, KEY_HOME, KEY_LEFT, KEY_NPAGE, KEY_PPAGE, KEY_RIGHT, KEY_UP,
    MASK_FLAGS, VI, cells_from_bytes, cells_from_paste, decode_unicode_key, format_key, is_bspace,
    is_unicode_raw, translate_keypad,
};
use super::error::{LimitKind, PromptError};
use super::history::{PromptHistory, PromptType};
use super::motion::{
    ForwardWordStyle, backward_word, completion_word_bounds, end_word, forward_word,
};
use super::render::{
    RenderMetrics, RenderedPrompt, completion_click_index, compute_layout, cursor_from_click,
    render_into,
};
use super::vi::{ViTranslation, translate_vi_command, translate_vi_insert};
use super::{
    COMPLETION_CANDIDATES_MAX, COMPLETION_WORD_BYTES_MAX, LABEL_BYTES_MAX, PROMPT_BYTES_MAX,
    WORD_SEPARATORS_BYTES_MAX,
};

/// Default ASCII punctuation treated as word boundaries (`word-separators`).
pub const DEFAULT_WORD_SEPARATORS: &[u8] = b"!\"#$%&'()*+,-./:;<=>?@[\\]^`{|}~";

/// Editing key bindings for a [`Prompt`], matching tmux's `status-keys`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyMode {
    Emacs,
    Vi,
}

/// Active editing sub-mode of a [`Prompt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptMode {
    Emacs,
    ViInsert,
    ViCommand,
}

/// Bitflags controlling how a [`Prompt`] reads, formats and closes on input.
///
/// Mirrors tmux's `PROMPT_*` flags. Combine flags with `|` or
/// [`PromptFlags::union`]. Flags marked as caller metadata are stored and
/// formatted by [`PromptFlags::format_into`] for your host to inspect rather
/// than acted on by [`Prompt::handle_key`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PromptFlags(u32);

impl PromptFlags {
    /// No flags set.
    pub const EMPTY: Self = Self(0);
    /// Accept after one character key (`command-prompt -1`, `confirm-before`).
    pub const SINGLE: Self = Self(0x0001);
    /// Accept only digits; close and pass through on any other key (`-N`).
    pub const NUMERIC: Self = Self(0x0002);
    /// Emit [`KeyOutcome::Incremental`] on each edit (`command-prompt -i`).
    pub const INCREMENTAL: Self = Self(0x0004);
    /// Caller metadata: initial text was not format-expanded.
    pub const NOFORMAT: Self = Self(0x0008);
    /// Accept a single key as its tmux key name (`command-prompt -k`).
    pub const KEY: Self = Self(0x0010);
    /// Caller metadata: auto-accept a single-key prompt.
    pub const ACCEPT: Self = Self(0x0020);
    /// Insert the next key literally; set by `C-v` and cleared after one key.
    pub const QUOTENEXT: Self = Self(0x0040);
    /// Cancel when Backspace is pressed on an empty buffer (`-e`).
    pub const BSPACE_EXIT: Self = Self(0x0080);
    /// Caller metadata: do not freeze the client while open (`-C`).
    pub const NOFREEZE: Self = Self(0x0100);
    /// Vi prompt is in command mode; kept in sync with [`Prompt::mode`].
    pub const COMMAND_MODE: Self = Self(0x0200);
    /// Caller metadata: prompt is attached to a pane (`command-prompt -P`).
    pub const IS_PANE: Self = Self(0x0400);
    /// Caller metadata: prompt was opened by a mode such as a chooser.
    pub const IS_MODE: Self = Self(0x0800);
    /// Keep `Left` and `Right` editing the cursor in an `INCREMENTAL` prompt.
    pub const EDIT_ARROWS: Self = Self(0x1000);
    const ALL_BITS: u32 = 0x1fff;

    pub const fn empty() -> Self {
        Self::EMPTY
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Builds flags from raw bits, discarding bits outside the 13 defined
    /// flags.
    pub const fn from_bits_truncate(bits: u32) -> Self {
        Self(bits & Self::ALL_BITS)
    }

    /// Returns `true` if every bit set in `other` is also set in `self`.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    /// Appends tmux's comma-separated flag names (such as `SINGLE,NOFORMAT`)
    /// to `output`.
    ///
    /// Does not clear `output` before appending, and writes nothing when
    /// empty.
    pub fn format_into(self, output: &mut Vec<u8>) {
        const NAMES: [(PromptFlags, &[u8]); 13] = [
            (PromptFlags::SINGLE, b"SINGLE"),
            (PromptFlags::NUMERIC, b"NUMERIC"),
            (PromptFlags::INCREMENTAL, b"INCREMENTAL"),
            (PromptFlags::NOFORMAT, b"NOFORMAT"),
            (PromptFlags::KEY, b"KEY"),
            (PromptFlags::ACCEPT, b"ACCEPT"),
            (PromptFlags::QUOTENEXT, b"QUOTENEXT"),
            (PromptFlags::BSPACE_EXIT, b"BSPACE_EXIT"),
            (PromptFlags::NOFREEZE, b"NOFREEZE"),
            (PromptFlags::COMMAND_MODE, b"COMMANDMODE"),
            (PromptFlags::IS_PANE, b"ISPANE"),
            (PromptFlags::IS_MODE, b"ISMODE"),
            (PromptFlags::EDIT_ARROWS, b"EDITARROWS"),
        ];
        let mut first = true;
        for (flag, name) in NAMES {
            if self.contains(flag) {
                if !first {
                    output.push(b',');
                }
                output.extend_from_slice(name);
                first = false;
            }
        }
    }
}

impl BitOr for PromptFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitAnd for PromptFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

/// Configuration passed to [`Prompt::try_new`].
///
/// All byte slices are raw bytes with no UTF-8 requirement. When `flags`
/// includes [`PromptFlags::INCREMENTAL`], `initial` is saved as
/// [`Prompt::last_input`] and the editing buffer starts empty; otherwise
/// `initial` fills the buffer with the cursor at the end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptConfig<'src> {
    pub label: &'src [u8],
    pub initial: &'src [u8],
    pub key_mode: KeyMode,
    pub prompt_type: PromptType,
    pub flags: PromptFlags,
    /// ASCII bytes treated as word boundaries; see
    /// [`DEFAULT_WORD_SEPARATORS`].
    pub word_separators: &'src [u8],
}

/// Word under the cursor that a [`Prompt`] asked the caller to complete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionRequest {
    word: Vec<u8>,
    at_start: bool,
}

impl CompletionRequest {
    pub fn word(&self) -> &[u8] {
        &self.word
    }

    /// Whether the word is the first thing on the line.
    ///
    /// The first word completes to a command name or a command alias. A
    /// later word, or a first word behind leading spaces, also completes to
    /// an option name or a layout name, so pass those candidates to
    /// [`Prompt::finish_completion`] only when this returns `false`.
    pub const fn at_start(&self) -> bool {
        self.at_start
    }

    pub fn into_word(self) -> Vec<u8> {
        self.word
    }
}

/// Payload emitted by a [`PromptFlags::INCREMENTAL`] prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncrementalEvent {
    /// Direction byte: `b'='` for start or edit, `b'-'` for `C-r`, `b'+'` for
    /// `C-s`.
    pub prefix: u8,
    pub text: Vec<u8>,
}

/// Result of feeding a key, click or completion list to a [`Prompt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    /// Visible buffer, cursor, mode or completion list changed; redraw.
    Changed,
    /// Key or click was absorbed with no visible change.
    Unchanged,
    /// Prompt closed with the accepted text (or key name for
    /// [`PromptFlags::KEY`]).
    Accepted(Vec<u8>),
    /// [`PromptFlags::NUMERIC`] prompt closed on a non-digit; pass the key on.
    AcceptedNotHandled(Vec<u8>),
    /// Prompt closed without accepting (`Escape`, `C-c`, `C-g`, or empty
    /// Backspace with [`PromptFlags::BSPACE_EXIT`]).
    Cancelled,
    /// Incremental prompt updated; `prefix` is `b'='`, `b'-'` (`C-r`) or
    /// `b'+'` (`C-s`).
    Incremental { prefix: u8, text: Vec<u8> },
    /// Incremental prompt received a navigation key (`Up`, `Down`, `PageUp`,
    /// `PageDown`, or `Left`/`Right` without [`PromptFlags::EDIT_ARROWS`]).
    Move(Vec<u8>),
    /// `Tab` requested completions; supply candidates to
    /// [`Prompt::finish_completion`].
    Complete(CompletionRequest),
    /// Prompt is closed, click was out of bounds, or no completion was
    /// pending.
    NotHandled,
    /// Input, paste or candidate list exceeded a limit; the buffer is
    /// unchanged.
    LimitExceeded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingCompletion {
    first: u32,
    last: u32,
    word: Vec<u8>,
}

/// Interactive single-line prompt editor implementing tmux's status and
/// pane prompt.
///
/// Supports emacs and vi (`ViInsert` and `ViCommand`) bindings, word motion,
/// command and search history via [`PromptHistory`], `Tab` completion via
/// [`Prompt::finish_completion`], `C-v` literal quoting, `C-y` paste, mouse
/// clicks and horizontal scrolling via [`Prompt::render`] or
/// [`Prompt::render_into`].
///
/// Feed keys with [`Prompt::handle_key`]. When it returns
/// [`KeyOutcome::Complete`], call [`Prompt::finish_completion`] before the
/// next key; the next [`Prompt::handle_key`] clears any pending or displayed
/// completions. For [`PromptFlags::INCREMENTAL`], call
/// [`Prompt::incremental_start`] once after creation to get the initial `=`
/// event.
///
/// # Example
///
/// ```
/// use multiplexer_modes::prompt::{
///     DEFAULT_HISTORY_LIMIT, DEFAULT_WORD_SEPARATORS, KeyMode, KeyOutcome,
///     Prompt, PromptConfig, PromptFlags, PromptHistory, PromptType,
///     parse_key,
/// };
///
/// let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT)?;
/// let mut prompt = Prompt::try_new(&PromptConfig {
///     label: b":",
///     initial: b"new-window",
///     key_mode: KeyMode::Emacs,
///     prompt_type: PromptType::Command,
///     flags: PromptFlags::EMPTY,
///     word_separators: DEFAULT_WORD_SEPARATORS,
/// })?;
///
/// let view = prompt.render(20);
/// assert_eq!(view.bytes, b":new-window");
/// assert_eq!(view.cursor_column, 11);
///
/// let outcome =
///     prompt.handle_key(parse_key(b"Enter").unwrap(), &mut history, None);
/// assert_eq!(outcome, KeyOutcome::Accepted(b"new-window".to_vec()));
/// assert!(prompt.is_closed());
/// # Ok::<(), multiplexer_modes::prompt::PromptError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    label: Vec<u8>,
    buffer: Vec<Cell>,
    buffer_bytes: u32,
    cursor: u32,
    last: Option<Vec<u8>>,
    mode: PromptMode,
    prompt_type: PromptType,
    flags: PromptFlags,
    word_separators: Vec<u8>,
    closed: bool,
    history_index: [u32; 2],
    copied: Option<Vec<Cell>>,
    complete_list: Vec<Vec<u8>>,
    complete_display: Option<Vec<u8>>,
    pending_completion: Option<PendingCompletion>,
}

impl Prompt {
    /// Creates a new prompt from `config`, placing the cursor at the end of
    /// the initial buffer.
    ///
    /// Clears [`PromptFlags::COMMAND_MODE`] when `config.key_mode` is
    /// [`KeyMode::Emacs`]. When [`PromptFlags::INCREMENTAL`] is set, stores
    /// `config.initial` as [`Prompt::last_input`] and starts with an empty
    /// buffer.
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::LimitExceeded`] if `label` exceeds
    /// [`LABEL_BYTES_MAX`], `word_separators` exceeds
    /// [`WORD_SEPARATORS_BYTES_MAX`], or `initial` exceeds
    /// [`PROMPT_BYTES_MAX`].
    pub fn try_new(config: &PromptConfig<'_>) -> Result<Self, PromptError> {
        validate_slice_len(config.label, LABEL_BYTES_MAX, LimitKind::LabelBytes)?;
        validate_slice_len(
            config.word_separators,
            WORD_SEPARATORS_BYTES_MAX,
            LimitKind::WordSeparatorsBytes,
        )?;
        let (buffer, buffer_bytes, last) = if config.flags.contains(PromptFlags::INCREMENTAL) {
            validate_slice_len(config.initial, PROMPT_BYTES_MAX, LimitKind::PromptBytes)?;
            (Vec::new(), 0, Some(config.initial.to_vec()))
        } else {
            let (cells, bytes) = cells_from_bytes(config.initial, PROMPT_BYTES_MAX)?;
            (cells, bytes, None)
        };
        let cursor = u32::try_from(buffer.len()).expect("prompt length fits in u32");
        let mut flags = config.flags;
        let mode = match config.key_mode {
            KeyMode::Emacs => {
                flags.remove(PromptFlags::COMMAND_MODE);
                PromptMode::Emacs
            }
            KeyMode::Vi => {
                if flags.contains(PromptFlags::COMMAND_MODE) {
                    PromptMode::ViCommand
                } else {
                    PromptMode::ViInsert
                }
            }
        };
        Ok(Self {
            label: config.label.to_vec(),
            buffer,
            buffer_bytes,
            cursor,
            last,
            mode,
            prompt_type: config.prompt_type,
            flags,
            word_separators: config.word_separators.to_vec(),
            closed: false,
            history_index: [0, 0],
            copied: None,
            complete_list: Vec::new(),
            complete_display: None,
            pending_completion: None,
        })
    }

    /// Replaces the label and input buffer, resetting cursor, history
    /// position, closed state and completions.
    ///
    /// Leaves `self` untouched on error.
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::LimitExceeded`] if `label` exceeds
    /// [`LABEL_BYTES_MAX`] or `initial` exceeds [`PROMPT_BYTES_MAX`].
    pub fn update(&mut self, label: &[u8], initial: &[u8]) -> Result<(), PromptError> {
        validate_slice_len(label, LABEL_BYTES_MAX, LimitKind::LabelBytes)?;
        let (cells, bytes) = cells_from_bytes(initial, PROMPT_BYTES_MAX)?;
        self.label.clear();
        self.label.extend_from_slice(label);
        self.buffer = cells;
        self.buffer_bytes = bytes;
        self.cursor = u32::try_from(self.buffer.len()).expect("prompt length fits in u32");
        self.history_index = [0, 0];
        self.closed = false;
        self.clear_complete();
        Ok(())
    }

    /// Returns the initial `b'='` event for a [`PromptFlags::INCREMENTAL`]
    /// prompt, or `None` for other prompts.
    pub fn incremental_start(&self) -> Option<IncrementalEvent> {
        if self.flags.contains(PromptFlags::INCREMENTAL) {
            Some(IncrementalEvent {
                prefix: b'=',
                text: self.text_bytes(),
            })
        } else {
            None
        }
    }

    /// Marks the prompt closed and clears any pending or displayed
    /// completions.
    pub fn close(&mut self) {
        self.closed = true;
        self.clear_complete();
    }

    pub fn label(&self) -> &[u8] {
        &self.label
    }

    pub fn cells(&self) -> &[Cell] {
        &self.buffer
    }

    /// Writes the prompt buffer bytes into `output`, clearing `output` first.
    ///
    /// Stops at the first NUL byte (`0x00`), matching tmux's C string
    /// handling.
    pub fn write_text(&self, output: &mut Vec<u8>) {
        output.clear();
        output.reserve(self.buffer_bytes as usize);
        for cell in &self.buffer {
            let bytes = cell.bytes();
            if let Some(nul) = bytes.iter().position(|&byte| byte == 0) {
                output.extend_from_slice(&bytes[..nul]);
                break;
            }
            output.extend_from_slice(bytes);
        }
    }

    /// Returns the prompt buffer bytes up to the first NUL byte (`0x00`).
    pub fn text_bytes(&self) -> Vec<u8> {
        let mut output = Vec::with_capacity(self.buffer_bytes as usize);
        self.write_text(&mut output);
        output
    }

    /// Returns the cursor position as a cell index into [`Prompt::cells`].
    pub const fn cursor(&self) -> u32 {
        self.cursor
    }

    pub const fn mode(&self) -> PromptMode {
        self.mode
    }

    pub const fn prompt_type(&self) -> PromptType {
        self.prompt_type
    }

    pub const fn flags(&self) -> PromptFlags {
        self.flags
    }

    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    /// Returns the 1-based history cursor for `prompt_type`, or `0` when not
    /// browsing history.
    pub const fn history_index(&self, prompt_type: PromptType) -> u32 {
        self.history_index[prompt_type.slot()]
    }

    /// Returns the saved initial input of an incremental prompt for
    /// `C-r`/`C-s` recall.
    pub fn last_input(&self) -> Option<&[u8]> {
        self.last.as_deref()
    }

    /// Returns the cells last killed by `C-w`, which `C-y` pastes ahead of
    /// `paste_top`.
    pub fn copied(&self) -> Option<&[Cell]> {
        self.copied.as_deref()
    }

    /// Returns the sorted completion candidates currently displayed after the
    /// cursor.
    pub fn completions(&self) -> &[Vec<u8>] {
        &self.complete_list
    }

    /// Returns the space-prefixed inline completion display string, if any.
    pub fn completion_display(&self) -> Option<&[u8]> {
        self.complete_display.as_deref()
    }

    /// Renders the prompt with its stored label into a terminal line of
    /// `width` columns.
    ///
    /// Scrolls horizontally to keep the cursor in view, displays control bytes
    /// as `^X`, shows `^` at the cursor during [`PromptFlags::QUOTENEXT`], and
    /// appends inline completions when the cursor is at the end.
    pub fn render(&self, width: u32) -> RenderedPrompt {
        self.render_with_label(&self.label, width)
    }

    /// Same as [`Prompt::render`], but draws `label` instead of the stored
    /// label.
    pub fn render_with_label(&self, label: &[u8], width: u32) -> RenderedPrompt {
        let mut bytes = Vec::new();
        let metrics = self.render_into(label, width, &mut bytes);
        RenderedPrompt {
            bytes,
            cursor_column: metrics.cursor_column,
            completion_start: metrics.completion_start,
        }
    }

    /// Same as [`Prompt::render_with_label`], clearing and writing into
    /// `output`.
    pub fn render_into(&self, label: &[u8], width: u32, output: &mut Vec<u8>) -> RenderMetrics {
        render_into(
            label,
            &self.buffer,
            self.cursor,
            self.flags.contains(PromptFlags::QUOTENEXT),
            self.complete_display.as_deref(),
            width,
            output,
        )
    }

    /// Handles a mouse click at 0-based terminal `column` within `width`
    /// columns.
    ///
    /// Clicking a displayed completion candidate while the cursor is at the
    /// end of the buffer replaces the current word with that candidate and a
    /// trailing space. Otherwise the click moves the cursor and clears
    /// completions. Returns [`KeyOutcome::NotHandled`] if closed or
    /// `column >= width`.
    pub fn click(&mut self, column: u32, width: u32) -> KeyOutcome {
        if self.closed || column >= width {
            return KeyOutcome::NotHandled;
        }
        let quote_next = self.flags.contains(PromptFlags::QUOTENEXT);
        let layout = compute_layout(
            &self.label,
            &self.buffer,
            self.cursor,
            quote_next,
            self.complete_display.as_deref(),
            width,
        );
        if layout.input_width == 0 {
            return KeyOutcome::Unchanged;
        }
        if self.cursor as usize == self.buffer.len()
            && let Some(item_index) = completion_click_index(
                &self.complete_list,
                self.complete_display.as_deref(),
                layout,
                column,
            )
        {
            let mut replacement = self.complete_list[item_index].clone();
            replacement.push(b' ');
            return self.apply_click_completion(&replacement);
        }
        let next_cursor = cursor_from_click(&self.buffer, layout, quote_next, column);
        if next_cursor == self.cursor {
            return KeyOutcome::Unchanged;
        }
        self.cursor = next_cursor;
        self.clear_complete();
        KeyOutcome::Changed
    }

    pub(crate) fn is_numeric_pass_through_key(&self, key: KeyCode) -> bool {
        if self.closed || self.flags.contains(PromptFlags::KEY) {
            return false;
        }
        if !self.flags.contains(PromptFlags::NUMERIC) {
            return false;
        }
        let raw = translate_keypad(key.raw() & !MASK_FLAGS);
        !(u64::from(b'0')..=u64::from(b'9')).contains(&raw)
    }

    /// Processes one keystroke in the active editing or flag mode.
    ///
    /// Clears any pending or displayed completions at the start of every call
    /// and translates unmodified keypad keys to ASCII. Accepted non-empty text
    /// on `Enter` is appended to `history`. `C-y` (and vi `p`) pastes
    /// [`Prompt::copied`] if present, otherwise `paste_top` up to the first
    /// non-printable ASCII byte outside valid UTF-8. `Tab` in
    /// [`PromptType::Command`] on a non-empty word of at most
    /// [`COMPLETION_WORD_BYTES_MAX`] bytes returns [`KeyOutcome::Complete`].
    pub fn handle_key(
        &mut self,
        key: KeyCode,
        history: &mut PromptHistory,
        paste_top: Option<&[u8]>,
    ) -> KeyOutcome {
        if self.closed {
            return KeyOutcome::NotHandled;
        }
        let had_completions = !self.complete_list.is_empty();
        self.clear_complete();

        if self.flags.contains(PromptFlags::KEY) {
            let mut formatted = Vec::new();
            format_key(key, &mut formatted);
            self.closed = true;
            return KeyOutcome::Accepted(formatted);
        }

        let raw = translate_keypad(key.raw() & !MASK_FLAGS);

        if self.flags.contains(PromptFlags::NUMERIC) {
            if (u64::from(b'0')..=u64::from(b'9')).contains(&raw) {
                return self.append_key(raw);
            }
            self.closed = true;
            return KeyOutcome::AcceptedNotHandled(self.text_bytes());
        }

        if self.flags.contains(PromptFlags::SINGLE) || self.flags.contains(PromptFlags::QUOTENEXT) {
            return self.handle_single_or_quote(raw, had_completions);
        }

        match self.mode {
            PromptMode::Emacs => self.process_key(raw, had_completions, history, paste_top),
            PromptMode::ViInsert => {
                let mut command_mode = false;
                let translation = translate_vi_insert(raw, &mut self.cursor, &mut command_mode);
                if command_mode {
                    self.set_vi_command_mode(true);
                }
                self.finish_vi_translation(translation, had_completions, history, paste_top)
            }
            PromptMode::ViCommand => {
                let mut command_mode = true;
                let translation = translate_vi_command(raw, &mut command_mode);
                if !command_mode {
                    self.set_vi_command_mode(false);
                }
                self.finish_vi_translation(translation, had_completions, history, paste_top)
            }
        }
    }

    /// Completes the word requested by the last [`KeyOutcome::Complete`]
    /// against `candidates`.
    ///
    /// Keeps candidates starting with the requested word, deduplicates and
    /// sorts them. One match replaces the word with `<candidate> `; multiple
    /// matches with a longer common prefix extend the word to that prefix;
    /// otherwise the matches are stored in [`Prompt::completions`] for inline
    /// display and click selection.
    ///
    /// Returns [`KeyOutcome::NotHandled`] if no completion is pending or the
    /// prompt is closed, [`KeyOutcome::Unchanged`] if nothing matches, and
    /// [`KeyOutcome::LimitExceeded`] (consuming the pending request while
    /// leaving the buffer unchanged) if `candidates.len()` exceeds
    /// [`COMPLETION_CANDIDATES_MAX`] or the replacement would exceed
    /// [`PROMPT_BYTES_MAX`].
    ///
    /// ```
    /// use multiplexer_modes::prompt::{
    ///     DEFAULT_HISTORY_LIMIT, DEFAULT_WORD_SEPARATORS, KeyMode,
    ///     KeyOutcome, Prompt, PromptConfig, PromptFlags, PromptHistory,
    ///     PromptType, parse_key,
    /// };
    ///
    /// let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT)?;
    /// let mut prompt = Prompt::try_new(&PromptConfig {
    ///     label: b":",
    ///     initial: b"set-",
    ///     key_mode: KeyMode::Emacs,
    ///     prompt_type: PromptType::Command,
    ///     flags: PromptFlags::EMPTY,
    ///     word_separators: DEFAULT_WORD_SEPARATORS,
    /// })?;
    ///
    /// let KeyOutcome::Complete(req) =
    ///     prompt.handle_key(parse_key(b"Tab").unwrap(), &mut history, None)
    /// else {
    ///     unreachable!();
    /// };
    /// assert_eq!(req.word(), b"set-");
    /// assert_eq!(
    ///     prompt.finish_completion(&[b"set-option", b"set-environment"]),
    ///     KeyOutcome::Changed,
    /// );
    /// assert_eq!(
    ///     prompt.completions(),
    ///     &[b"set-environment".to_vec(), b"set-option".to_vec()],
    /// );
    /// assert_eq!(prompt.render(24).bytes, b":set- set-environment se");
    /// # Ok::<(), multiplexer_modes::prompt::PromptError>(())
    /// ```
    pub fn finish_completion(&mut self, candidates: &[&[u8]]) -> KeyOutcome {
        let Some(pending) = self.pending_completion.take() else {
            return KeyOutcome::NotHandled;
        };
        if self.closed {
            return KeyOutcome::NotHandled;
        }
        if candidates.len() > COMPLETION_CANDIDATES_MAX as usize {
            return KeyOutcome::LimitExceeded;
        }
        let mut matched: Vec<Vec<u8>> = Vec::new();
        for &candidate in candidates {
            if candidate.starts_with(&pending.word)
                && !matched
                    .iter()
                    .any(|existing| existing.as_slice() == candidate)
            {
                matched.push(candidate.to_vec());
            }
        }
        if matched.is_empty() {
            return KeyOutcome::Unchanged;
        }
        crate::small_sort::sort_stable(&mut matched);

        let replacement = if matched.len() == 1 {
            let mut single = matched[0].clone();
            single.push(b' ');
            Some(single)
        } else {
            let prefix = longest_common_prefix(&matched);
            if prefix == pending.word {
                None
            } else {
                Some(prefix)
            }
        };

        let Some(text) = replacement else {
            if matched.len() > 1 {
                self.store_completions(matched);
                return KeyOutcome::Changed;
            }
            return KeyOutcome::Unchanged;
        };

        if !self.replace_cell_range(pending.first, pending.last, &text) {
            return KeyOutcome::LimitExceeded;
        }
        self.changed_outcome(b'=')
    }

    fn set_vi_command_mode(&mut self, enabled: bool) {
        if enabled {
            self.mode = PromptMode::ViCommand;
            self.flags.insert(PromptFlags::COMMAND_MODE);
        } else {
            self.mode = PromptMode::ViInsert;
            self.flags.remove(PromptFlags::COMMAND_MODE);
        }
    }

    fn finish_vi_translation(
        &mut self,
        translation: ViTranslation,
        had_completions: bool,
        history: &mut PromptHistory,
        paste_top: Option<&[u8]>,
    ) -> KeyOutcome {
        match translation {
            ViTranslation::Drop { redraw } => {
                if redraw || had_completions {
                    KeyOutcome::Changed
                } else {
                    KeyOutcome::Unchanged
                }
            }
            ViTranslation::Append { key } => self.append_key(key),
            ViTranslation::Process { key, redraw } => {
                self.process_key(key, redraw || had_completions, history, paste_top)
            }
        }
    }

    fn handle_single_or_quote(&mut self, raw: u64, had_completions: bool) -> KeyOutcome {
        let base = raw & MASK_KEY;
        let adjusted = if is_bspace(raw) {
            0x7f
        } else if base > 0x7f {
            if !is_unicode_raw(raw) {
                return if had_completions {
                    KeyOutcome::Changed
                } else {
                    KeyOutcome::Unchanged
                };
            }
            base
        } else if (raw & CTRL) != 0 {
            raw & 0x1f
        } else {
            base
        };
        self.flags.remove(PromptFlags::QUOTENEXT);
        self.append_key(adjusted)
    }

    fn process_key(
        &mut self,
        key: u64,
        redraw: bool,
        history: &mut PromptHistory,
        paste_top: Option<&[u8]>,
    ) -> KeyOutcome {
        if self.is_incremental_move(key) {
            return KeyOutcome::Move(self.text_bytes());
        }
        if let Some(outcome) = self.process_navigation_key(key, redraw) {
            return outcome;
        }
        if let Some(outcome) = self.process_edit_key(key, redraw, history, paste_top) {
            return outcome;
        }
        self.process_control_key(key, redraw, history)
    }

    fn is_incremental_move(&self, key: u64) -> bool {
        if !self.flags.contains(PromptFlags::INCREMENTAL) {
            return false;
        }
        match key {
            KEY_UP | KEY_DOWN | KEY_PPAGE | KEY_NPAGE => true,
            KEY_LEFT | KEY_RIGHT => !self.flags.contains(PromptFlags::EDIT_ARROWS),
            _ => false,
        }
    }

    fn process_navigation_key(&mut self, key: u64, redraw: bool) -> Option<KeyOutcome> {
        let size = u32::try_from(self.buffer.len()).expect("prompt length fits in u32");
        let ctrl_a = u64::from(b'a') | CTRL;
        let ctrl_b = u64::from(b'b') | CTRL;
        let ctrl_e = u64::from(b'e') | CTRL;
        let ctrl_f = u64::from(b'f') | CTRL;

        if key == KEY_LEFT || key == ctrl_b {
            let moved = self.cursor > 0;
            if moved {
                self.cursor -= 1;
            }
            return Some(outcome_if(moved || redraw));
        }
        if key == KEY_RIGHT || key == ctrl_f {
            let moved = self.cursor < size;
            if moved {
                self.cursor += 1;
            }
            return Some(outcome_if(moved || redraw));
        }
        if key == KEY_HOME || key == ctrl_a {
            let moved = self.cursor != 0;
            self.cursor = 0;
            return Some(outcome_if(moved || redraw));
        }
        if key == KEY_END || key == ctrl_e {
            let moved = self.cursor != size;
            self.cursor = size;
            return Some(outcome_if(moved || redraw));
        }
        self.process_word_motion_key(key)
    }

    fn process_word_motion_key(&mut self, key: u64) -> Option<KeyOutcome> {
        let ctrl_left = KEY_LEFT | CTRL;
        let ctrl_right = KEY_RIGHT | CTRL;
        let meta_b = u64::from(b'b') | META;
        let meta_f = u64::from(b'f') | META;

        if key == ctrl_right || key == meta_f {
            self.cursor = forward_word(
                &self.buffer,
                self.cursor,
                ForwardWordStyle::Emacs,
                &self.word_separators,
            );
            return Some(self.changed_outcome(b'='));
        }
        if key == (u64::from(b'E') | VI) {
            self.cursor = end_word(&self.buffer, self.cursor, b"");
            return Some(self.changed_outcome(b'='));
        }
        if key == (u64::from(b'e') | VI) {
            self.cursor = end_word(&self.buffer, self.cursor, &self.word_separators);
            return Some(self.changed_outcome(b'='));
        }
        if key == (u64::from(b'W') | VI) {
            self.cursor = forward_word(&self.buffer, self.cursor, ForwardWordStyle::Vi, b"");
            return Some(self.changed_outcome(b'='));
        }
        if key == (u64::from(b'w') | VI) {
            self.cursor = forward_word(
                &self.buffer,
                self.cursor,
                ForwardWordStyle::Vi,
                &self.word_separators,
            );
            return Some(self.changed_outcome(b'='));
        }
        if key == (u64::from(b'B') | VI) {
            self.cursor = backward_word(&self.buffer, self.cursor, b"");
            return Some(self.changed_outcome(b'='));
        }
        if key == ctrl_left || key == meta_b {
            self.cursor = backward_word(&self.buffer, self.cursor, &self.word_separators);
            return Some(self.changed_outcome(b'='));
        }
        None
    }

    fn process_edit_key(
        &mut self,
        key: u64,
        redraw: bool,
        history: &PromptHistory,
        paste_top: Option<&[u8]>,
    ) -> Option<KeyOutcome> {
        let size = u32::try_from(self.buffer.len()).expect("prompt length fits in u32");
        let ctrl_d = u64::from(b'd') | CTRL;
        let ctrl_h = u64::from(b'h') | CTRL;
        let ctrl_k = u64::from(b'k') | CTRL;
        let ctrl_n = u64::from(b'n') | CTRL;
        let ctrl_p = u64::from(b'p') | CTRL;
        let ctrl_t = u64::from(b't') | CTRL;
        let ctrl_u = u64::from(b'u') | CTRL;
        let ctrl_w = u64::from(b'w') | CTRL;
        let ctrl_y = u64::from(b'y') | CTRL;

        if key == u64::from(b'\t') {
            return Some(self.start_completion(redraw));
        }
        if key == BSPACE || key == ctrl_h {
            if self.flags.contains(PromptFlags::BSPACE_EXIT) && size == 0 {
                self.closed = true;
                return Some(KeyOutcome::Cancelled);
            }
            if self.cursor != 0 {
                self.cursor -= 1;
                let removed = self.buffer.remove(self.cursor as usize);
                self.buffer_bytes -= u32::from(removed.len_bytes());
                return Some(self.changed_outcome(b'='));
            }
            return Some(outcome_if(redraw));
        }
        if key == KEY_DC || key == ctrl_d {
            if self.cursor != size {
                let removed = self.buffer.remove(self.cursor as usize);
                self.buffer_bytes -= u32::from(removed.len_bytes());
                return Some(self.changed_outcome(b'='));
            }
            return Some(outcome_if(redraw));
        }
        if key == ctrl_u {
            self.buffer.clear();
            self.buffer_bytes = 0;
            self.cursor = 0;
            return Some(self.changed_outcome(b'='));
        }
        if key == ctrl_k {
            if self.cursor < size {
                self.truncate_from(self.cursor as usize);
                return Some(self.changed_outcome(b'='));
            }
            return Some(outcome_if(redraw));
        }
        if key == ctrl_w {
            return Some(self.kill_word());
        }
        if key == KEY_UP || key == ctrl_p {
            return Some(self.history_step_up(history, redraw));
        }
        if key == KEY_DOWN || key == ctrl_n {
            return Some(self.history_step_down(history));
        }
        if key == ctrl_y {
            return Some(self.paste(paste_top, redraw));
        }
        if key == ctrl_t {
            return Some(self.transpose(size, redraw));
        }
        None
    }

    fn process_control_key(
        &mut self,
        key: u64,
        redraw: bool,
        history: &mut PromptHistory,
    ) -> KeyOutcome {
        let ctrl_c = u64::from(b'c') | CTRL;
        let ctrl_g = u64::from(b'g') | CTRL;
        let ctrl_r = u64::from(b'r') | CTRL;
        let ctrl_s = u64::from(b's') | CTRL;
        let ctrl_v = u64::from(b'v') | CTRL;
        let ctrl_lbracket = u64::from(b'[') | CTRL;

        if key == u64::from(b'\r') || key == u64::from(b'\n') {
            let text = self.text_bytes();
            if !text.is_empty() {
                history
                    .add(self.prompt_type, &text)
                    .expect("prompt buffer is within PROMPT_BYTES_MAX");
            }
            self.closed = true;
            return KeyOutcome::Accepted(text);
        }
        if key == 0x1b || key == ctrl_lbracket || key == ctrl_c || key == ctrl_g {
            self.closed = true;
            return KeyOutcome::Cancelled;
        }
        if key == ctrl_r || key == ctrl_s {
            if !self.flags.contains(PromptFlags::INCREMENTAL) {
                return outcome_if(redraw);
            }
            let prefix = if self.buffer.is_empty() {
                let last = self.last.clone().unwrap_or_default();
                let (cells, bytes) =
                    cells_from_bytes(&last, PROMPT_BYTES_MAX).expect("saved input fits limit");
                self.buffer = cells;
                self.buffer_bytes = bytes;
                self.cursor = u32::try_from(self.buffer.len()).expect("prompt length fits in u32");
                b'='
            } else if key == ctrl_r {
                b'-'
            } else {
                b'+'
            };
            return self.changed_outcome(prefix);
        }
        if key == ctrl_v {
            self.flags.insert(PromptFlags::QUOTENEXT);
            return KeyOutcome::Changed;
        }
        self.append_key(key)
    }

    fn append_key(&mut self, key: u64) -> KeyOutcome {
        let cell = if key <= 0x7f {
            let byte = u8::try_from(key).expect("ASCII key fits in u8");
            let width = if byte <= 0x1f || byte == 0x7f { 2 } else { 1 };
            Cell::from_byte(byte, width)
        } else if let Some(unicode_cell) = decode_unicode_key(key) {
            unicode_cell
        } else {
            return KeyOutcome::Unchanged;
        };

        let next_bytes = self
            .buffer_bytes
            .saturating_add(u32::from(cell.len_bytes()));
        if next_bytes > PROMPT_BYTES_MAX {
            return KeyOutcome::LimitExceeded;
        }
        self.buffer.insert(self.cursor as usize, cell);
        self.buffer_bytes = next_bytes;
        self.cursor += 1;

        if self.flags.contains(PromptFlags::SINGLE) {
            self.closed = true;
            if self.buffer.len() != 1 {
                return KeyOutcome::Cancelled;
            }
            return KeyOutcome::Accepted(self.text_bytes());
        }
        self.changed_outcome(b'=')
    }

    fn kill_word(&mut self) -> KeyOutcome {
        let start = backward_word(&self.buffer, self.cursor, &self.word_separators);
        let start_idx = start as usize;
        let end_idx = self.cursor as usize;
        let removed: Vec<Cell> = self.buffer.drain(start_idx..end_idx).collect();
        let mut removed_bytes = 0u32;
        for cell in &removed {
            removed_bytes += u32::from(cell.len_bytes());
        }
        self.buffer_bytes -= removed_bytes;
        self.copied = Some(removed);
        self.cursor = start;
        self.changed_outcome(b'=')
    }

    fn history_step_up(&mut self, history: &PromptHistory, redraw: bool) -> KeyOutcome {
        let slot = self.prompt_type.slot();
        let Some(entry) = history.previous(self.prompt_type, &mut self.history_index[slot]) else {
            return outcome_if(redraw);
        };
        let Ok((cells, bytes)) = cells_from_bytes(entry, PROMPT_BYTES_MAX) else {
            return KeyOutcome::LimitExceeded;
        };
        self.buffer = cells;
        self.buffer_bytes = bytes;
        self.cursor = u32::try_from(self.buffer.len()).expect("prompt length fits in u32");
        self.changed_outcome(b'=')
    }

    fn history_step_down(&mut self, history: &PromptHistory) -> KeyOutcome {
        let slot = self.prompt_type.slot();
        let entry = history.next(self.prompt_type, &mut self.history_index[slot]);
        let Ok((cells, bytes)) = cells_from_bytes(entry, PROMPT_BYTES_MAX) else {
            return KeyOutcome::LimitExceeded;
        };
        self.buffer = cells;
        self.buffer_bytes = bytes;
        self.cursor = u32::try_from(self.buffer.len()).expect("prompt length fits in u32");
        self.changed_outcome(b'=')
    }

    fn paste(&mut self, paste_top: Option<&[u8]>, redraw: bool) -> KeyOutcome {
        let (cells, added_bytes) = if let Some(copied) = self.copied.as_ref() {
            let mut total = 0u32;
            for cell in copied {
                total = total.saturating_add(u32::from(cell.len_bytes()));
            }
            (copied.clone(), total)
        } else {
            let Some(top) = paste_top else {
                return outcome_if(redraw);
            };
            let remaining = PROMPT_BYTES_MAX.saturating_sub(self.buffer_bytes);
            let Ok(parsed) = cells_from_paste(top, remaining) else {
                return KeyOutcome::LimitExceeded;
            };
            parsed
        };
        let next_bytes = self.buffer_bytes.saturating_add(added_bytes);
        if next_bytes > PROMPT_BYTES_MAX {
            return KeyOutcome::LimitExceeded;
        }
        let added_count = u32::try_from(cells.len()).expect("paste cells fit in u32");
        if added_count > 0 {
            let idx = self.cursor as usize;
            self.buffer.splice(idx..idx, cells);
            self.buffer_bytes = next_bytes;
            self.cursor += added_count;
        }
        self.changed_outcome(b'=')
    }

    fn transpose(&mut self, size: u32, redraw: bool) -> KeyOutcome {
        let mut idx = self.cursor;
        if idx < size {
            idx += 1;
        }
        if idx >= 2 {
            let pos = idx as usize;
            self.buffer.swap(pos - 2, pos - 1);
            self.cursor = idx;
            return self.changed_outcome(b'=');
        }
        outcome_if(redraw)
    }

    fn start_completion(&mut self, redraw: bool) -> KeyOutcome {
        if self.prompt_type != PromptType::Command {
            return outcome_if(redraw);
        }
        let Some((first, last)) = completion_word_bounds(&self.buffer, self.cursor) else {
            return outcome_if(redraw);
        };
        if first == last {
            return outcome_if(redraw);
        }
        let mut word = Vec::new();
        for cell in &self.buffer[first as usize..last as usize] {
            let next_len = word.len().saturating_add(usize::from(cell.len_bytes()));
            if next_len > COMPLETION_WORD_BYTES_MAX as usize {
                return outcome_if(redraw);
            }
            word.extend_from_slice(cell.bytes());
        }
        self.pending_completion = Some(PendingCompletion {
            first,
            last,
            word: word.clone(),
        });
        KeyOutcome::Complete(CompletionRequest {
            word,
            at_start: first == 0,
        })
    }

    fn apply_click_completion(&mut self, replacement: &[u8]) -> KeyOutcome {
        let Some((first, last)) = completion_word_bounds(&self.buffer, self.cursor) else {
            return KeyOutcome::Unchanged;
        };
        if !self.replace_cell_range(first, last, replacement) {
            return KeyOutcome::LimitExceeded;
        }
        self.clear_complete();
        KeyOutcome::Changed
    }

    fn replace_cell_range(&mut self, first: u32, last: u32, replacement: &[u8]) -> bool {
        let first_idx = first as usize;
        let last_idx = last as usize;
        let mut removed_bytes = 0u32;
        for cell in &self.buffer[first_idx..last_idx] {
            removed_bytes += u32::from(cell.len_bytes());
        }
        let added_bytes = u32::try_from(replacement.len()).unwrap_or(u32::MAX);
        let next_bytes = self
            .buffer_bytes
            .saturating_sub(removed_bytes)
            .saturating_add(added_bytes);
        if next_bytes > PROMPT_BYTES_MAX {
            return false;
        }
        let inserted = replacement.iter().map(|&byte| Cell::from_byte(byte, 1));
        self.buffer.splice(first_idx..last_idx, inserted);
        self.buffer_bytes = next_bytes;
        self.cursor = first.saturating_add(added_bytes);
        true
    }

    fn store_completions(&mut self, matched: Vec<Vec<u8>>) {
        let mut display = Vec::new();
        for item in &matched {
            display.push(b' ');
            display.extend_from_slice(item);
        }
        self.complete_list = matched;
        self.complete_display = Some(display);
    }

    fn clear_complete(&mut self) {
        self.complete_list.clear();
        self.complete_display = None;
        self.pending_completion = None;
    }

    fn truncate_from(&mut self, start: usize) {
        let mut removed_bytes = 0u32;
        for cell in &self.buffer[start..] {
            removed_bytes += u32::from(cell.len_bytes());
        }
        self.buffer.truncate(start);
        self.buffer_bytes -= removed_bytes;
    }

    fn changed_outcome(&self, prefix: u8) -> KeyOutcome {
        if self.flags.contains(PromptFlags::INCREMENTAL) {
            KeyOutcome::Incremental {
                prefix,
                text: self.text_bytes(),
            }
        } else {
            KeyOutcome::Changed
        }
    }
}

const fn outcome_if(changed: bool) -> KeyOutcome {
    if changed {
        KeyOutcome::Changed
    } else {
        KeyOutcome::Unchanged
    }
}

fn longest_common_prefix(items: &[Vec<u8>]) -> Vec<u8> {
    let Some(first) = items.first() else {
        return Vec::new();
    };
    let mut prefix_len = first.len();
    for item in &items[1..] {
        let common = first[..prefix_len]
            .iter()
            .zip(item.iter())
            .take_while(|&(a, b)| a == b)
            .count();
        prefix_len = common;
    }
    first[..prefix_len].to_vec()
}

fn validate_slice_len(bytes: &[u8], max: u32, kind: LimitKind) -> Result<(), PromptError> {
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    if len > max {
        return Err(PromptError::LimitExceeded {
            kind,
            value: len,
            max,
        });
    }
    Ok(())
}
