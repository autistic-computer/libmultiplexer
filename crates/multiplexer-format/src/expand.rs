use std::cmp::Ordering;

use multiplexer_text::colour::Colour;
use multiplexer_text::glob::{self, MatchError, PrimClass};

use crate::binary64::{ArithmeticOp, Binary64, expression_value_into};
use crate::colour::{force_rgb_into, to_sgr_into};
use crate::compile::{
    BodyPlan, DynMark, EmitTraceOps, ProgramSource, ProgramView, SubId, Template, compile_into,
};
use crate::display::{display_width, pad_into, trim_into};
use crate::fuzzy::fuzzy_into;
use crate::regex;
use crate::regex_syntax::has_character_info;
use crate::scalar::{
    PathSlice, basename_slice, dirname_slice, push_decimal_u32, quote_argument_into,
    quote_shell_into, quote_single_into, quote_style_into, strtonum, strtonum_checked, truth,
};
use crate::syntax::{ModName, c_string, strip_time_format_into};
use crate::time::{
    Calendar, TimePass, ctime_into, pretty_time_into, relative_time_into, signed_time_difference,
    strftime_into, time_pass_into,
};
use crate::types::{
    ByteSpan, CaseFold, CharacterInfo, ClientQuery, CompileError, EnvironmentScope, ExpandError,
    ExpandOutcome, ExpandReport, FORMAT_CYCLE_STEP_MAX, FORMAT_LOOP_LIMIT, FORMAT_MAX_PRECISION,
    FORMAT_MAX_REPEAT, FORMAT_MAX_REPEAT_BYTES, FORMAT_MAX_WIDTH, FORMAT_STEP_LIMIT,
    FORMAT_STRFTIME_CUSTOM_BYTES_MAX, Fix, Fixes, Flags, FormatJobOutcome, LOOKUP_VALUE_BYTES_MAX,
    LOOP_ENTRIES_MAX, Locals, Lookup, LookupMode, LoopKind, LoopRowSink, NEEDED_FACTS_MAX,
    NeededFact, OUTPUT_BYTES_MAX, ObjectKind, OptionScope, Order, OutsideReason, PaneFact,
    PaneSearchOutcome, Scratch, SortCriteria, SortDirection, TimeZone, Value, ValueBuf,
    push_local_pair,
};

/// Maximum trace lines [`expand_verbose`] can record in one expansion.
pub const TRACE_LINES_MAX: u32 = 65_536;
/// Maximum total bytes [`expand_verbose`] can record across all trace lines.
pub const TRACE_BYTES_MAX: u32 = OUTPUT_BYTES_MAX;
const TRACE_SPACES: &[u8; 10] = b"          ";

const _: () = assert!(TRACE_LINES_MAX > 0);
const _: () = assert!(TRACE_BYTES_MAX > 0);

struct VecTrace<'a> {
    lines: &'a mut Vec<Vec<u8>>,
    total_bytes: u32,
    suppressed: bool,
}

impl VecTrace<'_> {
    fn suppress(&mut self) {
        self.suppressed = true;
    }

    fn push_line(&mut self, loop_depth: u32, parts: &[&[u8]]) -> Result<(), ExpandError> {
        if self.suppressed {
            return Ok(());
        }
        if self.lines.len() >= TRACE_LINES_MAX as usize {
            return Err(ExpandError::OutputLimitExceeded {
                max: TRACE_LINES_MAX,
            });
        }
        let pad = (loop_depth as usize).min(TRACE_SPACES.len());
        let mut line_len = 1usize.checked_add(pad).ok_or(ExpandError::BufferOverflow)?;
        for part in parts {
            line_len = line_len
                .checked_add(part.len())
                .ok_or(ExpandError::BufferOverflow)?;
        }
        let line_len_u32 = u32::try_from(line_len).map_err(|_| ExpandError::BufferOverflow)?;
        let next_total =
            self.total_bytes
                .checked_add(line_len_u32)
                .ok_or(ExpandError::OutputLimitExceeded {
                    max: TRACE_BYTES_MAX,
                })?;
        if next_total > TRACE_BYTES_MAX {
            return Err(ExpandError::OutputLimitExceeded {
                max: TRACE_BYTES_MAX,
            });
        }
        let mut line = Vec::with_capacity(line_len);
        line.push(b'#');
        line.extend_from_slice(&TRACE_SPACES[..pad]);
        for part in parts {
            line.extend_from_slice(part);
        }
        self.lines.push(line);
        self.total_bytes = next_total;
        Ok(())
    }
}

struct TraceSlot<'a>(Option<VecTrace<'a>>);

