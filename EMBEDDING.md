# Embedding libmultiplexer

libmultiplexer is a state machine that does no I/O. It holds the core of tmux 3.8a in Rust, with C
headers in `crates/multiplexer-ffi/include/`. It never touches a socket, a PTY, a file, a process,
a terminal or the clock. The program that embeds it is the host. The host does all I/O and all
drawing, and the library holds the multiplexer's state and decides what tmux would do.

This page is the overview. The [host contract](docs/host-contract.md) has every rule: output room,
the order of control guard lines, and the C interface. [Budget and limits](docs/budget.md) has
every limit. Two complete hosts are in the tests: `crates/multiplexer-ffi/tests/host.c` in C and
`crates/multiplexer-ffi/tests/host_twin.rs` in Rust. Each uses every input, request, completion
and reader.

## Who does what

| Area | The library | The host |
| --- | --- | --- |
| State | Sessions, session groups, windows, linked windows, panes, clients, marks and layouts. Options, environment, paste buffers, key tables, hooks, alerts and the server access list. | Decides which clients exist. Saves state across restarts if it wants that. |
| Commands | Parses and runs all 92 tmux commands, with aliases, targets, formats and one command queue per client. | Passes commands in with the caller's directory, home and environment. Sends the replies back. |
| Processes and PTYs | Decides the shell, arguments, environment, directory and size of a pane. Decides pipes and where a popup sits. | Starts, resizes, writes to, resets and closes PTYs and popup terminals. Reports exits. |
| Terminal emulation | Keeps the facts the host pushes: cursor, modes, title, directory, history counts, colours, tabs and shell marks. | Runs the terminal parser, the grid and the scrollback. Pushes facts when they change and answers requests about contents. |
| Drawing | Says what to draw, as data: pane rectangles, borders, scrollbars, status lines, prompts, menus, popups, pane numbers and choosers. | Paints cells, borders, overlays and pane contents to a terminal or a window. |
| Keys and the mouse | Key tables, prefix and repeat timers, mouse hits over the view, clicks and drags. Sends each event to an overlay, a prompt, a mode or a pane. | Reads key, mouse, focus and theme events from clients and passes them in. Writes the bytes that come back to panes and popups. |
| Copy mode | The mode stack, the two key tables and the settings. Decodes 99 copy commands into typed actions and finishes 12 of them itself. | Carries out the other 87 actions on its own screen and reports what happened. |
| Control mode | The guard lines around a command, every notification, and an encoder for pane output. | Carries lines over the client's connection. Calls the encoder itself for pane output. |
| Jobs, files and accounts | Decides when a shell job, a file, a glob, a temporary file, an account lookup or a report is needed. Caches `#(...)` format jobs. | Runs the jobs, reads and writes the files, looks up users and groups, and checks whether a path can be run. |
| Time | Computes the next deadline. | Owns the clock, passes the time on every call, and calls again at the deadline. |

The default key tables hold 308 bindings. The environment the library builds for a pane includes
`TMUX` and `TMUX_PANE`. Layouts cover tiled, floating, modal and zoomed panes. Deadlines come from
`status-interval`, the 100 ms format animation cycle, key repeat, double clicks, `display-panes`,
silence alerts, lock and message timeouts, and delayed jobs.

## Where to start

A Rust host depends on `multiplexer-engine`. It has `Engine`, `Input`, `Output`, `RequestKind`,
`CompletionOutcome`, `ClientViewBuffer` and the mode view builders.

A host in C, C++ or another language links `multiplexer_ffi`, built as a static or a dynamic
library, and includes `crates/multiplexer-ffi/include/multiplexer.h`.

A program that only wants layouts, with no server, commands or clients, depends on
`multiplexer-layout` in Rust or includes `crates/multiplexer-ffi/include/multiplexer_layout.h`.

A host with control clients calls `multiplexer-control` from the path that reads pane output, so
pane bytes never pass through the engine.

## The host loop

The host drives every call, and every call returns at once.

1. Create the engine with `Engine::try_new_with_startup(limits, startup)` and call
   `engine.set_host_info(info)`. In C these are `mux_engine_create_with_startup` and
   `mux_set_host_info`.
2. Submit an input with the current time: `engine.submit(now_ms, input, &mut output)`. In C these
   are the `mux_submit_*` and `mux_complete_*` functions.
