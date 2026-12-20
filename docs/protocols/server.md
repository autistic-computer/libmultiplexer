# Server driver protocol

`servertest.py` is the server harness of tmuxspec, a Lean model of tmux. It
compares transitions against `server-driver`. This page describes the harness at the model's commit
`64c717f`. The standalone `server_observe.py` runs tmux from JSON `setup/steps/attach`, with string
or `{"hex":"..."}` args and optional `stdin/stdin_hex`, emitting JSON lines with
`exit/stdout/stderr/state` or `server_gone` (invalid UTF-8 becomes `\xNN`).

## 1. Process and framing

The harness launches `--model PATH` without args, one ASCII process per worker. Flush
space-separated LF lines. `H` is lowercase hex (`-` empty), IDs and counts are decimal, and `-`
stands for the CLI caller or an absent session or path. Coverage sends one request with stdin
closed, in UTF-8.

`server-driver` enforces `REQUEST_LINE_BYTES_MAX` (4 MiB per line), `STORED_CONTEXT_BYTES_MAX`
(16 MiB stored caller context), and `STORED_FILES_MAX` (4,096 virtual files). It builds `Sim`
with `DRIVER_LIMITS` (256 sessions, 512 windows, 1,024 links, 1,024 panes, 256 panes per window,
1,024 queue depth), starts the clock at `DRIVER_EPOCH_MS` (`1_700_000_000_000` ms), and sets
`HostInfo.host` from the system hostname.[^driver-main]

## 2. Requests and replies

| Request | Reply from `server-driver` |
| --- | --- |
| `coverage` | `NAME ALIAS STATUS [DETAIL]` per command through EOF, exit 0 |
| `reset H EDITOR [H...]` | `ok`. Editor is `none` or hex. Tail holds global environment assignments. |
| `caller CLIENT DIRECTORY HOME`, `caller-env CLIENT [H...]` | `ok`. Hex paths or sorted `NAME=VALUE` assignments in hex. |
| `client H SESSION`, `client-bytes H SESSION` | `ok ID`. Hex name, session without `$` (or `-`). `ID` is the 0-based position in the live client list. |
| `notes on`, `notes off` | `ok`. Controls whether `note POS H` trailers are emitted. |
| `file H H` | `ok`. Virtual file path and content in hex. |
| `shell H STATUS [H...]` | `ok`. Scripted shell command override (command, exit status, optional stdout lines). |
| `host-spawn-fails H` | `ok`. Causes the next `StartPane` request to fail with the hex reason (used by `conformance/sequences/`). |
| `run CLIENT [H...]`, `text CLIENT H` | Command reply. Argv tokens or one config-text field. |
| `alert-activity PANE`, `alert-bell PANE`, `alert-tick SECONDS` | Command reply. Pane has no `%`. |
| `disconnect ID`, `event H` | Command reply. |
| `state` | Diagnostic lines through `.`. Contents are opaque. |
| `reset-owner`, `accept`, `account`, `lock-activity`, `lock-expire`, `unlock` | `outside <verb> is not built` when arguments parse cleanly. |

Malformed lines, non-UTF-8 lines, unknown client indexes or exceeded driver input limits answer
`bad`.[^driver-main]