impl TraceSlot<'_> {
    #[inline]
    fn enabled(&self) -> bool {
        self.0.is_some()
    }

    #[inline]
    fn push_line(&mut self, loop_depth: u32, parts: &[&[u8]]) -> Result<(), ExpandError> {
        if let Some(trace) = &mut self.0 {
            trace.push_line(loop_depth, parts)
        } else {
            Ok(())
        }
    }

    #[inline]
    fn suppress(&mut self) {
        if let Some(trace) = &mut self.0 {
            trace.suppress();
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct EvalModifier {
    pub(crate) name: ModName,
    pub(crate) args_start: u32,
    pub(crate) args_len: u32,
}

#[derive(Clone, Copy, Default)]
struct SwitchSet(u64);

impl SwitchSet {
    const TIME: u64 = 1 << 0;
    const PRETTY_TIME: u64 = 1 << 1;
    const RELATIVE_TIME: u64 = 1 << 2;
    const TIME_DIFF: u64 = 1 << 3;
    const QUOTE_SHELL: u64 = 1 << 4;
    const QUOTE_SINGLE: u64 = 1 << 5;
    const QUOTE_STYLE: u64 = 1 << 6;
    const QUOTE_ARG: u64 = 1 << 7;
    const NEGATE: u64 = 1 << 8;
    const DOUBLE_NEGATE: u64 = 1 << 9;
    const LITERAL: u64 = 1 << 10;
    const CHARACTER: u64 = 1 << 11;
    const ANIMATE: u64 = 1 << 12;
    const COLOUR: u64 = 1 << 13;
    const FOREGROUND: u64 = 1 << 14;
    const BACKGROUND: u64 = 1 << 15;
    const CAPABILITY: u64 = 1 << 16;
    const FEATURE: u64 = 1 << 17;
    const CLIENT_ENV: u64 = 1 << 18;
    const WINDOW_NAME: u64 = 1 << 19;
    const SESSION_NAME: u64 = 1 << 20;
    const PANE_SEARCH: u64 = 1 << 21;
    const REPEAT: u64 = 1 << 22;
    const SESSIONS: u64 = 1 << 23;
    const WINDOWS: u64 = 1 << 24;
    const PANES: u64 = 1 << 25;
    const CLIENTS: u64 = 1 << 26;
    const OPTIONS: u64 = 1 << 27;
    const ENVIRONMENT: u64 = 1 << 28;
    const BASENAME: u64 = 1 << 29;
    const DIRNAME: u64 = 1 << 30;
    const EXPAND: u64 = 1 << 31;
    const EXPAND_TIME: u64 = 1 << 32;
    const BYTE_LENGTH: u64 = 1 << 33;
    const DISPLAY_WIDTH: u64 = 1 << 34;
    const PANE_SEARCH_REGEX: u64 = 1 << 35;
    const PANE_SEARCH_IGNORE_CASE: u64 = 1 << 36;

    const fn has(self, bit: u64) -> bool {
        (self.0 & bit) != 0
    }

    fn set(&mut self, bit: u64) {
        self.0 |= bit;
    }

    fn clear(&mut self, bit: u64) {
        self.0 &= !bit;
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Settings {
    switches: SwitchSet,
    compare_op: Option<EvalModifier>,
    boolean_op: Option<bool>,
    expression: Option<EvalModifier>,
    mods_start: u32,
    mods_len: u32,
    limit: i32,
    marker: ByteSpan,
    padding: i32,
    cycle_step: u32,
    sort: SortCriteria,
    loop_flags: ByteSpan,
    custom_time: Option<ByteSpan>,
    custom_time_fixed: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            switches: SwitchSet::default(),
            compare_op: None,
            boolean_op: None,
            expression: None,
            mods_start: 0,
            mods_len: 0,
            limit: 0,
            marker: ByteSpan::EMPTY,
            padding: 0,
            cycle_step: 1,
            sort: SortCriteria::default(),
            loop_flags: ByteSpan::EMPTY,
            custom_time: None,
            custom_time_fixed: false,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Context<S> {
    src: ProgramSource,
    scope: S,
    locals_start: u32,
    locals_len: u32,
    flags: Flags,
    depth: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct ReplaceMarks {
    work_mark: u32,
    mod_args_mark: u32,
    mod_evals_mark: u32,
    repl_raw: ByteSpan,
    body_raw: ByteSpan,
}

#[derive(Clone, Copy)]
pub(crate) enum SingleBaseOp {
    Character,
    Colour { fg: bool, bg: bool },
    NameExists(ObjectKind),
    PaneSearch { regex: bool, ignore_case: bool },
    Negate { invert: bool },
    PassThrough,
}

#[derive(Clone, Copy)]
pub(crate) enum PairBaseOp {
    Repeat,
    Compare(EvalModifier),
    Arithmetic {
        op: ArithmeticOp,
        floating: bool,
        precision: usize,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum PostStage {
    AfterRescan,
    SubPattern {
        sub_idx: u32,
        value: ByteSpan,
    },
    SubWith {
        sub_idx: u32,
        value: ByteSpan,
        pattern: ByteSpan,
        fold: bool,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum Frame<S> {
    Scan {
        ctx: Context<S>,
        op_idx: u32,
        op_end: u32,
        out_start: u32,
        dyn_mark: Option<DynMark>,
    },
    EvalDiscarded {
        ctx: Context<S>,
        repl_id: u32,
        marks: ReplaceMarks,
        idx: u32,
        end: u32,
    },
    EvalModArgs {
        ctx: Context<S>,
        repl_id: u32,
        marks: ReplaceMarks,
        mod_idx: u32,
        mod_end: u32,
        arg_idx: u32,
        arg_end: u32,
        cur_args_start: u32,
    },
    BaseSingle {
        ctx: Context<S>,
        marks: ReplaceMarks,
        settings: Settings,
        op: SingleBaseOp,
    },
    BasePairLeft {
        ctx: Context<S>,
        marks: ReplaceMarks,
        settings: Settings,
        op: PairBaseOp,
        right_sub: SubId,
    },
    BasePairRight {
        ctx: Context<S>,
        marks: ReplaceMarks,
        settings: Settings,
        op: PairBaseOp,
        left_val: ByteSpan,
    },
    BaseBool {
        ctx: Context<S>,
        marks: ReplaceMarks,
        settings: Settings,
        conjunction: bool,
        part_idx: u32,
        part_end: u32,
    },
    BaseCondCondition {
        ctx: Context<S>,
        marks: ReplaceMarks,
        settings: Settings,
        part_idx: u32,
        part_end: u32,
        cond_raw: ByteSpan,
    },
    BaseCondBranch {
        ctx: Context<S>,
        marks: ReplaceMarks,
        settings: Settings,
    },
    BaseLoop {
        ctx: Context<S>,
        marks: ReplaceMarks,
        settings: Settings,
        kind: LoopKind,
        normal_sub: SubId,
        active_sub: SubId,
        rows_start: u32,
        rows_len: u32,
        user_opts_mark: u32,
        entries_mark: u32,
        local_bytes_mark: u32,
        saved_realloc_gen: u32,
        row_idx: u32,
        out_start: u32,
        row_locals_mark: u32,
        row_local_bytes_mark: u32,
    },
    Post {
        ctx: Context<S>,
        marks: ReplaceMarks,
        settings: Settings,
        stage: PostStage,
    },
    JobCmd {
        ctx: Context<S>,
        work_mark: u32,
        raw_cmd: ByteSpan,
    },
    JobOut {
        ctx: Context<S>,
        work_mark: u32,
    },
}

impl<S> Frame<S> {
    const fn depth(&self) -> u32 {
        match self {
            Self::Scan { ctx, .. }
            | Self::EvalDiscarded { ctx, .. }
            | Self::EvalModArgs { ctx, .. }
            | Self::BaseSingle { ctx, .. }
            | Self::BasePairLeft { ctx, .. }
            | Self::BasePairRight { ctx, .. }
            | Self::BaseBool { ctx, .. }
            | Self::BaseCondCondition { ctx, .. }
            | Self::BaseCondBranch { ctx, .. }
            | Self::BaseLoop { ctx, .. }
            | Self::Post { ctx, .. }
            | Self::JobCmd { ctx, .. }
            | Self::JobOut { ctx, .. } => ctx.depth,
        }
    }
}

#[derive(Clone, Copy)]
enum EvalOutcome {
    Value(ByteSpan),
    StopScan,
}

fn prog<'a, S>(
    src: ProgramSource,
    template: &'a Template,
    scratch: &'a Scratch<S>,
) -> ProgramView<'a> {
    match src {
        ProgramSource::Static => template.view(),
        ProgramSource::Dynamic => scratch.dyn_program.view(),
    }
}

fn raw_bytes<'a, S>(
    src: ProgramSource,
    template: &'a Template,
    scratch: &'a Scratch<S>,
    span: ByteSpan,
) -> &'a [u8] {
    match src {
        ProgramSource::Static => span.slice(template.view().bytes),
        ProgramSource::Dynamic => span.slice(&scratch.dyn_program.bytes),
    }
}

fn step_budget(steps: &mut u32) -> Result<(), ExpandError> {
    if *steps >= FORMAT_STEP_LIMIT {
        return Err(ExpandError::StepLimitExceeded {
            limit: FORMAT_STEP_LIMIT,
        });
    }
    *steps += 1;
    Ok(())
}

fn push_work(work_bytes: &mut Vec<u8>, data: &[u8]) -> Result<ByteSpan, ExpandError> {
    let start = u32::try_from(work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let len = u32::try_from(data.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let end = start.checked_add(len).ok_or(ExpandError::BufferOverflow)?;
    if end > OUTPUT_BYTES_MAX {
        return Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        });
    }
    work_bytes.extend_from_slice(data);
    Ok(ByteSpan { start, len })
}

fn push_work_byte(work_bytes: &mut Vec<u8>, byte: u8) -> Result<(), ExpandError> {
    let cur = u32::try_from(work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let end = cur.checked_add(1).ok_or(ExpandError::BufferOverflow)?;
    if end > OUTPUT_BYTES_MAX {
        return Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        });
    }
    work_bytes.push(byte);
    Ok(())
}

fn push_work_i64(work_bytes: &mut Vec<u8>, value: i64) -> Result<(), ExpandError> {
    let mut buf = [0u8; 21];
    let slice = format_i64_stack(value, &mut buf);
    push_work(work_bytes, slice).map(|_| ())
}

fn push_work_u64(work_bytes: &mut Vec<u8>, value: u64) -> Result<(), ExpandError> {
    let mut buf = [0u8; 20];
    let slice = format_u64_stack(value, &mut buf);
    push_work(work_bytes, slice).map(|_| ())
}

fn format_u64_stack(mut value: u64, buf: &mut [u8; 20]) -> &[u8] {
    if value == 0 {
        buf[19] = b'0';
        return &buf[19..];
    }
    let mut pos = 20usize;
    while value > 0 {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(value % 10).unwrap_or(0);
        value /= 10;
    }
    &buf[pos..]
}

fn format_i64_stack(value: i64, buf: &mut [u8; 21]) -> &[u8] {
    let mut mag = value.unsigned_abs();
    if mag == 0 {
        buf[20] = b'0';
        return &buf[20..];
    }
    let mut pos = 21usize;
    while mag > 0 {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(mag % 10).unwrap_or(0);
        mag /= 10;
    }
    if value < 0 {
        pos -= 1;
        buf[pos] = b'-';
    }
    &buf[pos..]
}

fn map_compile_error(err: CompileError) -> ExpandError {
    match err {
        CompileError::WorkLimitExceeded { max } => ExpandError::StepLimitExceeded { limit: max },
        other => ExpandError::CompileLimitExceeded(other),
    }
}

fn record_needed_fact(
    needed: &mut Vec<NeededFact>,
    fact: NeededFact,
    trace: &mut TraceSlot<'_>,
) -> bool {
    trace.suppress();
    if needed.contains(&fact) {
        return true;
    }
    if needed.len() >= NEEDED_FACTS_MAX as usize {
        return false;
    }
    needed.push(fact);
    true
}

fn loop_sort(name: ModName, flags: &[u8]) -> SortCriteria {
    let fallback = if name == ModName::Sessions {
        Order::Index
    } else {
        Order::Natural
    };
    let order = if name == ModName::Panes {
        if flags.contains(&b'i') {
            Order::Index
        } else if flags.contains(&b'z') {
            Order::ZIndex
        } else {
            Order::Creation
        }
    } else if flags.contains(&b'i') {
        fallback
    } else if flags.contains(&b'n') {
        Order::Name
    } else if flags.contains(&b't') {
        Order::Activity
    } else {
        fallback
    };
    let direction = if flags.contains(&b'r') {
        SortDirection::Descending
    } else {
        SortDirection::Ascending
    };
    SortCriteria { order, direction }
}

fn option_scope(flags: &[u8]) -> Option<OptionScope> {
    let global = flags.contains(&b'g');
    if flags.contains(&b'v') {
        Some(OptionScope::Server)
    } else if flags.contains(&b'w') {
        Some(if global {
            OptionScope::GlobalWindow
        } else {
            OptionScope::Window
        })
    } else if flags.is_empty() || flags.contains(&b's') {
        Some(if global {
            OptionScope::GlobalSession
        } else {
            OptionScope::Session
        })
    } else if flags.contains(&b'p') {
        if global {
            None
        } else {
            Some(OptionScope::Pane)
        }
    } else if global {
        Some(OptionScope::GlobalSession)
    } else {
        None
    }
}

fn environment_scope(flags: &[u8]) -> Option<EnvironmentScope> {
    match flags {
        b"" | b"s" => Some(EnvironmentScope::Session),
        b"g" => Some(EnvironmentScope::Global),
        b"c" => Some(EnvironmentScope::Client),
        _ => None,
    }
}

fn collect_settings<S>(
    mods_start: u32,
    mods_len: u32,
    loop_depth: u32,
    scratch: &mut Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<Settings, ExpandError> {
    let mut set = Settings {
        mods_start,
        mods_len,
        ..Settings::default()
    };
    let start = mods_start as usize;
    let end = start + (mods_len as usize);
    for idx in start..end {
        let modifier = scratch.mod_evals[idx];
        if trace.enabled() {
            let mod_idx = u32::try_from(idx - start).map_err(|_| ExpandError::BufferOverflow)?;
            let mut mod_num = [0u8; 12];
            let mod_num_slice = format_u32_stack(mod_idx, &mut mod_num);
            trace.push_line(
                loop_depth,
                &[
                    b"modifier ",
                    mod_num_slice,
                    b" is ",
                    modifier.name.as_bytes(),
                ],
            )?;
            for arg_i in 0..modifier.args_len {
                let mut arg_num = [0u8; 12];
                let arg_num_slice = format_u32_stack(arg_i, &mut arg_num);
                let arg_span = scratch.mod_args[(modifier.args_start + arg_i) as usize];
                trace.push_line(
                    loop_depth,
                    &[
                        b"modifier ",
                        mod_num_slice,
                        b" argument ",
                        arg_num_slice,
                        b": ",
                        arg_span.slice(&scratch.work_bytes),
                    ],
                )?;
            }
        }
        apply_setting_modifier(&mut set, modifier, scratch)?;
    }
    Ok(set)
}

fn apply_setting_modifier<S>(
    set: &mut Settings,
    modifier: EvalModifier,
    scratch: &mut Scratch<S>,
) -> Result<(), ExpandError> {
    let a_start = modifier.args_start as usize;
    let a_len = modifier.args_len as usize;
    let first_span = if a_len > 0 {
        scratch.mod_args[a_start]
    } else {
        ByteSpan::EMPTY
    };
    let second_span = if a_len > 1 {
        Some(scratch.mod_args[a_start + 1])
    } else {
        None
    };
    match modifier.name {
        ModName::Match
        | ModName::Lt
        | ModName::Gt
        | ModName::Eq
        | ModName::Ne
        | ModName::Le
        | ModName::Ge => set.compare_op = Some(modifier),
        ModName::Or => set.boolean_op = Some(false),
        ModName::And => set.boolean_op = Some(true),
        ModName::DoubleNegate => set.switches.set(SwitchSet::DOUBLE_NEGATE),
        ModName::Expression => {
            if (1..=3).contains(&a_len) {
                set.expression = Some(modifier);
            }
        }
        ModName::Substitute => {}
        ModName::Trim | ModName::Pad | ModName::Animate => {
            apply_numeric_modifier(
                set,
                modifier.name,
                a_len,
                first_span,
                second_span,
                &scratch.work_bytes,
            );
        }
        ModName::Time => {
            collect_time_modifier(set, a_len, first_span, second_span, scratch)?;
        }
        ModName::Colour
        | ModName::ClientInfo
        | ModName::Quote
        | ModName::NameExists
        | ModName::PaneSearch => {
            apply_flag_modifier(
                set,
                modifier.name,
                a_len,
                first_span.slice(&scratch.work_bytes),
            );
        }
        ModName::Sessions
        | ModName::Windows
        | ModName::Panes
        | ModName::Clients
        | ModName::Options
        | ModName::Environment => {
            apply_loop_modifier(set, modifier.name, a_len, first_span, &scratch.work_bytes);
        }
        _ => apply_simple_switch(set, modifier.name),
    }
    Ok(())
}

fn apply_numeric_modifier(
    set: &mut Settings,
    name: ModName,
    a_len: usize,
    first_span: ByteSpan,
    second_span: Option<ByteSpan>,
    work_bytes: &[u8],
) {
    match name {
        ModName::Trim if a_len > 0 => {
            let lim = strtonum(
                first_span.slice(work_bytes),
                i64::from(-FORMAT_MAX_WIDTH),
                i64::from(FORMAT_MAX_WIDTH),
            )
            .unwrap_or(0);
            set.limit = i32::try_from(lim).unwrap_or(0);
            if let Some(m) = second_span {
                set.marker = m;
            }
        }
        ModName::Pad if a_len > 0 => {
            let pad = strtonum(
                first_span.slice(work_bytes),
                i64::from(-FORMAT_MAX_WIDTH),
                i64::from(FORMAT_MAX_WIDTH),
            )
            .unwrap_or(0);
            set.padding = i32::try_from(pad).unwrap_or(0);
        }
        ModName::Animate => {
            set.switches.set(SwitchSet::ANIMATE);
            if a_len > 0 {
                let step = strtonum(
                    first_span.slice(work_bytes),
                    1,
                    i64::from(FORMAT_CYCLE_STEP_MAX),
                )
                .unwrap_or(1);
                set.cycle_step = u32::try_from(step).unwrap_or(1);
            }
        }
        _ => {}
    }
}

fn apply_flag_modifier(set: &mut Settings, name: ModName, a_len: usize, flags: &[u8]) {
    match name {
        ModName::Colour => {
            set.switches.set(SwitchSet::COLOUR);
            if flags.contains(&b'f') {
                set.switches.set(SwitchSet::FOREGROUND);
            }
            if flags.contains(&b'b') {
                set.switches.set(SwitchSet::BACKGROUND);
            }
        }
        ModName::ClientInfo => {
            if flags.contains(&b'c') {
                set.switches.set(SwitchSet::CAPABILITY);
            }
            if flags.contains(&b'f') {
                set.switches.set(SwitchSet::FEATURE);
            }
            if flags.contains(&b'e') {
                set.switches.set(SwitchSet::CLIENT_ENV);
            }
        }
        ModName::Quote => {
            if a_len == 0 {
                set.switches.set(SwitchSet::QUOTE_SHELL);
            } else if flags.contains(&b's') {
                set.switches.set(SwitchSet::QUOTE_SINGLE);
            } else if flags.contains(&b'e') || flags.contains(&b'h') {
                set.switches.set(SwitchSet::QUOTE_STYLE);
            } else if flags.contains(&b'a') {
                set.switches.set(SwitchSet::QUOTE_ARG);
            }
        }
        ModName::NameExists => {
            if a_len == 0 || flags.contains(&b'w') {
                set.switches.set(SwitchSet::WINDOW_NAME);
            } else if flags.contains(&b's') {
                set.switches.set(SwitchSet::SESSION_NAME);
            }
        }
        ModName::PaneSearch => {
            set.switches.set(SwitchSet::PANE_SEARCH);
            set.switches.clear(SwitchSet::PANE_SEARCH_REGEX);
            set.switches.clear(SwitchSet::PANE_SEARCH_IGNORE_CASE);
            if a_len > 0 {
                if flags.contains(&b'r') {
                    set.switches.set(SwitchSet::PANE_SEARCH_REGEX);
                }
                if flags.contains(&b'i') {
                    set.switches.set(SwitchSet::PANE_SEARCH_IGNORE_CASE);
                }
            }
        }
        _ => {}
    }
}

fn apply_loop_modifier(
    set: &mut Settings,
    name: ModName,
    a_len: usize,
    first_span: ByteSpan,
    work_bytes: &[u8],
) {
    match name {
        ModName::Sessions => {
            set.switches.set(SwitchSet::SESSIONS);
            set.sort = loop_sort(ModName::Sessions, first_span.slice(work_bytes));
        }
        ModName::Windows => {
            set.switches.set(SwitchSet::WINDOWS);
            set.sort = loop_sort(ModName::Windows, first_span.slice(work_bytes));
        }
        ModName::Panes => {
            set.switches.set(SwitchSet::PANES);
            set.sort = loop_sort(ModName::Panes, first_span.slice(work_bytes));
        }
        ModName::Clients => {
            set.switches.set(SwitchSet::CLIENTS);
            set.sort = loop_sort(ModName::Clients, first_span.slice(work_bytes));
        }
        ModName::Options | ModName::Environment => {
            set.switches.set(if name == ModName::Options {
                SwitchSet::OPTIONS
            } else {
                SwitchSet::ENVIRONMENT
            });
            if a_len == 1 {
                set.loop_flags = first_span;
            }
        }
        _ => {}
    }
}

fn apply_simple_switch(set: &mut Settings, name: ModName) {
    match name {
        ModName::Negate => set.switches.set(SwitchSet::NEGATE),
        ModName::Expand => set.switches.set(SwitchSet::EXPAND),
        ModName::Repeat => set.switches.set(SwitchSet::REPEAT),
        ModName::ExpandTime => set.switches.set(SwitchSet::EXPAND_TIME),
        ModName::Character => set.switches.set(SwitchSet::CHARACTER),
        ModName::Basename => set.switches.set(SwitchSet::BASENAME),
        ModName::Dirname => set.switches.set(SwitchSet::DIRNAME),
        ModName::Literal => set.switches.set(SwitchSet::LITERAL),
        ModName::ByteLength => set.switches.set(SwitchSet::BYTE_LENGTH),
        ModName::DisplayWidth => set.switches.set(SwitchSet::DISPLAY_WIDTH),
        _ => {}
    }
}

fn collect_time_modifier<S>(
    set: &mut Settings,
    a_len: usize,
    first_span: ByteSpan,
    second_span: Option<ByteSpan>,
    scratch: &mut Scratch<S>,
) -> Result<(), ExpandError> {
    set.switches.set(SwitchSet::TIME);
    let flags = first_span.slice(&scratch.work_bytes);
    if flags.contains(&b'p') {
        set.switches.set(SwitchSet::PRETTY_TIME);
    } else if flags.contains(&b'r') {
        set.switches.set(SwitchSet::RELATIVE_TIME);
    } else if flags.contains(&b'd') {
        set.switches.set(SwitchSet::TIME_DIFF);
    } else if flags.contains(&b'f')
        && a_len >= 2
        && let Some(pat_span) = second_span
    {
        let start =
            u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
        let pat_start = pat_span.start as usize;
        let pat_end = pat_start + (pat_span.len as usize);
        let mut raw_copy = std::mem::take(&mut scratch.dyn_program.bytes);
        let copy_mark = raw_copy.len();
        raw_copy.extend_from_slice(c_string(&scratch.work_bytes[pat_start..pat_end]));
        let fixed = strip_time_format_into(&raw_copy[copy_mark..], &mut scratch.work_bytes);
        raw_copy.truncate(copy_mark);
        scratch.dyn_program.bytes = raw_copy;
        let end =
            u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
        if end > OUTPUT_BYTES_MAX {
            return Err(ExpandError::OutputLimitExceeded {
                max: OUTPUT_BYTES_MAX,
            });
        }
        let len = end.checked_sub(start).ok_or(ExpandError::BufferOverflow)?;
        set.custom_time = Some(ByteSpan { start, len });
        set.custom_time_fixed = fixed;
    }
    Ok(())
}

fn render_custom_time(
    zone: TimeZone<'_>,
    seconds: i64,
    local_seconds: i128,
    set: Settings,
    custom_span: ByteSpan,
    out_start: u32,
    work_bytes: &mut Vec<u8>,
    temp_bytes: &mut Vec<u8>,
    fixes: &mut Fixes,
) -> Result<Option<ByteSpan>, ExpandError> {
    if !Calendar::from_seconds(local_seconds).is_valid() {
        return Ok(None);
    }
    if set.custom_time_fixed {
        fixes.record(Fix::StripDropsTrailingHash);
    }
    let pat_start = custom_span.start as usize;
    let pat_end = pat_start + (custom_span.len as usize);
    temp_bytes.clear();
    temp_bytes.extend_from_slice(&work_bytes[pat_start..pat_end]);
    let complete = strftime_into(
        zone,
        seconds,
        FORMAT_STRFTIME_CUSTOM_BYTES_MAX as usize,
        temp_bytes,
        work_bytes,
    );
    if !complete {
        work_bytes.truncate(out_start as usize);
        return Err(ExpandError::Outside(OutsideReason::UnspecifiedTimeRender));
    }
    finish_span(out_start, work_bytes).map(Some)
}

fn time_value_seconds(value: Value<'_>, lookup_bytes: &[u8]) -> Option<i64> {
    match value {
        Value::Missing | Value::Outside(_) | Value::NeedFact(_) | Value::Time(0) => None,
        Value::Text(bytes) => strtonum(c_string(bytes), 0, i64::MAX).filter(|&v| v != 0),
        Value::Buffered => strtonum(c_string(lookup_bytes), 0, i64::MAX).filter(|&v| v != 0),
        Value::Signed(v) => (v > 0).then_some(v),
        Value::Unsigned(v) => i64::try_from(v).ok().filter(|&n| n > 0),
        Value::Time(secs) => Some(secs),
    }
}

fn lookup_time<L: Lookup>(
    lookup: &L,
    set: Settings,
    value: Value<'_>,
    lookup_bytes: &[u8],
    work_bytes: &mut Vec<u8>,
    temp_bytes: &mut Vec<u8>,
    fixes: &mut Fixes,
) -> Result<Option<ByteSpan>, ExpandError> {
    let Some(seconds) = time_value_seconds(value, lookup_bytes) else {
        return Ok(None);
    };
    let now = lookup.now_seconds();
    let age = signed_time_difference(now, seconds);
    let out_start = u32::try_from(work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    if set.switches.has(SwitchSet::RELATIVE_TIME) {
        if seconds > now {
            return Ok(None);
        }
        relative_time_into(age, work_bytes);
        return finish_span(out_start, work_bytes).map(Some);
    }
    if set.switches.has(SwitchSet::TIME_DIFF) {
        push_work_i64(work_bytes, age)?;
        return finish_span(out_start, work_bytes).map(Some);
    }
    let zone = match lookup.time_zone() {
        Some(z) => z,
        None => match value {
            Value::Text(_) | Value::Buffered | Value::Signed(_) | Value::Unsigned(_)
                if lookup.utc_timestamps() && !set.switches.has(SwitchSet::PRETTY_TIME) =>
            {
                TimeZone::UTC
            }
            _ => return Err(ExpandError::Outside(OutsideReason::Strftime)),
        },
    };
    let local_seconds = i128::from(seconds) + i128::from(zone.offset_seconds);
    if set.switches.has(SwitchSet::PRETTY_TIME) {
        let local_now = i128::from(now) + i128::from(zone.offset_seconds);
        pretty_time_into(local_now, local_seconds, work_bytes);
        return finish_span(out_start, work_bytes).map(Some);
    }
    if let Some(custom_span) = set.custom_time {
        return render_custom_time(
            zone,
            seconds,
            local_seconds,
            set,
            custom_span,
            out_start,
            work_bytes,
            temp_bytes,
            fixes,
        );
    }
    if ctime_into(local_seconds, work_bytes) {
        finish_span(out_start, work_bytes).map(Some)
    } else {
        Ok(None)
    }
}

fn finish_span(start: u32, buf: &[u8]) -> Result<ByteSpan, ExpandError> {
    let end = u32::try_from(buf.len()).map_err(|_| ExpandError::BufferOverflow)?;
    if end > OUTPUT_BYTES_MAX {
        return Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        });
    }
    let len = end.checked_sub(start).ok_or(ExpandError::BufferOverflow)?;
    Ok(ByteSpan { start, len })
}

fn apply_value_transforms(
    set: Settings,
    mut span: ByteSpan,
    work_bytes: &mut Vec<u8>,
    temp_bytes: &mut Vec<u8>,
) -> Result<ByteSpan, ExpandError> {
    if set.switches.has(SwitchSet::BASENAME) {
        let s = span.start as usize;
        let e = s + (span.len as usize);
        span = push_path_slice(basename_slice(&work_bytes[s..e]), s, work_bytes)?;
    }
    if set.switches.has(SwitchSet::DIRNAME) {
        let s = span.start as usize;
        let e = s + (span.len as usize);
        span = push_path_slice(dirname_slice(&work_bytes[s..e]), s, work_bytes)?;
    }
    apply_quote_transforms(set, span, work_bytes, temp_bytes)
}

fn lookup_value<L: Lookup>(
    lookup: &L,
    scope: L::Scope,
    locals_start: u32,
    locals_len: u32,
    set: Settings,
    name: &[u8],
    scratch: &mut Scratch<L::Scope>,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<ByteSpan>, ExpandError> {
    let is_time = set.switches.has(SwitchSet::TIME);
    let mode = if is_time {
        LookupMode::WithoutEnvironment
    } else {
        LookupMode::Ordinary
    };
    scratch.lookup_bytes.clear();
    let mut overflow = false;
    let ls = locals_start as usize;
    let le = ls + (locals_len as usize);
    let locals = Locals::new(&scratch.locals[ls..le], &scratch.local_bytes);
    let val = {
        let mut out = ValueBuf::new(
            &mut scratch.lookup_bytes,
            LOOKUP_VALUE_BYTES_MAX,
            &mut overflow,
        );
        lookup.lookup(scope, mode, &locals, name, &mut out)
    };
    if overflow {
        return Err(ExpandError::OutputLimitExceeded {
            max: LOOKUP_VALUE_BYTES_MAX,
        });
    }
    match val {
        Value::Outside(reason) => return Err(ExpandError::Outside(reason)),
        Value::NeedFact(fact) => {
            if !record_needed_fact(&mut scratch.needed_facts, fact, trace) {
                scratch.facts_full = true;
            }
            return Ok(Some(ByteSpan::EMPTY));
        }
        _ => {}
    }
    if is_time {
        return lookup_time(
            lookup,
            set,
            val,
            &scratch.lookup_bytes,
            &mut scratch.work_bytes,
            &mut scratch.temp_bytes,
            fixes,
        );
    }
    let out_start =
        u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    match val {
        Value::Missing | Value::Time(0) | Value::Outside(_) | Value::NeedFact(_) => {
            return Ok(None);
        }
        Value::Text(bytes) => {
            push_work(&mut scratch.work_bytes, c_string(bytes))?;
        }
        Value::Buffered => {
            push_work(&mut scratch.work_bytes, c_string(&scratch.lookup_bytes))?;
        }
        Value::Signed(n) => {
            push_work_i64(&mut scratch.work_bytes, n)?;
        }
        Value::Unsigned(n) => {
            push_work_u64(&mut scratch.work_bytes, n)?;
        }
        Value::Time(secs) => {
            push_work_i64(&mut scratch.work_bytes, secs)?;
        }
    }
    let span = finish_span(out_start, &scratch.work_bytes)?;
    apply_value_transforms(set, span, &mut scratch.work_bytes, &mut scratch.temp_bytes).map(Some)
}

fn push_path_slice(
    slice: PathSlice,
    base: usize,
    work_bytes: &mut Vec<u8>,
) -> Result<ByteSpan, ExpandError> {
    let next_start = u32::try_from(work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let add_len = match slice {
        PathSlice::Dot | PathSlice::Slash => 1u32,
        PathSlice::DoubleSlash => 2u32,
        PathSlice::Sub { start, end } => {
            let diff = end.checked_sub(start).ok_or(ExpandError::BufferOverflow)?;
            u32::try_from(diff).map_err(|_| ExpandError::BufferOverflow)?
        }
    };
    let final_end = next_start
        .checked_add(add_len)
        .ok_or(ExpandError::BufferOverflow)?;
    if final_end > OUTPUT_BYTES_MAX {
        return Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        });
    }
    match slice {
        PathSlice::Dot => work_bytes.push(b'.'),
        PathSlice::Slash => work_bytes.push(b'/'),
        PathSlice::DoubleSlash => work_bytes.extend_from_slice(b"//"),
        PathSlice::Sub { start, end } => {
            work_bytes.extend_from_within(base + start..base + end);
        }
    }
    Ok(ByteSpan {
        start: next_start,
        len: add_len,
    })
}

fn apply_quote_transforms(
    set: Settings,
    mut span: ByteSpan,
    work_bytes: &mut Vec<u8>,
    temp_bytes: &mut Vec<u8>,
) -> Result<ByteSpan, ExpandError> {
    let apply = |span: ByteSpan,
                 work_bytes: &mut Vec<u8>,
                 temp_bytes: &mut Vec<u8>,
                 func: fn(&[u8], &mut Vec<u8>)|
     -> Result<ByteSpan, ExpandError> {
        let next_start =
            u32::try_from(work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
        let s = span.start as usize;
        let e = s + (span.len as usize);
        temp_bytes.clear();
        temp_bytes.extend_from_slice(&work_bytes[s..e]);
        func(temp_bytes, work_bytes);
        finish_span(next_start, work_bytes)
    };
    if set.switches.has(SwitchSet::QUOTE_SHELL) {
        span = apply(span, work_bytes, temp_bytes, quote_shell_into)?;
    }
    if set.switches.has(SwitchSet::QUOTE_SINGLE) {
        span = apply(span, work_bytes, temp_bytes, quote_single_into)?;
    }
    if set.switches.has(SwitchSet::QUOTE_STYLE) {
        span = apply(span, work_bytes, temp_bytes, quote_style_into)?;
    }
    if set.switches.has(SwitchSet::QUOTE_ARG) {
        span = apply(span, work_bytes, temp_bytes, quote_argument_into)?;
    }
    Ok(span)
}

fn has_glob_class(pattern: &[u8]) -> bool {
    pattern.windows(2).any(|pair| pair == b"[:")
}

fn glob_match<L: Lookup>(
    lookup: &L,
    fold: bool,
    pattern: &[u8],
    text: &[u8],
) -> Result<bool, OutsideReason> {
    let case_fold = if fold {
        CaseFold::Insensitive
    } else {
        CaseFold::Sensitive
    };
    if let Some(hit) = lookup.glob(case_fold, pattern, text) {
        return Ok(hit);
    }
    if fold {
        if has_character_info(lookup, pattern) && has_character_info(lookup, text) {
            glob::matches_fold_with(pattern, text, |cp| {
                lookup.character_info(cp).map(CharacterInfo::to_text_info)
            })
            .map_err(|MatchError::StepLimit { .. }| OutsideReason::GlobWork)
        } else {
            Err(OutsideReason::GlobLocale)
        }
    } else if has_glob_class(pattern) && !has_character_info(lookup, text) {
        Err(OutsideReason::GlobLocale)
    } else {
        glob::matches_with(pattern, text, |prim, cp| {
            let mask = match prim {
                PrimClass::Alpha => CharacterInfo::ALPHA,
                PrimClass::Lower => CharacterInfo::LOWER,
                PrimClass::Upper => CharacterInfo::UPPER,
                PrimClass::Punct => CharacterInfo::PUNCT,
                PrimClass::Combining => CharacterInfo::COMBINING,
            };
            lookup
                .character_info(cp)
                .is_some_and(|info| (info.classes & mask) != 0)
        })
        .map_err(|MatchError::StepLimit { .. }| OutsideReason::GlobWork)
    }
}

fn trace_loop_limit(depth: u32, trace: &mut TraceSlot<'_>) -> Result<(), ExpandError> {
    if trace.enabled() {
        let mut num = [0u8; 12];
        trace.push_line(
            depth,
            &[
                b"reached loop limit (",
                format_u32_stack(FORMAT_LOOP_LIMIT, &mut num),
                b")",
            ],
        )?;
    }
    Ok(())
}

fn trace_step_limit(depth: u32, limit: u32, trace: &mut TraceSlot<'_>) {
    if trace.enabled() {
        let mut num = [0u8; 12];
        let _ = trace
            .push_line(
                depth,
                &[
                    b"reached step limit (",
                    format_u32_stack(limit, &mut num),
                    b")",
                ],
            )
            .ok();
    }
}

fn compile_and_enter_work<S>(
    template: &Template,
    ctx: Context<S>,
    work_mark: usize,
    dyn_mark: DynMark,
    scratch: &mut Scratch<S>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let emit_trace = if trace.enabled() {
        EmitTraceOps::Yes
    } else {
        EmitTraceOps::No
    };
    let dyn_sub = compile_into(
        &scratch.work_bytes[work_mark..],
        &mut scratch.dyn_program,
        &mut scratch.compile_tasks,
        steps,
        FORMAT_STEP_LIMIT,
        emit_trace,
    )
    .map_err(map_compile_error)?;
    scratch.work_bytes.truncate(work_mark);
    enter_compiled_sub(
        template,
        Context {
            src: ProgramSource::Dynamic,
            ..ctx
        },
        dyn_sub,
        Some(dyn_mark),
        scratch,
        trace,
    )
}

fn enter_sub<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    sub_id: SubId,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    step_budget(steps)?;
    let sub = prog(ctx.src, template, scratch).subs[sub_id.0 as usize];
    if sub.raw.len == 0 {
        return Ok(Some(EvalOutcome::Value(ByteSpan::EMPTY)));
    }
    if ctx.depth >= FORMAT_LOOP_LIMIT {
        trace_loop_limit(ctx.depth, trace)?;
        return Ok(Some(EvalOutcome::Value(ByteSpan::EMPTY)));
    }
    let loop_depth = ctx.depth + 1;
    if trace.enabled() {
        trace.push_line(
            loop_depth,
            &[
                b"expanding format: ",
                raw_bytes(ctx.src, template, scratch, sub.raw),
            ],
        )?;
    }
    if ctx.flags.time && sub.has_percent {
        let raw_start = sub.raw.start as usize;
        let raw_end = raw_start + (sub.raw.len as usize);
        let work_mark = scratch.work_bytes.len();
        let passed = match ctx.src {
            ProgramSource::Static => {
                let raw = &template.view().bytes[raw_start..raw_end];
                time_pass_into(lookup, ctx.flags, raw, &mut scratch.work_bytes)
                    .map_err(ExpandError::Outside)?
            }
            ProgramSource::Dynamic => {
                let raw = &scratch.dyn_program.bytes[raw_start..raw_end];
                time_pass_into(lookup, ctx.flags, raw, &mut scratch.work_bytes)
                    .map_err(ExpandError::Outside)?
            }
        };
        if passed == TimePass::TooLong {
            if trace.enabled() {
                trace.push_line(loop_depth, &[b"format is too long"])?;
            }
            return Ok(Some(EvalOutcome::Value(ByteSpan::EMPTY)));
        }
        if passed == TimePass::Expanded {
            if trace.enabled() {
                let expanded = &scratch.work_bytes[work_mark..];
                let raw = raw_bytes(ctx.src, template, scratch, sub.raw);
                if expanded != raw {
                    trace.push_line(loop_depth, &[b"after time expanded: ", expanded])?;
                }
            }
            let dyn_mark = scratch.dyn_program.mark();
            return compile_and_enter_work(
                template, ctx, work_mark, dyn_mark, scratch, steps, trace,
            );
        }
    }
    enter_compiled_sub(template, ctx, sub_id, None, scratch, trace)
}

fn enter_dynamic_time<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    in_start: usize,
    clean_len: usize,
    dyn_mark: DynMark,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let temp_start = scratch.work_bytes.len();
    let mut tmp_in = std::mem::take(&mut scratch.dyn_program.bytes);
    let saved = tmp_in.len();
    tmp_in.extend_from_slice(&scratch.work_bytes[in_start..in_start + clean_len]);
    let res = time_pass_into(lookup, ctx.flags, &tmp_in[saved..], &mut scratch.work_bytes);
    tmp_in.truncate(saved);
    scratch.dyn_program.bytes = tmp_in;
    let passed = res.map_err(ExpandError::Outside)?;
    if passed == TimePass::TooLong {
        scratch.work_bytes.truncate(temp_start);
        scratch.dyn_program.truncate(dyn_mark);
        if trace.enabled() {
            trace.push_line(ctx.depth + 1, &[b"format is too long"])?;
        }
        return Ok(Some(EvalOutcome::Value(ByteSpan::EMPTY)));
    }
    if trace.enabled() {
        let expanded = &scratch.work_bytes[temp_start..];
        if expanded != &scratch.work_bytes[in_start..in_start + clean_len] {
            trace.push_line(ctx.depth + 1, &[b"after time expanded: ", expanded])?;
        }
    }
    compile_and_enter_work(template, ctx, temp_start, dyn_mark, scratch, steps, trace)
}

fn enter_dynamic<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    input_span: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    step_budget(steps)?;
    let in_start = input_span.start as usize;
    let in_end = in_start + (input_span.len as usize);
    let clean_len = c_string(&scratch.work_bytes[in_start..in_end]).len();
    if clean_len == 0 {
        return Ok(Some(EvalOutcome::Value(ByteSpan::EMPTY)));
    }
    if ctx.depth >= FORMAT_LOOP_LIMIT {
        trace_loop_limit(ctx.depth, trace)?;
        return Ok(Some(EvalOutcome::Value(ByteSpan::EMPTY)));
    }
    if trace.enabled() {
        trace.push_line(
            ctx.depth + 1,
            &[
                b"expanding format: ",
                &scratch.work_bytes[in_start..in_start + clean_len],
            ],
        )?;
    }
    let dyn_mark = scratch.dyn_program.mark();
    if ctx.flags.time && scratch.work_bytes[in_start..in_start + clean_len].contains(&b'%') {
        return enter_dynamic_time(
            lookup, template, ctx, in_start, clean_len, dyn_mark, scratch, steps, trace,
        );
    }
    let emit_trace = if trace.enabled() {
        EmitTraceOps::Yes
    } else {
        EmitTraceOps::No
    };
    let dyn_sub = compile_into(
        &scratch.work_bytes[in_start..in_start + clean_len],
        &mut scratch.dyn_program,
        &mut scratch.compile_tasks,
        steps,
        FORMAT_STEP_LIMIT,
        emit_trace,
    )
    .map_err(map_compile_error)?;
    enter_compiled_sub(
        template,
        Context {
            src: ProgramSource::Dynamic,
            ..ctx
        },
        dyn_sub,
        Some(dyn_mark),
        scratch,
        trace,
    )
}

fn enter_compiled_sub<S>(
    template: &Template,
    ctx: Context<S>,
    sub_id: SubId,
    dyn_mark: Option<DynMark>,
    scratch: &mut Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let sub = prog(ctx.src, template, scratch).subs[sub_id.0 as usize];
    if sub.is_pure_literal {
        let start = sub.raw.start as usize;
        let end = start + (sub.raw.len as usize);
        let span = match ctx.src {
            ProgramSource::Static => {
                push_work(&mut scratch.work_bytes, &template.view().bytes[start..end])?
            }
            ProgramSource::Dynamic => {
                let out_start = u32::try_from(scratch.work_bytes.len())
                    .map_err(|_| ExpandError::BufferOverflow)?;
                let len = sub.raw.len;
                let final_end = out_start
                    .checked_add(len)
                    .ok_or(ExpandError::BufferOverflow)?;
                if final_end > OUTPUT_BYTES_MAX {
                    return Err(ExpandError::OutputLimitExceeded {
                        max: OUTPUT_BYTES_MAX,
                    });
                }
                scratch
                    .work_bytes
                    .extend_from_slice(&scratch.dyn_program.bytes[start..end]);
                ByteSpan {
                    start: out_start,
                    len,
                }
            }
        };
        if let Some(mark) = dyn_mark {
            scratch.dyn_program.truncate(mark);
        }
        if trace.enabled() {
            trace.push_line(
                ctx.depth + 1,
                &[b"result is: ", span.slice(&scratch.work_bytes)],
            )?;
        }
        return Ok(Some(EvalOutcome::Value(span)));
    }
    let out_start =
        u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    scratch.frames.push(Frame::Scan {
        ctx,
        op_idx: sub.ops_start,
        op_end: sub.ops_start + sub.ops_len,
        out_start,
        dyn_mark,
    });
    Ok(None)
}

fn start_replacement<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    repl_id: u32,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    step_budget(steps)?;
    let repl = prog(ctx.src, template, scratch).replacements[repl_id as usize];
    let marks = ReplaceMarks {
        work_mark: u32::try_from(scratch.work_bytes.len())
            .map_err(|_| ExpandError::BufferOverflow)?,
        mod_args_mark: u32::try_from(scratch.mod_args.len())
            .map_err(|_| ExpandError::BufferOverflow)?,
        mod_evals_mark: u32::try_from(scratch.mod_evals.len())
            .map_err(|_| ExpandError::BufferOverflow)?,
        repl_raw: repl.raw,
        body_raw: repl.body_raw,
    };
    if repl.discarded_len > 0 {
        let first_sub = prog(ctx.src, template, scratch).sub_lists[repl.discarded_start as usize];
        scratch.frames.push(Frame::EvalDiscarded {
            ctx,
            repl_id,
            marks,
            idx: repl.discarded_start + 1,
            end: repl.discarded_start + repl.discarded_len,
        });
        return enter_sub(
            lookup,
            template,
            Context {
                depth: ctx.depth + 1,
                ..ctx
            },
            first_sub,
            scratch,
            steps,
            trace,
        );
    }
    if repl.mods_len > 0 {
        return advance_mod_args(
            lookup,
            template,
            ctx,
            repl_id,
            marks,
            repl.mods_start,
            repl.mods_start + repl.mods_len,
            0,
            0,
            marks.mod_args_mark,
            false,
            scratch,
            steps,
            fixes,
            trace,
        );
    }
    start_replacement_base(
        lookup,
        template,
        ctx,
        repl_id,
        marks,
        Settings::default(),
        scratch,
        steps,
        fixes,
        trace,
    )
}

fn advance_mod_args<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    repl_id: u32,
    marks: ReplaceMarks,
    mut mod_idx: u32,
    mod_end: u32,
    mut arg_idx: u32,
    mut arg_end: u32,
    mut cur_args_start: u32,
    mut in_mod: bool,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    loop {
        if in_mod {
            if arg_idx < arg_end {
                let sub_id = prog(ctx.src, template, scratch).sub_lists[arg_idx as usize];
                scratch.frames.push(Frame::EvalModArgs {
                    ctx,
                    repl_id,
                    marks,
                    mod_idx,
                    mod_end,
                    arg_idx: arg_idx + 1,
                    arg_end,
                    cur_args_start,
                });
                return enter_sub(
                    lookup,
                    template,
                    Context {
                        depth: ctx.depth + 1,
                        ..ctx
                    },
                    sub_id,
                    scratch,
                    steps,
                    trace,
                );
            }
            let spec = prog(ctx.src, template, scratch).mods[mod_idx as usize];
            scratch.mod_evals.push(EvalModifier {
                name: spec.name,
                args_start: cur_args_start,
                args_len: spec.args_len,
            });
            mod_idx += 1;
        }
        if mod_idx >= mod_end {
            let eval_count =
                u32::try_from(scratch.mod_evals.len()).map_err(|_| ExpandError::BufferOverflow)?;
            let mods_len = eval_count
                .checked_sub(marks.mod_evals_mark)
                .ok_or(ExpandError::BufferOverflow)?;
            let settings = collect_settings(
                marks.mod_evals_mark,
                mods_len,
                ctx.depth + 1,
                scratch,
                trace,
            )?;
            return start_replacement_base(
                lookup, template, ctx, repl_id, marks, settings, scratch, steps, fixes, trace,
            );
        }
        let spec = prog(ctx.src, template, scratch).mods[mod_idx as usize];
        cur_args_start =
            u32::try_from(scratch.mod_args.len()).map_err(|_| ExpandError::BufferOverflow)?;
        arg_idx = spec.args_start;
        arg_end = spec.args_start + spec.args_len;
        in_mod = true;
    }
}

fn eval_client_query<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    sw: SwitchSet,
    raw: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
) -> Result<ByteSpan, ExpandError> {
    let query = if sw.has(SwitchSet::CLIENT_ENV) {
        ClientQuery::Environment
    } else if sw.has(SwitchSet::FEATURE) {
        ClientQuery::Feature
    } else {
        ClientQuery::Capability
    };
    let bs = raw.start as usize;
    let be = bs + (raw.len as usize);
    let reply = match ctx.src {
        ProgramSource::Static => {
            c_string(lookup.client_query(ctx.scope, query, &template.view().bytes[bs..be]))
        }
        ProgramSource::Dynamic => {
            c_string(lookup.client_query(ctx.scope, query, &scratch.dyn_program.bytes[bs..be]))
        }
    };
    push_work(&mut scratch.work_bytes, reply)
}

