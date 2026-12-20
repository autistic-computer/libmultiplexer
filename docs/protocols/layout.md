# Layout driver protocol

`difftest.py` is the layout harness of tmuxspec, a Lean model of tmux. With
`--model PATH` it runs `PATH` in place of the model's `tmuxspec-layout` program. `layout-driver` is
the program this repo gives it. This page describes the harness at the model's commit `64c717f`.

## Process and framing

The harness runs `[PATH]` per random sequence or corpus file. Binary stdin/stdout carry one
LF-terminated request and reply at a time. Flush each reply. EOF closes the session. UTF-8 with
`surrogateescape` preserves invalid bytes. The model's program trims ASCII whitespace and splits
ordinary words on spaces.

## Requests and replies

Decimal fields are unsigned except `DELTA`. `D` is `h` (left-right) or `v` (top-bottom), `SIDE` is
`a` (after) or `b` (before). `SIZE` is `cN` cells or `pN` percent. `OPT` is a `SIZE` or `-`.

| Request | Reply |
| --- | --- |
| `init W H` | G(`ok`) |
| `load NEXT MW MH CELL order ID...` | G(`ok`), `MW MH` decimal or `- -` |
| `focus ACTIVE [LAST ...]` | G(`ok`), stack head first |
| `detached on` / `detached off` | G(`ok`) |
| `select ID` | G(`ok`, `noop`) |
| `split ID D SIDE OPT` | G(`ok`, `noop`) |
| `splitfull D SIDE OPT` | G(`ok`, `noop` with error, `undefined`) |
| `resize ID D DELTA` | G(`ok`, `noop`) |
| `resizeto ID D SIZE` | G(`ok`, `noop` with optional error) |
| `window W H` | G(`ok`, `noop`) |
| `kill ID` | G(`ok`, `noop`) |
| `swap SOURCE TARGET` | G(`ok`, `noop`) |
| `rotate U` / `rotate D` | G(`ok`) |
| `spread ID` | G(`ok`, `noop`, `undefined`) |
| `preset-options OPT OPT OPT OPT MAXCOLS` | G(`ok`), main width/height, other width/height, column cap |
| `preset NAME` | G(`ok`, `undefined`) |
| `select-layout RAW` | G(`ok`, `noop`, `outside`, `undefined`), error on JSON rejection |
| `json BASE` | `json HEX` or `json none`, `BASE` is `pane-base-index` |

```text
CELL = p ID W H | n D W H COUNT CELL...   (COUNT immediate children)
G = STATUS tiled-or-broken V1 [INDEX:ID:X:Y:W:H ...] [TAB ERROR] LF
```

`NAME` is `even-horizontal`, `even-vertical`, `main-horizontal`, `main-horizontal-mirrored`,
`main-vertical`, `main-vertical-mirrored` or `tiled`. `RAW` preserves classic or JSON argument bytes
after one space. G uses zero-based pane-list indices and signed 32-bit offsets. V1 starts with four
checksum hex digits and a comma. Leaves use `WxH,X,Y,ID`, branches `WxH,X,Y` plus comma-separated
children in `{}` for `h` or `[]` for `v`. JSON dumps encode compact V2 as two lowercase hex digits
per byte, or `none` for empty.

G splits at the first tab into header and raw error bytes. The header needs at least three
whitespace-separated tokens. Any status decodes. Only `tiled` sets the flag. JSON requires two
tokens starting with `json`. Every reply of the model's program decodes. The model's program is
silent on blank input and exits on a bad request.

## Setup

- Random `init` sets pane `0` active at the given size, next id `1`, empty history, default preset
  state, automatic sizing and detached mode on. Step 0 checks geometry and optionally JSON.
- Corpus `load` restores tree and pane order. `NEXT` is the first new tmux pane id or `999999`.
  `MW MH` is the tracked manual size or `- -`, always `- -` for `resize-window`. Reload resets
  presets and history, activates the first pane and preserves detached mode. The harness checks
  loaded geometry and `tiled`. `--json` restores focus. The harness resolves preset cycles/repeats
  and sends `preset-options` before `preset`.

## Comparison

The harness compares final V1 including checksum and pane rows, stripping `%` from tmux ids. Random
matches index order, shifting by the observed base. Corpus drops indices and sorts, also checking
order for swaps and rotations. Both check split and explicit layout-string refusal (`noop`), and
JSON-selection stderr minus one LF. Random checks window-resize status and state preservation on
refusal. `--json` compares exact dump hex, mapping empty tmux output to `none`.

## Coverage replies

Final `outside` or `undefined` ends random sequences before comparison. `undefined` on `window` goes
through normal checks. Matching `broken` ends random sequences. Corpus counts either status as a
skip and continues. `--skip-known` counts matching differences apart and ends random sequences.
`--tmux-only` bypasses the driver.

## Report

Under `--out`, `model` holds `status`, `tiled`, `canon` (V1), `panes`, `error` and optional `json`,
`json_hex`.

- `random.json` has `mismatches[]` with `seed`, `size`, `steps` and `mismatch` containing `step` (0
  init, then one-based), `history` (tmux commands), `tmux`, `model`, optional `reasons`,
  `tmux_exit`, `tmux_stderr`.
- `corpus.json` has `mismatches[]` with `scenario` and `steps[]` containing `line`,
  `model_commands`, `before` (V1), `tmux`, `model`, `reasons`, `tmux_exit`, `tmux_stderr`.

## What the driver supplies

Corpus filters floating panes, zoom, border status and scrollbars. The model's program returns
`outside` for otherwise eligible floating V2 input.

The driver needs tiled trees, offsets, tiling checks, pane order, id allocation, manual refits,
geometry commands and V1 read/write. `--json` adds focus, detached updates and V2 read/write with
retained empty splits.

## Gates

The gates for this driver use the seeds of the model's own gates:

```sh
tools/compare difftest.py layout-driver --random 2000 --steps 40 --seed 1000
tools/compare difftest.py layout-driver --random 300 --steps 40 --seed 1 --json
tools/compare difftest.py layout-driver --corpus CORPUS
```

`CORPUS` is a directory of scenario files.
