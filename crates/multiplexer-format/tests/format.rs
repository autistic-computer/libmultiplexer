use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use multiplexer_format::{
    COMPILE_REPLACEMENTS_MAX, COMPILE_WORK_MAX, CharacterInfo, ClientQuery, CompileError,
    ExpandError, ExpandOutcome, FORMAT_STEP_LIMIT, FUZZY_COLUMNS_MAX, Fix, Flags,
    LOOKUP_VALUE_BYTES_MAX, LOOP_ENTRIES_MAX, LOOP_ROWS_MAX, Locals, Lookup, LookupMode, LoopKind,
    LoopRowSink, NEEDED_FACTS_MAX, NeededFact, OUTPUT_BYTES_MAX, ObjectKind, OutsideReason,
    PaneFact, PaneId, REGEX_MATCH_BUDGET, RowKind, Scratch, SortCriteria, SortDirection,
    TEMPLATE_BYTES_MAX, TRACE_BYTES_MAX, Template, TimeZone, Value, ValueBuf, expand,
    expand_verbose,
};

struct TestScope {
    vars: BTreeMap<Vec<u8>, Vec<u8>>,
    times: BTreeMap<Vec<u8>, i64>,
    has_session: bool,
    has_window: bool,
    has_pane: bool,
    index: u32,
    windows: Vec<(u32, bool)>,
    windows_rev: Vec<(u32, bool)>,
    sessions: Vec<(u32, bool)>,
}

impl TestScope {
    fn new() -> Self {
        Self {
            vars: BTreeMap::new(),
            times: BTreeMap::new(),
            has_session: true,
            has_window: true,
            has_pane: true,
            index: 0,
            windows: Vec::new(),
            windows_rev: Vec::new(),
            sessions: Vec::new(),
        }
    }

    fn var(mut self, name: &[u8], value: &[u8]) -> Self {
        self.vars.insert(name.to_vec(), value.to_vec());
        self
    }

    fn time_var(mut self, name: &[u8], seconds: i64) -> Self {
        self.times.insert(name.to_vec(), seconds);
        self
    }
}

struct TestLookup {
    scopes: Vec<TestScope>,
    now: i64,
    zone_offset: i64,
    zone_name: Vec<u8>,
}

impl TestLookup {
    fn single(scope: TestScope) -> Self {
        Self {
            scopes: vec![scope],
            now: 1_704_067_261,
            zone_offset: 0,
            zone_name: b"UTC".to_vec(),
        }
    }
}

impl Lookup for TestLookup {
    type Scope = u32;

    fn lookup<'a>(
        &'a self,
        scope: Self::Scope,
        _mode: LookupMode,
        locals: &'a Locals<'a>,
        name: &[u8],
        _out: &mut ValueBuf<'_>,
    ) -> Value<'a> {
        if let Some(val) = locals.get(name) {
            return Value::Text(val);
        }
        let Some(sc) = self.scopes.get(scope as usize) else {
            return Value::Missing;
        };
        if let Some(&secs) = sc.times.get(name) {
            return Value::Time(secs);
        }
        if let Some(val) = sc.vars.get(name) {
            return Value::Text(val);
        }
        Value::Missing
    }

    fn has_object(&self, scope: Self::Scope, kind: ObjectKind) -> bool {
        let Some(sc) = self.scopes.get(scope as usize) else {
            return false;
        };
        match kind {
            ObjectKind::Session => sc.has_session,
            ObjectKind::Window => sc.has_window,
            ObjectKind::Pane => sc.has_pane,
        }
    }

    fn name_exists(&self, _scope: Self::Scope, _kind: ObjectKind, _name: &[u8]) -> bool {
        false
    }

    fn client_query<'a>(
        &'a self,
        _scope: Self::Scope,
        _query: ClientQuery,
        _name: &[u8],
    ) -> &'a [u8] {
        b""
    }

    fn theme_colour(&self, _scope: Self::Scope, _index: u32) -> Option<i32> {
        None
    }

    fn loop_rows(
        &self,
        scope: Self::Scope,
        kind: LoopKind,
        sort: SortCriteria,
        sink: &mut LoopRowSink<'_, Self::Scope>,
    ) {
        let Some(sc) = self.scopes.get(scope as usize) else {
            return;
        };
        let list: &[(u32, bool)] = match kind {
            LoopKind::Windows => match sort.direction {
                SortDirection::Descending if !sc.windows_rev.is_empty() => &sc.windows_rev,
                _ => &sc.windows,
            },
            LoopKind::Sessions => &sc.sessions,
            _ => &[],
        };
        for &(id, current) in list {
            let idx = self.scopes.get(id as usize).map_or(0, |s| s.index);
            let row_kind = if current {
                RowKind::Current
            } else {
                RowKind::Ordinary
            };
            sink.push_row(id, row_kind, idx);
        }
    }

    fn now_seconds(&self) -> i64 {
        self.now
    }

    fn time_zone(&self) -> Option<TimeZone<'_>> {
        Some(TimeZone {
            offset_seconds: self.zone_offset,
            abbreviation: &self.zone_name,
        })
    }

    fn origin_ms(&self) -> u64 {
        0
    }

    fn character_info(&self, code_point: u32) -> Option<CharacterInfo> {
        if code_point > 127 {
            return None;
        }
        let b = u8::try_from(code_point).ok()?;
        let lower = u32::from(b.to_ascii_lowercase());
        let upper = u32::from(b.to_ascii_uppercase());
        let mut classes = 0u32;
        if b.is_ascii_alphanumeric() {
            classes |= 0x0001;
        }
        if b.is_ascii_alphabetic() {
            classes |= 0x0002;
        }
        if b == b' ' || b == b'\t' {
            classes |= 0x0004;
        }
        if b.is_ascii_control() {
            classes |= 0x0008;
        }
        if b.is_ascii_digit() {
            classes |= 0x0010;
        }
        if b.is_ascii_graphic() {
            classes |= 0x0020;
        }
        if b.is_ascii_lowercase() {
            classes |= 0x0040;
        }
        if b.is_ascii_graphic() || b == b' ' {
            classes |= 0x0080;
        }
        if b.is_ascii_punctuation() {
            classes |= 0x0100;
        }
        if b.is_ascii_whitespace() {
            classes |= 0x0200;
        }
        if b.is_ascii_uppercase() {
            classes |= 0x0400;
        }
        if b.is_ascii_hexdigit() {
            classes |= 0x0800;
        }
        Some(CharacterInfo {
            lower,
            upper,
            classes,
        })
    }
}

