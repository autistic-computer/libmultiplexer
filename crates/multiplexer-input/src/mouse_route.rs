use multiplexer_text::key::{CTRL, DRAGGING, KeyCode, META, MOUSEMOVE_PANE, SHIFT};
use multiplexer_view::{
    ClickableRange, PaneBorderLines, PaneBorderStatus, RangeTarget, StatusBarLayout, UserRangeName,
};

use crate::{
    BORDER_RANGES_MAX, CLICK_TIMEOUT_MS, InputError, PendingDoubleClick, RoutingState,
    STATUS_LINES_MAX, STATUS_PANES_MAX, STATUS_RANGES_MAX, STATUS_SESSIONS_MAX, STATUS_WINDOWS_MAX,
    WINDOW_HEIGHT_MAX, WINDOW_PANES_MAX, WINDOW_WIDTH_MAX, state::ClickStage,
};

const MOUSE_MASK_BUTTONS: u32 = 195;
const MOUSE_MASK_SHIFT: u32 = 4;
const MOUSE_MASK_META: u32 = 8;
const MOUSE_MASK_CTRL: u32 = 16;
const MOUSE_MASK_DRAG: u32 = 32;
const MOUSE_WHEEL_UP: u32 = 64;
const MOUSE_WHEEL_DOWN: u32 = 65;
const MOUSE_RELEASE_CODE: u32 = 3;

const MOUSE_BUTTON_1: u32 = 0;
const MOUSE_BUTTON_2: u32 = 1;
const MOUSE_BUTTON_3: u32 = 2;
const MOUSE_BUTTON_6: u32 = 66;
const MOUSE_BUTTON_7: u32 = 67;
const MOUSE_BUTTON_8: u32 = 128;
const MOUSE_BUTTON_9: u32 = 129;
const MOUSE_BUTTON_10: u32 = 130;
const MOUSE_BUTTON_11: u32 = 131;

const KEYC_TYPE_MOUSEMOVE: u64 = 3;
const KEYC_TYPE_MOUSEDOWN: u64 = 4;
const KEYC_TYPE_MOUSEUP: u64 = 5;
const KEYC_TYPE_MOUSEDRAG: u64 = 6;
const KEYC_TYPE_MOUSEDRAGEND: u64 = 7;
const KEYC_TYPE_WHEELDOWN: u64 = 8;
const KEYC_TYPE_WHEELUP: u64 = 9;
const KEYC_TYPE_SECONDCLICK: u64 = 10;
const KEYC_TYPE_DOUBLECLICK: u64 = 11;
const KEYC_TYPE_TRIPLECLICK: u64 = 12;

const CONTROL_COUNT: u8 = 10;

/// Mouse button number recognized by tmux.
///
/// Buttons 4 and 5 are omitted because X11 and tmux use them for scroll wheel
/// events ([`MouseEventKind::WheelUp`] and [`MouseEventKind::WheelDown`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Button1,
    Button2,
    Button3,
    Button6,
    Button7,
    Button8,
    Button9,
    Button10,
    Button11,
}

impl MouseButton {
    const fn raw_bits(self) -> u32 {
        match self {
            Self::Button1 => MOUSE_BUTTON_1,
            Self::Button2 => MOUSE_BUTTON_2,
            Self::Button3 => MOUSE_BUTTON_3,
            Self::Button6 => MOUSE_BUTTON_6,
            Self::Button7 => MOUSE_BUTTON_7,
            Self::Button8 => MOUSE_BUTTON_8,
            Self::Button9 => MOUSE_BUTTON_9,
            Self::Button10 => MOUSE_BUTTON_10,
            Self::Button11 => MOUSE_BUTTON_11,
        }
    }
}

/// Bitflags of keyboard modifiers held during a mouse event.
///
/// Uses xterm/tmux mouse button modifier bits (`SHIFT = 4`, `META = 8`,
/// `CTRL = 16`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MouseModifiers(u8);

impl MouseModifiers {
    /// No modifiers held.
    pub const NONE: Self = Self(0);
    /// Shift modifier (`0x04`).
    pub const SHIFT: Self = Self(4);
    /// Meta / Alt modifier (`0x08`).
    pub const META: Self = Self(8);
    /// Control modifier (`0x10`).
    pub const CTRL: Self = Self(16);

    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Returns `true` if every modifier bit in `other` is set.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns the bitwise union of `self` and `other`.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Kind of decoded mouse event from a client terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseEventKind {
    /// Mouse button pressed.
    Down(MouseButton),
    /// Mouse button released; `Some` for SGR releases that name the button,
    /// `None` for legacy releases resolved from the previous event.
    Up(Option<MouseButton>),
    /// Pointer moved while holding a button.
    Drag(MouseButton),
    /// Pointer moved with no button held.
    Move,
    /// Scroll wheel stepped up (X11 button 4).
    WheelUp,
    /// Scroll wheel stepped down (X11 button 5).
    WheelDown,
}

/// Wire encoding the client terminal used to report a mouse event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MouseEncoding {
    /// SGR encoding (`CSI < b ; x ; y M/m`), which names the released button
    /// on `Up`.
    #[default]
    Sgr,
    /// X10 / normal / UTF-8 encoding (`CSI M cb cx cy`), where releases omit
    /// the button and rely on the previous event's button bits.
    Legacy,
}

/// Previous mouse coordinates and encoded button bits passed to
/// [`route_mouse_captured`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LastMouseState {
    /// Client column of the previous mouse event (0-based).
    pub x: u32,
    /// Client row of the previous mouse event (0-based).
    pub y: u32,
    /// Encoded tmux/xterm button and modifier bits of the previous event.
    pub buttons: u32,
}

/// One decoded mouse event from a client terminal, in 0-based client
/// coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RawMouseEvent {
    pub x: u32,
    pub y: u32,
    pub kind: MouseEventKind,
    pub modifiers: MouseModifiers,
    pub encoding: MouseEncoding,
}

/// Which side of a pane its scrollbar sits on (tmux
/// `pane-scrollbars-position`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollbarPosition {
    #[default]
    Right,
    Left,
}

/// Scrollbar geometry for one [`PaneView`], used to hit-test clicks and slider
/// drags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneScrollbar {
    /// `true` if the scrollbar is drawn and clickable.
    pub visible: bool,
    /// `true` if non-overlay scrollbar columns (`width + pad`) are reserved
    /// beside the pane.
    pub reserved: bool,
    /// `true` if the scrollbar draws over the pane's inner edge instead of
    /// reserving columns outside it.
    pub overlay: bool,
    /// Scrollbar width in cells.
    pub width: u32,
    /// Gap in cells between pane content and a non-overlay scrollbar.
    pub pad: u32,
    /// Top row of the slider thumb relative to [`PaneView::y`].
    pub slider_y: u32,
    /// Height of the slider thumb in cells.
    pub slider_h: u32,
}

/// Bitflags of terminal mouse reporting modes active in a pane (matching
/// tmux's `MODE_MOUSE_*` flags).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PaneMouseModes(u16);

impl PaneMouseModes {
    /// No mouse reporting modes active.
    pub const NONE: Self = Self(0);
    /// Normal X10/VT200 button tracking (DEC mode 1000, `0x0020`).
    pub const STANDARD: Self = Self(0x0020);
    /// Button-event drag tracking (DEC mode 1002, `0x0040`).
    pub const BUTTON: Self = Self(0x0040);
    /// UTF-8 mouse coordinate encoding (DEC mode 1005, `0x0100`).
    pub const UTF8: Self = Self(0x0100);
    /// SGR extended mouse coordinate encoding (DEC mode 1006, `0x0200`).
    pub const SGR: Self = Self(0x0200);
    /// Any-event motion tracking (DEC mode 1003, `0x1000`).
    pub const ALL: Self = Self(0x1000);

    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Returns `true` if every mode flag in `other` is set.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns the bitwise union of `self` and `other`.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn standard(self) -> bool {
        self.contains(Self::STANDARD)
    }

    pub const fn button(self) -> bool {
        self.contains(Self::BUTTON)
    }

    pub const fn all(self) -> bool {
        self.contains(Self::ALL)
    }

    /// Returns `true` if any tracking mode (`STANDARD`, `BUTTON`, or `ALL`) is
    /// set (tmux `#{mouse_any_flag}`).
    ///
    /// ```
    /// use multiplexer_input::PaneMouseModes;
    ///
    /// let modes = PaneMouseModes::STANDARD.union(PaneMouseModes::SGR);
    /// assert!(modes.any());
    /// assert!(!PaneMouseModes::SGR.any());
    /// ```
    pub const fn any(self) -> bool {
        self.standard() || self.button() || self.all()
    }

