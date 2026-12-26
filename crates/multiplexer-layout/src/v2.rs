use std::fmt::{self, Write as _};

use crate::{
    JSON_DEPTH_MAX, LAYOUT_INPUT_BYTES_MAX, LayoutError, PANE_SIZE_MIN, PaneKey, QuirkFix,
    SignedRect, SplitAxis, WINDOW_FLOATING_PANES_MAX, WINDOW_SIZE_MAX,
    focus::Focus,
    json::{JsonValue, c_string_prefix, is_c_space, parse_value},
    ops::destroy_cell,
    tree::{CellData, CellId, Tree},
    v1::{assign_panes_tree_order, find_bottom_right, layout_check, repair_root},
};

const MAX_RANK: i64 = 2_147_483_647;
const MAX_ZINDEX: i64 = 2_147_483_646;

pub(crate) fn is_json_layout(raw: &[u8]) -> bool {
    for &byte in raw {
        if byte == 0 {
            return false;
        }
        if !is_c_space(byte) {
            return byte == b'{';
        }
    }
    false
}

struct DumpPaneInfo {
    pane: PaneKey,
    order_pos: u32,
    last_rank: Option<u32>,
}

fn build_dump_pane_table(pane_order: &[PaneKey], focus: &Focus) -> Vec<DumpPaneInfo> {
    let mut table: Vec<DumpPaneInfo> = pane_order
        .iter()
        .enumerate()
        .map(|(pos, &pane)| DumpPaneInfo {
            pane,
            order_pos: u32::try_from(pos).expect("pane index fits u32"),
            last_rank: None,
        })
        .collect();
    crate::small_sort::sort_unstable_by_key(&mut table, |entry| entry.pane);
    for (rank, &pane) in focus.last.iter().enumerate() {
        if let Ok(idx) = table.binary_search_by_key(&pane, |entry| entry.pane) {
            table[idx].last_rank = Some(u32::try_from(rank).expect("last rank fits u32"));
        }
    }
    table
}

enum DumpV2Action {
    Visit(CellId),
    Comma,
    CloseNode,
}

enum DumpV2Item {
    Pane {
        rect: SignedRect,
        active: bool,
        last_rank: Option<u32>,
        index: u64,
        z: Option<u32>,
        pane: PaneKey,
    },
    Node {
        axis: SplitAxis,
        rect: SignedRect,
    },
    Comma,
    CloseNode,
}

impl fmt::Display for DumpV2Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Pane {
                rect,
                active,
                last_rank,
                index,
                z,
                pane,
            } => {
                write!(
                    f,
                    "{{\"t\":\"p\",\"w\":{},\"h\":{},\"x\":{},\"y\":{}",
                    rect.width, rect.height, rect.x, rect.y
                )?;
                if active {
                    f.write_str(",\"a\":true")?;
                } else if let Some(rank) = last_rank {
                    write!(f, ",\"l\":{rank}")?;
                }
                write!(f, ",\"i\":{index}")?;
                if let Some(z) = z {
                    write!(f, ",\"z\":{z}")?;
                }
                write!(f, ",\"I\":\"%{}\"}}", pane.raw())
            }
            Self::Node { axis, rect } => {
                let kind = match axis {
                    SplitAxis::LeftRight => 'h',
                    SplitAxis::TopBottom => 'v',
                };
                write!(
                    f,
                    "{{\"t\":\"{kind}\",\"w\":{},\"h\":{},\"x\":{},\"y\":{},\"c\":[",
                    rect.width, rect.height, rect.x, rect.y
                )
            }
            Self::Comma => f.write_char(','),
            Self::CloseNode => f.write_str("]}"),
        }
    }
}

struct DumpV2(Vec<DumpV2Item>);

impl fmt::Display for DumpV2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("{\"V\":2,\"L\":")?;
        for item in &self.0 {
            item.fmt(f)?;
        }
        f.write_char('}')
    }
}

