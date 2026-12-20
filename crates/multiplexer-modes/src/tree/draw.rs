use crate::tree::format_render::{
    Cell, cells_to_trimmed_bytes, draw_into_row, format_width, render_trimmed_text,
};
use crate::tree::limits::DEPTH_MAX;
use crate::tree::sort::{SortDirection, SortOrder};
use crate::tree::users::{
    Align, ChooserKind, DrawAsParent, ItemId, ItemPayload, PreviewMode, PreviewView,
};

const INDENT_SPACE: &[u8] = b"    ";
const INDENT_PIPE: &[u8] = "\u{2502}   ".as_bytes();
const BRANCH_MID: &[u8] = "\u{251c}\u{2500}\u{2192} ".as_bytes();
const BRANCH_LAST: &[u8] = "\u{2514}\u{2500}\u{2192} ".as_bytes();

/// Layout fix applied where tmux has a bug on short panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TreeFix {
    /// Customize mode on a pane `2..=12` rows tall, where tmux's fixed 12-row
    /// preview leaves the list height at zero. Hides the preview and shows the
    /// list instead.
    CustomizeShortScreenBlank,
    /// [`PreviewMode::Big`] on a 1-row pane, where tmux clamps list height to
    /// `2` and wraps `1 - 2` unsigned. Clamps list height to `1` with no
    /// preview.
    BigPreviewOneRowWraps,
}

impl TreeFix {
    /// Returns the stable identifier for this fix.
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::CustomizeShortScreenBlank => "modes.tree-customize-short-screen-blank",
            Self::BigPreviewOneRowWraps => "modes.tree-big-preview-one-row-wraps",
        }
    }
}

/// Visible child-slot window inside a `choose-tree` preview strip.
///
/// Each child slot (a session's windows or a window's panes) requires at least
/// 24 cells when scrolling is active. `start..end` is the 0-based half-open
/// range of slots to draw out of `total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PreviewScroll {
    /// First visible child slot index, inclusive.
    pub start: u32,
    /// End of the visible child slot range, exclusive.
    pub end: u32,
    pub total: u32,
    /// Clamped horizontal scroll delta from the active child's default window.
    pub offset: i32,
    /// Whether the 3-cell left scroll arrow fits and should be drawn.
    pub has_left: bool,
    /// Whether the 3-cell right scroll arrow fits and should be drawn.
    pub has_right: bool,
}

/// Cell rectangle in 0-based pane coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Prefix marker drawn before an item's name to show expand state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExpandMarker {
    /// Empty (`""`), for leaves in a flat sibling group with no expandable
    /// peers.
    None,
    /// Two spaces (`"  "`), for leaves that share a level with expandable
    /// siblings.
    Blank,
    /// `"+ "`, for a collapsed node with children.
    Collapsed,
    /// `"- "`, for an expanded node with children.
    Expanded,
}

impl ExpandMarker {
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::None => b"",
            Self::Blank => b"  ",
            Self::Collapsed => b"+ ",
            Self::Expanded => b"- ",
        }
    }
}

/// One rendered row in a [`TreeView`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisibleRow {
    pub id: ItemId,
    pub line_index: u32,
    pub depth: u32,
    /// Formatted shortcut key name without parentheses, if this row has one.
    pub shortcut: Option<Vec<u8>>,
    /// Width reserved for the `(key) ` column across all visible rows, in
    /// cells.
    pub key_column_width: u32,
    /// UTF-8 box-drawing indent bytes (empty at depth `0`).
    pub indent: Vec<u8>,
    pub expand_marker: ExpandMarker,
    pub name: Vec<u8>,
    /// `name` padded to the widest aligned sibling at the same depth.
    pub aligned_name: Vec<u8>,
    pub tagged: bool,
    /// Whether the item carries display text after `name: `.
    pub has_text: bool,
    /// Item text rendered into the remaining width with trailing spaces
    /// removed.
    pub trimmed_text: Vec<u8>,
    /// Whole row rendered to the view width with style tags stripped and
    /// trailing spaces removed.
    pub rendered: Vec<u8>,
    pub is_current: bool,
}