3. Read `output` after each call, then clear it before the next one. In C, pop the queues with
   `mux_next_reply` and `mux_next_request` until they are empty.
4. Draw. Rebuild a client's view with `engine.build_client_view_with_output(...)`, or
   `mux_build_client_view` in C, after any `submit`, at most once per frame.
5. Keep one timer. Read `engine.deadline()`, or `mux_deadline` in C. When the clock reaches that
   millisecond, submit `Input::Deadline`.

### Startup

The default `status-format` of tmux shows the time. Set `startup.time_zone`, or `TZ` in
`startup.global_environment`. Without a zone `strftime` cannot expand, and building the view fails
with `NotBuilt`.

A zone is `UTC`, `GMT` or a fixed POSIX offset such as `<-03>3` or `EST5`. The library has no zone
database, so it does not read a zone name (`America/Sao_Paulo`) or a daylight rule (`EST5EDT`).
Pass the offset in force now, and run `set-environment -g TZ <offset>` when it changes.

To load a startup config file, call `begin_startup_config()` before it and
`finish_startup_config(&mut output)` after it.

### Replies and requests

`output.replies()` holds the replies. A reply is `Ok`, `OkRaw`, `Error`, `ExitStatus`,
`NotBuilt` or `ClientConnected { client }`. Send it back to the caller or the client it belongs
to.

`output.requests()` holds the work the host is asked to do. Carry out each `Request { id, kind }`
in order. There are 45 request kinds:

- 19 need an answer, and `kind.needs_completion()` is true for them. Do the work, now or later,
  and submit `Input::Completion { request: id, outcome }`. If it fails, the outcome is
  `CompletionOutcome::Failed { reason }`.
- 26 need no answer. Do the work and send nothing back.

### Redraws

A command that changes what a client shows sends no redraw request. `split-window`, `select-pane`,
`select-window` and `set-option status off` are examples. So rebuild the view after any `submit`.

`RequestKind::RedrawClient { client, scope }` is sent for what the engine changes by itself: a
timer, the rows of a mode, the output of a job, `refresh-client`.

## What the host implements

### Startup, identity and the clock

- Pass explicit `Limits` from `multiplexer-state`, or `mux_limits` in C. No collection is
  unbounded, and the limits have no defaults.
- Fill `HostInfo` (`host`, `socket_path`, `pid`, `start_time_sec`, `uid`, `user`). The `TMUX`
  variable and the server's format variables are built from it.
- Pass `now_ms: u64` on every call.

### Clients and access

The host sends these inputs:

- `ClientConnected { name, tty, kind, session, width, height, features, peer }`. The reply is
  `ReplyKind::ClientConnected { client }`, or an error if the client is refused.
- `ClientAttached`, `ClientResized`, `ClientDisconnected`, `ClientFocus` and `ClientThemeChanged`.
- `KeyInput { client, key }`, and `Mouse { client, event }` with `MouseEncoding::Sgr` or
  `MouseEncoding::Legacy`.
- `Command { client, caller, arguments }` or `CommandText { client, caller, text }`.

`peer` is required. It is one of:

- `ClientPeer::ServerOwner`, when the host vouches that the client belongs to the server's owner;
- `ClientPeer::Credentials { uid, gid, user }`;
- `ClientPeer::Unknown`, which is refused with `access not allowed`.

The host handles these requests:

| Request | What the host does |
| --- | --- |
| `ClientBytes { client, kind, data }` | Writes the bytes to the client. `ClientBytesKind::Control` is one control line without its final line feed, and `Reply` is command output. |
| `DetachClient`, `EndClient` | Writes any `ClientBytes` that came before, then closes the client's connection. |
| `SuspendClient` | Suspends the client's terminal (`SIGTSTP`). |
| `LockClient` | Runs the lock command on the client. |
| `ExecClient` | Replaces the client with a command. |
| `ClientMessage` | Shows a message in the status line. `ClientViewBuffer::status_override()` has it too. |
| `PromptOpened` | Notes that a client prompt or a pane prompt opened, with its `PromptFreeze`. |
| `QueryClipboard`, `SetClipboard` | Reads or writes the client's clipboard with OSC 52. |
| `QueryTerminalColours` | Asks the client's terminal for its colours. |
| `ReportPaneColours` | Sends a pane's colour reports. |
| `LookupAccount`, `LookupAccountNames` | Looks up users and groups for `server-access`. The answers are `AccountResolved` and `AccountNamesResolved`. |

