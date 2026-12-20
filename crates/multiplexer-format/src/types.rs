use std::error::Error;
use std::fmt;

use crate::compile::{CompileTask, ProgramBuf};
use crate::expand::{EvalModifier, Frame};
use crate::fuzzy::FuzzyScratch;
use crate::regex::RegexScratch;

/// Maximum nested expansion depth before sub-expansions yield empty text.
pub const FORMAT_LOOP_LIMIT: u32 = 100;
/// Maximum cell width accepted by `#{=...}` trim and `#{p...}` pad modifiers.
pub const FORMAT_MAX_WIDTH: i32 = 10_000;
/// Maximum repeat count accepted by the `#{R:...}` modifier.
pub const FORMAT_MAX_REPEAT: u32 = 10_000;
/// Maximum expanded size of one `#{R:...}` repeat, in bytes.
pub const FORMAT_MAX_REPEAT_BYTES: u32 = 65_536;
/// Maximum evaluation steps allowed in one format expansion.
///
/// Replaces tmux's 100 ms wall-clock timeout so expansion is deterministic.
pub const FORMAT_STEP_LIMIT: u32 = 1_000_000;
/// Maximum decimal precision accepted by `#{e|...}` arithmetic expressions.
pub const FORMAT_MAX_PRECISION: i32 = 100;
/// Maximum step multiplier accepted by the `#{A...}` cycle modifier.
pub const FORMAT_CYCLE_STEP_MAX: u32 = 100;
/// Maximum output of the [`Flags::time`] `strftime` pre-pass, in bytes.
pub const FORMAT_STRFTIME_PREPASS_BYTES_MAX: u32 = 8_191;
/// Maximum output of one `#{t/f/...}` custom time format, in bytes.
pub const FORMAT_STRFTIME_CUSTOM_BYTES_MAX: u32 = 511;
/// Maximum length of a regex pattern in `#{m/r:...}` or `#{s/...}`, in bytes.
pub const REGEX_PATTERN_BYTES_MAX: u32 = 512;
/// Maximum length of a regex subject string, in bytes.
pub const REGEX_SUBJECT_BYTES_MAX: u32 = 4_096;
/// Maximum backtracking steps allowed in a single regex match.
pub const REGEX_MATCH_BUDGET: u32 = 20_000;
/// Maximum AST nodes allocated while compiling or rewriting a regex.
pub const REGEX_NODES_MAX: u32 = 16_384;
/// Maximum bracket-expression atoms in one compiled regex.
pub const REGEX_BRACKET_ATOMS_MAX: u32 = 1_024;
/// Maximum cycle-tracking tag nodes allocated during one regex match.
pub const REGEX_TAGS_MAX: u32 = 65_536;
/// Maximum visited-state nodes allocated during one regex match.
pub const REGEX_VISITED_MAX: u32 = 65_536;
/// Maximum capture-group records allocated during one regex match.
pub const REGEX_CAPTURES_MAX: u32 = 65_536;
/// Maximum cursor entries queued during one regex match.
pub const REGEX_CURSORS_MAX: u32 = 65_536;
/// Maximum evaluation frames stacked during one regex match.
pub const REGEX_STACK_MAX: u32 = 32_768;
/// Maximum traversal stack entries during regex AST analysis passes.
pub const REGEX_WALK_STACK_MAX: u32 = 32_768;
/// Maximum length of a template passed to [`Template::compile`], in bytes.
///
/// [`Template::compile`]: crate::Template::compile
pub const TEMPLATE_BYTES_MAX: u32 = 1_048_576;
/// Maximum sub-template nesting depth allowed during compilation.
pub const COMPILE_DEPTH_MAX: u32 = 1_024;
/// Maximum work units allowed while compiling a [`Template`].
///
/// [`Template`]: crate::Template
pub const COMPILE_WORK_MAX: u32 = 1_000_000;
/// Maximum byte storage a compiled template may allocate, in bytes.
pub const COMPILE_BYTES_MAX: u32 = 4 * 1024 * 1024;
/// Maximum instructions a compiled template may contain.
pub const COMPILE_OPS_MAX: u32 = 262_144;
/// Maximum sub-templates a compiled template may contain.
pub const COMPILE_SUBS_MAX: u32 = 65_536;
/// Maximum `#{...}` replacements a compiled template may contain.
pub const COMPILE_REPLACEMENTS_MAX: u32 = 65_536;
/// Maximum modifiers a compiled template may contain.
pub const COMPILE_MODS_MAX: u32 = 65_536;
/// Maximum sub-template list entries (arguments and branches) in a template.
pub const COMPILE_SUB_LISTS_MAX: u32 = 131_072;
/// Maximum display width for `#{m/p:...}` fuzzy position output, in cells.
pub const FUZZY_COLUMNS_MAX: u32 = 65_536;
/// Maximum glyphs scanned from a `#{m/z:...}` or `#{m/p:...}` subject.
pub const FUZZY_GLYPHS_MAX: u32 = 65_536;
/// Maximum matched glyph positions tracked during one fuzzy match.
pub const FUZZY_POSITIONS_MAX: u32 = 65_536;
/// Maximum loop rows stacked across active loops in one expansion.
pub const LOOP_ROWS_MAX: u32 = 16_384;
/// Maximum local entries or user options stacked across active loops.
pub const LOOP_ENTRIES_MAX: u32 = 65_536;
/// Maximum bytes a lookup or job may write into [`ValueBuf`].
pub const LOOKUP_VALUE_BYTES_MAX: u32 = 1_048_576;
/// Maximum unique [`NeededFact`] items returned by one [`expand`] pass.
///
/// [`expand`]: crate::expand
pub const NEEDED_FACTS_MAX: u32 = 256;
/// Maximum working buffer and output size of one expansion, in bytes.
pub const OUTPUT_BYTES_MAX: u32 = 16 * 1024 * 1024;

const _: () = assert!(FORMAT_LOOP_LIMIT == 100);
const _: () = assert!(FORMAT_MAX_WIDTH == 10_000);
const _: () = assert!(FORMAT_MAX_REPEAT == 10_000);
const _: () = assert!(FORMAT_STEP_LIMIT == 1_000_000);
const _: () = assert!(FORMAT_STRFTIME_CUSTOM_BYTES_MAX < FORMAT_STRFTIME_PREPASS_BYTES_MAX);
const _: () = assert!(TEMPLATE_BYTES_MAX <= COMPILE_BYTES_MAX);
const _: () = assert!(TEMPLATE_BYTES_MAX <= OUTPUT_BYTES_MAX);
const _: () = assert!(LOOKUP_VALUE_BYTES_MAX <= OUTPUT_BYTES_MAX);
const _: () = assert!(REGEX_NODES_MAX >= REGEX_PATTERN_BYTES_MAX);
const _: () = assert!(REGEX_BRACKET_ATOMS_MAX >= REGEX_PATTERN_BYTES_MAX);
const _: () = assert!(size_of::<PaneId>() == 4);
const _: () = assert!(size_of::<PaneFact>() == 1);
const _: () = assert!(size_of::<NeededFact>() == 8);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct ByteSpan {
    pub(crate) start: u32,
    pub(crate) len: u32,
}

impl ByteSpan {
    pub(crate) const EMPTY: Self = Self { start: 0, len: 0 };

    pub(crate) fn slice(self, bytes: &[u8]) -> &[u8] {
        let start = self.start as usize;
        let end = start + self.len as usize;
        &bytes[start..end]
    }
}