/// Layout geometry for a [`Tree`] at a given pane size, computed without
/// allocating.
///
/// Returned by [`Tree::layout_metrics`] for renderers that draw styled rows
/// from [`Tree::visible_line_ref`] instead of building a [`TreeView`].
///
/// [`Tree`]: crate::tree::Tree
/// [`Tree::layout_metrics`]: crate::tree::Tree::layout_metrics
/// [`Tree::visible_line_ref`]: crate::tree::Tree::visible_line_ref
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeLayoutMetrics {
    pub width: u32,
    pub height: u32,
    /// Rows allocated to the item list; the rest belongs to the preview box.
    pub tree_height: u32,
    pub offset: u32,
    /// First visible line index in the viewport, inclusive (equals `offset`).
    pub row_start: u32,
    /// End of the visible line range in the viewport, exclusive.
    pub row_end: u32,
    /// Width reserved for the `(key) ` column across all visible rows, in
    /// cells.
    pub key_column_width: u32,
    /// Widest aligned item name byte length at each depth (`0..=DEPTH_MAX`).
    pub align_widths: [u32; DEPTH_MAX as usize + 1],
    /// Outer preview border rectangle, or `None` when the preview is hidden or
    /// does not fit.
    pub preview_box: Option<Rect>,
    /// Inner preview content rectangle inside `preview_box`.
    pub preview_inner: Option<Rect>,
    /// Horizontal child-slot window for `choose-tree` previews in
    /// [`PreviewView::Preview`] mode.
    pub preview_scroll: Option<PreviewScroll>,
    pub fix: Option<TreeFix>,
}

/// Borrowed data for one visible line, returned by [`Tree::visible_line_ref`].
///
/// [`Tree::visible_line_ref`]: crate::tree::Tree::visible_line_ref
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibleLineRef<'a> {
    pub id: ItemId,
    pub line_index: u32,
    pub depth: u32,
    /// Whether this line is the last sibling under its parent.
    pub last: bool,
    /// Whether no sibling at this level has children (omits the expand
    /// column).
    pub flat: bool,
    /// Whether the parent line is the last sibling at its own level.
    pub parent_last: bool,
    pub has_children: bool,
    pub expanded: bool,
    pub tagged: bool,
    pub align: Align,
    pub draw_as_parent: DrawAsParent,
    /// Parent item name, used for the preview title under
    /// [`DrawAsParent::Parent`].
    pub parent_name: Option<&'a [u8]>,
    /// Formatted shortcut key name without parentheses, if any.
    pub shortcut: Option<&'a [u8]>,
    pub name: &'a [u8],
    pub text: Option<&'a [u8]>,
    pub payload: &'a ItemPayload,
    pub is_current: bool,
}

/// Rendered snapshot of a [`Tree`] at a given width and height.
///
/// Returned by [`Tree::view`], which allocates plain-text rendered rows with
/// tmux style tags stripped. For styled rendering without row allocation, use
/// [`Tree::layout_metrics`] and [`Tree::visible_line_ref`].
///
/// [`Tree`]: crate::tree::Tree
/// [`Tree::view`]: crate::tree::Tree::view
/// [`Tree::layout_metrics`]: crate::tree::Tree::layout_metrics
/// [`Tree::visible_line_ref`]: crate::tree::Tree::visible_line_ref
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeView {
    pub width: u32,
    pub height: u32,
    /// Rows allocated to the item list; the rest belongs to the preview box.
    pub tree_height: u32,
    pub offset: u32,
    pub rows: Vec<VisibleRow>,
    /// Outer preview border rectangle, or `None` when the preview is hidden or
    /// does not fit.
    pub preview_box: Option<Rect>,
    /// Inner preview content rectangle inside `preview_box`.
    pub preview_inner: Option<Rect>,
    /// Preview box header (`" name (sort: ...) ..."`), or `None` when no
    /// preview is shown or the header does not fit.
    pub preview_title: Option<Vec<u8>>,
    /// Horizontal child-slot window for `choose-tree` previews in
    /// [`PreviewView::Preview`] mode.
    pub preview_scroll: Option<PreviewScroll>,
    pub help_visible: bool,
    pub fix: Option<TreeFix>,
}

