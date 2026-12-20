use std::{error::Error, fmt, slice};

use multiplexer_text::{colour::Colour, width::code_point};

use crate::{
    CELL_BYTES_MAX, STATUS_INPUT_BYTES_MAX, STATUS_LINKS_BYTES_MAX, STATUS_LINKS_MAX,
    STATUS_RANGES_MAX, STATUS_SCRATCH_CELLS_MAX, STATUS_SPANS_MAX, STATUS_TEXT_BYTES_MAX,
    STATUS_WIDTH_MAX,
    style::{
        Attributes, CellStyle, ParsedStyle, RangeTarget, StyleAlign, StyleDefaultAction, StyleList,
    },
};

const VARIATION_SELECTOR_16: [u8; 3] = [0xef, 0xb8, 0x8f];

const SCREEN_LEFT: usize = 0;
const SCREEN_CENTRE: usize = 1;
const SCREEN_RIGHT: usize = 2;
const SCREEN_ABSOLUTE_CENTRE: usize = 3;
const SCREEN_LIST: usize = 4;
const SCREEN_LIST_LEFT: usize = 5;
const SCREEN_LIST_RIGHT: usize = 6;
const SCREEN_AFTER: usize = 7;
const SCREEN_COUNT: usize = 8;

/// Whether `#[fg=...]` and `#[bg=...]` directives change cell colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColourMode {
    /// Apply foreground and background colours set by `#[...]` directives.
    #[default]
    Normal,
    /// Pin every cell's foreground and background to `base_style` while still
    /// applying attributes, underline colour, alignment, lists, links and
    /// clickable ranges.
    DefaultColours,
}

/// Whether a [`StatusSpan`] carries drawn content or unfilled background.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpanKind {
    /// Cells written by format text, `#[fill=...]` or
    /// [`StatusDrawBuffer::apply_style_columns`].
    Drawn,
    /// Space cells left in the base style where nothing was drawn.
    Background,
}

/// Byte offset and length inside a [`StatusDrawBuffer`]'s text or link store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ByteRange {
    pub start: u32,
    pub len: u32,
}

const _: () = assert!(size_of::<ByteRange>() == 8);

impl ByteRange {
    /// Returns `start + len`, saturating at `u32::MAX`.
    pub const fn end(self) -> u32 {
        self.start.saturating_add(self.len)
    }
}

/// One merged horizontal run of status-line cells with identical style, link
/// and [`SpanKind`].
///
/// Resolve `text` and `link` through the [`StatusDrawBuffer`] that built this
/// span with [`StatusDrawBuffer::span_text`] and
/// [`StatusDrawBuffer::span_link`], or iterate resolved slices with
/// [`StatusDrawBuffer::span_views`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusSpan {
    /// Starting zero-based cell column.
    pub col: u32,
    /// Display width of the span, in cells.
    pub width: u32,
    /// Byte range of the span's text inside the owning [`StatusDrawBuffer`].
    pub text: ByteRange,
    /// Byte range of the span's OSC 8 hyperlink URI, if any.
    pub link: Option<ByteRange>,
    pub style: CellStyle,
    pub kind: SpanKind,
}

/// Error returned when a [`ByteRange`] falls outside a buffer's byte store.
///
/// Returned by [`StatusDrawBuffer::try_span_text`] and
/// [`StatusDrawBuffer::try_span_link`] when a span is stale after buffer reuse
/// or was constructed with out-of-bounds coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpanRangeError {
    pub start: u32,
    pub len: u32,
    /// Current byte length of the target store in the buffer.
    pub available: u32,
}

impl fmt::Display for SpanRangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "span byte range {}..+{} exceeds buffer length {}",
            self.start, self.len, self.available
        )
    }
}

impl Error for SpanRangeError {}

/// Borrowed view of one [`StatusSpan`] with its `text` and `link` resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusSpanView<'buf> {
    pub col: u32,
    pub width: u32,
    pub text: &'buf [u8],
    pub link: Option<&'buf [u8]>,
    pub style: CellStyle,
    pub kind: SpanKind,
}

/// Iterator over [`StatusSpanView`] entries in a [`StatusDrawBuffer`].
///
/// Returned by [`StatusDrawBuffer::span_views`].
#[derive(Clone, Debug)]
pub struct StatusSpanViews<'buf> {
    spans: slice::Iter<'buf, StatusSpan>,
    text_bytes: &'buf [u8],
    link_bytes: &'buf [u8],
}

impl<'buf> Iterator for StatusSpanViews<'buf> {
    type Item = StatusSpanView<'buf>;

    fn next(&mut self) -> Option<Self::Item> {
        let span = self.spans.next()?;
        let text = slice_checked(self.text_bytes, span.text)
            .expect("buffer span text range stays in bounds");
        let link = span.link.map(|range| {
            slice_checked(self.link_bytes, range).expect("buffer span link range stays in bounds")
        });
        Some(StatusSpanView {
            col: span.col,
            width: span.width,
            text,
            link,
            style: span.style,
            kind: span.kind,
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.spans.size_hint()
    }
}

impl ExactSizeIterator for StatusSpanViews<'_> {
    fn len(&self) -> usize {
        self.spans.len()
    }
}

/// Half-open column range `[start, end)` bound to a mouse [`RangeTarget`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClickableRange {
    pub start: u32,
    pub end: u32,
    pub target: RangeTarget,
}

/// Inputs to [`draw_status_line`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusDrawInput<'src> {
    /// Already-expanded format bytes with literal text and `#[...]` style
    /// directives, at most [`STATUS_INPUT_BYTES_MAX`] bytes.
    pub expanded: &'src [u8],
    /// Target line width in cells, at most [`STATUS_WIDTH_MAX`].
    pub width: u32,
    /// Starting cell style and default background for undrawn cells.
    pub base_style: CellStyle,
    pub colour_mode: ColourMode,
}

/// Why [`draw_status_line`], [`format_width`] or a [`StatusDrawBuffer`]
/// operation failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusDrawError {
    /// Requested line width exceeded [`STATUS_WIDTH_MAX`].
    WidthTooLarge { width: u32, max: u32 },
    /// Input byte length exceeded [`STATUS_INPUT_BYTES_MAX`].
    InputTooLong { len: u32, max: u32 },
    /// Merged spans would exceed [`STATUS_SPANS_MAX`].
    TooManySpans { max: u32 },
    /// Clickable ranges would exceed [`STATUS_RANGES_MAX`].
    TooManyRanges { max: u32 },
    /// Interned hyperlink URIs exceeded [`STATUS_LINKS_MAX`] entries or
    /// [`STATUS_LINKS_BYTES_MAX`] total bytes.
    LinkStorageFull { max: u32 },
}

impl fmt::Display for StatusDrawError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WidthTooLarge { width, max } => {
                write!(f, "status width {width} exceeds maximum {max}")
            }
            Self::InputTooLong { len, max } => {
                write!(f, "status input length {len} exceeds maximum {max}")
            }
            Self::TooManySpans { max } => {
                write!(f, "status span count exceeds maximum {max}")
            }
            Self::TooManyRanges { max } => {
                write!(f, "status clickable range count exceeds maximum {max}")
            }
            Self::LinkStorageFull { max } => {
                write!(f, "status link storage exceeds maximum {max}")
            }
        }
    }
}

impl Error for StatusDrawError {}

#[derive(Clone, Copy, Debug)]
struct DrawCell {
    bytes: [u8; CELL_BYTES_MAX],
    len: u8,
    width: u8,
    padding: bool,
    kind: SpanKind,
    style: CellStyle,
    link: Option<u32>,
}

