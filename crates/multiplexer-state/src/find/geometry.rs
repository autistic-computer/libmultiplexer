use multiplexer_layout::{Layout, PaneKey, ScrollbarReserve};

use crate::{
    ids::{PaneId, PaneSlot, WindowSlot},
    state::{BorderStatus, PaneFlags, PaneRecord, State, WindowRecord},
};

/// Cardinal direction for [`resolve_neighbor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reach {
    left: i64,
    width: i64,
    shown_left: i64,
    shown_width: i64,
    top: i64,
    height: i64,
}

impl Reach {
    pub(crate) fn new(
        cell: (i64, i64, i64, i64),
        reserve: ScrollbarReserve,
        scrollbar_columns: u32,
    ) -> Self {
        let (x, top, cell_width, height) = cell;
        let columns = match reserve {
            ScrollbarReserve::Off => 0,
            ScrollbarReserve::Left | ScrollbarReserve::Right => i64::from(scrollbar_columns),
        };
        let squeezed = cell_width - columns < 1;
        let shown_width = if squeezed { 1 } else { cell_width - columns };
        let shown_left = match reserve {
            ScrollbarReserve::Off | ScrollbarReserve::Right => x,
            ScrollbarReserve::Left if squeezed => x + cell_width - 1,
            ScrollbarReserve::Left => x + columns,
        };
        let left = match reserve {
            ScrollbarReserve::Off | ScrollbarReserve::Right => x,
            ScrollbarReserve::Left => shown_left - columns,
        };
        Self {
            left,
            width: shown_width + columns,
            shown_left,
            shown_width,
            top,
            height,
        }
    }

    pub(crate) fn in_layout(layout: &Layout, pane: PaneKey) -> Option<Self> {
        let rect = layout.pane_signed_rect(pane)?;
        Some(Self::new(
            (
                i64::from(rect.x),
                i64::from(rect.y),
                i64::from(rect.width),
                i64::from(rect.height),
            ),
            layout.pane_reserve().scrollbars,
            layout.pane_scrollbar(pane).unwrap_or(0),
        ))
    }