pub(crate) struct LineDrawInfo<'a> {
    pub(crate) id: ItemId,
    pub(crate) line_index: u32,
    pub(crate) depth: u32,
    pub(crate) last: bool,
    pub(crate) flat: bool,
    pub(crate) parent_last: bool,
    pub(crate) has_children: bool,
    pub(crate) expanded: bool,
    pub(crate) tagged: bool,
    pub(crate) align: Align,
    pub(crate) draw_as_parent: DrawAsParent,
    pub(crate) parent_name: Option<&'a [u8]>,
    pub(crate) shortcut: Option<&'a [u8]>,
    pub(crate) name: &'a [u8],
    pub(crate) text: Option<&'a [u8]>,
}

pub(crate) struct PreviewRenderState<'a> {
    pub(crate) kind: ChooserKind,
    pub(crate) preview: PreviewMode,
    pub(crate) preview_view: PreviewView,
    pub(crate) preview_offset: i32,
    pub(crate) preview_children: Option<(u32, u32)>,
    pub(crate) sort_order: Option<SortOrder>,
    pub(crate) sort_direction: SortDirection,
    pub(crate) has_filter: bool,
    pub(crate) no_matches: bool,
    pub(crate) help_visible: bool,
    pub(crate) current: u32,
    pub(crate) offset: u32,
    pub(crate) tree_height: u32,
    pub(crate) lines: &'a [LineDrawInfo<'a>],
}

pub(crate) fn compute_tree_height(
    kind: ChooserKind,
    preview: PreviewMode,
    screen_height: u32,
    line_count: u32,
) -> (u32, Option<TreeFix>) {
    if preview == PreviewMode::Off {
        return (screen_height, None);
    }
    let mut fix = None;
    let mut height = if let Some(fixed) = kind.fixed_preview_height() {
        if fixed < screen_height {
            screen_height - fixed
        } else {
            if screen_height >= 2 {
                fix = Some(TreeFix::CustomizeShortScreenBlank);
            }
            screen_height
        }
    } else {
        match preview {
            PreviewMode::Normal => {
                let mut h = screen_height.div_euclid(3).saturating_mul(2);
                if h > line_count {
                    h = screen_height.div_euclid(2);
                }
                if h < 10 {
                    h = screen_height;
                }
                h
            }
            PreviewMode::Big => {
                let mut h = screen_height.div_euclid(4);
                if h > line_count {
                    h = line_count;
                }
                if h < 2 {
                    h = 2;
                }
                if h > screen_height {
                    fix = Some(TreeFix::BigPreviewOneRowWraps);
                    screen_height
                } else {
                    h
                }
            }
            PreviewMode::Off => screen_height,
        }
    };
    if screen_height.saturating_sub(height) < 2 {
        height = screen_height;
    }
    (height, fix)
}

pub(crate) fn compute_preview_scroll(
    sx: u32,
    total: u32,
    current: u32,
    offset: i32,
) -> Option<PreviewScroll> {
    if total == 0 || sx == 0 {
        return None;
    }
    let visible = if sx.div_euclid(total) < 24 {
        sx.div_euclid(24).max(1)
    } else {
        total
    };
    let (base_start, base_end) = if current < visible {
        (0, visible)
    } else if current >= total - visible {
        (total - visible, total)
    } else {
        let start = current - visible.div_euclid(2);
        (start, start + visible)
    };
    let min_offset = i32::try_from(base_start).map_or(i32::MIN, |val| -val);
    let max_offset = i32::try_from(total - base_end).unwrap_or(i32::MAX);
    let clamped = offset.clamp(min_offset, max_offset);
    let start = base_start.saturating_add_signed(clamped);
    let end = base_end.saturating_add_signed(clamped);
    let mut has_left = start != 0;
    let mut has_right = end != total;
    if (has_left && has_right && sx <= 6) || ((has_left || has_right) && sx <= 3) {
        has_left = false;
        has_right = false;
    }
    let usable = if has_left && has_right {
        sx - 6
    } else if has_left || has_right {
        sx - 3
    } else {
        sx
    };
    if usable.div_euclid(visible) == 0 {
        has_left = false;
        has_right = false;
    }
    Some(PreviewScroll {
        start,
        end,
        total,
        offset: clamped,
        has_left,
        has_right,
    })
}

