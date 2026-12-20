use crate::regex_syntax::{
    Assertion, BracketAtom, CharClass, NodeId, RegexArena, RegexNode, Symbol, char_class, compile,
    folded_point, has_character_info, is_surrogate, read_unit, tokenize_into,
};
use crate::types::{
    ExpandError, FORMAT_STEP_LIMIT, Lookup, OUTPUT_BYTES_MAX, OutsideReason, REGEX_CAPTURES_MAX,
    REGEX_CURSORS_MAX, REGEX_MATCH_BUDGET, REGEX_NODES_MAX, REGEX_PATTERN_BYTES_MAX,
    REGEX_STACK_MAX, REGEX_SUBJECT_BYTES_MAX, REGEX_TAGS_MAX, REGEX_VISITED_MAX,
    REGEX_WALK_STACK_MAX,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TagId(u32);

impl TagId {
    const NIL: Self = Self(0);
    const ZERO: Self = Self(1);
    const ONE: Self = Self(2);
    const FOUR: Self = Self(3);
}

#[derive(Clone, Copy, Debug)]
struct TagNode {
    head: u32,
    parent: TagId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VisitedId(u32);

impl VisitedId {
    const NIL: Self = Self(0);
}

#[derive(Clone, Copy, Debug)]
struct VisitedNode {
    tag: TagId,
    prev: VisitedId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CaptureId(u32);

impl CaptureId {
    const NIL: Self = Self(0);
}

#[derive(Clone, Copy, Debug)]
struct CaptureNode {
    id: u32,
    start: u32,
    end: u32,
    prev: CaptureId,
}

#[derive(Clone, Copy, Debug)]
struct Cursor {
    position: u32,
    captures: CaptureId,
    visited: VisitedId,
}

#[derive(Clone, Copy, Debug)]
struct Hit {
    start: u32,
    cursor: Cursor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MbMode {
    Strict,
    Record,
    Sift,
}

#[derive(Clone, Copy)]
struct EvalEnv {
    path: TagId,
    node_tag: TagId,
    exit_tag: TagId,
    duplicated: bool,
    drop_inner: bool,
    drop_exit: bool,
}

#[derive(Clone, Copy)]
struct EvalCall {
    expr: NodeId,
    env: EvalEnv,
    cursor: Cursor,
}

#[derive(Clone, Copy)]
struct StarSpec {
    body: NodeId,
    env: EvalEnv,
    rollback: bool,
    remaining: u32,
    progressed: bool,
    after_empty: bool,
}

#[derive(Clone, Copy)]
struct MandSpec {
    body: NodeId,
    env: EvalEnv,
    minimum: u32,
    maximum: Option<u32>,
    origin_pos: u32,
}

#[derive(Clone, Copy)]
struct OptSpec {
    body: NodeId,
    env: EvalEnv,
    minimum: u32,
    rem_total: u32,
    force_dup: bool,
}

#[derive(Clone, Copy)]
enum EvalFrame {
    Capture {
        id: u32,
        start_pos: u32,
    },
    SeqFirst {
        rest: NodeId,
        env: EvalEnv,
    },
    SeqLoop {
        rest: NodeId,
        env: EvalEnv,
        in_start: u32,
        in_end: u32,
        next_idx: u32,
        acc_start: u32,
    },
    AltAfterLeft {
        second: NodeId,
        env: EvalEnv,
        cursor: Cursor,
    },
    AltAfterRight {
        acc_start: u32,
    },
    RestoreCapture {
        body: NodeId,
        minimum: u32,
        unbounded: bool,
        duplicated: bool,
        start_pos: u32,
    },
    RollbackOpt {
        mc: Cursor,
        lp: Option<Cursor>,
    },
    RepeatStarStep {
        spec: StarSpec,
        cursor: Cursor,
    },
    RepeatStarLoop {
        spec: StarSpec,
        cursor: Cursor,
        in_start: u32,
        in_end: u32,
        next_idx: u32,
        acc_start: u32,
    },
    RepeatMandStep {
        spec: MandSpec,
        remaining: u32,
        idx: u32,
        front_start: u32,
        front_end: u32,
        front_pos: u32,
        next_start: u32,
        cur_cursor: Cursor,
        cur_lp: Option<Cursor>,
    },
    RepeatMandTailLoop {
        spec: MandSpec,
        mand_start: u32,
        mand_end: u32,
        next_idx: u32,
        acc_start: u32,
    },
    RepeatOptFirstRollback {
        body: NodeId,
        path: TagId,
        node_tag: TagId,
        rem: u32,
        mc: Cursor,
        lp: Option<Cursor>,
    },
    RepeatOptLoop {
        spec: OptSpec,
        remaining: u32,
        idx: u32,
        front_start: u32,
        front_end: u32,
        front_pos: u32,
        next_start: u32,
        acc_start: u32,
    },
}

struct MatchBudget<'a> {
    remaining: u32,
    steps: &'a mut u32,
}

impl<'a> MatchBudget<'a> {
    fn new(steps: &'a mut u32) -> Self {
        Self {
            remaining: REGEX_MATCH_BUDGET,
            steps,
        }
    }

    fn spend(&mut self) -> Result<(), ExpandError> {
        charge_expand_step(self.steps)?;
        if self.remaining == 0 {
            return Err(ExpandError::StepLimitExceeded {
                limit: REGEX_MATCH_BUDGET,
            });
        }
        self.remaining -= 1;
        Ok(())
    }
}

fn charge_expand_step(steps: &mut u32) -> Result<(), ExpandError> {
    if *steps >= FORMAT_STEP_LIMIT {
        return Err(ExpandError::StepLimitExceeded {
            limit: FORMAT_STEP_LIMIT,
        });
    }
    *steps += 1;
    Ok(())
}

fn charge_walk(walk: &mut u32, steps: &mut u32) -> Result<(), ExpandError> {
    charge_expand_step(steps)?;
    if *walk == 0 {
        return Err(ExpandError::Outside(OutsideReason::Regex));
    }
    *walk -= 1;
    Ok(())
}

fn push_bounded<T>(vec: &mut Vec<T>, item: T, max: u32) -> Result<u32, ExpandError> {
    let idx = u32::try_from(vec.len()).map_err(|_| ExpandError::Outside(OutsideReason::Regex))?;
    if idx >= max {
        return Err(ExpandError::Outside(OutsideReason::Regex));
    }
    vec.push(item);
    Ok(idx)
}

fn extend_bounded<T: Copy>(vec: &mut Vec<T>, slice: &[T], max: u32) -> Result<(), ExpandError> {
    let cur = u32::try_from(vec.len()).map_err(|_| ExpandError::Outside(OutsideReason::Regex))?;
    let add = u32::try_from(slice.len()).map_err(|_| ExpandError::Outside(OutsideReason::Regex))?;
    if cur.checked_add(add).is_none_or(|end| end > max) {
        return Err(ExpandError::Outside(OutsideReason::Regex));
    }
    vec.extend_from_slice(slice);
    Ok(())
}

fn len_u32(len: usize) -> Result<u32, ExpandError> {
    u32::try_from(len).map_err(|_| ExpandError::Outside(OutsideReason::Regex))
}

fn push_node(arena: &mut RegexArena, node: RegexNode) -> Result<NodeId, ExpandError> {
    arena.push(node).map_err(ExpandError::Outside)
}

pub(crate) struct RegexScratch {
    arena: RegexArena,
    units: Vec<Option<(u32, u8)>>,
    previous: Vec<Option<u32>>,
    interior: Vec<Option<u32>>,
    tags: Vec<TagNode>,
    visited: Vec<VisitedNode>,
    captures: Vec<CaptureNode>,
    input_stack: Vec<Cursor>,
    acc_stack: Vec<Cursor>,
    mand_stack: Vec<(Cursor, Option<Cursor>)>,
    val_cursors: Vec<Cursor>,
    eval_stack: Vec<EvalFrame>,
    mb_allowed: Vec<TagId>,
    preserve_tags: Vec<TagId>,
    ref_tokens: Vec<Symbol>,
    tree_nodes: Vec<(NodeId, bool)>,
    tree_results: Vec<NodeId>,
    relax_stack: Vec<(NodeId, bool, bool, bool)>,
    bool_stack: Vec<NodeId>,
    bool_nodes: Vec<(NodeId, bool)>,
    bool_vals: Vec<bool>,
    start_cap_stack: Vec<NodeId>,
    queue_stack: Vec<NodeId>,
    fixed_stack: Vec<(NodeId, bool)>,
    fixed_vals: Vec<Option<u32>>,
    sub_out: Vec<u8>,
}

impl RegexScratch {
    pub(crate) fn new() -> Self {
        Self {
            arena: RegexArena::new(),
            units: Vec::new(),
            previous: Vec::new(),
            interior: Vec::new(),
            tags: Vec::new(),
            visited: Vec::new(),
            captures: Vec::new(),
            input_stack: Vec::new(),
            acc_stack: Vec::new(),
            mand_stack: Vec::new(),
            val_cursors: Vec::new(),
            eval_stack: Vec::new(),
            mb_allowed: Vec::new(),
            preserve_tags: Vec::new(),
            ref_tokens: Vec::new(),
            tree_nodes: Vec::new(),
            tree_results: Vec::new(),
            relax_stack: Vec::new(),
            bool_stack: Vec::new(),
            bool_nodes: Vec::new(),
            bool_vals: Vec::new(),
            start_cap_stack: Vec::new(),
            queue_stack: Vec::new(),
            fixed_stack: Vec::new(),
            fixed_vals: Vec::new(),
            sub_out: Vec::new(),
        }
    }

    fn reset_eval_arenas(&mut self) {
        self.tags.clear();
        self.tags.push(TagNode {
            head: 0,
            parent: TagId::NIL,
        });
        self.tags.push(TagNode {
            head: 0,
            parent: TagId::NIL,
        });
        self.tags.push(TagNode {
            head: 1,
            parent: TagId::NIL,
        });
        self.tags.push(TagNode {
            head: 4,
            parent: TagId::NIL,
        });
        self.visited.clear();
        self.visited.push(VisitedNode {
            tag: TagId::NIL,
            prev: VisitedId::NIL,
        });
        self.captures.clear();
        self.captures.push(CaptureNode {
            id: 0,
            start: 0,
            end: 0,
            prev: CaptureId::NIL,
        });
        self.input_stack.clear();
        self.acc_stack.clear();
        self.mand_stack.clear();
        self.val_cursors.clear();
        self.eval_stack.clear();
    }

    fn cons_tag(&mut self, head: u32, parent: TagId) -> Result<TagId, ExpandError> {
        let id = push_bounded(&mut self.tags, TagNode { head, parent }, REGEX_TAGS_MAX)?;
        Ok(TagId(id))
    }

    fn tags_eq(&self, mut a: TagId, mut b: TagId) -> bool {
        for _ in 0..self.tags.len() {
            if a == b {
                return true;
            }
            if a == TagId::NIL || b == TagId::NIL {
                return false;
            }
            let na = self.tags[a.0 as usize];
            let nb = self.tags[b.0 as usize];
            if na.head != nb.head {
                return false;
            }
            a = na.parent;
            b = nb.parent;
        }
        a == b
    }

    fn visited_contains(&self, mut id: VisitedId, target: TagId) -> bool {
        for _ in 0..self.visited.len() {
            if id == VisitedId::NIL {
                return false;
            }
            let node = self.visited[id.0 as usize];
            if self.tags_eq(node.tag, target) {
                return true;
            }
            id = node.prev;
        }
        false
    }

    fn push_visited(&mut self, prev: VisitedId, tag: TagId) -> Result<VisitedId, ExpandError> {
        let id = push_bounded(
            &mut self.visited,
            VisitedNode { tag, prev },
            REGEX_VISITED_MAX,
        )?;
        Ok(VisitedId(id))
    }

    fn mark_visited(&mut self, tag: TagId, cursor: Cursor) -> Result<Cursor, ExpandError> {
        if self.visited_contains(cursor.visited, tag) {
            Ok(cursor)
        } else {
            Ok(Cursor {
                visited: self.push_visited(cursor.visited, tag)?,
                ..cursor
            })
        }
    }

    fn visited_branches(&self, mut id: VisitedId) -> u32 {
        let mut count = 0u32;
        for _ in 0..self.visited.len() {
            if id == VisitedId::NIL {
                break;
            }
            let node = self.visited[id.0 as usize];
            if node.tag != TagId::NIL {
                let head = self.tags[node.tag.0 as usize].head;
                if head == 2 || head == 3 {
                    count += 1;
                }
            }
            id = node.prev;
        }
        count
    }

    fn preserve_visited(&mut self, mut id: VisitedId) -> Result<VisitedId, ExpandError> {
        self.preserve_tags.clear();
        for _ in 0..self.visited.len() {
            if id == VisitedId::NIL {
                break;
            }
            let node = self.visited[id.0 as usize];
            let keep = if node.tag == TagId::NIL {
                false
            } else {
                let tn = self.tags[node.tag.0 as usize];
                (tn.head == 1 && tn.parent == TagId::NIL) || tn.head == 5
            };
            if keep {
                push_bounded(&mut self.preserve_tags, node.tag, REGEX_STACK_MAX)?;
            }
            id = node.prev;
        }
        let mut result = VisitedId::NIL;
        for i in (0..self.preserve_tags.len()).rev() {
            let tag = self.preserve_tags[i];
            result = self.push_visited(result, tag)?;
        }
        Ok(result)
    }

    fn advance_cursor(&mut self, cursor: Cursor, count: u32) -> Result<Cursor, ExpandError> {
        let visited = if count > 0 {
            self.preserve_visited(cursor.visited)?
        } else {
            cursor.visited
        };
        Ok(Cursor {
            position: cursor.position + count,
            captures: cursor.captures,
            visited,
        })
    }

    fn push_capture(
        &mut self,
        prev: CaptureId,
        id: u32,
        start: u32,
        end: u32,
    ) -> Result<CaptureId, ExpandError> {
        let next = push_bounded(
            &mut self.captures,
            CaptureNode {
                id,
                start,
                end,
                prev,
            },
            REGEX_CAPTURES_MAX,
        )?;
        Ok(CaptureId(next))
    }

    fn build_subject(&mut self, input: &[u8]) -> Result<(), ExpandError> {
        if input.len() > REGEX_SUBJECT_BYTES_MAX as usize {
            return Err(ExpandError::Outside(OutsideReason::Regex));
        }
        self.units.clear();
        for i in 0..input.len() {
            let unit = read_unit(&input[i..]).map(|(cp, sz)| (cp, u8::try_from(sz).unwrap_or(1)));
            self.units.push(unit);
        }
        self.previous.clear();
        self.previous.resize(input.len() + 1, None);
        self.interior.clear();
        self.interior.resize(input.len(), None);
        for (i, &byte) in input.iter().enumerate() {
            if self.interior[i].is_some() {
                continue;
            }
            match self.units[i] {
                Some((cp, sz)) if !is_surrogate(cp) => {
                    let size = usize::from(sz);
                    self.previous[i + size] = Some(cp);
                    let start_u32 = len_u32(i)?;
                    for offset in 1..size {
                        self.interior[i + offset] = Some(start_u32);
                    }
                }
                _ => {
                    self.previous[i + 1] = Some(u32::from(byte));
                }
            }
        }
        Ok(())
    }

    fn has_mb(&self) -> bool {
        self.units
            .iter()
            .any(|unit| matches!(unit, Some((_, sz)) if *sz > 1))
    }
}

fn lookup_capture(captures: &[CaptureNode], mut id: CaptureId, target: u32) -> Option<(u32, u32)> {
    for _ in 0..captures.len() {
        if id == CaptureId::NIL {
            return None;
        }
        let node = captures[id.0 as usize];
        if node.id == target {
            return Some((node.start, node.end));
        }
        id = node.prev;
    }
    None
}

fn encoded_shape(n: u32) -> (usize, u32) {
    if n < 0x80 {
        (1, 0)
    } else if n < 0x800 {
        (2, 0xc0)
    } else if n < 0x1_0000 {
        (3, 0xe0)
    } else if n < 0x20_0000 {
        (4, 0xf0)
    } else if n < 0x400_0000 {
        (5, 0xf8)
    } else {
        (6, 0xfc)
    }
}

fn raw_at<L: Lookup>(
    lookup: &L,
    fold: bool,
    input: &[u8],
    scratch: &RegexScratch,
    position: usize,
) -> Option<u8> {
    if !fold {
        return input.get(position).copied();
    }
    let start = scratch
        .interior
        .get(position)
        .copied()
        .flatten()
        .map_or(position, |s| s as usize);
    match scratch.units.get(start).copied().flatten() {
        Some((cp, _)) if !is_surrogate(cp) => {
            let upper = folded_point(lookup, true, cp);
            let (size, lead) = encoded_shape(upper);
            let offset = position - start;
            if offset >= size {
                return None;
            }
            let shift = u32::try_from((size - 1 - offset) * 6).unwrap_or(0);
            let byte = upper >> shift;
            let encoded = if offset == 0 {
                lead + byte
            } else {
                128 + (byte & 0x3f)
            };
            u8::try_from(encoded).ok()
        }
        _ => input.get(position).copied(),
    }
}

const fn latin1_word(b: u32) -> bool {
    b == 0xaa || b == 0xb5 || b == 0xba || (b >= 0xc0 && b <= 0xff && b != 0xd7 && b != 0xf7)
}

fn word_point<L: Lookup>(lookup: &L, n: u32) -> bool {
    n == 95 || char_class(lookup, CharClass::Alnum, n)
}

fn word_boundary_point<L: Lookup>(lookup: &L, n: u32) -> bool {
    if (128..256).contains(&n) {
        latin1_word(n)
    } else {
        word_point(lookup, n)
    }
}

fn word_at<L: Lookup>(lookup: &L, input: &[u8], scratch: &RegexScratch, i: usize) -> bool {
    match scratch.units.get(i).copied().flatten() {
        Some((n, _)) if !is_surrogate(n) => word_boundary_point(lookup, n),
        _ => input
            .get(i)
            .is_some_and(|&byte| latin1_word(u32::from(byte))),
    }
}

fn eval_assertion<L: Lookup>(
    lookup: &L,
    input: &[u8],
    scratch: &RegexScratch,
    i: usize,
    test: Assertion,
) -> bool {
    match test {
        Assertion::First | Assertion::BufFirst => i == 0,
        Assertion::Last | Assertion::BufLast => i == input.len(),
        Assertion::Boundary | Assertion::Interior | Assertion::WordStart | Assertion::WordEnd => {
            let before = scratch
                .previous
                .get(i)
                .copied()
                .flatten()
                .is_some_and(|cp| word_boundary_point(lookup, cp));
            let after = word_at(lookup, input, scratch, i);
            match test {
                Assertion::Boundary => before != after,
                Assertion::Interior => before == after,
                Assertion::WordStart => !before && after,
                Assertion::WordEnd => before && !after,
                _ => false,
            }
        }
    }
}

fn match_bracket<L: Lookup>(lookup: &L, fold: bool, n: u32, atoms: &[BracketAtom]) -> bool {
    let p = folded_point(lookup, fold, n);
    atoms.iter().any(|&atom| match atom {
        BracketAtom::Undecodable => false,
        BracketAtom::Literal(c) => c == p,
        BracketAtom::Range { lo, hi } => lo <= p && p <= hi,
        BracketAtom::Named(cls) => char_class(lookup, cls, n),
    })
}

fn reference_length<L: Lookup>(
    lookup: &L,
    fold: bool,
    input: &[u8],
    scratch: &mut RegexScratch,
    position: usize,
    cap_start: usize,
    cap_end: usize,
) -> Result<Option<u32>, ExpandError> {
    let value = &input[cap_start..cap_end];
    if !fold {
        return Ok(input
            .get(position..position + value.len())
            .filter(|slice| *slice == value)
            .and_then(|_| u32::try_from(value.len()).ok()));
    }
    tokenize_into(value, REGEX_SUBJECT_BYTES_MAX, &mut scratch.ref_tokens)
        .map_err(ExpandError::Outside)?;
    let mut consumed = 0usize;
    for i in 0..scratch.ref_tokens.len() {
        let symbol = scratch.ref_tokens[i];
        let pos = position + consumed;
        match symbol {
            Symbol::Byte(b) if b >= 128 => {
                if raw_at(lookup, true, input, scratch, pos) != Some(b) {
                    return Ok(None);
                }
                consumed += 1;
            }
            Symbol::Byte(b) => {
                let Some((n_prime, size)) = scratch.units.get(pos).copied().flatten() else {
                    return Ok(None);
                };
                if folded_point(lookup, true, u32::from(b)) != folded_point(lookup, true, n_prime) {
                    return Ok(None);
                }
                consumed += usize::from(size);
            }
            Symbol::Multibyte(n) => {
                let Some((n_prime, size)) = scratch.units.get(pos).copied().flatten() else {
                    return Ok(None);
                };
                if folded_point(lookup, true, n) != folded_point(lookup, true, n_prime) {
                    return Ok(None);
                }
                consumed += usize::from(size);
            }
        }
    }
    Ok(u32::try_from(consumed).ok())
}

fn expr_is_capture(arena: &RegexArena, mut id: NodeId) -> bool {
    for _ in 0..arena.nodes.len() {
        match arena.node(id) {
            RegexNode::Capture { .. } => return true,
            RegexNode::Repeat {
                body,
                minimum: 1,
                maximum: Some(1),
                ..
            } => id = body,
            _ => return false,
        }
    }
    false
}

fn expr_accepts_empty(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.bool_nodes.clear();
    scratch.bool_vals.clear();
    push_bounded(&mut scratch.bool_nodes, (root, false), REGEX_WALK_STACK_MAX)?;
    while let Some((id, visited)) = scratch.bool_nodes.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Empty => {
                push_bounded(&mut scratch.bool_vals, true, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Repeat { minimum, .. } => {
                push_bounded(&mut scratch.bool_vals, minimum == 0, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Capture { body, .. } => {
                push_bounded(&mut scratch.bool_nodes, (body, false), REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                if visited {
                    let b = scratch.bool_vals.pop().unwrap_or(false);
                    let a = scratch.bool_vals.pop().unwrap_or(false);
                    push_bounded(&mut scratch.bool_vals, a && b, REGEX_WALK_STACK_MAX)?;
                } else {
                    push_bounded(&mut scratch.bool_nodes, (id, true), REGEX_WALK_STACK_MAX)?;
                    push_bounded(&mut scratch.bool_nodes, (rest, false), REGEX_WALK_STACK_MAX)?;
                    push_bounded(
                        &mut scratch.bool_nodes,
                        (first, false),
                        REGEX_WALK_STACK_MAX,
                    )?;
                }
            }
            RegexNode::Alternate { first, second } => {
                if visited {
                    let b = scratch.bool_vals.pop().unwrap_or(false);
                    let a = scratch.bool_vals.pop().unwrap_or(false);
                    push_bounded(&mut scratch.bool_vals, a || b, REGEX_WALK_STACK_MAX)?;
                } else {
                    push_bounded(&mut scratch.bool_nodes, (id, true), REGEX_WALK_STACK_MAX)?;
                    push_bounded(
                        &mut scratch.bool_nodes,
                        (second, false),
                        REGEX_WALK_STACK_MAX,
                    )?;
                    push_bounded(
                        &mut scratch.bool_nodes,
                        (first, false),
                        REGEX_WALK_STACK_MAX,
                    )?;
                }
            }
            _ => {
                push_bounded(&mut scratch.bool_vals, false, REGEX_WALK_STACK_MAX)?;
            }
        }
    }
    Ok(scratch.bool_vals.pop().unwrap_or(false))
}

fn expr_empty_group_repeat(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.bool_nodes.clear();
    scratch.bool_vals.clear();
    push_bounded(&mut scratch.bool_nodes, (root, false), REGEX_WALK_STACK_MAX)?;
    while let Some((id, visited)) = scratch.bool_nodes.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Repeat { body, .. } => {
                if let RegexNode::Capture { body: inner, .. } = scratch.arena.node(body)
                    && matches!(scratch.arena.node(inner), RegexNode::Empty)
                {
                    push_bounded(&mut scratch.bool_vals, true, REGEX_WALK_STACK_MAX)?;
                } else {
                    push_bounded(&mut scratch.bool_nodes, (body, false), REGEX_WALK_STACK_MAX)?;
                }
            }
            RegexNode::Capture { body, .. } => {
                push_bounded(&mut scratch.bool_nodes, (body, false), REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                if visited {
                    let b = scratch.bool_vals.pop().unwrap_or(false);
                    let a = scratch.bool_vals.pop().unwrap_or(false);
                    push_bounded(&mut scratch.bool_vals, a || b, REGEX_WALK_STACK_MAX)?;
                } else {
                    push_bounded(&mut scratch.bool_nodes, (id, true), REGEX_WALK_STACK_MAX)?;
                    push_bounded(&mut scratch.bool_nodes, (rest, false), REGEX_WALK_STACK_MAX)?;
                    push_bounded(
                        &mut scratch.bool_nodes,
                        (first, false),
                        REGEX_WALK_STACK_MAX,
                    )?;
                }
            }
            RegexNode::Alternate { first, second } => {
                if visited {
                    let b = scratch.bool_vals.pop().unwrap_or(false);
                    let a = scratch.bool_vals.pop().unwrap_or(false);
                    push_bounded(&mut scratch.bool_vals, a && b, REGEX_WALK_STACK_MAX)?;
                } else {
                    push_bounded(&mut scratch.bool_nodes, (id, true), REGEX_WALK_STACK_MAX)?;
                    push_bounded(
                        &mut scratch.bool_nodes,
                        (second, false),
                        REGEX_WALK_STACK_MAX,
                    )?;
                    push_bounded(
                        &mut scratch.bool_nodes,
                        (first, false),
                        REGEX_WALK_STACK_MAX,
                    )?;
                }
            }
            _ => {
                push_bounded(&mut scratch.bool_vals, false, REGEX_WALK_STACK_MAX)?;
            }
        }
    }
    Ok(scratch.bool_vals.pop().unwrap_or(false))
}

fn expr_starts_capture(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.start_cap_stack.clear();
    push_bounded(&mut scratch.start_cap_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.start_cap_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Capture { .. } => return Ok(true),
            RegexNode::Repeat { body, .. } => {
                push_bounded(&mut scratch.start_cap_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                if expr_accepts_empty(scratch, first, steps)? {
                    push_bounded(&mut scratch.start_cap_stack, rest, REGEX_WALK_STACK_MAX)?;
                }
                push_bounded(&mut scratch.start_cap_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Alternate { first, second } => {
                push_bounded(&mut scratch.start_cap_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.start_cap_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(false)
}

fn expr_needs_multibyte(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.bool_stack.clear();
    push_bounded(&mut scratch.bool_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.bool_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Word { .. } | RegexNode::Space { .. } => return Ok(true),
            RegexNode::Assertion(test)
                if !matches!(
                    test,
                    Assertion::First | Assertion::Last | Assertion::BufFirst | Assertion::BufLast
                ) =>
            {
                return Ok(true);
            }
            RegexNode::Bracket {
                negated,
                start,
                len,
            } => {
                if negated
                    || scratch.arena.atoms(start, len).iter().any(|atom| {
                        matches!(
                            atom,
                            BracketAtom::Literal(n) if *n >= 128
                        ) || matches!(atom, BracketAtom::Range { .. } | BracketAtom::Named(_))
                    })
                {
                    return Ok(true);
                }
            }
            RegexNode::Repeat { body, maximum, .. } if maximum != Some(0) => {
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Capture { body, .. } => {
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                push_bounded(&mut scratch.bool_stack, rest, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Alternate { first, second } => {
                push_bounded(&mut scratch.bool_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(false)
}

fn expr_uses_classes(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.bool_stack.clear();
    push_bounded(&mut scratch.bool_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.bool_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Word { .. } | RegexNode::Space { .. } => return Ok(true),
            RegexNode::Assertion(test)
                if !matches!(
                    test,
                    Assertion::First | Assertion::Last | Assertion::BufFirst | Assertion::BufLast
                ) =>
            {
                return Ok(true);
            }
            RegexNode::Bracket { start, len, .. } => {
                if scratch
                    .arena
                    .atoms(start, len)
                    .iter()
                    .any(|atom| matches!(atom, BracketAtom::Named(_)))
                {
                    return Ok(true);
                }
            }
            RegexNode::Capture { body, .. } | RegexNode::Repeat { body, .. } => {
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                push_bounded(&mut scratch.bool_stack, rest, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Alternate { first, second } => {
                push_bounded(&mut scratch.bool_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(false)
}

fn expr_references(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<u16, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    let mut mask = 0u16;
    scratch.bool_stack.clear();
    push_bounded(&mut scratch.bool_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.bool_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Reference(n) if n <= 9 => mask |= 1u16 << n,
            RegexNode::Capture { body, .. } | RegexNode::Repeat { body, .. } => {
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                push_bounded(&mut scratch.bool_stack, rest, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Alternate { first, second } => {
                push_bounded(&mut scratch.bool_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(mask)
}

fn step_fixed_units_visited(scratch: &mut RegexScratch, id: NodeId) -> Result<(), ExpandError> {
    let val = match scratch.arena.node(id) {
        RegexNode::Sequence { .. } => {
            let b = scratch.fixed_vals.pop().flatten();
            let a = scratch.fixed_vals.pop().flatten();
            a.zip(b).and_then(|(x, y)| x.checked_add(y))
        }
        RegexNode::Alternate { .. } => {
            let b = scratch.fixed_vals.pop().flatten();
            let a = scratch.fixed_vals.pop().flatten();
            match (a, b) {
                (Some(x), Some(y)) if x == y => Some(x),
                _ => None,
            }
        }
        RegexNode::Repeat { minimum, .. } => {
            let inner = scratch.fixed_vals.pop().flatten();
            inner.and_then(|n| minimum.checked_mul(n))
        }
        _ => None,
    };
    push_bounded(&mut scratch.fixed_vals, val, REGEX_WALK_STACK_MAX)?;
    Ok(())
}

fn step_fixed_units(
    scratch: &mut RegexScratch,
    id: NodeId,
    visited: bool,
) -> Result<(), ExpandError> {
    if visited {
        return step_fixed_units_visited(scratch, id);
    }
    let lim = REGEX_WALK_STACK_MAX;
    match scratch.arena.node(id) {
        RegexNode::Never | RegexNode::Empty | RegexNode::Assertion(_) => {
            push_bounded(&mut scratch.fixed_vals, Some(0), lim)?;
        }
        RegexNode::Literal(_)
        | RegexNode::Dot
        | RegexNode::Bracket { .. }
        | RegexNode::Word { .. }
        | RegexNode::Space { .. } => {
            push_bounded(&mut scratch.fixed_vals, Some(1), lim)?;
        }
        RegexNode::Capture { body, .. } => {
            push_bounded(&mut scratch.fixed_stack, (body, false), lim)?;
        }
        RegexNode::Sequence { first, rest } => {
            push_bounded(&mut scratch.fixed_stack, (id, true), lim)?;
            push_bounded(&mut scratch.fixed_stack, (rest, false), lim)?;
            push_bounded(&mut scratch.fixed_stack, (first, false), lim)?;
        }
        RegexNode::Alternate { first, second } => {
            push_bounded(&mut scratch.fixed_stack, (id, true), lim)?;
            push_bounded(&mut scratch.fixed_stack, (second, false), lim)?;
            push_bounded(&mut scratch.fixed_stack, (first, false), lim)?;
        }
        RegexNode::Repeat {
            body,
            minimum,
            maximum,
            ..
        } if maximum == Some(minimum) => {
            push_bounded(&mut scratch.fixed_stack, (id, true), lim)?;
            push_bounded(&mut scratch.fixed_stack, (body, false), lim)?;
        }
        RegexNode::Reference(_) | RegexNode::Repeat { .. } => {
            push_bounded(&mut scratch.fixed_vals, None, lim)?;
        }
    }
    Ok(())
}

fn expr_fixed_units(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<Option<u32>, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.fixed_stack.clear();
    scratch.fixed_vals.clear();
    push_bounded(
        &mut scratch.fixed_stack,
        (root, false),
        REGEX_WALK_STACK_MAX,
    )?;
    while let Some((id, visited)) = scratch.fixed_stack.pop() {
        charge_walk(&mut walk, steps)?;
        step_fixed_units(scratch, id, visited)?;
    }
    Ok(scratch.fixed_vals.pop().flatten())
}

fn expr_unequal_alternatives(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.queue_stack.clear();
    push_bounded(&mut scratch.queue_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.queue_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Alternate { first, second } => {
                if expr_fixed_units(scratch, id, steps)?.is_none() {
                    return Ok(true);
                }
                push_bounded(&mut scratch.queue_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.queue_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                push_bounded(&mut scratch.queue_stack, rest, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.queue_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Capture { body, .. } | RegexNode::Repeat { body, .. } => {
                push_bounded(&mut scratch.queue_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(false)
}

fn ambiguous_interval(
    scratch: &mut RegexScratch,
    refs: u16,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.bool_stack.clear();
    push_bounded(&mut scratch.bool_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.bool_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Repeat {
                body,
                maximum,
                interval,
                ..
            } => {
                if interval
                    && maximum.is_some_and(|hi| hi > 1)
                    && let RegexNode::Capture {
                        id: cap_id,
                        body: inner,
                    } = scratch.arena.node(body)
                    && cap_id <= 9
                    && (refs & (1u16 << cap_id)) != 0
                    && expr_unequal_alternatives(scratch, inner, steps)?
                {
                    return Ok(true);
                }
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Capture { body, .. } => {
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                push_bounded(&mut scratch.bool_stack, rest, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Alternate { first, second } => {
                push_bounded(&mut scratch.bool_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(false)
}

fn dead_interval_refs(
    scratch: &mut RegexScratch,
    capture: bool,
    refs: u16,
    root: NodeId,
    steps: &mut u32,
) -> Result<u16, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    let mut dead = 0u16;
    scratch.bool_stack.clear();
    push_bounded(&mut scratch.bool_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.bool_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Repeat {
                body,
                minimum,
                maximum,
                interval: true,
            } => {
                if let Some(hi) = maximum
                    && hi > 1
                    && minimum != 1
                    && let RegexNode::Capture {
                        id: cap_id,
                        body: inner,
                    } = scratch.arena.node(body)
                    && cap_id <= 9
                    && (refs & (1u16 << cap_id)) != 0
                    && let RegexNode::Repeat {
                        minimum: lo,
                        maximum: None,
                        ..
                    } = scratch.arena.node(inner)
                    && (lo > 0 || capture)
                {
                    dead |= 1u16 << cap_id;
                }
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Repeat { body, .. } | RegexNode::Capture { body, .. } => {
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                push_bounded(&mut scratch.bool_stack, rest, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Alternate { first, second } => {
                push_bounded(&mut scratch.bool_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(dead)
}

fn rebuild_compound_visited(scratch: &mut RegexScratch, id: NodeId) -> Result<(), ExpandError> {
    let node = match scratch.arena.node(id) {
        RegexNode::Capture { id: cid, body } => {
            let nb = scratch.tree_results.pop().unwrap_or(body);
            push_node(&mut scratch.arena, RegexNode::Capture { id: cid, body: nb })?
        }
        RegexNode::Repeat {
            body,
            minimum,
            maximum,
            interval,
        } => {
            let nb = scratch.tree_results.pop().unwrap_or(body);
            push_node(
                &mut scratch.arena,
                RegexNode::Repeat {
                    body: nb,
                    minimum,
                    maximum,
                    interval,
                },
            )?
        }
        RegexNode::Sequence { first, rest } => {
            let nr = scratch.tree_results.pop().unwrap_or(rest);
            let nf = scratch.tree_results.pop().unwrap_or(first);
            push_node(
                &mut scratch.arena,
                RegexNode::Sequence {
                    first: nf,
                    rest: nr,
                },
            )?
        }
        RegexNode::Alternate { first, second } => {
            let ns = scratch.tree_results.pop().unwrap_or(second);
            let nf = scratch.tree_results.pop().unwrap_or(first);
            push_node(
                &mut scratch.arena,
                RegexNode::Alternate {
                    first: nf,
                    second: ns,
                },
            )?
        }
        _ => id,
    };
    push_bounded(&mut scratch.tree_results, node, REGEX_WALK_STACK_MAX)?;
    Ok(())
}

fn rebuild_compound_node(
    scratch: &mut RegexScratch,
    id: NodeId,
    visited: bool,
) -> Result<(), ExpandError> {
    if visited {
        return rebuild_compound_visited(scratch, id);
    }
    match scratch.arena.node(id) {
        RegexNode::Capture { body, .. } | RegexNode::Repeat { body, .. } => {
            push_bounded(&mut scratch.tree_nodes, (id, true), REGEX_WALK_STACK_MAX)?;
            push_bounded(&mut scratch.tree_nodes, (body, false), REGEX_WALK_STACK_MAX)?;
        }
        RegexNode::Sequence { first, rest } => {
            push_bounded(&mut scratch.tree_nodes, (id, true), REGEX_WALK_STACK_MAX)?;
            push_bounded(&mut scratch.tree_nodes, (rest, false), REGEX_WALK_STACK_MAX)?;
            push_bounded(
                &mut scratch.tree_nodes,
                (first, false),
                REGEX_WALK_STACK_MAX,
            )?;
        }
        RegexNode::Alternate { first, second } => {
            push_bounded(&mut scratch.tree_nodes, (id, true), REGEX_WALK_STACK_MAX)?;
            push_bounded(
                &mut scratch.tree_nodes,
                (second, false),
                REGEX_WALK_STACK_MAX,
            )?;
            push_bounded(
                &mut scratch.tree_nodes,
                (first, false),
                REGEX_WALK_STACK_MAX,
            )?;
        }
        _ => {
            push_bounded(&mut scratch.tree_results, id, REGEX_WALK_STACK_MAX)?;
        }
    }
    Ok(())
}

fn kill_references(
    scratch: &mut RegexScratch,
    dead: u16,
    root: NodeId,
    steps: &mut u32,
) -> Result<NodeId, ExpandError> {
    if dead == 0 {
        return Ok(root);
    }
    let mut walk = REGEX_NODES_MAX;
    scratch.tree_nodes.clear();
    scratch.tree_results.clear();
    push_bounded(&mut scratch.tree_nodes, (root, false), REGEX_WALK_STACK_MAX)?;
    while let Some((id, visited)) = scratch.tree_nodes.pop() {
        charge_walk(&mut walk, steps)?;
        if let RegexNode::Reference(n) = scratch.arena.node(id)
            && n <= 9
            && (dead & (1u16 << n)) != 0
        {
            let node = push_node(&mut scratch.arena, RegexNode::Never)?;
            push_bounded(&mut scratch.tree_results, node, REGEX_WALK_STACK_MAX)?;
        } else {
            rebuild_compound_node(scratch, id, visited)?;
        }
    }
    Ok(scratch.tree_results.pop().unwrap_or(root))
}

fn rebuild_interval_repeat(
    scratch: &mut RegexScratch,
    refs: u16,
    body: NodeId,
    walked: NodeId,
    minimum: u32,
    maximum: Option<u32>,
    interval: bool,
) -> Result<NodeId, ExpandError> {
    if interval
        && let Some(hi) = maximum
        && hi > 1
        && let RegexNode::Capture {
            id: cid,
            body: inner,
        } = scratch.arena.node(body)
        && cid <= 9
        && (refs & (1u16 << cid)) != 0
        && !matches!(
            scratch.arena.node(inner),
            RegexNode::Repeat { maximum: None, .. }
        )
    {
        let upper = push_node(
            &mut scratch.arena,
            RegexNode::Repeat {
                body: walked,
                minimum: hi,
                maximum: Some(hi),
                interval: true,
            },
        )?;
        if minimum == hi {
            Ok(upper)
        } else {
            let lower = push_node(
                &mut scratch.arena,
                RegexNode::Repeat {
                    body: walked,
                    minimum,
                    maximum: Some(minimum),
                    interval: true,
                },
            )?;
            push_node(
                &mut scratch.arena,
                RegexNode::Alternate {
                    first: upper,
                    second: lower,
                },
            )
        }
    } else {
        push_node(
            &mut scratch.arena,
            RegexNode::Repeat {
                body: walked,
                minimum,
                maximum,
                interval,
            },
        )
    }
}

fn interval_references(
    scratch: &mut RegexScratch,
    capture: bool,
    refs: u16,
    root: NodeId,
    steps: &mut u32,
) -> Result<NodeId, ExpandError> {
    let dead = dead_interval_refs(scratch, capture, refs, root, steps)?;
    let mut walk = REGEX_NODES_MAX;
    scratch.tree_nodes.clear();
    scratch.tree_results.clear();
    push_bounded(&mut scratch.tree_nodes, (root, false), REGEX_WALK_STACK_MAX)?;
    while let Some((id, visited)) = scratch.tree_nodes.pop() {
        charge_walk(&mut walk, steps)?;
        if let RegexNode::Repeat {
            body,
            minimum,
            maximum,
            interval,
        } = scratch.arena.node(id)
        {
            if visited {
                let walked = scratch.tree_results.pop().unwrap_or(body);
                let rebuilt = rebuild_interval_repeat(
                    scratch, refs, body, walked, minimum, maximum, interval,
                )?;
                push_bounded(&mut scratch.tree_results, rebuilt, REGEX_WALK_STACK_MAX)?;
            } else {
                push_bounded(&mut scratch.tree_nodes, (id, true), REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.tree_nodes, (body, false), REGEX_WALK_STACK_MAX)?;
            }
        } else {
            rebuild_compound_node(scratch, id, visited)?;
        }
    }
    let walked = scratch.tree_results.pop().unwrap_or(root);
    kill_references(scratch, dead, walked, steps)
}

fn expr_has_assertion(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.bool_stack.clear();
    push_bounded(&mut scratch.bool_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.bool_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Assertion(_) => return Ok(true),
            RegexNode::Capture { body, .. } | RegexNode::Repeat { body, .. } => {
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                push_bounded(&mut scratch.bool_stack, rest, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Alternate { first, second } => {
                push_bounded(&mut scratch.bool_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(false)
}

fn step_relax_assertion(
    scratch: &mut RegexScratch,
    id: NodeId,
    di: bool,
    de: bool,
) -> Result<(), ExpandError> {
    let lim = REGEX_WALK_STACK_MAX;
    match scratch.arena.node(id) {
        RegexNode::Assertion(_) => {
            let node = if de {
                push_node(&mut scratch.arena, RegexNode::Empty)?
            } else {
                id
            };
            push_bounded(&mut scratch.tree_results, node, lim)?;
        }
        RegexNode::Capture { body, .. } => {
            push_bounded(&mut scratch.relax_stack, (id, di, de, true), lim)?;
            push_bounded(&mut scratch.relax_stack, (body, di, de, false), lim)?;
        }
        RegexNode::Repeat {
            body,
            minimum,
            maximum,
            ..
        } => {
            let child_de = if maximum.is_none() && minimum == 0 {
                di
            } else {
                de
            };
            push_bounded(&mut scratch.relax_stack, (id, di, de, true), lim)?;
            push_bounded(&mut scratch.relax_stack, (body, di, child_de, false), lim)?;
        }
        RegexNode::Alternate { first, second } => {
            push_bounded(&mut scratch.relax_stack, (id, di, de, true), lim)?;
            push_bounded(&mut scratch.relax_stack, (second, di, de, false), lim)?;
            push_bounded(&mut scratch.relax_stack, (first, di, de, false), lim)?;
        }
        RegexNode::Sequence { first, rest } => {
            push_bounded(&mut scratch.relax_stack, (id, di, de, true), lim)?;
            push_bounded(&mut scratch.relax_stack, (rest, di, de, false), lim)?;
            push_bounded(&mut scratch.relax_stack, (first, di, di, false), lim)?;
        }
        _ => {
            push_bounded(&mut scratch.tree_results, id, lim)?;
        }
    }
    Ok(())
}

fn relax_assertions(
    scratch: &mut RegexScratch,
    root: NodeId,
    drop_inner: bool,
    drop_exit: bool,
    steps: &mut u32,
) -> Result<NodeId, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.relax_stack.clear();
    let res_base = scratch.tree_results.len();
    push_bounded(
        &mut scratch.relax_stack,
        (root, drop_inner, drop_exit, false),
        REGEX_WALK_STACK_MAX,
    )?;
    while let Some((id, di, de, visited)) = scratch.relax_stack.pop() {
        charge_walk(&mut walk, steps)?;
        if visited {
            rebuild_compound_node(scratch, id, true)?;
        } else {
            step_relax_assertion(scratch, id, di, de)?;
        }
    }
    let result = scratch.tree_results.pop().unwrap_or(root);
    scratch.tree_results.truncate(res_base);
    Ok(result)
}

fn forward_repeat(
    scratch: &mut RegexScratch,
    orig_body: NodeId,
    item: NodeId,
    lo: u32,
    hi: Option<u32>,
    interval: bool,
    steps: &mut u32,
) -> Result<NodeId, ExpandError> {
    let has = expr_has_assertion(scratch, orig_body, steps)?;
    if !has || hi.map_or(lo == 0, |n| n < lo || n <= 1) {
        return push_node(
            &mut scratch.arena,
            RegexNode::Repeat {
                body: item,
                minimum: lo,
                maximum: hi,
                interval,
            },
        );
    }
    let item_l = relax_assertions(scratch, item, true, false, steps)?;
    let item_t = relax_assertions(scratch, item, false, true, steps)?;
    let item_lt = relax_assertions(scratch, item, true, true, steps)?;
    match hi {
        None => {
            let tail = push_node(
                &mut scratch.arena,
                RegexNode::Repeat {
                    body: item_l,
                    minimum: 0,
                    maximum: None,
                    interval,
                },
            )?;
            let mand = build_mand_forward(scratch, item, item_l, item_t, item_lt, lo, interval)?;
            push_node(
                &mut scratch.arena,
                RegexNode::Sequence {
                    first: mand,
                    rest: tail,
                },
            )
        }
        Some(n) => {
            let k = n - lo;
            let mand_opt = if lo == 0 {
                None
            } else {
                Some(build_mand_forward(
                    scratch, item, item_l, item_t, item_lt, lo, interval,
                )?)
            };
            let opt_opt =
                build_opt_forward(scratch, item, item_l, item_t, item_lt, lo, k, interval)?;
            match (mand_opt, opt_opt) {
                (Some(m), Some(o)) => push_node(
                    &mut scratch.arena,
                    RegexNode::Sequence { first: m, rest: o },
                ),
                (Some(m), None) => Ok(m),
                (None, Some(o)) => Ok(o),
                (None, None) => push_node(&mut scratch.arena, RegexNode::Empty),
            }
        }
    }
}

fn build_mand_forward(
    scratch: &mut RegexScratch,
    item: NodeId,
    item_l: NodeId,
    item_t: NodeId,
    item_lt: NodeId,
    lo: u32,
    interval: bool,
) -> Result<NodeId, ExpandError> {
    if lo == 1 {
        Ok(item)
    } else if lo == 2 {
        push_node(
            &mut scratch.arena,
            RegexNode::Sequence {
                first: item_t,
                rest: item_l,
            },
        )
    } else {
        let mid = push_node(
            &mut scratch.arena,
            RegexNode::Repeat {
                body: item_lt,
                minimum: lo - 2,
                maximum: Some(lo - 2),
                interval,
            },
        )?;
        let right = push_node(
            &mut scratch.arena,
            RegexNode::Sequence {
                first: mid,
                rest: item_l,
            },
        )?;
        push_node(
            &mut scratch.arena,
            RegexNode::Sequence {
                first: item_t,
                rest: right,
            },
        )
    }
}

fn build_opt_forward_zero(
    scratch: &mut RegexScratch,
    item_l: NodeId,
    item_t: NodeId,
    item_lt: NodeId,
    empty: NodeId,
    k: u32,
    interval: bool,
) -> Result<NodeId, ExpandError> {
    let alt_t = push_node(
        &mut scratch.arena,
        RegexNode::Alternate {
            first: item_t,
            second: empty,
        },
    )?;
    let pfx = if k == 2 {
        alt_t
    } else {
        let mid = push_node(
            &mut scratch.arena,
            RegexNode::Repeat {
                body: item_lt,
                minimum: 0,
                maximum: Some(k - 2),
                interval,
            },
        )?;
        push_node(
            &mut scratch.arena,
            RegexNode::Sequence {
                first: alt_t,
                rest: mid,
            },
        )?
    };
    push_node(
        &mut scratch.arena,
        RegexNode::Sequence {
            first: pfx,
            rest: item_l,
        },
    )
}

fn build_opt_forward(
    scratch: &mut RegexScratch,
    item: NodeId,
    item_l: NodeId,
    item_t: NodeId,
    item_lt: NodeId,
    lo: u32,
    k: u32,
    interval: bool,
) -> Result<Option<NodeId>, ExpandError> {
    if k == 0 {
        return Ok(None);
    }
    if k == 1 {
        let rep = RegexNode::Repeat {
            body: if lo == 0 { item } else { item_l },
            minimum: 0,
            maximum: Some(1),
            interval,
        };
        return Ok(Some(push_node(&mut scratch.arena, rep)?));
    }
    let empty = push_node(&mut scratch.arena, RegexNode::Empty)?;
    let seq = if lo == 0 {
        build_opt_forward_zero(scratch, item_l, item_t, item_lt, empty, k, interval)?
    } else {
        let mid = push_node(
            &mut scratch.arena,
            RegexNode::Repeat {
                body: item_lt,
                minimum: 0,
                maximum: Some(k - 1),
                interval,
            },
        )?;
        push_node(
            &mut scratch.arena,
            RegexNode::Sequence {
                first: mid,
                rest: item_l,
            },
        )?
    };
    Ok(Some(push_node(
        &mut scratch.arena,
        RegexNode::Alternate {
            first: seq,
            second: empty,
        },
    )?))
}

fn expr_forward(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<NodeId, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.tree_nodes.clear();
    scratch.tree_results.clear();
    push_bounded(&mut scratch.tree_nodes, (root, false), REGEX_WALK_STACK_MAX)?;
    while let Some((id, visited)) = scratch.tree_nodes.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Repeat {
                body,
                minimum,
                maximum,
                interval,
            } => {
                if visited {
                    let item = scratch.tree_results.pop().unwrap_or(body);
                    let built =
                        forward_repeat(scratch, body, item, minimum, maximum, interval, steps)?;
                    push_bounded(&mut scratch.tree_results, built, REGEX_WALK_STACK_MAX)?;
                } else {
                    push_bounded(&mut scratch.tree_nodes, (id, true), REGEX_WALK_STACK_MAX)?;
                    push_bounded(&mut scratch.tree_nodes, (body, false), REGEX_WALK_STACK_MAX)?;
                }
            }
            _ => rebuild_compound_node(scratch, id, visited)?,
        }
    }
    Ok(scratch.tree_results.pop().unwrap_or(root))
}

fn expr_has_next_assertion(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.bool_stack.clear();
    push_bounded(&mut scratch.bool_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.bool_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Assertion(test)
                if !matches!(test, Assertion::First | Assertion::BufFirst) =>
            {
                return Ok(true);
            }
            RegexNode::Capture { body, .. } | RegexNode::Repeat { body, .. } => {
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                push_bounded(&mut scratch.bool_stack, rest, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Alternate { first, second } => {
                push_bounded(&mut scratch.bool_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(false)
}

fn expr_has_mb_atom(
    scratch: &mut RegexScratch,
    root: NodeId,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    let mut walk = REGEX_NODES_MAX;
    scratch.bool_stack.clear();
    push_bounded(&mut scratch.bool_stack, root, REGEX_WALK_STACK_MAX)?;
    while let Some(id) = scratch.bool_stack.pop() {
        charge_walk(&mut walk, steps)?;
        match scratch.arena.node(id) {
            RegexNode::Dot
            | RegexNode::Bracket { .. }
            | RegexNode::Word { .. }
            | RegexNode::Space { .. } => return Ok(true),
            RegexNode::Capture { body, .. } | RegexNode::Repeat { body, .. } => {
                push_bounded(&mut scratch.bool_stack, body, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Sequence { first, rest } => {
                push_bounded(&mut scratch.bool_stack, rest, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            RegexNode::Alternate { first, second } => {
                push_bounded(&mut scratch.bool_stack, second, REGEX_WALK_STACK_MAX)?;
                push_bounded(&mut scratch.bool_stack, first, REGEX_WALK_STACK_MAX)?;
            }
            _ => {}
        }
    }
    Ok(false)
}

fn mb_advance<L: Lookup>(
    lookup: &L,
    fold: bool,
    mb_mode: MbMode,
    exit_tag: TagId,
    cursor: Cursor,
    n: u32,
    size: u8,
    scratch: &mut RegexScratch,
) -> Result<(), ExpandError> {
    let size_u32 = u32::from(size);
    let is_mb = size > 1 && (!fold || encoded_shape(folded_point(lookup, true, n)).0 > 1);
    let next_pos = cursor.position + size_u32;
    match mb_mode {
        MbMode::Strict => {
            let next = scratch.advance_cursor(cursor, size_u32)?;
            push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
        }
        MbMode::Record => {
            let mut next = scratch.advance_cursor(cursor, size_u32)?;
            if is_mb {
                let pos_tag = scratch.cons_tag(next_pos, exit_tag)?;
                let rec_tag = scratch.cons_tag(5, pos_tag)?;
                next = scratch.mark_visited(rec_tag, next)?;
            }
            push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
        }
        MbMode::Sift => {
            if scratch.visited_contains(cursor.visited, TagId::FOUR) {
                if is_mb {
                    let pos_tag = scratch.cons_tag(next_pos, exit_tag)?;
                    let ok = scratch
                        .mb_allowed
                        .iter()
                        .any(|&allowed| scratch.tags_eq(allowed, pos_tag));
                    if ok {
                        let next = scratch.advance_cursor(cursor, size_u32)?;
                        push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
                    }
                }
            } else {
                let next = scratch.advance_cursor(cursor, size_u32)?;
                push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
            }
        }
    }
    Ok(())
}

fn eval_literal_leaf<L: Lookup>(
    lookup: &L,
    fold: bool,
    input: &[u8],
    sym: Symbol,
    cursor: Cursor,
    scratch: &mut RegexScratch,
) -> Result<(), ExpandError> {
    if scratch.visited_contains(cursor.visited, TagId::FOUR) {
        return Ok(());
    }
    let pos = cursor.position as usize;
    match sym {
        Symbol::Byte(n) if n >= 128 => {
            if raw_at(lookup, fold, input, scratch, pos) == Some(n) {
                let next = scratch.advance_cursor(cursor, 1)?;
                push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
            }
        }
        Symbol::Byte(n) => {
            if let Some((p, sz)) = scratch.units.get(pos).copied().flatten()
                && folded_point(lookup, fold, u32::from(n)) == folded_point(lookup, fold, p)
            {
                let next = scratch.advance_cursor(cursor, u32::from(sz))?;
                push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
            }
        }
        Symbol::Multibyte(n) => {
            if let Some((p, sz)) = scratch.units.get(pos).copied().flatten()
                && folded_point(lookup, fold, n) == folded_point(lookup, fold, p)
            {
                let next = scratch.advance_cursor(cursor, u32::from(sz))?;
                push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
            }
        }
    }
    Ok(())
}

fn eval_unit_leaf<L: Lookup>(
    lookup: &L,
    fold: bool,
    multibyte: bool,
    mb_mode: MbMode,
    call: EvalCall,
    node: RegexNode,
    scratch: &mut RegexScratch,
) -> Result<(), ExpandError> {
    let pos = call.cursor.position as usize;
    let Some((n, sz)) = scratch.units.get(pos).copied().flatten() else {
        return Ok(());
    };
    let hit = match node {
        RegexNode::Dot => n != 0 && (!multibyte || !is_surrogate(n)),
        RegexNode::Bracket {
            negated,
            start: b_start,
            len,
        } => {
            !is_surrogate(n)
                && (match_bracket(lookup, fold, n, scratch.arena.atoms(b_start, len)) != negated)
        }
        RegexNode::Word { negated } => !is_surrogate(n) && (word_point(lookup, n) != negated),
        RegexNode::Space { negated } => {
            !is_surrogate(n) && (char_class(lookup, CharClass::Space, n) != negated)
        }
        _ => false,
    };
    if hit {
        mb_advance(
            lookup,
            fold,
            mb_mode,
            call.env.exit_tag,
            call.cursor,
            n,
            sz,
            scratch,
        )?;
    }
    Ok(())
}

fn eval_leaf<L: Lookup>(
    lookup: &L,
    fold: bool,
    input: &[u8],
    multibyte: bool,
    start: u32,
    mb_mode: MbMode,
    call: EvalCall,
    scratch: &mut RegexScratch,
) -> Result<(), ExpandError> {
    scratch.val_cursors.clear();
    let cursor = call.cursor;
    let pos = cursor.position as usize;
    let node = scratch.arena.node(call.expr);
    match node {
        RegexNode::Empty => {
            push_bounded(&mut scratch.val_cursors, cursor, REGEX_CURSORS_MAX)?;
        }
        RegexNode::Literal(sym) => eval_literal_leaf(lookup, fold, input, sym, cursor, scratch)?,
        RegexNode::Dot
        | RegexNode::Bracket { .. }
        | RegexNode::Word { .. }
        | RegexNode::Space { .. } => {
            eval_unit_leaf(lookup, fold, multibyte, mb_mode, call, node, scratch)?;
        }
        RegexNode::Assertion(test) => {
            eval_assertion_leaf(
                lookup,
                input,
                start,
                mb_mode,
                call.env.drop_exit,
                test,
                cursor,
                scratch,
            )?;
        }
        RegexNode::Reference(id) => {
            if !scratch.visited_contains(cursor.visited, TagId::FOUR)
                && let Some((cs, ce)) = lookup_capture(&scratch.captures, cursor.captures, id)
                && let Some(sz) =
                    reference_length(lookup, fold, input, scratch, pos, cs as usize, ce as usize)?
            {
                let next = scratch.advance_cursor(cursor, sz)?;
                push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum AssertionPolicy {
    DropPlain,
    DropMarkOne,
    Strict { sift_mark: bool },
}

fn push_assertion_result(
    policy: AssertionPolicy,
    ok: bool,
    cursor: Cursor,
    scratch: &mut RegexScratch,
) -> Result<(), ExpandError> {
    match policy {
        AssertionPolicy::DropPlain => {
            push_bounded(&mut scratch.val_cursors, cursor, REGEX_CURSORS_MAX)?;
        }
        AssertionPolicy::DropMarkOne => {
            let next = if ok {
                cursor
            } else {
                scratch.mark_visited(TagId::ONE, cursor)?
            };
            push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
        }
        AssertionPolicy::Strict { sift_mark } => {
            if ok {
                let next = scratch.mark_visited(TagId::ZERO, cursor)?;
                push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
            } else if sift_mark {
                let next = scratch.mark_visited(TagId::FOUR, cursor)?;
                push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
            }
        }
    }
    Ok(())
}

fn eval_assertion_leaf<L: Lookup>(
    lookup: &L,
    input: &[u8],
    start: u32,
    mb_mode: MbMode,
    drop_exit: bool,
    test: Assertion,
    cursor: Cursor,
    scratch: &mut RegexScratch,
) -> Result<(), ExpandError> {
    let pos = cursor.position as usize;
    let is_sift = mb_mode == MbMode::Sift;
    let word_before = || {
        scratch
            .previous
            .get(pos)
            .copied()
            .flatten()
            .is_some_and(|cp| word_boundary_point(lookup, cp))
    };
    let drop_one = if drop_exit {
        AssertionPolicy::DropMarkOne
    } else {
        AssertionPolicy::Strict { sift_mark: false }
    };
    let drop_plain = |sift_mark| {
        if drop_exit {
            AssertionPolicy::DropPlain
        } else {
            AssertionPolicy::Strict { sift_mark }
        }
    };
    match test {
        Assertion::First => {
            let ok = pos == 0 || (cursor.position > start && input.get(pos - 1) == Some(&b'\n'));
            push_assertion_result(drop_one, ok, cursor, scratch)
        }
        Assertion::BufFirst => push_assertion_result(drop_one, pos == 0, cursor, scratch),
        Assertion::WordStart => {
            let before = word_before();
            let after = word_at(lookup, input, scratch, pos);
            let policy = if drop_exit {
                AssertionPolicy::DropMarkOne
            } else {
                AssertionPolicy::Strict {
                    sift_mark: is_sift && !before,
                }
            };
            push_assertion_result(policy, !before && after, cursor, scratch)
        }
        Assertion::WordEnd => {
            let before = word_before();
            let after = word_at(lookup, input, scratch, pos);
            push_assertion_result(
                drop_plain(is_sift && before),
                before && !after,
                cursor,
                scratch,
            )
        }
        Assertion::Last if !drop_exit && pos != input.len() && input.get(pos) == Some(&b'\n') => {
            let marked = scratch.mark_visited(TagId::ZERO, cursor)?;
            let next = scratch.mark_visited(TagId::NIL, marked)?;
            push_bounded(&mut scratch.val_cursors, next, REGEX_CURSORS_MAX)?;
            Ok(())
        }
        Assertion::Last | Assertion::BufLast => {
            push_assertion_result(drop_plain(is_sift), pos == input.len(), cursor, scratch)
        }
        Assertion::Boundary | Assertion::Interior => {
            let ok = eval_assertion(lookup, input, scratch, pos, test);
            push_assertion_result(drop_plain(is_sift), ok, cursor, scratch)
        }
    }
}

fn rollback_opt(mc: Cursor, lp: Option<Cursor>, sc: Cursor) -> Cursor {
    match lp {
        Some(prev) if sc.position == mc.position => Cursor {
            visited: sc.visited,
            ..prev
        },
        _ => sc,
    }
}

fn start_repeat(
    input_len: u32,
    call: EvalCall,
    body: NodeId,
    minimum: u32,
    maximum: Option<u32>,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    push_bounded(
        &mut scratch.eval_stack,
        EvalFrame::RestoreCapture {
            body,
            minimum,
            unbounded: maximum.is_none(),
            duplicated: call.env.duplicated,
            start_pos: call.cursor.position,
        },
        REGEX_STACK_MAX,
    )?;
    match maximum {
        None if minimum == 0 => {
            let count = 2 * input_len.saturating_sub(call.cursor.position) + 1;
            let rollback = !call.env.duplicated && expr_is_capture(&scratch.arena, body);
            let env = EvalEnv {
                path: scratch.cons_tag(0, call.env.path)?,
                node_tag: scratch.cons_tag(0, call.env.node_tag)?,
                exit_tag: scratch.cons_tag(2, call.env.node_tag)?,
                duplicated: call.env.duplicated,
                drop_inner: call.env.drop_inner,
                drop_exit: call.env.drop_inner,
            };
            let spec = StarSpec {
                body,
                env,
                rollback,
                remaining: count,
                progressed: false,
                after_empty: false,
            };
            start_star(spec, call.cursor, budget, scratch)
        }
        Some(hi) if hi < minimum => {
            scratch.val_cursors.clear();
            Ok(None)
        }
        _ => start_mand(call, body, minimum, maximum, budget, scratch),
    }
}

fn start_star(
    spec: StarSpec,
    cursor: Cursor,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    if spec.remaining == 0 {
        scratch.val_cursors.clear();
        push_bounded(&mut scratch.val_cursors, cursor, REGEX_CURSORS_MAX)?;
        return Ok(None);
    }
    budget.spend()?;
    push_bounded(
        &mut scratch.eval_stack,
        EvalFrame::RepeatStarStep {
            spec: StarSpec {
                remaining: spec.remaining - 1,
                ..spec
            },
            cursor,
        },
        REGEX_STACK_MAX,
    )?;
    Ok(Some(EvalCall {
        expr: spec.body,
        env: spec.env,
        cursor,
    }))
}

fn start_mand(
    call: EvalCall,
    body: NodeId,
    minimum: u32,
    maximum: Option<u32>,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    let front_start = push_bounded(
        &mut scratch.mand_stack,
        (call.cursor, None),
        REGEX_CURSORS_MAX,
    )?;
    let front_end = front_start + 1;
    let spec = MandSpec {
        body,
        env: call.env,
        minimum,
        maximum,
        origin_pos: call.cursor.position,
    };
    if minimum == 0 {
        let acc_start = len_u32(scratch.acc_stack.len())?;
        return step_mand_tail(
            spec,
            front_start,
            front_end,
            front_start,
            acc_start,
            budget,
            scratch,
        );
    }
    budget.spend()?;
    let (cur_cursor, cur_lp) = scratch.mand_stack[front_start as usize];
    let step_call = mand_step_call(spec, 0, cur_cursor, scratch)?;
    push_bounded(
        &mut scratch.eval_stack,
        EvalFrame::RepeatMandStep {
            spec,
            remaining: minimum - 1,
            idx: 0,
            front_start,
            front_end,
            front_pos: front_start + 1,
            next_start: front_end,
            cur_cursor,
            cur_lp,
        },
        REGEX_STACK_MAX,
    )?;
    Ok(Some(step_call))
}

fn mand_step_call(
    spec: MandSpec,
    idx: u32,
    cursor: Cursor,
    scratch: &mut RegexScratch,
) -> Result<EvalCall, ExpandError> {
    let (sub_path, sub_node, sub_exit) = match spec.maximum {
        None => {
            let sp = scratch.cons_tag(idx + 1, spec.env.path)?;
            let sn = scratch.cons_tag(idx + 1, spec.env.node_tag)?;
            let se = if idx + 1 == spec.minimum {
                scratch.cons_tag(2, spec.env.node_tag)?
            } else {
                scratch.cons_tag(idx + 3, spec.env.node_tag)?
            };
            (sp, sn, se)
        }
        Some(hi) => {
            let extra = hi - spec.minimum;
            let sp = scratch.cons_tag(2 * idx, spec.env.path)?;
            let sn = scratch.cons_tag(2 * idx, spec.env.node_tag)?;
            let se = if idx + 1 == spec.minimum && extra == 0 {
                spec.env.exit_tag
            } else {
                scratch.cons_tag(2 * idx + 3, spec.env.node_tag)?
            };
            (sp, sn, se)
        }
    };
    Ok(EvalCall {
        expr: spec.body,
        env: EvalEnv {
            path: sub_path,
            node_tag: sub_node,
            exit_tag: sub_exit,
            duplicated: spec.env.duplicated || idx > 0,
            drop_inner: spec.env.drop_inner || idx > 0,
            drop_exit: if idx > 0 { false } else { spec.env.drop_exit },
        },
        cursor,
    })
}

fn step_mand_tail_bounded(
    spec: MandSpec,
    hi: u32,
    mc: Cursor,
    lp: Option<Cursor>,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    let extra = hi - spec.minimum;
    if extra == 0 {
        scratch.val_cursors.clear();
        push_bounded(&mut scratch.val_cursors, mc, REGEX_CURSORS_MAX)?;
        return Ok(None);
    }
    let rem = extra - 1;
    if spec.minimum >= 1 && !spec.env.duplicated && expr_is_capture(&scratch.arena, spec.body) {
        let p1 = scratch.cons_tag(1, spec.env.path)?;
        let n1 = scratch.cons_tag(1, spec.env.node_tag)?;
        push_bounded(
            &mut scratch.eval_stack,
            EvalFrame::RepeatOptFirstRollback {
                body: spec.body,
                path: spec.env.path,
                node_tag: spec.env.node_tag,
                rem,
                mc,
                lp,
            },
            REGEX_STACK_MAX,
        )?;
        return Ok(Some(EvalCall {
            expr: spec.body,
            env: EvalEnv {
                path: p1,
                node_tag: n1,
                exit_tag: n1,
                duplicated: true,
                drop_inner: true,
                drop_exit: false,
            },
            cursor: mc,
        }));
    }
    let opt_acc_start = push_bounded(&mut scratch.acc_stack, mc, REGEX_CURSORS_MAX)?;
    let front_start = push_bounded(&mut scratch.input_stack, mc, REGEX_CURSORS_MAX)?;
    let opt_spec = OptSpec {
        body: spec.body,
        env: spec.env,
        minimum: spec.minimum,
        rem_total: rem,
        force_dup: false,
    };
    start_opt_round(
        opt_spec,
        extra,
        0,
        front_start,
        front_start + 1,
        opt_acc_start,
        budget,
        scratch,
    )
}

fn step_mand_tail(
    spec: MandSpec,
    mand_start: u32,
    mand_end: u32,
    next_idx: u32,
    acc_start: u32,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    if next_idx >= mand_end {
        scratch.val_cursors.clear();
        extend_bounded(
            &mut scratch.val_cursors,
            &scratch.acc_stack[acc_start as usize..],
            REGEX_CURSORS_MAX,
        )?;
        scratch.acc_stack.truncate(acc_start as usize);
        scratch.mand_stack.truncate(mand_start as usize);
        return Ok(None);
    }
    let (mc, lp) = scratch.mand_stack[next_idx as usize];
    push_bounded(
        &mut scratch.eval_stack,
        EvalFrame::RepeatMandTailLoop {
            spec,
            mand_start,
            mand_end,
            next_idx: next_idx + 1,
            acc_start,
        },
        REGEX_STACK_MAX,
    )?;
    match spec.maximum {
        None => {
            let input_len = len_u32(scratch.units.len())?;
            let count = 2 * input_len.saturating_sub(mc.position) + 1;
            let rollback = !spec.env.duplicated && expr_is_capture(&scratch.arena, spec.body);
            if rollback {
                push_bounded(
                    &mut scratch.eval_stack,
                    EvalFrame::RollbackOpt { mc, lp },
                    REGEX_STACK_MAX,
                )?;
            }
            let star_env = EvalEnv {
                path: scratch.cons_tag(0, spec.env.path)?,
                node_tag: scratch.cons_tag(0, spec.env.node_tag)?,
                exit_tag: scratch.cons_tag(2, spec.env.node_tag)?,
                duplicated: true,
                drop_inner: true,
                drop_exit: false,
            };
            let star_spec = StarSpec {
                body: spec.body,
                env: star_env,
                rollback,
                remaining: count,
                progressed: mc.position > spec.origin_pos,
                after_empty: mc.position == spec.origin_pos,
            };
            start_star(star_spec, mc, budget, scratch)
        }
        Some(hi) => step_mand_tail_bounded(spec, hi, mc, lp, budget, scratch),
    }
}

fn start_opt_round(
    spec: OptSpec,
    remaining: u32,
    idx: u32,
    front_start: u32,
    front_end: u32,
    acc_start: u32,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    if remaining == 0 || front_start == front_end {
        scratch.val_cursors.clear();
        extend_bounded(
            &mut scratch.val_cursors,
            &scratch.acc_stack[acc_start as usize..],
            REGEX_CURSORS_MAX,
        )?;
        scratch.acc_stack.truncate(acc_start as usize);
        scratch.input_stack.truncate(front_start as usize);
        return Ok(None);
    }
    budget.spend()?;
    let cursor = scratch.input_stack[front_start as usize];
    let step_call = opt_step_call(spec, idx, cursor, scratch)?;
    push_bounded(
        &mut scratch.eval_stack,
        EvalFrame::RepeatOptLoop {
            spec,
            remaining: remaining - 1,
            idx,
            front_start,
            front_end,
            front_pos: front_start + 1,
            next_start: front_end,
            acc_start,
        },
        REGEX_STACK_MAX,
    )?;
    Ok(Some(step_call))
}

fn opt_step_call(
    spec: OptSpec,
    idx: u32,
    cursor: Cursor,
    scratch: &mut RegexScratch,
) -> Result<EvalCall, ExpandError> {
    let sub_path = scratch.cons_tag(2 * idx + 1, spec.env.path)?;
    let n1 = scratch.cons_tag(1, spec.env.node_tag)?;
    let env = if spec.force_dup {
        EvalEnv {
            path: sub_path,
            node_tag: n1,
            exit_tag: n1,
            duplicated: true,
            drop_inner: true,
            drop_exit: false,
        }
    } else {
        EvalEnv {
            path: sub_path,
            node_tag: n1,
            exit_tag: n1,
            duplicated: spec.env.duplicated || spec.minimum > 0 || spec.rem_total > 0,
            drop_inner: spec.env.drop_inner || spec.minimum > 0 || idx > 0,
            drop_exit: if spec.minimum > 0 || idx > 0 {
                false
            } else {
                spec.env.drop_exit
            },
        }
    };
    Ok(EvalCall {
        expr: spec.body,
        env,
        cursor,
    })
}

fn enter_alt(
    call: EvalCall,
    first: NodeId,
    second: NodeId,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    let left_tag = scratch.cons_tag(2, call.env.path)?;
    let right_tag = scratch.cons_tag(3, call.env.path)?;
    let left_node = scratch.cons_tag(2, call.env.node_tag)?;
    let right_node = scratch.cons_tag(3, call.env.node_tag)?;
    push_bounded(
        &mut scratch.eval_stack,
        EvalFrame::AltAfterLeft {
            second,
            env: EvalEnv {
                path: right_tag,
                node_tag: right_node,
                ..call.env
            },
            cursor: call.cursor,
        },
        REGEX_STACK_MAX,
    )?;
    if scratch.visited_contains(call.cursor.visited, left_tag) {
        scratch.val_cursors.clear();
        Ok(None)
    } else {
        let left_cur = Cursor {
            visited: scratch.push_visited(call.cursor.visited, left_tag)?,
            ..call.cursor
        };
        Ok(Some(EvalCall {
            expr: first,
            env: EvalEnv {
                path: left_tag,
                node_tag: left_node,
                ..call.env
            },
            cursor: left_cur,
        }))
    }
}

fn enter_sequence(
    call: EvalCall,
    first: NodeId,
    rest: NodeId,
    steps: &mut u32,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    let rest_starts_cap = expr_starts_capture(scratch, rest, steps)?;
    let first_path = scratch.cons_tag(0, call.env.path)?;
    let first_node = scratch.cons_tag(0, call.env.node_tag)?;
    let rest_path = scratch.cons_tag(1, call.env.path)?;
    let rest_node = scratch.cons_tag(1, call.env.node_tag)?;
    push_bounded(
        &mut scratch.eval_stack,
        EvalFrame::SeqFirst {
            rest,
            env: EvalEnv {
                path: rest_path,
                node_tag: rest_node,
                ..call.env
            },
        },
        REGEX_STACK_MAX,
    )?;
    Ok(Some(EvalCall {
        expr: first,
        env: EvalEnv {
            path: first_path,
            node_tag: first_node,
            exit_tag: rest_node,
            drop_exit: call.env.drop_inner && !rest_starts_cap,
            ..call.env
        },
        cursor: call.cursor,
    }))
}

fn enter_call<L: Lookup>(
    lookup: &L,
    fold: bool,
    input: &[u8],
    multibyte: bool,
    start: u32,
    mb_mode: MbMode,
    call: EvalCall,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    budget.spend()?;
    match scratch.arena.node(call.expr) {
        RegexNode::Capture { id, body } => {
            push_bounded(
                &mut scratch.eval_stack,
                EvalFrame::Capture {
                    id,
                    start_pos: call.cursor.position,
                },
                REGEX_STACK_MAX,
            )?;
            let sub_path = scratch.cons_tag(0, call.env.path)?;
            let sub_node = scratch.cons_tag(0, call.env.node_tag)?;
            Ok(Some(EvalCall {
                expr: body,
                env: EvalEnv {
                    path: sub_path,
                    node_tag: sub_node,
                    exit_tag: sub_node,
                    drop_exit: false,
                    ..call.env
                },
                cursor: call.cursor,
            }))
        }
        RegexNode::Sequence { first, rest } => {
            enter_sequence(call, first, rest, budget.steps, scratch)
        }
        RegexNode::Alternate { first, second } => enter_alt(call, first, second, scratch),
        RegexNode::Repeat {
            body,
            minimum,
            maximum,
            ..
        } => start_repeat(
            len_u32(input.len())?,
            call,
            body,
            minimum,
            maximum,
            budget,
            scratch,
        ),
        _ => {
            eval_leaf(
                lookup, fold, input, multibyte, start, mb_mode, call, scratch,
            )?;
            Ok(None)
        }
    }
}

fn resume_seq_first(
    rest: NodeId,
    env: EvalEnv,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    if scratch.val_cursors.is_empty() {
        return Ok(None);
    }
    if scratch.val_cursors.len() == 1 {
        return Ok(Some(EvalCall {
            expr: rest,
            env,
            cursor: scratch.val_cursors[0],
        }));
    }
    let in_start = len_u32(scratch.input_stack.len())?;
    extend_bounded(
        &mut scratch.input_stack,
        &scratch.val_cursors,
        REGEX_CURSORS_MAX,
    )?;
    let in_end = len_u32(scratch.input_stack.len())?;
    let acc_start = len_u32(scratch.acc_stack.len())?;
    let first_cursor = scratch.input_stack[in_start as usize];
    push_bounded(
        &mut scratch.eval_stack,
        EvalFrame::SeqLoop {
            rest,
            env,
            in_start,
            in_end,
            next_idx: in_start + 1,
            acc_start,
        },
        REGEX_STACK_MAX,
    )?;
    Ok(Some(EvalCall {
        expr: rest,
        env,
        cursor: first_cursor,
    }))
}

fn resume_seq_loop(
    rest: NodeId,
    env: EvalEnv,
    in_start: u32,
    in_end: u32,
    next_idx: u32,
    acc_start: u32,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    extend_bounded(
        &mut scratch.acc_stack,
        &scratch.val_cursors,
        REGEX_CURSORS_MAX,
    )?;
    if next_idx < in_end {
        let cursor = scratch.input_stack[next_idx as usize];
        push_bounded(
            &mut scratch.eval_stack,
            EvalFrame::SeqLoop {
                rest,
                env,
                in_start,
                in_end,
                next_idx: next_idx + 1,
                acc_start,
            },
            REGEX_STACK_MAX,
        )?;
        Ok(Some(EvalCall {
            expr: rest,
            env,
            cursor,
        }))
    } else {
        scratch.val_cursors.clear();
        extend_bounded(
            &mut scratch.val_cursors,
            &scratch.acc_stack[acc_start as usize..],
            REGEX_CURSORS_MAX,
        )?;
        scratch.acc_stack.truncate(acc_start as usize);
        scratch.input_stack.truncate(in_start as usize);
        Ok(None)
    }
}

fn resume_seq_or_alt(
    frame: EvalFrame,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    match frame {
        EvalFrame::SeqFirst { rest, env } => resume_seq_first(rest, env, scratch),
        EvalFrame::SeqLoop {
            rest,
            env,
            in_start,
            in_end,
            next_idx,
            acc_start,
        } => resume_seq_loop(rest, env, in_start, in_end, next_idx, acc_start, scratch),
        EvalFrame::AltAfterLeft {
            second,
            env,
            cursor,
        } => {
            if scratch.visited_contains(cursor.visited, env.path) {
                return Ok(None);
            }
            let acc_start = len_u32(scratch.acc_stack.len())?;
            extend_bounded(
                &mut scratch.acc_stack,
                &scratch.val_cursors,
                REGEX_CURSORS_MAX,
            )?;
            push_bounded(
                &mut scratch.eval_stack,
                EvalFrame::AltAfterRight { acc_start },
                REGEX_STACK_MAX,
            )?;
            let right_cur = Cursor {
                visited: scratch.push_visited(cursor.visited, env.path)?,
                ..cursor
            };
            Ok(Some(EvalCall {
                expr: second,
                env,
                cursor: right_cur,
            }))
        }
        EvalFrame::AltAfterRight { acc_start } => {
            extend_bounded(
                &mut scratch.acc_stack,
                &scratch.val_cursors,
                REGEX_CURSORS_MAX,
            )?;
            scratch.val_cursors.clear();
            extend_bounded(
                &mut scratch.val_cursors,
                &scratch.acc_stack[acc_start as usize..],
                REGEX_CURSORS_MAX,
            )?;
            scratch.acc_stack.truncate(acc_start as usize);
            Ok(None)
        }
        _ => Ok(None),
    }
}

fn resume_frame(
    frame: EvalFrame,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    match frame {
        EvalFrame::Capture { id, start_pos } => {
            for i in 0..scratch.val_cursors.len() {
                let c = scratch.val_cursors[i];
                scratch.val_cursors[i].captures =
                    scratch.push_capture(c.captures, id, start_pos, c.position)?;
            }
            Ok(None)
        }
        EvalFrame::RollbackOpt { mc, lp } => {
            for c in &mut scratch.val_cursors {
                *c = rollback_opt(mc, lp, *c);
            }
            Ok(None)
        }
        EvalFrame::RestoreCapture {
            body,
            minimum,
            unbounded,
            duplicated,
            start_pos,
        } => {
            if minimum == 0
                && unbounded
                && !duplicated
                && let RegexNode::Capture { id, body: child } = scratch.arena.node(body)
                && expr_empty_group_repeat(scratch, child, budget.steps)?
            {
                for i in 0..scratch.val_cursors.len() {
                    let c = scratch.val_cursors[i];
                    if start_pos < c.position {
                        scratch.val_cursors[i].captures =
                            scratch.push_capture(c.captures, id, start_pos, c.position)?;
                    }
                }
            }
            Ok(None)
        }
        EvalFrame::SeqFirst { .. }
        | EvalFrame::SeqLoop { .. }
        | EvalFrame::AltAfterLeft { .. }
        | EvalFrame::AltAfterRight { .. } => resume_seq_or_alt(frame, scratch),
        _ => resume_repeat_frame(frame, budget, scratch),
    }
}

fn resume_mand_step(
    spec: MandSpec,
    remaining: u32,
    idx: u32,
    front_start: u32,
    front_end: u32,
    front_pos: u32,
    next_start: u32,
    cur_cursor: Cursor,
    cur_lp: Option<Cursor>,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    for i in 0..scratch.val_cursors.len() {
        let found = scratch.val_cursors[i];
        let next_lp = if found.position > cur_cursor.position {
            Some(found)
        } else {
            cur_lp
        };
        push_bounded(&mut scratch.mand_stack, (found, next_lp), REGEX_CURSORS_MAX)?;
    }
    if front_pos < front_end {
        let (next_c, next_lp) = scratch.mand_stack[front_pos as usize];
        let step_call = mand_step_call(spec, idx, next_c, scratch)?;
        push_bounded(
            &mut scratch.eval_stack,
            EvalFrame::RepeatMandStep {
                spec,
                remaining,
                idx,
                front_start,
                front_end,
                front_pos: front_pos + 1,
                next_start,
                cur_cursor: next_c,
                cur_lp: next_lp,
            },
            REGEX_STACK_MAX,
        )?;
        return Ok(Some(step_call));
    }
    let next_len = scratch.mand_stack.len() - (next_start as usize);
    scratch
        .mand_stack
        .copy_within((next_start as usize).., front_start as usize);
    scratch
        .mand_stack
        .truncate((front_start as usize) + next_len);
    let new_end = front_start + len_u32(next_len)?;
    if remaining == 0 || new_end == front_start {
        let acc_start = len_u32(scratch.acc_stack.len())?;
        return step_mand_tail(
            spec,
            front_start,
            new_end,
            front_start,
            acc_start,
            budget,
            scratch,
        );
    }
    budget.spend()?;
    let next_idx = idx + 1;
    let (next_c, next_lp) = scratch.mand_stack[front_start as usize];
    let step_call = mand_step_call(spec, next_idx, next_c, scratch)?;
    push_bounded(
        &mut scratch.eval_stack,
        EvalFrame::RepeatMandStep {
            spec,
            remaining: remaining - 1,
            idx: next_idx,
            front_start,
            front_end: new_end,
            front_pos: front_start + 1,
            next_start: new_end,
            cur_cursor: next_c,
            cur_lp: next_lp,
        },
        REGEX_STACK_MAX,
    )?;
    Ok(Some(step_call))
}

fn resume_opt_loop(
    spec: OptSpec,
    remaining: u32,
    idx: u32,
    front_start: u32,
    front_end: u32,
    front_pos: u32,
    next_start: u32,
    acc_start: u32,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    extend_bounded(
        &mut scratch.input_stack,
        &scratch.val_cursors,
        REGEX_CURSORS_MAX,
    )?;
    if front_pos < front_end {
        let cursor = scratch.input_stack[front_pos as usize];
        let step_call = opt_step_call(spec, idx, cursor, scratch)?;
        push_bounded(
            &mut scratch.eval_stack,
            EvalFrame::RepeatOptLoop {
                spec,
                remaining,
                idx,
                front_start,
                front_end,
                front_pos: front_pos + 1,
                next_start,
                acc_start,
            },
            REGEX_STACK_MAX,
        )?;
        return Ok(Some(step_call));
    }
    let next_len = scratch.input_stack.len() - (next_start as usize);
    extend_bounded(
        &mut scratch.acc_stack,
        &scratch.input_stack[next_start as usize..],
        REGEX_CURSORS_MAX,
    )?;
    scratch.acc_stack[acc_start as usize..].rotate_right(next_len);
    scratch
        .input_stack
        .copy_within((next_start as usize).., front_start as usize);
    scratch
        .input_stack
        .truncate((front_start as usize) + next_len);
    let new_end = front_start + len_u32(next_len)?;
    start_opt_round(
        spec,
        remaining,
        idx + 1,
        front_start,
        new_end,
        acc_start,
        budget,
        scratch,
    )
}

fn resume_opt_first_rollback(
    body: NodeId,
    path: TagId,
    node_tag: TagId,
    rem: u32,
    mc: Cursor,
    lp: Option<Cursor>,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    for c in &mut scratch.val_cursors {
        *c = rollback_opt(mc, lp, *c);
    }
    let acc_start = len_u32(scratch.acc_stack.len())?;
    extend_bounded(
        &mut scratch.acc_stack,
        &scratch.val_cursors,
        REGEX_CURSORS_MAX,
    )?;
    push_bounded(&mut scratch.acc_stack, mc, REGEX_CURSORS_MAX)?;
    let front_start = len_u32(scratch.input_stack.len())?;
    extend_bounded(
        &mut scratch.input_stack,
        &scratch.val_cursors,
        REGEX_CURSORS_MAX,
    )?;
    let front_end = len_u32(scratch.input_stack.len())?;
    let opt_spec = OptSpec {
        body,
        env: EvalEnv {
            path,
            node_tag,
            exit_tag: TagId::NIL,
            duplicated: true,
            drop_inner: true,
            drop_exit: false,
        },
        minimum: 1,
        rem_total: rem,
        force_dup: true,
    };
    start_opt_round(
        opt_spec,
        rem,
        1,
        front_start,
        front_end,
        acc_start,
        budget,
        scratch,
    )
}

fn resume_repeat_opt_or_mand(
    frame: EvalFrame,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    match frame {
        EvalFrame::RepeatMandStep {
            spec,
            remaining,
            idx,
            front_start,
            front_end,
            front_pos,
            next_start,
            cur_cursor,
            cur_lp,
        } => resume_mand_step(
            spec,
            remaining,
            idx,
            front_start,
            front_end,
            front_pos,
            next_start,
            cur_cursor,
            cur_lp,
            budget,
            scratch,
        ),
        EvalFrame::RepeatOptFirstRollback {
            body,
            path,
            node_tag,
            rem,
            mc,
            lp,
        } => resume_opt_first_rollback(body, path, node_tag, rem, mc, lp, budget, scratch),
        EvalFrame::RepeatOptLoop {
            spec,
            remaining,
            idx,
            front_start,
            front_end,
            front_pos,
            next_start,
            acc_start,
        } => resume_opt_loop(
            spec,
            remaining,
            idx,
            front_start,
            front_end,
            front_pos,
            next_start,
            acc_start,
            budget,
            scratch,
        ),
        _ => Ok(None),
    }
}

fn resume_repeat_frame(
    frame: EvalFrame,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    match frame {
        EvalFrame::RepeatStarStep { spec, cursor } => {
            let in_start = len_u32(scratch.input_stack.len())?;
            extend_bounded(
                &mut scratch.input_stack,
                &scratch.val_cursors,
                REGEX_CURSORS_MAX,
            )?;
            let in_end = len_u32(scratch.input_stack.len())?;
            let acc_start = len_u32(scratch.acc_stack.len())?;
            if spec.after_empty {
                push_bounded(&mut scratch.acc_stack, cursor, REGEX_CURSORS_MAX)?;
            }
            step_star_loop(
                spec, cursor, in_start, in_end, in_start, acc_start, budget, scratch,
            )
        }
        EvalFrame::RepeatStarLoop {
            spec,
            cursor,
            in_start,
            in_end,
            next_idx,
            acc_start,
        } => {
            extend_bounded(
                &mut scratch.acc_stack,
                &scratch.val_cursors,
                REGEX_CURSORS_MAX,
            )?;
            step_star_loop(
                spec, cursor, in_start, in_end, next_idx, acc_start, budget, scratch,
            )
        }
        EvalFrame::RepeatMandTailLoop {
            spec,
            mand_start,
            mand_end,
            next_idx,
            acc_start,
        } => {
            extend_bounded(
                &mut scratch.acc_stack,
                &scratch.val_cursors,
                REGEX_CURSORS_MAX,
            )?;
            step_mand_tail(
                spec, mand_start, mand_end, next_idx, acc_start, budget, scratch,
            )
        }
        _ => resume_repeat_opt_or_mand(frame, budget, scratch),
    }
}

fn step_star_loop(
    spec: StarSpec,
    cursor: Cursor,
    in_start: u32,
    in_end: u32,
    mut next_idx: u32,
    acc_start: u32,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<EvalCall>, ExpandError> {
    let cursor_branches = scratch.visited_branches(cursor.visited);
    while next_idx < in_end {
        let found = scratch.input_stack[next_idx as usize];
        next_idx += 1;
        if found.position == cursor.position {
            if scratch.visited_branches(found.visited) > cursor_branches
                || (!spec.progressed && !spec.after_empty)
            {
                let empty_cur = if spec.rollback && spec.progressed {
                    Cursor {
                        visited: found.visited,
                        ..cursor
                    }
                } else {
                    found
                };
                push_bounded(
                    &mut scratch.eval_stack,
                    EvalFrame::RepeatStarLoop {
                        spec,
                        cursor,
                        in_start,
                        in_end,
                        next_idx,
                        acc_start,
                    },
                    REGEX_STACK_MAX,
                )?;
                let next_spec = StarSpec {
                    after_empty: true,
                    ..spec
                };
                return start_star(next_spec, empty_cur, budget, scratch);
            }
        } else {
            push_bounded(
                &mut scratch.eval_stack,
                EvalFrame::RepeatStarLoop {
                    spec,
                    cursor,
                    in_start,
                    in_end,
                    next_idx,
                    acc_start,
                },
                REGEX_STACK_MAX,
            )?;
            let next_spec = StarSpec {
                progressed: true,
                after_empty: false,
                ..spec
            };
            return start_star(next_spec, found, budget, scratch);
        }
    }
    if !spec.after_empty {
        push_bounded(&mut scratch.acc_stack, cursor, REGEX_CURSORS_MAX)?;
    }
    scratch.val_cursors.clear();
    extend_bounded(
        &mut scratch.val_cursors,
        &scratch.acc_stack[acc_start as usize..],
        REGEX_CURSORS_MAX,
    )?;
    scratch.acc_stack.truncate(acc_start as usize);
    scratch.input_stack.truncate(in_start as usize);
    Ok(None)
}

fn eval_with<L: Lookup>(
    lookup: &L,
    fold: bool,
    input: &[u8],
    multibyte: bool,
    mb_mode: MbMode,
    expr: NodeId,
    start_pos: u32,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<(), ExpandError> {
    scratch.eval_stack.clear();
    scratch.input_stack.clear();
    scratch.acc_stack.clear();
    scratch.mand_stack.clear();
    scratch.val_cursors.clear();
    let initial = Cursor {
        position: start_pos,
        captures: CaptureId::NIL,
        visited: VisitedId::NIL,
    };
    let mut pending = Some(EvalCall {
        expr,
        env: EvalEnv {
            path: TagId::NIL,
            node_tag: TagId::NIL,
            exit_tag: TagId::NIL,
            duplicated: false,
            drop_inner: false,
            drop_exit: false,
        },
        cursor: initial,
    });
    loop {
        if let Some(call) = pending.take() {
            pending = enter_call(
                lookup, fold, input, multibyte, start_pos, mb_mode, call, budget, scratch,
            )?;
        } else if let Some(frame) = scratch.eval_stack.pop() {
            pending = resume_frame(frame, budget, scratch)?;
        } else {
            break;
        }
    }
    scratch.acc_stack.clear();
    for i in 0..scratch.val_cursors.len() {
        let c = scratch.val_cursors[i];
        if !scratch.visited_contains(c.visited, TagId::NIL)
            && !scratch.visited_contains(c.visited, TagId::FOUR)
            && !scratch.visited_contains(c.visited, TagId::ZERO)
        {
            push_bounded(&mut scratch.acc_stack, c, REGEX_CURSORS_MAX)?;
        }
    }
    for i in 0..scratch.val_cursors.len() {
        let c = scratch.val_cursors[i];
        if !scratch.visited_contains(c.visited, TagId::NIL)
            && !scratch.visited_contains(c.visited, TagId::FOUR)
            && scratch.visited_contains(c.visited, TagId::ZERO)
        {
            push_bounded(&mut scratch.acc_stack, c, REGEX_CURSORS_MAX)?;
        }
    }
    scratch.val_cursors.clear();
    extend_bounded(
        &mut scratch.val_cursors,
        &scratch.acc_stack,
        REGEX_CURSORS_MAX,
    )?;
    scratch.acc_stack.clear();
    Ok(())
}

fn search<L: Lookup>(
    lookup: &L,
    fold: bool,
    expr: NodeId,
    input: &[u8],
    multibyte: bool,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<Hit>, ExpandError> {
    scratch.build_subject(input)?;
    for position in 0..=input.len() {
        if multibyte && scratch.interior.get(position).copied().flatten().is_some() {
            continue;
        }
        scratch.reset_eval_arenas();
        let pos_u32 = len_u32(position)?;
        eval_with(
            lookup,
            fold,
            input,
            multibyte,
            MbMode::Strict,
            expr,
            pos_u32,
            budget,
            scratch,
        )?;
        let mut best: Option<Cursor> = None;
        for &c in &scratch.val_cursors {
            if best.is_none_or(|old| c.position > old.position) {
                best = Some(c);
            }
        }
        if let Some(cursor) = best {
            return Ok(Some(Hit {
                start: pos_u32,
                cursor,
            }));
        }
    }
    Ok(None)
}

fn collect_mb_allowed(target_pos: u32, scratch: &mut RegexScratch) -> Result<(), ExpandError> {
    scratch.mb_allowed.clear();
    for i in 0..scratch.val_cursors.len() {
        let c = scratch.val_cursors[i];
        if c.position != target_pos || scratch.visited_contains(c.visited, TagId::ONE) {
            continue;
        }
        let mut vid = c.visited;
        for _ in 0..scratch.visited.len() {
            if vid == VisitedId::NIL {
                break;
            }
            let vnode = scratch.visited[vid.0 as usize];
            if vnode.tag != TagId::NIL {
                let tnode = scratch.tags[vnode.tag.0 as usize];
                if tnode.head == 5 {
                    let allowed_tag = tnode.parent;
                    let dup = scratch
                        .mb_allowed
                        .iter()
                        .any(|&existing| scratch.tags_eq(existing, allowed_tag));
                    if !dup {
                        push_bounded(&mut scratch.mb_allowed, allowed_tag, REGEX_STACK_MAX)?;
                    }
                }
            }
            vid = vnode.prev;
        }
    }
    Ok(())
}

fn capture_search<L: Lookup>(
    lookup: &L,
    fold: bool,
    expr: NodeId,
    input: &[u8],
    multibyte: bool,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<Option<Hit>, ExpandError> {
    let Some(hit) = search(lookup, fold, expr, input, multibyte, budget, scratch)? else {
        return Ok(None);
    };
    if scratch.visited_contains(hit.cursor.visited, TagId::ONE) {
        return Ok(None);
    }
    if !expr_has_next_assertion(scratch, expr, budget.steps)?
        || !expr_has_mb_atom(scratch, expr, budget.steps)?
        || !scratch.has_mb()
    {
        return Ok(Some(hit));
    }
    let target_pos = hit.cursor.position;
    let saved_cursor = hit.cursor;
    eval_with(
        lookup,
        fold,
        input,
        multibyte,
        MbMode::Record,
        expr,
        hit.start,
        budget,
        scratch,
    )?;
    collect_mb_allowed(target_pos, scratch)?;
    if scratch.mb_allowed.is_empty() {
        return Ok(Some(Hit {
            start: hit.start,
            cursor: saved_cursor,
        }));
    }
    eval_with(
        lookup,
        fold,
        input,
        multibyte,
        MbMode::Sift,
        expr,
        hit.start,
        budget,
        scratch,
    )?;
    for i in 0..scratch.val_cursors.len() {
        let c = scratch.val_cursors[i];
        if c.position == target_pos {
            if scratch.visited_contains(c.visited, TagId::ONE) {
                return Ok(None);
            }
            return Ok(Some(Hit {
                start: hit.start,
                cursor: c,
            }));
        }
    }
    Ok(Some(Hit {
        start: hit.start,
        cursor: saved_cursor,
    }))
}

fn check_character_info<L: Lookup>(
    lookup: &L,
    fold: bool,
    uses_classes: bool,
    pattern: &[u8],
    input: &[u8],
) -> Result<(), ExpandError> {
    if fold && !has_character_info(lookup, pattern) {
        return Err(ExpandError::Outside(OutsideReason::Regex));
    }
    if (fold || uses_classes) && !has_character_info(lookup, input) {
        return Err(ExpandError::Outside(OutsideReason::Regex));
    }
    Ok(())
}

pub(crate) fn test<L: Lookup>(
    lookup: &L,
    fold: bool,
    pattern: &[u8],
    input: &[u8],
    scratch: &mut RegexScratch,
    steps: &mut u32,
) -> Result<bool, ExpandError> {
    if pattern.len() > REGEX_PATTERN_BYTES_MAX as usize
        || input.len() > REGEX_SUBJECT_BYTES_MAX as usize
    {
        return Err(ExpandError::Outside(OutsideReason::Regex));
    }
    let Some(expr) =
        compile(lookup, fold, pattern, &mut scratch.arena).map_err(ExpandError::Outside)?
    else {
        return Ok(false);
    };
    let uses_classes = expr_uses_classes(scratch, expr, steps)?;
    check_character_info(lookup, fold, uses_classes, pattern, input)?;
    let refs = expr_references(scratch, expr, steps)?;
    if ambiguous_interval(scratch, refs, expr, steps)? {
        return Err(ExpandError::Outside(OutsideReason::Regex));
    }
    let expr = interval_references(scratch, false, refs, expr, steps)?;
    let expr = expr_forward(scratch, expr, steps)?;
    if expr_accepts_empty(scratch, expr, steps)? {
        return Ok(true);
    }
    let multibyte = fold || expr_needs_multibyte(scratch, expr, steps)?;
    let mut budget = MatchBudget::new(steps);
    Ok(search(lookup, fold, expr, input, multibyte, &mut budget, scratch)?.is_some())
}

fn push_sub_byte(sub_out: &mut Vec<u8>, byte: u8, max: usize) -> Result<(), ExpandError> {
    if sub_out.len() >= max {
        return Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        });
    }
    sub_out.push(byte);
    Ok(())
}

fn extend_sub_slice(sub_out: &mut Vec<u8>, data: &[u8], max: usize) -> Result<(), ExpandError> {
    if sub_out
        .len()
        .checked_add(data.len())
        .is_none_or(|end| end > max)
    {
        return Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        });
    }
    sub_out.extend_from_slice(data);
    Ok(())
}

fn emit_replacement(
    suffix: &[u8],
    hit: Hit,
    with_text: &[u8],
    captures: &[CaptureNode],
    output_max: usize,
    out: &mut Vec<u8>,
) -> Result<(), ExpandError> {
    let mut i = 0usize;
    while i < with_text.len() {
        if with_text[i] == b'\\'
            && let Some(&next) = with_text.get(i + 1)
        {
            let cap = if next == b'0' {
                Some((hit.start, hit.cursor.position))
            } else if (b'1'..=b'9').contains(&next) {
                lookup_capture(captures, hit.cursor.captures, u32::from(next - b'0'))
            } else {
                None
            };
            match cap {
                Some((cs, ce)) if cs < ce => {
                    extend_sub_slice(out, &suffix[cs as usize..ce as usize], output_max)?;
                }
                _ => push_sub_byte(out, next, output_max)?,
            }
            i += 2;
            continue;
        }
        push_sub_byte(out, with_text[i], output_max)?;
        i += 1;
    }
    Ok(())
}

fn substitute_loop<L: Lookup>(
    lookup: &L,
    fold: bool,
    expr: NodeId,
    multibyte: bool,
    anchored: bool,
    with_text: &[u8],
    input: &[u8],
    output_max: usize,
    budget: &mut MatchBudget<'_>,
    scratch: &mut RegexScratch,
) -> Result<(), ExpandError> {
    scratch.sub_out.clear();
    let mut start = 0usize;
    let mut empty = false;
    while start <= input.len() {
        let suffix = &input[start..];
        let Some(hit) = capture_search(lookup, fold, expr, suffix, multibyte, budget, scratch)?
        else {
            extend_sub_slice(&mut scratch.sub_out, suffix, output_max)?;
            break;
        };
        if hit.cursor.position < hit.start {
            return Err(ExpandError::Outside(OutsideReason::Regex));
        }
        let last = if empty { start - 1 } else { start };
        let before_end = start + (hit.start as usize);
        extend_sub_slice(&mut scratch.sub_out, &input[last..before_end], output_max)?;
        let stop = start + (hit.cursor.position as usize);
        if anchored {
            emit_replacement(
                suffix,
                hit,
                with_text,
                &scratch.captures,
                output_max,
                &mut scratch.sub_out,
            )?;
            extend_sub_slice(&mut scratch.sub_out, &input[stop..], output_max)?;
            break;
        }
        if hit.cursor.position == 0 {
            if empty {
                emit_replacement(
                    suffix,
                    hit,
                    with_text,
                    &scratch.captures,
                    output_max,
                    &mut scratch.sub_out,
                )?;
                empty = false;
            } else {
                start += 1;
                empty = true;
            }
        } else {
            emit_replacement(
                suffix,
                hit,
                with_text,
                &scratch.captures,
                output_max,
                &mut scratch.sub_out,
            )?;
            start = stop;
            empty = false;
        }
    }
    Ok(())
}

pub(crate) fn substitute_into<L: Lookup>(
    lookup: &L,
    fold: bool,
    pattern: &[u8],
    with_text: &[u8],
    input: &[u8],
    scratch: &mut RegexScratch,
    out: &mut Vec<u8>,
    steps: &mut u32,
) -> Result<(), ExpandError> {
    let output_max = (OUTPUT_BYTES_MAX as usize).saturating_sub(out.len());
    if input.is_empty() || pattern.is_empty() {
        extend_sub_slice(out, input, OUTPUT_BYTES_MAX as usize)?;
        return Ok(());
    }
    if pattern.len() > REGEX_PATTERN_BYTES_MAX as usize
        || input.len() > REGEX_SUBJECT_BYTES_MAX as usize
    {
        return Err(ExpandError::Outside(OutsideReason::Regex));
    }
    let Some(expr) =
        compile(lookup, fold, pattern, &mut scratch.arena).map_err(ExpandError::Outside)?
    else {
        extend_sub_slice(out, input, OUTPUT_BYTES_MAX as usize)?;
        return Ok(());
    };
    let uses_classes = expr_uses_classes(scratch, expr, steps)?;
    check_character_info(lookup, fold, uses_classes, pattern, input)?;
    let refs = expr_references(scratch, expr, steps)?;
    if ambiguous_interval(scratch, refs, expr, steps)? {
        return Err(ExpandError::Outside(OutsideReason::Regex));
    }
    let expr = interval_references(scratch, true, refs, expr, steps)?;
    let multibyte = fold || expr_needs_multibyte(scratch, expr, steps)?;
    let anchored = pattern.first() == Some(&b'^');
    let mut budget = MatchBudget::new(steps);
    substitute_loop(
        lookup,
        fold,
        expr,
        multibyte,
        anchored,
        with_text,
        input,
        output_max,
        &mut budget,
        scratch,
    )?;
    out.extend_from_slice(&scratch.sub_out);
    Ok(())
}