fn eval_literal_body<S>(
    template: &Template,
    src: ProgramSource,
    plan: BodyPlan,
    scratch: &mut Scratch<S>,
) -> Result<ByteSpan, ExpandError> {
    let BodyPlan::Literal(lit) = plan else {
        return Err(ExpandError::BufferOverflow);
    };
    let ls = lit.start as usize;
    let le = ls + (lit.len as usize);
    match src {
        ProgramSource::Static => push_work(&mut scratch.work_bytes, &template.view().bytes[ls..le]),
        ProgramSource::Dynamic => {
            let out_start =
                u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
            let final_end = out_start
                .checked_add(lit.len)
                .ok_or(ExpandError::BufferOverflow)?;
            if final_end > OUTPUT_BYTES_MAX {
                return Err(ExpandError::OutputLimitExceeded {
                    max: OUTPUT_BYTES_MAX,
                });
            }
            scratch
                .work_bytes
                .extend_from_slice(&scratch.dyn_program.bytes[ls..le]);
            Ok(ByteSpan {
                start: out_start,
                len: lit.len,
            })
        }
    }
}

fn eval_direct_base<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    repl: crate::compile::Replacement,
    settings: Settings,
    scratch: &mut Scratch<L::Scope>,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<ByteSpan>, ExpandError> {
    let sw = settings.switches;
    if sw.has(SwitchSet::CAPABILITY) || sw.has(SwitchSet::FEATURE) || sw.has(SwitchSet::CLIENT_ENV)
    {
        return eval_client_query(lookup, template, ctx, sw, repl.body_raw, scratch).map(Some);
    }
    if sw.has(SwitchSet::ANIMATE) {
        let bs = repl.body_raw.start as usize;
        let be = bs + (repl.body_raw.len as usize);
        let span = eval_animate(lookup, template, ctx, settings.cycle_step, bs, be, scratch)?;
        if trace.enabled() {
            trace.push_line(
                ctx.depth + 1,
                &[
                    b"cycle '",
                    raw_bytes(ctx.src, template, scratch, repl.body_raw),
                    b"' is: ",
                    span.slice(&scratch.work_bytes),
                ],
            )?;
        }
        return Ok(Some(span));
    }
    if sw.has(SwitchSet::LITERAL) {
        if trace.enabled() {
            trace.push_line(
                ctx.depth + 1,
                &[
                    b"literal string is '",
                    raw_bytes(ctx.src, template, scratch, repl.body_raw),
                    b"'",
                ],
            )?;
        }
        return eval_literal_body(template, ctx.src, repl.plan, scratch).map(Some);
    }
    Ok(None)
}

fn start_replacement_base<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    repl_id: u32,
    marks: ReplaceMarks,
    settings: Settings,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let repl = prog(ctx.src, template, scratch).replacements[repl_id as usize];
    if let Some(span) = eval_direct_base(lookup, template, ctx, repl, settings, scratch, trace)? {
        return start_postprocess(
            lookup, template, ctx, marks, settings, span, scratch, steps, trace,
        );
    }
    let sw = settings.switches;
    if sw.has(SwitchSet::CHARACTER) || sw.has(SwitchSet::COLOUR) {
        let BodyPlan::Single(sub_id) = repl.plan else {
            return Err(ExpandError::BufferOverflow);
        };
        let op = if sw.has(SwitchSet::CHARACTER) {
            SingleBaseOp::Character
        } else {
            SingleBaseOp::Colour {
                fg: sw.has(SwitchSet::FOREGROUND),
                bg: sw.has(SwitchSet::BACKGROUND),
            }
        };
        scratch.frames.push(Frame::BaseSingle {
            ctx,
            marks,
            settings,
            op,
        });
        return enter_sub(
            lookup,
            template,
            Context {
                depth: ctx.depth + 1,
                ..ctx
            },
            sub_id,
            scratch,
            steps,
            trace,
        );
    }
    if sw.has(SwitchSet::SESSIONS)
        || sw.has(SwitchSet::WINDOWS)
        || sw.has(SwitchSet::PANES)
        || sw.has(SwitchSet::CLIENTS)
        || sw.has(SwitchSet::OPTIONS)
        || sw.has(SwitchSet::ENVIRONMENT)
    {
        return start_loop_base(
            lookup, template, ctx, repl, marks, settings, scratch, steps, fixes, trace,
        );
    }
    start_ordinary_base(
        lookup, template, ctx, repl, marks, settings, scratch, steps, fixes, trace,
    )
}

