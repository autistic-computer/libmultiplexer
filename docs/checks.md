# Checks

```sh
tools/gate
```

Run `tools/gate` from the repo root before handing any change back, and fix what it reports. It
prints one line per step and stops at the first failure.[^gate] A change that touches a module
with a tmux comparison also runs its harness or `tools/server-gates`, as
[comparing with tmux](comparing.md) and [conformance](conformance.md#comparing-a-module) describe.

## What tools/gate runs

First it checks the pins. `tmux pin` runs `python3 tools/generate/tmux_pin.py --check`: the
generated version constants, the workspace version and the version the README and docs quote match
`tools/reference/tmux.pin`. With a
checkout of the model it also runs `tmuxspec pins the same tmux` (the model at its pinned commit
names the same tmux commit), `tables` (the generated tables match what
`tools/generate/tables.py` would write from the model at that commit) and `quirks page`
(`docs/quirks.md` matches what `tools/generate/quirks_page.py` would write). Without one it
prints a skip line. Then:

1. `format`: `cargo fmt --check`
2. `clippy`: `cargo clippy --all-targets --all-features -- -D warnings`
3. `tests`: `cargo test` (unit tests including the `multiplexer.h` limit macro sync check,
   `multiplexer-sim` integration suites, `multiplexer-ffi` parity, misuse, `scenario`,
   `host_twin`, and `ffi_boundary` suites, and all ten `stats_alloc` allocation tests below)
4. `shellcheck` (when installed): checks `tools/compare`, `tools/fuzz`, `tools/gate`,
   `tools/server-gates`, `tools/reference/setup.sh`, and `tools/ffi-check`
5. `python compiles`: `python3 -m py_compile tools/sort-mismatches tools/check-find-fixes
   tools/reference/*.py tools/generate/*.py`
6. `find checker rejects altered fixes`: runs `tools/check-find-fixes` on
   `conformance/testdata/find-rejected-fixes.json` and `.jsonl` and expects exit 1
7. Sorter self-checks (twelve fixtures):
   - Three fixtures under `tools/reference/testdata/` (`recorded-fix.json` exit 0,
     `unrecorded-diff.json` exit 1, `wrong-library-answer.json` exit 1) against
     `conformance/differences.json`
   - Five parse fixtures under `conformance/testdata/` (`parse-recorded-fix.json` exit 0;
     `parse-unrecorded-quirk.json`, `parse-unlogged-mismatch.json`,
     `parse-wrong-library-answer.json`, `parse-wrong-rewrite-answer.json` exit 1) against
     `conformance/differences.json`, `conformance/differences-parse.json` and
     `target/debug/parse-driver`
   - Two temporary server fixtures (logged fix exit 0, unlogged mismatch exit 1) against
     `conformance/differences.json` and `conformance/differences-layout.json`
   - Two temporary server exit fixtures (an exit a recorded fix names exit 0, an exit no fix
     names exit 1) against `conformance/differences.json`,
     `conformance/differences-engine-panes.json` and `target/debug/server-driver`
8. `c bindings`: runs `tools/ffi-check` when executable. It builds the `multiplexer-ffi`
   staticlib, compiles `multiplexer.h` in C99, C11, C23 and C++17 and `multiplexer_layout.h` in
   C11 and C++17, confirms static assertions fail on bad alignment and mutated field types,
   confirms `multiplexer_layout.h` rejects C99 and C++98, and runs `tests/engine.c` and
   `tests/host.c` (each in C99, C11, C23 and C++17) and `tests/layout.c` (C11) against their
   `.expected` files (`tests/scenario.rs` and `tests/host_twin.rs` check the Rust twins against the
   same expected files during `cargo test`). When changing `multiplexer.h` or `multiplexer-ffi`,
   run `tools/ffi-check` on both macOS and the Linux reference machine.[^ffi-check]
9. `docs` (when `cargo docs-rs` and the nightly `x86_64-unknown-linux-gnu` target are installed):
   builds each crate in the script's `documented` list the way docs.rs does, with
   `RUSTDOCFLAGS=-Dwarnings`. The doctests of those crates run in step 3. A crate joins the list
   in the commit that gives it doc comments. Install with `cargo install cargo-docs-rs` and
   `rustup target add --toolchain nightly x86_64-unknown-linux-gnu`.

## Budget examples

Run these in release mode when changing a hot path. Each budget comes from
[budget and limits](budget.md).

| Command | Measures | Budget |
| --- | --- | --- |
| `cargo run --release -p multiplexer-control --example encode_throughput` | 256 MiB through a 64 KiB buffer | 1,000 MB/s ASCII, 300 MB/s all-escaped |
| `cargo run --release -p multiplexer-format --example expand_throughput` | Cached default `list-panes` format over 1,000 panes | 2 us/row |
| `cargo run --release -p multiplexer-view --example redraw_budget` | Draw data for one 80x24 window with 16 panes | 50 us/redraw |
| `cargo run --release -p multiplexer-input --example key_latency` | 1,000,000 keys over tmux's 308 default bindings | 1 us/key |
| `cargo run --release -p multiplexer-engine --example activity_mark_bench` | `Input::PaneActivity` with monitors off and already flagged | 100 ns/mark |
| `cargo run --release -p multiplexer-engine --example list_panes_throughput` | `list-panes` through the engine (200 passes x 10 windows x 100 panes) | 2 us/row |
| `cargo run --release -p multiplexer-engine --example view_build` | Full `Engine::build_client_view` (16 panes, status line, borders) | 50 us/view |
| `cargo run --release -p multiplexer-engine --example rename_window_scaling` | `rename-window` on 16 windows / 32 panes vs 8,192 windows / 16,384 panes | large/small ratio <= 2.0x |
| `cargo run --release -p multiplexer-engine --example window_churn_scaling` | `new-window`, `kill-window` and `move-window` in one session of 16, 64 and 256 windows, no group | 20 us/command |
| `cargo run --release -p multiplexer-engine --example group_sync_scaling` | `move-window` in a group of 8 and of 32 sessions, at 64 and 256 windows | no term above sessions x windows |

## Allocation tests

All ten allocation tests use `stats_alloc` and run as part of `cargo test`:

| Test file | What it checks |
| --- | --- |
| `crates/multiplexer-control/tests/no_alloc.rs` | Zero allocations in 1 MiB output encoding and guard, notification and header writers |
| `crates/multiplexer-text/tests/no_alloc.rs` | Zero allocations in folding glob match with a warm `FoldScratch` |
| `crates/multiplexer-format/tests/no_alloc.rs` | Zero allocations in steady-state `list-panes` format expansion after warmup |
| `crates/multiplexer-view/tests/no_alloc.rs` | Zero allocations in `build_window_view`, `build_window_view_z_ordered` and `draw_status_line` after warmup |
| `crates/multiplexer-input/tests/no_alloc.rs` | Zero allocations in `route_key`, `route_mouse`, `on_deadline` and `route_double_click` |
| `crates/multiplexer-engine/tests/no_alloc.rs` | Zero allocations in cached template expansion through `CommandContext::expand_format_into` after warmup |
| `crates/multiplexer-engine/tests/activity_no_alloc.rs` | Zero allocations in `Input::PaneActivity` (monitors off, already flagged, attached terminal and control clients) and warm `rename_window_bytes` plus `sync_stores` |
| `crates/multiplexer-engine/tests/view_no_alloc.rs` | Zero allocations in warm `Engine::build_client_view` and warm `Input::Mouse` |
| `crates/multiplexer-engine/tests/key_bind_no_parse.rs` | Warm bound `Input::KeyInput` allocates fewer times than `parse_string`, proving bindings execute pre-parsed commands |
| `crates/multiplexer-ffi/tests/ffi_no_alloc.rs` | Zero allocations in warm C view, missing-fact, overlay, clickable-range, mode-view, direct state, counter, and headroom readers after the first call |

## What the workspace enforces

- `rust-toolchain.toml` pins the compiler, so every machine builds with the same one. Read it
  and `rust-version` in `Cargo.toml` before using a recent API.[^cargo]
- `Cargo.toml` holds the workspace lint table. Warnings become errors in the clippy command above,
  never in source.
- `unsafe` is denied for the whole workspace. `multiplexer-ffi` is the one crate that allows it,
  in the modules that need it.
- Release builds keep overflow checks on.
- `clippy.toml` sets the longest function at 70 lines for crates that turn that lint on.

## A new crate

- A library crate goes in `crates/`, flat, named `multiplexer-` and its module. A driver goes in
  `drivers/`, in a folder named after its part.
- Its `Cargo.toml` takes version, edition, license and the rest from the workspace, and opts in
  to the lints with `[lints] workspace = true`.
- A core crate starts its `lib.rs` with the lint block `crates/multiplexer-text/src/lib.rs` starts
  with. Every crate here is core except the drivers.
- A dependency other crates share goes in `[workspace.dependencies]`.
- A library crate carries doc comments, as `crates/multiplexer-control` does: crate docs, a first
  line on every public item that needs one, examples that run as doctests, and the
  `[package.metadata.docs.rs]` block in its `Cargo.toml`. It joins the `documented` list in
  `tools/gate`. The drivers carry none.

[^gate]: `tools/gate`, `step`, `expect_status`
[^ffi-check]: `tools/ffi-check`, header compilation, static assertion failure checks and C/C++ test runs
[^cargo]: `Cargo.toml`, `[workspace.lints]`, `[profile.release]`
