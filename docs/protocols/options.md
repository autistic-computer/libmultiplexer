# Options driver protocol

`optionstest.py` is the options harness of tmuxspec, a Lean model of tmux. It
feeds argv and tmux-resolved IDs to the driver, which is `options-driver` in this repo. The
standalone `options_observe.py` reads JSON `setup`, `steps` and optional `dump`. It prints JSON
lines for tmux results and dumps. Its argv accepts UTF-8 text or `{"hex":"..."}`.

## Process and framing

`--model PATH` starts `[PATH]` per worker, reused across sequences. The default is
`.lake/build/bin/tmuxspec-options`. The stdin and stdout pipes are ASCII, with LF per request and
one space between tokens. Setup writes batches and reads one ack per line. Flush replies before
waiting for input. The model's program stops at EOF. The harness strips CR/LF from response lines.

`HEX` means two lowercase hex digits per byte, `-` for empty. The harness's reply decoder also
accepts uppercase and any whitespace accepted by `bytes.fromhex` within the token or payload line.
IDs are bare decimal. `N` is a nonnegative integer that the harness parses with `int`, and it counts
the following hex lines.

## Requests and replies

| Request | Accepted reply |
| --- | --- |
| `reset SHELL EDITOR` | Literal `ok`. Both fields use HEX, or `none` for an absent editor. |
| `env NAME VALUE` | Literal `ok`. Both fields use HEX. |
| `shell PATH` | Literal `ok`. PATH uses HEX. |
| `session SID` | Literal `ok`. |
| `window WID` | Literal `ok`. |
| `pane PID WID` | Literal `ok`. WID owns PID. |
| `run SID WID PID [ARG ...]` | `ok N` or `error N HEX`, each followed by exactly N HEX lines, or the lone line `outside`. |

Each absent `run` ID is `-`. Each argv token is HEX, with no argv count. The error header carries
the diagnostic including any spaces as bytes in HEX. The harness splits headers on literal spaces
and checks field counts. A blank payload line decodes to empty bytes. The model's program prints
`bad` on decode failure. The harness rejects it for every request.

## Setup

The harness sends `reset`, environment pairs from `show-environment -g` and `-gh`, accepted shell
paths, sessions, windows, then panes. Reset reloads the three root defaults, installs the chosen
startup shell and optional editor with its vi/emacs defaults, and clears prior state. Child trees
start empty. `VISUAL` takes precedence over `EDITOR`. Before a set of `default-shell`, the harness
can send another `shell` for a newly validated path. The driver retains the resulting trees and
parser environment after each `run`.

## Comparison

The first command classifies the argv and supplies its last `-t`. tmux probes with
`display-message -p` or `show-window-options -F` on `escape-time`. Format presence flags strip
fallback IDs. Each side gets the original argv and the model gets the resulting IDs.

Stdout must equal the model's decoded records with one LF after each. Success requires exit 0 and
empty stderr. Refusal requires nonzero exit and exact diagnostic bytes after removing one final LF
from stderr. For the same malformed name, tmux's `ambiguous option: ` can match the model's
`invalid option: `. Primary steps count this as `ub_tolerated`. The rule covers an empty name, a
missing or nonterminal closing bracket, an empty key or a decimal key above 4294967295.

After each matching mutating step, including a matching refusal, the harness compares local dumps in
order.

| Tree | Arguments after `show-options` |
| --- | --- |
| Server, global session, global window | `-sH`, `-gH`, `-gwH` respectively |
| Each session, window, pane | `-H -t $SID`, `-wH -t @WID`, `-pH -t %PID` respectively |

## Outside

Random and corpus stop at the first `outside`, on a primary step or dump. That comparison and the
rest are omitted. The sequence counts under `outside_count`. Random normally leaves out the forms
listed in the model's `options_outside.json`. `--all-forms` removes that filter. `--skip-known` can
filter inputs or count matching mismatches separately in either mode. `--tmux-only` sends zero
driver requests. A setup `outside` is a protocol error. Initial setup errors become mismatches.
Errors announcing an extra shell mid-sequence are ignored. tmux server exits stop the sequence and
count separately.

## Reports

`--out` gets `options-random.json` and/or `options-corpus.json`. Each `mismatches` record has
`index`, `setup`, random `seed` or corpus `source`, `phase`, zero-based `step_index`, `prefix`
through the triggering command, `target`, `argv`, `argv_hex`, `dump_spec` (null for step), `tmux`
and `model`. Setup failures use `step_index: -1`, empty prefix and argv, null tmux and omit
`argv_hex` and `dump_spec`.

`tmux` has `exit`, `stdout`, `stderr` and optional `timeout`. `model` has `ok`, `lines` and `error`
on refusal, or `protocol_error`. Mismatch bytes have `text` and `hex`. `--tmux-only` adds `results`.

## What the driver supplies

`set-option`, `set-window-option`, `set-hook`, `show-options`, `show-window-options` and
`show-hooks` use argv, aliases and command values parsed with the supplied environment. The trees
exercise string, number, flag, choice, colour, style, key and command conversion, name and key
matching, scope and inheritance, scalar and array writes, append, unset, pane unsets, hook
registration and ordered printing.

The driver needs these trees and converters, the supplied shell validity and the resolved IDs. It
answers `outside` to a `run` form it has not built. The model's program does so for unsupported
commands, custom show formats, monitor forms, format-dependent names or values, command-value
environment writes, successful hook dispatch requests, armed hooks, unsupported key conversions and
the missing-window `-U` server-exit path.

## Gates

The gates for this driver use the seeds of the model's own gates:

```sh
tools/compare optionstest.py options-driver --random 50 --seed 1 --steps 60
tools/compare optionstest.py options-driver --corpus
```
