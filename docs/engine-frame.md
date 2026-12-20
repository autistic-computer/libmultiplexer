# Engine frame

The engine has a table of tmux's 92 commands, one command queue per client, one per command line
submitted with no client, and a global queue for hooks and events that have no client. A command
line runs after the client queues, and one that waits on the host holds the command lines submitted
after it, except while it waits in `wait-for`. There are ten files under
`crates/multiplexer-engine/src/commands/` holding every command handler. A
handler is a plain function that gets a `CommandContext` and returns a `CommandResult`. Adding or
changing a command touches the file of its group. The [commands](commands.md) page lists every
command, its file, and any forms that answer not built.

## A handler

```rust
fn exec_rename_window(ctx: &mut CommandContext<'_>) -> CommandResult
```

`CommandResult` has nine variants:[^context]

| Variant | When to return it |
| --- | --- |
| `Done` | The command succeeded. Emits printed lines, raw output or exit status, runs hooks and notifications, and lets the rest of its `;` group continue. |
| `QuietError` | The command failed without printing an error message (for example `unbind-key -q`). Drops the rest of its `;` group, closes an open control guard with `%error`, and runs error hooks. |
| `Error(Vec<u8>)` | The command failed with tmux's error bytes. Drops the rest of its `;` group, closes an open control guard with `%error`, and runs error hooks. |
| `ContinueError(Vec<u8>)` | Emits an error message and closes a control guard with `%end`, without dropping later commands in the same `;` group (for example file I/O failures in `load-buffer` or `save-buffer`, or a bad `-d` delay in `display-panes`). |
| `NotBuilt(&'static str)` | The command, flag or form is not built. Emits `ReplyKind::NotBuilt` and drops the rest of its `;` group. |
| `Wait { request, on_complete }` | The command needs an answer from the host. Suspends this queue until a matching completion arrives, then runs `on_complete(ctx, outcome)`. |
| `NeedFacts { queries, resume, trace }` | One or more format expansions needed on-demand pane facts. Sends one batched `RequestKind::QueryPaneFacts` and parks this client's queue. [Resumable handlers](#resumable-handlers) has the rules for `resume` and `trace`. |
| `Park(WaitRequest)` | Parks this client's queue on a `wait-for` channel, lock or event (`ChannelWait`, `ChannelLock`, `Event`) until woken. |
| `WaitDeadline { at_ms, on_fire }` | Arms a `DeadlineTag::DelayedJob` timer and suspends this queue until `at_ms`, then runs `on_fire(ctx)` (used by foreground `run-shell -d`). |

`CommandContext` has these methods, among others:[^context]

| Group | Methods |
| --- | --- |
| Parsed command and arguments | `command`, `has_flag`, `flag_count`, `flag_value`, `flag_values`, `positionals`, `positional_text`, `positional_texts` |
| Targets | `target`, `source`, `current`, `set_current`, `resolve_target` |
| Client, caller and events | `client`, `exec_client`, `has_client`, `is_unattached_client`, `is_unattached_non_control_client`, `target_client`, `caller`, `event_key`, `mouse_event`, `client_base_directory`, `host_info` |
| Time and config state | `now_ms`, `source_file`, `parse_verbose`, `command_aliases`, `cfg_finished`, `source_depth`, `increment_source_depth`, `decrement_source_depth`, `startup_source_count`, `increment_startup_source_count`, `push_cfg_cause`, `drain_cfg_causes` |
| State and stores | `state`, `state_mut`, `options`, `options_mut`, `environment`, `environment_mut`, `buffers`, `buffers_mut`, `push_buffer_events`, `keys`, `keys_mut`, `parse_env`, `parse_env_mut`, `stores`, `stores_mut`, `sync_stores` |
| Metadata and layout memory | `client_meta`, `client_meta_mut`, `clients_meta`, `client_parts`, `pane_meta`, `pane_meta_mut`, `window_old_layout`, `set_window_old_layout`, `window_last_preset`, `set_window_last_preset` |
| Deadlines, hooks, alerts, modes and waiters | `deadlines_mut`, `hook_ctx`, `hooks`, `hooks_mut`, `alerts`, `alerts_mut`, `modes`, `modes_mut`, `wake_channel_waiter`, `wake_event_waiter` |
| Formats and variables | `validate_format`, `expand_format`, `expand_format_with_locals`, `expand_format_into`, `expand_format_into_with_locals`, `expand_format_time`, `expand_format_time_verbose`, `eval_variable` |
| Output and diagnostics | `print_line`, `print_raw`, `print_error`, `deliver_pane_view_lines`, `set_exit_status`, `record_difference`, `record_job_output_drop`, `mark_stop_server` |
| Host requests and pane scratch | `has_output_room`, `emit_request`, `collect_sessions_scratch`, `collect_session_links_scratch`, `collect_window_panes_scratch`, `snapshot_window_pane_sizes`, `emit_resized_panes`, `emit_resized_panes_live`, `emit_closed_panes` |
| Queue, hooks, prompts and jobs | `insert_after`, `insert_after_ungrouped`, `insert_after_key_dispatch`, `insert_after_with_state`, `insert_callback_after`, `append_to_queue`, `append_callback`, `insert_key_events_after`, `insert_parse_error_after`, `schedule_run_hook_now`, `schedule_fire_event`, `set_wait_prompt`, `spawn_background_job`, `schedule_delayed_job` |
| Standalone helper | `with_standalone` |

