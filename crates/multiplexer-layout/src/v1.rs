use std::fmt::{self, Write as _};

use crate::{
    LAYOUT_DEPTH_MAX, LAYOUT_INPUT_BYTES_MAX, LayoutError, PANE_SIZE_MIN, PaneKey, QuirkFix,
    SignedRect, SplitAxis, WINDOW_SIZE_MAX,
    json::{c_string_prefix, is_c_space},
    ops::destroy_cell,
    tree::{CellData, CellId, Tree},
};

pub(crate) fn checksum(body: &[u8]) -> u16 {
    let mut sum = 0_u16;
    for &byte in body {
        sum = sum.rotate_right(1).wrapping_add(u16::from(byte));
    }
    sum
}

pub(crate) fn dump_v1(tree: &Tree) -> String {
    let body = DumpV1Body(tree).to_string();
    let csum = checksum(body.as_bytes());
    format!("{csum:04x},{body}")
}

enum DumpV1Action {
    Visit { id: CellId, x: u32, y: u32 },
    Comma,
    Close(char),
}

struct DumpV1Body<'a>(&'a Tree);

impl fmt::Display for DumpV1Body<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tree = self.0;
        let Some(start) = collapse_compat_root(tree, tree.root) else {
            return Ok(());
        };
        let mut stack = vec![DumpV1Action::Visit {
            id: start,
            x: 0,
            y: 0,
        }];
        while let Some(action) = stack.pop() {
            match action {
                DumpV1Action::Comma => f.write_char(',')?,
                DumpV1Action::Close(ch) => f.write_char(ch)?,
                DumpV1Action::Visit { id, x, y } => {
                    dump_v1_visit(tree, id, x, y, f, &mut stack)?;
                }
            }
        }
        Ok(())
    }
}

fn dump_v1_visit(
    tree: &Tree,
    id: CellId,
    x: u32,
    y: u32,
    f: &mut fmt::Formatter<'_>,
    stack: &mut Vec<DumpV1Action>,
) -> fmt::Result {
    let effective = collapse_compat_single(tree, id);
    let cell = tree.cell(effective);
    match cell.data {
        CellData::Pane { pane, .. } => {
            if tree.unassigned_pane == Some(pane) {
                write!(f, "{}x{},{x},{y}", cell.sx, cell.sy)
            } else {
                write!(f, "{}x{},{x},{y},{}", cell.sx, cell.sy, pane.raw())
            }
        }
        CellData::Node { axis, .. } => {
            let (open, close) = match axis {
                SplitAxis::LeftRight => ('{', '}'),
                SplitAxis::TopBottom => ('[', ']'),
            };
            write!(f, "{}x{},{x},{y}{open}", cell.sx, cell.sy)?;
            let visits = child_positions(tree, effective, axis, x, y);
            stack.push(DumpV1Action::Close(close));
            for (idx, (cid, cx, cy)) in visits.into_iter().enumerate().rev() {
                stack.push(DumpV1Action::Visit {
                    id: cid,
                    x: cx,
                    y: cy,
                });
                if idx > 0 {
                    stack.push(DumpV1Action::Comma);
                }
            }
            Ok(())
        }
        CellData::Free { .. } => unreachable!("walked into Free cell"),
    }
}

fn child_positions(
    tree: &Tree,
    node_id: CellId,
    axis: SplitAxis,
    x: u32,
    y: u32,
) -> Vec<(CellId, u32, u32)> {
    let children = tree.tiled_children(node_id);
    let mut cur_x = x;
    let mut cur_y = y;
    let mut visits = Vec::with_capacity(children.len());
    for cid in children {
        visits.push((cid, cur_x, cur_y));
        let child = tree.cell(cid);
        match axis {
            SplitAxis::LeftRight => cur_x = cur_x.wrapping_add(child.sx.wrapping_add(1)),
            SplitAxis::TopBottom => cur_y = cur_y.wrapping_add(child.sy.wrapping_add(1)),
        }
    }
    visits
}

