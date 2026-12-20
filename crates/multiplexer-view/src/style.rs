use std::{error::Error, fmt};

use multiplexer_text::colour::Colour;

/// Maximum byte length of a style or attribute string.
pub const STYLE_INPUT_BYTES_MAX: usize = 65_536;
/// Maximum byte length of one token in a style string (matching tmux).
pub const STYLE_TOKEN_BYTES_MAX: usize = 255;
/// Maximum bytes kept in a [`UserRangeName`] (`range=user|<name>`).
pub const STYLE_RANGE_USER_BYTES_MAX: usize = 15;
/// Maximum byte length of a hyperlink URI in `link=<uri>`.
pub const STYLE_LINK_BYTES_MAX: usize = STYLE_TOKEN_BYTES_MAX - 5;

const _: () = assert!(STYLE_INPUT_BYTES_MAX >= STYLE_TOKEN_BYTES_MAX);

const UINT_MAX: i64 = 4_294_967_295;

const ATTRIBUTE_TABLE: [(&[u8], Attributes); 15] = [
    (b"acs", Attributes::CHARSET),
    (b"bright", Attributes::BRIGHT),
    (b"bold", Attributes::BRIGHT),
    (b"dim", Attributes::DIM),
    (b"underscore", Attributes::UNDERSCORE),
    (b"blink", Attributes::BLINK),
    (b"reverse", Attributes::REVERSE),
    (b"hidden", Attributes::HIDDEN),
    (b"italics", Attributes::ITALICS),
    (b"strikethrough", Attributes::STRIKETHROUGH),
    (b"double-underscore", Attributes::DOUBLE_UNDERSCORE),
    (b"curly-underscore", Attributes::CURLY_UNDERSCORE),
    (b"dotted-underscore", Attributes::DOTTED_UNDERSCORE),
    (b"dashed-underscore", Attributes::DASHED_UNDERSCORE),
    (b"overline", Attributes::OVERLINE),
];

/// Bitflags for tmux terminal cell attributes.
///
/// The `LowerHex`, `UpperHex`, `Octal` and `Binary` implementations format
/// the underlying `u16` bitmask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Attributes(u16);

impl Attributes {
    pub const NONE: Self = Self(0);
    pub const BRIGHT: Self = Self(0x0001);
    /// Alias of [`Self::BRIGHT`] (`bold` in tmux style strings).
    pub const BOLD: Self = Self::BRIGHT;
    pub const DIM: Self = Self(0x0002);
    pub const UNDERSCORE: Self = Self(0x0004);
    pub const BLINK: Self = Self(0x0008);
    pub const REVERSE: Self = Self(0x0010);
    pub const HIDDEN: Self = Self(0x0020);
    pub const ITALICS: Self = Self(0x0040);
    /// Terminal alternate character set (`acs` in tmux style strings).
    pub const CHARSET: Self = Self(0x0080);
    pub const STRIKETHROUGH: Self = Self(0x0100);
    pub const DOUBLE_UNDERSCORE: Self = Self(0x0200);
    pub const CURLY_UNDERSCORE: Self = Self(0x0400);
    pub const DOTTED_UNDERSCORE: Self = Self(0x0800);
    pub const DASHED_UNDERSCORE: Self = Self(0x1000);
    pub const OVERLINE: Self = Self(0x2000);
    /// Do not copy attributes from the base style (`noattr` in tmux).
    pub const NOATTR: Self = Self(0x4000);
    /// Bitmask of every defined attribute flag (`0x7fff`).
    pub const ALL_MASK: u16 = 0x7fff;

    /// Builds attributes from raw bits, clearing any bit outside
    /// [`Self::ALL_MASK`].
    pub const fn from_bits_truncate(bits: u16) -> Self {
        Self(bits & Self::ALL_MASK)
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    #[must_use]
    pub const fn symmetric_difference(self, other: Self) -> Self {
        Self(self.0 ^ other.0)
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    pub fn toggle(&mut self, other: Self) {
        self.0 ^= other.0;
    }
}

impl fmt::LowerHex for Attributes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::LowerHex::fmt(&self.0, f)
    }
}

impl fmt::UpperHex for Attributes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::UpperHex::fmt(&self.0, f)
    }
}

impl fmt::Octal for Attributes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Octal::fmt(&self.0, f)
    }
}

impl fmt::Binary for Attributes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Binary::fmt(&self.0, f)
    }
}