A handler never resolves `-t` or `-s` itself when its row declares them: the queue resolves them
with the row's find spec before the handler runs, and a failed resolution is the command's error.

## Registering it

Each of the ten files under `crates/multiplexer-engine/src/commands/` exports a `COMMANDS` slice.
`WAVE_REGISTRATIONS` in `table.rs` merges them into `COMMAND_TABLE` at compile time and asserts
that no command is registered twice. All 92 commands are registered.[^table]

```rust
pub(crate) const COMMANDS: &[CommandRegistration] = &[CommandRegistration {
    kind: CommandKind::RenameWindow,
    check_supported: Some(check_rename_window),
    handler: exec_rename_window,
}];
```

`check_supported` inspects the parsed `Command` alone before target resolution or execution, so
an unbuilt form answers `NotBuilt` without side effects. Target and source specs, client
requirements and hook flags live in `BASE_TABLE` in `table.rs`, matching tmux's `cmd_entry`.

The command files are `setup_commands.rs`, `option_commands.rs`, `pane_commands.rs`,
`window_commands.rs`, `hook_commands.rs`, `store_commands.rs`, `key_commands.rs`,
`client_commands.rs`, `queue_commands.rs` and `mode_commands.rs`. State owned by one area lives
beside them in `hooks.rs`, `alerts.rs`, `clients.rs` and `modes.rs`.

## Asking the host

`RequestKind` in `io.rs` defines 45 request kinds.[^io]

26 are sent and not answered, through `ctx.emit_request(kind)` or engine helpers: `ResizePane`,
`WritePane`, `ResetPane`, `ClosePane`, `ClosePanePipe`, `CancelJob`, `CancelPaneInput`,
`PaneViewLine`, `ResizePopup`, `WritePopup`, `ClosePopup`, `RemoveFile`, `ClientBytes`,
`DetachClient`, `SuspendClient`, `LockClient`, `ExecClient`, `RedrawClient`, `QueryClipboard`,
`QueryTerminalColours`, `ReportPaneColours`, `ClientMessage` (also mirrored into the mode store),
`PromptOpened`, `EndClient`, `SetClipboard` and `StopServer`.

19 need a completion, matched by `RequestKind::needs_completion` and
`ExpectedCompletion::from_request`:[^context]

| Request | Expected `CompletionOutcome` |
| --- | --- |
| `StartPane` | `Started { pid }` |
| `RunJob` | `JobFinished { status, output }` |
| `ReadFile` | `FileRead { contents }` |
| `WriteFile` | `FileWritten` |
| `GlobPaths` | `GlobMatched { paths }` |
| `CopyModeAction` | `CopyModeDone { exited, copied, pipe_command }` |
| `CapturePane` | `PaneCaptured { result }` |
| `ClearPaneHistory` | `PaneHistoryCleared` |
| `TrimPaneHistory` | `PaneHistoryTrimmed` |
| `OpenPanePipe` | `PipeOpened { pid }` |
| `FeedPaneInput` | `PaneInputFinished` |
| `QueryPaneFacts` | `PaneFacts { answers }` |
| `OpenPopup` | `PopupOpened` |
| `CreateTempFile` | `TempFileCreated { path }` |
| `LookupAccount` | `AccountResolved { account }` |
| `LookupAccountNames` | `AccountNamesResolved { names }` |
| `QueryTerminals` | `TerminalsReport { text }` |
| `QueryJobs` | `JobsReport { text }` |
| `CheckExecutable` | `ExecutableChecked { executable }` |

