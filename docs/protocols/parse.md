# Parse driver protocol

`parsetest.py` is the command parser harness of tmuxspec, a Lean model of tmux.
With `--model PATH` it runs `PATH` in place of the model's `tmuxspec-parse` program.
`parse-driver` is the program this repo gives it. Cases parse a string, argv or file. This page
describes the harness at the model's commit `64c717f`.

## Process and framing

The harness runs `[PATH]` per worker with ASCII stdin, stdout and stderr pipes. Requests and replies
end in LF. Flush each reply. The harness batches setup lines near 4096 characters and reads
acknowledgements in order. Queries go one at a time. The harness strips trailing CR/LF from replies.
EOF closes the session.

## Requests and replies

Uppercase fields use two lowercase hex digits per byte or `-` for empty bytes. Fields use single
ASCII spaces, with no counts or quoting. `argv` means zero arguments and `argv -` means one empty
argument. The file name is always `2d` (`-`).

| Request | Harness accepts | Meaning |
| --- | --- | --- |
| `reset` | `ok` | Clear all case state |
| `env NAME VALUE` | `ok` | Put a plain environment entry |
| `home PATH` | `ok` | Set the current user's home |
| `userhome USER PATH` | `ok` | Append a named user's home |
| `alias DEFINITION` | `ok` | Append a `name=value` alias |
| `string DATA` | `ok HEX` or `error HEX` | Printed commands or parse error |
| `argv [ARG ...]` | `ok HEX` or `error HEX` | Printed commands or parse error |
| `file NAME DATA` | `ok HEX` | Verbose output, including any parse diagnostic |
| `hidden` | `ok [NAME ...]` | Hidden environment names in byte order |

Setup requires bare `ok`. Parse replies split on literal space into exactly two fields. `hidden`
takes `ok` and zero or more tokens. The harness also decodes uppercase hex and empty tokens. Every
reply of the model's program decodes on its matching request. Bare `ok` fails on parse queries.
`error HEX` fails on `file`, `hidden` and setup. A bad request makes the model's program exit.

## Setup

Each compared case clears state with `reset`, then loads `env` from `show-environment -g` and `-gh`,
`home` if known and `userhome` entries from passwd, then `alias` from
`show-options -sv command-alias`. The entries keep observer order. Both environment lists load as
plain entries. The model's program truncates aliases at NUL and splits at the first `=`, ignoring
entries without `=`. The driver keeps the resulting environment after parsing for `hidden`, sent
when both sides succeed.

## Comparison

| Kind | tmux observation and normalization |
| --- | --- |
| String | The observer escapes a terminal `;` for `set-option -s default-client-command`. `show-options -sv` gives the bytes before LF. For NUL inputs the control client joins logged commands with `;` with a space on each side and strips the `parse error: ` prefix. Leading NUL or LF anywhere on that path yields `embedded null byte`. |
| argv | `bind-key` then `list-keys -F '#{key_command}'`. The observer escapes terminal semicolons and pads to two arguments with `\;`. It removes the `off` sentinel and hidden-environment dump. The harness sends the original argv. The model's program prints separators as `\;` with a space on each side. |
| File | `source-file -n -v -` reads by length. Stdout includes line locations, diagnostics and final LF where printed. |

The harness compares string/argv status, then command or error bytes. Ordinary observer errors lose
one LF. When either side has `output`, it requires both and compares bytes regardless of status. On
joint success it compares ordered hidden names from `show-environment -ghs` and `hidden`.

## Coverage replies

In random and corpus, `outside` or `undefined` is a protocol error and case mismatch. The harness
restarts the model's program for later cases. A vanished tmux server counts separately as
`server_gone` and skips the model query. `--tmux-only` and the standalone observer bypass the model.

## Reports

`--out` gets `parse-random.json` and/or `parse-corpus.json`. `mismatches[]` entries are independent
cases with zero-based `index`, `kind`, `category` (random) or `source` (corpus), `input`, `tmux`,
`model` and optional `hidden_set_match`, `hidden_order_match`. Input has `text` and `hex` or `argv`
and `argv_hex`. Answers have `ok` plus `commands`, `error` or `output` with `hex`, or `ok: false`
with `protocol_error`. Hidden answers add `hidden` and `hidden_hex`. `--tmux-only` populates
`results`.

## What the driver supplies

The default `--kind both` sends strings and argv. Use `--kind file` for files or `--kind all` for
all three. Random `--nul` exercises NUL bytes in strings and files. `file` gives verbose output
without applying assignments.

The driver needs byte lexing, blocks, assignments, conditionals, variable and tilde expansion,
aliases, command lookup, argument validation and byte printers. It keeps case-local values and
hidden marks. The harness needs no command execution and no full format expansion. Every compared
case needs a protocol answer.

## Gates

The gates for this driver use the seeds of the model's own gates:

```sh
tools/compare parsetest.py parse-driver --random 5000 --seed 1
tools/compare parsetest.py parse-driver --corpus
```
