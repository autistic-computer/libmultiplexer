# Commands

All 92 commands of tmux are built. They sit in `BASE_TABLE`
(`crates/multiplexer-engine/src/table.rs`) and are registered through the `COMMANDS` lists in ten
files under `crates/multiplexer-engine/src/commands/`.[^table] One command has a form of its own
that is not built: `source-file`, when the host reports that its glob matcher cannot evaluate a
locale character class on non-ASCII bytes. The shared paths below can also answer `NotBuilt`.

Each command group has its own file under `commands/`. Format variables are under `variables/`.
State that belongs to one group sits beside them (`hooks.rs`, `alerts.rs`, `clients.rs`,
`modes.rs`). The interactive commands are built on `multiplexer-modes`. Each group has its record
of differences under `conformance/` and its tests under `crates/multiplexer-sim/tests/`.

## Shared not-built paths

Two checks that every command shares can answer `NotBuilt`.[^commands]

### Format expansion

A format feature outside the library returns its reason (`expand_error_result` in
`commands/mod.rs`, `OutsideReason::message` in `crates/multiplexer-format/src/types.rs`):

- `regex`, for locale-dependent classes or work limits;
- `strftime`, when no time zone is set;
- `locale-dependent glob`;
- `glob past its work limit`;
- `unmodelled server observation`, for the client environment form `#{V/c:...}`;
- `unspecified time render`.

`#(command)` jobs are built. They run asynchronously through `FormatJobStore` and a streaming
`RequestKind::RunJob` (`JobOutputMode::Stream`, `Input::JobOutput`, `RequestKind::CancelJob`), and
an expansion returns the last cached output at once.

The five on-demand pane facts are built too: `HistoryAllBytes`, `MouseWord`, `MouseLine`,
`MouseHyperlink`, and `PaneSearch` for `#{C:...}`. They return `ExpandError::NeedFacts`. That
pauses the command's queue on one batched `RequestKind::QueryPaneFacts`, keeps the earlier state
until the host answers, resumes when it does, and drops the facts afterward. Outside a command,
the same pause holds an async evaluation: a chooser rebuild, an automatic window rename, a hook
monitor or a control subscription.[^modes]

### Target resolution and flag guards

A mouse target that is not covered returns `mouse target is not covered`
(`find::NotCoveredReason::MouseTarget`).

`check_allowed_flags` returns `flag is not built` for a flag that is not in a command's list. Every
tmux flag of each checked command is in its list.

## Commands

Files are under `crates/multiplexer-engine/src/commands/`.[^table] [^commands] The status is one
of:

- `built`: no form of the command returns `NotBuilt`, beyond the shared paths above;
- `built (partial)`: built, and the forms in the last column return `CommandResult::NotBuilt`.