impl DrawCell {
    const fn space(style: CellStyle, kind: SpanKind) -> Self {
        let mut bytes = [0u8; CELL_BYTES_MAX];
        bytes[0] = b' ';
        Self {
            bytes,
            len: 1,
            width: 1,
            padding: false,
            kind,
            style,
            link: None,
        }
    }

    const fn padding(bg: Colour) -> Self {
        Self {
            bytes: [0u8; CELL_BYTES_MAX],
            len: 0,
            width: 0,
            padding: true,
            kind: SpanKind::Drawn,
            style: CellStyle {
                fg: Colour::DEFAULT,
                bg,
                us: Colour::DEFAULT,
                attrs: Attributes::NONE,
            },
            link: None,
        }
    }

    fn from_bytes(input: &[u8], width: u8, style: CellStyle, link: Option<u32>) -> Self {
        let mut bytes = [0u8; CELL_BYTES_MAX];
        let count = input.len().min(CELL_BYTES_MAX);
        bytes[..count].copy_from_slice(&input[..count]);
        let len = u8::try_from(count).expect("clamped cell bytes fit in u8");
        Self {
            bytes,
            len,
            width,
            padding: false,
            kind: SpanKind::Drawn,
            style,
            link,
        }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

#[derive(Clone, Debug)]
struct PendingRange {
    screen: usize,
    start: u32,
    end: u32,
    target: RangeTarget,
    alive: bool,
}

/// Reusable scratch and output buffer for [`draw_status_line`].
///
/// Keep one buffer per status row across redraws. After the first draw at a
/// given line width and input size, repeated calls to [`draw_status_line`]
/// perform zero heap allocations.
///
/// You can also compose a row from several separately drawn segments with
/// [`Self::init_background`], [`Self::overlay_from`],
/// [`Self::apply_style_columns`] and [`Self::rebuild_spans`].
#[derive(Clone, Debug, Default)]
pub struct StatusDrawBuffer {
    screens: [Vec<DrawCell>; SCREEN_COUNT],
    pending_ranges: Vec<PendingRange>,
    out_cells: Vec<DrawCell>,
    link_bytes: Vec<u8>,
    link_ranges: Vec<ByteRange>,
    spans: Vec<StatusSpan>,
    text_bytes: Vec<u8>,
    ranges: Vec<ClickableRange>,
    fill: Option<Colour>,
}

impl StatusDrawBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Empties rendered spans, text, clickable ranges, links and fill colour
    /// while keeping allocated capacity.
    pub fn clear(&mut self) {
        self.spans.clear();
        self.text_bytes.clear();
        self.ranges.clear();
        self.link_bytes.clear();
        self.link_ranges.clear();
        self.fill = None;
    }

    /// Replaces this buffer's rendered output with a copy of `other`'s output,
    /// reusing allocated capacity.
    ///
    /// Copies spans, text bytes, clickable ranges, interned links and fill
    /// colour. Does not copy internal cell scratch used by
    /// [`Self::overlay_from`].
    pub fn copy_from(&mut self, other: &Self) {
        self.spans.clear();
        self.spans.extend_from_slice(&other.spans);
        self.text_bytes.clear();
        self.text_bytes.extend_from_slice(&other.text_bytes);
        self.ranges.clear();
        self.ranges.extend_from_slice(&other.ranges);
        self.link_bytes.clear();
        self.link_bytes.extend_from_slice(&other.link_bytes);
        self.link_ranges.clear();
        self.link_ranges.extend_from_slice(&other.link_ranges);
        self.fill = other.fill;
    }

    /// Rewrites [`Self::fill`] and every span's `fg`, `bg` and `us` colours
    /// in place using `resolve`.
    pub fn resolve_theme_colours(&mut self, mut resolve: impl FnMut(Colour) -> Colour) {
        if let Some(fill) = self.fill {
            self.fill = Some(resolve(fill));
        }
        for span in &mut self.spans {
            span.style.fg = resolve(span.style.fg);
            span.style.bg = resolve(span.style.bg);
            span.style.us = resolve(span.style.us);
        }
    }

    /// Fallible version of [`Self::resolve_theme_colours`].
    ///
    /// # Errors
    ///
    /// Stops at the first `Err` returned by `resolve` and propagates it;
    /// colours visited before the error remain rewritten.
    pub fn try_resolve_theme_colours<E>(
        &mut self,
        mut resolve: impl FnMut(Colour) -> Result<Colour, E>,
    ) -> Result<(), E> {
        if let Some(fill) = self.fill {
            self.fill = Some(resolve(fill)?);
        }
        for span in &mut self.spans {
            span.style.fg = resolve(span.style.fg)?;
            span.style.bg = resolve(span.style.bg)?;
            span.style.us = resolve(span.style.us)?;
        }
        Ok(())
    }

    /// Returns the merged [`StatusSpan`] runs in left-to-right column order.
    pub fn spans(&self) -> &[StatusSpan] {
        &self.spans
    }

    /// Returns the surviving [`ClickableRange`] entries after alignment and
    /// trimming.
    pub fn ranges(&self) -> &[ClickableRange] {
        &self.ranges
    }

    /// Returns the background fill colour set by `#[fill=...]`, if any.
    pub fn fill(&self) -> Option<Colour> {
        self.fill
    }

    /// Returns the text bytes for `span`, or an empty slice if `span.text` is
    /// out of bounds for this buffer.
    pub fn span_text(&self, span: &StatusSpan) -> &[u8] {
        self.try_span_text(span).unwrap_or(&[])
    }

    /// Returns the text bytes for `span`, checking bounds.
    ///
    /// # Errors
    ///
    /// Returns [`SpanRangeError`] if `span.text` overflows or lies outside
    /// this buffer's current text storage.
    pub fn try_span_text(&self, span: &StatusSpan) -> Result<&[u8], SpanRangeError> {
        slice_checked(&self.text_bytes, span.text)
    }

    /// Returns the hyperlink URI bytes for `span`, or `None` if it has no link
    /// or its range is out of bounds.
    pub fn span_link(&self, span: &StatusSpan) -> Option<&[u8]> {
        self.try_span_link(span).ok().flatten()
    }

    /// Returns the hyperlink URI bytes for `span`, checking bounds.
    ///
    /// # Errors
    ///
    /// Returns [`SpanRangeError`] if `span.link` is `Some` and overflows or
    /// lies outside this buffer's current link storage.
    pub fn try_span_link(&self, span: &StatusSpan) -> Result<Option<&[u8]>, SpanRangeError> {
        match span.link {
            None => Ok(None),
            Some(range) => slice_checked(&self.link_bytes, range).map(Some),
        }
    }

    /// Returns an iterator of [`StatusSpanView`] values with text and link
    /// slices resolved.
    pub fn span_views(&self) -> StatusSpanViews<'_> {
        StatusSpanViews {
            spans: self.spans.iter(),
            text_bytes: &self.text_bytes,
            link_bytes: &self.link_bytes,
        }
    }

    /// Returns the first [`ClickableRange`] covering `col`
    /// (`start <= col < end`).
    pub fn range_at(&self, col: u32) -> Option<&ClickableRange> {
        self.ranges
            .iter()
            .find(|range| col >= range.start && col < range.end)
    }

    /// Resets the buffer and fills `width` internal cells with background
    /// spaces in `style`.
    ///
    /// Use this to start composing a line with [`Self::overlay_from`] and
    /// [`Self::apply_style_columns`], then call [`Self::rebuild_spans`].
    ///
    /// # Errors
    ///
    /// Returns [`StatusDrawError::WidthTooLarge`] and leaves `self` untouched
    /// when `width` exceeds [`STATUS_WIDTH_MAX`].
    pub fn init_background(&mut self, width: u32, style: CellStyle) -> Result<(), StatusDrawError> {
        if width > STATUS_WIDTH_MAX {
            return Err(StatusDrawError::WidthTooLarge {
                width,
                max: STATUS_WIDTH_MAX,
            });
        }
        self.reset_scratch();
        self.out_cells
            .resize(width as usize, DrawCell::space(style, SpanKind::Background));
        Ok(())
    }

