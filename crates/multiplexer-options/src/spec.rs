use crate::store::{ArrayKey, ArrayKeyRef};
use crate::table::{OPTION_RENAMES, OPTION_TABLE};

/// The kind of value a built-in option holds in [`OptionSpec`].
///
/// Each variant pairs with the matching variant of [`ScalarValue`].
///
/// [`ScalarValue`]: crate::ScalarValue
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OptionType {
    /// Raw bytes; may also require a glob, style or colour check.
    String,
    /// Signed integer bounded by [`OptionSpec::minimum`] and
    /// [`OptionSpec::maximum`].
    Number,
    /// A tmux key name, stored as a [`KeyCode`].
    ///
    /// [`KeyCode`]: multiplexer_text::key::KeyCode
    Key,
    /// A tmux colour specification, stored as a [`Colour`].
    ///
    /// [`Colour`]: multiplexer_text::colour::Colour
    Colour,
    /// A boolean accepting `on`/`off`, `yes`/`no` and `1`/`0`.
    Flag,
    /// One of the fixed names in [`OptionSpec::choices`], stored by index.
    Choice,
    /// A parsed tmux command list, used by hooks and
    /// `default-client-command`.
    Command,
}

/// Bitmask of scopes where a built-in option can live.
///
/// Combine the four scope constants with bitwise OR; a window option that can
/// also be overridden per pane sets both `WINDOW` and `PANE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScopeMask(u8);

impl ScopeMask {
    /// Server scope bit (`-s`).
    pub const SERVER: u8 = 1 << 0;
    /// Session scope bit (global or per-session).
    pub const SESSION: u8 = 1 << 1;
    /// Window scope bit (`-w`, global or per-window).
    pub const WINDOW: u8 = 1 << 2;
    /// Pane scope bit (`-p`, per-pane).
    pub const PANE: u8 = 1 << 3;

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn is_server(self) -> bool {
        (self.0 & Self::SERVER) != 0
    }

    pub const fn is_session(self) -> bool {
        (self.0 & Self::SESSION) != 0
    }

    pub const fn is_window(self) -> bool {
        (self.0 & Self::WINDOW) != 0
    }

    pub const fn is_pane(self) -> bool {
        (self.0 & Self::PANE) != 0
    }
}

/// Bitmask of extra traits on a built-in [`OptionSpec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OptionFlags(u8);

impl OptionFlags {
    /// Stored as a keyed array of items rather than a single scalar.
    pub const ARRAY: u8 = 1 << 0;
    /// Built-in hook, hidden from `show-options` unless `-H` is passed.
    pub const HOOK: u8 = 1 << 1;
    /// String value validated as a tmux style unless it contains `#{`.
    pub const STYLE: u8 = 1 << 2;
    /// String value validated as a tmux colour unless it contains `#{`.
    pub const COLOUR: u8 = 1 << 3;

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn is_array(self) -> bool {
        (self.0 & Self::ARRAY) != 0
    }

    pub const fn is_hook(self) -> bool {
        (self.0 & Self::HOOK) != 0
    }

    pub const fn is_style(self) -> bool {
        (self.0 & Self::STYLE) != 0
    }

    pub const fn is_colour(self) -> bool {
        (self.0 & Self::COLOUR) != 0
    }
}

/// Static definition of one built-in tmux option in [`OPTION_TABLE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptionSpec {
    pub name: &'static [u8],
    pub option_type: OptionType,
    pub scopes: ScopeMask,
    pub flags: OptionFlags,
    /// Inclusive lower bound for [`OptionType::Number`] options.
    pub minimum: u32,
    /// Inclusive upper bound for [`OptionType::Number`] options.
    pub maximum: u32,
    /// Allowed choice names for [`OptionType::Choice`], indexed from 0.
    pub choices: &'static [&'static [u8]],
    /// Default text for string, command and separator-split array options.
    pub default_str: Option<&'static [u8]>,
    /// Default number, flag (`0`/`1`), choice index, raw key or raw colour.
    pub default_num: u64,
    /// Default array items; takes precedence over `default_str` when `Some`.
    pub default_arr: Option<&'static [&'static [u8]]>,
    /// Delimiters splitting whole-array writes and joining `-a` string
    /// appends.
    pub separator: Option<&'static [u8]>,
    /// Glob pattern a string value must match, such as `b"[0-9]*x[0-9]*"`.
    pub pattern: Option<&'static [u8]>,
    /// Human-readable unit such as `b"milliseconds"`, `b"seconds"` or
    /// `b"lines"`.
    pub unit: Option<&'static [u8]>,
    /// Description from tmux's option table.
    pub text: Option<&'static [u8]>,
}