/// Foreground, background, underline colour and attributes of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellStyle {
    pub fg: Colour,
    pub bg: Colour,
    /// Underline colour (`us=`).
    pub us: Colour,
    pub attrs: Attributes,
}

impl CellStyle {
    /// All colours set to [`Colour::DEFAULT`] and [`Attributes::NONE`].
    pub const DEFAULT: Self = Self {
        fg: Colour::DEFAULT,
        bg: Colour::DEFAULT,
        us: Colour::DEFAULT,
        attrs: Attributes::NONE,
    };

    pub const fn new(fg: Colour, bg: Colour, us: Colour, attrs: Attributes) -> Self {
        Self { fg, bg, us, attrs }
    }
}

impl Default for CellStyle {
    fn default() -> Self {
        Self::DEFAULT
    }
}

const _: () = assert!(size_of::<CellStyle>() <= 16);

/// Horizontal alignment from an `align=...` or `noalign` directive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StyleAlign {
    #[default]
    Default,
    Left,
    Centre,
    Right,
    /// Centred across the full line width regardless of left and right text
    /// (`align=absolute-centre`).
    AbsoluteCentre,
}

/// Window-list role from a `list=...` or `nolist` directive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StyleList {
    /// Outside the window list (`nolist`).
    #[default]
    Off,
    /// Inside the scrollable window list (`list=on`).
    On,
    /// Part of the list kept visible when trimming (`list=focus`).
    Focus,
    /// Marker shown at the left edge when the list is trimmed
    /// (`list=left-marker`).
    LeftMarker,
    /// Marker shown at the right edge when the list is trimmed
    /// (`list=right-marker`).
    RightMarker,
}

/// Default-style stack command parsed from a style string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StyleDefaultAction {
    /// No default-style change.
    #[default]
    Base,
    /// Save the prior cell style as the current default (`push-default`).
    Push,
    /// Restore the current default to the base style (`pop-default`).
    Pop,
    /// Overwrite both the base and current defaults with the prior cell style
    /// (`set-default`).
    Set,
}

/// Width hint from a `width=...` directive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StyleWidth {
    /// No explicit width set.
    #[default]
    Default,
    /// Fixed column count (`width=N`).
    Cells(u32),
    /// Percentage of available width, `0..=100` (`width=N%`).
    Percent(u8),
}

/// Inline byte name of a `range=user|<name>` target.
///
/// Holds up to [`STYLE_RANGE_USER_BYTES_MAX`] bytes with no UTF-8 requirement.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserRangeName {
    bytes: [u8; STYLE_RANGE_USER_BYTES_MAX],
    len: u8,
}

const _: () = assert!(size_of::<UserRangeName>() <= 16);

impl UserRangeName {
    /// Copies `input`, truncating past [`STYLE_RANGE_USER_BYTES_MAX`] bytes.
    pub fn from_bytes_truncated(input: &[u8]) -> Self {
        let mut bytes = [0u8; STYLE_RANGE_USER_BYTES_MAX];
        let count = input.len().min(STYLE_RANGE_USER_BYTES_MAX);
        bytes[..count].copy_from_slice(&input[..count]);
        let len = u8::try_from(count).expect("clamped length fits in u8");
        Self { bytes, len }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    pub const fn len(&self) -> u32 {
        self.len as u32
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl fmt::Debug for UserRangeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("UserRangeName")
            .field(&String::from_utf8_lossy(self.as_bytes()))
            .finish()
    }
}

/// Click target of a status-line `range=...` or `norange` directive.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum RangeTarget {
    /// No clickable range (`norange`).
    #[default]
    None,
    /// Left status section (`range=left`).
    Left,
    /// Right status section (`range=right`).
    Right,
    /// Pane id from `range=pane|%<id>`.
    Pane(u32),
    /// Window index in the current session from `range=window|<index>`.
    Window(u32),
    /// Session id from `range=session|$<id>`.
    Session(u32),
    /// User-defined name from `range=user|<name>`, truncated to
    /// [`STYLE_RANGE_USER_BYTES_MAX`] bytes.
    User(UserRangeName),
    /// User control slot `0..=9` from `range=control|<n>`.
    Control(u8),
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct StyleLink {
    bytes: [u8; STYLE_LINK_BYTES_MAX],
    len: u8,
}

impl StyleLink {
    fn from_bytes(input: &[u8]) -> Option<Self> {
        if input.is_empty() || input.len() > STYLE_LINK_BYTES_MAX {
            return None;
        }
        let mut bytes = [0u8; STYLE_LINK_BYTES_MAX];
        bytes[..input.len()].copy_from_slice(input);
        let len = u8::try_from(input.len()).expect("checked link length fits in u8");
        Some(Self { bytes, len })
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

impl fmt::Debug for StyleLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("StyleLink")
            .field(&String::from_utf8_lossy(self.as_bytes()))
            .finish()
    }
}

/// Full tmux style record parsed from a style string.
///
/// Holds cell colours and attributes together with layout, list, range, width,
/// padding, default-stack and hyperlink directives from [`parse_style`] or
/// [`ParsedStyle::apply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedStyle {
    pub cell: CellStyle,
    /// When `true` (`ignore`), [`draw_status_line`] treats later `#[...]`
    /// directives as literal text.
    ///
    /// [`draw_status_line`]: crate::draw_status_line
    pub ignore: bool,
    /// Dimming percentage `0..=100` from `dim=<n>` or `dim=<n>%`.
    pub dim: u8,
    /// Background fill colour from `fill=<colour>` ([`Colour::DEFAULT`] when
    /// unset).
    pub fill: Colour,
    pub align: StyleAlign,
    pub list: StyleList,
    pub range: RangeTarget,
    pub width: StyleWidth,
    /// Padding width in cells from `pad=<n>`, if set.
    pub pad: Option<u32>,
    /// Default-style stack command from `push-default`, `pop-default` or
    /// `set-default`.
    pub default_action: StyleDefaultAction,
    link: Option<StyleLink>,
}