fn eval_with_steps(
    lookup: &TestLookup,
    fmt: &[u8],
) -> Result<(Vec<u8>, Vec<Fix>, u32), ExpandError> {
    let tpl = Template::compile(fmt).expect("compile");
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    let outcome = expand(&tpl, lookup, 0, Flags::default(), &mut scratch, &mut out)?;
    let ExpandOutcome::Done(report) = outcome else {
        panic!("unexpected NeedFacts outcome");
    };
    Ok((out, report.fixes.iter().collect(), report.steps))
}

fn eval_bytes(lookup: &TestLookup, fmt: &[u8]) -> Result<(Vec<u8>, Vec<Fix>), ExpandError> {
    let (out, fixes, _) = eval_with_steps(lookup, fmt)?;
    Ok((out, fixes))
}

#[test]
fn fix_reentrant_loop_static_array() {
    let mut root = TestScope::new();
    root.windows = vec![(1, true), (2, false)];
    root.windows_rev = vec![(2, false), (1, true)];
    let mut w0 = TestScope::new().var(b"window_index", b"0");
    w0.index = 0;
    w0.windows = vec![(1, true), (2, false)];
    w0.windows_rev = vec![(2, false), (1, true)];
    let mut w1 = TestScope::new().var(b"window_index", b"1");
    w1.index = 1;
    w1.windows = vec![(1, true), (2, false)];
    w1.windows_rev = vec![(2, false), (1, true)];
    let lookup = TestLookup {
        scopes: vec![root, w0, w1],
        now: 1_704_067_261,
        zone_offset: 0,
        zone_name: b"UTC".to_vec(),
    };
    let (out, fixes) = eval_bytes(&lookup, b"#{W:#I(#{Wr:#I}) }").expect("expand");
    assert_eq!(out, b"0(10) 1(10) ");
    assert_eq!(fixes, vec![Fix::ReentrantLoopStaticArray]);
}

#[test]
fn fix_strip_drops_trailing_hash() {
    let lookup = TestLookup::single(
        TestScope::new()
            .var(b"@ts", b"1704110400")
            .var(b"@df", b"%Y##,%m#"),
    );
    let (out, fixes) = eval_bytes(&lookup, b"#{t/f/#{@df}/:@ts}").expect("expand");
    assert_eq!(out, b"2024,01#");
    assert_eq!(fixes, vec![Fix::StripDropsTrailingHash]);

    let (clean, clean_fixes) = eval_bytes(&lookup, b"#{t/f/%Y##,%m/:@ts}").expect("expand");
    assert_eq!(clean, b"2024,01");
    assert!(clean_fixes.is_empty());
}

#[test]
fn binary64_exact_cases() {
    let lookup = TestLookup::single(TestScope::new());
    let cases: &[(&[u8], &[u8])] = &[
        (b"#{e|+|f|17|:0.1,0.2}", b"0.30000000000000004"),
        (b"#{e|*|f|:1e308,10}", b"inf"),
        (b"#{e|*|f|:-0.0,1}", b"-0.00"),
        (b"#{e|m|f|:-7,2}", b"-1.00"),
        (b"#{e|+|f|0|:2.5,0} #{e|+|f|0|:3.5,0}", b"2 4"),
        (b"#{e|-|f|:-NaN(42),1}", b"-nan"),
        (b"#{e|+|f|:0x1.8p3,0}", b"12.00"),
        (b"x#{e|+|f|:12junk,1}y", b"xy"),
        (b"#{e|==|f|:0,1e-9}/#{e|!=|f|:0,1e-9}", b"0.00/0.00"),
        (
            b"#{e|/|:-7,2}/#{e|%|:-7,2}/#{e|%|:7,0}",
            b"-3/-1/-9223372036854775808",
        ),
    ];
    for &(fmt, expected) in cases {
        let (out, fixes) = eval_bytes(&lookup, fmt).expect("expand");
        assert_eq!(out, expected);
        assert!(fixes.is_empty());
    }
}

#[test]
fn strftime_exact_cases() {
    let utc = TestLookup::single(
        TestScope::new()
            .time_var(b"leap", 1_709_197_443)
            .time_var(b"iso27", 1_798_761_843)
            .time_var(b"overflow", 67_767_976_233_532_800)
            .var(
                b"fmt_flags",
                b"%-d|%_H|%010Y|%^a|%##Z|%Ec|%Od|%_12m|%-5d|%5z|%05z|%O%|%5Q|%^q|%:z",
            ),
    );
    let (out1, _) = eval_bytes(
        &utc,
        b"#{t/f/%a|%A|%b|%B|%c|%C|%d|%D|%e|%F|%g|%G|%h|%H|%I|%j|%k|%l|%m|%M/:leap}",
    )
    .expect("expand");
    assert_eq!(
        out1,
        b"Thu|Thursday|Feb|February|Thu Feb 29 09:04:03 2024|20|29|02/29/24|29|2024-02-29|24|2024|Feb|09|09|060| 9| 9|02|04"
    );

    let (out2, _) = eval_bytes(&utc, b"#{t/f/#{fmt_flags}/:iso27}").expect("expand");
    assert_eq!(
        out2,
        b"1| 0|0000002027|FRI|utc|Fri Jan  1 00:04:03 2027|01|           1|    1|    +00000|0000+00000|%|  %5Q|%^Q|%:z"
    );

    let (out3, _) = eval_bytes(&utc, b"#{t/f/%Y %C %y %G %g %V/:overflow}").expect("expand");
    assert_eq!(out3, b"-2147483648 -21474837 48 -2147483648 52 01");

    let npt = TestLookup {
        scopes: vec![TestScope::new().time_var(b"t", 1_709_240_643)],
        now: 1_709_240_643,
        zone_offset: 20_700,
        zone_name: b"NPT".to_vec(),
    };
    let (out4, _) = eval_bytes(&npt, b"#{t/f/%F %T %z %Z %5z/:t}").expect("expand");
    assert_eq!(out4, b"2024-03-01 02:49:03 +0545 NPT     +00545");

    let err = eval_bytes(&utc, b"#{t/f/pre%600Y/:leap}");
    assert_eq!(
        err,
        Err(ExpandError::Outside(OutsideReason::UnspecifiedTimeRender))
    );
}

