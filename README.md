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
description: terminal multiplexer core for Rust and C<br>
status: alpha<br>
license: mit or apache-2.0<br>
version: 0.1.0+tmux.3.8a<br>
---
</samp>
</td>
</tr>
</table>

<br clear="left">

libmultiplexer lets you run tmux commands in your app without a tmux server.

- Manages sessions, linked windows, panes and layouts.
- Supports all [92 commands] in tmux 3.8a, plus options, formats and hooks.
- Routes keystrokes and mouse events through tmux key tables.
- Gives you pane positions, borders, status lines, prompts and menus to draw.

[92 commands]: docs/commands.md

The library does no I/O. It asks your app (the host) to start processes,
resize PTYs and read files. You supply the clock and draw the screen.

## <samp>use</samp>

Add these crates to `Cargo.toml`.

```toml
[dependencies]
multiplexer-engine = "0.1"
multiplexer-state = "0.1"
```

Save this as `src/main.rs`. The `new-session` command creates a detached
session named `work` with one window, `sh`. The example answers the engine's
`StartPane` request with a simulated process ID, so you can try it without
opening a PTY or starting a shell.

```rust
use multiplexer_engine::{
    Caller, CompletionOutcome, Engine, Input, Output, ReplyKind, RequestKind,
};
use multiplexer_state::{Limits, LimitsError};

fn main() -> Result<(), LimitsError> {
    let mut engine = Engine::try_new(Limits {
        sessions: 8,
        windows: 16,
        links: 16,
        panes: 32,
        panes_per_window: 16,
        queue_depth: 64,
    })?;
    let mut output = Output::new();

    let command = Input::CommandText {
        client: None,
        caller: Caller::empty(),
        text: b"new-session -dP -s work -n sh -F '#S:#W (pid #{pane_pid})'",
    };
    engine.submit(0, command, &mut output);

    let start = &output.requests()[0];
    assert!(matches!(start.kind, RequestKind::StartPane { .. }));
    let started = Input::Completion {
        request: start.id,
        outcome: CompletionOutcome::Started { pid: 1000 },
    };
    output.clear();
    engine.submit(1, started, &mut output);

    match &output.replies()[0].kind {
        ReplyKind::Ok { lines } => {
            for line in lines {
                println!("{}", String::from_utf8_lossy(line));
            }
        }
        reply => panic!("{reply:?}"),
    }
    Ok(())
}
```

```console
$ cargo run --quiet
work:sh (pid 1000)
```

## <samp>embedding</samp>

Pass the current time in milliseconds as the first argument to `submit`.
After each call, read the replies, handle requests in order and clear `Output`.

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