impl ParsedStyle {
    /// Creates a style initialized to `base` with all directives at their
    /// defaults.
    pub const fn from_base(base: CellStyle) -> Self {
        Self {
            cell: base,
            ignore: false,
            dim: 0,
            fill: Colour::DEFAULT,
            align: StyleAlign::Default,
            list: StyleList::Off,
            range: RangeTarget::None,
            width: StyleWidth::Default,
            pad: None,
            default_action: StyleDefaultAction::Base,
            link: None,
        }
    }

    /// Returns the active OSC 8 hyperlink URI bytes, if any.
    pub fn link(&self) -> Option<&[u8]> {
        self.link.as_ref().map(StyleLink::as_bytes)
    }

    /// Clears the active OSC 8 hyperlink URI.
    pub fn clear_link(&mut self) {
        self.link = None;
    }

    /// Applies a tmux style string on top of `self`.
    ///
    /// Tokens are separated by spaces, commas or newlines; empty input leaves
    /// `self` unchanged. `default`, `fg=default`, `bg=default` and
    /// `us=default` reset their fields from `base`. Unrecognized
    /// `range=<kind>` names are ignored without error.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_text::colour::Colour;
    /// use multiplexer_view::{
    ///     Attributes, CellStyle, ParsedStyle, StyleParseError,
    /// };
    ///
    /// let base = CellStyle::DEFAULT;
    /// let mut style = ParsedStyle::from_base(base);
    /// style.apply(base, b"fg=red,bold,link=https://example.com")?;
    /// assert_eq!(style.cell.fg, Colour::parse(b"red").unwrap());
    /// assert_eq!(style.cell.attrs, Attributes::BOLD);
    /// assert_eq!(style.link(), Some(&b"https://example.com"[..]));
    ///
    /// let saved = style.clone();
    /// assert_eq!(
    ///     style.apply(base, b"fg=green,bogus"),
    ///     Err(StyleParseError::InvalidAttribute)
    /// );
    /// assert_eq!(style, saved);
    /// # Ok::<(), StyleParseError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`StyleParseError`] and leaves `self` untouched when `input`
    /// exceeds [`STYLE_INPUT_BYTES_MAX`], any token exceeds
    /// [`STYLE_TOKEN_BYTES_MAX`], or a token is invalid.
    pub fn apply(&mut self, base: CellStyle, input: &[u8]) -> Result<(), StyleParseError> {
        check_style_input_len(input)?;
        if input.is_empty() {
            return Ok(());
        }
        let mut next = self.clone();
        for token in input.split(|&byte| is_style_separator(byte)) {
            if token.is_empty() {
                continue;
            }
            apply_token(&mut next, base, token)?;
        }
        *self = next;
        Ok(())
    }
}