    /// Copies every [`SpanKind::Drawn`] internal cell from `other` into this
    /// buffer starting at `col_offset`.
    ///
    /// Cells past this buffer's width are clipped, and hyperlinks are interned
    /// into this buffer. Call [`Self::rebuild_spans`] after all overlays to
    /// update [`Self::spans`].
    ///
    /// # Errors
    ///
    /// Returns [`StatusDrawError::LinkStorageFull`] if interning a link
    /// exceeds [`STATUS_LINKS_MAX`] or [`STATUS_LINKS_BYTES_MAX`]; cells
    /// copied before the failure remain written.
    pub fn overlay_from(&mut self, other: &Self, col_offset: u32) -> Result<(), StatusDrawError> {
        let base = col_offset as usize;
        for (idx, cell) in other.out_cells.iter().enumerate() {
            if cell.kind != SpanKind::Drawn {
                continue;
            }
            let dst_idx = base.saturating_add(idx);
            if dst_idx >= self.out_cells.len() {
                break;
            }
            let mapped_link = match cell.link {
                Some(id) => {
                    let uri = other
                        .link_ranges
                        .get(id as usize)
                        .and_then(|r| slice_checked(&other.link_bytes, *r).ok())
                        .unwrap_or(&[]);
                    Some(self.intern_link(uri)?)
                }
                None => None,
            };
            let mut copied = *cell;
            copied.link = mapped_link;
            self.out_cells[dst_idx] = copied;
        }
        Ok(())
    }

    /// Overwrites `attrs`, `fg` and `bg` (leaving `us` unchanged) and marks
    /// [`SpanKind::Drawn`] on each non-padding internal cell listed in `cols`.
    ///
    /// Out-of-bounds columns are ignored. Call [`Self::rebuild_spans`]
    /// afterward to update [`Self::spans`].
    pub fn apply_style_columns(&mut self, cols: &[u32], style: CellStyle) {
        for &col in cols {
            if let Some(cell) = self.out_cells.get_mut(col as usize)
                && !cell.padding
            {
                cell.style.attrs = style.attrs;
                cell.style.fg = style.fg;
                cell.style.bg = style.bg;
                cell.kind = SpanKind::Drawn;
            }
        }
    }

    /// Rebuilds [`Self::spans`] and text storage from the internal cell grid.
    ///
    /// Call this after [`Self::init_background`], [`Self::overlay_from`] or
    /// [`Self::apply_style_columns`].
    ///
    /// # Errors
    ///
    /// Returns [`StatusDrawError::TooManySpans`] if merged spans would exceed
    /// [`STATUS_SPANS_MAX`].
    pub fn rebuild_spans(&mut self) -> Result<(), StatusDrawError> {
        self.spans.clear();
        self.text_bytes.clear();
        finalize_spans(self)
    }

    fn reset_scratch(&mut self) {
        for screen in &mut self.screens {
            screen.clear();
        }
        self.pending_ranges.clear();
        self.out_cells.clear();
        self.link_bytes.clear();
        self.link_ranges.clear();
        self.spans.clear();
        self.text_bytes.clear();
        self.ranges.clear();
        self.fill = None;
    }

    fn intern_link(&mut self, uri: &[u8]) -> Result<u32, StatusDrawError> {
        for (idx, range) in self.link_ranges.iter().enumerate() {
            let start = range.start as usize;
            let end = range.end() as usize;
            if &self.link_bytes[start..end] == uri {
                return Ok(u32::try_from(idx).expect("link index fits in u32"));
            }
        }
        if self.link_ranges.len() >= STATUS_LINKS_MAX as usize {
            return Err(StatusDrawError::LinkStorageFull {
                max: STATUS_LINKS_MAX,
            });
        }
        let next_len = self.link_bytes.len().saturating_add(uri.len());
        if next_len > STATUS_LINKS_BYTES_MAX as usize {
            return Err(StatusDrawError::LinkStorageFull {
                max: STATUS_LINKS_BYTES_MAX,
            });
        }
        let start = u32::try_from(self.link_bytes.len()).expect("link offset fits in u32");
        let len = u32::try_from(uri.len()).expect("link length fits in u32");
        self.link_bytes.extend_from_slice(uri);
        let id = u32::try_from(self.link_ranges.len()).expect("link id fits in u32");
        self.link_ranges.push(ByteRange { start, len });
        Ok(id)
    }
}

