use std::{error::Error, fmt};

use multiplexer_format::Flags;
use multiplexer_input::{
    MouseView, PaneMouseModes, PaneScrollbar, PaneView, ScrollbarPosition, WindowLinkId,
    WindowPaneSummary,
};
use multiplexer_layout::{PaneKey, PaneReserve, Rect, ScrollbarReserve, StatusRow};
use multiplexer_modes::prompt::{PromptFlags, PromptMode};
use multiplexer_options::{
    ArrayKey, Node as OptNode, OptionStore, OptionValue, PaneId as OptPaneId, ScalarValue,
    SessionId as OptSessionId, WindowId as OptWindowId,
};
use multiplexer_state::{
    ClientId, PaneDetail, PaneFlags, PaneId, PaneRect, SessionId, State, WindowId,
    WindowLinkSnapshot, WindowSnapshot,
};
use multiplexer_text::colour::{Colour, FLAG_THEME};
use multiplexer_view::{
    Attributes, CELL_BYTES_MAX, CellStyle, ClickableRange, ColourMode, PaneBorderIndicators,
    PaneBorderLines, PaneBorderStatus, PaneStatusLine, ParsedStyle, STATUS_INPUT_BYTES_MAX,
    STATUS_LINES_MAX, ScenePane, SceneScrollbar, SceneWindowViewInput, StatusBarLayout,
    StatusDrawBuffer, StatusDrawError, StatusDrawInput, StatusPosition, StatusSpanViews,
    StyleAlign, StyleWidth, ViewError, WINDOW_PANES_MAX, WindowViewBuffer, WindowViewOptions,
    build_scene_window_view, draw_status_line, format_width, parse_style, status_bar_layout,
    status_prompt_line, viewport_for_client,
};

use crate::{
    clients::{ClientFlags, ClientTheme, SavedStatusSnapshot},
    expand::ExpandError,
    io::{AlternateScreen, PaneFactAnswer, PaneFactQuery},
    modes::{MenuState, PaneModeKind, PopupState},
    stores::{PaneMeta, ScrollbarSize, Stores},
    variables::FormatTarget,
};

/// Maximum number of status-bar rows a client view can carry (`status` 0..=5).
pub const VIEW_STATUS_LINES_MAX: u32 = STATUS_LINES_MAX;
/// Maximum number of visible panes per window view.
pub const VIEW_PANES_MAX: u32 = WINDOW_PANES_MAX;
/// Maximum byte length of a status-bar message before view building fails.
pub const VIEW_MESSAGE_BYTES_MAX: u32 = STATUS_INPUT_BYTES_MAX;

const PANE_STATUS_OFF: u32 = 0;
const PANE_STATUS_TOP: u32 = 1;
const PANE_STATUS_BOTTOM: u32 = 2;
const PANE_STATUS_TOP_FLOATING: u32 = 3;
const PANE_STATUS_BOTTOM_FLOATING: u32 = 4;
pub(crate) const PANE_SCROLLBARS_OFF: u32 = 0;
const PANE_SCROLLBARS_MODAL: u32 = 1;
pub(crate) const PANE_SCROLLBARS_ALWAYS: u32 = 2;
const PANE_SCROLLBARS_AUTOHIDE: u32 = 3;
pub(crate) const PANE_SCROLLBARS_LEFT: u32 = 1;
const DEFAULT_SCROLLBAR_STYLE: &[u8] = b"bg=themedarkgrey,fg=themelightgrey,width=1,pad=0";
const MOUSE_WINDOW_LINKS_MAX: usize = multiplexer_input::STATUS_WINDOWS_MAX as usize;
const MOUSE_SESSIONS_MAX: usize = multiplexer_input::STATUS_SESSIONS_MAX as usize;
const MOUSE_PANES_MAX: usize = multiplexer_input::STATUS_PANES_MAX as usize;
const THEME_COLOUR_COUNT: usize = 10;

const THEME_DARK_OPTIONS: [&[u8]; THEME_COLOUR_COUNT] = [
    b"dark-theme-black",
    b"dark-theme-white",
    b"dark-theme-light-grey",
    b"dark-theme-dark-grey",
    b"dark-theme-green",
    b"dark-theme-yellow",
    b"dark-theme-red",
    b"dark-theme-blue",
    b"dark-theme-cyan",
    b"dark-theme-magenta",
];

const THEME_LIGHT_OPTIONS: [&[u8]; THEME_COLOUR_COUNT] = [
    b"light-theme-black",
    b"light-theme-white",
    b"light-theme-light-grey",
    b"light-theme-dark-grey",
    b"light-theme-green",
    b"light-theme-yellow",
    b"light-theme-red",
    b"light-theme-blue",
    b"light-theme-cyan",
    b"light-theme-magenta",
];

const THEME_TERMINAL_COLOURS: [i32; THEME_COLOUR_COUNT] = [0, 7, 7, 0, 2, 3, 1, 4, 6, 5];

pub(crate) const STATUS_EXPAND_FLAGS: Flags = Flags {
    time: true,
    no_jobs: false,
    status: true,
    no_cycle: false,
    force: false,
};

pub(crate) const NO_JOBS_FLAGS: Flags = Flags {
    time: false,
    no_jobs: true,
    status: false,
    no_cycle: false,
    force: false,
};

const NO_JOBS_STATUS_FLAGS: Flags = Flags {
    time: true,
    no_jobs: true,
    status: true,
    no_cycle: false,
    force: false,
};

const _: () = assert!(VIEW_STATUS_LINES_MAX == 5);
const _: () = assert!(VIEW_PANES_MAX > 0);
const _: () = assert!(VIEW_MESSAGE_BYTES_MAX > 0);

/// Errors returned when building a client view or mode view.
///
/// Whenever a view builder returns an error, it clears the output buffer first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientViewError {
    /// No connected client exists with this id.
    ClientNotFound(ClientId),
    /// Window geometry or status-bar layout exceeded view limits.
    View(ViewError),
    /// Formatting a status, border, overlay or mode row failed.
    StatusDraw(StatusDrawError),
    /// Format expansion failed or requested on-demand pane facts.
    ///
    /// On [`ExpandError::NeedFacts`], compute the listed facts from your
    /// terminal grids and call the `*_with_facts` builder with the answers.
    Expand(ExpandError),
    /// Session window-link count exceeded internal hit-testing view limits.
    TooManyWindowLinks { count: u32, max: u32 },
    /// Server session count exceeded internal hit-testing view limits.
    TooManySessions { count: u32, max: u32 },
    /// Server pane count exceeded internal hit-testing view limits.
    TooManyTrackedPanes { count: u32, max: u32 },
    /// Active status-bar message exceeded [`VIEW_MESSAGE_BYTES_MAX`].
    MessageTooLong { len: u32, max: u32 },
}

impl fmt::Display for ClientViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClientNotFound(client) => write!(f, "can't find client: {client}"),
            Self::View(err) => err.fmt(f),
            Self::StatusDraw(err) => err.fmt(f),
            Self::Expand(err) => err.fmt(f),
            Self::TooManyWindowLinks { count, max } => {
                write!(f, "window link count {count} exceeds maximum {max}")
            }
            Self::TooManySessions { count, max } => {
                write!(f, "session count {count} exceeds maximum {max}")
            }
            Self::TooManyTrackedPanes { count, max } => {
                write!(f, "pane count {count} exceeds maximum {max}")
            }
            Self::MessageTooLong { len, max } => {
                write!(f, "message length {len} exceeds maximum {max}")
            }
        }
    }
}

impl Error for ClientViewError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::View(err) => Some(err),
            Self::StatusDraw(err) => Some(err),
            Self::Expand(err) => Some(err),
            Self::ClientNotFound(_)
            | Self::TooManyWindowLinks { .. }
            | Self::TooManySessions { .. }
            | Self::TooManyTrackedPanes { .. }
            | Self::MessageTooLong { .. } => None,
        }
    }
}

impl From<ViewError> for ClientViewError {
    fn from(err: ViewError) -> Self {
        Self::View(err)
    }
}

impl From<StatusDrawError> for ClientViewError {
    fn from(err: StatusDrawError) -> Self {
        Self::StatusDraw(err)
    }
}

impl From<ExpandError> for ClientViewError {
    fn from(err: ExpandError) -> Self {
        Self::Expand(err)
    }
}

/// Single display cell used to fill empty or outside areas of a window view.
///
/// Built from the `fill-character` window option merged onto
/// `pane-border-style` with theme colours resolved. Paint
/// [`ClientViewBuffer::inside_fill`] for [`RunKind::Empty`] runs and
/// [`ClientViewBuffer::outside_fill`] for [`RunKind::Outside`] runs.
///
/// ```
/// use multiplexer_engine::{Attributes, FillCell};
///
/// assert_eq!(FillCell::DEFAULT.bytes(), b"~");
/// assert!(FillCell::DEFAULT.style.attrs.contains(Attributes::CHARSET));
/// ```
///
/// [`RunKind::Empty`]: crate::RunKind::Empty
/// [`RunKind::Outside`]: crate::RunKind::Outside
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FillCell {
    /// Fixed byte storage for the cell glyph; only `&bytes[..len]` is valid.
    pub bytes: [u8; CELL_BYTES_MAX],
    /// Number of valid bytes in `bytes`, at most [`CELL_BYTES_MAX`].
    pub len: u8,
    pub style: CellStyle,
}

impl FillCell {
    /// Default fill cell: ACS `~` (`Attributes::CHARSET`), matching tmux.
    pub const DEFAULT: Self = Self::from_ascii(
        b'~',
        CellStyle {
            fg: Colour::DEFAULT,
            bg: Colour::DEFAULT,
            us: Colour::DEFAULT,
            attrs: Attributes::CHARSET,
        },
    );

    const fn from_ascii(byte: u8, style: CellStyle) -> Self {
        let mut bytes = [0u8; CELL_BYTES_MAX];
        bytes[0] = byte;
        Self {
            bytes,
            len: 1,
            style,
        }
    }

    /// Returns the valid glyph bytes (`&self.bytes[..usize::from(self.len)]`).
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

impl Default for FillCell {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Border line style for menus and popups.
///
/// Matches tmux's `menu-border-lines` and `popup-border-lines` options, and
/// the `-b` flag of `display-menu` and `display-popup`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MenuBorderLines {
    /// Single-line box drawing (`single`), the default.
    #[default]
    Single,
    /// Double-line box drawing (`double`).
    Double,
    /// Heavy box drawing (`heavy`).
    Heavy,
    /// Plain ASCII `-`, `|` and `+` border (`simple`).
    Simple,
    /// Single-line box drawing with rounded corners (`rounded`).
    Rounded,
    /// Blank one-cell space border (`padded`).
    Padded,
    /// No border (`none`); popup interiors take the full outer rectangle.
    None,
}

impl MenuBorderLines {
    /// Converts a tmux option choice index (`0..=6`) to a border style.
    ///
    /// Unknown choice numbers fall back to [`Self::Single`].
    ///
    /// ```
    /// use multiplexer_engine::MenuBorderLines;
    ///
    /// assert_eq!(MenuBorderLines::from_choice(0), MenuBorderLines::Single);
    /// assert_eq!(MenuBorderLines::from_choice(4), MenuBorderLines::Rounded);
    /// assert_eq!(MenuBorderLines::from_choice(6), MenuBorderLines::None);
    /// assert_eq!(MenuBorderLines::from_choice(99), MenuBorderLines::Single);
    /// ```
    pub const fn from_choice(choice: u32) -> Self {
        match choice {
            1 => Self::Double,
            2 => Self::Heavy,
            3 => Self::Simple,
            4 => Self::Rounded,
            5 => Self::Padded,
            6 => Self::None,
            _ => Self::Single,
        }
    }

    /// Parses a lowercase tmux border-lines name (`b"single"`..`b"none"`).
    ///
    /// ```
    /// use multiplexer_engine::MenuBorderLines;
    ///
    /// assert_eq!(
    ///     MenuBorderLines::parse(b"rounded"),
    ///     Some(MenuBorderLines::Rounded),
    /// );
    /// assert_eq!(
    ///     MenuBorderLines::parse(b"none"),
    ///     Some(MenuBorderLines::None),
    /// );
    /// assert_eq!(MenuBorderLines::parse(b"bogus"), None);
    /// ```
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        match bytes {
            b"single" => Some(Self::Single),
            b"double" => Some(Self::Double),
            b"heavy" => Some(Self::Heavy),
            b"simple" => Some(Self::Simple),
            b"rounded" => Some(Self::Rounded),
            b"padded" => Some(Self::Padded),
            b"none" => Some(Self::None),
            _ => None,
        }
    }
}

/// One row inside a [`MenuOverlay`], formatted to `menu.width - 4` cells.
#[derive(Clone, Debug)]
pub struct MenuOverlayRow {
    /// Whether this row is a horizontal divider; `draw()` is empty when `true`.
    pub is_separator: bool,
    /// Whether the item is disabled (leading `'-'` stripped, drawn dimmed).
    pub is_disabled: bool,
    pub is_selected: bool,
    /// Fill style for padding cells around the row text (`border_style` for
    /// separators, `selected_style` when selected, otherwise menu `style`).
    pub style: CellStyle,
    draw: StatusDrawBuffer,
}

impl MenuOverlayRow {
    fn empty() -> Self {
        Self {
            is_separator: false,
            is_disabled: false,
            is_selected: false,
            style: CellStyle::DEFAULT,
            draw: StatusDrawBuffer::new(),
        }
    }

    /// Returns the styled cell buffer for the row text (`width - 4` cells).
    pub const fn draw(&self) -> &StatusDrawBuffer {
        &self.draw
    }

    /// Iterates over the styled spans of [`Self::draw`].
    pub fn spans(&self) -> StatusSpanViews<'_> {
        self.draw.span_views()
    }
}

/// Open window menu to paint on top of the window area.
///
/// Menus belong to a window, so every client showing that window sees the same
/// overlay in [`ClientViewBuffer::menu`]. `x` and `y` are 0-based **window**
/// coordinates, not client screen coordinates.
///
/// The outer box is `width` by `height` cells, where `width` equals the inner
/// text width plus 4 (two border columns and one padding space on each side)
/// and `height` equals `rows().len() + 2` (top and bottom border rows). Paint
/// the border using `border_lines` and `border_style`, place [`Self::title`]
/// on the top border, and paint row `i` at `(x + 2, y + 1 + i)` with the
/// left and right padding cells filled using `row.style`.
#[derive(Clone, Debug)]
pub struct MenuOverlay {
    /// 0-based window column of the top-left border cell.
    pub x: u32,
    /// 0-based window row of the top-left border cell.
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub border_lines: MenuBorderLines,
    /// Default interior style from `menu-style` plus any `-s` override.
    pub style: CellStyle,
    /// Highlighted row style from `menu-selected-style` plus `-H` override.
    pub selected_style: CellStyle,
    /// Border and title base style from `menu-border-style` plus `-S`.
    pub border_style: CellStyle,
    /// 0-based index into [`Self::rows`] of the highlighted item, if any.
    pub selected: Option<u32>,
    title: StatusDrawBuffer,
    rows: Vec<MenuOverlayRow>,
    row_count: usize,
}

impl MenuOverlay {
    fn new() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            border_lines: MenuBorderLines::Single,
            style: CellStyle::DEFAULT,
            selected_style: CellStyle::DEFAULT,
            border_style: CellStyle::DEFAULT,
            selected: None,
            title: StatusDrawBuffer::new(),
            rows: Vec::new(),
            row_count: 0,
        }
    }

    fn clear(&mut self) {
        self.x = 0;
        self.y = 0;
        self.width = 0;
        self.height = 0;
        self.border_lines = MenuBorderLines::Single;
        self.style = CellStyle::DEFAULT;
        self.selected_style = CellStyle::DEFAULT;
        self.border_style = CellStyle::DEFAULT;
        self.selected = None;
        self.title.clear();
        self.row_count = 0;
    }

    /// Returns the styled title formatted for the top border (`width - 4`).
    pub const fn title(&self) -> &StatusDrawBuffer {
        &self.title
    }

    /// Returns the menu rows in top-to-bottom order.
    pub fn rows(&self) -> &[MenuOverlayRow] {
        &self.rows[..self.row_count]
    }
}

/// Open client popup frame to paint over the client screen.
///
/// Unlike [`MenuOverlay`], `x` and `y` are 0-based **client screen**
/// coordinates. Paint the border with `border_lines`, `border_style` and
/// [`Self::title`], then paint the host-owned popup terminal's grid inside:
///
/// - When `border_lines` is [`MenuBorderLines::None`], the interior is the
///   full rectangle `(x, y, width, height)`.
/// - Otherwise the border takes one cell on every edge and the interior is
///   `(x + 1, y + 1, width - 2, height - 2)`.
///
/// Both `style` and `border_style` have [`Attributes::NONE`]; only colours
/// apply, matching tmux.
#[derive(Clone, Debug)]
pub struct PopupOverlay {
    /// 0-based client screen column of the top-left corner.
    pub x: u32,
    /// 0-based client screen row of the top-left corner.
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub border_lines: MenuBorderLines,
    /// Interior colour style from `popup-style` plus any `-s` override.
    pub style: CellStyle,
    /// Border and title colour style from `popup-border-style` plus `-S`.
    pub border_style: CellStyle,
    title: StatusDrawBuffer,
}

impl PopupOverlay {
    fn new() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            border_lines: MenuBorderLines::Single,
            style: CellStyle::DEFAULT,
            border_style: CellStyle::DEFAULT,
            title: StatusDrawBuffer::new(),
        }
    }

    fn clear(&mut self) {
        self.x = 0;
        self.y = 0;
        self.width = 0;
        self.height = 0;
        self.border_lines = MenuBorderLines::Single;
        self.style = CellStyle::DEFAULT;
        self.border_style = CellStyle::DEFAULT;
        self.title.clear();
    }

    /// Returns the styled title formatted for the top border (`width - 4`).
    ///
    /// Empty when `border_lines` is [`MenuBorderLines::None`] or when `width`
    /// or `height` is 2 cells or less.
    pub const fn title(&self) -> &StatusDrawBuffer {
        &self.title
    }
}

/// Geometry, stacking order, styles and active mode of one visible pane.
///
/// Returned by [`ClientViewBuffer::panes`]. Coordinates are in **window**
/// space (clipped through [`ClientViewBuffer::viewport`] and placed at
/// `status_bar().window_row` on screen).
///
/// Use `signed_x` and `signed_y` when mapping a floating pane's terminal grid
/// cells: a floating pane moved past the top or left edge of the window has
/// negative signed coordinates while `rect.x` and `rect.y` clamp to `0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewPane {
    pub pane: PaneId,
    /// Pane index in the window, starting from `pane-base-index`.
    pub index: u32,
    /// Effective pane interior rectangle in window coordinates (origins >= 0).
    pub rect: Rect,
    /// Signed window column of the pane interior (may be negative if floating).
    pub signed_x: i32,
    /// Signed window row of the pane interior (may be negative if floating).
    pub signed_y: i32,
    /// 0-based stacking rank where `0` is frontmost.
    ///
    /// Floating panes occupy the lowest ranks in front-to-back order; tiled
    /// panes follow behind them.
    pub z_order: u32,
    pub active: bool,
    pub marked: bool,
    pub floating: bool,
    pub border_lines: PaneBorderLines,
    pub border_status: PaneBorderStatus,
    pub border_style: CellStyle,
    pub active_border_style: CellStyle,
    /// Resolved `pane-scrollbars-style`, or `CellStyle::DEFAULT` if hidden.
    pub scrollbar_style: CellStyle,
    /// Topmost interactive mode on the pane's stack, if any.
    pub mode: Option<PaneModeKind>,
}