In `coverage`, alias `-` means absent. `write_coverage` iterates `COMMAND_TABLE` (92 commands)
and emits `COVERAGE_STATUS` for every built command (5 `modelled`, 74 `partly ...`, 13
`outside ...`, matching the model's server coverage), or `outside not built` if a command had no
handler.[^driver-cov] The harness ignores short rows. Missing rows and `outside` mean uncovered.

A command reply is `ok N` or `error N H` (diagnostic in hex), then `N` hex lines, optional
`sent PANE H`, `note POS H` (only `ClientBytesKind::Control` when `notes on`) and `stdout-raw` (when
`ReplyKind::OkRaw`) trailers, then `.`. Single-line alternatives are `outside REASON` (non-ASCII
bytes replaced with `?`, CR/LF with space) or `bad`. `server-driver` does not emit `rejected`: an
invariant failure panics inside `Sim`. The harness rejects `bad`, `terminal`, `exit` and non-ID
client replies.[^driver-main]

## 3. Setup

The harness resets with observed `TZ=` assignments, sets CLI cwd/home/env and turns notes off. It
runs `set-option -s exit-empty off` and `set-option -g automatic-rename off`. It applies generated,
corpus or recorded setup. Ordinary corpus starts detached `w:0` (`main`, 80x24, `cat -`). Replay
rewrites scratch paths and client names. The harness registers unattached clients, sets caller
cwd/home/env, runs `attach-session -E -t SID -f FLAGS` and optional `refresh-client -C WxH`, and
compares initial dumps.

## 4. Comparisons and observation commands

Success requires exit 0 and empty stderr. Compare exact stdout (LF per line unless `stdout-raw`),
and error bytes against stderr minus one LF for nonzero exits. Timeout fails. `sent` is parsed
only. Per client, compare notices with guard timestamps replaced by `*`, guard counters rebased
by each side's minimum, and consecutive detach notices sorted. Control guard blocks supply
output and diagnostics. Bell merges activity then bell notices.

Shared CLI dumps after setup and changing steps compare bytes. Tmux rows drive generation. Known
rules mask marked fields or reused client last-session values. Filter untouched tmux-only
baseline env.

```text
display-message -p META
list-sessions -O index -F SESS
list-windows -a -F WIN
list-panes -a -F PANE
list-clients -O name -F CLIENT
list-buffers -O creation -F BUF
show-buffer -b NAME
list-keys -F KEY
show-environment -t SID [-h]
show-environment -g [-h]
show-options -sH -F OS::OPT
show-options -gH -F OGS::OPT
show-options -gwH -F OGW::OPT
show-options -H -t SID -F OSE:SID:OPT
show-options -wH -t WID -F OWI:WID:OPT
show-options -pH -t PID -F OPA:PID:OPT
```

Windows and panes require sessions. Clients require control presence or history and coverage.
Store and option dumps follow touched scopes and skips. Backslash-escape final buffer-name
semicolons. Tmux-only probes are `display-message -p '#{pid}'`, `show-options -sv exit-empty`,
`show-environment -g`, `list-clients -F '#{client_name}'`, `display-message -p -l __SYNC_N__`,
`capture-pane -p -S - -t PID`, `has-session`, and
`list-windows -a -F '#{session_id}:#{window_index}:#{window_id}'`.

Join wrapped template lines directly. Substitute named suffixes (`OPT`, `ENV`, `MON`). `n:` gives
byte lengths. Standalone substitutes `OBS_*`, uses literal `;` between batched commands, and
reads environment via loops. Startup also probes `list-sessions -F '#{session_id}'`. Other
commands follow.

```text
display-message -p OBS_META
display-message -p EG:#{V|g:ENV}
show-hooks -gB -F MGS::MON
show-hooks -gwB -F MGW::MON
list-sessions -O activity -F SA:#{session_id}
list-sessions -O creation -F SC:#{session_id}
list-clients -O activity -F CA:#{n:client_name}:#{client_name}
tmux -C list-windows -a -F "#{window_id} #{window_layout} #{window_visible_layout}"
show-hooks -B -t SID -F MSE:SID:MON
show-hooks -wB -t WID -F MWI:WID:MON
show-hooks -pB -t PID -F MPA:PID:MON
list-panes -t WID -O activity -F PA:WID:#{pane_id}
```

```text
META
M:#{next_session_id}:#{server_sessions}:#{pane_marked_set}

SESS
S:#{session_id}:#{n:session_name}:#{session_name}:#{session_windows}:#{active_window_index}:
#{last_window_index}:#{n:session_stack}:#{session_stack}:#{session_marked}:#{session_attached}:
#{session_many_attached}:#{n:session_attached_list}:#{session_attached_list}:#{session_grouped}:
#{n:session_group}:#{session_group}:#{session_group_size}:#{session_group_attached}:
#{session_group_many_attached}:#{n:session_group_attached_list}:#{session_group_attached_list}:
#{n:session_group_list}:#{session_group_list}:#{n:session_path}:#{session_path}:#{session_activity_flag}:
#{session_bell_flag}:#{session_silence_flag}:#{n:session_alert}:#{session_alert}:#{n:session_alerts}:
#{session_alerts}:#{session_active}:#{session_format}

WIN
W:#{session_id}:#{window_index}:#{window_id}:#{n:window_name}:#{window_name}:#{window_width}:#{window_height}:
#{window_cell_width}:#{window_cell_height}:#{window_manual_width}:#{window_manual_height}:#{window_active}:
#{window_last_flag}:#{window_start_flag}:#{window_end_flag}:#{window_stack_index}:#{window_marked_flag}:
#{window_activity_flag}:#{window_bell_flag}:#{window_silence_flag}:#{window_zoomed_flag}:#{window_linked}:
#{window_linked_sessions}:#{window_active_sessions}:#{window_active_clients}:#{n:window_active_clients_list}:
#{window_active_clients_list}:#{window_panes}:#{window_modal_pane}:#{n:window_flags}:#{window_flags}:
#{n:window_raw_flags}:#{window_raw_flags}:#{window_format}:#{n:window_layout}:#{window_layout}:
#{n:window_visible_layout}:#{window_visible_layout}

PANE
P:#{session_id}:#{window_index}:#{window_id}:#{pane_id}:#{pane_index}:#{pane_left}:#{pane_top}:#{pane_right}:
#{pane_bottom}:#{pane_x}:#{pane_y}:#{pane_width}:#{pane_height}:#{pane_unzoomed_width}:#{pane_unzoomed_height}:
#{pane_at_top}:#{pane_at_bottom}:#{pane_at_left}:#{pane_at_right}:#{pane_z}:#{pane_active}:#{pane_last}:
#{pane_marked}:#{pane_marked_set}:#{pane_floating_flag}:#{pane_modal_flag}:#{pane_zoomed_flag}:
#{pane_input_off}:#{pane_synchronized}:#{pane_pipe}:#{n:pane_flags}:#{pane_flags}:#{pane_format}:
#{n:pane_start_command}:#{pane_start_command}:#{n:pane_start_path}:#{pane_start_path}

BUF
B:#{n:buffer_name}:#{buffer_name}:#{buffer_size}:#{n:buffer_sample}:#{buffer_sample}:#{n:buffer_full}:
#{buffer_full}

CLIENT
C:#{n:client_name}:#{client_name}:#{session_id}:#{n:client_session}:#{client_session}:#{n:client_last_session}:
#{client_last_session}:#{n:client_flags}:#{client_flags}:#{n:client_key_table}:#{client_key_table}:
#{client_width}:#{client_height}:#{client_readonly}:#{client_control_mode}:#{client_utf8}:#{client_prefix}:
#{session_active}

KEY
K:#{n:key_table}:#{key_table}:#{n:key_string}:#{key_string}:#{key_repeat}:#{n:key_note}:#{key_note}:
#{n:key_command}:#{key_command}

OPT
#{n:option_name}:#{option_name}:#{option_has_array_key}:#{n:option_array_key}:#{option_array_key}:
#{option_has_value}:#{option_is_array}:#{option_is_string}:#{option_is_hook}:#{option_is_user}:
#{n:option_value}:#{option_value}

ENV
#{n:environ_name}:#{environ_name}:#{environ_hidden}:#{environ_removed}:#{n:environ_value}:#{environ_value}|

MON
#{n:option_name}:#{option_name}:#{n:hook_monitor_target}:#{hook_monitor_target}:#{n:hook_monitor_format}:
#{hook_monitor_format}

OBS_META
M:#{next_session_id}:#{n:buffer_name}:#{buffer_name}

OBS_SESS
S:#{session_id}:#{n:session_name}:#{session_name}:#{session_grouped}:#{n:session_group}:#{session_group}:
#{session_group_size}:#{n:session_path}:#{session_path}:#{active_window_index}:#{n:session_stack}:
#{session_stack}:#{session_attached}:#{session_windows}:#{session_activity_flag}:#{session_bell_flag}:
#{session_silence_flag}:#{session_marked}:#{n:session_alerts}:#{session_alerts}:#{n:session_group_list}:
#{session_group_list}:#{V|s:ENV}

OBS_WIN
W:#{session_id}:#{window_index}:#{window_id}:#{n:window_name}:#{window_name}:#{window_width}:#{window_height}:
#{window_manual_width}:#{window_manual_height}:#{window_active}:#{window_last_flag}:#{window_stack_index}:
#{window_marked_flag}:#{window_activity_flag}:#{window_bell_flag}:#{window_silence_flag}:#{window_zoomed_flag}:
#{window_linked}:#{window_linked_sessions}:#{window_modal_pane}:#{n:window_raw_flags}:#{window_raw_flags}:
#{n:window_layout}:#{window_layout}:#{n:window_visible_layout}:#{window_visible_layout}

OBS_PANE
P:#{session_id}:#{window_index}:#{window_id}:#{pane_id}:#{pane_index}:#{pane_left}:#{pane_top}:#{pane_right}:
#{pane_bottom}:#{pane_width}:#{pane_height}:#{pane_unzoomed_width}:#{pane_unzoomed_height}:#{pane_z}:
#{pane_active}:#{pane_last}:#{pane_marked}:#{pane_floating_flag}:#{pane_modal_flag}:#{pane_zoomed_flag}:
#{pane_input_off}:#{pane_synchronized}:#{pane_in_mode}:#{n:pane_mode}:#{pane_mode}:#{pane_pipe}:#{pane_dead}:
#{pane_dead_status}:#{n:pane_dead_signal}:#{pane_dead_signal}:#{pane_pid}:#{n:pane_flags}:#{pane_flags}:
#{n:pane_title}:#{pane_title}:#{n:pane_start_command}:#{pane_start_command}:#{n:pane_start_command_list}:
#{pane_start_command_list}:#{n:pane_start_path}:#{pane_start_path}

OBS_CLIENT
C:#{n:client_name}:#{client_name}:#{n:client_tty}:#{client_tty}:#{session_id}:#{n:client_session}:
#{client_session}:#{n:client_last_session}:#{client_last_session}:#{n:client_key_table}:#{client_key_table}:
#{client_readonly}:#{client_control_mode}:#{client_utf8}:#{client_prefix}:#{client_width}:#{client_height}:
#{n:client_flags}:#{client_flags}

OBS_BUF
B:#{n:buffer_name}:#{buffer_name}:#{buffer_size}
```

## 5. Outside

`outside` ends setup, ordinary steps or dumps and counts apart. Edge probes skip tmux and
continue on the same model unless rejected. `--prefer-covered` resamples outside candidates
except possible invariant reasons. Corpus loading stops at uncovered commands. Fixed corpus
cases, disposition cases and replays fail on short compared-step counts. A final dump can end
after all steps were counted.

Every `outside` reason `server-driver` can emit:[^driver-main] [^driver-host]

Protocol verbs that are not built (`parse_outside_request`):

| Reason | Meaning |
| --- | --- |
| `reset-owner is not built`, `accept is not built`, `account is not built` | Access-control wire requests are out of scope for the library. |
| `lock-activity is not built`, `lock-expire is not built`, `unlock is not built` | Lock-timer wire requests are not wired in `server-driver`. |

Timing and subscription guards before a command runs (`background_job_outside_for_argv`,
`background_job_outside_for_text`):

| Reason | Meaning |
| --- | --- |
| `background if-shell job timing is nondeterministic` | `if-shell -b` without `-F` runs a background child process that `servertest.py` does not settle. |
| `exit sweep and pending job order` | `run-shell -b` starts a shell job or schedules a command with an explicit valid delay. tmux's answer depends on whether the job ends before the caller's exit sweep. |
| `subscription timer` | `refresh-client -B` adds a control-mode subscription driven by wall-clock timers. |

Job, file, glob and delay guards of the driver's host (`RealHost`, `submit_command_hosted`):

| Reason | Meaning |
| --- | --- |
| `shell job invoked tmux` | A shell job ran the `tmux` stub placed first in `PATH` instead of plain shell work. |
| `shell job output exceeded limit` | Captured job stdout exceeded `JOB_OUTPUT_BYTES_MAX` (4 MiB). |
| `shell job timed out` | Job ran past `JOB_TIMEOUT_MS` (5 seconds) and was killed. |
| `delayed run-shell exceeded timeout` | Foreground `run-shell -d` delay exceeded `JOB_TIMEOUT_MS` (5 seconds). |
| `pane program not found` | The step started a pane that still exists, with several arguments run directly, and its program is not an executable file on the pane's `PATH`, and no `host-next-pane-exits` scripted its exit. In tmux the exec fails and the pane dies, and the driver runs no pane processes to see it. |
| `file read exceeded size limit` | `ReadFile` exceeded `FILE_READ_BYTES_MAX` (16 MiB). |
| `glob work limit exceeded` | Real filesystem glob exceeded `GLOB_WORK_MAX` (65,536 steps). |
| `too many glob matches` | Real filesystem glob exceeded `GLOB_RESULTS_MAX` (4,096 paths). |
| `source-file glob character class locale unavailable` | A glob pattern with `[...]` met a non-ASCII filename. |
| `glob match step limit exceeded` | `path_glob::matches` exceeded its step limit on a candidate name. |

Observations that only a host has, checked after a step (`finish_command_step`):

| Reason | Meaning |
| --- | --- |
| `pane output affects alerts or hooks` | The command wrote bytes to a pane whose window has alert monitors or alert hooks active. |
| `destroy-unattached` | A command-line caller's step left a session with no client and `destroy-unattached` set. tmux removes it only at the next sweep, and which step that is depends on the caller's exit. |
| `automatic rename needs the 500 ms timer` | A window's active pane changed within half a second of its last rename check. The new name waits for a timer, and the driver's clock does not move. |
| `pane_current_command needs pane process` | The command queried `pane_current_command` after bytes were written to a live pane. |
| `history_bytes needs pane history` | Default `list-panes` (without `-F`) emitted `[history ... bytes] %`, which depends on scrollback. |

Engine `ReplyKind::NotBuilt` reasons (`write_step_reply`):

- Unbuilt commands: `capture-pane needs pane contents`, `pipe-pane needs pane contents`,
  `clear-history needs pane contents`, `display-popup needs host popup terminal lifecycle (open,
  resize, close, exit status)`, `client access control (who may connect) is out of scope for the
  library`.
- Unbuilt command forms: `command block argument is not built`, `flag is not built`,
  `display-message -I is not built`, `display-message -v is not built`, `pane stdin input is not
  built`, `wait for pane exit is not built`, `resize-pane -T needs pane contents`, `floating panes
  are not built`, `default-shell host path check is not built`, `key formatting is not built`, `key
  conversion is not built`, `option command is not built`, `format expansion is not built`,
  `monitor hooks are not built`, `hook execution is not built`, `armed hook firing is not built`,
  `show-buffer without registered client is not built`, `show-buffer on attached terminal client is
  not built`, `unsupported key spelling`, `unsupported format`, `non-ASCII literal keys in
  key-table dispatch are not built`, `show-messages -T needs terminal info capabilities from host`,
  `show-messages -J needs host job process state`, `CLI caller waits`, `command-line waiter name
  unavailable`, `trailing # in format is not built`, `format escape or shorthand is not built`,
  `format variable is not built`, `format modifier or conditional is not built`, `unclosed format
  expression is not built`, `timer delay outside decimal range`, `run-shell -C without command`,
  `source-file glob character class locale unavailable`, `kill pane on mode exit (-k) is not
  built`, `pane content search needs pane contents from host`, `editing in an external editor needs
  host temp-file and interactive editor pane support`, `pane content format variable is not built`.
- Target and format outside reasons: `mouse target is not covered`, `pane fact request is not
  built`, and every `multiplexer_format::OutsideReason::message` string (`job`, `regex`,
  `strftime`, `pane search`, `floating-point arithmetic`, `non-ASCII display width`, `same-kind
  loop reentry`, `time overflow`, `locale-dependent glob`, `glob past its work limit`,
  `unmodelled server observation`, `unspecified time render`).

## 6. Reports

`server-{random,corpus,replay}.json` under `--out`. `mismatches[]` has `index/setup/clients`,
optional `seed/source`, `phase/step_index` (setup -1), `dump_name/prefix/client`, payload
(`argv/argv_hex`, `text` or alert fields), optional `files`, `tmux/model` and diagnostic
`model_state`. Notes add `tmux_notes_norm/model_notes_norm`. tmux carries `exit/stdout/stderr`,
optional timeout and notes. Model carries `ok/lines`, optional error/sent/notes, or
`protocol_error`. Required-comparison records instead carry `outside, expected_steps,
compared_steps`.

## 7. Driver host

`server-driver` wraps `multiplexer-sim` with `RealHost` for shell jobs and files while keeping
`multiplexer-sim` free of I/O for scripted tests:[^driver-host] [^driver-main]

- `RunJob` runs `/bin/sh` with `argv[0] = "sh"` and `-c <command>`, matching `job_run` in `job.c`
  when `JOB_DEFAULTSHELL` is unset (`run-shell` and `if-shell`). Standard input goes to
  `/dev/null`. Standard error goes to `/dev/null` for `JobStderr::Discard`, or merges into the
  captured stdout pipe for `JobStderr::Capture`. Standard output is captured up to 4 MiB. The
  working directory follows `job.c`: requested directory (relative to the CLI caller's
  directory), or the CLI directory when none was requested, then `HOME`, then `/`, with `PWD`
  updated to match. The child environment starts from the CLI caller's `caller-env` (or a minimal
  `PATH`/`HOME`/`SHELL`/`EDITOR`/`LANG=C.UTF-8`/`LC_ALL=C.UTF-8` fallback when unset), prepends
  a temporary `tmux` stub directory to `PATH`, clears `TMUX`/`TMUX_PANE` and removed or hidden
  global entries, and overlays the request's environment. A job has a 5 second time limit; past
  that limit the driver kills the process and answers `outside shell job timed out`.