    pub const fn sgr(self) -> bool {
        self.contains(Self::SGR)
    }

    pub const fn utf8(self) -> bool {
        self.contains(Self::UTF8)
    }
}

/// Geometry, borders, scrollbar, and mouse modes of one pane in a
/// [`MouseView`].
///
/// `x` and `y` are in window coordinates (negative values are allowed only for
/// floating panes). `width` and `height` must be positive and at most
/// [`WINDOW_WIDTH_MAX`] and [`WINDOW_HEIGHT_MAX`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneView {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Hidden panes (`false`) are skipped during hit-testing.
    pub visible: bool,
    /// Floating panes hit-test ahead of tiled panes and may have negative
    /// coordinates.
    pub floating: bool,
    /// Border drawing style; `PaneBorderLines::None` on a floating pane
    /// excludes outer border cells from hit-testing.
    pub border_lines: PaneBorderLines,
    /// Per-pane override of [`MouseView::border_status`], or `None` to inherit
    /// it.
    pub border_status: Option<PaneBorderStatus>,
    pub scrollbar: Option<PaneScrollbar>,
    /// Start index into [`MouseView::border_ranges`] for this pane's border
    /// status controls.
    pub border_ranges_start: u32,
    /// Number of entries in [`MouseView::border_ranges`] for this pane (at
    /// most [`BORDER_RANGES_MAX`]).
    pub border_ranges_len: u32,
    pub mouse_modes: PaneMouseModes,
}

impl PaneView {
    /// Returns a visible tiled pane with single borders, no border status or
    /// scrollbar, and no mouse modes.
    pub const fn tiled(id: u32, x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            id,
            x,
            y,
            width,
            height,
            visible: true,
            floating: false,
            border_lines: PaneBorderLines::Single,
            border_status: None,
            scrollbar: None,
            border_ranges_start: 0,
            border_ranges_len: 0,
            mouse_modes: PaneMouseModes::NONE,
        }
    }
}

/// Pane rectangle and mouse modes used to populate [`MouseFormatVars`] when a
/// click targets a window outside the current view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowPaneSummary {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub mouse_modes: PaneMouseModes,
}

impl WindowPaneSummary {
    /// Extracts a summary from a [`PaneView`].
    pub const fn from_pane_view(pane: &PaneView) -> Self {
        Self {
            id: pane.id,
            x: pane.x,
            y: pane.y,
            width: pane.width,
            height: pane.height,
            mouse_modes: pane.mouse_modes,
        }
    }
}

/// One window link in the client's session, used to resolve status-bar
/// `RangeTarget::Window` hits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowLinkId {
    /// Window index within the session, matched against
    /// [`RangeTarget::Window`].
    pub index: u32,
    /// Window id reported in [`MouseOutcome::target_window`] and
    /// [`MouseOutcome::raw_window`].
    pub window_id: u32,
    /// Active pane of that window, used for [`MouseOutcome::target_pane`] and
    /// [`MouseFormatVars`] when clicking another window's status tab.
    pub active_pane: Option<WindowPaneSummary>,
}

/// Snapshot of a client's viewport, status bar, panes, and live ids for mouse
/// hit-testing.
///
/// Every dimension and slice length is validated against this crate's `*_MAX`
/// limits by [`route_mouse`], [`route_mouse_captured`], and
/// [`route_double_click`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MouseView<'src> {
    pub session_id: u32,
    pub window_id: u32,
    /// Client terminal width in cells (at most [`WINDOW_WIDTH_MAX`]).
    pub client_width: u32,
    /// Client terminal height in cells (at most [`WINDOW_HEIGHT_MAX`]).
    pub client_height: u32,
    /// Current window width in cells (at most [`WINDOW_WIDTH_MAX`]).
    pub window_width: u32,
    /// Current window height in cells (at most [`WINDOW_HEIGHT_MAX`]).
    pub window_height: u32,
    /// Horizontal viewport scroll offset when the client is narrower than the
    /// window.
    pub offset_x: u32,
    /// Vertical viewport scroll offset when the client is shorter than the
    /// window.
    pub offset_y: u32,
    /// Status bar position and line count (at most [`STATUS_LINES_MAX`]).
    pub status_bar: StatusBarLayout,
    /// Clickable ranges per 0-based status line (each slice at most
    /// [`STATUS_RANGES_MAX`]).
    pub status_ranges: &'src [&'src [ClickableRange]],
    /// Window default for pane border status lines.
    pub border_status: PaneBorderStatus,
    pub scrollbar_position: ScrollbarPosition,
    /// Panes in the current window (at most [`WINDOW_PANES_MAX`]). Floating
    /// panes hit-test in slice order ahead of tiled panes.
    pub panes: &'src [PaneView],
    /// Flat backing slice of pane border clickable ranges indexed by
    /// [`PaneView::border_ranges_start`] and [`PaneView::border_ranges_len`].
    pub border_ranges: &'src [ClickableRange],
    /// Active pane id of the current window, used as fallback target when a
    /// hit does not resolve to a specific pane.
    pub active_pane: Option<u32>,
    /// Window links in the client's session (at most [`STATUS_WINDOWS_MAX`]).
    pub window_links: &'src [WindowLinkId],
    /// Live session ids for validating status-bar session ranges (at most
    /// [`STATUS_SESSIONS_MAX`]). When empty, only `session_id` is accepted.
    pub session_ids: &'src [u32],
    /// Additional live pane ids outside `panes` for validating status-bar pane
    /// ranges (at most [`STATUS_PANES_MAX`]).
    pub all_pane_ids: &'src [u32],
}

/// Region of a pane scrollbar hit by a mouse event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollbarPart {
    /// Track above the slider thumb.
    Up,
    /// The slider thumb itself; `position` is the row offset from the thumb's
    /// top row.
    Slider { position: u32 },
    /// Track below the slider thumb.
    Down,
}

/// Coarse tmux target region encoded into a mouse [`KeyCode`] suffix (such as
/// `Pane`, `StatusLeft`, `Border`, or `Control0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseLocation {
    /// Inside a pane's content area.
    Pane,
    /// On a status-line range for a pane, window, session, or user range.
    Status,
    /// On `status-left`.
    StatusLeft,
    /// On `status-right`.
    StatusRight,
    /// On a status-line cell outside any clickable range.
    StatusDefault,
    /// On a pane border outside any border control range.
    Border,
    /// Above a pane scrollbar slider.
    ScrollbarUp,
    /// On a pane scrollbar slider.
    ScrollbarSlider,
    /// Below a pane scrollbar slider.
    ScrollbarDown,
    /// Inside the window viewport, outside all panes and borders.
    Empty,
    /// On a `range=control|N` item on the status line or a pane border
    /// (`0..10`).
    Control(u8),
    /// Outside the viewport, unclassifiable, or on an ignored or missing range.
    Nowhere,
}

impl MouseLocation {
    const fn raw_code(self) -> u64 {
        match self {
            Self::Pane => 0,
            Self::Status => 1,
            Self::StatusLeft => 2,
            Self::StatusRight => 3,
            Self::StatusDefault => 4,
            Self::Border => 5,
            Self::ScrollbarUp => 6,
            Self::ScrollbarSlider => 7,
            Self::ScrollbarDown => 8,
            Self::Empty => 9,
            Self::Control(index) => 10 + (index as u64),
            Self::Nowhere => 20,
        }
    }
}

/// Detailed hit-test target for a routed mouse event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MouseHit {
    /// Inside `pane` at 0-based pane-relative coordinates `(x, y)`.
    Pane { pane: u32, x: u32, y: u32 },
    /// On `pane`'s border; `control` is `Some(0..10)` if on a border control
    /// range.
    Border { pane: u32, control: Option<u8> },
    /// On 0-based status `line` at client column `col`, with the matched range
    /// target if any.
    Status {
        line: u32,
        col: u32,
        range: Option<RangeTarget>,
    },
    /// On `pane`'s scrollbar.
    Scrollbar { pane: u32, part: ScrollbarPart },
    /// Inside the window viewport, outside all panes and borders.
    Empty,
    /// Outside the viewport, unclassifiable, or on an ignored or missing range.
    Nowhere,
}

/// Value of tmux's `#{mouse_status_range}` format variable.
///
/// Each variant maps via [`MouseStatusRange::as_bytes`] to its tmux name
/// (`b"left"`, `b"right"`, `b"pane"`, `b"window"`, `b"session"`, `b"control"`,
/// or the user range name).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseStatusRange {
    Left,
    Right,
    Pane,
    Window,
    Session,
    User(UserRangeName),
    Control,
}