/// One legacy option name mapped to its tmux name in [`OPTION_RENAMES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptionRename {
    pub from: &'static [u8],
    pub to: &'static [u8],
}

/// Valid index of a built-in option in [`OPTION_TABLE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowId(u16);

impl RowId {
    pub(crate) const fn from_index(index: u16) -> Self {
        assert!((index as usize) < OPTION_TABLE.len());
        Self(index)
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }

    pub const fn spec(self) -> &'static OptionSpec {
        &OPTION_TABLE[self.0 as usize]
    }
}

const _: () = assert!(OPTION_TABLE.len() == 272);
const _: () = assert!(OPTION_RENAMES.len() == 7);

/// An option name split from its optional `[key]` array subscript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedName {
    pub name: Vec<u8>,
    pub key: Option<ArrayKey>,
}

/// Why [`match_option_name`] rejected an option name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchError {
    /// Empty input, unmatched or empty brackets, or an index past `u32::MAX`.
    Malformed,
    /// Prefix matched more than one built-in option.
    Ambiguous,
    /// No built-in option matched the name or prefix.
    Unknown,
}

/// Return the [`OptionSpec`] for `row`; same as [`RowId::spec`].
pub const fn option_spec(row: RowId) -> &'static OptionSpec {
    row.spec()
}

/// Return `true` if `name` starts with `@`, marking a user option or hook.
pub fn is_user_name(name: &[u8]) -> bool {
    name.first() == Some(&b'@')
}

/// Map a legacy option name through [`OPTION_RENAMES`].
///
/// Returns `name` unchanged when it is not in [`OPTION_RENAMES`].
///
/// ```
/// use multiplexer_options::map_name;
///
/// assert_eq!(map_name(b"cursor-color"), b"cursor-colour");
/// assert_eq!(map_name(b"base-index"), b"base-index");
/// ```
pub fn map_name(name: &[u8]) -> &[u8] {
    for rename in OPTION_RENAMES {
        if rename.from == name {
            return rename.to;
        }
    }
    name
}

/// Look up a built-in option by exact name in [`OPTION_TABLE`].
///
/// Does not expand abbreviations or apply [`OPTION_RENAMES`]. Use
/// [`match_option_name`] for tmux's command-line matching.
pub fn search_builtin(name: &[u8]) -> Option<RowId> {
    for (index, spec) in OPTION_TABLE.iter().enumerate() {
        if spec.name == name {
            let id = u16::try_from(index).expect("option table length fits in u16");
            return Some(RowId::from_index(id));
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ParsedNameRef<'a> {
    pub(crate) name: &'a [u8],
    pub(crate) key: Option<ArrayKeyRef<'a>>,
}

/// Parse an array subscript without allocating.
///
/// Non-empty slices of ASCII digits up to `u32::MAX` become
/// [`ArrayKeyRef::Index`]. Any other non-empty byte slice becomes
/// [`ArrayKeyRef::Text`]. Returns `None` for empty input or an all-digit key
/// past `u32::MAX`.
///
/// ```
/// use multiplexer_options::{ArrayKeyRef, parse_array_key_ref};
///
/// assert_eq!(parse_array_key_ref(b"07"), Some(ArrayKeyRef::Index(7)));
/// assert_eq!(parse_array_key_ref(b"main"), Some(ArrayKeyRef::Text(b"main")));
/// assert_eq!(parse_array_key_ref(b""), None);
/// assert_eq!(parse_array_key_ref(b"4294967296"), None);
/// ```
pub fn parse_array_key_ref(raw: &[u8]) -> Option<ArrayKeyRef<'_>> {
    if raw.is_empty() {
        return None;
    }
    if raw.iter().all(u8::is_ascii_digit) {
        let mut value: u64 = 0;
        let limit = u64::from(u32::MAX);
        for &byte in raw {
            value = value
                .saturating_mul(10)
                .saturating_add(u64::from(byte - b'0'));
            if value > limit {
                return None;
            }
        }
        let index = u32::try_from(value).ok()?;
        Some(ArrayKeyRef::Index(index))
    } else {
        Some(ArrayKeyRef::Text(raw))
    }
}

/// Same as [`parse_array_key_ref`], returning an owned [`ArrayKey`].
pub fn parse_array_key(raw: &[u8]) -> Option<ArrayKey> {
    parse_array_key_ref(raw).map(ArrayKeyRef::to_owned_key)
}

pub(crate) fn parse_option_name_ref(input: &[u8]) -> Option<ParsedNameRef<'_>> {
    if input.is_empty() {
        return None;
    }
    let Some(open) = input.iter().position(|&byte| byte == b'[') else {
        return Some(ParsedNameRef {
            name: input,
            key: None,
        });
    };
    let suffix = &input[open + 1..];
    let close = suffix.iter().position(|&byte| byte == b']')?;
    if close == 0 || close + 1 != suffix.len() {
        return None;
    }
    let key = parse_array_key_ref(&suffix[..close])?;
    Some(ParsedNameRef {
        name: &input[..open],
        key: Some(key),
    })
}