fn eval_animate<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    step: u32,
    bs: usize,
    be: usize,
    scratch: &mut Scratch<L::Scope>,
) -> Result<ByteSpan, ExpandError> {
    if !ctx.flags.status || ctx.flags.no_cycle || bs == be {
        return Ok(ByteSpan::EMPTY);
    }
    let body = match ctx.src {
        ProgramSource::Static => &template.view().bytes[bs..be],
        ProgramSource::Dynamic => &scratch.dyn_program.bytes[bs..be],
    };
    let mut count = 1usize;
    for &byte in body {
        if byte == b',' {
            count += 1;
        }
    }
    if count > 1 {
        lookup.on_cycle_used();
    }
    let denom = u64::from(step) * 100;
    let target =
        usize::try_from((lookup.origin_ms() / denom) % (u64::try_from(count).unwrap_or(1)))
            .unwrap_or(0);
    let mut current = 0usize;
    let mut f_start = 0usize;
    let mut f_end = body.len();
    for (i, &byte) in body.iter().enumerate() {
        if byte == b',' {
            if current == target {
                f_end = i;
                break;
            }
            current += 1;
            f_start = i + 1;
        }
    }
    let out_start =
        u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    match ctx.src {
        ProgramSource::Static => push_work(
            &mut scratch.work_bytes,
            &template.view().bytes[bs + f_start..bs + f_end],
        ),
        ProgramSource::Dynamic => {
            let len = f_end
                .checked_sub(f_start)
                .ok_or(ExpandError::BufferOverflow)?;
            let len_u32 = u32::try_from(len).map_err(|_| ExpandError::BufferOverflow)?;
            let final_end = out_start
                .checked_add(len_u32)
                .ok_or(ExpandError::BufferOverflow)?;
            if final_end > OUTPUT_BYTES_MAX {
                return Err(ExpandError::OutputLimitExceeded {
                    max: OUTPUT_BYTES_MAX,
                });
            }
            scratch
                .work_bytes
                .extend_from_slice(&scratch.dyn_program.bytes[bs + f_start..bs + f_end]);
            Ok(ByteSpan {
                start: out_start,
                len: len_u32,
            })
        }
    }
}

fn resolve_loop_kind(settings: Settings, work_bytes: &[u8]) -> Option<LoopKind> {
    let sw = settings.switches;
    if sw.has(SwitchSet::SESSIONS) {
        Some(LoopKind::Sessions)
    } else if sw.has(SwitchSet::WINDOWS) {
        Some(LoopKind::Windows)
    } else if sw.has(SwitchSet::PANES) {
        Some(LoopKind::Panes)
    } else if sw.has(SwitchSet::CLIENTS) {
        Some(LoopKind::Clients)
    } else if sw.has(SwitchSet::OPTIONS) {
        option_scope(settings.loop_flags.slice(work_bytes)).map(LoopKind::Options)
    } else {
        environment_scope(settings.loop_flags.slice(work_bytes)).map(LoopKind::Environment)
    }
}

fn loop_missing_opt_env_object<L: Lookup>(lookup: &L, scope: L::Scope, kind: LoopKind) -> bool {
    matches!(
        kind,
        LoopKind::Options(OptionScope::Session) | LoopKind::Environment(EnvironmentScope::Session)
    ) && !lookup.has_object(scope, ObjectKind::Session)
        || (kind == LoopKind::Options(OptionScope::Window)
            && !lookup.has_object(scope, ObjectKind::Window))
        || (kind == LoopKind::Options(OptionScope::Pane)
            && !lookup.has_object(scope, ObjectKind::Pane))
}

struct LoopMarks {
    rows_start: u32,
    rows_len: u32,
    user_opts_mark: u32,
    entries_mark: u32,
    local_bytes_mark: u32,
}

