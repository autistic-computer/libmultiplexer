# Comparing with tmux

```sh
tools/compare difftest.py DRIVER --random 2000 --steps 40 --seed 1000
tools/compare difftest.py - --random 20 --steps 10 --seed 1 --tmux-only
```

`tools/compare` runs one harness against the pinned tmux on a reference machine and brings the
report back. The first argument is a harness of tmuxspec, a Lean model of tmux,
or a script path in this tree (when it contains `/`). The second is a binary of this
workspace that stands in for the model's program, or `-` for a run with no model. The rest goes to
the harness as written, except that a relative `--cases` path is rewritten to the copy of this
tree on the reference machine. The script adds `--tmux`, `--model` and `--out`.

The [conformance](conformance.md#comparing-a-module) page says what a run proves and how a
mismatch is sorted.

## What the script does

1. Copies this tree to the reference machine, without `target` and `.git`.
2. Sends the model there as an archive of its pinned commit. An optional corpus of scenario files
   goes the same way. Neither source is changed.
3. Builds tmux from its pinned commit if it is not there yet, and writes the commit beside the
   binary. The harness refuses a tmux without that record.
4. Builds the driver in release mode on the reference machine.
5. Sets `MUX_DIFFERENCES_LOG` to `differences.jsonl` inside the run's output directory whenever
   the driver is not `-`, runs the harness there, and copies its report to `target/compare/<run>`
   here. A driver appends one line per step where the library took a recorded fix.

The exit status is the harness's own. The stores harness takes a file for `--out`, so the script
passes it one inside the run's directory.

## The reference machine

A Linux machine with glibc 2.44, the C library the model was checked against. A harness run on
macOS would compare against another C library's globbing, regular expressions, character widths
and time formatting, so comparisons do not run there.

Everything lives under `~/.cache/libmultiplexer/ref` on that machine: `tools/` with the pinned
tmux, the model, `trees/<name>/` with a copy of this tree, and `out/`.

| Variable | Means | Default |
| --- | --- | --- |
| `MUX_REF_HOST` | the ssh name of the reference machine, or `local` when the script runs on that machine | none |
| `MUX_REF_TREE` | the name of the remote copy of this tree | the directory name of this checkout |
| `MUX_TMUXSPEC` | local path to a checkout of the model | a `tmuxspec` directory beside this checkout |
| `MUX_CORPUS` | local path to a git checkout that holds the scenario corpus, read only when a run needs the corpus and the reference machine lacks it at the pinned commit | none |

Two runs that share a tree name share a build directory, so each run that may overlap another
sets `MUX_REF_TREE` to a name of its own.

A run with a bare `--corpus` reads the scenario corpus. `tools/compare` copies it to the reference
machine at the commit in `tools/reference/corpus.commit` and tells the harness where it is.

## Server gates

```sh
MUX_REF_TREE=mine tools/server-gates
MUX_REF_TREE=mine tools/server-gates full
```

`tools/server-gates` runs the server conformance gates in order and writes logs to
`target/server-gates/<name>.log` and `<name>.sort.log`.

| Mode | Gate | Command | Judging |
| --- | --- | --- | --- |
| default and `full` | `sequences` | `tools/compare tools/reference/sequences.py server-driver --cases conformance/sequences` | sorted |
| default and `full` | `corpus` | `tools/compare tools/reference/server_corpus.py server-driver` | sorted |
| `full` only | `seed1` | `tools/compare servertest.py server-driver --random 100 --seed 1 --steps 60` | sorted |
| `full` only | `seed3` | `tools/compare servertest.py server-driver --random 100 --seed 3 --steps 60` | sorted |
| `full` only | `wide` | `tools/compare servertest.py server-driver --surface wide --random 100 --seed 1 --steps 60` | sorted |
| `full` only | `keys` | `tools/compare storestest.py keys-driver --keys --random 60 --seed 1 --steps 60` | sorted |
| `full` only | `vars` | `tools/compare varstest.py server-driver` | raw (no sorter) |

The corpus includes checks for the limits of the Lean model. When the library completes one of
those sequences, every step and state dump must agree with the reference. If the library stops
early, the harness still checks the expected step and reason.

For a sorted gate, exit 0 passes directly. If the harness exits non-zero, the script runs
`tools/sort-mismatches` with `--record` for `conformance/differences.json` and every
`conformance/differences-*.json` file, plus `--differences-log <report>/differences.jsonl` when
present. Exit 0 from the sorter means every mismatch matched a recorded fix and passes the gate.
For `vars` there is no sorter: any non-zero exit fails the run.

A step that ended the tmux server is a failure unless the sorter can replay it. With
`--server-driver` (the script passes a local debug build), the sorter runs the sequence's setup and
steps through `server-driver` and reads the differences the library logs at the last step. The
exit counts as a recorded fix only when one of them is a `fix` record whose tmux answer is
`server exited unexpectedly`. Any other exit still fails.

## Server driver host

`server-driver` runs `Sim` through `RealHost` (`drivers/server/src/host.rs`) so
shell jobs and files execute against the OS while `multiplexer-sim` stays free of I/O.[^server-host]

- `RunJob` spawns `/bin/sh` (`argv[0] = "sh"`, `-c`) with a 5 second timeout (`JOB_TIMEOUT_MS`),
  a 4 MiB stdout cap (`JOB_OUTPUT_BYTES_MAX`), standard error discarded or merged into stdout per
  `JobStderr`, and a temporary `tmux` stub directory prepended to `PATH` to catch shell commands
  invoking `tmux`. Protocol `shell` overrides take precedence.
- `ReadFile` (16 MiB cap, `-` from virtual `-` or empty), `WriteFile` and `GlobPaths` (depth 256,
  65,536 work steps, 4,096 results) operate on the real filesystem, falling back to or merging
  protocol `file` entries and stripping Rust's `(os error N)` suffix. Newly started panes push
  their resolved real working directory as `PaneFact::WorkingDirectory`.

`server-driver` answers `outside` when a step hits something outside the server harness's model:

- protocol verbs that are not built (`reset-owner`, `accept`, `account`, `lock-activity`,
  `lock-expire`, `unlock`);
- background shell jobs, explicitly delayed background commands, `if-shell -b` without `-F` and
  subscription timers (`refresh-client -B`);
- host limits and guards (`shell job invoked tmux`, `shell job output exceeded limit`,
  `shell job timed out`, `delayed run-shell exceeded timeout`, `file read exceeded size limit`,
  `glob work limit exceeded`, `too many glob matches`,
  `source-file glob character class locale unavailable`, `glob match step limit exceeded`);
- observations only a host has (`pane output affects alerts or hooks`,
  `pane_current_command needs pane process`, `history_bytes needs pane history`,
  `pane program not found`);
- any engine `ReplyKind::NotBuilt`.[^server-main]

The [server driver protocol](protocols/server.md#5-outside) lists every reason string and its
cause.

## Moving a pin

Three files under `tools/reference/` hold the pins: `tmux.pin` (the tmux version and commit),
`tmuxspec.commit` (the model) and `corpus.commit` (the scenario corpus). A pin moves in a commit
of its own that says why.

`tools/upstream` lists the tmux releases newer than the pin and, for each, the changed source
files grouped by the crate that restates them. It exits nonzero when a newer release exists.

To move the tmux pin, move the model to that tmux first. Then edit `tmux.pin` and
`tmuxspec.commit` and run three generators:

| Command | Rewrites |
| --- | --- |
| `python3 tools/generate/tmux_pin.py` | the version constants in the engine, the two defines in the C header, the workspace version, and the version and commit quoted in `README.md`, `EMBEDDING.md`, `NOTICE.md` and `docs/conformance.md` |
| `python3 tools/generate/tables.py` | the command, option, key, colour, width and default binding tables, from the model at its pinned commit |
| `python3 tools/generate/quirks_page.py` | `docs/quirks.md` |

`tools/gate` fails while any of the three would write something else, or while the model at its
pinned commit names another tmux commit. After any pin moves, every gate is run again.

## Baselines

Each gate run against tmux alone on 2026-12-19, at the model's commit `fec513d`. A run with a
driver should see the same inputs. A run that compares far fewer is not a pass.

| Gate | Inputs tmux saw |
| --- | --- |
| `difftest.py --random 2000 --steps 40 --seed 1000` | 2,000 sequences, 79,616 steps, 35 ended untiled, 1 ended the server |
| `parsetest.py --random 5000 --seed 1` | 5,000 inputs: 3,030 accepted, 1,970 refused |
| `parsetest.py --corpus` | 7,534 inputs: 7,034 accepted, 500 refused |
| `findtest.py --random 50 --seed 1 --targets 100` | 50 states: 12,639 resolved, 9,768 refused, 89 skipped |
| `findtest.py --fnmatch 100000 --seed 1` | 100,000 pairs |
| `optionstest.py --random 50 --seed 1 --steps 60` | 50 sequences: 2,006 accepted, 994 refused |
| `optionstest.py --corpus` | 75 sequences: 915 accepted, 177 refused |
| `formattest.py --random 10 --seed 1 --formats 200` | 10 states, 157 contexts, 31,400 formats |
| `storestest.py --env --random 60 --seed 1 --steps 60` | 60 sequences: 2,020 accepted, 1,580 refused |
| `storestest.py --buffers --random 60 --seed 1 --steps 60` | 60 sequences: 2,114 accepted, 1,486 refused |
| `storestest.py --keys --random 60 --seed 1 --steps 60` | 60 sequences: 2,372 accepted, 1,228 refused |
| `servertest.py --random 100 --seed 1 --steps 60` | 100 sequences: 4,109 accepted, 1,891 refused |
| `servertest.py --random 100 --seed 3 --steps 60` | 100 sequences: 4,110 accepted, 1,890 refused |
| `servertest.py --surface wide --random 100 --seed 1 --steps 60` | 100 sequences: 4,392 accepted, 1,554 refused, 1 ended the server |
| `servertest.py --corpus` | 516 sequences: 2,661 accepted, 524 refused |

The layout gate took 99 seconds with no model. tmux itself ended 35 of its 2,000 sequences in a
layout that does not tile its window, and 1 with the server gone. Those are the sequences where a
layout fix applies.

The model's replay of its quirk registry ran against the same tmux build and C library that day:
all 159 quirks it records reproduce, and the 3 that upstream has fixed stay gone. So the reference
tmux and C library behave as the ones the model was checked on.

The format fixture gate needs about 12 GB of memory and runs alone, on a reference machine with
that much free:

```sh
tools/compare formattest.py format-driver --fixture
```

## Target resolution fixes

`findtest.py` rejects an `outside` answer, so the find driver always answers and logs the fixes
it took. `tools/check-find-fixes REPORT --differences-log LOG` then holds every mismatch of the
report to the exact shape of a recorded find fix, and anything else is a failure:

```sh
MUX_REF_TREE=main tools/compare findtest.py find-driver --random 50 --seed 1 --targets 100
tools/check-find-fixes target/compare/RUN/find-random.json --differences-log target/compare/RUN/differences.jsonl
```

## Checks outside the model

`view`, the prompt, the choosers, `input` and layout scenes have no part in the model, so their
checks are scripts of this repo under `tools/reference/`, run through `tools/compare` like a
harness. They need a real client, so each runs one tmux inside another on the reference machine:
an outer server runs a client of an inner server in its only pane, keys go to the outer pane with
`send-keys`, and what the inner client drew is read with `capture-pane` on the outer server.

```sh
tools/compare tools/reference/viewtest.py view-driver --cases conformance/view
tools/compare tools/reference/viewtest.py view-driver --cases conformance/view --engine
tools/compare tools/reference/prompttest.py prompt-driver --cases conformance/prompt --random 300 --seed 1
tools/compare tools/reference/prompttest.py prompt-driver --cases conformance/prompt --engine
tools/compare tools/reference/treetest.py tree-driver --cases conformance/tree --random 100 --seed 1
tools/compare tools/reference/treetest.py tree-driver --cases conformance/tree --random 100 --seed 1 --engine
tools/compare tools/reference/inputtest.py input-driver --cases conformance/input
tools/compare tools/reference/inputtest.py input-driver --cases conformance/input --engine
tools/compare tools/reference/layoutscenes.py layout-driver --cases conformance/layout
```

Without `--engine`, these scripts query tmux for options, layouts and expanded formats and pass
snapshots directly into `multiplexer-view`, `multiplexer-input` or `multiplexer-modes`. With
`--engine`, each script runs its driver against the full engine instead.

### `viewtest.py --engine`

Runs `view-driver --engine` (`run_engine_mode` in
`drivers/view/src/engine_mode.rs`). It executes each case's setup commands in
`Sim`, computes the view through `Sim::build_client_view` while checking engine invariants, and
compares pane rectangles, borders, styled status lines and `DisplayPanesView` overlays (including
`conformance/view/65-display-panes.txt`) with tmux.[^view-engine]

### `inputtest.py --engine`

Runs `input-driver --engine` (`run_engine_mode` in
`drivers/input/src/engine_mode.rs`). It runs setup commands in `Engine`, pushes
`PaneFact::MouseModes` for pane init specs, submits timed key, mouse, command and deadline events
through `Input::KeyInput`, `Input::Mouse` and `Input::Deadline`, and compares the resulting pane
bytes, focus and layout state with tmux.[^input-engine]

### `prompttest.py --engine`

Runs `prompt-driver --engine` (`run_engine_mode` in
`drivers/prompt/src/engine_mode.rs`). It opens each prompt via `command-prompt`,
sends keys via `Input::KeyInput`, builds the view with `Engine::build_client_prompt_view`, and
compares the rendered prompt text, cursor column and resulting command with tmux.[^prompt-engine]

### `treetest.py --engine`

Runs `tree-driver --engine` (`run_engine_mode` in
`drivers/tree/src/engine_mode.rs`). It runs each case's setup commands in
`Engine`, opens the chooser (`choose-tree`, `choose-buffer`, `choose-client` or `customize-mode`),
and sends keys via `Input::KeyInput` and mouse events via `Input::Mouse`. It builds the view with
`Engine::build_pane_tree_view` and any open client menu overlay with `Engine::build_client_view`,
renders rows, preview box, slots, preview lines, help lines and menu overlays into screen lines,
and compares them with tmux.[^tree-engine]

Steps in a `conformance/tree/` case:

- A mouse step is `{"kind": "mouse", "action": ..., "button": ..., "x": ..., "y": ...,
  "modifiers": ...}` with 0-based `x` and `y`. `action` is `"down"`, `"up"`, `"drag"`, `"move"`,
  `"wheel-up"` or `"wheel-down"`. `button` (`1`, `2`, `3`, `6` to `11`) is set for `"down"`,
  `"up"` and `"drag"`. Optional `modifiers` combines `"shift"`, `"meta"` and `"ctrl"` with `"+"`.
  Put `["set-option", "-g", "mouse", "on"]` in `setup`.
- A wait step keeps click timers in step: use `{"kind": "wait", "ms": 400}` between separate
  button-1 clicks or `{"kind": "wait", "ms": 450}` after a double click, so both tmux and `Engine`
  fire click timers at the same boundary.
- A command step is `{"kind": "command", "argv": [...]}`. The script runs the command on the inner
  tmux server without going through the chooser, sends `command` (plus `sync_pane_fact` for any
  newly created panes) to `tree-driver --engine`, and checks the next snapshot without pressing a
  key.

The script sends SGR mouse bytes to the outer client and feeds `mouse`, `command` and
`advance_ms` lines to `tree-driver --engine`. Without `--engine` the driver skips cases and random
steps that use mouse, wait or command steps, like `engine_only` cases.

Two tolerances apply:

- On the time rows of a chooser info preview (`Attach Time` and `Activity Time` for clients;
  `Created Time`, `Activity Time` and `Attached Time` for sessions and windows) the time and the
  elapsed seconds may each differ by one second, because tmux and the script read the clock at
  different moments.
- When a customize-mode view carries one of the format-tree leak fixes
  (`modes.tree-customize-format-*`), only list rows above the preview box may differ, and the
  preview top border when `key_note` leaks into a key item's title. Preview body rows, help rows
  and cursor position must still match.

### The C bindings on Linux

To run `tools/ffi-check` on Linux, sync the working tree to
`~/.cache/libmultiplexer/ref/trees/<name>` on the reference machine (any `tools/compare` call with
`MUX_REF_TREE=<name>` syncs it) and run `tools/ffi-check` and
`cargo test -p multiplexer-ffi --test scenario --test host_twin` inside that remote directory.

### Checks that can fail

A check that cannot fail proves nothing, so each was tried once against a library broken on
purpose:

| Check | The break | What the check reported |
| --- | --- | --- |
| `viewtest.py` | two corner cell types swapped in `border.rs` | 1 cell in 1 of 30 cases: few cases draw a corner |
| `prompttest.py` | `backward_word` ignoring `word-separators` | 28 of 323 cases |
| `treetest.py` | the session sort by activity reversed | 1 of 18 cases and 4 of 100 generated sequences |
| `treetest.py --engine` | first two entries of `TREE_HELP_START` swapped in `mode_views.rs` | 1 of 27 cases (`27-tree-help.json`, `snapshot_0` `screen_lines` rows 2 and 3) |
| `treetest.py --engine` | `Repeat: ` changed to `Repeat! ` in `populate_customize_key_preview` (`mode_views.rs`) | 3 of 35 cases (`17-customize-navigate.json`, `31-customize-key-double-semicolon.json`, `32-customize-fix-key-note-leak.json`, `snapshot_0` `screen_lines` row 15) |

Try a new check the same way before trusting it: break the library in a worktree of your own, run
the check from there with `MUX_REF_TREE` set to a name of its own, and see it fail.

[^server-host]: `drivers/server/src/host.rs`, `RealHost`, `JOB_TIMEOUT_MS`, `JOB_OUTPUT_BYTES_MAX`, `background_job_outside_for_argv`, `background_job_outside_for_text`
[^server-main]: `drivers/server/src/main.rs`, `parse_outside_request`, `submit_command_hosted`, `finish_command_step`, `write_step_reply`
[^view-engine]: `drivers/view/src/engine_mode.rs`, `run_engine_mode`
[^input-engine]: `drivers/input/src/engine_mode.rs`, `run_engine_mode`
[^tree-engine]: `drivers/tree/src/engine_mode.rs`, `run_engine_mode`
[^prompt-engine]: `drivers/prompt/src/engine_mode.rs`, `run_engine_mode`