The engine removes a client before it sends `DetachClient` or `EndClient`. Do not submit
`Input::ClientDisconnected` for that client afterward.

When a suspended terminal resumes or a lock ends, submit `Input::ClientResumed`, or
`mux_submit_client_resume` in C. The client takes input again and counts in window sizing again.

### PTYs and pane processes

The host handles these requests:

| Request | What the host does |
| --- | --- |
| `StartPane { pane, arguments, shell, mode, directory, environment, width, height }` | Starts the program in a PTY. Answers `Started { pid }` or `Failed`. |
| `ResizePane { pane, width, height }` | Resizes the PTY (`TIOCSWINSZ`) and the terminal grid. |
| `WritePane { pane, data }` | Writes the bytes to the pane's PTY. |
| `ResetPane { pane }` | Resets the terminal emulator's state. |
| `ClosePane { pane }` | Closes the PTY and ends the pane's process. |
| `OpenPanePipe { pane, command, direction }` | Starts the `pipe-pane` command. The direction is `Output`, `Input` or `InputOutput`. Answers `PipeOpened { pid }`. |
| `ClosePanePipe { pane }` | Closes the pane's pipe. |
| `FeedPaneInput { pane, client }` | Streams the client's standard input into an empty pane. Answers `PaneInputFinished`. |
| `CancelPaneInput { request }` | Stops that stream. |

Rules for `StartPane`:

- Answer every `StartPane`, even after its client left. If the pane is no longer wanted when
  `Started` arrives, because its window closed or its client disconnected, the engine sends
  `ClosePane` for it in the same step.
- Follow `PaneStartMode`. `LoginShell` starts a login shell, `ShellCommand` runs `shell -c cmd`,
  and `Direct` runs the arguments with `execvp`.
- Change into `directory` when it is set, and set `PWD` in the child's environment to it. That
  replaces an inherited `PWD` and one given with `-e`.

`FeedPaneInput` serves `split-window -I`, `new-pane -I` and `display-message -I`. The bytes go
from the client to the pane inside the host and never pass through the engine.

The host sends these inputs:

- `PaneExited { pane, status }`, once the process has exited and any pipe output is drained.
- `PanePipeClosed { pane }`, when a pane's pipe closes by itself.
- `PaneActivity { pane, last_output_ms }` and `PaneBell { pane, last_output_ms }`, at most once
  per pane per tick. A mark costs the engine constant time and no allocation.

### Terminal state and screen contents

The host pushes a fact when the terminal's state changes:

- `Input::PaneFact { pane, fact }`, for any of the 19 `PaneFact` variants: `Title`,
  `WorkingDirectory`, `CurrentCommand`, `CurrentPid`, `AlternateScreen`, `KeyModes`, `MouseModes`,
  `Cursor`, `CursorCharacter`, `History`, `TerminalModes`, `Colours`, `ScrollRegion`, `Output`,
  `SearchString`, `Tabs`, `Path` (OSC 7), `ProgressBar` (OSC 9;4) and `Tty`.
- `Input::PaneSetClipboard { pane, selection, data }`, when a program in a pane sends OSC 52.
- `Input::PaneShellMark { pane, mark }`, for the OSC 133 marks `Prompt`, `CommandStarted` and
  `CommandFinished { exit_status }`.

The host answers these requests about contents:

| Request | Answer |
| --- | --- |
| `CapturePane { pane, source }` | `PaneCaptured { result }` |
| `ClearPaneHistory { pane, hyperlinks }` | `PaneHistoryCleared` |
| `TrimPaneHistory { pane }` | `PaneHistoryTrimmed` |
| `QueryPaneFacts { queries }` | `PaneFacts { answers }` |

The `source` of a capture is `Grid`, `Pending` or `History`. `History` carries the line bounds and
the options for escapes, wrapping and line details. The `result` is `Bytes`, or
`NoAlternateScreen`.

Before answering a history clear or trim, push the new `PaneFact::History`. Commands later in the
same list then read fresh counts.