impl Default for ParsedStyle {
    fn default() -> Self {
        Self::from_base(CellStyle::DEFAULT)
    }
}

/// Why [`parse_style`], [`ParsedStyle::apply`] or [`parse_attributes`]
/// rejected its input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleParseError {
    /// The input exceeded [`STYLE_INPUT_BYTES_MAX`] bytes.
    InputTooLong { len: u32, max: u32 },
    /// A single token exceeded [`STYLE_TOKEN_BYTES_MAX`] bytes.
    TokenTooLong { len: u32, max: u32 },
    /// An unknown `key=value` assignment or an empty assignment value.
    InvalidToken,
    /// An unknown attribute name or invalid delimiter placement.
    InvalidAttribute,
    /// A colour value that could not be parsed.
    InvalidColour,
    /// A malformed `range=...` target or out-of-range id.
    InvalidRange,
    /// An unknown `align=...` value.
    InvalidAlign,
    /// An unknown `list=...` value.
    InvalidList,
    /// A non-numeric or out-of-range `dim=`, `width=` or `pad=` value.
    InvalidNumber,
}

impl fmt::Display for StyleParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLong { len, max } => {
                write!(f, "style input length {len} exceeds maximum {max}")
            }
            Self::TokenTooLong { len, max } => {
                write!(f, "style token length {len} exceeds maximum {max}")
            }
            Self::InvalidToken => f.write_str("invalid style token"),
            Self::InvalidAttribute => f.write_str("invalid style attribute"),
            Self::InvalidColour => f.write_str("invalid style colour"),
            Self::InvalidRange => f.write_str("invalid style range"),
            Self::InvalidAlign => f.write_str("invalid style align"),
            Self::InvalidList => f.write_str("invalid style list"),
            Self::InvalidNumber => f.write_str("invalid style number"),
        }
    }
}

impl Error for StyleParseError {}

/// Parse a tmux style string starting from `base`.
///
/// Equivalent to creating [`ParsedStyle::from_base`] and calling
/// [`ParsedStyle::apply`].
///
/// # Example
///
/// ```
/// use multiplexer_text::colour::Colour;
/// use multiplexer_view::{
///     Attributes, CellStyle, StyleAlign, StyleWidth, parse_style,
/// };
///
/// let style = parse_style(
///     CellStyle::DEFAULT,
///     b"fg=blue,italics|bold,align=centre,width=50%,pad=2",
/// )?;
/// assert_eq!(style.cell.fg, Colour::parse(b"blue").unwrap());
/// assert_eq!(
///     style.cell.attrs,
///     Attributes::ITALICS.union(Attributes::BOLD)
/// );
/// assert_eq!(style.align, StyleAlign::Centre);
/// assert_eq!(style.width, StyleWidth::Percent(50));
/// assert_eq!(style.pad, Some(2));
/// # Ok::<(), multiplexer_view::StyleParseError>(())
/// ```
///
/// # Errors
///
/// Returns [`StyleParseError`] under the same conditions as
/// [`ParsedStyle::apply`].
pub fn parse_style(base: CellStyle, input: &[u8]) -> Result<ParsedStyle, StyleParseError> {
    let mut style = ParsedStyle::from_base(base);
    style.apply(base, input)?;
    Ok(style)
}

