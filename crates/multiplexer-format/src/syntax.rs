#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ModName {
    Literal,
    Character,
    Basename,
    Dirname,
    ByteLength,
    DisplayWidth,
    Expand,
    ExpandTime,
    Sessions,
    Windows,
    Panes,
    Options,
    Environment,
    Clients,
    Negate,
    DoubleNegate,
    And,
    Or,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    ClientInfo,
    Match,
    PaneSearch,
    NameExists,
    Substitute,
    Time,
    Trim,
    Pad,
    Repeat,
    Expression,
    Quote,
    Colour,
    Animate,
}

impl ModName {
    pub(crate) const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Literal => b"l",
            Self::Character => b"a",
            Self::Basename => b"b",
            Self::Dirname => b"d",
            Self::ByteLength => b"n",
            Self::DisplayWidth => b"w",
            Self::Expand => b"E",
            Self::ExpandTime => b"T",
            Self::Sessions => b"S",
            Self::Windows => b"W",
            Self::Panes => b"P",
            Self::Options => b"O",
            Self::Environment => b"V",
            Self::Clients => b"L",
            Self::Negate => b"!",
            Self::DoubleNegate => b"!!",
            Self::And => b"&&",
            Self::Or => b"||",
            Self::Eq => b"==",
            Self::Ne => b"!=",
            Self::Lt => b"<",
            Self::Gt => b">",
            Self::Le => b"<=",
            Self::Ge => b">=",
            Self::ClientInfo => b"I",
            Self::Match => b"m",
            Self::PaneSearch => b"C",
            Self::NameExists => b"N",
            Self::Substitute => b"s",
            Self::Time => b"t",
            Self::Trim => b"=",
            Self::Pad => b"p",
            Self::Repeat => b"R",
            Self::Expression => b"e",
            Self::Quote => b"q",
            Self::Colour => b"c",
            Self::Animate => b"A",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AliasKind {
    PaneId,
    WindowFlags,
    Host,
    WindowIndex,
    PaneIndex,
    SessionName,
    PaneTitle,
    WindowName,
    HostShort,
}

impl AliasKind {
    pub(crate) const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            b'D' => Some(Self::PaneId),
            b'F' => Some(Self::WindowFlags),
            b'H' => Some(Self::Host),
            b'I' => Some(Self::WindowIndex),
            b'P' => Some(Self::PaneIndex),
            b'S' => Some(Self::SessionName),
            b'T' => Some(Self::PaneTitle),
            b'W' => Some(Self::WindowName),
            b'h' => Some(Self::HostShort),
            _ => None,
        }
    }

    pub(crate) const fn byte(self) -> u8 {
        match self {
            Self::PaneId => b'D',
            Self::WindowFlags => b'F',
            Self::Host => b'H',
            Self::WindowIndex => b'I',
            Self::PaneIndex => b'P',
            Self::SessionName => b'S',
            Self::PaneTitle => b'T',
            Self::WindowName => b'W',
            Self::HostShort => b'h',
        }
    }

    pub(crate) const fn name(self) -> &'static [u8] {
        match self {
            Self::PaneId => b"pane_id",
            Self::WindowFlags => b"window_flags",
            Self::Host => b"host",
            Self::WindowIndex => b"window_index",
            Self::PaneIndex => b"pane_index",
            Self::SessionName => b"session_name",
            Self::PaneTitle => b"pane_title",
            Self::WindowName => b"window_name",
            Self::HostShort => b"host_short",
        }
    }
}

pub(crate) fn c_string(input: &[u8]) -> &[u8] {
    match input.iter().position(|&byte| byte == 0) {
        Some(pos) => &input[..pos],
        None => input,
    }
}

pub(crate) const fn is_hash_escape(byte: u8) -> bool {
    matches!(byte, b',' | b'#' | b'{' | b'}' | b':')
}

pub(crate) const fn is_modifier_end(byte: u8) -> bool {
    byte == b':' || byte == b';'
}

pub(crate) const fn is_punctuation(byte: u8) -> bool {
    matches!(byte, 33..=47 | 58..=64 | 91..=96 | 123..=126)
}

pub(crate) fn seek(ends: &[u8], initial_depth: i32, input: &[u8]) -> Option<usize> {
    let mut depth = initial_depth;
    let mut index = 0usize;
    while index < input.len() {
        let byte = input[index];
        if byte == b'#'
            && let Some(&next) = input.get(index + 1)
        {
            if is_hash_escape(next) {
                if next == b'{' {
                    depth = depth.saturating_add(1);
                }
                index += 2;
                continue;
            }
            if depth == 0 && ends.contains(&b'#') {
                return Some(index);
            }
            index += 1;
            continue;
        }
        if byte == b'}' {
            depth = depth.saturating_sub(1);
        }
        if depth == 0 && ends.contains(&byte) {
            return Some(index);
        }
        index += 1;
    }
    None
}