pub(crate) fn bound_offset(line_count: u32, tree_height: u32, offset: u32) -> u32 {
    if tree_height == 0 {
        return offset;
    }
    if line_count <= tree_height {
        0
    } else {
        offset.min(line_count - tree_height)
    }
}

pub(crate) fn clamp_offset(line_count: u32, tree_height: u32, current: u32, offset: u32) -> u32 {
    if tree_height == 0 {
        return offset;
    }
    let mut clamped = bound_offset(line_count, tree_height, offset);
    if current < clamped {
        clamped = current;
    } else if current >= clamped.saturating_add(tree_height) {
        clamped = current.saturating_add(1).saturating_sub(tree_height);
    }
    clamped
}

pub(crate) fn build_tree_view(width: u32, height: u32, state: &PreviewRenderState<'_>) -> TreeView {
    let line_count = u32::try_from(state.lines.len()).unwrap_or(u32::MAX);
    let (tree_height, fix) = compute_tree_height(state.kind, state.preview, height, line_count);
    let offset = if tree_height == state.tree_height {
        bound_offset(line_count, tree_height, state.offset)
    } else {
        clamp_offset(line_count, tree_height, state.current, state.offset)
    };
    if state.lines.is_empty() || width == 0 || tree_height == 0 {
        return TreeView {
            width,
            height,
            tree_height,
            offset,
            rows: Vec::new(),
            preview_box: None,
            preview_inner: None,
            preview_title: None,
            preview_scroll: None,
            help_visible: state.help_visible,
            fix,
        };
    }
    let key_column_width = compute_key_column_width(state.lines);
    let align_widths = compute_align_widths(state.lines);
    let end = line_count.min(offset.saturating_add(tree_height));
    let mut rows = Vec::with_capacity((end - offset) as usize);
    for line_idx in offset..end {
        let info = &state.lines[line_idx as usize];
        let align_width = align_widths.get(info.depth as usize).copied().unwrap_or(0);
        rows.push(render_row(
            info,
            width,
            key_column_width,
            align_width,
            line_idx == state.current,
        ));
    }
    let (preview_box, preview_inner, preview_title) =
        compute_preview(width, height, tree_height, state);
    let preview_scroll = preview_inner.and_then(|inner| {
        if state.preview_view != PreviewView::Preview {
            return None;
        }
        let (total, active) = state.preview_children?;
        compute_preview_scroll(inner.width, total, active, state.preview_offset)
    });
    TreeView {
        width,
        height,
        tree_height,
        offset,
        rows,
        preview_box,
        preview_inner,
        preview_title,
        preview_scroll,
        help_visible: state.help_visible,
        fix,
    }
}