/// Styled border-status line for one pane (`pane-border-status`).
///
/// Each entry in [`ClientViewBuffer::pane_status_lines`] pairs with a
/// [`PaneStatusLine`] from [`ClientViewBuffer::window_view`]. Paint only
/// [`SpanKind::Drawn`] spans on top of the border underlay; leave
/// [`SpanKind::Background`] spans transparent so underlying border glyphs stay
/// visible.
///
/// [`SpanKind::Drawn`]: crate::SpanKind::Drawn
/// [`SpanKind::Background`]: crate::SpanKind::Background
#[derive(Clone, Debug)]
pub struct PaneStatusView {
    pub pane: PaneId,
    pub line: PaneStatusLine,
    pub is_active: bool,
    buffer: StatusDrawBuffer,
}

impl PaneStatusView {
    fn new(pane: PaneId, line: PaneStatusLine, is_active: bool) -> Self {
        Self {
            pane,
            line,
            is_active,
            buffer: StatusDrawBuffer::new(),
        }
    }

    /// Returns the styled cell buffer sized to `self.line.total_width`.
    pub const fn draw(&self) -> &StatusDrawBuffer {
        &self.buffer
    }

    /// Iterates over the styled spans of [`Self::draw`].
    pub fn spans(&self) -> StatusSpanViews<'_> {
        self.buffer.span_views()
    }

    /// Returns clickable `#[range=...]` regions on this pane status line.
    pub fn ranges(&self) -> &[ClickableRange] {
        self.buffer.ranges()
    }
}

/// Active status-bar message or client prompt overriding one screen row.
///
/// When not [`Self::None`], paint [`ClientViewBuffer::override_draw`] on
/// 0-based client screen row `row`, starting at screen column `area_x` for
/// `area_width` cells, with base style `style`. When the status bar is hidden,
/// `row` is `0` for [`StatusPosition::Top`] or `client_height - 1` for
/// [`StatusPosition::Bottom`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusBarOverride {
    /// No override is active; paint [`ClientViewBuffer::status_lines`].
    #[default]
    None,
    /// A status message (`display-message` or command error) is displayed.
    Message {
        row: u32,
        area_x: u32,
        area_width: u32,
        style: CellStyle,
    },
    /// A client prompt is active; place the cursor at `override_cursor_x()`.
    Prompt {
        row: u32,
        area_x: u32,
        area_width: u32,
        style: CellStyle,
    },
}

/// Summary of an active `display-panes` overlay inside [`ViewOverlays`].
///
/// Read [`ClientViewBuffer::display_panes`] ([`DisplayPanesView`]) for the
/// scaled pane rectangles, colours and formatted labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayPanesOverlay {
    /// Host pane running [`PaneModeKind::DisplayPanes`].
    pub pane: PaneId,
    /// Window whose panes are numbered.
    pub source_window: WindowId,
    pub pane_count: u32,
    /// Starting pane number from `pane-base-index`.
    pub base_index: u32,
}

/// One numbered pane entry inside a [`DisplayPanesView`].
#[derive(Clone, Debug)]
pub struct DisplayPaneEntry {
    pub pane: PaneId,
    /// Displayed pane number (`base_index + position`).
    pub number: u32,
    /// Shortcut key: `b'0'..=b'9'` for `0..=9`, `b'a'..=b'y'` for `10..=34`,
    /// or `None` for `35` and above.
    pub key: Option<u8>,
    /// Rectangle in 0-based host-pane coordinates, scaled if needed.
    pub rect: Rect,
    pub active: bool,
    pub floating: bool,
    /// Resolved `display-panes-active-colour` or `display-panes-colour`.
    pub colour: Colour,
    /// `CellStyle` with `colour` as foreground and default background.
    pub style: CellStyle,
    has_format: bool,
    format_draw: StatusDrawBuffer,
}

impl DisplayPaneEntry {
    fn empty() -> Self {
        Self {
            pane: PaneId::new(0),
            number: 0,
            key: None,
            rect: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            active: false,
            floating: false,
            colour: Colour::DEFAULT,
            style: CellStyle::DEFAULT,
            has_format: false,
            format_draw: StatusDrawBuffer::new(),
        }
    }

    /// Returns `true` when `display-panes-format` expanded to a label.
    pub const fn has_format(&self) -> bool {
        self.has_format
    }

    /// Returns the styled `display-panes-format` label fitted to `rect.width`.
    pub const fn format_draw(&self) -> &StatusDrawBuffer {
        &self.format_draw
    }

    /// Iterates over the styled spans of [`Self::format_draw`].
    pub fn format_spans(&self) -> StatusSpanViews<'_> {
        self.format_draw.span_views()
    }
}

/// Full `display-panes` overlay built into [`ClientViewBuffer::display_panes`].
///
/// `width` and `height` are the host pane's dimensions; each entry's `rect` in
/// [`Self::entries`] is scaled into that space when `source_window` is larger.
#[derive(Clone, Debug)]
pub struct DisplayPanesView {
    /// Host pane running [`PaneModeKind::DisplayPanes`].
    pub pane: PaneId,
    /// Window whose panes are numbered.
    pub source_window: WindowId,
    pub pane_count: u32,
    /// Starting pane number from `pane-base-index`.
    pub base_index: u32,
    pub width: u32,
    pub height: u32,
    /// Resolved `display-panes-border-style`.
    pub border_style: CellStyle,
    /// Default inactive pane colour from `display-panes-colour`.
    pub colour: Colour,
    /// Default active pane colour from `display-panes-active-colour`.
    pub active_colour: Colour,
    entries: Vec<DisplayPaneEntry>,
    entry_count: usize,
}

impl DisplayPanesView {
    fn new() -> Self {
        Self {
            pane: PaneId::new(0),
            source_window: WindowId::new(0),
            pane_count: 0,
            base_index: 0,
            width: 0,
            height: 0,
            border_style: CellStyle::DEFAULT,
            colour: Colour::DEFAULT,
            active_colour: Colour::DEFAULT,
            entries: Vec::new(),
            entry_count: 0,
        }
    }

    fn clear(&mut self) {
        self.pane = PaneId::new(0);
        self.source_window = WindowId::new(0);
        self.pane_count = 0;
        self.base_index = 0;
        self.width = 0;
        self.height = 0;
        self.border_style = CellStyle::DEFAULT;
        self.colour = Colour::DEFAULT;
        self.active_colour = Colour::DEFAULT;
        self.entry_count = 0;
    }

    /// Returns the pane entries in back-to-front paint order.
    ///
    /// Tiled panes come first in window order, followed by floating panes from
    /// back to front.
    pub fn entries(&self) -> &[DisplayPaneEntry] {
        &self.entries[..self.entry_count]
    }
}

/// Summary of which overlays are active on a [`ClientViewBuffer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewOverlays {
    /// `Some(client)` when the current window has an open [`MenuOverlay`].
    pub menu_client: Option<ClientId>,
    /// `Some(client)` when this client has an open [`PopupOverlay`].
    pub popup_client: Option<ClientId>,
    /// Present when a visible pane is in [`PaneModeKind::DisplayPanes`].
    pub display_panes: Option<DisplayPanesOverlay>,
}

/// Reusable draw buffer holding one full frame for a client.
///
/// Populate it with [`Engine::build_client_view_with_output`][with_out] (or
/// [`Engine::build_client_view_with_output_and_facts`][with_out_facts] when a
/// format needs on-demand pane facts) so `#(...)` format jobs and `#{A:...}`
/// animation timers run. Use read-only
/// [`Engine::build_client_view`][readonly] or
/// [`Engine::build_client_view_with_facts`][readonly_facts] when you do not
/// want to launch jobs or arm timers.
///
/// [with_out]: crate::Engine::build_client_view_with_output
/// [with_out_facts]: crate::Engine::build_client_view_with_output_and_facts
/// [readonly]: crate::Engine::build_client_view
/// [readonly_facts]: crate::Engine::build_client_view_with_facts
///
/// Reuse one buffer across frames: warm rebuilds perform zero heap
/// allocations. If a build returns an error, the engine clears the buffer
/// before returning.
///
/// Paint a frame in four layers:
///
/// 1. Window area at `status_bar().window_row`: walk `window_view().runs()`
///    for pane interiors (from your terminal grids, or mode views when
///    [`ViewPane::mode`] is `Some`), borders, scrollbars, [`Self::inside_fill`]
///    and [`Self::outside_fill`], then paint [`Self::pane_status_lines`].
/// 2. Status bar: paint [`Self::status_lines`] starting at
///    `status_bar().status_row` when `Some`.
/// 3. Status override: when [`Self::status_override`] is not
///    [`StatusBarOverride::None`], paint [`Self::override_draw`] at
///    `(area_x, row)` and place the cursor at [`Self::override_cursor_x`] for
///    prompts.
/// 4. Overlays: paint [`Self::display_panes`], [`Self::menu`] (in window
///    coordinates) and [`Self::popup`] (in client screen coordinates, with
///    your popup terminal inside).
///
/// # Example
///
/// ```
/// use multiplexer_engine::{ClientViewBuffer, StatusBarOverride};
/// # use multiplexer_engine::{
/// #     Caller, ClientKind, ClientPeer, CompletionOutcome, Engine,
/// #     EngineStartup, Input, Output, ReplyKind, RequestKind,
/// #     TerminalFeatures,
/// # };
/// # use multiplexer_state::Limits;
/// #
/// # let limits = Limits {
/// #     sessions: 4, windows: 4, links: 4, panes: 4,
/// #     panes_per_window: 4, queue_depth: 16,
/// # };
/// # let startup = EngineStartup {
/// #     time_zone: Some(b"UTC".to_vec()),
/// #     ..EngineStartup::default()
/// # };
/// # let mut engine = Engine::try_new_with_startup(limits, &startup)?;
/// # let mut out = Output::new();
/// # let now_ms = 1_700_000_000_000u64;
/// # engine.submit(now_ms, Input::Command {
/// #     client: None, caller: Caller::empty(),
/// #     arguments: &[b"new-session", b"-d", b"-s", b"s", b"-x", b"80",
/// #                  b"-y", b"24", b"sh"],
/// # }, &mut out);
/// # let req = out.requests().iter()
/// #     .find(|r| matches!(r.kind, RequestKind::StartPane { .. }))
/// #     .unwrap().id;
/// # out.clear();
/// # engine.submit(now_ms, Input::Completion {
/// #     request: req, outcome: CompletionOutcome::Started { pid: 100 },
/// # }, &mut out);
/// # let session = engine.state().session_by_name(b"s").unwrap();
/// # out.clear();
/// # engine.submit(now_ms, Input::ClientConnected {
/// #     name: b"/dev/pts/0", tty: b"/dev/pts/0", kind: ClientKind::Terminal,
/// #     session: Some(session), width: 80, height: 24,
/// #     features: TerminalFeatures::UTF8, peer: ClientPeer::ServerOwner,
/// # }, &mut out);
/// # let client = match out.replies()[0].kind {
/// #     ReplyKind::ClientConnected { client } => client,
/// #     _ => unreachable!(),
/// # };
///
/// let mut view = ClientViewBuffer::new();
/// engine.build_client_view(client, now_ms, &mut view)?;
///
/// assert_eq!(view.client_width(), 80);
/// assert_eq!(view.client_height(), 24);
/// assert_eq!(view.panes().len(), 1);
/// assert_eq!(view.status_bar().status_row, Some(23));
/// assert_eq!(view.status_lines().len(), 1);
/// assert_eq!(view.status_override(), StatusBarOverride::None);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct ClientViewBuffer {
    client: ClientId,
    client_width: u32,
    client_height: u32,
    session: Option<SessionId>,
    window_index: Option<u32>,
    window: Option<WindowId>,
    window_width: u32,
    window_height: u32,
    viewport: Rect,
    status_bar: StatusBarLayout,
    status_position: StatusPosition,
    status_style: CellStyle,
    border_options: WindowViewOptions,
    border_style: CellStyle,
    active_border_style: CellStyle,
    inside_fill: FillCell,
    outside_fill: FillCell,
    active_pane: Option<PaneId>,
    marked_pane: Option<PaneId>,
    status_override: StatusBarOverride,
    override_cursor_x: Option<u32>,
    overlays: ViewOverlays,
    has_menu: bool,
    menu: MenuOverlay,
    has_popup: bool,
    popup: PopupOverlay,
    has_display_panes: bool,
    display_panes: DisplayPanesView,
    window_view: WindowViewBuffer,
    panes: Vec<ViewPane>,
    status_lines: [StatusDrawBuffer; VIEW_STATUS_LINES_MAX as usize],
    status_line_count: u32,
    pane_status_draws: Vec<PaneStatusView>,
    pane_status_count: usize,
    override_draw: StatusDrawBuffer,
    override_text: Vec<u8>,
    pane_ids_scratch: Vec<PaneId>,
    z_rank_scratch: Vec<(u32, u32, usize)>,
    scene_panes_scratch: Vec<ScenePane>,
    pane_sb_scratch: Vec<Option<SceneScrollbar>>,
    expand_scratch: Vec<u8>,
    theme_scratch: Vec<u8>,
    fill_draw_scratch: StatusDrawBuffer,
    prompt_label_scratch: Vec<u8>,
    prompt_input_scratch: Vec<u8>,
    prompt_flags_scratch: Vec<u8>,
    prompt_text_scratch: Vec<u8>,
    missing_facts: Vec<PaneFactQuery>,
}

impl Default for ClientViewBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientViewBuffer {
    pub fn new() -> Self {
        Self {
            client: ClientId::new(0),
            client_width: 0,
            client_height: 0,
            session: None,
            window_index: None,
            window: None,
            window_width: 0,
            window_height: 0,
            viewport: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            status_bar: StatusBarLayout {
                status_row: None,
                status_lines: 0,
                window_row: 0,
                window_height: 0,
            },
            status_position: StatusPosition::Bottom,
            status_style: CellStyle::DEFAULT,
            border_options: WindowViewOptions::default(),
            border_style: CellStyle::DEFAULT,
            active_border_style: CellStyle::DEFAULT,
            inside_fill: FillCell::DEFAULT,
            outside_fill: FillCell::DEFAULT,
            active_pane: None,
            marked_pane: None,
            status_override: StatusBarOverride::None,
            override_cursor_x: None,
            overlays: ViewOverlays::default(),
            has_menu: false,
            menu: MenuOverlay::new(),
            has_popup: false,
            popup: PopupOverlay::new(),
            has_display_panes: false,
            display_panes: DisplayPanesView::new(),
            window_view: WindowViewBuffer::new(),
            panes: Vec::new(),
            status_lines: std::array::from_fn(|_| StatusDrawBuffer::new()),
            status_line_count: 0,
            pane_status_draws: Vec::new(),
            pane_status_count: 0,
            override_draw: StatusDrawBuffer::new(),
            override_text: Vec::new(),
            pane_ids_scratch: Vec::new(),
            z_rank_scratch: Vec::new(),
            scene_panes_scratch: Vec::new(),
            pane_sb_scratch: Vec::new(),
            expand_scratch: Vec::new(),
            theme_scratch: Vec::new(),
            fill_draw_scratch: StatusDrawBuffer::new(),
            prompt_label_scratch: Vec::new(),
            prompt_input_scratch: Vec::new(),
            prompt_flags_scratch: Vec::new(),
            prompt_text_scratch: Vec::new(),
            missing_facts: Vec::new(),
        }
    }

    /// Resets the view to empty while keeping backing allocations for reuse.
    pub fn clear(&mut self) {
        self.client = ClientId::new(0);
        self.client_width = 0;
        self.client_height = 0;
        self.session = None;
        self.window_index = None;
        self.window = None;
        self.window_width = 0;
        self.window_height = 0;
        self.viewport = Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
        self.status_bar = StatusBarLayout {
            status_row: None,
            status_lines: 0,
            window_row: 0,
            window_height: 0,
        };
        self.status_position = StatusPosition::Bottom;
        self.status_style = CellStyle::DEFAULT;
        self.border_options = WindowViewOptions::default();
        self.border_style = CellStyle::DEFAULT;
        self.active_border_style = CellStyle::DEFAULT;
        self.inside_fill = FillCell::DEFAULT;
        self.outside_fill = FillCell::DEFAULT;
        self.active_pane = None;
        self.marked_pane = None;
        self.status_override = StatusBarOverride::None;
        self.override_cursor_x = None;
        self.overlays = ViewOverlays::default();
        self.has_menu = false;
        self.menu.clear();
        self.has_popup = false;
        self.popup.clear();
        self.has_display_panes = false;
        self.display_panes.clear();
        self.window_view.clear();
        self.panes.clear();
        for line in &mut self.status_lines {
            line.clear();
        }
        self.status_line_count = 0;
        self.pane_status_count = 0;
        self.override_draw.clear();
        self.override_text.clear();
        self.missing_facts.clear();
    }

    pub const fn client(&self) -> ClientId {
        self.client
    }

    pub const fn client_width(&self) -> u32 {
        self.client_width
    }

    pub const fn client_height(&self) -> u32 {
        self.client_height
    }

    pub const fn session(&self) -> Option<SessionId> {
        self.session
    }

    pub const fn window_index(&self) -> Option<u32> {
        self.window_index
    }

    pub const fn window(&self) -> Option<WindowId> {
        self.window
    }

    pub const fn window_width(&self) -> u32 {
        self.window_width
    }

    pub const fn window_height(&self) -> u32 {
        self.window_height
    }

    /// Returns the window-coordinate rectangle visible in the window area.
    pub const fn viewport(&self) -> Rect {
        self.viewport
    }

    /// Returns the screen row placement and heights of the status and window
    /// areas.
    pub const fn status_bar(&self) -> &StatusBarLayout {
        &self.status_bar
    }

    pub const fn status_position(&self) -> StatusPosition {
        self.status_position
    }

    pub const fn status_style(&self) -> CellStyle {
        self.status_style
    }

    pub const fn border_options(&self) -> WindowViewOptions {
        self.border_options
    }

    pub const fn border_style(&self) -> CellStyle {
        self.border_style
    }

    pub const fn active_border_style(&self) -> CellStyle {
        self.active_border_style
    }

    /// Returns the fill cell for [`RunKind::Empty`] gaps inside the window.
    ///
    /// [`RunKind::Empty`]: crate::RunKind::Empty
    pub const fn inside_fill(&self) -> FillCell {
        self.inside_fill
    }

    /// Returns the fill cell for [`RunKind::Outside`] area past window bounds.
    ///
    /// [`RunKind::Outside`]: crate::RunKind::Outside
    pub const fn outside_fill(&self) -> FillCell {
        self.outside_fill
    }

    pub const fn active_pane(&self) -> Option<PaneId> {
        self.active_pane
    }

    pub const fn marked_pane(&self) -> Option<PaneId> {
        self.marked_pane
    }

    /// Returns scanline runs of panes, borders, scrollbars and fill cells
    /// clipped to [`Self::viewport`].
    pub const fn window_view(&self) -> &WindowViewBuffer {
        &self.window_view
    }

    /// Returns visible panes in the current window with geometry and styles.
    pub fn panes(&self) -> &[ViewPane] {
        &self.panes
    }

    /// Returns the styled status-bar rows (at most [`VIEW_STATUS_LINES_MAX`]).
    ///
    /// Replays a frozen snapshot while a status override is active if one was
    /// captured.
    pub fn status_lines(&self) -> &[StatusDrawBuffer] {
        &self.status_lines[..self.status_line_count as usize]
    }

    /// Returns styled border-title rows for panes with `pane-border-status`.
    pub fn pane_status_lines(&self) -> &[PaneStatusView] {
        &self.pane_status_draws[..self.pane_status_count]
    }

