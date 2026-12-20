use multiplexer_text::push_display;

use super::error::{LimitKind, PromptError};
use super::{HISTORY_ENTRIES_MAX, PROMPT_BYTES_MAX};

/// Default per-type entry cap for [`PromptHistory`], matching tmux's
/// `prompt-history-limit` (`100`).
pub const DEFAULT_HISTORY_LIMIT: u32 = 100;

/// Which history bucket and completion rules a [`Prompt`] uses.
///
/// [`Prompt`]: crate::prompt::Prompt
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptType {
    /// Command prompt (`"command"`): enables `Tab` completion.
    Command,
    /// Search prompt (`"search"`): disables `Tab` completion.
    Search,
}

impl PromptType {
    /// Both prompt types in `show-prompt-history` order: `[Command, Search]`.
    pub const ALL: [Self; 2] = [Self::Command, Self::Search];

    /// Parses `b"command"` or `b"search"`, returning `None` otherwise.
    pub fn parse(input: &[u8]) -> Option<Self> {
        match input {
            b"command" => Some(Self::Command),
            b"search" => Some(Self::Search),
            _ => None,
        }
    }

    /// Returns `"command"` or `"search"`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Search => "search",
        }
    }

    pub(crate) const fn slot(self) -> usize {
        match self {
            Self::Command => 0,
            Self::Search => 1,
        }
    }
}

/// Per-type prompt history backing `Up`/`Down` recall, `show-prompt-history`
/// and `clear-prompt-history`.
///
/// Stores separate oldest-to-newest lists for [`PromptType::Command`] and
/// [`PromptType::Search`], each capped at a configured limit (at most
/// [`HISTORY_ENTRIES_MAX`]). Consecutive identical entries are deduplicated.
///
/// # Example
///
/// ```
/// use multiplexer_modes::prompt::{PromptHistory, PromptType};
///
/// let mut history = PromptHistory::try_new(2)?;
/// history.add(PromptType::Command, b"list-sessions")?;
/// history.add(PromptType::Command, b"list-sessions")?;
/// history.add(PromptType::Command, b"new-window")?;
///
/// let mut cursor = 0;
/// assert_eq!(
///     history.previous(PromptType::Command, &mut cursor),
///     Some(b"new-window".as_slice()),
/// );
/// assert_eq!(
///     history.previous(PromptType::Command, &mut cursor),
///     Some(b"list-sessions".as_slice()),
/// );
/// assert_eq!(history.next(PromptType::Command, &mut cursor), b"new-window");
/// assert_eq!(history.next(PromptType::Command, &mut cursor), b"");
/// # Ok::<(), multiplexer_modes::prompt::PromptError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptHistory {
    entries: [Vec<Vec<u8>>; 2],
    limit: u32,
}