fn fill_loop_rows<L: Lookup>(
    lookup: &L,
    scope: L::Scope,
    kind: LoopKind,
    sort: SortCriteria,
    scratch: &mut Scratch<L::Scope>,
) -> Result<LoopMarks, ExpandError> {
    let rows_start =
        u32::try_from(scratch.loop_rows.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let user_opts_mark =
        u32::try_from(scratch.loop_user_options.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let entries_mark =
        u32::try_from(scratch.loop_entries.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let local_bytes_mark =
        u32::try_from(scratch.local_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let mut overflow = None;
    let mut sink = LoopRowSink::new(
        &mut scratch.loop_rows,
        &mut scratch.loop_user_options,
        &mut scratch.loop_entries,
        &mut scratch.local_bytes,
        &mut overflow,
    );
    lookup.loop_rows(scope, kind, sort, &mut sink);
    if let Some(max) = overflow {
        scratch.loop_rows.truncate(rows_start as usize);
        scratch.loop_user_options.truncate(user_opts_mark as usize);
        scratch.loop_entries.truncate(entries_mark as usize);
        scratch.local_bytes.truncate(local_bytes_mark as usize);
        return Err(ExpandError::OutputLimitExceeded { max });
    }
    let rows_end =
        u32::try_from(scratch.loop_rows.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let rows_len = rows_end
        .checked_sub(rows_start)
        .ok_or(ExpandError::BufferOverflow)?;
    Ok(LoopMarks {
        rows_start,
        rows_len,
        user_opts_mark,
        entries_mark,
        local_bytes_mark,
    })
}

enum LoopStart {
    Ready(LoopKind),
    Empty,
    Stop,
}

fn check_loop_start<L: Lookup>(
    lookup: &L,
    scope: L::Scope,
    settings: Settings,
    loop_depth: u32,
    scratch: &Scratch<L::Scope>,
    trace: &mut TraceSlot<'_>,
) -> Result<LoopStart, ExpandError> {
    let Some(kind) = resolve_loop_kind(settings, &scratch.work_bytes) else {
        return Ok(LoopStart::Empty);
    };
    if kind == LoopKind::Windows && !lookup.has_object(scope, ObjectKind::Session) {
        if trace.enabled() {
            trace.push_line(loop_depth, &[b"window loop but no session"])?;
        }
        return Ok(LoopStart::Stop);
    }
    if kind == LoopKind::Panes && !lookup.has_object(scope, ObjectKind::Window) {
        if trace.enabled() {
            trace.push_line(loop_depth, &[b"pane loop but no window"])?;
        }
        return Ok(LoopStart::Stop);
    }
    if loop_missing_opt_env_object(lookup, scope, kind) {
        return Ok(LoopStart::Empty);
    }
    if let Some(reason) = lookup.loop_error(scope, kind, settings.sort) {
        return Err(ExpandError::Outside(reason));
    }
    Ok(LoopStart::Ready(kind))
}

fn update_loop_shadow<S: Copy>(
    shadow_idx: usize,
    rows_start: u32,
    rows_len: u32,
    scratch: &mut Scratch<S>,
) -> u32 {
    let shadow = &mut scratch.loop_shadows[shadow_idx];
    let new_chunks = rows_len.div_ceil(100);
    if new_chunks > shadow.realloc_chunks {
        if shadow.active_depth > 0 {
            shadow.realloc_gen = shadow.realloc_gen.wrapping_add(1);
        }
        shadow.realloc_chunks = new_chunks;
    }
    let start = rows_start as usize;
    let len = rows_len as usize;
    let first_scope = scratch.loop_rows[start].scope;
    if shadow.slots.len() < len {
        shadow.slots.resize(len, first_scope);
    }
    for i in 0..len {
        shadow.slots[i] = scratch.loop_rows[start + i].scope;
    }
    shadow.active_depth = shadow.active_depth.saturating_add(1);
    shadow.realloc_gen
}

fn check_loop_shadow<S: Copy + Eq>(
    kind: LoopKind,
    rows_start: u32,
    rows_len: u32,
    row_idx: u32,
    saved_realloc_gen: u32,
    scratch: &Scratch<S>,
) -> bool {
    let Some(si) = kind.sort_scratch_index() else {
        return false;
    };
    let shadow = &scratch.loop_shadows[si];
    if shadow.realloc_gen != saved_realloc_gen {
        return true;
    }
    let base = rows_start as usize;
    let idx = row_idx as usize;
    if shadow.slots.get(idx) != Some(&scratch.loop_rows[base + idx].scope) {
        return true;
    }
    if kind == LoopKind::Windows {
        if shadow.slots.get(idx - 1) != Some(&scratch.loop_rows[base + idx - 1].scope) {
            return true;
        }
        if row_idx + 1 < rows_len
            && shadow.slots.get(idx + 1) != Some(&scratch.loop_rows[base + idx + 1].scope)
        {
            return true;
        }
    }
    false
}

fn start_loop_base<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    repl: crate::compile::Replacement,
    marks: ReplaceMarks,
    settings: Settings,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let kind = match check_loop_start(lookup, ctx.scope, settings, ctx.depth + 1, scratch, trace)? {
        LoopStart::Empty => {
            return start_postprocess(
                lookup,
                template,
                ctx,
                marks,
                settings,
                ByteSpan::EMPTY,
                scratch,
                steps,
                trace,
            );
        }
        LoopStart::Stop => {
            return Ok(Some(finish_replace_stop(
                template, &ctx, marks, scratch, trace,
            )?));
        }
        LoopStart::Ready(k) => k,
    };
    let (normal_sub, active_sub) = match repl.plan {
        BodyPlan::ActiveLoop { normal, active } => (normal, active),
        BodyPlan::Single(sub) => (sub, sub),
        _ => return Err(ExpandError::BufferOverflow),
    };
    let lm = fill_loop_rows(lookup, ctx.scope, kind, settings.sort, scratch)?;
    if lm.rows_len == 0 {
        scratch.local_bytes.truncate(lm.local_bytes_mark as usize);
        return start_postprocess(
            lookup,
            template,
            ctx,
            marks,
            settings,
            ByteSpan::EMPTY,
            scratch,
            steps,
            trace,
        );
    }
    let saved_realloc_gen = if let Some(si) = kind.sort_scratch_index() {
        update_loop_shadow(si, lm.rows_start, lm.rows_len, scratch)
    } else {
        0
    };
    let out_start =
        u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    step_loop_row(
        lookup,
        template,
        ctx,
        marks,
        settings,
        kind,
        normal_sub,
        active_sub,
        lm.rows_start,
        lm.rows_len,
        lm.user_opts_mark,
        lm.entries_mark,
        lm.local_bytes_mark,
        saved_realloc_gen,
        0,
        out_start,
        scratch,
        steps,
        fixes,
        trace,
    )
}

fn push_local_entry<S>(
    locals: &mut Vec<crate::types::LocalEntry>,
    entry: crate::types::LocalEntry,
    _marker: core::marker::PhantomData<S>,
) -> Result<(), ExpandError> {
    if locals.len() >= LOOP_ENTRIES_MAX as usize {
        return Err(ExpandError::OutputLimitExceeded {
            max: LOOP_ENTRIES_MAX,
        });
    }
    locals.push(entry);
    Ok(())
}

fn push_checked_local(
    locals: &mut Vec<crate::types::LocalEntry>,
    local_bytes: &mut Vec<u8>,
    name: &[u8],
    value: &[u8],
) -> Result<(), ExpandError> {
    if locals.len() >= LOOP_ENTRIES_MAX as usize {
        return Err(ExpandError::OutputLimitExceeded {
            max: LOOP_ENTRIES_MAX,
        });
    }
    let entry =
        push_local_pair(local_bytes, name, value).ok_or(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        })?;
    locals.push(entry);
    Ok(())
}

fn push_neighbour_locals<S: Copy>(
    prefix: &[u8],
    row_idx: usize,
    scratch: &mut Scratch<S>,
) -> Result<(), ExpandError> {
    let row = scratch.loop_rows[row_idx];
    let mut name_buf = [0u8; 64];
    let plen = prefix.len();
    name_buf[..plen].copy_from_slice(prefix);

    let idx_suffix = b"_window_index";
    name_buf[plen..plen + idx_suffix.len()].copy_from_slice(idx_suffix);
    let mut num_buf = [0u8; 12];
    let idx_val = format_u32_stack(row.index, &mut num_buf);
    push_checked_local(
        &mut scratch.locals,
        &mut scratch.local_bytes,
        &name_buf[..plen + idx_suffix.len()],
        idx_val,
    )?;

    let act_suffix = b"_window_active";
    name_buf[plen..plen + act_suffix.len()].copy_from_slice(act_suffix);
    push_checked_local(
        &mut scratch.locals,
        &mut scratch.local_bytes,
        &name_buf[..plen + act_suffix.len()],
        if row.current { b"1" } else { b"0" },
    )?;

    let u_start = row.user_opts_start as usize;
    let u_end = u_start + (row.user_opts_len as usize);
    for ui in u_start..u_end {
        let opt = scratch.loop_user_options[ui];
        let name_start =
            u32::try_from(scratch.local_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
        let prefix_len = u32::try_from(plen).map_err(|_| ExpandError::BufferOverflow)?;
        let name_len = prefix_len
            .checked_add(1)
            .and_then(|v| v.checked_add(opt.name.len))
            .ok_or(ExpandError::BufferOverflow)?;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or(ExpandError::BufferOverflow)?;
        if name_end > OUTPUT_BYTES_MAX {
            return Err(ExpandError::OutputLimitExceeded {
                max: OUTPUT_BYTES_MAX,
            });
        }
        if scratch.locals.len() >= LOOP_ENTRIES_MAX as usize {
            return Err(ExpandError::OutputLimitExceeded {
                max: LOOP_ENTRIES_MAX,
            });
        }
        scratch.local_bytes.extend_from_slice(prefix);
        scratch.local_bytes.push(b'_');
        let os = opt.name.start as usize;
        let oe = os + (opt.name.len as usize);
        scratch.local_bytes.extend_from_within(os..oe);
        scratch.locals.push(crate::types::LocalEntry {
            name: ByteSpan {
                start: name_start,
                len: name_len,
            },
            value: opt.value,
        });
    }
    Ok(())
}

fn push_loop_row_locals<S: Copy>(
    kind: LoopKind,
    rows_start: u32,
    rows_len: u32,
    row_idx: u32,
    scratch: &mut Scratch<S>,
) -> Result<(), ExpandError> {
    let abs_idx = (rows_start + row_idx) as usize;
    let row = scratch.loop_rows[abs_idx];
    let mut num_buf = [0u8; 12];
    let num_slice = format_u32_stack(row_idx, &mut num_buf);
    push_checked_local(
        &mut scratch.locals,
        &mut scratch.local_bytes,
        b"loop_index",
        num_slice,
    )?;
    push_checked_local(
        &mut scratch.locals,
        &mut scratch.local_bytes,
        b"loop_last_flag",
        if row_idx + 1 == rows_len { b"1" } else { b"0" },
    )?;
    if kind == LoopKind::Windows {
        let prev_active = row_idx > 0 && scratch.loop_rows[abs_idx - 1].current;
        let next_active = row_idx + 1 < rows_len && scratch.loop_rows[abs_idx + 1].current;
        push_checked_local(
            &mut scratch.locals,
            &mut scratch.local_bytes,
            b"window_after_active",
            if prev_active { b"1" } else { b"0" },
        )?;
        push_checked_local(
            &mut scratch.locals,
            &mut scratch.local_bytes,
            b"window_before_active",
            if next_active { b"1" } else { b"0" },
        )?;
        if row_idx > 0 {
            push_neighbour_locals(b"prev", abs_idx - 1, scratch)?;
        }
        if row_idx + 1 < rows_len {
            push_neighbour_locals(b"next", abs_idx + 1, scratch)?;
        }
    }
    let e_start = row.entries_start as usize;
    let e_end = e_start + (row.entries_len as usize);
    for ei in e_start..e_end {
        push_local_entry(
            &mut scratch.locals,
            scratch.loop_entries[ei],
            core::marker::PhantomData::<S>,
        )?;
    }
    Ok(())
}

fn finish_loop_rows<S>(
    kind: LoopKind,
    rows_start: u32,
    user_opts_mark: u32,
    entries_mark: u32,
    local_bytes_mark: u32,
    out_start: u32,
    scratch: &mut Scratch<S>,
) -> Result<ByteSpan, ExpandError> {
    if let Some(si) = kind.sort_scratch_index() {
        scratch.loop_shadows[si].active_depth =
            scratch.loop_shadows[si].active_depth.saturating_sub(1);
    }
    scratch.loop_rows.truncate(rows_start as usize);
    scratch.loop_user_options.truncate(user_opts_mark as usize);
    scratch.loop_entries.truncate(entries_mark as usize);
    scratch.local_bytes.truncate(local_bytes_mark as usize);
    finish_span(out_start, &scratch.work_bytes)
}

fn push_trace_lookup_line<L: Lookup>(
    lookup: &L,
    scope: L::Scope,
    name: &[u8],
    loop_depth: u32,
    prefix: &[&[u8]],
    scratch: &mut Scratch<L::Scope>,
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    scratch.lookup_bytes.clear();
    let mut overflow = false;
    let empty = Locals::new(&[], &[]);
    let val = {
        let mut out = ValueBuf::new(
            &mut scratch.lookup_bytes,
            LOOKUP_VALUE_BYTES_MAX,
            &mut overflow,
        );
        lookup.lookup(scope, LookupMode::Ordinary, &empty, name, &mut out)
    };
    let mut signed_buf = [0u8; 21];
    let mut unsigned_buf = [0u8; 20];
    let value_slice: &[u8] = if overflow {
        b""
    } else {
        match val {
            Value::Text(bytes) => {
                let cap = (TRACE_BYTES_MAX as usize).saturating_add(1);
                c_string(&bytes[..bytes.len().min(cap)])
            }
            Value::Buffered => c_string(&scratch.lookup_bytes),
            Value::Signed(n) | Value::Time(n) => format_i64_stack(n, &mut signed_buf),
            Value::Unsigned(n) => format_u64_stack(n, &mut unsigned_buf),
            Value::Missing | Value::Outside(_) | Value::NeedFact(_) => b"",
        }
    };
    match prefix {
        [p0] => trace.push_line(loop_depth, &[p0, value_slice]),
        [p0, p1, p2] => trace.push_line(loop_depth, &[p0, p1, p2, value_slice]),
        _ => Ok(()),
    }
}

fn trace_loop_row<L: Lookup>(
    lookup: &L,
    kind: LoopKind,
    row: crate::types::LoopRow<L::Scope>,
    loop_depth: u32,
    scratch: &mut Scratch<L::Scope>,
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    match kind {
        LoopKind::Sessions => push_trace_lookup_line(
            lookup,
            row.scope,
            b"session_id",
            loop_depth,
            &[b"session loop: "],
            scratch,
            trace,
        ),
        LoopKind::Windows => {
            let mut num = [0u8; 12];
            push_trace_lookup_line(
                lookup,
                row.scope,
                b"window_id",
                loop_depth,
                &[
                    b"window loop: ",
                    format_u32_stack(row.index, &mut num),
                    b" ",
                ],
                scratch,
                trace,
            )
        }
        LoopKind::Panes => push_trace_lookup_line(
            lookup,
            row.scope,
            b"pane_id",
            loop_depth,
            &[b"pane loop: "],
            scratch,
            trace,
        ),
        LoopKind::Clients => push_trace_lookup_line(
            lookup,
            row.scope,
            b"client_name",
            loop_depth,
            &[b"client loop: "],
            scratch,
            trace,
        ),
        LoopKind::Options(_) => trace_option_row(
            row.entries_start,
            row.entries_len,
            loop_depth,
            scratch,
            trace,
        ),
        LoopKind::Environment(_) => trace_environment_row(
            row.entries_start,
            row.entries_len,
            loop_depth,
            scratch,
            trace,
        ),
    }
}

fn trace_option_row<S>(
    entries_start: u32,
    entries_len: u32,
    loop_depth: u32,
    scratch: &Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    let e_start = entries_start as usize;
    let e_end = e_start + (entries_len as usize);
    let mut name: &[u8] = b"";
    let mut key: &[u8] = b"";
    let mut is_array = false;
    let mut array_count: &[u8] = b"0";
    for entry in &scratch.loop_entries[e_start..e_end] {
        let k = entry.name.slice(&scratch.local_bytes);
        let v = entry.value.slice(&scratch.local_bytes);
        if k == b"option_name" {
            name = v;
        } else if k == b"option_array_key" {
            key = v;
        } else if k == b"option_is_array" {
            is_array = v == b"1";
        } else if k == b"option_array_count" {
            array_count = v;
        }
    }
    if !key.is_empty() || (is_array && array_count != b"0") {
        trace.push_line(loop_depth, &[b"option loop: ", name, b"[", key, b"]"])
    } else {
        trace.push_line(loop_depth, &[b"option loop: ", name])
    }
}

fn trace_environment_row<S>(
    entries_start: u32,
    entries_len: u32,
    loop_depth: u32,
    scratch: &Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    let e_start = entries_start as usize;
    let e_end = e_start + (entries_len as usize);
    let mut name: &[u8] = b"";
    for entry in &scratch.loop_entries[e_start..e_end] {
        if entry.name.slice(&scratch.local_bytes) == b"environ_name" {
            name = entry.value.slice(&scratch.local_bytes);
            break;
        }
    }
    trace.push_line(loop_depth, &[b"environment loop: ", name])
}

fn prepare_loop_row_locals<L: Lookup>(
    kind: LoopKind,
    rows_start: u32,
    rows_len: u32,
    row_idx: u32,
    scratch: &mut Scratch<L::Scope>,
) -> Result<(u32, u32, u32), ExpandError> {
    let row_locals_mark =
        u32::try_from(scratch.locals.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let row_local_bytes_mark =
        u32::try_from(scratch.local_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    push_loop_row_locals(kind, rows_start, rows_len, row_idx, scratch)?;
    let locals_end =
        u32::try_from(scratch.locals.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let new_locals_len = locals_end
        .checked_sub(row_locals_mark)
        .ok_or(ExpandError::BufferOverflow)?;
    Ok((row_locals_mark, row_local_bytes_mark, new_locals_len))
}

#[expect(
    clippy::too_many_arguments,
    reason = "advances one loop frame with saved marks and trace sink"
)]
fn step_loop_row<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    kind: LoopKind,
    normal_sub: SubId,
    active_sub: SubId,
    rows_start: u32,
    rows_len: u32,
    user_opts_mark: u32,
    entries_mark: u32,
    local_bytes_mark: u32,
    saved_realloc_gen: u32,
    row_idx: u32,
    out_start: u32,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    if row_idx >= rows_len {
        let base_span = finish_loop_rows(
            kind,
            rows_start,
            user_opts_mark,
            entries_mark,
            local_bytes_mark,
            out_start,
            scratch,
        )?;
        return start_postprocess(
            lookup, template, ctx, marks, settings, base_span, scratch, steps, trace,
        );
    }
    step_budget(steps)?;
    if row_idx > 0
        && check_loop_shadow(
            kind,
            rows_start,
            rows_len,
            row_idx,
            saved_realloc_gen,
            scratch,
        )
    {
        fixes.record(Fix::ReentrantLoopStaticArray);
    }
    let row = scratch.loop_rows[(rows_start + row_idx) as usize];
    if trace.enabled() {
        trace_loop_row(lookup, kind, row, ctx.depth + 1, scratch, trace)?;
    }
    let (row_locals_mark, row_local_bytes_mark, new_locals_len) =
        prepare_loop_row_locals::<L>(kind, rows_start, rows_len, row_idx, scratch)?;
    scratch.frames.push(Frame::BaseLoop {
        ctx,
        marks,
        settings,
        kind,
        normal_sub,
        active_sub,
        rows_start,
        rows_len,
        user_opts_mark,
        entries_mark,
        local_bytes_mark,
        saved_realloc_gen,
        row_idx: row_idx + 1,
        out_start,
        row_locals_mark,
        row_local_bytes_mark,
    });
    let chosen_sub = if row.current && kind.has_active_template() {
        active_sub
    } else {
        normal_sub
    };
    let row_ctx = Context {
        src: ctx.src,
        scope: row.scope,
        locals_start: row_locals_mark,
        locals_len: new_locals_len,
        flags: ctx.flags,
        depth: ctx.depth + 1,
    };
    enter_sub(lookup, template, row_ctx, chosen_sub, scratch, steps, trace)
}

fn format_u32_stack(mut value: u32, buf: &mut [u8; 12]) -> &[u8] {
    if value == 0 {
        buf[11] = b'0';
        return &buf[11..];
    }
    let mut pos = 12usize;
    while value > 0 {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(value % 10).unwrap_or(0);
        value /= 10;
    }
    &buf[pos..]
}

fn lookup_raw_name<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    settings: Settings,
    raw: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<ByteSpan>, ExpandError> {
    let start = raw.start as usize;
    let end = start + (raw.len as usize);
    match ctx.src {
        ProgramSource::Static => lookup_value(
            lookup,
            ctx.scope,
            ctx.locals_start,
            ctx.locals_len,
            settings,
            &template.view().bytes[start..end],
            scratch,
            fixes,
            trace,
        ),
        ProgramSource::Dynamic => {
            let dyn_bytes = std::mem::take(&mut scratch.dyn_program.bytes);
            let res = lookup_value(
                lookup,
                ctx.scope,
                ctx.locals_start,
                ctx.locals_len,
                settings,
                &dyn_bytes[start..end],
                scratch,
                fixes,
                trace,
            );
            scratch.dyn_program.bytes = dyn_bytes;
            res
        }
    }
}

enum SwitchBase {
    Handled(Option<EvalOutcome>),
    Next,
}

fn start_name_exists_base<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    repl: crate::compile::Replacement,
    marks: ReplaceMarks,
    settings: Settings,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let kind = if settings.switches.has(SwitchSet::WINDOW_NAME) {
        ObjectKind::Window
    } else {
        ObjectKind::Session
    };
    if kind == ObjectKind::Window && !lookup.has_object(ctx.scope, ObjectKind::Session) {
        if trace.enabled() {
            trace.push_line(ctx.depth + 1, &[b"window name but no session"])?;
        }
        return Ok(Some(finish_replace_stop(
            template, &ctx, marks, scratch, trace,
        )?));
    }
    let ((Some(sub_id), _) | (None, BodyPlan::Single(sub_id))) = (repl.single_body, repl.plan)
    else {
        return Err(ExpandError::BufferOverflow);
    };
    scratch.frames.push(Frame::BaseSingle {
        ctx,
        marks,
        settings,
        op: SingleBaseOp::NameExists(kind),
    });
    let next_ctx = Context {
        depth: ctx.depth + 1,
        ..ctx
    };
    enter_sub(lookup, template, next_ctx, sub_id, scratch, steps, trace)
}

fn start_switch_base<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    repl: crate::compile::Replacement,
    marks: ReplaceMarks,
    settings: Settings,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<SwitchBase, ExpandError> {
    let sw = settings.switches;
    if sw.has(SwitchSet::WINDOW_NAME) || sw.has(SwitchSet::SESSION_NAME) {
        return Ok(SwitchBase::Handled(start_name_exists_base(
            lookup, template, ctx, repl, marks, settings, scratch, steps, trace,
        )?));
    }
    let next_ctx = Context {
        depth: ctx.depth + 1,
        ..ctx
    };
    if sw.has(SwitchSet::PANE_SEARCH)
        || sw.has(SwitchSet::NEGATE)
        || sw.has(SwitchSet::DOUBLE_NEGATE)
    {
        let BodyPlan::Single(sub_id) = repl.plan else {
            return Err(ExpandError::BufferOverflow);
        };
        let op = if sw.has(SwitchSet::PANE_SEARCH) {
            SingleBaseOp::PaneSearch {
                regex: sw.has(SwitchSet::PANE_SEARCH_REGEX),
                ignore_case: sw.has(SwitchSet::PANE_SEARCH_IGNORE_CASE),
            }
        } else {
            SingleBaseOp::Negate {
                invert: sw.has(SwitchSet::NEGATE),
            }
        };
        scratch.frames.push(Frame::BaseSingle {
            ctx,
            marks,
            settings,
            op,
        });
        return Ok(SwitchBase::Handled(enter_sub(
            lookup, template, next_ctx, sub_id, scratch, steps, trace,
        )?));
    }
    if sw.has(SwitchSet::REPEAT) {
        let BodyPlan::Pair(pair) = repl.plan else {
            return Err(ExpandError::BufferOverflow);
        };
        let Some((left_sub, right_sub)) = pair else {
            if trace.enabled() {
                trace.push_line(
                    ctx.depth + 1,
                    &[
                        b"repeat syntax error: ",
                        raw_bytes(ctx.src, template, scratch, marks.body_raw),
                    ],
                )?;
            }
            return Ok(SwitchBase::Handled(Some(finish_replace_stop(
                template, &ctx, marks, scratch, trace,
            )?)));
        };
        scratch.frames.push(Frame::BasePairLeft {
            ctx,
            marks,
            settings,
            op: PairBaseOp::Repeat,
            right_sub,
        });
        return Ok(SwitchBase::Handled(enter_sub(
            lookup, template, next_ctx, left_sub, scratch, steps, trace,
        )?));
    }
    Ok(SwitchBase::Next)
}

fn start_bool_or_compare<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    plan: BodyPlan,
    marks: ReplaceMarks,
    settings: Settings,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<SwitchBase, ExpandError> {
    let next_ctx = Context {
        depth: ctx.depth + 1,
        ..ctx
    };
    if let Some(conjunction) = settings.boolean_op {
        let BodyPlan::Parts { start, len } = plan else {
            return Err(ExpandError::BufferOverflow);
        };
        if len == 0 {
            let span = push_work(
                &mut scratch.work_bytes,
                if conjunction { b"1" } else { b"0" },
            )?;
            return Ok(SwitchBase::Handled(start_postprocess(
                lookup, template, ctx, marks, settings, span, scratch, steps, trace,
            )?));
        }
        let first_sub = prog(ctx.src, template, scratch).sub_lists[start as usize];
        scratch.frames.push(Frame::BaseBool {
            ctx,
            marks,
            settings,
            conjunction,
            part_idx: start + 1,
            part_end: start + len,
        });
        return Ok(SwitchBase::Handled(enter_sub(
            lookup, template, next_ctx, first_sub, scratch, steps, trace,
        )?));
    }
    if let Some(cmp_mod) = settings.compare_op {
        let BodyPlan::Pair(pair) = plan else {
            return Err(ExpandError::BufferOverflow);
        };
        let Some((left_sub, right_sub)) = pair else {
            if trace.enabled() {
                trace.push_line(
                    ctx.depth + 1,
                    &[
                        b"compare ",
                        cmp_mod.name.as_bytes(),
                        b" syntax error: ",
                        raw_bytes(ctx.src, template, scratch, marks.body_raw),
                    ],
                )?;
            }
            return Ok(SwitchBase::Handled(Some(finish_replace_stop(
                template, &ctx, marks, scratch, trace,
            )?)));
        };
        scratch.frames.push(Frame::BasePairLeft {
            ctx,
            marks,
            settings,
            op: PairBaseOp::Compare(cmp_mod),
            right_sub,
        });
        return Ok(SwitchBase::Handled(enter_sub(
            lookup, template, next_ctx, left_sub, scratch, steps, trace,
        )?));
    }
    Ok(SwitchBase::Next)
}

fn finish_raw_lookup<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    body_raw: ByteSpan,
    marks: ReplaceMarks,
    settings: Settings,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let found = lookup_raw_name(
        lookup, template, ctx, settings, body_raw, scratch, fixes, trace,
    )?;
    if trace.enabled() && !scratch.facts_full {
        let name = raw_bytes(ctx.src, template, scratch, body_raw);
        if let Some(val_span) = found {
            trace.push_line(
                ctx.depth + 1,
                &[
                    b"format '",
                    name,
                    b"' found: ",
                    val_span.slice(&scratch.work_bytes),
                ],
            )?;
        } else {
            trace.push_line(ctx.depth + 1, &[b"format '", name, b"' not found"])?;
        }
    }
    let span = found.unwrap_or(ByteSpan::EMPTY);
    start_postprocess(
        lookup, template, ctx, marks, settings, span, scratch, steps, trace,
    )
}

fn start_ordinary_base<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    repl: crate::compile::Replacement,
    marks: ReplaceMarks,
    settings: Settings,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    if let SwitchBase::Handled(handled) = start_switch_base(
        lookup, template, ctx, repl, marks, settings, scratch, steps, trace,
    )? {
        return Ok(handled);
    }
    if let SwitchBase::Handled(handled) = start_bool_or_compare(
        lookup, template, ctx, repl.plan, marks, settings, scratch, steps, trace,
    )? {
        return Ok(handled);
    }
    if let BodyPlan::Conditional { start, len } = repl.plan {
        return step_conditional(
            lookup,
            template,
            ctx,
            marks,
            settings,
            start,
            start + len,
            scratch,
            steps,
            fixes,
            trace,
        );
    }
    if let Some(expr_mod) = settings.expression {
        return start_arithmetic(
            lookup, template, ctx, repl.plan, marks, settings, expr_mod, scratch, steps, trace,
        );
    }
    if let BodyPlan::Single(sub_id) = repl.plan {
        if trace.enabled() {
            let body = raw_bytes(ctx.src, template, scratch, repl.body_raw);
            trace.push_line(ctx.depth + 1, &[b"expanding inner format '", body, b"'"])?;
        }
        scratch.frames.push(Frame::BaseSingle {
            ctx,
            marks,
            settings,
            op: SingleBaseOp::PassThrough,
        });
        let next_ctx = Context {
            depth: ctx.depth + 1,
            ..ctx
        };
        return enter_sub(lookup, template, next_ctx, sub_id, scratch, steps, trace);
    }
    finish_raw_lookup(
        lookup,
        template,
        ctx,
        repl.body_raw,
        marks,
        settings,
        scratch,
        steps,
        fixes,
        trace,
    )
}

#[derive(Clone, Copy)]
enum ArithSpecErr {
    BadOperator(ByteSpan),
    BadPrecision { err: &'static [u8], arg: ByteSpan },
}

fn parse_arithmetic_spec<S>(
    expr_mod: EvalModifier,
    scratch: &Scratch<S>,
) -> Result<(ArithmeticOp, bool, usize), ArithSpecErr> {
    let a_start = expr_mod.args_start as usize;
    let a_len = expr_mod.args_len as usize;
    let op_span = if a_len > 0 {
        scratch.mod_args[a_start]
    } else {
        ByteSpan::EMPTY
    };
    let Some(op) = ArithmeticOp::parse(op_span.slice(&scratch.work_bytes)) else {
        return Err(ArithSpecErr::BadOperator(op_span));
    };
    let floating = a_len > 1
        && scratch.mod_args[a_start + 1]
            .slice(&scratch.work_bytes)
            .contains(&b'f');
    let precision_i = if a_len > 2 {
        let arg_span = scratch.mod_args[a_start + 2];
        match strtonum_checked(
            arg_span.slice(&scratch.work_bytes),
            i64::from(-FORMAT_MAX_PRECISION),
            i64::from(FORMAT_MAX_PRECISION),
        ) {
            Ok(v) => v,
            Err(err) => return Err(ArithSpecErr::BadPrecision { err, arg: arg_span }),
        }
    } else if floating {
        2
    } else {
        0
    };
    let precision = if precision_i < 0 {
        6usize
    } else {
        usize::try_from(precision_i).unwrap_or(0)
    };
    Ok((op, floating, precision))
}

fn trace_arith_spec_err(
    err: ArithSpecErr,
    loop_depth: u32,
    work_bytes: &[u8],
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    if !trace.enabled() {
        return Ok(());
    }
    match err {
        ArithSpecErr::BadOperator(span) => trace.push_line(
            loop_depth,
            &[
                b"expression has no valid operator: '",
                span.slice(work_bytes),
                b"'",
            ],
        ),
        ArithSpecErr::BadPrecision { err, arg } => trace.push_line(
            loop_depth,
            &[b"expression precision ", err, b": ", arg.slice(work_bytes)],
        ),
    }
}

fn start_arithmetic<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    plan: BodyPlan,
    marks: ReplaceMarks,
    settings: Settings,
    expr_mod: EvalModifier,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let (op, floating, precision) = match parse_arithmetic_spec(expr_mod, scratch) {
        Ok(spec) => spec,
        Err(err) => {
            trace_arith_spec_err(err, ctx.depth + 1, &scratch.work_bytes, trace)?;
            return start_postprocess(
                lookup,
                template,
                ctx,
                marks,
                settings,
                ByteSpan::EMPTY,
                scratch,
                steps,
                trace,
            );
        }
    };
    let BodyPlan::Pair(Some((left_sub, right_sub))) = plan else {
        if trace.enabled() {
            trace.push_line(ctx.depth + 1, &[b"expression syntax error"])?;
        }
        return start_postprocess(
            lookup,
            template,
            ctx,
            marks,
            settings,
            ByteSpan::EMPTY,
            scratch,
            steps,
            trace,
        );
    };
    scratch.frames.push(Frame::BasePairLeft {
        ctx,
        marks,
        settings,
        op: PairBaseOp::Arithmetic {
            op,
            floating,
            precision,
        },
        right_sub,
    });
    enter_sub(
        lookup,
        template,
        Context {
            depth: ctx.depth + 1,
            ..ctx
        },
        left_sub,
        scratch,
        steps,
        trace,
    )
}

fn trace_cond_found<S>(
    template: &Template,
    ctx: &Context<S>,
    cond_raw: ByteSpan,
    val_span: ByteSpan,
    is_true: bool,
    scratch: &Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    if !trace.enabled() {
        return Ok(());
    }
    let cond = raw_bytes(ctx.src, template, scratch, cond_raw);
    trace.push_line(
        ctx.depth + 1,
        &[
            b"condition '",
            cond,
            b"' found: ",
            val_span.slice(&scratch.work_bytes),
        ],
    )?;
    let status = if is_true {
        b"' is true".as_slice()
    } else {
        b"' is false".as_slice()
    };
    trace.push_line(ctx.depth + 1, &[b"condition '", cond, status])
}

fn finish_cond_unmatched<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    fallback_sub: Option<SubId>,
    cond_all: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    if trace.enabled() {
        let suffix = if fallback_sub.is_some() {
            b"'; using last arg".as_slice()
        } else {
            b"'; using empty string".as_slice()
        };
        trace.push_line(
            ctx.depth + 1,
            &[
                b"no condition matched in '",
                raw_bytes(ctx.src, template, scratch, cond_all),
                suffix,
            ],
        )?;
    }
    if let Some(sub) = fallback_sub {
        scratch.frames.push(Frame::BaseCondBranch {
            ctx,
            marks,
            settings,
        });
        let next_ctx = Context {
            depth: ctx.depth + 1,
            ..ctx
        };
        return enter_sub(lookup, template, next_ctx, sub, scratch, steps, trace);
    }
    start_postprocess(
        lookup,
        template,
        ctx,
        marks,
        settings,
        ByteSpan::EMPTY,
        scratch,
        steps,
        trace,
    )
}

enum CondStep {
    Continue,
    Done(Option<EvalOutcome>),
}

fn step_conditional_pair<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    part_idx: u32,
    part_end: u32,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<CondStep, ExpandError> {
    let next_ctx = Context {
        depth: ctx.depth + 1,
        ..ctx
    };
    let cond_sub_id = prog(ctx.src, template, scratch).sub_lists[part_idx as usize];
    let cond_raw = prog(ctx.src, template, scratch).subs[cond_sub_id.0 as usize].raw;
    if trace.enabled() {
        let cond = raw_bytes(ctx.src, template, scratch, cond_raw);
        trace.push_line(ctx.depth + 1, &[b"condition is: ", cond])?;
    }
    let found = lookup_raw_name(
        lookup, template, ctx, settings, cond_raw, scratch, fixes, trace,
    )?;
    if scratch.facts_full {
        return Ok(CondStep::Done(Some(EvalOutcome::StopScan)));
    }
    if let Some(val_span) = found {
        let is_true = truth(val_span.slice(&scratch.work_bytes));
        trace_cond_found(template, &ctx, cond_raw, val_span, is_true, scratch, trace)?;
        if is_true {
            let branch_sub = prog(ctx.src, template, scratch).sub_lists[(part_idx + 1) as usize];
            scratch.frames.push(Frame::BaseCondBranch {
                ctx,
                marks,
                settings,
            });
            return enter_sub(
                lookup, template, next_ctx, branch_sub, scratch, steps, trace,
            )
            .map(CondStep::Done);
        }
        return Ok(CondStep::Continue);
    }
    scratch.frames.push(Frame::BaseCondCondition {
        ctx,
        marks,
        settings,
        part_idx,
        part_end,
        cond_raw,
    });
    enter_sub(
        lookup,
        template,
        next_ctx,
        cond_sub_id,
        scratch,
        steps,
        trace,
    )
    .map(CondStep::Done)
}