    /// Returns the active status message or prompt override, if any.
    pub const fn status_override(&self) -> StatusBarOverride {
        self.status_override
    }

    /// Returns the 0-based client screen column of the prompt cursor, or `None`
    /// when no prompt override is active.
    pub const fn override_cursor_x(&self) -> Option<u32> {
        self.override_cursor_x
    }

    /// Returns the styled cells of the active override (empty when none).
    pub const fn override_draw(&self) -> &StatusDrawBuffer {
        &self.override_draw
    }

    /// Returns the raw message or rendered plain prompt text of the override.
    pub fn override_text(&self) -> &[u8] {
        &self.override_text
    }

    /// Returns a lightweight summary of which overlays are active.
    pub const fn overlays(&self) -> ViewOverlays {
        self.overlays
    }

    /// Returns the open window menu overlay, if any.
    pub fn menu(&self) -> Option<&MenuOverlay> {
        self.has_menu.then_some(&self.menu)
    }

    /// Returns the open client popup overlay, if any.
    pub fn popup(&self) -> Option<&PopupOverlay> {
        self.has_popup.then_some(&self.popup)
    }

    /// Returns the active `display-panes` overlay, if any.
    pub fn display_panes(&self) -> Option<&DisplayPanesView> {
        self.has_display_panes.then_some(&self.display_panes)
    }
}

pub(crate) struct ThemePalette<'a> {
    client: Option<ClientId>,
    theme_mode: u32,
    resolved_theme: Option<ClientTheme>,
    facts: &'a [PaneFactAnswer<'a>],
    job_mode: ExpandJobMode,
    cache: [Option<Colour>; THEME_COLOUR_COUNT],
}

impl<'a> ThemePalette<'a> {
    pub(crate) fn new(
        stores: &Stores,
        client: ClientId,
        facts: &'a [PaneFactAnswer<'a>],
        job_mode: ExpandJobMode,
    ) -> Self {
        let theme_mode = read_choice(&stores.options, OptNode::Server, b"theme", 0);
        let client_theme = stores.client_store.get(client).and_then(|cs| cs.theme);
        let resolved_theme = match theme_mode {
            2 => Some(ClientTheme::Light),
            3 => Some(ClientTheme::Dark),
            _ => client_theme,
        };
        Self {
            client: Some(client),
            theme_mode,
            resolved_theme,
            facts,
            job_mode,
            cache: [None; THEME_COLOUR_COUNT],
        }
    }

    pub(crate) fn for_window(
        stores: &Stores,
        window: WindowId,
        facts: &'a [PaneFactAnswer<'a>],
        job_mode: ExpandJobMode,
    ) -> Self {
        let theme_mode = read_choice(&stores.options, OptNode::Server, b"theme", 0);
        let mut attached_client = None;
        let mut attached_theme = None;
        for meta in &stores.clients {
            if let Some(sid) = stores.state.client(meta.id).and_then(|c| c.session)
                && let Some(sess) = stores.state.session(sid)
                && stores
                    .state
                    .window_link(sid, sess.current_window_index)
                    .is_some_and(|link| link.window == window)
            {
                attached_client = Some(meta.id);
                if let Some(t) = stores.client_store.get(meta.id).and_then(|cs| cs.theme) {
                    attached_theme = Some(t);
                    break;
                }
            }
        }
        let resolved_theme = match theme_mode {
            2 => Some(ClientTheme::Light),
            3 => Some(ClientTheme::Dark),
            _ => attached_theme,
        };
        Self {
            client: attached_client,
            theme_mode,
            resolved_theme,
            facts,
            job_mode,
            cache: [None; THEME_COLOUR_COUNT],
        }
    }

    pub(crate) const fn job_mode(&self) -> ExpandJobMode {
        self.job_mode
    }

    pub(crate) fn resolve(
        &mut self,
        stores: &Stores,
        now_ms: u64,
        colour: Colour,
        scratch: &mut Vec<u8>,
    ) -> Result<Colour, ClientViewError> {
        let bits = u32::from_ne_bytes(colour.raw().to_ne_bytes());
        if (bits & FLAG_THEME) == 0 {
            return Ok(colour);
        }
        let slot = (bits & 0xff) as usize;
        if slot >= THEME_COLOUR_COUNT {
            return Ok(Colour::DEFAULT);
        }
        if let Some(cached) = self.cache[slot] {
            return Ok(cached);
        }
        let resolved = self.resolve_slot(stores, now_ms, slot, scratch)?;
        self.cache[slot] = Some(resolved);
        Ok(resolved)
    }

    fn resolve_slot(
        &self,
        stores: &Stores,
        now_ms: u64,
        slot: usize,
        scratch: &mut Vec<u8>,
    ) -> Result<Colour, ClientViewError> {
        if self.theme_mode == 1 {
            return Ok(Colour::from_raw(THEME_TERMINAL_COLOURS[slot]));
        }
        let opt_name = if self.resolved_theme == Some(ClientTheme::Light) {
            THEME_LIGHT_OPTIONS[slot]
        } else {
            THEME_DARK_OPTIONS[slot]
        };
        let Some(raw) = read_string(&stores.options, OptNode::Server, opt_name) else {
            return Ok(Colour::DEFAULT);
        };
        let target = FormatTarget {
            client: self.client,
            ..FormatTarget::empty()
        };
        expand_into_scratch_with_jobs(
            stores,
            now_ms,
            raw,
            target,
            &[],
            self.facts,
            NO_JOBS_FLAGS,
            ExpandJobSpec::new(
                self.job_mode,
                ExpandJobClient::FromTarget,
                ExpandJobTag::None,
            ),
            scratch,
        )?;
        let Some(parsed) = Colour::parse(scratch) else {
            return Ok(Colour::DEFAULT);
        };
        let bits = u32::from_ne_bytes(parsed.raw().to_ne_bytes());
        if (bits & FLAG_THEME) != 0 {
            return Ok(Colour::DEFAULT);
        }
        Ok(parsed)
    }

    pub(crate) fn resolve_style(
        &mut self,
        stores: &Stores,
        now_ms: u64,
        mut style: CellStyle,
        scratch: &mut Vec<u8>,
    ) -> Result<CellStyle, ClientViewError> {
        style.fg = self.resolve(stores, now_ms, style.fg, scratch)?;
        style.bg = self.resolve(stores, now_ms, style.bg, scratch)?;
        style.us = self.resolve(stores, now_ms, style.us, scratch)?;
        Ok(style)
    }

    pub(crate) fn resolve_draw(
        &mut self,
        stores: &Stores,
        now_ms: u64,
        buf: &mut StatusDrawBuffer,
        scratch: &mut Vec<u8>,
    ) -> Result<(), ClientViewError> {
        buf.try_resolve_theme_colours(|c| self.resolve(stores, now_ms, c, scratch))
    }
}

struct MousePaneRecord {
    z_order: u32,
    view: PaneView,
}

pub(crate) struct MouseViewScratch {
    pane_ids: Vec<PaneId>,
    pane_records: Vec<MousePaneRecord>,
    panes: Vec<PaneView>,
    border_ranges_pool: Vec<ClickableRange>,
    border_draw: StatusDrawBuffer,
    status_draws: [StatusDrawBuffer; VIEW_STATUS_LINES_MAX as usize],
    status_line_count: u32,
    links_scratch: Vec<WindowLinkSnapshot>,
    window_links: Vec<WindowLinkId>,
    sessions_scratch: Vec<SessionId>,
    session_ids: Vec<u32>,
    all_pane_windows_scratch: Vec<(PaneId, WindowId)>,
    all_pane_ids: Vec<u32>,
    expand_scratch: Vec<u8>,
    session_id: u32,
    window_id: u32,
    client_width: u32,
    client_height: u32,
    window_width: u32,
    window_height: u32,
    offset_x: u32,
    offset_y: u32,
    status_bar: StatusBarLayout,
    border_status: PaneBorderStatus,
    scrollbar_position: ScrollbarPosition,
    active_pane: Option<u32>,
}

impl MouseViewScratch {
    pub(crate) fn new() -> Self {
        Self {
            pane_ids: Vec::new(),
            pane_records: Vec::new(),
            panes: Vec::new(),
            border_ranges_pool: Vec::new(),
            border_draw: StatusDrawBuffer::new(),
            status_draws: std::array::from_fn(|_| StatusDrawBuffer::new()),
            status_line_count: 0,
            links_scratch: Vec::new(),
            window_links: Vec::new(),
            sessions_scratch: Vec::new(),
            session_ids: Vec::new(),
            all_pane_windows_scratch: Vec::new(),
            all_pane_ids: Vec::new(),
            expand_scratch: Vec::new(),
            session_id: 0,
            window_id: 0,
            client_width: 0,
            client_height: 0,
            window_width: 0,
            window_height: 0,
            offset_x: 0,
            offset_y: 0,
            status_bar: StatusBarLayout {
                status_row: None,
                status_lines: 0,
                window_row: 0,
                window_height: 0,
            },
            border_status: PaneBorderStatus::Off,
            scrollbar_position: ScrollbarPosition::Right,
            active_pane: None,
        }
    }

    pub(crate) fn with_view<R>(&self, f: impl FnOnce(&MouseView<'_>) -> R) -> R {
        let mut status_slices: [&[ClickableRange]; VIEW_STATUS_LINES_MAX as usize] =
            [&[]; VIEW_STATUS_LINES_MAX as usize];
        for (idx, slot) in status_slices
            .iter_mut()
            .enumerate()
            .take(self.status_line_count as usize)
        {
            *slot = self.status_draws[idx].ranges();
        }
        let status_ranges = &status_slices[..self.status_line_count as usize];
        let view = MouseView {
            session_id: self.session_id,
            window_id: self.window_id,
            client_width: self.client_width,
            client_height: self.client_height,
            window_width: self.window_width,
            window_height: self.window_height,
            offset_x: self.offset_x,
            offset_y: self.offset_y,
            status_bar: self.status_bar.clone(),
            status_ranges,
            border_status: self.border_status,
            scrollbar_position: self.scrollbar_position,
            panes: &self.panes,
            border_ranges: &self.border_ranges_pool,
            active_pane: self.active_pane,
            window_links: &self.window_links,
            session_ids: &self.session_ids,
            all_pane_ids: &self.all_pane_ids,
        };
        f(&view)
    }

    pub(crate) const fn status_bar(&self) -> &StatusBarLayout {
        &self.status_bar
    }

    pub(crate) const fn offset(&self) -> (u32, u32) {
        (self.offset_x, self.offset_y)
    }

    pub(crate) fn pane_ids_mut(&mut self) -> &mut Vec<PaneId> {
        &mut self.pane_ids
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "resets reusable scratch header fields for one mouse event"
    )]
    fn reset_frame(
        &mut self,
        session_id: u32,
        window_id: u32,
        client_width: u32,
        client_height: u32,
        window_width: u32,
        window_height: u32,
        offset_x: u32,
        offset_y: u32,
        status_bar: StatusBarLayout,
        border_status: PaneBorderStatus,
        scrollbar_position: ScrollbarPosition,
        active_pane: Option<u32>,
    ) {
        self.session_id = session_id;
        self.window_id = window_id;
        self.client_width = client_width;
        self.client_height = client_height;
        self.window_width = window_width;
        self.window_height = window_height;
        self.offset_x = offset_x;
        self.offset_y = offset_y;
        self.status_bar = status_bar;
        self.border_status = border_status;
        self.scrollbar_position = scrollbar_position;
        self.active_pane = active_pane;
        self.pane_records.clear();
        self.panes.clear();
        self.border_ranges_pool.clear();
        self.status_line_count = 0;
        self.window_links.clear();
        self.session_ids.clear();
        self.all_pane_ids.clear();
    }
}

pub(crate) fn build_client_view(
    stores: &Stores,
    client: ClientId,
    now_ms: u64,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    build_client_view_with_facts(stores, client, now_ms, &[], ExpandJobMode::ReadOnly, out)
}

pub(crate) fn build_client_view_with_facts(
    stores: &Stores,
    client: ClientId,
    now_ms: u64,
    facts: &[PaneFactAnswer<'_>],
    job_mode: ExpandJobMode,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    out.clear();
    if let Err(err) = build_client_view_inner(stores, client, now_ms, facts, job_mode, out) {
        out.clear();
        return Err(err);
    }
    Ok(())
}

fn init_view_header<'a>(
    stores: &'a Stores,
    client: ClientId,
    out: &mut ClientViewBuffer,
) -> Result<(Option<&'a crate::clients::ClientState>, OptNode), ClientViewError> {
    let Some(client_snap) = stores.state.client(client) else {
        return Err(ClientViewError::ClientNotFound(client));
    };
    let Some(meta) = stores.client_meta(client) else {
        return Err(ClientViewError::ClientNotFound(client));
    };
    let cs = stores.client_store.get(client);
    let session = client_snap.session;
    let session_node = session_opt_node(session);
    let status_position = read_status_position(&stores.options, session_node);
    let raw_lines = read_status_lines(stores, cs.map(|c| c.flags), session_node);
    let status_bar = status_bar_layout(meta.height, raw_lines, status_position)?;
    let (window_index, window) = resolve_client_window(&stores.state, session);
    let (window_width, window_height, active_pane) = window
        .and_then(|wid| stores.state.window(wid))
        .map_or((0, 0, None), |w| (w.width, w.height, Some(w.active_pane)));
    let (offset_x, offset_y) = compute_client_offset(
        stores,
        cs,
        window,
        window_width,
        window_height,
        active_pane,
        meta.width,
        status_bar.window_height,
    );
    out.client = client;
    out.client_width = meta.width;
    out.client_height = meta.height;
    out.session = session;
    out.window_index = window_index;
    out.window = window;
    out.window_width = window_width;
    out.window_height = window_height;
    out.viewport = viewport_for_client(meta.width, status_bar.window_height, offset_x, offset_y);
    out.status_bar = status_bar;
    out.status_position = status_position;
    out.active_pane = active_pane;
    Ok((cs, session_node))
}

fn build_client_view_inner(
    stores: &Stores,
    client: ClientId,
    now_ms: u64,
    facts: &[PaneFactAnswer<'_>],
    job_mode: ExpandJobMode,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let (cs, session_node) = init_view_header(stores, client, out)?;
    let mut palette = ThemePalette::new(stores, client, facts, job_mode);
    let base_target = make_target(
        client,
        out.session,
        out.window_index,
        out.window,
        out.active_pane,
    );
    populate_window_part(
        stores,
        now_ms,
        out.window,
        base_target,
        facts,
        &mut palette,
        out,
    )?;
    populate_status_part(
        stores,
        now_ms,
        client,
        cs,
        session_node,
        base_target,
        facts,
        &mut palette,
        out,
    )?;
    populate_override_and_overlays(
        stores,
        now_ms,
        client,
        session_node,
        base_target,
        facts,
        &mut palette,
        out,
    )?;
    if !out.missing_facts.is_empty() {
        let queries = std::mem::take(&mut out.missing_facts);
        return Err(ClientViewError::Expand(ExpandError::NeedFacts(queries)));
    }
    Ok(())
}

pub(crate) fn snapshot_client_status(stores: &mut Stores, client: ClientId, now_ms: u64) {
    if stores
        .client_store
        .get(client)
        .is_some_and(|cs| cs.saved_status.is_some())
    {
        return;
    }
    let Some(client_snap) = stores.state.client(client) else {
        return;
    };
    let Some(meta) = stores.client_meta(client) else {
        return;
    };
    let cs_flags = stores.client_store.get(client).map(|c| c.flags);
    let session = client_snap.session;
    let session_node = session_opt_node(session);
    let status_position = read_status_position(&stores.options, session_node);
    let raw_lines = read_status_lines(stores, cs_flags, session_node);
    let Ok(status_bar) = status_bar_layout(meta.height, raw_lines, status_position) else {
        return;
    };
    let (window_index, window) = resolve_client_window(&stores.state, session);
    let active_pane = window
        .and_then(|wid| stores.state.window(wid))
        .map(|w| w.active_pane);
    let base_target = make_target(client, session, window_index, window, active_pane);
    let mut palette = ThemePalette::new(stores, client, &[], ExpandJobMode::ReadOnly);
    let mut expand_scratch = Vec::new();
    let mut theme_scratch = Vec::new();
    let Ok(raw_style) = resolve_status_style(
        stores,
        now_ms,
        session_node,
        base_target,
        &[],
        &mut expand_scratch,
    ) else {
        return;
    };
    let Ok(status_style) = palette.resolve_style(stores, now_ms, raw_style, &mut theme_scratch)
    else {
        return;
    };
    let lines = snapshot_status_lines(
        stores,
        now_ms,
        session_node,
        base_target,
        meta.width,
        if meta.height > 0 {
            status_bar.status_lines
        } else {
            0
        },
        status_style,
        &mut palette,
        &mut expand_scratch,
        &mut theme_scratch,
    );
    if let Some(cs) = stores.client_store.get_mut(client) {
        cs.saved_status = Some(SavedStatusSnapshot {
            status_style,
            lines,
        });
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "snapshots status rows using caller-owned reusable scratch buffers"
)]
fn snapshot_status_lines(
    stores: &Stores,
    now_ms: u64,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    client_width: u32,
    status_lines: u32,
    status_style: CellStyle,
    palette: &mut ThemePalette,
    expand_scratch: &mut Vec<u8>,
    theme_scratch: &mut Vec<u8>,
) -> Vec<StatusDrawBuffer> {
    let mut lines = Vec::new();
    for idx in 0..status_lines {
        let mut draw = StatusDrawBuffer::new();
        let ok = read_array_string(&stores.options, session_node, b"status-format", idx)
            .is_some_and(|template| {
                expand_into_scratch(
                    stores,
                    now_ms,
                    template,
                    base_target,
                    &[],
                    &[],
                    STATUS_EXPAND_FLAGS,
                    expand_scratch,
                )
                .is_ok()
            });
        if !ok {
            expand_scratch.clear();
        }
        let draw_input = StatusDrawInput {
            expanded: expand_scratch,
            width: client_width,
            base_style: status_style,
            colour_mode: ColourMode::Normal,
        };
        if draw_status_line(&draw_input, &mut draw).is_ok()
            && palette
                .resolve_draw(stores, now_ms, &mut draw, theme_scratch)
                .is_err()
        {
            draw.clear();
        }
        lines.push(draw);
    }
    lines
}

pub(crate) fn populate_mouse_frame_only(
    stores: &Stores,
    client: ClientId,
    scratch: &mut MouseViewScratch,
) -> Result<bool, ClientViewError> {
    Ok(prepare_mouse_view_frame(stores, client, scratch)?.is_some())
}

pub(crate) fn populate_mouse_view(
    stores: &Stores,
    client: ClientId,
    now_ms: u64,
    mouse_y: u32,
    force_status: bool,
    scratch: &mut MouseViewScratch,
) -> Result<bool, ClientViewError> {
    let Some((session, window_index, window, win)) =
        prepare_mouse_view_frame(stores, client, scratch)?
    else {
        return Ok(false);
    };
    let on_status = force_status || is_y_on_status(&scratch.status_bar, mouse_y);
    let base_target = make_target(
        client,
        Some(session),
        window_index,
        Some(window),
        Some(win.active_pane),
    );
    populate_mouse_panes(stores, now_ms, client, session, window_index, &win, scratch)?;
    if on_status {
        let session_node = OptNode::Session(OptSessionId(session.raw()));
        populate_mouse_status_and_links(
            stores,
            now_ms,
            session,
            session_node,
            base_target,
            scratch,
        )?;
    }
    Ok(true)
}

fn prepare_mouse_view_frame<'a>(
    stores: &'a Stores,
    client: ClientId,
    scratch: &mut MouseViewScratch,
) -> Result<Option<(SessionId, Option<u32>, WindowId, WindowSnapshot<'a>)>, ClientViewError> {
    let (Some(client_snap), Some(meta)) = (stores.state.client(client), stores.client_meta(client))
    else {
        return Ok(None);
    };
    let Some(session) = client_snap.session else {
        return Ok(None);
    };
    let (window_index, Some(window)) = resolve_client_window(&stores.state, Some(session)) else {
        return Ok(None);
    };
    let Some(win) = stores.state.window(window) else {
        return Ok(None);
    };
    let cs = stores.client_store.get(client);
    let session_node = OptNode::Session(OptSessionId(session.raw()));
    let status_position = read_status_position(&stores.options, session_node);
    let raw_lines = read_status_lines(stores, cs.map(|c| c.flags), session_node);
    let status_bar = status_bar_layout(meta.height, raw_lines, status_position)?;
    let (offset_x, offset_y) = compute_client_offset(
        stores,
        cs,
        Some(window),
        win.width,
        win.height,
        Some(win.active_pane),
        meta.width,
        status_bar.window_height,
    );
    let win_node = OptNode::Window(OptWindowId(window.raw()));
    let border_status = read_window_border_status(&stores.options, win_node);
    let scrollbar_position = read_scrollbar_position(&stores.options, win_node);
    scratch.reset_frame(
        session.raw(),
        window.raw(),
        meta.width,
        meta.height,
        win.width,
        win.height,
        offset_x,
        offset_y,
        status_bar,
        border_status,
        scrollbar_position,
        Some(win.active_pane.raw()),
    );
    Ok(Some((session, window_index, window, win)))
}

