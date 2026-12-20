# Format driver protocol

`formattest.py` and `varstest.py` are harnesses of tmuxspec, a Lean model of tmux.
`formattest.py` checks expansion over supplied observations and runs against `format-driver`.
`varstest.py` checks what the server supplies to expansion and runs against `server-driver`. This
page describes both harnesses at the model's commit `64c717f`.

## 1. Process and framing

`formattest.py` launches `--model PATH` without arguments. The default is
`.lake/build/bin/tmuxspec-format`. The pipes are ASCII, with space-separated requests and one reply
per LF. Flush each reply. The harness batches setup and expansions, reading replies in order. The
model's program stops at EOF. `H` is lowercase hex bytes or `-` for empty. The model's program
accepts upper case and rejects NUL in input. `varstest.py` uses the
[server framing](server.md#1-process-and-framing).

## 2. Requests and replies

IDs and indices are decimal naturals. Bits are `0` or `1`. Seconds, zone offset and colour are
signed decimal. `character` numbers are sent as `0x` hex. `flags` bits 0 to 3 are time, no-jobs,
status, no-cycle. Character class bits in order are alnum, alpha, blank, cntrl, digit, graph, lower,
print, punct, space, upper, xdigit, combining. Lower/upper fields are mapped code points.

| Format request | Harness accepts |
| --- | --- |
| `reset` | `ok` |
| `flags MASK`, `now SECONDS`, `origin MILLIS`, `zone OFFSET H` | `ok` |
| `scope ID`, `objects ID SESSION WINDOW PANE`, `index ID N`, `terminal ID BIT` | `ok` |
| `var ID H H`, `env ID H H`, `window-option ID H H` | `ok` (name, value) |
| `time ID H SECONDS`, `theme ID N COLOUR` | `ok` |
| `exists ID KIND H` | `ok` (session/window/pane, name) |
| `client ID KIND H H` | `ok` (capability/feature/environment, name, value) |
| `loop ID KIND ROW...`, `loop-sort ID KIND ORDER REVERSED ROW...` | `ok` |
| `character POINT LOWER UPPER CLASSES` | `ok` |
| `expand ID H` | `ok H`, `outside H` or bare `outside` |

Rows are zero or more existing IDs, with optional `*` for current. Loop kinds are `sessions`,
`windows`, `panes`, `clients`, `options-{server,session,window,pane,global-session,global-window}`,
`environment-{session,global,client}`. Orders are `natural/index/name/activity/creation/z`. Width
overrides and loop rebasing are only in the model's program here. The snapshot helper can emit
`glob FOLD H H HIT` (pattern, text), expecting `ok`, but all current calls leave globs empty. The
harness rejects a `bad` reply from the model's program.

| Variables request | Harness accepts |
| --- | --- |
| `reset H EDITOR`, `caller - H H` | `ok` (`none` for absent editor) |
| `client H 1` | `ok ID` |
| `run - H...` | Server command reply. Setup requires success. Variable reads require one line on success. |

See [server replies](server.md#2-requests-and-replies) for rejected forms.

## 3. Setup

Random loads a fresh tmux snapshot per state: reset, flags 1, observed clock, origin 0, UTC offset
0, scopes and their data, then loop rows. Named scopes persist between expansions. Fixture loads
once with flags 0 and time 1704067261, uses scope 0 or 9 for no context, and updates timestamp
variables and temporarily changes clock/flags as needed. Both supply locale case mappings and class
bits for new non-ASCII code points before expansion.

`varstest.py` resets per variant, sets the CLI cwd/home, and creates detached `alpha:0.0` (80x24,
window `main`, `cat -`). `links` adds beta, a spare alpha window and duplicate links. `panes` splits
twice and sets focus, mark, size and pane options. `control` adds beta with a linked split window
and attaches a client to session 1.

## 4. Comparison

The harness compares expansion bytes exactly, joining tmux control output lines with LF. Random
brackets each batch with `#{start_time}:#{td:start_time}` and syncs `now`. Fixture also checks the
memo separately and sends adapted templates or raw regex bytes.

`varstest.py` reads every name the model classes as `modelled` or `conditional`, at tmux-derived
session, window and pane targets. `display-message -p -t TARGET TEMPLATE` joins `#{name}` fields
with byte `1f`. For loops, the harness wraps the fields as `#{S:FIELDS<1e>}` (also `W`, `P`), with
literal byte `1e` after each row. It requires exact column counts and compares each column's ordered
byte list. The single-state probes use `display-message -p -t alpha:0.0` for both templates and
`list-windows -t alpha -F` for the width template. They check `#{w;l:é界}|#{=2;l:é界}|#{p4;l:é界}`
gives `3|é|é界 `, and `#{W;P:#{window_index} }` / `#{W;Pr:#{window_index} }` give `0 7 3 ` / `3 7 0 `
after creating slots 7 then 3.

## 5. Outside

Random and fixture count and skip each outside expansion with a usable tmux reply. Random restarts
and reloads after a protocol error, marking the batch's comparable results as mismatches unless
known. `varstest.py` bisects outside batches, records outside singleton reasons, and continues. A
setup or fixed probe failure raises.

## 6. Reports

| File under `--out` | Mismatch fields |
| --- | --- |
| `format-random.json` | `mismatches[]`: `state_index, seed, setup, context {kind,target,scope}, category, format, tmux, model`. No expansion index. |
| `format-fixture.json` | `model_mismatches[]`: `index, line, format, actual_format, tmux, model`. Memo differences go in `contradictions`. |
| `vars.json` | `mismatched[]`: `setup, scope, target, loop, name, tmux, model`. No step index. `outside[]` replaces `model` with `reason`. |

Format byte objects carry `text, hex`, or `model.protocol_error`. Setup records carry `argv` and
`argv_hex` when needed. Variable columns use UTF-8 with backslash escapes for invalid bytes.

## 7. What the driver supplies

`format-driver` supplies local/option/environment lookup, object and client queries, row
order/current bits, clock, widths and character data. Expansion covers byte scanning, lookup,
conditionals, loops and display widths. An `outside` answer can cover missing job, pane search,
regex, time or arithmetic support. `varstest.py` needs real server scopes and IDs, links, pane
geometry, client fields and loop orders.

## 8. Gates

The gates for this driver use the seeds of the model's own gates:

```sh
tools/compare formattest.py format-driver --fixture
tools/compare formattest.py format-driver --random 10 --seed 1 --formats 200
tools/compare varstest.py server-driver
```
