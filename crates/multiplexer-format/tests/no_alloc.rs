use std::alloc::System;

use multiplexer_format::{
    ClientQuery, ExpandOutcome, Flags, Locals, Lookup, LookupMode, LoopKind, LoopRowSink,
    ObjectKind, Scratch, SortCriteria, Template, TimeZone, Value, ValueBuf, expand,
};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const LIST_PANES_WINDOW_FORMAT: &[u8] = b"#{pane_index}: [#{pane_width}x#{pane_height}#{?pane_floating_flag, #{pane_x}#,#{pane_y}#,#{pane_z}}] [history #{history_size}/#{history_limit}, #{history_bytes} bytes] #{pane_id}#{?pane_active, (active),}#{?pane_dead, (dead),}";

struct PaneRow {
    id: u32,
    index: u32,
    width: u32,
    height: u32,
    floating: bool,
    x: u32,
    y: u32,
    z: u32,
    history_size: u32,
    history_limit: u32,
    history_bytes: u64,
    active: bool,
    dead: bool,
}

struct TableLookup {
    panes: Vec<PaneRow>,
}

impl TableLookup {
    fn build() -> Self {
        let mut panes = Vec::with_capacity(1_000);
        panes.push(PaneRow {
            id: 999,
            index: 99,
            width: 199,
            height: 63,
            floating: true,
            x: 79,
            y: 23,
            z: 3,
            history_size: 1_999,
            history_limit: 2_000,
            history_bytes: 191_904,
            active: true,
            dead: true,
        });
        for i in 1..1_000u32 {
            panes.push(PaneRow {
                id: i,
                index: i / 10,
                width: 80 + (i % 120),
                height: 24 + (i % 40),
                floating: i % 17 == 0,
                x: (i * 3) % 80,
                y: (i * 5) % 24,
                z: i % 4,
                history_size: (i * 37) % 2_000,
                history_limit: 2_000,
                history_bytes: u64::from((i * 37) % 2_000) * 96,
                active: i % 10 == 0,
                dead: i % 31 == 0,
            });
        }
        Self { panes }
    }
}

impl Lookup for TableLookup {
    type Scope = u32;

    fn lookup<'a>(
        &'a self,
        scope: Self::Scope,
        _mode: LookupMode,
        locals: &'a Locals<'a>,
        name: &[u8],
        out: &mut ValueBuf<'_>,
    ) -> Value<'a> {
        if let Some(val) = locals.get(name) {
            return Value::Text(val);
        }
        let Some(pane) = self.panes.get(scope as usize) else {
            return Value::Missing;
        };
        match name {
            b"pane_index" => Value::Unsigned(u64::from(pane.index)),
            b"pane_width" => Value::Unsigned(u64::from(pane.width)),
            b"pane_height" => Value::Unsigned(u64::from(pane.height)),
            b"pane_floating_flag" => Value::Unsigned(u64::from(pane.floating)),
            b"pane_x" => Value::Unsigned(u64::from(pane.x)),
            b"pane_y" => Value::Unsigned(u64::from(pane.y)),
            b"pane_z" => Value::Unsigned(u64::from(pane.z)),
            b"history_size" => Value::Unsigned(u64::from(pane.history_size)),
            b"history_limit" => Value::Unsigned(u64::from(pane.history_limit)),
            b"history_bytes" => Value::Unsigned(pane.history_bytes),
            b"pane_id" => {
                out.push_byte(b'%');
                out.push_u64(u64::from(pane.id));
                Value::Buffered
            }
            b"pane_active" => Value::Unsigned(u64::from(pane.active)),
            b"pane_dead" => Value::Unsigned(u64::from(pane.dead)),
            _ => Value::Missing,
        }
    }

    fn has_object(&self, scope: Self::Scope, _kind: ObjectKind) -> bool {
        (scope as usize) < self.panes.len()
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
        _scope: Self::Scope,
        _kind: LoopKind,
        _sort: SortCriteria,
        _sink: &mut LoopRowSink<'_, Self::Scope>,
    ) {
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
fn list_panes_expansion_performs_zero_allocations_after_warmup() {
    let table = TableLookup::build();
    let template = Template::compile(LIST_PANES_WINDOW_FORMAT).expect("compile");
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    let flags = Flags::default();

    let first = expand(&template, &table, 0, flags, &mut scratch, &mut out).expect("warmup");
    assert!(matches!(first, ExpandOutcome::Done(r) if r.fixes.is_empty()));
    assert_eq!(
        out,
        b"99: [199x63 79,23,3] [history 1999/2000, 191904 bytes] %999 (active) (dead)"
    );

    let region = Region::new(GLOBAL);

    for scope in 0..1_000u32 {
        let outcome = expand(&template, &table, scope, flags, &mut scratch, &mut out)
            .expect("steady-state expand");
        assert!(matches!(outcome, ExpandOutcome::Done(r) if r.fixes.is_empty()));
        if scope == 1 {
            assert_eq!(out, b"0: [81x25] [history 37/2000, 3552 bytes] %1");
        } else if scope == 999 {
            assert_eq!(out, b"99: [119x63] [history 963/2000, 92448 bytes] %999");
        }
    }

    let stats = region.change();
    assert_eq!(stats.allocations, 0);
    assert_eq!(stats.reallocations, 0);
    assert_eq!(stats.deallocations, 0);
}