fn populate_mouse_panes(
    stores: &Stores,
    now_ms: u64,
    client: ClientId,
    session: SessionId,
    window_index: Option<u32>,
    win: &WindowSnapshot<'_>,
    scratch: &mut MouseViewScratch,
) -> Result<(), ClientViewError> {
    let win_node = OptNode::Window(OptWindowId(win.id.raw()));
    let sb_mode = read_choice(
        &stores.options,
        win_node,
        b"pane-scrollbars",
        PANE_SCROLLBARS_OFF,
    );
    stores
        .state
        .collect_window_panes(win.id, &mut scratch.pane_ids);
    let pane_count = scratch.pane_ids.len();
    let mut any_floating = false;
    for idx in 0..pane_count {
        let pid = scratch.pane_ids[idx];
        if let Some(rec) = build_mouse_pane_record(
            stores,
            now_ms,
            client,
            session,
            window_index,
            win,
            win_node,
            pid,
            sb_mode,
            scratch,
        )? {
            any_floating |= rec.view.floating;
            scratch.pane_records.push(rec);
        }
    }
    if any_floating {
        crate::small_sort::sort_unstable_by(&mut scratch.pane_records, |a, b| {
            a.z_order
                .cmp(&b.z_order)
                .then_with(|| a.view.id.cmp(&b.view.id))
        });
    }
    for rec in &scratch.pane_records {
        scratch.panes.push(rec.view);
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds one mouse pane record into reusable scratch storage"
)]
fn build_mouse_pane_record(
    stores: &Stores,
    now_ms: u64,
    client: ClientId,
    session: SessionId,
    window_index: Option<u32>,
    win: &WindowSnapshot<'_>,
    win_node: OptNode,
    pid: PaneId,
    sb_mode: u32,
    scratch: &mut MouseViewScratch,
) -> Result<Option<MousePaneRecord>, ClientViewError> {
    let Some(detail) = stores.state.pane_detail(pid) else {
        return Ok(None);
    };
    let visible = detail.flags.contains(PaneFlags::VISIBLE);
    let rect = effective_pane_signed_rect(stores, win, &detail);
    let floating = detail.flags.contains(PaneFlags::FLOATING);
    let z_order = if floating {
        stores.state.pane_z_index(win.id, pid).unwrap_or(0)
    } else {
        u32::MAX
    };
    let border_lines = read_pane_border_lines(&stores.options, win_node, pid, floating);
    let pane_border_status = read_pane_border_status(stores, win, &detail, border_lines);
    let meta = stores.pane_meta(pid);
    let mouse_modes = meta.map_or(PaneMouseModes::NONE, |m| m.mouse_modes);
    let scrollbar = build_mouse_pane_scrollbar(stores, win, &detail, meta, sb_mode, rect.height);
    let (border_ranges_start, border_ranges_len) =
        if visible && pane_border_status != PaneBorderStatus::Off && rect.width >= 2 {
            let pane_node = OptNode::Pane(OptPaneId(pid.raw()));
            populate_mouse_pane_border_ranges(
                stores,
                now_ms,
                pane_node,
                make_target(client, Some(session), window_index, Some(win.id), Some(pid)),
                rect.width.saturating_sub(2),
                scratch,
            )?
        } else {
            (0, 0)
        };
    Ok(Some(MousePaneRecord {
        z_order,
        view: PaneView {
            id: pid.raw(),
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            visible,
            floating,
            border_lines,
            border_status: Some(pane_border_status),
            scrollbar,
            border_ranges_start,
            border_ranges_len,
            mouse_modes,
        },
    }))
}

fn populate_mouse_pane_border_ranges(
    stores: &Stores,
    now_ms: u64,
    pane_node: OptNode,
    pane_target: FormatTarget<'_>,
    width: u32,
    scratch: &mut MouseViewScratch,
) -> Result<(u32, u32), ClientViewError> {
    let fmt = read_string(&stores.options, pane_node, b"pane-border-format").unwrap_or(b"");
    expand_into_scratch(
        stores,
        now_ms,
        fmt,
        pane_target,
        &[],
        &[],
        NO_JOBS_STATUS_FLAGS,
        &mut scratch.expand_scratch,
    )?;
    let draw_input = StatusDrawInput {
        expanded: &scratch.expand_scratch,
        width,
        base_style: CellStyle::DEFAULT,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&draw_input, &mut scratch.border_draw)?;
    let ranges = scratch.border_draw.ranges();
    let start = u32::try_from(scratch.border_ranges_pool.len()).unwrap_or(u32::MAX);
    let len = u32::try_from(ranges.len()).unwrap_or(u32::MAX);
    scratch.border_ranges_pool.extend_from_slice(ranges);
    Ok((start, len))
}

fn populate_mouse_status_and_links(
    stores: &Stores,
    now_ms: u64,
    session: SessionId,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    scratch: &mut MouseViewScratch,
) -> Result<(), ClientViewError> {
    populate_mouse_status_lines(stores, now_ms, session_node, base_target, scratch)?;
    populate_mouse_links_and_ids(stores, session, scratch)
}

fn populate_mouse_status_lines(
    stores: &Stores,
    now_ms: u64,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    scratch: &mut MouseViewScratch,
) -> Result<(), ClientViewError> {
    let lines = scratch.status_bar.status_lines;
    let status_style = resolve_status_style(
        stores,
        now_ms,
        session_node,
        base_target,
        &[],
        &mut scratch.expand_scratch,
    )?;
    for idx in 0..lines {
        let fmt = read_array_string(&stores.options, session_node, b"status-format", idx);
        if let Some(template) = fmt {
            expand_into_scratch(
                stores,
                now_ms,
                template,
                base_target,
                &[],
                &[],
                STATUS_EXPAND_FLAGS,
                &mut scratch.expand_scratch,
            )?;
        } else {
            scratch.expand_scratch.clear();
        }
        let draw_input = StatusDrawInput {
            expanded: &scratch.expand_scratch,
            width: scratch.client_width,
            base_style: status_style,
            colour_mode: ColourMode::Normal,
        };
        draw_status_line(&draw_input, &mut scratch.status_draws[idx as usize])?;
    }
    scratch.status_line_count = lines;
    Ok(())
}

fn populate_mouse_links_and_ids(
    stores: &Stores,
    session: SessionId,
    scratch: &mut MouseViewScratch,
) -> Result<(), ClientViewError> {
    stores
        .state
        .collect_session_links(session, &mut scratch.links_scratch);
    if scratch.links_scratch.len() > MOUSE_WINDOW_LINKS_MAX {
        return Err(ClientViewError::TooManyWindowLinks {
            count: u32::try_from(scratch.links_scratch.len()).unwrap_or(u32::MAX),
            max: multiplexer_input::STATUS_WINDOWS_MAX,
        });
    }
    for link in &scratch.links_scratch {
        let active_pane = stores.state.window(link.window).and_then(|w| {
            let detail = stores.state.pane_detail(w.active_pane)?;
            let rect = effective_pane_signed_rect(stores, &w, &detail);
            let modes = stores
                .pane_meta(w.active_pane)
                .map_or(PaneMouseModes::NONE, |m| m.mouse_modes);
            Some(WindowPaneSummary {
                id: w.active_pane.raw(),
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
                mouse_modes: modes,
            })
        });
        scratch.window_links.push(WindowLinkId {
            index: link.index,
            window_id: link.window.raw(),
            active_pane,
        });
    }
    stores.state.collect_sessions(&mut scratch.sessions_scratch);
    if scratch.sessions_scratch.len() > MOUSE_SESSIONS_MAX {
        return Err(ClientViewError::TooManySessions {
            count: u32::try_from(scratch.sessions_scratch.len()).unwrap_or(u32::MAX),
            max: multiplexer_input::STATUS_SESSIONS_MAX,
        });
    }
    for &sid in &scratch.sessions_scratch {
        scratch.session_ids.push(sid.raw());
    }
    stores
        .state
        .collect_pane_windows(&mut scratch.all_pane_windows_scratch);
    if scratch.all_pane_windows_scratch.len() > MOUSE_PANES_MAX {
        return Err(ClientViewError::TooManyTrackedPanes {
            count: u32::try_from(scratch.all_pane_windows_scratch.len()).unwrap_or(u32::MAX),
            max: multiplexer_input::STATUS_PANES_MAX,
        });
    }
    for &(pid, _) in &scratch.all_pane_windows_scratch {
        scratch.all_pane_ids.push(pid.raw());
    }
    Ok(())
}

fn reset_empty_window_view(out: &mut ClientViewBuffer) -> Result<(), ClientViewError> {
    out.border_options = WindowViewOptions::default();
    out.border_style = CellStyle::DEFAULT;
    out.active_border_style = CellStyle::DEFAULT;
    out.inside_fill = FillCell::DEFAULT;
    out.outside_fill = FillCell::DEFAULT;
    let empty_input = SceneWindowViewInput {
        window_width: 0,
        window_height: 0,
        viewport: out.viewport,
        panes: &[],
        active: None,
        marked: None,
        options: out.border_options,
    };
    build_scene_window_view(&empty_input, &mut out.window_view)?;
    Ok(())
}

fn populate_window_part(
    stores: &Stores,
    now_ms: u64,
    window: Option<WindowId>,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let Some(wid) = window else {
        return reset_empty_window_view(out);
    };
    let Some(win) = stores.state.window(wid) else {
        return reset_empty_window_view(out);
    };
    let (win_border_raw, win_active_raw, border_options, border_style, active_border_style) =
        populate_window_styles_and_fill(
            stores,
            now_ms,
            wid,
            win.active_pane,
            base_target,
            facts,
            palette,
            out,
        )?;

    let marked_global = stores
        .state
        .marked_pane()
        .filter(|m| {
            Some(m.session) == out.session
                && Some(m.link_index) == out.window_index
                && m.window == wid
        })
        .map(|m| m.pane);
    out.marked_pane = marked_global;

    collect_visible_panes(
        stores,
        now_ms,
        &win,
        marked_global,
        win_border_raw,
        win_active_raw,
        border_style,
        active_border_style,
        base_target,
        facts,
        palette,
        out,
    )?;

    let view_input = SceneWindowViewInput {
        window_width: win.width,
        window_height: win.height,
        viewport: out.viewport,
        panes: &out.scene_panes_scratch,
        active: out.active_pane.map(|p| PaneKey::new(p.raw())),
        marked: out.marked_pane.map(|p| PaneKey::new(p.raw())),
        options: border_options,
    };
    build_scene_window_view(&view_input, &mut out.window_view)?;
    populate_pane_status_lines(stores, now_ms, base_target, facts, palette, out)
}

#[expect(
    clippy::too_many_arguments,
    reason = "resolves window border styles and fill cells with optional caller-provided facts"
)]
fn populate_window_styles_and_fill<'a>(
    stores: &'a Stores,
    now_ms: u64,
    wid: WindowId,
    active_pane: PaneId,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(&'a [u8], &'a [u8], WindowViewOptions, CellStyle, CellStyle), ClientViewError> {
    let win_node = OptNode::Window(OptWindowId(wid.raw()));
    let border_options = WindowViewOptions {
        border_status: read_window_border_status(&stores.options, win_node),
        border_lines: read_border_lines(&stores.options, win_node),
        border_indicators: read_border_indicators(&stores.options, win_node),
    };
    let win_border_raw =
        read_string(&stores.options, win_node, b"pane-border-style").unwrap_or(b"");
    let win_active_raw =
        read_string(&stores.options, win_node, b"pane-active-border-style").unwrap_or(b"");
    let raw_border_style = resolve_style_bytes(
        stores,
        now_ms,
        win_border_raw,
        base_target,
        facts,
        palette.job_mode(),
        &mut out.expand_scratch,
    )?;
    let border_style =
        palette.resolve_style(stores, now_ms, raw_border_style, &mut out.theme_scratch)?;
    let raw_active_style = resolve_style_bytes(
        stores,
        now_ms,
        win_active_raw,
        base_target,
        facts,
        palette.job_mode(),
        &mut out.expand_scratch,
    )?;
    let active_border_style =
        palette.resolve_style(stores, now_ms, raw_active_style, &mut out.theme_scratch)?;
    out.border_options = border_options;
    out.border_style = border_style;
    out.active_border_style = active_border_style;

    let fill_target = FormatTarget {
        window: Some(wid),
        pane: Some(active_pane),
        ..FormatTarget::empty()
    };
    let fill_fmt = read_string(&stores.options, win_node, b"fill-character").unwrap_or(b"");
    out.inside_fill = build_fill_cell(
        stores,
        now_ms,
        fill_fmt,
        true,
        border_style,
        fill_target,
        facts,
        palette,
        out,
    )?;
    out.outside_fill = build_fill_cell(
        stores,
        now_ms,
        fill_fmt,
        false,
        border_style,
        fill_target,
        facts,
        palette,
        out,
    )?;
    Ok((
        win_border_raw,
        win_active_raw,
        border_options,
        border_style,
        active_border_style,
    ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "computes inside/outside fill cell matching tmux window-border.c:28-93"
)]
fn build_fill_cell(
    stores: &Stores,
    now_ms: u64,
    fill_fmt: &[u8],
    inside: bool,
    default_border_style: CellStyle,
    fill_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<FillCell, ClientViewError> {
    let locals: [(&[u8], &[u8]); 2] = if inside {
        [(b"is_inside", b"1"), (b"is_outside", b"0")]
    } else {
        [(b"is_inside", b"0"), (b"is_outside", b"1")]
    };
    expand_into_scratch_with_jobs(
        stores,
        now_ms,
        fill_fmt,
        fill_target,
        &locals,
        facts,
        NO_JOBS_FLAGS,
        ExpandJobSpec::new(
            palette.job_mode(),
            ExpandJobClient::FromTarget,
            ExpandJobTag::None,
        ),
        &mut out.expand_scratch,
    )?;
    let draw_input = StatusDrawInput {
        expanded: &out.expand_scratch,
        width: 1,
        base_style: CellStyle::DEFAULT,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&draw_input, &mut out.fill_draw_scratch)?;
    let mut cell = FillCell::DEFAULT;
    if let Some(span) = out.fill_draw_scratch.spans().first()
        && span.width == 1
    {
        let text = out.fill_draw_scratch.span_text(span);
        if !text.is_empty() && text.len() <= CELL_BYTES_MAX {
            cell.bytes = [0u8; CELL_BYTES_MAX];
            cell.bytes[..text.len()].copy_from_slice(text);
            cell.len = u8::try_from(text.len()).unwrap_or(1);
            cell.style = span.style;
        }
    }
    let mut merged = default_border_style;
    merged.attrs = merged.attrs.union(cell.style.attrs);
    if cell.style.fg != Colour::DEFAULT {
        merged.fg = cell.style.fg;
    }
    if cell.style.bg != Colour::DEFAULT {
        merged.bg = cell.style.bg;
    }
    if cell.style.us != Colour::DEFAULT {
        merged.us = cell.style.us;
    }
    cell.style = palette.resolve_style(stores, now_ms, merged, &mut out.theme_scratch)?;
    Ok(cell)
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates visible pane view metadata and scene entries in reusable buffers"
)]
fn collect_visible_panes(
    stores: &Stores,
    now_ms: u64,
    win: &WindowSnapshot<'_>,
    marked_global: Option<PaneId>,
    win_border_raw: &[u8],
    win_active_raw: &[u8],
    win_border_style: CellStyle,
    win_active_style: CellStyle,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let win_node = OptNode::Window(OptWindowId(win.id.raw()));
    let sb_mode = read_choice(
        &stores.options,
        win_node,
        b"pane-scrollbars",
        PANE_SCROLLBARS_OFF,
    );
    let sb_left = read_choice(&stores.options, win_node, b"pane-scrollbars-position", 0)
        == PANE_SCROLLBARS_LEFT;
    stores
        .state
        .collect_window_panes(win.id, &mut out.pane_ids_scratch);
    out.z_rank_scratch.clear();
    out.pane_sb_scratch.clear();
    let count = out.pane_ids_scratch.len();
    for idx in 0..count {
        let pid = out.pane_ids_scratch[idx];
        collect_one_visible_pane(
            stores,
            now_ms,
            win,
            win_node,
            pid,
            marked_global,
            win_border_raw,
            win_active_raw,
            win_border_style,
            win_active_style,
            sb_mode,
            sb_left,
            base_target,
            facts,
            palette,
            out,
        )?;
    }
    finalize_pane_z_order(out);
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "resolves one visible pane into reusable view buffers without allocating"
)]
fn collect_one_visible_pane(
    stores: &Stores,
    now_ms: u64,
    win: &WindowSnapshot<'_>,
    win_node: OptNode,
    pid: PaneId,
    marked_global: Option<PaneId>,
    win_border_raw: &[u8],
    win_active_raw: &[u8],
    win_border_style: CellStyle,
    win_active_style: CellStyle,
    sb_mode: u32,
    sb_left: bool,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let Some(detail) = stores.state.pane_detail(pid) else {
        return Ok(());
    };
    if !detail.flags.contains(PaneFlags::VISIBLE) {
        return Ok(());
    }
    let signed = effective_pane_signed_rect(stores, win, &detail);
    let active = win.active_pane == pid;
    let floating = detail.flags.contains(PaneFlags::FLOATING);
    let raw_z = if floating {
        stores.state.pane_z_index(win.id, pid).unwrap_or(0)
    } else {
        u32::MAX
    };
    let border_lines = read_pane_border_lines(&stores.options, win_node, pid, floating);
    let border_status = read_pane_border_status(stores, win, &detail, border_lines);
    let pane_target = FormatTarget {
        pane: Some(pid),
        ..base_target
    };
    let (border_style, active_border_style) = resolve_pane_border_styles(
        stores,
        now_ms,
        OptNode::Pane(OptPaneId(pid.raw())),
        active,
        win_border_raw,
        win_active_raw,
        win_border_style,
        win_active_style,
        pane_target,
        facts,
        palette,
        out,
    )?;
    let (scene_sb, scrollbar_style) = build_view_pane_scrollbar(
        stores,
        now_ms,
        win,
        &detail,
        sb_mode,
        sb_left,
        signed.height,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let slot = out.panes.len();
    out.panes.push(ViewPane {
        pane: pid,
        index: detail.index,
        rect: signed.to_layout_rect(),
        signed_x: signed.x,
        signed_y: signed.y,
        z_order: 0,
        active,
        marked: marked_global == Some(pid),
        floating,
        border_lines,
        border_status,
        border_style,
        active_border_style,
        scrollbar_style,
        mode: stores.modes.pane_top_mode(pid),
    });
    out.pane_sb_scratch.push(scene_sb);
    out.z_rank_scratch.push((raw_z, pid.raw(), slot));
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "resolves inactive and active pane border styles into reusable scratch buffers"
)]
fn resolve_pane_border_styles(
    stores: &Stores,
    now_ms: u64,
    pane_node: OptNode,
    active: bool,
    win_border_raw: &[u8],
    win_active_raw: &[u8],
    win_border_style: CellStyle,
    win_active_style: CellStyle,
    pane_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(CellStyle, CellStyle), ClientViewError> {
    let border_style = resolve_pane_style_fast(
        stores,
        now_ms,
        pane_node,
        b"pane-border-style",
        win_border_raw,
        win_border_style,
        pane_target,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let active_border_style = if active {
        resolve_pane_style_fast(
            stores,
            now_ms,
            pane_node,
            b"pane-active-border-style",
            win_active_raw,
            win_active_style,
            pane_target,
            facts,
            palette,
            &mut out.expand_scratch,
            &mut out.theme_scratch,
        )?
    } else {
        win_active_style
    };
    Ok((border_style, active_border_style))
}

fn finalize_pane_z_order(out: &mut ClientViewBuffer) {
    crate::small_sort::sort_unstable_by(&mut out.z_rank_scratch, |a, b| {
        a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1))
    });
    for (rank, &(_, _, slot)) in out.z_rank_scratch.iter().enumerate() {
        out.panes[slot].z_order = u32::try_from(rank).unwrap_or(u32::MAX);
    }
    out.scene_panes_scratch.clear();
    for (idx, pane) in out.panes.iter().enumerate() {
        out.scene_panes_scratch.push(ScenePane {
            pane: PaneKey::new(pane.pane.raw()),
            x: pane.signed_x,
            y: pane.signed_y,
            width: pane.rect.width,
            height: pane.rect.height,
            z_order: pane.z_order,
            floating: pane.floating,
            border_lines: pane.border_lines,
            border_status: pane.border_status,
            scrollbar: out.pane_sb_scratch[idx],
        });
    }
}