`CompletionOutcome::Failed { reason }` matches any of the nineteen.

Before it changes state, a handler checks `ctx.has_output_room(needed)`, so a full output batch
never leaves a partial change. A handler that returns `CommandResult::Wait` changes nothing before
the answer: it validates, returns `Wait`, and commits inside `on_complete`. For work that does not
block (`run-shell -b`, `if-shell -b`, `run-shell -b -d`), handlers use `spawn_background_job` or
`schedule_delayed_job` instead of `Wait`.

### Resumable handlers

When an expansion stops with `ExpandError::NeedFacts(queries)`, the handler returns
`CommandResult::NeedFacts { queries, resume, trace }`. `trace` carries the `display-message -v`
lines printed before the stop, so resuming does not print them twice. `resume` has two forms.

`resume: None` is for a handler that has not changed state. Before parking, `enter_need_facts`
checks that `state.events().len()` equals its value before the call. It keeps a debug assertion
and returns an error reply (`command mutated state before facts`) if that does not hold. When
`CompletionOutcome::PaneFacts` arrives, the engine caches the answers on the command's fact table
and runs the handler again from the top.

`resume: Some(cb)` is required whenever a format is expanded after state has already changed:

- `-P -F` prints in `new-session`, `new-window`, `split-window`, `new-pane` and `break-pane`;
- `-c` in `attach-session` and `new-window -k`;
- zoomed `-l` in `join-pane` and `move-pane`;
- `-T` title expansion in `select-pane`;
- command expansion after closing an old pipe in `pipe-pane`;
- per-target filters in `kill-pane -a -f`, `kill-window -a -f` and `kill-session -a -f`;
- `switch-mode -Z -F`;
- `%if` parsing after reading a file in `source-file`.

The helper `expand_error_result_with_resume` packages the continuation, so a change that was
already committed never runs twice. Across the pause, `enter_need_facts` sets aside pending state
events, post-commit effects, `last_pane_meta_mut` and buffer events, and replays them when the
command finishes. Hooks, control notifications, printed lines and host requests keep the order of
a run that did not pause.

Each command keeps its resolved fact cache only while that command runs, bounded by
`FORMAT_FACT_ROUNDS_MAX` (16 rounds), `PANE_FACT_QUERIES_MAX` (256 queries per batch),
`PANE_FACT_CACHE_MAX` (1,024 cached entries per command) and `PANE_FACTS_TOTAL_BYTES_MAX` (1 MiB).
Crossing any cap ends the command with an error. Format `#(...)` jobs are staged during expansion
and committed to streaming `RequestKind::RunJob` (and `RequestKind::CancelJob` when replacing a
running job) only after the command settles without needing more facts. Outside a command,
`pending_async_evals` drives `QueryPaneFacts` rounds for chooser rebuilds, automatic window rename,
hook monitors and control subscriptions, keeping previous values until answered and dropping facts
afterward.

## The queue

`CommandQueues` holds one `ClientQueue` per connected client plus a `global` queue for CLI
commands and commands with no client. Each queue item carries a `QueueClient` (`Connected(id)`,
`Cli`, or `None`). At execution time an item with `QueueClient::None` binds `exec_client` from
`find::find_client` while keeping `queue_client` for guards, `after-*` hooks and queue ownership.
Each queue has its own `QueueWait` (`Idle`, `Request`, `Facts`, `Deadline`, `Prompt`, `Popup`,
`Parked`), so a wait in one client does not block other clients.[^engine]

`drain_queues` runs items in order: `global` while runnable, each client queue in ascending
`ClientId` order, `deferred_callbacks`, and then `settle_idle_server_work` (CLI exit resize
recalculation, deferred window resizes when no sync wait is active, pending `automatic-rename`,
and scheduled alert selections).

