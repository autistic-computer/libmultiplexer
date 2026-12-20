# Conformance

The library implements tmux 3.8a at commit `f07aba2f99e150d262f28844c2ccd6a8a34fb809`. It is checked
against that tmux in two ways. Most of it goes through the harnesses of tmuxspec, a Lean model of
tmux: each harness runs the pinned tmux and a program on the same inputs and
counts mismatches. What the model leaves out is checked by scripts in this repo that drive the
pinned tmux directly.

Until the model is public, the runs that use its harnesses cannot be repeated from this repo
alone. The model is still being developed, so the commit of the model goes into the record of
every run, and a run is repeated after that commit moves.

## What the proofs cover

The proofs are about the Lean definitions. They say nothing about this library's Rust. What ties
the library to tmux is the comparison below, and the more the Rust is laid out for speed, the less
it looks like the Lean, so the comparison carries all of it.

## Parts

Each part of the model builds a program that answers requests on a line protocol. The harness
runs the pinned tmux and that program on the same inputs. Its `--model` flag picks the program.

| Part | Program | Harness | Library module |
| --- | --- | --- | --- |
| Layout | `tmuxspec-layout` | `difftest.py` | `layout` |
| Parse | `tmuxspec-parse` | `parsetest.py` | `lang`, `text` |
| Find | `tmuxspec-find` | `findtest.py` | `find`, and `text` for glob matching |
| Options | `tmuxspec-options` | `optionstest.py` | `options` |
| Format | `tmuxspec-format` | `formattest.py` | `format` |
| Environment, paste buffers, keys | `tmuxspec-env`, `tmuxspec-buffers`, `tmuxspec-keys` | `storestest.py` | `state`, `engine` |
| Server | `tmuxspec-server` | `servertest.py`, `varstest.py` | `engine`, `control` |

## Comparing a module

1. Each row above has a driver in this repo, a crate under `drivers/` named `multiplexer-driver-`
   and the part. A driver speaks the same line protocol as the model's program, backed by the
   library. The protocol pages in the [index](README.md) are their contracts.
2. The harness runs with `--model` set to the driver, with the seeds of the model's own gates.
3. `tools/sort-mismatches` reads the harness's report and sorts each mismatch into a recorded fix
   or a failure, as the section on quirks says.
4. A module is finished when those runs show no failure.

The [comparing](comparing.md) page has the commands.

A driver can answer `outside` to what the library does not do yet, where the harness takes it.
Not every harness does:

| Harness | An `outside` answer |
| --- | --- |
| Layout | Ends a random sequence and skips one corpus comparison. |
| Options | Ends the command and dump comparisons of that sequence. |
| Format | Counted per expansion. |
| Stores | Ends the primary steps and key dumps. The environment and buffer dump comparisons fail on it. |
| Server | Some probes continue on the same driver after it, and a required corpus case that ends early counts as a mismatch. |
| Parse, Find, glob matching | Rejected as a protocol error. |

So `outside` is for what is not built, and for a step where the library takes a recorded fix,
in the harnesses that end a sequence cleanly on it. The section on quirks has the rule.

The harness refuses a tmux that is not the pinned build: it checks the version string and a
record of the commit next to the binary. Comparisons run on a machine that has that build.

For a faster loop with no tmux, a driver can be compared with the model's program on the same
request lines. That shows a difference from the model, which is not yet a difference from tmux.

## Coverage of tmux

Of tmux's 92 commands, the model's server part marks 5 as modelled, 74 as partly modelled and 13
as outside. The server driver prints the same table when asked for `coverage`.

The model has nothing on the interactive modes, on drawing or on anything that needs a terminal.
For `modes`, `view` and `input` the pinned tmux itself is the reference, checked by the scenario
scripts under `tools/reference/`. The [comparing](comparing.md#checks-outside-the-model) page
says how they run.

## Quirks and fixes

The model records the tmux behaviors that look wrong, each with the commands that replay it and
what tmux prints. Each has one of three decisions there:

| Decision | Means |
| --- | --- |
| `reproduce` | The model returns what tmux returns. |
| `undefined` | tmux crashes, reads memory it never wrote, or wraps a number. The model leaves the result open. |
| `outside` | The behavior needs something the model does not have. |

The library fixes tmux's bugs, and decides which before the module is written.

Many of the quirks are artifacts of C: a `0xff` byte read as end of input, a NUL that cuts a word,
one static sort array shared by nested loops, state changed before a check fails. Reproducing
those in Rust means writing broken code on purpose and deleting it later.

- A module's quirks get a decision in this repo before the module is written: keep or fix. Keep
  is for behavior a real config or plugin can depend on. Fix is for crashes, broken geometry,
  shared global state and state left half changed.
- `conformance/proposed-decisions.json` holds the decision for each quirk, with what the library
  returns, the state it leaves, and why.
- The record of the fixes is `conformance/differences.json` and the `differences-*.json` files
  beside it, one per module or command group. A record has the quirk id, the decision, the
  commands through the first difference, what tmux returns, what the library returns, and why.
- The engine reports every fix it takes, by the id of the quirk it answers, next to the reply.
  A command that behaves as tmux does reports nothing. A driver counts what is reported, so the
  number of fixed inputs in a run is exact.
- In a harness that ends a sequence cleanly on `outside` (layout, options, formats, key dumps),
  the driver answers `outside` at a step where the engine reported a fix. The library's own
  answer at that step is checked by the fix's test.
- In the other harnesses the driver answers with what the library really does. The harness
  reports a mismatch, and `tools/sort-mismatches` sorts it: a recorded fix when the first step
  that differs matches the record exactly, a failure otherwise. Nothing in the model changes.
- A fix that changes state is tested past the fix. After a failed array assignment tmux keeps
  the items before the bad one. A test here runs the failed step and then reads the option, so it
  shows the old value survived.
- A fix cuts a random sequence short, so each run records how many inputs were compared and how
  many were cut short. A run that compares far fewer inputs than the model's own is not a pass.
- Each fix has its own test with the exact output.
- An `undefined` quirk is always a fix: the library returns an error where tmux crashes.
- A limit the library has and tmux lacks is recorded the same way, under an id that starts with
  `limit.`.
- A tmux behavior found here that the model has no entry for gets an id and a record of the same
  kind.
- Parser and target quirks are the risky ones: a real config may depend on them. A fix there is
  checked against real configs and plugins first.

## Disagreements

When the library and the model disagree, tmux decides. If tmux sides with the library, the model
is wrong: that is reported to the model and is not worked around here.