#[test]
fn nesting_repeat_step_limits_and_buffer_reuse() {
    let lookup = TestLookup::single(
        TestScope::new()
            .var(b"self", b"pre#{E:self}post")
            .var(b"word", b"Ababa")
            .var(b"path", b"/one/two/file.txt")
            .time_var(b"ts", 1_704_067_200),
    );
    let (nested, _) = eval_bytes(&lookup, b"#{E:self}").expect("expand");
    let mut expected_nested = Vec::new();
    for _ in 0..99 {
        expected_nested.extend_from_slice(b"pre");
    }
    for _ in 0..99 {
        expected_nested.extend_from_slice(b"post");
    }
    assert_eq!(nested, expected_nested);

    let (rep_ok, _) = eval_bytes(&lookup, b"#{R:a,10000}").expect("expand");
    assert_eq!(rep_ok.len(), 10_000);
    let (rep_over, _) = eval_bytes(&lookup, b"#{R:a,10001}").expect("expand");
    assert!(rep_over.is_empty());

    let (pad_ok, _) = eval_bytes(&lookup, b"#{p10000:#{l:x}}").expect("expand");
    assert_eq!(pad_ok.len(), 10_000);
    let (pad_over, _) = eval_bytes(&lookup, b"#{p10001:#{l:x}}").expect("expand");
    assert_eq!(pad_over, b"x");

    let mut root = TestScope::new();
    let mut row = TestScope::new();
    let hundred: Vec<(u32, bool)> = (0..100).map(|_| (1, false)).collect();
    root.sessions = hundred.clone();
    row.windows = hundred.clone();
    row.sessions = hundred;
    let big_lookup = TestLookup {
        scopes: vec![root, row],
        now: 1_704_067_261,
        zone_offset: 0,
        zone_name: b"UTC".to_vec(),
    };
    let step_err = eval_bytes(&big_lookup, b"#{S:#{W:#{S:x}}}");
    assert_eq!(
        step_err,
        Err(ExpandError::StepLimitExceeded {
            limit: FORMAT_STEP_LIMIT
        })
    );

    let tpl = Template::compile(
        b"#{b:path}|#{s/(a+)(b+)/\\2-\\1/i:word}|#{e|+|f|2:1.5,2.25}|#{t/f/%F/:ts}|#{p6:#{l:hi}}",
    )
    .expect("compile");
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    expand(&tpl, &lookup, 0, Flags::default(), &mut scratch, &mut out).expect("warmup");
    assert_eq!(out, b"file.txt|b-Ab-aa|3.75|2024-01-01|hi    ");
    let cap_after_warmup = out.capacity();
    let scratch_after_warmup = format!("{scratch:?}");
    for _ in 0..20 {
        expand(&tpl, &lookup, 0, Flags::default(), &mut scratch, &mut out).expect("repeat");
        assert_eq!(out, b"file.txt|b-Ab-aa|3.75|2024-01-01|hi    ");
    }
    assert_eq!(out.capacity(), cap_after_warmup);
    assert_eq!(format!("{scratch:?}"), scratch_after_warmup);
}

#[test]
fn uncovered_and_modifiers_exact() {
    let lookup = TestLookup::single(
        TestScope::new()
            .var(b"shell", b"a b#c]")
            .var(b"path", b"/one/two/file.txt"),
    );
    assert_eq!(
        eval_bytes(&lookup, b"#(echo hi)"),
        Err(ExpandError::Outside(OutsideReason::Job))
    );
    assert_eq!(
        eval_bytes(&lookup, b"#{C:needle}"),
        Err(ExpandError::Outside(OutsideReason::PaneSearch))
    );

    let tpl = Template::compile(b"#(echo hi)").expect("compile");
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    let flags = Flags {
        no_jobs: true,
        ..Flags::default()
    };
    expand(&tpl, &lookup, 0, flags, &mut scratch, &mut out).expect("no_jobs");
    assert!(out.is_empty());

    let (mods, fixes) = eval_bytes(
        &lookup,
        b"#{b:path}|#{d:path}|#{q:shell}|#{qe:shell}|#{c:red}|#{m/r:^a(b+)c$,abbbc}|#{m/ri:foo,FOO}|#{m/r:(a)\\1,aa}",
    )
    .expect("modifiers");
    assert_eq!(mods, b"file.txt|/one/two|a\\ b\\#c]|a b##c]|800000|1|1|1");
    assert!(fixes.is_empty());
}

