# Modules

The library is twelve core modules in three layers, and three more around the edge. The core
follows the parts of tmuxspec, a Lean model of tmux, and adds two modules
for what the model leaves out: `modes` and `view`. The [conformance](conformance.md) page says how
each part is compared with tmux.

The `engine` is the single entry point. The host passes a command or an event and the time, and
gets back replies, requests and the next time the library needs a call, as the
[host contract](host-contract.md) describes.

## Core modules

| Layer | Module | Holds | Part of the model |
| --- | --- | --- | --- |
| Base | `text` | Byte strings, display widths, glob matching, escaping for print, styles, colours, key names. | pieces of Parse, Find, Options, Format |
| Base | `lang` | The command parser for strings, argument vectors and config files. The table of tmux's 92 commands with their flags. The printer. | Parse |
| Base | `control` | The control-mode byte format and nothing else: block framing, notification lines, and pane output encoded into a buffer the caller owns. No state. | control lines in Server |
| Model | `layout` | The cell tree. Split, resize, remove, swap and spread. Presets. Floating panes. Layout strings and the JSON form. | Layout |
| Model | `options` | The option table, typed values, arrays, inheritance from the server down to a pane, where hooks are stored, and the set, unset and show operations on scopes already resolved. | Options |
| Model | `state` | Sessions, session groups, windows, links, panes and clients. The environment, paste buffers, and key tables with tmux's default bindings. | Server state and the three stores |
| Model | `find` | Target resolution over `state`. | Find |
| Behavior | `format` | The `#{...}` language: compiling a template, expanding it in a context it is given, loops and variables. | Format |
| Behavior | `view` | What a client should draw: pane rectangles, border segments with the pane that owns each, and status lines as styled spans with their clickable ranges. | none |
| Behavior | `modes` | The interactive modes. Choosers, the customize mode, the pane number display and prompts in full, as state, keys and rows. For the copy mode only the backbone: the mode stack, the key table and its commands decoded into typed actions. | none |
| Behavior | `input` | Routing of keys and mouse actions that come from a client: the key table that applies, the prefix, repeat, and what is under a mouse position. | none |
| Behavior | `engine` | The command queue and the handler of each command. Hooks, alerts, timers, and jobs as a request and a completion. The encoding of a key into the bytes a pane receives, and which control-mode client subscribed to what. It resolves targets and expands formats for the modules below it. | Server interpreter and the keys store |

The [crates](#crates) section says which crate depends on which. Drawn without the edges that
follow from others:

```mermaid
graph TD
  text --> lang
  text --> view
  text --> format
  text --> modes
  lang --> options
  lang --> state
  layout --> state
  layout --> view
  state --> input
  view --> input
  options --> engine
  input --> engine
  format --> engine
  modes --> engine
  control --> engine
```

## Where the load is

Speed is decided per path, not per module. Pane output never passes through the library, and
most of what does arrives at the speed of a person or a script: keystrokes come at tens per
second and a redraw at most once per frame. Four paths carry real load.

| Path | Load | Answer |
| --- | --- | --- |
| Activity and bell marks from a pane that prints fast | as fast as the pane prints | The host sends at most one mark per pane per tick, carrying the time of the last output. tmux restarts its silence timer on every output, so the time has to arrive. The library does constant work per mark. |
| Pane output for a control-mode client | every byte of the pane | `control` encodes from a slice into a buffer the caller owns and allocates nothing. Only who subscribed and who is paused lives in `engine`. |
| Query bursts from scripts and agents: `list-panes -F`, `display-message -p` | hundreds per second | `format` compiles a template once, caches it in the engine and reuses its scratch space. |
| Status lines for many clients | once per client per interval | The same cache. |

Commands validate hard and may allocate. `view` and `modes` expand formats and build rows of any
length, so they allocate too, and reuse their buffers between calls.

Every collection has a named maximum, and every path above has a budget: both are on the
[budget and limits](budget.md) page. tmux has few limits, so each one is a recorded difference
from tmux, as the [conformance](conformance.md#quirks-and-fixes) page describes.

## Around the edge

| Module | Holds |
| --- | --- |
| `ffi` | The C headers, and the one place `unsafe` is allowed. One header covers layouts alone: the cell tree, floating panes, zoom, presets and both layout string forms. The other covers the whole engine: every input, request, completion and reply, the view of a client, and startup settings. |
| `sim` | A fake host: made-up panes, a clock the test sets, and scripted job results or answers supplied by whoever drives it. Whole scenarios run in one process and can be fuzzed. After every step it checks the state's invariants and that every control client's guards are matched. |
| `conformance` | One small program per executable of the model, speaking the same line protocol, so the model's harnesses can test the library in the model's place. Each is a crate of its own under `drivers/`, named `multiplexer-driver-` and the part. The protocol pages in the [index](README.md) are their contracts. |

The invariants `sim` checks: every window tiles, every cell has a positive size, every link points
at a live window, no mark dangles, and the id indexes are true. The server driver uses `sim` with
real processes and files behind it. The engine header stays open to change until a real host
drives it.

There is no second Lean model. The library's own additions (fixes, limits) are checked by the
invariants in `sim` and by tests, not by a copy of the model that would have to follow it.

## Crates

A module becomes its own crate when a host would embed it without the rest. A terminal emulator
that wants tmux-style splits needs `text` and `layout` and no server. Modules that are only ever
used together can share a crate.

| Crate | Modules | Depends on |
| --- | --- | --- |
| `multiplexer-text` | `text` | nothing |
| `multiplexer-lang` | `lang` | `text` |
| `multiplexer-control` | `control` | nothing |
| `multiplexer-layout` | `layout` | nothing |
| `multiplexer-options` | `options` | `text`, `lang` |
| `multiplexer-state` | `state`, `find`, and the three stores | `text`, `layout`, `lang` (a key binding holds its parsed command) |
| `multiplexer-format` | `format`, behind a lookup the caller implements | `text` |
| `multiplexer-view` | `view`, on plain values the caller hands in | `text`, `layout` |
| `multiplexer-modes` | `modes`: `copy`, `prompt`, `tree` | `text` |
| `multiplexer-input` | `input` | `text`, `state`, `view` |
| `multiplexer-engine` | `engine` | every crate above |
| `multiplexer-ffi` | `ffi` | `engine`, `state`, `lang`, `layout`, `modes` (the copy mode's typed actions cross the boundary) |
| `multiplexer-sim` | `sim` | `engine`, `state` |
| `multiplexer-driver-*` | `conformance`, one program per harness | the crate under test |

`format`, `view` and `modes` take what they need as values or through a trait, so they do not
depend on `state`: the engine joins them. It expands formats through one lookup
(`format_lookup.rs`), builds what a client draws from the view crate (`view.rs`), and routes a
client's keys and mouse events with the input crate over that view.

Inside the engine, each client has its own command queue and one more holds commands with no
client. The state records an event wherever it changes, and hooks, control notifications,
alerts and the upkeep of the stores beside the state are driven by those events, so a command
costs what it changes and not the size of the state.

## Stays out

PTYs, the terminal emulator, pane contents, drawing, sockets, tmux's own client protocol, shell
jobs, files and the clock. The [host contract](host-contract.md) says how the library asks the
host for each.