pub(crate) fn dump_v2(
    tree: &Tree,
    pane_order: &[PaneKey],
    focus: &Focus,
    pane_base_index: u32,
    z_index_of: impl Fn(PaneKey) -> u32,
) -> Option<String> {
    if tree.has_empty_split {
        return None;
    }
    let pane_table = build_dump_pane_table(pane_order, focus);
    let mut items = Vec::new();
    let mut stack = vec![DumpV2Action::Visit(tree.root)];
    while let Some(action) = stack.pop() {
        let item = match action {
            DumpV2Action::Comma => DumpV2Item::Comma,
            DumpV2Action::CloseNode => DumpV2Item::CloseNode,
            DumpV2Action::Visit(id) => dump_v2_visit(
                tree,
                &pane_table,
                focus.active,
                pane_base_index,
                &z_index_of,
                id,
                &mut stack,
            )?,
        };
        items.push(item);
    }
    Some(DumpV2(items).to_string())
}

fn dump_v2_visit(
    tree: &Tree,
    pane_table: &[DumpPaneInfo],
    active: PaneKey,
    pane_base_index: u32,
    z_index_of: &impl Fn(PaneKey) -> u32,
    id: CellId,
    stack: &mut Vec<DumpV2Action>,
) -> Option<DumpV2Item> {
    let rect = tree.cell_signed_rect(id);
    match tree.cell(id).data {
        CellData::Pane { pane, floating } => {
            if tree.unassigned_pane == Some(pane) {
                return None;
            }
            let idx = pane_table
                .binary_search_by_key(&pane, |entry| entry.pane)
                .ok()?;
            let entry = &pane_table[idx];
            Some(DumpV2Item::Pane {
                rect,
                active: pane == active,
                last_rank: entry.last_rank,
                index: u64::from(pane_base_index) + u64::from(entry.order_pos),
                z: floating.then(|| z_index_of(pane)),
                pane,
            })
        }
        CellData::Node { axis, .. } => {
            let children = tree.all_children(id);
            if children.is_empty() {
                return None;
            }
            stack.push(DumpV2Action::CloseNode);
            for (idx, cid) in children.into_iter().enumerate().rev() {
                stack.push(DumpV2Action::Visit(cid));
                if idx > 0 {
                    stack.push(DumpV2Action::Comma);
                }
            }
            Some(DumpV2Item::Node { axis, rect })
        }
        CellData::Free { .. } => None,
    }
}

#[derive(Clone, Copy, Debug)]
struct LeafMeta {
    index: u32,
    active: Option<bool>,
    last: Option<u32>,
    zindex: Option<u32>,
}

pub(crate) struct V2Selection {
    pub(crate) tree: Tree,
    pub(crate) focus: Focus,
    pub(crate) floating_z: Vec<PaneKey>,
}

pub(crate) fn select_v2(
    raw: &[u8],
    panes: &[PaneKey],
    current_focus: &Focus,
    modal: Option<PaneKey>,
    allow_floating: bool,
) -> (Result<V2Selection, LayoutError>, Option<QuirkFix>) {
    if raw.len() > LAYOUT_INPUT_BYTES_MAX {
        return (Err(LayoutError::InputTooLarge), None);
    }
    let trimmed = strip_leading_c_space(c_string_prefix(raw));
    let parsed_json = match parse_value(trimmed) {
        Ok(value) => value,
        Err(cause) => return (Err(LayoutError::InvalidLayoutMessage(cause)), None),
    };
    let (mut tree, mut leaves) = match interpret_layout(&parsed_json) {
        Ok(parsed) => parsed,
        Err(cause) => return (Err(LayoutError::InvalidLayoutMessage(cause)), None),
    };
    if let Err(err) = check_v2_pane_counts(&tree, &leaves, panes.len(), allow_floating) {
        return (Err(err), None);
    }
    let count = tree.pane_count();
    let pane_len = u32::try_from(panes.len()).expect("pane count fits u32");
    for _ in 0..(count - pane_len) {
        let Some(leaf_id) = find_bottom_right(&tree) else {
            return (
                Err(LayoutError::InvalidLayoutMessage(
                    b"empty/missing layout parse context".to_vec(),
                )),
                Some(QuirkFix::StringEmptyBranchServerExit),
            );
        };
        destroy_cell(&mut tree, leaf_id);
    }
    if tree.floating_pane_count() > WINDOW_FLOATING_PANES_MAX {
        return (Err(LayoutError::FloatingPaneLimit), None);
    }
    let trim_exceeded = count > pane_len && tree.any_cell_exceeds_maximum();
    repair_root(&mut tree);
    if tree.has_empty_split || !layout_check(&tree) {
        return (
            Err(LayoutError::InvalidLayoutMessage(
                b"size mismatch after applying layout".to_vec(),
            )),
            None,
        );
    }
    if let Err(err) = check_v2_window_bounds(&tree) {
        let fix = if trim_exceeded {
            QuirkFix::JsonTrimExceedsMaximum
        } else {
            QuirkFix::RootExceedsMaximum
        };
        return (Err(err), Some(fix));
    }
    let (bound_order, focus, floating_z, fix) =
        bind_and_focus(&tree, &mut leaves, panes, current_focus, modal);
    assign_panes_tree_order(&mut tree, &bound_order);
    tree.fix_offsets();
    (
        Ok(V2Selection {
            tree,
            focus,
            floating_z,
        }),
        fix,
    )
}