impl MouseStatusRange {
    /// Returns the tmux `#{mouse_status_range}` byte string for this range.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Left => b"left",
            Self::Right => b"right",
            Self::Pane => b"pane",
            Self::Window => b"window",
            Self::Session => b"session",
            Self::User(name) => name.as_bytes(),
            Self::Control => b"control",
        }
    }
}

/// Mouse format variables computed for one event.
///
/// The `mouse_*_flag` methods read the corresponding bit of `pane_modes` and
/// return `None` when `pane_modes` is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MouseFormatVars {
    /// Pane-relative column when inside the target pane, client column when on
    /// the status bar, or `None` (`#{mouse_x}`).
    pub mouse_x: Option<u32>,
    /// Pane-relative row when inside the target pane, 0-based status line
    /// index when on the status bar, or `None` (`#{mouse_y}`).
    pub mouse_y: Option<u32>,
    /// Resolved target pane id (`#{mouse_pane}`).
    pub mouse_pane: Option<u32>,
    /// 0-based status line index when the raw event row lies on the status bar
    /// (`#{mouse_status_line}`).
    pub mouse_status_line: Option<u32>,
    /// Status-bar clickable range kind (`#{mouse_status_range}`).
    pub mouse_status_range: Option<MouseStatusRange>,
    /// Mouse modes of the target pane (falling back to the active pane).
    pub pane_modes: Option<PaneMouseModes>,
}

impl MouseFormatVars {
    pub const fn mouse_all_flag(self) -> Option<bool> {
        match self.pane_modes {
            Some(modes) => Some(modes.all()),
            None => None,
        }
    }

    pub const fn mouse_any_flag(self) -> Option<bool> {
        match self.pane_modes {
            Some(modes) => Some(modes.any()),
            None => None,
        }
    }

    pub const fn mouse_button_flag(self) -> Option<bool> {
        match self.pane_modes {
            Some(modes) => Some(modes.button()),
            None => None,
        }
    }

    pub const fn mouse_sgr_flag(self) -> Option<bool> {
        match self.pane_modes {
            Some(modes) => Some(modes.sgr()),
            None => None,
        }
    }

    pub const fn mouse_standard_flag(self) -> Option<bool> {
        match self.pane_modes {
            Some(modes) => Some(modes.standard()),
            None => None,
        }
    }

    pub const fn mouse_utf8_flag(self) -> Option<bool> {
        match self.pane_modes {
            Some(modes) => Some(modes.utf8()),
            None => None,
        }
    }
}

/// Result of [`route_mouse`], [`route_mouse_captured`], or
/// [`route_double_click`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MouseOutcome {
    /// Derived tmux mouse [`KeyCode`] to feed into [`route_key`],
    /// `KeyCode::UNKNOWN` when nothing should be dispatched, or `DRAGGING`
    /// (with modifiers) when [`DragCapture::Active`] owns a drag.
    ///
    /// [`DragCapture::Active`]: crate::DragCapture::Active
    /// [`route_key`]: crate::route_key
    pub key: KeyCode,
    pub location: MouseLocation,
    pub hit: MouseHit,
    /// Resolved target pane id: the hit pane when in [`MouseView::panes`], the
    /// clicked status window's active pane, or [`MouseView::active_pane`].
    pub target_pane: Option<u32>,
    /// Resolved target window id, falling back to [`MouseView::window_id`]
    /// (`None` when `key` is `KeyCode::UNKNOWN`).
    pub target_window: Option<u32>,
    /// Resolved target session id (differs from [`MouseView::session_id`] only
    /// on a status-bar session range).
    pub target_session: u32,
    /// Directly hit pane id without active-pane fallback.
    pub raw_pane: Option<u32>,
    /// Directly hit window id without current-window fallback.
    pub raw_window: Option<u32>,
    pub vars: MouseFormatVars,
    /// `true` for [`route_double_click`] outcomes, signaling that the
    /// synthetic double-click should not be forwarded to the pane's terminal.
    pub ignore_for_pane: bool,
    pub state: RoutingState,
    /// Next repeat or click deadline in milliseconds, if any.
    pub next_deadline_ms: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EventType {
    Move,
    Down,
    Up,
    Drag,
    DragEnd,
    WheelDown,
    WheelUp,
    SecondClick,
    DoubleClick,
    TripleClick,
}

impl EventType {
    const fn raw_code(self) -> u64 {
        match self {
            Self::Move => KEYC_TYPE_MOUSEMOVE,
            Self::Down => KEYC_TYPE_MOUSEDOWN,
            Self::Up => KEYC_TYPE_MOUSEUP,
            Self::Drag => KEYC_TYPE_MOUSEDRAG,
            Self::DragEnd => KEYC_TYPE_MOUSEDRAGEND,
            Self::WheelDown => KEYC_TYPE_WHEELDOWN,
            Self::WheelUp => KEYC_TYPE_WHEELUP,
            Self::SecondClick => KEYC_TYPE_SECONDCLICK,
            Self::DoubleClick => KEYC_TYPE_DOUBLECLICK,
            Self::TripleClick => KEYC_TYPE_TRIPLECLICK,
        }
    }
}

#[derive(Clone, Copy)]
struct EncodedMouse {
    x: u32,
    y: u32,
    b: u32,
    lx: u32,
    ly: u32,
    lb: u32,
    sgr_type: u8,
    sgr_b: u32,
}

#[derive(Clone, Copy)]
struct ClassifiedEvent {
    kind: EventType,
    x: u32,
    y: u32,
    b: u32,
}

struct HitResolution {
    location: MouseLocation,
    hit: MouseHit,
    session_id: u32,
    window_id: Option<u32>,
    pane_id: Option<u32>,
    ox: u32,
    oy: u32,
    px: u32,
    py: u32,
    slider_mpos: u32,
    on_status: bool,
}

/// Classify and hit-test a raw mouse event against `view`.
///
/// Records `event`'s coordinates and encoded button bits as the previous mouse
/// event on the returned [`RoutingState`], updates drag and click-sequence
/// state, and computes [`MouseFormatVars`]. Pass `outcome.key` to
/// [`route_key`] unless it is `KeyCode::UNKNOWN` or `DRAGGING` under
/// [`DragCapture::Active`].
///
/// If a click timer has already expired by `now_ms`, this function clears the
/// click stage silently without emitting a double-click. Call [`on_deadline`]
/// when `state.next_deadline_ms()` is reached before routing later events if
/// you want `DoubleClick` keys. Allocates nothing.
///
/// [`DragCapture::Active`]: crate::DragCapture::Active
/// [`on_deadline`]: crate::on_deadline
/// [`route_key`]: crate::route_key
///
/// # Example
///
/// ```
/// use multiplexer_input::{
///     MouseButton, MouseEncoding, MouseEventKind, MouseHit, MouseModifiers,
///     MouseStatusRange, MouseView, PaneView, RawMouseEvent, RoutingState,
///     ScrollbarPosition, WindowLinkId, route_mouse,
/// };
/// # use multiplexer_text::key::{KeyCode, KeyParse};
/// # use multiplexer_view::{
/// #     ClickableRange, PaneBorderStatus, RangeTarget, StatusPosition,
/// #     status_bar_layout,
/// # };
/// # let parse = |raw: &[u8]| match KeyCode::parse(raw) {
/// #     KeyParse::Key(k) => k,
/// #     KeyParse::Unknown => panic!("bad key"),
/// # };
/// # let status_bar = status_bar_layout(24, 1, StatusPosition::Bottom)
/// #     .unwrap();
/// # let line0 = [ClickableRange {
/// #     start: 0,
/// #     end: 6,
/// #     target: RangeTarget::Left,
/// # }];
/// # let status_ranges: [&[ClickableRange]; 1] = [&line0];
/// # let panes = [PaneView::tiled(0, 0, 0, 80, 23)];
/// # let links = [WindowLinkId {
/// #     index: 0,
/// #     window_id: 0,
/// #     active_pane: None,
/// # }];
/// # let view = MouseView {
/// #     session_id: 0,
/// #     window_id: 0,
/// #     client_width: 80,
/// #     client_height: 24,
/// #     window_width: 80,
/// #     window_height: 23,
/// #     offset_x: 0,
/// #     offset_y: 0,
/// #     status_bar,
/// #     status_ranges: &status_ranges,
/// #     border_status: PaneBorderStatus::Off,
/// #     scrollbar_position: ScrollbarPosition::Right,
/// #     panes: &panes,
/// #     border_ranges: &[],
/// #     active_pane: Some(0),
/// #     window_links: &links,
/// #     session_ids: &[0],
/// #     all_pane_ids: &[0],
/// # };
///
/// let out = route_mouse(
///     &RoutingState::new(),
///     RawMouseEvent {
///         x: 2,
///         y: 23,
///         kind: MouseEventKind::Down(MouseButton::Button1),
///         modifiers: MouseModifiers::NONE,
///         encoding: MouseEncoding::Sgr,
///     },
///     100,
///     &view,
/// )?;
/// assert_eq!(out.key, parse(b"MouseDown1StatusLeft"));
/// assert_eq!(out.vars.mouse_status_line, Some(0));
/// assert_eq!(out.vars.mouse_status_range, Some(MouseStatusRange::Left));
/// assert!(matches!(out.hit, MouseHit::Status { line: 0, col: 2, .. }));
/// # Ok::<(), multiplexer_input::InputError>(())
/// ```
///
/// # Errors
///
/// Returns [`InputError`] if `view` fails dimension, slice-count,
/// pane-rectangle, or border-range validation.
pub fn route_mouse(
    state: &RoutingState,
    event: RawMouseEvent,
    now_ms: u64,
    view: &MouseView<'_>,
) -> Result<MouseOutcome, InputError> {
    validate_mouse_view(view)?;
    let mut next = state.clone();
    expire_click_stage_if_due(&mut next, now_ms);
    let encoded = encode_and_record(&mut next, event);
    Ok(finish_route_mouse(next, encoded, now_ms, view))
}