#[test]
fn fix1_regex_arena_node_limit() {
    let mut big_pat = b"(^a)".to_vec();
    for _ in 0..15 {
        let mut next = b"(".to_vec();
        next.extend_from_slice(&big_pat);
        next.extend_from_slice(b"{2})");
        big_pat = next;
    }
    let lookup = TestLookup::single(
        TestScope::new()
            .var(b"small_pat", b"((^a){2}){2}")
            .var(b"big_pat", &big_pat),
    );
    let (small, fixes) = eval_bytes(&lookup, b"#{m/r:#{small_pat},aaaa}").expect("small");
    assert_eq!(small, b"1");
    assert!(fixes.is_empty());

    let err = eval_bytes(&lookup, b"#{m/r:#{big_pat},a}");
    assert_eq!(err, Err(ExpandError::Outside(OutsideReason::Regex)));

    let mut ref_pat = b"(^a)".to_vec();
    for _ in 0..8 {
        let mut next = b"(".to_vec();
        next.extend_from_slice(&ref_pat);
        next.extend_from_slice(b"{1,2})");
        ref_pat = next;
    }
    ref_pat.extend_from_slice(b"{1,2}\\1\\2\\3\\4\\5\\6\\7\\8\\9");
    let ref_lookup =
        TestLookup::single(TestScope::new().var(b"ref_pat", &ref_pat).var(b"s", b"aa"));
    let ref_err = eval_bytes(&ref_lookup, b"#{m/r:#{ref_pat},aa}");
    assert_eq!(ref_err, Err(ExpandError::Outside(OutsideReason::Regex)));
}

#[test]
fn fix2_regex_shared_match_budget_and_step_accounting() {
    let subj = vec![b'a'; 1_000];
    let short_subj = b"aaaaab".to_vec();
    let mut long_subj = vec![b'a'; 100];
    long_subj.push(b'b');
    let lookup = TestLookup::single(
        TestScope::new()
            .var(b"pat", b"a{1,30}b")
            .var(b"subj", &subj)
            .var(b"short_subj", &short_subj)
            .var(b"long_subj", &long_subj),
    );
    let err = eval_bytes(&lookup, b"#{m/r:#{pat},#{subj}}");
    assert_eq!(
        err,
        Err(ExpandError::StepLimitExceeded {
            limit: REGEX_MATCH_BUDGET,
        })
    );

    let (short_out, _, short_steps) =
        eval_with_steps(&lookup, b"#{m/r:a+b,#{short_subj}}").expect("short");
    let (long_out, _, long_steps) =
        eval_with_steps(&lookup, b"#{m/r:a+b,#{long_subj}}").expect("long");
    assert_eq!(short_out, b"1");
    assert_eq!(long_out, b"1");
    assert!(long_steps >= short_steps + 90);
}

#[test]
fn fix3_regex_substitution_checks_output_limit_before_append() {
    let rep_big = vec![b'x'; 100_000];
    let subj_big = vec![b'b'; 200];
    let lookup = TestLookup::single(
        TestScope::new()
            .var(b"rep_big", &rep_big)
            .var(b"subj_big", &subj_big)
            .var(b"rep", b"xy")
            .var(b"subj", b"bb"),
    );
    let (small, fixes) = eval_bytes(&lookup, b"#{s/a*/#{rep}/:subj}").expect("small sub");
    assert_eq!(small, b"bxybxy");
    assert!(fixes.is_empty());

    let err = eval_bytes(&lookup, b"#{s/a*/#{rep_big}/:subj_big}");
    assert_eq!(
        err,
        Err(ExpandError::OutputLimitExceeded {
            max: OUTPUT_BYTES_MAX,
        })
    );
}

#[test]
fn fix4_reentrant_loop_fix_only_when_tmux_differs() {
    let mut one_root = TestScope::new();
    one_root.windows = vec![(1, true)];
    let mut one_w0 = TestScope::new().var(b"window_index", b"0");
    one_w0.windows = vec![(1, true)];
    one_w0.windows_rev = vec![(1, true)];
    let one_lookup = TestLookup {
        scopes: vec![one_root, one_w0],
        now: 1_704_067_261,
        zone_offset: 0,
        zone_name: b"UTC".to_vec(),
    };
    let (out_one, fixes_one) = eval_bytes(&one_lookup, b"#{W:#I(#{Wr:#I})}").expect("one");
    assert_eq!(out_one, b"0(0)");
    assert!(fixes_one.is_empty());

    let mut root = TestScope::new();
    root.windows = vec![(1, true), (2, false)];
    root.sessions = vec![(1, true), (2, false)];
    let mut w0 = TestScope::new()
        .var(b"window_index", b"0")
        .var(b"session_name", b"s0");
    w0.windows = vec![(1, true), (2, false)];
    w0.windows_rev = vec![(2, false), (1, true)];
    w0.sessions = vec![(3, false)];
    let mut w1 = TestScope::new()
        .var(b"window_index", b"1")
        .var(b"session_name", b"s1");
    w1.windows = vec![(1, true), (2, false)];
    w1.windows_rev = vec![(2, false), (1, true)];
    w1.sessions = vec![(1, true), (2, false)];
    let mut other = TestScope::new()
        .var(b"window_index", b"9")
        .var(b"session_name", b"s9");
    other.windows = vec![(3, true)];
    let lookup = TestLookup {
        scopes: vec![root, w0, w1, other],
        now: 1_704_067_261,
        zone_offset: 0,
        zone_name: b"UTC".to_vec(),
    };

    let (same_out, same_fixes) = eval_bytes(&lookup, b"#{W:#I(#{W:#I}) }").expect("same");
    assert_eq!(same_out, b"0(01) 1(01) ");
    assert!(same_fixes.is_empty());

    let (last_out, last_fixes) =
        eval_bytes(&lookup, b"#{W:#I#{?loop_last_flag,(#{Wr:#I}),} }").expect("last");
    assert_eq!(last_out, b"0 1(10) ");
    assert!(last_fixes.is_empty());

    let (restored_out, restored_fixes) =
        eval_bytes(&lookup, b"#{W:#I(#{Wr:#I})#{W:} }").expect("restored");
    assert_eq!(restored_out, b"0(10) 1(10) ");
    assert!(restored_fixes.is_empty());

    let (sess_out, sess_fixes) =
        eval_bytes(&lookup, b"#{S:#S(#{?loop_index,,#{S:#S}}) }").expect("sess");
    assert_eq!(sess_out, b"s0(s9) s1() ");
    assert!(sess_fixes.is_empty());

    let mut prev_root = TestScope::new();
    prev_root.windows = vec![(1, true), (2, false)];
    let mut pw0 = TestScope::new().var(b"window_index", b"0");
    pw0.index = 0;
    pw0.windows = vec![(3, true)];
    let mut pw1 = TestScope::new().var(b"window_index", b"1");
    pw1.index = 1;
    let mut pw_other = TestScope::new().var(b"window_index", b"9");
    pw_other.index = 9;
    let prev_lookup = TestLookup {
        scopes: vec![prev_root, pw0, pw1, pw_other],
        now: 1_704_067_261,
        zone_offset: 0,
        zone_name: b"UTC".to_vec(),
    };
    let (prev_out, prev_fixes) =
        eval_bytes(&prev_lookup, b"#{W:#I/#{prev_window_index}/#{W:#I} }").expect("prev");
    assert_eq!(prev_out, b"0//9 1/0/ ");
    assert_eq!(prev_fixes, vec![Fix::ReentrantLoopStaticArray]);
}