fn collect_missing_fact(
    missing: &mut Vec<PaneFactQuery>,
    result: Result<(), ClientViewError>,
) -> Result<bool, ClientViewError> {
    match result {
        Ok(()) => Ok(true),
        Err(ClientViewError::Expand(ExpandError::NeedFacts(queries))) => {
            crate::commands::merge_needed_queries(missing, queries);
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

fn populate_pane_status_lines(
    stores: &Stores,
    now_ms: u64,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let line_count = out.window_view.pane_status_lines().len();
    for idx in 0..line_count {
        let psl = out.window_view.pane_status_lines()[idx].clone();
        let pid = PaneId::new(psl.pane.raw());
        let (is_active, base_style) =
            out.panes
                .iter()
                .find(|p| p.pane == pid)
                .map_or((false, out.border_style), |p| {
                    let style = if p.active {
                        p.active_border_style
                    } else {
                        p.border_style
                    };
                    (p.active, style)
                });
        let pane_node = OptNode::Pane(OptPaneId(pid.raw()));
        let fmt = read_string(&stores.options, pane_node, b"pane-border-format").unwrap_or(b"");
        let pane_target = FormatTarget {
            pane: Some(pid),
            kind: crate::variables::FormatKind::Pane,
            ..base_target
        };
        let pane_jobs = ExpandJobSpec::new(
            palette.job_mode(),
            ExpandJobClient::FromTarget,
            ExpandJobTag::Pane(pid),
        );
        let expanded = expand_into_scratch_with_jobs(
            stores,
            now_ms,
            fmt,
            pane_target,
            &[],
            facts,
            STATUS_EXPAND_FLAGS,
            pane_jobs,
            &mut out.expand_scratch,
        );
        if !collect_missing_fact(&mut out.missing_facts, expanded)? || !out.missing_facts.is_empty()
        {
            continue;
        }
        if idx == out.pane_status_draws.len() {
            out.pane_status_draws
                .push(PaneStatusView::new(pid, psl.clone(), is_active));
        } else {
            out.pane_status_draws[idx].pane = pid;
            out.pane_status_draws[idx].line = psl.clone();
            out.pane_status_draws[idx].is_active = is_active;
        }
        let draw_input = StatusDrawInput {
            expanded: &out.expand_scratch,
            width: psl.total_width,
            base_style,
            colour_mode: ColourMode::Normal,
        };
        draw_status_line(&draw_input, &mut out.pane_status_draws[idx].buffer)?;
        let resolved = palette.resolve_draw(
            stores,
            now_ms,
            &mut out.pane_status_draws[idx].buffer,
            &mut out.theme_scratch,
        );
        let _ = collect_missing_fact(&mut out.missing_facts, resolved)?;
    }
    out.pane_status_count = line_count;
    Ok(())
}

fn replay_saved_status(saved: &crate::clients::SavedStatusSnapshot, out: &mut ClientViewBuffer) {
    out.status_style = saved.status_style;
    let count = saved
        .lines
        .len()
        .min(out.status_bar.status_lines as usize)
        .min(VIEW_STATUS_LINES_MAX as usize);
    for (idx, line) in saved.lines.iter().take(count).enumerate() {
        out.status_lines[idx].copy_from(line);
    }
    out.status_line_count = u32::try_from(count).unwrap_or(VIEW_STATUS_LINES_MAX);
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates or replays frozen status lines into reusable view buffers"
)]
fn populate_status_part(
    stores: &Stores,
    now_ms: u64,
    client: ClientId,
    cs: Option<&crate::clients::ClientState>,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let has_override = stores.modes.has_client_prompt(client)
        || stores.modes.client_message(client).is_some()
        || stores.alerts.client_message(client).is_some();
    if has_override && let Some(saved) = cs.and_then(|c| c.saved_status.as_ref()) {
        replay_saved_status(saved, out);
        return Ok(());
    }
    let raw_status_style = resolve_status_style_with_job_mode(
        stores,
        now_ms,
        session_node,
        base_target,
        facts,
        palette.job_mode(),
        &mut out.expand_scratch,
    )?;
    let status_style =
        palette.resolve_style(stores, now_ms, raw_status_style, &mut out.theme_scratch)?;
    out.status_style = status_style;
    let lines = out.status_bar.status_lines;
    if lines == 0 || out.client_height == 0 {
        out.status_line_count = 0;
        return Ok(());
    }
    let status_flags = Flags {
        force: cs.is_some_and(|c| c.flags.contains(ClientFlags::STATUSFORCE)),
        ..STATUS_EXPAND_FLAGS
    };
    let status_jobs = ExpandJobSpec::from_target(palette.job_mode());
    for idx in 0..lines {
        if let Some(template) =
            read_array_string(&stores.options, session_node, b"status-format", idx)
        {
            let expanded = expand_into_scratch_with_jobs(
                stores,
                now_ms,
                template,
                base_target,
                &[],
                facts,
                status_flags,
                status_jobs,
                &mut out.expand_scratch,
            );
            if !collect_missing_fact(&mut out.missing_facts, expanded)? {
                continue;
            }
        } else {
            out.expand_scratch.clear();
        }
        if !out.missing_facts.is_empty() {
            continue;
        }
        let draw_input = StatusDrawInput {
            expanded: &out.expand_scratch,
            width: out.client_width,
            base_style: status_style,
            colour_mode: ColourMode::Normal,
        };
        draw_status_line(&draw_input, &mut out.status_lines[idx as usize])?;
        let resolved = palette.resolve_draw(
            stores,
            now_ms,
            &mut out.status_lines[idx as usize],
            &mut out.theme_scratch,
        );
        let _ = collect_missing_fact(&mut out.missing_facts, resolved)?;
    }
    out.status_line_count = lines;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates menu, popup, prompt, and message overlays with caller-provided facts"
)]
fn populate_override_and_overlays(
    stores: &Stores,
    now_ms: u64,
    client: ClientId,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let menu = out.window.and_then(|wid| stores.modes.window_menu(wid));
    let popup = stores.modes.client_popup(client);
    out.overlays = ViewOverlays {
        menu_client: menu.is_some().then_some(client),
        popup_client: popup.is_some().then_some(client),
        display_panes: find_display_panes_overlay(stores, out),
    };
    populate_active_overlays(
        stores,
        now_ms,
        menu,
        popup,
        base_target,
        facts,
        palette,
        out,
    )?;
    populate_status_override(
        stores,
        now_ms,
        client,
        session_node,
        base_target,
        facts,
        palette,
        out,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "resolves client prompt or message override for the status line"
)]
fn populate_status_override(
    stores: &Stores,
    now_ms: u64,
    client: ClientId,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let prompt = stores.modes.client_prompt(client);
    let message = stores
        .modes
        .client_message(client)
        .or_else(|| stores.alerts.client_message(client));
    if prompt.is_none() && message.is_none() {
        return Ok(());
    }
    let message_line = read_choice(&stores.options, session_node, b"message-line", 0);
    let row = status_prompt_screen_row(
        &out.status_bar,
        out.status_position,
        out.client_height,
        message_line,
    );
    let style_raw = read_string(&stores.options, session_node, b"message-style").unwrap_or(b"");
    let parsed_area = parse_expanded_style(
        stores,
        now_ms,
        style_raw,
        base_target,
        facts,
        palette.job_mode(),
        &mut out.expand_scratch,
    )?;
    let (area_x, area_width) = compute_message_area(&parsed_area, out.client_width);

    if let Some(active_prompt) = prompt {
        return populate_prompt_override(
            stores,
            now_ms,
            session_node,
            base_target,
            facts,
            active_prompt.prompt(),
            row,
            area_x,
            area_width,
            palette,
            out,
        );
    }
    if let Some(msg) = message {
        populate_message_override(
            stores,
            now_ms,
            session_node,
            base_target,
            facts,
            msg,
            row,
            area_x,
            area_width,
            &parsed_area,
            palette,
            out,
        )?;
    }
    Ok(())
}

fn populate_menu_overlay(
    stores: &Stores,
    now_ms: u64,
    menu_state: &MenuState,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let (style, selected_style, border_style) =
        resolve_all_menu_styles(stores, now_ms, menu_state, facts, palette, out)?;
    let inner_width = menu_state.width.saturating_sub(4);
    let title_input = StatusDrawInput {
        expanded: &menu_state.title,
        width: inner_width,
        base_style: border_style,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&title_input, &mut out.menu.title)?;
    palette.resolve_draw(stores, now_ms, &mut out.menu.title, &mut out.theme_scratch)?;

    for (idx, item) in menu_state.items.iter().enumerate() {
        if idx == out.menu.rows.len() {
            out.menu.rows.push(MenuOverlayRow::empty());
        }
        let idx_u32 = u32::try_from(idx).unwrap_or(u32::MAX);
        populate_menu_overlay_row(
            stores,
            now_ms,
            item.display_name.as_deref().or(item.name.as_deref()),
            menu_state.choice == Some(idx_u32),
            inner_width,
            style,
            selected_style,
            border_style,
            palette,
            &mut out.theme_scratch,
            &mut out.menu.rows[idx],
        )?;
    }
    out.menu.x = menu_state.x;
    out.menu.y = menu_state.y;
    out.menu.width = menu_state.width;
    out.menu.height = menu_state.height;
    out.menu.border_lines = menu_state.border_lines;
    out.menu.style = style;
    out.menu.selected_style = selected_style;
    out.menu.border_style = border_style;
    out.menu.selected = menu_state.choice;
    out.menu.row_count = menu_state.items.len();
    out.has_menu = true;
    Ok(())
}

fn populate_popup_overlay(
    stores: &Stores,
    now_ms: u64,
    popup_state: &PopupState,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let win_node = out.window.map_or(OptNode::GlobalWindow, |wid| {
        OptNode::Window(OptWindowId(wid.raw()))
    });
    let target = FormatTarget::from_defaults(&stores.state, out.session, out.window_index, None)
        .with_client(Some(out.client));
    let mut style = resolve_menu_style(
        stores,
        now_ms,
        win_node,
        b"popup-style",
        popup_state.style_override.as_deref(),
        target,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    style.attrs = Attributes::NONE;
    let mut border_style = resolve_menu_style(
        stores,
        now_ms,
        win_node,
        b"popup-border-style",
        popup_state.border_style_override.as_deref(),
        target,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    border_style.attrs = Attributes::NONE;
    if popup_state.border_lines != MenuBorderLines::None
        && popup_state.width > 2
        && popup_state.height > 2
    {
        let inner_width = popup_state.width.saturating_sub(4);
        let title_input = StatusDrawInput {
            expanded: &popup_state.title,
            width: inner_width,
            base_style: border_style,
            colour_mode: ColourMode::Normal,
        };
        draw_status_line(&title_input, &mut out.popup.title)?;
        palette.resolve_draw(stores, now_ms, &mut out.popup.title, &mut out.theme_scratch)?;
    } else {
        out.popup.title.clear();
    }
    out.popup.x = popup_state.x;
    out.popup.y = popup_state.y;
    out.popup.width = popup_state.width;
    out.popup.height = popup_state.height;
    out.popup.border_lines = popup_state.border_lines;
    out.popup.style = style;
    out.popup.border_style = border_style;
    out.has_popup = true;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatches active menu, popup, and display-panes overlay builders"
)]
fn populate_active_overlays(
    stores: &Stores,
    now_ms: u64,
    menu: Option<&MenuState>,
    popup: Option<&PopupState>,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    if let Some(menu_state) = menu {
        populate_menu_overlay(stores, now_ms, menu_state, facts, palette, out)?;
    }
    if let Some(popup_state) = popup {
        populate_popup_overlay(stores, now_ms, popup_state, facts, palette, out)?;
    }
    if let Some(dp_overlay) = out.overlays.display_panes {
        populate_display_panes_overlay(
            stores,
            now_ms,
            dp_overlay,
            base_target,
            facts,
            palette,
            out,
        )?;
    }
    Ok(())
}

struct DisplayPanesContext<'a> {
    overlay: DisplayPanesOverlay,
    host_node: OptNode,
    active_pane: PaneId,
    zoomed: bool,
    border_status: u32,
    dims: (u32, u32, u32, u32),
    colour_raw: &'a [u8],
    active_colour_raw: &'a [u8],
    default_colour: Colour,
    default_active_colour: Colour,
    fmt_raw: &'a [u8],
}

fn resolve_display_panes_defaults<'a>(
    stores: &'a Stores,
    now_ms: u64,
    host_node: OptNode,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(CellStyle, Colour, Colour, &'a [u8], &'a [u8], &'a [u8]), ClientViewError> {
    let border_raw =
        read_string(&stores.options, host_node, b"display-panes-border-style").unwrap_or(b"");
    let raw_border = resolve_style_bytes(
        stores,
        now_ms,
        border_raw,
        base_target,
        facts,
        palette.job_mode(),
        &mut out.expand_scratch,
    )?;
    let border_style = palette.resolve_style(stores, now_ms, raw_border, &mut out.theme_scratch)?;
    let default_colour = resolve_colour_option(
        stores,
        now_ms,
        host_node,
        b"display-panes-colour",
        base_target,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let default_active_colour = resolve_colour_option(
        stores,
        now_ms,
        host_node,
        b"display-panes-active-colour",
        base_target,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let colour_raw =
        read_string(&stores.options, host_node, b"display-panes-colour").unwrap_or(b"");
    let active_colour_raw =
        read_string(&stores.options, host_node, b"display-panes-active-colour").unwrap_or(b"");
    let fmt_raw = read_string(&stores.options, host_node, b"display-panes-format").unwrap_or(b"");
    Ok((
        border_style,
        default_colour,
        default_active_colour,
        colour_raw,
        active_colour_raw,
        fmt_raw,
    ))
}

fn populate_display_panes_overlay(
    stores: &Stores,
    now_ms: u64,
    overlay: DisplayPanesOverlay,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let Some(host_detail) = stores.state.pane_detail(overlay.pane) else {
        return Ok(());
    };
    let Some(src_win) = stores.state.window(overlay.source_window) else {
        return Ok(());
    };
    let dsx = host_detail.raw.width;
    let dsy = host_detail.raw.height;
    let host_node = OptNode::Window(OptWindowId(host_detail.window.raw()));
    let (
        border_style,
        default_colour,
        default_active_colour,
        colour_raw,
        active_colour_raw,
        fmt_raw,
    ) = resolve_display_panes_defaults(
        stores,
        now_ms,
        host_node,
        base_target,
        facts,
        palette,
        out,
    )?;

    out.display_panes.pane = overlay.pane;
    out.display_panes.source_window = overlay.source_window;
    out.display_panes.pane_count = overlay.pane_count;
    out.display_panes.base_index = overlay.base_index;
    out.display_panes.width = dsx;
    out.display_panes.height = dsy;
    out.display_panes.border_style = border_style;
    out.display_panes.colour = default_colour;
    out.display_panes.active_colour = default_active_colour;
    out.display_panes.entry_count = 0;

    let src_win_node = OptNode::Window(OptWindowId(overlay.source_window.raw()));
    let ctx = DisplayPanesContext {
        overlay,
        host_node,
        active_pane: src_win.active_pane,
        zoomed: stores
            .state
            .window_zoomed_pane(overlay.source_window)
            .is_some(),
        border_status: read_window_border_status_raw(&stores.options, src_win_node),
        dims: (src_win.width, src_win.height, dsx, dsy),
        colour_raw,
        active_colour_raw,
        default_colour,
        default_active_colour,
        fmt_raw,
    };
    populate_display_panes_entries(stores, now_ms, &ctx, facts, palette, out)?;
    out.has_display_panes = true;
    Ok(())
}

fn populate_display_panes_entries(
    stores: &Stores,
    now_ms: u64,
    ctx: &DisplayPanesContext<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    stores
        .state
        .collect_window_panes(ctx.overlay.source_window, &mut out.pane_ids_scratch);
    out.z_rank_scratch.clear();
    for pos in 0..out.pane_ids_scratch.len() {
        let pid = out.pane_ids_scratch[pos];
        let Some(detail) = stores.state.pane_detail(pid) else {
            continue;
        };
        if detail.flags.contains(PaneFlags::FLOATING) {
            let z = stores
                .state
                .pane_z_index(ctx.overlay.source_window, pid)
                .unwrap_or(0);
            out.z_rank_scratch.push((z, pid.raw(), pos));
            continue;
        }
        push_display_pane_entry(stores, now_ms, ctx, &detail, pos, facts, palette, out)?;
    }
    crate::small_sort::sort_unstable_by_key(&mut out.z_rank_scratch, |a| std::cmp::Reverse(a.0));
    let float_count = out.z_rank_scratch.len();
    for idx in 0..float_count {
        let pos = out.z_rank_scratch[idx].2;
        let pid = out.pane_ids_scratch[pos];
        if let Some(detail) = stores.state.pane_detail(pid) {
            push_display_pane_entry(stores, now_ms, ctx, &detail, pos, facts, palette, out)?;
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "computes one display-panes entry into reusable ClientViewBuffer storage"
)]
fn push_display_pane_entry(
    stores: &Stores,
    now_ms: u64,
    ctx: &DisplayPanesContext<'_>,
    detail: &PaneDetail<'_>,
    pos: usize,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    if !ctx.zoomed && !detail.flags.contains(PaneFlags::VISIBLE) {
        return Ok(());
    }
    let (unzoomed, is_floating) = stores
        .state
        .pane_unzoomed_rect(ctx.overlay.source_window, detail.id)
        .unwrap_or((detail.full, detail.flags.contains(PaneFlags::FLOATING)));
    let Some(rect) = display_panes_geometry(unzoomed, is_floating, ctx.border_status, ctx.dims)
    else {
        return Ok(());
    };
    let active = ctx.active_pane == detail.id;
    let pane_target = FormatTarget {
        client: Some(out.client),
        session: out.session,
        window_index: out.window_index,
        window: Some(ctx.overlay.source_window),
        pane: Some(detail.id),
        ..FormatTarget::empty()
    };
    let colour = resolve_display_pane_colour(
        stores,
        now_ms,
        ctx,
        active,
        pane_target,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let style = CellStyle {
        fg: colour,
        ..CellStyle::DEFAULT
    };
    let slot = out.display_panes.entry_count;
    if slot == out.display_panes.entries.len() {
        out.display_panes.entries.push(DisplayPaneEntry::empty());
    }
    let number = ctx
        .overlay
        .base_index
        .saturating_add(u32::try_from(pos).unwrap_or(u32::MAX));
    let entry = &mut out.display_panes.entries[slot];
    entry.pane = detail.id;
    entry.number = number;
    entry.key = multiplexer_modes::prompt::pane_display_key(number);
    entry.rect = rect;
    entry.active = active;
    entry.floating = is_floating;
    entry.colour = colour;
    entry.style = style;
    entry.has_format = false;
    entry.format_draw.clear();
    fill_display_pane_format(
        stores,
        now_ms,
        ctx.fmt_raw,
        pane_target,
        rect.width,
        style,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
        entry,
    )?;
    out.display_panes.entry_count = slot + 1;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "expands and draws display-panes-format for one pane entry"
)]
fn fill_display_pane_format(
    stores: &Stores,
    now_ms: u64,
    fmt_raw: &[u8],
    pane_target: FormatTarget<'_>,
    width: u32,
    style: CellStyle,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    expand_scratch: &mut Vec<u8>,
    theme_scratch: &mut Vec<u8>,
    entry: &mut DisplayPaneEntry,
) -> Result<(), ClientViewError> {
    if fmt_raw.is_empty() || width == 0 {
        return Ok(());
    }
    expand_into_scratch_with_jobs(
        stores,
        now_ms,
        fmt_raw,
        pane_target,
        &[],
        facts,
        NO_JOBS_FLAGS,
        ExpandJobSpec::new(
            palette.job_mode(),
            ExpandJobClient::FromTarget,
            ExpandJobTag::None,
        ),
        expand_scratch,
    )?;
    if !expand_scratch.is_empty() {
        let draw_input = StatusDrawInput {
            expanded: expand_scratch,
            width,
            base_style: style,
            colour_mode: ColourMode::Normal,
        };
        draw_status_line(&draw_input, &mut entry.format_draw)?;
        palette.resolve_draw(stores, now_ms, &mut entry.format_draw, theme_scratch)?;
        entry.has_format = true;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "resolves per-pane display-panes colour with fast path when option has no formats"
)]
fn resolve_display_pane_colour(
    stores: &Stores,
    now_ms: u64,
    ctx: &DisplayPanesContext<'_>,
    active: bool,
    pane_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    expand_scratch: &mut Vec<u8>,
    theme_scratch: &mut Vec<u8>,
) -> Result<Colour, ClientViewError> {
    let (raw, name, default) = if active {
        (
            ctx.active_colour_raw,
            b"display-panes-active-colour".as_slice(),
            ctx.default_active_colour,
        )
    } else {
        (
            ctx.colour_raw,
            b"display-panes-colour".as_slice(),
            ctx.default_colour,
        )
    };
    if !has_format_brace(raw) {
        return Ok(default);
    }
    resolve_colour_option(
        stores,
        now_ms,
        ctx.host_node,
        name,
        pane_target,
        facts,
        palette,
        expand_scratch,
        theme_scratch,
    )
}

fn display_panes_map(coord: u32, orig: u32, dest: u32) -> u32 {
    if orig <= dest {
        coord
    } else {
        let scaled = u64::from(coord).saturating_mul(u64::from(dest)) / u64::from(orig);
        u32::try_from(scaled).unwrap_or(dest)
    }
}

fn display_panes_geometry(
    raw: PaneRect,
    is_floating: bool,
    border_status: u32,
    (osx, osy, dsx, dsy): (u32, u32, u32, u32),
) -> Option<Rect> {
    if osx == 0 || osy == 0 || dsx == 0 || dsy == 0 {
        return None;
    }
    let xoff = u32::try_from(raw.x.max(0)).unwrap_or(0);
    let yoff = u32::try_from(raw.y.max(0)).unwrap_or(0);
    let (x, mut y, mut x2, mut y2) = if osx <= dsx && osy <= dsy {
        (
            xoff,
            yoff,
            xoff.saturating_add(raw.width),
            yoff.saturating_add(raw.height),
        )
    } else {
        (
            display_panes_map(xoff, osx, dsx),
            display_panes_map(yoff, osy, dsy),
            display_panes_map(xoff.saturating_add(raw.width), osx, dsx),
            display_panes_map(yoff.saturating_add(raw.height), osy, dsy),
        )
    };
    if x >= dsx || y >= dsy {
        return None;
    }
    x2 = x2.max(x.saturating_add(1)).min(dsx);
    y2 = y2.max(y.saturating_add(1)).min(dsy);
    let sx = x2.saturating_sub(x);
    let mut sy = y2.saturating_sub(y);
    if sx == 0 || sy == 0 {
        return None;
    }
    if !is_floating && sy > 1 {
        let on_top = border_status == PANE_STATUS_TOP && yoff == 0;
        let on_bottom =
            border_status == PANE_STATUS_BOTTOM && yoff.saturating_add(raw.height) == osy;
        if on_top {
            y = y.saturating_add(1);
            sy -= 1;
        } else if on_bottom {
            sy -= 1;
        }
    }
    if is_floating {
        return clip_display_panes_floating(
            xoff,
            yoff,
            raw.width,
            raw.height,
            (x, y, sx, sy),
            (osx, osy, dsx, dsy),
        );
    }
    Some(Rect {
        x,
        y,
        width: sx,
        height: sy,
    })
}

fn clip_display_panes_floating(
    xoff: u32,
    yoff: u32,
    raw_w: u32,
    raw_h: u32,
    (x, y, sx, sy): (u32, u32, u32, u32),
    (osx, osy, dsx, dsy): (u32, u32, u32, u32),
) -> Option<Rect> {
    let fl = if xoff == 0 {
        -1i64
    } else {
        i64::from(display_panes_map(xoff - 1, osx, dsx))
    };
    let ft = if yoff == 0 {
        -1i64
    } else {
        i64::from(display_panes_map(yoff - 1, osy, dsy))
    };
    let fr = i64::from(display_panes_map(xoff.saturating_add(raw_w), osx, dsx));
    let fb = i64::from(display_panes_map(yoff.saturating_add(raw_h), osy, dsy));
    let mut bx = i64::from(x);
    let mut by = i64::from(y);
    let mut bx2 = i64::from(x).saturating_add(i64::from(sx)) - 1;
    let mut by2 = i64::from(y).saturating_add(i64::from(sy)) - 1;
    if fl >= 0 && bx <= fl {
        bx = fl + 1;
    }
    if ft >= 0 && by <= ft {
        by = ft + 1;
    }
    if fr < i64::from(dsx) && bx2 >= fr {
        bx2 = fr - 1;
    }
    if fb < i64::from(dsy) && by2 >= fb {
        by2 = fb - 1;
    }
    if bx2 < bx || by2 < by {
        return None;
    }
    Some(Rect {
        x: u32::try_from(bx).ok()?,
        y: u32::try_from(by).ok()?,
        width: u32::try_from(bx2 - bx + 1).ok()?,
        height: u32::try_from(by2 - by + 1).ok()?,
    })
}

fn menu_target_is_live(state: &State, target: &multiplexer_state::find::FindState) -> bool {
    let (Some(session), Some(link), Some(window), Some(pane)) =
        (target.session, target.link, target.window, target.pane)
    else {
        return false;
    };
    state
        .window_link(session, link.index)
        .is_some_and(|live| live.window == window)
        && state.pane(pane).is_some_and(|live| live.window == window)
}

fn resolve_all_menu_styles(
    stores: &Stores,
    now_ms: u64,
    menu_state: &MenuState,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(CellStyle, CellStyle, CellStyle), ClientViewError> {
    let target_fs = &menu_state.target_fs;
    let (styled_window, target) = if menu_target_is_live(&stores.state, target_fs) {
        let target = FormatTarget::from_find_state(&stores.state, target_fs, None);
        (target_fs.window, target)
    } else {
        (out.window, FormatTarget::empty())
    };
    let win_node = styled_window.map_or(OptNode::GlobalWindow, |wid| {
        OptNode::Window(OptWindowId(wid.raw()))
    });
    let style = resolve_menu_style(
        stores,
        now_ms,
        win_node,
        b"menu-style",
        menu_state.style_override.as_deref(),
        target,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let selected_style = resolve_menu_style(
        stores,
        now_ms,
        win_node,
        b"menu-selected-style",
        menu_state.selected_style_override.as_deref(),
        target,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let border_style = resolve_menu_style(
        stores,
        now_ms,
        win_node,
        b"menu-border-style",
        menu_state.border_style_override.as_deref(),
        target,
        facts,
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    Ok((style, selected_style, border_style))
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates one menu overlay row in reusable storage"
)]
fn populate_menu_overlay_row(
    stores: &Stores,
    now_ms: u64,
    display_opt: Option<&[u8]>,
    choice_matches: bool,
    inner_width: u32,
    style: CellStyle,
    selected_style: CellStyle,
    border_style: CellStyle,
    palette: &mut ThemePalette,
    theme_scratch: &mut Vec<u8>,
    row: &mut MenuOverlayRow,
) -> Result<(), ClientViewError> {
    let Some(display) = display_opt else {
        row.is_separator = true;
        row.is_disabled = false;
        row.is_selected = false;
        row.style = border_style;
        row.draw.clear();
        return Ok(());
    };
    let is_disabled = display.first() == Some(&b'-');
    let is_selected = choice_matches && !is_disabled;
    let pad_style = if is_selected { selected_style } else { style };
    let (content, draw_base) = if is_disabled {
        (
            &display[1..],
            CellStyle {
                attrs: pad_style.attrs.union(Attributes::DIM),
                ..pad_style
            },
        )
    } else {
        (display, pad_style)
    };
    row.is_separator = false;
    row.is_disabled = is_disabled;
    row.is_selected = is_selected;
    row.style = pad_style;
    let row_input = StatusDrawInput {
        expanded: content,
        width: inner_width,
        base_style: draw_base,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&row_input, &mut row.draw)?;
    palette.resolve_draw(stores, now_ms, &mut row.draw, theme_scratch)?;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "reapplies tmux menu-style / menu-selected-style / menu-border-style with overrides"
)]
fn resolve_menu_style(
    stores: &Stores,
    now_ms: u64,
    win_node: OptNode,
    opt_name: &[u8],
    override_raw: Option<&[u8]>,
    target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    expand_scratch: &mut Vec<u8>,
    theme_scratch: &mut Vec<u8>,
) -> Result<CellStyle, ClientViewError> {
    let raw = read_string(&stores.options, win_node, opt_name).unwrap_or(b"");
    let mut cell = resolve_style_bytes(
        stores,
        now_ms,
        raw,
        target,
        facts,
        palette.job_mode(),
        expand_scratch,
    )?;
    if let Some(ov) = override_raw {
        let mut parsed = ParsedStyle::from_base(CellStyle::DEFAULT);
        if parsed.apply(cell, ov).is_ok() {
            cell.fg = parsed.cell.fg;
            cell.bg = parsed.cell.bg;
        }
    }
    palette.resolve_style(stores, now_ms, cell, theme_scratch)
}

#[expect(
    clippy::too_many_arguments,
    reason = "renders client prompt override into reusable view buffers"
)]
fn populate_prompt_override(
    stores: &Stores,
    now_ms: u64,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    prompt: &multiplexer_modes::prompt::Prompt,
    row: u32,
    area_x: u32,
    area_width: u32,
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let (align, effective_cell, effective_fill) = expand_prompt_style_and_label(
        stores,
        now_ms,
        session_node,
        base_target,
        facts,
        prompt,
        palette,
        out,
    )?;
    finish_prompt_override_draw(
        stores,
        now_ms,
        prompt,
        row,
        area_x,
        area_width,
        align,
        effective_cell,
        effective_fill,
        palette,
        out,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "expands prompt style, label, and message-format with optional caller-provided facts"
)]
fn expand_prompt_style_and_label(
    stores: &Stores,
    now_ms: u64,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    prompt: &multiplexer_modes::prompt::Prompt,
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(StyleAlign, CellStyle, Colour), ClientViewError> {
    let is_cmd_mode = prompt.mode() == PromptMode::ViCommand
        || prompt.flags().contains(PromptFlags::COMMAND_MODE);
    let mut flags = prompt.flags();
    if is_cmd_mode {
        flags.insert(PromptFlags::COMMAND_MODE);
    }
    out.prompt_flags_scratch.clear();
    flags.format_into(&mut out.prompt_flags_scratch);
    prompt.write_text(&mut out.prompt_text_scratch);
    let cmd_prompt_val: &[u8] = if is_cmd_mode { b"1" } else { b"0" };
    let prompt_type_val = prompt.prompt_type().as_str().as_bytes();
    let style_opt = if is_cmd_mode {
        b"message-command-style".as_slice()
    } else {
        b"message-style".as_slice()
    };
    let style_raw = read_string(&stores.options, session_node, style_opt).unwrap_or(b"");
    let style_locals: [(&[u8], &[u8]); 4] = [
        (b"prompt_input", out.prompt_text_scratch.as_slice()),
        (b"prompt_flags", out.prompt_flags_scratch.as_slice()),
        (b"prompt_type", prompt_type_val),
        (b"command_prompt", cmd_prompt_val),
    ];
    let parsed_style = parse_expanded_style_with_locals(
        stores,
        now_ms,
        style_raw,
        base_target,
        &style_locals,
        facts,
        palette.job_mode(),
        &mut out.expand_scratch,
    )?;
    let effective_cell =
        palette.resolve_style(stores, now_ms, parsed_style.cell, &mut out.theme_scratch)?;
    let effective_fill =
        palette.resolve(stores, now_ms, parsed_style.fill, &mut out.theme_scratch)?;
    let prompt_jobs = ExpandJobSpec::from_target(palette.job_mode());
    expand_into_scratch_with_jobs(
        stores,
        now_ms,
        prompt.label(),
        base_target,
        &style_locals,
        facts,
        STATUS_EXPAND_FLAGS,
        prompt_jobs,
        &mut out.prompt_label_scratch,
    )?;
    let msg_fmt =
        read_string(&stores.options, session_node, b"message-format").unwrap_or(b"#{message}");
    let label_locals = [
        (b"message".as_slice(), out.prompt_label_scratch.as_slice()),
        (b"prompt_input", out.prompt_text_scratch.as_slice()),
        (b"prompt_flags", out.prompt_flags_scratch.as_slice()),
        (b"prompt_type", prompt_type_val),
        (b"command_prompt", cmd_prompt_val),
    ];
    expand_into_scratch_with_jobs(
        stores,
        now_ms,
        msg_fmt,
        base_target,
        &label_locals,
        facts,
        STATUS_EXPAND_FLAGS,
        prompt_jobs,
        &mut out.expand_scratch,
    )?;
    Ok((parsed_style.align, effective_cell, effective_fill))
}

#[expect(
    clippy::too_many_arguments,
    reason = "computes prompt cursor and draws override row into reusable buffers"
)]
fn finish_prompt_override_draw(
    stores: &Stores,
    now_ms: u64,
    prompt: &multiplexer_modes::prompt::Prompt,
    row: u32,
    area_x: u32,
    area_width: u32,
    align: StyleAlign,
    effective_cell: CellStyle,
    effective_fill: Colour,
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    let label_width = format_width(&out.expand_scratch)?.min(area_width);
    let avail = area_width.saturating_sub(label_width);
    let metrics = prompt.render_into(b"", avail, &mut out.prompt_input_scratch);
    let _ = prompt.render_into(
        &out.prompt_label_scratch,
        area_width,
        &mut out.override_text,
    );
    let content_width = label_width
        .saturating_add(multiplexer_text::width::bytes(&out.prompt_input_scratch))
        .min(area_width);
    let content_offset = match align {
        StyleAlign::Centre | StyleAlign::AbsoluteCentre => {
            area_width.saturating_sub(content_width) / 2
        }
        StyleAlign::Right => area_width.saturating_sub(content_width),
        StyleAlign::Default | StyleAlign::Left => 0,
    };
    out.override_cursor_x = Some(
        area_x
            .saturating_add(content_offset)
            .saturating_add(label_width)
            .saturating_add(metrics.cursor_column),
    );
    write_override_prefix(&mut out.prompt_text_scratch, effective_fill, align);
    out.prompt_text_scratch
        .extend_from_slice(&out.expand_scratch);
    out.prompt_text_scratch.extend_from_slice(b"#[default]");
    append_escaped_hashes(&out.prompt_input_scratch, &mut out.prompt_text_scratch);
    let draw_input = StatusDrawInput {
        expanded: &out.prompt_text_scratch,
        width: area_width,
        base_style: effective_cell,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&draw_input, &mut out.override_draw)?;
    palette.resolve_draw(
        stores,
        now_ms,
        &mut out.override_draw,
        &mut out.theme_scratch,
    )?;
    out.status_override = StatusBarOverride::Prompt {
        row,
        area_x,
        area_width,
        style: effective_cell,
    };
    Ok(())
}

pub(crate) fn write_override_prefix(dst: &mut Vec<u8>, fill: Colour, align: StyleAlign) {
    dst.clear();
    if fill != Colour::DEFAULT {
        dst.extend_from_slice(b"#[fill=");
        fill.write_into(dst);
        dst.push(b']');
    }
    match align {
        StyleAlign::Centre | StyleAlign::AbsoluteCentre => {
            dst.extend_from_slice(b"#[align=centre]");
        }
        StyleAlign::Right => {
            dst.extend_from_slice(b"#[align=right]");
        }
        StyleAlign::Default | StyleAlign::Left => {}
    }
}

pub(crate) fn append_escaped_hashes(src: &[u8], dst: &mut Vec<u8>) {
    for &byte in src {
        if byte == b'#' {
            dst.push(b'#');
        }
        dst.push(byte);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "renders client status-bar message override into reusable view buffers"
)]
fn populate_message_override(
    stores: &Stores,
    now_ms: u64,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    msg: &[u8],
    row: u32,
    area_x: u32,
    area_width: u32,
    parsed_area: &ParsedStyle,
    palette: &mut ThemePalette,
    out: &mut ClientViewBuffer,
) -> Result<(), ClientViewError> {
    if msg.len() > VIEW_MESSAGE_BYTES_MAX as usize {
        return Err(ClientViewError::MessageTooLong {
            len: u32::try_from(msg.len()).unwrap_or(u32::MAX),
            max: VIEW_MESSAGE_BYTES_MAX,
        });
    }
    let style = palette.resolve_style(stores, now_ms, parsed_area.cell, &mut out.theme_scratch)?;
    let effective_fill =
        palette.resolve(stores, now_ms, parsed_area.fill, &mut out.theme_scratch)?;
    out.override_text.extend_from_slice(msg);
    let msg_fmt =
        read_string(&stores.options, session_node, b"message-format").unwrap_or(b"#{message}");
    let locals: [(&[u8], &[u8]); 2] = [(b"message", msg), (b"command_prompt", b"0")];
    expand_into_scratch_with_jobs(
        stores,
        now_ms,
        msg_fmt,
        base_target,
        &locals,
        facts,
        STATUS_EXPAND_FLAGS,
        ExpandJobSpec::new(
            palette.job_mode(),
            ExpandJobClient::FromTarget,
            ExpandJobTag::None,
        ),
        &mut out.expand_scratch,
    )?;
    out.prompt_text_scratch.clear();
    if effective_fill != Colour::DEFAULT {
        out.prompt_text_scratch.extend_from_slice(b"#[fill=");
        effective_fill.write_into(&mut out.prompt_text_scratch);
        out.prompt_text_scratch.push(b']');
    }
    match parsed_area.align {
        StyleAlign::Centre | StyleAlign::AbsoluteCentre => {
            out.prompt_text_scratch
                .extend_from_slice(b"#[align=centre]");
        }
        StyleAlign::Right => {
            out.prompt_text_scratch.extend_from_slice(b"#[align=right]");
        }
        StyleAlign::Default | StyleAlign::Left => {}
    }
    out.prompt_text_scratch
        .extend_from_slice(&out.expand_scratch);
    let draw_input = StatusDrawInput {
        expanded: &out.prompt_text_scratch,
        width: area_width,
        base_style: style,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&draw_input, &mut out.override_draw)?;
    palette.resolve_draw(
        stores,
        now_ms,
        &mut out.override_draw,
        &mut out.theme_scratch,
    )?;
    out.status_override = StatusBarOverride::Message {
        row,
        area_x,
        area_width,
        style,
    };
    Ok(())
}

fn find_display_panes_overlay(
    stores: &Stores,
    out: &ClientViewBuffer,
) -> Option<DisplayPanesOverlay> {
    if let Some(active) = out.active_pane
        && let Some((source_window, pane_count, base_index)) =
            stores.modes.pane_display_panes_info(active)
    {
        return Some(DisplayPanesOverlay {
            pane: active,
            source_window,
            pane_count,
            base_index,
        });
    }
    for pane in &out.panes {
        if let Some((source_window, pane_count, base_index)) =
            stores.modes.pane_display_panes_info(pane.pane)
        {
            return Some(DisplayPanesOverlay {
                pane: pane.pane,
                source_window,
                pane_count,
                base_index,
            });
        }
    }
    None
}

pub(crate) const fn status_prompt_screen_row(
    status_bar: &StatusBarLayout,
    status_position: StatusPosition,
    client_height: u32,
    message_line: u32,
) -> u32 {
    let line_offset = status_prompt_line(status_bar.status_lines, message_line);
    match status_bar.status_row {
        Some(base) => base.saturating_add(line_offset),
        None => match status_position {
            StatusPosition::Top => 0,
            StatusPosition::Bottom => client_height.saturating_sub(1),
        },
    }
}

pub(crate) fn compute_message_area(style: &ParsedStyle, client_width: u32) -> (u32, u32) {
    let raw_width = match style.width {
        StyleWidth::Default => client_width,
        StyleWidth::Cells(cells) => cells,
        StyleWidth::Percent(pct) => {
            let scaled = u64::from(client_width).saturating_mul(u64::from(pct)) / 100;
            u32::try_from(scaled).unwrap_or(client_width)
        }
    };
    let area_width = if raw_width == 0 || raw_width > client_width {
        client_width
    } else {
        raw_width
    };
    let area_x = match style.align {
        StyleAlign::Centre | StyleAlign::AbsoluteCentre => {
            client_width.saturating_sub(area_width) / 2
        }
        StyleAlign::Right => client_width.saturating_sub(area_width),
        StyleAlign::Default | StyleAlign::Left => 0,
    };
    (area_x, area_width)
}

#[expect(
    clippy::too_many_arguments,
    reason = "computes viewport offset matching tmux tty_window_offset1"
)]
pub(crate) fn compute_client_offset(
    stores: &Stores,
    cs: Option<&crate::clients::ClientState>,
    window: Option<WindowId>,
    win_w: u32,
    win_h: u32,
    active_pane: Option<PaneId>,
    vis_w: u32,
    vis_h: u32,
) -> (u32, u32) {
    let Some(wid) = window else {
        return (0, 0);
    };
    if vis_w >= win_w && vis_h >= win_h {
        return (0, 0);
    }
    if let Some(client_state) = cs
        && client_state.pan.pan_window == Some(wid)
    {
        let ox = if vis_w >= win_w {
            0
        } else {
            client_state.pan.pan_ox.min(win_w - vis_w)
        };
        let oy = if vis_h >= win_h {
            0
        } else {
            client_state.pan.pan_oy.min(win_h - vis_h)
        };
        return (ox, oy);
    }
    let (visible, cx, cy) = active_pane
        .and_then(|pid| {
            let win = stores.state.window(wid)?;
            let detail = stores.state.pane_detail(pid)?;
            let rect = effective_pane_signed_rect(stores, &win, &detail);
            let cursor = stores.pane_meta(pid).map_or_default(|m| m.cursor);
            let cx = u32::try_from(i64::from(rect.x) + i64::from(cursor.x)).unwrap_or(0);
            let cy = u32::try_from(i64::from(rect.y) + i64::from(cursor.y)).unwrap_or(0);
            Some((cursor.visible, cx, cy))
        })
        .unwrap_or((true, 0, 0));
    if !visible {
        return (0, 0);
    }
    let ox = if vis_w >= win_w || cx < vis_w {
        0
    } else if cx > win_w - vis_w {
        win_w - vis_w
    } else {
        cx.saturating_sub(vis_w / 2)
    };
    let oy = if vis_h >= win_h || cy < vis_h {
        0
    } else if cy > win_h - vis_h {
        win_h - vis_h
    } else {
        cy.saturating_sub(vis_h).saturating_add(1)
    };
    (ox, oy)
}

pub(crate) fn effective_pane_signed_rect(
    stores: &Stores,
    window: &WindowSnapshot<'_>,
    pane: &PaneDetail<'_>,
) -> PaneRect {
    effective_pane_rect_from_parts(
        &stores.state,
        &stores.options,
        &stores.modes,
        stores.pane_meta(pane.id),
        window,
        pane,
        false,
    )
}

pub(crate) fn effective_pane_rect_from_parts(
    state: &State,
    options: &OptionStore,
    modes: &crate::modes::ModeStore,
    meta: Option<&PaneMeta>,
    window: &WindowSnapshot<'_>,
    pane: &PaneDetail<'_>,
    use_full: bool,
) -> PaneRect {
    let win_node = OptNode::Window(OptWindowId(window.id.raw()));
    let rules = RectRules {
        status: read_window_border_status_raw(options, win_node),
        scrollbars: read_choice(options, win_node, b"pane-scrollbars", PANE_SCROLLBARS_OFF),
        scrollbars_left: read_choice(options, win_node, b"pane-scrollbars-position", 0)
            == PANE_SCROLLBARS_LEFT,
    };
    pane_rect_under(state, modes, meta, window, pane, use_full, rules)
}

#[derive(Clone, Copy)]
struct RectRules {
    status: u32,
    scrollbars: u32,
    scrollbars_left: bool,
}

impl RectRules {
    const fn of_reserve(reserve: PaneReserve) -> Self {
        Self {
            status: match reserve.status_row {
                StatusRow::Off => PANE_STATUS_OFF,
                StatusRow::Top => PANE_STATUS_TOP,
                StatusRow::Bottom => PANE_STATUS_BOTTOM,
            },
            scrollbars: match reserve.scrollbars {
                ScrollbarReserve::Off => PANE_SCROLLBARS_OFF,
                ScrollbarReserve::Left | ScrollbarReserve::Right => PANE_SCROLLBARS_ALWAYS,
            },
            scrollbars_left: matches!(reserve.scrollbars, ScrollbarReserve::Left),
        }
    }
}

fn pane_rect_under(
    state: &State,
    modes: &crate::modes::ModeStore,
    meta: Option<&PaneMeta>,
    window: &WindowSnapshot<'_>,
    pane: &PaneDetail<'_>,
    use_full: bool,
    rules: RectRules,
) -> PaneRect {
    let (mut rect, is_floating) = if use_full {
        state
            .pane_unzoomed_rect(window.id, pane.id)
            .unwrap_or((pane.full, pane.flags.contains(PaneFlags::FLOATING)))
    } else {
        (pane.raw, pane.flags.contains(PaneFlags::FLOATING))
    };
    if !is_floating {
        let status = rules.status;
        let on_top = status == PANE_STATUS_TOP && rect.y == 0;
        let on_bottom = status == PANE_STATUS_BOTTOM
            && i64::from(rect.y) + i64::from(rect.height) == i64::from(window.height);
        if (on_top || on_bottom)
            && !is_unfixed_zoom_split(state, window.id, pane.id, rect, use_full)
        {
            if on_top {
                rect.y = rect.y.saturating_add(1);
                if rect.height > 1 {
                    rect.height -= 1;
                }
            } else if rect.height > 1 {
                rect.height -= 1;
            }
        }
    }
    let (_, reserve, _) =
        pane_scrollbar_visibility_parts(state, modes, window, pane, meta, rules.scrollbars);
    if reserve {
        let taken = scrollbar_columns_taken(pane_scrollbar_size(meta), rect.width);
        if rules.scrollbars_left {
            rect.x = rect
                .x
                .saturating_add(i32::try_from(taken).unwrap_or(i32::MAX));
        }
        rect.width = rect.width.saturating_sub(taken).max(1);
    }
    rect
}

fn scrollbar_columns_taken(scrollbar: ScrollbarSize, width: u32) -> u32 {
    scrollbar
        .width
        .saturating_add(scrollbar.pad)
        .min(width.saturating_sub(1))
}

pub(crate) fn shown_resize(
    stores: &Stores,
    window: WindowId,
    pane: PaneId,
    old: (u32, u32),
    new: (u32, u32),
) -> Option<((u32, u32), (u32, u32))> {
    let (Some(snapshot), Some(detail)) =
        (stores.state.window(window), stores.state.pane_detail(pane))
    else {
        return Some((old, new));
    };
    let meta = stores.pane_meta(pane);
    let scrollbars = read_choice(
        &stores.options,
        OptNode::Window(OptWindowId(window.raw())),
        b"pane-scrollbars",
        PANE_SCROLLBARS_OFF,
    );
    let (_, reserve, _) = pane_scrollbar_visibility_parts(
        &stores.state,
        &stores.modes,
        &snapshot,
        &detail,
        meta,
        scrollbars,
    );
    let scrollbar = pane_scrollbar_size(meta);
    let shown = |(width, height): (u32, u32)| {
        if reserve {
            let taken = scrollbar_columns_taken(scrollbar, width);
            (width.saturating_sub(taken).max(1), height)
        } else {
            (width, height)
        }
    };
    let made_at_old = old == (snapshot.width, snapshot.height)
        && stores.state.events().iter().any(|event| {
            matches!(
                event,
                multiplexer_state::StateEvent::PaneCreated { pane: made, respawn: false, .. } if *made == pane
            )
        });
    let old = if made_at_old { old } else { shown(old) };
    let new = shown(new);
    (old != new).then_some((old, new))
}

pub(crate) fn window_shown_rects(stores: &Stores, window: WindowId) -> Vec<(PaneId, PaneRect)> {
    let Some(snapshot) = stores.state.window(window) else {
        return Vec::new();
    };
    let mut panes = Vec::new();
    stores.state.collect_window_panes(window, &mut panes);
    panes
        .into_iter()
        .filter_map(|pane| {
            let detail = stores.state.pane_detail(pane)?;
            Some((pane, effective_pane_signed_rect(stores, &snapshot, &detail)))
        })
        .collect()
}

pub(crate) fn zoomed_window_reserves(stores: &Stores) -> Vec<(WindowId, PaneReserve)> {
    let mut windows = Vec::new();
    stores.state.collect_windows(&mut windows);
    windows
        .into_iter()
        .filter(|&window| stores.state.window_zoomed_pane(window).is_some())
        .filter_map(|window| Some((window, stores.state.window_pane_reserve(window)?)))
        .collect()
}

pub(crate) fn hidden_pane_rects(
    stores: &Stores,
    zoomed: &[(WindowId, PaneReserve)],
) -> Vec<(PaneId, PaneRect)> {
    let mut rects = Vec::new();
    let mut panes = Vec::new();
    for &(window, reserve) in zoomed {
        let Some(snapshot) = stores.state.window(window) else {
            continue;
        };
        stores.state.collect_window_panes(window, &mut panes);
        for &pane in &panes {
            let Some(detail) = stores.state.pane_detail(pane) else {
                continue;
            };
            if detail.flags.contains(PaneFlags::VISIBLE) {
                continue;
            }
            let rect = pane_rect_under(
                &stores.state,
                &stores.modes,
                stores.pane_meta(pane),
                &snapshot,
                &detail,
                false,
                RectRules::of_reserve(reserve),
            );
            rects.push((pane, rect));
        }
    }
    rects
}

pub(crate) fn pane_shows_fit_of_kept_rect(stores: &Stores, window: WindowId, pane: PaneId) -> bool {
    if stores.state.window_zoomed_pane(window) == Some(pane) {
        return false;
    }
    let (Some(snapshot), Some(detail)) =
        (stores.state.window(window), stores.state.pane_detail(pane))
    else {
        return false;
    };
    effective_pane_signed_rect(stores, &snapshot, &detail) != detail.raw
}

fn is_unfixed_zoom_split(
    state: &State,
    window: WindowId,
    pane: PaneId,
    rect: PaneRect,
    use_full: bool,
) -> bool {
    !use_full
        && state.window_zoomed_pane(window) != Some(pane)
        && state
            .pane_unzoomed_size(window, pane)
            .is_some_and(|(w, h)| w != rect.width || h != rect.height)
}

pub(crate) fn pane_scrollbar_visibility(
    stores: &Stores,
    window: &WindowSnapshot<'_>,
    pane: &PaneDetail<'_>,
    meta: Option<&PaneMeta>,
    sb_mode: u32,
) -> (bool, bool, bool) {
    pane_scrollbar_visibility_parts(&stores.state, &stores.modes, window, pane, meta, sb_mode)
}

fn pane_scrollbar_visibility_parts(
    state: &State,
    modes: &crate::modes::ModeStore,
    window: &WindowSnapshot<'_>,
    pane: &PaneDetail<'_>,
    meta: Option<&PaneMeta>,
    sb_mode: u32,
) -> (bool, bool, bool) {
    if meta.is_some_and(|m| m.alternate_screen == AlternateScreen::Alternate) {
        return (false, false, false);
    }
    if state.window_zoomed_pane(window.id).is_some()
        && modes.pane_top_mode(window.active_pane) == Some(PaneModeKind::DisplayPanes)
    {
        return (false, false, false);
    }
    let in_copy = modes
        .pane_top_mode(pane.id)
        .is_some_and(PaneModeKind::is_copy_or_view)
        || meta.is_some_and(|m| m.history.in_copy);
    let show = match sb_mode {
        PANE_SCROLLBARS_ALWAYS | PANE_SCROLLBARS_AUTOHIDE => true,
        PANE_SCROLLBARS_MODAL => in_copy,
        _ => false,
    };
    if !show {
        return (false, false, false);
    }
    let reserve = sb_mode == PANE_SCROLLBARS_ALWAYS;
    let auto_hide = sb_mode == PANE_SCROLLBARS_MODAL || sb_mode == PANE_SCROLLBARS_AUTOHIDE;
    let visible = if auto_hide {
        meta.is_some_and(|m| m.sb_auto_visible)
    } else {
        true
    };
    (true, reserve, visible)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "matches tmux double-to-u_int scrollbar slider math in screen-redraw.c:1309"
)]
pub(crate) fn compute_scrollbar_slider(
    stores: &Stores,
    pane_id: PaneId,
    meta: Option<&PaneMeta>,
    sb_h: u32,
) -> (u32, u32) {
    if sb_h == 0 {
        return (0, 1);
    }
    let hist = meta.map_or_default(|m| m.history);
    let in_copy = hist.in_copy
        || stores
            .modes
            .pane_top_mode(pane_id)
            .is_some_and(PaneModeKind::is_copy_or_view);
    let sb_f = f64::from(sb_h);
    let (raw_h, raw_y) = if in_copy {
        let total = hist.copy_size.saturating_add(sb_h);
        if total == 0 {
            return (0, 1);
        }
        let pct = sb_f / f64::from(total);
        let h = ((sb_f * pct).clamp(0.0, sb_f)) as u32;
        let y_f =
            f64::from(sb_h.saturating_add(1)) * (f64::from(hist.copy_offset) / f64::from(total));
        let y = y_f.clamp(0.0, sb_f) as u32;
        (h, y)
    } else {
        let total = sb_h.saturating_add(hist.size);
        if total == 0 {
            return (0, 1);
        }
        let pct = sb_f / f64::from(total);
        let h = ((sb_f * pct).clamp(0.0, sb_f)) as u32;
        let y = sb_h.saturating_sub(h);
        (h, y)
    };
    let slider_h = raw_h.max(1);
    let slider_y = raw_y.min(sb_h.saturating_sub(1));
    (slider_y, slider_h)
}