| Command | Handler file | Status | Unbuilt forms and reasons |
| --- | --- | --- | --- |
| `attach-session` | `client_commands.rs` | built | none |
| `bind-key` | `key_commands.rs` | built | none |
| `break-pane` | `pane_commands.rs` | built | none |
| `capture-pane` | `pane_commands.rs` | built | none |
| `choose-buffer` | `mode_commands.rs` | built | none |
| `choose-client` | `mode_commands.rs` | built | none |
| `choose-tree` | `mode_commands.rs` | built | none |
| `clear-history` | `pane_commands.rs` | built | none |
| `clear-prompt-history` | `mode_commands.rs` | built | none |
| `clock-mode` | `mode_commands.rs` | built | none |
| `command-prompt` | `mode_commands.rs` | built | none |
| `confirm-before` | `mode_commands.rs` | built | none |
| `copy-mode` | `mode_commands.rs` | built | none |
| `customize-mode` | `mode_commands.rs` | built | none |
| `delete-buffer` | `store_commands.rs` | built | none |
| `detach-client` | `client_commands.rs` | built | none |
| `display-menu` | `mode_commands.rs` | built | none |
| `display-message` | `setup_commands.rs` | built | none |
| `display-panes` | `mode_commands.rs` | built | none |
| `display-popup` | `mode_commands.rs` | built | none |
| `find-window` | `mode_commands.rs` | built | none |
| `has-session` | `setup_commands.rs` | built | none |
| `if-shell` | `queue_commands.rs` | built | none |
| `join-pane` | `pane_commands.rs` | built | none |
| `kill-pane` | `pane_commands.rs` | built | none |
| `kill-server` | `client_commands.rs` | built | none |
| `kill-session` | `window_commands.rs` | built | none |
| `kill-window` | `window_commands.rs` | built | none |
| `last-pane` | `pane_commands.rs` | built | none |
| `last-window` | `window_commands.rs` | built | none |
| `link-window` | `window_commands.rs` | built | none |
| `list-buffers` | `store_commands.rs` | built | none |
| `list-clients` | `client_commands.rs` | built | none |
| `list-commands` | `queue_commands.rs` | built | none |
| `list-keys` | `key_commands.rs` | built | none |
| `list-panes` | `setup_commands.rs` | built | none |
| `list-sessions` | `setup_commands.rs` | built | none |
| `list-windows` | `setup_commands.rs` | built | none |
| `load-buffer` | `store_commands.rs` | built | none |
| `lock-client` | `client_commands.rs` | built | none |
| `lock-server` | `client_commands.rs` | built | none |
| `lock-session` | `client_commands.rs` | built | none |
| `move-pane` | `pane_commands.rs` | built | none |
| `move-window` | `window_commands.rs` | built | none |
| `new-pane` | `pane_commands.rs` | built | none |
| `new-session` | `window_commands.rs` | built | none |
| `new-window` | `window_commands.rs` | built | none |
| `next-layout` | `pane_commands.rs` | built | none |
| `next-window` | `window_commands.rs` | built | none |
| `paste-buffer` | `store_commands.rs` | built | none |
| `pipe-pane` | `pane_commands.rs` | built | none |
| `previous-layout` | `pane_commands.rs` | built | none |
| `previous-window` | `window_commands.rs` | built | none |
| `refresh-client` | `client_commands.rs` | built | none |
| `rename-session` | `window_commands.rs` | built | none |
| `rename-window` | `window_commands.rs` | built | none |
| `resize-pane` | `pane_commands.rs` | built | none |
| `resize-window` | `pane_commands.rs` | built | none |
| `respawn-pane` | `pane_commands.rs` | built | none |
| `respawn-window` | `pane_commands.rs` | built | none |
| `rotate-window` | `pane_commands.rs` | built | none |
| `run-shell` | `queue_commands.rs` | built | none |
| `save-buffer` | `store_commands.rs` | built | none |
| `select-layout` | `pane_commands.rs` | built | none |
| `select-pane` | `pane_commands.rs` | built | none |
| `select-window` | `window_commands.rs` | built | none |
| `send-keys` | `key_commands.rs` | built | none |
| `send-prefix` | `key_commands.rs` | built | none |
| `server-access` | `client_commands.rs` | built | none |
| `set-buffer` | `store_commands.rs` | built | none |
| `set-environment` | `store_commands.rs` | built | none |
| `set-hook` | `option_commands.rs` | built | none |
| `set-option` | `option_commands.rs` | built | none |
| `set-window-option` | `option_commands.rs` | built | none |
| `show-buffer` | `store_commands.rs` | built | none |
| `show-environment` | `store_commands.rs` | built | none |
| `show-hooks` | `option_commands.rs` | built | none |
| `show-messages` | `client_commands.rs` | built | none |
| `show-options` | `option_commands.rs` | built | none |
| `show-prompt-history` | `mode_commands.rs` | built | none |
| `show-window-options` | `option_commands.rs` | built | none |
| `source-file` | `queue_commands.rs` | built (partial) | host-reported locale glob failure on non-ASCII character class (`"source-file glob character class locale unavailable"`, because the library has no C locale tables and relays the host's refusal) |
| `split-window` | `pane_commands.rs` | built | none |
| `start-server` | `client_commands.rs` | built | none |
| `suspend-client` | `client_commands.rs` | built | none |
| `swap-pane` | `pane_commands.rs` | built | none |
| `swap-window` | `window_commands.rs` | built | none |
| `switch-client` | `client_commands.rs` | built | none |
| `switch-mode` | `mode_commands.rs` | built | none |
| `unbind-key` | `key_commands.rs` | built | none |
| `unlink-window` | `window_commands.rs` | built | none |
| `wait-for` | `hook_commands.rs` | built | none |

## What the server gates compare

The server gates run the server harness of tmuxspec, a Lean model of tmux,
against `server-driver` and a real tmux. The [server protocol](protocols/server.md) page has the
wire format, and [comparing](comparing.md#server-gates) says how to run the gates.

Both sides get the same steps. The harness compares the status, the output, the error bytes and
the control notices after normalizing them. `sent` trailers are parsed. State dumps run after
setup and after each step classified as changing, which includes a command with active hooks.
Window and pane dumps need a session. Client dumps need a control client, current or past. Option
and store dumps follow the scopes a step touched.

Each dump is one command with a template of colon-separated fields. In the templates below, `x`
means `#{x}`, `+x` means `#{n:x}:#{x}` (the byte length, then the value), and a capital is a
literal tag. Together they read 118 distinct variables.

| State | Command |
| --- | --- |
| Server, mark | `display-message -p` |
| Sessions, groups, alerts | `list-sessions -O index -F` |
| Windows, links, layouts | `list-windows -a -F` |
| Panes, geometry, spawn | `list-panes -a -F` |
| Clients | `list-clients -O name -F` |
| Buffers | `list-buffers -O creation -F`, then `show-buffer -b NAME` for each buffer |
| Keys | `list-keys -F` |
| Environment | `show-environment -g` and `show-environment -t SID`, each with and without `-h` |
| Options, hooks | `show-options FLAGS -F PREFIX+suffix` |

The templates:

```text
M next_session_id server_sessions pane_marked_set

S session_id +session_name session_windows active_window_index last_window_index +session_stack
  session_marked session_attached session_many_attached +session_attached_list session_grouped
  +session_group session_group_size session_group_attached session_group_many_attached
  +session_group_attached_list +session_group_list +session_path session_activity_flag
  session_bell_flag session_silence_flag +session_alert +session_alerts session_active
  session_format

W session_id window_index window_id +window_name window_width window_height window_cell_width
  window_cell_height window_manual_width window_manual_height window_active window_last_flag
  window_start_flag window_end_flag window_stack_index window_marked_flag window_activity_flag
  window_bell_flag window_silence_flag window_zoomed_flag window_linked window_linked_sessions
  window_active_sessions window_active_clients +window_active_clients_list window_panes
  window_modal_pane +window_flags +window_raw_flags window_format +window_layout
  +window_visible_layout

P session_id window_index window_id pane_id pane_index pane_left pane_top pane_right pane_bottom
  pane_x pane_y pane_width pane_height pane_unzoomed_width pane_unzoomed_height pane_at_top
  pane_at_bottom pane_at_left pane_at_right pane_z pane_active pane_last pane_marked
  pane_marked_set pane_floating_flag pane_modal_flag pane_zoomed_flag pane_input_off
  pane_synchronized pane_pipe +pane_flags pane_format +pane_start_command +pane_start_path

C +client_name session_id +client_session +client_last_session +client_flags +client_key_table
  client_width client_height client_readonly client_control_mode client_utf8 client_prefix
  session_active

B +buffer_name buffer_size +buffer_sample +buffer_full

K +key_table +key_string key_repeat +key_note +key_command
```

The option dump runs once per scope, in this order:

| Flags | Prefix |
| --- | --- |
| `-sH` | `OS::` |
| `-gH` | `OGS::` |
| `-gwH` | `OGW::` |
| `-H -t SID` | `OSE:SID:` |
| `-wH -t WID` | `OWI:WID:` |
| `-pH -t PID` | `OPA:PID:` |

Its suffix:

```text
+option_name option_has_array_key +option_array_key option_has_value option_is_array
  option_is_string option_is_hook option_is_user +option_value
```

Some probes run on tmux alone, such as `display-message -p '#{pid}'`,
`list-clients -F '#{client_name}'` and
`list-windows -a -F '#{session_id}:#{window_index}:#{window_id}'`.

Run by itself, the model's state observer also reads:

- the environment: `environ_name`, `environ_hidden`, `environ_removed`, `environ_value`;
- hook monitors: `hook_monitor_target`, `hook_monitor_format`;
- `client_tty`;
- pane facts: `pane_in_mode`, `pane_mode`, `pane_dead`, `pane_dead_status`, `pane_dead_signal`,
  `pane_pid`, `pane_title`, `pane_start_command_list`.

A separate variable harness tests every format variable the model classifies as modelled or
conditional, directly and inside `S`, `W` and `P` loops, across four setups.

## Coverage and what the server gates cannot check

`coverage` returns `NAME ALIAS STATUS [DETAIL]`. `server-driver` prints the model's 92 rows: 5
`modelled`, 74 `partly` and 13 `outside`.[^driver-cov] A missing row and an `outside` row both
count as not covered. The detail never filters flags.

How the harness uses coverage:

- It gates the client, buffer and key dumps, and the key choices in normal and invalid generation.
- An ordinary `outside` command ends a random sequence. An edge probe can skip it.
- `--prefer-covered` draws eligible arguments or text again, up to 40 tries, then falls back to
  `has-session`. Inputs that come from a file are not drawn again.
- A corpus file is kept up to its first command that is not covered or not known (any command in
  a chain counts), short-lived spawn, NUL, stop directive or disabled chain. A file with nothing
  before that point is left out.
- A bare `--corpus` adds the fixed files and appends seven rekey cases whatever the coverage.
- In the fixed cases it keeps, the rekey cases and replays, every step must be compared.

The server harness cannot check interactive modes, drawing, real pane I/O or wall-clock timers. It
uses `capture-pane` on tmux alone to confirm pane output for alert inputs, and a real
`kill-server` ends the sequence before replies are compared.

The 13 commands that `coverage` reports as `outside` are checked another way: by the scripts in
`tools/reference/` (`viewtest.py`, `prompttest.py`, `treetest.py`, `inputtest.py`), the scenarios
in `conformance/sequences/`, and the `multiplexer-sim` tests.
[Comparing](comparing.md#checks-outside-the-model) says how to run them.

| Outside commands in `coverage` | tmux source |
| --- | --- |
| `choose-buffer`, `choose-client`, `choose-tree`, `customize-mode`, `switch-mode`, `display-panes`, `find-window` | `cmd-choose-tree.c`, `cmd-find-window.c`, `mode-tree.c`, `window-{buffer,client,tree,customize}.c` |
| `copy-mode`, `clock-mode` | `cmd-copy-mode.c`, `window-copy.c`, `window-clock.c` |
| `command-prompt`, `confirm-before` | `cmd-command-prompt.c`, `cmd-confirm-before.c`, `status.c` |
| `display-menu`, `display-popup` | `cmd-display-menu.c`, `menu.c`, `popup.c` |

Popups are separate from menus. A popup is installed as soon as it opens, keeps the key modes it
opened with, and updates pane focus when it opens and when it closes.

[^table]: `crates/multiplexer-engine/src/table.rs`, `BASE_TABLE`, `COMMAND_TABLE`, `WAVE_REGISTRATIONS`
[^commands]: `crates/multiplexer-engine/src/commands/mod.rs`, `check_allowed_flags`, `expand_error_result`
[^modes]: `crates/multiplexer-engine/src/modes/drag.rs`, `apply_key_step_in_context`
[^driver-cov]: `drivers/server/src/coverage.rs`, `COVERAGE_STATUS`, `write_coverage`