/// Parse tmux attribute names separated by spaces, commas or `|`.
///
/// Accepts `default` or `none` (case-insensitively) for [`Attributes::NONE`],
/// or any combination of `acs`, `bright`, `bold`, `dim`, `underscore`,
/// `blink`, `reverse`, `hidden`, `italics`, `strikethrough`,
/// `double-underscore`, `curly-underscore`, `dotted-underscore`,
/// `dashed-underscore` and `overline`. `no`-prefixed names and `noattr` are
/// handled by [`parse_style`], not here.
///
/// # Example
///
/// ```
/// use multiplexer_view::{Attributes, parse_attributes};
///
/// let attrs = parse_attributes(b"bold|reverse")?;
/// assert_eq!(attrs, Attributes::BOLD.union(Attributes::REVERSE));
/// assert_eq!(parse_attributes(b"none")?, Attributes::NONE);
/// # Ok::<(), multiplexer_view::StyleParseError>(())
/// ```
///
/// # Errors
///
/// Returns [`StyleParseError::InputTooLong`] when `input` exceeds
/// [`STYLE_INPUT_BYTES_MAX`], or [`StyleParseError::InvalidAttribute`] when
/// `input` is empty, starts or ends with a delimiter, or names an unknown
/// attribute.
pub fn parse_attributes(input: &[u8]) -> Result<Attributes, StyleParseError> {
    check_style_input_len(input)?;
    let Some((&first, _)) = input.split_first() else {
        return Err(StyleParseError::InvalidAttribute);
    };
    let Some((&last, _)) = input.split_last() else {
        return Err(StyleParseError::InvalidAttribute);
    };
    if is_attribute_separator(first) || is_attribute_separator(last) {
        return Err(StyleParseError::InvalidAttribute);
    }
    if input.eq_ignore_ascii_case(b"default") || input.eq_ignore_ascii_case(b"none") {
        return Ok(Attributes::NONE);
    }
    let mut attrs = Attributes::NONE;
    for word in input.split(|&byte| is_attribute_separator(byte)) {
        if word.is_empty() {
            continue;
        }
        let Some(&(_, flag)) = ATTRIBUTE_TABLE
            .iter()
            .find(|&&(name, _)| word.eq_ignore_ascii_case(name))
        else {
            return Err(StyleParseError::InvalidAttribute);
        };
        attrs.insert(flag);
    }
    Ok(attrs)
}

fn check_style_input_len(input: &[u8]) -> Result<(), StyleParseError> {
    if input.len() > STYLE_INPUT_BYTES_MAX {
        return Err(StyleParseError::InputTooLong {
            len: u32::try_from(input.len()).unwrap_or(u32::MAX),
            max: u32::try_from(STYLE_INPUT_BYTES_MAX).expect("max fits in u32"),
        });
    }
    Ok(())
}

fn is_style_separator(byte: u8) -> bool {
    matches!(byte, b' ' | b',' | b'\n')
}

fn is_attribute_separator(byte: u8) -> bool {
    matches!(byte, b' ' | b',' | b'|')
}

fn apply_token(
    style: &mut ParsedStyle,
    base: CellStyle,
    token: &[u8],
) -> Result<(), StyleParseError> {
    if token.len() > STYLE_TOKEN_BYTES_MAX {
        return Err(StyleParseError::TokenTooLong {
            len: u32::try_from(token.len()).unwrap_or(u32::MAX),
            max: u32::try_from(STYLE_TOKEN_BYTES_MAX).expect("max fits in u32"),
        });
    }
    if apply_keyword(style, base, token) {
        return Ok(());
    }
    if let Some(eq_pos) = token.iter().position(|&byte| byte == b'=') {
        return apply_assignment(style, base, &token[..eq_pos], &token[eq_pos + 1..]);
    }
    if let Some(rest) = strip_prefix_ignore_case(token, b"no")
        && !rest.is_empty()
    {
        if rest == b"link" {
            style.link = None;
            return Ok(());
        }
        if rest == b"attr" {
            style.cell.attrs.insert(Attributes::NOATTR);
            return Ok(());
        }
        let removed = parse_attributes(rest)?;
        style.cell.attrs.remove(removed);
        return Ok(());
    }
    let added = parse_attributes(token)?;
    style.cell.attrs.insert(added);
    Ok(())
}

fn apply_keyword(style: &mut ParsedStyle, base: CellStyle, token: &[u8]) -> bool {
    if token.eq_ignore_ascii_case(b"default") {
        style.cell = base;
        style.link = None;
    } else if token.eq_ignore_ascii_case(b"ignore") {
        style.ignore = true;
    } else if token.eq_ignore_ascii_case(b"noignore") {
        style.ignore = false;
    } else if token.eq_ignore_ascii_case(b"push-default") {
        style.default_action = StyleDefaultAction::Push;
    } else if token.eq_ignore_ascii_case(b"pop-default") {
        style.default_action = StyleDefaultAction::Pop;
    } else if token.eq_ignore_ascii_case(b"set-default") {
        style.default_action = StyleDefaultAction::Set;
    } else if token.eq_ignore_ascii_case(b"nolist") {
        style.list = StyleList::Off;
    } else if token.eq_ignore_ascii_case(b"norange") {
        style.range = RangeTarget::None;
    } else if token.eq_ignore_ascii_case(b"noalign") {
        style.align = StyleAlign::Default;
    } else if token.eq_ignore_ascii_case(b"none") {
        style.cell.attrs = Attributes::NONE;
    } else {
        return false;
    }
    true
}