/// Same as [`route_mouse`], using a caller-supplied [`LastMouseState`].
///
/// Leaves the state's stored previous mouse position untouched. Use this when
/// the host tracks prior mouse coordinates outside [`RoutingState`], such as
/// when menus or popups intercept raw mouse events before pane routing runs.
/// Allocates nothing.
///
/// # Errors
///
/// Returns [`InputError`] if `view` fails validation, as [`route_mouse`] does.
pub fn route_mouse_captured(
    state: &RoutingState,
    event: RawMouseEvent,
    last: LastMouseState,
    now_ms: u64,
    view: &MouseView<'_>,
) -> Result<MouseOutcome, InputError> {
    validate_mouse_view(view)?;
    let mut next = state.clone();
    expire_click_stage_if_due(&mut next, now_ms);
    let encoded = encode_with_last(event, last);
    Ok(finish_route_mouse(next, encoded, now_ms, view))
}

const fn expire_click_stage_if_due(next: &mut RoutingState, now_ms: u64) {
    if let Some(deadline) = next.mouse.click_deadline_ms
        && now_ms >= deadline
    {
        next.mouse.click_stage = ClickStage::None;
        next.mouse.click_deadline_ms = None;
    }
}

fn finish_route_mouse(
    mut next: RoutingState,
    encoded: EncodedMouse,
    now_ms: u64,
    view: &MouseView<'_>,
) -> MouseOutcome {
    let Some(mut classified) = classify_event(&mut next, encoded) else {
        return unknown_outcome(next, view);
    };

    let Some(resolved) = resolve_hit(&mut next, &classified, view) else {
        return unknown_outcome(next, view);
    };

    let target_summary = resolve_target_pane(&resolved, view);
    let vars = compute_format_vars(encoded, &resolved, target_summary, view);
    let target_pane = target_summary.map(|pane| pane.id);
    let target_window = resolved.window_id.or(Some(view.window_id));

    update_click_sequence(&mut next, &mut classified, &resolved, encoded, now_ms);

    if stops_drag(classified.kind) && next.mouse.drag_flag != 0 {
        next.mouse.drag_capture = false;
        next.mouse.scrolling = false;
        classified.kind = EventType::DragEnd;
        next.mouse.drag_flag = 0;
        next.mouse.slider_mpos = None;
        next.mouse.last_pane = None;
    }

    let key = finalize_mouse_key(&mut next, &classified, &resolved, view);
    let next_deadline_ms = next.next_deadline_ms();
    MouseOutcome {
        key,
        location: resolved.location,
        hit: resolved.hit,
        target_pane,
        target_window,
        target_session: resolved.session_id,
        raw_pane: resolved.pane_id,
        raw_window: resolved.window_id,
        vars,
        ignore_for_pane: false,
        state: next,
        next_deadline_ms,
    }
}

/// Re-evaluate a [`PendingDoubleClick`] against the current `view`.
///
/// Call this after [`on_deadline`] returns a [`PendingDoubleClick`] in
/// [`DeadlineOutcome::double_click`] once [`CLICK_TIMEOUT_MS`] passes without
/// a third click. Hit-tests the saved coordinates against `view` (reflecting
/// any layout or status-bar changes since the click) and returns a
/// `DoubleClick` key with [`MouseOutcome::ignore_for_pane`] set to `true`.
/// Allocates nothing.
///
/// [`DeadlineOutcome::double_click`]: crate::DeadlineOutcome::double_click
/// [`on_deadline`]: crate::on_deadline
///
/// # Errors
///
/// Returns [`InputError`] if `view` fails validation, as [`route_mouse`] does.
pub fn route_double_click(
    state: &RoutingState,
    pending: PendingDoubleClick,
    view: &MouseView<'_>,
) -> Result<MouseOutcome, InputError> {
    validate_mouse_view(view)?;
    let mut next = state.clone();
    let encoded = encoded_from_pending(pending);
    let classified = ClassifiedEvent {
        kind: EventType::DoubleClick,
        x: encoded.x,
        y: encoded.y,
        b: encoded.b,
    };

    let Some(resolved) = resolve_hit(&mut next, &classified, view) else {
        return Ok(unknown_outcome(next, view));
    };

    let target_summary = resolve_target_pane(&resolved, view);
    let vars = compute_format_vars(encoded, &resolved, target_summary, view);
    let target_pane = target_summary.map(|pane| pane.id);
    let target_window = resolved.window_id.or(Some(view.window_id));
    let key = finalize_mouse_key(&mut next, &classified, &resolved, view);
    let next_deadline_ms = next.next_deadline_ms();
    Ok(MouseOutcome {
        key,
        location: resolved.location,
        hit: resolved.hit,
        target_pane,
        target_window,
        target_session: resolved.session_id,
        raw_pane: resolved.pane_id,
        raw_window: resolved.window_id,
        vars,
        ignore_for_pane: true,
        state: next,
        next_deadline_ms,
    })
}

const fn pending_from_encoded(encoded: EncodedMouse) -> PendingDoubleClick {
    PendingDoubleClick {
        x: encoded.x,
        y: encoded.y,
        b: encoded.b,
        lx: encoded.lx,
        ly: encoded.ly,
        lb: encoded.lb,
        sgr_type: encoded.sgr_type,
        sgr_b: encoded.sgr_b,
    }
}

const fn encoded_from_pending(pending: PendingDoubleClick) -> EncodedMouse {
    EncodedMouse {
        x: pending.x,
        y: pending.y,
        b: pending.b,
        lx: pending.lx,
        ly: pending.ly,
        lb: pending.lb,
        sgr_type: pending.sgr_type,
        sgr_b: pending.sgr_b,
    }
}

fn validate_mouse_view(view: &MouseView<'_>) -> Result<(), InputError> {
    validate_view_dimensions(view)?;
    validate_view_collections(view)
}

fn validate_view_dimensions(view: &MouseView<'_>) -> Result<(), InputError> {
    if view.client_width > WINDOW_WIDTH_MAX {
        return Err(InputError::WidthTooLarge {
            width: view.client_width,
            max: WINDOW_WIDTH_MAX,
        });
    }
    if view.client_height > WINDOW_HEIGHT_MAX {
        return Err(InputError::HeightTooLarge {
            height: view.client_height,
            max: WINDOW_HEIGHT_MAX,
        });
    }
    if view.window_width > WINDOW_WIDTH_MAX {
        return Err(InputError::WidthTooLarge {
            width: view.window_width,
            max: WINDOW_WIDTH_MAX,
        });
    }
    if view.window_height > WINDOW_HEIGHT_MAX {
        return Err(InputError::HeightTooLarge {
            height: view.window_height,
            max: WINDOW_HEIGHT_MAX,
        });
    }
    if view.status_bar.status_lines > STATUS_LINES_MAX {
        return Err(InputError::TooManyStatusLines {
            count: view.status_bar.status_lines,
            max: STATUS_LINES_MAX,
        });
    }
    Ok(())
}