Commands in a `;`-separated list share a mapped group id. `Error`, `QuietError`, `NotBuilt`,
target resolution errors and parse errors drop remaining items in that group on that queue
(`remove_group`). `ContinueError` leaves the group intact. Group `0` is ungrouped.

### Output and errors

Every command's `print_line` output goes through one shared path (`deliver_command_lines`):

- an attached terminal client enters `PaneModeKind::View` on its active pane, if that is not
  already the top mode, and sends `RequestKind::PaneViewLine`;
- a control client gets sanitized control lines;
- an unattached or CLI client gets reply lines;
- a null client drops the output.

When a command parks (`enter_park`), lines printed so far are delivered before it waits.

Command errors go through `deliver_command_error`:

- an attached terminal client capitalizes the message and sets a timed `ClientMessage` status
  notice;
- a control or unattached client gets sanitized error output plus a client message log entry;
- a null client logs to the server messages or the startup config causes.

### Inserted commands

Inserted commands inherit different parts of the running frame:

| Call | Target queue and group | Inherited from running frame |
| --- | --- | --- |
| `insert_after` | Front of same queue, same group | `id`, `client`, `command_source`, `caller`, shared `current`, `event_key`, `mouse_event` (fresh empty `hook_ctx`) |
| `insert_after_ungrouped` | Front of same queue, group `0` | Same as `insert_after` |
| `insert_after_key_dispatch` | Front of given `client` queue, fresh groups | `caller`, `mouse_event`; overrides `client` (`CommandSource::Other`), fresh `current`, given `event_key` |
| `insert_after_with_state` | Front of same queue, fresh groups | `id`, `command_source`, `caller`, `event_key`, `mouse_event`; shares `current` if `source_file` matches parent (else fresh), sets `source_file` and `parse_verbose` |
| `append_to_queue` | Back of given `client` queue, fresh groups | `caller` only (`id = None`, `CommandSource::Other`, empty `current`, `KeyCode::NONE`, `mouse_event = None`) |

### Hooks

Hooks stage in `hook_stage` and flush through `flush_hook_stage`. Command-attached
hooks (`after-*`, `set-hook -R`) insert at the front of the anchor client's queue and inherit
`queue_client`, `caller` and `event_key`. Detached event hooks append to the back of `global` with
`QueueClient::None`, empty caller and `KeyCode::NONE`. On `Done`, `after-*` hooks fire before
state-event hooks; async waits fire `after-*` when entering the wait.

### Control client guards

For a control client, `prepare_command_run` emits `%begin` and reserves room in `Output` for the
closing line. Synchronous waits (`StartPane`, `GlobPaths`, `CopyModeAction`, `CapturePane`,
`OpenPanePipe`, `QueryPaneFacts`) hold the guard open until completion. Async waits (`RunJob`,
`ReadFile`, `WriteFile`, `FeedPaneInput`, `WaitDeadline`, `Prompt`) close with `%end` when the
wait starts.

Every exit path closes an open guard:

- `%end` on `Done`, `ContinueError` and `StopServer`;
- `%error` on `Error`, `QuietError`, `NotBuilt`, and resolve or limit failures;
- `%error` when the client is detached or ended while the command waits, and when a frame that
  holds the guard is dropped for a client that can still read.

A client the host reported as disconnected gets no closing line: its transport is closed.

## Events

`State` appends `StateEvent` records into `StateEventBuffer` at every mutation, with two cursors:
`applied_len` for store upkeep and `notified_len` for control notifications.[^events]

During a command, `State` defers pruning (`set_defer_pruning(true)`). When the command finishes:

1. `clients::flush_control_notifications` replays unnotified state, mode and paste-buffer events
   in order.
2. `stores::reconcile_events_phase1` creates option and environment trees, `PaneMeta`, layout
   defaults and alert link mappings for new objects.[^stores]
3. `alerts::after_command_events` updates alert flags, and `hooks` fires `after-*` and
   state-event hooks.
4. `stores::reconcile_events_phase3` prunes closed sessions, windows, panes and clients from
   stores and clears the event buffer.