fn check_v2_pane_counts(
    tree: &Tree,
    leaves: &[LeafMeta],
    pane_count: usize,
    allow_floating: bool,
) -> Result<(), LayoutError> {
    let pane_len = u32::try_from(pane_count).expect("pane count fits u32");
    let count = tree.pane_count();
    if pane_len == 0 {
        return Err(LayoutError::InvalidLayoutMessage(
            b"window @0 has no panes".to_vec(),
        ));
    }
    if pane_len > count {
        return Err(LayoutError::InvalidLayoutMessage(
            format!("have {pane_len} panes but need {count}").into_bytes(),
        ));
    }
    if !allow_floating && leaves.iter().any(|leaf| leaf.zindex.is_some()) {
        return Err(LayoutError::UnsupportedFloating);
    }
    Ok(())
}

fn check_v2_window_bounds(tree: &Tree) -> Result<(), LayoutError> {
    let root = tree.cell(tree.root);
    if root.sx > WINDOW_SIZE_MAX {
        return Err(LayoutError::InvalidLayoutMessage(
            format!("invalid width {}", root.sx).into_bytes(),
        ));
    }
    if root.sy > WINDOW_SIZE_MAX {
        return Err(LayoutError::InvalidLayoutMessage(
            format!("invalid height {}", root.sy).into_bytes(),
        ));
    }
    Ok(())
}

fn strip_leading_c_space(mut input: &[u8]) -> &[u8] {
    while let Some(&first) = input.first() {
        if is_c_space(first) {
            input = &input[1..];
        } else {
            break;
        }
    }
    input
}

fn interpret_layout(root_val: &JsonValue<'_>) -> Result<(Tree, Vec<LeafMeta>), Vec<u8>> {
    if !matches!(root_val, JsonValue::Object(_)) {
        return Err(b"invalid layout json".to_vec());
    }
    let version = root_val.number("V")?;
    let layout_val = root_val.object("L")?;
    let (tree, leaves) = read_cell_tree(layout_val)?;
    if version != 2 {
        return Err(b"version mismatch".to_vec());
    }
    validate_leaves(&leaves)?;
    Ok((tree, leaves))
}

fn alloc_v2_leaf(
    tree: &mut Tree,
    val: &JsonValue<'_>,
    rect: SignedRect,
    leaves: &mut Vec<LeafMeta>,
) -> Result<CellId, Vec<u8>> {
    let meta = read_leaf_fields(val)?;
    let pane = PaneKey::new(meta.index);
    let cid = if meta.zindex.is_some() {
        tree.alloc_floating_pane(pane, rect)
    } else {
        tree.alloc_pane(pane, rect.width, rect.height)
            .inspect(|&id| tree.set_offset(id, rect.x, rect.y))
    }
    .map_err(|_| b"invalid layout json".to_vec())?;
    leaves.push(LeafMeta {
        index: meta.index,
        active: meta.active,
        last: meta.last,
        zindex: meta.zindex,
    });
    Ok(cid)
}

fn build_single_v2_root(
    val: &JsonValue<'_>,
    rect: SignedRect,
) -> Result<(Tree, Vec<LeafMeta>), Vec<u8>> {
    let meta = read_leaf_fields(val)?;
    let pane = PaneKey::new(meta.index);
    let mut tree = if meta.zindex.is_some() {
        Tree::new_single_floating(pane, rect)
    } else {
        let mut t = Tree::new_single(pane, rect.width, rect.height);
        t.set_offset(t.root, rect.x, rect.y);
        t
    };
    tree.recompute_flags();
    let leaves = vec![LeafMeta {
        index: meta.index,
        active: meta.active,
        last: meta.last,
        zindex: meta.zindex,
    }];
    Ok((tree, leaves))
}