fn validate_view_collections(view: &MouseView<'_>) -> Result<(), InputError> {
    if view.status_ranges.len() > STATUS_LINES_MAX as usize {
        return Err(InputError::TooManyStatusLines {
            count: u32::try_from(view.status_ranges.len()).unwrap_or(u32::MAX),
            max: STATUS_LINES_MAX,
        });
    }
    for (idx, ranges) in view.status_ranges.iter().enumerate() {
        if ranges.len() > STATUS_RANGES_MAX as usize {
            return Err(InputError::TooManyStatusRanges {
                line: u32::try_from(idx).expect("status line index fits in u32"),
                count: u32::try_from(ranges.len()).unwrap_or(u32::MAX),
                max: STATUS_RANGES_MAX,
            });
        }
    }
    if view.panes.len() > WINDOW_PANES_MAX as usize {
        return Err(InputError::TooManyPanes {
            count: u32::try_from(view.panes.len()).unwrap_or(u32::MAX),
            max: WINDOW_PANES_MAX,
        });
    }
    for pane in view.panes {
        validate_pane_rect(
            pane.id,
            pane.x,
            pane.y,
            pane.width,
            pane.height,
            pane.floating,
        )?;
        if pane.border_ranges_len > BORDER_RANGES_MAX {
            return Err(InputError::TooManyBorderRanges {
                pane: pane.id,
                count: pane.border_ranges_len,
                max: BORDER_RANGES_MAX,
            });
        }
        let end = (pane.border_ranges_start as usize).checked_add(pane.border_ranges_len as usize);
        if end.is_none_or(|e| e > view.border_ranges.len()) {
            return Err(InputError::BorderRangeOutOfBounds { pane: pane.id });
        }
    }
    if view.window_links.len() > STATUS_WINDOWS_MAX as usize {
        return Err(InputError::TooManyWindowLinks {
            count: u32::try_from(view.window_links.len()).unwrap_or(u32::MAX),
            max: STATUS_WINDOWS_MAX,
        });
    }
    for link in view.window_links {
        if let Some(ap) = link.active_pane {
            validate_pane_rect(ap.id, ap.x, ap.y, ap.width, ap.height, true)?;
        }
    }
    if view.session_ids.len() > STATUS_SESSIONS_MAX as usize {
        return Err(InputError::TooManySessions {
            count: u32::try_from(view.session_ids.len()).unwrap_or(u32::MAX),
            max: STATUS_SESSIONS_MAX,
        });
    }
    if view.all_pane_ids.len() > STATUS_PANES_MAX as usize {
        return Err(InputError::TooManyTrackedPanes {
            count: u32::try_from(view.all_pane_ids.len()).unwrap_or(u32::MAX),
            max: STATUS_PANES_MAX,
        });
    }
    Ok(())
}

fn validate_pane_rect(
    pane: u32,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    allow_negative: bool,
) -> Result<(), InputError> {
    if width == 0 || height == 0 || width > WINDOW_WIDTH_MAX || height > WINDOW_HEIGHT_MAX {
        return Err(InputError::InvalidPaneRect { pane });
    }
    if allow_negative {
        if x.unsigned_abs() > WINDOW_WIDTH_MAX || y.unsigned_abs() > WINDOW_HEIGHT_MAX {
            return Err(InputError::InvalidPaneRect { pane });
        }
        return Ok(());
    }
    if x < 0 || y < 0 {
        return Err(InputError::InvalidPaneRect { pane });
    }
    let right = i64::from(x) + i64::from(width);
    let bottom = i64::from(y) + i64::from(height);
    if right > i64::from(WINDOW_WIDTH_MAX) || bottom > i64::from(WINDOW_HEIGHT_MAX) {
        return Err(InputError::InvalidPaneRect { pane });
    }
    Ok(())
}

const fn encode_with_last(event: RawMouseEvent, last: LastMouseState) -> EncodedMouse {
    let mods = event.modifiers.bits() as u32;
    let (b, sgr_type, sgr_b) = match event.encoding {
        MouseEncoding::Sgr => match event.kind {
            MouseEventKind::Down(btn) => {
                let bits = btn.raw_bits() | mods;
                (bits, b'M', bits)
            }
            MouseEventKind::Up(Some(btn)) => (MOUSE_RELEASE_CODE, b'm', btn.raw_bits() | mods),
            MouseEventKind::Up(None) => (MOUSE_RELEASE_CODE | mods, b' ', 0),
            MouseEventKind::Drag(btn) => {
                let bits = MOUSE_MASK_DRAG | btn.raw_bits() | mods;
                (bits, b'M', bits)
            }
            MouseEventKind::Move => {
                let bits = MOUSE_MASK_DRAG | MOUSE_RELEASE_CODE | mods;
                (bits, b'M', bits)
            }
            MouseEventKind::WheelUp => {
                let bits = MOUSE_WHEEL_UP | mods;
                (bits, b'M', bits)
            }
            MouseEventKind::WheelDown => {
                let bits = MOUSE_WHEEL_DOWN | mods;
                (bits, b'M', bits)
            }
        },
        MouseEncoding::Legacy => {
            let bits = match event.kind {
                MouseEventKind::Down(btn) => btn.raw_bits() | mods,
                MouseEventKind::Up(_) => MOUSE_RELEASE_CODE | mods,
                MouseEventKind::Drag(btn) => MOUSE_MASK_DRAG | btn.raw_bits() | mods,
                MouseEventKind::Move => MOUSE_MASK_DRAG | MOUSE_RELEASE_CODE | mods,
                MouseEventKind::WheelUp => MOUSE_WHEEL_UP | mods,
                MouseEventKind::WheelDown => MOUSE_WHEEL_DOWN | mods,
            };
            (bits, b' ', 0)
        }
    };

    EncodedMouse {
        x: event.x,
        y: event.y,
        b,
        lx: last.x,
        ly: last.y,
        lb: last.buttons,
        sgr_type,
        sgr_b,
    }
}

fn encode_and_record(state: &mut RoutingState, event: RawMouseEvent) -> EncodedMouse {
    let last = LastMouseState {
        x: state.mouse.last_x,
        y: state.mouse.last_y,
        buttons: state.mouse.last_b,
    };
    let encoded = encode_with_last(event, last);
    state.mouse.last_x = event.x;
    state.mouse.last_y = event.y;
    state.mouse.last_b = encoded.b;
    encoded
}

fn classify_event(state: &mut RoutingState, m: EncodedMouse) -> Option<ClassifiedEvent> {
    let is_sgr_move = m.sgr_type != b' ' && is_drag_bits(m.sgr_b) && is_release_bits(m.sgr_b);
    let is_x10_move =
        m.sgr_type == b' ' && is_drag_bits(m.b) && is_release_bits(m.b) && is_release_bits(m.lb);

    if is_sgr_move || is_x10_move {
        return Some(ClassifiedEvent {
            kind: EventType::Move,
            x: m.x,
            y: m.y,
            b: 0,
        });
    }

    if is_drag_bits(m.b) {
        if state.mouse.drag_flag != 0 {
            if m.x == m.lx && m.y == m.ly {
                return None;
            }
            let (x, y) = if state.mouse.drag_status {
                (state.mouse.drag_x, state.mouse.drag_y)
            } else {
                (m.x, m.y)
            };
            return Some(ClassifiedEvent {
                kind: EventType::Drag,
                x,
                y,
                b: m.b,
            });
        }
        state.mouse.drag_status = false;
        return Some(ClassifiedEvent {
            kind: EventType::Drag,
            x: m.lx,
            y: m.ly,
            b: m.lb,
        });
    }

    if is_wheel_bits(m.b) {
        let kind = if (m.b & MOUSE_MASK_BUTTONS) == MOUSE_WHEEL_UP {
            EventType::WheelUp
        } else {
            EventType::WheelDown
        };
        return Some(ClassifiedEvent {
            kind,
            x: m.x,
            y: m.y,
            b: m.b,
        });
    }

    if is_release_bits(m.b) {
        let b = if m.sgr_type == b'm' { m.sgr_b } else { m.lb };
        return Some(ClassifiedEvent {
            kind: EventType::Up,
            x: m.x,
            y: m.y,
            b,
        });
    }

    Some(classify_click_down(state, m))
}

fn classify_click_down(state: &mut RoutingState, m: EncodedMouse) -> ClassifiedEvent {
    let kind = match state.mouse.click_stage {
        ClickStage::DoubleClick => {
            state.mouse.click_deadline_ms = None;
            state.mouse.click_stage = ClickStage::TripleClick;
            EventType::SecondClick
        }
        ClickStage::TripleClick => {
            state.mouse.click_deadline_ms = None;
            state.mouse.click_stage = ClickStage::None;
            EventType::TripleClick
        }
        ClickStage::None => {
            state.mouse.click_stage = ClickStage::DoubleClick;
            EventType::Down
        }
    };
    ClassifiedEvent {
        kind,
        x: m.x,
        y: m.y,
        b: m.b,
    }
}