fn collapse_compat_root(tree: &Tree, id: CellId) -> Option<CellId> {
    if !tree.has_tiled(id) {
        return None;
    }
    Some(collapse_compat_single(tree, id))
}

fn collapse_compat_single(tree: &Tree, mut id: CellId) -> CellId {
    for _ in 0..=LAYOUT_DEPTH_MAX {
        if tree.cell(id).is_pane() {
            return id;
        }
        let children = tree.tiled_children(id);
        if children.len() == 1 {
            id = children[0];
        } else {
            return id;
        }
    }
    id
}

fn attach_preserved_floating(
    tree: &mut Tree,
    floating_panes: &[(PaneKey, SignedRect, Option<SignedRect>)],
) -> Result<(), LayoutError> {
    if floating_panes.is_empty() {
        return Ok(());
    }
    if tree.cell(tree.root).is_pane() {
        if tree.max_depth() + 1 > LAYOUT_DEPTH_MAX {
            return Err(LayoutError::DepthLimit);
        }
        let _ = tree.replace_with_node(tree.root, SplitAxis::TopBottom)?;
    }
    let root_id = tree.root;
    for &(pane, rect, saved_fg) in floating_panes {
        let cid = tree.alloc_floating_pane(pane, rect)?;
        tree.set_saved_floating(cid, saved_fg);
        tree.append_child(root_id, cid);
    }
    Ok(())
}