fn compute_key_column_width(lines: &[LineDrawInfo<'_>]) -> u32 {
    let mut width = 0u32;
    for line in lines {
        if let Some(shortcut) = line.shortcut {
            let candidate = u32::try_from(shortcut.len())
                .unwrap_or(u32::MAX)
                .saturating_add(3);
            if candidate > width {
                width = candidate;
            }
        }
    }
    width
}

fn compute_align_widths(lines: &[LineDrawInfo<'_>]) -> Vec<u32> {
    let mut max_depth = 0u32;
    for line in lines {
        if line.depth > max_depth {
            max_depth = line.depth;
        }
    }
    assert!(
        max_depth <= DEPTH_MAX,
        "depth {max_depth} exceeds maximum {DEPTH_MAX}"
    );
    let mut widths = vec![0u32; (max_depth + 1) as usize];
    for line in lines {
        if line.align != Align::None {
            let name_len = u32::try_from(line.name.len()).unwrap_or(u32::MAX);
            let slot = &mut widths[line.depth as usize];
            if name_len > *slot {
                *slot = name_len;
            }
        }
    }
    widths
}

fn render_row(
    info: &LineDrawInfo<'_>,
    width: u32,
    key_column_width: u32,
    align_width: u32,
    is_current: bool,
) -> VisibleRow {
    let expand_marker = if info.has_children {
        if info.expanded {
            ExpandMarker::Expanded
        } else {
            ExpandMarker::Collapsed
        }
    } else if info.flat {
        ExpandMarker::None
    } else {
        ExpandMarker::Blank
    };
    let indent = build_indent(info.depth, info.parent_last, info.last);
    let prefix_bytes = build_prefix_bytes(info.shortcut, key_column_width, &indent, expand_marker);
    let aligned_name = build_aligned_name(info.name, info.align, align_width);
    let header_bytes = build_header_bytes(&aligned_name, info.tagged, info.text.is_some());
    let mut cells = vec![Cell::Space; width as usize];
    let prefix_width = format_width(&prefix_bytes).min(width);
    draw_into_row(&mut cells, 0, prefix_width, &prefix_bytes);
    let left = width.saturating_sub(prefix_width);
    let mut trimmed_text = Vec::new();
    if left > 0 {
        draw_into_row(&mut cells, prefix_width, left, &header_bytes);
        let header_width = format_width(&header_bytes).min(left);
        let text_start = prefix_width.saturating_add(header_width);
        if let Some(text) = info.text
            && text_start < width
        {
            let text_avail = width - text_start;
            draw_into_row(&mut cells, text_start, text_avail, text);
            trimmed_text = render_trimmed_text(text, text_avail);
        }
    }
    VisibleRow {
        id: info.id,
        line_index: info.line_index,
        depth: info.depth,
        shortcut: info.shortcut.map(<[u8]>::to_vec),
        key_column_width,
        indent,
        expand_marker,
        name: info.name.to_vec(),
        aligned_name,
        tagged: info.tagged,
        has_text: info.text.is_some(),
        trimmed_text,
        rendered: cells_to_trimmed_bytes(&cells),
        is_current,
    }
}

fn build_indent(depth: u32, parent_last: bool, last: bool) -> Vec<u8> {
    if depth == 0 {
        return Vec::new();
    }
    let repeat = depth - 1;
    let piece = if parent_last {
        INDENT_SPACE
    } else {
        INDENT_PIPE
    };
    let branch = if last { BRANCH_LAST } else { BRANCH_MID };
    let mut out = Vec::with_capacity((repeat as usize) * piece.len() + branch.len());
    for _ in 0..repeat {
        out.extend_from_slice(piece);
    }
    out.extend_from_slice(branch);
    out
}

fn build_prefix_bytes(
    shortcut: Option<&[u8]>,
    key_column_width: u32,
    indent: &[u8],
    marker: ExpandMarker,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(key_column_width as usize + indent.len() + 2);
    let mut key_written = 0u32;
    if let Some(key) = shortcut {
        out.push(b'(');
        out.extend_from_slice(key);
        out.push(b')');
        key_written = format_width(&out);
    }
    let pad = key_column_width.saturating_sub(key_written) as usize;
    out.resize(out.len() + pad, b' ');
    out.extend_from_slice(indent);
    out.extend_from_slice(marker.as_bytes());
    out
}

fn build_aligned_name(name: &[u8], align: Align, align_width: u32) -> Vec<u8> {
    let len = u32::try_from(name.len()).unwrap_or(u32::MAX);
    let pad = align_width.saturating_sub(len) as usize;
    match align {
        Align::None => name.to_vec(),
        Align::Right => {
            let mut out = Vec::with_capacity(pad + name.len());
            out.resize(pad, b' ');
            out.extend_from_slice(name);
            out
        }
        Align::Left => {
            let mut out = Vec::with_capacity(name.len() + pad);
            out.extend_from_slice(name);
            out.resize(name.len() + pad, b' ');
            out
        }
    }
}

fn build_header_bytes(aligned_name: &[u8], tagged: bool, has_text: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(aligned_name.len() + 3);
    out.extend_from_slice(aligned_name);
    if tagged {
        out.push(b'*');
    }
    if has_text {
        out.extend_from_slice(b": ");
    }
    out
}

pub(crate) fn compute_preview_rects(
    width: u32,
    height: u32,
    tree_height: u32,
    preview: PreviewMode,
) -> (Option<Rect>, Option<Rect>) {
    if preview == PreviewMode::Off {
        return (None, None);
    }
    let preview_height = height.saturating_sub(tree_height);
    if height <= 4 || tree_height < 2 || preview_height <= 4 || width <= 4 {
        return (None, None);
    }
    let preview_box = Rect {
        x: 0,
        y: tree_height,
        width,
        height: preview_height,
    };
    let preview_inner = Rect {
        x: 2,
        y: tree_height + 1,
        width: width - 4,
        height: preview_height - 2,
    };
    (Some(preview_box), Some(preview_inner))
}

#[expect(
    clippy::too_many_arguments,
    reason = "formats preview box title into reusable buffer without allocating"
)]
pub(crate) fn write_preview_title_into(
    name: &[u8],
    width: u32,
    kind: ChooserKind,
    sort_order: Option<SortOrder>,
    sort_direction: SortDirection,
    preview_view: PreviewView,
    has_filter: bool,
    no_matches: bool,
    out: &mut Vec<u8>,
) -> bool {
    out.clear();
    if width <= 2 {
        return false;
    }
    out.push(b' ');
    out.extend_from_slice(name);
    if !kind.sort_cycle().is_empty()
        && let Some(order) = sort_order
    {
        out.extend_from_slice(b" (sort: ");
        out.extend_from_slice(order.as_bytes());
        if sort_direction == SortDirection::Reversed {
            out.extend_from_slice(b", reversed");
        }
        out.push(b')');
        if kind.has_view_name() {
            out.extend_from_slice(b" (view: ");
            out.extend_from_slice(preview_view.as_bytes());
            out.push(b')');
        }
    }
    let inner_width = (width - 2) as usize;
    if inner_width < out.len() {
        out.clear();
        return false;
    }
    let status: &[u8] = if no_matches { b"no matches" } else { b"active" };
    if has_filter && inner_width >= out.len() + 10 + status.len() + 2 {
        out.extend_from_slice(b" (filter: ");
        out.extend_from_slice(status);
        out.extend_from_slice(b") ");
    } else {
        out.push(b' ');
    }
    true
}

fn compute_preview(
    width: u32,
    height: u32,
    tree_height: u32,
    state: &PreviewRenderState<'_>,
) -> (Option<Rect>, Option<Rect>, Option<Vec<u8>>) {
    let (preview_box, preview_inner) =
        compute_preview_rects(width, height, tree_height, state.preview);
    if preview_box.is_none() {
        return (None, None, None);
    }
    let title = state.lines.get(state.current as usize).and_then(|current| {
        let name = match current.draw_as_parent {
            DrawAsParent::Parent => current.parent_name.unwrap_or(current.name),
            DrawAsParent::SelfItem => current.name,
        };
        let mut buf = Vec::with_capacity(name.len() + 48);
        write_preview_title_into(
            name,
            width,
            state.kind,
            state.sort_order,
            state.sort_direction,
            state.preview_view,
            state.has_filter,
            state.no_matches,
            &mut buf,
        )
        .then_some(buf)
    });
    (preview_box, preview_inner, title)
}
