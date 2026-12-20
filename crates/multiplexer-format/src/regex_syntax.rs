use crate::types::{
    CharacterInfo, Lookup, OutsideReason, REGEX_BRACKET_ATOMS_MAX, REGEX_NODES_MAX,
    REGEX_PATTERN_BYTES_MAX,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Symbol {
    Byte(u8),
    Multibyte(u32),
}

impl Symbol {
    pub(crate) const fn value(self) -> u32 {
        match self {
            Self::Byte(b) => b as u32,
            Self::Multibyte(cp) => cp,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CharClass {
    Alnum,
    Alpha,
    Blank,
    Cntrl,
    Digit,
    Graph,
    Lower,
    Print,
    Punct,
    Space,
    Upper,
    Xdigit,
}

impl CharClass {
    pub(crate) fn from_symbols(symbols: &[Symbol]) -> Option<Self> {
        let mut buf = [0u8; 12];
        if symbols.len() > buf.len() {
            return None;
        }
        for (dst, &sym) in buf.iter_mut().zip(symbols.iter()) {
            let Symbol::Byte(b) = sym else {
                return None;
            };
            *dst = b;
        }
        match &buf[..symbols.len()] {
            b"alnum" => Some(Self::Alnum),
            b"alpha" => Some(Self::Alpha),
            b"blank" => Some(Self::Blank),
            b"cntrl" => Some(Self::Cntrl),
            b"digit" => Some(Self::Digit),
            b"graph" => Some(Self::Graph),
            b"lower" => Some(Self::Lower),
            b"print" => Some(Self::Print),
            b"punct" => Some(Self::Punct),
            b"space" => Some(Self::Space),
            b"upper" => Some(Self::Upper),
            b"xdigit" => Some(Self::Xdigit),
            _ => None,
        }
    }

    const fn mask(self) -> u32 {
        match self {
            Self::Alnum => CharacterInfo::ALNUM,
            Self::Alpha => CharacterInfo::ALPHA,
            Self::Blank => CharacterInfo::BLANK,
            Self::Cntrl => CharacterInfo::CNTRL,
            Self::Digit => CharacterInfo::DIGIT,
            Self::Graph => CharacterInfo::GRAPH,
            Self::Lower => CharacterInfo::LOWER,
            Self::Print => CharacterInfo::PRINT,
            Self::Punct => CharacterInfo::PUNCT,
            Self::Space => CharacterInfo::SPACE,
            Self::Upper => CharacterInfo::UPPER,
            Self::Xdigit => CharacterInfo::XDIGIT,
        }
    }
}

pub(crate) fn char_class<L: Lookup>(lookup: &L, cls: CharClass, point: u32) -> bool {
    if point < 128 {
        let lower = (97..=122).contains(&point);
        let upper = (65..=90).contains(&point);
        let digit = (48..=57).contains(&point);
        let alpha = upper || lower;
        let alnum = alpha || digit;
        let graph = (33..=126).contains(&point);
        return match cls {
            CharClass::Alnum => alnum,
            CharClass::Alpha => alpha,
            CharClass::Blank => point == 9 || point == 32,
            CharClass::Cntrl => point < 32 || point == 127,
            CharClass::Digit => digit,
            CharClass::Graph => graph,
            CharClass::Lower => lower,
            CharClass::Print => graph || point == 32,
            CharClass::Punct => graph && !alnum,
            CharClass::Space => (9..=13).contains(&point) || point == 32,
            CharClass::Upper => upper,
            CharClass::Xdigit => digit || (65..=70).contains(&point) || (97..=102).contains(&point),
        };
    }
    lookup
        .character_info(point)
        .is_some_and(|info| (info.classes & cls.mask()) != 0)
}

pub(crate) fn fold_upper<L: Lookup>(lookup: &L, point: u32) -> u32 {
    if point < 128 {
        if (97..=122).contains(&point) {
            point - 32
        } else {
            point
        }
    } else {
        lookup
            .character_info(point)
            .map_or(point, |info| info.upper)
    }
}

pub(crate) fn folded_point<L: Lookup>(lookup: &L, fold: bool, point: u32) -> u32 {
    if fold {
        fold_upper(lookup, point)
    } else {
        point
    }
}

pub(crate) fn read_unit(input: &[u8]) -> Option<(u32, usize)> {
    let first = *input.first()?;
    if first < 128 {
        return Some((u32::from(first), 1));
    }
    let (size, mask, lower): (usize, u8, u32) = if first < 194 {
        return None;
    } else if first < 224 {
        (2, 31, 0x80)
    } else if first < 240 {
        (3, 15, 0x800)
    } else if first < 248 {
        (4, 7, 0x1_0000)
    } else if first < 252 {
        (5, 3, 0x20_0000)
    } else if first < 254 {
        (6, 1, 0x400_0000)
    } else {
        return None;
    };
    let tail = input.get(1..size)?;
    let mut point = u32::from(first & mask);
    for &byte in tail {
        if !(128..192).contains(&byte) {
            return None;
        }
        point = (point << 6) | u32::from(byte - 128);
    }
    (point >= lower).then_some((point, size))
}

pub(crate) const fn is_surrogate(point: u32) -> bool {
    point >= 0xd800 && point <= 0xdfff
}

pub(crate) fn tokenize_into(
    input: &[u8],
    max_tokens: u32,
    out: &mut Vec<Symbol>,
) -> Result<(), OutsideReason> {
    out.clear();
    let mut index = 0usize;
    while index < input.len() {
        if out.len() >= max_tokens as usize {
            return Err(OutsideReason::Regex);
        }
        if let Some((point, size)) = read_unit(&input[index..])
            && size > 1
            && !is_surrogate(point)
        {
            out.push(Symbol::Multibyte(point));
            index += size;
            continue;
        }
        out.push(Symbol::Byte(input[index]));
        index += 1;
    }
    Ok(())
}

pub(crate) fn has_character_info<L: Lookup>(lookup: &L, input: &[u8]) -> bool {
    let mut index = 0usize;
    while index < input.len() {
        if let Some((point, size)) = read_unit(&input[index..])
            && size > 1
            && !is_surrogate(point)
        {
            if point <= 0x10_ffff && lookup.character_info(point).is_none() {
                return false;
            }
            index += size;
            continue;
        }
        index += 1;
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeId(pub(crate) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BracketAtom {
    Undecodable,
    Literal(u32),
    Range { lo: u32, hi: u32 },
    Named(CharClass),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Assertion {
    First,
    Last,
    BufFirst,
    BufLast,
    Boundary,
    Interior,
    WordStart,
    WordEnd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RegexNode {
    Never,
    Empty,
    Literal(Symbol),
    Dot,
    Bracket {
        negated: bool,
        start: u32,
        len: u32,
    },
    Space {
        negated: bool,
    },
    Word {
        negated: bool,
    },
    Assertion(Assertion),
    Reference(u32),
    Capture {
        id: u32,
        body: NodeId,
    },
    Sequence {
        first: NodeId,
        rest: NodeId,
    },
    Alternate {
        first: NodeId,
        second: NodeId,
    },
    Repeat {
        body: NodeId,
        minimum: u32,
        maximum: Option<u32>,
        interval: bool,
    },
}

#[derive(Clone, Copy)]
enum ParseError {
    Syntax,
    Limit,
}

struct ParseFrame {
    capture_id: u32,
    inherited_closed: u16,
    branch_closed: u16,
    prior: Option<NodeId>,
    items_start: u32,
}

pub(crate) struct RegexArena {
    pub(crate) nodes: Vec<RegexNode>,
    pub(crate) bracket_atoms: Vec<BracketAtom>,
    pub(crate) tokens: Vec<Symbol>,
    frames: Vec<ParseFrame>,
    items: Vec<NodeId>,
}

impl RegexArena {
    pub(crate) fn new() -> Self {
        Self {
            nodes: Vec::new(),
            bracket_atoms: Vec::new(),
            tokens: Vec::new(),
            frames: Vec::new(),
            items: Vec::new(),
        }
    }

    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
        self.bracket_atoms.clear();
        self.tokens.clear();
        self.frames.clear();
        self.items.clear();
    }

    pub(crate) fn push(&mut self, node: RegexNode) -> Result<NodeId, OutsideReason> {
        let id = u32::try_from(self.nodes.len()).map_err(|_| OutsideReason::Regex)?;
        if id >= REGEX_NODES_MAX {
            return Err(OutsideReason::Regex);
        }
        self.nodes.push(node);
        Ok(NodeId(id))
    }

    fn push_parse(&mut self, node: RegexNode) -> Result<NodeId, ParseError> {
        self.push(node).map_err(|_| ParseError::Limit)
    }

    fn push_frame(&mut self, frame: ParseFrame) -> Result<(), ParseError> {
        if self.frames.len() >= REGEX_PATTERN_BYTES_MAX as usize {
            return Err(ParseError::Limit);
        }
        self.frames.push(frame);
        Ok(())
    }

    fn push_item(&mut self, id: NodeId) -> Result<(), ParseError> {
        if self.items.len() >= REGEX_PATTERN_BYTES_MAX as usize {
            return Err(ParseError::Limit);
        }
        self.items.push(id);
        Ok(())
    }

    pub(crate) fn node(&self, id: NodeId) -> RegexNode {
        self.nodes[id.0 as usize]
    }

    pub(crate) fn atoms(&self, start: u32, len: u32) -> &[BracketAtom] {
        let s = start as usize;
        &self.bracket_atoms[s..s + (len as usize)]
    }

    fn build_sequence(&mut self, start: usize) -> Result<NodeId, ParseError> {
        let len = self.items.len();
        if start == len {
            return self.push_parse(RegexNode::Empty);
        }
        let mut acc = self.items[len - 1];
        for idx in (start..len - 1).rev() {
            let first = self.items[idx];
            acc = self.push_parse(RegexNode::Sequence { first, rest: acc })?;
        }
        self.items.truncate(start);
        Ok(acc)
    }

    fn build_alternate(&mut self, left: NodeId, right: NodeId) -> Result<NodeId, ParseError> {
        if matches!(self.node(left), RegexNode::Empty) {
            self.push_parse(RegexNode::Alternate {
                first: right,
                second: left,
            })
        } else {
            self.push_parse(RegexNode::Alternate {
                first: left,
                second: right,
            })
        }
    }

    fn join_branch(
        &mut self,
        prior: Option<NodeId>,
        current: NodeId,
    ) -> Result<NodeId, ParseError> {
        match prior {
            None => Ok(current),
            Some(left) => self.build_alternate(left, current),
        }
    }
}

fn push_bracket_atom(atoms: &mut Vec<BracketAtom>, atom: BracketAtom) -> Result<(), ParseError> {
    if atoms.len() >= REGEX_BRACKET_ATOMS_MAX as usize {
        return Err(ParseError::Limit);
    }
    atoms.push(atom);
    Ok(())
}

fn take_bracket_word(mark: u8, input: &[Symbol]) -> Option<(&[Symbol], usize)> {
    let mut index = 0usize;
    while index + 1 < input.len() {
        if input[index] == Symbol::Byte(mark) && input[index + 1] == Symbol::Byte(b']') {
            return Some((&input[..index], index + 2));
        }
        index += 1;
    }
    None
}

fn bracket_symbol(input: &[Symbol]) -> Option<(Symbol, usize)> {
    if let (Some(&Symbol::Byte(b'[')), Some(&Symbol::Byte(marker))) = (input.first(), input.get(1))
        && (marker == b'.' || marker == b'=')
    {
        let (word, used) = take_bracket_word(marker, &input[2..])?;
        if word.len() == 1
            && let Symbol::Byte(_) = word[0]
        {
            return Some((word[0], 2 + used));
        }
        return None;
    }
    Some((*input.first()?, 1))
}

fn range_symbol(input: &[Symbol]) -> Option<(Symbol, usize)> {
    if let (Some(&Symbol::Byte(b'[')), Some(&Symbol::Byte(b':' | b'='))) =
        (input.first(), input.get(1))
    {
        return None;
    }
    bracket_symbol(input)
}

fn parse_bracket_item<L: Lookup>(
    lookup: &L,
    fold: bool,
    rest: &[Symbol],
    atoms: &mut Vec<BracketAtom>,
) -> Result<usize, ParseError> {
    if rest.first() == Some(&Symbol::Byte(b'[')) && rest.get(1) == Some(&Symbol::Byte(b':')) {
        let (name, used) = take_bracket_word(b':', &rest[2..]).ok_or(ParseError::Syntax)?;
        let mut cls = CharClass::from_symbols(name).ok_or(ParseError::Syntax)?;
        if fold && matches!(cls, CharClass::Lower | CharClass::Upper) {
            cls = CharClass::Alpha;
        }
        push_bracket_atom(atoms, BracketAtom::Named(cls))?;
        return Ok(2 + used);
    }
    let (sym, sym_used) = bracket_symbol(rest).ok_or(ParseError::Syntax)?;
    let lo = folded_point(lookup, fold, sym.value());
    let after = &rest[sym_used..];
    if after.first() == Some(&Symbol::Byte(b'-'))
        && after.len() > 1
        && after[1] != Symbol::Byte(b']')
    {
        let _ = range_symbol(rest).ok_or(ParseError::Syntax)?;
        let Symbol::Byte(_) = sym else {
            return Err(ParseError::Syntax);
        };
        let (Symbol::Byte(hi_raw), hi_used) =
            range_symbol(&after[1..]).ok_or(ParseError::Syntax)?
        else {
            return Err(ParseError::Syntax);
        };
        let hi = folded_point(lookup, fold, u32::from(hi_raw));
        if lo > hi {
            return Err(ParseError::Syntax);
        }
        push_bracket_atom(atoms, BracketAtom::Range { lo, hi })?;
        Ok(sym_used + 1 + hi_used)
    } else {
        let atom = match sym {
            Symbol::Byte(b) if b >= 128 => BracketAtom::Undecodable,
            Symbol::Byte(_) | Symbol::Multibyte(_) => BracketAtom::Literal(lo),
        };
        push_bracket_atom(atoms, atom)?;
        Ok(sym_used)
    }
}

fn parse_bracket<L: Lookup>(
    lookup: &L,
    fold: bool,
    input: &[Symbol],
    atoms: &mut Vec<BracketAtom>,
) -> Result<(u32, u32, usize), ParseError> {
    let start = u32::try_from(atoms.len()).map_err(|_| ParseError::Limit)?;
    let mut pos = 0usize;
    let mut first = true;
    while pos < input.len() {
        let rest = &input[pos..];
        if !first
            && rest.first() == Some(&Symbol::Byte(b'-'))
            && rest.get(1) != Some(&Symbol::Byte(b']'))
        {
            return Err(ParseError::Syntax);
        }
        if rest[0] == Symbol::Byte(b']') {
            if !first {
                let end = u32::try_from(atoms.len()).map_err(|_| ParseError::Limit)?;
                let len = end.checked_sub(start).ok_or(ParseError::Limit)?;
                return Ok((start, len, pos + 1));
            }
            if rest.get(1) == Some(&Symbol::Byte(b'-'))
                && rest.len() > 2
                && rest[2] != Symbol::Byte(b']')
            {
                let (Symbol::Byte(hi_raw), used) =
                    range_symbol(&rest[2..]).ok_or(ParseError::Syntax)?
                else {
                    return Err(ParseError::Syntax);
                };
                let hi = folded_point(lookup, fold, u32::from(hi_raw));
                if hi < 93 {
                    return Err(ParseError::Syntax);
                }
                push_bracket_atom(atoms, BracketAtom::Range { lo: 93, hi })?;
                pos += 2 + used;
            } else {
                push_bracket_atom(atoms, BracketAtom::Literal(93))?;
                pos += 1;
            }
            first = false;
            continue;
        }
        pos += parse_bracket_item(lookup, fold, rest, atoms)?;
        first = false;
    }
    Err(ParseError::Syntax)
}

fn read_digits(input: &[Symbol]) -> (u32, usize) {
    let mut value = 0u32;
    let mut len = 0usize;
    while let Some(&Symbol::Byte(b)) = input.get(len) {
        if !b.is_ascii_digit() {
            break;
        }
        value = value.saturating_mul(10).saturating_add(u32::from(b - b'0'));
        len += 1;
    }
    (value, len)
}

fn interval_bounds(input: &[Symbol]) -> Option<(u32, Option<u32>, usize)> {
    let (lo, lo_len) = read_digits(input);
    if lo > 32_767 {
        return None;
    }
    let rest = &input[lo_len..];
    match rest.first().copied() {
        Some(Symbol::Byte(b'}')) if lo_len > 0 => Some((lo, Some(lo), lo_len + 1)),
        Some(Symbol::Byte(b',')) => {
            let after_comma = &rest[1..];
            if after_comma.first() == Some(&Symbol::Byte(b'}')) {
                return Some((lo, None, lo_len + 2));
            }
            let (hi, hi_len) = read_digits(after_comma);
            if hi_len > 0
                && after_comma.get(hi_len) == Some(&Symbol::Byte(b'}'))
                && lo <= hi
                && hi <= 32_767
            {
                Some((lo, Some(hi), lo_len + 1 + hi_len + 1))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn apply_quantifiers(
    arena: &mut RegexArena,
    mut body: NodeId,
    start_pos: usize,
) -> Result<(NodeId, usize), ParseError> {
    let mut pos = 0usize;
    while let Some(&sym) = arena.tokens.get(start_pos + pos) {
        let (min, max, interval, step) = match sym {
            Symbol::Byte(b'*') => (0, None, false, 1),
            Symbol::Byte(b'+') => (1, None, false, 1),
            Symbol::Byte(b'?') => (0, Some(1), false, 1),
            Symbol::Byte(b'{') => {
                let (lo, hi, used) = interval_bounds(&arena.tokens[start_pos + pos + 1..])
                    .ok_or(ParseError::Syntax)?;
                (lo, hi, true, 1 + used)
            }
            _ => break,
        };
        if matches!(arena.node(body), RegexNode::Assertion(_)) {
            return Err(ParseError::Syntax);
        }
        body = if max == Some(0) {
            arena.push_parse(RegexNode::Empty)?
        } else {
            arena.push_parse(RegexNode::Repeat {
                body,
                minimum: min,
                maximum: max,
                interval,
            })?
        };
        pos += step;
    }
    Ok((body, pos))
}

fn parse_escape(closed_mask: u16, sym: Symbol) -> Option<RegexNode> {
    match sym {
        Symbol::Byte(b'w') => Some(RegexNode::Word { negated: false }),
        Symbol::Byte(b'W') => Some(RegexNode::Word { negated: true }),
        Symbol::Byte(b's') => Some(RegexNode::Space { negated: false }),
        Symbol::Byte(b'S') => Some(RegexNode::Space { negated: true }),
        Symbol::Byte(b'b') => Some(RegexNode::Assertion(Assertion::Boundary)),
        Symbol::Byte(b'B') => Some(RegexNode::Assertion(Assertion::Interior)),
        Symbol::Byte(b'<') => Some(RegexNode::Assertion(Assertion::WordStart)),
        Symbol::Byte(b'>') => Some(RegexNode::Assertion(Assertion::WordEnd)),
        Symbol::Byte(b'`') => Some(RegexNode::Assertion(Assertion::BufFirst)),
        Symbol::Byte(b'\'') => Some(RegexNode::Assertion(Assertion::BufLast)),
        Symbol::Byte(d) if (b'1'..=b'9').contains(&d) => {
            let id = u32::from(d - b'0');
            if (closed_mask & (1u16 << id)) != 0 {
                Some(RegexNode::Reference(id))
            } else {
                None
            }
        }
        other => Some(RegexNode::Literal(other)),
    }
}

fn parse_atom<L: Lookup>(
    lookup: &L,
    fold: bool,
    sym: Symbol,
    closed: u16,
    pos: &mut usize,
    arena: &mut RegexArena,
) -> Result<NodeId, ParseError> {
    match sym {
        Symbol::Byte(b'[') => {
            let negated = arena.tokens.get(*pos) == Some(&Symbol::Byte(b'^'));
            if negated {
                *pos += 1;
            }
            let (start, len, used) = parse_bracket(
                lookup,
                fold,
                &arena.tokens[*pos..],
                &mut arena.bracket_atoms,
            )?;
            *pos += used;
            arena.push_parse(RegexNode::Bracket {
                negated,
                start,
                len,
            })
        }
        Symbol::Byte(b'\\') => {
            let escaped = *arena.tokens.get(*pos).ok_or(ParseError::Syntax)?;
            *pos += 1;
            let node = parse_escape(closed, escaped).ok_or(ParseError::Syntax)?;
            arena.push_parse(node)
        }
        Symbol::Byte(b'.') => arena.push_parse(RegexNode::Dot),
        Symbol::Byte(b'^') => arena.push_parse(RegexNode::Assertion(Assertion::First)),
        Symbol::Byte(b'$') => arena.push_parse(RegexNode::Assertion(Assertion::Last)),
        Symbol::Byte(b'*' | b'+' | b'?' | b'{') => Err(ParseError::Syntax),
        other => arena.push_parse(RegexNode::Literal(other)),
    }
}

fn compile_inner<L: Lookup>(
    lookup: &L,
    fold: bool,
    arena: &mut RegexArena,
) -> Result<NodeId, ParseError> {
    let token_count = arena.tokens.len();
    let mut pos = 0usize;
    let mut fresh = 1u32;
    let mut inherited_closed = 0u16;
    let mut branch_closed = 0u16;
    let mut closed = 0u16;
    let mut prior: Option<NodeId> = None;
    let mut items_start = 0usize;

    while pos < token_count {
        let sym = arena.tokens[pos];
        pos += 1;
        match sym {
            Symbol::Byte(b'|') => {
                let seq = arena.build_sequence(items_start)?;
                prior = Some(arena.join_branch(prior, seq)?);
                branch_closed |= closed;
                closed = inherited_closed;
            }
            Symbol::Byte(b'(') => {
                let items_start_u32 = u32::try_from(items_start).map_err(|_| ParseError::Limit)?;
                arena.push_frame(ParseFrame {
                    capture_id: fresh,
                    inherited_closed,
                    branch_closed,
                    prior,
                    items_start: items_start_u32,
                })?;
                fresh = fresh.saturating_add(1);
                inherited_closed = closed;
                branch_closed = 0;
                prior = None;
                items_start = arena.items.len();
            }
            Symbol::Byte(b')') if !arena.frames.is_empty() => {
                let seq = arena.build_sequence(items_start)?;
                let body = arena.join_branch(prior, seq)?;
                let inner_closed = branch_closed | closed;
                let frame = arena.frames.pop().ok_or(ParseError::Syntax)?;
                inherited_closed = frame.inherited_closed;
                branch_closed = frame.branch_closed;
                prior = frame.prior;
                items_start = frame.items_start as usize;
                closed = inner_closed;
                if frame.capture_id <= 9 {
                    closed |= 1u16 << frame.capture_id;
                }
                let node = arena.push_parse(RegexNode::Capture {
                    id: frame.capture_id,
                    body,
                })?;
                let (quant, used) = apply_quantifiers(arena, node, pos)?;
                pos += used;
                arena.push_item(quant)?;
            }
            _ => {
                let atom = parse_atom(lookup, fold, sym, closed, &mut pos, arena)?;
                let (quant, used) = apply_quantifiers(arena, atom, pos)?;
                pos += used;
                arena.push_item(quant)?;
            }
        }
    }
    if !arena.frames.is_empty() {
        return Err(ParseError::Syntax);
    }
    let seq = arena.build_sequence(items_start)?;
    arena.join_branch(prior, seq)
}

pub(crate) fn compile<L: Lookup>(
    lookup: &L,
    fold: bool,
    pattern: &[u8],
    arena: &mut RegexArena,
) -> Result<Option<NodeId>, OutsideReason> {
    arena.clear();
    tokenize_into(pattern, REGEX_PATTERN_BYTES_MAX, &mut arena.tokens)?;
    match compile_inner(lookup, fold, arena) {
        Ok(root) => Ok(Some(root)),
        Err(ParseError::Syntax) => Ok(None),
        Err(ParseError::Limit) => Err(OutsideReason::Regex),
    }
}