fn step_conditional<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    mut part_idx: u32,
    part_end: u32,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let cond_all = ByteSpan {
        start: marks.body_raw.start + 1,
        len: marks.body_raw.len.saturating_sub(1),
    };
    loop {
        step_budget(steps)?;
        if part_idx + 1 >= part_end {
            let fallback_sub = (part_idx < part_end)
                .then(|| prog(ctx.src, template, scratch).sub_lists[part_idx as usize]);
            return finish_cond_unmatched(
                lookup,
                template,
                ctx,
                marks,
                settings,
                fallback_sub,
                cond_all,
                scratch,
                steps,
                trace,
            );
        }
        match step_conditional_pair(
            lookup, template, ctx, marks, settings, part_idx, part_end, scratch, steps, fixes,
            trace,
        )? {
            CondStep::Continue => part_idx += 2,
            CondStep::Done(outcome) => return Ok(outcome),
        }
    }
}

fn find_next_substitution<S>(
    settings: Settings,
    from_idx: u32,
    scratch: &Scratch<S>,
) -> Option<u32> {
    let end = settings.mods_start + settings.mods_len;
    let mut idx = from_idx;
    while idx < end {
        let m = scratch.mod_evals[idx as usize];
        if m.name == ModName::Substitute && m.args_len >= 2 {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

fn start_postprocess<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    base: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let sw = settings.switches;
    if sw.has(SwitchSet::EXPAND) || sw.has(SwitchSet::EXPAND_TIME) {
        let next_flags = if sw.has(SwitchSet::EXPAND) {
            ctx.flags
        } else {
            Flags {
                time: true,
                ..ctx.flags
            }
        };
        scratch.frames.push(Frame::Post {
            ctx,
            marks,
            settings,
            stage: PostStage::AfterRescan,
        });
        return enter_dynamic(
            lookup,
            template,
            Context {
                flags: next_flags,
                depth: ctx.depth + 1,
                ..ctx
            },
            base,
            scratch,
            steps,
            trace,
        );
    }
    start_post_substitutions(
        lookup,
        template,
        ctx,
        marks,
        settings,
        settings.mods_start,
        base,
        scratch,
        steps,
        trace,
    )
}

fn start_post_substitutions<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    from_idx: u32,
    value: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    if let Some(sub_idx) = find_next_substitution(settings, from_idx, scratch) {
        let m = scratch.mod_evals[sub_idx as usize];
        let pat_arg = scratch.mod_args[m.args_start as usize];
        scratch.frames.push(Frame::Post {
            ctx,
            marks,
            settings,
            stage: PostStage::SubPattern { sub_idx, value },
        });
        return enter_dynamic(
            lookup,
            template,
            Context {
                depth: ctx.depth + 1,
                ..ctx
            },
            pat_arg,
            scratch,
            steps,
            trace,
        );
    }
    finish_postprocess(
        lookup, template, ctx, marks, settings, value, scratch, trace,
    )
}

fn apply_trim_and_pad<L: Lookup>(
    lookup: &L,
    loop_depth: u32,
    settings: Settings,
    mut value: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    trace: &mut TraceSlot<'_>,
) -> Result<ByteSpan, ExpandError> {
    if settings.limit != 0 {
        let next_start =
            u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
        let vs = value.start as usize;
        let ve = vs + (value.len as usize);
        let ms = settings.marker.start as usize;
        let me = ms + (settings.marker.len as usize);
        let mut tmp_v = std::mem::take(&mut scratch.dyn_program.bytes);
        let saved = tmp_v.len();
        tmp_v.extend_from_slice(&scratch.work_bytes[vs..ve]);
        let m_off = tmp_v.len();
        tmp_v.extend_from_slice(&scratch.work_bytes[ms..me]);
        let res = trim_into(
            lookup,
            settings.limit,
            &tmp_v[m_off..],
            &tmp_v[saved..m_off],
            &mut scratch.work_bytes,
        );
        tmp_v.truncate(saved);
        scratch.dyn_program.bytes = tmp_v;
        res.map_err(ExpandError::Outside)?;
        value = finish_span(next_start, &scratch.work_bytes)?;
        if trace.enabled() {
            let mut num = [0u8; 21];
            trace.push_line(
                loop_depth,
                &[
                    b"applied length limit ",
                    format_i64_stack(i64::from(settings.limit), &mut num),
                    b": ",
                    value.slice(&scratch.work_bytes),
                ],
            )?;
        }
    }
    if settings.padding != 0 {
        let next_start =
            u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
        let vs = value.start as usize;
        let ve = vs + (value.len as usize);
        let mut tmp_v = std::mem::take(&mut scratch.dyn_program.bytes);
        let saved = tmp_v.len();
        tmp_v.extend_from_slice(&scratch.work_bytes[vs..ve]);
        let res = pad_into(
            lookup,
            settings.padding,
            &tmp_v[saved..],
            &mut scratch.work_bytes,
        );
        tmp_v.truncate(saved);
        scratch.dyn_program.bytes = tmp_v;
        res.map_err(ExpandError::Outside)?;
        value = finish_span(next_start, &scratch.work_bytes)?;
        if trace.enabled() {
            let mut num = [0u8; 21];
            trace.push_line(
                loop_depth,
                &[
                    b"applied padding width ",
                    format_i64_stack(i64::from(settings.padding), &mut num),
                    b": ",
                    value.slice(&scratch.work_bytes),
                ],
            )?;
        }
    }
    Ok(value)
}

fn finish_postprocess<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    mut value: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let loop_depth = ctx.depth + 1;
    value = apply_trim_and_pad(lookup, loop_depth, settings, value, scratch, trace)?;
    if settings.switches.has(SwitchSet::BYTE_LENGTH) {
        let next_start =
            u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
        push_decimal_u32(value.len, &mut scratch.work_bytes);
        value = finish_span(next_start, &scratch.work_bytes)?;
        if trace.enabled() {
            trace.push_line(
                loop_depth,
                &[b"replacing with length: ", value.slice(&scratch.work_bytes)],
            )?;
        }
    }
    if settings.switches.has(SwitchSet::DISPLAY_WIDTH) {
        let width = display_width(lookup, value.slice(&scratch.work_bytes))
            .map_err(ExpandError::Outside)?;
        let next_start =
            u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
        push_decimal_u32(width, &mut scratch.work_bytes);
        value = finish_span(next_start, &scratch.work_bytes)?;
        if trace.enabled() {
            trace.push_line(
                loop_depth,
                &[b"replacing with width: ", value.slice(&scratch.work_bytes)],
            )?;
        }
    }
    let final_span = finish_replace_value(template, &ctx, marks, value, scratch, trace)?;
    Ok(Some(EvalOutcome::Value(final_span)))
}

fn finish_replace_stop<S>(
    template: &Template,
    ctx: &Context<S>,
    marks: ReplaceMarks,
    scratch: &mut Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<EvalOutcome, ExpandError> {
    if trace.enabled() {
        trace.push_line(
            ctx.depth + 1,
            &[
                b"failed ",
                raw_bytes(ctx.src, template, scratch, marks.repl_raw),
            ],
        )?;
    }
    scratch.mod_args.truncate(marks.mod_args_mark as usize);
    scratch.mod_evals.truncate(marks.mod_evals_mark as usize);
    scratch.work_bytes.truncate(marks.work_mark as usize);
    Ok(EvalOutcome::StopScan)
}

fn finish_replace_value<S>(
    template: &Template,
    ctx: &Context<S>,
    marks: ReplaceMarks,
    value: ByteSpan,
    scratch: &mut Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<ByteSpan, ExpandError> {
    if trace.enabled() {
        trace.push_line(
            ctx.depth + 1,
            &[
                b"replaced '",
                raw_bytes(ctx.src, template, scratch, marks.repl_raw),
                b"' with '",
                value.slice(&scratch.work_bytes),
                b"'",
            ],
        )?;
    }
    scratch.mod_args.truncate(marks.mod_args_mark as usize);
    scratch.mod_evals.truncate(marks.mod_evals_mark as usize);
    let dst = marks.work_mark as usize;
    let src = value.start as usize;
    let len = value.len as usize;
    if src != dst && len > 0 {
        scratch.work_bytes.copy_within(src..src + len, dst);
    }
    scratch.work_bytes.truncate(dst + len);
    Ok(ByteSpan {
        start: marks.work_mark,
        len: value.len,
    })
}

fn eval_single_base<L: Lookup>(
    lookup: &L,
    ctx: Context<L::Scope>,
    op: SingleBaseOp,
    input: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    trace: &mut TraceSlot<'_>,
) -> Result<ByteSpan, ExpandError> {
    let out_start =
        u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let is = input.start as usize;
    let ie = is + (input.len as usize);
    match op {
        SingleBaseOp::PassThrough => return Ok(input),
        SingleBaseOp::Character => {
            if let Some(n) = strtonum(&scratch.work_bytes[is..ie], 32, 126) {
                push_work_byte(&mut scratch.work_bytes, u8::try_from(n).unwrap_or(0))?;
            }
        }
        SingleBaseOp::Colour { fg, bg } => {
            let mut tmp = std::mem::take(&mut scratch.dyn_program.bytes);
            let saved = tmp.len();
            tmp.extend_from_slice(&scratch.work_bytes[is..ie]);
            if fg || bg {
                to_sgr_into(
                    |idx| lookup.theme_colour(ctx.scope, idx),
                    bg,
                    &tmp[saved..],
                    &mut scratch.work_bytes,
                );
            } else if let Some(colour) = Colour::parse(&tmp[saved..]) {
                force_rgb_into(colour, &mut scratch.work_bytes);
            }
            tmp.truncate(saved);
            scratch.dyn_program.bytes = tmp;
        }
        SingleBaseOp::NameExists(kind) => {
            let exists = lookup.name_exists(ctx.scope, kind, &scratch.work_bytes[is..ie]);
            push_work_byte(&mut scratch.work_bytes, if exists { b'1' } else { b'0' })?;
        }
        SingleBaseOp::PaneSearch { regex, ignore_case } => {
            eval_pane_search_op(lookup, ctx, regex, ignore_case, is, ie, scratch, trace)?;
        }
        SingleBaseOp::Negate { invert } => {
            let bit = truth(&scratch.work_bytes[is..ie]) != invert;
            push_work_byte(&mut scratch.work_bytes, if bit { b'1' } else { b'0' })?;
        }
    }
    finish_span(out_start, &scratch.work_bytes)
}

#[expect(
    clippy::too_many_arguments,
    reason = "evaluates pane search op directly against scratch work_bytes"
)]
fn eval_pane_search_op<L: Lookup>(
    lookup: &L,
    ctx: Context<L::Scope>,
    regex: bool,
    ignore_case: bool,
    is: usize,
    ie: usize,
    scratch: &mut Scratch<L::Scope>,
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    match lookup.pane_search(ctx.scope, &scratch.work_bytes[is..ie], regex, ignore_case) {
        PaneSearchOutcome::NoPane => {
            if trace.enabled() {
                trace.push_line(
                    ctx.depth + 1,
                    &[b"search '", &scratch.work_bytes[is..ie], b"' but no pane"],
                )?;
            }
            push_work_byte(&mut scratch.work_bytes, b'0')
        }
        PaneSearchOutcome::Matched { pane, line } => {
            if trace.enabled() {
                let mut id_buf = [0u8; 12];
                let id_slice = format_u32_stack(pane.raw(), &mut id_buf);
                trace.push_line(
                    ctx.depth + 1,
                    &[
                        b"search '",
                        &scratch.work_bytes[is..ie],
                        b"' pane %",
                        id_slice,
                    ],
                )?;
            }
            push_work_u64(&mut scratch.work_bytes, u64::from(line))
        }
        PaneSearchOutcome::NeedFact { pane } => {
            if !record_needed_fact(
                &mut scratch.needed_facts,
                NeededFact {
                    pane,
                    fact: PaneFact::PaneSearch,
                },
                trace,
            ) {
                scratch.facts_full = true;
            }
            push_work_byte(&mut scratch.work_bytes, b'0')
        }
        PaneSearchOutcome::Outside(reason) => Err(ExpandError::Outside(reason)),
        PaneSearchOutcome::LimitExceeded { max } => Err(ExpandError::OutputLimitExceeded { max }),
    }
}

fn eval_match_compare<L: Lookup>(
    lookup: &L,
    cmp_mod: EvalModifier,
    ls: usize,
    le: usize,
    rs: usize,
    re: usize,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
) -> Result<(), ExpandError> {
    let flags = if cmp_mod.args_len > 0 {
        scratch.mod_args[cmp_mod.args_start as usize]
    } else {
        ByteSpan::EMPTY
    };
    let fs = flags.start as usize;
    let fe = fs + (flags.len as usize);
    let mut tmp = std::mem::take(&mut scratch.dyn_program.bytes);
    let saved = tmp.len();
    tmp.extend_from_slice(&scratch.work_bytes[ls..le]);
    let r_off = tmp.len();
    tmp.extend_from_slice(&scratch.work_bytes[rs..re]);
    let f_off = tmp.len();
    tmp.extend_from_slice(&scratch.work_bytes[fs..fe]);
    let f_slice = &tmp[f_off..];
    let res = if f_slice.contains(&b'p') {
        fuzzy_into(
            lookup,
            true,
            &tmp[saved..r_off],
            &tmp[r_off..f_off],
            &mut scratch.fuzzy,
            &mut scratch.work_bytes,
            steps,
        )
    } else if f_slice.contains(&b'z') {
        fuzzy_into(
            lookup,
            false,
            &tmp[saved..r_off],
            &tmp[r_off..f_off],
            &mut scratch.fuzzy,
            &mut scratch.work_bytes,
            steps,
        )
    } else if f_slice.contains(&b'r') {
        regex::test(
            lookup,
            f_slice.contains(&b'i'),
            &tmp[saved..r_off],
            &tmp[r_off..f_off],
            &mut scratch.regex,
            steps,
        )
        .and_then(|hit| push_work_byte(&mut scratch.work_bytes, if hit { b'1' } else { b'0' }))
    } else {
        glob_match(
            lookup,
            f_slice.contains(&b'i'),
            &tmp[saved..r_off],
            &tmp[r_off..f_off],
        )
        .map_err(ExpandError::Outside)
        .and_then(|hit| push_work_byte(&mut scratch.work_bytes, if hit { b'1' } else { b'0' }))
    };
    tmp.truncate(saved);
    scratch.dyn_program.bytes = tmp;
    res
}

fn eval_arithmetic_pair<S>(
    op: ArithmeticOp,
    floating: bool,
    precision: usize,
    loop_depth: u32,
    out_start: u32,
    ls: usize,
    le: usize,
    rs: usize,
    re: usize,
    scratch: &mut Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    let Some(a) = Binary64::parse(&scratch.work_bytes[ls..le]) else {
        if trace.enabled() {
            trace.push_line(
                loop_depth,
                &[
                    b"expression left side is invalid: ",
                    &scratch.work_bytes[ls..le],
                ],
            )?;
        }
        return Ok(());
    };
    let Some(b) = Binary64::parse(&scratch.work_bytes[rs..re]) else {
        if trace.enabled() {
            trace.push_line(
                loop_depth,
                &[
                    b"expression right side is invalid: ",
                    &scratch.work_bytes[rs..re],
                ],
            )?;
        }
        return Ok(());
    };
    if trace.enabled() {
        let (ea, eb) = if floating {
            (a, b)
        } else {
            (a.integral(), b.integral())
        };
        scratch.temp_bytes.clear();
        ea.print_into(precision, &mut scratch.temp_bytes);
        trace.push_line(
            loop_depth,
            &[b"expression left side is: ", &scratch.temp_bytes],
        )?;
        scratch.temp_bytes.clear();
        eb.print_into(precision, &mut scratch.temp_bytes);
        trace.push_line(
            loop_depth,
            &[b"expression right side is: ", &scratch.temp_bytes],
        )?;
    }
    expression_value_into(floating, precision, op, a, b, &mut scratch.work_bytes);
    if trace.enabled() {
        trace.push_line(
            loop_depth,
            &[
                b"expression result is ",
                &scratch.work_bytes[out_start as usize..],
            ],
        )?;
    }
    Ok(())
}

fn eval_compare_pair<L: Lookup>(
    lookup: &L,
    cmp_mod: EvalModifier,
    loop_depth: u32,
    ls: usize,
    le: usize,
    rs: usize,
    re: usize,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    if trace.enabled() {
        let name = cmp_mod.name.as_bytes();
        trace.push_line(
            loop_depth,
            &[
                b"compare ",
                name,
                b" left is: ",
                &scratch.work_bytes[ls..le],
            ],
        )?;
        trace.push_line(
            loop_depth,
            &[
                b"compare ",
                name,
                b" right is: ",
                &scratch.work_bytes[rs..re],
            ],
        )?;
    }
    if cmp_mod.name == ModName::Match {
        eval_match_compare(lookup, cmp_mod, ls, le, rs, re, scratch, steps)
    } else {
        let ord = scratch.work_bytes[ls..le].cmp(&scratch.work_bytes[rs..re]);
        let hit = match cmp_mod.name {
            ModName::Eq => ord == Ordering::Equal,
            ModName::Ne => ord != Ordering::Equal,
            ModName::Lt => ord == Ordering::Less,
            ModName::Gt => ord == Ordering::Greater,
            ModName::Le => ord != Ordering::Greater,
            ModName::Ge => ord != Ordering::Less,
            _ => false,
        };
        push_work_byte(&mut scratch.work_bytes, if hit { b'1' } else { b'0' })
    }
}

fn eval_pair_base<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    op: PairBaseOp,
    left: ByteSpan,
    right: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<ByteSpan, ExpandError> {
    let out_start =
        u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let ls = left.start as usize;
    let le = ls + (left.len as usize);
    let rs = right.start as usize;
    let re = rs + (right.len as usize);
    let loop_depth = ctx.depth + 1;
    match op {
        PairBaseOp::Repeat => {
            if let Some(n) = strtonum(&scratch.work_bytes[rs..re], 1, i64::from(FORMAT_MAX_REPEAT))
            {
                let count = usize::try_from(n).unwrap_or(0);
                let piece_len = le - ls;
                if let Some(total) = count.checked_mul(piece_len)
                    && total <= FORMAT_MAX_REPEAT_BYTES as usize
                {
                    let total_u32 =
                        u32::try_from(total).map_err(|_| ExpandError::BufferOverflow)?;
                    let final_end = out_start
                        .checked_add(total_u32)
                        .ok_or(ExpandError::BufferOverflow)?;
                    if final_end > OUTPUT_BYTES_MAX {
                        return Err(ExpandError::OutputLimitExceeded {
                            max: OUTPUT_BYTES_MAX,
                        });
                    }
                    for _ in 0..count {
                        scratch.work_bytes.extend_from_within(ls..le);
                    }
                } else if trace.enabled() && piece_len != 0 {
                    let body = raw_bytes(ctx.src, template, scratch, marks.body_raw);
                    trace.push_line(loop_depth, &[b"repeat is too long: ", body])?;
                }
            }
        }
        PairBaseOp::Compare(cmp_mod) => {
            eval_compare_pair(
                lookup, cmp_mod, loop_depth, ls, le, rs, re, scratch, steps, trace,
            )?;
        }
        PairBaseOp::Arithmetic {
            op,
            floating,
            precision,
        } => {
            eval_arithmetic_pair(
                op, floating, precision, loop_depth, out_start, ls, le, rs, re, scratch, trace,
            )?;
        }
    }
    finish_span(out_start, &scratch.work_bytes)
}