fn resolve_hit(
    state: &mut RoutingState,
    event: &ClassifiedEvent,
    view: &MouseView<'_>,
) -> Option<HitResolution> {
    if let Some(status_row) = view.status_bar.status_row {
        let status_end = status_row.saturating_add(view.status_bar.status_lines);
        if event.y >= status_row && event.y < status_end {
            if event.kind == EventType::Drag && state.mouse.drag_flag == 0 {
                state.mouse.drag_status = true;
            }
            return resolve_status_hit(event.x, event.y - status_row, view);
        }
    }

    if state.mouse.scrolling
        && let Some(pane_id) = state.mouse.last_pane
        && view.panes.iter().any(|pane| pane.id == pane_id)
    {
        return Some(HitResolution {
            location: MouseLocation::ScrollbarSlider,
            hit: MouseHit::Scrollbar {
                pane: pane_id,
                part: ScrollbarPart::Slider {
                    position: state.mouse.slider_mpos.unwrap_or(0),
                },
            },
            session_id: view.session_id,
            window_id: Some(view.window_id),
            pane_id: Some(pane_id),
            ox: 0,
            oy: 0,
            px: event.x,
            py: event.y,
            slider_mpos: state.mouse.slider_mpos.unwrap_or(0),
            on_status: false,
        });
    }

    resolve_window_hit(state, event, view)
}

fn resolve_status_hit(x: u32, line: u32, view: &MouseView<'_>) -> Option<HitResolution> {
    let target = status_range_at(view, x, line).map(|range| &range.target);
    let mut session_id = view.session_id;
    let mut window_id = None;
    let mut pane_id = None;

    let location = match target {
        None => MouseLocation::StatusDefault,
        Some(range_target) => match range_target {
            RangeTarget::None => return None,
            RangeTarget::Left => MouseLocation::StatusLeft,
            RangeTarget::Right => MouseLocation::StatusRight,
            RangeTarget::Pane(id) => {
                let exists =
                    view.panes.iter().any(|pane| pane.id == *id) || view.all_pane_ids.contains(id);
                if !exists {
                    return None;
                }
                pane_id = Some(*id);
                MouseLocation::Status
            }
            RangeTarget::Window(index) => {
                let winlink = view
                    .window_links
                    .iter()
                    .find(|entry| entry.index == *index)?;
                window_id = Some(winlink.window_id);
                MouseLocation::Status
            }
            RangeTarget::Session(id) => {
                let exists = if view.session_ids.is_empty() {
                    *id == view.session_id
                } else {
                    view.session_ids.contains(id)
                };
                if !exists {
                    return None;
                }
                session_id = *id;
                MouseLocation::Status
            }
            RangeTarget::User(_) => MouseLocation::Status,
            RangeTarget::Control(index) => {
                if *index >= CONTROL_COUNT {
                    return None;
                }
                MouseLocation::Control(*index)
            }
        },
    };

    Some(HitResolution {
        location,
        hit: MouseHit::Status {
            line,
            col: x,
            range: target.cloned(),
        },
        session_id,
        window_id,
        pane_id,
        ox: 0,
        oy: 0,
        px: x,
        py: line,
        slider_mpos: 0,
        on_status: true,
    })
}

fn resolve_window_hit(
    state: &RoutingState,
    event: &ClassifiedEvent,
    view: &MouseView<'_>,
) -> Option<HitResolution> {
    let col_rel = event.x;
    let row_rel = match view.status_bar.status_row {
        Some(0) if event.y >= view.status_bar.status_lines => {
            event.y - view.status_bar.status_lines
        }
        Some(at) if at > 0 && event.y >= at => at - 1,
        _ => event.y,
    };

    let (ox, oy, sx, sy) = window_viewport(view);
    if col_rel > sx || row_rel > sy {
        return None;
    }
    let px = col_rel.saturating_add(ox);
    let py = row_rel.saturating_add(oy);

    let last_pane = state
        .mouse
        .last_pane
        .and_then(|id| view.panes.iter().find(|pane| pane.id == id));

    let pane = if event.kind == EventType::Drag && last_pane.is_some() {
        last_pane
    } else {
        find_pane_at(view, px, py)
    };

    let Some(wp) = pane else {
        return Some(HitResolution {
            location: MouseLocation::Empty,
            hit: MouseHit::Empty,
            session_id: view.session_id,
            window_id: Some(view.window_id),
            pane_id: None,
            ox,
            oy,
            px,
            py,
            slider_mpos: 0,
            on_status: false,
        });
    };

    let (location, hit, slider_mpos) = resolve_pane_hit(wp, view, px, py);
    Some(HitResolution {
        location,
        hit,
        session_id: view.session_id,
        window_id: Some(view.window_id),
        pane_id: Some(wp.id),
        ox,
        oy,
        px,
        py,
        slider_mpos,
        on_status: false,
    })
}

fn resolve_pane_hit(
    wp: &PaneView,
    view: &MouseView<'_>,
    px: u32,
    py: u32,
) -> (MouseLocation, MouseHit, u32) {
    let (mut loc, slider_mpos) = check_mouse_in_pane(wp, view, px, py);
    let hit = match loc {
        MouseLocation::Pane => MouseHit::Pane {
            pane: wp.id,
            x: u32::try_from((i64::from(px) - i64::from(wp.x)).max(0)).unwrap_or(0),
            y: u32::try_from((i64::from(py) - i64::from(wp.y)).max(0)).unwrap_or(0),
        },
        MouseLocation::Border => {
            let status = wp.border_status.unwrap_or(view.border_status);
            let control = pane_border_control(wp, view.border_ranges, status, px, py);
            if let Some(index) = control {
                loc = MouseLocation::Control(index);
            }
            MouseHit::Border {
                pane: wp.id,
                control,
            }
        }
        MouseLocation::ScrollbarUp => MouseHit::Scrollbar {
            pane: wp.id,
            part: ScrollbarPart::Up,
        },
        MouseLocation::ScrollbarSlider => MouseHit::Scrollbar {
            pane: wp.id,
            part: ScrollbarPart::Slider {
                position: slider_mpos,
            },
        },
        MouseLocation::ScrollbarDown => MouseHit::Scrollbar {
            pane: wp.id,
            part: ScrollbarPart::Down,
        },
        MouseLocation::Nowhere
        | MouseLocation::Status
        | MouseLocation::StatusLeft
        | MouseLocation::StatusRight
        | MouseLocation::StatusDefault
        | MouseLocation::Empty
        | MouseLocation::Control(_) => MouseHit::Nowhere,
    };
    (loc, hit, slider_mpos)
}

const fn window_viewport(view: &MouseView<'_>) -> (u32, u32, u32, u32) {
    let client_win_h = view.status_bar.window_height;
    if view.client_width >= view.window_width && client_win_h >= view.window_height {
        (0, 0, view.window_width, view.window_height)
    } else {
        (
            view.offset_x,
            view.offset_y,
            view.client_width,
            client_win_h,
        )
    }
}

fn find_pane_at<'a>(view: &'a MouseView<'a>, px: u32, py: u32) -> Option<&'a PaneView> {
    let col = i64::from(px);
    let row = i64::from(py);

    for pane in view.panes {
        if pane.visible && pane.floating && pane_contains(pane, view.scrollbar_position, col, row) {
            return Some(pane);
        }
    }

    if view.border_status == PaneBorderStatus::Top {
        for pane in view.panes {
            if !pane.visible || pane.floating {
                continue;
            }
            let (xoff, yoff, sx, _) = pane_full_size_offset(pane, view.scrollbar_position);
            if col >= xoff && col <= xoff + sx && row == yoff - 1 {
                return Some(pane);
            }
        }
    }

    for pane in view.panes {
        if !pane.visible {
            continue;
        }
        let (xoff, yoff, sx, sy) = pane_full_size_offset(pane, view.scrollbar_position);
        if !pane.floating {
            let y_min = if view.border_status == PaneBorderStatus::Top {
                yoff - 1
            } else {
                yoff
            };
            if col >= xoff && col <= xoff + sx && row >= y_min && row <= yoff + sy {
                return Some(pane);
            }
        } else if pane_contains(pane, view.scrollbar_position, col, row) {
            return Some(pane);
        }
    }
    None
}

fn pane_full_size_offset(pane: &PaneView, sb_pos: ScrollbarPosition) -> (i64, i64, i64, i64) {
    let sb_w = match pane.scrollbar {
        Some(sb) if sb.reserved && !sb.overlay => i64::from(sb.width) + i64::from(sb.pad),
        _ => 0,
    };
    let xoff = match sb_pos {
        ScrollbarPosition::Left => i64::from(pane.x) - sb_w,
        ScrollbarPosition::Right => i64::from(pane.x),
    };
    (
        xoff,
        i64::from(pane.y),
        i64::from(pane.width) + sb_w,
        i64::from(pane.height),
    )
}