pub(crate) fn seek_job(initial_depth: u32, input: &[u8]) -> Option<usize> {
    let mut depth = initial_depth;
    for (index, &byte) in input.iter().enumerate() {
        if byte == b'(' {
            depth = depth.saturating_add(1);
        } else if byte == b')' {
            if depth == 1 {
                return Some(index);
            }
            depth -= 1;
        }
    }
    None
}

pub(crate) fn unescape_into(initial_depth: i32, input: &[u8], out: &mut Vec<u8>) {
    let mut depth = initial_depth;
    let mut index = 0usize;
    while index < input.len() {
        let byte = input[index];
        if byte == b'#'
            && let Some(&next) = input.get(index + 1)
        {
            if next == b'{' {
                depth = depth.saturating_add(1);
            }
            if depth == 0 && is_hash_escape(next) {
                out.push(next);
                index += 2;
                continue;
            }
            out.push(b'#');
            index += 1;
            continue;
        }
        if byte == b'}' {
            depth = depth.saturating_sub(1);
        }
        out.push(byte);
        index += 1;
    }
}

pub(crate) fn strip_time_format_into(input: &[u8], out: &mut Vec<u8>) -> bool {
    let mut depth: i32 = 0;
    let mut kept_trailing_hash = false;
    let mut index = 0usize;
    while index < input.len() {
        let byte = input[index];
        if byte == b'#' {
            if let Some(&next) = input.get(index + 1) {
                if next == b'{' {
                    depth = depth.saturating_add(1);
                }
                if depth == 0 && is_hash_escape(next) {
                    index += 1;
                    continue;
                }
            } else if depth == 0 {
                kept_trailing_hash = true;
            }
            out.push(b'#');
        } else {
            if byte == b'}' {
                depth = depth.saturating_sub(1);
            }
            out.push(byte);
        }
        index += 1;
    }
    kept_trailing_hash
}

pub(crate) fn choose(body: &[u8]) -> Option<(&[u8], &[u8])> {
    seek(b",", 0, body).map(|index| (&body[..index], &body[index + 1..]))
}

pub(crate) fn split_visible_ranges(
    body: &[u8],
    max_parts: usize,
    out: &mut Vec<(usize, usize)>,
) -> bool {
    let mut start = 0usize;
    loop {
        if out.len() >= max_parts {
            return false;
        }
        if start == body.len() {
            out.push((start, start));
            return true;
        }
        match seek(b",", 0, &body[start..]) {
            None => {
                out.push((start, body.len()));
                return true;
            }
            Some(rel) => {
                let end = start + rel;
                out.push((start, end));
                start = end + 1;
            }
        }
    }
}

pub(crate) fn contains_template(body: &[u8]) -> bool {
    body.windows(2).any(|pair| pair == b"#{")
}

pub(crate) enum ModifierStep {
    Done(usize),
    Step {
        name: ModName,
        args_start: usize,
        args_end: usize,
        next_offset: usize,
    },
    Invalid,
    ArgLimitExceeded,
}

fn single_no_arg_name(byte: u8) -> Option<ModName> {
    match byte {
        b'l' => Some(ModName::Literal),
        b'a' => Some(ModName::Character),
        b'b' => Some(ModName::Basename),
        b'd' => Some(ModName::Dirname),
        b'n' => Some(ModName::ByteLength),
        b'w' => Some(ModName::DisplayWidth),
        b'E' => Some(ModName::Expand),
        b'T' => Some(ModName::ExpandTime),
        b'S' => Some(ModName::Sessions),
        b'W' => Some(ModName::Windows),
        b'P' => Some(ModName::Panes),
        b'O' => Some(ModName::Options),
        b'V' => Some(ModName::Environment),
        b'L' => Some(ModName::Clients),
        b'!' => Some(ModName::Negate),
        b'<' => Some(ModName::Lt),
        b'>' => Some(ModName::Gt),
        b'A' => Some(ModName::Animate),
        _ => None,
    }
}

fn pair_name(first: u8, second: u8) -> Option<ModName> {
    match (first, second) {
        (b'|', b'|') => Some(ModName::Or),
        (b'&', b'&') => Some(ModName::And),
        (b'!', b'!') => Some(ModName::DoubleNegate),
        (b'!', b'=') => Some(ModName::Ne),
        (b'=', b'=') => Some(ModName::Eq),
        (b'<', b'=') => Some(ModName::Le),
        (b'>', b'=') => Some(ModName::Ge),
        _ => None,
    }
}

