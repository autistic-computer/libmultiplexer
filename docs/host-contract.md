# Host contract

The library is a state machine with no I/O. A host is the program that embeds it: a daemon, a
terminal emulator, a test. The host owns everything that touches the outside, and the library
decides what tmux would do. The [modules](modules.md) page says which module handles each part.

## What the host owns

| The host owns | How the library gets it |
| --- | --- |
| PTYs and the programs in panes | requests to spawn, resize, write to, reset or close a pane, open or close a pane pipe, feed a client's standard input into an empty pane, and open, resize, write to or close a popup terminal |
| The terminal emulator and pane contents | pushed facts for slowly changing state (panes via `PaneFact`, popups via `PopupFact`), and typed requests (`CapturePane`, `ClearPaneHistory`, `TrimPaneHistory`, `QueryPaneFacts`) for screen contents, history and searches |
| Drawing | nothing: the host reads `view` (including menu and popup overlays) and draws |
| Sockets and clients | the host tells the library when a client attaches, resizes or leaves, carries out detach, suspend, lock or end requests, and answers terminal or job summaries (`QueryTerminals`, `QueryJobs`) |
| Access control | the host supplies the server owner's uid and user in `HostInfo` and each connecting client's required `ClientPeer` (`ServerOwner`, `Credentials { uid, gid, user }` or `Unknown`). It answers account lookups (`LookupAccount`) and batch id-to-name lookups (`LookupAccountNames`) |
| The caller's working directory and environment | passed with each command a client sends. A command line's `TMUX_PANE`, or an unattached client's tty (matched against pushed `PaneFact::Tty`) or `TMUX_PANE`, picks the session its targets default to |
| Home directories, and whether a shell path can be run | caller home passed on commands, and `CheckExecutable` answered with `ExecutableChecked` where tmux calls `access(path, X_OK)` |
| Shell jobs | a request to run a job (`RunJob`, with `JobOutputMode::OnExit` or `JobOutputMode::Stream`), streaming `Input::JobOutput` chunks while running, `CancelJob` to stop a running job, and `JobFinished` or `Failed` completion, used for `run-shell`, `if-shell` and `#(...)` format jobs |
| Files | requests to read, write, glob, create a temporary file (`CreateTempFile`) or remove a file (`RemoveFile`), answered by completion events where needed |
| The clock | the host passes the time with every call, and calls again at the deadline it was given |

## In

A Rust host with a smaller PTY budget sets `Engine::set_grid_limit` before the
first session. The three bounds are columns, rows and their product. Explicit
window sizes over budget fail before changing the layout. Automatic sizing keeps
the existing window if the calculated size exceeds the budget. Without this call
the ordinary engine limits apply.

A Windows host calls `Engine::set_windows_paths(true)` before submitting commands.
Drive-qualified paths and shares then keep their roots in session, pane, shell,
buffer and configuration commands. Use forward slashes in command text or pass
backslashes in literal arguments. The default keeps Unix path rules.

What goes in:

- Startup settings and host facts (`EngineStartup`, `HostInfo`), and markers for the start and end
  of loading a startup config.
- A command: text or an argument vector, from a client, a config file or a key binding.
- An event:
  - a key or a mouse action: button press, release, drag, move, wheel, coordinates, modifiers, and
    `MouseEncoding::{Sgr, Legacy}` so legacy and UTF-8 encodings pass through unchanged;
  - a client connecting with a required `ClientPeer`: `ServerOwner` when the host vouches the
    client belongs to the server owner, `Credentials { uid, gid, user }` with optional `gid` and
    optional `user` up to `ACCOUNT_NAME_BYTES_MAX`, or `Unknown` when credentials could not be
    read, which is refused with `access not allowed`;
  - a client attaching, resizing, resuming after suspension or a lock (`Input::ClientResumed`),
    leaving, gaining or losing focus, or changing theme;
  - a pane that started or ended, the end reported once any pipe output is drained;
  - a popup whose program ended (`Input::PopupExited`) or that pushed key or mouse modes
    (`Input::PopupFact`);
  - a pane pipe that closed by itself (`Input::PanePipeClosed`);
  - an activity, a bell, a pushed pane fact (`Input::PaneFact`), streaming job bytes
    (`Input::JobOutput`), a clipboard write with its optional OSC 52 selection parameter
    (`Input::PaneSetClipboard`), or a shell integration mark (OSC 133);
  - a completion for any waiting request (`Input::Completion`);
  - a deadline that came.
- The time, on every call.

The startup settings include a fallback host time zone (`EngineStartup.time_zone`,
`mux_startup.time_zone`), used for time format expansions when `TZ` is unset or not readable. A
zone is `UTC`, `GMT` or a fixed POSIX offset (`<-03>3`, `EST5`). The library has no zone database,
so a zone name (`America/Sao_Paulo`) and a daylight rule (`EST5EDT`) are not read: with no
readable zone, `strftime` fails with `NotBuilt` and so does a view whose status format uses it. A
host in a zone that changes offset passes the offset in force and sets `TZ` again when it changes.

## Out

In Rust, read `Engine::command_cursor()` immediately before and after submitting arguments or
command text. The half-open range holds the ids assigned to this submission. Other queues can
produce replies in the same step. A command-line host can disconnect its temporary client once
`command_queue_idle(Some(id))` returns true, even if an error skipped some of the commands in that
range. For a file read of `-`, take standard input from the client returned by
`request_client(id)` before completing the read. Several queues can unblock in one step, and each
has its own input.

What comes back from a call:

- [replies](#replies), one per command and at least one per client input event;
- [requests](#requests) for the host to carry out, each with an id;
- [the next deadline](#the-next-deadline);
- [the view](#the-view), read when the host wants to draw.

### Replies

A reply per command: the bytes tmux would print, the error text and the exit status.

A reply carries at most 65,536 lines and 16 MiB over its lines, raw bytes or message
(`REPLY_LINES_MAX`, `REPLY_BYTES_MAX`). A command stops printing at the same two numbers
(`CONTEXT_LINES_MAX`, `CONTEXT_LINES_BYTES_MAX`) and fails with `too many output lines` or
`too much output`, recorded as `limit.engine.context-effects`. A reply that is still over, because
a command printed across several waits, is replaced by an error reply for the same command
(`reply has too many lines`, `reply too large`), recorded as `limit.engine.output`. In C a reply
with its length prefixes therefore always fits `MUX_OUTPUT_BYTES_MAX`, and `mux_next_reply` cannot
stick on one.

Every client input event (`Input::KeyInput`, `Input::Mouse`, `Input::ClientFocus` and
`Input::ClientThemeChanged`) produces at least one unindexed reply (`Reply { command: None, .. }`)
during its `submit` call:

- `ReplyKind::Error` or `ReplyKind::NotBuilt` on failure;
- the unindexed replies of any commands the event started that finish synchronously in that same
  call;
- otherwise a single empty `ReplyKind::Ok`: when the event is ignored, is deferred behind a busy
  queue, resumes only an indexed waiting command such as a foreground prompt or `display-popup`,
  or starts commands that wait on the host.

Any command started by the event that completes in a later `submit` call emits its own unindexed
reply when it finishes.

A command with no id that runs for a control client inside an open guard (a key binding, a hook,
`run-shell -b -C`) writes its printed lines and its error into that client's stream as
`ClientBytes`, between the guard's `%begin` and its closing line. Its unindexed reply carries
neither.

`Input::Deadline` is not a client input event. When a key-repeat or double-click timer fires
(`DeadlineTag::KeyRepeat`, in `fire_key_repeat_deadline`), it emits an unindexed
`ReplyKind::Error` or `ReplyKind::NotBuilt` if a double-click arrival or enqueue fails (for
example `command queue full`). Otherwise the `Input::Deadline` call produces one empty unindexed
`Reply { command: None, kind: ReplyKind::Ok { lines: Vec::new() } }`, shared across any
`KeyRepeat`, `DisplayPanes`, `ControlSubscription`, `ScrollbarAutoHide`, `MessageTimeout`,
`FormatJobTidy`, `StatusInterval` and `FormatCycle` deadlines that fired without error. The
unindexed replies of any commands a double-click or queued item drains and finishes follow it.
`DelayedJob`, `SilenceAlert`, `HookMonitor` and `LockTimeout` deadlines produce no empty
`ReplyKind::Ok` of their own.

### Keys and the mouse

For `Input::KeyInput` and `Input::Mouse`, some events act at arrival: theme reports, `-N` status
messages, popups, dead-pane, modal cancel and capture-all-keys panes, window menus, client prompts
and standalone pane prompts. Any other key or mouse event becomes a queue item on that client's
queue. A mouse event captures the prior `last_mouse_*` coordinates and buttons at arrival,
matching `tty_keys_mouse`.

- When the client's queue is empty and idle, the item drains in the same `submit` call with the
  same reply and requests as immediate execution.
- When the client's queue is waiting or non-empty, arrival returns `ReplyKind::Ok` with no lines
  to confirm the event was accepted, or `ReplyKind::Error` with `command queue full` if the queue
  lacks room under `limits.queue_depth`. The room must cover the event, any numeric prompt
  pass-through commands, or a chosen menu item's commands, including a numeric pane prompt reached
  through a chooser menu choice and its pass-through chooser commands. It is checked before any
  arrival effect, so active window menus, prompts, status messages and `last_mouse_*` stay
  unchanged.
- The pane writes, redraws, mode actions, key-table updates, and any matched binding commands and
  their replies of an accepted event come out of the later step that drains the item, against the
  state and layout of that moment.
- A queued key, mouse event or delayed click is checked against the arrival handlers again when
  it is reached. A menu, popup, prompt or `-N` message that an earlier item opened takes it, and
  the key tables do not see it.
- While the item at the head of a queue is a `command-prompt` or `confirm-before` waiting for its
  answer, the key, mouse and delayed click items behind it are offered to the arrival handlers
  once each, in order. One that a handler takes leaves the queue. One that no handler takes keeps
  its place and runs after the prompt ends, without being offered to a prompt again. This is how
  `send-keys -K C-b : l s Enter` types into the prompt its second key opens.
- A handler that a queued key reaches queues its commands where a key from the host would have
  put them. The command of a waiting prompt runs next, so a key that ends a `-N` prompt without
  being a digit runs its own binding after the prompt's command. The command of a `-b` prompt or
  of a menu goes to the end of the queue, behind the bindings of the keys still queued.
- If the client detaches or disconnects before the item is reached, its queued key and mouse
  items are dropped and do not run.

### Requests

What the host is asked to carry out:

- spawn a pane, resize it, write bytes to it, reset it, close it;
- capture its contents (`CapturePane`), clear or trim its history (`ClearPaneHistory`,
  `TrimPaneHistory`);
- open or close a pane pipe (`OpenPanePipe`, `ClosePanePipe`);
- feed a client's standard input into an empty pane (`FeedPaneInput`) or cancel that feed
  (`CancelPaneInput`);
- query batched on-demand pane facts and content searches (`QueryPaneFacts`);
- open, resize, write bytes to or close a popup terminal (`OpenPopup`, `ResizePopup`,
  `WritePopup`, `ClosePopup`);
- create or remove a temporary file for chooser editors (`CreateTempFile`, `RemoveFile`);
- look up a user or group account (`LookupAccount`), or resolve a batch of account ids to current
  names at `server-access -l` time (`LookupAccountNames`, bounded by `SERVER_ACL_ENTRIES_MAX`);
- query host terminal or job summaries (`QueryTerminals`, `QueryJobs`);
- check whether a path is executable (`CheckExecutable`);
- run a job (`RunJob`, including `#(...)` format jobs with `JobOutputMode::Stream`) or cancel a
  running job (`CancelJob`);
- read or write a file, glob paths;
- detach, suspend, lock or end a client, send bytes to a control-mode client;
- write to a client's clipboard, preserving the filtered OSC 52 selection parameter and skipping
  frozen clients;
- re-query a client's terminal colours (`RequestKind::QueryTerminalColours`);
- perform copy-mode actions, including mouse drag start, update and release
  (`CopyAction::MouseDragStart`, `MouseDragUpdate`, `MouseDragRelease`).

Every request carries a 64-bit id (`RequestId(u64)` in Rust, `uint64_t` in C) from a counter that
starts at 0, never wraps, and never reuses an id. Its completion carries the same id and says
whether it worked. The completion outcomes:

| For | Outcome |
| --- | --- |
| spawn | `Started` |
| jobs | `JobFinished` |
| files | `FileRead`, `FileWritten`, `GlobMatched`, `TempFileCreated` |
| copy mode | `CopyModeDone` |
| pane capture | `PaneCaptured` |
| history clear and trim | `PaneHistoryCleared`, `PaneHistoryTrimmed` |
| pane pipes | `PipeOpened` |
| pane stdin streaming | `PaneInputFinished` |
| batched pane facts | `PaneFacts` |
| popup open | `PopupOpened` |
| account lookup | `AccountResolved` |
| batch account name lookup | `AccountNamesResolved` |
| host summaries | `TerminalsReport`, `JobsReport` |
| shell path check | `ExecutableChecked` |
| host errors | `Failed` |

A command that replaces something, such as a window, shows the new state only once the host
reports the spawn worked.

A completion of the wrong kind for any waiting request, `QueryPaneFacts` included, produces an
unindexed `ReplyKind::Error` with `completion does not match waiting request` in Rust or
`MUX_ABSENT` in C. The request stays waiting, no cleanup runs, and nothing changes.

For `StartPane`, `RunJob` and `OpenPopup`, the host changes into `directory` and sets `PWD` in the
spawned environment to that directory, overriding any `PWD` entry from `-e` or the inherited
environment.

A `ClientBytes` request of kind `Control` carries the bytes of one control message without its
final line feed, and the host writes them followed by a line feed. The bytes can hold a line feed
of their own.

When `server-access -l` runs, the engine asks the host for every listed id's current name in one
`LookupAccountNames` request (instead of storing names in ACL entries) and prints `unknown` for
any absent answer.

### A pane the host started

A pane the host started is never left without an owner. When `Started` completes a `StartPane`
and the engine does not install the pane, the same step emits one `ClosePane` for that pane,
unless the step already closed it. The pane is not installed when the command fails after the
spawn because its window or target pane is gone or the output has no room, or when the client
that asked is gone. A host completes every `StartPane` and closes a child only when asked.

The `ClosePane` is a fire-and-forget emission: with no ordinary room it is dropped and counted in
`dropped_requests`. It goes out before the lines the failed command ends with (the status message
of an attached terminal, the closing `%error` of a control client and its held notifications), so
it gets the room first.

### Popups

`display-popup` installs the popup state as soon as the command runs, so a concurrent or
follow-up `-C` or modify sees it before `OpenPopup` completes.

- If the host answers `OpenPopup` with `Failed`, the engine removes the popup, prints nothing,
  and lets the rest of the command list continue as after success.
- A popup closed before the host answered gets its `ClosePopup` while `OpenPopup` is still
  unanswered. The host closes what it opened or drops the open, and still answers the `OpenPopup`
  request, with `PopupOpened` or `Failed`.
- Either answer, and a late `ExecutableChecked` answer after the popup was already closed,
  releases the request without testing room and finishes the waiting `display-popup` command with
  an empty `ReplyKind::Ok`. The rest of the command list continues and no state changes. For a
  terminal or CLI client the host receives only that reply and no requests. For a control client
  whose command holds an open guard, the host receives that reply and the guard then
  [closes](#how-a-guard-closes) with `%end`.
- Every path that removes a client with an open popup (disconnect, `detach-client`, session
  destruction) emits `ClosePopup` once and releases the waiting command once.

### A client that leaves

By the time the host sees `EndClient` or `DetachClient`, the engine has removed the client
(`ExecClient` is followed by `DetachClient`). For a control client, `EndClient` or `DetachClient`
comes after the client's last lines: the closing line of any open guard, the held notifications
that fit, then `%exit`. The host closes the client's transport and does not send
`Input::ClientDisconnected` afterward: that input is only for a client whose transport closes on
its own. The detach keys of the client chooser go through the same steps as `detach-client`.

A connection refused at `ClientConnected` never becomes a client: the host gets one error reply
with no client id, no request follows, and the host closes the connection itself. When the
message is `access not allowed` and the connection speaks the control protocol, the host first
writes the line `%exit access not allowed`. Any other refusal carries its own message, such as
`limit reached for clients (max 256)`, and has no line of its own.

A client can disconnect, via `Input::ClientDisconnected` or removal by another command, while a
command on its queue waits on the host:

- `RunJob` (`run-shell`, `if-shell`, copy-mode pipe jobs) and `WaitDeadline` (`run-shell -d`)
  survive in the engine's background or delayed job lists, so their host completions still run
  without replying to the dead client.
- A `StartPane` wait stays in the background job list with its callback replaced: a later
  `Started` emits one `ClosePane` for that pane and installs nothing, and a later `Failed` does
  nothing.
- Every other waiting host request drops its callback. Any later completion for that request id
  is ignored with no reply, no requests and no state change. A dropped `QueryPaneFacts` frame
  flushes any deferred state or buffer control notifications. A detached control client closes
  its open guard with `%error`, whereas `Input::ClientDisconnected` writes no guard lines to the
  already-closed transport.
- Effects owed from a command's first half are emitted before the wait starts: `split-window`
  early-unzoom `ResizePane` requests, `respawn-pane` and `respawn-window` `ClosePane` and
  `ResizePane` requests, `pipe-pane` `ClosePanePipe`, and `clear-history` mode-exit requests.
- Caller-owned wait state is cleared on disconnect: `source-file` depth and unqueued multi-file
  parse causes, and the `FeedPaneInput` claimed stdin reader.
- If the caller of `display-popup -c <other>` leaves while `CheckExecutable` or `OpenPopup` is
  waiting, the engine removes that matching installed popup from the surviving target client and
  emits `RedrawClient` with `RedrawScope::All`, preceded by `ClosePopup` when `OpenPopup` was
  already sent.

### The next deadline

The earliest time the library needs a call even if nothing happens, or none. tmux runs on timers:

- key repeat;
- how long a message or the pane numbers stay up;
- the status interval (`StatusInterval`);
- the format animation cycle (`FormatCycle`);
- the silence monitor, the lock timeout and a delayed job;
- the window name check (`WindowNameCheck`): a window whose active pane changed within half a
  second of its last automatic rename check is checked again when that half second ends;
- the one-hour format job tidy timer (`FormatJobTidy`), armed from the first timestamp the engine
  sees and kept armed even when the format job table is empty.

When a CLI command finishes, the engine may close an unattached session. If the current batch
cannot hold a close request for each pane, the session survives and the deadline is the current
time. Drain the output and submit the deadline to resume cleanup.

`StatusInterval` is armed per client when attached to a session whose `status` option is non-zero
and whose `status-interval` is greater than zero. It is cancelled on detach or disconnect,
restarted when `status` or `status-interval` changes, and re-armed on each tick. When it fires
for a non-control, non-suspended client without an active client message or prompt, the engine
marks the client for status redraw, emits
`RequestKind::RedrawClient { client, scope: RedrawScope::Status }`, and runs pane mode updates for
the client's current window.

`FormatCycle` is a 100 ms one-shot timer. It is armed per client when
`build_client_view_with_output` or `build_client_view_with_output_and_facts` expands a status
format `#{A:...}` with more than one frame and none is already armed for that client. It is
cancelled on detach or disconnect. It fires with the same guard, mark, `RedrawScope::Status`
request and pane mode updates as `StatusInterval`, and is re-armed by the next client view build
if the status format still animates.

When a host receives `RedrawClient` with `RedrawScope::Status`, it rebuilds the client's status
line.

### Chooser rows

Before installing updated chooser rows (synchronously during `check_client_modes` or
asynchronously when `CompletionOutcome::PaneFacts` completes), the engine checks ordinary request
room for the redraw clients. If room is short, rows stay unchanged with zero drops:

- Synchronous updates keep those clients marked for the next step.
- A completed `PaneFacts` answer is kept in a bounded per-pane store and installed on the next
  step with room without sending another `QueryPaneFacts`, even if all viewers have meanwhile
  switched to another window. The store holds at most one answer per pane, shares
  `ACTIVE_TREE_REBUILDS_MAX` with in-flight async evaluations, and drops an answer if the pane or
  its chooser mode ends or rebuilds.
- If retrying a kept or newly completed chooser evaluation needs another round of pane facts when
  ordinary room is 0, the evaluation stays kept with zero drops and sends its `QueryPaneFacts` on
  the next step with room.

With room, the engine emits `RequestKind::RedrawClient { client, scope: RedrawScope::All }` for
every non-control, non-suspended client whose current window contains that pane, telling the host
to rebuild the client and chooser pane views. It emits at most one per client per step, and none
when `RedrawScope::All` was already emitted for that client in that step.

When a chooser update fails, rows stay as they were and the engine emits an unindexed error or
`NotBuilt` reply (`Reply { command: None, .. }`). If the reply buffer (`OUTPUT_REPLIES_MAX`) is
full, `push_reply` drops that reply, increments `Output::dropped_replies`
(`mux_output_counters.dropped_replies` in C), and records `limit.engine.output`.

### Redraws

No request says that a command changed what a client shows: `split-window`, `select-pane`,
`select-window`, `resize-pane`, `rename-window` and `set-option status off` emit no
`RedrawClient`. A host rebuilds a client's view after any `submit`, at most once per frame.
`RedrawClient` covers what the engine changes by itself (a timer, a mode's rows, a job's output,
a popup or menu, `refresh-client`).

### The view

The view is read when the host wants to draw, with `Engine::build_client_view`,
`Engine::build_client_view_with_facts`, `Engine::build_client_view_with_output` or
`Engine::build_client_view_with_output_and_facts`. It holds:

- window runs: panes, borders, pane status, scrollbar track, slider and pad cells, and empty and
  outside areas with `FillCell` data;
- per-pane geometry, with signed coordinates for floating panes that extend past the top or left
  edge, per-pane styles and scrollbar styles;
- status lines, and the active status-bar message or prompt override with its cursor column;
- the menu overlay: placement, border style, title and styled rows;
- the popup overlay (`PopupOverlay`): placement, border lines, interior and border styles, and
  formatted title;
- the pane-number overlay (`DisplayPanesView`): entries with numbers, rectangles, active flags,
  colours and formatted labels.

Menus belong to a window, so every client whose current window has an open menu sees it in its view.
A `display-menu` run from a mouse binding opens in the current window of the client that clicked,
whichever window the click named: a right click on another window in the status line shows that
window's menu where the person is looking, and the item chosen still acts on the clicked window. Any
other `display-menu` opens in its target window. The menu takes its styles from the options of its
target window while that target is alive, and from its own window once the target is gone. Attached
writable clients drive it with keys or the mouse; read-only clients do not. A menu gets a key or
mouse event after status messages and popups, and for non-mouse keys after dead-pane close keys,
modal cancel keys and panes capturing all keys. Replacing a menu closes the first before opening the
second, sending focus in then focus out when a focused client shows the window. A `display-menu`
item runs for the client that received the key or mouse event. A chooser menu item runs for the
opener and does nothing if that opener has gone.

On pane border status lines, `SpanKind::Background` spans leave underlying border glyphs visible.
Only `SpanKind::Drawn` spans overwrite the border underlay.

When a status, pane border, style or theme colour format names an on-demand pane fact, the view
build takes caller-supplied `PaneFactAnswer` values and returns
`ClientViewError::Expand(ExpandError::NeedFacts(queries))` with the missing queries, without
storing facts between calls. Style and colour options expand only when they contain `#{`,
matching tmux's `options_string_to_style`.

The builders come in two kinds:

- The with-output builders are `build_client_view_with_output` and
  `build_client_view_with_output_and_facts`, and in C `mux_build_client_view` and
  `mux_build_client_view_with_facts`. A host calls them to draw the next frame with `#{A:...}`
  animation advances, `#(...)` format job launches, and forced status redraw clearing
  (`refresh-client -S`). They batch `#(...)` format jobs across the build and flush them only on
  success, discarding all staged launches on error so a failed build starts nothing and leaves
  nothing queued. They arm the tidy timer, arm a 100 ms one-shot `FormatCycle` timer when status
  expansion used a multi-frame `#{A:...}` animation and none is armed for that client, and clear
  any pending forced status redraw on success.
- The read-only builders take `&self`: `build_client_view`, `build_client_view_with_facts`,
  `build_pane_tree_view` and `build_pane_tree_view_with_facts`. They read cached `#(command)`
  output from the table without starting, cancelling or queueing any job. A host that only ever
  calls the read-only client view builders never arms `FormatCycle` and gets no cycle redraws.

If building a view returns an error, the view buffer is cleared to an empty state before
returning.

### Mode and direct readers

`Engine::session_details`, `Engine::window_name`, `Engine::client_details`,
`Engine::control_pane_output`, `Engine::pane_meta`,
`Engine::pane_mode_info`, `Engine::pane_clock_settings`, `Engine::pane_copy_view`,
`Engine::build_client_prompt_view`, `Engine::build_pane_prompt_view`,
`Engine::build_pane_tree_view`, `Engine::build_pane_tree_view_with_facts`,
`Engine::build_pane_tree_view_with_output`, `Engine::build_pane_tree_view_with_output_and_facts`
and `Engine::build_pane_switch_view` give the host everything it needs to draw and to decide
control-mode `%output`:

- choosers: styled rows, preview slots or info, buffer and customize preview lines, filter and
  search state, help popup lines, and the editor waiting box with its rectangle, text position,
  style and text;
- switch-mode matches;
- client and pane prompts;
- clock mode;
- copy or view mode settings;
- control-mode `%output` state per client and pane: whether the pane's window is in the client's
  session, whether output is suppressed client-wide (`no-output`, suspended, detaching, dead, or
  exiting) or per pane (`refresh-client -A` `off`/`on`/`pause`/`continue`), and the `pause-after`
  threshold in milliseconds (selecting `%extended-output` vs `%output`). The engine emits `%pause`
  and `%continue` lines on `refresh-client -A` through `ClientBytes`.

The pane tree view's with-facts and with-output forms follow the client view's rules:

- Every expansion in the tree view sees caller-supplied `PaneFactAnswer` values and returns
  `ClientViewError::Expand(ExpandError::NeedFacts(queries))` without storing facts between calls.
  That covers rows, the key column, preview slots (including small slots whose label expands
  before the size check), preview lines, the customize preview, styles, theme colours and help.
- The with-output forms batch `#(...)` format jobs across the build using tmux's format tag at
  each expansion and flush them only on success, discarding all staged launches on error and
  arming the tidy timer.
- Style and colour options expand only when they contain `#{`.
- The `&self` forms read cached `#(command)` output without starting or queueing jobs.
- Any error clears the view buffer.

## Output room

One `Output` batch holds up to `OUTPUT_REQUESTS_TOTAL_MAX` requests (66,560;
`MUX_OUTPUT_REQUESTS_TOTAL_MAX` in C), in three rooms. Each room is counted on its own, so one
room cannot take another's places.

| Room | Holds | Size |
| --- | --- | --- |
| ordinary | every request the other two rooms do not hold | `OUTPUT_REQUESTS_MAX`, 65,536 |
| guard end | the closing lines of open control guards | `OUTPUT_GUARD_END_RESERVE_MAX = CLIENTS_MAX * OUTPUT_GUARD_ENDS_PER_CLIENT`, 256 |
| client end | client teardown requests: `ExecClient`, `%exit`, and `DetachClient` or `EndClient` | `OUTPUT_CLIENT_END_RESERVE_MAX`, 768 |

Each control client can hold at most one open guard across calls: only a single synchronous
request wait or fact wait keeps a guard open. So at most `CLIENTS_MAX` (256) open guards can close
in one call, and a batch that starts empty can never overflow the guard room or drop a closing
line. An `Output` belongs to the host: a host that reuses one `Output` across calls without
clearing it can still fill any room, and any drop is counted as before.

What happens when a room fills depends on the request. A fire-and-forget emission is dropped and
counted. A request the engine would wait on is refused. A command that checks room first refuses
before it changes anything.

### How a guard closes

Several rules below end with a control client's open guard closing. It always closes the same
way. The closing `%end` or `%error` line goes in the ordinary room when at least 1 ordinary slot
was free before the step, or in the guard-end reserve room when ordinary room was 0. The
notifications held for the guard follow in order as far as the remaining ordinary room allows.
Any that do not fit are dropped and counted one by one in `dropped_requests` with
`limit.engine.output`.

### Emissions that are dropped

These are fire-and-forget. With no room they are dropped and counted one by one in
`dropped_requests` with `limit.engine.output`:

- held control notifications outside the commands that check room first, and `%config-error`;
- size recalculation and option resizes;
- `refresh-client`, `suspend-client`, `lock-client`, `lock-session`, `lock-server`,
  `detach-client` and `kill-server`;
- key-step staged requests;
- post-pause resizes, closes or client exits;
- the `ClosePane` for a pane that started and was not installed;
- `split-window` early-unzoom `ResizePane` requests. They are emitted before the command pauses
  or exits, so no wait callback carries them and no resumed half or client disconnect owes them:
  when `prepare_split` returns `NeedFacts`, before parking `QueryPaneFacts`; before
  `with_checked_shell`, `CheckExecutable` or `StartPane` in `continue_exec_split_window`; on a
  synchronous `prepare_split` error or `Done`; and on the synchronous empty-pane path in
  `commit_split_with_resizes`;
- copy-mode exit on `CompletionOutcome::CopyModeDone` with `exited` (`finish_copy_action`):
  popping the pane's copy mode and emitting its exit requests, such as status redraws, zoom
  restore or `-k` pane kill. The host has already left the copy mode, so the pop cannot be
  refused, even when a clipboard or pipe-command room test refuses;
- the `display-popup` popup-removal redraw when `CheckExecutable` or `OpenPopup` completes with
  `CompletionOutcome::Failed`, which is the host reporting that the shell check or the popup could
  not be started;
- popup launch aborts after `CheckExecutable` (`remove_installed_popup_if_same`), because the
  popup was already installed before waiting and must be removed;
- what follows when a different calling client disconnects or is detached while
  `display-popup -c <other>` waits: a redraw on `CheckExecutable`, `ClosePopup` and a redraw on
  `OpenPopup`, because the popup was already installed on the surviving target client;
- `ClosePopup` and a redraw when an `OpenPopup` completion refuses for a control client whose
  held notifications do not fit, because the host already opened the popup;
- what a client disconnect via `Input::ClientDisconnected` emits, because the host already closed
  the transport and the removal cannot be refused;
- ACL revocation via `server-access -d` (`apply_server_acl_update`), because it runs after the
  async `LookupAccount` completion once the ACL has changed and must evict revoked clients at
  once.

### A wait that was not checked first

A command's host request that the engine would wait on, and that was not checked beforehand, is
refused at entry instead of recording a wait:

- The host receives no waited request, a `ReplyKind::Error` with `output request limit reached`,
  1 counted drop in `dropped_requests` with `limit.engine.output`, and no terminal `ClientMessage`
  status message.
- The engine drops the callback without running it, drops the rest of the command's queue group
  and runs no `command-error` hook.
- No pre-wait state is left behind: `source-file` depth, claimed stdin reader, provisional mode,
  copy-mode settings, cleared history size or uncommitted popup.
- For a control client with an open guard, the guard [closes](#how-a-guard-closes) with `%error`.

### A format job with no room

A `#(...)` format job launch that finds no ordinary room when flushed is not a command's wait:

- The host receives no `RunJob` request, 1 counted drop in `dropped_requests` with
  `limit.engine.output`, and one unindexed `ReplyKind::Error` (`command: None`) with
  `output request limit reached`.
- There is no `ClientMessage`, no `RedrawClient`, no `command-error` hook, no queue-group drop,
  and no effect on any command reply or control guard.
- The format job cache keeps the entry with `running_request`, `pending_line` and `status`
  cleared, and `last_sec` set to the launch second, so later expansions in the same second do not
  relaunch unless forced or changed.
- The cached output is replaced with `<'<cmd>' didn't start>` when that fits within
  `FORMAT_JOBS_TOTAL_BYTES_MAX`. When it would take the cache past that limit, the earlier output
  (if any) is kept.

### Commands that check room first

Pane, window and session layout, creation, destruction, selection and relocation commands test
the room each of their requests uses before they change state. So do the commands that open a
mode or an overlay, and the ones that write to panes, buffers or clients:

- `new-session`: the group join, and `-A` for `-D` and `-X` detaches, deferred resizes,
  `destroy-unattached` closes and control notifications;
- `attach-session`, including `-d` and `-x` detaches, target selection, deferred resizes,
  `destroy-unattached` closes and control notifications;
- `switch-client`, for target selection, deferred resizes, `destroy-unattached` closes and
  control notifications;
- `new-window`, `kill-window`, `unlink-window`, `link-window`, `move-window`, `swap-window`,
  `select-window`, `next-window`, `previous-window`, `last-window` and `kill-session`;
- `split-window` and `new-pane` on both halves, `kill-pane`, `select-pane`, `last-pane`,
  `swap-pane`, `rotate-window`, `resize-pane`, `resize-window`, `select-layout`, `next-layout`,
  `previous-layout`, `break-pane`, `join-pane`, `move-pane`, `respawn-pane` and `respawn-window`;
- `pipe-pane`, and `clear-history` (mode exit, the `ClearPaneHistory` wait and the redraw);
- zoom and mode entry on both halves of `display-panes`, the `choose-` commands, `copy-mode`,
  `switch-mode` and `find-window`;
- `display-popup`, `display-menu`, `command-prompt` and `confirm-before`;
- `send-keys`, `list-keys -1`, `display-message`, `set-buffer`, `load-buffer` and `paste-buffer`;
- the copy-mode clipboard and pipe command. `CopyModeDone` tests room once before writing paste
  buffers: for `SetClipboard` when emitted, for `RunJob` when there is a pipe command, and for any
  ordinary exit and control-notification requests emitted ahead of `RunJob` or the guard close.
  It counts exact paste-buffer notifications for add, add with a prefix, `buffer-limit`
  evictions, and replace on append, which emits one change or a delete plus a change;
- a client exit for a missing pane.

The test covers both halves of a command that waits. It counts the control notifications held by
the running command's open control guard, and by the open control guards of other clients the
command can detach or end. A control-client command that is not a teardown also refuses before
opening a guard when fewer than 2 ordinary slots remain.

The test is exact, with one exception. For `kill-session -a -f` and `kill-window -a -f` it is an
upper bound over all non-kept candidate sessions or windows before `-f` runs. tmux evaluates `-f`
sequentially as earlier matches are destroyed, a pane fact query can pause the filter, and a
`#(...)` job is started for the host while the filter goes on with the value available.

A command that finds too little room refuses with `output request limit reached` and zero drops,
before changing state:

- Nothing in the engine's state changes, except that the error is recorded in the server message
  log as every command error is. A fired command in half 1 logs its command entry and its error
  entry, a resumed half logs its error entry, and a control command refused before its guard
  opens logs neither. The log is bounded by `message-limit` up to `MESSAGE_LOG_MAX` and evicts the
  oldest entry when full, or clears when `message-limit` is 0.
- The rest of the command's queue group does not run.
- When a `command-error` hook is set it runs as after any command error, and what its commands do
  is theirs. A control command refused before its guard opens runs no hook.
- On `CopyModeDone` with `exited`, a room refusal keeps paste buffers unchanged and emits neither
  `SetClipboard` nor `RunJob`, while still popping the pane's copy mode and emitting and counting
  its exit requests, because the host already left the copy mode. When `exited` is false, both
  paste buffers and the copy mode stay unchanged with zero drops.

Two cases emit on a refusal:

1. A refused command that was run for an attached terminal client is shown to that client as a
   status message. The engine sets its message to `Output request limit reached`, marks it
   frozen, and arms its message timeout. It emits one `RequestKind::ClientMessage` when ordinary
   room is available, or counts one drop in `dropped_requests` with `limit.engine.output` when
   ordinary room is 0.
2. A control client whose guard is open gets the guard lines. A refusal in half 1, when at least
   2 ordinary slots remain, emits `%begin` and `%error` in the ordinary room with no other state
   change and zero drops. A refusal in the resumed half, where the room test counts notifications
   held for the open guard first, [closes the guard](#how-a-guard-closes) with `%error` and makes
   no other state change.

The resumed half has three exceptions to "no other state change": the `ClosePane` for a pane that
started and was not installed, popup removal when `display-popup` aborts after waiting, and
popping the pane's copy mode and emitting its exit requests on `CopyModeDone` with `exited`. Each
drops and counts any requests that do not fit in `dropped_requests` with `limit.engine.output`.
Any `command-error` hook also runs, and its commands' effects are theirs.

### A target that is gone on resume

When the resumed half of a waited command finds its target is gone, it decides that before any
room test and finishes with its own answer rather than `output request limit reached`. For a
control client with an open guard, the guard then [closes](#how-a-guard-closes) as after any
command. The `FeedPaneInput` wait is the one exception, described last.

These finish with an empty `ReplyKind::Ok`, with no requests for a terminal or CLI client, or
`%end` plus held notifications for a control client:

| Command | Finds missing | On |
| --- | --- | --- |
| `pipe-pane` | the pane | a resumed fact completion or `PipeOpened` |
| `clear-history` | the window | `PaneHistoryCleared` |
| `copy-mode`, `send-keys -X` | the pane | `CopyModeDone` |
| `load-buffer -w` | the clipboard client | `FileRead`: the buffer is loaded without a clipboard request |
| `detach-client -E` | dead victims | they are skipped before chaining further `CheckExecutable` waits |
| `choose-tree`, `choose-buffer`, `choose-client`, `customize-mode`, `find-window` | the pane | a resumed fact completion |
| `switch-mode` | the pane | a resumed fact completion |

These finish with their own not-found or create-window error reply:

| Command | Finds missing | On |
| --- | --- | --- |
| `respawn-pane`, `respawn-window` | the pane | `Started` |
| `new-window` | the session | `ExecutableChecked` or `Started` |
| `new-session` | the group session | `ExecutableChecked` or `Started` |
| `split-window` | the target window or pane | `ExecutableChecked` or `Started` |

The error is logged, the command's queue group stops, and any `command-error` hook runs as after
any command error. An attached terminal client is shown a status message with `ClientMessage` or
1 counted drop. A control client's guard closes with `%error` plus held notifications. The
early-unzoom `ResizePane` requests of `split-window` were already emitted before waiting.

When a `CopyModeDone` completion arrives with the pane still present but the clipboard client
gone, the missing client removes only `SetClipboard` from the room count and skips emitting
`SetClipboard`. The rest of the half still runs:

- With no pipe command, no room test refuses. Copied bytes are still written to the paste buffer
  when the action writes one, and the mode is popped with its exit requests emitted and counted
  when `exited` is true. The host receives an empty `ReplyKind::Ok`, or a paste-buffer error if
  the write fails, plus `%end` or `%error` and held notifications for a control client.
- With a pipe command, the half still tests room for `RunJob`, plus any exit and
  control-notification requests emitted ahead of `RunJob` or the guard close. When room fits, it
  writes any paste buffer, pops the mode when `exited` is true, and emits `RunJob` without
  `SetClipboard`. When room is short, it leaves paste buffers unchanged, still pops the mode with
  its exit requests emitted and counted when `exited` is true, emits neither `SetClipboard` nor
  `RunJob`, and answers `ReplyKind::Error` with `output request limit reached`, plus any terminal
  status message or control guard `%error` and held notifications, and any `command-error` hook.

The exception is the `FeedPaneInput` wait (`split-window -I`, `new-pane -I` and
`display-message -I`) for a connected client. When its pane is gone on completion, its own answer
ends that client (`EndClient`, plus `ClosePopup` if it has an open popup) with
`ReplyKind::ExitStatus` 1. So that half first tests the client-end and ordinary room needed for
the client's exit. When room is missing, it answers `ReplyKind::Error` with
`output request limit reached`, emits no exit requests and counts no drop for them, logs the
error, stops the rest of the command's queue group, runs any `command-error` hook as after any
command error (and what its commands do is theirs), and leaves the client connected with nothing
else changed. A CLI client has no client to end, so it skips the room test and finishes with
`ReplyKind::ExitStatus` 1 and no requests.

## Facts about a pane

Formats and some commands need facts only the host has. The library never calls back into the
host during a call: a callback through a C boundary can re-enter the engine.

- When a pane asks for a colour scheme, Rust hosts use `Engine::window_theme`.
  It resolves the same theme as the engine's change reports, including clients of every
  session linked to the window. With no report or conflicting reports leave the query unanswered.
- Terminal state and counters are pushed by the host as typed values via `Input::PaneFact` when
  they change, so they work everywhere (status lines, pane borders, automatic rename, choosers and
  every handler) without pausing. The 19 pushed fact variants cover:
  - Identity and screen selection: `Title` (`pane_title`), `WorkingDirectory` (`pane_current_path`),
    `CurrentCommand` (`pane_current_command`), `CurrentPid` (`pane_pid`), `AlternateScreen`
    (`alternate_on`), `Path` (`pane_path`, OSC 7), `ProgressBar` (`pane_pb_state`,
    `pane_pb_progress`, OSC 9;4) and `Tty` (`pane_tty`).
  - Modes: `KeyModes` (`keypad_cursor_flag`, `keypad_flag`, `bracket_paste_flag`, `pane_key_mode`),
    `MouseModes` (`mouse_any_flag`, `mouse_button_flag`, `mouse_sgr_flag`, `mouse_standard_flag`,
    `mouse_utf8_flag`, `mouse_all_flag`), and `TerminalModes` (focus events, theme updates,
    `insert_flag`, `origin_flag`, `wrap_flag`, `synchronized_output_flag`).
  - Cursor, history and screen state: `Cursor` (`cursor_x`, `cursor_y`, `alternate_saved_x`,
    `alternate_saved_y`, `cursor_flag`, `cursor_blinking`, blinking-set flag for
    `pane_private_modes`, `cursor_very_visible`, `cursor_shape` as `CursorShape`, `cursor_colour`
    as `Option<Colour>`), `CursorCharacter` (`cursor_character`, `Option<&[u8]>` up to
    `CURSOR_CHARACTER_BYTES_MAX`), `History` (`history_size`, `history_bytes`, `history_added`,
    `history_collected`, `history_generation`, `scroll_position`, copy-mode scroll size), `Colours`
    (`pane_fg`, `pane_bg` as `Colour`), `ScrollRegion` (`scroll_region_upper`,
    `scroll_region_lower`), `Output` (`pane_output_generation`, `pane_unseen_changes`),
    `SearchString` (`pane_search_string`) and `Tabs` (`pane_tabs`, sorted column stops up to
    `PANE_TABS_MAX`). The engine renders each typed value in tmux's text form. New empty panes start
    with `cursor.visible = false`, resizing resets custom `scroll_region` and `tabs` to defaults,
    and popping the last pane mode clears `unseen_changes`. Respawning a pane empty
    (`respawn-pane -E`, `respawn-window -E`) clears its `Tty` and `CurrentPid`, so `pane_tty` and
    `pane_pid` print nothing until the host pushes them again for a new process.
- Five facts stay on demand through `RequestKind::QueryPaneFacts` and are never stored past the
  expansion that asked: `PaneFactQuery { pane, kind }` with `PaneFactQueryKind::{HistoryAllBytes,
  MouseWord, MouseLine, MouseHyperlink, PaneSearch}`.
- When a command's format expansion needs on-demand facts, the expansion stops with the deduplicated
  list of queries, the engine emits one `RequestKind::QueryPaneFacts` request and parks only that
  client's queue, and when `CompletionOutcome::PaneFacts` arrives the engine resumes the command
  with those facts cached for that command alone. Up to `FORMAT_FACT_ROUNDS_MAX` rounds are allowed
  (to cover nested `#{E:...}` / `#{T:...}` expansions); crossing the round or byte limit returns an
  error. Outside a command, chooser rebuilds, automatic window rename, hook monitors and control
  subscriptions use the same `QueryPaneFacts` path, keep their previous state until answered, and
  drop facts afterward. This is still not a callback.
- On stateless read paths (`Engine::expand_format_with_facts`, `mux_expand_format`,
  `Engine::build_client_view_with_facts`, `mux_build_client_view_with_facts`,
  `Engine::build_pane_tree_view_with_facts`, `mux_build_pane_tree_view_with_facts`), the caller
  passes any answers it already has; if any query is missing, the call returns `NeedFacts` /
  `MUX_NEED_FACTS` with the missing query list and stores nothing between calls.
  `expand_format_with_facts` expands time directives like `display-message -p` and reads cached
  `#(...)` job output without starting jobs.
- `ClearPaneHistory` and `TrimPaneHistory` wait for `PaneHistoryCleared` or `PaneHistoryTrimmed`.
  The host pushes any changed pane facts (such as `PaneFact::History` and `PaneFact::Cursor`)
  before completing the request so later commands in the same `;` list read fresh values.
- Pipe and stdin exit rules:
  - A pane with a pipe that exits reports `Input::PaneExited` once the host has drained pending
    pipe output. The engine does not wait for `Input::PanePipeClosed`: it destroys the pane (and
    emits `ClosePanePipe`) at once, or with `remain-on-exit` closes the pipe and hides the cursor.
  - When a `FeedPaneInput` read fails (`CompletionOutcome::Failed`), the rest of the command list
    continues with nothing printed. When the target pane closes while `FeedPaneInput` is active,
    the engine emits `RequestKind::CancelPaneInput { request }`, finishes the feeding caller with
    exit status 1 (and `EndClient` for a connected client), and ignores any late completion.
- Streaming `#(...)` format jobs:
  - `RunJob` carries `output_mode: JobOutputMode` (`OnExit` for `run-shell`/`if-shell`, `Stream`
    for `#(...)` format jobs). While a streaming job runs, the host sends bytes as they arrive via
    `Input::JobOutput { request, data }` (split on any run of CR/LF bytes like `evbuffer_readline`,
    with a per-job unfinished-line buffer capped at `FORMAT_JOB_LINE_BYTES_MAX`), updating cached
    output on each whole line and redrawing a status client at most once per second. On
    `JobFinished`, any remaining tail replaces cached output only if non-empty or no whole line was
    seen.
  - When a format job's expanded command changes, `refresh-client -S` forces it, tidy evicts it, or
    its client leaves, the engine emits `RequestKind::CancelJob { request }` and ignores late
    `JobOutput` or `JobFinished` for that request id.
- Activity and bell marks are coalesced by the host: at most one per pane per tick, with the time
  of the last output.

## Rules

- Same inputs, same outputs, in the same order. The library never reads the time, the environment
  or a file by itself, and keeps no global state.
- Calls on one engine never overlap. Two engines are independent.
- A fact the host supplies is an input like any other, so a recorded run replays.
- A full queue is an error the host sees, never a silent drop.
- Bad input is an error, never a crash: a command, a config file, a key and a C caller's
  arguments are all outside input.

## The C interface

Built in `crates/multiplexer-ffi/include/multiplexer.h` for the full `io.rs` surface, client
views, mode views, direct state readers, and format expansion.

- Handle, startup and limits: one opaque handle (`mux_engine`), created by `mux_engine_create` or
  `mux_engine_create_with_startup` (default shell, editor, fallback time zone, global environment,
  and initial host facts) from an explicit `mux_limits` struct (no defaults), and freed by
  `mux_engine_free`. `mux_set_host_info` updates host name, user, socket path and pid;
  `mux_begin_startup_config` and `mux_finish_startup_config` bracket startup config loading.
- Representation: fixed-width integers (`size_t` only for caller memory lengths), raw byte slices
  (`mux_bytes`, never C strings), and tagged structs with plain fields and explicit padding. Size,
  alignment, field offset, and field type assertions are checked in C99, C11, C23, C++17, and Rust.
  Unused fields of kind-tagged structs must be zero (`data == NULL` and `len == 0` for slices).
- Ownership and borrowing: the engine copies every input during the call, never retains a caller
  pointer after returning, and never hands out pointers into its own storage. Input and output
  buffers must not overlap each other or the handle. A call whose output range overlaps the handle
  returns `MUX_BAD_ARGUMENT` without writing to that range or updating `mux_last_error`. Calls on
  one handle must never overlap. Each handle holds one reusable buffer per view kind (client view,
  prompt view, tree view, switch view), so building a new view of the same kind replaces the
  previous one; warm calls on the drawing path allocate nothing after the first call.
- Statuses and out-parameters: functions return `MUX_OK`, `MUX_ABSENT`, or a negative error code
  (`MUX_BAD_ARGUMENT`, `MUX_PANIC`, `MUX_INVALID_LIMIT`, `MUX_TOO_SMALL`, `MUX_TOO_LARGE`,
  `MUX_NOT_BUILT`, `MUX_NEED_FACTS`). Out-parameters are written only on `MUX_OK`, except
  `MUX_TOO_SMALL` writes only `*len` and leaves queued requests, replies, fixes, and buffer bytes
  untouched, and `MUX_NEED_FACTS` writes `*len` and the encoded query list into the caller's query
  buffer when it fits (or stores the missing list inside the handle for `mux_view_missing_facts` on
  `mux_build_client_view` and `mux_tree_view_missing_facts` on `mux_build_pane_tree_view`). Trailing
  bytes past `*len` stay untouched on `MUX_OK`.
  `mux_expand_format` records fixes before copying output bytes. Every named limit a host must
  respect is repeated as a `MUX_*` macro in `multiplexer.h` and checked against its Rust constant
  by a test. Size checks agree on both sides of the boundary: on-demand fact answers share the 1
  MiB `MUX_PANE_FACTS_TOTAL_BYTES_MAX` cap across pattern and answer bytes (one completion batch
  is checked alone, counting every answer with repeated queries included, and then what the
  waiting request would hold after the whole batch is checked once, where an answer to a query
  already held replaces the held one and a repeated query in the batch keeps its last answer,
  with the `MUX_PANE_FACT_CACHE_MAX` entry cap on the count; when
  `mux_complete_pane_facts` rejects a completion with `MUX_TOO_LARGE`, the request stays waiting
  and can be completed again, whereas direct Rust `Input::Completion` ends the waiting command
  with an error), streaming format job
  chunks and completion tails share `MUX_FORMAT_JOB_OUTPUT_BYTES_MAX` (`mux_submit_job_output`
  returns `MUX_BAD_ARGUMENT` on `OnExit` jobs, while `OnExit` completion output uses
  `MUX_COMPLETION_BYTES_MAX`; on a streaming job, `mux_complete_job` rejects a tail over
  `MUX_FORMAT_JOB_OUTPUT_BYTES_MAX` with `MUX_TOO_LARGE` before reaching the engine so the job
  stays waiting and can be completed again, whereas direct Rust `Input::Completion` ends the job
  with an error), and OSC 52 selections share `MUX_CLIPBOARD_SELECTION_BYTES_MAX`.
  `MUX_OUTPUT_BYTES_MAX` is 64 MiB, sized from the engine and buffer limits so the largest request
  fits. Panics are caught at the boundary and poison the handle so later calls return `MUX_PANIC`
  except `mux_last_error` and `mux_engine_free`.
- Inputs and completions: commands as arguments (`mux_submit_command`) or as text
  (`mux_submit_command_text`) with an optional `mux_caller`, client lifecycle
  (`mux_submit_client_connect` with required `peer_kind` (`MUX_CLIENT_PEER_SERVER_OWNER`,
  `MUX_CLIENT_PEER_CREDENTIALS`, `MUX_CLIENT_PEER_UNKNOWN`), peer uid, optional gid, and optional
  peer user name, `mux_submit_client_attach`, `mux_submit_client_resize`,
  `mux_submit_client_resume`, `mux_submit_client_disconnect`, `mux_submit_client_focus`, `mux_submit_client_theme`), key and
  mouse input (`mux_parse_key`, `mux_submit_key`, `mux_submit_mouse` with
  `MUX_MOUSE_ENCODING_SGR` or `MUX_MOUSE_ENCODING_LEGACY`), popup events
  (`mux_submit_popup_exited`, `mux_submit_popup_fact`), pane events (`mux_submit_pane_exited`,
  `mux_submit_pane_activity`, `mux_submit_pane_bell`, `mux_submit_pane_pipe_closed`,
  `mux_submit_pane_fact` covering all 19 `MUX_PANE_FACT_*` kinds including `MUX_PANE_FACT_CURSOR`,
  `MUX_PANE_FACT_CURSOR_CHARACTER`, `MUX_PANE_FACT_HISTORY`, `MUX_PANE_FACT_TERMINAL_MODES`,
  `MUX_PANE_FACT_COLOURS`, `MUX_PANE_FACT_SCROLL_REGION`, `MUX_PANE_FACT_OUTPUT`,
  `MUX_PANE_FACT_SEARCH_STRING`, and `MUX_PANE_FACT_TABS`, `mux_submit_pane_set_clipboard`,
  `mux_submit_pane_set_clipboard_selection`, `mux_submit_pane_shell_mark`), streaming format job
  output (`mux_submit_job_output`), named events (`mux_submit_event`), and deadlines
  (`mux_deadline`, `mux_submit_deadline`). Non-command inputs that complete waiting commands do not
  need a free reply slot. All twenty completion kinds (`mux_complete_started`, `mux_complete_job`,
  `mux_complete_file_read`, `mux_complete_file_written`, `mux_complete_glob`,
  `mux_complete_copy_mode`, `mux_complete_pane_captured`, `mux_complete_clear_pane_history`,
  `mux_complete_trim_pane_history`, `mux_complete_pipe_opened`, `mux_complete_pane_input_finished`,
  `mux_complete_pane_facts`, `mux_complete_popup_opened`, `mux_complete_temp_file_created`,
  `mux_complete_account_resolved`, `mux_complete_account_names_resolved`,
  `mux_complete_terminals_report`, `mux_complete_jobs_report`, `mux_complete_executable_checked`,
  `mux_complete_failed`) return `MUX_ABSENT` and change nothing when the request id is unknown,
  has not been popped by `mux_next_request` yet, was cancelled, or does not match the popped
  request's kind (`mux_complete_failed` matches any popped kind).
- Outputs, views and direct reads: `mux_next_request` pops all 45 request kinds (including
  `CancelJob`, `CancelPaneInput`, popups, temp files, account lookups and batch account name
  lookups, terminal and job reports, executable checks, pane capture, history clear and trim, pane
  pipes, pane stdin feeding, batched 5-case pane fact queries, copy-mode actions with mouse drag
  coordinates, OSC 52 clipboard selection flags, terminal colour queries, and client bytes),
  `mux_next_reply` pops all 6 reply kinds, and `mux_take_fixes` drains deliberate-difference fix
  ids with a count and dropped count.
  - Client view: `mux_build_client_view` and `mux_build_client_view_with_facts` compute one
    client's view into the handle's reusable buffer and fill `mux_client_view` (including
    `inside_fill`, `outside_fill`, override fill and range count, override cursor position, menu
    overlay presence for the client's current window, popup overlay presence, and display-panes
    overlay presence). Both builders
    can start `#(...)` format jobs and clear a forced status redraw. When a format needs on-demand
    facts, `mux_build_client_view` returns `MUX_NEED_FACTS` and saves the encoded query list for
    `mux_view_missing_facts`, while `mux_build_client_view_with_facts` writes the encoded query
    list into the caller's buffer and also keeps it for `mux_view_missing_facts` (including when
    returning `MUX_TOO_SMALL` because the caller's query buffer was too small). On any failing
    status (including bad arguments, `MUX_ABSENT`, `MUX_NEED_FACTS`, and `MUX_TOO_SMALL`), the
    earlier view is invalidated so the other `mux_view_*` readers return `MUX_ABSENT` while `*out`
    stays untouched. `mux_view_missing_facts` is the exception: after `MUX_NEED_FACTS`, or after
    `MUX_TOO_SMALL` for the caller's query buffer, it returns the saved queries, and after any
    other failing status it returns `MUX_ABSENT`. The `mux_view_*`
    readers (`mux_view_missing_facts`, `mux_view_panes`, `mux_view_runs` including
    `MUX_RUN_SCROLLBAR`, `mux_view_status_line_*`, `mux_view_pane_status_*`,
    `mux_view_override_*` including `mux_view_override_ranges`, `mux_view_menu_*` including
    `mux_view_menu_title_ranges` and `mux_view_menu_row_ranges`, `mux_view_popup_*` including
    `mux_view_popup_title_ranges`, `mux_view_display_panes_info`, `mux_view_display_panes_entries`,
    and `mux_view_display_panes_entry_format_*` including
    `mux_view_display_panes_entry_format_ranges`) copy slices into caller buffers using
    `MUX_TOO_SMALL`. Hosts using tmux's default `status-format` supply `time_zone` in `mux_startup`
    or `TZ` in startup `global_environment` or `set-environment -g TZ` so `strftime` can run.
  - Mode views and settings: `mux_read_pane_mode` reports a pane's top mode, stack depth, and
    whether it holds an active pane prompt. `mux_read_pane_clock_settings` returns clock colour and
    style. `mux_read_pane_copy_settings` and `mux_read_pane_copy_bytes` return copy and view mode
    options, flags, styles, search text, jump character, word separators, and position format.
    `mux_build_client_prompt_view` and `mux_build_pane_prompt_view` with `mux_prompt_view_*`
    (including `mux_prompt_view_ranges` and fill fields) return prompt placement, cursor position,
    mode, flags, label, input text, rendered bytes, and styled spans. `mux_build_pane_tree_view`
    and `mux_build_pane_tree_view_with_facts` with `mux_tree_view_*` (including
    `mux_tree_view_missing_facts`, `mux_tree_view_waiting_text`,
    `MUX_TREE_FLAG_HIDE_PREVIEW_THIS_PANE`, `MUX_TREE_FLAG_PREVIEW_STATUS_TOP`,
    `MUX_TREE_FLAG_WAITING_VISIBLE`, fill fields, and range readers for rows, preview slot
    labels, preview lines, and help lines) return chooser geometry, styled rows, selection, sort,
    filter, search, preview slots or preview lines, help box lines, and the editor waiting box
    (rectangle, text position, style, and plain ASCII text copied from the handle's reusable tree
    view buffer); both builders can start
    `#(...)` format jobs and follow the client view's `MUX_NEED_FACTS`, `MUX_TOO_SMALL`, and
    invalidation rules with `mux_tree_view_missing_facts`. `mux_build_pane_switch_view`
    with `mux_switch_view_*` (including `mux_switch_view_row_ranges` and fill fields) returns
    switch-mode filter, selection, and styled match rows.
  - Direct state, headroom, and format readers: `mux_read_sessions`, `mux_read_session_links`,
    `mux_read_windows`, `mux_read_window_info`, `mux_read_window_panes` (with full pane rectangles,
    active point, and over-zoom / saved-floating flags), `mux_read_panes`, `mux_read_clients`,
    `mux_read_client_info`, `mux_read_session_info`, `mux_read_session_name`,
    `mux_read_session_group`, `mux_read_window_name`, `mux_read_client_details` (including
    `activity_usec`), `mux_read_client_name`, `mux_read_client_tty`, `mux_read_client_key_table`,
    `mux_read_client_message`, `mux_read_control_pane_output`, `mux_read_pane_facts` (including
    auto-scrollbar visibility, hover, slider position/height, and start command count),
    `mux_read_pane_fact_bytes`,
    `mux_read_pane_start_command`, `mux_read_pane_tabs`, `mux_read_output_counters`, and
    `mux_read_request_headroom` read object ids, geometry, metadata, names, stored pane facts,
    drop counters, and request headroom without expanding a format. In `mux_request_headroom`,
    `limit` (at most `MUX_PENDING_REQUESTS_MAX`, 34,818) is the threshold tested before a call
    (`free_room >= needed_room`, where `needed_room` is `panes + panes_per_window + 1`), not a
    drop cap: one call can append up to `MUX_OUTPUT_REQUESTS_TOTAL_MAX` (66,560) requests past
    the check without dropping any, so `pending` can reach `(limit - needed_room) +
    MUX_OUTPUT_REQUESTS_TOTAL_MAX` (at most `MUX_PENDING_REQUESTS_QUEUE_MAX`, 83,969).
    `mux_expand_format` takes a
    `mux_format_target` (optional session, window index, window, pane, client, buffer name, key
    table, key, and line; omitted session/window/pane defaults are filled from the ids given) and
    caller-supplied `mux_pane_fact_answer` entries, returning `MUX_NEED_FACTS` with the encoded
    query list when an on-demand fact is missing and keeping no state between calls.
- Scripted C host example: `crates/multiplexer-ffi/tests/host.c` exercises the full C host
  contract from startup to teardown (all 45 request kinds, all 20 completion kinds, all 24 input
  kinds, all 19 pane facts, both popup facts, all 156 reachable enum values inside requests,
  completions and inputs, `ClosePopup` while `OpenPopup` is unanswered, `mux_engine_create`, the
  client disconnect contract, and every view and direct reader) and matches its pure-Rust twin
  `crates/multiplexer-ffi/tests/host_twin.rs`.

## What the C interface does not carry

- The Rust grid limit, command cursor and queue idle check. They help hosts which share one
  engine across several independent command-line clients.
- `MenuSnapshot` raw keys and `stay_open`, and `SwitchSnapshot::matches`: only needed for
  inspection or tests. The engine routes menu keys and filters switch matches itself, while the
  host draws the styled rows.
- A session's window history and a client's `tmux_pane`: reachable through `mux_expand_format`
  (for example `#{last_window_index}` and pane/client format variables), so no separate typed C
  readers are added.
- `FormatTarget` fields `kind`, `creator`, `unattached_client`, and `extra_formats`: internal
  command, chooser, and row-expansion context rather than plain ids or byte strings a host passes
  to `mux_expand_format`.
- Driver and test-only `Engine` helpers (`pane_write_affects_alerts`, `delayed_job_deadline`,
  `has_session_awaiting_unattached_sweep`, `has_rename_waiting_for_interval`, `set_hook_monitor`,
  `apply_option_setup`, `run_hook_now`, `default_window_size`) and diagnostic
  counters (`dropped_hooks`, `dropped_silence_timers`, `job_output_dropped`, `check_invariants`):
  internal to conformance drivers and tests, not part of the host contract.
- Direct typed C readers for the raw option, environment, paste-buffer, key-table, hook, and alert
  stores (`Engine::options`, `environment`, `buffers`, `keys`, `hooks`, `alerts`): a C host reads
  and changes these through tmux commands and `mux_expand_format`.
- Caller-owned separate view handles for reading two views of the same kind at once: one
  `mux_engine` owns one reusable buffer per view kind, so a host drains one view before building
  the next.