fn pane_contains(pane: &PaneView, sb_pos: ScrollbarPosition, x: i64, y: i64) -> bool {
    let (xoff, yoff, sx, sy) = pane_full_size_offset(pane, sb_pos);
    if !pane.floating {
        x >= xoff && x <= xoff + sx && y >= yoff && y <= yoff + sy
    } else if pane.border_lines == PaneBorderLines::None {
        x >= xoff && x < xoff + sx && y >= yoff && y < yoff + sy
    } else {
        x >= xoff - 1 && x <= xoff + sx && y >= yoff - 1 && y <= yoff + sy
    }
}

struct ScrollbarMetrics {
    overlay: bool,
    width: i64,
    pad: i64,
    slider_y: i64,
    slider_h: i64,
}

fn scrollbar_metrics(wp: &PaneView) -> ScrollbarMetrics {
    match wp.scrollbar {
        Some(sb) if sb.visible => {
            let eff_width = if sb.overlay && sb.width > wp.width {
                wp.width
            } else {
                sb.width
            };
            ScrollbarMetrics {
                overlay: sb.overlay,
                width: i64::from(eff_width),
                pad: i64::from(sb.pad),
                slider_y: i64::from(sb.slider_y),
                slider_h: i64::from(sb.slider_h),
            }
        }
        _ => ScrollbarMetrics {
            overlay: false,
            width: 0,
            pad: 0,
            slider_y: 0,
            slider_h: 0,
        },
    }
}

fn check_overlay_scrollbar(
    sb: &ScrollbarMetrics,
    pos: ScrollbarPosition,
    left: i64,
    top: i64,
    width: i64,
    col: i64,
    row: i64,
) -> (MouseLocation, u32) {
    let (sb_start, sb_end) = match pos {
        ScrollbarPosition::Left => (left, left + sb.width - 1),
        ScrollbarPosition::Right => {
            let end = left + width - 1;
            (end - sb.width + 1, end)
        }
    };
    if col >= sb_start && col <= sb_end {
        classify_scrollbar_row(row, top, sb.slider_y, sb.slider_h)
    } else {
        (MouseLocation::Pane, 0)
    }
}

fn check_mouse_in_pane(
    wp: &PaneView,
    view: &MouseView<'_>,
    px: u32,
    py: u32,
) -> (MouseLocation, u32) {
    let col = i64::from(px);
    let row = i64::from(py);
    let left = i64::from(wp.x);
    let top = i64::from(wp.y);
    let width = i64::from(wp.width);
    let height = i64::from(wp.height);
    let sb = scrollbar_metrics(wp);

    if sb.overlay
        && sb.width != 0
        && row >= top
        && row < top + height
        && col >= left
        && col < left + width
    {
        return check_overlay_scrollbar(&sb, view.scrollbar_position, left, top, width, col, row);
    }

    let pane_status = wp.border_status.unwrap_or(view.border_status);
    let pane_status_line = match pane_status {
        PaneBorderStatus::Top => top - 1,
        PaneBorderStatus::Bottom => top + height,
        PaneBorderStatus::Off => -1,
    };
    let mut bdr_left = left - 1;
    if !sb.overlay && view.scrollbar_position == ScrollbarPosition::Left {
        bdr_left -= sb.pad + sb.width;
    }

    let y_in_pane =
        (pane_status != PaneBorderStatus::Off && row != pane_status_line && row != top + height)
            || (top == 0 && row < height)
            || (row >= top && row < top + height);
    let x_in_pane = match view.scrollbar_position {
        ScrollbarPosition::Right => col < left + width + sb.pad + sb.width,
        ScrollbarPosition::Left => col < left + width - sb.pad - sb.width,
    };

    if y_in_pane && x_in_pane {
        let in_sb = match view.scrollbar_position {
            ScrollbarPosition::Right => {
                col >= left + width + sb.pad && col < left + width + sb.pad + sb.width
            }
            ScrollbarPosition::Left => col >= left - sb.pad - sb.width && col < left - sb.pad,
        };
        if in_sb {
            return classify_scrollbar_row(row, top, sb.slider_y, sb.slider_h);
        }
        if wp.floating
            && wp.border_lines != PaneBorderLines::None
            && (col == bdr_left || row == top - 1 || row == top + height)
        {
            return (MouseLocation::Border, 0);
        }
        return (MouseLocation::Pane, 0);
    }

    if check_pane_borders(wp, view, col, row) {
        return (MouseLocation::Border, 0);
    }
    (MouseLocation::Nowhere, 0)
}

fn classify_scrollbar_row(
    row: i64,
    top: i64,
    slider_y: i64,
    slider_h: i64,
) -> (MouseLocation, u32) {
    let sl_top = top + slider_y;
    let sl_bottom = sl_top + slider_h - 1;
    if row < sl_top {
        (MouseLocation::ScrollbarUp, 0)
    } else if row <= sl_bottom {
        let pos = u32::try_from(row - sl_top).unwrap_or(0);
        (MouseLocation::ScrollbarSlider, pos)
    } else {
        (MouseLocation::ScrollbarDown, 0)
    }
}

fn check_pane_borders(wp: &PaneView, view: &MouseView<'_>, col: i64, row: i64) -> bool {
    for fwp in view.panes {
        if !fwp.visible {
            continue;
        }
        if fwp.floating && fwp.border_lines == PaneBorderLines::None {
            continue;
        }
        let f_sb = match fwp.scrollbar {
            Some(sb) if sb.reserved && !sb.overlay => i64::from(sb.width) + i64::from(sb.pad),
            _ => 0,
        };
        let left = i64::from(fwp.x);
        let top = i64::from(fwp.y);
        let width = i64::from(fwp.width);
        let height = i64::from(fwp.height);
        let bdr_top = top - 1;
        let bdr_bottom = top + height;
        let (bdr_left, bdr_right) = match view.scrollbar_position {
            ScrollbarPosition::Left => (left - 1 - f_sb, left + width),
            ScrollbarPosition::Right => (left - 1, left + width + f_sb),
        };
        if row >= bdr_top && row <= bdr_bottom {
            if col == bdr_right {
                return true;
            }
            if wp.floating && col == bdr_left {
                return true;
            }
        }
        if col >= bdr_left && col <= left + width && (row == bdr_bottom || row == bdr_top) {
            return true;
        }
    }
    false
}

fn pane_border_control(
    wp: &PaneView,
    all_ranges: &[ClickableRange],
    border_status: PaneBorderStatus,
    px: u32,
    py: u32,
) -> Option<u8> {
    let status_line = match border_status {
        PaneBorderStatus::Off => return None,
        PaneBorderStatus::Top => i64::from(wp.y) - 1,
        PaneBorderStatus::Bottom => i64::from(wp.y) + i64::from(wp.height),
    };
    if i64::from(py) != status_line {
        return None;
    }
    let col = u32::try_from(i64::from(px) - (i64::from(wp.x) + 2)).ok()?;
    let start = wp.border_ranges_start as usize;
    let end = start.checked_add(wp.border_ranges_len as usize)?;
    let ranges = all_ranges.get(start..end)?;
    let range = ranges
        .iter()
        .find(|range| col >= range.start && col < range.end)?;
    match range.target {
        RangeTarget::Control(index) if index < CONTROL_COUNT => Some(index),
        _ => None,
    }
}

fn update_click_sequence(
    state: &mut RoutingState,
    classified: &mut ClassifiedEvent,
    resolved: &HitResolution,
    encoded: EncodedMouse,
    now_ms: u64,
) {
    if !matches!(
        classified.kind,
        EventType::Down | EventType::SecondClick | EventType::TripleClick
    ) {
        return;
    }

    if classified.kind != EventType::Down
        && (encoded.b != state.mouse.click_button
            || resolved.location != state.mouse.click_loc
            || resolved.pane_id != state.mouse.click_pane)
    {
        classified.kind = EventType::Down;
        state.mouse.click_stage = ClickStage::DoubleClick;
    }

    if classified.kind != EventType::TripleClick {
        state.mouse.click_event = Some(pending_from_encoded(encoded));
        state.mouse.click_button = encoded.b;
        state.mouse.click_loc = resolved.location;
        state.mouse.click_pane = resolved.pane_id;
        state.mouse.click_deadline_ms = Some(now_ms.saturating_add(CLICK_TIMEOUT_MS));
    }
}