fn apply_assignment(
    style: &mut ParsedStyle,
    base: CellStyle,
    key: &[u8],
    value: &[u8],
) -> Result<(), StyleParseError> {
    if key.eq_ignore_ascii_case(b"link") {
        style.link = StyleLink::from_bytes(value);
        return Ok(());
    }
    if value.is_empty() {
        return Err(StyleParseError::InvalidToken);
    }
    if key.eq_ignore_ascii_case(b"list") {
        style.list = parse_list_value(value)?;
    } else if key.eq_ignore_ascii_case(b"range") {
        if let Some(target) = parse_range_value(value)? {
            style.range = target;
        }
    } else if key.eq_ignore_ascii_case(b"align") {
        style.align = parse_align_value(value)?;
    } else if key.eq_ignore_ascii_case(b"fill") {
        style.fill = Colour::parse(value).ok_or(StyleParseError::InvalidColour)?;
    } else if key.eq_ignore_ascii_case(b"fg") {
        let colour = Colour::parse(value).ok_or(StyleParseError::InvalidColour)?;
        style.cell.fg = if colour == Colour::DEFAULT {
            base.fg
        } else {
            colour
        };
    } else if key.eq_ignore_ascii_case(b"bg") {
        let colour = Colour::parse(value).ok_or(StyleParseError::InvalidColour)?;
        style.cell.bg = if colour == Colour::DEFAULT {
            base.bg
        } else {
            colour
        };
    } else if key.eq_ignore_ascii_case(b"us") {
        let colour = Colour::parse(value).ok_or(StyleParseError::InvalidColour)?;
        style.cell.us = if colour == Colour::DEFAULT {
            base.us
        } else {
            colour
        };
    } else if key.eq_ignore_ascii_case(b"dim") {
        let raw = value.strip_suffix(b"%").unwrap_or(value);
        let parsed = parse_decimal_range(raw, 0, 100).ok_or(StyleParseError::InvalidNumber)?;
        style.dim = u8::try_from(parsed).expect("0..=100 fits in u8");
    } else if key.eq_ignore_ascii_case(b"width") {
        style.width = parse_width_value(value)?;
    } else if key.eq_ignore_ascii_case(b"pad") {
        let parsed =
            parse_decimal_range(value, 0, UINT_MAX).ok_or(StyleParseError::InvalidNumber)?;
        style.pad = Some(u32::try_from(parsed).expect("0..=UINT_MAX fits in u32"));
    } else {
        return Err(StyleParseError::InvalidToken);
    }
    Ok(())
}

fn parse_list_value(value: &[u8]) -> Result<StyleList, StyleParseError> {
    if value.eq_ignore_ascii_case(b"on") {
        Ok(StyleList::On)
    } else if value.eq_ignore_ascii_case(b"focus") {
        Ok(StyleList::Focus)
    } else if value.eq_ignore_ascii_case(b"left-marker") {
        Ok(StyleList::LeftMarker)
    } else if value.eq_ignore_ascii_case(b"right-marker") {
        Ok(StyleList::RightMarker)
    } else {
        Err(StyleParseError::InvalidList)
    }
}

fn parse_align_value(value: &[u8]) -> Result<StyleAlign, StyleParseError> {
    if value.eq_ignore_ascii_case(b"left") {
        Ok(StyleAlign::Left)
    } else if value.eq_ignore_ascii_case(b"centre") {
        Ok(StyleAlign::Centre)
    } else if value.eq_ignore_ascii_case(b"right") {
        Ok(StyleAlign::Right)
    } else if value.eq_ignore_ascii_case(b"absolute-centre") {
        Ok(StyleAlign::AbsoluteCentre)
    } else {
        Err(StyleParseError::InvalidAlign)
    }
}

fn parse_width_value(value: &[u8]) -> Result<StyleWidth, StyleParseError> {
    if value.len() > 1
        && let Some(prefix) = value.strip_suffix(b"%")
    {
        let pct = parse_decimal_range(prefix, 0, 100).ok_or(StyleParseError::InvalidNumber)?;
        let pct_u8 = u8::try_from(pct).expect("0..=100 fits in u8");
        return Ok(StyleWidth::Percent(pct_u8));
    }
    let cells = parse_decimal_range(value, 0, UINT_MAX).ok_or(StyleParseError::InvalidNumber)?;
    let cells_u32 = u32::try_from(cells).expect("0..=UINT_MAX fits in u32");
    Ok(StyleWidth::Cells(cells_u32))
}

