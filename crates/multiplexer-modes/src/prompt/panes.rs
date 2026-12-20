use multiplexer_text::key::{KeyCode, MASK_KEY};

use super::DISPLAY_PANES_MAX;
use super::cell::{MASK_MODIFIERS, is_mouse_raw};
use super::error::{LimitKind, PromptError};

/// Whether [`DisplayPanes`] selects panes on digit and letter keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisplayPanesKeys {
    /// Select panes on `0`..=`9` and `a`..=`z` (default `display-panes`).
    Accept,
    /// Ignore selection keys (`display-panes -N`); only `q` and `Escape`
    /// cancel.
    Ignore,
}

/// Result of feeding a key to [`DisplayPanes::handle_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisplayPanesOutcome {
    /// A valid pane key was pressed; `position` is 0-based in the window and
    /// `pane_index` includes `base_index`.
    Selected { position: u32, pane_index: u32 },
    /// Dismissed by `q`, `Escape`, or an unmapped or out-of-range key.
    Cancelled,
    /// Key ignored because [`DisplayPanesKeys::Ignore`] is set or it is a
    /// mouse event.
    Ignored,
}

/// Key handler for tmux's `display-panes` pane-number mode.
///
/// Maps `0`..=`9` to pane indices `0..=9` and unmodified `a`..=`z` to
/// `10..=35`, offset by `base_index` (`pane-base-index`). `q` and `Escape`
/// always cancel, even in a window with 27 or more panes. Mouse events are
/// ignored.
///
/// # Example
///
/// ```
/// use multiplexer_modes::prompt::{
///     DisplayPanes, DisplayPanesKeys, DisplayPanesOutcome, parse_key,
/// };
///
/// let panes = DisplayPanes::try_new(12, 1, DisplayPanesKeys::Accept)?;
/// assert_eq!(
///     panes.handle_key(parse_key(b"a").unwrap()),
///     DisplayPanesOutcome::Selected { position: 9, pane_index: 10 },
/// );
/// assert_eq!(
///     panes.handle_key(parse_key(b"0").unwrap()),
///     DisplayPanesOutcome::Cancelled,
/// );
/// # Ok::<(), multiplexer_modes::prompt::PromptError>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DisplayPanes {
    pane_count: u32,
    base_index: u32,
    keys: DisplayPanesKeys,
}

impl DisplayPanes {
    /// Creates a `display-panes` handler for `pane_count` panes starting at
    /// `base_index`.
    ///
    /// # Errors
    ///
    /// Returns [`PromptError::LimitExceeded`] with [`LimitKind::DisplayPanes`]
    /// if `pane_count` exceeds [`DISPLAY_PANES_MAX`].
    pub fn try_new(
        pane_count: u32,
        base_index: u32,
        keys: DisplayPanesKeys,
    ) -> Result<Self, PromptError> {
        if pane_count > DISPLAY_PANES_MAX {
            return Err(PromptError::LimitExceeded {
                kind: LimitKind::DisplayPanes,
                value: pane_count,
                max: DISPLAY_PANES_MAX,
            });
        }
        Ok(Self {
            pane_count,
            base_index,
            keys,
        })
    }

    pub const fn pane_count(self) -> u32 {
        self.pane_count
    }

    pub const fn base_index(self) -> u32 {
        self.base_index
    }

    pub const fn keys(self) -> DisplayPanesKeys {
        self.keys
    }

    /// Classifies one keystroke as a selection, cancellation or ignored event.
    pub fn handle_key(self, key: KeyCode) -> DisplayPanesOutcome {
        let raw = key.raw();
        if raw == 0x1b || raw == u64::from(b'q') {
            return DisplayPanesOutcome::Cancelled;
        }
        if matches!(self.keys, DisplayPanesKeys::Ignore) {
            return DisplayPanesOutcome::Ignored;
        }
        if is_mouse_raw(raw) {
            return DisplayPanesOutcome::Ignored;
        }
        let Some(pane_index) = pane_index_from_key(raw) else {
            return DisplayPanesOutcome::Cancelled;
        };
        let Some(position) = pane_index.checked_sub(self.base_index) else {
            return DisplayPanesOutcome::Cancelled;
        };
        if position < self.pane_count {
            DisplayPanesOutcome::Selected {
                position,
                pane_index,
            }
        } else {
            DisplayPanesOutcome::Cancelled
        }
    }
}

/// Return the single-byte shortcut label tmux draws for `pane_index`.
///
/// Maps `0..=9` to `b'0'..=b'9'` and `10..=34` to `b'a'..=b'y'`, returning
/// `None` from `35` upward. [`DisplayPanes::handle_key`] still accepts `z` for
/// index `35`, matching tmux.
///
/// ```
/// use multiplexer_modes::prompt::pane_display_key;
///
/// assert_eq!(pane_display_key(0), Some(b'0'));
/// assert_eq!(pane_display_key(10), Some(b'a'));
/// assert_eq!(pane_display_key(34), Some(b'y'));
/// assert_eq!(pane_display_key(35), None);
/// ```
pub fn pane_display_key(pane_index: u32) -> Option<u8> {
    if pane_index <= 9 {
        let digit = u8::try_from(pane_index).expect("0..=9 fits in u8");
        Some(b'0' + digit)
    } else if pane_index < 35 {
        let offset = u8::try_from(pane_index - 10).expect("0..=24 fits in u8");
        Some(b'a' + offset)
    } else {
        None
    }
}

fn pane_index_from_key(raw: u64) -> Option<u32> {
    if (u64::from(b'0')..=u64::from(b'9')).contains(&raw) {
        let digit = u32::try_from(raw - u64::from(b'0')).expect("digit offset fits in u32");
        return Some(digit);
    }
    if (raw & MASK_MODIFIERS) == 0 {
        let base = raw & MASK_KEY;
        if (u64::from(b'a')..=u64::from(b'z')).contains(&base) {
            let offset = u32::try_from(base - u64::from(b'a')).expect("letter offset fits in u32");
            return Some(10 + offset);
        }
    }
    None
}