struct WalkState {
    current: usize,
    map: [usize; 5],
    list_state: ListPhase,
    list_align: StyleAlign,
    focus_start: Option<u32>,
    focus_end: Option<u32>,
    fill: Option<Colour>,
    base_default: CellStyle,
    current_default: CellStyle,
    style: ParsedStyle,
    current_link: Option<u32>,
    open_range: Option<PendingRange>,
    aborted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListPhase {
    Before,
    Inside,
    After,
}

/// Render an expanded tmux format string into `buffer`.
///
/// Interprets `#[...]` style directives (`fg`, `bg`, `us`, attributes, `fill`,
/// `align`, `list`, `range`, `link`, `push-default`, `pop-default`,
/// `set-default` and `ignore`), aligns and trims sections to `input.width`,
/// and merges adjacent cells with matching style and link into [`StatusSpan`]
/// runs.
///
/// Invalid tokens inside `#[...]` are skipped without failing. An unterminated
/// `#[` aborts drawing and fills the line with spaces in `input.base_style`
/// with no fill colour or clickable ranges. Control bytes and invalid UTF-8
/// bytes are skipped; combining marks attach to the previous cell up to
/// [`CELL_BYTES_MAX`] bytes, and U+FE0F widens a single-cell base character to
/// two cells. When `input.width` is `0`, `buffer` is left empty.
///
/// # Example
///
/// ```
/// use multiplexer_text::colour::Colour;
/// use multiplexer_view::{
///     Attributes, CellStyle, ClickableRange, ColourMode, RangeTarget,
///     SpanKind, StatusDrawBuffer, StatusDrawInput, draw_status_line,
/// };
///
/// let mut buf = StatusDrawBuffer::new();
/// draw_status_line(
///     &StatusDrawInput {
///         expanded: b"#[range=left fg=red,bold]L#[norange default]\
///                     #[align=right range=right]R#[norange]",
///         width: 6,
///         base_style: CellStyle::DEFAULT,
///         colour_mode: ColourMode::Normal,
///     },
///     &mut buf,
/// )?;
///
/// let spans: Vec<_> = buf.span_views().collect();
/// assert_eq!(spans.len(), 3);
/// assert_eq!(spans[0].text, b"L");
/// assert_eq!(spans[0].style.fg, Colour::parse(b"red").unwrap());
/// assert_eq!(spans[0].style.attrs, Attributes::BOLD);
/// assert_eq!(spans[1].text, b"    ");
/// assert_eq!(spans[1].kind, SpanKind::Background);
/// assert_eq!(spans[2].text, b"R");
/// assert_eq!(spans[2].col, 5);
/// assert_eq!(
///     buf.ranges(),
///     &[
///         ClickableRange { start: 0, end: 1, target: RangeTarget::Left },
///         ClickableRange { start: 5, end: 6, target: RangeTarget::Right },
///     ]
/// );
/// # Ok::<(), multiplexer_view::StatusDrawError>(())
/// ```
///
/// # Errors
///
/// Returns [`StatusDrawError`] and leaves `buffer` empty when `input.width`
/// exceeds [`STATUS_WIDTH_MAX`], `input.expanded` exceeds
/// [`STATUS_INPUT_BYTES_MAX`], clickable ranges exceed [`STATUS_RANGES_MAX`],
/// spans exceed [`STATUS_SPANS_MAX`], or links exceed [`STATUS_LINKS_MAX`] /
/// [`STATUS_LINKS_BYTES_MAX`].
pub fn draw_status_line(
    input: &StatusDrawInput<'_>,
    buffer: &mut StatusDrawBuffer,
) -> Result<(), StatusDrawError> {
    buffer.reset_scratch();
    if let Err(err) = draw_status_line_inner(input, buffer) {
        buffer.reset_scratch();
        return Err(err);
    }
    Ok(())
}

fn draw_status_line_inner(
    input: &StatusDrawInput<'_>,
    buffer: &mut StatusDrawBuffer,
) -> Result<(), StatusDrawError> {
    validate_draw_input(input)?;
    if input.width == 0 {
        return Ok(());
    }

    let walked = walk_expanded(input, buffer)?;

    buffer.out_cells.resize(
        input.width as usize,
        DrawCell::space(input.base_style, SpanKind::Background),
    );
    if !walked.aborted {
        if let Some(fill_colour) = walked.fill {
            buffer.fill = Some(fill_colour);
            let fill_style = CellStyle {
                fg: Colour::DEFAULT,
                bg: fill_colour,
                us: Colour::DEFAULT,
                attrs: Attributes::NONE,
            };
            buffer
                .out_cells
                .fill(DrawCell::space(fill_style, SpanKind::Drawn));
        }
        arrange_screens(&walked, input.width, buffer);
        collect_ranges(buffer)?;
    }
    finalize_spans(buffer)
}

/// Measure the display width of an expanded tmux format string in cells.
///
/// Skips `#[...]` directives and applies tmux's `##` hash-escaping rules.
/// Returns `Ok(0)` if `expanded` contains an unterminated `#[` directive.
/// Printable ASCII counts as 1 cell, valid UTF-8 uses terminal display width,
/// and control or invalid UTF-8 bytes are skipped.
///
/// ```
/// use multiplexer_view::format_width;
///
/// assert_eq!(format_width(b"##[fg=red]#[fg=blue]ab\xe7\x95\x8c")?, 13);
/// assert_eq!(format_width(b"abc#[unterminated")?, 0);
/// # Ok::<(), multiplexer_view::StatusDrawError>(())
/// ```
///
/// # Errors
///
/// Returns [`StatusDrawError::InputTooLong`] when `expanded` exceeds
/// [`STATUS_INPUT_BYTES_MAX`] bytes.
pub fn format_width(expanded: &[u8]) -> Result<u32, StatusDrawError> {
    if expanded.len() > STATUS_INPUT_BYTES_MAX as usize {
        return Err(StatusDrawError::InputTooLong {
            len: u32::try_from(expanded.len()).unwrap_or(u32::MAX),
            max: STATUS_INPUT_BYTES_MAX,
        });
    }
    let mut width = 0u32;
    let mut index = 0usize;
    while index < expanded.len() {
        let byte = expanded[index];
        if byte == b'#' {
            let (next_index, leading) = scan_leading_hashes(expanded, index);
            width = width.saturating_add(leading);
            index = next_index;
            if expanded.get(index) == Some(&b'#') {
                let Some(end) = format_skip_bracket(expanded, index + 2) else {
                    return Ok(0);
                };
                index = end + 1;
            }
        } else if byte >= 0x80
            && let Some((point, next_index)) = decode_tmux_utf8(expanded, index)
        {
            width = width.saturating_add(code_point(point));
            index = next_index;
        } else {
            if (0x20..=0x7e).contains(&byte) {
                width = width.saturating_add(1);
            }
            index += 1;
        }
    }
    Ok(width)
}

fn validate_draw_input(input: &StatusDrawInput<'_>) -> Result<(), StatusDrawError> {
    if input.width > STATUS_WIDTH_MAX {
        return Err(StatusDrawError::WidthTooLarge {
            width: input.width,
            max: STATUS_WIDTH_MAX,
        });
    }
    if input.expanded.len() > STATUS_INPUT_BYTES_MAX as usize {
        return Err(StatusDrawError::InputTooLong {
            len: u32::try_from(input.expanded.len()).unwrap_or(u32::MAX),
            max: STATUS_INPUT_BYTES_MAX,
        });
    }
    Ok(())
}

fn walk_expanded(
    input: &StatusDrawInput<'_>,
    buffer: &mut StatusDrawBuffer,
) -> Result<WalkState, StatusDrawError> {
    let mut state = WalkState {
        current: SCREEN_LEFT,
        map: [
            SCREEN_LEFT,
            SCREEN_LEFT,
            SCREEN_CENTRE,
            SCREEN_RIGHT,
            SCREEN_ABSOLUTE_CENTRE,
        ],
        list_state: ListPhase::Before,
        list_align: StyleAlign::Default,
        focus_start: None,
        focus_end: None,
        fill: None,
        base_default: input.base_style,
        current_default: input.base_style,
        style: ParsedStyle::from_base(input.base_style),
        current_link: None,
        open_range: None,
        aborted: false,
    };

    let bytes = input.expanded;
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'#'
            && let Some(&next) = bytes.get(index + 1)
            && next != b'['
        {
            index = handle_hashes(bytes, index, &state, buffer);
            continue;
        }
        if bytes[index] != b'#' || bytes.get(index + 1) != Some(&b'[') || state.style.ignore {
            index = handle_literal_char(bytes, index, &state, buffer);
            continue;
        }
        let Some(end) = format_skip_bracket(bytes, index + 2) else {
            state.aborted = true;
            buffer.pending_ranges.clear();
            return Ok(state);
        };
        let directive = &bytes[index + 2..end];
        apply_directive(directive, input.colour_mode, &mut state, buffer)?;
        index = end + 1;
    }

    Ok(state)
}

fn handle_hashes(
    bytes: &[u8],
    index: usize,
    state: &WalkState,
    buffer: &mut StatusDrawBuffer,
) -> usize {
    let mut count = 1usize;
    while bytes.get(index + count) == Some(&b'#') {
        count += 1;
    }
    let even = count.is_multiple_of(2);
    if bytes.get(index + count) != Some(&b'[') {
        let emit = if even {
            count.div_euclid(2)
        } else {
            count.div_euclid(2) + 1
        };
        for _ in 0..emit {
            push_ascii_cell(
                &mut buffer.screens[state.current],
                b'#',
                state.style.cell,
                state.current_link,
            );
        }
        return index + count;
    }
    let next_index = if even {
        index + count + 1
    } else {
        index + count - 1
    };
    if state.style.ignore {
        return next_index;
    }
    for _ in 0..count.div_euclid(2) {
        push_ascii_cell(
            &mut buffer.screens[state.current],
            b'#',
            state.style.cell,
            state.current_link,
        );
    }
    if even {
        push_ascii_cell(
            &mut buffer.screens[state.current],
            b'[',
            state.style.cell,
            state.current_link,
        );
    }
    next_index
}

fn handle_literal_char(
    bytes: &[u8],
    index: usize,
    state: &WalkState,
    buffer: &mut StatusDrawBuffer,
) -> usize {
    let byte = bytes[index];
    if byte >= 0x80
        && let Some((point, next_index)) = decode_tmux_utf8(bytes, index)
    {
        let width = code_point(point);
        push_utf8_cell(
            &mut buffer.screens[state.current],
            &bytes[index..next_index],
            width,
            state.style.cell,
            state.current_link,
        );
        return next_index;
    }
    if (0x20..=0x7e).contains(&byte) {
        push_ascii_cell(
            &mut buffer.screens[state.current],
            byte,
            state.style.cell,
            state.current_link,
        );
    }
    index + 1
}

