use std::mem;

use super::{
    CommandError, FORMAT_BYTES_MAX, FORMAT_STEPS_MAX, Failure, LimitError, LimitKind, NotCovered,
    c_string,
};

pub(super) const FORMAT_DEPTH_MAX: u32 = 100;

const _: () = assert!(FORMAT_BYTES_MAX <= FORMAT_STEPS_MAX);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LookupUse {
    Value,
    Condition,
}

pub(super) enum VarValue<'a> {
    Borrowed(&'a [u8]),
    Inline { bytes: [u8; 64], len: u8 },
}

impl VarValue<'_> {
    pub(super) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Borrowed(slice) => slice,
            Self::Inline { bytes, len } => &bytes[..usize::from(*len)],
        }
    }

    pub(super) fn inline(slice: &[u8]) -> Self {
        assert!(
            slice.len() <= 64,
            "inline var length {} exceeds 64",
            slice.len()
        );
        let mut bytes = [0u8; 64];
        bytes[..slice.len()].copy_from_slice(slice);
        let len = u8::try_from(slice.len()).expect("validated inline var length fits in u8");
        Self::Inline { bytes, len }
    }
}

#[derive(Clone, Copy)]
pub(super) struct OutputBudget {
    pub(super) remaining: usize,
    pub(super) limit_kind: LimitKind,
    pub(super) limit_max: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConditionResult {
    True,
    False,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BracedName {
    Plain,
    Unsupported,
}

enum Frame<'a> {
    Expand {
        input: &'a [u8],
        pos: usize,
    },
    Conditional {
        rest: &'a [u8],
        condition_raw: &'a [u8],
        saved_out: Vec<u8>,
    },
}

struct Expander<'a, F> {
    lookup: F,
    stack: Vec<Frame<'a>>,
    expand_depth: u32,
    steps: u32,
    output: OutputBudget,
    saved_bytes: usize,
    out: Vec<u8>,
}

pub(super) fn expand<'a, F>(
    template: &'a [u8],
    output: OutputBudget,
    lookup: F,
) -> Result<Vec<u8>, Failure>
where
    F: FnMut(&[u8], LookupUse) -> Result<Option<VarValue<'a>>, Failure>,
{
    if template.len() > FORMAT_BYTES_MAX as usize {
        return Err(Failure::Command(CommandError::Limit(LimitError {
            kind: LimitKind::FormatBytes,
            max: FORMAT_BYTES_MAX,
        })));
    }
    let mut expander = Expander {
        lookup,
        stack: vec![Frame::Expand {
            input: template,
            pos: 0,
        }],
        expand_depth: 1,
        steps: 0,
        output,
        saved_bytes: 0,
        out: Vec::new(),
    };
    while !expander.stack.is_empty() {
        expander.step()?;
    }
    Ok(expander.out)
}