struct NumericAndBufferedLookup {
    overflow_var: bool,
}

impl Lookup for NumericAndBufferedLookup {
    type Scope = u32;

    fn lookup<'a>(
        &'a self,
        _scope: Self::Scope,
        _mode: LookupMode,
        locals: &'a Locals<'a>,
        name: &[u8],
        out: &mut ValueBuf<'_>,
    ) -> Value<'a> {
        if let Some(val) = locals.get(name) {
            return Value::Text(val);
        }
        match name {
            b"borrowed" => Value::Text(b"/dir/file.rs"),
            b"pane_id" => {
                let _ = write!(out, "%{}", 42u32);
                Value::Buffered
            }
            b"window_index" => Value::Unsigned(7),
            b"session_name" => {
                out.push_bytes(b"sess-");
                out.push_i64(-3);
                Value::Buffered
            }
            b"neg" => Value::Signed(-42),
            b"zero_s" => Value::Signed(0),
            b"zero_u" => Value::Unsigned(0),
            b"big_u" => Value::Unsigned(9_876_543_210),
            b"max_u" => Value::Unsigned(u64::MAX),
            b"ts_signed" => Value::Signed(1_704_067_200),
            b"ts_unsigned" => Value::Unsigned(1_704_067_200),
            b"ts_buf" => {
                out.push_bytes(b"1704067200");
                Value::Buffered
            }
            b"huge" if self.overflow_var => {
                let chunk = [b'z'; 4096];
                for _ in 0..=(LOOKUP_VALUE_BYTES_MAX / 4096) {
                    if !out.push_bytes(&chunk) {
                        break;
                    }
                }
                Value::Buffered
            }
            _ => Value::Missing,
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
        _: Self::Scope,
        _: LoopKind,
        _: SortCriteria,
        _: &mut LoopRowSink<'_, u32>,
    ) {
    }

    fn now_seconds(&self) -> i64 {
        1_704_067_261
    }

    fn time_zone(&self) -> Option<TimeZone<'_>> {
        Some(TimeZone::UTC)
    }

    fn origin_ms(&self) -> u64 {
        0
    }
}

#[test]
fn fix5_and_fix10_lookup_buffered_and_numeric_values() {
    let lookup = NumericAndBufferedLookup { overflow_var: true };
    let tpl = Template::compile(
        b"#{b:borrowed}|#D|#I|#S|#{neg}|#{big_u}|#{?neg,Y,N}#{?zero_s,Y,N}#{?zero_u,Y,N}|#{t/f/%F/:ts_signed}|#{t/f/%F/:ts_unsigned}|#{t/f/%F/:ts_buf}|#{t/f/%F/:zero_s}|#{t/f/%F/:neg}|#{t/f/%F/:max_u}",
    )
    .expect("compile");
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    let outcome = expand(&tpl, &lookup, 0, Flags::default(), &mut scratch, &mut out).expect("ok");
    assert!(matches!(outcome, ExpandOutcome::Done(r) if r.fixes.is_empty()));
    assert_eq!(
        out,
        b"file.rs|%42|7|sess--3|-42|9876543210|YNN|2024-01-01|2024-01-01|2024-01-01|||"
    );

    let huge_tpl = Template::compile(b"#{huge}").expect("compile huge");
    let err = expand(
        &huge_tpl,
        &lookup,
        0,
        Flags::default(),
        &mut scratch,
        &mut out,
    );
    assert_eq!(
        err,
        Err(ExpandError::OutputLimitExceeded {
            max: LOOKUP_VALUE_BYTES_MAX,
        })
    );
}

struct FactLookup {
    facts: BTreeMap<(PaneId, PaneFact), Vec<u8>>,
    pane_count: u32,
}

impl Lookup for FactLookup {
    type Scope = u32;

    fn lookup<'a>(
        &'a self,
        scope: Self::Scope,
        _mode: LookupMode,
        locals: &'a Locals<'a>,
        name: &[u8],
        _out: &mut ValueBuf<'_>,
    ) -> Value<'a> {
        if let Some(val) = locals.get(name) {
            return Value::Text(val);
        }
        if let Some(fact) = PaneFact::from_name(name) {
            let pane = PaneId::new(scope);
            if let Some(val) = self.facts.get(&(pane, fact)) {
                return Value::Text(val);
            }
            return Value::NeedFact(NeededFact { pane, fact });
        }
        Value::Missing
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
        if kind == LoopKind::Panes {
            for id in 0..self.pane_count {
                sink.push_row(id, RowKind::Ordinary, id);
            }
        }
    }

    fn now_seconds(&self) -> i64 {
        1_704_067_200
    }

    fn time_zone(&self) -> Option<TimeZone<'_>> {
        Some(TimeZone::UTC)
    }

    fn origin_ms(&self) -> u64 {
        0
    }
}