`QueryPaneFacts` is a batch of the five facts that depend on cells: `HistoryAllBytes`,
`MouseWord`, `MouseLine`, `MouseHyperlink` and `PaneSearch`.

### Drawing

For each client to redraw:

1. Call `engine.build_client_view_with_output(client, now_ms, &mut view_buf, &mut output)`. The
   builders with `output` in their name let a format start `#(...)` shell jobs.
2. Draw from the `ClientViewBuffer`.
3. Draw each pane that is in a mode. `engine.pane_mode_info(pane)`, or `mux_read_pane_mode` in C,
   says which mode.

When a status or border format needs a fact that depends on cells, the builder returns
`ClientViewError::Expand(ExpandError::NeedFacts(queries))`. In C that is `MUX_NEED_FACTS`, with
the queries from `mux_view_missing_facts`. Compute the facts from the terminal grids and call
`build_client_view_with_output_and_facts`, or `mux_build_client_view_with_facts` in C.

What a `ClientViewBuffer` holds:

- the window's viewport and its fill cells (`inside_fill`, `outside_fill`);
- each pane's rectangle (`panes`), where the host draws its own grid cells, clipped to the
  viewport;
- border and scrollbar runs (`window_view().runs()`), and `pane_status_lines()`;
- the status lines (`status_lines()`), as styled spans with clickable ranges;
- a message or a prompt in place of the status line (`status_override()`, `override_draw()`,
  `override_cursor_x()`);
- the overlays, when present: `menu()`, `popup()` and `display_panes()`.

For a popup the view gives the frame, the border and the title. The host paints the popup's own
terminal inside it.

What the host draws for a pane in a mode:

| Mode | What the host reads and draws |
| --- | --- |
| `Tree`, `Buffer`, `Client`, `Customize` | Calls a `build_pane_tree_view_with_output` builder. Draws the rows, the preview, the help box and the editor waiting box. |
| `Switch` | Calls `build_pane_switch_view`. Draws the filter and the matching rows. |
| `Clock` | Reads `pane_clock_settings`. Draws the digits. |
| `View` | Keeps the lines that arrive as `RequestKind::PaneViewLine { pane, line }`. Draws them as it draws copy mode. |
| `Copy` | Reads `pane_copy_view` for styles, flags and the position format. Draws its scrollback and selection. |

The tree view builders handle `NeedFacts` the same way the client view does. For a prompt on a
client or on a pane, call `build_client_prompt_view` or `build_pane_prompt_view`.

Reuse `ClientViewBuffer`, `TreeViewBuffer`, `PromptViewBuffer` and `SwitchViewBuffer` across
frames. A rebuild into a warm buffer allocates nothing.

### Popups

A popup runs its own program in a terminal the host owns, inside the frame that
`ClientViewBuffer::popup()` reports.

- Handle `OpenPopup { client, arguments, shell, mode, directory, environment, width, height }` and
  answer `PopupOpened` or `Failed`. Handle `ResizePopup`, `WritePopup` and `ClosePopup`.
- Push `Input::PopupFact { client, fact }`, with `KeyModes` or `MouseModes`, when the popup
  terminal's modes change.
- Submit `Input::PopupExited { client, status }` when the popup's process exits.

### Copy mode

The library holds the mode stack, the key tables and the settings, and parses the arguments of
all 99 copy commands and of mouse drags. It finishes 12 actions itself: the ones that change a
setting or cancel. For the other 87 it sends
`RequestKind::CopyModeAction { pane, source_pane, action, settings, repeat_count }`.

The host applies `action` to its screen and scrollback. The actions cover cursor, word and
paragraph motion, scrolling, selection, copy and pipe, search, jump, moving between OSC 133
prompts, and refreshing the snapshot. The host answers with:

```rust
CompletionOutcome::CopyModeDone {
    exited: bool,
    copied: Option<&[u8]>,
    pipe_command: Option<&[u8]>,
}
```

From that answer the engine stores the paste buffer, sends the OSC 52 clipboard write, starts the
pipe job and leaves the mode. [Copy mode and the host](docs/copy-mode-host.md) lists every action.

### Jobs, files and reports