fn arg_modifier_name(byte: u8) -> Option<ModName> {
    match byte {
        b'I' => Some(ModName::ClientInfo),
        b'm' => Some(ModName::Match),
        b'C' => Some(ModName::PaneSearch),
        b'L' => Some(ModName::Clients),
        b'N' => Some(ModName::NameExists),
        b'P' => Some(ModName::Panes),
        b'S' => Some(ModName::Sessions),
        b'O' => Some(ModName::Options),
        b'V' => Some(ModName::Environment),
        b's' => Some(ModName::Substitute),
        b't' => Some(ModName::Time),
        b'=' => Some(ModName::Trim),
        b'p' => Some(ModName::Pad),
        b'R' => Some(ModName::Repeat),
        b'e' => Some(ModName::Expression),
        b'q' => Some(ModName::Quote),
        b'W' => Some(ModName::Windows),
        b'c' => Some(ModName::Colour),
        b'A' => Some(ModName::Animate),
        _ => None,
    }
}

fn wrapped_args(
    wrapper: u8,
    input: &[u8],
    base_offset: usize,
    max_args: usize,
    args: &mut Vec<(usize, usize)>,
) -> Option<usize> {
    let mut offset = 0usize;
    let ends = [wrapper, b';', b':'];
    loop {
        let rest = &input[offset..];
        if rest.is_empty() {
            return Some(offset);
        }
        let tail = &rest[1..];
        if is_modifier_end(tail.first().copied().unwrap_or(0)) {
            return Some(offset + 1);
        }
        let Some(index) = seek(&ends, 0, tail) else {
            return Some(offset);
        };
        if args.len() >= max_args {
            return None;
        }
        args.push((base_offset + offset + 1, base_offset + offset + 1 + index));
        let after_byte = tail[index];
        offset += index + 1;
        if is_modifier_end(after_byte) {
            return Some(offset);
        }
    }
}

fn modifier_prefix(
    input: &[u8],
    offset: usize,
    max_args: usize,
    args: &mut Vec<(usize, usize)>,
) -> ModifierStep {
    let Some(&first) = input.get(offset) else {
        return ModifierStep::Invalid;
    };
    if first == b':' {
        return ModifierStep::Done(offset + 1);
    }
    if first == b'?' {
        return ModifierStep::Invalid;
    }
    let tail = &input[offset + 1..];
    let next = tail.first().copied().unwrap_or(0);
    let args_start = args.len();
    if let Some(name) = single_no_arg_name(first)
        && is_modifier_end(next)
    {
        return ModifierStep::Step {
            name,
            args_start,
            args_end: args_start,
            next_offset: offset + 1,
        };
    }
    if let Some(name) = pair_name(first, next)
        && is_modifier_end(tail.get(1).copied().unwrap_or(0))
    {
        return ModifierStep::Step {
            name,
            args_start,
            args_end: args_start,
            next_offset: offset + 2,
        };
    }
    let Some(name) = arg_modifier_name(first) else {
        return ModifierStep::Invalid;
    };
    if is_modifier_end(next) {
        return ModifierStep::Step {
            name,
            args_start,
            args_end: args_start,
            next_offset: offset + 1,
        };
    }
    if is_punctuation(next) && next != b'-' {
        let Some(consumed) = wrapped_args(next, tail, offset + 1, max_args, args) else {
            return ModifierStep::ArgLimitExceeded;
        };
        return ModifierStep::Step {
            name,
            args_start,
            args_end: args.len(),
            next_offset: offset + 1 + consumed,
        };
    }
    let Some(index) = seek(b":;", 0, tail) else {
        return ModifierStep::Invalid;
    };
    if args.len() >= max_args {
        return ModifierStep::ArgLimitExceeded;
    }
    args.push((offset + 1, offset + 1 + index));
    ModifierStep::Step {
        name,
        args_start,
        args_end: args.len(),
        next_offset: offset + 1 + index,
    }
}

pub(crate) fn modifier_pass(
    input: &[u8],
    offset: usize,
    max_args: usize,
    args: &mut Vec<(usize, usize)>,
) -> ModifierStep {
    match input.get(offset).copied() {
        None => ModifierStep::Invalid,
        Some(b';') => modifier_prefix(input, offset + 1, max_args, args),
        Some(_) => modifier_prefix(input, offset, max_args, args),
    }
}