#[test]
fn fix6_pane_facts_two_pass_and_batch_cap() {
    assert_eq!(
        PaneFact::from_name(b"pane_title"),
        Some(PaneFact::PaneTitle)
    );
    assert_eq!(PaneFact::PaneTitle.name(), b"pane_title");
    assert_eq!(PaneFact::from_name(b"session_name"), None);

    let tpl = Template::compile(
        b"#{pane_title}|#T|#{pane_current_command}|#{?pane_title,#{cursor_x},#{cursor_y}}",
    )
    .expect("compile");
    let mut lookup = FactLookup {
        facts: BTreeMap::new(),
        pane_count: 300,
    };
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    let pane = PaneId::new(7);

    let pass1 = expand(&tpl, &lookup, 7, Flags::default(), &mut scratch, &mut out).expect("pass1");
    assert!(out.is_empty());
    let ExpandOutcome::NeedFacts { facts, .. } = pass1 else {
        panic!("expected NeedFacts on pass1");
    };
    assert_eq!(
        facts,
        &[
            NeededFact {
                pane,
                fact: PaneFact::PaneTitle,
            },
            NeededFact {
                pane,
                fact: PaneFact::PaneCurrentCommand,
            },
            NeededFact {
                pane,
                fact: PaneFact::CursorY,
            },
        ]
    );

    lookup
        .facts
        .insert((pane, PaneFact::PaneTitle), b"vim".to_vec());
    lookup
        .facts
        .insert((pane, PaneFact::PaneCurrentCommand), b"nvim".to_vec());
    lookup
        .facts
        .insert((pane, PaneFact::CursorY), b"3".to_vec());

    let pass2 = expand(&tpl, &lookup, 7, Flags::default(), &mut scratch, &mut out).expect("pass2");
    assert!(out.is_empty());
    let ExpandOutcome::NeedFacts { facts, .. } = pass2 else {
        panic!("expected NeedFacts on pass2");
    };
    assert_eq!(
        facts,
        &[NeededFact {
            pane,
            fact: PaneFact::CursorX,
        }]
    );

    lookup
        .facts
        .insert((pane, PaneFact::CursorX), b"12".to_vec());
    let pass3 = expand(&tpl, &lookup, 7, Flags::default(), &mut scratch, &mut out).expect("pass3");
    assert!(matches!(pass3, ExpandOutcome::Done(r) if r.fixes.is_empty()));
    assert_eq!(out, b"vim|vim|nvim|12");

    let loop_tpl = Template::compile(b"#{P:#{pane_title}}").expect("compile loop");
    let empty_lookup = FactLookup {
        facts: BTreeMap::new(),
        pane_count: 300,
    };
    let capped = expand(
        &loop_tpl,
        &empty_lookup,
        0,
        Flags::default(),
        &mut scratch,
        &mut out,
    )
    .expect("capped");
    assert!(out.is_empty());
    let ExpandOutcome::NeedFacts { facts, .. } = capped else {
        panic!("expected capped NeedFacts");
    };
    assert_eq!(facts.len(), NEEDED_FACTS_MAX as usize);
    assert_eq!(facts[0].pane, PaneId::new(0));
    assert_eq!(facts[255].pane, PaneId::new(255));
}

#[test]
fn fix11_compile_sharing_and_bounds() {
    let mut nested_ns = b"a".to_vec();
    for _ in 0..40 {
        let mut next = b"#{Ns;==:".to_vec();
        next.extend_from_slice(&nested_ns);
        next.extend_from_slice(b",x}");
        nested_ns = next;
    }
    let lookup = TestLookup::single(TestScope::new());
    let (out_ns, fixes_ns) = eval_bytes(&lookup, &nested_ns).expect("nested Ns");
    assert_eq!(out_ns, b"0");
    assert!(fixes_ns.is_empty());

    let mut nested_cmp = b"#{N/x/;==:a,a}".to_vec();
    for _ in 0..39 {
        let mut next = b"#{N/x/;==:".to_vec();
        next.extend_from_slice(&nested_cmp);
        next.extend_from_slice(b",1}");
        nested_cmp = next;
    }
    let (out_cmp, _) = eval_bytes(&lookup, &nested_cmp).expect("nested cmp");
    assert_eq!(out_cmp, b"1");

    let mut many_repls = Vec::with_capacity((COMPILE_REPLACEMENTS_MAX as usize + 1) * 4);
    for _ in 0..=COMPILE_REPLACEMENTS_MAX {
        many_repls.extend_from_slice(b"#{a}");
    }
    assert_eq!(
        Template::compile(&many_repls).unwrap_err(),
        CompileError::StorageLimitExceeded {
            max: COMPILE_REPLACEMENTS_MAX,
        }
    );

    let mut deep_heavy = Vec::with_capacity(260_000);
    for _ in 0..300 {
        deep_heavy.extend_from_slice(b"#{");
    }
    deep_heavy.resize(deep_heavy.len() + 250_000, b'a');
    deep_heavy.resize(deep_heavy.len() + 300, b'}');
    assert_eq!(
        Template::compile(&deep_heavy).unwrap_err(),
        CompileError::WorkLimitExceeded {
            max: COMPILE_WORK_MAX,
        }
    );

    let dyn_lookup = TestLookup::single(
        TestScope::new()
            .var(b"many", &many_repls)
            .var(b"heavy", &deep_heavy),
    );
    assert_eq!(
        eval_bytes(&dyn_lookup, b"#{E:many}"),
        Err(ExpandError::CompileLimitExceeded(
            CompileError::StorageLimitExceeded {
                max: COMPILE_REPLACEMENTS_MAX,
            }
        ))
    );
    assert_eq!(
        eval_bytes(&dyn_lookup, b"#{E:heavy}"),
        Err(ExpandError::StepLimitExceeded {
            limit: FORMAT_STEP_LIMIT,
        })
    );
}

struct WideGlyphLookup {
    hay: Vec<u8>,
}

impl Lookup for WideGlyphLookup {
    type Scope = u32;