    fn of_pane(layout: Option<&Layout>, pane: &PaneRecord) -> Self {
        let cell = (
            i64::from(pane.full.x),
            i64::from(pane.full.y),
            i64::from(pane.full.width),
            i64::from(pane.full.height),
        );
        let (reserve, columns) = layout.map_or((ScrollbarReserve::Off, 0), |layout| {
            (
                layout.pane_reserve().scrollbars,
                layout
                    .pane_scrollbar(PaneKey::new(pane.id.raw()))
                    .unwrap_or(0),
            )
        });
        Self::new(cell, reserve, columns)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Position {
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

pub(crate) fn resolve_position_slot(
    state: &State,
    window_slot: WindowSlot,
    text: &[u8],
) -> Option<PaneSlot> {
    let position = parse_position_word(text)?;
    let window = state.window_record(window_slot);
    let (x, y) = position_point(window, position);
    active_at(state, window, x, y)
}

pub(crate) fn resolve_neighbor_slot(
    state: &State,
    window_slot: WindowSlot,
    source_slot: PaneSlot,
    direction: Direction,
) -> Option<PaneSlot> {
    let window = state.window_record(window_slot);
    let layout = state.window_layout(window_slot);
    let source = Reach::of_pane(layout, state.pane_record(source_slot));
    let mut best: Option<(PaneSlot, u32)> = None;
    let mut cursor = Some(window.first_pane);
    while let Some(candidate_slot) = cursor {
        let candidate = state.pane_record(candidate_slot);
        if candidate_slot != source_slot
            && is_adjacent(window, source, direction, Reach::of_pane(layout, candidate))
        {
            let better = match best {
                None => true,
                Some((_, best_point)) => best_point < candidate.active_point,
            };
            if better {
                best = Some((candidate_slot, candidate.active_point));
            }
        }
        cursor = candidate.next_in_window;
    }
    best.map(|(slot, _)| slot)
}

/// Resolve a tmux pane position word inside `window_id`.
///
/// Accepts the eight ASCII case-insensitive words `top`, `bottom`, `left`,
/// `right`, `top-left`, `top-right`, `bottom-left` and `bottom-right`. Adjusts
/// the probe point for top and bottom [`BorderStatus`], checks a modal pane
/// first, then floating panes in z-order, then visible panes in z-order.
/// Returns `None` if `window_id` does not exist, `text` is not a position word
/// or no visible pane covers the probed cell.
///
/// [`BorderStatus`]: crate::BorderStatus
///
/// ```
/// use multiplexer_state::find::resolve_position;
/// # use multiplexer_layout::SplitAxis;
/// # use multiplexer_state::{
/// #     DetachMode, Limits, NewSessionSpec, SplitPaneSpec, State,
/// # };
/// # let mut state = State::try_new(Limits {
/// #     sessions: 4,
/// #     windows: 4,
/// #     links: 4,
/// #     panes: 4,
/// #     panes_per_window: 4,
/// #     queue_depth: 4,
/// # })?;
/// # let sid = state.allocate_session_id()?;
/// # let wid = state.allocate_window_id()?;
/// # let left = state.allocate_pane_id()?;
/// # state.commit_new_session(NewSessionSpec {
/// #     id: sid,
/// #     name: b"work".to_vec(),
/// #     window_id: wid,
/// #     window_name: b"edit".to_vec(),
/// #     pane_id: left,
/// #     pid: 1,
/// #     width: 80,
/// #     height: 24,
/// #     now_ms: 1,
/// # })?;
/// # let right = state.allocate_pane_id()?;
/// # state.commit_split_pane(SplitPaneSpec {
/// #     window: wid,
/// #     target_pane: left,
/// #     axis: SplitAxis::LeftRight,
/// #     new_pane: right,
/// #     pid: 2,
/// #     detach: DetachMode::Detached,
/// # })?;
///
/// assert_eq!(resolve_position(&state, wid, b"left"), Some(left));
/// assert_eq!(resolve_position(&state, wid, b"RIGHT"), Some(right));
/// assert_eq!(resolve_position(&state, wid, b"center"), None);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn resolve_position(state: &State, window_id: crate::WindowId, text: &[u8]) -> Option<PaneId> {
    let window_slot = state.find_window_slot_by_id(window_id)?;
    let pane_slot = resolve_position_slot(state, window_slot, text)?;
    Some(state.pane_record(pane_slot).id)
}

/// Find the pane adjacent to `source_pane` in `direction`.
///
/// Matches any other pane in `window_id` sharing the adjacent border edge and
/// overlapping on the perpendicular axis, wrapping across the window edge when
/// `source_pane` sits on a boundary. When several panes border that edge, picks
/// the one with the highest `active_point` (most recently active). Returns
/// `None` if `window_id` or `source_pane` is absent or no other pane is
/// adjacent.
///
/// ```
/// use multiplexer_state::find::{Direction, resolve_neighbor};
/// # use multiplexer_layout::SplitAxis;
/// # use multiplexer_state::{
/// #     DetachMode, Limits, NewSessionSpec, SplitPaneSpec, State,
/// # };
/// # let mut state = State::try_new(Limits {
/// #     sessions: 4,
/// #     windows: 4,
/// #     links: 4,
/// #     panes: 4,
/// #     panes_per_window: 4,
/// #     queue_depth: 4,
/// # })?;
/// # let sid = state.allocate_session_id()?;
/// # let wid = state.allocate_window_id()?;
/// # let left = state.allocate_pane_id()?;
/// # state.commit_new_session(NewSessionSpec {
/// #     id: sid,
/// #     name: b"work".to_vec(),
/// #     window_id: wid,
/// #     window_name: b"edit".to_vec(),
/// #     pane_id: left,
/// #     pid: 1,
/// #     width: 80,
/// #     height: 24,
/// #     now_ms: 1,
/// # })?;
/// # let right = state.allocate_pane_id()?;
/// # state.commit_split_pane(SplitPaneSpec {
/// #     window: wid,
/// #     target_pane: left,
/// #     axis: SplitAxis::LeftRight,
/// #     new_pane: right,
/// #     pid: 2,
/// #     detach: DetachMode::Detached,
/// # })?;
///
/// assert_eq!(
///     resolve_neighbor(&state, wid, left, Direction::Right),
///     Some(right),
/// );
/// assert_eq!(
///     resolve_neighbor(&state, wid, left, Direction::Left),
///     Some(right),
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn resolve_neighbor(
    state: &State,
    window_id: crate::WindowId,
    source_pane: PaneId,
    direction: Direction,
) -> Option<PaneId> {
    let window_slot = state.find_window_slot_by_id(window_id)?;
    let source_slot = state.find_pane_in_window(window_slot, source_pane)?;
    let pane_slot = resolve_neighbor_slot(state, window_slot, source_slot, direction)?;
    Some(state.pane_record(pane_slot).id)
}

fn parse_position_word(text: &[u8]) -> Option<Position> {
    const TABLE: [(&[u8], Position); 8] = [
        (b"top", Position::Top),
        (b"bottom", Position::Bottom),
        (b"left", Position::Left),
        (b"right", Position::Right),
        (b"top-left", Position::TopLeft),
        (b"top-right", Position::TopRight),
        (b"bottom-left", Position::BottomLeft),
        (b"bottom-right", Position::BottomRight),
    ];
    for &(word, position) in &TABLE {
        if text.eq_ignore_ascii_case(word) {
            return Some(position);
        }
    }
    None
}

fn position_point(window: &WindowRecord, position: Position) -> (i64, i64) {
    let mid_x = i64::from(window.width.div_euclid(2));
    let mid_y = i64::from(window.height.div_euclid(2));
    let right = i64::from(window.width) - 1;
    let top = match window.border_status {
        BorderStatus::Top => 1_i64,
        BorderStatus::Off | BorderStatus::Bottom => 0_i64,
    };
    let bottom = i64::from(window.height)
        - match window.border_status {
            BorderStatus::Bottom => 2_i64,
            BorderStatus::Off | BorderStatus::Top => 1_i64,
        };
    match position {
        Position::Top => (mid_x, top),
        Position::Bottom => (mid_x, bottom),
        Position::Left => (0, mid_y),
        Position::Right => (right, mid_y),
        Position::TopLeft => (0, top),
        Position::TopRight => (right, top),
        Position::BottomLeft => (0, bottom),
        Position::BottomRight => (right, bottom),
    }
}

fn active_at(state: &State, window: &WindowRecord, x: i64, y: i64) -> Option<PaneSlot> {
    if let Some(modal_slot) = window.modal_pane {
        let modal = state.pane_record(modal_slot);
        return pane_contains(BorderStatus::Off, x, y, modal).then_some(modal_slot);
    }
    for &pane_slot in &window.z_order {
        let pane = state.pane_record(pane_slot);
        if pane.flags.contains(PaneFlags::FLOATING) && pane_contains(BorderStatus::Off, x, y, pane)
        {
            return Some(pane_slot);
        }
    }
    if window.border_status == BorderStatus::Top {
        for &pane_slot in &window.z_order {
            let pane = state.pane_record(pane_slot);
            if top_status_hit(x, y, pane) {
                return Some(pane_slot);
            }
        }
    }
    for &pane_slot in &window.z_order {
        let pane = state.pane_record(pane_slot);
        if pane_contains(window.border_status, x, y, pane) {
            return Some(pane_slot);
        }
    }
    None
}

fn pane_contains(status: BorderStatus, x: i64, y: i64, pane: &PaneRecord) -> bool {
    if !pane.flags.contains(PaneFlags::VISIBLE) {
        return false;
    }
    let full = pane.full;
    let rx = i64::from(full.x);
    let ry = i64::from(full.y);
    let right = rx + i64::from(full.width);
    let bottom = ry + i64::from(full.height);
    let floating = pane.flags.contains(PaneFlags::FLOATING);
    let borderless = pane.flags.contains(PaneFlags::BORDERLESS);
    if floating && borderless {
        return rx <= x && x < right && ry <= y && y < bottom;
    }
    let left = if floating { rx - 1 } else { rx };
    let top = if floating || status == BorderStatus::Top {
        ry - 1
    } else {
        ry
    };
    left <= x && unsigned_le(x, right) && top <= y && unsigned_le(y, bottom)
}

fn top_status_hit(x: i64, y: i64, pane: &PaneRecord) -> bool {
    if !pane.flags.contains(PaneFlags::VISIBLE) || pane.flags.contains(PaneFlags::FLOATING) {
        return false;
    }
    let full = pane.full;
    let rx = i64::from(full.x);
    let ry = i64::from(full.y);
    rx <= x && unsigned_le(x, rx + i64::from(full.width)) && y == ry - 1
}

fn unsigned_le(a: i64, b: i64) -> bool {
    const MODULUS: i64 = 1_i64 << 32;
    a.rem_euclid(MODULUS) <= b.rem_euclid(MODULUS)
}

fn cross_matches(lo: i64, hi: i64, start: i64, last: i64) -> bool {
    (start < lo && hi < last) || (lo <= start && start <= hi) || (lo <= last && last <= hi)
}

pub(crate) fn is_adjacent(
    window: &WindowRecord,
    source: Reach,
    direction: Direction,
    candidate: Reach,
) -> bool {
    let candidate_right = candidate.left + candidate.width;
    let candidate_bottom = candidate.top + candidate.height;
    match direction {
        Direction::Up => {
            let first_row = i64::from(window.border_status == BorderStatus::Top);
            let wrap_edge =
                i64::from(window.height) + i64::from(window.border_status != BorderStatus::Bottom);
            let edge = if source.top == first_row {
                wrap_edge
            } else {
                source.top
            };
            candidate_bottom + 1 == edge
                && cross_matches(
                    source.left,
                    source.left + source.width,
                    candidate.left,
                    candidate_right - 1,
                )
        }
        Direction::Down => {
            let next_row = source.top + source.height + 1;
            let past_last =
                i64::from(window.height) - i64::from(window.border_status == BorderStatus::Bottom);
            let first_row = i64::from(window.border_status == BorderStatus::Top);
            let edge = if past_last <= next_row {
                first_row
            } else {
                next_row
            };
            candidate.top == edge
                && cross_matches(
                    source.shown_left,
                    source.shown_left + source.shown_width,
                    candidate.left,
                    candidate_right - 1,
                )
        }
        Direction::Left => {
            let edge = if source.left == 0 {
                i64::from(window.width) + 1
            } else {
                source.left
            };
            candidate_right + 1 == edge
                && cross_matches(
                    source.top,
                    source.top + source.height,
                    candidate.top,
                    candidate_bottom - 1,
                )
        }
        Direction::Right => {
            let next_col = source.left + source.width + 1;
            let edge = if i64::from(window.width) <= next_col {
                0_i64
            } else {
                next_col
            };
            candidate.left == edge
                && cross_matches(
                    source.top,
                    source.top + source.height,
                    candidate.top,
                    candidate_bottom - 1,
                )
        }
    }
}