/// A pane id, which tmux writes as `%3`.
///
/// ```
/// use multiplexer_format::PaneId;
///
/// assert_eq!(PaneId::new(3).to_string(), "%3");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct PaneId(u32);

impl PaneId {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for PaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "%{}", self.0)
    }
}

/// A terminal-owned fact about a pane that a format may request.
///
/// Each variant corresponds to the tmux format variable of the same name in
/// `snake_case` (for example, [`PaneFact::CursorX`] is `b"cursor_x"`).
/// [`PaneFact::PaneSearch`] is the one exception: it marks a pending
/// `#{C:...}` content search rather than a variable, so [`PaneFact::from_name`]
/// returns `None` for it.
///
/// Return a [`NeededFact`] through [`Value::NeedFact`] or
/// [`PaneSearchOutcome::NeedFact`] to pause [`expand`] until the host supplies
/// the value.
///
/// [`expand`]: crate::expand
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaneFact {
    AlternateOn,
    AlternateSavedX,
    AlternateSavedY,
    BracketPasteFlag,
    CursorBlinking,
    CursorCharacter,
    CursorColour,
    CursorFlag,
    CursorShape,
    CursorVeryVisible,
    CursorX,
    CursorY,
    HistoryAdded,
    HistoryAllBytes,
    HistoryBytes,
    HistoryCollected,
    HistoryGeneration,
    HistorySize,
    InsertFlag,
    KeypadCursorFlag,
    KeypadFlag,
    MouseAllFlag,
    MouseAnyFlag,
    MouseButtonFlag,
    MouseHyperlink,
    MouseLine,
    MouseSgrFlag,
    MouseStandardFlag,
    MouseUtf8Flag,
    MouseWord,
    OriginFlag,
    PaneBg,
    PaneCommandDuration,
    PaneCommandEndTime,
    PaneCommandRunning,
    PaneCommandStartTime,
    PaneCommandStatus,
    PaneCurrentCommand,
    PaneCurrentPath,
    PaneFg,
    PaneKeyMode,
    PaneLastOutputTime,
    PaneLastPromptTime,
    PaneOutputGeneration,
    PanePath,
    PanePbProgress,
    PanePbState,
    PanePid,
    PanePrivateModes,
    /// A pending `#{C:...}` pane content search, not a format variable.
    PaneSearch,
    PaneSearchString,
    PaneTabs,
    PaneTitle,
    PaneTty,
    PaneUnseenChanges,
    ScrollRegionLower,
    ScrollRegionUpper,
    SynchronizedOutputFlag,
    WrapFlag,
}

const PANE_FACT_TABLE: [(PaneFact, &[u8]); 59] = [
    (PaneFact::AlternateOn, b"alternate_on"),
    (PaneFact::AlternateSavedX, b"alternate_saved_x"),
    (PaneFact::AlternateSavedY, b"alternate_saved_y"),
    (PaneFact::BracketPasteFlag, b"bracket_paste_flag"),
    (PaneFact::CursorBlinking, b"cursor_blinking"),
    (PaneFact::CursorCharacter, b"cursor_character"),
    (PaneFact::CursorColour, b"cursor_colour"),
    (PaneFact::CursorFlag, b"cursor_flag"),
    (PaneFact::CursorShape, b"cursor_shape"),
    (PaneFact::CursorVeryVisible, b"cursor_very_visible"),
    (PaneFact::CursorX, b"cursor_x"),
    (PaneFact::CursorY, b"cursor_y"),
    (PaneFact::HistoryAdded, b"history_added"),
    (PaneFact::HistoryAllBytes, b"history_all_bytes"),
    (PaneFact::HistoryBytes, b"history_bytes"),
    (PaneFact::HistoryCollected, b"history_collected"),
    (PaneFact::HistoryGeneration, b"history_generation"),
    (PaneFact::HistorySize, b"history_size"),
    (PaneFact::InsertFlag, b"insert_flag"),
    (PaneFact::KeypadCursorFlag, b"keypad_cursor_flag"),
    (PaneFact::KeypadFlag, b"keypad_flag"),
    (PaneFact::MouseAllFlag, b"mouse_all_flag"),
    (PaneFact::MouseAnyFlag, b"mouse_any_flag"),
    (PaneFact::MouseButtonFlag, b"mouse_button_flag"),
    (PaneFact::MouseHyperlink, b"mouse_hyperlink"),
    (PaneFact::MouseLine, b"mouse_line"),
    (PaneFact::MouseSgrFlag, b"mouse_sgr_flag"),
    (PaneFact::MouseStandardFlag, b"mouse_standard_flag"),
    (PaneFact::MouseUtf8Flag, b"mouse_utf8_flag"),
    (PaneFact::MouseWord, b"mouse_word"),
    (PaneFact::OriginFlag, b"origin_flag"),
    (PaneFact::PaneBg, b"pane_bg"),
    (PaneFact::PaneCommandDuration, b"pane_command_duration"),
    (PaneFact::PaneCommandEndTime, b"pane_command_end_time"),
    (PaneFact::PaneCommandRunning, b"pane_command_running"),
    (PaneFact::PaneCommandStartTime, b"pane_command_start_time"),
    (PaneFact::PaneCommandStatus, b"pane_command_status"),
    (PaneFact::PaneCurrentCommand, b"pane_current_command"),
    (PaneFact::PaneCurrentPath, b"pane_current_path"),
    (PaneFact::PaneFg, b"pane_fg"),
    (PaneFact::PaneKeyMode, b"pane_key_mode"),
    (PaneFact::PaneLastOutputTime, b"pane_last_output_time"),
    (PaneFact::PaneLastPromptTime, b"pane_last_prompt_time"),
    (PaneFact::PaneOutputGeneration, b"pane_output_generation"),
    (PaneFact::PanePath, b"pane_path"),
    (PaneFact::PanePbProgress, b"pane_pb_progress"),
    (PaneFact::PanePbState, b"pane_pb_state"),
    (PaneFact::PanePid, b"pane_pid"),
    (PaneFact::PanePrivateModes, b"pane_private_modes"),
    (PaneFact::PaneSearch, b"pane_search"),
    (PaneFact::PaneSearchString, b"pane_search_string"),
    (PaneFact::PaneTabs, b"pane_tabs"),
    (PaneFact::PaneTitle, b"pane_title"),
    (PaneFact::PaneTty, b"pane_tty"),
    (PaneFact::PaneUnseenChanges, b"pane_unseen_changes"),
    (PaneFact::ScrollRegionLower, b"scroll_region_lower"),
    (PaneFact::ScrollRegionUpper, b"scroll_region_upper"),
    (
        PaneFact::SynchronizedOutputFlag,
        b"synchronized_output_flag",
    ),
    (PaneFact::WrapFlag, b"wrap_flag"),
];

const _: () = {
    const fn bytes_lt(a: &[u8], b: &[u8]) -> bool {
        let mut i = 0;
        let len = if a.len() < b.len() { a.len() } else { b.len() };
        while i < len {
            if a[i] != b[i] {
                return a[i] < b[i];
            }
            i += 1;
        }
        a.len() < b.len()
    }
    let mut i = 0;
    while i < PANE_FACT_TABLE.len() {
        assert!(PANE_FACT_TABLE[i].0 as usize == i);
        if i > 0 {
            assert!(bytes_lt(PANE_FACT_TABLE[i - 1].1, PANE_FACT_TABLE[i].1));
        }
        i += 1;
    }
};

