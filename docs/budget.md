# Budget and limits

The library has no network and no disk. What it spends is CPU time per call and memory for its
state. This page says how much of each, per path, and names the maximum of every collection.

Pane output never passes through the library. The one exception is the control-mode encoder,
which sees every byte of a pane a control client subscribed to. The
[modules](modules.md#where-the-load-is) page names the four paths that carry load.

## What was measured

| What | Value | Where from |
| --- | --- | --- |
| The fastest a pane prints | 311 MB/s | `cat` of 150 MiB of ASCII in a terminal emulator on a Mac16,5, 2026-08-20 |
| What a script pays to call a command-line client once, before any engine work | 4.5 ms | 20 runs of a multiplexer's command-line client on a MacBook with no daemon running, 2026-12-03: process start and a refused connection. An empty process takes 1.5 ms. |
| tmux's default key bindings | 308 | counted over tmux's five default key tables |
| The control output encoder, printable ASCII | 4,737 MB/s | `cargo run --release -p multiplexer-control --example encode_throughput` on a MacBook, 2026-12-04: 256 MiB through a 64 KiB buffer. The budget is 1,000 MB/s. |
| The control output encoder, every byte escaped | 2,368 MB/s | The same run. The budget is 300 MB/s. |
| The draw data of one 80x24 window with 16 panes | 4.7 microseconds | `cargo run --release -p multiplexer-view --example redraw_budget` on a MacBook, 2026-12-04, after a first redraw. The budget is 50 microseconds. |
| One row of a cached format | 0.5 to 0.7 microseconds | `cargo run --release -p multiplexer-format --example expand_throughput` on a MacBook, 2026-12-04: the default `list-panes` format compiled once and expanded for 1,000 panes. The budget is 2 microseconds. |
| One `rename-window` | 2.2 microseconds on 16 windows, 2.4 on 8,192 windows with 16,384 panes | `cargo run --release -p multiplexer-engine --example rename_window_scaling` on a MacBook, 2026-12-04. The two must stay within a factor of two: a command pays for what it changes, not for the size of the state. |
| One `new-window`, `kill-window` or `move-window`, no group | 5.6 to 37.3 microseconds, by window count | `cargo run --release -p multiplexer-engine --example window_churn_scaling` on a 16-core x86-64 Linux machine, 2026-12-07, median of three. [Each size](#window-commands-by-size) is below. The budget is 20 microseconds. |
| One `move-window` in a session group | 0.17 to 3.8 ms, by group size | `cargo run --release -p multiplexer-engine --example group_sync_scaling` on the same machine and day, median of three. [Each size](#window-commands-by-size) is below. |
| One activity mark | 19 ns | `cargo run --release -p multiplexer-engine --example activity_mark_bench` on a MacBook, 2026-12-04, with monitors off and with a window already flagged. The budget is 100 ns, and a test counts no allocation. |
| One key through the key tables | 91 ns with no binding, 72 ns with one | `cargo run --release -p multiplexer-input --example key_latency` on a MacBook, 2026-12-04: a million keys over tmux's 308 default bindings. The budget is 1 microsecond. |
| Full engine client view (160x48, 16 panes, status line, borders) | 24.4 microseconds | `cargo run --release -p multiplexer-engine --example view_build` on a MacBook, 2026-12-04: 2,000 passes after warm-up. The budget is 50 microseconds, and a test counts no allocation on warm view build or warm mouse routing. |
| `list-panes` through the engine | 1.26 microseconds per row | `cargo run --release -p multiplexer-engine --example list_panes_throughput` on a MacBook, 2026-12-04: 200,000 rows (200 passes over 10 windows x 100 panes). The budget is 2 microseconds per row. |

The encoder also has a test that counts allocations while a megabyte passes through a fixed
buffer, and finds none. The format expander, the view's redraw, the engine's client view and mouse
routing, and the key routing each have the same kind of test.

### Window commands by size

One command with no session group, in microseconds:

| Windows | `new-window` or `kill-window` | `move-window` | `move-window` in tmux at the pin |
| ---: | ---: | ---: | ---: |
| 16 | 8.2 | 5.6 | 17 |
| 64 | 13.9 | 11.1 | 22 |
| 256 | 37.3 | 32.9 | 51 |

Most of that time is the size pass over every window, which runs twice per command.

One `move-window` in a session group, in milliseconds:

| Sessions x windows | The library | tmux at the pin |
| --- | ---: | ---: |
| 8 x 64 | 0.17 | 3.0 |
| 32 x 64 | 0.95 | 13.6 |
| 8 x 256 | 0.73 | 18.2 |
| 32 x 256 | 3.8 | 84 |

The sync relinks every window in every member, as tmux does, so the cost grows with sessions x
windows.

## Load

Order-of-magnitude numbers for a busy host: 1,000 panes, 100 clients, scripts and agents sending
commands.

```text
Activity marks   1,000 panes * 100 marks/s * 100 ns  = 10 ms/s    1% of one core
Control output   311 MB/s at 1 GB/s of encoding      = 310 ms/s   a third of one core, per pane printing flat out
Queries          1,000 rows * 2 us                   = 2 ms       per list of every pane
Commands         1,000 commands/s * 20 us            = 20 ms/s    2% of one core
Status lines     100 clients * 50 us, once a second  = 5 ms/s     under 1% of one core
Keys             100 keys/s * 1 us                   = 0.1 ms/s   nothing
Redraw data      100 clients * 60 frames/s * 50 us   = 300 ms/s   only if every client redraws every frame
```

The control encoder is the only path where the library can be the bottleneck, and only for a
pane that prints as fast as it can. Everything else is far below one core.

A script that goes through a command-line client pays about 4.5 ms per call before the engine
runs, so any command under 100 microseconds is invisible to it. The budgets below matter to a host
that calls the library in its own process, thousands of times a second.

## Budgets

| Path | Budget | Allocation |
| --- | --- | --- |
| One activity or bell mark | 100 ns | none |
| Control output encoding | 1 GB/s of ASCII pane bytes, 300 MB/s when every byte needs escaping | none: from a slice into a buffer the caller owns |
| One row of a cached format, such as a line of `list-panes` | 2 microseconds | none after the first expansion: scratch space is reused |
| One status line for one client, 20 windows | 50 microseconds | none after the first |
| One simple command, parse and run, without the host's work | 20 microseconds | allowed |
| One key through the key tables | 1 microsecond | none for delivery to a pane or mode on an idle queue |
| The draw data of one window with 16 panes | 50 microseconds | buffers reused between calls |

The zero-allocation statement for input events covers a key or mouse event delivered to a pane or a
mode on an idle queue; an event that starts a command (a binding, a menu choice, or a prompt)
allocates for that command as any command does.

The encoder's budget is three times the fastest pane, so the library is never what slows a
control client down.

## Memory

State sits in flat storage addressed by index, sized when the engine is created. The host picks
the capacity of each collection, up to the maximums below. Capacities decide what the engine can
hold, so they have no default: a host writes every one.

| Record | Budget per record | At the maximum |
| --- | --- | --- |
| Pane, without its names and options | 256 bytes | 4 MiB |
| Window | 256 bytes | 2 MiB |
| Link of a window into a session | 32 bytes | 0.5 MiB |
| Session | 512 bytes | 0.5 MiB |
| Client | 1 KiB | 0.25 MiB |
| Layout cell | 32 bytes | 1 MiB |
| Queue item | 64 bytes | 4 MiB |

About 12 MiB at every maximum, and under 1 MiB for a host that asks for 256 panes. Names, option
values, environment values and paste buffers are bytes in shared buffers and come on top.

The fields a hot path reads sit apart from the rest: an activity mark touches a pane's flags
and its last activity time, not its name or its options.

## Limits

Each limit is the most a host can ask for. Past a limit the command that would cross it gets an
error and changes nothing.

| Collection | Maximum | tmux at the pin | Why this number |
| --- | ---: | --- | --- |
| Sessions | 1,024 | no limit | Far past any real use, and small enough to scan. |
| Windows | 8,192 | no limit | Eight per session at the session maximum. |
| Links of windows into sessions | 16,384 | no limit | Two per window at the window maximum. |
| Panes, all windows together | 16,384 | no limit | Two per window at the window maximum. |
| Panes in one window | 1,024 | only by size: a pane needs one cell | A window that full has panes too small to use. |
| Clients | 256 | no limit | Each one costs a status line, a view and a command queue, described below the table. |
| Window size | 10,000 by 10,000 cells | the same, `WINDOW_MAXIMUM` | tmux's own. |
| Smallest pane | 1 cell | the same, `PANE_MINIMUM` | tmux's own. |
| Layout depth | 256 | 1,000 in a layout string, 200 in the JSON form, no limit while splitting | The tree is walked with an explicit stack, and 256 nested splits already leave no room for the panes. |
| Queue depth, items waiting in the whole engine | 65,536 | no limit | tmux queues one item per command and per key or mouse event that no overlay takes, and a config file of thousands of lines arrives at once. What happens at the limit is below the table. |
| Nested `source-file` | 50 | the same, `CMD_SOURCE_FILE_DEPTH_LIMIT` | tmux's own. |
| Format nesting | 100 | the same, `FORMAT_LOOP_LIMIT` | tmux's own. |
| Work in one format expansion | 1,000,000 steps | 100 ms of wall clock, `FORMAT_TIME_LIMIT` | The library has no clock, so the limit is a count. Same input, same result. |
| Width and repeat count in a format | 10,000 each | the same, `FORMAT_MAX_WIDTH`, `FORMAT_MAX_REPEAT` | tmux's own. |
| Paste buffers | 4,096 | 50 automatic by default (`buffer-limit`), named ones without limit | Room for named buffers on top of the automatic ones. |
| Bytes in one paste buffer | 16 MiB | no limit | A paste larger than this is a file. |
| Bytes in all paste buffers | 64 MiB | no limit | Four buffers of the largest size. |
| Status lines | 5 | the same, `STATUS_LINES_LIMIT` | tmux's own. |

Object ids are 32-bit and only grow, as in tmux: a pane's id is never given to another pane. Running
out of object ids is an error. Request ids are 64-bit, listed below.

A limit tmux lacks is a difference from tmux. They go into the record of differences under
`conformance/`, with ids that start with `limit.`. The
[conformance](conformance.md#quirks-and-fixes) page describes the record.

Each client gets a command queue of `CLIENT_QUEUE_INITIAL_CAPACITY` (8) `QueueItem` slots,
allocated when it connects and kept when empty: at most 512 bytes per client, 128 KiB (131,072
bytes) at `CLIENTS_MAX`. The size is checked at compile time, so the first key and mouse event
after connect allocate nothing.

A hook that queues itself forever hits the queue depth and stops. A key, a mouse event, a
`send-keys -K` key, a menu choice or a double-click that arrives when the queue is full returns
`command queue full` and changes nothing. That includes a chooser menu choice that passes through
an open numeric pane prompt, which counts both the prompt's commands and any chooser commands
before the menu closes. There is one exception: a double-click timer that expires still clears
the click state, so a later click starts over and the timer cannot stick
(`server-client.c:2338-2359` in tmux).

## Named with their module

These limits were set with the part of the library they belong to.

| Collection | Maximum | tmux at the pin | Belongs to | Why this number |
| --- | ---: | --- | --- | --- |
| Arguments of one command | 1,024 | no limit | the engine | No real command comes near it, and a queued command's arguments are copied. |
| Bytes of one command, all arguments together | 1,048,576 | no limit | the engine | A megabyte holds any config line or pasted command. |
| Bytes of a session or window name | 1,024 | no limit | the engine | A name is copied into every list row that shows it. |
| Work in one glob match | 1,000,000 steps | no limit | `text` | A star followed by many brackets can cost the product of both lengths and more. |
| Variables in one environment | 4,096 | no limit | the stores | A process environment rarely passes a few hundred. |
| Bytes of an environment variable's name | 4,096 | no limit | the stores | Far past any real name. |
| Bytes of an environment variable's value | 131,072 | no limit | the stores | The longest single argument Linux passes to a program. |
| Bytes in one environment | 2,097,152 | no limit | the stores | The most Linux passes to a program as arguments and environment together. |
| Bytes of a paste buffer's name | 4,096 | no limit | the stores | Far past any real name. |
| User options in one tree | 1,024 | no limit | `options` | Plugins set a few dozen. |
| Items in an option array | 1,024 | no limit | `options` | The longest arrays in real configs are hooks and terminal overrides, in the tens. |
| Bytes of an option value | 65,536 | no limit | `options` | A status format of a few kilobytes is already unusual. |
| Bytes of an option name | 1,024 | no limit | `options` | Far past any real name. |
| Hook names registered by users | 1,024 | no limit | `options` | One per user hook. |
| Bytes of one word, one command or one string in the command language | 65,536 | 16,384 from a client, no limit in a file | `lang` | Four times what tmux takes from a client. The engine's megabyte per command is the cap on what arrives; the parser's is on each command it builds. |
| Bytes of a config file, and of everything one parse expands to | 1,048,576 each | no limit | `lang` | A config of a megabyte is past anything written by hand. |
| Commands from one parse | 65,536 | no limit | `lang` | The queue depth: a parse that produced more could not be queued. |
| Nesting of `{ }` blocks, and of `%if` conditions | 64 each | 10,000 parser states, then the C stack | `lang` | Real configs nest two or three deep. |
| Alias expansion depth | 1 | 1 | `lang` | tmux does not expand an alias inside an alias. |
| Variables a parse can assign | 4,096 | no limit | `lang` | The environment limit. |
| Bytes of an assignment in a config, of a variable name and of a user name after `~` | 16,384, 1,022 and 1,022 | the same | `lang` | tmux's own buffer sizes. |
| Arguments and bytes of one copy-mode command | 1,024 and 1,048,576 | no limit | `modes` | The engine's limits for one command. |
| Key tables, and bindings in one table | 256 and 4,096 | no limit | the key store | tmux starts with 5 tables and 308 bindings. |
| Bytes of a key table's name, a binding's note and a binding's command | 1,024, 4,096 and 65,536 | no limit | the key store | The name and command limits used elsewhere. |
| Bytes in all key tables together | 4,194,304 | no limit | the key store | Sixty-four bindings at the largest command size. |
| Runs of cells in one window's view | 1,048,576 | no limit | `view` | A 10,000 by 10,000 window with 1,024 panes stays far under it. |
| Status line: width, input bytes, spans and clickable ranges | 10,000, 262,144, 10,000 and 1,024 | no limit | `view` | The window width limit, and room for a status format expanded for hundreds of windows. |
| Bytes of one style token, of a user range name and of a link | 255, 15 and 250 | the same | `view` | tmux's own buffer sizes. |
| Bytes of a prompt's text and of its label | 65,536 each | no limit | the prompt | The command limit of the parser: a prompt's text becomes a command. |
| Prompt history entries per type | 4,096 | `prompt-history-limit`, 100 by default | the prompt | Forty times the default. |
| Completion candidates, and prompts in one `command-prompt` | 4,096 and 64 | no limit | the prompt | Every command, option and alias name is a few hundred candidates. |
| Items in a chooser, and their depth | 65,536 and 64 | no limit | the tree chooser | Every pane of every window of every session at the state's limits is 26,000 items. |
| Bytes of a chooser's filter, search text, item name and item text | 16,384, 16,384, 4,096 and 65,536 | no limit | the tree chooser | A filter is a format, and an item's text is one expanded format. |
| Deadlines armed in the engine | 4,096 general; 256 status interval; 256 format cycle | no limit | the engine's frame | `DEADLINES_MAX` for general timers, plus one table per client timer: `STATUS_INTERVAL_TIMERS_MAX` and `FORMAT_CYCLE_TIMERS_MAX`, both `CLIENTS_MAX`. Compile-time assertions hold them equal, so arming a live client's status or cycle timer cannot fail. |
| Floating panes in one window | 256 | no limit | floating panes | Within the 1,024 panes a window may hold. |
| Glob steps in one target lookup | 1,000,000 steps | no limit | `find` | Shared across every candidate name in one lookup (`find::GLOB_STEPS_MAX`), matching one glob match's cap. |
| Client view: panes, status lines, override message bytes | 1,024, 5 and 262,144 | only by size, 5 and no limit | engine `view` | `VIEW_PANES_MAX`, `VIEW_STATUS_LINES_MAX` and `VIEW_MESSAGE_BYTES_MAX`, matching `view`'s own limits; crossing any returns an error and clears the view buffer instead of truncating. |
| Mouse view: status window links, sessions and tracked panes | 16,384, 1,024 and 16,384 | no limit | engine `view` | Matches `LINKS_MAX`, `SESSIONS_MAX` and `PANES_MAX`; crossing any returns an error instead of dropping entries. |
| Compiled format template cache | 4,096 entries and 524,288 bytes | no cache | engine `expand` | Holds all per-pane and status formats at `WINDOW_PANES_MAX` without eviction churn on warm frames. |
| Control-mode subscriptions per client | 64 | no limit | engine `clients` | `CONTROL_SUBSCRIPTIONS_MAX`, evaluated on each subscription timer tick. |
| Wait channels | 1,024 | no limit | engine `hooks` | `WAIT_CHANNELS_MAX`, covering named `wait-for` locks and waiters. |
| Requests in one output batch | 65,536 ordinary; 66,560 total | no limit | engine `io` | `OUTPUT_REQUESTS_MAX` matches the queue depth and `OUTPUT_REPLIES_MAX`. `OUTPUT_GUARD_END_RESERVE_MAX` (256) and `OUTPUT_CLIENT_END_RESERVE_MAX` (`CLIENTS_MAX * 3`, 768) are rooms of their own, which gives `OUTPUT_REQUESTS_TOTAL_MAX`. See [output room](host-contract.md#output-room). |
| Request ids in the life of an engine | 2^64 - 1 (`u64::MAX`) | no limit | engine `io` | Request ids start at 0 and are never reused, so a late completion cannot match a newer request. At 1,000,000 requests per second the 64-bit counter lasts over 500,000 years, so allocation is stated as an invariant rather than a handled error. |
| Key step differences and command batches | 64 differences; 1,024 batches | no limit | engine `modes` | `KEY_STEP_DIFFERENCES_MAX` and `KEY_STEP_BATCHES_MAX`. Staged requests follow the output batch limits: ordinary room plus client-end room, 66,304 in total, counted apart. Drops are counted, and a step is never refused after state changed. |
| Server message log entries | 1,024 | `message-limit`, 1,000 by default | engine `clients` | `MESSAGE_LOG_MAX`, capping the retained `show-messages` log. |
| Output of one command, and one reply | 65,536 lines and 16,777,216 bytes | no limit | the engine | `CONTEXT_LINES_MAX` and `CONTEXT_LINES_BYTES_MAX` stop a command while it prints. `REPLY_LINES_MAX` and `REPLY_BYTES_MAX` are the same numbers on the reply, so output joined across waits cannot pass them. With no byte limit, one `list-windows -F` with a 26 KB format built a 980 MB reply. |
| C ABI single output buffer cap | 67,108,864 bytes | no limit | `ffi` | `MUX_OUTPUT_BYTES_MAX` (64 MiB), checked at compile time. It is sized from the largest engine request, listed below, and holds the largest reply with its length prefixes (`REPLY_BYTES_MAX + 4 * REPLY_LINES_MAX`). |
| C ABI pending request queue | 34,818 threshold; 83,969 queue max | no limit | `ffi` | `MUX_PENDING_REQUESTS_MAX` is the largest threshold a host can set, and `MUX_PENDING_REQUESTS_QUEUE_MAX` is the most the queue can hold. The arithmetic is below. |
| C ABI clipboard input bytes | 16,777,216 bytes | no limit | `ffi` | Matches `buffers::BUFFER_BYTES_MAX` (16 MiB). |
| Captured pane bytes (`CAPTURE_BYTES_MAX`) | 16,777,216 bytes | no limit | pane contents | Matches `BUFFER_BYTES_MAX` (16 MiB) so a capture fits a paste buffer or reply without silent truncation. |
| On-demand pane fact rounds per command (`FORMAT_FACT_ROUNDS_MAX`) | 16 | synchronous in C | pane contents | Bounds nested `#{E:...}` / `#{T:...}` fact discovery loops so a hostile template cannot spin forever. |
| On-demand pane fact queries per batch (`PANE_FACT_QUERIES_MAX`) | 256 | synchronous in C | pane contents | Matches `multiplexer_format::NEEDED_FACTS_MAX` for one batched `QueryPaneFacts` request. |
| Cached on-demand pane facts per command (`PANE_FACT_CACHE_MAX`) | 1,024 | synchronous in C | pane contents | Caps per-command resolved fact storage across multi-round expansions and pane loops. |
| Total on-demand pane fact answer bytes per command (`PANE_FACTS_TOTAL_BYTES_MAX`) | 1,048,576 bytes | synchronous in C | pane contents | Bounds host fact answer memory per command (1 MiB) and triggers an error if exceeded. |
| Bytes of one pane search pattern (`PANE_SEARCH_PATTERN_BYTES_MAX`) | 4,096 bytes | no limit | pane contents | Caps `#{C:...}` and `find-window` pattern payloads sent to the host. |
| Cached `#(...)` format jobs (`FORMAT_JOBS_MAX`) | 1,024 | no limit | format jobs | Caps the engine's `FormatJobStore` entries across clients and shared templates. |
| Bytes of one `#(...)` format job command (`FORMAT_JOB_COMMAND_BYTES_MAX`) | 65,536 bytes | no limit | format jobs | Matches the command and option value size limit. |
| Bytes of one `#(...)` format job output chunk (`FORMAT_JOB_OUTPUT_BYTES_MAX`) | 65,536 bytes | no limit | format jobs | Caps one `Input::JobOutput` or `JobFinished` payload; host output past it records `limit.engine.format-job-output` and returns an error. |
| Bytes of one `#(...)` format job unfinished line (`FORMAT_JOB_LINE_BYTES_MAX`) | 65,536 bytes | no limit | streaming format jobs | Caps the per-job unfinished line buffer between streaming chunks; crossing it records `limit.engine.format-job-output` and returns an error. |
| Total bytes across all cached `#(...)` format jobs (`FORMAT_JOBS_TOTAL_BYTES_MAX`) | 4,194,304 bytes | no limit | format jobs | Bounds total memory of cached format job commands, pending lines and outputs (4 MiB). |
| Bytes of one pushed pane byte fact (`PANE_FACT_BYTES_MAX`) | 65,536 bytes | no limit | pushed pane facts | Bounds pushed byte slices on `PaneMeta` (`Title`, `WorkingDirectory`, `CurrentCommand`, `Path`, `Tty`, `SearchString`). |
| Bytes of one pushed `cursor_character` (`CURSOR_CHARACTER_BYTES_MAX`) | 64 bytes | 32 bytes (`UTF8_SIZE`) | pushed pane facts | Holds any grapheme cluster at the cursor; longer host input returns an error. |
| Tab stops in one pushed `pane_tabs` (`PANE_TABS_MAX`) | 10,000 stops | `WINDOW_MAXIMUM` (10,000) | pushed pane facts | Matches the maximum window width: at most one stop per column. |
| Bytes of one popup title (`POPUP_TITLE_BYTES_MAX`) | 65,536 bytes | no limit | popups | Matches the option value and format output limit for a popup title (`-T`). |
| Bytes of one temporary file path (`TEMP_FILE_PATH_BYTES_MAX`) | 4,096 bytes | `PATH_MAX` | chooser editors | Matches POSIX `PATH_MAX`; host paths past it fail with an error. |
| Bytes read back from a chooser editor file (`EDITOR_FILE_BYTES_MAX`) | 16,777,216 bytes | no limit | chooser editors | Matches `BUFFER_BYTES_MAX` (16 MiB) so an edited paste buffer fits without silent truncation. |
| Concurrent chooser external editors (`ACTIVE_EDITORS_MAX`) | 256 | no limit | chooser editors | Matches `CLIENTS_MAX`; one active editor per pane up to the client cap. |
| Concurrent async fact evaluations (`ACTIVE_TREE_REBUILDS_MAX`) | 256 | synchronous in C | async fact evals | Matches `CLIENTS_MAX`. Bounds `QueryPaneFacts` evaluations in flight outside command waits: chooser rebuilds, automatic rename, hook monitors and control subscriptions. Kept chooser answers count too, at most one per pane. See [chooser rows](host-contract.md#chooser-rows). |
| Bytes of one resolved or peer account name (`ACCOUNT_NAME_BYTES_MAX`) | 1,024 bytes | no limit | `server-access` | Matches the engine name limit for user and group names from `AccountResolved`, `AccountNamesResolved`, and `ClientPeer::Credentials.user`. |
| Server access control list entries and list lookups (`SERVER_ACL_ENTRIES_MAX`) | 1,024 | no limit | `server-access` | Bounds stored `server-access` user and group entries, `LookupAccountNames` queries, and `AccountNamesResolved` answers; overflow records `limit.clients.acl-entries` and returns an error. |
| Bytes of one host terminal or job summary (`HOST_REPORT_BYTES_MAX`) | 1,048,576 bytes | no limit | `show-messages` | Bounds `TerminalsReport` and `JobsReport` payloads (1 MiB); host replies past it return an error. |
| Open window menus (`WINDOW_MENUS_MAX`) | 8,192 | one per window | window menus | Matches `WINDOWS_MAX`; one active menu per live window. |
| Mode updates per step | marked clients x panes of the current window, at most `CLIENTS_MAX * WINDOW_PANES_MAX`; at most `OUTPUT_REQUESTS_TOTAL_MAX` (66,560) requests scanned | all clients x panes of the current window | status mode updates | [Mode updates per step](#mode-updates-per-step) below. |

The guard-end room of an output batch is `CLIENTS_MAX * OUTPUT_GUARD_ENDS_PER_CLIENT`, held equal
at compile time to `OPEN_GUARDS_MAX = CLIENTS_MAX * OPEN_GUARDS_PER_CLIENT_MAX`. Drops of staged
key step requests are counted in `Output::dropped_requests` with `limit.engine.output`.

16 MiB (16,777,216 bytes) is one number for the output of a command, a reply, format output, a raw
reply and a capture.

`MUX_OUTPUT_BYTES_MAX` is sized from the largest of `WriteFile`, `StartPane`, `RunJob`,
`CopyModeAction`, `PASTE_OUTPUT_BYTES_MAX` and `VIEW_RUNS_MAX * sizeof(mux_view_run)`.

The C pending request threshold is `limit = (panes + panes_per_window + 1) * 2`, tested before a
call as `pending + needed_room <= limit`, and `MUX_PENDING_REQUESTS_MAX` (34,818) is its largest
value. One call can append up to `MUX_OUTPUT_REQUESTS_TOTAL_MAX` (66,560) requests past that check
without dropping any, so the queue holds at most `MUX_PENDING_REQUESTS_QUEUE_MAX`
(83,969 = 17,409 + 66,560).

## Mode updates per step

Two functions do this work: `check_client_modes` and `mark_clients_from_new_redraws`.

`mark_clients_from_new_redraws` scans a step's new requests for client marks. It runs only when at
least one pane has an updatable chooser mode as its top mode (`updatable_mode_panes > 0`) and the
step is not an async chooser redraw completion (`!async_chooser_redraw_only`). The updatable
chooser modes are `Tree`, `Buffer` and `Client`. `Customize` and every other mode are not. The
scan is bounded by the requests added in that step, at most `OUTPUT_REQUESTS_TOTAL_MAX`.

Marked clients sit in a list allocated up front for `CLIENTS_MAX` entries (256, 1 KiB),
deduplicated by `REDRAWSTATUS`. So clearing the marks when no pane has an updatable chooser mode
on top costs the marks of the step and allocates nothing. When one does, each unique window of
the marked non-control, non-suspended clients runs once per step. Ordinary request room for the
redraw clients is checked before new rows are installed, as
[chooser rows](host-contract.md#chooser-rows) describes. A step that marks no client and holds no
deferred answer does no work and allocates nothing.
