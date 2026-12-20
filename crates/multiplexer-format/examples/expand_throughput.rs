use std::error::Error;
use std::hint::black_box;
use std::time::Instant;

use multiplexer_format::{
    ClientQuery, ExpandOutcome, Flags, Locals, Lookup, LookupMode, LoopKind, LoopRowSink,
    ObjectKind, Scratch, SortCriteria, Template, TimeZone, Value, ValueBuf, expand,
};

const LIST_PANES_WINDOW_FORMAT: &[u8] = b"#{pane_index}: [#{pane_width}x#{pane_height}#{?pane_floating_flag, #{pane_x}#,#{pane_y}#,#{pane_z}}] [history #{history_size}/#{history_limit}, #{history_bytes} bytes] #{pane_id}#{?pane_active, (active),}#{?pane_dead, (dead),}";

const PANE_COUNT: u32 = 1_000;
const PASSES: u32 = 500;

struct SessionRow {
    name: &'static [u8],
}

struct WindowRow {
    session_idx: u32,
    index: u32,
    name: &'static [u8],
}

struct PaneRow {
    id: u32,
    window_idx: u32,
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
    sessions: Vec<SessionRow>,
    windows: Vec<WindowRow>,
    panes: Vec<PaneRow>,
}

impl TableLookup {
    fn build() -> Self {
        let sessions = vec![
            SessionRow { name: b"main" },
            SessionRow { name: b"work" },
            SessionRow { name: b"logs" },
            SessionRow { name: b"test" },
        ];
        let window_names: [&[u8]; 10] = [
            b"shell", b"editor", b"build", b"server", b"watch", b"git", b"db", b"docs", b"bench",
            b"misc",
        ];
        let mut windows = Vec::with_capacity(window_names.len());
        for (i, &name) in window_names.iter().enumerate() {
            let idx = u32::try_from(i).unwrap_or(0);
            windows.push(WindowRow {
                session_idx: idx % 4,
                index: idx / 4,
                name,
            });
        }
        let mut panes = Vec::with_capacity(PANE_COUNT as usize);
        for i in 0..PANE_COUNT {
            panes.push(PaneRow {
                id: i,
                window_idx: i % 10,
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
        Self {
            sessions,
            windows,
            panes,
        }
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
            b"window_index" => {
                let win = &self.windows[pane.window_idx as usize];
                Value::Unsigned(u64::from(win.index))
            }
            b"window_name" => {
                let win = &self.windows[pane.window_idx as usize];
                Value::Text(win.name)
            }
            b"session_name" => {
                let win = &self.windows[pane.window_idx as usize];
                Value::Text(self.sessions[win.session_idx as usize].name)
            }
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

fn main() -> Result<(), Box<dyn Error>> {
    let table = TableLookup::build();
    let template = Template::compile(LIST_PANES_WINDOW_FORMAT)?;
    let mut scratch = Scratch::new();
    let mut out = Vec::new();
    let flags = Flags::default();

    for scope in 0..PANE_COUNT {
        let outcome = expand(&template, &table, scope, flags, &mut scratch, &mut out)?;
        assert!(matches!(outcome, ExpandOutcome::Done(_)));
    }

    let start = Instant::now();
    let mut total_bytes = 0u64;
    let mut checksum = 0u8;
    for _ in 0..PASSES {
        for scope in 0..PANE_COUNT {
            let outcome = expand(
                black_box(&template),
                &table,
                black_box(scope),
                flags,
                &mut scratch,
                &mut out,
            )?;
            debug_assert!(matches!(outcome, ExpandOutcome::Done(_)));
            total_bytes += out.len() as u64;
            if let Some(&last) = out.last() {
                checksum ^= last;
            }
        }
    }
    let elapsed = start.elapsed();
    black_box((total_bytes, checksum));

    let total_rows = f64::from(PASSES) * f64::from(PANE_COUNT);
    let ns_per_row = (elapsed.as_secs_f64() * 1_000_000_000.0) / total_rows;
    let us_per_row = ns_per_row / 1_000.0;
    println!(
        "rows: {} ({} passes x {} panes)",
        PASSES * PANE_COUNT,
        PASSES,
        PANE_COUNT
    );
    println!("time: {:.3} ms total", elapsed.as_secs_f64() * 1_000.0);
    println!("per row: {ns_per_row:.1} ns ({us_per_row:.3} us)");
    Ok(())
}