impl PaneFact {
    /// Returns the pane fact named by a tmux format variable, if any.
    ///
    /// Returns `None` for unknown names and for `b"pane_search"`, since
    /// [`PaneFact::PaneSearch`] is emitted only by `#{C:...}`.
    ///
    /// ```
    /// use multiplexer_format::PaneFact;
    ///
    /// assert_eq!(PaneFact::from_name(b"cursor_x"), Some(PaneFact::CursorX));
    /// assert_eq!(PaneFact::from_name(b"pane_search"), None);
    /// ```
    pub fn from_name(name: &[u8]) -> Option<Self> {
        let index = PANE_FACT_TABLE
            .binary_search_by(|entry| entry.1.cmp(name))
            .ok()?;
        let fact = PANE_FACT_TABLE[index].0;
        if fact == Self::PaneSearch {
            return None;
        }
        Some(fact)
    }

    /// Returns the tmux `snake_case` name of this fact as ASCII bytes.
    pub const fn name(self) -> &'static [u8] {
        PANE_FACT_TABLE[self as usize].1
    }
}

/// A pane fact a [`Lookup`] needs from the host before expansion can finish.
///
/// Returned in [`ExpandOutcome::NeedFacts`] when [`Lookup::lookup`] returns
/// [`Value::NeedFact`] or [`Lookup::pane_search`] returns
/// [`PaneSearchOutcome::NeedFact`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NeededFact {
    pub pane: PaneId,
    pub fact: PaneFact,
}

/// Controls optional behavior during a format expansion.
///
/// `Default` equals [`Flags::PLAIN`], with every flag cleared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Flags {
    /// Run a `strftime` pre-pass on templates containing `%` before expanding.
    pub time: bool,
    /// Skip `#(...)` shell jobs, expanding them to empty text.
    pub no_jobs: bool,
    /// Mark a status-line expansion (enables `#{A...}` cycling and passes
    /// through to [`Lookup::format_job`]).
    pub status: bool,
    /// Disable `#{A...}` animation cycling even when `status` is set.
    pub no_cycle: bool,
    /// Forwarded to [`Lookup::format_job`] to force re-running cached jobs.
    pub force: bool,
}

impl Flags {
    /// All flags cleared; identical to [`Flags::default`].
    pub const PLAIN: Self = Self {
        time: false,
        no_jobs: false,
        status: false,
        no_cycle: false,
        force: false,
    };

    /// Decodes a 5-bit flag mask (`0..32`), returning `None` if higher bits
    /// are set.
    ///
    /// Bit assignments: `1` (`time`), `2` (`no_jobs`), `4` (`status`),
    /// `8` (`no_cycle`), `16` (`force`).
    ///
    /// ```
    /// use multiplexer_format::Flags;
    ///
    /// let expected = Flags {
    ///     time: true,
    ///     status: true,
    ///     ..Flags::PLAIN
    /// };
    /// assert_eq!(Flags::from_mask(5), Some(expected));
    /// assert_eq!(expected.to_mask(), 5);
    /// assert_eq!(Flags::from_mask(32), None);
    /// ```
    pub const fn from_mask(mask: u8) -> Option<Self> {
        if mask >= 32 {
            return None;
        }
        Some(Self {
            time: (mask & 1) != 0,
            no_jobs: (mask & 2) != 0,
            status: (mask & 4) != 0,
            no_cycle: (mask & 8) != 0,
            force: (mask & 16) != 0,
        })
    }

    /// Encodes these flags into a 5-bit mask matching [`Flags::from_mask`].
    pub const fn to_mask(self) -> u8 {
        (self.time as u8)
            | ((self.no_jobs as u8) << 1)
            | ((self.status as u8) << 2)
            | ((self.no_cycle as u8) << 3)
            | ((self.force as u8) << 4)
    }
}

/// Whether [`Lookup::lookup`] should consult environment variables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LookupMode {
    /// Normal lookup across locals, variables, options and environment.
    Ordinary,
    /// Skip environment fallback; used by `#{t:...}` time modifiers.
    WithoutEnvironment,
}

/// A multiplexer object kind checked by [`Lookup::has_object`] and
/// [`Lookup::name_exists`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    Session,
    Window,
    Pane,
}

/// Which client table a `#{I...}` modifier queries via
/// [`Lookup::client_query`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientQuery {
    /// Terminal capability lookup (`#{Ic:...}`).
    Capability,
    /// Terminal feature lookup (`#{If:...}`).
    Feature,
    /// Client environment lookup (`#{Ie:...}`).
    Environment,
}

/// Case sensitivity passed to [`Lookup::glob`] for `#{m:...}` and `#{m/i:...}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaseFold {
    Sensitive,
    Insensitive,
}

/// Sort key requested by a format loop (`#{S}`, `#{W}`, `#{P}`, `#{L}`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Order {
    /// Default list order (`i` or no flag on windows and clients).
    Natural,
    /// Numeric index (`i` on panes; default or `i` on sessions).
    Index,
    /// Name (`n` flag on sessions, windows and clients).
    Name,
    /// Last activity time (`t` flag on sessions, windows and clients).
    Activity,
    /// Creation order (default on panes).
    Creation,
    /// Stacking z-order (`z` flag on panes).
    ZIndex,
}

/// Sort direction for a format loop; `Descending` is selected by the `r` flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Ascending,
    Descending,
}

/// Sort key and direction passed to [`Lookup::loop_rows`].
///
/// `Default` is [`Order::Natural`] and [`SortDirection::Ascending`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SortCriteria {
    pub order: Order,
    pub direction: SortDirection,
}

impl Default for SortCriteria {
    fn default() -> Self {
        Self {
            order: Order::Natural,
            direction: SortDirection::Ascending,
        }
    }
}

/// Option table iterated by an `#{O...}` loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OptionScope {
    /// Server options (`v`).
    Server,
    /// Current session options (default or `s`).
    Session,
    /// Current window options (`w`).
    Window,
    /// Current pane options (`p`).
    Pane,
    /// Global session options (`g` or `gs`).
    GlobalSession,
    /// Global window options (`gw`).
    GlobalWindow,
}

/// Environment table iterated by a `#{V...}` loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EnvironmentScope {
    /// Current session environment (default or `s`).
    Session,
    /// Global server environment (`g`).
    Global,
    /// Current client environment (`c`).
    Client,
}

/// Which collection a format loop iterates over in [`Lookup::loop_rows`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LoopKind {
    /// Sessions (`#{S:...}`).
    Sessions,
    /// Windows in the current session (`#{W:...}`).
    Windows,
    /// Panes in the current window (`#{P:...}`).
    Panes,
    /// Attached clients (`#{L:...}`).
    Clients,
    /// Options in the selected scope (`#{O:...}`).
    Options(OptionScope),
    /// Environment entries in the selected scope (`#{V:...}`).
    Environment(EnvironmentScope),
}

impl LoopKind {
    /// Returns `true` if this loop accepts a second template for the active
    /// row.
    ///
    /// True for [`LoopKind::Sessions`], [`LoopKind::Windows`] and
    /// [`LoopKind::Panes`], where `#{W:normal,active}` uses the second
    /// template for rows marked [`RowKind::Current`].
    pub const fn has_active_template(self) -> bool {
        matches!(self, Self::Sessions | Self::Windows | Self::Panes)
    }

