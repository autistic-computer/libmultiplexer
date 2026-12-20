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
description: a multiplexer core to embed<br>
status: alpha<br>
license: mit or apache-2.0<br>
version: 0.1.0+tmux.3.8a<br>
---
</samp>
</td>
</tr>
</table>

<br clear="left">

libmultiplexer is a library that holds the core of a terminal multiplexer, for programs that want tmux's behavior without running tmux.

- It implements tmux 3.8a's command surface: all 92 commands, the command language, layouts, options, target resolution, formats, key tables, hooks, and an engine that runs them.
- It does no I/O. The program that embeds it owns the terminals, the sockets and the clock, and is asked for that work through typed requests.
- It says what to draw, as data: pane borders, status lines, prompts, menus, popups, choosers. It routes keys and mouse events.
- It has a C header, so a program in any language can embed it. The [host contract](docs/host-contract.md#what-the-c-interface-does-not-carry) lists the few things the header leaves out.
- Its modules are compared with tmux 3.8a, most of them through the harnesses of [tmuxspec](https://github.com/autistic-computer/tmuxspec), a Lean model of tmux. Where the library fixes a tmux bug, the difference is recorded under `conformance/`, and the [quirks page](docs/quirks.md) lists every tmux bug found with what the library does about it.

Start with [EMBEDDING.md](EMBEDDING.md) for what the library does and what a host must implement. The pages under [docs](docs/README.md) have the full host contract, the limits, and how the library is compared with tmux.

## <samp>use</samp>

A Rust host depends on the engine and the state crates:

```toml
[dependencies]
multiplexer-engine = "0.1"
multiplexer-state = "0.1"
```

The host passes a command and the time in, carries out the requests that come back, and reads the replies:

```rust
use multiplexer_engine::{
    Caller, CompletionOutcome, Engine, EngineStartup, Input, Output,
    ReplyKind, RequestKind,
};
use multiplexer_state::Limits;

let limits = Limits {
    sessions: 8,
    windows: 16,
    links: 16,
    panes: 32,
    panes_per_window: 16,
    queue_depth: 64,
};
let startup = EngineStartup {
    time_zone: Some(b"UTC".to_vec()),
    ..EngineStartup::default()
};
let mut engine = Engine::try_new_with_startup(limits, &startup)?;
let mut output = Output::new();
let mut now_ms = 1_700_000_000_000;

engine.submit(
    now_ms,
    Input::Command {
        client: None,
        caller: Caller::empty(),
        arguments: &[b"new-session", b"-d", b"-s", b"work", b"-n", b"sh"],
    },
    &mut output,
);
let start_id = output
    .requests()
    .iter()
    .find(|req| matches!(req.kind, RequestKind::StartPane { .. }))
    .expect("StartPane request")
    .id;

output.clear();
now_ms += 1;
engine.submit(
    now_ms,
    Input::Completion {
        request: start_id,
        outcome: CompletionOutcome::Started { pid: 1000 },
    },
    &mut output,
);
assert_eq!(
    output.replies()[0].kind,
    ReplyKind::Ok { lines: Vec::new() },
);

output.clear();
now_ms += 1;
engine.submit(
    now_ms,
    Input::Command {
        client: None,
        caller: Caller::empty(),
        arguments: &[
            b"list-sessions",
            b"-F",
            b"#{session_name}:#{window_name}",
        ],
    },
    &mut output,
);
assert_eq!(
    output.replies()[0].kind,
    ReplyKind::Ok {
        lines: vec![b"work:sh".to_vec()],
    },
);
assert_eq!(engine.deadline(), Some(1_700_003_600_000));
```

`cargo doc --open -p multiplexer-engine` builds the reference for the engine and the crates it depends on, with this loop and the rest of the host interface on its front page. A program in another language links `multiplexer-ffi` and includes `multiplexer.h`.

<a href="https://autistic.computer"><kbd> /{&gt; autistic.computer </kbd></a>
