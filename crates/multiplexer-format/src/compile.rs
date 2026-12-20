use std::collections::HashMap;

use crate::syntax::{
    AliasKind, ModName, ModifierStep, c_string, choose, contains_template, modifier_pass, seek,
    seek_job, split_visible_ranges, unescape_into,
};
use crate::types::{
    ByteSpan, COMPILE_BYTES_MAX, COMPILE_DEPTH_MAX, COMPILE_MODS_MAX, COMPILE_OPS_MAX,
    COMPILE_REPLACEMENTS_MAX, COMPILE_SUB_LISTS_MAX, COMPILE_SUBS_MAX, COMPILE_WORK_MAX,
    CompileError, TEMPLATE_BYTES_MAX,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProgramSource {
    Static,
    Dynamic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SubId(pub(crate) u32);

#[derive(Clone, Copy, Debug)]
pub(crate) struct CompiledSub {
    pub(crate) raw: ByteSpan,
    pub(crate) ops_start: u32,
    pub(crate) ops_len: u32,
    pub(crate) has_percent: bool,
    pub(crate) is_pure_literal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EmitTraceOps {
    No,
    Yes,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Op {
    Literal(ByteSpan),
    Alias(AliasKind),
    Job(ByteSpan),
    Replace(u32),
    StyleHash(u32),
    EscapedChar(u8),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ModSpec {
    pub(crate) name: ModName,
    pub(crate) args_start: u32,
    pub(crate) args_len: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum BodyPlan {
    Raw,
    Literal(ByteSpan),
    Single(SubId),
    Pair(Option<(SubId, SubId)>),
    Parts { start: u32, len: u32 },
    Conditional { start: u32, len: u32 },
    ActiveLoop { normal: SubId, active: SubId },
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Replacement {
    pub(crate) raw: ByteSpan,
    pub(crate) body_raw: ByteSpan,
    pub(crate) mods_start: u32,
    pub(crate) mods_len: u32,
    pub(crate) discarded_start: u32,
    pub(crate) discarded_len: u32,
    pub(crate) plan: BodyPlan,
    pub(crate) single_body: Option<SubId>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CompileTask {
    sub_id: SubId,
    depth: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DynMark {
    bytes_len: usize,
    ops_len: usize,
    subs_len: usize,
    replacements_len: usize,
    mods_len: usize,
    sub_lists_len: usize,
}

pub(crate) struct ProgramBuf {
    pub(crate) bytes: Vec<u8>,
    pub(crate) ops: Vec<Op>,
    pub(crate) subs: Vec<CompiledSub>,
    pub(crate) replacements: Vec<Replacement>,
    pub(crate) mods: Vec<ModSpec>,
    pub(crate) sub_lists: Vec<SubId>,
    repl_cache: HashMap<ByteSpan, u32>,
    sub_cache: HashMap<ByteSpan, SubId>,
    temp_arg_ranges: Vec<(usize, usize)>,
    temp_mods: Vec<(ModName, usize, usize)>,
    temp_parts: Vec<(usize, usize)>,
    temp_unescaped: Vec<u8>,
    temp_sub_ids: Vec<SubId>,
    temp_mod_specs: Vec<ModSpec>,
}

impl ProgramBuf {
    pub(crate) fn new() -> Self {
        Self {
            bytes: Vec::new(),
            ops: Vec::new(),
            subs: Vec::new(),
            replacements: Vec::new(),
            mods: Vec::new(),
            sub_lists: Vec::new(),
            repl_cache: HashMap::new(),
            sub_cache: HashMap::new(),
            temp_arg_ranges: Vec::new(),
            temp_mods: Vec::new(),
            temp_parts: Vec::new(),
            temp_unescaped: Vec::new(),
            temp_sub_ids: Vec::new(),
            temp_mod_specs: Vec::new(),
        }
    }

    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        self.ops.clear();
        self.subs.clear();
        self.replacements.clear();
        self.mods.clear();
        self.sub_lists.clear();
        self.repl_cache.clear();
        self.sub_cache.clear();
        self.temp_arg_ranges.clear();
        self.temp_mods.clear();
        self.temp_parts.clear();
        self.temp_unescaped.clear();
        self.temp_sub_ids.clear();
        self.temp_mod_specs.clear();
    }

    pub(crate) fn mark(&self) -> DynMark {
        DynMark {
            bytes_len: self.bytes.len(),
            ops_len: self.ops.len(),
            subs_len: self.subs.len(),
            replacements_len: self.replacements.len(),
            mods_len: self.mods.len(),
            sub_lists_len: self.sub_lists.len(),
        }
    }

    pub(crate) fn truncate(&mut self, mark: DynMark) {
        self.bytes.truncate(mark.bytes_len);
        self.ops.truncate(mark.ops_len);
        self.subs.truncate(mark.subs_len);
        self.replacements.truncate(mark.replacements_len);
        self.mods.truncate(mark.mods_len);
        self.sub_lists.truncate(mark.sub_lists_len);
    }

    pub(crate) fn view(&self) -> ProgramView<'_> {
        ProgramView {
            bytes: &self.bytes,
            ops: &self.ops,
            subs: &self.subs,
            replacements: &self.replacements,
            mods: &self.mods,
            sub_lists: &self.sub_lists,
        }
    }

    fn push_bytes(&mut self, data: &[u8]) -> Result<ByteSpan, CompileError> {
        let start = checked_len(self.bytes.len(), COMPILE_BYTES_MAX)?;
        let len = checked_len(data.len(), COMPILE_BYTES_MAX)?;
        let end = checked_add(start, len, COMPILE_BYTES_MAX)?;
        if end > COMPILE_BYTES_MAX {
            return Err(CompileError::StorageLimitExceeded {
                max: COMPILE_BYTES_MAX,
            });
        }
        self.bytes.extend_from_slice(data);
        Ok(ByteSpan { start, len })
    }

    fn push_op(&mut self, op: Op) -> Result<(), CompileError> {
        if self.ops.len() >= COMPILE_OPS_MAX as usize {
            return Err(CompileError::StorageLimitExceeded {
                max: COMPILE_OPS_MAX,
            });
        }
        self.ops.push(op);
        Ok(())
    }

    fn push_sub_slice(
        &mut self,
        raw: ByteSpan,
        depth: u32,
        tasks: &mut Vec<CompileTask>,
    ) -> Result<SubId, CompileError> {
        if let Some(&cached) = self.sub_cache.get(&raw) {
            return Ok(cached);
        }
        let slice = raw.slice(&self.bytes);
        let has_percent = slice.contains(&b'%');
        let is_pure_literal = !slice.contains(&b'#');
        let id = checked_len(self.subs.len(), COMPILE_SUBS_MAX)?;
        if id >= COMPILE_SUBS_MAX {
            return Err(CompileError::StorageLimitExceeded {
                max: COMPILE_SUBS_MAX,
            });
        }
        if !is_pure_literal && tasks.len() >= COMPILE_SUBS_MAX as usize {
            return Err(CompileError::StorageLimitExceeded {
                max: COMPILE_SUBS_MAX,
            });
        }
        let sub_id = SubId(id);
        self.subs.push(CompiledSub {
            raw,
            ops_start: 0,
            ops_len: 0,
            has_percent,
            is_pure_literal,
        });
        self.sub_cache.insert(raw, sub_id);
        if !is_pure_literal {
            tasks.push(CompileTask { sub_id, depth });
        }
        Ok(sub_id)
    }

    fn push_sub_owned(
        &mut self,
        data: &[u8],
        depth: u32,
        tasks: &mut Vec<CompileTask>,
    ) -> Result<SubId, CompileError> {
        let raw = self.push_bytes(data)?;
        self.push_sub_slice(raw, depth, tasks)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ProgramView<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) ops: &'a [Op],
    pub(crate) subs: &'a [CompiledSub],
    pub(crate) replacements: &'a [Replacement],
    pub(crate) mods: &'a [ModSpec],
    pub(crate) sub_lists: &'a [SubId],
}

/// A compiled tmux format template.
///
/// Compile a format string once with [`Template::compile`] (or [`compile`])
/// and expand it repeatedly with [`expand`] across different scopes.
/// `Template` is immutable, `Send` and `Sync`, so it can be cached and shared
/// across threads.
///
/// [`compile`]: crate::compile
/// [`expand`]: crate::expand
#[derive(Clone, Debug)]
pub struct Template {
    bytes: Box<[u8]>,
    ops: Box<[Op]>,
    subs: Box<[CompiledSub]>,
    replacements: Box<[Replacement]>,
    mods: Box<[ModSpec]>,
    sub_lists: Box<[SubId]>,
    root: SubId,
}

impl Template {
    /// Compiles a format template from raw bytes.
    ///
    /// Stops at the first NUL byte (`0x00`), matching tmux's C strings, and
    /// does not require UTF-8. Unrecognized or unclosed format sequences are
    /// kept as literal bytes rather than rejected, as tmux does.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_format::{CompileError, TEMPLATE_BYTES_MAX, Template};
    ///
    /// assert!(Template::compile(b"#{session_name}:#{window_index}").is_ok());
    ///
    /// let oversized = vec![b'a'; TEMPLATE_BYTES_MAX as usize + 1];
    /// assert_eq!(
    ///     Template::compile(&oversized).unwrap_err(),
    ///     CompileError::TemplateTooLong {
    ///         len: TEMPLATE_BYTES_MAX as usize + 1,
    ///         max: TEMPLATE_BYTES_MAX,
    ///     },
    /// );
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`CompileError`] if the NUL-terminated input exceeds
    /// [`TEMPLATE_BYTES_MAX`] bytes, nesting exceeds [`COMPILE_DEPTH_MAX`],
    /// compilation exceeds [`COMPILE_WORK_MAX`] work units, or an internal
    /// table exceeds its `COMPILE_*_MAX` cap.
    pub fn compile(input: &[u8]) -> Result<Self, CompileError> {
        Self::compile_mode(input, EmitTraceOps::No)
    }

    pub(crate) fn compile_verbose(input: &[u8]) -> Result<Self, CompileError> {
        Self::compile_mode(input, EmitTraceOps::Yes)
    }

    fn compile_mode(input: &[u8], emit_trace: EmitTraceOps) -> Result<Self, CompileError> {
        let clean = c_string(input);
        if clean.len() > TEMPLATE_BYTES_MAX as usize {
            return Err(CompileError::TemplateTooLong {
                len: clean.len(),
                max: TEMPLATE_BYTES_MAX,
            });
        }
        let mut buf = ProgramBuf::new();
        let mut tasks = Vec::new();
        let mut work = 0u32;
        let root = compile_into(
            clean,
            &mut buf,
            &mut tasks,
            &mut work,
            COMPILE_WORK_MAX,
            emit_trace,
        )?;
        Ok(Self {
            bytes: buf.bytes.into_boxed_slice(),
            ops: buf.ops.into_boxed_slice(),
            subs: buf.subs.into_boxed_slice(),
            replacements: buf.replacements.into_boxed_slice(),
            mods: buf.mods.into_boxed_slice(),
            sub_lists: buf.sub_lists.into_boxed_slice(),
            root,
        })
    }

    pub(crate) fn root(&self) -> SubId {
        self.root
    }

    pub(crate) fn view(&self) -> ProgramView<'_> {
        ProgramView {
            bytes: &self.bytes,
            ops: &self.ops,
            subs: &self.subs,
            replacements: &self.replacements,
            mods: &self.mods,
            sub_lists: &self.sub_lists,
        }
    }
}

fn checked_len(value: usize, max: u32) -> Result<u32, CompileError> {
    u32::try_from(value).map_err(|_| CompileError::StorageLimitExceeded { max })
}

fn checked_add(a: u32, b: u32, max: u32) -> Result<u32, CompileError> {
    a.checked_add(b)
        .ok_or(CompileError::StorageLimitExceeded { max })
}

fn checked_sub(a: u32, b: u32, max: u32) -> Result<u32, CompileError> {
    a.checked_sub(b)
        .ok_or(CompileError::StorageLimitExceeded { max })
}

fn charge_work(work: &mut u32, work_max: u32) -> Result<(), CompileError> {
    if *work >= work_max {
        return Err(CompileError::WorkLimitExceeded { max: work_max });
    }
    *work += 1;
    Ok(())
}

fn charge_work_bytes(work: &mut u32, bytes: usize, work_max: u32) -> Result<(), CompileError> {
    let units = u32::try_from(bytes.div_ceil(64).max(1))
        .map_err(|_| CompileError::WorkLimitExceeded { max: work_max })?;
    let next = work
        .checked_add(units)
        .ok_or(CompileError::WorkLimitExceeded { max: work_max })?;
    if next > work_max {
        return Err(CompileError::WorkLimitExceeded { max: work_max });
    }
    *work = next;
    Ok(())
}

pub(crate) fn compile_into(
    input: &[u8],
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
    emit_trace: EmitTraceOps,
) -> Result<SubId, CompileError> {
    buf.repl_cache.clear();
    buf.sub_cache.clear();
    charge_work_bytes(work, input.len(), work_max)?;
    let task_base = tasks.len();
    let root = buf.push_sub_owned(input, 0, tasks)?;
    while tasks.len() > task_base {
        charge_work(work, work_max)?;
        let Some(task) = tasks.pop() else {
            break;
        };
        if task.depth > COMPILE_DEPTH_MAX {
            tasks.truncate(task_base);
            return Err(CompileError::NestingLimitExceeded {
                max: COMPILE_DEPTH_MAX,
            });
        }
        compile_sub_ops(
            task.sub_id,
            task.depth,
            buf,
            tasks,
            work,
            work_max,
            emit_trace,
        )?;
    }
    Ok(root)
}

fn flush_literal(lit_start: &mut Option<u32>, buf: &mut ProgramBuf) -> Result<(), CompileError> {
    let Some(start) = lit_start.take() else {
        return Ok(());
    };
    let end = checked_len(buf.bytes.len(), COMPILE_BYTES_MAX)?;
    if end > start {
        let len = checked_sub(end, start, COMPILE_BYTES_MAX)?;
        buf.push_op(Op::Literal(ByteSpan { start, len }))?;
    }
    Ok(())
}

fn append_lit_byte(
    lit_start: &mut Option<u32>,
    byte: u8,
    buf: &mut ProgramBuf,
) -> Result<(), CompileError> {
    let cur = checked_len(buf.bytes.len(), COMPILE_BYTES_MAX)?;
    let end = checked_add(cur, 1, COMPILE_BYTES_MAX)?;
    if end > COMPILE_BYTES_MAX {
        return Err(CompileError::StorageLimitExceeded {
            max: COMPILE_BYTES_MAX,
        });
    }
    if lit_start.is_none() {
        *lit_start = Some(cur);
    }
    buf.bytes.push(byte);
    Ok(())
}

fn append_lit_repeat(
    lit_start: &mut Option<u32>,
    byte: u8,
    count: usize,
    buf: &mut ProgramBuf,
) -> Result<(), CompileError> {
    if count == 0 {
        return Ok(());
    }
    let cur = checked_len(buf.bytes.len(), COMPILE_BYTES_MAX)?;
    let add = checked_len(count, COMPILE_BYTES_MAX)?;
    let end = checked_add(cur, add, COMPILE_BYTES_MAX)?;
    if end > COMPILE_BYTES_MAX {
        return Err(CompileError::StorageLimitExceeded {
            max: COMPILE_BYTES_MAX,
        });
    }
    if lit_start.is_none() {
        *lit_start = Some(cur);
    }
    buf.bytes.resize(end as usize, byte);
    Ok(())
}

fn append_lit_within(
    lit_start: &mut Option<u32>,
    src_start: usize,
    src_end: usize,
    buf: &mut ProgramBuf,
) -> Result<(), CompileError> {
    let count = src_end
        .checked_sub(src_start)
        .ok_or(CompileError::StorageLimitExceeded {
            max: COMPILE_BYTES_MAX,
        })?;
    if count == 0 {
        return Ok(());
    }
    let cur = checked_len(buf.bytes.len(), COMPILE_BYTES_MAX)?;
    let add = checked_len(count, COMPILE_BYTES_MAX)?;
    let end = checked_add(cur, add, COMPILE_BYTES_MAX)?;
    if end > COMPILE_BYTES_MAX {
        return Err(CompileError::StorageLimitExceeded {
            max: COMPILE_BYTES_MAX,
        });
    }
    if lit_start.is_none() {
        *lit_start = Some(cur);
    }
    buf.bytes.extend_from_within(src_start..src_end);
    Ok(())
}

enum HashScanAction {
    Advance(usize),
    Stop,
}

fn compile_brace_token(
    raw: ByteSpan,
    pos: usize,
    rel: usize,
    depth: u32,
    lit_start: &mut Option<u32>,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
) -> Result<HashScanAction, CompileError> {
    flush_literal(lit_start, buf)?;
    let start_off = pos
        .checked_add(2)
        .ok_or(CompileError::StorageLimitExceeded {
            max: COMPILE_BYTES_MAX,
        })?;
    let start_off_u32 = checked_len(start_off, COMPILE_BYTES_MAX)?;
    let key_len = rel
        .checked_sub(2)
        .ok_or(CompileError::StorageLimitExceeded {
            max: COMPILE_BYTES_MAX,
        })?;
    let key_len_u32 = checked_len(key_len, COMPILE_BYTES_MAX)?;
    let key_start = checked_add(raw.start, start_off_u32, COMPILE_BYTES_MAX)?;
    let key_end = checked_add(key_start, key_len_u32, COMPILE_BYTES_MAX)?;
    let raw_end = checked_add(raw.start, raw.len, COMPILE_BYTES_MAX)?;
    if key_end > raw_end {
        return Err(CompileError::StorageLimitExceeded {
            max: COMPILE_BYTES_MAX,
        });
    }
    let key_span = ByteSpan {
        start: key_start,
        len: key_len_u32,
    };
    let repl_id = if let Some(&cached) = buf.repl_cache.get(&key_span) {
        cached
    } else {
        let id = compile_replacement(key_span, depth + 1, buf, tasks, work, work_max)?;
        buf.repl_cache.insert(key_span, id);
        id
    };
    buf.push_op(Op::Replace(repl_id))?;
    Ok(HashScanAction::Advance(pos + rel + 1))
}

fn compile_job_token(
    raw: ByteSpan,
    pos: usize,
    buf: &mut ProgramBuf,
    lit_start: &mut Option<u32>,
    work: &mut u32,
    work_max: u32,
    _emit_trace: EmitTraceOps,
) -> Result<HashScanAction, CompileError> {
    let base = raw.start as usize;
    let total = raw.len as usize;
    let Some(rel) = seek_job(1, &buf.bytes[base + pos + 2..base + total]) else {
        charge_work_bytes(work, total - pos, work_max)?;
        return Ok(HashScanAction::Stop);
    };
    charge_work_bytes(work, rel + 3, work_max)?;
    flush_literal(lit_start, buf)?;
    let start_off = checked_len(pos + 2, COMPILE_BYTES_MAX)?;
    let start = checked_add(raw.start, start_off, COMPILE_BYTES_MAX)?;
    let len = checked_len(rel, COMPILE_BYTES_MAX)?;
    let name_span = ByteSpan { start, len };
    buf.push_op(Op::Job(name_span))?;
    Ok(HashScanAction::Advance(pos + rel + 3))
}

fn compile_hash_run(
    raw: ByteSpan,
    pos: usize,
    lit_start: &mut Option<u32>,
    style_end: &mut Option<usize>,
    buf: &mut ProgramBuf,
    work: &mut u32,
    work_max: u32,
    emit_trace: EmitTraceOps,
) -> Result<HashScanAction, CompileError> {
    let base = raw.start as usize;
    let total = raw.len as usize;
    let slice = &buf.bytes[base + pos..base + total];
    let count = slice.iter().take_while(|&&b| b == b'#').count();
    charge_work_bytes(work, count, work_max)?;
    if count == slice.len() {
        append_lit_repeat(lit_start, b'#', count / 2, buf)?;
        return Ok(HashScanAction::Stop);
    }
    if slice[count] == b'[' {
        let rel = seek(b"]", 0, slice);
        charge_work_bytes(work, rel.unwrap_or(slice.len()), work_max)?;
        *style_end = rel.map(|r| pos + r);
        if emit_trace == EmitTraceOps::Yes {
            flush_literal(lit_start, buf)?;
            let hashes = checked_len(count, COMPILE_BYTES_MAX)?;
            buf.push_op(Op::StyleHash(hashes))?;
        } else {
            append_lit_repeat(lit_start, b'#', count, buf)?;
            append_lit_byte(lit_start, b'[', buf)?;
        }
        Ok(HashScanAction::Advance(pos + count + 1))
    } else {
        append_lit_repeat(lit_start, b'#', count / 2, buf)?;
        Ok(HashScanAction::Advance(pos + count - (count % 2)))
    }
}

fn compile_hash_token(
    raw: ByteSpan,
    pos: usize,
    depth: u32,
    lit_start: &mut Option<u32>,
    style_end: &mut Option<usize>,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
    emit_trace: EmitTraceOps,
) -> Result<HashScanAction, CompileError> {
    let base = raw.start as usize;
    let total = raw.len as usize;
    if pos + 1 >= total {
        return Ok(HashScanAction::Stop);
    }
    let next = buf.bytes[base + pos + 1];
    match next {
        b'(' => compile_job_token(raw, pos, buf, lit_start, work, work_max, emit_trace),
        b'{' => {
            let Some(rel) = seek(b"}", 0, &buf.bytes[base + pos..base + total]) else {
                charge_work_bytes(work, total - pos, work_max)?;
                return Ok(HashScanAction::Stop);
            };
            charge_work_bytes(work, rel + 1, work_max)?;
            compile_brace_token(raw, pos, rel, depth, lit_start, buf, tasks, work, work_max)
        }
        b'[' | b'#' => compile_hash_run(
            raw, pos, lit_start, style_end, buf, work, work_max, emit_trace,
        ),
        b',' | b'}' => {
            if emit_trace == EmitTraceOps::Yes {
                flush_literal(lit_start, buf)?;
                buf.push_op(Op::EscapedChar(next))?;
            } else {
                append_lit_byte(lit_start, next, buf)?;
            }
            Ok(HashScanAction::Advance(pos + 2))
        }
        _ => {
            let allow_alias = style_end.is_none_or(|end| pos + 2 > end);
            if allow_alias && let Some(alias) = AliasKind::from_byte(next) {
                flush_literal(lit_start, buf)?;
                buf.push_op(Op::Alias(alias))?;
            } else {
                append_lit_byte(lit_start, b'#', buf)?;
                append_lit_byte(lit_start, next, buf)?;
            }
            Ok(HashScanAction::Advance(pos + 2))
        }
    }
}

fn compile_sub_ops(
    sub_id: SubId,
    depth: u32,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
    emit_trace: EmitTraceOps,
) -> Result<(), CompileError> {
    let raw = buf.subs[sub_id.0 as usize].raw;
    let base = raw.start as usize;
    let total = raw.len as usize;
    let ops_start = checked_len(buf.ops.len(), COMPILE_OPS_MAX)?;
    let mut lit_start: Option<u32> = None;
    let mut style_end: Option<usize> = None;
    let mut pos = 0usize;

    while pos < total {
        let byte = buf.bytes[base + pos];
        if byte != b'#' {
            let run = buf.bytes[base + pos..base + total]
                .iter()
                .position(|&b| b == b'#')
                .unwrap_or(total - pos);
            charge_work_bytes(work, run, work_max)?;
            append_lit_within(&mut lit_start, base + pos, base + pos + run, buf)?;
            pos += run;
            continue;
        }
        charge_work(work, work_max)?;
        match compile_hash_token(
            raw,
            pos,
            depth,
            &mut lit_start,
            &mut style_end,
            buf,
            tasks,
            work,
            work_max,
            emit_trace,
        )? {
            HashScanAction::Advance(next_pos) => pos = next_pos,
            HashScanAction::Stop => break,
        }
    }
    flush_literal(&mut lit_start, buf)?;
    let ops_end = checked_len(buf.ops.len(), COMPILE_OPS_MAX)?;
    let ops_len = checked_sub(ops_end, ops_start, COMPILE_OPS_MAX)?;
    buf.subs[sub_id.0 as usize].ops_start = ops_start;
    buf.subs[sub_id.0 as usize].ops_len = ops_len;
    Ok(())
}

fn scan_replacement_mods(
    key_span: ByteSpan,
    buf: &mut ProgramBuf,
    work: &mut u32,
    work_max: u32,
) -> Result<Option<usize>, CompileError> {
    buf.temp_arg_ranges.clear();
    buf.temp_mods.clear();
    let key_base = key_span.start as usize;
    let key_len = key_span.len as usize;
    let mut offset = 0usize;
    while offset < key_len {
        charge_work(work, work_max)?;
        let key_slice = &buf.bytes[key_base..key_base + key_len];
        match modifier_pass(
            key_slice,
            offset,
            COMPILE_SUB_LISTS_MAX as usize,
            &mut buf.temp_arg_ranges,
        ) {
            ModifierStep::Done(body_off) => {
                charge_work_bytes(work, body_off.saturating_sub(offset), work_max)?;
                return Ok(Some(body_off));
            }
            ModifierStep::Invalid => {
                charge_work_bytes(work, key_len.saturating_sub(offset), work_max)?;
                return Ok(None);
            }
            ModifierStep::ArgLimitExceeded => {
                return Err(CompileError::StorageLimitExceeded {
                    max: COMPILE_SUB_LISTS_MAX,
                });
            }
            ModifierStep::Step {
                name,
                args_start,
                args_end,
                next_offset,
            } => {
                charge_work_bytes(work, next_offset.saturating_sub(offset), work_max)?;
                if buf.temp_mods.len() >= COMPILE_MODS_MAX as usize {
                    return Err(CompileError::StorageLimitExceeded {
                        max: COMPILE_MODS_MAX,
                    });
                }
                buf.temp_mods.push((name, args_start, args_end));
                offset = next_offset;
            }
        }
    }
    Ok(None)
}

fn compile_replacement(
    key_span: ByteSpan,
    depth: u32,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
) -> Result<u32, CompileError> {
    let key_base = key_span.start as usize;
    let parsed_body = scan_replacement_mods(key_span, buf, work, work_max)?;
    let (body_span, mods_start, mods_len, discarded_start, discarded_len) =
        if let Some(body_off) = parsed_body {
            let off_u32 = checked_len(body_off, COMPILE_BYTES_MAX)?;
            let body_start = checked_add(key_span.start, off_u32, COMPILE_BYTES_MAX)?;
            let body_len = checked_sub(key_span.len, off_u32, COMPILE_BYTES_MAX)?;
            let body_span = ByteSpan {
                start: body_start,
                len: body_len,
            };
            let (ms, ml) = build_compiled_mods(key_base, depth, buf, tasks, work, work_max)?;
            (body_span, ms, ml, 0, 0)
        } else {
            let (ds, dl) = build_discarded_args(key_base, depth, buf, tasks, work, work_max)?;
            (key_span, 0, 0, ds, dl)
        };
    let (plan, single_body) = compile_body_plan(
        body_span, mods_start, mods_len, depth, buf, tasks, work, work_max,
    )?;
    let repl_id = checked_len(buf.replacements.len(), COMPILE_REPLACEMENTS_MAX)?;
    if repl_id >= COMPILE_REPLACEMENTS_MAX {
        return Err(CompileError::StorageLimitExceeded {
            max: COMPILE_REPLACEMENTS_MAX,
        });
    }
    buf.replacements.push(Replacement {
        raw: key_span,
        body_raw: body_span,
        mods_start,
        mods_len,
        discarded_start,
        discarded_len,
        plan,
        single_body,
    });
    Ok(repl_id)
}

fn compile_unescaped_arg(
    key_base: usize,
    arg_start: usize,
    arg_end: usize,
    depth: u32,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
) -> Result<SubId, CompileError> {
    buf.temp_unescaped.clear();
    let mut unescaped = std::mem::take(&mut buf.temp_unescaped);
    unescape_into(
        0,
        &buf.bytes[key_base + arg_start..key_base + arg_end],
        &mut unescaped,
    );
    let sub = buf.push_sub_owned(&unescaped, depth, tasks);
    buf.temp_unescaped = unescaped;
    sub
}

fn build_compiled_mods(
    key_base: usize,
    depth: u32,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
) -> Result<(u32, u32), CompileError> {
    let mod_count = buf.temp_mods.len();
    buf.temp_mod_specs.clear();
    for i in 0..mod_count {
        charge_work(work, work_max)?;
        let (name, a_start, a_end) = buf.temp_mods[i];
        let args_start = checked_len(buf.sub_lists.len(), COMPILE_SUB_LISTS_MAX)?;
        let args_count = a_end
            .checked_sub(a_start)
            .ok_or(CompileError::StorageLimitExceeded {
                max: COMPILE_SUB_LISTS_MAX,
            })?;
        let args_len = checked_len(args_count, COMPILE_SUB_LISTS_MAX)?;
        let args_end = checked_add(args_start, args_len, COMPILE_SUB_LISTS_MAX)?;
        if args_end > COMPILE_SUB_LISTS_MAX {
            return Err(CompileError::StorageLimitExceeded {
                max: COMPILE_SUB_LISTS_MAX,
            });
        }
        for a_idx in a_start..a_end {
            charge_work(work, work_max)?;
            let (s, e) = buf.temp_arg_ranges[a_idx];
            let sub_id = compile_unescaped_arg(key_base, s, e, depth, buf, tasks)?;
            buf.sub_lists.push(sub_id);
        }
        buf.temp_mod_specs.push(ModSpec {
            name,
            args_start,
            args_len,
        });
    }
    let mods_start = checked_len(buf.mods.len(), COMPILE_MODS_MAX)?;
    let mods_len = checked_len(mod_count, COMPILE_MODS_MAX)?;
    let mods_end = checked_add(mods_start, mods_len, COMPILE_MODS_MAX)?;
    if mods_end > COMPILE_MODS_MAX {
        return Err(CompileError::StorageLimitExceeded {
            max: COMPILE_MODS_MAX,
        });
    }
    buf.mods.extend_from_slice(&buf.temp_mod_specs);
    Ok((mods_start, mods_len))
}

fn build_discarded_args(
    key_base: usize,
    depth: u32,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
) -> Result<(u32, u32), CompileError> {
    let count = buf.temp_arg_ranges.len();
    let start = checked_len(buf.sub_lists.len(), COMPILE_SUB_LISTS_MAX)?;
    let count_u32 = checked_len(count, COMPILE_SUB_LISTS_MAX)?;
    let end = checked_add(start, count_u32, COMPILE_SUB_LISTS_MAX)?;
    if end > COMPILE_SUB_LISTS_MAX {
        return Err(CompileError::StorageLimitExceeded {
            max: COMPILE_SUB_LISTS_MAX,
        });
    }
    for i in 0..count {
        charge_work(work, work_max)?;
        let (s, e) = buf.temp_arg_ranges[i];
        let sub_id = compile_unescaped_arg(key_base, s, e, depth, buf, tasks)?;
        buf.sub_lists.push(sub_id);
    }
    Ok((start, count_u32))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StaticKind {
    Animate,
    Literal,
    Single,
    ActiveLoop,
    Pair,
    Parts,
    Conditional,
    Raw,
}

fn classify_body(mods: &[ModSpec], body: &[u8]) -> (StaticKind, bool) {
    let mut flags = 0u32;
    for m in mods {
        let bit = match m.name {
            ModName::Animate => 1 << 0,
            ModName::Literal => 1 << 1,
            ModName::Character | ModName::Colour => 1 << 2,
            ModName::Sessions | ModName::Windows | ModName::Panes => 1 << 3,
            ModName::Clients | ModName::Options | ModName::Environment => 1 << 4,
            ModName::NameExists if m.args_len == 0 => 1 << 5,
            ModName::NameExists => 1 << 6,
            ModName::PaneSearch => 1 << 7,
            ModName::Repeat => 1 << 8,
            ModName::Negate | ModName::DoubleNegate => 1 << 9,
            ModName::And | ModName::Or => 1 << 10,
            ModName::Match
            | ModName::Eq
            | ModName::Ne
            | ModName::Lt
            | ModName::Gt
            | ModName::Le
            | ModName::Ge => 1 << 11,
            ModName::Expression if (1..=3).contains(&m.args_len) => 1 << 12,
            _ => 0,
        };
        flags |= bit;
    }
    let has = |bit: u32| (flags & bit) != 0;
    let kind = if has(1 << 0) {
        StaticKind::Animate
    } else if has(1 << 1) {
        StaticKind::Literal
    } else if has(1 << 2) {
        StaticKind::Single
    } else if has(1 << 3) {
        StaticKind::ActiveLoop
    } else if has((1 << 4) | (1 << 5) | (1 << 7)) {
        StaticKind::Single
    } else if has(1 << 8) {
        StaticKind::Pair
    } else if has(1 << 9) {
        StaticKind::Single
    } else if has(1 << 10) {
        StaticKind::Parts
    } else if has(1 << 11) {
        StaticKind::Pair
    } else if body.first() == Some(&b'?') {
        StaticKind::Conditional
    } else if has(1 << 12) {
        StaticKind::Pair
    } else if contains_template(body) {
        StaticKind::Single
    } else {
        StaticKind::Raw
    };
    (kind, has(1 << 6) && kind != StaticKind::Single)
}

fn compile_pair_subs(
    body_span: ByteSpan,
    depth: u32,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
) -> Result<Option<(SubId, SubId)>, CompileError> {
    let base = body_span.start as usize;
    let len = body_span.len as usize;
    charge_work_bytes(work, len, work_max)?;
    let Some(left_len) = choose(&buf.bytes[base..base + len]).map(|(left, _)| left.len()) else {
        return Ok(None);
    };
    let left_len_u32 = checked_len(left_len, COMPILE_BYTES_MAX)?;
    let left_span = ByteSpan {
        start: body_span.start,
        len: left_len_u32,
    };
    let right_off = checked_add(left_len_u32, 1, COMPILE_BYTES_MAX)?;
    let right_start = checked_add(body_span.start, right_off, COMPILE_BYTES_MAX)?;
    let right_len = checked_sub(body_span.len, right_off, COMPILE_BYTES_MAX)?;
    let right_span = ByteSpan {
        start: right_start,
        len: right_len,
    };
    let left = buf.push_sub_slice(left_span, depth, tasks)?;
    let right = buf.push_sub_slice(right_span, depth, tasks)?;
    Ok(Some((left, right)))
}

fn compile_parts_subs(
    body_span: ByteSpan,
    skip: usize,
    depth: u32,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
) -> Result<(u32, u32), CompileError> {
    let base = body_span.start as usize;
    let len = body_span.len as usize;
    charge_work_bytes(work, len.saturating_sub(skip), work_max)?;
    buf.temp_parts.clear();
    let mut parts = std::mem::take(&mut buf.temp_parts);
    let ok = split_visible_ranges(
        &buf.bytes[base + skip..base + len],
        COMPILE_SUB_LISTS_MAX as usize,
        &mut parts,
    );
    if !ok {
        buf.temp_parts = parts;
        return Err(CompileError::StorageLimitExceeded {
            max: COMPILE_SUB_LISTS_MAX,
        });
    }
    let mut sub_ids = std::mem::take(&mut buf.temp_sub_ids);
    sub_ids.clear();
    let result = collect_part_subs(
        body_span,
        skip,
        depth,
        &parts,
        buf,
        tasks,
        &mut sub_ids,
        work,
        work_max,
    );
    buf.temp_parts = parts;
    buf.temp_sub_ids = sub_ids;
    result
}

fn collect_part_subs(
    body_span: ByteSpan,
    skip: usize,
    depth: u32,
    parts: &[(usize, usize)],
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    sub_ids: &mut Vec<SubId>,
    work: &mut u32,
    work_max: u32,
) -> Result<(u32, u32), CompileError> {
    let start = checked_len(buf.sub_lists.len(), COMPILE_SUB_LISTS_MAX)?;
    let count = checked_len(parts.len(), COMPILE_SUB_LISTS_MAX)?;
    let end = checked_add(start, count, COMPILE_SUB_LISTS_MAX)?;
    if end > COMPILE_SUB_LISTS_MAX {
        return Err(CompileError::StorageLimitExceeded {
            max: COMPILE_SUB_LISTS_MAX,
        });
    }
    for &(s, e) in parts {
        charge_work(work, work_max)?;
        let rel_start = skip
            .checked_add(s)
            .ok_or(CompileError::StorageLimitExceeded {
                max: COMPILE_BYTES_MAX,
            })?;
        let rel_start_u32 = checked_len(rel_start, COMPILE_BYTES_MAX)?;
        let span_start = checked_add(body_span.start, rel_start_u32, COMPILE_BYTES_MAX)?;
        let part_len = e.checked_sub(s).ok_or(CompileError::StorageLimitExceeded {
            max: COMPILE_BYTES_MAX,
        })?;
        let span_len = checked_len(part_len, COMPILE_BYTES_MAX)?;
        let span_end = checked_add(span_start, span_len, COMPILE_BYTES_MAX)?;
        let body_end = checked_add(body_span.start, body_span.len, COMPILE_BYTES_MAX)?;
        if span_end > body_end {
            return Err(CompileError::StorageLimitExceeded {
                max: COMPILE_BYTES_MAX,
            });
        }
        let id = buf.push_sub_slice(
            ByteSpan {
                start: span_start,
                len: span_len,
            },
            depth,
            tasks,
        )?;
        sub_ids.push(id);
    }
    buf.sub_lists.extend_from_slice(sub_ids);
    Ok((start, count))
}

fn compile_body_plan(
    body_span: ByteSpan,
    mods_start: u32,
    mods_len: u32,
    depth: u32,
    buf: &mut ProgramBuf,
    tasks: &mut Vec<CompileTask>,
    work: &mut u32,
    work_max: u32,
) -> Result<(BodyPlan, Option<SubId>), CompileError> {
    let ms = mods_start as usize;
    let me = ms + (mods_len as usize);
    let body_base = body_span.start as usize;
    let body_len = body_span.len as usize;
    charge_work_bytes(work, body_len, work_max)?;
    let (kind, needs_extra_single) = classify_body(
        &buf.mods[ms..me],
        &buf.bytes[body_base..body_base + body_len],
    );
    let plan = match kind {
        StaticKind::Animate | StaticKind::Raw => BodyPlan::Raw,
        StaticKind::Literal => {
            buf.temp_unescaped.clear();
            let mut unescaped = std::mem::take(&mut buf.temp_unescaped);
            unescape_into(
                0,
                &buf.bytes[body_base..body_base + body_len],
                &mut unescaped,
            );
            let span = buf.push_bytes(&unescaped);
            buf.temp_unescaped = unescaped;
            BodyPlan::Literal(span?)
        }
        StaticKind::Single => BodyPlan::Single(buf.push_sub_slice(body_span, depth, tasks)?),
        StaticKind::ActiveLoop => {
            if let Some((normal, active)) =
                compile_pair_subs(body_span, depth, buf, tasks, work, work_max)?
            {
                BodyPlan::ActiveLoop { normal, active }
            } else {
                let sub = buf.push_sub_slice(body_span, depth, tasks)?;
                BodyPlan::ActiveLoop {
                    normal: sub,
                    active: sub,
                }
            }
        }
        StaticKind::Pair => BodyPlan::Pair(compile_pair_subs(
            body_span, depth, buf, tasks, work, work_max,
        )?),
        StaticKind::Parts => {
            let (start, len) = compile_parts_subs(body_span, 0, depth, buf, tasks, work, work_max)?;
            BodyPlan::Parts { start, len }
        }
        StaticKind::Conditional => {
            let (start, len) = compile_parts_subs(body_span, 1, depth, buf, tasks, work, work_max)?;
            BodyPlan::Conditional { start, len }
        }
    };
    let single_body = if needs_extra_single {
        Some(buf.push_sub_slice(body_span, depth, tasks)?)
    } else {
        None
    };
    Ok((plan, single_body))
}