    /// Returns `true` if tmux sorts this loop in a shared static array.
    ///
    /// True for [`LoopKind::Sessions`], [`LoopKind::Windows`],
    /// [`LoopKind::Panes`] and [`LoopKind::Clients`]; tracked to record
    /// [`Fix::ReentrantLoopStaticArray`] when nested loops would have clashed
    /// in tmux.
    pub const fn uses_sort_scratch(self) -> bool {
        matches!(
            self,
            Self::Sessions | Self::Windows | Self::Panes | Self::Clients
        )
    }

    pub(crate) const fn sort_scratch_index(self) -> Option<usize> {
        match self {
            Self::Sessions => Some(0),
            Self::Windows => Some(1),
            Self::Panes => Some(2),
            Self::Clients => Some(3),
            Self::Options(_) | Self::Environment(_) => None,
        }
    }
}

/// Whether a row pushed to [`LoopRowSink`] is the current object.
///
/// For loops where [`LoopKind::has_active_template`] is `true`, rows marked
/// [`RowKind::Current`] expand the active template when provided. In window
/// loops they also drive `window_before_active`, `window_after_active`,
/// `prev_window_active` and `next_window_active`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowKind {
    Ordinary,
    Current,
}

/// Fixed UTC offset and abbreviation used for `strftime` and `#{t:...}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeZone<'a> {
    /// Offset in seconds east of UTC (positive east, negative west).
    pub offset_seconds: i64,
    /// Abbreviation emitted by `%Z` (truncated at the first NUL byte).
    pub abbreviation: &'a [u8],
}

impl TimeZone<'static> {
    /// UTC with offset `0` and abbreviation `b"UTC"`.
    pub const UTC: Self = Self {
        offset_seconds: 0,
        abbreviation: b"UTC",
    };
}

/// Case mappings and POSIX character classes for one Unicode scalar value.
///
/// Returned by [`Lookup::character_info`] for non-ASCII code points when glob
/// or regex matching uses case folding or `[:class:]` bracket expressions.
/// ASCII code points (`0..128`) are handled internally.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CharacterInfo {
    /// Lowercase mapping as a Unicode scalar value, or the code point itself.
    pub lower: u32,
    /// Uppercase mapping as a Unicode scalar value, or the code point itself.
    pub upper: u32,
    /// Bitmask of the `CharacterInfo::*` class constants set for this point.
    pub classes: u32,
}

impl CharacterInfo {
    /// Bit for POSIX `[:alnum:]`.
    pub const ALNUM: u32 = 1 << 0;
    /// Bit for POSIX `[:alpha:]`.
    pub const ALPHA: u32 = 1 << 1;
    /// Bit for POSIX `[:blank:]`.
    pub const BLANK: u32 = 1 << 2;
    /// Bit for POSIX `[:cntrl:]`.
    pub const CNTRL: u32 = 1 << 3;
    /// Bit for POSIX `[:digit:]`.
    pub const DIGIT: u32 = 1 << 4;
    /// Bit for POSIX `[:graph:]`.
    pub const GRAPH: u32 = 1 << 5;
    /// Bit for POSIX `[:lower:]`.
    pub const LOWER: u32 = 1 << 6;
    /// Bit for POSIX `[:print:]`.
    pub const PRINT: u32 = 1 << 7;
    /// Bit for POSIX `[:punct:]`.
    pub const PUNCT: u32 = 1 << 8;
    /// Bit for POSIX `[:space:]`.
    pub const SPACE: u32 = 1 << 9;
    /// Bit for POSIX `[:upper:]`.
    pub const UPPER: u32 = 1 << 10;
    /// Bit for POSIX `[:xdigit:]`.
    pub const XDIGIT: u32 = 1 << 11;
    /// Bit for `[:combining:]` (Unicode combining mark) in glob matching.
    pub const COMBINING: u32 = 1 << 12;

    pub(crate) const fn to_text_info(self) -> multiplexer_text::glob::CharacterInfo {
        multiplexer_text::glob::CharacterInfo {
            lower: self.lower,
            upper: self.upper,
            classes: self.classes,
        }
    }
}

/// Why an expansion fell outside what this expander or [`Lookup`] handles.
///
/// Carried by [`ExpandError::Outside`] when an operation needs host data or
/// locale tables that were not provided, exceeds a regex or glob bound, or is
/// rejected by a [`Lookup`] implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutsideReason {
    /// A `#(...)` shell job ran with [`Lookup::supports_jobs`] false or was
    /// rejected by [`Lookup::format_job`].
    Job,
    /// A regex exceeded a `REGEX_*` cap, used an unsupported interval form, or
    /// lacked non-ASCII [`CharacterInfo`].
    Regex,
    /// Time formatting needed a time zone and [`Lookup::time_zone`] returned
    /// `None`.
    Strftime,
    /// A `#{C:...}` search hit the default [`Lookup::pane_search`] with a pane
    /// in scope.
    PaneSearch,
    /// Floating-point arithmetic reported as outside by a [`Lookup`]
    /// implementation.
    Arithmetic,
    /// Display-width computation hit a non-ASCII code point for which
    /// [`Lookup::char_width`] returned `None`.
    NonAsciiWidth,
    /// Same-kind reentrant loop reported as outside by a [`Lookup`]
    /// implementation.
    LoopReentry,
    /// Calendar time overflow reported as outside by a [`Lookup`]
    /// implementation.
    TimeOverflow,
    /// Case-folded or `[:class:]` glob matching lacked non-ASCII
    /// [`CharacterInfo`].
    GlobLocale,
    /// Glob matching (`#{m:...}`) exceeded its work-step limit.
    GlobWork,
    /// A lookup or loop required server state the [`Lookup`] does not model.
    Observation,
    /// A `#{t/f/...}` custom time format exceeded
    /// [`FORMAT_STRFTIME_CUSTOM_BYTES_MAX`] bytes.
    UnspecifiedTimeRender,
}

impl OutsideReason {
    /// Returns the short description used by [`fmt::Display`].
    pub const fn message(self) -> &'static str {
        match self {
            Self::Job => "job",
            Self::Regex => "regex",
            Self::Strftime => "strftime",
            Self::PaneSearch => "pane search",
            Self::Arithmetic => "floating-point arithmetic",
            Self::NonAsciiWidth => "non-ASCII display width",
            Self::LoopReentry => "same-kind loop reentry",
            Self::TimeOverflow => "time overflow",
            Self::GlobLocale => "locale-dependent glob",
            Self::GlobWork => "glob past its work limit",
            Self::Observation => "unmodelled server observation",
            Self::UnspecifiedTimeRender => "unspecified time render",
        }
    }
}

impl fmt::Display for OutsideReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

/// Bounded byte buffer passed to [`Lookup::lookup`] and [`Lookup::format_job`].
///
/// Write computed bytes here (up to [`LOOKUP_VALUE_BYTES_MAX`]) and return
/// [`Value::Buffered`] or [`FormatJobOutcome::Ready`]. Any write past the cap
/// sets an overflow flag, returns `false` (or `Err` via [`fmt::Write`]), and
/// makes [`expand`] fail with [`ExpandError::OutputLimitExceeded`].
///
/// [`expand`]: crate::expand
pub struct ValueBuf<'a> {
    bytes: &'a mut Vec<u8>,
    max: u32,
    overflow: &'a mut bool,
}