fn build_mouse_pane_scrollbar(
    stores: &Stores,
    window: &WindowSnapshot<'_>,
    pane: &PaneDetail<'_>,
    meta: Option<&PaneMeta>,
    sb_mode: u32,
    height: u32,
) -> Option<PaneScrollbar> {
    let (show, reserve, visible) = pane_scrollbar_visibility(stores, window, pane, meta, sb_mode);
    if !show {
        return None;
    }
    let overlay = !reserve;
    let scrollbar = pane_scrollbar_size(meta);
    let (slider_y, slider_h) = compute_scrollbar_slider(stores, pane.id, meta, height);
    Some(PaneScrollbar {
        visible,
        reserved: reserve,
        overlay,
        width: scrollbar.width,
        pad: scrollbar.pad,
        slider_y,
        slider_h,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds SceneScrollbar and resolved CellStyle for one pane"
)]
fn build_view_pane_scrollbar(
    stores: &Stores,
    now_ms: u64,
    window: &WindowSnapshot<'_>,
    pane: &PaneDetail<'_>,
    sb_mode: u32,
    left: bool,
    height: u32,
    palette: &mut ThemePalette,
    expand_scratch: &mut Vec<u8>,
    theme_scratch: &mut Vec<u8>,
) -> Result<(Option<SceneScrollbar>, CellStyle), ClientViewError> {
    let meta = stores.pane_meta(pane.id);
    let (show, reserve, visible) = pane_scrollbar_visibility(stores, window, pane, meta, sb_mode);
    if !show || !visible {
        return Ok((None, CellStyle::DEFAULT));
    }
    let (raw_cell, _) =
        read_scrollbar_style_expanded(stores, now_ms, pane.id, palette.job_mode(), expand_scratch);
    let resolved_style = palette.resolve_style(stores, now_ms, raw_cell, theme_scratch)?;
    let scrollbar = pane_scrollbar_size(meta);
    let (slider_y, slider_h) = compute_scrollbar_slider(stores, pane.id, meta, height);
    Ok((
        Some(SceneScrollbar {
            width: scrollbar.width,
            pad: scrollbar.pad,
            slider_y,
            slider_h,
            left,
            overlay: !reserve,
        }),
        resolved_style,
    ))
}

pub(crate) fn pane_scrollbar_size(meta: Option<&PaneMeta>) -> ScrollbarSize {
    meta.map_or(ScrollbarSize::DEFAULT, |meta| meta.scrollbar)
}

pub(crate) fn expand_pane_scrollbar_size(
    stores: &Stores,
    now_ms: u64,
    pane: PaneId,
) -> ScrollbarSize {
    let mut expand_scratch = Vec::new();
    let (_, size) = read_scrollbar_style_expanded(
        stores,
        now_ms,
        pane,
        ExpandJobMode::ReadOnly,
        &mut expand_scratch,
    );
    size
}

fn read_scrollbar_style_expanded(
    stores: &Stores,
    now_ms: u64,
    pane: PaneId,
    job_mode: ExpandJobMode,
    expand_scratch: &mut Vec<u8>,
) -> (CellStyle, ScrollbarSize) {
    let default_parsed = parse_style(CellStyle::DEFAULT, DEFAULT_SCROLLBAR_STYLE)
        .unwrap_or_else(|_| ParsedStyle::from_base(CellStyle::DEFAULT));
    let mut parsed = default_parsed.clone();
    if let Some(raw) = read_string(
        &stores.options,
        OptNode::Pane(OptPaneId(pane.raw())),
        b"pane-scrollbars-style",
    ) && !raw.is_empty()
    {
        let slice = if raw.contains(&b'#') {
            if expand_into_scratch_with_jobs(
                stores,
                now_ms,
                raw,
                FormatTarget::empty(),
                &[],
                &[],
                Flags::PLAIN,
                ExpandJobSpec::new(job_mode, ExpandJobClient::Global, ExpandJobTag::None),
                expand_scratch,
            )
            .is_ok()
            {
                expand_scratch.as_slice()
            } else {
                raw
            }
        } else {
            raw
        };
        if parsed.apply(CellStyle::DEFAULT, slice).is_err() {
            parsed = default_parsed;
        }
    }
    scrollbar_dims_from_parsed(&parsed)
}

fn scrollbar_dims_from_parsed(parsed: &ParsedStyle) -> (CellStyle, ScrollbarSize) {
    let width = match parsed.width {
        StyleWidth::Cells(n) if n >= 1 => n,
        _ => ScrollbarSize::DEFAULT.width,
    };
    let pad = parsed.pad.unwrap_or(ScrollbarSize::DEFAULT.pad);
    (parsed.cell, ScrollbarSize { width, pad })
}

fn is_y_on_status(bar: &StatusBarLayout, y: u32) -> bool {
    let Some(start) = bar.status_row else {
        return false;
    };
    y >= start && y < start.saturating_add(bar.status_lines)
}

pub(crate) fn session_opt_node(session: Option<SessionId>) -> OptNode {
    match session {
        Some(sid) => OptNode::Session(OptSessionId(sid.raw())),
        None => OptNode::GlobalSession,
    }
}

pub(crate) fn resolve_client_window(
    state: &State,
    session: Option<SessionId>,
) -> (Option<u32>, Option<WindowId>) {
    let Some(sid) = session else {
        return (None, None);
    };
    let Some(sess) = state.session(sid) else {
        return (None, None);
    };
    let idx = sess.current_window_index;
    let wid = state.window_link(sid, idx).map(|link| link.window);
    (Some(idx), wid)
}

pub(crate) fn make_target(
    client: ClientId,
    session: Option<SessionId>,
    window_index: Option<u32>,
    window: Option<WindowId>,
    pane: Option<PaneId>,
) -> FormatTarget<'static> {
    FormatTarget {
        client: Some(client),
        session,
        window_index,
        window,
        pane,
        ..FormatTarget::empty()
    }
}