fn apply_directive(
    directive: &[u8],
    colour_mode: ColourMode,
    state: &mut WalkState,
    buffer: &mut StatusDrawBuffer,
) -> Result<(), StatusDrawError> {
    let saved_cell = state.style.cell;
    if state.style.apply(state.current_default, directive).is_err() {
        return Ok(());
    }
    if colour_mode == ColourMode::DefaultColours {
        state.style.cell.fg = state.base_default.fg;
        state.style.cell.bg = state.base_default.bg;
    }
    state.current_link = match state.style.link() {
        Some(uri) => Some(buffer.intern_link(uri)?),
        None => None,
    };
    if state.style.fill != Colour::DEFAULT {
        state.fill = Some(state.style.fill);
    }
    apply_default_action(state, saved_cell);
    apply_list_transition(state, buffer);
    apply_range_transition(state, buffer)
}

fn apply_default_action(state: &mut WalkState, saved_cell: CellStyle) {
    match state.style.default_action {
        StyleDefaultAction::Base => {}
        StyleDefaultAction::Push => {
            state.current_default = saved_cell;
            state.style.default_action = StyleDefaultAction::Base;
        }
        StyleDefaultAction::Pop => {
            state.current_default = state.base_default;
            state.style.default_action = StyleDefaultAction::Base;
        }
        StyleDefaultAction::Set => {
            state.base_default = saved_cell;
            state.current_default = saved_cell;
            state.style.default_action = StyleDefaultAction::Base;
        }
    }
}

fn apply_list_transition(state: &mut WalkState, buffer: &StatusDrawBuffer) {
    let list_cx = screen_cx(&buffer.screens[SCREEN_LIST]);
    match state.style.list {
        StyleList::On => {
            if state.list_state != ListPhase::Inside {
                state.open_range = None;
                state.list_state = ListPhase::Inside;
                state.list_align = state.style.align;
            }
            if state.focus_start.is_some() && state.focus_end.is_none() {
                state.focus_end = Some(list_cx);
            }
            state.current = SCREEN_LIST;
        }
        StyleList::Focus => {
            if state.list_state == ListPhase::Inside && state.focus_start.is_none() {
                state.focus_start = Some(list_cx);
            }
        }
        StyleList::Off => {
            if state.list_state == ListPhase::Inside {
                state.open_range = None;
                if state.focus_start.is_some() && state.focus_end.is_none() {
                    state.focus_end = Some(list_cx);
                }
                let align_idx = align_index(state.list_align);
                state.map[align_idx] = SCREEN_AFTER;
                if state.list_align == StyleAlign::Left {
                    state.map[align_index(StyleAlign::Default)] = SCREEN_AFTER;
                }
                state.list_state = ListPhase::After;
            }
            state.current = state.map[align_index(state.style.align)];
        }
        StyleList::LeftMarker => {
            if state.list_state == ListPhase::Inside && buffer.screens[SCREEN_LIST_LEFT].is_empty()
            {
                state.open_range = None;
                if state.focus_start.is_some() && state.focus_end.is_none() {
                    state.focus_start = None;
                    state.focus_end = None;
                }
                state.current = SCREEN_LIST_LEFT;
            }
        }
        StyleList::RightMarker => {
            if state.list_state == ListPhase::Inside && buffer.screens[SCREEN_LIST_RIGHT].is_empty()
            {
                state.open_range = None;
                if state.focus_start.is_some() && state.focus_end.is_none() {
                    state.focus_start = None;
                    state.focus_end = None;
                }
                state.current = SCREEN_LIST_RIGHT;
            }
        }
    }
}

fn apply_range_transition(
    state: &mut WalkState,
    buffer: &mut StatusDrawBuffer,
) -> Result<(), StatusDrawError> {
    let current_cx = screen_cx(&buffer.screens[state.current]);
    if let Some(mut open) = state.open_range.take() {
        if range_matches(&open.target, &state.style.range) {
            state.open_range = Some(open);
        } else if current_cx != open.start {
            if buffer.pending_ranges.len() >= STATUS_RANGES_MAX as usize {
                return Err(StatusDrawError::TooManyRanges {
                    max: STATUS_RANGES_MAX,
                });
            }
            open.end = current_cx;
            buffer.pending_ranges.push(open);
        }
    }
    if state.open_range.is_none() && state.style.range != RangeTarget::None {
        state.open_range = Some(PendingRange {
            screen: state.current,
            start: current_cx,
            end: 0,
            target: state.style.range.clone(),
            alive: true,
        });
    }
    Ok(())
}

fn range_matches(open: &RangeTarget, current: &RangeTarget) -> bool {
    match (open, current) {
        (RangeTarget::None, RangeTarget::None)
        | (RangeTarget::Left, RangeTarget::Left)
        | (RangeTarget::Right, RangeTarget::Right)
        | (RangeTarget::Control(_), RangeTarget::Control(_)) => true,
        (RangeTarget::Pane(a), RangeTarget::Pane(b))
        | (RangeTarget::Window(a), RangeTarget::Window(b))
        | (RangeTarget::Session(a), RangeTarget::Session(b)) => a == b,
        (RangeTarget::User(a), RangeTarget::User(b)) => a == b,
        _ => false,
    }
}

fn arrange_screens(walked: &WalkState, available: u32, buffer: &mut StatusDrawBuffer) {
    let mut cursor_x = 0u32;
    match walked.list_align {
        StyleAlign::Default => arrange_none(available, &mut cursor_x, buffer),
        StyleAlign::Left => arrange_left(walked, available, &mut cursor_x, buffer),
        StyleAlign::Centre => arrange_centre(walked, available, &mut cursor_x, buffer),
        StyleAlign::Right => arrange_right(walked, available, &mut cursor_x, buffer),
        StyleAlign::AbsoluteCentre => {
            arrange_absolute_centre(walked, available, &mut cursor_x, buffer);
        }
    }
}

fn arrange_none(available: u32, cursor_x: &mut u32, buffer: &mut StatusDrawBuffer) {
    let left_cx = screen_cx(&buffer.screens[SCREEN_LEFT]);
    let centre_cx = screen_cx(&buffer.screens[SCREEN_CENTRE]);
    let right_cx = screen_cx(&buffer.screens[SCREEN_RIGHT]);
    let abs_cx = screen_cx(&buffer.screens[SCREEN_ABSOLUTE_CENTRE]);

    let mut width_left = left_cx;
    let mut width_centre = centre_cx;
    let mut width_right = right_cx;
    let width_abs = abs_cx.min(available);

    while width_left
        .saturating_add(width_centre)
        .saturating_add(width_right)
        > available
    {
        if width_centre > 0 {
            width_centre -= 1;
        } else if width_right > 0 {
            width_right -= 1;
        } else {
            width_left -= 1;
        }
    }

    put_screen(buffer, cursor_x, SCREEN_LEFT, 0, 0, width_left);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_RIGHT,
        available - width_right,
        right_cx - width_right,
        width_right,
    );
    let centre_gap = (available - width_right) - width_left;
    let centre_offset = width_left + centre_gap.div_euclid(2) - width_centre.div_euclid(2);
    let centre_start = centre_cx.div_euclid(2) - width_centre.div_euclid(2);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_CENTRE,
        centre_offset,
        centre_start,
        width_centre,
    );
    put_screen(
        buffer,
        cursor_x,
        SCREEN_ABSOLUTE_CENTRE,
        (available - width_abs).div_euclid(2),
        0,
        width_abs,
    );
}