/// Split an option name and optional trailing `[key]` subscript.
///
/// Does not check [`OPTION_TABLE`] or expand prefixes. Returns `None` if
/// `input` is empty, if `[` has no matching `]` as the final byte, if the
/// brackets are empty, or if an all-digit key exceeds `u32::MAX`.
///
/// ```
/// use multiplexer_options::{ArrayKey, ParsedName, parse_option_name};
///
/// assert_eq!(
///     parse_option_name(b"status-format[0]"),
///     Some(ParsedName {
///         name: b"status-format".to_vec(),
///         key: Some(ArrayKey::Index(0)),
///     }),
/// );
/// assert_eq!(parse_option_name(b"user-keys[]"), None);
/// ```
pub fn parse_option_name(input: &[u8]) -> Option<ParsedName> {
    parse_option_name_ref(input).map(|parsed| ParsedName {
        name: parsed.name.to_vec(),
        key: parsed.key.map(ArrayKeyRef::to_owned_key),
    })
}

pub(crate) fn match_option_name_ref(input: &[u8]) -> Result<ParsedNameRef<'_>, MatchError> {
    let parsed = parse_option_name_ref(input).ok_or(MatchError::Malformed)?;
    if is_user_name(parsed.name) {
        return Ok(parsed);
    }
    let mapped = map_name(parsed.name);
    let mut found: Option<&'static OptionSpec> = None;
    for spec in OPTION_TABLE {
        if spec.name == mapped {
            found = Some(spec);
            break;
        }
        if spec.name.starts_with(mapped) {
            if found.is_some() {
                return Err(MatchError::Ambiguous);
            }
            found = Some(spec);
        }
    }
    let Some(spec) = found else {
        return Err(MatchError::Unknown);
    };
    Ok(ParsedNameRef {
        name: spec.name,
        key: parsed.key,
    })
}

/// Resolve an option name, expanding renames and unique prefixes.
///
/// Splits any trailing `[key]` subscript first. Names starting with `@` pass
/// through unchanged with no table lookup. Built-in names map legacy spellings
/// through [`map_name`], prefer an exact match in [`OPTION_TABLE`] even when
/// it prefixes another option, and otherwise accept a unique prefix.
///
/// ```
/// use multiplexer_options::{
///     ArrayKey, MatchError, ParsedName, match_option_name,
/// };
///
/// assert_eq!(
///     match_option_name(b"cursor-color")?,
///     ParsedName { name: b"cursor-colour".to_vec(), key: None },
/// );
/// assert_eq!(
///     match_option_name(b"base-i")?,
///     ParsedName { name: b"base-index".to_vec(), key: None },
/// );
/// assert_eq!(
///     match_option_name(b"status-format[1]")?,
///     ParsedName {
///         name: b"status-format".to_vec(),
///         key: Some(ArrayKey::Index(1)),
///     },
/// );
/// assert_eq!(match_option_name(b"status-"), Err(MatchError::Ambiguous));
/// assert_eq!(match_option_name(b"user-keys[]"), Err(MatchError::Malformed));
/// # Ok::<(), MatchError>(())
/// ```
///
/// # Errors
///
/// Returns [`MatchError::Malformed`] for bad syntax or an out-of-range numeric
/// key, [`MatchError::Ambiguous`] when more than one built-in shares the
/// prefix, or [`MatchError::Unknown`] when no built-in matches.
pub fn match_option_name(input: &[u8]) -> Result<ParsedName, MatchError> {
    match_option_name_ref(input).map(|parsed| ParsedName {
        name: parsed.name.to_vec(),
        key: parsed.key.map(ArrayKeyRef::to_owned_key),
    })
}
