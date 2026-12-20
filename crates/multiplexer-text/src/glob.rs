//! Bounded `fnmatch`-style wildcard matching on raw bytes.
//!
//! Matches tmux's glob rules for target names, option patterns and format
//! comparisons: `*`, `?`, `\` escapes and bracket expressions (`[...]`,
//! `[!...]`, `[^...]`, ranges, POSIX classes `[:alpha:]`, equivalence classes
//! `[=a=]` and collating symbols `[.a.]`). Slashes and leading dots match like
//! any other byte.
//!
//! When both pattern and name decode as valid UTF-8 (including 5- and 6-byte
//! sequences as glibc's decoder allows), a wide-character pass runs first; if
//! it does not match, or if either slice is not valid UTF-8, a byte pass runs.
//! Every function charges work to a [`WorkBudget`] and returns
//! [`MatchError::StepLimit`] if the budget runs out.

use std::collections::HashMap;
use std::error::Error;
use std::fmt;

/// Default step limit used by the unbudgeted matching functions.
pub const MATCH_STEPS_MAX: u32 = 1_000_000;
/// Maximum backtrack stack entries kept in [`FoldScratch`] per match.
pub const FOLD_STACK_MAX: u32 = 65_536;
/// Maximum distinct `*` offsets tracked in [`FoldScratch`] per match.
pub const FOLD_VISITED_MAX: u32 = 65_536;

const CHAR_CLASS_NAME_LIMIT_PARSE: u32 = 2048;
const CHAR_CLASS_NAME_LIMIT_SKIP: u32 = 2047;
const CLASS_NAME_BUFFER_LEN: usize = 16;

const _: () = assert!(CHAR_CLASS_NAME_LIMIT_PARSE == CHAR_CLASS_NAME_LIMIT_SKIP + 1);
const _: () = assert!(CLASS_NAME_BUFFER_LEN >= b"combining".len());
const _: () = assert!(MATCH_STEPS_MAX <= u32::MAX / 64);
const _: () = assert!(FOLD_STACK_MAX > 0);
const _: () = assert!(FOLD_STACK_MAX <= FOLD_VISITED_MAX);

/// Why a glob match stopped before finishing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MatchError {
    /// The match ran out of steps or hit a folding backtrack cap.
    StepLimit {
        /// The [`WorkBudget::limit`] that was in force.
        max: u32,
    },
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<MatchError>();
};

impl fmt::Display for MatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StepLimit { max } => write!(f, "glob match exceeded {max} steps"),
        }
    }
}

impl Error for MatchError {}

/// Non-ASCII POSIX classes queried during case-sensitive matching.
///
/// [`matches_with`] and [`matches_budget_with`] call your callback with these
/// five primitives (`[:alpha:]`, `[:lower:]`, `[:upper:]`, `[:punct:]` and
/// `[:combining:]`) for code points `0x80..=0x10_ffff` during the wide pass.
/// The matcher derives `[:alnum:]`, `[:graph:]` and `[:print:]` from them and
/// handles ASCII, whitespace and control classes itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrimClass {
    Alpha,
    Lower,
    Upper,
    Punct,
    Combining,
}

/// Case-folding and POSIX class data for a non-ASCII code point.
///
/// Returned by the lookup callback passed to [`matches_fold_with`] and
/// [`matches_fold_budget_with`] for code points `>= 0x80` during the wide
/// pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CharacterInfo {
    /// Lowercase mapping of the code point, or the code point itself.
    pub lower: u32,
    /// Uppercase mapping of the code point, carried for callers; glob matching
    /// folds through `lower`.
    pub upper: u32,
    /// Bitmask of `CharacterInfo::*` POSIX class flags for the code point.
    pub classes: u32,
}

impl CharacterInfo {
    /// Bit for the `[:alnum:]` class.
    pub const ALNUM: u32 = 1 << 0;
    /// Bit for the `[:alpha:]` class.
    pub const ALPHA: u32 = 1 << 1;
    /// Bit for the `[:blank:]` class.
    pub const BLANK: u32 = 1 << 2;
    /// Bit for the `[:cntrl:]` class.
    pub const CNTRL: u32 = 1 << 3;
    /// Bit for the `[:digit:]` class.
    pub const DIGIT: u32 = 1 << 4;
    /// Bit for the `[:graph:]` class.
    pub const GRAPH: u32 = 1 << 5;
    /// Bit for the `[:lower:]` class.
    pub const LOWER: u32 = 1 << 6;
    /// Bit for the `[:print:]` class.
    pub const PRINT: u32 = 1 << 7;
    /// Bit for the `[:punct:]` class.
    pub const PUNCT: u32 = 1 << 8;
    /// Bit for the `[:space:]` class.
    pub const SPACE: u32 = 1 << 9;
    /// Bit for the `[:upper:]` class.
    pub const UPPER: u32 = 1 << 10;
    /// Bit for the `[:xdigit:]` class.
    pub const XDIGIT: u32 = 1 << 11;
    /// Bit for the `[:combining:]` class.
    pub const COMBINING: u32 = 1 << 12;
}

/// Step counter shared across one or more glob matches.
///
/// Pass the same `WorkBudget` to [`matches_budget`], [`matches_budget_with`],
/// [`matches_fold_budget`] or [`matches_fold_budget_with`] to bound total work
/// across a whole lookup, such as scanning every session or window name. Each
/// call decrements `remaining` and returns [`MatchError::StepLimit`] with
/// `limit` if it reaches zero.
///
/// ```
/// use multiplexer_text::glob::{self, MatchError, WorkBudget};
///
/// let mut budget = WorkBudget::new(15);
/// assert_eq!(glob::matches_budget(b"abc", b"abc", &mut budget), Ok(true));
/// assert_eq!(budget.remaining(), 5);
/// assert_eq!(
///     glob::matches_budget(b"abc", b"abc", &mut budget),
///     Err(MatchError::StepLimit { max: 15 }),
/// );
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WorkBudget {
    limit: u32,
    remaining: u32,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<WorkBudget>();
};

impl WorkBudget {
    #[must_use]
    pub const fn new(limit: u32) -> Self {
        Self {
            limit,
            remaining: limit,
        }
    }

    #[must_use]
    pub const fn limit(&self) -> u32 {
        self.limit
    }

    #[must_use]
    pub const fn remaining(&self) -> u32 {
        self.remaining
    }

    fn tick(&mut self) -> Result<(), MatchError> {
        if self.remaining == 0 {
            return Err(MatchError::StepLimit { max: self.limit });
        }
        self.remaining -= 1;
        Ok(())
    }
}

/// Reusable scratch space for case-folding glob matches.
///
/// Used by [`matches_fold_budget`] and [`matches_fold_budget_with`] only when
/// a pattern has a `*` followed by `[`. The matcher clears it before and after
/// each backtracking run, so reusing one `FoldScratch` across calls avoids
/// heap allocations once warm. Its stack and visited table are capped at
/// [`FOLD_STACK_MAX`] and [`FOLD_VISITED_MAX`].
pub struct FoldScratch {
    min_failed: HashMap<u32, u32>,
    stack: Vec<StarFrame>,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<FoldScratch>();
};