pub(crate) fn read_status_lines(
    stores: &Stores,
    flags: Option<ClientFlags>,
    session_node: OptNode,
) -> u32 {
    if flags.is_some_and(|f| f.contains(ClientFlags::STATUSOFF) || f.contains(ClientFlags::CONTROL))
    {
        return 0;
    }
    read_choice(&stores.options, session_node, b"status", 1).min(VIEW_STATUS_LINES_MAX)
}

pub(crate) fn read_status_position(options: &OptionStore, session_node: OptNode) -> StatusPosition {
    if read_choice(options, session_node, b"status-position", 1) == 0 {
        StatusPosition::Top
    } else {
        StatusPosition::Bottom
    }
}

fn read_window_border_status_raw(options: &OptionStore, win_node: OptNode) -> u32 {
    let raw = read_choice(options, win_node, b"pane-border-status", PANE_STATUS_OFF);
    if raw == PANE_STATUS_TOP_FLOATING || raw == PANE_STATUS_BOTTOM_FLOATING {
        PANE_STATUS_OFF
    } else {
        raw
    }
}

fn read_window_border_status(options: &OptionStore, win_node: OptNode) -> PaneBorderStatus {
    match read_window_border_status_raw(options, win_node) {
        PANE_STATUS_TOP => PaneBorderStatus::Top,
        PANE_STATUS_BOTTOM => PaneBorderStatus::Bottom,
        _ => PaneBorderStatus::Off,
    }
}