pub(crate) fn select_v1(
    raw: &[u8],
    current_tree: &Tree,
    pane_order: &[PaneKey],
) -> (Result<Tree, LayoutError>, Option<QuirkFix>) {
    if raw.len() > LAYOUT_INPUT_BYTES_MAX {
        return (Err(LayoutError::InputTooLarge), None);
    }
    let trimmed = strip_leading_c_space(c_string_prefix(raw));
    let Some(body) = verify_v1_header(trimmed) else {
        return (Err(LayoutError::InvalidLayout), None);
    };
    let Some(mut tree) = construct_v1_tree(body) else {
        return (Err(LayoutError::InvalidLayout), None);
    };
    let mut tiled_panes = Vec::new();
    let mut floating_panes = Vec::new();
    for &pane in pane_order {
        if let Some(cid) = current_tree.find_pane(pane) {
            if current_tree.cell(cid).is_floating_pane() {
                floating_panes.push((
                    pane,
                    current_tree.cell_signed_rect(cid),
                    current_tree.saved_floating(cid),
                ));
            } else {
                tiled_panes.push(pane);
            }
        }
    }
    let count = tree.pane_count();
    let pane_len = u32::try_from(tiled_panes.len()).expect("pane count fits u32");
    if pane_len == 0 || pane_len > count {
        return (Err(LayoutError::InvalidLayout), None);
    }
    for _ in 0..(count - pane_len) {
        let Some(leaf_id) = find_bottom_right(&tree) else {
            return (
                Err(LayoutError::InvalidLayout),
                Some(QuirkFix::StringEmptyBranchServerExit),
            );
        };
        destroy_cell(&mut tree, leaf_id);
    }
    if !tree.has_tiled(tree.root) {
        return (Err(LayoutError::InvalidLayout), None);
    }
    repair_root(&mut tree);
    if !layout_check(&tree) {
        return (Err(LayoutError::InvalidLayout), None);
    }
    let root = tree.cell(tree.root);
    if root.sx > WINDOW_SIZE_MAX || root.sy > WINDOW_SIZE_MAX {
        return (
            Err(LayoutError::InvalidLayout),
            Some(QuirkFix::RootExceedsMaximum),
        );
    }
    assign_panes_tree_order(&mut tree, &tiled_panes);
    if let Err(err) = attach_preserved_floating(&mut tree, &floating_panes) {
        return (Err(err), None);
    }
    tree.fix_offsets();
    (Ok(tree), None)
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

fn verify_v1_header(input: &[u8]) -> Option<&[u8]> {
    if input.len() < 5 || input[4] != b',' {
        return None;
    }
    let header = &input[..4];
    let body = &input[5..];
    let expected = checksum(body);
    let parsed = scan_hex_u16(header)?;
    (parsed == expected).then_some(body)
}

fn scan_hex_u16(header: &[u8]) -> Option<u16> {
    let (negative, mut rest) = match header.first().copied() {
        Some(b'-') => (true, &header[1..]),
        Some(b'+') => (false, &header[1..]),
        _ => (false, header),
    };
    if rest.len() >= 2 && rest[0] == b'0' && (rest[1] == b'x' || rest[1] == b'X') {
        rest = &rest[2..];
    }
    if rest.is_empty() {
        return None;
    }
    let mut value = 0_u16;
    for &byte in rest {
        let digit = hex_digit(byte)?;
        value = value.wrapping_mul(16).wrapping_add(u16::from(digit));
    }
    Some(if negative {
        0_u16.wrapping_sub(value)
    } else {
        value
    })
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn read_number(slice: &[u8], allow_long: bool) -> Option<(u32, &[u8])> {
    let digit_count = slice.iter().take_while(|b| b.is_ascii_digit()).count();
    if digit_count == 0 || (!allow_long && digit_count > 5) {
        return None;
    }
    let used = digit_count.min(5);
    let mut value = 0_u32;
    for &byte in &slice[..used] {
        value = value * 10 + u32::from(byte - b'0');
    }
    Some((value, &slice[digit_count..]))
}

fn read_header(input: &[u8]) -> Option<(u32, u32, &[u8])> {
    let (sx, rest) = read_number(input, false)?;
    let rest = rest.strip_prefix(b"x")?;
    let (sy, rest) = read_number(rest, false)?;
    let rest = rest.strip_prefix(b",")?;
    let (x, rest) = read_number(rest, false)?;
    let rest = rest.strip_prefix(b",")?;
    let (y, rest) = read_number(rest, true)?;
    let valid_extent = PANE_SIZE_MIN..=WINDOW_SIZE_MAX;
    if !valid_extent.contains(&sx)
        || !valid_extent.contains(&sy)
        || x > WINDOW_SIZE_MAX
        || y > WINDOW_SIZE_MAX
    {
        return None;
    }
    let rest = skip_pane_id(rest);
    Some((sx, sy, rest))
}

fn skip_pane_id(rest: &[u8]) -> &[u8] {
    let Some(after_comma) = rest.strip_prefix(b",") else {
        return rest;
    };
    let digits = after_comma
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let tail = &after_comma[digits..];
    if tail.first() == Some(&b'x') {
        rest
    } else {
        tail
    }
}

fn construct_v1_tree(body: &[u8]) -> Option<Tree> {
    let (sx, sy, mut rest) = read_header(body)?;
    let (mut tree, mut stack): (Tree, Vec<(CellId, u8)>) = match rest.first().copied() {
        Some(b'{') => {
            rest = &rest[1..];
            let t = Tree::new_root_node(SplitAxis::LeftRight, sx, sy);
            let root = t.root;
            (t, vec![(root, b'}')])
        }
        Some(b'[') => {
            rest = &rest[1..];
            let t = Tree::new_root_node(SplitAxis::TopBottom, sx, sy);
            let root = t.root;
            (t, vec![(root, b']')])
        }
        None => return Some(Tree::new_single(PaneKey::new(0), sx, sy)),
        _ => return None,
    };
    while let Some(&(parent, close)) = stack.last() {
        if stack.len() >= LAYOUT_DEPTH_MAX {
            return None;
        }
        let (csx, csy, after_hdr) = read_header(rest)?;
        rest = after_hdr;
        match rest.first().copied() {
            Some(b'{') => {
                let node = tree.alloc_node(SplitAxis::LeftRight, csx, csy).ok()?;
                tree.append_child(parent, node);
                rest = &rest[1..];
                stack.push((node, b'}'));
            }
            Some(b'[') => {
                let node = tree.alloc_node(SplitAxis::TopBottom, csx, csy).ok()?;
                tree.append_child(parent, node);
                rest = &rest[1..];
                stack.push((node, b']'));
            }
            Some(b',' | b'}' | b']') | None => {
                let leaf = tree.alloc_pane(PaneKey::new(0), csx, csy).ok()?;
                tree.append_child(parent, leaf);
                rest = advance_v1_delimiters(rest, &mut stack, close)?;
            }
            _ => return None,
        }
    }
    rest.is_empty().then_some(tree)
}

fn advance_v1_delimiters<'a>(
    mut rest: &'a [u8],
    stack: &mut Vec<(CellId, u8)>,
    mut expected_close: u8,
) -> Option<&'a [u8]> {
    loop {
        match rest.first().copied() {
            Some(b',') => return Some(&rest[1..]),
            Some(ch) if ch == expected_close => {
                rest = &rest[1..];
                stack.pop();
                match stack.last() {
                    Some(&(_, parent_close)) => expected_close = parent_close,
                    None => return Some(rest),
                }
            }
            _ => return None,
        }
    }
}