| Request | What the host does |
| --- | --- |
| `RunJob { command, directory, environment, stderr, output_mode }` | Runs `/bin/sh -c <command>` in `directory`, with `PWD` set to it. |
| `CancelJob { request }` | Stops the job. Sends no more output and no completion for it. |
| `ReadFile`, `WriteFile`, `GlobPaths` | Answers `FileRead`, `FileWritten` or `GlobMatched`. A write is `Truncate` or `Append`. |
| `CreateTempFile { contents }` | Answers `TempFileCreated { path }`. The editor key of a chooser uses it. |
| `RemoveFile { path }` | Removes the file. |
| `CheckExecutable { path }` | Answers `ExecutableChecked` with `Executable` or `NotExecutable`. It checks `default-shell`. |
| `QueryTerminals`, `QueryJobs` | Answers `TerminalsReport { text }` or `JobsReport { text }`, for `show-messages -T` and `-J`. |
| `StopServer` | Ends the host's loop, for `kill-server`. |

A job has one of two output modes:

- `JobOutputMode::OnExit`: collect the output and answer `JobFinished { status, output }`.
- `JobOutputMode::Stream`, used by `#(...)` format jobs: submit
  `Input::JobOutput { request, data }` as bytes arrive, and answer
  `JobFinished { status, output }` with what is left.

## A first host

A first host does not need all 45 requests. This much is enough to run:

1. Startup with `EngineStartup` and its `time_zone`, `HostInfo`, a clock and `Input::Deadline`.
2. Clients: `ClientConnected`, `ClientResized`, `ClientDisconnected`, `KeyInput` and `Mouse`, and
   the requests `DetachClient`, `EndClient` and `RedrawClient`.
3. PTYs: `StartPane` answered with `Started`, `ResizePane`, `WritePane`, `ClosePane`, and
   `PaneExited`.
4. A few pushed facts: `PaneFact::Cursor`, `WorkingDirectory`, `Title`, `KeyModes` and
   `MouseModes`.
5. Drawing from `build_client_view`: panes, borders, the status line and messages.
6. For every other request where `kind.needs_completion()` is true, answer at once with
   `CompletionOutcome::Failed { reason: b"unsupported by host" }`.

Add the rest as it is needed: copy mode (`CopyModeAction`), contents (`CapturePane`,
`ClearPaneHistory`, `TrimPaneHistory`, `QueryPaneFacts`), shell jobs (`RunJob`, `CancelJob`),
files (`ReadFile`, `WriteFile`, `GlobPaths`, `CreateTempFile`, `RemoveFile`), popups, pipes,
control mode, account lookups and the two reports.

## Rules to remember

- Names, paths, environment values, command text and replies are bytes: `&[u8]` in Rust and
  `mux_bytes` in C. Nothing assumes UTF-8 or a NUL at the end.
- A completion must match its request's id and kind. One of the wrong kind gets an error reply in
  Rust and `MUX_ABSENT` in C, and the request stays waiting.
- The engine tracks each control client's per-pane `%output` state (`refresh-client -A`
  `off`/`on`/`pause`/`continue`, `no-output`, and `pause-after`). Call
  `Engine::control_pane_output` (or `mux_read_control_pane_output` in C) before encoding a pane's
  output with `multiplexer_control::write_output_line` (or `write_extended_output_line` when
  `pause_after_ms` is set) into a buffer you reuse. The engine emits `%pause` and `%continue`
  notifications for `refresh-client -A`; the encoder allocates nothing.
- In C each `mux_engine` holds one buffer per kind of view: client, prompt, tree and switch. Read
  a view before building the next one of the same kind.
- A C reader returns `MUX_TOO_SMALL` with the length it needs in `*len`. A view builder returns
  `MUX_NEED_FACTS`, and the `mux_*_missing_facts` readers give the missing queries.
- One reply carries at most 65,536 lines and 16 MiB (`REPLY_LINES_MAX`, `REPLY_BYTES_MAX`). A
  command that prints more fails with `too many output lines` or `too much output`.
- Every limit is a named constant in Rust, such as `OUTPUT_REQUESTS_MAX`, `CAPTURE_BYTES_MAX` and
  `PANE_FACTS_TOTAL_BYTES_MAX`. `multiplexer.h` repeats the ones a host must respect as `MUX_*`
  macros.
- A command that would need more requests than the output has room for is refused before it
  changes state, with `output request limit reached`.