fn eval_alias<L: Lookup>(
    lookup: &L,
    ctx: Context<L::Scope>,
    name: &[u8],
    scratch: &mut Scratch<L::Scope>,
    trace: &mut TraceSlot<'_>,
) -> Result<bool, ExpandError> {
    scratch.lookup_bytes.clear();
    let mut overflow = false;
    let ls = ctx.locals_start as usize;
    let le = ls + (ctx.locals_len as usize);
    let locals = Locals::new(&scratch.locals[ls..le], &scratch.local_bytes);
    let val = {
        let mut out = ValueBuf::new(
            &mut scratch.lookup_bytes,
            LOOKUP_VALUE_BYTES_MAX,
            &mut overflow,
        );
        lookup.lookup(ctx.scope, LookupMode::Ordinary, &locals, name, &mut out)
    };
    if overflow {
        return Err(ExpandError::OutputLimitExceeded {
            max: LOOKUP_VALUE_BYTES_MAX,
        });
    }
    let val_start = scratch.work_bytes.len();
    let found = match val {
        Value::Outside(reason) => return Err(ExpandError::Outside(reason)),
        Value::NeedFact(fact) => {
            if !record_needed_fact(&mut scratch.needed_facts, fact, trace) {
                scratch.facts_full = true;
                return Ok(true);
            }
            false
        }
        Value::Missing | Value::Time(0) => false,
        Value::Text(bytes) => {
            push_work(&mut scratch.work_bytes, c_string(bytes))?;
            true
        }
        Value::Buffered => {
            push_work(&mut scratch.work_bytes, c_string(&scratch.lookup_bytes))?;
            true
        }
        Value::Signed(n) => {
            push_work_i64(&mut scratch.work_bytes, n)?;
            true
        }
        Value::Unsigned(n) => {
            push_work_u64(&mut scratch.work_bytes, n)?;
            true
        }
        Value::Time(secs) => {
            push_work_i64(&mut scratch.work_bytes, secs)?;
            true
        }
    };
    if trace.enabled() {
        let val_slice = &scratch.work_bytes[val_start..];
        let loop_depth = ctx.depth + 1;
        if found {
            trace.push_line(loop_depth, &[b"format '", name, b"' found: ", val_slice])?;
        } else {
            trace.push_line(loop_depth, &[b"format '", name, b"' not found"])?;
        }
        trace.push_line(
            loop_depth,
            &[b"replaced '", name, b"' with '", val_slice, b"'"],
        )?;
    }
    Ok(false)
}

fn emit_literal_op<S>(
    template: &Template,
    src: ProgramSource,
    span: ByteSpan,
    scratch: &mut Scratch<S>,
) -> Result<(), ExpandError> {
    let s = span.start as usize;
    let e = s + (span.len as usize);
    match src {
        ProgramSource::Static => {
            push_work(&mut scratch.work_bytes, &template.view().bytes[s..e])?;
        }
        ProgramSource::Dynamic => {
            let cur =
                u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
            let final_end = cur
                .checked_add(span.len)
                .ok_or(ExpandError::BufferOverflow)?;
            if final_end > OUTPUT_BYTES_MAX {
                return Err(ExpandError::OutputLimitExceeded {
                    max: OUTPUT_BYTES_MAX,
                });
            }
            scratch
                .work_bytes
                .extend_from_slice(&scratch.dyn_program.bytes[s..e]);
        }
    }
    Ok(())
}

fn emit_style_hash_op<S>(
    hashes: u32,
    loop_depth: u32,
    scratch: &mut Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    if trace.enabled() {
        let mut num = [0u8; 12];
        trace.push_line(
            loop_depth,
            &[b"found #*", format_u32_stack(hashes, &mut num), b"["],
        )?;
    }
    let cur = u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let add = hashes.checked_add(1).ok_or(ExpandError::BufferOverflow)?;
    let final_end = cur.checked_add(add).ok_or(ExpandError::BufferOverflow)?;
    if final_end > OUTPUT_BYTES_MAX {
        return Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        });
    }
    scratch
        .work_bytes
        .resize(scratch.work_bytes.len() + (hashes as usize), b'#');
    scratch.work_bytes.push(b'[');
    Ok(())
}

enum JobOpAction {
    Continue,
    Suspend(Option<EvalOutcome>),
}

#[expect(
    clippy::too_many_arguments,
    reason = "suspends active scan frame to expand a #() command in the VM"
)]
fn start_job_op<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    op_idx: u32,
    op_end: u32,
    out_start: u32,
    dyn_mark: Option<DynMark>,
    name_span: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<JobOpAction, ExpandError> {
    let loop_depth = ctx.depth + 1;
    if trace.enabled() {
        let name = raw_bytes(ctx.src, template, scratch, name_span);
        trace.push_line(loop_depth, &[b"found #(): ", name])?;
    }
    if ctx.flags.no_jobs {
        if trace.enabled() {
            trace.push_line(loop_depth, &[b"#() is disabled"])?;
        }
        return Ok(JobOpAction::Continue);
    }
    if !lookup.supports_jobs() {
        return Err(ExpandError::Outside(OutsideReason::Job));
    }
    let work_mark =
        u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let raw_cmd = match ctx.src {
        ProgramSource::Static => {
            let raw = c_string(name_span.slice(template.view().bytes));
            push_work(&mut scratch.work_bytes, raw)?
        }
        ProgramSource::Dynamic => {
            let raw = c_string(name_span.slice(&scratch.dyn_program.bytes));
            push_work(&mut scratch.work_bytes, raw)?
        }
    };
    scratch.frames.push(Frame::Scan {
        ctx,
        op_idx,
        op_end,
        out_start,
        dyn_mark,
    });
    scratch.frames.push(Frame::JobCmd {
        ctx,
        work_mark,
        raw_cmd,
    });
    let job_ctx = Context {
        flags: Flags {
            time: false,
            no_jobs: true,
            status: ctx.flags.status,
            no_cycle: true,
            force: ctx.flags.force,
        },
        depth: ctx.depth + 1,
        ..ctx
    };
    let next = enter_dynamic(lookup, template, job_ctx, raw_cmd, scratch, steps, trace)?;
    Ok(JobOpAction::Suspend(next))
}

fn resume_job_cmd<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    work_mark: u32,
    raw_cmd: ByteSpan,
    expanded_cmd: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    if !scratch.needed_facts.is_empty() {
        scratch.work_bytes.truncate(work_mark as usize);
        return Ok(Some(EvalOutcome::Value(ByteSpan::EMPTY)));
    }
    scratch.lookup_bytes.clear();
    let mut overflow = false;
    let outcome = {
        let raw_slice = raw_cmd.slice(&scratch.work_bytes);
        let exp_slice = c_string(expanded_cmd.slice(&scratch.work_bytes));
        let mut out = ValueBuf::new(
            &mut scratch.lookup_bytes,
            LOOKUP_VALUE_BYTES_MAX,
            &mut overflow,
        );
        lookup.format_job(ctx.scope, ctx.flags, raw_slice, exp_slice, &mut out)
    };
    if overflow {
        return Err(ExpandError::OutputLimitExceeded {
            max: LOOKUP_VALUE_BYTES_MAX,
        });
    }
    match outcome {
        FormatJobOutcome::Outside(reason) => return Err(ExpandError::Outside(reason)),
        FormatJobOutcome::Ready => {}
    }
    scratch.work_bytes.truncate(work_mark as usize);
    let job_out = c_string(&scratch.lookup_bytes);
    if job_out.is_empty() {
        if trace.enabled() {
            trace.push_line(ctx.depth + 1, &[b"#() result: "])?;
        }
        return Ok(Some(EvalOutcome::Value(ByteSpan::EMPTY)));
    }
    let out_span = push_work(&mut scratch.work_bytes, job_out)?;
    scratch.frames.push(Frame::JobOut { ctx, work_mark });
    let job_ctx = Context {
        flags: Flags {
            time: false,
            no_jobs: true,
            status: ctx.flags.status,
            no_cycle: true,
            force: ctx.flags.force,
        },
        depth: ctx.depth + 1,
        ..ctx
    };
    enter_dynamic(lookup, template, job_ctx, out_span, scratch, steps, trace)
}

fn resume_job_out<S>(
    depth: u32,
    work_mark: u32,
    val: ByteSpan,
    scratch: &mut Scratch<S>,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let dst = work_mark as usize;
    let src = val.start as usize;
    let len = val.len as usize;
    if src != dst && len > 0 {
        scratch.work_bytes.copy_within(src..src + len, dst);
    }
    scratch.work_bytes.truncate(dst + len);
    let final_span = ByteSpan {
        start: work_mark,
        len: val.len,
    };
    if trace.enabled() {
        trace.push_line(
            depth + 1,
            &[b"#() result: ", final_span.slice(&scratch.work_bytes)],
        )?;
    }
    Ok(Some(EvalOutcome::Value(final_span)))
}

fn step_scan<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    mut op_idx: u32,
    op_end: u32,
    out_start: u32,
    dyn_mark: Option<DynMark>,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let loop_depth = ctx.depth + 1;
    while op_idx < op_end {
        step_budget(steps)?;
        let op = prog(ctx.src, template, scratch).ops[op_idx as usize];
        op_idx += 1;
        match op {
            crate::compile::Op::Literal(span) => {
                emit_literal_op(template, ctx.src, span, scratch)?;
            }
            crate::compile::Op::StyleHash(hashes) => {
                emit_style_hash_op(hashes, loop_depth, scratch, trace)?;
            }
            crate::compile::Op::EscapedChar(ch) => {
                if trace.enabled() {
                    trace.push_line(loop_depth, &[b"found #", &[ch]])?;
                }
                push_work_byte(&mut scratch.work_bytes, ch)?;
            }
            crate::compile::Op::Alias(alias) => {
                if trace.enabled() {
                    trace.push_line(
                        loop_depth,
                        &[b"found #", &[alias.byte()], b": ", alias.name()],
                    )?;
                }
                if eval_alias(lookup, ctx, alias.name(), scratch, trace)? {
                    return Ok(Some(EvalOutcome::StopScan));
                }
            }
            crate::compile::Op::Job(name_span) => {
                if let JobOpAction::Suspend(action) = start_job_op(
                    lookup, template, ctx, op_idx, op_end, out_start, dyn_mark, name_span, scratch,
                    steps, trace,
                )? {
                    return Ok(action);
                }
            }
            crate::compile::Op::Replace(repl_id) => {
                if trace.enabled() {
                    let repl = prog(ctx.src, template, scratch).replacements[repl_id as usize];
                    let raw = raw_bytes(ctx.src, template, scratch, repl.raw);
                    trace.push_line(loop_depth, &[b"found #{}: ", raw])?;
                }
                scratch.frames.push(Frame::Scan {
                    ctx,
                    op_idx,
                    op_end,
                    out_start,
                    dyn_mark,
                });
                return start_replacement(
                    lookup, template, ctx, repl_id, scratch, steps, fixes, trace,
                );
            }
        }
    }
    if let Some(mark) = dyn_mark {
        scratch.dyn_program.truncate(mark);
    }
    let span = finish_span(out_start, &scratch.work_bytes)?;
    if trace.enabled() {
        trace.push_line(
            loop_depth,
            &[b"result is: ", span.slice(&scratch.work_bytes)],
        )?;
    }
    Ok(Some(EvalOutcome::Value(span)))
}

fn expect_value(outcome: EvalOutcome) -> Result<ByteSpan, ExpandError> {
    match outcome {
        EvalOutcome::Value(span) => Ok(span),
        EvalOutcome::StopScan => Err(ExpandError::BufferOverflow),
    }
}

fn resume_discarded<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    repl_id: u32,
    marks: ReplaceMarks,
    idx: u32,
    end: u32,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    scratch.work_bytes.truncate(marks.work_mark as usize);
    if idx < end {
        let next_sub = prog(ctx.src, template, scratch).sub_lists[idx as usize];
        scratch.frames.push(Frame::EvalDiscarded {
            ctx,
            repl_id,
            marks,
            idx: idx + 1,
            end,
        });
        return enter_sub(
            lookup,
            template,
            Context {
                depth: ctx.depth + 1,
                ..ctx
            },
            next_sub,
            scratch,
            steps,
            trace,
        );
    }
    start_replacement_base(
        lookup,
        template,
        ctx,
        repl_id,
        marks,
        Settings::default(),
        scratch,
        steps,
        fixes,
        trace,
    )
}

fn resume_base_bool<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    conjunction: bool,
    part_idx: u32,
    part_end: u32,
    val: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    if trace.enabled() {
        let op = if conjunction {
            b"&&".as_slice()
        } else {
            b"||".as_slice()
        };
        trace.push_line(
            ctx.depth + 1,
            &[
                b"operator ",
                op,
                b" has operand: ",
                val.slice(&scratch.work_bytes),
            ],
        )?;
    }
    let is_true = truth(val.slice(&scratch.work_bytes));
    if is_true != conjunction {
        let bit: &[u8] = if conjunction { b"0" } else { b"1" };
        let res = push_work(&mut scratch.work_bytes, bit)?;
        return start_postprocess(
            lookup, template, ctx, marks, settings, res, scratch, steps, trace,
        );
    }
    if part_idx >= part_end {
        let bit: &[u8] = if conjunction { b"1" } else { b"0" };
        let res = push_work(&mut scratch.work_bytes, bit)?;
        return start_postprocess(
            lookup, template, ctx, marks, settings, res, scratch, steps, trace,
        );
    }
    let next_sub = prog(ctx.src, template, scratch).sub_lists[part_idx as usize];
    scratch.frames.push(Frame::BaseBool {
        ctx,
        marks,
        settings,
        conjunction,
        part_idx: part_idx + 1,
        part_end,
    });
    enter_sub(
        lookup,
        template,
        Context {
            depth: ctx.depth + 1,
            ..ctx
        },
        next_sub,
        scratch,
        steps,
        trace,
    )
}

fn resume_cond_condition<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    part_idx: u32,
    part_end: u32,
    cond_raw: ByteSpan,
    expanded: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let cs = cond_raw.start as usize;
    let ce = cs + (cond_raw.len as usize);
    let exp_slice = expanded.slice(&scratch.work_bytes);
    let raw_slice = match ctx.src {
        ProgramSource::Static => &template.view().bytes[cs..ce],
        ProgramSource::Dynamic => &scratch.dyn_program.bytes[cs..ce],
    };
    let same = exp_slice == raw_slice;
    if trace.enabled() && same {
        trace.push_line(
            ctx.depth + 1,
            &[b"condition '", raw_slice, b"' not found; assuming false"],
        )?;
    }
    let matched = !same && truth(exp_slice);
    if trace.enabled() {
        let status = if matched {
            b"' is true".as_slice()
        } else {
            b"' is false".as_slice()
        };
        trace.push_line(ctx.depth + 1, &[b"condition '", raw_slice, status])?;
    }
    if matched {
        let branch_sub = prog(ctx.src, template, scratch).sub_lists[(part_idx + 1) as usize];
        scratch.frames.push(Frame::BaseCondBranch {
            ctx,
            marks,
            settings,
        });
        return enter_sub(
            lookup,
            template,
            Context {
                depth: ctx.depth + 1,
                ..ctx
            },
            branch_sub,
            scratch,
            steps,
            trace,
        );
    }
    step_conditional(
        lookup,
        template,
        ctx,
        marks,
        settings,
        part_idx + 2,
        part_end,
        scratch,
        steps,
        fixes,
        trace,
    )
}

fn apply_regex_sub<L: Lookup>(
    lookup: &L,
    fold: bool,
    pattern: ByteSpan,
    with: ByteSpan,
    value: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
) -> Result<ByteSpan, ExpandError> {
    let next_start =
        u32::try_from(scratch.work_bytes.len()).map_err(|_| ExpandError::BufferOverflow)?;
    let ps = pattern.start as usize;
    let pe = ps + (pattern.len as usize);
    let ws = with.start as usize;
    let we = ws + (with.len as usize);
    let vs = value.start as usize;
    let ve = vs + (value.len as usize);
    let mut tmp = std::mem::take(&mut scratch.dyn_program.bytes);
    let saved = tmp.len();
    tmp.extend_from_slice(&scratch.work_bytes[ps..pe]);
    let w_off = tmp.len();
    tmp.extend_from_slice(&scratch.work_bytes[ws..we]);
    let v_off = tmp.len();
    tmp.extend_from_slice(&scratch.work_bytes[vs..ve]);
    let res = regex::substitute_into(
        lookup,
        fold,
        &tmp[saved..w_off],
        &tmp[w_off..v_off],
        &tmp[v_off..],
        &mut scratch.regex,
        &mut scratch.work_bytes,
        steps,
    );
    tmp.truncate(saved);
    scratch.dyn_program.bytes = tmp;
    res?;
    finish_span(next_start, &scratch.work_bytes)
}

fn trace_regex_sub(
    depth: u32,
    pattern: ByteSpan,
    val: ByteSpan,
    next_value: ByteSpan,
    wb: &[u8],
    trace: &mut TraceSlot<'_>,
) -> Result<(), ExpandError> {
    if !trace.enabled() {
        return Ok(());
    }
    trace.push_line(
        depth,
        &[
            b"substitute '",
            pattern.slice(wb),
            b"' to '",
            val.slice(wb),
            b"': ",
            next_value.slice(wb),
        ],
    )
}

fn resume_post<L: Lookup>(
    lookup: &L,
    template: &Template,
    ctx: Context<L::Scope>,
    marks: ReplaceMarks,
    settings: Settings,
    stage: PostStage,
    val: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let next_ctx = Context {
        depth: ctx.depth + 1,
        ..ctx
    };
    match stage {
        PostStage::AfterRescan => start_post_substitutions(
            lookup,
            template,
            ctx,
            marks,
            settings,
            settings.mods_start,
            val,
            scratch,
            steps,
            trace,
        ),
        PostStage::SubPattern { sub_idx, value } => {
            let m = scratch.mod_evals[sub_idx as usize];
            let with_arg = scratch.mod_args[(m.args_start + 1) as usize];
            let fold = m.args_len >= 3
                && scratch.mod_args[(m.args_start + 2) as usize]
                    .slice(&scratch.work_bytes)
                    .contains(&b'i');
            scratch.frames.push(Frame::Post {
                ctx,
                marks,
                settings,
                stage: PostStage::SubWith {
                    sub_idx,
                    value,
                    pattern: val,
                    fold,
                },
            });
            enter_dynamic(lookup, template, next_ctx, with_arg, scratch, steps, trace)
        }
        PostStage::SubWith {
            sub_idx,
            value,
            pattern,
            fold,
        } => {
            let next_value = apply_regex_sub(lookup, fold, pattern, val, value, scratch, steps)?;
            trace_regex_sub(
                ctx.depth + 1,
                pattern,
                val,
                next_value,
                &scratch.work_bytes,
                trace,
            )?;
            start_post_substitutions(
                lookup,
                template,
                ctx,
                marks,
                settings,
                sub_idx + 1,
                next_value,
                scratch,
                steps,
                trace,
            )
        }
    }
}