Any new mutating method added to `multiplexer-state` must push the matching `StateEvent`
variants. If you add a new `StateEvent` variant, handle it in `stores.rs`
(`reconcile_events_phase1`, `reconcile_events_phase3`), `clients.rs`
(`flush_control_notifications`), `hooks.rs` (`dispatch_pending_state_events`) and `alerts.rs` as
needed. A handler that mutates paste buffers must pass the returned buffer events to
`ctx.push_buffer_events`. Never scan or diff the whole state to react to a change.

## Format variables

Variables live under `crates/multiplexer-engine/src/variables/` in seven files: `server.rs`,
`session.rs`, `window.rs`, `pane.rs`, `client.rs`, `buffer.rs` and `key.rs`. `ALL_GROUPS` merges
them with a compile-time duplicate check, and `format_lookup.rs` indexes them into sorted
first-byte buckets (`SORTED_VARIABLES`, `VAR_BUCKETS`) plus a zero-scratch `FastVar` path for hot
scalar variables.[^format]

`EngineLookup` resolves a name in tmux's order: format loop locals, command `extra_locals`,
`target.extra_formats`, `context_locals` (`command`, `current_file`, `mouse_*`), registered
variables, options (skipping names containing `_` unless `@`-prefixed), and environment (session
then global, in `LookupMode::Ordinary`). It also applies `codepoint-widths` overrides through
`char_width_override` for display width, trimming and padding. `expand.rs` caches compiled
templates in `FormatCache` up to `TEMPLATE_CACHE_ENTRIES_MAX` and `TEMPLATE_CACHE_BYTES_MAX`.

To ask the host for one of the five on-demand pane facts (`HistoryAllBytes`, `MouseWord`,
`MouseLine`, `MouseHyperlink`, `PaneSearch`), a variable calls `view.query_fact(...)` or
`view.query_mouse_fact(...)`, while `#{C:...}` searches use `EngineLookup::pane_search`. If the
command's fact cache (or the caller-supplied answers on `expand_format_with_facts` or
`build_client_view_with_facts`) already holds an answer, `EngineLookup` returns it at once;
otherwise it records the `PaneFactQuery { pane, kind }` and returns `Value::NeedFact` so the
expansion stops with `ExpandError::NeedFacts(queries)`. Variables that are present even when empty
(such as `pane_search_string`) call `view.mark_present()` so `display-message -a` prints `name=`
and `-v` logs `found: `. Command handlers convert `ExpandError::NeedFacts` through
`expand_error_result` (`resume: None`) or `expand_error_result_with_resume` (`resume: Some(cb)`).

## View and mouse

`Engine::build_client_view`, `Engine::build_client_view_with_facts`,
`Engine::build_client_view_with_output` and `Engine::build_client_view_with_output_and_facts` fill
a caller-owned `ClientViewBuffer` with viewport size, `StatusBarLayout`, z-ordered
`WindowViewBuffer` runs (panes, borders, pane status lines), expanded styled `status_lines`,
`pane_status_lines`, `StatusBarOverride` (`None`, `Message`, `Prompt`) and `ViewOverlays`
(`menu_client`, `popup`, `display_panes`). Warm redraws allocate nothing. When a status or pane
border format needs an on-demand fact, the call returns
`ClientViewError::Expand(ExpandError::NeedFacts(queries))` without storing facts.[^view]

`Input::Mouse { client, event: RawMouseEvent }` routes through `modes::handle_mouse_arrival`, and
through `modes::handle_queued_mouse_callback` when the event runs from the queue. The routing
fills a reusable `MouseViewScratch` via `view::populate_mouse_view`, calls
`multiplexer_input::route_mouse`, converts the hit into `MouseEventData` (populating `mouse_*`
locals and `{mouse}` / `=` targets), and runs key bindings, border drags (`resize-pane -M`) or
pane mouse forwarding (`send-keys -M`).

## Testing

Tests run against `Sim` in `crates/multiplexer-sim`, grouped under
`crates/multiplexer-sim/tests/`.[^sim]