impl<'a> ValueBuf<'a> {
    pub(crate) fn new(bytes: &'a mut Vec<u8>, max: u32, overflow: &'a mut bool) -> Self {
        Self {
            bytes,
            max,
            overflow,
        }
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Returns how many more bytes fit before [`LOOKUP_VALUE_BYTES_MAX`].
    pub fn remaining(&self) -> usize {
        (self.max as usize).saturating_sub(self.bytes.len())
    }

    /// Appends one byte, returning `false` and marking overflow if full.
    pub fn push_byte(&mut self, byte: u8) -> bool {
        if *self.overflow || self.bytes.len() >= self.max as usize {
            *self.overflow = true;
            return false;
        }
        self.bytes.push(byte);
        true
    }

    /// Appends `data`, or writes nothing and marks overflow if it does not fit.
    pub fn push_bytes(&mut self, data: &[u8]) -> bool {
        if *self.overflow {
            return false;
        }
        let Some(end) = self.bytes.len().checked_add(data.len()) else {
            *self.overflow = true;
            return false;
        };
        if end > self.max as usize {
            *self.overflow = true;
            return false;
        }
        self.bytes.extend_from_slice(data);
        true
    }

    /// Formats `value` as ASCII decimal, returning `false` on overflow.
    pub fn push_u64(&mut self, mut value: u64) -> bool {
        if value == 0 {
            return self.push_byte(b'0');
        }
        let mut buf = [0u8; 20];
        let mut pos = 20usize;
        while value > 0 {
            pos -= 1;
            buf[pos] = b'0' + u8::try_from(value % 10).unwrap_or(0);
            value /= 10;
        }
        self.push_bytes(&buf[pos..])
    }

    /// Formats `value` as signed ASCII decimal, returning `false` on overflow.
    pub fn push_i64(&mut self, value: i64) -> bool {
        if value < 0 && !self.push_byte(b'-') {
            return false;
        }
        self.push_u64(value.unsigned_abs())
    }
}

impl fmt::Write for ValueBuf<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.push_bytes(s.as_bytes()) {
            Ok(())
        } else {
            Err(fmt::Error)
        }
    }
}

/// Result of resolving one format variable in [`Lookup::lookup`].
///
/// Text values stop at the first NUL byte (`0x00`). Under a `#{t:...}` time
/// modifier, [`Value::Time`] supplies seconds directly (with `0` treated as
/// unset), while [`Value::Text`], [`Value::Buffered`], [`Value::Signed`] and
/// [`Value::Unsigned`] are interpreted as positive Unix timestamps (`> 0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Value<'a> {
    /// Variable is unset or unknown; expands to empty text.
    Missing,
    /// Borrowed raw bytes (truncated at the first NUL byte).
    Text(&'a [u8]),
    /// Bytes were written into the [`ValueBuf`] passed to [`Lookup::lookup`].
    Buffered,
    /// Signed 64-bit integer formatted as ASCII decimal.
    Signed(i64),
    /// Unsigned 64-bit integer formatted as ASCII decimal.
    Unsigned(u64),
    /// Unix timestamp in seconds; `0` is treated as unset.
    Time(i64),
    /// Variable needs a terminal-owned pane fact before expansion can finish.
    NeedFact(NeededFact),
    /// Variable cannot be evaluated and aborts with [`ExpandError::Outside`].
    Outside(OutsideReason),
}

/// A recorded fix where this crate avoids a tmux bug.
///
/// Reported in [`ExpandReport::fixes`] only when the expanded input would
/// have behaved differently in tmux.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fix {
    /// Nested loops of the same kind keep separate row lists instead of
    /// clobbering tmux's shared static sort array (`sort_get_*`).
    ReentrantLoopStaticArray,
    /// Custom `#{t/f/...}` time formats keep a trailing `#` instead of
    /// dropping it as tmux's `format_strip` does via `strchr`.
    StripDropsTrailingHash,
}

impl Fix {
    /// All [`Fix`] variants in iteration order.
    pub const ALL: [Self; 2] = [Self::ReentrantLoopStaticArray, Self::StripDropsTrailingHash];

    /// Returns the stable dotted identifier for this fix.
    pub const fn id(self) -> &'static str {
        match self {
            Self::ReentrantLoopStaticArray => "format.reentrant-loop-static-array",
            Self::StripDropsTrailingHash => "format.strip-drops-hashes-and-trailing",
        }
    }

    const fn bit(self) -> u8 {
        match self {
            Self::ReentrantLoopStaticArray => 1 << 0,
            Self::StripDropsTrailingHash => 1 << 1,
        }
    }
}

/// Bitset of [`Fix`] values applied during an expansion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Fixes(u8);

impl Fixes {
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns `true` if `fix` is recorded in this set.
    pub const fn contains(self, fix: Fix) -> bool {
        (self.0 & fix.bit()) != 0
    }

    /// Inserts `fix` into this set.
    pub fn record(&mut self, fix: Fix) {
        self.0 |= fix.bit();
    }

    /// Returns an iterator over the recorded fixes in [`Fix::ALL`] order.
    pub fn iter(self) -> FixesIter {
        FixesIter {
            fixes: self,
            index: 0,
        }
    }
}

/// Iterator over the [`Fix`] values recorded in a [`Fixes`] set.
#[derive(Clone, Debug)]
pub struct FixesIter {
    fixes: Fixes,
    index: u8,
}

impl Iterator for FixesIter {
    type Item = Fix;

    fn next(&mut self) -> Option<Self::Item> {
        while usize::from(self.index) < Fix::ALL.len() {
            let fix = Fix::ALL[usize::from(self.index)];
            self.index += 1;
            if self.fixes.contains(fix) {
                return Some(fix);
            }
        }
        None
    }
}

/// Summary returned in [`ExpandOutcome::Done`] after a completed expansion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExpandReport {
    /// Recorded tmux-bug fixes triggered by this expansion.
    pub fixes: Fixes,
    /// Evaluation steps consumed against [`FORMAT_STEP_LIMIT`].
    pub steps: u32,
}

/// Outcome of [`expand`] or [`expand_verbose`].
///
/// [`expand`]: crate::expand
/// [`expand_verbose`]: crate::expand_verbose
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpandOutcome<'a> {
    /// Expansion finished and wrote the result into `output`.
    Done(ExpandReport),
    /// Expansion paused because terminal-owned pane facts are missing.
    ///
    /// `output` is cleared. `facts` borrows up to [`NEEDED_FACTS_MAX`] unique
    /// requests from `scratch`, and `steps` is the work spent so far. Supply
    /// those facts and expand again.
    NeedFacts { facts: &'a [NeededFact], steps: u32 },
}

/// Limit error returned by [`Template::compile`] or [`compile`].
///
/// Malformed format syntax does not fail compilation; tmux keeps unrecognized
/// sequences as literal bytes.
///
/// [`Template::compile`]: crate::Template::compile
/// [`compile`]: crate::compile
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// Input before the first NUL byte exceeds [`TEMPLATE_BYTES_MAX`] bytes.
    TemplateTooLong { len: usize, max: u32 },
    /// Sub-template nesting exceeds [`COMPILE_DEPTH_MAX`].
    NestingLimitExceeded { max: u32 },
    /// Compilation exceeded [`COMPILE_WORK_MAX`] work units.
    WorkLimitExceeded { max: u32 },
    /// An internal compiled table exceeded its `COMPILE_*_MAX` cap.
    StorageLimitExceeded { max: u32 },
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TemplateTooLong { len, max } => {
                write!(f, "template length {len} exceeds maximum {max}")
            }
            Self::NestingLimitExceeded { max } => {
                write!(f, "template nesting exceeds compile limit {max}")
            }
            Self::WorkLimitExceeded { max } => {
                write!(f, "template compilation exceeded work limit {max}")
            }
            Self::StorageLimitExceeded { max } => {
                write!(f, "template compilation exceeded storage limit {max}")
            }
        }
    }
}