fn finalize_mouse_key(
    state: &mut RoutingState,
    classified: &ClassifiedEvent,
    resolved: &HitResolution,
    view: &MouseView<'_>,
) -> KeyCode {
    let mut key = KeyCode::UNKNOWN;

    if classified.kind == EventType::Move && resolved.location == MouseLocation::Pane {
        key = KeyCode::from_raw(MOUSEMOVE_PANE);
    }

    if classified.kind == EventType::Drag {
        if state.mouse.drag_capture {
            key = KeyCode::from_raw(DRAGGING);
        }
        if state.mouse.drag_flag == 0 {
            if state.mouse.drag_status {
                state.mouse.drag_x = classified.x;
                state.mouse.drag_y = classified.y;
            } else {
                state.mouse.drag_x = resolved.px;
                state.mouse.drag_y = resolved.py;
            }
        }
        state.mouse.drag_flag = (classified.b & MOUSE_MASK_BUTTONS) + 1;
        if !state.mouse.drag_status
            && state.mouse.last_pane.is_none()
            && let Some(wp) = find_pane_at(view, resolved.px, resolved.py)
        {
            state.mouse.last_pane = Some(wp.id);
        }
        if !state.mouse.scrolling && resolved.location == MouseLocation::ScrollbarSlider {
            state.mouse.scrolling = true;
            let mpos = if view.status_bar.status_row == Some(0) {
                resolved
                    .slider_mpos
                    .saturating_add(view.status_bar.status_lines)
            } else {
                resolved.slider_mpos
            };
            state.mouse.slider_mpos = Some(mpos);
        }
    }

    if key == KeyCode::UNKNOWN {
        return make_mouse_key(classified.kind, classified.b, resolved.location);
    }

    apply_modifiers(key, classified.b)
}

fn make_mouse_key(kind: EventType, b: u32, location: MouseLocation) -> KeyCode {
    let button_number = match b & MOUSE_MASK_BUTTONS {
        MOUSE_BUTTON_1 => 1u64,
        MOUSE_BUTTON_2 => 2,
        MOUSE_BUTTON_3 => 3,
        MOUSE_BUTTON_6 => 6,
        MOUSE_BUTTON_7 => 7,
        MOUSE_BUTTON_8 => 8,
        MOUSE_BUTTON_9 => 9,
        MOUSE_BUTTON_10 => 10,
        MOUSE_BUTTON_11 => 11,
        _ => 0,
    };
    let raw = (kind.raw_code() << 32) | (button_number << 8) | location.raw_code();
    apply_modifiers(KeyCode::from_raw(raw), b)
}

const fn apply_modifiers(key: KeyCode, b: u32) -> KeyCode {
    let mut raw = key.raw();
    if (b & MOUSE_MASK_META) != 0 {
        raw |= META;
    }
    if (b & MOUSE_MASK_CTRL) != 0 {
        raw |= CTRL;
    }
    if (b & MOUSE_MASK_SHIFT) != 0 {
        raw |= SHIFT;
    }
    KeyCode::from_raw(raw)
}

fn resolve_target_pane(
    resolved: &HitResolution,
    view: &MouseView<'_>,
) -> Option<WindowPaneSummary> {
    if let Some(pane_id) = resolved.pane_id {
        return view
            .panes
            .iter()
            .find(|pane| pane.id == pane_id)
            .map(WindowPaneSummary::from_pane_view);
    }
    if let Some(window_id) = resolved.window_id
        && window_id != view.window_id
    {
        return view
            .window_links
            .iter()
            .find(|entry| entry.window_id == window_id)
            .and_then(|entry| entry.active_pane);
    }
    let current = view
        .active_pane
        .and_then(|id| view.panes.iter().find(|pane| pane.id == id))
        .map(WindowPaneSummary::from_pane_view);
    if current.is_some() {
        return current;
    }
    if resolved.window_id == Some(view.window_id) {
        return view
            .window_links
            .iter()
            .find(|entry| entry.window_id == view.window_id)
            .and_then(|entry| entry.active_pane);
    }
    None
}

fn active_pane_summary(view: &MouseView<'_>) -> Option<WindowPaneSummary> {
    let current = view
        .active_pane
        .and_then(|id| view.panes.iter().find(|pane| pane.id == id))
        .map(WindowPaneSummary::from_pane_view);
    if current.is_some() {
        return current;
    }
    view.window_links
        .iter()
        .find(|entry| entry.window_id == view.window_id)
        .and_then(|entry| entry.active_pane)
}

fn compute_format_vars(
    m: EncodedMouse,
    resolved: &HitResolution,
    target_pane: Option<WindowPaneSummary>,
    view: &MouseView<'_>,
) -> MouseFormatVars {
    let mouse_pane = target_pane.map(|pane| pane.id);
    let pane_modes = target_pane
        .or_else(|| active_pane_summary(view))
        .map(|pane| pane.mouse_modes);

    let on_status_line = status_line_for_y(&view.status_bar, m.y);
    let pane_coords =
        target_pane.and_then(|pane| mouse_at_pane(pane, m, resolved, &view.status_bar));

    let (mouse_x, mouse_y) = match pane_coords {
        Some((x, y)) => (Some(x), Some(y)),
        None => match on_status_line {
            Some(line) => (Some(m.x), Some(line)),
            None => (None, None),
        },
    };

    let mouse_status_range = on_status_line
        .and_then(|line| status_range_at(view, m.x, line))
        .and_then(range_target_to_var);

    MouseFormatVars {
        mouse_x,
        mouse_y,
        mouse_pane,
        mouse_status_line: on_status_line,
        mouse_status_range,
        pane_modes,
    }
}

fn mouse_at_pane(
    pane: WindowPaneSummary,
    m: EncodedMouse,
    resolved: &HitResolution,
    status_bar: &StatusBarLayout,
) -> Option<(u32, u32)> {
    let ox = if resolved.on_status { 0 } else { resolved.ox };
    let oy = if resolved.on_status { 0 } else { resolved.oy };
    let x = i64::from(m.x) + i64::from(ox);
    let mut y = i64::from(m.y) + i64::from(oy);
    if status_bar.status_row == Some(0) && y >= i64::from(status_bar.status_lines) {
        y -= i64::from(status_bar.status_lines);
    }
    let px = i64::from(pane.x);
    let py = i64::from(pane.y);
    let right = px + i64::from(pane.width);
    let bottom = py + i64::from(pane.height);
    if x < px || x >= right || y < py || y >= bottom {
        return None;
    }
    Some((u32::try_from(x - px).ok()?, u32::try_from(y - py).ok()?))
}

const fn status_line_for_y(status_bar: &StatusBarLayout, y: u32) -> Option<u32> {
    match status_bar.status_row {
        Some(0) if y < status_bar.status_lines => Some(y),
        Some(at) if at > 0 && y >= at => Some(y - at),
        _ => None,
    }
}

fn status_range_at<'a>(view: &'a MouseView<'a>, x: u32, line: u32) -> Option<&'a ClickableRange> {
    let ranges = view.status_ranges.get(line as usize)?;
    ranges
        .iter()
        .find(|range| x >= range.start && x < range.end)
}

fn range_target_to_var(range: &ClickableRange) -> Option<MouseStatusRange> {
    match range.target {
        RangeTarget::None => None,
        RangeTarget::Left => Some(MouseStatusRange::Left),
        RangeTarget::Right => Some(MouseStatusRange::Right),
        RangeTarget::Pane(_) => Some(MouseStatusRange::Pane),
        RangeTarget::Window(_) => Some(MouseStatusRange::Window),
        RangeTarget::Session(_) => Some(MouseStatusRange::Session),
        RangeTarget::User(name) => Some(MouseStatusRange::User(name)),
        RangeTarget::Control(_) => Some(MouseStatusRange::Control),
    }
}

const fn is_drag_bits(b: u32) -> bool {
    (b & MOUSE_MASK_DRAG) != 0
}

const fn is_release_bits(b: u32) -> bool {
    (b & MOUSE_MASK_BUTTONS) == MOUSE_RELEASE_CODE
}

const fn is_wheel_bits(b: u32) -> bool {
    let buttons = b & MOUSE_MASK_BUTTONS;
    buttons == MOUSE_WHEEL_UP || buttons == MOUSE_WHEEL_DOWN
}

const fn stops_drag(kind: EventType) -> bool {
    !matches!(
        kind,
        EventType::Drag
            | EventType::WheelUp
            | EventType::WheelDown
            | EventType::DoubleClick
            | EventType::TripleClick
    )
}

fn unknown_outcome(state: RoutingState, view: &MouseView<'_>) -> MouseOutcome {
    let next_deadline_ms = state.next_deadline_ms();
    MouseOutcome {
        key: KeyCode::UNKNOWN,
        location: MouseLocation::Nowhere,
        hit: MouseHit::Nowhere,
        target_pane: None,
        target_window: None,
        target_session: view.session_id,
        raw_pane: None,
        raw_window: None,
        vars: MouseFormatVars::default(),
        ignore_for_pane: false,
        state,
        next_deadline_ms,
    }
}