fn arrange_left(
    walked: &WalkState,
    available: u32,
    cursor_x: &mut u32,
    buffer: &mut StatusDrawBuffer,
) {
    let left_cx = screen_cx(&buffer.screens[SCREEN_LEFT]);
    let centre_cx = screen_cx(&buffer.screens[SCREEN_CENTRE]);
    let right_cx = screen_cx(&buffer.screens[SCREEN_RIGHT]);
    let abs_cx = screen_cx(&buffer.screens[SCREEN_ABSOLUTE_CENTRE]);
    let list_cx = screen_cx(&buffer.screens[SCREEN_LIST]);
    let after_cx = screen_cx(&buffer.screens[SCREEN_AFTER]);

    let (mut width_left, mut width_centre, mut width_right, mut width_list, mut width_after) =
        (left_cx, centre_cx, right_cx, list_cx, after_cx);
    trim_left_or_right_list(
        available,
        &mut width_left,
        &mut width_centre,
        &mut width_right,
        &mut width_list,
        &mut width_after,
    );
    if width_list == 0 {
        arrange_none(available, cursor_x, buffer);
        return;
    }

    put_screen(buffer, cursor_x, SCREEN_LEFT, 0, 0, width_left);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_RIGHT,
        available - width_right,
        right_cx - width_right,
        width_right,
    );
    put_screen(
        buffer,
        cursor_x,
        SCREEN_AFTER,
        width_left + width_list,
        0,
        width_after,
    );
    let left_total = width_left + width_list + width_after;
    let centre_offset = left_total + ((available - width_right) - left_total).div_euclid(2)
        - width_centre.div_euclid(2);
    let centre_start = centre_cx.div_euclid(2) - width_centre.div_euclid(2);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_CENTRE,
        centre_offset,
        centre_start,
        width_centre,
    );
    let (focus_start, focus_end) = resolve_focus(walked, 0);
    put_list(
        buffer,
        cursor_x,
        width_left,
        width_list,
        focus_start,
        focus_end,
    );
    let width_abs = abs_cx.min(available);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_ABSOLUTE_CENTRE,
        (available - width_abs).div_euclid(2),
        0,
        width_abs,
    );
}

fn arrange_centre(
    walked: &WalkState,
    available: u32,
    cursor_x: &mut u32,
    buffer: &mut StatusDrawBuffer,
) {
    let left_cx = screen_cx(&buffer.screens[SCREEN_LEFT]);
    let centre_cx = screen_cx(&buffer.screens[SCREEN_CENTRE]);
    let right_cx = screen_cx(&buffer.screens[SCREEN_RIGHT]);
    let abs_cx = screen_cx(&buffer.screens[SCREEN_ABSOLUTE_CENTRE]);
    let list_cx = screen_cx(&buffer.screens[SCREEN_LIST]);
    let after_cx = screen_cx(&buffer.screens[SCREEN_AFTER]);

    let (mut width_left, mut width_centre, mut width_right, mut width_list, mut width_after) =
        (left_cx, centre_cx, right_cx, list_cx, after_cx);
    trim_centre_list(
        available,
        &mut width_left,
        &mut width_centre,
        &mut width_right,
        &mut width_list,
        &mut width_after,
    );
    if width_list == 0 {
        arrange_none(available, cursor_x, buffer);
        return;
    }

    put_screen(buffer, cursor_x, SCREEN_LEFT, 0, 0, width_left);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_RIGHT,
        available - width_right,
        right_cx - width_right,
        width_right,
    );
    let middle = width_left + ((available - width_right) - width_left).div_euclid(2);
    let list_start = middle.wrapping_sub(width_list.div_euclid(2));
    let centre_offset = list_start.wrapping_sub(width_centre);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_CENTRE,
        centre_offset,
        0,
        width_centre,
    );
    put_screen(
        buffer,
        cursor_x,
        SCREEN_AFTER,
        list_start.wrapping_add(width_list),
        0,
        width_after,
    );
    let (focus_start, focus_end) = resolve_focus(walked, list_cx.div_euclid(2));
    put_list(
        buffer,
        cursor_x,
        list_start,
        width_list,
        focus_start,
        focus_end,
    );
    let width_abs = abs_cx.min(available);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_ABSOLUTE_CENTRE,
        (available - width_abs).div_euclid(2),
        0,
        width_abs,
    );
}

fn arrange_right(
    walked: &WalkState,
    available: u32,
    cursor_x: &mut u32,
    buffer: &mut StatusDrawBuffer,
) {
    let left_cx = screen_cx(&buffer.screens[SCREEN_LEFT]);
    let centre_cx = screen_cx(&buffer.screens[SCREEN_CENTRE]);
    let right_cx = screen_cx(&buffer.screens[SCREEN_RIGHT]);
    let abs_cx = screen_cx(&buffer.screens[SCREEN_ABSOLUTE_CENTRE]);
    let list_cx = screen_cx(&buffer.screens[SCREEN_LIST]);
    let after_cx = screen_cx(&buffer.screens[SCREEN_AFTER]);

    let (mut width_left, mut width_centre, mut width_right, mut width_list, mut width_after) =
        (left_cx, centre_cx, right_cx, list_cx, after_cx);
    trim_left_or_right_list(
        available,
        &mut width_left,
        &mut width_centre,
        &mut width_right,
        &mut width_list,
        &mut width_after,
    );
    if width_list == 0 {
        arrange_none(available, cursor_x, buffer);
        return;
    }

    put_screen(buffer, cursor_x, SCREEN_LEFT, 0, 0, width_left);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_AFTER,
        available - width_after,
        after_cx - width_after,
        width_after,
    );
    let right_start = available - width_right - width_list - width_after;
    put_screen(buffer, cursor_x, SCREEN_RIGHT, right_start, 0, width_right);
    let centre_offset =
        width_left + (right_start - width_left).div_euclid(2) - width_centre.div_euclid(2);
    let centre_start = centre_cx.div_euclid(2) - width_centre.div_euclid(2);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_CENTRE,
        centre_offset,
        centre_start,
        width_centre,
    );
    let (focus_start, focus_end) = resolve_focus(walked, 0);
    put_list(
        buffer,
        cursor_x,
        available - width_list - width_after,
        width_list,
        focus_start,
        focus_end,
    );
    let width_abs = abs_cx.min(available);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_ABSOLUTE_CENTRE,
        (available - width_abs).div_euclid(2),
        0,
        width_abs,
    );
}

fn arrange_absolute_centre(
    walked: &WalkState,
    available: u32,
    cursor_x: &mut u32,
    buffer: &mut StatusDrawBuffer,
) {
    let left_cx = screen_cx(&buffer.screens[SCREEN_LEFT]);
    let centre_cx = screen_cx(&buffer.screens[SCREEN_CENTRE]);
    let right_cx = screen_cx(&buffer.screens[SCREEN_RIGHT]);
    let abs_cx = screen_cx(&buffer.screens[SCREEN_ABSOLUTE_CENTRE]);
    let list_cx = screen_cx(&buffer.screens[SCREEN_LIST]);
    let after_cx = screen_cx(&buffer.screens[SCREEN_AFTER]);

    let (mut width_left, mut width_centre, mut width_right) = (left_cx, centre_cx, right_cx);
    trim_triple(
        available,
        &mut width_centre,
        &mut width_right,
        &mut width_left,
    );

    let (mut width_list, mut width_after, mut width_abs) = (list_cx, after_cx, abs_cx);
    trim_triple(available, &mut width_list, &mut width_after, &mut width_abs);

    put_screen(buffer, cursor_x, SCREEN_LEFT, 0, 0, width_left);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_RIGHT,
        available - width_right,
        right_cx - width_right,
        width_right,
    );
    let middle = width_left + ((available - width_right) - width_left).div_euclid(2);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_CENTRE,
        middle.wrapping_sub(width_centre),
        0,
        width_centre,
    );
    let (focus_start, focus_end) = resolve_focus(walked, list_cx.div_euclid(2));
    let mut abs_offset = (available - width_list - width_abs).div_euclid(2);
    put_screen(
        buffer,
        cursor_x,
        SCREEN_ABSOLUTE_CENTRE,
        abs_offset,
        0,
        width_abs,
    );
    abs_offset = abs_offset.wrapping_add(width_abs);
    put_list(
        buffer,
        cursor_x,
        abs_offset,
        width_list,
        focus_start,
        focus_end,
    );
    abs_offset = abs_offset.wrapping_add(width_list);
    put_screen(buffer, cursor_x, SCREEN_AFTER, abs_offset, 0, width_after);
}