impl Error for CompileError {}

/// Error returned by [`expand`] or [`expand_verbose`].
///
/// On any error, `output` is cleared.
///
/// [`expand`]: crate::expand
/// [`expand_verbose`]: crate::expand_verbose
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpandError {
    /// Expansion hit an unhandled feature or missing host data.
    Outside(OutsideReason),
    /// Expansion exceeded [`FORMAT_STEP_LIMIT`] or [`REGEX_MATCH_BUDGET`].
    StepLimitExceeded { limit: u32 },
    /// Output, trace, lookup, loop or fuzzy storage exceeded its `*_MAX` cap.
    OutputLimitExceeded { max: u32 },
    /// Dynamic template compilation (`#{E:...}`, `#{T:...}`, `#{s/...}` or
    /// `#(...)`) failed with a [`CompileError`].
    CompileLimitExceeded(CompileError),
    /// An internal `u32` buffer offset overflowed.
    BufferOverflow,
}

impl fmt::Display for ExpandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Outside(reason) => write!(f, "outside model: {reason}"),
            Self::StepLimitExceeded { limit } => {
                write!(f, "expansion exceeded step limit {limit}")
            }
            Self::OutputLimitExceeded { max } => {
                write!(f, "expansion exceeded output limit {max}")
            }
            Self::CompileLimitExceeded(err) => write!(f, "dynamic template error: {err}"),
            Self::BufferOverflow => write!(f, "expansion buffer index overflow"),
        }
    }
}

impl Error for ExpandError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::CompileLimitExceeded(err) => Some(err),
            Self::Outside(_)
            | Self::StepLimitExceeded { .. }
            | Self::OutputLimitExceeded { .. }
            | Self::BufferOverflow => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalEntry {
    pub(crate) name: ByteSpan,
    pub(crate) value: ByteSpan,
}

/// Loop-local variables in scope during [`Lookup::lookup`].
///
/// Populated automatically for each loop row: `loop_index`, `loop_last_flag`,
/// window neighbor variables (`window_before_active`, `window_after_active`,
/// `prev_window_index`, `prev_window_active`, `next_window_index`,
/// `next_window_active`), neighbor `prev_<opt>` / `next_<opt>` options from
/// [`LoopRowSink::push_user_option`], and row entries from
/// [`LoopRowSink::push_entry`]. Check [`Locals::get`] before falling back to
/// outer variables.
#[derive(Clone, Copy, Debug)]
pub struct Locals<'a> {
    entries: &'a [LocalEntry],
    bytes: &'a [u8],
}

impl<'a> Locals<'a> {
    pub(crate) const fn new(entries: &'a [LocalEntry], bytes: &'a [u8]) -> Self {
        Self { entries, bytes }
    }

    /// Returns the value bound to loop-local variable `name` in this row.
    pub fn get(&self, name: &[u8]) -> Option<&'a [u8]> {
        for entry in self.entries {
            if entry.name.slice(self.bytes) == name {
                return Some(entry.value.slice(self.bytes));
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LoopRow<S> {
    pub(crate) scope: S,
    pub(crate) current: bool,
    pub(crate) index: u32,
    pub(crate) user_opts_start: u32,
    pub(crate) user_opts_len: u32,
    pub(crate) entries_start: u32,
    pub(crate) entries_len: u32,
}

pub(crate) struct LoopShadow<S> {
    pub(crate) slots: Vec<S>,
    pub(crate) active_depth: u32,
    pub(crate) realloc_chunks: u32,
    pub(crate) realloc_gen: u32,
}

impl<S> LoopShadow<S> {
    pub(crate) fn new() -> Self {
        Self {
            slots: Vec::new(),
            active_depth: 0,
            realloc_chunks: 0,
            realloc_gen: 0,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.slots.clear();
        self.active_depth = 0;
        self.realloc_chunks = 0;
        self.realloc_gen = 0;
    }
}

/// Collector passed to [`Lookup::loop_rows`] to emit loop rows and locals.
///
/// Call [`LoopRowSink::push_row`] for each row in the requested
/// [`SortCriteria`] order. Immediately after pushing a row, you may attach
/// user options ([`LoopRowSink::push_user_option`]) or row-local variables
/// ([`LoopRowSink::push_entry`]) to it. Stop pushing once any method returns
/// `false`: [`expand`] discards the partial loop and returns
/// [`ExpandError::OutputLimitExceeded`].
///
/// [`expand`]: crate::expand
pub struct LoopRowSink<'a, S> {
    rows: &'a mut Vec<LoopRow<S>>,
    rows_start: usize,
    user_options: &'a mut Vec<LocalEntry>,
    entries: &'a mut Vec<LocalEntry>,
    bytes: &'a mut Vec<u8>,
    overflow: &'a mut Option<u32>,
}

impl<'a, S> LoopRowSink<'a, S> {
    pub(crate) fn new(
        rows: &'a mut Vec<LoopRow<S>>,
        user_options: &'a mut Vec<LocalEntry>,
        entries: &'a mut Vec<LocalEntry>,
        bytes: &'a mut Vec<u8>,
        overflow: &'a mut Option<u32>,
    ) -> Self {
        let rows_start = rows.len();
        Self {
            rows,
            rows_start,
            user_options,
            entries,
            bytes,
            overflow,
        }
    }

    /// Appends a row with its `scope`, active marker `kind` and numeric
    /// `index`.
    ///
    /// In [`LoopKind::Windows`], `index` supplies `prev_window_index`,
    /// `next_window_index` and verbose trace labels; pass `0` for other loop
    /// kinds. Returns `false` once [`LOOP_ROWS_MAX`] or a prior cap is hit.
    pub fn push_row(&mut self, scope: S, kind: RowKind, index: u32) -> bool {
        if self.overflow.is_some() {
            return false;
        }
        if self.rows.len() >= LOOP_ROWS_MAX as usize {
            *self.overflow = Some(LOOP_ROWS_MAX);
            return false;
        }
        let Ok(user_opts_start) = u32::try_from(self.user_options.len()) else {
            *self.overflow = Some(LOOP_ENTRIES_MAX);
            return false;
        };
        let Ok(entries_start) = u32::try_from(self.entries.len()) else {
            *self.overflow = Some(LOOP_ENTRIES_MAX);
            return false;
        };
        self.rows.push(LoopRow {
            scope,
            current: kind == RowKind::Current,
            index,
            user_opts_start,
            user_opts_len: 0,
            entries_start,
            entries_len: 0,
        });
        true
    }

    /// Attaches a user option to the most recently pushed row.
    ///
    /// In [`LoopKind::Windows`], these are exposed as `prev_<name>` and
    /// `next_<name>` in adjacent rows' [`Locals`]. Returns `false` if no row
    /// has been pushed for this loop yet, or if [`LOOP_ENTRIES_MAX`] or
    /// [`OUTPUT_BYTES_MAX`] is exceeded.
    pub fn push_user_option(&mut self, name: &[u8], value: &[u8]) -> bool {
        if self.overflow.is_some() || self.rows.len() <= self.rows_start {
            return false;
        }
        if self.user_options.len() >= LOOP_ENTRIES_MAX as usize {
            *self.overflow = Some(LOOP_ENTRIES_MAX);
            return false;
        }
        let Some(row) = self.rows.last_mut() else {
            return false;
        };
        let Some(new_len) = row.user_opts_len.checked_add(1) else {
            *self.overflow = Some(LOOP_ENTRIES_MAX);
            return false;
        };
        let Some(entry) = push_local_pair(self.bytes, name, value) else {
            *self.overflow = Some(OUTPUT_BYTES_MAX);
            return false;
        };
        self.user_options.push(entry);
        row.user_opts_len = new_len;
        true
    }

    /// Attaches a row-local variable to the most recently pushed row's
    /// [`Locals`].
    ///
    /// Used by [`LoopKind::Options`] (for `option_name`, `option_value`, etc.)
    /// and [`LoopKind::Environment`] (`environ_name`, `environ_value`).
    /// Returns `false` if no row has been pushed for this loop yet, or if
    /// [`LOOP_ENTRIES_MAX`] or [`OUTPUT_BYTES_MAX`] is exceeded.
    pub fn push_entry(&mut self, name: &[u8], value: &[u8]) -> bool {
        if self.overflow.is_some() || self.rows.len() <= self.rows_start {
            return false;
        }
        if self.entries.len() >= LOOP_ENTRIES_MAX as usize {
            *self.overflow = Some(LOOP_ENTRIES_MAX);
            return false;
        }
        let Some(row) = self.rows.last_mut() else {
            return false;
        };
        let Some(new_len) = row.entries_len.checked_add(1) else {
            *self.overflow = Some(LOOP_ENTRIES_MAX);
            return false;
        };
        let Some(entry) = push_local_pair(self.bytes, name, value) else {
            *self.overflow = Some(OUTPUT_BYTES_MAX);
            return false;
        };
        self.entries.push(entry);
        row.entries_len = new_len;
        true
    }
}

pub(crate) fn push_bytes_span(buf: &mut Vec<u8>, data: &[u8]) -> Option<ByteSpan> {
    let start = u32::try_from(buf.len()).ok()?;
    let len = u32::try_from(data.len()).ok()?;
    let end = start.checked_add(len)?;
    if end > OUTPUT_BYTES_MAX {
        return None;
    }
    buf.extend_from_slice(data);
    Some(ByteSpan { start, len })
}

pub(crate) fn push_local_pair(
    bytes: &mut Vec<u8>,
    name: &[u8],
    value: &[u8],
) -> Option<LocalEntry> {
    let saved = bytes.len();
    let name_span = push_bytes_span(bytes, name)?;
    let Some(value_span) = push_bytes_span(bytes, value) else {
        bytes.truncate(saved);
        return None;
    };
    Some(LocalEntry {
        name: name_span,
        value: value_span,
    })
}

/// Result of a `#{C:...}` pane content search from [`Lookup::pane_search`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneSearchOutcome {
    /// No pane is in scope; `#{C:...}` expands to `0`.
    NoPane,
    /// Search completed for `pane`; `line` is 1-based on hit or `0` on miss.
    Matched { pane: PaneId, line: u32 },
    /// Search must wait for terminal contents; records [`PaneFact::PaneSearch`]
    /// for `pane` in [`ExpandOutcome::NeedFacts`].
    NeedFact { pane: PaneId },
    /// Search is unsupported; aborts expansion with [`ExpandError::Outside`].
    Outside(OutsideReason),
    /// Search exceeded a host cap; aborts with
    /// [`ExpandError::OutputLimitExceeded`].
    LimitExceeded { max: u32 },
}

/// Result of resolving a `#(...)` shell job in [`Lookup::format_job`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormatJobOutcome {
    /// Output (possibly empty) was written to [`ValueBuf`] and will be
    /// expanded as a format.
    Ready,
    /// Job cannot be handled; aborts expansion with [`ExpandError::Outside`].
    Outside(OutsideReason),
}

/// Host-implemented data source queried while expanding a [`Template`].
///
/// Because this crate holds no multiplexer state, clock, terminal grid or
/// process runner, [`expand`] calls methods on `Lookup` to resolve variables,
/// enumerate loops, read time and time zone, measure widths, search pane
/// contents and resolve `#(...)` shell jobs.
///
/// Nine methods are required; the rest have defaults suited to standalone use
/// (no shell jobs, no pane search, built-in Unicode width table and built-in
/// glob matching).
///
/// [`Template`]: crate::Template
/// [`expand`]: crate::expand
pub trait Lookup {
    /// Lightweight handle identifying the target object for a lookup.
    ///
    /// Passed into [`expand`] and replaced per row inside loops via
    /// [`LoopRowSink::push_row`]. `Eq` is used to detect nested same-kind loop
    /// clobbering for [`Fix::ReentrantLoopStaticArray`].
    ///
    /// [`expand`]: crate::expand
    type Scope: Copy + Eq;