| Need | Methods on `Sim` |
| --- | --- |
| Construction and startup | `try_new`, `try_new_with_startup`, `engine`, `engine_mut`, `set_host_info`, `begin_startup_config`, `finish_startup_config` |
| Clock | `now_ms`, `advance_ms` |
| Commands and inputs | `run`, `run_strs`, `run_list`, `run_list_as`, `run_text`, `run_text_as`, `submit_input`, `submit_input_with`, `send_key`, `send_mouse`, `send_client_focus`, `send_client_theme`, `send_pane_set_clipboard`, `send_pane_shell_mark`, `set_pane_mouse_modes`, `build_client_view` |
| Scripted host replies and failures | `set_file`, `file`, `set_job`, `push_copy_result`, `set_pane_capture`, `push_capture_result`, `set_pane_fact`, `push_fact_answers`, `hold_jobs`, `hold_feed_input`, `complete_held`, `fail_next_start`, `fail_next_file_write`, `fail_next_job`, `fail_next_capture`, `fail_next_pipe`, `fail_next_feed_input`, `fail_next_facts` |
| Recorded host effects | `started_panes`, `started_jobs`, `ran_jobs`, `resized_panes`, `closed_panes`, `pane_writes`, `reset_panes`, `pane_view_lines`, `capture_requests`, `cleared_pane_histories`, `opened_pane_pipes`, `closed_pane_pipes`, `trimmed_pane_histories`, `fed_pane_inputs`, `fact_queries`, `client_bytes`, `client_actions`, `clipboard`, `copy_actions`, `server_stopped` |

`Sim` has more scripted replies and recorders than the table shows, for popups, temporary files,
account lookups and host reports. `multiplexer_sim` also exports `read_virtual_file` and
`glob_virtual_files` for virtual files. After every step, `Sim` checks the engine's invariants and verifies that every control
client's `%begin`/`%end`/`%error` guards match. Tests assert exact reply bytes and requests.

## Checking against tmux

`tools/server-gates` runs the `sequences` and `corpus` gates through `server-driver`, and
`tools/server-gates full` adds `seed1`, `seed3`, `wide`, `keys` and `vars`.
[Comparing with tmux](comparing.md#server-gates) says how each gate is run and judged. One corpus
file:

```bash
MUX_REF_TREE=mine tools/compare servertest.py server-driver --corpus FILE
```

`server-driver` prints its coverage from `COVERAGE_STATUS` in
`drivers/server/src/coverage.rs`: every command registered in `COMMAND_TABLE`
prints its coverage row (`modelled`, `partly ...` or `outside ...`) in tmuxspec, a Lean model of
tmux. All 92 commands are registered. 13 print `outside` because the
model's server harness does not drive interactive modes.

[^table]: `crates/multiplexer-engine/src/table.rs`, `BASE_TABLE`, `COMMAND_TABLE`, `CommandRegistration`, `WAVE_REGISTRATIONS`
[^context]: `crates/multiplexer-engine/src/context.rs`, `CommandContext`, `CommandResult`, `ExpectedCompletion`
[^io]: `crates/multiplexer-engine/src/io.rs`, `Input`, `RequestKind`, `CompletionOutcome`, `ReplyKind`
[^engine]: `crates/multiplexer-engine/src/engine.rs`, `CommandQueues`, `ClientQueue`, `QueueWait`; `crates/multiplexer-engine/src/engine/drain.rs`, `drain_queues`; `crates/multiplexer-engine/src/engine/run.rs`, `prepare_command_run`; `crates/multiplexer-engine/src/engine/hook_stage.rs`, `flush_hook_stage`
[^events]: `crates/multiplexer-state/src/events.rs`, `StateEvent`, `StateEventBuffer`
[^stores]: `crates/multiplexer-engine/src/stores.rs`, `reconcile_events_phase1`, `reconcile_events_phase3`
[^format]: `crates/multiplexer-engine/src/format_lookup.rs`, `EngineLookup`, `SORTED_VARIABLES`, `VAR_BUCKETS`, `FastVar`, `query_fact`
[^view]: `crates/multiplexer-engine/src/view.rs`, `ClientViewBuffer`, `build_client_view`, `populate_mouse_view`, `MouseViewScratch`
[^sim]: `crates/multiplexer-sim/src/lib.rs`, `Sim`, `read_virtual_file`, `glob_virtual_files`
