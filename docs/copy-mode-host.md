# Copy mode and the host

The copy mode works on what a pane shows and on its history, and the library holds neither.
So the copy mode is split in two. The library keeps what does not depend on pane contents and
turns every copy command into a typed action. The host carries out the actions that read or
move over the contents. This is the backbone the [modules](modules.md) page describes.

## What the library does

- The key table that applies while a pane is in the mode (`copy-mode` or `copy-mode-vi`), and
  the command a key is bound to.
- Decoding: an argument vector such as `send-keys -X copy-pipe-and-cancel "xclip"` becomes one
  of 99 typed actions, with tmux's argument checks and error texts. `decode` in the `copy`
  module does this.[^action]
- The settings that need no contents: the key style, rectangle selection on or off, the
  selection mode (character, word, line), whether the position indicator is hidden, the line
  number state, scroll-exit, the refresh state, the mark being shown, and the last search and
  the last jump for the commands that repeat them. `Settings::apply` changes them and says
  what changed.[^settings]
- Twelve actions are finished by the library alone, because they change only those settings
  or end the mode: `cancel`, the `line-numbers-`, `refresh-` and `scroll-exit-` families
  (`refresh-now` excepted), `stop-selection` and `toggle-position`.
  After a selection starts, `cursor_drag` identifies the moving end. When
  `stop-selection` resets it to `None`, keep both endpoints at their last
  positions while the cursor moves.

## What the host implements

The other 87 actions are marked as needing the pane.[^action] Five of them look like settings and
are not: `set-mark` saves the cursor's position, and `selection-mode` and the `rectangle-` family
move the cursor and the selection's ends. The host gets the typed action and the current settings, does the work on its own grid, and reports back what the library
needs to know: whether the mode ended, bytes that were copied, and a command to pipe them to.

| Family | Actions | The host does |
| --- | --- | --- |
| Cursor | `cursor-up`, `-down`, `-left`, `-right`, `start-of-line`, `end-of-line`, `back-to-indentation`, `top-line`, `middle-line`, `bottom-line`, `cursor-centre-horizontal`, `cursor-centre-vertical` | moves the cursor over the grid |
| Words and paragraphs | `next-word`, `next-word-end`, `previous-word`, `next-space`, `next-space-end`, `previous-space`, `next-paragraph`, `previous-paragraph`, `next-matching-bracket`, `previous-matching-bracket` | moves by the contents, with `word-separators` |
| Scrolling | `scroll-up`, `scroll-down`, `scroll-top`, `scroll-middle`, `scroll-bottom`, `scroll-to-mouse`, `page-up`, `page-down`, `halfpage-up`, `halfpage-down`, `history-top`, `history-bottom`, `goto-line`, `recentre-top-bottom`, and the `-and-cancel` forms | scrolls the history, and ends the mode when the bottom is reached with scroll-exit on |
| Selection | `begin-selection`, `clear-selection`, `select-word`, `select-line`, `other-end` | keeps the selection's two ends |
| Copying | `copy-selection`, `copy-line`, `copy-end-of-line`, `append-selection`, each with its `-and-cancel` and `-no-clear` forms | reads the selected cells and returns their bytes. The library stores them as a paste buffer, with the prefix and the clipboard flags the action carries |
| Piping | `copy-pipe`, `copy-pipe-line`, `copy-pipe-end-of-line`, `pipe`, each with its forms | returns the bytes. The library asks for a job with the command and feeds it the bytes |
| Search | `search-forward`, `search-backward`, the `-text` and `-incremental` forms, `search-again`, `search-reverse` | searches the history. The library supplies the last search for the repeat commands, and says whether the text is a format to expand first, which is so when the command came through `send-keys -F` |
| Jumps | `jump-forward`, `jump-backward`, `jump-to-forward`, `jump-to-backward`, `jump-again`, `jump-reverse`, `jump-to-mark` | moves to a character on the line or to the mark |
| Prompts | `next-prompt`, `previous-prompt` | moves between the shell prompt marks the terminal recorded |
| Refresh | `refresh-now` | takes a new snapshot of the pane |

## Engine boundary

Use `Engine::pane_mode_id` to tie a grid snapshot to the lifetime of a copy
or view mode. A chooser can cover it without closing it. If the ID changes,
the host needs a new snapshot even when the top mode looks the same.

- Actions that need the pane grid are delivered to the host as
  `RequestKind::CopyModeAction { pane, source_pane, action, settings, repeat_count }` (including
  mouse drags via `CopyAction::MouseDragStart`, `MouseDragUpdate`, and `MouseDragRelease`) and
  answered with `CompletionOutcome::CopyModeDone { exited, copied, pipe_command }`.
- Copy-mode pane metadata (`copy_offset`, `copy_size`, `in_copy`, `SearchString`, `Cursor`,
  `CursorCharacter`) is pushed via `Input::PaneFact`, while cell-dependent lookups (`mouse_word`,
  `mouse_line`, `mouse_hyperlink`, `history_all_bytes`, pane searches) are queried on demand via
  `RequestKind::QueryPaneFacts`. See [host-contract.md](host-contract.md#facts-about-a-pane).

[^action]: `crates/multiplexer-modes/src/copy/action.rs`, `Action` and `Action::kind`
[^settings]: `crates/multiplexer-modes/src/copy/settings.rs`, `Settings` and `Settings::apply`
