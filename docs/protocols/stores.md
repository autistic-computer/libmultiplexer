# Stores driver protocols

`storestest.py` is the stores harness of tmuxspec, a Lean model of tmux. It
runs random sequences against one standalone store at a time: environment, paste buffers or keys.
The drivers in this repo are `env-driver`, `buffers-driver` and `keys-driver`. This page describes
the harness at the model's commit `64c717f`.

## 1. Process and framing

Each sequence starts `[PATH]` without arguments via ASCII text pipes. `--model` overrides
`.lake/build/bin/tmuxspec-{env,buffers,keys}`. Lines are space-separated and end in LF. Flush each
one. `H` is lowercase hex bytes or `-` for empty. Generated argv loses NUL. File and reply bytes
preserve it. The model's programs flush each reply and stop at EOF.

## 2. Requests and replies

`R` is `ok N` or `error N H` (diagnostic), then exactly `N` hex output lines and the trailer below.
`N` is a decimal line count. No dot. All run readers also accept bare `outside` and `bad`, with no
further lines. `bad` fails comparison.

| Mode | Request | Harness accepts |
| --- | --- | --- |
| Env | `reset`, `global H H` (name/value), `session ID` | `ok` |
| Env | `run SESSION H [H...]` | `R` without trailer |
| Buffers | `reset`, `limit N`, `pane EXISTS INPUT_OFF BRACKETED`, `file H` | `ok` |
| Buffers | `run H [H...]` | `R` then `pane H` on success or error |
| Keys | `reset` | `ok 0` |
| Keys | `run H [H...]` | `R`, then `keys` or `keys H...` when expected |

Session IDs are decimal without `$`. `-` is unresolved/absent. Buffer limit is 1 to 2147483647. Pane
flags are `0/1`. Key trailers are read for send commands except flags `c/t/X/M/K`, send-keys `Z` or
missing `-N` value, and send-prefix with positional args. Each 16-digit key token is a big-endian
key code, other hex is literal text, and `-` contributes nothing. The model's program repeats tokens
in order.

Setup rejects a `bad` reply from the model's program. A missing expected key trailer leaves the
harness waiting or fails at EOF. An extra trailer becomes the next header. In particular parse
errors in the model's program can omit `keys` before send dispatch, or a chain containing a send can
emit it based on the parsed commands. The `run-status` request of the model's buffers program adds
an unread `status resumed/aborted/normal` line. The harness sends neither it nor `file-error`,
`control` or `width`.

## 3. Setup

| Mode | Initial state and inputs |
| --- | --- |
| Env | Reset, copy global `show-environment -g` assignments split at first `=`, then register zero or two to three empty session maps from tmux's `new-session -E` IDs. Resolve each command's session on tmux using `list-windows [-t TARGET] -F '#{session_id}'`. |
| Buffers | Reset to empty, install quota and pane presence. Refresh the three pane bits before paste and supply file/stdin bytes before load. Limit can change between steps. |
| Keys | Reset to installed default tables and empty parser environment. tmux starts one reader pane. |

## 4. Comparison

Stdout is each decoded line plus LF. Buffer success for `show-buffer` and `save-buffer -`
concatenates raw lines. Success means zero exit and empty stderr. Failure requires nonzero exit and
stderr minus one final LF equal to the model diagnostic. Paste compares captured pane bytes when
available. Key sends convert code tokens into terminal input bytes before comparing capture. Quiet
unbind probes tmux with `; display-message -p __UNBIND_OK__`. A suppressed marker and empty
output/error at exit 0 require model error with empty diagnostic.

| After | Extra comparisons |
| --- | --- |
| Set environment | `show-environment -g`, `-gh`, and `-t $ID` with and without `-h` |
| Buffer mutation | `list-buffers`, then `show-buffer -b NAME` per live name from tmux's `list-buffers -F '#{buffer_name}'` |
| Successful save to file | Compare saved bytes with model `show-buffer [-b NAME]` first line plus any append preseed before it |
| Bind or unbind | `list-keys` and `list-keys -N -T TABLE` for tracked tables |

## 5. Outside

An `outside` answer to a primary run or a key dump ends the sequence and counts separately. On an
environment dump or a buffer list/content dump it raises `KeyError` in the harness. The save-file
probe skips its comparison unless the reply succeeds with output.

## 6. Report

`--out` is the JSON file itself. Each `mismatches[]` entry has
`index, seed, steps_compared, tmux_ok, tmux_err, outside, server_gone, mismatch`. The nested
mismatch has `phase, step_index, prefix, tmux, model` and sometimes `dump_argv`. Prefix entries
carry indexed `argv/argv_hex`, session or category, optional `file_hex`, or `limit_change`. Replies
use tmux `exit/stdout/stderr` and model `ok/lines/error`, with `bad` for primary steps. Extras
include `pane`, `quiet_unbind_failed`, `keys`, `pane_expected`. Save-file uses `tmux.file` and
`model.expected`. Byte objects carry `text,hex`.

## 7. What the driver supplies

`env-driver` supplies sorted environment edits/reads, hidden and removed entries and shell quoting.
`buffers-driver` covers named/automatic buffer order, eviction, rename/append, raw reads, file
effects and pane paste transforms. `keys-driver` installs default key tables and supports binding
bodies, notes, sorting, removal/reset, repeat and pane input. The model's standalone programs
decline environment `-F`, buffer list templates/filters and clipboard/path expansions, and key sends
needing targets or mode/mouse/client dispatch.

## 8. Gates

The gates for these drivers use the seeds of the model's own gates:

```sh
tools/compare storestest.py env-driver --env --random 60 --seed 1 --steps 60
tools/compare storestest.py buffers-driver --buffers --random 60 --seed 1 --steps 60
tools/compare storestest.py keys-driver --keys --random 60 --seed 1 --steps 60
```