fn read_pane_border_lines(
    options: &OptionStore,
    win_node: OptNode,
    pane: PaneId,
    floating: bool,
) -> PaneBorderLines {
    let node = if floating {
        OptNode::Pane(OptPaneId(pane.raw()))
    } else {
        win_node
    };
    read_border_lines(options, node)
}

fn read_pane_border_status(
    stores: &Stores,
    win: &WindowSnapshot<'_>,
    detail: &PaneDetail<'_>,
    border_lines: PaneBorderLines,
) -> PaneBorderStatus {
    if stores.state.window_zoomed_pane(win.id) == Some(detail.id)
        && stores.modes.pane_top_mode(detail.id) == Some(PaneModeKind::DisplayPanes)
    {
        return PaneBorderStatus::Off;
    }
    if !detail.flags.contains(PaneFlags::FLOATING) {
        return read_window_border_status(
            &stores.options,
            OptNode::Window(OptWindowId(win.id.raw())),
        );
    }
    if border_lines == PaneBorderLines::None {
        return PaneBorderStatus::Off;
    }
    let pane_node = OptNode::Pane(OptPaneId(detail.id.raw()));
    match read_choice(
        &stores.options,
        pane_node,
        b"pane-border-status",
        PANE_STATUS_OFF,
    ) {
        PANE_STATUS_TOP | PANE_STATUS_TOP_FLOATING => PaneBorderStatus::Top,
        PANE_STATUS_BOTTOM | PANE_STATUS_BOTTOM_FLOATING => PaneBorderStatus::Bottom,
        _ => PaneBorderStatus::Off,
    }
}

fn read_border_lines(options: &OptionStore, node: OptNode) -> PaneBorderLines {
    match read_choice(options, node, b"pane-border-lines", 0) {
        1 => PaneBorderLines::Double,
        2 => PaneBorderLines::Heavy,
        3 => PaneBorderLines::Simple,
        4 => PaneBorderLines::Number,
        5 => PaneBorderLines::Spaces,
        6 => PaneBorderLines::None,
        _ => PaneBorderLines::Single,
    }
}

fn read_border_indicators(options: &OptionStore, win_node: OptNode) -> PaneBorderIndicators {
    match read_choice(options, win_node, b"pane-border-indicators", 1) {
        0 => PaneBorderIndicators::Off,
        2 => PaneBorderIndicators::Arrows,
        3 => PaneBorderIndicators::Both,
        _ => PaneBorderIndicators::Colour,
    }
}

fn read_scrollbar_position(options: &OptionStore, win_node: OptNode) -> ScrollbarPosition {
    if read_choice(options, win_node, b"pane-scrollbars-position", 0) == PANE_SCROLLBARS_LEFT {
        ScrollbarPosition::Left
    } else {
        ScrollbarPosition::Right
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExpandJobMode {
    ReadOnly,
    Stage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExpandJobClient {
    FromTarget,
    Global,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExpandJobTag {
    None,
    Window(WindowId),
    Pane(PaneId),
}

impl ExpandJobTag {
    const fn raw(self) -> u32 {
        match self {
            Self::None => crate::format_jobs::FORMAT_TAG_NONE,
            Self::Window(window) => crate::format_jobs::FORMAT_TAG_WINDOW | window.raw(),
            Self::Pane(pane) => crate::format_jobs::FORMAT_TAG_PANE | pane.raw(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ExpandJobSpec {
    pub(crate) mode: ExpandJobMode,
    pub(crate) client: ExpandJobClient,
    pub(crate) tag: ExpandJobTag,
}

impl ExpandJobSpec {
    pub(crate) const fn new(
        mode: ExpandJobMode,
        client: ExpandJobClient,
        tag: ExpandJobTag,
    ) -> Self {
        Self { mode, client, tag }
    }

    pub(crate) const fn from_target(mode: ExpandJobMode) -> Self {
        Self::new(mode, ExpandJobClient::FromTarget, ExpandJobTag::None)
    }
}

fn has_format_brace(raw: &[u8]) -> bool {
    raw.windows(2).any(|pair| pair == b"#{")
}

pub(crate) fn resolve_status_style(
    stores: &Stores,
    now_ms: u64,
    session_node: OptNode,
    target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    scratch: &mut Vec<u8>,
) -> Result<CellStyle, ClientViewError> {
    resolve_status_style_with_job_mode(
        stores,
        now_ms,
        session_node,
        target,
        facts,
        ExpandJobMode::Stage,
        scratch,
    )
}

pub(crate) fn resolve_status_style_with_job_mode(
    stores: &Stores,
    now_ms: u64,
    session_node: OptNode,
    target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    job_mode: ExpandJobMode,
    scratch: &mut Vec<u8>,
) -> Result<CellStyle, ClientViewError> {
    let raw = read_string(&stores.options, session_node, b"status-style").unwrap_or(b"");
    let mut style = resolve_style_bytes_with_options(
        stores,
        now_ms,
        raw,
        target,
        facts,
        Flags::PLAIN,
        ExpandJobSpec::new(job_mode, ExpandJobClient::FromTarget, ExpandJobTag::None),
        scratch,
    )?;
    if let Some(fg) = read_colour(&stores.options, session_node, b"status-fg")
        && fg != Colour::DEFAULT
    {
        style.fg = fg;
    }
    if let Some(bg) = read_colour(&stores.options, session_node, b"status-bg")
        && bg != Colour::DEFAULT
    {
        style.bg = bg;
    }
    Ok(style)
}

#[expect(
    clippy::too_many_arguments,
    reason = "reuses window style when pane does not override and style has no format directives"
)]
fn resolve_pane_style_fast(
    stores: &Stores,
    now_ms: u64,
    pane_node: OptNode,
    name: &[u8],
    win_raw: &[u8],
    win_style: CellStyle,
    target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    scratch: &mut Vec<u8>,
    theme_scratch: &mut Vec<u8>,
) -> Result<CellStyle, ClientViewError> {
    let raw = read_string(&stores.options, pane_node, name).unwrap_or(b"");
    if raw == win_raw && !has_format_brace(raw) {
        return Ok(win_style);
    }
    let resolved = resolve_style_bytes(
        stores,
        now_ms,
        raw,
        target,
        facts,
        palette.job_mode(),
        scratch,
    )?;
    palette.resolve_style(stores, now_ms, resolved, theme_scratch)
}

pub(crate) fn resolve_style_bytes(
    stores: &Stores,
    now_ms: u64,
    raw: &[u8],
    target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    job_mode: ExpandJobMode,
    scratch: &mut Vec<u8>,
) -> Result<CellStyle, ClientViewError> {
    Ok(parse_expanded_style(stores, now_ms, raw, target, facts, job_mode, scratch)?.cell)
}

#[expect(
    clippy::too_many_arguments,
    reason = "resolves a tmux OPTIONS_TABLE_IS_COLOUR option with theme resolution"
)]
pub(crate) fn resolve_colour_option(
    stores: &Stores,
    now_ms: u64,
    node: OptNode,
    name: &[u8],
    target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    palette: &mut ThemePalette,
    expand_scratch: &mut Vec<u8>,
    theme_scratch: &mut Vec<u8>,
) -> Result<Colour, ClientViewError> {
    let raw = read_string(&stores.options, node, name).unwrap_or(b"");
    if raw.is_empty() {
        return Ok(Colour::DEFAULT);
    }
    let slice = if has_format_brace(raw) {
        expand_into_scratch_with_jobs(
            stores,
            now_ms,
            raw,
            target,
            &[],
            facts,
            Flags::PLAIN,
            ExpandJobSpec::new(
                palette.job_mode(),
                ExpandJobClient::FromTarget,
                ExpandJobTag::None,
            ),
            expand_scratch,
        )?;
        expand_scratch.as_slice()
    } else {
        raw
    };
    let Some(parsed) = Colour::parse(slice) else {
        return Ok(Colour::DEFAULT);
    };
    palette.resolve(stores, now_ms, parsed, theme_scratch)
}

pub(crate) fn parse_expanded_style(
    stores: &Stores,
    now_ms: u64,
    raw: &[u8],
    target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    job_mode: ExpandJobMode,
    scratch: &mut Vec<u8>,
) -> Result<ParsedStyle, ClientViewError> {
    parse_expanded_style_with_locals(stores, now_ms, raw, target, &[], facts, job_mode, scratch)
}

#[expect(
    clippy::too_many_arguments,
    reason = "expands and parses an options_string_to_style option with explicit locals and job mode"
)]
pub(crate) fn parse_expanded_style_with_locals(
    stores: &Stores,
    now_ms: u64,
    raw: &[u8],
    target: FormatTarget<'_>,
    context_locals: &[(&[u8], &[u8])],
    facts: &[PaneFactAnswer<'_>],
    job_mode: ExpandJobMode,
    scratch: &mut Vec<u8>,
) -> Result<ParsedStyle, ClientViewError> {
    if raw.is_empty() {
        return Ok(ParsedStyle::from_base(CellStyle::DEFAULT));
    }
    let slice = if has_format_brace(raw) {
        expand_into_scratch_with_jobs(
            stores,
            now_ms,
            raw,
            target,
            context_locals,
            facts,
            Flags::PLAIN,
            ExpandJobSpec::new(job_mode, ExpandJobClient::FromTarget, ExpandJobTag::None),
            scratch,
        )?;
        scratch.as_slice()
    } else {
        raw
    };
    Ok(parse_style(CellStyle::DEFAULT, slice)
        .unwrap_or_else(|_| ParsedStyle::from_base(CellStyle::DEFAULT)))
}

#[expect(
    clippy::too_many_arguments,
    reason = "expands and parses a style option matching options_string_to_style with explicit job routing"
)]
pub(crate) fn resolve_style_bytes_with_options(
    stores: &Stores,
    now_ms: u64,
    raw: &[u8],
    target: FormatTarget<'_>,
    facts: &[PaneFactAnswer<'_>],
    flags: Flags,
    jobs: ExpandJobSpec,
    scratch: &mut Vec<u8>,
) -> Result<CellStyle, ClientViewError> {
    if raw.is_empty() {
        return Ok(CellStyle::DEFAULT);
    }
    let slice = if has_format_brace(raw) {
        expand_into_scratch_with_jobs(
            stores,
            now_ms,
            raw,
            target,
            &[],
            facts,
            flags,
            jobs,
            scratch,
        )?;
        scratch.as_slice()
    } else {
        raw
    };
    Ok(parse_style(CellStyle::DEFAULT, slice).map_or(CellStyle::DEFAULT, |parsed| parsed.cell))
}

#[expect(
    clippy::too_many_arguments,
    reason = "expands one view format template into reusable scratch with optional facts"
)]
pub(crate) fn expand_into_scratch(
    stores: &Stores,
    now_ms: u64,
    template: &[u8],
    target: FormatTarget<'_>,
    context_locals: &[(&[u8], &[u8])],
    facts: &[PaneFactAnswer<'_>],
    flags: Flags,
    scratch: &mut Vec<u8>,
) -> Result<(), ClientViewError> {
    expand_into_scratch_with_jobs(
        stores,
        now_ms,
        template,
        target,
        context_locals,
        facts,
        flags,
        ExpandJobSpec::new(
            ExpandJobMode::Stage,
            ExpandJobClient::FromTarget,
            ExpandJobTag::None,
        ),
        scratch,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "expands one view format template into reusable scratch with explicit job routing"
)]
pub(crate) fn expand_into_scratch_with_jobs(
    stores: &Stores,
    now_ms: u64,
    template: &[u8],
    target: FormatTarget<'_>,
    context_locals: &[(&[u8], &[u8])],
    facts: &[PaneFactAnswer<'_>],
    flags: Flags,
    jobs: ExpandJobSpec,
    scratch: &mut Vec<u8>,
) -> Result<(), ClientViewError> {
    scratch.clear();
    if template.is_empty() {
        return Ok(());
    }
    if !template.contains(&b'#') && (!flags.time || !template.contains(&b'%')) {
        scratch.extend_from_slice(template);
        return Ok(());
    }
    let mut refs = stores.store_refs();
    refs.job_client = match jobs.client {
        ExpandJobClient::FromTarget => target.client,
        ExpandJobClient::Global => None,
    };
    refs.job_read_only = matches!(jobs.mode, ExpandJobMode::ReadOnly);
    refs.resolved_answers = facts;
    refs.job_tag = jobs.tag.raw();
    let _ = stores.format.borrow_mut().expand_into_with_flags(
        template,
        refs,
        target,
        &[],
        context_locals,
        flags,
        now_ms,
        scratch,
    )?;
    Ok(())
}

pub(crate) fn read_choice(options: &OptionStore, node: OptNode, name: &[u8], default: u32) -> u32 {
    options
        .get(node, name)
        .map_or(default, |(_, entry)| match &entry.value {
            OptionValue::Scalar(ScalarValue::Choice(choice)) => *choice,
            OptionValue::Scalar(ScalarValue::Number(num)) => u32::try_from(*num).unwrap_or(default),
            OptionValue::Scalar(_) | OptionValue::Array(_) => default,
        })
}

pub(crate) fn read_flag(options: &OptionStore, node: OptNode, name: &[u8], default: bool) -> bool {
    options
        .get(node, name)
        .map_or(default, |(_, entry)| match &entry.value {
            OptionValue::Scalar(ScalarValue::Flag(flag)) => *flag,
            OptionValue::Scalar(_) | OptionValue::Array(_) => default,
        })
}

fn read_colour(options: &OptionStore, node: OptNode, name: &[u8]) -> Option<Colour> {
    let (_, entry) = options.get(node, name)?;
    match &entry.value {
        OptionValue::Scalar(ScalarValue::Colour(colour)) => Some(*colour),
        OptionValue::Scalar(_) | OptionValue::Array(_) => None,
    }
}

pub(crate) fn read_string<'a>(
    options: &'a OptionStore,
    node: OptNode,
    name: &[u8],
) -> Option<&'a [u8]> {
    let (_, entry) = options.get(node, name)?;
    match &entry.value {
        OptionValue::Scalar(ScalarValue::String(bytes)) => Some(bytes.as_slice()),
        OptionValue::Scalar(_) | OptionValue::Array(_) => None,
    }
}

pub(crate) fn read_array_string<'a>(
    options: &'a OptionStore,
    node: OptNode,
    name: &[u8],
    index: u32,
) -> Option<&'a [u8]> {
    let (_, entry) = options.get(node, name)?;
    let key = ArrayKey::Index(index);
    match entry.array_get(&key)? {
        ScalarValue::String(bytes) => Some(bytes.as_slice()),
        _ => None,
    }
}
