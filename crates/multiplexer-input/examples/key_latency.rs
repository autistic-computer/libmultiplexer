use std::{hint::black_box, time::Instant};

use multiplexer_input::{
    KeyContext, KeyOptions, RoutingState, TABLE_ACTIVITY_MAX, TableActivity, route_key,
};
use multiplexer_state::keys::{
    BINDINGS_PER_TABLE_MAX, COMMAND_BYTES_MAX, Limits, NOTE_BYTES_MAX, Store, TABLE_NAME_BYTES_MAX,
    TABLES_MAX, TOTAL_BYTES_MAX,
};
use multiplexer_text::key::{KeyCode, KeyParse};

const ITERATIONS: u64 = 1_000_000;

fn parse_key(raw: &[u8]) -> KeyCode {
    let KeyParse::Key(key) = KeyCode::parse(raw) else {
        panic!("expected valid key");
    };
    key
}

fn measure_single_key(
    label: &str,
    initial: &RoutingState,
    table_activity: &mut TableActivity,
    key: KeyCode,
    ctx: &KeyContext<'_>,
    opts: &KeyOptions<'_>,
    store: &Store,
) {
    for i in 0..10_000 {
        let out = route_key(
            black_box(initial),
            table_activity,
            black_box(key),
            i * 10,
            ctx,
            opts,
            store,
        )
        .expect("valid route");
        black_box(out);
    }

    let start = Instant::now();
    let mut state = initial.clone();
    let mut time_ms = 100_000u64;
    for _ in 0..ITERATIONS {
        let out = route_key(
            black_box(&state),
            table_activity,
            black_box(key),
            time_ms,
            ctx,
            opts,
            store,
        )
        .expect("valid route");
        state = out.state;
        black_box(out.action);
        time_ms += 10;
    }
    let elapsed = start.elapsed();
    let ns_per_key = elapsed.as_secs_f64() * 1_000_000_000.0 / (ITERATIONS as f64);
    let us_per_key = ns_per_key / 1_000.0;
    println!("{label}: {ns_per_key:.1} ns/key ({us_per_key:.4} us/key)");
}

fn main() {
    let limits = Limits {
        tables: TABLES_MAX,
        bindings_per_table: BINDINGS_PER_TABLE_MAX,
        table_name_bytes: TABLE_NAME_BYTES_MAX,
        note_bytes: NOTE_BYTES_MAX,
        command_bytes: COMMAND_BYTES_MAX,
        total_bytes: TOTAL_BYTES_MAX,
    };
    let store = Store::try_with_defaults(limits).expect("default key store fits within limits");
    let mut table_activity =
        TableActivity::try_new(TABLE_ACTIVITY_MAX).expect("valid table activity capacity");
    let opts = KeyOptions {
        mouse: true,
        ..KeyOptions::tmux_defaults()
    };
    let ctx = KeyContext::for_pane(Some(0));
    let state = RoutingState::new();

    measure_single_key(
        "unbound root key",
        &state,
        &mut table_activity,
        parse_key(b"a"),
        &ctx,
        &opts,
        &store,
    );

    let prefix_state = route_key(
        &state,
        &mut table_activity,
        parse_key(b"C-b"),
        0,
        &ctx,
        &opts,
        &store,
    )
    .expect("valid prefix")
    .state;
    let start = Instant::now();
    let mut time_ms = 100_000u64;
    let key_c = parse_key(b"c");
    for _ in 0..ITERATIONS {
        let out = route_key(
            black_box(&prefix_state),
            &mut table_activity,
            black_box(key_c),
            time_ms,
            &ctx,
            &opts,
            &store,
        )
        .expect("valid route");
        black_box(out.action);
        time_ms += 10;
    }
    let elapsed = start.elapsed();
    let ns_per_key = elapsed.as_secs_f64() * 1_000_000_000.0 / (ITERATIONS as f64);
    let us_per_key = ns_per_key / 1_000.0;
    println!("bound prefix key: {ns_per_key:.1} ns/key ({us_per_key:.4} us/key)");
}