impl FoldScratch {
    #[must_use]
    pub fn new() -> Self {
        Self {
            min_failed: HashMap::new(),
            stack: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.min_failed.clear();
        self.stack.clear();
    }
}

impl Default for FoldScratch {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for FoldScratch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoldScratch")
            .field("min_failed_cap", &self.min_failed.capacity())
            .field("stack_cap", &self.stack.capacity())
            .finish_non_exhaustive()
    }
}

/// Match `name` against `pattern` case-sensitively with [`MATCH_STEPS_MAX`].
///
/// Uses ASCII POSIX character classes (plus built-in Unicode whitespace and
/// control points in `[:blank:]`, `[:cntrl:]`, `[:space:]` and `[:print:]`)
/// and never allocates.
///
/// ```
/// use multiplexer_text::glob;
///
/// assert_eq!(glob::matches(b"foo*?bar", b"fooXYZbar"), Ok(true));
/// assert_eq!(glob::matches(b"[a-z]", b"B"), Ok(false));
/// assert_eq!(glob::matches(b"*", b"a/b"), Ok(true));
/// ```
///
/// # Errors
///
/// Returns [`MatchError::StepLimit`] if the match exceeds [`MATCH_STEPS_MAX`]
/// steps.
pub fn matches(pattern: &[u8], name: &[u8]) -> Result<bool, MatchError> {
    matches_with(pattern, name, |_, _| false)
}

/// Same as [`matches`], but classifies non-ASCII code points via `non_ascii`.
///
/// During the wide pass, `non_ascii` is called for code points in
/// `0x80..=0x10_ffff` to answer [`PrimClass`] bracket queries. Never
/// allocates.
///
/// [`matches`]: crate::glob::matches()
///
/// ```
/// use multiplexer_text::glob::{self, PrimClass};
///
/// let non_ascii = |class: PrimClass, point: u32| {
///     matches!(
///         (class, point),
///         (PrimClass::Alpha | PrimClass::Lower, 0x00e9)
///     )
/// };
/// assert_eq!(
///     glob::matches_with(b"[[:alpha:]]", "é".as_bytes(), non_ascii),
///     Ok(true),
/// );
/// assert_eq!(
///     glob::matches_with(b"[[:upper:]]", "é".as_bytes(), non_ascii),
///     Ok(false),
/// );
/// ```
///
/// # Errors
///
/// Returns [`MatchError::StepLimit`] if the match exceeds [`MATCH_STEPS_MAX`]
/// steps.
pub fn matches_with(
    pattern: &[u8],
    name: &[u8],
    non_ascii: impl Fn(PrimClass, u32) -> bool,
) -> Result<bool, MatchError> {
    let mut budget = WorkBudget::new(MATCH_STEPS_MAX);
    matches_budget_with(pattern, name, &mut budget, non_ascii)
}

/// Same as [`matches`], charging steps against `budget`.
///
/// Never allocates.
///
/// [`matches`]: crate::glob::matches()
///
/// # Errors
///
/// Returns [`MatchError::StepLimit`] if `budget` runs out of steps.
pub fn matches_budget(
    pattern: &[u8],
    name: &[u8],
    budget: &mut WorkBudget,
) -> Result<bool, MatchError> {
    matches_budget_with(pattern, name, budget, |_, _| false)
}

/// Same as [`matches_with`], charging steps against `budget`.
///
/// Never allocates.
///
/// # Errors
///
/// Returns [`MatchError::StepLimit`] if `budget` runs out of steps.
pub fn matches_budget_with(
    pattern: &[u8],
    name: &[u8],
    budget: &mut WorkBudget,
    non_ascii: impl Fn(PrimClass, u32) -> bool,
) -> Result<bool, MatchError> {
    if is_valid_glibc_utf8(budget, pattern)?
        && is_valid_glibc_utf8(budget, name)?
        && match_core(budget, PassMode::Wide, &non_ascii, pattern, name)?
    {
        return Ok(true);
    }
    match_core(budget, PassMode::Byte, &non_ascii, pattern, name)
}

/// Match `name` against `pattern` case-insensitively (`FNM_CASEFOLD`).
///
/// Uses [`MATCH_STEPS_MAX`] and folds ASCII letters. Collating symbols
/// (`[[.A.]]`) and equivalence classes (`[[=A=]]`) stay case-sensitive, and
/// `[:upper:]` and `[:lower:]` test the unfolded character. Allocates a
/// temporary [`FoldScratch`] only when a `*` is followed by `[`.
///
/// ```
/// use multiplexer_text::glob;
///
/// assert_eq!(glob::matches_fold(b"Foo*BAR", b"fOOxyzbar"), Ok(true));
/// assert_eq!(glob::matches_fold(b"[a-z]", b"M"), Ok(true));
/// assert_eq!(glob::matches_fold(b"[[:upper:]]", b"a"), Ok(false));
/// ```
///
/// # Errors
///
/// Returns [`MatchError::StepLimit`] if the match exceeds [`MATCH_STEPS_MAX`]
/// steps, [`FOLD_STACK_MAX`] stack frames, [`FOLD_VISITED_MAX`] tracked `*`
/// offsets or `u32::MAX` byte offsets.
pub fn matches_fold(pattern: &[u8], name: &[u8]) -> Result<bool, MatchError> {
    matches_fold_with(pattern, name, |_| None)
}

/// Same as [`matches_fold`], with non-ASCII folding and classes from `table`.
///
/// During the wide pass, `table` supplies a [`CharacterInfo`] for code points
/// `>= 0x80`. Returning `None` leaves the code point unfolded and outside
/// every POSIX class.
///
/// ```
/// use multiplexer_text::glob::{self, CharacterInfo};
///
/// let table = |point: u32| match point {
///     0x00c9 => Some(CharacterInfo {
///         lower: 0x00e9,
///         upper: 0x00c9,
///         classes: CharacterInfo::ALPHA | CharacterInfo::UPPER,
///     }),
///     0x00e9 => Some(CharacterInfo {
///         lower: 0x00e9,
///         upper: 0x00c9,
///         classes: CharacterInfo::ALPHA | CharacterInfo::LOWER,
///     }),
///     _ => None,
/// };
/// assert_eq!(
///     glob::matches_fold_with("É".as_bytes(), "é".as_bytes(), table),
///     Ok(true),
/// );
/// assert_eq!(
///     glob::matches_fold_with(b"[[:upper:]]", "É".as_bytes(), table),
///     Ok(true),
/// );
/// ```
///
/// # Errors
///
/// Returns [`MatchError::StepLimit`] for the same limits as [`matches_fold`].
pub fn matches_fold_with(
    pattern: &[u8],
    name: &[u8],
    table: impl Fn(u32) -> Option<CharacterInfo>,
) -> Result<bool, MatchError> {
    let mut budget = WorkBudget::new(MATCH_STEPS_MAX);
    let mut scratch = FoldScratch::new();
    matches_fold_budget_with(pattern, name, &mut budget, &mut scratch, table)
}