pub(crate) fn find_bottom_right(tree: &Tree) -> Option<CellId> {
    let mut cur = tree.root;
    for _ in 0..=LAYOUT_DEPTH_MAX {
        let cell = tree.cell(cur);
        if cell.is_pane() {
            return Some(cur);
        }
        cur = cell.last_child()?;
    }
    None
}

pub(crate) fn repair_root(tree: &mut Tree) {
    let root_id = tree.root;
    let root = tree.cell(root_id);
    let Some(axis) = root.node_axis() else {
        return;
    };
    let children = tree.tiled_children(root_id);
    let mut along = 0_u64;
    let mut cross = 0_u64;
    for cid in children {
        let child = tree.cell(cid);
        along += u64::from(child.extent(axis)) + 1;
        cross = u64::from(child.extent(axis.flip())) + 1;
    }
    if along != 0 && cross != 0 {
        let root_along = u64::from(root.extent(axis));
        let root_cross = u64::from(root.extent(axis.flip()));
        if root_along != along || root_cross != cross {
            let new_along = u32::try_from(along - 1).unwrap_or(u32::MAX);
            let new_cross = u32::try_from(cross - 1).unwrap_or(u32::MAX);
            tree.cell_mut(root_id).set_extent(axis, new_along);
            tree.cell_mut(root_id).set_extent(axis.flip(), new_cross);
        }
    }
}

pub(crate) fn layout_check(tree: &Tree) -> bool {
    let mut stack = vec![tree.root];
    while let Some(id) = stack.pop() {
        let cell = tree.cell(id);
        let Some(axis) = cell.node_axis() else {
            continue;
        };
        let cross_axis = axis.flip();
        let expected_cross = cell.extent(cross_axis);
        let mut span = 0_u64;
        for cid in tree.tiled_children(id) {
            let child = tree.cell(cid);
            if child.extent(cross_axis) != expected_cross {
                return false;
            }
            span += u64::from(child.extent(axis)) + 1;
            stack.push(cid);
        }
        if span != 0 && span - 1 != u64::from(cell.extent(axis)) {
            return false;
        }
    }
    true
}

pub(crate) fn assign_panes_tree_order(tree: &mut Tree, panes: &[PaneKey]) {
    let mut cursor = 0_usize;
    let mut stack = vec![tree.root];
    while let Some(id) = stack.pop() {
        match tree.cell(id).data {
            CellData::Pane { floating, .. } => {
                if let Some(&pane) = panes.get(cursor) {
                    tree.cell_mut(id).data = CellData::Pane { pane, floating };
                    cursor += 1;
                }
            }
            CellData::Node { .. } => {
                let children = tree.all_children(id);
                for cid in children.into_iter().rev() {
                    stack.push(cid);
                }
            }
            CellData::Free { .. } => unreachable!("walked into Free cell"),
        }
    }
}
