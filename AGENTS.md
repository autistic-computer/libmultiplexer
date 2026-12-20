# AGENTS.md

libmultiplexer is a Rust library that holds the core of a terminal multiplexer: tmux's sessions,
windows, panes, commands, layouts, options, formats and key tables. It does no I/O and has a C
header, so any program can embed it.

## Context

- The library implements the command surface of one tmux release. `tools/reference/tmux.pin`
  names its version and commit, and `tools/upstream` reports what upstream changed since.
- It does no I/O. The program that embeds it, the host, owns the PTYs, the terminal emulator, pane
  contents, drawing, sockets, processes, files and the clock. It passes commands, events and the
  time in, and carries out the requests that come back.
- Its modules are compared with that tmux, most of them through the harnesses of tmuxspec, a Lean
  model of tmux.
- It is licensed under MIT or Apache-2.0.

## Scope

In:

- tmux's command surface at the pinned commit: the command language, layouts, options, target
  resolution, formats, the command queue with hooks, key tables, the environment and paste-buffer
  stores, and control-mode lines. Linked windows and session groups are part of it.
- tmux's interactive modes, as state, keys and rows: choosers, the customize mode, the pane
  number display and prompts in full. For the copy mode only the backbone: the mode stack, the
  key table and its commands decoded into typed actions.
- What a client should draw, as data: pane rectangles, borders and status lines.
- C bindings, a fake host for tests, and the drivers that let the model's harnesses test the
  library.

Out:

- PTYs, terminal emulation, pane contents and scrollback.
- Drawing, and the parts of a mode that work on pane contents.
- Sockets, tmux's own client protocol, and who may connect.
- Running shell commands, reading files and telling the time. The host does these when asked.
- A host. No daemon and no client lives here.

## Rules

- Anything a command, a config file or a key can carry is outside input: an error, never a panic.
- tmux's names and values are bytes. No module assumes UTF-8.
- The crate that holds the C bindings is the one place `unsafe` is allowed.
- A module that restates tmux's C gets its row in `NOTICE.md` in the commit that adds it.
- A tmux quirk is decided before its module is written: keep it or fix it. A fix is a recorded
  difference that names the quirk it answers, and the comparison counts it apart. No C bug is
  reproduced only to be removed later.
- What the library adds to tmux is checked by the invariants the fake host runs after every step,
  and by tests.
- Run `tools/gate` before handing a change back.

## Docs

Read the page that covers your change before you make it.

- [embedding guide](EMBEDDING.md): what the library does and what a host must implement.
- [host contract](docs/host-contract.md): before changing what crosses the library's boundary, in
  Rust or in C.
- [modules](docs/modules.md): before adding a crate or moving a responsibility between two.
- [commands](docs/commands.md): before adding or changing a command. It lists all 92, the file
  that handles each, and the forms that are not built.
- [engine frame](docs/engine-frame.md): before writing a command handler or a format variable. It
  says how a handler is written, registered and tested, and how it asks the host.
- [copy mode and the host](docs/copy-mode-host.md): before touching the copy mode, or deciding
  what a host does for it.
- [budget and limits](docs/budget.md): before laying out a data structure, adding a collection or
  working on a path that carries load.
- [conformance](docs/conformance.md): before porting behavior, running a comparison or fixing a
  tmux bug.
- [comparing](docs/comparing.md): before running a harness against a driver, or moving a pin.
- [protocols](docs/README.md): before writing or changing a driver. One page per harness: its
  requests, replies, setup, what is compared and how `outside` is treated.
- [checks](docs/checks.md): before handing a change back, and before adding a crate.