fn trim_triple(available: u32, first: &mut u32, second: &mut u32, third: &mut u32) {
    while first.saturating_add(*second).saturating_add(*third) > available {
        if *first > 0 {
            *first -= 1;
        } else if *second > 0 {
            *second -= 1;
        } else {
            *third -= 1;
        }
    }
}

fn trim_centre_list(
    available: u32,
    width_left: &mut u32,
    width_centre: &mut u32,
    width_right: &mut u32,
    width_list: &mut u32,
    width_after: &mut u32,
) {
    while width_left
        .saturating_add(*width_centre)
        .saturating_add(*width_right)
        .saturating_add(*width_list)
        .saturating_add(*width_after)
        > available
    {
        if *width_list > 0 {
            *width_list -= 1;
        } else if *width_after > 0 {
            *width_after -= 1;
        } else if *width_centre > 0 {
            *width_centre -= 1;
        } else if *width_right > 0 {
            *width_right -= 1;
        } else {
            *width_left -= 1;
        }
    }
}

fn trim_left_or_right_list(
    available: u32,
    width_left: &mut u32,
    width_centre: &mut u32,
    width_right: &mut u32,
    width_list: &mut u32,
    width_after: &mut u32,
) {
    while width_left
        .saturating_add(*width_centre)
        .saturating_add(*width_right)
        .saturating_add(*width_list)
        .saturating_add(*width_after)
        > available
    {
        if *width_centre > 0 {
            *width_centre -= 1;
        } else if *width_list > 0 {
            *width_list -= 1;
        } else if *width_right > 0 {
            *width_right -= 1;
        } else if *width_after > 0 {
            *width_after -= 1;
        } else {
            *width_left -= 1;
        }
    }
}

fn resolve_focus(walked: &WalkState, default_pos: u32) -> (u32, u32) {
    match (walked.focus_start, walked.focus_end) {
        (Some(start), Some(end)) => (start, end),
        _ => (default_pos, default_pos),
    }
}

fn put_list(
    buffer: &mut StatusDrawBuffer,
    cursor_x: &mut u32,
    mut offset: u32,
    mut width: u32,
    focus_start: u32,
    focus_end: u32,
) {
    let list_cx = screen_cx(&buffer.screens[SCREEN_LIST]);
    if width >= list_cx {
        put_screen(buffer, cursor_x, SCREEN_LIST, offset, 0, width);
        return;
    }
    let focus_span = focus_end.wrapping_sub(focus_start);
    let focus_centre = focus_start.wrapping_add(focus_span.div_euclid(2));
    let half = width.div_euclid(2);
    let mut start = focus_centre.saturating_sub(half);
    if start.saturating_add(width) > list_cx {
        start = list_cx - width;
    }

    let left_marker_cx = screen_cx(&buffer.screens[SCREEN_LIST_LEFT]);
    if start != 0 && width > left_marker_cx {
        copy_to_out(
            buffer,
            cursor_x,
            SCREEN_LIST_LEFT,
            offset,
            0,
            left_marker_cx,
        );
        offset = offset.wrapping_add(left_marker_cx);
        start = start.wrapping_add(left_marker_cx);
        width -= left_marker_cx;
    }
    let right_marker_cx = screen_cx(&buffer.screens[SCREEN_LIST_RIGHT]);
    if start.saturating_add(width) < list_cx && width > right_marker_cx {
        let right_offset = offset.wrapping_add(width - right_marker_cx);
        copy_to_out(
            buffer,
            cursor_x,
            SCREEN_LIST_RIGHT,
            right_offset,
            0,
            right_marker_cx,
        );
        width -= right_marker_cx;
    }

    put_screen(buffer, cursor_x, SCREEN_LIST, offset, start, width);
}

fn put_screen(
    buffer: &mut StatusDrawBuffer,
    cursor_x: &mut u32,
    screen: usize,
    offset: u32,
    start: u32,
    width: u32,
) {
    copy_to_out(buffer, cursor_x, screen, offset, start, width);
    update_ranges(&mut buffer.pending_ranges, screen, offset, start, width);
}

fn copy_to_out(
    buffer: &mut StatusDrawBuffer,
    cursor_x: &mut u32,
    screen: usize,
    offset: u32,
    start: u32,
    width: u32,
) {
    let out_len = u32::try_from(buffer.out_cells.len()).expect("out length fits in u32");
    if out_len == 0 {
        return;
    }
    if offset != u32::MAX {
        *cursor_x = offset.min(out_len - 1);
    }
    if width == 0 {
        return;
    }
    let src = &buffer.screens[screen];
    let dst_start = *cursor_x;
    let mut col = 0u32;
    while col < width {
        let src_idx = start.saturating_add(col) as usize;
        let dst_idx = dst_start.saturating_add(col) as usize;
        if src_idx >= src.len() || dst_idx >= buffer.out_cells.len() {
            break;
        }
        let cell = src[src_idx];
        if !cell.padding {
            let cell_w = u32::from(cell.width);
            if col.saturating_add(cell_w) > width {
                break;
            }
        }
        buffer.out_cells[dst_idx] = cell;
        col += 1;
    }
}

fn update_ranges(ranges: &mut [PendingRange], screen: usize, offset: u32, start: u32, width: u32) {
    let clip_end = start.saturating_add(width);
    for range in ranges {
        if !range.alive || range.screen != screen {
            continue;
        }
        if range.end <= start || range.start >= clip_end {
            range.alive = false;
            continue;
        }
        if range.start < start {
            range.start = start;
        }
        if range.end > clip_end {
            range.end = clip_end;
        }
        if range.start == range.end {
            range.alive = false;
            continue;
        }
        range.start = (range.start - start).wrapping_add(offset);
        range.end = (range.end - start).wrapping_add(offset);
    }
}

fn collect_ranges(buffer: &mut StatusDrawBuffer) -> Result<(), StatusDrawError> {
    for pending in &buffer.pending_ranges {
        if !pending.alive {
            continue;
        }
        if buffer.ranges.len() >= STATUS_RANGES_MAX as usize {
            return Err(StatusDrawError::TooManyRanges {
                max: STATUS_RANGES_MAX,
            });
        }
        buffer.ranges.push(ClickableRange {
            start: pending.start,
            end: pending.end,
            target: pending.target.clone(),
        });
    }
    Ok(())
}

fn finalize_spans(buffer: &mut StatusDrawBuffer) -> Result<(), StatusDrawError> {
    let total = buffer.out_cells.len();
    let mut col = 0usize;
    while col < total {
        let cell = buffer.out_cells[col];
        let (bytes, cell_width): (&[u8], u32) = if cell.padding {
            let has_lead = col > 0 && {
                let prev = buffer.out_cells[col - 1];
                !prev.padding && prev.width == 2
            };
            if has_lead {
                col += 1;
                continue;
            }
            (b" ", 1)
        } else if cell.width == 2 {
            let has_tail = col + 1 < total && buffer.out_cells[col + 1].padding;
            if has_tail {
                (cell.as_bytes(), 2)
            } else {
                (b" ", 1)
            }
        } else {
            (cell.as_bytes(), 1)
        };

        let link = cell
            .link
            .and_then(|id| buffer.link_ranges.get(id as usize).copied());
        append_span(
            buffer,
            u32::try_from(col).expect("col fits in u32"),
            cell_width,
            bytes,
            cell.style,
            link,
            cell.kind,
        )?;
        col += 1;
    }
    Ok(())
}