    fn lookup<'a>(
        &'a self,
        _scope: Self::Scope,
        _mode: LookupMode,
        _locals: &'a Locals<'a>,
        name: &[u8],
        _out: &mut ValueBuf<'_>,
    ) -> Value<'a> {
        if name == b"hay" {
            Value::Text(&self.hay)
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
        _: Self::Scope,
        _: LoopKind,
        _: SortCriteria,
        _: &mut LoopRowSink<'_, u32>,
    ) {
    }

    fn now_seconds(&self) -> i64 {
        0
    }

    fn time_zone(&self) -> Option<TimeZone<'_>> {
        Some(TimeZone::UTC)
    }

    fn origin_ms(&self) -> u64 {
        0
    }

    fn char_width(&self, _code_point: u32) -> Option<u32> {
        Some(100)
    }
}

#[test]
fn fix12_fuzzy_step_budget_and_column_bound() {
    let mut needle = b"'".to_vec();
    needle.resize(501, b'a');
    needle.push(b'b');
    let hay = vec![b'a'; 4_000];
    let lookup = TestLookup::single(
        TestScope::new()
            .var(b"needle", &needle)
            .var(b"hay", &hay)
            .var(b"small_hay", b"axb")
            .var(b"med_hay", &[b'x'; 200]),
    );
    let err = eval_bytes(&lookup, b"#{m/z:#{needle},#{hay}}");
    assert_eq!(
        err,
        Err(ExpandError::StepLimitExceeded {
            limit: FORMAT_STEP_LIMIT,
        })
    );

    let (ok_out, _, small_steps) =
        eval_with_steps(&lookup, b"#{m/z:ab,#{small_hay}}").expect("small fuzzy");
    let (miss_out, _, med_steps) =
        eval_with_steps(&lookup, b"#{m/z:ab,#{med_hay}}").expect("med fuzzy");
    assert_eq!(ok_out, b"1");
    assert_eq!(miss_out, b"0");
    assert!(med_steps > small_steps + 100);

    let wide = WideGlyphLookup {
        hay: "é".repeat(700).into_bytes(),
    };
    let tpl = Template::compile(b"#{m/p:\xc3\xa9,#{hay}}").expect("compile wide");
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    let col_err = expand(&tpl, &wide, 0, Flags::default(), &mut scratch, &mut out);
    assert_eq!(
        col_err,
        Err(ExpandError::OutputLimitExceeded {
            max: FUZZY_COLUMNS_MAX,
        })
    );
}

enum SinkMode {
    OutOfOrderInner,
    TooManyRows,
    TooManyEntries,
}

struct SinkTestLookup {
    mode: SinkMode,
    pre_user_opt_rejected: Cell<bool>,
    pre_entry_rejected: Cell<bool>,
}

impl Lookup for SinkTestLookup {
    type Scope = u32;

