<picture>
<source media="(prefers-color-scheme: dark)" srcset=".github/bird-dark.svg">
<img align="left" src=".github/bird-light.svg" width="152" height="168" alt="">
</picture>

<table>
<tr>
<td>
<samp>
---<br>
name: libmultiplexer<br>
description: tmux as a library<br>
status: alpha<br>
license: mit or apache-2.0<br>
version: 0.1.0+tmux.3.8a<br>
---
</samp>
</td>
</tr>
</table>

<br clear="left">

libmultiplexer is an embeddable, Sans-I/O tmux core with Rust and C APIs.

- Manages sessions, linked windows, panes and layouts in memory.
- Runs all [92 commands] in tmux 3.8a, with aliases, formats and hooks.
- Routes keys and mouse events through tmux's key tables and modes.
- Builds each client's view, including borders, status lines, menus and popups.

[92 commands]: docs/commands.md

The core runs in your process without a tmux server. Your event loop supplies
commands, events and the current time. The core returns replies, typed requests
and the next deadline. Your app owns the PTYs, processes, terminal emulator
and renderer.

## <samp>use</samp>

Create an 80×24 window with `new-session`, then split it with `split-window -h`.
The core sends your app three requests.

```text
start  %0  80x24
start  %1  39x24
resize %0  40x24
```

The two panes share 79 columns. The border takes one. This Rust host prints
the requests and supplies simulated process IDs, so you can run it without
opening a PTY or starting a shell.

Add these crates to `Cargo.toml`.

```toml
[dependencies]
multiplexer-engine = "0.1"
multiplexer-state = "0.1"
```

Save this as `src/main.rs` and try it with `cargo run --quiet`.

```rust
use multiplexer_engine::{
    Caller, CompletionOutcome::Started, Engine, Input, Output,
    RequestKind::{ResizePane, StartPane},
};
use multiplexer_state::{Limits, LimitsError};
use std::collections::VecDeque;

fn main() -> Result<(), LimitsError> {
    let mut engine = Engine::try_new(LIMITS)?;
    let mut output = Output::new();
    let commands = Input::CommandText {
        client: None,
        caller: Caller::empty(),
        text: b"new-session -d -x 80 -y 24; split-window -h",
    };

    let now_ms = 0;
    let mut inputs = VecDeque::from([commands]);
    while let Some(input) = inputs.pop_front() {
        output.clear();
        engine.submit(now_ms, input, &mut output);

        for request in output.requests() {
            match &request.kind {
                StartPane { pane, width, height, .. } => {
                    println!("start  {pane}  {width}x{height}");
                    let pid = 1000 + pane.raw();
                    inputs.push_back(Input::Completion {
                        request: request.id,
                        outcome: Started { pid },
                    });
                }
                ResizePane { pane, width, height } => {
                    println!("resize {pane}  {width}x{height}");
                }
                other => eprintln!("{other:?}"),
            }
        }
    }
    Ok(())
}

const LIMITS: Limits = Limits {
    sessions: 1,
    windows: 1,
    links: 1,
    panes: 2,
    panes_per_window: 2,
    queue_depth: 8,
};
```

## <samp>embedding</samp>

A real host opens a PTY and starts a process for each `StartPane` request.
It sends the process ID back with the request ID so the core can resume the
command. `ResizePane` needs no reply.

The [embedding guide] walks through the host loop. The [Rust API] documents
each input, request and reply. The tests include hosts in [Rust] and [C].

[embedding guide]: EMBEDDING.md
[Rust API]: https://docs.rs/multiplexer-engine/
[Rust]: crates/multiplexer-ffi/tests/host_twin.rs
[C]: crates/multiplexer-ffi/tests/host.c

For C, link `multiplexer_ffi` and include [`multiplexer.h`][header].
The [host contract] lists the differences between the Rust and C APIs.

[header]: crates/multiplexer-ffi/include/multiplexer.h
[host contract]: docs/host-contract.md#what-the-c-interface-does-not-carry

## <samp>compatibility</samp>

The [conformance tests] run the same inputs through libmultiplexer and tmux.
Most use the test harnesses from [tmuxspec], a Lean model of tmux.
The [quirks page] shows how to reproduce the bugs these tests found and
which ones libmultiplexer fixes.

[conformance tests]: docs/conformance.md
[tmuxspec]: https://github.com/autistic-computer/tmuxspec
[quirks page]: docs/quirks.md

<a href="https://autistic.computer"><kbd> /{&gt; autistic.computer </kbd></a>