- Protocol `shell` overrides take precedence over running a real shell.
- `ReadFile`, `WriteFile` and `GlobPaths` operate on the real filesystem, stripping Rust's
  `(os error N)` suffix so error strings match `strerror(errno)`. Protocol `file` entries remain
  a fallback for `ReadFile` when missing on disk and are merged into `GlobPaths`. Reading `-`
  returns protocol `-` bytes when supplied, or empty bytes (matching `stdin=/dev/null`).
- After each hosted step, `sync_started_pane_facts` resolves each newly started pane's real
  working directory (`resolve_pane_cwd`) and pushes `PaneFact::WorkingDirectory`.
- The driver compares immediate `run-shell -b -C` command lists, including their nested commands.
  Background shell jobs, explicitly delayed background commands and `if-shell -b` without `-F`
  answer `outside` before running. Foreground `run-shell -d <delay>` advances the driver's
  clock to the deadline when within the 5 second limit and answers `outside` above it.
- When `MUX_DIFFERENCES_LOG` is set, the driver appends one JSON line per step that took a
  recorded fix: `{"cwd":<hex|null>,"home":<hex|null>,"request":<wire line>,"quirks":[...]}`.
  `tools/sort-mismatches` matches a server mismatch against that log only when the sequence's
  `cwd`/`home` and a request executed at or before the mismatching step logged recorded fixes.

## 8. Gates

`tools/server-gates` and `tools/server-gates full` run the gates for this driver against
`server-driver`, with the seeds of the model's own gates. See
[comparing with tmux](../comparing.md#server-gates).

[^driver-main]: `drivers/server/src/main.rs`, `DRIVER_LIMITS`, `DRIVER_EPOCH_MS`, `parse_outside_request`, `submit_command_hosted`, `finish_command_step`, `sync_started_pane_facts`, `write_step_reply`
[^driver-host]: `drivers/server/src/host.rs`, `RealHost`, `JOB_TIMEOUT_MS`, `JOB_OUTPUT_BYTES_MAX`, `FILE_READ_BYTES_MAX`, `GLOB_WORK_MAX`, `GLOB_RESULTS_MAX`, `background_job_outside_for_argv`, `background_job_outside_for_text`
[^driver-cov]: `drivers/server/src/coverage.rs`, `COVERAGE_STATUS`, `write_coverage`