    fn lookup<'a>(
        &'a self,
        scope: Self::Scope,
        _mode: LookupMode,
        locals: &'a Locals<'a>,
        name: &[u8],
        _out: &mut ValueBuf<'_>,
    ) -> Value<'a> {
        if let Some(val) = locals.get(name) {
            return Value::Text(val);
        }
        match (scope, name) {
            (1, b"window_index") => Value::Unsigned(0),
            (2, b"window_index") => Value::Unsigned(1),
            _ => Value::Missing,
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
        scope: Self::Scope,
        kind: LoopKind,
        _sort: SortCriteria,
        sink: &mut LoopRowSink<'_, u32>,
    ) {
        match (&self.mode, kind) {
            (SinkMode::OutOfOrderInner, LoopKind::Windows) if scope == 0 => {
                assert!(sink.push_row(1, RowKind::Current, 0));
                assert!(sink.push_user_option(b"@tag", b"outer"));
                assert!(sink.push_row(2, RowKind::Ordinary, 1));
            }
            (SinkMode::OutOfOrderInner, LoopKind::Sessions) => {
                if !sink.push_user_option(b"@bad", b"corrupt") {
                    self.pre_user_opt_rejected.set(true);
                }
                if !sink.push_entry(b"bad", b"corrupt") {
                    self.pre_entry_rejected.set(true);
                }
                assert!(sink.push_row(scope, RowKind::Current, 0));
            }
            (SinkMode::TooManyRows, LoopKind::Windows) => {
                for i in 0..=LOOP_ROWS_MAX {
                    if !sink.push_row(1, RowKind::Ordinary, i) {
                        break;
                    }
                }
            }
            (SinkMode::TooManyEntries, LoopKind::Windows) => {
                assert!(sink.push_row(1, RowKind::Current, 0));
                for _ in 0..=LOOP_ENTRIES_MAX {
                    if !sink.push_entry(b"k", b"v") {
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    fn now_seconds(&self) -> i64 {
        0
    }

    fn time_zone(&self) -> Option<TimeZone<'_>> {
        Some(TimeZone::UTC)
    }

    fn origin_ms(&self) -> u64 {
        0
    }
}

#[test]
fn fix13_loop_row_sink_order_and_bounds() {
    let mut scratch = Scratch::new();
    let mut out = Vec::new();

    let order_lookup = SinkTestLookup {
        mode: SinkMode::OutOfOrderInner,
        pre_user_opt_rejected: Cell::new(false),
        pre_entry_rejected: Cell::new(false),
    };
    let tpl = Template::compile(b"#{W:#I:#{prev_@tag}:#{S:ok}|}").expect("compile");
    let outcome = expand(
        &tpl,
        &order_lookup,
        0,
        Flags::default(),
        &mut scratch,
        &mut out,
    )
    .expect("expand");
    assert!(matches!(outcome, ExpandOutcome::Done(r) if r.fixes.is_empty()));
    assert!(order_lookup.pre_user_opt_rejected.get());
    assert!(order_lookup.pre_entry_rejected.get());
    assert_eq!(out, b"0::ok|1:outer:ok|");

    let rows_lookup = SinkTestLookup {
        mode: SinkMode::TooManyRows,
        pre_user_opt_rejected: Cell::new(false),
        pre_entry_rejected: Cell::new(false),
    };
    let row_tpl = Template::compile(b"#{W:x}").expect("compile");
    assert_eq!(
        expand(
            &row_tpl,
            &rows_lookup,
            0,
            Flags::default(),
            &mut scratch,
            &mut out
        ),
        Err(ExpandError::OutputLimitExceeded { max: LOOP_ROWS_MAX })
    );

    let entries_lookup = SinkTestLookup {
        mode: SinkMode::TooManyEntries,
        pre_user_opt_rejected: Cell::new(false),
        pre_entry_rejected: Cell::new(false),
    };
    assert_eq!(
        expand(
            &row_tpl,
            &entries_lookup,
            0,
            Flags::default(),
            &mut scratch,
            &mut out
        ),
        Err(ExpandError::OutputLimitExceeded {
            max: LOOP_ENTRIES_MAX,
        })
    );
}

#[test]
fn fix14_checked_range_and_length_arithmetic() {
    let too_long = vec![b'a'; TEMPLATE_BYTES_MAX as usize + 1];
    assert_eq!(
        Template::compile(&too_long).unwrap_err(),
        CompileError::TemplateTooLong {
            len: TEMPLATE_BYTES_MAX as usize + 1,
            max: TEMPLATE_BYTES_MAX,
        }
    );

    let mut max_tpl = vec![b'a'; TEMPLATE_BYTES_MAX as usize - 4];
    max_tpl.extend_from_slice(b"#{x}");
    assert_eq!(max_tpl.len(), TEMPLATE_BYTES_MAX as usize);
    let lookup = TestLookup::single(TestScope::new().var(b"x", b"Z"));
    let (out, fixes) = eval_bytes(&lookup, &max_tpl).expect("max len template");
    assert_eq!(out.len(), TEMPLATE_BYTES_MAX as usize - 3);
    assert_eq!(out.last(), Some(&b'Z'));
    assert!(fixes.is_empty());
}

struct OverrideWidthLookup {
    overrides: Vec<(u32, u32)>,
}

impl Lookup for OverrideWidthLookup {
    type Scope = u32;

    fn lookup<'a>(
        &'a self,
        _scope: Self::Scope,
        _mode: LookupMode,
        _locals: &'a Locals<'a>,
        _name: &[u8],
        _out: &mut ValueBuf<'_>,
    ) -> Value<'a> {
        Value::Missing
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
        _kind: LoopKind,
        _sort: SortCriteria,
        _sink: &mut LoopRowSink<'_, u32>,
    ) {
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

    fn char_width_override(&self, code_point: u32) -> Option<u32> {
        self.overrides
            .iter()
            .rev()
            .find(|&&(cp, _)| cp == code_point)
            .map(|&(_, width)| width)
    }
}

#[test]
fn codepoint_width_overrides_affect_width_trim_and_pad() {
    let lookup = OverrideWidthLookup {
        overrides: vec![(0x00e9, 2), (0x0085, 1), (0x261d, 1)],
    };
    let tpl = Template::compile(
        "#{w;l:é}|#{=1;l:éX}|#{=-1;l:Xé}|#{p4;l:é}|#{w;l:\u{0085}}|#{w;l:\u{261d}}".as_bytes(),
    )
    .expect("compile override width template");
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    expand(&tpl, &lookup, 0, Flags::default(), &mut scratch, &mut out).expect("expand override");
    assert_eq!(out, "2|||é  |1|1".as_bytes());
}

struct HugeTraceLookup {
    huge: Vec<u8>,
}

impl Lookup for HugeTraceLookup {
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
fn verbose_trace_logs_step_limit_and_rejects_oversized_host_value_before_copy() {
    let subj = vec![b'a'; 1_000];
    let lookup = TestLookup::single(
        TestScope::new()
            .var(b"pat", b"a{1,30}b")
            .var(b"subj", &subj),
    );
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    let mut trace = Vec::new();
    let err = expand_verbose(
        b"#{m/r:#{pat},#{subj}}",
        &lookup,
        0,
        Flags::default(),
        &mut scratch,
        &mut out,
        &mut trace,
    );
    assert_eq!(
        err,
        Err(ExpandError::StepLimitExceeded {
            limit: REGEX_MATCH_BUDGET,
        })
    );
    assert_eq!(
        trace.last().map(Vec::as_slice),
        Some(format!("#reached step limit ({REGEX_MATCH_BUDGET})").as_bytes())
    );

    let mut deep_heavy = Vec::with_capacity(260_000);
    for _ in 0..300 {
        deep_heavy.extend_from_slice(b"#{");
    }
    deep_heavy.resize(deep_heavy.len() + 250_000, b'a');
    deep_heavy.resize(deep_heavy.len() + 300, b'}');
    let dyn_lookup = TestLookup::single(TestScope::new().var(b"heavy", &deep_heavy));
    let step_err = expand_verbose(
        b"#{E:heavy}",
        &dyn_lookup,
        0,
        Flags::default(),
        &mut scratch,
        &mut out,
        &mut trace,
    );
    assert_eq!(
        step_err,
        Err(ExpandError::StepLimitExceeded {
            limit: FORMAT_STEP_LIMIT,
        })
    );
    assert_eq!(
        trace.last().map(Vec::as_slice),
        Some(format!("#reached step limit ({FORMAT_STEP_LIMIT})").as_bytes())
    );

    let huge = HugeTraceLookup {
        huge: vec![b'x'; TRACE_BYTES_MAX as usize + 64],
    };
    let mut huge_scratch = Scratch::new();
    let huge_err = expand_verbose(
        b"#{S:ok}",
        &huge,
        0,
        Flags::default(),
        &mut huge_scratch,
        &mut out,
        &mut trace,
    );
    assert_eq!(
        huge_err,
        Err(ExpandError::OutputLimitExceeded {
            max: TRACE_BYTES_MAX,
        })
    );
    assert!(trace.is_empty());
}