fn append_span(
    buffer: &mut StatusDrawBuffer,
    col: u32,
    width: u32,
    bytes: &[u8],
    style: CellStyle,
    link: Option<ByteRange>,
    kind: SpanKind,
) -> Result<(), StatusDrawError> {
    let next_text_len = buffer.text_bytes.len().saturating_add(bytes.len());
    assert!(
        next_text_len <= STATUS_TEXT_BYTES_MAX as usize,
        "status text byte length {next_text_len} exceeds maximum {STATUS_TEXT_BYTES_MAX}"
    );
    let add_len = u32::try_from(bytes.len()).expect("cell byte length fits in u32");
    if let Some(last) = buffer.spans.last_mut()
        && last.style == style
        && last.link == link
        && last.kind == kind
        && last.col.saturating_add(last.width) == col
    {
        buffer.text_bytes.extend_from_slice(bytes);
        last.text.len = last.text.len.saturating_add(add_len);
        last.width = last.width.saturating_add(width);
        return Ok(());
    }
    if buffer.spans.len() >= STATUS_SPANS_MAX as usize {
        return Err(StatusDrawError::TooManySpans {
            max: STATUS_SPANS_MAX,
        });
    }
    let start = u32::try_from(buffer.text_bytes.len()).expect("text offset fits in u32");
    buffer.text_bytes.extend_from_slice(bytes);
    buffer.spans.push(StatusSpan {
        col,
        width,
        text: ByteRange {
            start,
            len: add_len,
        },
        link,
        style,
        kind,
    });
    Ok(())
}

fn slice_checked(bytes: &[u8], range: ByteRange) -> Result<&[u8], SpanRangeError> {
    let available = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    let Some(end) = range.start.checked_add(range.len) else {
        return Err(SpanRangeError {
            start: range.start,
            len: range.len,
            available,
        });
    };
    bytes
        .get(range.start as usize..end as usize)
        .ok_or(SpanRangeError {
            start: range.start,
            len: range.len,
            available,
        })
}

fn push_ascii_cell(screen: &mut Vec<DrawCell>, byte: u8, style: CellStyle, link: Option<u32>) {
    let next_len = screen.len().saturating_add(1);
    assert!(
        next_len <= STATUS_SCRATCH_CELLS_MAX as usize,
        "status scratch screen length {next_len} exceeds maximum {STATUS_SCRATCH_CELLS_MAX}"
    );
    let slice = [byte];
    screen.push(DrawCell::from_bytes(&slice, 1, style, link));
}

fn push_utf8_cell(
    screen: &mut Vec<DrawCell>,
    utf8: &[u8],
    width: u32,
    style: CellStyle,
    link: Option<u32>,
) {
    if width == 0 {
        combine_onto_previous(screen, utf8);
        return;
    }
    let width_u8 = u8::try_from(width.min(2)).expect("clamped width fits in u8");
    let next_len = screen.len().saturating_add(usize::from(width_u8));
    assert!(
        next_len <= STATUS_SCRATCH_CELLS_MAX as usize,
        "status scratch screen length {next_len} exceeds maximum {STATUS_SCRATCH_CELLS_MAX}"
    );
    screen.push(DrawCell::from_bytes(utf8, width_u8, style, link));
    if width_u8 == 2 {
        screen.push(DrawCell::padding(style.bg));
    }
}

fn combine_onto_previous(screen: &mut Vec<DrawCell>, utf8: &[u8]) {
    let len = screen.len();
    if len == 0 {
        return;
    }
    let mut target = len - 1;
    if screen[target].padding && target > 0 {
        target -= 1;
    }
    let offset = len - target;
    let cell = &mut screen[target];
    if cell.padding || usize::from(cell.width) != offset {
        return;
    }
    let current_len = usize::from(cell.len);
    let Some(next_len) = current_len.checked_add(utf8.len()) else {
        return;
    };
    if next_len > CELL_BYTES_MAX {
        return;
    }
    cell.bytes[current_len..next_len].copy_from_slice(utf8);
    cell.len = u8::try_from(next_len).expect("checked cell len fits in u8");
    if utf8 == VARIATION_SELECTOR_16 && cell.width == 1 {
        let pad_bg = cell.style.bg;
        cell.width = 2;
        let next_screen_len = screen.len().saturating_add(1);
        assert!(
            next_screen_len <= STATUS_SCRATCH_CELLS_MAX as usize,
            "status scratch screen length {next_screen_len} exceeds maximum {STATUS_SCRATCH_CELLS_MAX}"
        );
        screen.push(DrawCell::padding(pad_bg));
    }
}

fn screen_cx(screen: &[DrawCell]) -> u32 {
    u32::try_from(screen.len()).expect("screen length fits in u32")
}

const fn align_index(align: StyleAlign) -> usize {
    match align {
        StyleAlign::Default => 0,
        StyleAlign::Left => 1,
        StyleAlign::Centre => 2,
        StyleAlign::Right => 3,
        StyleAlign::AbsoluteCentre => 4,
    }
}

fn scan_leading_hashes(input: &[u8], start: usize) -> (usize, u32) {
    let mut count = 0usize;
    while input.get(start + count) == Some(&b'#') {
        count += 1;
    }
    if count == 0 {
        return (start, 0);
    }
    if input.get(start + count) != Some(&b'[') {
        let width = if count.is_multiple_of(2) {
            count.div_euclid(2)
        } else {
            count.div_euclid(2) + 1
        };
        return (
            start + count,
            u32::try_from(width).expect("hash width fits in u32"),
        );
    }
    let width = u32::try_from(count.div_euclid(2)).expect("hash width fits in u32");
    if count.is_multiple_of(2) {
        (start + count, width)
    } else {
        (start + count - 1, width)
    }
}

fn format_skip_bracket(input: &[u8], start: usize) -> Option<usize> {
    let mut brackets: i32 = 0;
    let mut index = start;
    while index < input.len() {
        let byte = input[index];
        if byte == b'#' && input.get(index + 1) == Some(&b'{') {
            brackets = brackets.saturating_add(1);
        }
        if byte == b'#'
            && let Some(&next) = input.get(index + 1)
            && matches!(next, b',' | b'#' | b'{' | b'}' | b':')
        {
            index += 2;
            continue;
        }
        if byte == b'}' {
            brackets = brackets.saturating_sub(1);
        }
        if byte == b']' && brackets == 0 {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn decode_tmux_utf8(input: &[u8], index: usize) -> Option<(u32, usize)> {
    let lead = *input.get(index)?;
    let (extra, mask, minimum): (usize, u8, u32) = match lead {
        0xc2..=0xdf => (1, 0x1f, 0x80),
        0xe0..=0xef => (2, 0x0f, 0x800),
        0xf0..=0xf4 => (3, 0x07, 0x1_0000),
        _ => return None,
    };
    let next_index = index.checked_add(1)?.checked_add(extra)?;
    let tail = input.get(index + 1..next_index)?;
    let mut point = u32::from(lead & mask);
    for &byte in tail {
        if !(0x80..=0xbf).contains(&byte) {
            return None;
        }
        point = (point << 6) | u32::from(byte - 0x80);
    }
    if point < minimum || point > 0x10_ffff || (0xd800..=0xdfff).contains(&point) {
        return None;
    }
    Some((point, next_index))
}
