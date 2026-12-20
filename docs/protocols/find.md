# Find driver protocol

`findtest.py` is the target resolution harness of tmuxspec, a Lean model of tmux.
It runs target probes on tmux states with `--random` and C library glob comparisons with
`--fnmatch`. It can run both. `find-driver` speaks this protocol in place of the model's program.

## Process and framing

`--model PATH` starts one `[PATH]` process per worker. The default is
`.lake/build/bin/tmuxspec-find`. The stdin and stdout pipes are ASCII, with space-separated tokens,
one LF per request and reply, and no counts. Setup and glob pairs use batches with one reply per
request in order. Flush replies. The model's program stops at EOF. The harness strips CR/LF from
replies.

`HEX` is lowercase hex pairs for bytes, `-` for empty. The harness also accepts uppercase hex in
replies. Request IDs and indices are bare decimals, coordinates are signed, other numbers unsigned.
Observed names and TTYs are UTF-8 encoded before hex.

## Requests and replies

`NAME`, `TTY`, `PATTERN` and a supplied `TARGET` use HEX. Lists have no count.

| Request | Accepted reply |
| --- | --- |
| `reset` | `ok` |
| `session SID NAME ATTACHED RANK 0` | `ok` |
| `window WID NAME WIDTH HEIGHT PANE_BASE BORDER` | `ok` |
| `pane WID PID X Y WIDTH HEIGHT POINT TTY PTY` | `ok` |
| `active WID PID` | `ok` |
| `lastp WID [PID ...]` | `ok` |
| `zorder WID PID [PID ...]` | `ok` |
| `link SID INDEX WID` | `ok` |
| `current SID INDEX` | `ok` |
| `lastw SID [INDEX ...]` | `ok` |
| `client NAME TTY SID RANK 0 none` | `ok` |
| `marked SID INDEX PID` | `ok` |
| `unmarked` | `ok` |
| `context CID` | `ok` |
| `resolve TYPE FLAGS TARGET` | `found STATE`, `failed REPORTED HEX STATE`, or `fatal` |
| `fnmatch PATTERN NAME` | `match` or `nomatch` |

`BORDER` is `off`, `top` or `bottom`. `PTY` is 1 for live, 0 for dead. Client SID can be `-`. CID is
`0` with clients or `-` without. TYPE is `session`, `window` or `pane`. TARGET is `none` for
omitted. FLAGS is a decimal mask.

| Bit value | Flag | Harness use |
| --- | --- | --- |
| 0 | None | Session, window, pane |
| 1 | PREFER_UNATTACHED | Unused |
| 2 | QUIET | Unused |
| 4 | WINDOW_INDEX | Window |
| 8 | DEFAULT_MARKED | Pane |
| 16 | EXACT_SESSION | Exactness tested through `=` in targets |
| 32 | EXACT_WINDOW | Exactness tested through `=` in targets |
| 64 | CANFAIL | Pane |

`STATE` is `$SID SID:INDEX @WID %PID RAW`. Each reference can be `-`. The link has a bare SID and
index. RAW is the separate signed index. REPORTED is 0 or 1. The harness demands six or eight
space-split fields, parses link parts, RAW and REPORTED with `int`, and keeps tagged IDs as strings.
It rejects a `bad` reply from the model's program everywhere. `fatal` parses and always mismatches
when compared.

## Setup

The harness starts tmux, creates the generated topology and attaches a control client with
`no-output,ignore-size,new-layouts`. It reads the snapshot, then sends reset, sessions, unique
windows with ordered panes/active/history/z-order, session links/current/history, clients, mark and
context. Ranks encode session/client activity with zero microseconds. Histories omit their current
entry. The context has empty queue current. The model's program sorts sessions by name bytes and
links by index. Each pane uses the supplied rectangle for both raw and full geometry and is visible
and tiled. Rebuilds resend setup. Queries leave the snapshot unchanged. `--fnmatch` starts with no
setup.

## Comparison

tmux probes decode tab-separated IDs, mapping empty fields to null. Diagnostics compare as bytes,
with LF between control block lines. Ordinary refusals require `failed 1` and equal diagnostics.

| Probe | Compared result |
| --- | --- |
| Session, `list-windows` | Session ID |
| Window, `list-panes` | Session (falls back to client's), window, link index and link's session consistency |
| Pane, `resize-pane -M` then `display-message` | Session, window, link index, pane |
| CANFAIL, `display-message` | Session, window, link index, pane and any reported diagnostic. Fill missing link from session's current link, pane from that window's active pane and window from pane ownership if needed. |
| WINDOW_INDEX, `link-window` then undo | Session and destination RAW index for a new link. RAW `-1` means first free slot from tmux's session `base-index`, which stays in the harness. For occupied slots compare index and `same_index` or `in_use`. |
| DEFAULT_MARKED, `move-pane -M` and `join-pane -l bogus` | Selected source pane |

The harness checks tmux's structural snapshot after a successful link and undo and at state end.
Glob mode sends the separate observer `HEX HEX\n` per pair, removes `POSIXLY_CORRECT` from its
environment and reads one decimal C result per pair. It compares zero to `match` and nonzero to
`nomatch`. The observer calls `fnmatch(pattern, name, 0)` with UTF-8 `LC_CTYPE`. Generation strips
NUL and filters wide class-table cases and bracket patterns ending in a hyphen with a decoded name
above U+00FF.

## Outside

In `--random`, an `outside` reply to `resolve` is a protocol error. The harness restarts and reloads
the model's program, records a mismatch if the probe is compared and continues. Setup rejection
aborts. The harness skips `@`, `{active}` and `{current}` for session and destination-index probes,
and counts server exits separately. In `--fnmatch`, `outside` aborts the mode before its report.
There is no corpus mode. `--tmux-only` sends zero model requests in either mode.

## Reports

| File under `--out` | Each `mismatches` record |
| --- | --- |
| `find-random.json` | `state_index`, `state_seed`, tmux command `setup`, `current`, `probe_kind`, `category`, `target`, `tmux`, `model`. Every differing probe is recorded, with no target or step ordinal. |
| `find-fnmatch.json` | `index` (zero-based pair), `category`, `pattern`, `name`, `libc`, `model`. Both results are `match` or `nomatch`. |

Targets and pairs use `{text, hex}`. Random reply byte fields get a companion `_hex` field. Model
links in JSON use `$SID:INDEX`. Random also reports `server_gone` and `state_invariant_failures`.

## What the driver supplies

Resolution uses byte names, IDs, exact/prefix/glob matching, links and sparse indices, current and
last selections, marked and client context, activity, offsets, and pane position/direction geometry.
A failed lookup returns its partial state. Glob matching covers wildcards, escapes, brackets,
classes and multibyte/byte fallback.

The driver loads the snapshot directly and resolves without running setup commands in the library.
The harness supplies geometry and does the tmux link trials. Every probed form needs an answer.

## Gates

The gates for this driver use the seeds of the model's own gates:

```sh
tools/compare findtest.py find-driver --random 50 --seed 1 --targets 100
tools/compare findtest.py find-driver --fnmatch 100000 --seed 1
```