/// Same as [`matches_fold`], charging `budget` and reusing `scratch`.
///
/// Allocates nothing once `scratch` has capacity for the pattern.
///
/// ```
/// use multiplexer_text::glob::{
///     self, FoldScratch, MATCH_STEPS_MAX, WorkBudget,
/// };
///
/// let mut budget = WorkBudget::new(MATCH_STEPS_MAX);
/// let mut scratch = FoldScratch::new();
/// assert_eq!(
///     glob::matches_fold_budget(
///         b"ABC*",
///         b"abcdef",
///         &mut budget,
///         &mut scratch,
///     ),
///     Ok(true),
/// );
/// ```
///
/// # Errors
///
/// Returns [`MatchError::StepLimit`] if `budget` runs out or a folding
/// backtrack limit is hit.
pub fn matches_fold_budget(
    pattern: &[u8],
    name: &[u8],
    budget: &mut WorkBudget,
    scratch: &mut FoldScratch,
) -> Result<bool, MatchError> {
    matches_fold_budget_with(pattern, name, budget, scratch, |_| None)
}

/// Same as [`matches_fold_with`], charging `budget` and reusing `scratch`.
///
/// Allocates nothing once `scratch` has capacity for the pattern.
///
/// # Errors
///
/// Returns [`MatchError::StepLimit`] if `budget` runs out or a folding
/// backtrack limit is hit.
pub fn matches_fold_budget_with(
    pattern: &[u8],
    name: &[u8],
    budget: &mut WorkBudget,
    scratch: &mut FoldScratch,
    table: impl Fn(u32) -> Option<CharacterInfo>,
) -> Result<bool, MatchError> {
    if is_valid_glibc_utf8(budget, pattern)?
        && is_valid_glibc_utf8(budget, name)?
        && fold_match_core(budget, scratch, PassMode::Wide, &table, pattern, name)?
    {
        return Ok(true);
    }
    fold_match_core(budget, scratch, PassMode::Byte, &table, pattern, name)
}

#[derive(Clone, Copy)]
struct StarFrame {
    star_p: u32,
    next_n: u32,
    limit_n: Option<u32>,
}

const _: () = assert!(size_of::<StarFrame>() <= 16);