fn parse_range_value(value: &[u8]) -> Result<Option<RangeTarget>, StyleParseError> {
    let (kind, arg) = match value.iter().position(|&byte| byte == b'|') {
        None => (value, None),
        Some(pos) => {
            let rest = &value[pos + 1..];
            if rest.is_empty() {
                return Err(StyleParseError::InvalidRange);
            }
            (&value[..pos], Some(rest))
        }
    };
    if kind.eq_ignore_ascii_case(b"left") {
        return match arg {
            None => Ok(Some(RangeTarget::Left)),
            Some(_) => Err(StyleParseError::InvalidRange),
        };
    }
    if kind.eq_ignore_ascii_case(b"right") {
        return match arg {
            None => Ok(Some(RangeTarget::Right)),
            Some(_) => Err(StyleParseError::InvalidRange),
        };
    }
    if kind.eq_ignore_ascii_case(b"control") {
        let raw = arg.ok_or(StyleParseError::InvalidRange)?;
        let num = parse_decimal_range(raw, 0, 9).ok_or(StyleParseError::InvalidRange)?;
        let index = u8::try_from(num).expect("0..=9 fits in u8");
        return Ok(Some(RangeTarget::Control(index)));
    }
    if kind.eq_ignore_ascii_case(b"pane") {
        let raw = arg.ok_or(StyleParseError::InvalidRange)?;
        let digits = raw
            .strip_prefix(b"%")
            .filter(|rest| !rest.is_empty())
            .ok_or(StyleParseError::InvalidRange)?;
        let num = parse_decimal_range(digits, 0, UINT_MAX).ok_or(StyleParseError::InvalidRange)?;
        let id = u32::try_from(num).expect("0..=UINT_MAX fits in u32");
        return Ok(Some(RangeTarget::Pane(id)));
    }
    if kind.eq_ignore_ascii_case(b"window") {
        let raw = arg.ok_or(StyleParseError::InvalidRange)?;
        let num = parse_decimal_range(raw, 0, UINT_MAX).ok_or(StyleParseError::InvalidRange)?;
        let id = u32::try_from(num).expect("0..=UINT_MAX fits in u32");
        return Ok(Some(RangeTarget::Window(id)));
    }
    if kind.eq_ignore_ascii_case(b"session") {
        let raw = arg.ok_or(StyleParseError::InvalidRange)?;
        let digits = raw
            .strip_prefix(b"$")
            .filter(|rest| !rest.is_empty())
            .ok_or(StyleParseError::InvalidRange)?;
        let num = parse_decimal_range(digits, 0, UINT_MAX).ok_or(StyleParseError::InvalidRange)?;
        let id = u32::try_from(num).expect("0..=UINT_MAX fits in u32");
        return Ok(Some(RangeTarget::Session(id)));
    }
    if kind.eq_ignore_ascii_case(b"user") {
        let raw = arg.ok_or(StyleParseError::InvalidRange)?;
        return Ok(Some(RangeTarget::User(
            UserRangeName::from_bytes_truncated(raw),
        )));
    }
    Ok(None)
}

fn strip_prefix_ignore_case<'a>(input: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let head = input.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&input[prefix.len()..])
    } else {
        None
    }
}

fn parse_decimal_range(input: &[u8], min: i64, max: i64) -> Option<i64> {
    if min > max {
        return None;
    }
    let trimmed = trim_leading_space(input);
    let (negative, digits) = match trimmed.first() {
        Some(&b'-') => (true, &trimmed[1..]),
        Some(&b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut magnitude: u128 = 0;
    for &byte in digits {
        magnitude = magnitude
            .saturating_mul(10)
            .saturating_add(u128::from(byte - b'0'));
    }
    let clamped = magnitude.min(i128::MAX.unsigned_abs());
    let signed = i128::try_from(clamped).expect("clamped magnitude fits in i128");
    let value = if negative { -signed } else { signed };
    if value < i128::from(min) || value > i128::from(max) {
        return None;
    }
    i64::try_from(value).ok()
}

fn trim_leading_space(mut input: &[u8]) -> &[u8] {
    while let Some(&byte) = input.first() {
        if matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
            input = &input[1..];
        } else {
            break;
        }
    }
    input
}