fn read_cell_tree(root_val: &JsonValue<'_>) -> Result<(Tree, Vec<LeafMeta>), Vec<u8>> {
    let mut leaves = Vec::new();
    let (kind, sx, sy, x, y) = read_cell_header(root_val)?;
    let (mut tree, mut stack): (Tree, Vec<(CellId, &[JsonValue<'_>], usize, usize)>) = match kind {
        None => {
            return build_single_v2_root(
                root_val,
                SignedRect {
                    x,
                    y,
                    width: sx,
                    height: sy,
                },
            );
        }
        Some(axis) => {
            let children = read_node_children(root_val)?;
            let mut tree = Tree::new_root_node(axis, sx, sy);
            let root_id = tree.root;
            tree.set_offset(root_id, x, y);
            (tree, vec![(root_id, children, 0, 1)])
        }
    };
    while let Some((parent_id, children, next_idx, depth)) = stack.last_mut() {
        if *next_idx >= children.len() {
            stack.pop();
            continue;
        }
        let child_val = &children[*next_idx];
        *next_idx += 1;
        let child_depth = *depth + 1;
        if child_depth > JSON_DEPTH_MAX - 1 {
            return Err(b"parse depth exceeded".to_vec());
        }
        let parent_copy = *parent_id;
        let (ckind, csx, csy, cx, cy) = read_cell_header(child_val)?;
        match ckind {
            None => {
                let rect = SignedRect {
                    x: cx,
                    y: cy,
                    width: csx,
                    height: csy,
                };
                let cid = alloc_v2_leaf(&mut tree, child_val, rect, &mut leaves)?;
                tree.append_child(parent_copy, cid);
            }
            Some(axis) => {
                let grand = read_node_children(child_val)?;
                let cid = tree
                    .alloc_node(axis, csx, csy)
                    .map_err(|_| b"invalid layout json".to_vec())?;
                tree.set_offset(cid, cx, cy);
                tree.append_child(parent_copy, cid);
                stack.push((cid, grand, 0, child_depth));
            }
        }
    }
    Ok((tree, leaves))
}

fn read_cell_header(
    val: &JsonValue<'_>,
) -> Result<(Option<SplitAxis>, u32, u32, i32, i32), Vec<u8>> {
    if !matches!(val, JsonValue::Object(_)) {
        return Err(b"invalid layout json".to_vec());
    }
    let kind_raw = val.string("t")?;
    let axis = if kind_raw == b"p" {
        None
    } else if kind_raw == b"h" {
        Some(SplitAxis::LeftRight)
    } else if kind_raw == b"v" {
        Some(SplitAxis::TopBottom)
    } else {
        let mut msg = b"unknown cell type \"".to_vec();
        msg.extend_from_slice(kind_raw);
        msg.push(b'"');
        return Err(msg);
    };
    let max_size = i64::from(WINDOW_SIZE_MAX);
    let min_size = i64::from(PANE_SIZE_MIN);
    let sx = int_field(val, "w", "width", min_size, max_size)?;
    let sy = int_field(val, "h", "height", min_size, max_size)?;
    let x = int_field(val, "x", "x-offset", -max_size, max_size)?;
    let y = int_field(val, "y", "y-offset", -max_size, max_size)?;
    Ok((
        axis,
        u32::try_from(sx).expect("validated width fits u32"),
        u32::try_from(sy).expect("validated height fits u32"),
        i32::try_from(x).expect("validated x fits i32"),
        i32::try_from(y).expect("validated y fits i32"),
    ))
}

fn read_node_children<'a>(val: &'a JsonValue<'a>) -> Result<&'a [JsonValue<'a>], Vec<u8>> {
    let children = val.array("c")?;
    if children.len() < 2 {
        return Err(b"nodes must have more than one child".to_vec());
    }
    Ok(children)
}

struct ParsedLeafFields {
    index: u32,
    active: Option<bool>,
    last: Option<u32>,
    zindex: Option<u32>,
}

fn read_leaf_fields(val: &JsonValue<'_>) -> Result<ParsedLeafFields, Vec<u8>> {
    if val.find(b"c").is_some() {
        return Err(b"panes cannot have children".to_vec());
    }
    let index = u32::try_from(int_field(val, "i", "index", 0, MAX_RANK)?)
        .expect("validated index fits u32");
    let active = if val.find(b"a").is_some() {
        Some(val.boolean("a")?)
    } else {
        None
    };
    let last = if active.is_some() {
        None
    } else if val.find(b"l").is_some() {
        Some(
            u32::try_from(int_field(val, "l", "last", 0, MAX_RANK)?)
                .expect("validated last fits u32"),
        )
    } else {
        None
    };
    let zindex = if val.find(b"z").is_some() {
        Some(
            u32::try_from(int_field(val, "z", "floating zindex", 0, MAX_ZINDEX)?)
                .expect("validated zindex fits u32"),
        )
    } else {
        None
    };
    Ok(ParsedLeafFields {
        index,
        active,
        last,
        zindex,
    })
}

fn int_field(
    val: &JsonValue<'_>,
    key: &str,
    label: &str,
    lo: i64,
    hi: i64,
) -> Result<i64, Vec<u8>> {
    let num = val.number(key)?;
    if num >= lo && num <= hi {
        Ok(num)
    } else {
        Err(format!("invalid {label} {num}").into_bytes())
    }
}

fn validate_leaves(leaves: &[LeafMeta]) -> Result<(), Vec<u8>> {
    let active_count = leaves
        .iter()
        .filter(|leaf| leaf.active == Some(true))
        .count();
    if active_count > 1 {
        return Err(b"more than one active pane".to_vec());
    }
    if leaves.is_empty() {
        return Err(b"no panes".to_vec());
    }
    if has_duplicates(leaves.iter().map(|leaf| leaf.index)) {
        return Err(b"duplicate pane index".to_vec());
    }
    if has_duplicates(leaves.iter().filter_map(|leaf| leaf.zindex)) {
        return Err(b"duplicate pane z-index".to_vec());
    }
    if has_duplicates(leaves.iter().filter_map(|leaf| leaf.last)) {
        return Err(b"duplicate last pane index".to_vec());
    }
    Ok(())
}

fn has_duplicates(iter: impl Iterator<Item = u32>) -> bool {
    let mut values: Vec<u32> = iter.collect();
    crate::small_sort::sort_unstable(&mut values);
    values.windows(2).any(|pair| pair[0] == pair[1])
}

fn bind_and_focus(
    tree: &Tree,
    leaves: &mut [LeafMeta],
    panes: &[PaneKey],
    current_focus: &Focus,
    modal: Option<PaneKey>,
) -> (Vec<PaneKey>, Focus, Vec<PaneKey>, Option<QuirkFix>) {
    crate::small_sort::sort_unstable_by_key(leaves, |leaf| leaf.index);
    let tree_indices: Vec<u32> = tree
        .all_panes_in_tree_order()
        .into_iter()
        .map(|(key, _, _)| key.raw())
        .collect();
    let mut ranked: Vec<(u32, usize)> = tree_indices
        .iter()
        .copied()
        .enumerate()
        .map(|(pos, idx)| (idx, pos))
        .collect();
    crate::small_sort::sort_stable_by_key(&mut ranked, |&(idx, _)| idx);
    let mut assigned = vec![PaneKey::new(0); tree_indices.len()];
    let mut active = current_focus.active;
    let mut last_pairs: Vec<(u32, PaneKey)> = Vec::new();
    let mut float_pairs: Vec<(u32, PaneKey)> = Vec::new();
    for ((idx, pos), &pane) in ranked.into_iter().zip(panes) {
        assigned[pos] = pane;
        if let Ok(found) = leaves.binary_search_by_key(&idx, |leaf| leaf.index) {
            let meta = leaves[found];
            if meta.active == Some(true) && (modal.is_none() || modal == Some(pane)) {
                active = pane;
            }
            if let Some(rank) = meta.last {
                last_pairs.push((rank, pane));
            }
            if let Some(z) = meta.zindex {
                float_pairs.push((z, pane));
            }
        }
    }
    crate::small_sort::sort_stable_by_key(&mut last_pairs, |&(rank, _)| rank);
    crate::small_sort::sort_stable_by_key(&mut float_pairs, |&(z, _)| z);
    let mut fix = None;
    let mut last = Vec::with_capacity(last_pairs.len());
    for (_, pane) in last_pairs {
        if pane == active {
            fix = Some(QuirkFix::JsonActiveOnLastStack);
        } else {
            last.push(pane);
        }
    }
    let floating_z = float_pairs.into_iter().map(|(_, pane)| pane).collect();
    (assigned, Focus { active, last }, floating_z, fix)
}