impl<'a, F> Expander<'a, F>
where
    F: FnMut(&[u8], LookupUse) -> Result<Option<VarValue<'a>>, Failure>,
{
    fn tick(&mut self, cost: usize) -> Result<(), Failure> {
        let added = u32::try_from(cost).unwrap_or(u32::MAX);
        self.steps = self.steps.saturating_add(added);
        if self.steps > FORMAT_STEPS_MAX {
            return Err(Failure::Command(CommandError::Limit(LimitError {
                kind: LimitKind::FormatSteps,
                max: FORMAT_STEPS_MAX,
            })));
        }
        Ok(())
    }

    fn check_output_room(&self, added: usize) -> Result<(), Failure> {
        let total = self
            .saved_bytes
            .checked_add(self.out.len())
            .and_then(|used| used.checked_add(added));
        if total.is_none_or(|used| used > self.output.remaining) {
            return Err(Failure::Command(CommandError::Limit(LimitError {
                kind: self.output.limit_kind,
                max: self.output.limit_max,
            })));
        }
        Ok(())
    }

    fn push_byte(&mut self, byte: u8) -> Result<(), Failure> {
        self.check_output_room(1)?;
        self.out.push(byte);
        Ok(())
    }

    fn extend_bytes(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        self.check_output_room(bytes.len())?;
        self.out.extend_from_slice(bytes);
        Ok(())
    }

    fn push_expand(&mut self, input: &'a [u8]) {
        if self.expand_depth >= FORMAT_DEPTH_MAX || input.is_empty() {
            return;
        }
        self.expand_depth += 1;
        self.stack.push(Frame::Expand { input, pos: 0 });
    }

    fn step(&mut self) -> Result<(), Failure> {
        self.tick(1)?;
        match self.stack.last() {
            Some(Frame::Expand { .. }) => self.step_expand(),
            Some(Frame::Conditional { .. }) => self.step_conditional(),
            None => Ok(()),
        }
    }

    fn step_expand(&mut self) -> Result<(), Failure> {
        let (input_ref, start) = match self.stack.last() {
            Some(Frame::Expand { input, pos }) => (*input, *pos),
            _ => unreachable!("checked top is Expand"),
        };
        if start >= input_ref.len() {
            self.stack.pop();
            assert!(self.expand_depth > 0, "expand depth underflow");
            self.expand_depth -= 1;
            return Ok(());
        }
        let byte = input_ref[start];
        if byte != b'#' {
            self.push_byte(byte)?;
            self.set_top_pos(start + 1);
            return Ok(());
        }
        match input_ref.get(start + 1) {
            Some(&b'#') => self.step_hash_run(input_ref, start),
            Some(&b',') => {
                self.push_byte(b',')?;
                self.set_top_pos(start + 2);
                Ok(())
            }
            Some(&b'}') => {
                self.push_byte(b'}')?;
                self.set_top_pos(start + 2);
                Ok(())
            }
            Some(&b'{') => {
                let Some(close) = self.skip_to(input_ref, start, b"}")? else {
                    return Err(Failure::NotCovered(NotCovered::FormatUnsupported));
                };
                self.set_top_pos(close + 1);
                self.eval_braced(&input_ref[start + 2..close])
            }
            _ => Err(Failure::NotCovered(NotCovered::FormatUnsupported)),
        }
    }

    fn set_top_pos(&mut self, next_pos: usize) {
        let Some(Frame::Expand { pos, .. }) = self.stack.last_mut() else {
            unreachable!("checked top is Expand");
        };
        *pos = next_pos;
    }

    fn step_hash_run(&mut self, input: &'a [u8], start: usize) -> Result<(), Failure> {
        let run = self.count_hashes(&input[start..])?;
        if input.get(start + run) == Some(&b'[') {
            return Err(Failure::NotCovered(NotCovered::FormatUnsupported));
        }
        let emitted = run.div_euclid(2);
        self.check_output_room(emitted)?;
        for _ in 0..emitted {
            self.out.push(b'#');
        }
        let advance = if run.is_multiple_of(2) { run } else { run - 1 };
        self.set_top_pos(start + advance);
        Ok(())
    }

    fn eval_braced(&mut self, inner: &'a [u8]) -> Result<(), Failure> {
        if let Some(rest) = inner.strip_prefix(b"?") {
            return self.eval_conditional(rest);
        }
        if self.scan_braced_name(inner)? == BracedName::Unsupported {
            return Err(Failure::NotCovered(NotCovered::FormatUnsupported));
        }
        let Some(value) = (self.lookup)(inner, LookupUse::Value)? else {
            return Ok(());
        };
        let bytes = value.as_bytes();
        self.tick(bytes.len())?;
        self.extend_bytes(bytes)
    }

    fn eval_conditional(&mut self, mut rest: &'a [u8]) -> Result<(), Failure> {
        loop {
            let Some(comma) = self.skip_to(rest, 0, b",")? else {
                self.push_expand(rest);
                return Ok(());
            };
            let condition = &rest[..comma];
            let after_cond = &rest[comma + 1..];
            if let Some(value) = (self.lookup)(condition, LookupUse::Condition)? {
                let matched = if is_format_true(c_string(value.as_bytes())) {
                    ConditionResult::True
                } else {
                    ConditionResult::False
                };
                let Some(next) = self.apply_condition_result(matched, after_cond)? else {
                    return Ok(());
                };
                rest = next;
                continue;
            }
            if !self.scan_has_hash(condition)? || self.expand_depth >= FORMAT_DEPTH_MAX {
                let Some(next) = self.apply_condition_result(ConditionResult::False, after_cond)?
                else {
                    return Ok(());
                };
                rest = next;
                continue;
            }
            let saved_out = mem::take(&mut self.out);
            self.saved_bytes = self
                .saved_bytes
                .checked_add(saved_out.len())
                .expect("saved bytes fit in usize");
            self.stack.push(Frame::Conditional {
                rest: after_cond,
                condition_raw: condition,
                saved_out,
            });
            self.push_expand(condition);
            return Ok(());
        }
    }

    fn step_conditional(&mut self) -> Result<(), Failure> {
        let Some(Frame::Conditional {
            rest,
            condition_raw,
            saved_out,
        }) = self.stack.pop()
        else {
            unreachable!("checked top is Conditional");
        };
        self.saved_bytes = self
            .saved_bytes
            .checked_sub(saved_out.len())
            .expect("saved bytes underflow");
        let expanded = mem::replace(&mut self.out, saved_out);
        let expanded_c = c_string(&expanded);
        let matched = if expanded_c != c_string(condition_raw) && is_format_true(expanded_c) {
            ConditionResult::True
        } else {
            ConditionResult::False
        };
        if let Some(next) = self.apply_condition_result(matched, rest)? {
            self.eval_conditional(next)?;
        }
        Ok(())
    }

    fn apply_condition_result(
        &mut self,
        matched: ConditionResult,
        after_cond: &'a [u8],
    ) -> Result<Option<&'a [u8]>, Failure> {
        let next_comma = self.skip_to(after_cond, 0, b",")?;
        if matched == ConditionResult::True {
            let branch = match next_comma {
                Some(pos) => &after_cond[..pos],
                None => after_cond,
            };
            self.push_expand(branch);
            return Ok(None);
        }
        match next_comma {
            Some(pos) => Ok(Some(&after_cond[pos + 1..])),
            None => Ok(None),
        }
    }

    fn count_hashes(&mut self, slice: &[u8]) -> Result<usize, Failure> {
        let mut count = 0usize;
        for &byte in slice {
            self.tick(1)?;
            if byte != b'#' {
                break;
            }
            count += 1;
        }
        Ok(count)
    }

    fn scan_braced_name(&mut self, inner: &[u8]) -> Result<BracedName, Failure> {
        for &byte in inner {
            self.tick(1)?;
            if matches!(byte, b':' | b'#') {
                return Ok(BracedName::Unsupported);
            }
        }
        Ok(BracedName::Plain)
    }

    fn scan_has_hash(&mut self, bytes: &[u8]) -> Result<bool, Failure> {
        for &byte in bytes {
            self.tick(1)?;
            if byte == b'#' {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn skip_to(
        &mut self,
        input: &[u8],
        start: usize,
        end: &[u8],
    ) -> Result<Option<usize>, Failure> {
        let mut brackets: i32 = 0;
        let mut index = start;
        while index < input.len() {
            self.tick(1)?;
            let byte = input[index];
            if byte == b'#'
                && let Some(&next) = input.get(index + 1)
            {
                if next == b'{' {
                    brackets = brackets.saturating_add(1);
                }
                if matches!(next, b',' | b'#' | b'{' | b'}' | b':') {
                    self.tick(1)?;
                    index += 2;
                    continue;
                }
            }
            if byte == b'}' {
                brackets = brackets.saturating_sub(1);
            }
            if end.contains(&byte) && brackets == 0 {
                return Ok(Some(index));
            }
            index += 1;
        }
        Ok(None)
    }
}

fn is_format_true(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes != b"0"
}