fn resume_base_value_frame<L: Lookup>(
    lookup: &L,
    template: &Template,
    frame: Frame<L::Scope>,
    val: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    match frame {
        Frame::BaseSingle {
            ctx,
            marks,
            settings,
            op,
        } => {
            let result = eval_single_base(lookup, ctx, op, val, scratch, trace)?;
            start_postprocess(
                lookup, template, ctx, marks, settings, result, scratch, steps, trace,
            )
        }
        Frame::BasePairLeft {
            ctx,
            marks,
            settings,
            op,
            right_sub,
        } => {
            scratch.frames.push(Frame::BasePairRight {
                ctx,
                marks,
                settings,
                op,
                left_val: val,
            });
            enter_sub(
                lookup,
                template,
                Context {
                    depth: ctx.depth + 1,
                    ..ctx
                },
                right_sub,
                scratch,
                steps,
                trace,
            )
        }
        Frame::BasePairRight {
            ctx,
            marks,
            settings,
            op,
            left_val,
        } => {
            let result = eval_pair_base(
                lookup, template, ctx, marks, op, left_val, val, scratch, steps, trace,
            )?;
            start_postprocess(
                lookup, template, ctx, marks, settings, result, scratch, steps, trace,
            )
        }
        Frame::BaseCondBranch {
            ctx,
            marks,
            settings,
        } => start_postprocess(
            lookup, template, ctx, marks, settings, val, scratch, steps, trace,
        ),
        Frame::Post {
            ctx,
            marks,
            settings,
            stage,
        } => resume_post(
            lookup, template, ctx, marks, settings, stage, val, scratch, steps, trace,
        ),
        _ => Err(ExpandError::BufferOverflow),
    }
}

fn resume_base_control_frame<L: Lookup>(
    lookup: &L,
    template: &Template,
    frame: Frame<L::Scope>,
    outcome: EvalOutcome,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    match frame {
        Frame::BaseBool {
            ctx,
            marks,
            settings,
            conjunction,
            part_idx,
            part_end,
        } => resume_base_bool(
            lookup,
            template,
            ctx,
            marks,
            settings,
            conjunction,
            part_idx,
            part_end,
            expect_value(outcome)?,
            scratch,
            steps,
            trace,
        ),
        Frame::BaseCondCondition {
            ctx,
            marks,
            settings,
            part_idx,
            part_end,
            cond_raw,
        } => resume_cond_condition(
            lookup,
            template,
            ctx,
            marks,
            settings,
            part_idx,
            part_end,
            cond_raw,
            expect_value(outcome)?,
            scratch,
            steps,
            fixes,
            trace,
        ),
        Frame::BaseLoop { .. } => {
            resume_base_loop_frame(lookup, template, frame, scratch, steps, fixes, trace)
        }
        Frame::JobCmd { .. } | Frame::JobOut { .. } => resume_job_frame(
            lookup,
            template,
            frame,
            expect_value(outcome)?,
            scratch,
            steps,
            trace,
        ),
        _ => resume_base_value_frame(
            lookup,
            template,
            frame,
            expect_value(outcome)?,
            scratch,
            steps,
            trace,
        ),
    }
}

fn resume_job_frame<L: Lookup>(
    lookup: &L,
    template: &Template,
    frame: Frame<L::Scope>,
    val: ByteSpan,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    match frame {
        Frame::JobCmd {
            ctx,
            work_mark,
            raw_cmd,
        } => resume_job_cmd(
            lookup, template, ctx, work_mark, raw_cmd, val, scratch, steps, trace,
        ),
        Frame::JobOut { ctx, work_mark } => {
            resume_job_out(ctx.depth, work_mark, val, scratch, trace)
        }
        _ => Err(ExpandError::BufferOverflow),
    }
}

fn resume_base_loop_frame<L: Lookup>(
    lookup: &L,
    template: &Template,
    frame: Frame<L::Scope>,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    let Frame::BaseLoop {
        ctx,
        marks,
        settings,
        kind,
        normal_sub,
        active_sub,
        rows_start,
        rows_len,
        user_opts_mark,
        entries_mark,
        local_bytes_mark,
        saved_realloc_gen,
        row_idx,
        out_start,
        row_locals_mark,
        row_local_bytes_mark,
    } = frame
    else {
        return Err(ExpandError::BufferOverflow);
    };
    scratch.locals.truncate(row_locals_mark as usize);
    scratch.local_bytes.truncate(row_local_bytes_mark as usize);
    step_loop_row(
        lookup,
        template,
        ctx,
        marks,
        settings,
        kind,
        normal_sub,
        active_sub,
        rows_start,
        rows_len,
        user_opts_mark,
        entries_mark,
        local_bytes_mark,
        saved_realloc_gen,
        row_idx,
        out_start,
        scratch,
        steps,
        fixes,
        trace,
    )
}

fn resume_vm_frame<L: Lookup>(
    lookup: &L,
    template: &Template,
    frame: Frame<L::Scope>,
    outcome: EvalOutcome,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<EvalOutcome>, ExpandError> {
    match frame {
        Frame::Scan {
            ctx,
            op_idx,
            op_end,
            out_start,
            dyn_mark,
        } => match outcome {
            EvalOutcome::StopScan => {
                if let Some(mark) = dyn_mark {
                    scratch.dyn_program.truncate(mark);
                }
                let span = finish_span(out_start, &scratch.work_bytes)?;
                if trace.enabled() && !scratch.facts_full {
                    trace.push_line(
                        ctx.depth + 1,
                        &[b"result is: ", span.slice(&scratch.work_bytes)],
                    )?;
                }
                Ok(Some(EvalOutcome::Value(span)))
            }
            EvalOutcome::Value(_) => step_scan(
                lookup, template, ctx, op_idx, op_end, out_start, dyn_mark, scratch, steps, fixes,
                trace,
            ),
        },
        Frame::EvalDiscarded {
            ctx,
            repl_id,
            marks,
            idx,
            end,
        } => resume_discarded(
            lookup, template, ctx, repl_id, marks, idx, end, scratch, steps, fixes, trace,
        ),
        Frame::EvalModArgs {
            ctx,
            repl_id,
            marks,
            mod_idx,
            mod_end,
            arg_idx,
            arg_end,
            cur_args_start,
        } => {
            scratch.mod_args.push(expect_value(outcome)?);
            advance_mod_args(
                lookup,
                template,
                ctx,
                repl_id,
                marks,
                mod_idx,
                mod_end,
                arg_idx,
                arg_end,
                cur_args_start,
                true,
                scratch,
                steps,
                fixes,
                trace,
            )
        }
        _ => resume_base_control_frame(
            lookup, template, frame, outcome, scratch, steps, fixes, trace,
        ),
    }
}

fn run_expand_loop<L: Lookup>(
    template: &Template,
    lookup: &L,
    root_ctx: Context<L::Scope>,
    scratch: &mut Scratch<L::Scope>,
    steps: &mut u32,
    fixes: &mut Fixes,
    trace_depth: &mut u32,
    trace: &mut TraceSlot<'_>,
) -> Result<Option<ByteSpan>, ExpandError> {
    *trace_depth = root_ctx.depth;
    let mut outcome = enter_sub(
        lookup,
        template,
        root_ctx,
        template.root(),
        scratch,
        steps,
        trace,
    )?;
    loop {
        if scratch.facts_full {
            return Ok(None);
        }
        if let Some(res) = outcome.take() {
            let Some(frame) = scratch.frames.pop() else {
                return match res {
                    EvalOutcome::Value(span) => Ok(Some(span)),
                    EvalOutcome::StopScan => Ok(None),
                };
            };
            *trace_depth = frame.depth();
            outcome = resume_vm_frame(lookup, template, frame, res, scratch, steps, fixes, trace)?;
        } else {
            let Some(frame) = scratch.frames.pop() else {
                return Ok(None);
            };
            let Frame::Scan {
                ctx,
                op_idx,
                op_end,
                out_start,
                dyn_mark,
            } = frame
            else {
                return Err(ExpandError::BufferOverflow);
            };
            *trace_depth = ctx.depth;
            outcome = step_scan(
                lookup, template, ctx, op_idx, op_end, out_start, dyn_mark, scratch, steps, fixes,
                trace,
            )?;
        }
    }
}

fn expand_with_trace<'s, L: Lookup>(
    template: &Template,
    lookup: &L,
    scope: L::Scope,
    flags: Flags,
    scratch: &'s mut Scratch<L::Scope>,
    output: &mut Vec<u8>,
    trace: &mut TraceSlot<'_>,
) -> Result<ExpandOutcome<'s>, ExpandError> {
    output.clear();
    scratch.clear();
    let mut steps = 0u32;
    let mut fixes = Fixes::default();
    let mut trace_depth = 0u32;
    let root_ctx = Context {
        src: ProgramSource::Static,
        scope,
        locals_start: 0,
        locals_len: 0,
        flags,
        depth: 0,
    };
    let result = run_expand_loop(
        template,
        lookup,
        root_ctx,
        scratch,
        &mut steps,
        &mut fixes,
        &mut trace_depth,
        trace,
    );
    match result {
        Ok(span) => {
            if !scratch.needed_facts.is_empty() {
                output.clear();
                return Ok(ExpandOutcome::NeedFacts {
                    facts: &scratch.needed_facts,
                    steps,
                });
            }
            if let Some(span) = span {
                output.extend_from_slice(span.slice(&scratch.work_bytes));
            }
            Ok(ExpandOutcome::Done(ExpandReport { fixes, steps }))
        }
        Err(ExpandError::Outside(_)) if !scratch.needed_facts.is_empty() => {
            output.clear();
            Ok(ExpandOutcome::NeedFacts {
                facts: &scratch.needed_facts,
                steps,
            })
        }
        Err(ExpandError::StepLimitExceeded { limit }) => {
            trace_step_limit(trace_depth, limit, trace);
            Err(ExpandError::StepLimitExceeded { limit })
        }
        Err(err) => Err(err),
    }
}

/// Expand a compiled [`Template`] into `output` using `lookup`.
///
/// Both `output` and `scratch` are cleared at the start of every call.
/// Reusing them across expansions avoids allocations once their capacities are
/// warm.
///
/// On [`ExpandOutcome::Done`], `output` holds the expanded bytes. On
/// [`ExpandOutcome::NeedFacts`], `output` is cleared and the returned slice
/// borrows up to [`NEEDED_FACTS_MAX`] unique [`NeededFact`] requests from
/// `scratch`; supply those facts and call `expand` again.
///
/// # Example
///
/// ```
/// use multiplexer_format::{
///     ExpandOutcome, Flags, Scratch, Template, expand,
/// };
/// # use multiplexer_format::{
/// #     ClientQuery, Locals, Lookup, LookupMode, LoopKind, LoopRowSink,
/// #     ObjectKind, SortCriteria, TimeZone, Value, ValueBuf,
/// # };
/// # struct Empty;
/// # impl Lookup for Empty {
/// #     type Scope = ();
/// #     fn lookup<'a>(
/// #         &'a self,
/// #         (): (),
/// #         _: LookupMode,
/// #         _: &'a Locals<'a>,
/// #         _: &[u8],
/// #         _: &mut ValueBuf<'_>,
/// #     ) -> Value<'a> {
/// #         Value::Missing
/// #     }
/// #     fn has_object(&self, (): (), _: ObjectKind) -> bool { false }
/// #     fn name_exists(&self, (): (), _: ObjectKind, _: &[u8]) -> bool {
/// #         false
/// #     }
/// #     fn client_query<'a>(
/// #         &'a self,
/// #         (): (),
/// #         _: ClientQuery,
/// #         _: &[u8],
/// #     ) -> &'a [u8] {
/// #         b""
/// #     }
/// #     fn theme_colour(&self, (): (), _: u32) -> Option<i32> { None }
/// #     fn loop_rows(
/// #         &self,
/// #         (): (),
/// #         _: LoopKind,
/// #         _: SortCriteria,
/// #         _: &mut LoopRowSink<'_, ()>,
/// #     ) {}
/// #     fn now_seconds(&self) -> i64 { 0 }
/// #     fn time_zone(&self) -> Option<TimeZone<'_>> { Some(TimeZone::UTC) }
/// #     fn origin_ms(&self) -> u64 { 0 }
/// # }
///
/// let tpl = Template::compile(b"#{e|+|:2,3}")?;
/// let mut scratch = Scratch::new();
/// let mut out = Vec::new();
/// let outcome = expand(
///     &tpl, &Empty, (), Flags::PLAIN, &mut scratch, &mut out,
/// )?;
/// assert!(matches!(outcome, ExpandOutcome::Done(_)));
/// assert_eq!(out, b"5");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// Returns [`ExpandError`] and leaves `output` empty if expansion hits a step
/// limit ([`FORMAT_STEP_LIMIT`] or [`REGEX_MATCH_BUDGET`]), an output or table
/// cap, a dynamic compile limit, an unhandled operation ([`OutsideReason`]),
/// or an internal buffer index overflow.
///
/// [`REGEX_MATCH_BUDGET`]: crate::REGEX_MATCH_BUDGET
pub fn expand<'s, L: Lookup>(
    template: &Template,
    lookup: &L,
    scope: L::Scope,
    flags: Flags,
    scratch: &'s mut Scratch<L::Scope>,
    output: &mut Vec<u8>,
) -> Result<ExpandOutcome<'s>, ExpandError> {
    let mut no_trace = TraceSlot(None);
    expand_with_trace(
        template,
        lookup,
        scope,
        flags,
        scratch,
        output,
        &mut no_trace,
    )
}

/// Compile and expand `input` while recording tmux-style `#` trace lines.
///
/// Matches tmux's `display-message -v` trace output: each entry appended to
/// `trace_out` starts with `#` followed by depth indentation. Both `output`
/// and `trace_out` are cleared at the start of every call.
///
/// On [`ExpandOutcome::NeedFacts`], `output` is cleared and `trace_out` holds
/// the lines emitted before the first missing fact. On
/// [`ExpandError::StepLimitExceeded`], `output` is cleared and `trace_out`
/// retains the trace up to its final `#reached step limit (...)` line. Any
/// other error clears both `output` and `trace_out`.
///
/// # Example
///
/// ```
/// use multiplexer_format::{ExpandOutcome, Flags, Scratch, expand_verbose};
/// # use multiplexer_format::{
/// #     ClientQuery, Locals, Lookup, LookupMode, LoopKind, LoopRowSink,
/// #     ObjectKind, SortCriteria, TimeZone, Value, ValueBuf,
/// # };
/// # struct Empty;
/// # impl Lookup for Empty {
/// #     type Scope = ();
/// #     fn lookup<'a>(
/// #         &'a self,
/// #         (): (),
/// #         _: LookupMode,
/// #         _: &'a Locals<'a>,
/// #         _: &[u8],
/// #         _: &mut ValueBuf<'_>,
/// #     ) -> Value<'a> {
/// #         Value::Missing
/// #     }
/// #     fn has_object(&self, (): (), _: ObjectKind) -> bool { false }
/// #     fn name_exists(&self, (): (), _: ObjectKind, _: &[u8]) -> bool {
/// #         false
/// #     }
/// #     fn client_query<'a>(
/// #         &'a self,
/// #         (): (),
/// #         _: ClientQuery,
/// #         _: &[u8],
/// #     ) -> &'a [u8] {
/// #         b""
/// #     }
/// #     fn theme_colour(&self, (): (), _: u32) -> Option<i32> { None }
/// #     fn loop_rows(
/// #         &self,
/// #         (): (),
/// #         _: LoopKind,
/// #         _: SortCriteria,
/// #         _: &mut LoopRowSink<'_, ()>,
/// #     ) {}
/// #     fn now_seconds(&self) -> i64 { 0 }
/// #     fn time_zone(&self) -> Option<TimeZone<'_>> { Some(TimeZone::UTC) }
/// #     fn origin_ms(&self) -> u64 { 0 }
/// # }
///
/// let mut scratch = Scratch::new();
/// let mut out = Vec::new();
/// let mut trace = Vec::new();
/// let outcome = expand_verbose(
///     b"#{l:hi}",
///     &Empty,
///     (),
///     Flags::PLAIN,
///     &mut scratch,
///     &mut out,
///     &mut trace,
/// )?;
/// assert!(matches!(outcome, ExpandOutcome::Done(_)));
/// assert_eq!(out, b"hi");
/// assert_eq!(
///     trace.last().map(Vec::as_slice),
///     Some(b"# result is: hi".as_slice()),
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// Returns [`ExpandError`] for the same reasons as [`expand`], when compiling
/// `input` hits a [`CompileError`] (with work exhaustion mapped to
/// [`ExpandError::StepLimitExceeded`]), or when trace logging exceeds
/// [`TRACE_LINES_MAX`] lines or [`TRACE_BYTES_MAX`] bytes.
pub fn expand_verbose<'s, L: Lookup>(
    input: &[u8],
    lookup: &L,
    scope: L::Scope,
    flags: Flags,
    scratch: &'s mut Scratch<L::Scope>,
    output: &mut Vec<u8>,
    trace_out: &mut Vec<Vec<u8>>,
) -> Result<ExpandOutcome<'s>, ExpandError> {
    output.clear();
    trace_out.clear();
    let template = match Template::compile_verbose(input) {
        Ok(template) => template,
        Err(CompileError::WorkLimitExceeded { max }) => {
            let mut trace = TraceSlot(Some(VecTrace {
                lines: trace_out,
                total_bytes: 0,
                suppressed: false,
            }));
            trace_step_limit(0, max, &mut trace);
            return Err(ExpandError::StepLimitExceeded { limit: max });
        }
        Err(other) => return Err(ExpandError::CompileLimitExceeded(other)),
    };
    let mut trace = TraceSlot(Some(VecTrace {
        lines: trace_out,
        total_bytes: 0,
        suppressed: false,
    }));
    let res = expand_with_trace(&template, lookup, scope, flags, scratch, output, &mut trace);
    if !matches!(
        res,
        Ok(ExpandOutcome::Done(_) | ExpandOutcome::NeedFacts { .. })
            | Err(ExpandError::StepLimitExceeded { .. })
    ) {
        trace_out.clear();
    }
    res
}

#[cfg(test)]
mod trace_limit_tests {
    use super::*;
    use crate::types::RowKind;

    struct OversizedLookup {
        huge: Vec<u8>,
    }

    impl Lookup for OversizedLookup {
        type Scope = u32;

        fn lookup<'a>(
            &'a self,
            _scope: Self::Scope,
            _mode: LookupMode,
            _locals: &'a Locals<'a>,
            name: &[u8],
            _out: &mut ValueBuf<'_>,
        ) -> Value<'a> {
            if name == b"session_id" {
                Value::Text(&self.huge)
            } else {
                Value::Missing
            }
        }

        fn has_object(&self, _scope: Self::Scope, _kind: ObjectKind) -> bool {
            true
        }

        fn name_exists(&self, _scope: Self::Scope, _kind: ObjectKind, _name: &[u8]) -> bool {
            false
        }

        fn client_query<'a>(&'a self, _: Self::Scope, _: ClientQuery, _: &[u8]) -> &'a [u8] {
            b""
        }

        fn theme_colour(&self, _scope: Self::Scope, _index: u32) -> Option<i32> {
            None
        }

        fn loop_rows(
            &self,
            _scope: Self::Scope,
            kind: LoopKind,
            _sort: SortCriteria,
            sink: &mut LoopRowSink<'_, u32>,
        ) {
            if kind == LoopKind::Sessions {
                let _ = sink.push_row(0, RowKind::Ordinary, 0);
            }
        }

        fn now_seconds(&self) -> i64 {
            0
        }

        fn time_zone(&self) -> Option<TimeZone<'_>> {
            None
        }

        fn origin_ms(&self) -> u64 {
            0
        }
    }

    #[test]
    fn trace_loop_row_checks_limit_without_copying_oversized_text() {
        let lookup = OversizedLookup {
            huge: vec![b'z'; TRACE_BYTES_MAX as usize + 128],
        };
        let mut scratch = Scratch::new();
        let mut out = Vec::new();
        let mut trace = Vec::new();
        let err = expand_verbose(
            b"#{S:x}",
            &lookup,
            0,
            Flags::default(),
            &mut scratch,
            &mut out,
            &mut trace,
        );
        assert_eq!(
            err,
            Err(ExpandError::OutputLimitExceeded {
                max: TRACE_BYTES_MAX,
            })
        );
        assert_eq!(scratch.temp_bytes.capacity(), 0);
        assert!(trace.is_empty());
    }
}