impl PromptHistory {
    /// Creates an empty history holding up to `limit` entries per
    /// [`PromptType`].
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::LimitExceeded`] with
    /// [`LimitKind::HistoryEntries`] if `limit` exceeds
    /// [`HISTORY_ENTRIES_MAX`].
    pub fn try_new(limit: u32) -> Result<Self, PromptError> {
        if limit > HISTORY_ENTRIES_MAX {
            return Err(PromptError::LimitExceeded {
                kind: LimitKind::HistoryEntries,
                value: limit,
                max: HISTORY_ENTRIES_MAX,
            });
        }
        Ok(Self {
            entries: [Vec::new(), Vec::new()],
            limit,
        })
    }

    pub const fn limit(&self) -> u32 {
        self.limit
    }

    /// Updates the per-type entry limit without trimming existing entries yet.
    ///
    /// Excess older entries are dropped on the next [`PromptHistory::add`] for
    /// that type. On error the existing limit is left untouched.
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::LimitExceeded`] with
    /// [`LimitKind::HistoryEntries`] if `limit` exceeds
    /// [`HISTORY_ENTRIES_MAX`].
    pub fn set_limit(&mut self, limit: u32) -> Result<(), PromptError> {
        if limit > HISTORY_ENTRIES_MAX {
            return Err(PromptError::LimitExceeded {
                kind: LimitKind::HistoryEntries,
                value: limit,
                max: HISTORY_ENTRIES_MAX,
            });
        }
        self.limit = limit;
        Ok(())
    }

    /// Returns stored entries for `prompt_type` from oldest to newest.
    pub fn entries(&self, prompt_type: PromptType) -> &[Vec<u8>] {
        &self.entries[prompt_type.slot()]
    }

    pub fn len(&self, prompt_type: PromptType) -> u32 {
        u32::try_from(self.entries[prompt_type.slot()].len())
            .expect("history entries bounded by HISTORY_ENTRIES_MAX")
    }

    pub fn is_empty(&self, prompt_type: PromptType) -> bool {
        self.entries[prompt_type.slot()].is_empty()
    }

    /// Returns the entry at 0-based `index` (oldest first), if present.
    pub fn get(&self, prompt_type: PromptType, index: u32) -> Option<&[u8]> {
        self.entries[prompt_type.slot()]
            .get(index as usize)
            .map(Vec::as_slice)
    }

    /// Appends `line` to `prompt_type`'s history, skipping consecutive
    /// duplicates and evicting oldest entries past the limit.
    ///
    /// When [`PromptHistory::limit`] is `0`, clears any stored entries for
    /// `prompt_type` and keeps nothing. On error the history is left untouched.
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::LimitExceeded`] with [`LimitKind::PromptBytes`]
    /// if `line.len()` exceeds [`PROMPT_BYTES_MAX`].
    pub fn add(&mut self, prompt_type: PromptType, line: &[u8]) -> Result<(), PromptError> {
        let line_len = u32::try_from(line.len()).unwrap_or(u32::MAX);
        if line_len > PROMPT_BYTES_MAX {
            return Err(PromptError::LimitExceeded {
                kind: LimitKind::PromptBytes,
                value: line_len,
                max: PROMPT_BYTES_MAX,
            });
        }
        let list = &mut self.entries[prompt_type.slot()];
        let old_size = u32::try_from(list.len()).expect("history bounded by HISTORY_ENTRIES_MAX");
        let is_new = list.last().map(Vec::as_slice) != Some(line);
        let limit = self.limit;
        if limit > old_size {
            if !is_new {
                return Ok(());
            }
            list.push(line.to_vec());
            return Ok(());
        }
        let add_count = u32::from(is_new);
        let drop_count = old_size
            .saturating_add(add_count)
            .saturating_sub(limit)
            .min(old_size);
        if drop_count == 0 {
            return Ok(());
        }
        list.drain(..drop_count as usize);
        if is_new && limit > 0 {
            list.push(line.to_vec());
        }
        Ok(())
    }

    /// Steps `cursor` one entry older (`0` up to `len`) and returns it.
    ///
    /// Returns `None` and leaves `cursor` unchanged when already at the oldest
    /// entry or when the list is empty.
    pub fn previous(&self, prompt_type: PromptType, cursor: &mut u32) -> Option<&[u8]> {
        let list = &self.entries[prompt_type.slot()];
        let size = u32::try_from(list.len()).expect("history bounded by HISTORY_ENTRIES_MAX");
        if size == 0 || *cursor >= size {
            return None;
        }
        *cursor += 1;
        let offset = (size - *cursor) as usize;
        Some(list[offset].as_slice())
    }

    /// Steps `cursor` one entry newer toward `0` and returns it, or `b""` at
    /// `0`.
    pub fn next(&self, prompt_type: PromptType, cursor: &mut u32) -> &[u8] {
        let list = &self.entries[prompt_type.slot()];
        let size = u32::try_from(list.len()).expect("history bounded by HISTORY_ENTRIES_MAX");
        if size == 0 || *cursor == 0 {
            return b"";
        }
        *cursor = (*cursor - 1).min(size);
        if *cursor == 0 {
            return b"";
        }
        let offset = (size - *cursor) as usize;
        list[offset].as_slice()
    }

    /// Clears entries for `prompt_type`, or for all types when `None`.
    pub fn clear(&mut self, prompt_type: Option<PromptType>) {
        match prompt_type {
            Some(kind) => self.entries[kind.slot()].clear(),
            None => {
                for list in &mut self.entries {
                    list.clear();
                }
            }
        }
    }

    /// Appends tmux's `show-prompt-history` text for `prompt_type` (or all
    /// types when `None`) to `output`.
    ///
    /// Does not clear `output` before appending.
    pub fn format_show(&self, prompt_type: Option<PromptType>, output: &mut Vec<u8>) {
        match prompt_type {
            Some(kind) => self.format_type(kind, output),
            None => {
                for kind in PromptType::ALL {
                    self.format_type(kind, output);
                }
            }
        }
    }

    fn format_type(&self, prompt_type: PromptType, output: &mut Vec<u8>) {
        let name = prompt_type.as_str();
        push_display(output, format_args!("History for {name}:\n\n"));
        for (index, entry) in self.entries[prompt_type.slot()].iter().enumerate() {
            let line_no = index + 1;
            push_display(output, format_args!("{line_no}: "));
            output.extend_from_slice(entry);
            output.push(b'\n');
        }
        output.push(b'\n');
    }
}