#[derive(Clone, Copy, PartialEq, Eq)]
enum PassMode {
    Byte,
    Wide,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AtomKind {
    Plain,
    Collating,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Alnum,
    Alpha,
    Blank,
    Cntrl,
    Digit,
    Graph,
    Lower,
    Print,
    Punct,
    Space,
    Upper,
    Xdigit,
    Combining,
}

impl CharClass {
    const fn bit_mask(self) -> u32 {
        match self {
            Self::Alnum => CharacterInfo::ALNUM,
            Self::Alpha => CharacterInfo::ALPHA,
            Self::Blank => CharacterInfo::BLANK,
            Self::Cntrl => CharacterInfo::CNTRL,
            Self::Digit => CharacterInfo::DIGIT,
            Self::Graph => CharacterInfo::GRAPH,
            Self::Lower => CharacterInfo::LOWER,
            Self::Print => CharacterInfo::PRINT,
            Self::Punct => CharacterInfo::PUNCT,
            Self::Space => CharacterInfo::SPACE,
            Self::Upper => CharacterInfo::UPPER,
            Self::Xdigit => CharacterInfo::XDIGIT,
            Self::Combining => CharacterInfo::COMBINING,
        }
    }
}

enum ClassScan {
    Closed {
        class: Option<CharClass>,
        rest: usize,
    },
    Fallback,
    Overflow,
}

enum CollatingBody {
    Empty,
    Single(u32),
    Multiple,
}

enum BracketEnd {
    Closed { matched: bool, rest: usize },
    Unterminated,
    Malformed,
}

struct BracketWord {
    count: u32,
    first_symbol: u32,
    class: Option<CharClass>,
    rest: usize,
}

fn is_valid_glibc_utf8(budget: &mut WorkBudget, input: &[u8]) -> Result<bool, MatchError> {
    let mut index = 0usize;
    while index < input.len() {
        budget.tick()?;
        let Some((_, next)) = decode_glibc_utf8(input, index) else {
            return Ok(false);
        };
        index = next;
    }
    Ok(true)
}

fn decode_glibc_utf8(input: &[u8], index: usize) -> Option<(u32, usize)> {
    let lead = *input.get(index)?;
    if lead < 0x80 {
        return Some((u32::from(lead), index + 1));
    }
    let (extra, base, minimum): (usize, u8, u32) = match lead {
        0xc2..=0xdf => (1, 0xc0, 0x80),
        0xe0..=0xef => (2, 0xe0, 0x800),
        0xf0..=0xf7 => (3, 0xf0, 0x1_0000),
        0xf8..=0xfb => (4, 0xf8, 0x20_0000),
        0xfc..=0xfd => (5, 0xfc, 0x400_0000),
        _ => return None,
    };
    let next_index = index.checked_add(1)?.checked_add(extra)?;
    let suffix = input.get(index + 1..next_index)?;
    let mut value = u32::from(lead - base);
    for &byte in suffix {
        if !(0x80..=0xbf).contains(&byte) {
            return None;
        }
        value = (value << 6) | u32::from(byte - 0x80);
    }
    if value < minimum || (0xd800..=0xdfff).contains(&value) {
        return None;
    }
    Some((value, next_index))
}

fn next_symbol(mode: PassMode, input: &[u8], index: usize) -> Option<(u32, usize)> {
    match mode {
        PassMode::Byte => {
            let byte = *input.get(index)?;
            Some((u32::from(byte), index + 1))
        }
        PassMode::Wide => decode_glibc_utf8(input, index),
    }
}

fn lookup_class(name: &[u8]) -> Option<CharClass> {
    match name {
        b"alnum" => Some(CharClass::Alnum),
        b"alpha" => Some(CharClass::Alpha),
        b"blank" => Some(CharClass::Blank),
        b"cntrl" => Some(CharClass::Cntrl),
        b"digit" => Some(CharClass::Digit),
        b"graph" => Some(CharClass::Graph),
        b"lower" => Some(CharClass::Lower),
        b"print" => Some(CharClass::Print),
        b"punct" => Some(CharClass::Punct),
        b"space" => Some(CharClass::Space),
        b"upper" => Some(CharClass::Upper),
        b"xdigit" => Some(CharClass::Xdigit),
        b"combining" => Some(CharClass::Combining),
        _ => None,
    }
}

fn in_class(
    mode: PassMode,
    non_ascii: &impl Fn(PrimClass, u32) -> bool,
    class: CharClass,
    point: u32,
) -> bool {
    if point >= 0x80 && (mode == PassMode::Byte || point > 0x10_ffff) {
        return false;
    }
    let lower = (0x61..=0x7a).contains(&point);
    let upper = (0x41..=0x5a).contains(&point);
    let digit = (0x30..=0x39).contains(&point);
    let primitive = |prim: PrimClass, ascii: bool| {
        if point < 0x80 {
            ascii
        } else {
            non_ascii(prim, point)
        }
    };
    let alpha = primitive(PrimClass::Alpha, lower || upper);
    let alnum = alpha || digit;
    let punct = primitive(
        PrimClass::Punct,
        (0x21..=0x7e).contains(&point) && !(lower || upper || digit),
    );
    let graph = alnum || punct;
    let separator = (0x2028..=0x2029).contains(&point);
    let blank = matches!(
        point,
        0x09 | 0x20 | 0x1680 | 0x2000..=0x2006 | 0x2008..=0x200a | 0x205f | 0x3000
    );
    match class {
        CharClass::Alnum => alnum,
        CharClass::Alpha => alpha,
        CharClass::Blank => blank,
        CharClass::Cntrl => point <= 0x1f || (0x7f..=0x9f).contains(&point) || separator,
        CharClass::Digit => digit,
        CharClass::Graph => graph,
        CharClass::Lower => primitive(PrimClass::Lower, lower),
        CharClass::Print => graph || (blank && point != 0x09),
        CharClass::Punct => punct,
        CharClass::Space => blank || (0x0a..=0x0d).contains(&point) || separator,
        CharClass::Upper => primitive(PrimClass::Upper, upper),
        CharClass::Xdigit => {
            digit || (0x41..=0x46).contains(&point) || (0x61..=0x66).contains(&point)
        }
        CharClass::Combining => primitive(PrimClass::Combining, false),
    }
}

fn scan_class(
    budget: &mut WorkBudget,
    mode: PassMode,
    pattern: &[u8],
    start: usize,
    limit: u32,
) -> Result<ClassScan, MatchError> {
    let mut name = [0u8; CLASS_NAME_BUFFER_LEN];
    let mut name_len = 0usize;
    let mut overflowed_name = false;
    let mut left = limit;
    let mut pos = start;
    loop {
        budget.tick()?;
        if left == 0 {
            return Ok(ClassScan::Overflow);
        }
        let Some((sym, next)) = next_symbol(mode, pattern, pos) else {
            return Ok(ClassScan::Fallback);
        };
        if sym == u32::from(b':')
            && let Some((u32_bracket, after)) = next_symbol(mode, pattern, next)
            && u32_bracket == u32::from(b']')
        {
            let class = if overflowed_name {
                None
            } else {
                lookup_class(&name[..name_len])
            };
            return Ok(ClassScan::Closed { class, rest: after });
        }
        if (0x61..=0x79).contains(&sym) {
            if let Ok(byte) = u8::try_from(sym)
                && name_len < CLASS_NAME_BUFFER_LEN
            {
                name[name_len] = byte;
                name_len += 1;
            } else {
                overflowed_name = true;
            }
            left -= 1;
            pos = next;
        } else {
            return Ok(ClassScan::Fallback);
        }
    }
}

fn scan_equivalence(mode: PassMode, pattern: &[u8], start: usize) -> Option<(u32, usize)> {
    let (sym, after_sym) = next_symbol(mode, pattern, start)?;
    let (eq, after_eq) = next_symbol(mode, pattern, after_sym)?;
    let (close, after_close) = next_symbol(mode, pattern, after_eq)?;
    if eq == u32::from(b'=') && close == u32::from(b']') {
        Some((sym, after_close))
    } else {
        None
    }
}

fn scan_collating(
    budget: &mut WorkBudget,
    mode: PassMode,
    pattern: &[u8],
    start: usize,
) -> Result<Option<(CollatingBody, usize)>, MatchError> {
    let mut body = CollatingBody::Empty;
    let mut pos = start;
    while let Some((sym, next)) = next_symbol(mode, pattern, pos) {
        budget.tick()?;
        if sym == u32::from(b'.')
            && let Some((close, after)) = next_symbol(mode, pattern, next)
            && close == u32::from(b']')
        {
            return Ok(Some((body, after)));
        }
        body = match body {
            CollatingBody::Empty => CollatingBody::Single(sym),
            CollatingBody::Single(_) | CollatingBody::Multiple => CollatingBody::Multiple,
        };
        pos = next;
    }
    Ok(None)
}

fn skip_matched(
    budget: &mut WorkBudget,
    mode: PassMode,
    pattern: &[u8],
    start: usize,
) -> Result<BracketEnd, MatchError> {
    let mut pos = start;
    while let Some((sym, next)) = next_symbol(mode, pattern, pos) {
        budget.tick()?;
        if sym == u32::from(b']') {
            return Ok(BracketEnd::Closed {
                matched: true,
                rest: next,
            });
        }
        if sym == u32::from(b'\\') {
            let Some((_, after)) = next_symbol(mode, pattern, next) else {
                return Ok(BracketEnd::Malformed);
            };
            pos = after;
            continue;
        }
        if sym == u32::from(b'[')
            && let Some((kind, body)) = next_symbol(mode, pattern, next)
        {
            if kind == u32::from(b':') {
                match scan_class(budget, mode, pattern, body, CHAR_CLASS_NAME_LIMIT_SKIP)? {
                    ClassScan::Closed { rest, .. } => pos = rest,
                    ClassScan::Fallback => pos = next,
                    ClassScan::Overflow => return Ok(BracketEnd::Malformed),
                }
                continue;
            }
            if kind == u32::from(b'=') {
                let Some((_, rest)) = scan_equivalence(mode, pattern, body) else {
                    return Ok(BracketEnd::Malformed);
                };
                pos = rest;
                continue;
            }
            if kind == u32::from(b'.') {
                let Some((_, rest)) = scan_collating(budget, mode, pattern, body)? else {
                    return Ok(BracketEnd::Malformed);
                };
                pos = rest;
                continue;
            }
        }
        pos = next;
    }
    Ok(BracketEnd::Unterminated)
}

fn scan_range_end(
    budget: &mut WorkBudget,
    mode: PassMode,
    pattern: &[u8],
    start: usize,
) -> Result<Option<(u32, usize)>, MatchError> {
    let Some((sym, next)) = next_symbol(mode, pattern, start) else {
        return Ok(None);
    };
    if sym == u32::from(b'[')
        && let Some((kind, body)) = next_symbol(mode, pattern, next)
        && kind == u32::from(b'.')
    {
        return Ok(match scan_collating(budget, mode, pattern, body)? {
            Some((CollatingBody::Single(value), rest)) => Some((value, rest)),
            Some((CollatingBody::Empty | CollatingBody::Multiple, _)) | None => None,
        });
    }
    if sym == u32::from(b'\\') {
        return Ok(next_symbol(mode, pattern, next));
    }
    Ok(Some((sym, next)))
}

fn in_range(mode: PassMode, low: u32, high: u32, target: u32) -> bool {
    if mode == PassMode::Wide && high >= 0x100 {
        low == target
    } else {
        low <= target && target <= high
    }
}

fn range_start(
    budget: &mut WorkBudget,
    mode: PassMode,
    kind: AtomKind,
    sym: u32,
    target: u32,
    pattern: &[u8],
    rest: usize,
) -> Result<Option<(bool, usize)>, MatchError> {
    let Some((dash, bound)) = next_symbol(mode, pattern, rest) else {
        return Ok(Some((sym == target, rest)));
    };
    if dash != u32::from(b'-') {
        return Ok(Some((sym == target, rest)));
    }
    if let Some((close, _)) = next_symbol(mode, pattern, bound)
        && close == u32::from(b']')
    {
        return Ok(Some((kind == AtomKind::Plain && sym == target, rest)));
    }
    if bound == pattern.len() && sym == target {
        return Ok(Some((true, rest)));
    }
    if mode == PassMode::Wide && target >= 0x100 {
        let after = match next_symbol(mode, pattern, bound) {
            Some((_, skipped)) => skipped,
            None => bound,
        };
        return Ok(Some((false, after)));
    }
    let Some((endpoint, after)) = scan_range_end(budget, mode, pattern, bound)? else {
        return Ok(None);
    };
    Ok(Some((in_range(mode, sym, endpoint, target), after)))
}

fn parse_atom(
    budget: &mut WorkBudget,
    mode: PassMode,
    non_ascii: &impl Fn(PrimClass, u32) -> bool,
    sym: u32,
    target: u32,
    pattern: &[u8],
    rest: usize,
) -> Result<Option<(bool, usize)>, MatchError> {
    if sym == u32::from(b'\\') {
        let Some((escaped, tail)) = next_symbol(mode, pattern, rest) else {
            return Ok(None);
        };
        return range_start(
            budget,
            mode,
            AtomKind::Plain,
            escaped,
            target,
            pattern,
            tail,
        );
    }
    if sym == u32::from(b'[')
        && let Some((kind, body)) = next_symbol(mode, pattern, rest)
    {
        if kind == u32::from(b':') {
            return match scan_class(budget, mode, pattern, body, CHAR_CLASS_NAME_LIMIT_PARSE)? {
                ClassScan::Closed { class, rest: after } => Ok(class.map(|matched_class| {
                    (in_class(mode, non_ascii, matched_class, target), after)
                })),
                ClassScan::Fallback => {
                    range_start(budget, mode, AtomKind::Plain, sym, target, pattern, rest)
                }
                ClassScan::Overflow => Ok(None),
            };
        }
        if kind == u32::from(b'=') {
            return match scan_equivalence(mode, pattern, body) {
                Some((value, after)) => Ok(Some((value == target, after))),
                None => range_start(budget, mode, AtomKind::Plain, sym, target, pattern, rest),
            };
        }
        if kind == u32::from(b'.') {
            return match scan_collating(budget, mode, pattern, body)? {
                Some((CollatingBody::Single(value), after_symbol)) => range_start(
                    budget,
                    mode,
                    AtomKind::Collating,
                    value,
                    target,
                    pattern,
                    after_symbol,
                ),
                Some((CollatingBody::Empty | CollatingBody::Multiple, _)) | None => Ok(None),
            };
        }
    }
    range_start(budget, mode, AtomKind::Plain, sym, target, pattern, rest)
}

fn bracket_body(
    budget: &mut WorkBudget,
    mode: PassMode,
    non_ascii: &impl Fn(PrimClass, u32) -> bool,
    pattern: &[u8],
    start: usize,
    target: u32,
) -> Result<BracketEnd, MatchError> {
    let mut pos = start;
    let mut first = true;
    while let Some((sym, rest)) = next_symbol(mode, pattern, pos) {
        budget.tick()?;
        if !first && sym == u32::from(b']') {
            return Ok(BracketEnd::Closed {
                matched: false,
                rest,
            });
        }
        let Some((hit, after)) = parse_atom(budget, mode, non_ascii, sym, target, pattern, rest)?
        else {
            return Ok(BracketEnd::Malformed);
        };
        if hit {
            return skip_matched(budget, mode, pattern, after);
        }
        pos = after;
        first = false;
    }
    Ok(BracketEnd::Unterminated)
}

fn bracket_step(
    budget: &mut WorkBudget,
    mode: PassMode,
    non_ascii: &impl Fn(PrimClass, u32) -> bool,
    pattern: &[u8],
    start: usize,
    target: u32,
) -> Result<Option<usize>, MatchError> {
    let (negated, body_start) = match next_symbol(mode, pattern, start) {
        Some((sym, rest)) if sym == u32::from(b'!') || sym == u32::from(b'^') => (true, rest),
        _ => (false, start),
    };
    Ok(
        match bracket_body(budget, mode, non_ascii, pattern, body_start, target)? {
            BracketEnd::Closed { matched, rest } => (matched != negated).then_some(rest),
            BracketEnd::Unterminated => (target == u32::from(b'[')).then_some(start),
            BracketEnd::Malformed => None,
        },
    )
}

fn step(
    budget: &mut WorkBudget,
    mode: PassMode,
    non_ascii: &impl Fn(PrimClass, u32) -> bool,
    pattern: &[u8],
    sym: u32,
    rest: usize,
    target: u32,
) -> Result<Option<usize>, MatchError> {
    if sym == u32::from(b'?') {
        Ok(Some(rest))
    } else if sym == u32::from(b'\\') {
        let Some((escaped, tail)) = next_symbol(mode, pattern, rest) else {
            return Ok(None);
        };
        Ok((escaped == target).then_some(tail))
    } else if sym == u32::from(b'[') {
        bracket_step(budget, mode, non_ascii, pattern, rest, target)
    } else {
        Ok((sym == target).then_some(rest))
    }
}

fn collapse_stars(
    budget: &mut WorkBudget,
    mode: PassMode,
    pattern: &[u8],
    p_start: usize,
    name: &[u8],
    n_start: usize,
) -> Result<Option<(usize, usize)>, MatchError> {
    let mut p_pos = p_start;
    let mut n_pos = n_start;
    while let Some((sym, p_rest)) = next_symbol(mode, pattern, p_pos) {
        budget.tick()?;
        if sym == u32::from(b'*') {
            p_pos = p_rest;
        } else if sym == u32::from(b'?') {
            let Some((_, n_rest)) = next_symbol(mode, name, n_pos) else {
                return Ok(None);
            };
            p_pos = p_rest;
            n_pos = n_rest;
        } else {
            break;
        }
    }
    Ok(Some((p_pos, n_pos)))
}

fn match_segment(
    budget: &mut WorkBudget,
    mode: PassMode,
    non_ascii: &impl Fn(PrimClass, u32) -> bool,
    pattern: &[u8],
    p_start: usize,
    name: &[u8],
    n_start: usize,
) -> Result<Option<(usize, usize)>, MatchError> {
    let mut p_pos = p_start;
    let mut n_pos = n_start;
    loop {
        budget.tick()?;
        let Some((sym, p_rest)) = next_symbol(mode, pattern, p_pos) else {
            return Ok((n_pos == name.len()).then_some((p_pos, n_pos)));
        };
        if sym == u32::from(b'*') {
            return Ok(Some((p_pos, n_pos)));
        }
        let Some((target, n_rest)) = next_symbol(mode, name, n_pos) else {
            return Ok(None);
        };
        let Some(next_p) = step(budget, mode, non_ascii, pattern, sym, p_rest, target)? else {
            return Ok(None);
        };
        p_pos = next_p;
        n_pos = n_rest;
    }
}

fn find_first_segment(
    budget: &mut WorkBudget,
    mode: PassMode,
    non_ascii: &impl Fn(PrimClass, u32) -> bool,
    pattern: &[u8],
    p_start: usize,
    name: &[u8],
    n_start: usize,
) -> Result<Option<(usize, usize)>, MatchError> {
    let mut n_pos = n_start;
    while let Some((_, next_n)) = next_symbol(mode, name, n_pos) {
        budget.tick()?;
        if let Some(hit) = match_segment(budget, mode, non_ascii, pattern, p_start, name, n_pos)? {
            return Ok(Some(hit));
        }
        n_pos = next_n;
    }
    Ok(None)
}

fn match_core(
    budget: &mut WorkBudget,
    mode: PassMode,
    non_ascii: &impl Fn(PrimClass, u32) -> bool,
    pattern: &[u8],
    name: &[u8],
) -> Result<bool, MatchError> {
    let mut p_pos = 0usize;
    let mut n_pos = 0usize;
    loop {
        budget.tick()?;
        let Some((sym, p_rest)) = next_symbol(mode, pattern, p_pos) else {
            return Ok(n_pos == name.len());
        };
        if sym == u32::from(b'*') {
            let Some((next_p, next_n)) =
                collapse_stars(budget, mode, pattern, p_rest, name, n_pos)?
            else {
                return Ok(false);
            };
            if next_p == pattern.len() {
                return Ok(true);
            }
            let Some((after_p, after_n)) =
                find_first_segment(budget, mode, non_ascii, pattern, next_p, name, next_n)?
            else {
                return Ok(false);
            };
            p_pos = after_p;
            n_pos = after_n;
        } else {
            let Some((target, n_rest)) = next_symbol(mode, name, n_pos) else {
                return Ok(false);
            };
            let Some(next_p) = step(budget, mode, non_ascii, pattern, sym, p_rest, target)? else {
                return Ok(false);
            };
            p_pos = next_p;
            n_pos = n_rest;
        }
    }
}

fn ascii_lower(point: u32) -> u32 {
    if (0x41..=0x5a).contains(&point) {
        point + 32
    } else {
        point
    }
}

fn fold_lower(mode: PassMode, table: &impl Fn(u32) -> Option<CharacterInfo>, point: u32) -> u32 {
    if point < 0x80 {
        return ascii_lower(point);
    }
    match mode {
        PassMode::Byte => point,
        PassMode::Wide => table(point).map_or(point, |info| info.lower),
    }
}

fn ascii_class(class: CharClass, point: u32) -> bool {
    let lower = (0x61..=0x7a).contains(&point);
    let upper = (0x41..=0x5a).contains(&point);
    let digit = (0x30..=0x39).contains(&point);
    let alpha = upper || lower;
    let alnum = alpha || digit;
    let graph = (0x21..=0x7e).contains(&point);
    match class {
        CharClass::Alnum => alnum,
        CharClass::Alpha => alpha,
        CharClass::Blank => point == 0x09 || point == 0x20,
        CharClass::Cntrl => point < 0x20 || point == 0x7f,
        CharClass::Digit => digit,
        CharClass::Graph => graph,
        CharClass::Lower => lower,
        CharClass::Print => graph || point == 0x20,
        CharClass::Punct => graph && !alnum,
        CharClass::Space => (0x09..=0x0d).contains(&point) || point == 0x20,
        CharClass::Upper => upper,
        CharClass::Xdigit => {
            digit || (0x41..=0x46).contains(&point) || (0x61..=0x66).contains(&point)
        }
        CharClass::Combining => false,
    }
}

fn fold_char_class(
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    class: CharClass,
    point: u32,
) -> bool {
    if point < 0x80 {
        return ascii_class(class, point);
    }
    match mode {
        PassMode::Byte => false,
        PassMode::Wide => table(point).is_some_and(|info| (info.classes & class.bit_mask()) != 0),
    }
}

fn take_bracket_word(
    budget: &mut WorkBudget,
    mode: PassMode,
    pattern: &[u8],
    start: usize,
    mark: u8,
) -> Result<Option<BracketWord>, MatchError> {
    let mut name = [0u8; CLASS_NAME_BUFFER_LEN];
    let mut name_len = 0usize;
    let mut valid_class_name = true;
    let mut count = 0u32;
    let mut first_symbol = 0u32;
    let mut pos = start;
    while let Some((sym, next)) = next_symbol(mode, pattern, pos) {
        budget.tick()?;
        if sym == u32::from(mark)
            && let Some((close, after)) = next_symbol(mode, pattern, next)
            && close == u32::from(b']')
        {
            let class = if valid_class_name {
                lookup_class(&name[..name_len])
            } else {
                None
            };
            return Ok(Some(BracketWord {
                count,
                first_symbol,
                class,
                rest: after,
            }));
        }
        if count == 0 {
            first_symbol = sym;
        }
        count = count.saturating_add(1);
        if sym < 0x80
            && let Ok(byte) = u8::try_from(sym)
            && name_len < CLASS_NAME_BUFFER_LEN
        {
            name[name_len] = byte;
            name_len += 1;
        } else {
            valid_class_name = false;
        }
        pos = next;
    }
    Ok(None)
}

fn fold_bracket_endpoint(
    budget: &mut WorkBudget,
    mode: PassMode,
    pattern: &[u8],
    start: usize,
) -> Result<Option<(u32, usize)>, MatchError> {
    let Some((sym, next)) = next_symbol(mode, pattern, start) else {
        return Ok(None);
    };
    if sym == u32::from(b'[')
        && let Some((kind, body)) = next_symbol(mode, pattern, next)
        && kind == u32::from(b'.')
    {
        let Some(word) = take_bracket_word(budget, mode, pattern, body, b'.')? else {
            return Ok(None);
        };
        return Ok((word.count == 1).then_some((word.first_symbol, word.rest)));
    }
    if sym == u32::from(b'\\') {
        return Ok(next_symbol(mode, pattern, next));
    }
    Ok(Some((sym, next)))
}

fn fold_after_bracket_hit(
    budget: &mut WorkBudget,
    mode: PassMode,
    pattern: &[u8],
    start: usize,
) -> Result<BracketEnd, MatchError> {
    let mut pos = start;
    while let Some((sym, next)) = next_symbol(mode, pattern, pos) {
        budget.tick()?;
        if sym == u32::from(b']') {
            return Ok(BracketEnd::Closed {
                matched: true,
                rest: next,
            });
        }
        if sym == u32::from(b'\\') {
            let Some((_, after)) = next_symbol(mode, pattern, next) else {
                return Ok(BracketEnd::Malformed);
            };
            pos = after;
            continue;
        }
        if sym == u32::from(b'[')
            && let Some((kind, body)) = next_symbol(mode, pattern, next)
        {
            if kind == u32::from(b':') {
                pos = match take_bracket_word(budget, mode, pattern, body, b':')? {
                    Some(word) => word.rest,
                    None => next,
                };
                continue;
            }
            if kind == u32::from(b'=') {
                let Some((_, after)) = scan_equivalence(mode, pattern, body) else {
                    return Ok(BracketEnd::Malformed);
                };
                pos = after;
                continue;
            }
            if kind == u32::from(b'.') {
                let Some(word) = take_bracket_word(budget, mode, pattern, body, b'.')? else {
                    return Ok(BracketEnd::Malformed);
                };
                pos = word.rest;
                continue;
            }
        }
        pos = next;
    }
    Ok(BracketEnd::Unterminated)
}

fn fold_range_start(
    budget: &mut WorkBudget,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    kind: AtomKind,
    sym: u32,
    target: u32,
    pattern: &[u8],
    rest: usize,
) -> Result<Option<(bool, usize)>, MatchError> {
    let equal = match kind {
        AtomKind::Collating => sym == target,
        AtomKind::Plain => fold_lower(mode, table, sym) == fold_lower(mode, table, target),
    };
    let Some((dash, bound)) = next_symbol(mode, pattern, rest) else {
        return Ok(Some((equal, rest)));
    };
    if dash != u32::from(b'-') {
        return Ok(Some((equal, rest)));
    }
    if let Some((close, _)) = next_symbol(mode, pattern, bound)
        && close == u32::from(b']')
    {
        return Ok(Some((equal && kind == AtomKind::Plain, rest)));
    }
    if bound == pattern.len() {
        return Ok(Some((equal, rest)));
    }
    let Some((endpoint, after)) = fold_bracket_endpoint(budget, mode, pattern, bound)? else {
        return Ok(None);
    };
    let low = fold_lower(mode, table, sym);
    let high = fold_lower(mode, table, endpoint);
    let test = fold_lower(mode, table, target);
    let hit = if mode == PassMode::Wide && high >= 0x100 {
        low == test && test < 0x100
    } else {
        low <= test && test <= high
    };
    Ok(Some((hit, after)))
}

fn fold_parse_bracket_atom(
    budget: &mut WorkBudget,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    kind: u32,
    body: usize,
    target: u32,
    pattern: &[u8],
    rest: usize,
) -> Result<Option<(bool, usize)>, MatchError> {
    if kind == u32::from(b':') {
        return match take_bracket_word(budget, mode, pattern, body, b':')? {
            None => fold_range_start(
                budget,
                mode,
                table,
                AtomKind::Plain,
                u32::from(b'['),
                target,
                pattern,
                rest,
            ),
            Some(word) => Ok(word
                .class
                .map(|class| (fold_char_class(mode, table, class, target), word.rest))),
        };
    }
    if kind == u32::from(b'=') {
        return match scan_equivalence(mode, pattern, body) {
            Some((value, after)) => Ok(Some((value == target, after))),
            None => fold_range_start(
                budget,
                mode,
                table,
                AtomKind::Plain,
                u32::from(b'['),
                target,
                pattern,
                rest,
            ),
        };
    }
    let Some(word) = take_bracket_word(budget, mode, pattern, body, b'.')? else {
        return Ok(None);
    };
    if word.count != 1 {
        return Ok(None);
    }
    fold_range_start(
        budget,
        mode,
        table,
        AtomKind::Collating,
        word.first_symbol,
        target,
        pattern,
        word.rest,
    )
}

fn fold_parse_atom(
    budget: &mut WorkBudget,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    sym: u32,
    target: u32,
    pattern: &[u8],
    rest: usize,
) -> Result<Option<(bool, usize)>, MatchError> {
    if sym == u32::from(b'\\') {
        let Some((escaped, tail)) = next_symbol(mode, pattern, rest) else {
            return Ok(None);
        };
        return fold_range_start(
            budget,
            mode,
            table,
            AtomKind::Plain,
            escaped,
            target,
            pattern,
            tail,
        );
    }
    if sym == u32::from(b'[')
        && let Some((kind, body)) = next_symbol(mode, pattern, rest)
        && (kind == u32::from(b':') || kind == u32::from(b'=') || kind == u32::from(b'.'))
    {
        return fold_parse_bracket_atom(budget, mode, table, kind, body, target, pattern, rest);
    }
    fold_range_start(
        budget,
        mode,
        table,
        AtomKind::Plain,
        sym,
        target,
        pattern,
        rest,
    )
}

fn fold_bracket_body(
    budget: &mut WorkBudget,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    start: usize,
    target: u32,
) -> Result<BracketEnd, MatchError> {
    let mut pos = start;
    let mut first = true;
    while let Some((sym, rest)) = next_symbol(mode, pattern, pos) {
        budget.tick()?;
        if !first && sym == u32::from(b']') {
            return Ok(BracketEnd::Closed {
                matched: false,
                rest,
            });
        }
        let Some((hit, after)) = fold_parse_atom(budget, mode, table, sym, target, pattern, rest)?
        else {
            return Ok(BracketEnd::Malformed);
        };
        if hit {
            return fold_after_bracket_hit(budget, mode, pattern, after);
        }
        pos = after;
        first = false;
    }
    Ok(BracketEnd::Unterminated)
}

fn fold_bracket_step(
    budget: &mut WorkBudget,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    start: usize,
    target: u32,
) -> Result<Option<usize>, MatchError> {
    let (negated, body_start) = match next_symbol(mode, pattern, start) {
        Some((sym, rest)) if sym == u32::from(b'!') || sym == u32::from(b'^') => (true, rest),
        _ => (false, start),
    };
    Ok(
        match fold_bracket_body(budget, mode, table, pattern, body_start, target)? {
            BracketEnd::Closed { matched, rest } => (matched != negated).then_some(rest),
            BracketEnd::Unterminated => (target == u32::from(b'[')).then_some(start),
            BracketEnd::Malformed => None,
        },
    )
}

fn fold_step(
    budget: &mut WorkBudget,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    sym: u32,
    rest: usize,
    target: u32,
) -> Result<Option<usize>, MatchError> {
    if sym == u32::from(b'?') {
        Ok(Some(rest))
    } else if sym == u32::from(b'\\') {
        let Some((escaped, tail)) = next_symbol(mode, pattern, rest) else {
            return Ok(None);
        };
        Ok((fold_lower(mode, table, escaped) == fold_lower(mode, table, target)).then_some(tail))
    } else if sym == u32::from(b'[') {
        fold_bracket_step(budget, mode, table, pattern, rest, target)
    } else {
        Ok((fold_lower(mode, table, sym) == fold_lower(mode, table, target)).then_some(rest))
    }
}

fn contains_byte(budget: &mut WorkBudget, bytes: &[u8], target: u8) -> Result<bool, MatchError> {
    for &byte in bytes {
        budget.tick()?;
        if byte == target {
            return Ok(true);
        }
    }
    Ok(false)
}

fn to_offset(budget: &WorkBudget, pos: usize) -> Result<u32, MatchError> {
    u32::try_from(pos).map_err(|_| MatchError::StepLimit { max: budget.limit })
}

fn push_star_frame(
    budget: &WorkBudget,
    mode: PassMode,
    name: &[u8],
    star_p: usize,
    star_n: usize,
    scratch: &mut FoldScratch,
) -> Result<bool, MatchError> {
    let pattern_offset = to_offset(budget, star_p)?;
    let name_offset = to_offset(budget, star_n)?;
    let limit_n = scratch.min_failed.get(&pattern_offset).copied();
    if star_n >= name.len() || limit_n.is_some_and(|limit| name_offset >= limit) {
        return Ok(false);
    }
    if limit_n.is_none() && scratch.min_failed.len() >= FOLD_VISITED_MAX as usize {
        return Err(MatchError::StepLimit { max: budget.limit });
    }
    scratch.min_failed.insert(pattern_offset, name_offset);
    if let Some((_, after_n)) = next_symbol(mode, name, star_n)
        && after_n < name.len()
    {
        let next_offset = to_offset(budget, after_n)?;
        if limit_n.is_none_or(|limit| next_offset < limit) {
            if let Some(top) = scratch.stack.last() {
                assert!(
                    top.star_p < pattern_offset,
                    "star frame order: top={} new={}",
                    top.star_p,
                    pattern_offset
                );
            }
            if scratch.stack.len() >= FOLD_STACK_MAX as usize {
                return Err(MatchError::StepLimit { max: budget.limit });
            }
            scratch.stack.push(StarFrame {
                star_p: pattern_offset,
                next_n: next_offset,
                limit_n,
            });
        }
    }
    Ok(true)
}

fn fold_advance_until_star_or_fail(
    budget: &mut WorkBudget,
    scratch: &mut FoldScratch,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    name: &[u8],
    p_pos: &mut usize,
    n_pos: &mut usize,
) -> Result<bool, MatchError> {
    loop {
        budget.tick()?;
        let Some((sym, p_rest)) = next_symbol(mode, pattern, *p_pos) else {
            return Ok(*n_pos == name.len());
        };
        if sym == u32::from(b'*') {
            let Some((star_p, star_n)) =
                collapse_stars(budget, mode, pattern, p_rest, name, *n_pos)?
            else {
                return Ok(false);
            };
            if star_p == pattern.len() {
                return Ok(true);
            }
            if !push_star_frame(budget, mode, name, star_p, star_n, scratch)? {
                return Ok(false);
            }
            *p_pos = star_p;
            *n_pos = star_n;
        } else {
            let Some((target, n_rest)) = next_symbol(mode, name, *n_pos) else {
                return Ok(false);
            };
            let Some(next_p) = fold_step(budget, mode, table, pattern, sym, p_rest, target)? else {
                return Ok(false);
            };
            *p_pos = next_p;
            *n_pos = n_rest;
        }
    }
}

fn fold_match_backtrack(
    budget: &mut WorkBudget,
    scratch: &mut FoldScratch,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    first_star_p: usize,
    name: &[u8],
    first_star_n: usize,
) -> Result<bool, MatchError> {
    scratch.clear();
    let result = fold_match_backtrack_run(
        budget,
        scratch,
        mode,
        table,
        pattern,
        first_star_p,
        name,
        first_star_n,
    );
    scratch.clear();
    result
}

fn fold_match_backtrack_run(
    budget: &mut WorkBudget,
    scratch: &mut FoldScratch,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    first_star_p: usize,
    name: &[u8],
    first_star_n: usize,
) -> Result<bool, MatchError> {
    if !push_star_frame(budget, mode, name, first_star_p, first_star_n, scratch)? {
        return Ok(false);
    }
    let mut p_pos = first_star_p;
    let mut n_pos = first_star_n;
    loop {
        if fold_advance_until_star_or_fail(
            budget, scratch, mode, table, pattern, name, &mut p_pos, &mut n_pos,
        )? {
            return Ok(true);
        }
        let Some(frame) = scratch.stack.pop() else {
            return Ok(false);
        };
        budget.tick()?;
        p_pos = frame.star_p as usize;
        n_pos = frame.next_n as usize;
        if let Some((_, after_n)) = next_symbol(mode, name, n_pos)
            && after_n < name.len()
        {
            let after_n_u32 = to_offset(budget, after_n)?;
            if frame.limit_n.is_none_or(|limit| after_n_u32 < limit) {
                if let Some(top) = scratch.stack.last() {
                    assert!(
                        top.star_p < frame.star_p,
                        "star frame order: top={} current={}",
                        top.star_p,
                        frame.star_p
                    );
                }
                assert!(
                    scratch.stack.len() < FOLD_STACK_MAX as usize,
                    "stack len after pop: len={} max={}",
                    scratch.stack.len(),
                    FOLD_STACK_MAX
                );
                scratch.stack.push(StarFrame {
                    star_p: frame.star_p,
                    next_n: after_n_u32,
                    limit_n: frame.limit_n,
                });
            }
        }
    }
}

fn fold_match_segment(
    budget: &mut WorkBudget,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    p_start: usize,
    name: &[u8],
    n_start: usize,
) -> Result<Option<(usize, usize)>, MatchError> {
    let mut p_pos = p_start;
    let mut n_pos = n_start;
    loop {
        budget.tick()?;
        let Some((sym, p_rest)) = next_symbol(mode, pattern, p_pos) else {
            return Ok((n_pos == name.len()).then_some((p_pos, n_pos)));
        };
        if sym == u32::from(b'*') {
            return Ok(Some((p_pos, n_pos)));
        }
        let Some((target, n_rest)) = next_symbol(mode, name, n_pos) else {
            return Ok(None);
        };
        let Some(next_p) = fold_step(budget, mode, table, pattern, sym, p_rest, target)? else {
            return Ok(None);
        };
        p_pos = next_p;
        n_pos = n_rest;
    }
}

fn fold_find_first_segment(
    budget: &mut WorkBudget,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    p_start: usize,
    name: &[u8],
    n_start: usize,
) -> Result<Option<(usize, usize)>, MatchError> {
    let mut n_pos = n_start;
    while let Some((_, next_n)) = next_symbol(mode, name, n_pos) {
        budget.tick()?;
        if let Some(hit) = fold_match_segment(budget, mode, table, pattern, p_start, name, n_pos)? {
            return Ok(Some(hit));
        }
        n_pos = next_n;
    }
    Ok(None)
}

fn fold_match_no_brackets(
    budget: &mut WorkBudget,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    first_star_p: usize,
    name: &[u8],
    first_star_n: usize,
) -> Result<bool, MatchError> {
    let Some((mut p_pos, mut n_pos)) = fold_find_first_segment(
        budget,
        mode,
        table,
        pattern,
        first_star_p,
        name,
        first_star_n,
    )?
    else {
        return Ok(false);
    };
    loop {
        budget.tick()?;
        let Some((sym, p_rest)) = next_symbol(mode, pattern, p_pos) else {
            return Ok(n_pos == name.len());
        };
        assert_eq!(sym, u32::from(b'*'));
        let Some((star_p, star_n)) = collapse_stars(budget, mode, pattern, p_rest, name, n_pos)?
        else {
            return Ok(false);
        };
        if star_p == pattern.len() {
            return Ok(true);
        }
        let Some((after_p, after_n)) =
            fold_find_first_segment(budget, mode, table, pattern, star_p, name, star_n)?
        else {
            return Ok(false);
        };
        p_pos = after_p;
        n_pos = after_n;
    }
}

fn fold_match_core(
    budget: &mut WorkBudget,
    scratch: &mut FoldScratch,
    mode: PassMode,
    table: &impl Fn(u32) -> Option<CharacterInfo>,
    pattern: &[u8],
    name: &[u8],
) -> Result<bool, MatchError> {
    let mut p_pos = 0usize;
    let mut n_pos = 0usize;
    loop {
        budget.tick()?;
        let Some((sym, p_rest)) = next_symbol(mode, pattern, p_pos) else {
            return Ok(n_pos == name.len());
        };
        if sym == u32::from(b'*') {
            let Some((star_p, star_n)) =
                collapse_stars(budget, mode, pattern, p_rest, name, n_pos)?
            else {
                return Ok(false);
            };
            if star_p == pattern.len() {
                return Ok(true);
            }
            if contains_byte(budget, &pattern[star_p..], b'[')? {
                return fold_match_backtrack(
                    budget, scratch, mode, table, pattern, star_p, name, star_n,
                );
            }
            return fold_match_no_brackets(budget, mode, table, pattern, star_p, name, star_n);
        }
        let Some((target, n_rest)) = next_symbol(mode, name, n_pos) else {
            return Ok(false);
        };
        let Some(next_p) = fold_step(budget, mode, table, pattern, sym, p_rest, target)? else {
            return Ok(false);
        };
        p_pos = next_p;
        n_pos = n_rest;
    }
}