    /// Resolves variable `name` in `scope`.
    ///
    /// Check `locals` first with [`Locals::get`]. When `mode` is
    /// [`LookupMode::WithoutEnvironment`], skip environment variables. Write
    /// computed text into `out` and return [`Value::Buffered`], or return a
    /// borrowed slice, integer, timestamp, [`Value::NeedFact`],
    /// [`Value::Outside`] or [`Value::Missing`].
    fn lookup<'a>(
        &'a self,
        scope: Self::Scope,
        mode: LookupMode,
        locals: &'a Locals<'a>,
        name: &[u8],
        out: &mut ValueBuf<'_>,
    ) -> Value<'a>;

    /// Returns `true` if `scope` currently has an object of `kind`.
    ///
    /// Checked before window, pane, option and environment loops and before
    /// `#{N:...}` window checks.
    fn has_object(&self, scope: Self::Scope, kind: ObjectKind) -> bool;

    /// Returns `true` if a session or window named `name` exists (`#{N:...}`).
    ///
    /// Called with [`ObjectKind::Window`] (in `scope`'s session) or
    /// [`ObjectKind::Session`] (server-wide).
    fn name_exists(&self, scope: Self::Scope, kind: ObjectKind, name: &[u8]) -> bool;

    /// Looks up a client capability, feature or environment entry (`#{I...}`).
    ///
    /// Return `b""` when unset or when `scope` has no client. Values stop at
    /// the first NUL byte.
    fn client_query<'a>(&'a self, scope: Self::Scope, query: ClientQuery, name: &[u8]) -> &'a [u8];

    /// Resolves tmux theme colour slot `index` (`0..10`) for `#{cf:...}` and
    /// `#{cb:...}`.
    ///
    /// Return a raw tmux colour code, or `None` to use tmux's built-in theme
    /// defaults.
    fn theme_colour(&self, scope: Self::Scope, index: u32) -> Option<i32>;

    /// Emits the rows for a format loop in the requested `sort` order.
    ///
    /// Push each row with [`LoopRowSink::push_row`] and attach per-row user
    /// options or locals immediately afterward. Stop if a sink method returns
    /// `false`.
    fn loop_rows(
        &self,
        scope: Self::Scope,
        kind: LoopKind,
        sort: SortCriteria,
        sink: &mut LoopRowSink<'_, Self::Scope>,
    );

    /// Returns the current wall-clock time as seconds since the Unix epoch.
    fn now_seconds(&self) -> i64;

    /// Returns the fixed time zone used for `strftime` and `#{t:...}`.
    ///
    /// Returning `None` fails time-zone-dependent formatting with
    /// [`OutsideReason::Strftime`], unless [`Lookup::utc_timestamps`] applies.
    fn time_zone(&self) -> Option<TimeZone<'_>>;

    /// Returns a monotonic timestamp in milliseconds for `#{A...}` cycling.
    ///
    /// The selected frame is `(origin_ms() / (step * 100)) % frame_count`.
    fn origin_ms(&self) -> u64;

    /// Called when an `#{A...}` modifier with multiple frames is expanded.
    ///
    /// Lets the host arm a 100 ms redraw timer only when an animation is
    /// active. Default does nothing.
    fn on_cycle_used(&self) {}

    /// Returns `true` to treat non-[`Value::Time`] timestamps as UTC when
    /// [`Lookup::time_zone`] is `None`.
    ///
    /// Applies to `#{t:...}` and `#{t/f/...}` (not `#{t/p:...}`) on text,
    /// buffered or integer values. Default returns `false`.
    fn utc_timestamps(&self) -> bool {
        false
    }

    /// Optional override for `#{m:...}` glob matching.
    ///
    /// Return `Some(matched)` to handle matching directly, or `None` (default)
    /// to use the built-in matcher backed by [`Lookup::character_info`].
    fn glob(&self, _fold: CaseFold, _pattern: &[u8], _text: &[u8]) -> Option<bool> {
        None
    }

    /// Optional pre-check to reject an unsupported loop with
    /// [`ExpandError::Outside`].
    ///
    /// Checked before [`Lookup::loop_rows`]. Default returns `None`.
    fn loop_error(
        &self,
        _scope: Self::Scope,
        _kind: LoopKind,
        _sort: SortCriteria,
    ) -> Option<OutsideReason> {
        None
    }

    /// Optional cell-width override for a non-ASCII Unicode code point.
    ///
    /// Checked before built-in width rules and [`Lookup::char_width`] (for
    /// example, tmux's `codepoint-widths` option). Default returns `None`.
    fn char_width_override(&self, _code_point: u32) -> Option<u32> {
        None
    }

    /// Returns the terminal cell width of a non-ASCII Unicode code point.
    ///
    /// Returning `None` aborts width, trim, pad or fuzzy evaluation with
    /// [`OutsideReason::NonAsciiWidth`]. Default uses the crate's built-in
    /// Unicode width table.
    fn char_width(&self, code_point: u32) -> Option<u32> {
        Some(multiplexer_text::width::code_point(code_point))
    }

    /// Returns case mappings and POSIX character classes for a non-ASCII code
    /// point.
    ///
    /// Queried by case-folded or `[:class:]` glob and regex matches. Returning
    /// `None` (default) aborts those matches with [`OutsideReason::GlobLocale`]
    /// or [`OutsideReason::Regex`].
    fn character_info(&self, _code_point: u32) -> Option<CharacterInfo> {
        None
    }

    /// Searches the active pane's contents for `term` (`#{C:...}`).
    ///
    /// Default returns [`PaneSearchOutcome::Outside`] with
    /// [`OutsideReason::PaneSearch`] if `scope` has a pane, or
    /// [`PaneSearchOutcome::NoPane`] otherwise.
    fn pane_search(
        &self,
        scope: Self::Scope,
        _term: &[u8],
        _regex: bool,
        _ignore_case: bool,
    ) -> PaneSearchOutcome {
        if self.has_object(scope, ObjectKind::Pane) {
            PaneSearchOutcome::Outside(OutsideReason::PaneSearch)
        } else {
            PaneSearchOutcome::NoPane
        }
    }

    /// Returns `true` if [`Lookup::format_job`] handles `#(...)` commands.
    ///
    /// When `false` (default) and [`Flags::no_jobs`] is not set, `#(...)`
    /// fails with [`OutsideReason::Job`].
    fn supports_jobs(&self) -> bool {
        false
    }

    /// Resolves a `#(...)` shell command, writing its output into `out`.
    ///
    /// `raw_command` is the literal text inside `#(...)` (tmux's cache key);
    /// `expanded_command` is the result of expanding `raw_command` first. Any
    /// bytes written to `out` are re-expanded as a format with `no_jobs` and
    /// `no_cycle` set and `time` cleared. Default returns
    /// [`FormatJobOutcome::Outside`] with [`OutsideReason::Job`].
    fn format_job(
        &self,
        _scope: Self::Scope,
        _flags: Flags,
        _raw_command: &[u8],
        _expanded_command: &[u8],
        _out: &mut ValueBuf<'_>,
    ) -> FormatJobOutcome {
        FormatJobOutcome::Outside(OutsideReason::Job)
    }
}

/// Reusable working buffers for [`expand`] and [`expand_verbose`].
///
/// Holds intermediate byte buffers, evaluation frames, loop tables, needed
/// facts, dynamic compilation storage, and regex and fuzzy scratch space.
/// Reuse one across calls to avoid repeated allocations once capacities are
/// warm. The type parameter `S` matches [`Lookup::Scope`].
///
/// [`expand`]: crate::expand
/// [`expand_verbose`]: crate::expand_verbose
pub struct Scratch<S> {
    pub(crate) work_bytes: Vec<u8>,
    pub(crate) temp_bytes: Vec<u8>,
    pub(crate) lookup_bytes: Vec<u8>,
    pub(crate) local_bytes: Vec<u8>,
    pub(crate) locals: Vec<LocalEntry>,
    pub(crate) loop_rows: Vec<LoopRow<S>>,
    pub(crate) loop_user_options: Vec<LocalEntry>,
    pub(crate) loop_entries: Vec<LocalEntry>,
    pub(crate) frames: Vec<Frame<S>>,
    pub(crate) loop_shadows: [LoopShadow<S>; 4],
    pub(crate) mod_args: Vec<ByteSpan>,
    pub(crate) mod_evals: Vec<EvalModifier>,
    pub(crate) needed_facts: Vec<NeededFact>,
    pub(crate) facts_full: bool,
    pub(crate) dyn_program: ProgramBuf,
    pub(crate) compile_tasks: Vec<CompileTask>,
    pub(crate) fuzzy: FuzzyScratch,
    pub(crate) regex: RegexScratch,
}

impl<S> Scratch<S> {
    pub fn new() -> Self {
        Self {
            work_bytes: Vec::new(),
            temp_bytes: Vec::new(),
            lookup_bytes: Vec::new(),
            local_bytes: Vec::new(),
            locals: Vec::new(),
            loop_rows: Vec::new(),
            loop_user_options: Vec::new(),
            loop_entries: Vec::new(),
            frames: Vec::new(),
            loop_shadows: [
                LoopShadow::new(),
                LoopShadow::new(),
                LoopShadow::new(),
                LoopShadow::new(),
            ],
            mod_args: Vec::new(),
            mod_evals: Vec::new(),
            needed_facts: Vec::new(),
            facts_full: false,
            dyn_program: ProgramBuf::new(),
            compile_tasks: Vec::new(),
            fuzzy: FuzzyScratch::new(),
            regex: RegexScratch::new(),
        }
    }

    pub(crate) fn clear(&mut self) {
        self.work_bytes.clear();
        self.temp_bytes.clear();
        self.lookup_bytes.clear();
        self.local_bytes.clear();
        self.locals.clear();
        self.loop_rows.clear();
        self.loop_user_options.clear();
        self.loop_entries.clear();
        self.frames.clear();
        for shadow in &mut self.loop_shadows {
            shadow.clear();
        }
        self.mod_args.clear();
        self.mod_evals.clear();
        self.needed_facts.clear();
        self.facts_full = false;
        self.dyn_program.clear();
        self.compile_tasks.clear();
    }
}

impl<S> Default for Scratch<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> fmt::Debug for Scratch<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scratch")
            .field("work_bytes_cap", &self.work_bytes.capacity())
            .field("frames_cap", &self.frames.capacity())
            .finish_non_exhaustive()
    }
}
